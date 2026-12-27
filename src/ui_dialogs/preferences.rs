//! 統合環境設定ダイアログ。
//!
//! 左側にツリー、右側に設定パネルを配置した環境設定ウィンドウ。
//! OK / キャンセルで一時コピーを確定 or 破棄する。

use crate::ui_dialogs::steady_modal;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use crate::app::App;
use crate::ring_shortcut::{
    MouseButtonSlot, MouseGestureDirection, RightDragContext, RingActionId, RingDirection,
    RingShortcutContext,
};
use crate::settings::{Parallelism, Settings};
mod audio_output;

// The design owner's 620 px measurement is the narrowest measured baseline;
// allow another 4 px for the preferences pages.
const PREFERENCES_MIN_WIDTH: f32 = 624.0;

#[cfg(test)]
thread_local! {
    static PREFERENCES_DISPLAY_ENRICHMENT_CALLS: std::cell::Cell<usize> = const {
        std::cell::Cell::new(0)
    };
}

fn cover_auto_crop_changed(before: &Settings, after: &Settings) -> bool {
    crate::cover_auto_crop::CoverAutoCropScope::from_settings(before)
        != crate::cover_auto_crop::CoverAutoCropScope::from_settings(after)
}

pub(crate) fn draw_same_name_folder_book_settings(
    ui: &mut egui::Ui,
    policy: &mut crate::same_name_folder_book::SameNameFolderBookPolicy,
) {
    pages::draw_same_name_folder_book(ui, policy);
}

#[doc(hidden)]
pub fn draw_same_name_folder_book_settings_snapshot_fixture(ui: &mut egui::Ui) {
    let mut policy = Default::default();
    draw_same_name_folder_book_settings(ui, &mut policy);
}

#[doc(hidden)]
pub fn draw_diagnostics_export_snapshot_fixture(ui: &mut egui::Ui, state: &str) {
    use crate::diagnostics::{ExportView, SavedExport};
    let view = match state {
        "running" => ExportView::Running,
        "incomplete" => ExportView::Finished(Ok(SavedExport {
            path: PathBuf::from(r"C:\Users\User\Desktop\mImageViewer_diag.zip"),
            evidence_incomplete: true,
        })),
        "error" => ExportView::Finished(Err(
            "ログの保存完了を確認できないため、書き出しに失敗しました".into(),
        )),
        _ => ExportView::Idle,
    };
    let _ = pages::draw_diagnostics_export(ui, &view);
}

#[doc(hidden)]
pub fn draw_fullscreen_fit_cycle_settings_snapshot_fixture(ui: &mut egui::Ui) {
    let mut settings = Settings::default();
    settings.fullscreen_fit_cycle_excluded = vec![
        "Page".into(),
        "Width".into(),
        "Height".into(),
        "SpecifiedScale".into(),
    ];
    pages::draw_fullscreen_fit_cycle_settings(ui, &mut settings);
    ui.add_space(8.0);
    pages::draw_fullscreen_page_start_position_setting(ui, &mut settings);
}

#[doc(hidden)]
pub fn draw_notification_duration_snapshot_fixture(
    ui: &mut egui::Ui,
    mut value: crate::settings::NotificationDuration,
) {
    pages::draw_notification_duration_setting(ui, &mut value);
}

#[doc(hidden)]
pub fn draw_top_bar_name_display_snapshot_fixture(
    ui: &mut egui::Ui,
    mut value: crate::settings::TopBarNameDisplay,
) {
    pages::draw_top_bar_name_display_setting(ui, &mut value);
}

#[doc(hidden)]
pub fn draw_app_icon_color_settings_snapshot_fixture(
    ui: &mut egui::Ui,
    mut selected: crate::settings::AppIconColor,
    running: crate::settings::AppIconColor,
) {
    pages::draw_app_icon_color_setting(ui, &mut selected, running);
}

pub fn draw_preferences_restore_position_snapshot_fixture(ui: &mut egui::Ui, enabled: bool) {
    let mut settings = Settings::default();
    settings.preferences_restore_position = enabled;
    pages::draw_preferences_restore_position_setting(ui, &mut settings);
}

#[doc(hidden)]
pub fn draw_folder_thumb_layout_settings_snapshot_fixture(ui: &mut egui::Ui, grid4: bool) {
    let mut settings = Settings::default();
    if grid4 {
        settings.folder_thumb_layout = crate::settings::FolderThumbLayout::Grid4;
    }
    // Match the preferences page's reserved scrollbar width and include the
    // preceding row so snapshots also cover the single shared section heading.
    ui.spacing_mut().scroll = pref_panel_scroll_style();
    egui::ScrollArea::vertical()
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.scope(|ui| pages::draw_folder_thumb_sort_settings(ui, &mut settings));
            ui.add_space(4.0);
            ui.scope(|ui| pages::draw_folder_thumb_layout_settings(ui, &mut settings));
        });
}

#[doc(hidden)]
pub fn draw_grid_background_double_click_settings_snapshot_fixture(ui: &mut egui::Ui) {
    let mut settings = Settings::default();
    settings.grid_background_double_click_parent = true;
    pages::draw_grid_background_double_click_setting(ui, &mut settings);
}

/// Preferences editor. The HUD uses its own skin with the same axis controls.
/// Returns true only when the user changed an axis setting or the common cap.
pub fn draw_fullscreen_specified_scale_settings(
    ui: &mut egui::Ui,
    value: &mut crate::settings::FullscreenSpecifiedScale,
    max_tenths: &mut u32,
) -> bool {
    pages::draw_fullscreen_specified_scale_settings(ui, value, max_tenths)
}

#[doc(hidden)]
pub fn draw_fullscreen_fit_cycle_settings(ui: &mut egui::Ui, settings: &mut Settings) {
    pages::draw_fullscreen_fit_cycle_settings(ui, settings);
}

#[doc(hidden)]
pub fn draw_fullscreen_specified_scale_live_settings(
    ui: &mut egui::Ui,
    value: &mut crate::settings::FullscreenSpecifiedScale,
    max_tenths: &mut u32,
    favorite: bool,
) -> bool {
    crate::ui_fullscreen::draw_fs_specified_scale_live_editor(ui, value, max_tenths, favorite)
}

pub(crate) fn draw_fullscreen_specified_scale_axis_controls(
    ui: &mut egui::Ui,
    axis: &mut crate::settings::SpecifiedScaleAxisSetting,
    label: &str,
) -> Option<egui::Rect> {
    pages::draw_fullscreen_specified_scale_axis_controls(ui, axis, label, true)
}

pub(crate) fn draw_fullscreen_specified_scale_max_controls(
    ui: &mut egui::Ui,
    max_tenths: &mut u32,
    dark_popup: bool,
) -> bool {
    pages::draw_fullscreen_specified_scale_max_controls(ui, max_tenths, dark_popup)
}

mod folder_background;
mod name_colors;
#[cfg(test)]
mod operation_customize_commit_tests;
mod operation_script;

#[cfg(test)]
mod ai_tagging_tests;
mod browser_integration;
#[cfg(test)]
mod hover_809;
#[cfg(test)]
mod hover_perf;
pub(crate) mod operation_customize;
mod pages;
#[cfg(test)]
mod ref_board_tests;
mod search_index;
mod transfer;
mod upscale_select;

#[doc(hidden)]
pub fn draw_folder_cell_background_settings_snapshot_fixture(ui: &mut egui::Ui) {
    let mut settings = Settings::default();
    settings.folder_cell_background.enabled = true;
    folder_background::draw_settings(ui, &mut settings);
}
use self::pages::*;
use self::search_index::{PrefSearchEntry, search_preferences};
use self::transfer::PreferencesTransferFeedback;
pub(crate) use self::transfer::{PreferencesTransferAction, PreferencesTransferState};

#[doc(hidden)]
pub fn draw_details_name_color_settings_snapshot_fixture(ui: &mut egui::Ui) {
    let mut settings = Settings::default();
    settings.text_contrast = crate::os_theme::current_text_contrast(ui.ctx());
    settings.details_name_colors.colors[0] = crate::details_name_colors::DetailsNameColor::Custom {
        light: [168, 126, 0],
        dark: [214, 186, 102],
    };
    name_colors::draw_settings(ui, &mut settings);
}

#[doc(hidden)]
pub fn draw_preferences_transfer_settings_snapshot_fixture(ui: &mut egui::Ui, busy: bool) {
    // Match the production right panel's fixed available width.
    ui.set_width(ui.available_width());
    if busy {
        transfer::render_transfer_explanation(ui, PreferencesTransferAction::Export, true, None);
        return;
    }
    let feedback = PreferencesTransferFeedback::Imported(crate::settings_transfer::ImportReport {
        accepted_count: 128,
        changed_fields: vec!["テーマ".into(), "文字のコントラスト".into()],
        issues: vec![crate::settings_transfer::TransferIssue {
            field: "スライドショーの間隔".into(),
            reason: "範囲外の値です。".into(),
        }],
        unknown_count: 1,
    });
    transfer::render_transfer_feedback(ui, Some(&feedback));
}

#[doc(hidden)]
pub fn draw_preferences_transfer_explanation_snapshot_fixture(ui: &mut egui::Ui, import: bool) {
    transfer::render_transfer_explanation(
        ui,
        if import {
            PreferencesTransferAction::Import
        } else {
            PreferencesTransferAction::Export
        },
        false,
        None,
    );
}

#[doc(hidden)]
pub fn draw_file_organize_destinations_settings_snapshot_fixture(ui: &mut egui::Ui) {
    let destinations = vec![
        crate::settings::FileOrganizeDestination {
            name: "保管".into(),
            path: PathBuf::from(r"D:\写真\保管"),
        },
        crate::settings::FileOrganizeDestination {
            name: "要確認".into(),
            path: PathBuf::from(r"\\server\写真\非常に長いフォルダ名\要確認"),
        },
    ];
    let mut settings = Settings::default();
    settings.file_organize_destinations = destinations;
    pages::draw_file_organize_destinations_settings(ui, &mut settings);
}

#[doc(hidden)]
pub fn draw_effetune_input_limit_snapshot_fixture(ui: &mut egui::Ui) {
    pages::draw_effetune_input_limit_settings(ui, &mut Settings::default());
    pages::draw_effetune_auto_open_settings(ui, &mut Settings::default());
    pages::draw_effetune_taskbar_settings(ui, &mut Settings::default());
    pages::draw_effetune_minimized_settings(ui, &mut Settings::default());
}

#[doc(hidden)]
pub fn draw_video_bar_visibility_snapshot_fixture(ui: &mut egui::Ui) {
    let mut settings = Settings {
        video_top_bar_locked: true,
        video_seek_bar_locked: false,
        video_seek_strip_locked: false,
        ..Settings::default()
    };
    pages::draw_video_bar_visibility_settings(ui, &mut settings);
}

#[doc(hidden)]
pub fn draw_video_click_play_pause_snapshot_fixture(ui: &mut egui::Ui) {
    let mut settings = Settings {
        video_click_toggles_playback: true,
        ..Settings::default()
    };
    pages::draw_video_click_play_pause_setting(ui, &mut settings);
}

#[doc(hidden)]
pub fn draw_book_resume_meter_settings_snapshot_fixture(ui: &mut egui::Ui) {
    pages::draw_book_resume_meter_settings(ui, &mut Settings::default());
}

#[doc(hidden)]
pub fn draw_video_thumbnail_indicator_settings_snapshot_fixture(ui: &mut egui::Ui) {
    let mut settings = Settings {
        video_thumbnail_indicator: crate::settings::VideoThumbnailIndicator::BottomLeftBadge,
        ..Settings::default()
    };
    pages::draw_media_sidecar_thumbnail_settings(ui, &mut settings);
    ui.add_space(8.0);
    pages::draw_video_thumbnail_indicator_settings(ui, &mut settings);
    ui.add_space(8.0);
    pages::draw_audio_thumbnail_indicator_settings(ui, &mut settings);
    pages::draw_media_duration_settings(ui, &mut settings);
}

#[doc(hidden)]
pub fn draw_favorite_view_state_settings_snapshot_fixture(ui: &mut egui::Ui) {
    let settings = Settings {
        remember_favorite_view_state: true,
        ..Settings::default()
    };
    let trt_worker_snapshot =
        crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot();
    let mut state = PreferencesState::from_settings(
        &settings,
        crate::external_tool::LaunchTarget::None,
        None,
        trt_worker_snapshot,
        false,
        0,
        0,
        0,
    );
    state.favorite_view_state_entry_count = 3;
    state.favorite_view_state_active = true;
    pages::draw_favorite_view_state_section(ui, &mut state);
}

fn pref_panel_scroll_style() -> egui::style::ScrollStyle {
    let mut scroll = egui::style::ScrollStyle::solid();
    scroll.bar_width = 10.0;
    scroll.bar_inner_margin = 8.0;
    scroll.bar_outer_margin = 2.0;
    scroll.foreground_color = true;
    scroll
}

#[derive(Clone, Copy)]
struct PreferencesWindowSize {
    screen: egui::Vec2,
    // Outer Window size, matching Window::min_size.
    desired: egui::Vec2,
    // Inner Resize budget, used only to detect a change on an unchanged screen.
    observed: egui::Vec2,
}

#[cfg(test)]
mod immediate_agent_permission_tests {
    use super::*;

    #[test]
    fn preferences_ok_and_cancel_keep_permissions_changed_after_draft_opened() {
        for apply in [true, false] {
            let mut app = crate::app::setup_app_for_test();
            app.open_preferences_page(PreferencesPage::General);
            app.ensure_preferences_state();
            assert_eq!(
                app.pref_state.as_ref().unwrap().settings.agent_level,
                crate::settings::AgentLevel::Disabled
            );
            // The independent window's successful immediate commit changes the
            // live owner while this opening-time Preferences draft remains open.
            app.settings.agent_level = crate::settings::AgentLevel::Organize;
            app.settings.agent_show_thumbnails = true;
            app.settings.agent_show_gps = true;
            app.settings.agent_show_sidecars = true;
            app.settings.agent_show_ai_captions = true;
            app.settings.agent_show_transcripts = true;
            app.settings.agent_show_current_view = true;
            app.settings.agent_allow_settings = true;
            assert!(app.settings.save_checked());
            if apply {
                app.apply_preferences_dialog(&egui::Context::default());
            } else {
                app.discard_preferences_dialog();
            }
            assert!(!app.show_preferences);
            assert_eq!(
                app.settings.agent_level,
                crate::settings::AgentLevel::Organize
            );
            assert!(app.settings.agent_show_thumbnails && app.settings.agent_show_gps);
            assert!(app.settings.agent_show_ai_captions);
            assert!(app.settings.agent_show_transcripts);
            assert!(app.settings.agent_show_current_view && app.settings.agent_allow_settings);
            let (saved, _) =
                crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
            assert_eq!(saved.level, crate::settings::AgentLevel::Organize);
            assert!(saved.thumbnails && saved.gps && saved.ai_captions && saved.transcripts);
            assert!(app.settings.agent_show_sidecars && saved.sidecars);
            assert!(saved.current_view && saved.settings);
        }
    }

    #[test]
    fn preferences_ok_does_not_revive_new_agent_permissions_from_stale_draft() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.agent_level = crate::settings::AgentLevel::ReadOnly;
        app.settings.agent_show_current_view = true;
        app.settings.agent_show_auto_tags = true;
        app.settings.agent_show_sidecars = true;
        app.settings.agent_allow_settings = true;
        assert!(app.settings.save_checked());
        app.open_preferences_page(PreferencesPage::General);
        app.ensure_preferences_state();
        assert!(
            app.pref_state
                .as_ref()
                .unwrap()
                .settings
                .agent_allow_settings
        );
        app.settings.agent_show_current_view = false;
        app.settings.agent_show_auto_tags = false;
        app.settings.agent_show_sidecars = false;
        app.settings.agent_allow_settings = false;
        assert!(app.settings.save_checked());
        app.apply_preferences_dialog(&egui::Context::default());
        assert!(!app.settings.agent_show_current_view && !app.settings.agent_allow_settings);
        let loaded = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
        assert!(!loaded.agent_show_current_view && !loaded.agent_allow_settings);
        assert!(!app.settings.agent_show_auto_tags && !loaded.agent_show_auto_tags);
        assert!(!app.settings.agent_show_sidecars && !loaded.agent_show_sidecars);
    }
}

fn settings_equal_for_close_prompt(a: &Settings, b: &Settings) -> bool {
    // 実行中は対象フィールドにお気に入り専用値が載るため、永続化対象の標準値へ
    // 戻した snapshot 同士で比較する。これにより、専用値が有効な場所で標準値だけを
    // 編集した場合も未保存確認を出せる。
    let a = a.preferences_snapshot();
    let b = b.preferences_snapshot();
    match (serde_json::to_value(a), serde_json::to_value(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn draw_discard_changes_confirm(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    message: &str,
    escape: bool,
) -> Option<bool> {
    draw_changes_confirm(
        ctx,
        id,
        title,
        message,
        Some("保存していない変更は元に戻せません。"),
        "破棄して閉じる",
        "編集に戻る",
        escape,
    )
}

fn draw_changes_confirm(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    message: &str,
    warning: Option<&str>,
    accept_label: &str,
    cancel_label: &str,
    escape: bool,
) -> Option<bool> {
    let id = egui::Id::unique(id);
    let was_open = super::modal_backdrop::confirmation_was_open(ctx, id, true);
    let escape = super::modal_backdrop::confirmation_escape(
        ctx,
        egui::LayerId::new(egui::Order::Foreground, id),
        was_open,
        escape,
    );
    let mut discard = false;
    let mut keep_editing = false;
    let response = steady_modal(ctx, id).show(ctx, |ui| {
        ui.set_min_width(420.0);
        ui.heading(title);
        ui.add_space(8.0);
        ui.label(message);
        ui.add_space(4.0);
        if let Some(warning) = warning {
            ui.label(egui::RichText::new(warning).weak());
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button(accept_label).clicked() {
                discard = true;
            }
            if ui.button(cancel_label).clicked() {
                keep_editing = true;
            }
        });
    });

    if discard {
        super::modal_backdrop::confirmation_was_open(ctx, id, false);
        Some(true)
    } else if keep_editing || response.backdrop_response.clicked() || escape {
        super::modal_backdrop::confirmation_was_open(ctx, id, false);
        Some(false)
    } else {
        None
    }
}

fn draw_folder_background_confirm(
    ctx: &egui::Context,
    colors: &crate::folder_cell_background::FolderCellBackground,
    themes: &[bool],
) -> Option<bool> {
    let mut apply = false;
    let mut reselect = false;
    let response = steady_modal(ctx, egui::Id::unique("folder_background_confirm")).show(ctx, |ui| {
        ui.set_width(420.0_f32.min((ctx.content_rect().width() - 48.0).max(0.0)));
        ui.heading("フォルダの背景色の確認");
        ui.add_space(8.0);
        for &dark in themes {
            let theme = if dark { "Dark" } else { "Light" };
            let ratio = crate::folder_cell_background::display_text_contrast(
                colors.min_text_contrast(dark),
            );
            ui.colored_label(ui.visuals().warn_fg_color, format!(
                "{theme} の色は文字とのコントラスト比が {ratio} (4.5:1 未満) です。検索結果のフォルダの場所や件数が読みにくくなることがあります。"
            ));
        }
        ui.label("この色で設定しますか？");
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            reselect = ui.button("色を選び直す").clicked();
            apply = ui.button("この色で設定").clicked();
        });
    });
    if apply {
        Some(true)
    } else if reselect || response.should_close() {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod child_backdrop_tests {
    use super::*;
    use crate::ui_dialogs::modal_backdrop::test_support::{
        assert_opaque, check_child, click_at, painted_rects, window_layer,
    };
    use egui_kittest::kittest::Queryable;

    #[test]
    fn transfer_child_request_discards_held_parent_ok_release() {
        for action in [
            transfer::PreferencesTransferAction::Export,
            transfer::PreferencesTransferAction::Import,
        ] {
            crate::ui_dialogs::modal_backdrop::test_support::check_held_parent_ok_release_after_child_request(
                move |app| {
                    app.show_settings_restore = true;
                    app.start_preferences_transfer(action);
                },
                |app, ctx| app.show_preferences_transfer_dialog(ctx),
                |app| app.preferences_transfer_dialog_open(),
            );
        }
    }

    fn check_backdrop_cancels_only_child(
        page: PreferencesPage,
        modal_id: &str,
        open_child: impl Fn(&mut PreferencesState),
        child_open: impl Fn(&PreferencesState) -> bool,
    ) {
        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            // A backdrop click dismisses these children. Use a fresh fixture
            // for each target, so every click starts with the modal open.
            for label in ["  OK  ", "キャンセル", "全体設定"] {
                let mut app = crate::app::setup_app_for_test();
                app.open_preferences_request(PreferencesOpenRequest { page, anchor: None });
                // Opening only queues the page request. Build the same draft
                // as the first draw before injecting a child into that draft.
                app.ensure_preferences_state_for_test();
                let live = app.settings.preferences_snapshot();
                let draft = {
                    let state = app.pref_state.as_mut().unwrap();
                    // A leaked parent OK would publish this unrelated edit.
                    state.settings.thumb_show_type_icon = !live.thumb_show_type_icon;
                    open_child(state);
                    state.settings.preferences_snapshot()
                };
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(move |ctx| {
                        crate::ui_fonts::configure_fonts(ctx);
                        crate::ime_focus::install_ime_input_policy(ctx);
                        crate::os_theme::apply_resolved(ctx, theme);
                    })
                    .with_size(egui::vec2(2400.0, 1600.0))
                    .build_ui_state(
                        |ui, app| {
                            app.update_ime_state(ui.ctx());
                            app.show_preferences_dialog(ui.ctx());
                        },
                        app,
                    );
                harness.run_steps(20);
                let parent = window_layer("環境設定");
                let modal = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(modal_id));
                assert!(child_open(harness.state().pref_state.as_ref().unwrap()));
                assert_eq!(harness.ctx.memory(|m| m.top_modal_layer()), Some(modal));
                assert!(!harness.ctx.memory(|m| m.allows_interaction(parent)));
                assert_opaque(&harness, parent);
                let color = egui::Modal::new(modal.id).backdrop_color;
                assert!(
                    painted_rects(harness.output())
                        .iter()
                        .any(|r| r.rect == harness.ctx.content_rect() && r.fill == color)
                );
                let target = harness.get_by_label(label).rect().center();
                let child_rect = harness.ctx.memory(|m| m.area_rect(modal.id)).unwrap();
                assert!(
                    !child_rect.contains(target),
                    "parent target must be exposed: {label}"
                );

                click_at(&mut harness, target);
                harness.run_steps(4);
                assert!(
                    harness.state().show_preferences,
                    "parent close leaked: {label}"
                );
                assert!(
                    !harness.state().show_preferences_discard_confirm,
                    "parent cancel leaked: {label}"
                );
                assert!(
                    settings_equal_for_close_prompt(&harness.state().settings, &live),
                    "parent apply leaked: {label}"
                );
                let state = harness.state().pref_state.as_ref().unwrap();
                assert!(
                    !child_open(state),
                    "backdrop must cancel the child: {label}"
                );
                // Folder-background cancellation returns to Thumbnail. Starting
                // there distinguishes that existing transition from a leaked
                // click on the General tree entry.
                assert_eq!(state.selected, page, "parent tree click leaked: {label}");
                assert!(
                    settings_equal_for_close_prompt(&state.settings, &draft),
                    "draft changed: {label}"
                );
                assert!(harness.ctx.memory(|m| m.top_modal_layer()).is_none());
                assert!(harness.ctx.memory(|m| m.allows_interaction(parent)));
                assert_opaque(&harness, parent);

                // Positive control: the same parent tree target now works.
                let tree = harness.get_by_label("全体設定").rect().center();
                click_at(&mut harness, tree);
                assert_eq!(
                    harness.state().pref_state.as_ref().unwrap().selected,
                    PreferencesPage::General
                );
                // The dirty draft must still cause the normal parent Cancel
                // confirmation, rather than having been closed by the child click.
                let cancel = harness.get_by_label("キャンセル").rect().center();
                click_at(&mut harness, cancel);
                harness.run_steps(4);
                assert!(harness.state().show_preferences_discard_confirm);
                assert!(settings_equal_for_close_prompt(
                    &harness.state().settings,
                    &live
                ));
            }
        }
    }

    #[test]
    fn script_backdrop_cancels_child_without_applying_closing_or_editing_preferences() {
        for confirmation in [
            operation_script::Confirmation::Enable,
            operation_script::Confirmation::Reset,
        ] {
            check_backdrop_cancels_only_child(
                PreferencesPage::Startup,
                "operation_script_confirmation",
                |state| state.operation_script_confirmation = Some(confirmation),
                |state| state.operation_script_confirmation.is_some(),
            );
        }
    }

    #[test]
    fn folder_background_backdrop_cancels_child_without_applying_closing_or_editing_preferences() {
        check_backdrop_cancels_only_child(
            PreferencesPage::Thumbnail,
            "folder_background_confirm",
            |state| {
                state.settings.folder_cell_background.enabled = true;
                state.settings.folder_cell_background.light = [255, 230, 140];
                state.folder_background_confirmation = Some(vec![false]);
            },
            |state| state.folder_background_confirmation.is_some(),
        );
    }

    #[test]
    fn transfer_modal_keeps_both_parents_opaque_and_blocks_pointer_until_cancel() {
        for action in [
            transfer::PreferencesTransferAction::Export,
            transfer::PreferencesTransferAction::Import,
        ] {
            check_child(
                move |app| {
                    app.show_settings_restore = true;
                    app.start_preferences_transfer(action);
                },
                |app, ctx| app.show_settings_restore_dialog(ctx),
                |app| app.preferences_transfer_dialog_open(),
                egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::unique("preferences_transfer_dialog"),
                ),
                egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::unique("preferences_transfer_dialog"),
                ),
                "キャンセル",
                true,
            );
        }
    }

    #[test]
    fn modal_parents_must_not_disable_the_window_frame() {
        // Restrict inspection to the two production Window builder chains.
        for (source, title) in [
            (include_str!("preferences.rs"), "環境設定"),
            (include_str!("settings_restore.rs"), "設定の復元"),
        ] {
            let start = source
                .find(&format!("egui::Window::new(\"{title}\")"))
                .unwrap();
            let builder = &source[start..];
            let end = builder.find(".show(ctx,").unwrap();
            assert!(
                !builder[..end].contains(".enabled("),
                "{title} must keep an opaque frame"
            );
        }
    }
}

#[cfg(windows)]
pub enum Vst3ScanMessage {
    Progress {
        done: usize,
        total: usize,
        path: String,
    },
    Finished(Result<Vec<crate::video::dsp::DiscoveredPlugin>, String>),
}

// ── ページ列挙 ──────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PreferencesPage {
    General,
    Font,
    Startup,
    ExternalTools,
    ExplorerIntegration,
    Thumbnail,
    Slideshow,
    Capture,
    ClipboardCapture,
    BrowserIntegration,
    BakeStage,
    /// 静止画・動画で共用する Creative 3D LUT (.cube) の登録
    CreativeLut,
    MenuLayout,
    ContextMenuLayout,
    Parallelism,
    Prefetch,
    GpuMemory,
    /// AI 推論バックエンド (DirectML / TensorRT) の選択と TRT pack 管理
    AiBackend,
    AiCaption,
    AiTagging,
    DepthAddon,
    MangaAddon,
    SanaColorizeAddon,
    Cache,
    Folder,
    /// v1.7.0: 製本（本棚の保存先ルート）
    Book,
    DuplicateFiles,
    FileTypeVisibility,
    ExifDisplay,
    SpreadMode,
    /// 履歴と復元 (閲覧履歴、読書/再生位置の復元)
    PlaybackResume,
    SusiePlugins,
    RawDevelop,
    /// v0.8.0: 検索インデックスの速度プロファイル
    IndexerSpeed,
    /// v0.9: タスクトレイ常駐 / 常駐中 pause 設定
    TrayResidency,
    /// v0.8.1: レーティング XMP 書き込み設定
    Rating,
    /// 起動時 / 定期的なバージョン更新確認
    UpdateCheck,
    /// 動画再生 (HW デコード等)
    Video,
    /// VST3 プラグイン設定 (= 有効化 + チェーン編集)
    Vst3,
    /// 編集用追加パック (オノマトペ向けフォント + 被写体分離モデル) の管理
    EditingAddon,
    OperationScript,
    /// 開発者 / 診断 (ログ zip 書き出し・性能ログ)
    Developer,
}

/// 環境設定を「どこを開くか」まで含めて要求する。
///
/// ページだけを指す場合と、ページ内の特定項目まで指す場合がある。呼び出し側が
/// `PreferencesPage` と anchor を別々に持つと、ページを移した項目への導線が黙って
/// 別ページへ着地する。要求を 1 つの値にまとめ、対応表は下の定数だけが持つ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PreferencesOpenRequest {
    pub(crate) page: PreferencesPage,
    /// 検索索引の anchor。指定するとその項目までスクロールし、一時的に強調する。
    /// ページ全体が答えになる導線 (同名ファイル設定など) では `None` にする。
    pub(crate) anchor: Option<&'static str>,
}

impl PreferencesOpenRequest {
    pub(crate) const fn page(page: PreferencesPage) -> Self {
        Self { page, anchor: None }
    }

    const fn anchored(page: PreferencesPage, anchor: &'static str) -> Self {
        Self {
            page,
            anchor: Some(anchor),
        }
    }

    /// 同名ファイル処理。ページ内の 4 項目すべてが同名の設定なので、先頭へ寄せずに
    /// ページごと開く。
    pub(crate) const DUPLICATE_FILES: Self = Self::page(PreferencesPage::DuplicateFiles);
    pub(crate) const FILE_TYPE_VISIBILITY: Self = Self::page(PreferencesPage::FileTypeVisibility);

    /// 変換対象書庫の扱い。キャッシュページの下の方にあり、ページを開いただけでは
    /// 画面に入らない (2026-09-05 利用者報告) ので anchor まで指定する。
    pub(crate) const ARCHIVE_HANDLING: Self =
        Self::anchored(PreferencesPage::Cache, "cache/archive-handling");

    pub(crate) const EPUB_HANDLING: Self =
        Self::anchored(PreferencesPage::Cache, "cache/epub-handling");

    /// 隠しファイル・フォルダの表示。
    pub(crate) const HIDDEN_FILES: Self =
        Self::anchored(PreferencesPage::Folder, "folder/hidden-files");
}

/// App owns the last rendered page position, independently of the settings draft.
/// Search result lists do not replace this position. Nothing here is persisted.
#[derive(Clone, Debug)]
pub(crate) struct PreferencesViewPosition {
    page: PreferencesPage,
    scroll_y: f32,
    in_page: Option<PreferencesInPageView>,
}

impl Default for PreferencesViewPosition {
    fn default() -> Self {
        Self {
            page: PreferencesPage::General,
            scroll_y: 0.0,
            in_page: None,
        }
    }
}

/// Only navigation and presentation choices belong here, never settings drafts,
/// editor buffers, pending actions, worker state or search navigation requests.
#[derive(Clone, Debug)]
struct PreferencesInPageView {
    expanded: HashSet<&'static str>,
    external_tools: Option<PreferencesExternalToolsView>,
    ui_font_filter: String,
    duplicate_priority_scroll_y: f32,
    context_menu_preview_scenario: crate::context_menu_model::ContextMenuPreviewScenario,
    menu_expanded: HashMap<crate::keymap::TopMenuId, bool>,
    context_menu_expanded: HashMap<crate::context_menu_model::ContextMenuParentId, bool>,
    exif_collapsed_groups: HashSet<crate::exif_reader::TagGroup>,
    vst3_filter: String,
    vst3_picker_scroll_y: f32,
    #[cfg(windows)]
    vst3_show_unusable: bool,
}

#[derive(Clone, Debug)]
struct PreferencesExternalToolsView {
    selected: Option<crate::external_tool::ExternalToolId>,
    association_ext: String,
}

impl PreferencesInPageView {
    fn capture(
        state: &PreferencesState,
        previous: Option<&Self>,
        rendered_page: Option<PreferencesPage>,
    ) -> Self {
        Self {
            expanded: state.expanded.clone(),
            // Preserve context-derived defaults until this page was shown.
            external_tools: if rendered_page == Some(PreferencesPage::ExternalTools) {
                Some(PreferencesExternalToolsView {
                    selected: state.external_tool_selected,
                    association_ext: state.external_tool_association_ext.clone(),
                })
            } else {
                previous.and_then(|view| view.external_tools.clone())
            },
            ui_font_filter: state.ui_font_filter.clone(),
            duplicate_priority_scroll_y: state.duplicate_priority_scroll_y,
            context_menu_preview_scenario: state.context_menu_preview_scenario,
            menu_expanded: state.menu_expanded.clone(),
            context_menu_expanded: state.context_menu_expanded.clone(),
            exif_collapsed_groups: state.exif_collapsed_groups.clone(),
            vst3_filter: state.vst3_filter.clone(),
            vst3_picker_scroll_y: state.vst3_picker_scroll_y,
            #[cfg(windows)]
            vst3_show_unusable: state.vst3_show_unusable,
        }
    }

    fn restore(&self, state: &mut PreferencesState) {
        state.expanded.clone_from(&self.expanded);
        // A canceled addition or a removed tool must not restore a stale ID or
        // its editor buffers. Keep from_settings' default if the ID disappeared.
        if let Some(view) = &self.external_tools {
            if let Some(id) = view.selected
                && state
                    .settings
                    .external_tools
                    .iter()
                    .any(|tool| tool.id == id)
            {
                state.select_external_tool(Some(id));
            }
            if pages::association_extension_is_known(&view.association_ext) {
                state
                    .external_tool_association_ext
                    .clone_from(&view.association_ext);
            }
        }
        state.ui_font_filter.clone_from(&self.ui_font_filter);
        state.duplicate_priority_scroll_y = self.duplicate_priority_scroll_y;
        state.context_menu_preview_scenario = self.context_menu_preview_scenario;
        state.menu_expanded.clone_from(&self.menu_expanded);
        state
            .context_menu_expanded
            .clone_from(&self.context_menu_expanded);
        state
            .exif_collapsed_groups
            .clone_from(&self.exif_collapsed_groups);
        state.vst3_filter.clone_from(&self.vst3_filter);
        state.vst3_picker_scroll_y = self.vst3_picker_scroll_y;
        #[cfg(windows)]
        {
            state.vst3_show_unusable = self.vst3_show_unusable;
        }
    }
}

impl PreferencesPage {
    #[cfg(test)]
    const ALL: &'static [Self] = &[
        Self::General,
        Self::Font,
        Self::Startup,
        Self::ExternalTools,
        Self::ExplorerIntegration,
        Self::Thumbnail,
        Self::Slideshow,
        Self::Capture,
        Self::ClipboardCapture,
        Self::BrowserIntegration,
        Self::BakeStage,
        Self::CreativeLut,
        Self::MenuLayout,
        Self::ContextMenuLayout,
        Self::Parallelism,
        Self::Prefetch,
        Self::GpuMemory,
        Self::AiBackend,
        Self::AiCaption,
        Self::AiTagging,
        Self::DepthAddon,
        Self::MangaAddon,
        Self::SanaColorizeAddon,
        Self::Cache,
        Self::Folder,
        Self::Book,
        Self::DuplicateFiles,
        Self::FileTypeVisibility,
        Self::ExifDisplay,
        Self::SpreadMode,
        Self::PlaybackResume,
        Self::SusiePlugins,
        Self::RawDevelop,
        Self::IndexerSpeed,
        Self::TrayResidency,
        Self::Rating,
        Self::UpdateCheck,
        Self::Video,
        Self::Vst3,
        Self::EditingAddon,
        Self::OperationScript,
        Self::Developer,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::General => "全体設定",
            Self::Font => "フォント",
            Self::Startup => "起動時の動作",
            Self::ExternalTools => "外部ツール",
            Self::ExplorerIntegration => "エクスプローラ連携",
            Self::Thumbnail => "サムネイル",
            Self::Slideshow => "スライドショー",
            Self::Capture => "キャプチャ保存",
            Self::ClipboardCapture => "クリップボード取り込み",
            Self::BrowserIntegration => "ブラウザ連携",
            Self::BakeStage => "書き出しの焼き込み",
            Self::CreativeLut => "LUT",
            Self::MenuLayout => "通常メニュー",
            Self::ContextMenuLayout => "右クリックメニュー",
            Self::Parallelism => "並列読み込み",
            Self::Prefetch => "先読み",
            Self::GpuMemory => "GPUメモリ",
            Self::AiBackend => "AI バックエンド",
            Self::AiCaption => "AI 説明文",
            Self::AiTagging => "AI タグ付け",
            Self::DepthAddon => "3D 写真の追加モデル",
            Self::MangaAddon => "白黒漫画モデル",
            Self::SanaColorizeAddon => "AI 着色モデル",
            Self::Cache => "キャッシュ",
            Self::Folder => "フォルダ・ファイル",
            Self::Book => "製本",
            Self::DuplicateFiles => "同名ファイル",
            Self::FileTypeVisibility => "表示するファイル種類",
            Self::ExifDisplay => "EXIF表示",
            Self::SpreadMode => "閲覧表示",
            Self::PlaybackResume => "履歴と復元",
            Self::SusiePlugins => "Susie プラグイン",
            Self::RawDevelop => "RAW 現像",
            Self::IndexerSpeed => "検索インデックス",
            Self::TrayResidency => "タスクトレイ常駐",
            Self::Rating => "レーティング",
            Self::UpdateCheck => "更新確認",
            Self::Video => "動画",
            Self::Vst3 => "VST3 プラグイン",
            Self::EditingAddon => "編集用追加ファイル",
            Self::OperationScript => "操作のスクリプト",
            Self::Developer => "開発者",
        }
    }
}

pub(crate) use operation_customize::OperationCustomizeTab;

pub(super) fn operation_keyboard_context_filter_label(
    context: Option<crate::keymap::KeyContext>,
) -> &'static str {
    use crate::keymap::KeyContext;
    match context {
        None => "すべて",
        Some(KeyContext::Erase)
        | Some(KeyContext::Conceal)
        | Some(KeyContext::Crop)
        | Some(KeyContext::SnsSplit)
        | Some(KeyContext::Text)
        | Some(KeyContext::LocalAdjust) => "編集モード",
        Some(context) => context.description(),
    }
}

pub(super) fn operation_keyboard_context_filter_matches(
    filter: Option<crate::keymap::KeyContext>,
    context: crate::keymap::KeyContext,
) -> bool {
    use crate::keymap::KeyContext;
    let Some(filter) = filter else {
        return true;
    };
    if matches!(
        filter,
        KeyContext::Erase
            | KeyContext::Conceal
            | KeyContext::Crop
            | KeyContext::SnsSplit
            | KeyContext::Text
            | KeyContext::LocalAdjust
    ) {
        return matches!(
            context,
            KeyContext::Erase
                | KeyContext::Conceal
                | KeyContext::Crop
                | KeyContext::SnsSplit
                | KeyContext::Text
                | KeyContext::LocalAdjust
        );
    }
    context == filter
}

#[derive(Clone, Debug)]
pub(crate) struct OperationMouseGestureRecorder {
    pub destination: operation_customize::GestureDestination,
    pub replace_index: Option<usize>,
    pub pattern: Vec<MouseGestureDirection>,
    pub points: Vec<egui::Pos2>,
    pub recording: bool,
    pub error: Option<String>,
}

// ── ツリーカテゴリ定義 ──────────────────────────────────────────

struct TreeCategory {
    label: &'static str,
    /// カテゴリ自体がページを持つ場合の直接ページ
    page: Option<PreferencesPage>,
    /// 子ページ（空ならリーフカテゴリ）
    children: &'static [PreferencesPage],
}

const TREE: &[TreeCategory] = &[
    TreeCategory {
        label: "全体設定",
        page: Some(PreferencesPage::General),
        children: &[],
    },
    TreeCategory {
        label: "起動と連携",
        page: None,
        children: &[
            PreferencesPage::Startup,
            PreferencesPage::ExternalTools,
            PreferencesPage::ExplorerIntegration,
            PreferencesPage::ClipboardCapture,
            PreferencesPage::BrowserIntegration,
            PreferencesPage::TrayResidency,
            PreferencesPage::UpdateCheck,
        ],
    },
    TreeCategory {
        label: "表示",
        page: None,
        children: &[
            PreferencesPage::Font,
            PreferencesPage::Thumbnail,
            PreferencesPage::SpreadMode,
            PreferencesPage::Slideshow,
            PreferencesPage::Capture,
            PreferencesPage::BakeStage,
            PreferencesPage::CreativeLut,
            PreferencesPage::MenuLayout,
            PreferencesPage::ContextMenuLayout,
        ],
    },
    TreeCategory {
        label: "パフォーマンス",
        page: None,
        children: &[
            PreferencesPage::Parallelism,
            PreferencesPage::Prefetch,
            PreferencesPage::GpuMemory,
            PreferencesPage::AiBackend,
            PreferencesPage::Cache,
        ],
    },
    TreeCategory {
        label: "ライブラリ",
        page: None,
        children: &[
            PreferencesPage::Folder,
            PreferencesPage::Book,
            PreferencesPage::PlaybackResume,
            PreferencesPage::Rating,
            PreferencesPage::IndexerSpeed,
        ],
    },
    TreeCategory {
        label: "ファイル処理",
        page: None,
        children: &[
            PreferencesPage::DuplicateFiles,
            PreferencesPage::FileTypeVisibility,
            PreferencesPage::ExifDisplay,
            PreferencesPage::SusiePlugins,
            PreferencesPage::RawDevelop,
        ],
    },
    TreeCategory {
        label: "動画・音声",
        page: None,
        children: &[PreferencesPage::Video, PreferencesPage::Vst3],
    },
    TreeCategory {
        label: "拡張と診断",
        page: None,
        children: &[
            PreferencesPage::AiCaption,
            PreferencesPage::AiTagging,
            PreferencesPage::DepthAddon,
            PreferencesPage::MangaAddon,
            PreferencesPage::SanaColorizeAddon,
            PreferencesPage::EditingAddon,
            PreferencesPage::OperationScript,
            PreferencesPage::Developer,
        ],
    },
];

// ── 一時編集状態 ────────────────────────────────────────────────

enum CreativeLutTransactionState {
    Editing {
        created: HashSet<uuid::Uuid>,
        removed: HashSet<uuid::Uuid>,
    },
    Committed,
}

struct CreativeLutTransaction {
    state: CreativeLutTransactionState,
}

impl Default for CreativeLutTransaction {
    fn default() -> Self {
        Self {
            state: CreativeLutTransactionState::Editing {
                created: HashSet::new(),
                removed: HashSet::new(),
            },
        }
    }
}

impl CreativeLutTransaction {
    fn reserve_created(&mut self, id: uuid::Uuid) {
        if let CreativeLutTransactionState::Editing { created, .. } = &mut self.state {
            created.insert(id);
        }
    }

    fn forget_created(&mut self, id: uuid::Uuid) {
        if let CreativeLutTransactionState::Editing { created, .. } = &mut self.state {
            created.remove(&id);
        }
    }

    fn mark_removed(&mut self, id: uuid::Uuid) {
        if let CreativeLutTransactionState::Editing { removed, .. } = &mut self.state {
            removed.insert(id);
        }
    }

    fn commit(&mut self) {
        let CreativeLutTransactionState::Editing { removed, .. } =
            std::mem::replace(&mut self.state, CreativeLutTransactionState::Committed)
        else {
            return;
        };
        crate::creative_lut::remove_managed_creative_luts_async(removed.into_iter().collect());
    }
}

impl Drop for CreativeLutTransaction {
    fn drop(&mut self) {
        if let CreativeLutTransactionState::Editing { created, .. } = &self.state {
            crate::creative_lut::remove_managed_creative_luts_async(
                created.iter().copied().collect(),
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExternalToolAddSource {
    Executable,
    Associated,
}

#[derive(Clone, Debug)]
pub(super) enum ExternalToolPathStatus {
    Unchecked,
    Checking,
    Valid,
    Invalid,
    Error(String),
}

pub(super) struct ExternalToolHandlersPending {
    cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<Vec<crate::open_with::AppHandler>>,
}

impl Drop for ExternalToolHandlersPending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExternalToolLaunchCandidate {
    pub display_name: String,
    pub launch: crate::external_tool::ExternalToolLaunch,
    /// Windows が「おすすめ」に分類しているか。見出しを入れる位置を決めるだけ。
    pub is_recommended: bool,
}

fn external_tool_launch_candidates(
    handlers: &[crate::open_with::AppHandler],
) -> Vec<ExternalToolLaunchCandidate> {
    // Windows と同じく、おすすめを先に、その他を後に並べる。**絞り込みはしない**
    // (絞ると OS に出るアプリが mIV に出ないことになる)。
    let mut candidates: Vec<ExternalToolLaunchCandidate> = Vec::new();
    let mut handlers: Vec<&crate::open_with::AppHandler> = handlers.iter().collect();
    // `sort_by_key` は安定なので、各グループ内は列挙順のまま。
    handlers.sort_by_key(|handler| !handler.is_recommended);
    for handler in handlers {
        let launch = crate::external_tool::ExternalToolLaunch::Association {
            handler_id: handler.handler_id.clone(),
        };
        if candidates
            .iter()
            .any(|candidate| candidate.launch.same_target(&launch))
        {
            continue;
        }
        candidates.push(ExternalToolLaunchCandidate {
            display_name: handler.display_name.clone(),
            launch,
            is_recommended: handler.is_recommended,
        });
    }
    candidates
}

pub(super) struct ExternalToolPathCheckResult {
    pub tool_id: crate::external_tool::ExternalToolId,
    pub executable: Option<Result<bool, String>>,
    pub working_directory: Option<Result<bool, String>>,
}

pub(super) struct ExternalToolPathCheckPending {
    cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<ExternalToolPathCheckResult>,
}

impl Drop for ExternalToolPathCheckPending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(super) enum ClipboardCaptureFolderResult {
    Selected(Option<PathBuf>),
    Opened,
}

/// Manual-only installed AI-tagging page. No display discovery, real settings or workers.
#[doc(hidden)]
pub fn draw_auto_tag_preferences_manual_fixture(ui: &mut egui::Ui) -> egui::Rect {
    let mut state = PreferencesState::for_commit(
        &Settings::default(),
        #[cfg(windows)]
        &[],
    );
    state.tagger_view = super::tagger_addon::TaggerPreferencesView {
        status: "導入済みです".into(),
        size: "0.84 GB".into(),
        path: PathBuf::from(r"C:\data\addons\tagger"),
        can_remove: true,
        ..Default::default()
    };
    ui.scope(|ui| {
        ui.heading(PreferencesPage::AiTagging.label());
        ui.add_space(8.0);
        pages::page_ai_tagging(ui, &mut state);
    })
    .response
    .rect
}

#[doc(hidden)]
pub fn draw_browser_integration_snapshot_fixture(ui: &mut egui::Ui, scenario: &str) {
    browser_integration::snapshot(ui, scenario);
}

#[doc(hidden)]
pub fn draw_clipboard_capture_settings_snapshot_fixture(ui: &mut egui::Ui, startup_failed: bool) {
    let mut state = PreferencesState::from_settings(
        &Settings::default(),
        crate::external_tool::LaunchTarget::None,
        None,
        crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot(),
        false,
        0,
        0,
        0,
    );
    state.clipboard_capture_default_output_dir =
        Some(PathBuf::from("C:/Pictures/mimageviewer/clipboard"));
    state.clipboard_capture_startup_failed = startup_failed;
    state.selected = PreferencesPage::ClipboardCapture;
    ui.heading(state.selected.label());
    ui.add_space(8.0);
    pages::page_clipboard_capture_s1_snapshot(ui, &mut state);
}

#[doc(hidden)]
pub fn draw_clipboard_capture_settings_pending_snapshot_fixture(ui: &mut egui::Ui) {
    let mut state = PreferencesState::from_settings(
        &Settings::default(),
        crate::external_tool::LaunchTarget::None,
        None,
        crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot(),
        false,
        0,
        0,
        0,
    );
    state.clipboard_capture_default_output_dir = None;
    state.selected = PreferencesPage::ClipboardCapture;
    ui.heading(state.selected.label());
    ui.add_space(8.0);
    pages::page_clipboard_capture_s1_snapshot(ui, &mut state);
}

#[doc(hidden)]
pub fn draw_clipboard_capture_html_settings_snapshot_fixture(
    ui: &mut egui::Ui,
    startup_failed: bool,
) {
    let mut state = PreferencesState::from_settings(
        &Settings::default(),
        crate::external_tool::LaunchTarget::None,
        None,
        crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot(),
        false,
        0,
        0,
        0,
    );
    state.clipboard_capture_default_output_dir =
        Some(PathBuf::from("C:/Pictures/mimageviewer/clipboard"));
    state.clipboard_capture_startup_failed = startup_failed;
    state.selected = PreferencesPage::ClipboardCapture;
    draw_page(ui, &mut state, false);
}

/// Derived keyboard data lives only as long as its editing dialog. It is rebuilt when the
/// revision, which covers direct settings edits/imports, changes.
struct CommandKeymapCache {
    revision: u64,
    #[cfg(test)]
    source: crate::keymap::KeymapSettings,
    keymap: crate::keymap::Keymap,
    conflicts: Vec<crate::keymap::BindingConflict>,
}

/// Dialog-only command list filter; independent of persisted assignments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CommandAssignmentFilter {
    #[default]
    All,
    Assigned,
}

pub(crate) struct PreferencesState {
    /// 編集用の Settings 一時コピー
    pub settings: Settings,
    /// Display-only projection, refreshed from HqSetup before each draw.
    hq_admission: crate::hq_model_addon::Admission,
    /// One-shot command from the model picker; values remain in the OK/Cancel draft.
    hq_model_setup_requested: bool,
    pub(crate) user_models: super::user_upscale_models::ModelManagementView,
    transfer_feedback: Option<PreferencesTransferFeedback>,
    /// Only UI OK asks about themes newly painted by this immutable draft.
    folder_background_confirmation: Option<Vec<bool>>,
    operation_script_confirmation: Option<operation_script::Confirmation>,
    pub operation_script_view: operation_script::OperationScriptView,
    pub operation_script_committed_enabled: bool,
    pub operation_script_actions: operation_script::Actions,
    /// 保存済み位置と音声トラック選択を明示的にクリアした編集意図。
    video_media_memory_clear_requested: bool,
    /// この編集ダイアログを開いた時点の通常ホイール割り当て。
    ///
    /// `ring_shortcuts` の他項目は操作カスタマイズが所有するため、OK 前に live から
    /// 取り込む。同じ項目を両ダイアログで編集できるため、現在のダイアログで実際に
    /// 変更したかを区別し、未変更なら他方の新しい値を保つ編集 session の基準値。
    initial_video_normal_wheel_settings: crate::ring_shortcut::VideoNormalWheelSettings,
    /// 取り込み・AI の編集と、操作カスタマイズ側の live 更新を区別する基準値。
    initial_fullscreen_primary_click: crate::settings::FullscreenPrimaryClickMode,
    /// 操作カスタマイズ表示中の共有取り込み・初期値への復元も live を更新する。
    /// 未編集のグループを古い写しで巻き戻さないための開始時の値。
    initial_keymap: crate::keymap::KeymapSettings,
    initial_ring_shortcuts: crate::ring_shortcut::RingShortcutSettings,
    initial_gamepad_enabled: bool,
    /// 開いた後の取得完了と、この画面での明示編集を区別する基点。
    initial_ai_backend: Option<String>,
    /// 保存値の表示用投影。未保存の選択とworkerの稼働状態を混同しない。
    saved_ai_backend: crate::ai::AiBackend,
    /// 現在選択中のページ
    pub selected: PreferencesPage,
    /// 拡張子の追加欄。入力途中の値は永続設定へ混ぜない。
    pub file_type_extension_input: String,
    pub file_type_extension_error: Option<&'static str>,
    /// 右クリックメニュー設定に表示する固定の確認場面。保存対象ではない。
    pub context_menu_preview_scenario: crate::context_menu_model::ContextMenuPreviewScenario,
    pub menu_expanded: HashMap<crate::keymap::TopMenuId, bool>,
    pub context_menu_expanded: HashMap<crate::context_menu_model::ContextMenuParentId, bool>,
    /// 右ペインのスクロール状態をページ切替ごとに新しくする世代。
    /// 同じページの再描画では維持し、別ページへ移ったときだけ増やす。
    pub right_panel_scroll_generation: u64,
    /// 左ツリー上部の環境設定検索文字列。
    pub search_query: String,
    /// 右ペインを設定ページではなく検索結果一覧へ切り替える。
    pub showing_results: bool,
    /// 検索結果から遷移した直後にスクロールするページ内 anchor。
    pub pending_anchor: Option<&'static str>,
    /// 現在強調表示している anchor と表示開始時刻 (egui input time)。
    pub highlight: Option<(&'static str, f64)>,
    /// 展開中のカテゴリラベル
    pub expanded: HashSet<&'static str>,

    // ── 外部ツールページ ────────────────────────────────────────
    /// 環境設定を開いた時点の現在項目。P1 のプレビュー / 試験起動は実ファイルだけを受ける。
    external_tool_target: crate::external_tool::LaunchTarget,
    /// 関連付けアプリを列挙する対象の拡張子 (小文字、先頭 `.` なし)。
    ///
    /// 以前はメインウィンドウで選択中のファイルから採っていたが、環境設定で
    /// 出来ることが裏の一覧の選択で変わるのは他のどのページとも違う挙動で、
    /// 分かりづらいという指摘を受けた (2026-08-31)。環境設定の中だけで選ぶ。
    external_tool_association_ext: String,
    external_tool_selected: Option<crate::external_tool::ExternalToolId>,
    external_tool_editor_loaded_for: Option<crate::external_tool::ExternalToolId>,
    external_tool_executable_input: String,
    external_tool_working_directory_input: String,
    external_tool_add_source: Option<ExternalToolAddSource>,
    external_tool_candidates: Vec<ExternalToolLaunchCandidate>,
    external_tool_handlers_pending: Option<ExternalToolHandlersPending>,
    external_tool_path_check_pending: Option<ExternalToolPathCheckPending>,
    external_tool_path_check_due: Option<(
        std::time::Instant,
        crate::external_tool::ExternalToolId,
        Option<PathBuf>,
        Option<PathBuf>,
    )>,
    external_tool_executable_status: ExternalToolPathStatus,
    external_tool_working_directory_status: ExternalToolPathStatus,
    external_tool_message: Option<String>,
    external_tool_launch_requested: Option<(
        crate::external_tool::ExternalTool,
        crate::external_tool::LaunchTarget,
    )>,

    // ── UI フォント設定 ──────────────────────────────────────────
    /// システムフォント列挙結果。走査は Font ページ初回表示時に worker で開始する。
    pub ui_font_catalog: Vec<crate::ui_font_catalog::UiFontFace>,
    pub ui_font_filter: String,
    pub ui_font_catalog_rx:
        Option<std::sync::mpsc::Receiver<Result<Vec<crate::ui_font_catalog::UiFontFace>, String>>>,
    pub ui_font_catalog_started: bool,
    pub ui_font_import_rx:
        Option<std::sync::mpsc::Receiver<Result<Vec<crate::ui_font_catalog::UiFontFace>, String>>>,
    pub ui_font_message: Option<String>,
    pub ui_font_initial: crate::settings::UiFontSettings,
    pub ui_font_preview_rx:
        Option<std::sync::mpsc::Receiver<(String, Result<egui::ColorImage, String>)>>,
    pub ui_font_preview_texture: Option<egui::TextureHandle>,
    pub ui_font_preview_ready_key: Option<String>,
    pub ui_font_preview_requested_at: Option<std::time::Instant>,
    pub ui_font_preview_error: Option<String>,
    /// `.cube` の検証は UI スレッド外で行う。
    pub creative_lut_import_rx: Option<
        std::sync::mpsc::Receiver<(
            uuid::Uuid,
            Result<crate::creative_lut::CreativeLutImport, String>,
        )>,
    >,
    pub creative_lut_message: Option<String>,
    creative_lut_transaction: CreativeLutTransaction,

    // ページ固有の一時状態
    pub manual_threads: usize,
    pub capture_output_dir_input: String,
    pub clipboard_capture_output_dir_input: String,
    pub(crate) browser_output_input: String,
    pub(crate) browser_integration_view: crate::browser_integration::View,
    pub(crate) browser_integration_action: Option<crate::browser_integration::Action>,
    pub clipboard_capture_default_output_dir: Option<PathBuf>,
    clipboard_capture_folder_task:
        Option<mpsc::Receiver<Result<ClipboardCaptureFolderResult, String>>>,
    pub clipboard_capture_folder_message: Option<String>,
    pub clipboard_capture_startup_failed: bool,
    pub book_root_input: String,
    pub startup_folder_path_input: String,
    pub exif_add_tag_input: String,
    command_keymap_cache: Option<Arc<CommandKeymapCache>>,
    keyboard_tooltip_cache: Option<pages::KeyboardTooltipCache>,
    pub command_edit_error: Option<String>,
    pub command_edit_notice: Option<String>,
    pub operation_tab: OperationCustomizeTab,
    pub assignment_screens: &'static [crate::keymap::OperationScreenId],
    pub operation_edit: operation_customize::OperationEdit,
    pub operation_view: operation_customize::View,
    /// 開いている割り当て編集セッションだけが使う場所。Key target では action から導出する。
    pub operation_assignment_keyboard_context: Option<crate::keymap::KeyContext>,
    pub operation_keyboard_ctrl: bool,
    pub operation_keyboard_shift: bool,
    pub operation_keyboard_alt: bool,
    /// EXIF タグ設定で折りたたみ中のグループ。`HashSet` に入っているものが折りたたみ。
    pub exif_collapsed_groups: HashSet<crate::exif_reader::TagGroup>,
    pub duplicate_priority_scroll_y: f32,
    /// カスタム追加直後に「自動スクロールして見せる」タグ名 (1 フレームだけ持つ)。
    pub exif_scroll_to_added: Option<String>,

    // 初回に1度だけ取得するキャッシュ値
    pub auto_thread_count: usize,
    pub vram_mib: Option<u64>,

    // ── 動画ページ用の一時状態 ─────────────────────────────────
    /// `audio_normalize.db` を開けているか。開けていない場合は削除ボタンを出さない。
    pub audio_normalize_db_available: bool,
    audio_output_devices: audio_output::DeviceState,
    /// 環境設定を開いた時点 / 削除後の音量ノーマライズ測定値件数。
    pub audio_normalize_entry_count: usize,
    /// 音量ノーマライズ測定値削除の確認ダイアログ表示中フラグ。
    pub audio_normalize_clear_confirm_open: bool,
    /// 確認ダイアログで削除が確定されたことを App 側へ伝える one-shot フラグ。
    pub audio_normalize_clear_requested: bool,
    /// 直近の音量ノーマライズ測定値削除結果。
    pub audio_normalize_clear_result: Option<String>,

    // ── 履歴と復元ページ用 ─────────────────────────────────────
    /// 環境設定を開いた時点 / 削除後の ZIP/PDF 読書位置の記憶件数。
    pub book_resume_entry_count: usize,
    /// ZIP/PDF 読書位置クリアを App 側へ伝える one-shot フラグ。
    pub book_resume_clear_requested: bool,
    /// 直近の ZIP/PDF 読書位置削除結果。
    pub book_resume_clear_result: Option<String>,
    /// 環境設定を開いた時点 / 削除後の閲覧履歴の記憶件数。
    pub reading_history_entry_count: usize,
    /// 閲覧履歴クリアを App 側へ伝える one-shot フラグ。
    pub reading_history_clear_requested: bool,
    /// 直近の閲覧履歴削除結果。
    pub reading_history_clear_result: Option<String>,
    /// 検索欄の入力履歴を App 側で即時消去する one-shot。
    pub search_input_history_clear_requested: bool,
    pub search_input_history_clear_result: Option<String>,
    pub search_input_history_entry_count: usize,

    // ── サムネイルページ: お気に入り別表示状態 ──────────────────
    pub favorite_view_state_entry_count: usize,
    /// 現在地でお気に入り専用の表示状態が有効か。環境設定内の標準値案内に使う。
    pub favorite_view_state_active: bool,
    pub favorite_view_state_clear_confirm_open: bool,
    pub favorite_view_state_clear_requested: bool,
    pub favorite_view_state_clear_result: Option<String>,

    // ── エクスプローラ連携ページ用 ──────────────────────────────
    /// SendTo ショートカットの状態。ページを初めて開いた時と操作後に更新する。
    pub send_to_status: Option<Result<crate::explorer_integration::SendToShortcutStatus, String>>,
    /// SendTo 登録/削除ボタンの直近メッセージ。
    pub send_to_action_message: Option<String>,

    // ── AI バックエンド ページ用のキャッシュ ────────────────────
    /// 表示取得の起動口。UI テストでは既定で何もせず、偽の起動器だけを注入する。
    pub gpu_display_starter: fn(&egui::Context),
    /// AI 着色モデルのページ用。DirectML の選択 GPU の表示値だけを要求する (vendor / ASR の検出は起こさない)。
    pub directml_display_starter: fn(&egui::Context),
    /// 表示 worker が得た従来の primary vendor 判定 (NVIDIA なら TRT を選べる)。
    pub gpu_vendor: Option<crate::gpu_info::GpuVendor>,
    /// TRT lifecycle owner の現在の段階 (環境設定を開くときと描画時に投影)。
    pub trt_worker_phase: crate::ai::trt_worker_lifecycle::TrtWorkerPhase,
    /// 起動時にフォールバックが起きた場合の理由 (UI バナー表示用)
    pub current_runtime_fallback_reason: Option<String>,
    /// TRT pack インストール済みか
    pub trt_pack_installed: bool,
    /// TRT pack の総ディスク使用量 (MiB)
    pub trt_pack_size_mib: u64,
    /// TRT engine cache の総ディスク使用量 (MiB)
    pub trt_engine_cache_size_mib: u64,
    /// 取得・更新の要求。Appが一度消費し、更新では環境設定を開いたままにする。
    pub trt_install_requested: Option<crate::ai::tensorrt_installer::InstallOperation>,
    /// 取得成功後のサイズだけを背景で取り直す。閉じる・削除時は受信口を捨てる。
    trt_sizes_pending: Option<std::sync::mpsc::Receiver<(u64, u64)>>,
    pub trt_builtin_engines: Option<std::sync::Arc<crate::ai::tensorrt_pack::BuiltinEngineSet>>,
    /// エンジンキャッシュ削除の確認ダイアログ表示中フラグ (Codex P3-2)。
    pub trt_cache_delete_confirm_open: bool,
    /// 「TensorRT パックを削除」ボタンで実行された pack 全体削除をリクエスト。
    /// dialog 内では state 更新だけ行い、実際の retire barrier + ファイル削除は
    /// App 側で Preferences ウィンドウ closure 抜けた後に処理する
    /// (= active route / child が DLL を握ったままだと remove_dir_all が失敗するため)。
    pub uninstall_trt_pack_requested: bool,

    // ── 編集用追加パック ページ用のキャッシュ ────────────────────
    /// 編集用追加パックの導入状態 (環境設定ダイアログを開いた時点のスナップショット)。
    pub editing_addon_status: crate::editing_addon::AddonStatus,
    pub vlm_view: super::vlm_addon::VlmPreferencesView,
    pub tagger_view: super::tagger_addon::TaggerPreferencesView,
    pub tagger_download_requested: bool,
    pub tagger_remove_requested: bool,
    pub tagger_folder_requested: bool,
    pub auto_tag_dictionary_reload_requested: bool,
    pub auto_tag_dictionary_folder_requested: bool,
    pub depth_view: super::depth_addon::DepthPreferencesView,
    pub manga_view: super::mangajanai_addon::PreferencesView,
    pub manga_download_requested: bool,
    pub manga_remove_requested: bool,
    pub manga_folder_requested: bool,
    pub sana_colorize_view: super::sana_colorize_addon::PreferencesView,
    pub light_v6_colorize_view: super::sana_colorize_addon::PreferencesView,
    pub sana_colorize_download_requested:
        Option<crate::ai::sana_colorize::input::AiColorizeInputKind>,
    pub sana_colorize_remove_requested:
        Option<crate::ai::sana_colorize::input::AiColorizeInputKind>,
    pub sana_colorize_folder_requested:
        Option<crate::ai::sana_colorize::input::AiColorizeInputKind>,
    pub manga_engine_download_requested: bool,
    pub manga_engine_remove_requested: bool,
    pub manga_engine_folder_requested: bool,
    pub depth_download_requested: bool,
    pub depth_remove_requested: bool,
    pub depth_folder_requested: bool,
    pub vlm_download_requested: bool,
    pub vlm_remove_requested: bool,
    pub vlm_folder_requested: bool,
    /// 導入済み pack のディスク使用量 (MiB)。未導入なら 0。
    pub editing_addon_size_mib: u64,
    /// 導入済み pack のフォント数。
    pub editing_addon_font_count: usize,
    /// 被写体分離モデル名 (manifest 由来、表示用)。
    pub editing_addon_subject_model: String,
    /// 「ダウンロード」/「更新・再ダウンロード」ボタンが押されたか。
    /// Apply/Cancel 後に App 側で読み取って editing_addon install dialog を開く。
    pub start_editing_addon_install_requested: bool,
    /// 「削除」確認ダイアログ表示中フラグ。
    pub editing_addon_delete_confirm_open: bool,
    /// pack 削除をリクエスト。dialog closure 抜けた後に App 側で背景削除する。
    pub uninstall_editing_addon_requested: bool,
    /// インストール先フォルダを開くリクエスト。
    pub open_editing_addon_folder_requested: bool,

    // ── VST3 プラグイン編集 ────────────────────────────────────────
    /// 環境設定を開いた時点でスキャンされていた VST3 プラグイン候補のスナップショット。
    /// VST3 ページ内でスキャン / 再スキャンで更新する。Apply 後に App 側に反映する。
    #[cfg(windows)]
    pub vst3_discovered: Vec<crate::video::dsp::DiscoveredPlugin>,
    /// VST3 scan/probe worker の完了通知。bridge subprocess で bus probe するため
    /// UI thread では直接走らせない。
    #[cfg(windows)]
    pub vst3_scan_rx: Option<std::sync::mpsc::Receiver<Vst3ScanMessage>>,
    #[cfg(windows)]
    pub vst3_scan_in_progress: bool,
    #[cfg(windows)]
    pub audio_plugin_startup: std::sync::Arc<crate::effetune::startup::HostStartupGate>,
    #[cfg(windows)]
    pub vst3_scan_error: Option<String>,
    #[cfg(windows)]
    pub vst3_scan_done: usize,
    #[cfg(windows)]
    pub vst3_scan_total: usize,
    #[cfg(windows)]
    pub vst3_scan_current: String,
    /// VST3 ページ内のフィルタ文字列。
    pub vst3_filter: String,
    pub vst3_picker_scroll_y: f32,
    /// 音声入力を持たない plugin (= Instrument / MIDI FX 等) も候補一覧に表示する。
    #[cfg(windows)]
    pub vst3_show_unusable: bool,
    /// 現在 auto-bypass されているスロットのスナップショット (= 名前, latency_ms)。
    /// VST3 ページ下部の赤字警告表示用。`show_preferences_dialog` の頭で
    /// `dsp_bridge` から毎フレーム refresh される (= ON/OFF が即座に反映)。
    #[cfg(windows)]
    pub vst3_auto_bypassed: Vec<(String, f64)>,

    /// Appのexport ownerから毎フレーム投影する進捗・結果。
    pub diag_export_view: crate::diagnostics::ExportView,
    /// One-shot UI command, not worker lifecycle state.
    pub diag_export_submit: bool,
}

#[cfg(not(test))]
fn start_ai_gpu_display(ctx: &egui::Context) {
    crate::ai::runtime::directml::request_adapter_display(ctx);
    crate::ai::backend_display::request(ctx);
}

#[cfg(not(test))]
fn start_directml_display(ctx: &egui::Context) {
    crate::ai::runtime::directml::request_adapter_display(ctx);
}

#[cfg(test)]
fn start_directml_display(_ctx: &egui::Context) {}

// Rendering preferences in a headless test must never enumerate native GPUs or
// start the ASR inventory child. Probe tests exercise DisplayProbe with fakes.
#[cfg(test)]
fn start_ai_gpu_display(_ctx: &egui::Context) {}

impl PreferencesState {
    fn command_keymap(&mut self) -> Arc<CommandKeymapCache> {
        if !self.operation_view.cache.in_operation_render {
            self.refresh_operation_revision();
        }
        let revision = self.operation_revision();
        if let Some(cache) = &self.command_keymap_cache
            && cache.revision == revision
        {
            return Arc::clone(cache);
        }
        let keymap = crate::keymap::Keymap::for_assignment_preview(&self.settings.keymap);
        let conflicts = keymap.presented_binding_conflicts();
        self.operation_view.cache.rebuilds[1] += 1;
        let cache = Arc::new(CommandKeymapCache {
            revision,
            #[cfg(test)]
            source: self.settings.keymap.clone(),
            keymap,
            conflicts,
        });
        self.command_keymap_cache = Some(Arc::clone(&cache));
        cache
    }

    fn clear_video_media_memory(&mut self) {
        self.video_media_memory_clear_requested = true;
        self.settings.clear_video_media_memory();
    }
    pub(super) fn select_external_tool(
        &mut self,
        selected: Option<crate::external_tool::ExternalToolId>,
    ) {
        self.external_tool_selected = selected;
        self.external_tool_editor_loaded_for = None;
        self.external_tool_message = None;
    }

    pub(super) fn add_external_tool(&mut self, mut tool: crate::external_tool::ExternalTool) {
        tool.id = crate::external_tool::next_id(&self.settings.external_tools);
        let id = tool.id;
        self.settings.external_tools.push(tool);
        self.select_external_tool(Some(id));
    }

    pub(super) fn ensure_external_tool_editor_loaded(&mut self) {
        let Some(id) = self.external_tool_selected else {
            self.external_tool_editor_loaded_for = None;
            return;
        };
        if self.external_tool_editor_loaded_for == Some(id) {
            return;
        }
        let Some(tool) = self
            .settings
            .external_tools
            .iter()
            .find(|tool| tool.id == id)
        else {
            self.select_external_tool(None);
            return;
        };
        self.external_tool_executable_input = tool
            .launch
            .executable()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        self.external_tool_working_directory_input = tool
            .working_directory
            .as_deref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        self.external_tool_editor_loaded_for = Some(id);
        self.schedule_external_tool_path_check(std::time::Duration::ZERO);
    }

    pub(super) fn schedule_external_tool_path_check(&mut self, delay: std::time::Duration) {
        let Some(id) = self.external_tool_selected else {
            return;
        };
        let Some(tool) = self
            .settings
            .external_tools
            .iter()
            .find(|tool| tool.id == id)
        else {
            return;
        };
        self.external_tool_path_check_due = Some((
            std::time::Instant::now() + delay,
            id,
            tool.launch.executable().map(Path::to_path_buf),
            tool.launch
                .uses_process_options()
                .then(|| tool.working_directory.clone())
                .flatten(),
        ));
        self.external_tool_executable_status = if tool.launch.uses_process_options() {
            ExternalToolPathStatus::Checking
        } else {
            ExternalToolPathStatus::Unchecked
        };
        self.external_tool_working_directory_status =
            if tool.launch.uses_process_options() && tool.working_directory.is_some() {
                ExternalToolPathStatus::Checking
            } else {
                ExternalToolPathStatus::Unchecked
            };
    }

    pub(super) fn start_external_tool_handler_enumeration(&mut self, ctx: &egui::Context) {
        self.external_tool_handlers_pending = None;
        self.external_tool_candidates.clear();
        let extension = format!(".{}", self.external_tool_association_ext);

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        match std::thread::Builder::new()
            .name("external-tool-handlers".to_string())
            .spawn(move || {
                if cancel_worker.load(Ordering::Relaxed) {
                    return;
                }
                let handlers = crate::open_with::enumerate_handlers(&extension);
                if !cancel_worker.load(Ordering::Relaxed) {
                    let _ = tx.send(handlers);
                    repaint.request_repaint();
                }
            }) {
            Ok(_) => {
                self.external_tool_handlers_pending =
                    Some(ExternalToolHandlersPending { cancel, rx });
                self.external_tool_message = None;
            }
            Err(error) => {
                self.external_tool_message =
                    Some(format!("関連付けアプリの列挙を開始できません: {error}"));
            }
        }
    }

    fn start_external_tool_path_check(
        &mut self,
        tool_id: crate::external_tool::ExternalToolId,
        executable: Option<PathBuf>,
        working_directory: Option<PathBuf>,
        ctx: &egui::Context,
    ) {
        self.external_tool_path_check_pending = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        match std::thread::Builder::new()
            .name("external-tool-path-check".to_string())
            .spawn(move || {
                fn check(path: &std::path::Path, expected_file: bool) -> Result<bool, String> {
                    match std::fs::metadata(path) {
                        Ok(metadata) => Ok(if expected_file {
                            metadata.is_file()
                        } else {
                            metadata.is_dir()
                        }),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
                        Err(error) => Err(error.to_string()),
                    }
                }
                if cancel_worker.load(Ordering::Relaxed) {
                    return;
                }
                let executable = executable.as_deref().map(|path| check(path, true));
                if cancel_worker.load(Ordering::Relaxed) {
                    return;
                }
                let working_directory = working_directory.as_deref().map(|path| check(path, false));
                if !cancel_worker.load(Ordering::Relaxed) {
                    let _ = tx.send(ExternalToolPathCheckResult {
                        tool_id,
                        executable,
                        working_directory,
                    });
                    repaint.request_repaint();
                }
            }) {
            Ok(_) => {
                self.external_tool_path_check_pending =
                    Some(ExternalToolPathCheckPending { cancel, rx });
            }
            Err(error) => {
                self.external_tool_executable_status = ExternalToolPathStatus::Error(format!(
                    "パス確認 worker を開始できません: {error}"
                ));
                self.external_tool_working_directory_status =
                    self.external_tool_executable_status.clone();
            }
        }
    }

    /// The dialog owns this receiver, so changing its selected page must not defer
    /// a folder selection until after the draft is committed.
    pub(super) fn poll_clipboard_capture_folder_task(&mut self) {
        let result =
            self.clipboard_capture_folder_task
                .as_ref()
                .and_then(|rx| match rx.try_recv() {
                    Ok(result) => Some(result),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Some(Err("フォルダ操作を完了できませんでした。".into()))
                    }
                    Err(mpsc::TryRecvError::Empty) => None,
                });
        if let Some(result) = result {
            self.clipboard_capture_folder_task = None;
            match result {
                Ok(ClipboardCaptureFolderResult::Selected(Some(path))) => {
                    self.clipboard_capture_output_dir_input = path.display().to_string();
                    self.settings.clipboard_capture_output_dir = Some(path);
                }
                Ok(_) => {}
                Err(error) => self.clipboard_capture_folder_message = Some(error),
            }
        }
    }

    fn clipboard_capture_folder_apply_ready(&self) -> bool {
        self.clipboard_capture_folder_task.is_none()
    }

    pub(super) fn poll_external_tool_workers(&mut self, ctx: &egui::Context) {
        if self
            .external_tool_path_check_due
            .as_ref()
            .is_some_and(|(due, ..)| std::time::Instant::now() >= *due)
        {
            let (_, id, executable, directory) = self.external_tool_path_check_due.take().unwrap();
            self.start_external_tool_path_check(id, executable, directory, ctx);
        }

        let handlers_result = self
            .external_tool_handlers_pending
            .as_ref()
            .and_then(|pending| match pending.rx.try_recv() {
                Ok(handlers) => Some(Some(handlers)),
                Err(mpsc::TryRecvError::Disconnected) => Some(None),
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = handlers_result {
            self.external_tool_handlers_pending = None;
            match result {
                Some(handlers) => {
                    self.external_tool_candidates = external_tool_launch_candidates(&handlers);
                    if self.external_tool_candidates.is_empty() {
                        self.external_tool_message =
                            Some("関連付けアプリが見つかりませんでした".to_string());
                    }
                }
                // worker が結果を送らずに終わった経路。以前はここで黙って pending を
                // 捨てていたので、利用者からは「押しても何も起きない」に見えた
                // (2026-08-31 利用者報告)。
                None => {
                    self.external_tool_message =
                        Some("関連付けアプリを調べられませんでした".to_string());
                }
            }
        }

        let path_result = self
            .external_tool_path_check_pending
            .as_ref()
            .and_then(|pending| match pending.rx.try_recv() {
                Ok(result) => Some(Some(result)),
                Err(mpsc::TryRecvError::Disconnected) => Some(None),
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = path_result {
            self.external_tool_path_check_pending = None;
            if let Some(result) = result
                && self.external_tool_selected == Some(result.tool_id)
            {
                self.external_tool_executable_status = path_status(result.executable);
                self.external_tool_working_directory_status = path_status(result.working_directory);
            }
        }

        if self.external_tool_handlers_pending.is_some()
            || self.external_tool_path_check_pending.is_some()
            || self.external_tool_path_check_due.is_some()
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    pub(crate) fn from_settings(
        s: &Settings,
        external_tool_target: crate::external_tool::LaunchTarget,
        ai_runtime: Option<&crate::ai::runtime::AiRuntime>,
        trt_worker_snapshot: crate::ai::trt_worker_lifecycle::TrtWorkerSnapshot,
        audio_normalize_db_available: bool,
        audio_normalize_entry_count: usize,
        book_resume_entry_count: usize,
        reading_history_entry_count: usize,
    ) -> Self {
        let mut state = Self::for_commit(
            s,
            #[cfg(windows)]
            &[],
        );
        state.enrich_for_display(
            s,
            external_tool_target,
            ai_runtime,
            trt_worker_snapshot,
            audio_normalize_db_available,
            audio_normalize_entry_count,
            book_resume_entry_count,
            reading_history_entry_count,
        );
        state
    }

    /// Build the settings snapshot and commit inputs without display discovery.
    fn for_commit(
        s: &Settings,
        #[cfg(windows)] vst3_discovered: &[crate::video::dsp::DiscoveredPlugin],
    ) -> Self {
        Self {
            settings: s.preferences_snapshot(),
            hq_admission: Default::default(),
            hq_model_setup_requested: false,
            user_models: Default::default(),
            transfer_feedback: None,
            folder_background_confirmation: None,
            operation_script_confirmation: None,
            operation_script_view: Default::default(),
            operation_script_committed_enabled: false,
            operation_script_actions: Default::default(),
            video_media_memory_clear_requested: false,
            initial_video_normal_wheel_settings: s.ring_shortcuts.video_normal_wheel_settings(),
            initial_fullscreen_primary_click: s.fullscreen_primary_click,
            initial_keymap: s.keymap.clone(),
            initial_ring_shortcuts: s.ring_shortcuts.clone(),
            initial_gamepad_enabled: s.gamepad_enabled,
            initial_ai_backend: s.ai_backend.clone(),
            saved_ai_backend: s
                .ai_backend
                .as_deref()
                .and_then(crate::ai::AiBackend::from_str)
                .unwrap_or_default(),
            selected: PreferencesPage::General,
            file_type_extension_input: String::new(),
            file_type_extension_error: None,
            context_menu_preview_scenario:
                crate::context_menu_model::ContextMenuPreviewScenario::default(),
            menu_expanded: HashMap::new(),
            context_menu_expanded: HashMap::new(),
            right_panel_scroll_generation: 0,
            search_query: String::new(),
            showing_results: false,
            pending_anchor: None,
            highlight: None,
            expanded: HashSet::new(),
            external_tool_target: crate::external_tool::LaunchTarget::None,
            external_tool_association_ext: "jpg".to_owned(),
            external_tool_selected: s.external_tools.first().map(|tool| tool.id),
            external_tool_editor_loaded_for: None,
            external_tool_executable_input: String::new(),
            external_tool_working_directory_input: String::new(),
            external_tool_add_source: None,
            external_tool_candidates: Vec::new(),
            external_tool_handlers_pending: None,
            external_tool_path_check_pending: None,
            external_tool_path_check_due: None,
            external_tool_executable_status: ExternalToolPathStatus::Unchecked,
            external_tool_working_directory_status: ExternalToolPathStatus::Unchecked,
            external_tool_message: None,
            external_tool_launch_requested: None,
            ui_font_catalog: Vec::new(),
            ui_font_filter: String::new(),
            ui_font_catalog_rx: None,
            ui_font_catalog_started: false,
            ui_font_import_rx: None,
            ui_font_message: None,
            ui_font_initial: s.ui_font.clone(),
            ui_font_preview_rx: None,
            ui_font_preview_texture: None,
            ui_font_preview_ready_key: None,
            ui_font_preview_requested_at: None,
            ui_font_preview_error: None,
            creative_lut_import_rx: None,
            creative_lut_message: None,
            creative_lut_transaction: CreativeLutTransaction::default(),
            manual_threads: 1,
            capture_output_dir_input: s
                .capture_output_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            clipboard_capture_output_dir_input: s
                .clipboard_capture_output_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            browser_output_input: s
                .browser_view_output_dir
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            browser_integration_view: crate::browser_integration::View::default(),
            browser_integration_action: None,
            clipboard_capture_default_output_dir: None,
            clipboard_capture_folder_task: None,
            clipboard_capture_folder_message: None,
            clipboard_capture_startup_failed: false,
            book_root_input: s
                .book_root
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            startup_folder_path_input: s
                .startup_folder_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            exif_add_tag_input: String::new(),
            command_keymap_cache: None,
            keyboard_tooltip_cache: None,
            command_edit_error: None,
            command_edit_notice: None,
            operation_tab: OperationCustomizeTab::Commands,
            assignment_screens: crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
            operation_edit: Default::default(),
            operation_view: Default::default(),
            operation_assignment_keyboard_context: None,
            operation_keyboard_ctrl: false,
            operation_keyboard_shift: false,
            operation_keyboard_alt: false,
            exif_collapsed_groups: HashSet::new(),
            duplicate_priority_scroll_y: 0.0,
            exif_scroll_to_added: None,
            auto_thread_count: 1,
            vram_mib: None,
            audio_normalize_db_available: false,
            audio_output_devices: Default::default(),
            audio_normalize_entry_count: 0,
            audio_normalize_clear_confirm_open: false,
            audio_normalize_clear_requested: false,
            audio_normalize_clear_result: None,
            book_resume_entry_count: 0,
            book_resume_clear_requested: false,
            book_resume_clear_result: None,
            reading_history_entry_count: 0,
            reading_history_clear_requested: false,
            reading_history_clear_result: None,
            search_input_history_clear_requested: false,
            search_input_history_clear_result: None,
            search_input_history_entry_count: s.search_input_history.len(),
            favorite_view_state_entry_count: 0,
            favorite_view_state_active: s.active_favorite_view_id().is_some(),
            favorite_view_state_clear_confirm_open: false,
            favorite_view_state_clear_requested: false,
            favorite_view_state_clear_result: None,
            send_to_status: None,
            send_to_action_message: None,
            gpu_display_starter: start_ai_gpu_display,
            directml_display_starter: start_directml_display,
            gpu_vendor: None,
            trt_worker_phase: crate::ai::trt_worker_lifecycle::TrtWorkerPhase::Disabled,
            current_runtime_fallback_reason: None,
            trt_pack_installed: false,
            trt_pack_size_mib: 0,
            trt_engine_cache_size_mib: 0,
            trt_install_requested: None,
            trt_sizes_pending: None,
            trt_builtin_engines: None,
            trt_cache_delete_confirm_open: false,
            uninstall_trt_pack_requested: false,
            editing_addon_status: crate::editing_addon::AddonStatus::Missing,
            vlm_view: Default::default(),
            tagger_view: Default::default(),
            tagger_download_requested: false,
            tagger_remove_requested: false,
            tagger_folder_requested: false,
            auto_tag_dictionary_reload_requested: false,
            auto_tag_dictionary_folder_requested: false,
            depth_view: Default::default(),
            manga_view: Default::default(),
            manga_download_requested: false,
            manga_remove_requested: false,
            manga_folder_requested: false,
            sana_colorize_view: Default::default(),
            light_v6_colorize_view: Default::default(),
            sana_colorize_download_requested: None,
            sana_colorize_remove_requested: None,
            sana_colorize_folder_requested: None,
            manga_engine_download_requested: false,
            manga_engine_remove_requested: false,
            manga_engine_folder_requested: false,
            depth_download_requested: false,
            depth_remove_requested: false,
            depth_folder_requested: false,
            vlm_download_requested: false,
            vlm_remove_requested: false,
            vlm_folder_requested: false,
            editing_addon_size_mib: 0,
            editing_addon_font_count: 0,
            editing_addon_subject_model: String::new(),
            start_editing_addon_install_requested: false,
            editing_addon_delete_confirm_open: false,
            uninstall_editing_addon_requested: false,
            open_editing_addon_folder_requested: false,
            #[cfg(windows)]
            vst3_discovered: vst3_discovered.to_vec(),
            #[cfg(windows)]
            vst3_scan_rx: None,
            #[cfg(windows)]
            vst3_scan_in_progress: false,
            #[cfg(windows)]
            audio_plugin_startup: crate::effetune::startup::HostStartupGate::ready(),
            #[cfg(windows)]
            vst3_scan_error: None,
            #[cfg(windows)]
            vst3_scan_done: 0,
            #[cfg(windows)]
            vst3_scan_total: 0,
            #[cfg(windows)]
            vst3_scan_current: String::new(),
            vst3_filter: String::new(),
            vst3_picker_scroll_y: 0.0,
            #[cfg(windows)]
            vst3_show_unusable: false,
            #[cfg(windows)]
            vst3_auto_bypassed: Vec::new(),
            diag_export_view: crate::diagnostics::ExportView::Idle,
            diag_export_submit: false,
        }
    }

    fn enrich_for_display(
        &mut self,
        s: &Settings,
        external_tool_target: crate::external_tool::LaunchTarget,
        ai_runtime: Option<&crate::ai::runtime::AiRuntime>,
        trt_worker_snapshot: crate::ai::trt_worker_lifecycle::TrtWorkerSnapshot,
        audio_normalize_db_available: bool,
        audio_normalize_entry_count: usize,
        book_resume_entry_count: usize,
        reading_history_entry_count: usize,
    ) {
        #[cfg(test)]
        PREFERENCES_DISPLAY_ENRICHMENT_CALLS.with(|calls| calls.set(calls.get() + 1));

        // 開いた時点の選択があればその拡張子から始める (よくある出発点なので)。
        // 無くても既定で動くことが要件で、選択の有無で機能が消えてはいけない。
        let external_tool_association_ext = external_tool_target
            .real_file()
            .ok()
            .and_then(|path| path.extension())
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase())
            .filter(|extension| pages::association_extension_is_known(extension))
            .unwrap_or_else(|| "jpg".to_string());

        let manual_threads = match &s.parallelism {
            Parallelism::Manual(n) => *n,
            Parallelism::Auto => s.parallelism.thread_count(),
        };
        let auto_thread_count = {
            let cores = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2);
            (cores / 2).max(1)
        };

        // AI バックエンドページ用の情報を 1 回だけ取得 (環境設定ダイアログを開いた時点)
        let current_runtime_fallback_reason = if trt_worker_snapshot.is_pack_uninstalling() {
            None
        } else {
            ai_runtime.and_then(|runtime| runtime.active_backend().fallback_reason.clone())
        };
        let trt_worker_phase = trt_worker_snapshot.phase;
        let trt_pack_installed = !trt_worker_snapshot.is_pack_uninstalling()
            && crate::ai::tensorrt_pack::is_pack_installed();
        let trt_pack_size_mib = if trt_pack_installed {
            dir_size_bytes(&crate::ai::tensorrt_pack::pack_dir()) / (1024 * 1024)
        } else {
            0
        };
        let trt_engine_cache_size_mib = if trt_worker_snapshot.is_pack_uninstalling() {
            0
        } else {
            dir_size_bytes(&crate::ai::tensorrt_pack::engine_cache_dir()) / (1024 * 1024)
        };

        // 編集用追加パックの状態を 1 回だけ取得。size / フォント数 / モデル名はすべて
        // manifest 1 回読みで賄い、ディレクトリ再帰走査 (dir_size_bytes) や read_dir
        // (installed_fonts) といった UI スレッド同期 I/O を避ける (Codex P3)。
        // 表示サイズは manifest の per-file bytes 合計 (= 展開後サイズ概算)。
        let editing_addon_status = crate::editing_addon::addon_status();
        let (editing_addon_size_mib, editing_addon_font_count, editing_addon_subject_model) =
            if let crate::editing_addon::AddonStatus::Valid { version } = &editing_addon_status {
                crate::editing_addon::read_pack_manifest(version)
                    .map(|m| {
                        let size = m.total_bytes() / (1024 * 1024);
                        let fonts = m.fonts().count();
                        let model = m
                            .subject_matte_model()
                            .map(|f| f.model_id.clone().unwrap_or_else(|| f.path.clone()))
                            .unwrap_or_default();
                        (size, fonts, model)
                    })
                    .unwrap_or((0, 0, String::new()))
            } else {
                (0, 0, String::new())
            };

        self.external_tool_target = external_tool_target;
        self.external_tool_association_ext = external_tool_association_ext;
        self.manual_threads = manual_threads;
        self.auto_thread_count = auto_thread_count;
        self.clipboard_capture_default_output_dir = crate::clipboard_capture::default_destination();
        self.vram_mib = crate::gpu_info::query_vram_summary_mib();
        self.audio_normalize_db_available = audio_normalize_db_available;
        self.audio_normalize_entry_count = audio_normalize_entry_count;
        self.book_resume_entry_count = book_resume_entry_count;
        self.reading_history_entry_count = reading_history_entry_count;
        self.trt_worker_phase = trt_worker_phase;
        self.current_runtime_fallback_reason = current_runtime_fallback_reason;
        self.trt_pack_installed = trt_pack_installed;
        self.trt_pack_size_mib = trt_pack_size_mib;
        self.trt_engine_cache_size_mib = trt_engine_cache_size_mib;
        self.editing_addon_status = editing_addon_status;
        self.editing_addon_size_mib = editing_addon_size_mib;
        self.editing_addon_font_count = editing_addon_font_count;
        self.editing_addon_subject_model = editing_addon_subject_model;
    }

    pub(super) fn trt_install_succeeded(&mut self, installed: bool, live_backend: Option<&str>) {
        self.saved_ai_backend = live_backend
            .and_then(crate::ai::AiBackend::from_str)
            .unwrap_or_default();
        if installed {
            self.settings.ai_backend = resolve_dialog_edited_value(
                self.initial_ai_backend.as_deref(),
                self.settings.ai_backend.as_deref(),
                live_backend,
            )
            .map(str::to_owned);
        }
        self.trt_pack_installed = true;
        self.trt_cache_delete_confirm_open = false;
    }

    pub(super) fn ai_backend_change_pending(&self, selected: crate::ai::AiBackend) -> bool {
        selected != self.saved_ai_backend
    }

    #[cfg(test)]
    pub(crate) fn for_trt_ui_test(settings: &Settings) -> Self {
        Self::for_commit(
            settings,
            #[cfg(windows)]
            &[],
        )
    }

    /// Assemble a draft without discovery tasks; real App frames still draw every page.
    #[cfg(test)]
    pub(crate) fn for_dialog_stability(settings: &Settings, page: PreferencesPage) -> Self {
        let mut state = Self::for_trt_ui_test(settings);
        state.selected = page;
        // pages.rs:555 and audio_output.rs:93 otherwise enumerate real system resources.
        state.ui_font_catalog_started = true;
        state.ui_font_preview_ready_key = Some(ui_font_settings_key(&state.settings.ui_font));
        state.audio_output_devices =
            audio_output::DeviceList::Ready(vec![crate::video::audio_device::OutputDeviceInfo {
                id: "dialog-stability-output".into(),
                label: "検査用出力".into(),
                mix_rate: Some(48000),
                exclusive_rates: vec![44100, 48000],
                exclusive_default_rate: Some(48000),
                is_default: true,
            }])
            .into();
        state.gpu_vendor = Some(crate::gpu_info::GpuVendor::Nvidia);
        // operation_script.rs:53 otherwise opens consent before the checkbox changes.
        state.settings.operation_script_notice_confirmed = true;
        if page == PreferencesPage::BakeStage {
            // Cumulative cells start at the deepest stage: selecting Edits has
            // a deterministic changed witness in the next cell of that row.
            state.settings.bake_stage_book = crate::bake_stage::BakeStage::DisplayAdjust;
            state.settings.bake_stage_export = crate::bake_stage::BakeStage::DisplayAdjust;
            state.settings.bake_stage_export_batch = crate::bake_stage::BakeStage::DisplayAdjust;
            state.settings.bake_stage_external_tool = crate::bake_stage::BakeStage::DisplayAdjust;
            state.settings.bake_stage_clipboard = crate::bake_stage::BakeStage::DisplayAdjust;
        }
        // Explicit source-control partitions can reach dependent controls without
        // relying on a gate assigned to a different partition.
        if page == PreferencesPage::Thumbnail {
            state.settings.thumb_cover_auto_crop = true;
            state.settings.details_name_colors.enabled = true;
        }
        if page == PreferencesPage::SusiePlugins {
            // pages.rs:14532 gates the draft parallel checkbox on enabled.
            state.settings.susie_enabled = true;
        }
        if page == PreferencesPage::ContextMenuLayout {
            for &item in crate::context_menu_model::ContextMenuItemId::ALL {
                state.settings.context_menu_layout.set_visible(item, true);
            }
        }
        if page == PreferencesPage::Video {
            // audio_output.rs:222: rate exists only in exclusive mode. Synthetic
            // Ready devices above keep this draft selection free of enumeration.
            state.settings.audio_output_mode = crate::settings::AudioOutputMode::WasapiExclusive;
            // controls::for_page ends rate sampling at None, before mode radios.
            state.settings.audio_output_sample_rate = None;
            state.settings.video_speed_cycle = crate::video::clock::PLAYBACK_SPEED_CHOICES.to_vec();
            for showing in crate::video::seek_strip_layout::SEEK_STRIP_SHOWING_ORDER {
                state.settings.video_seek_strip_cycle.set(showing, true);
            }
        }
        if page == PreferencesPage::SpreadMode {
            state.settings.fullscreen_specified_scale.width.enabled = true;
            state.settings.fullscreen_specified_scale.height.enabled = true;
            // Unit samples finish at percent before their gate is disabled.
            state.settings.fullscreen_specified_scale.width.value =
                crate::settings::SpecifiedScaleAxis::PercentTenths(800);
            state.settings.fullscreen_specified_scale.height.value =
                crate::settings::SpecifiedScaleAxis::PercentTenths(800);
            state.settings.still_seek_strip_visible = true;
            // pages.rs:11923: the parent disables height. All five presets are
            // sampled, ending at Smallest so no post-gate combo return is needed.
            state.settings.still_seek_strip_height =
                crate::settings::StillSeekStripHeight::Smallest;
            state.settings.fullscreen_fit_cycle_excluded.clear();
        }
        if page == PreferencesPage::ExifDisplay {
            state.exif_collapsed_groups = crate::exif_reader::TagGroup::ordered()
                .iter()
                .copied()
                .collect();
            state.settings.exif_hidden_tags.clear();
        }
        if page == PreferencesPage::MenuLayout {
            for &top in crate::keymap::TopMenuId::ALL {
                state
                    .menu_expanded
                    .insert(top, top == crate::keymap::TopMenuId::File);
            }
        }
        #[cfg(windows)]
        if page == PreferencesPage::Vst3 {
            state.vst3_discovered = vec![crate::video::dsp::DiscoveredPlugin {
                path: PathBuf::from("dialog-stability-instrument.vst3"),
                display_name: "検査用 Instrument".into(),
                audio_input_buses: Some(0),
                audio_output_buses: Some(1),
                event_input_buses: Some(1),
                event_output_buses: Some(0),
                audio_input_channels: Some(0),
                audio_output_channels: Some(2),
                usable_audio_effect: Some(false),
                probe_error: None,
            }];
        }
        if page == PreferencesPage::ExternalTools {
            let mut tool = crate::external_tool::ExternalTool::defaults_for_viewing();
            tool.name = "検査用ツール".into();
            tool.launch = crate::external_tool::ExternalToolLaunch::Executable(PathBuf::from(
                "dialog-stability-tool.exe",
            ));
            state.external_tool_selected = Some(tool.id);
            // ensure_external_tool_editor_loaded would schedule a path-check worker.
            state.external_tool_editor_loaded_for = Some(tool.id);
            state.external_tool_executable_input = "dialog-stability-tool.exe".into();
            state.settings.external_tools = vec![tool];
        }
        state
    }

    #[cfg(test)]
    pub(crate) fn dialog_stability_group(&mut self, kind: &str, index: usize) {
        match kind {
            "exif" => {
                self.exif_collapsed_groups = crate::exif_reader::TagGroup::ordered()
                    .iter()
                    .copied()
                    .collect();
                self.settings.exif_hidden_tags.clear();
            }
            "exif-open" => {
                self.exif_collapsed_groups = crate::exif_reader::TagGroup::ordered()
                    .iter()
                    .enumerate()
                    .filter_map(|(i, group)| (i != index).then_some(*group))
                    .collect();
                self.settings.exif_hidden_tags.clear();
            }
            "menu" => {
                for (i, &top) in crate::keymap::TopMenuId::ALL.iter().enumerate() {
                    self.menu_expanded.insert(top, i == index);
                }
            }
            "context" => {
                for (i, &parent) in crate::context_menu_model::ContextMenuParentId::ALL
                    .iter()
                    .enumerate()
                {
                    self.context_menu_expanded.insert(parent, i == index);
                }
            }
            _ => panic!("unknown preferences fixture group"),
        }
    }

    #[cfg(test)]
    pub(crate) fn dialog_stability_confirmation(&mut self, name: &str) {
        match name {
            "folder_background" => self.folder_background_confirmation = Some(vec![false]),
            "script_enable" => {
                self.operation_script_confirmation = Some(operation_script::Confirmation::Enable)
            }
            "script_reset" => {
                self.operation_script_confirmation = Some(operation_script::Confirmation::Reset)
            }
            "trt_delete" => self.trt_cache_delete_confirm_open = true,
            "editing_delete" => self.editing_addon_delete_confirm_open = true,
            "audio_clear" => self.audio_normalize_clear_confirm_open = true,
            "favorite_clear" => self.favorite_view_state_clear_confirm_open = true,
            _ => panic!("unknown inert preferences confirmation"),
        }
    }

    /// 成功の通知から既存の同期表示初期化へ戻らない。UI は結果を poll するだけ。
    pub(super) fn refresh_trt_sizes(&mut self, ctx: &egui::Context) -> Result<(), String> {
        self.trt_sizes_pending = None;
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let pack_dir = crate::ai::tensorrt_pack::pack_dir();
        let engine_dir = crate::ai::tensorrt_pack::engine_cache_dir();
        let _ = std::thread::Builder::new()
            .name("trt-pack-sizes".into())
            .spawn(move || {
                let sizes = (
                    dir_size_bytes(&pack_dir) / (1024 * 1024),
                    dir_size_bytes(&engine_dir) / (1024 * 1024),
                );
                let _ = tx.send(sizes);
                ctx.request_repaint();
            })
            .map_err(|error| format!("TensorRT パックの大きさを確認できませんでした: {error}"))?;
        self.trt_sizes_pending = Some(rx);
        Ok(())
    }

    fn poll_trt_sizes(&mut self, ctx: &egui::Context) -> Option<String> {
        let rx = self.trt_sizes_pending.as_ref()?;
        match rx.try_recv() {
            Ok((pack, engines)) => {
                self.trt_pack_size_mib = pack;
                self.trt_engine_cache_size_mib = engines;
                self.trt_sizes_pending = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.trt_sizes_pending = None;
                let message = "TensorRT パックの大きさを確認できませんでした".to_owned();
                crate::logger::log(format!("[AI] {message}"));
                return Some(message);
            }
        }
        None
    }

    pub(super) fn ensure_ui_font_tasks_started(&mut self, ctx: &egui::Context) {
        if !self.ui_font_catalog_started {
            self.ui_font_catalog_started = true;
            let (tx, rx) = std::sync::mpsc::channel();
            self.ui_font_catalog_rx = Some(rx);
            let ctx = ctx.clone();
            let spawned = std::thread::Builder::new()
                .name("ui-font-catalog".to_string())
                .spawn(move || {
                    let _ = tx.send(crate::ui_font_catalog::enumerate_ui_fonts());
                    ctx.request_repaint();
                });
            if let Err(err) = spawned {
                self.ui_font_catalog_rx = None;
                self.ui_font_message = Some(format!("フォント一覧を開始できませんでした: {err}"));
            }
        }
        if self.ui_font_preview_ready_key.is_none()
            && self.ui_font_preview_rx.is_none()
            && self.ui_font_preview_requested_at.is_none()
        {
            self.ui_font_preview_requested_at = Some(
                std::time::Instant::now()
                    .checked_sub(std::time::Duration::from_millis(200))
                    .unwrap_or_else(std::time::Instant::now),
            );
        }
    }

    pub(super) fn mark_ui_font_changed(&mut self, ctx: &egui::Context) {
        self.settings.ui_font.sanitize();
        self.ui_font_preview_requested_at = Some(std::time::Instant::now());
        self.ui_font_preview_error = None;
        ctx.request_repaint_after(std::time::Duration::from_millis(160));
    }

    pub(super) fn start_ui_font_import(&mut self, path: std::path::PathBuf, ctx: &egui::Context) {
        if self.ui_font_import_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.ui_font_import_rx = Some(rx);
        self.ui_font_message = Some("フォントを取り込んでいます…".to_string());
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("ui-font-import".to_string())
            .spawn(move || {
                let _ = tx.send(crate::ui_font_catalog::import_ui_font(&path));
                ctx.request_repaint();
            });
        if let Err(err) = spawned {
            self.ui_font_import_rx = None;
            self.ui_font_message = Some(format!("フォント追加を開始できませんでした: {err}"));
        }
    }

    pub(super) fn poll_ui_font_tasks(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.ui_font_catalog_rx.as_ref()
            && let Ok(result) = rx.try_recv()
        {
            self.ui_font_catalog_rx = None;
            match result {
                Ok(faces) => {
                    self.ui_font_catalog = faces;
                    if matches!(
                        self.settings.ui_font.selection,
                        crate::settings::UiFontSelection::Face { .. }
                    ) {
                        let canonical = self
                            .ui_font_catalog
                            .iter()
                            .find(|face| {
                                face.selection
                                    .same_source_face(&self.settings.ui_font.selection)
                            })
                            .map(|face| face.selection.clone());
                        if let Some(canonical) = canonical {
                            // ラベル改善前の保存値でも path + face index が同じなら有効。
                            // 説明用ラベルだけを更新し、フォント再構築や未保存扱いにはしない。
                            if canonical != self.settings.ui_font.selection {
                                self.settings.ui_font.selection = canonical.clone();
                                if canonical.same_source_face(&self.ui_font_initial.selection) {
                                    self.ui_font_initial.selection = canonical;
                                }
                            }
                        } else {
                            self.settings.ui_font.selection =
                                crate::settings::UiFontSelection::Default;
                            self.settings.ui_font.vertical_adjust = 0.0;
                            self.ui_font_message = Some(
                                "保存されていたフォントは日本語の通常書体として利用できないため、既定へ戻しました。"
                                    .to_string(),
                            );
                            self.mark_ui_font_changed(ctx);
                        }
                    }
                }
                Err(err) => self.ui_font_message = Some(err),
            }
        }

        if let Some(rx) = self.ui_font_import_rx.as_ref()
            && let Ok(result) = rx.try_recv()
        {
            self.ui_font_import_rx = None;
            match result {
                Ok(mut faces) => {
                    if let Some(first) = faces.first() {
                        self.settings.ui_font.selection = first.selection.clone();
                        self.settings.ui_font.vertical_adjust = 0.0;
                    }
                    for face in faces.drain(..) {
                        let exists = self
                            .ui_font_catalog
                            .iter()
                            .any(|existing| existing.selection.same_source_face(&face.selection));
                        if !exists {
                            self.ui_font_catalog.push(face);
                        }
                    }
                    crate::ui_font_catalog::sort_ui_font_faces(&mut self.ui_font_catalog);
                    self.ui_font_message = Some("フォントを追加しました。".to_string());
                    self.mark_ui_font_changed(ctx);
                }
                Err(err) => self.ui_font_message = Some(err),
            }
        }

        if let Some(rx) = self.ui_font_preview_rx.as_ref()
            && let Ok((key, result)) = rx.try_recv()
        {
            self.ui_font_preview_rx = None;
            if key == ui_font_settings_key(&self.settings.ui_font) {
                match result {
                    Ok(image) => {
                        self.ui_font_preview_texture = Some(ctx.load_texture(
                            "ui-font-preview",
                            image,
                            egui::TextureOptions::LINEAR,
                        ));
                        self.ui_font_preview_ready_key = Some(key);
                        self.ui_font_preview_error = None;
                    }
                    Err(err) => {
                        self.ui_font_preview_ready_key = None;
                        self.ui_font_preview_error = Some(err);
                    }
                }
            }
        }

        let current_key = ui_font_settings_key(&self.settings.ui_font);
        let needs_preview = self.ui_font_preview_ready_key.as_deref() != Some(&current_key);
        let debounce_elapsed = self
            .ui_font_preview_requested_at
            .is_some_and(|at| at.elapsed() >= std::time::Duration::from_millis(150));
        if needs_preview && debounce_elapsed && self.ui_font_preview_rx.is_none() {
            self.ui_font_preview_requested_at = None;
            let settings = self.settings.ui_font.clone();
            let key = current_key;
            let (tx, rx) = std::sync::mpsc::channel();
            self.ui_font_preview_rx = Some(rx);
            let ctx = ctx.clone();
            let spawned = std::thread::Builder::new()
                .name("ui-font-preview".to_string())
                .spawn(move || {
                    let result = crate::ui_font_catalog::render_preview(&settings);
                    if result.is_ok() {
                        crate::ui_fonts::prepare_fonts(&settings);
                    }
                    let _ = tx.send((key, result));
                    ctx.request_repaint();
                });
            if let Err(err) = spawned {
                self.ui_font_preview_rx = None;
                self.ui_font_preview_error =
                    Some(format!("フォントの準備を開始できませんでした: {err}"));
            }
        }
    }

    pub(super) fn ui_font_apply_ready(&self) -> bool {
        if self.settings.ui_font == self.ui_font_initial {
            return true;
        }
        self.ui_font_preview_error.is_none()
            && self.ui_font_preview_ready_key.as_deref()
                == Some(ui_font_settings_key(&self.settings.ui_font).as_str())
    }

    pub(super) fn start_creative_lut_import(
        &mut self,
        path: std::path::PathBuf,
        ctx: &egui::Context,
    ) {
        if self.creative_lut_import_rx.is_some() {
            return;
        }
        if self
            .settings
            .creative_luts
            .iter()
            .any(|entry| !entry.is_builtin() && entry.path == path)
        {
            self.creative_lut_message =
                Some("このLUTファイルはすでに登録されています。".to_string());
            return;
        }

        let id = uuid::Uuid::new_v4();
        let (tx, rx) = std::sync::mpsc::channel();
        self.creative_lut_import_rx = Some(rx);
        self.creative_lut_transaction.reserve_created(id);
        self.creative_lut_message = Some("LUTを確認してアプリ内へコピーしています…".to_string());
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("creative-lut-import".to_string())
            .spawn(move || {
                let result = crate::creative_lut::import_managed_cube_file(&path, id);
                if let Err(error) = tx.send((id, result))
                    && error.0.1.is_ok()
                {
                    let _ = crate::creative_lut::remove_managed_creative_lut(id);
                }
                repaint.request_repaint();
            });
        if let Err(error) = spawned {
            self.creative_lut_import_rx = None;
            self.creative_lut_transaction.forget_created(id);
            self.creative_lut_message = Some(format!("LUTの確認を開始できませんでした: {error}"));
        }
    }

    pub(super) fn poll_creative_lut_import(&mut self) {
        let Some(rx) = self.creative_lut_import_rx.as_ref() else {
            return;
        };
        let Ok(result) = rx.try_recv() else {
            return;
        };
        self.creative_lut_import_rx = None;
        let (reserved_id, result) = result;
        match result {
            Ok(import) => {
                if self
                    .settings
                    .creative_luts
                    .iter()
                    .any(|entry| !entry.is_builtin() && entry.path == import.entry.path)
                {
                    self.creative_lut_transaction.mark_removed(import.entry.id);
                    self.creative_lut_message =
                        Some("このLUTファイルはすでに登録されています。".to_string());
                } else {
                    let name = import.entry.name.clone();
                    self.settings.creative_luts.push(import.entry);
                    self.creative_lut_message =
                        Some(format!("「{name}」をアプリ内へコピーして追加しました。"));
                }
            }
            Err(error) => {
                // import_managed_cube_file は書き込み失敗時に部分ファイルを除去する。
                // 予約 ID は transaction の cancel cleanup 対象から外してよい。
                self.creative_lut_transaction.forget_created(reserved_id);
                self.creative_lut_message = Some(error);
            }
        }
    }

    pub(super) fn remove_creative_lut(&mut self, index: usize) -> Option<String> {
        let removed = self.settings.creative_luts.get(index)?;
        if removed.is_builtin() {
            return None;
        }
        let removed = self.settings.creative_luts.remove(index);
        self.creative_lut_transaction.mark_removed(removed.id);
        if self.settings.video_adjustments.creative_lut.id == Some(removed.id) {
            self.settings.video_adjustments.creative_lut.id = None;
        }
        Some(removed.name)
    }
}

fn path_status(result: Option<Result<bool, String>>) -> ExternalToolPathStatus {
    match result {
        None => ExternalToolPathStatus::Unchecked,
        Some(Ok(true)) => ExternalToolPathStatus::Valid,
        Some(Ok(false)) => ExternalToolPathStatus::Invalid,
        Some(Err(error)) => ExternalToolPathStatus::Error(error),
    }
}

fn ui_font_settings_key(settings: &crate::settings::UiFontSettings) -> String {
    serde_json::to_string(settings).unwrap_or_else(|_| format!("{settings:?}"))
}

/// Any AI size-limit change, including the manga-only limit, takes the existing
/// broad reset (`apply_ai_size_limit_change`). Displayed composites are adopted by
/// page identity for interim display, so a key change alone would not rebuild them
/// (1.969 review). Settings changes are rare; recomputing is the simpler contract.
fn preferences_ai_size_limits(settings: &Settings) -> [crate::ai::upscale::AiProcessSizeLimit; 3] {
    [
        settings.ai_upscale_limit(),
        settings.ai_denoise_limit(),
        settings.manga_upscale_size_limit,
    ]
}

/// Compare the settings that select a book target, change its editing/reading
/// policy, or are captured by book_page_source / book_baked_edit_snapshot.
/// Appearance and unrelated output preferences do not end append Undo.
fn preferences_change_book_append_write_settings(live: &Settings, edited: &Settings) -> bool {
    live.books_root_path() != edited.books_root_path()
        || live.active_book_name_or_default() != edited.active_book_name_or_default()
        || live.capture_format != edited.capture_format
        || live.bake_stage_book != edited.bake_stage_book
        || live.raw_brightness != edited.raw_brightness
        || live.global_preset != edited.global_preset
        || crate::conceal::ConcealPreset::from_settings(live)
            != crate::conceal::ConcealPreset::from_settings(edited)
        || live.erase_inpaint_mono_tolerance != edited.erase_inpaint_mono_tolerance
        || live.ai_feature_mode != edited.ai_feature_mode
        || live.upscale_select_slots != edited.upscale_select_slots
        || live.ai_upscale_limit() != edited.ai_upscale_limit()
        || live.ai_denoise_limit() != edited.ai_denoise_limit()
        || live.manga_upscale_size_limit != edited.manga_upscale_size_limit
        || ((live.bake_stage_book.includes_display_adjust()
            || edited.bake_stage_book.includes_display_adjust())
            && live.creative_luts != edited.creative_luts)
        || (
            live.default_spread_mode,
            live.default_reading_flow,
            live.default_reading_direction,
            live.follow_document_reading_direction,
            live.final_cover_spread_enabled,
            live.auto_view_trim_default_enabled,
            live.singleton_spread_first_enabled,
            live.singleton_spread_last_enabled,
            live.page_after_cover_alone_enabled,
            live.last_page_alone_enabled,
            live.remember_spread_shift_per_book,
        ) != (
            edited.default_spread_mode,
            edited.default_reading_flow,
            edited.default_reading_direction,
            edited.follow_document_reading_direction,
            edited.final_cover_spread_enabled,
            edited.auto_view_trim_default_enabled,
            edited.singleton_spread_first_enabled,
            edited.singleton_spread_last_enabled,
            edited.page_after_cover_alone_enabled,
            edited.last_page_alone_enabled,
            edited.remember_spread_shift_per_book,
        )
}

fn advance_preferences_scroll_generation(
    previous: PreferencesPage,
    current: PreferencesPage,
    generation: &mut u64,
) {
    if previous != current {
        *generation = generation.wrapping_add(1);
    }
}

const PREFERENCE_HIGHLIGHT_SECS: f64 = 2.5;

/// ページ内の検索対象コントロールへ anchor を付ける。
/// ui.scope の既存レイアウトをそのまま使い、余白や折り返し幅は追加しない。
pub(super) fn anchored<R>(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    anchor: &'static str,
    add: impl FnOnce(&mut egui::Ui, &mut PreferencesState) -> R,
) -> R {
    let response = ui.scope(|ui| add(ui, state));
    let rect = response.response.rect;

    if state.pending_anchor == Some(anchor) {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
        state.pending_anchor = None;
        state.highlight = Some((anchor, ui.ctx().input(|input| input.time)));
    }

    if let Some((highlighted, started_at)) = state.highlight
        && highlighted == anchor
    {
        let now = ui.ctx().input(|input| input.time);
        if now - started_at <= PREFERENCE_HIGHLIGHT_SECS {
            ui.painter().rect_stroke(
                rect.expand(2.0),
                4.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Outside,
            );
            ui.ctx().request_repaint();
        } else {
            state.highlight = None;
        }
    }

    response.inner
}

fn preference_category(page: PreferencesPage) -> (&'static str, usize, usize) {
    for (category_index, category) in TREE.iter().enumerate() {
        if category.page == Some(page) {
            return (category.label, category_index, 0);
        }
        for (page_index, candidate) in category.children.iter().enumerate() {
            if *candidate == page {
                return (category.label, category_index, page_index);
            }
        }
    }
    unreachable!("every PreferencesPage must be present in TREE")
}

fn select_preference_search_result(state: &mut PreferencesState, entry: &PrefSearchEntry) {
    state.selected = entry.page;
    state.right_panel_scroll_generation = state.right_panel_scroll_generation.wrapping_add(1);
    state.pending_anchor = Some(entry.anchor);
    state.highlight = None;
    state.showing_results = false;
    let (category, _, _) = preference_category(entry.page);
    if TREE
        .iter()
        .find(|candidate| candidate.label == category)
        .is_some_and(|candidate| !candidate.children.is_empty())
    {
        state.expanded.insert(category);
    }
}

fn draw_preference_search(ui: &mut egui::Ui, state: &mut PreferencesState) -> egui::Response {
    let width = ui.available_width();
    let response = crate::ime_focus::add_singleline(ui, &mut state.search_query, None, |edit| {
        edit.desired_width(width).hint_text("設定を検索")
    });
    if response.changed() {
        state.showing_results = !state.search_query.trim().is_empty();
    }
    ui.add_space(6.0);
    response
}

enum PreferenceSearchSelection {
    Page(&'static PrefSearchEntry),
    Window(search_index::SettingsWindow),
}

fn draw_preference_search_results(
    ui: &mut egui::Ui,
    query: &str,
) -> Option<PreferenceSearchSelection> {
    ui.heading("検索結果");
    ui.add_space(8.0);
    let results = search_preferences(query, preference_category);
    let windows = search_index::search_settings_windows(query);
    if results.is_empty() && windows.is_empty() {
        ui.label("一致する設定がありません");
        return None;
    }
    let mut selected = None;
    for entry in results {
        let category = preference_category(entry.page).0;
        let mut category_path = category.to_owned();
        category_path.push(' ');
        category_path.push('\u{203a}');
        category_path.push(' ');
        category_path.push_str(entry.page.label());
        let row_height = ui.spacing().interact_size.y + 8.0;
        let size = egui::vec2(ui.available_width(), row_height);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, 3.0, ui.visuals().widgets.hovered.bg_fill);
        }
        let left_max_x = (rect.max.x - 155.0).max(rect.min.x);
        let left_rect = egui::Rect::from_min_max(rect.min, egui::pos2(left_max_x, rect.max.y));
        ui.painter().with_clip_rect(left_rect).text(
            egui::pos2(rect.min.x + 6.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            entry.title,
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        );
        ui.painter().text(
            egui::pos2(rect.max.x - 6.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            category_path,
            egui::TextStyle::Small.resolve(ui.style()),
            ui.visuals().weak_text_color(),
        );
        if response.clicked() {
            selected = Some(PreferenceSearchSelection::Page(entry));
        }
    }
    for window in windows {
        ui.group(|ui| {
            ui.add(egui::Label::new(window.hint()).wrap().selectable(true));
            if ui.button(window.button_label()).clicked() {
                selected = Some(PreferenceSearchSelection::Window(window));
            }
        });
    }
    selected
}

/// 指定ディレクトリ配下のファイル合計サイズを返す。エラーや不在は 0。
/// AI バックエンドページの "X MiB を解放" 表示等で使う。
fn dir_size_bytes(dir: &std::path::Path) -> u64 {
    fn walk(p: &std::path::Path) -> u64 {
        let Ok(meta) = std::fs::metadata(p) else {
            return 0;
        };
        if meta.is_file() {
            return meta.len();
        }
        let mut total = 0u64;
        if let Ok(entries) = std::fs::read_dir(p) {
            for e in entries.flatten() {
                total = total.saturating_add(walk(&e.path()));
            }
        }
        total
    }
    walk(dir)
}

// ── メインダイアログ ────────────────────────────────────────────

pub(crate) fn prepare_preferences_settings_for_commit(
    edited: &mut crate::settings::Settings,
    live: &mut crate::settings::Settings,
) {
    // ダイアログが編集した標準値と、いま画面に適用中の値を、どちらも同じ型で退避する。
    // overwrite_non_preferences_from は対象の一部を runtime 値で補うため、その前に取る。
    let standard_view_state = crate::settings::FavoriteViewState::from_settings(edited);
    let active_view_state = crate::settings::FavoriteViewState::from_settings(live);
    let old_details_selection_bar_mode = live.details_selection_bar_mode.normalized();
    let new_details_selection_bar_mode = edited.details_selection_bar_mode.normalized();

    edited.overwrite_non_preferences_from(live);
    if !edited.save_search_input_history {
        edited.search_input_history.clear();
    }
    // Immediate settings windows own these values. An older Preferences draft
    // must never restore their opening-time values, including on close checks.
    edited.agent_level = live.agent_level;
    edited.agent_show_thumbnails = live.agent_show_thumbnails;
    edited.agent_show_gps = live.agent_show_gps;
    edited.agent_show_sidecars = live.agent_show_sidecars;
    edited.agent_show_ai_captions = live.agent_show_ai_captions;
    edited.agent_show_auto_tags = live.agent_show_auto_tags;
    edited.agent_show_transcripts = live.agent_show_transcripts;
    edited.agent_show_current_view = live.agent_show_current_view;
    edited.agent_allow_settings = live.agent_allow_settings;
    edited.remote_service_enabled = live.remote_service_enabled;
    edited.route_preferences_view_state(standard_view_state, active_view_state);

    // セット C は上の移送対象なので、スナップショット上で先に複製すると live 値で
    // 上書きされて消える。旧 live → 新 snapshot が Dedicated へ入る遷移だけ、移送後に複製する。
    edited.details_selection_bar_mode = new_details_selection_bar_mode;
    if old_details_selection_bar_mode != crate::settings::DetailsSelectionBarMode::Dedicated
        && new_details_selection_bar_mode == crate::settings::DetailsSelectionBarMode::Dedicated
    {
        edited.copy_details_columns_to_selection_bar();
    }

    edited.reading_history_limit = edited
        .reading_history_limit
        .clamp(1, crate::reading_history_db::READING_HISTORY_LIMIT_MAX);
}

pub(crate) fn prepare_preferences_edited_settings_for_commit(
    edited: &mut crate::settings::Settings,
    initial_video_normal_wheel_settings: crate::ring_shortcut::VideoNormalWheelSettings,
    initial_seekbar_wheel_settings: (bool, u32),
    initial_fullscreen_primary_click: crate::settings::FullscreenPrimaryClickMode,
    live: &mut crate::settings::Settings,
) {
    let resolved_normal_wheel_settings = resolve_dialog_edited_value(
        initial_video_normal_wheel_settings,
        edited.ring_shortcuts.video_normal_wheel_settings(),
        live.ring_shortcuts.video_normal_wheel_settings(),
    );
    let resolved_seekbar_wheel_settings = resolve_dialog_edited_value(
        initial_seekbar_wheel_settings,
        edited.ring_shortcuts.seekbar_wheel_settings(),
        live.ring_shortcuts.seekbar_wheel_settings(),
    );
    let resolved_primary_click = resolve_dialog_edited_value(
        initial_fullscreen_primary_click,
        edited.fullscreen_primary_click,
        live.fullscreen_primary_click,
    );

    prepare_preferences_settings_for_commit(edited, live);

    // `overwrite_non_preferences_from` は、別ダイアログで編集する ring_shortcuts 全体を
    // live から取り込む。Video ページで選択か秒数を変更した場合は三値すべてを
    // 編集値から採り、未変更なら操作カスタマイズ側の新しい三値を採用する。
    edited
        .ring_shortcuts
        .set_video_normal_wheel_settings(resolved_normal_wheel_settings);
    edited
        .ring_shortcuts
        .set_seekbar_wheel_settings(resolved_seekbar_wheel_settings);
    // 取り込み・AI で draft を変更した場合はその値を優先する。
    // 未変更なら、操作カスタマイズで確定した live 値を保つ。
    edited.fullscreen_primary_click = resolved_primary_click;
}

fn resolve_dialog_edited_value<T: Copy + Eq>(initial: T, edited: T, live: T) -> T {
    if edited == initial { live } else { edited }
}

fn prepare_preferences_state_settings_for_commit(
    state: &mut PreferencesState,
    live: &mut crate::settings::Settings,
) {
    prepare_preferences_edited_settings_for_commit(
        &mut state.settings,
        state.initial_video_normal_wheel_settings,
        state.initial_ring_shortcuts.seekbar_wheel_settings(),
        state.initial_fullscreen_primary_click,
        live,
    );
    merge_video_media_memory_for_preferences(
        &mut state.settings,
        live,
        state.video_media_memory_clear_requested,
    );
}

fn merge_video_media_memory_for_preferences(
    edited: &mut crate::settings::Settings,
    live: &mut crate::settings::Settings,
    clear_requested: bool,
) {
    if clear_requested {
        edited.clear_video_media_memory();
    } else {
        // 再生位置・視聴済みの保存と選択の確定・削除・リネームは表示中も live を更新する。
        // 環境設定側の編集意図はクリアだけなので、OK 時には最新の利用記録を移す。
        edited.video_resume_positions = std::mem::take(&mut live.video_resume_positions);
        edited.video_watched_to_end = std::mem::take(&mut live.video_watched_to_end);
        edited.video_audio_track_choices = std::mem::take(&mut live.video_audio_track_choices);
    }
}

impl App {
    fn apply_search_input_history_clear_request(&mut self) {
        let requested = self
            .pref_state
            .as_mut()
            .is_some_and(|state| std::mem::take(&mut state.search_input_history_clear_requested));
        if !requested {
            return;
        }
        self.clear_search_input_history();
    }

    fn apply_reading_history_clear_request(&mut self) {
        let mut clear_reading_history_requested = false;
        if let Some(ps) = self.pref_state.as_mut() {
            if ps.reading_history_clear_requested {
                ps.reading_history_clear_requested = false;
                clear_reading_history_requested = true;
            }
        }
        if clear_reading_history_requested && let Some(result) = self.clear_reading_history() {
            if let Some(ps) = self.pref_state.as_mut() {
                match result {
                    Ok((deleted, remaining)) => {
                        ps.reading_history_entry_count = remaining;
                        ps.reading_history_clear_result =
                            Some(format!("閲覧履歴を {deleted} 件削除しました。"));
                    }
                    Err(err) => {
                        ps.reading_history_clear_result =
                            Some(format!("閲覧履歴の削除に失敗しました: {err}"));
                    }
                }
            }
        }
    }

    pub(crate) fn next_audio_output_selection(
        &self,
    ) -> crate::video::audio_device::OutputSelection {
        crate::video::audio_device::OutputSelection::from(&*self.settings)
    }

    pub(crate) fn install_preferences_settings(&mut self, mut settings: Settings) {
        settings.ref_board_hotkey_hint_shown = self.settings.ref_board_hotkey_hint_shown;
        // This is the accepted boundary, before executor reconfiguration,
        // reader-policy changes, settings replacement, or index submission.
        let books_root_changed = self.settings.books_root_path() != settings.books_root_path();
        let old_image_folder_books_enabled = self.settings.auto_fullscreen_image_folders_enabled();
        if books_root_changed && self.book_order_saving() {
            self.show_feedback_warning("本の順序を保存中は本棚フォルダを変更できません".into());
            return;
        }
        if preferences_change_book_append_write_settings(&self.settings, &settings)
            && !self.admit_book_append_followup_mutation()
        {
            return;
        }
        // A legacy favorite's missing value follows the newly edited common
        // setting. Read presence from the existing state owner, not effective values.
        if settings.active_favorite_view_id().is_some()
            && self
                .favorite_view_state_for_capture()
                .fullscreen_specified_scale
                .is_none()
        {
            settings.fullscreen_specified_scale = settings.common_fullscreen_specified_scale();
        }
        let old_raw_brightness = self.settings.raw_brightness;
        let requested_raw_parallelism = settings.raw_develop_parallelism.clamp(1, 10);
        if requested_raw_parallelism != self.settings.raw_develop_parallelism {
            if let Err(error) = self
                .raw_develop_executor
                .set_parallelism(requested_raw_parallelism as usize)
            {
                settings.raw_develop_parallelism = self.settings.raw_develop_parallelism;
                self.show_feedback_warning(format!(
                    "RAW の同時現像数を変更できませんでした: {error}"
                ));
            } else {
                settings.raw_develop_parallelism = requested_raw_parallelism;
            }
        }
        let thumbnail_badge_requirements_changed = self.settings.thumb_show_media_duration
            != settings.thumb_show_media_duration
            || self.settings.thumb_show_resume_meter != settings.thumb_show_resume_meter
            || self.settings.thumb_show_page_count != settings.thumb_show_page_count;
        // Fit mode is shared across contexts. End the selected continuous unit
        // at the setting boundary, including parked owners that will not draw
        // between a mode exit and a later re-entry.
        if self.settings.fullscreen_fit_mode != settings.fullscreen_fit_mode {
            self.invalidate_all_continuous_specified_fit_references();
        }
        if self.settings.remember_spread_shift_per_book != settings.remember_spread_shift_per_book {
            self.spread_shift_memory_setting_changed(settings.remember_spread_shift_per_book);
        }
        self.adopt_page_turn_animation_settings(
            settings.page_turn_animation_enabled,
            settings.page_turn_animation_duration_ms,
            settings.page_turn_animation_style,
        );
        self.ai_runtime_init
            .set_upscale_resident_limit(settings.ai_upscale_resident_limit);
        self.upscale_selection
            .publish(settings.upscale_select_slots.clone());
        if !settings.save_search_input_history
            && let Some((kind, _)) = self.search_history_departure_hold.as_ref()
        {
            self.release_search_history_departure_hold(*kind);
        }
        *self.settings = settings;
        self.ref_board_service
            .set_notification_duration(self.settings.notification_duration);
        self.ref_board_service
            .send(crate::ref_board::service::ServiceCommand::ApplyHistory(
                crate::ref_board::preferences::RefBoardPreferences::from_settings(&self.settings)
                    .history(),
            ));
        self.ref_board_service
            .send(crate::ref_board::service::ServiceCommand::ApplyBorder(
                self.settings.ref_board_border_enabled,
            ));
        self.ref_board_service
            .send(crate::ref_board::service::ServiceCommand::ApplyHotkeys(
                self.settings.ref_board_hotkeys.resolved(),
            ));
        self.apply_auto_tag_display_settings();
        if !self.settings.preferences_restore_position {
            self.preferences_view_position = PreferencesViewPosition::default();
        }
        #[cfg(windows)]
        self.publish_effetune_auto_setting();
        if old_raw_brightness != self.settings.raw_brightness {
            self.raw_brightness_changed();
        }
        #[cfg(windows)]
        {
            self.effetune.set_keep_visible_when_minimized(
                self.settings.effetune_keep_visible_when_minimized,
            );
            self.effetune
                .set_show_in_taskbar(self.settings.effetune_show_in_taskbar);
            self.effetune
                .slot
                .set_pre_limiter_enabled(self.settings.effetune_pre_limiter_enabled);
        }
        if thumbnail_badge_requirements_changed {
            self.invalidate_details_meta_requirements();
        }
        if books_root_changed {
            self.book_shelf_root_changed();
            self.sync_shared_favorite_indexers();
        }
        if books_root_changed
            || old_image_folder_books_enabled
                != self.settings.auto_fullscreen_image_folders_enabled()
        {
            self.auto_tag_listing_filter_changed();
        }
    }

    pub(crate) fn open_preferences_page(&mut self, page: PreferencesPage) {
        self.open_preferences_request(PreferencesOpenRequest::page(page));
    }

    pub(crate) fn open_preferences_request(&mut self, request: PreferencesOpenRequest) -> bool {
        if self.agent_registration_dialog_open() {
            return false;
        }
        if self.composition_editor_modal_active() {
            return false;
        }
        if self.preferences_transfer_busy() || self.collection_reorder_open() {
            return false;
        }
        self.preferences_requested_page = Some(request);
        self.show_preferences = true;
        true
    }

    fn preferences_dialog_has_unsaved_changes(&self) -> bool {
        let Some(state) = self.pref_state.as_ref() else {
            return false;
        };
        let mut edited = state.settings.clone();
        let mut live = (*self.settings).clone();
        prepare_preferences_edited_settings_for_commit(
            &mut edited,
            state.initial_video_normal_wheel_settings,
            state.initial_ring_shortcuts.seekbar_wheel_settings(),
            state.initial_fullscreen_primary_click,
            &mut live,
        );
        merge_video_media_memory_for_preferences(
            &mut edited,
            &mut live,
            state.video_media_memory_clear_requested,
        );
        !settings_equal_for_close_prompt(&edited, &self.settings)
    }

    fn operation_customize_dialog_has_unsaved_changes(&self) -> bool {
        let Some(state) = self.operation_customize_state.as_ref() else {
            return false;
        };
        let edited = self.operation_customize_edited_bundle(state);
        let live = crate::operation_customize_share::OperationCustomizeBundle::from_settings(
            &self.settings,
        );
        !edited.settings_eq(&live)
    }

    fn request_close_preferences_dialog(&mut self) {
        if self.agent_registration_dialog_open() {
            return;
        }
        if self.preferences_transfer_busy() || self.preferences_transfer_dialog_open() {
            return;
        }
        if let Some(state) = self.pref_state.as_mut() {
            state.trt_install_requested = None;
        }
        if self.preferences_dialog_has_unsaved_changes() {
            self.show_preferences = true;
            self.show_preferences_discard_confirm = true;
        } else {
            self.discard_preferences_dialog();
        }
    }

    fn discard_preferences_dialog(&mut self) {
        if self.agent_registration_dialog_open() {
            return;
        }
        self.pref_state = None;
        self.show_preferences = false;
        self.show_preferences_discard_confirm = false;
    }

    fn request_close_operation_customize_dialog(&mut self) {
        if self.operation_customize_dialog_has_unsaved_changes() {
            self.show_operation_customize = true;
            self.show_operation_customize_discard_confirm = true;
        } else {
            self.discard_operation_customize_dialog();
        }
    }

    fn discard_operation_customize_dialog(&mut self) {
        self.operation_customize_state = None;
        self.show_operation_customize = false;
        self.show_operation_customize_discard_confirm = false;
    }

    fn draw_preferences_discard_confirm(&mut self, ctx: &egui::Context) {
        if !self.show_preferences_discard_confirm {
            super::modal_backdrop::confirmation_was_open(
                ctx,
                egui::Id::unique("preferences_discard_changes_confirm"),
                false,
            );
            return;
        }
        match draw_discard_changes_confirm(
            ctx,
            "preferences_discard_changes_confirm",
            "環境設定の変更を破棄しますか？",
            "OK で適用していない変更があります。",
            self.dialog_escape_pressed(ctx),
        ) {
            Some(true) => self.discard_preferences_dialog(),
            Some(false) => self.show_preferences_discard_confirm = false,
            None => {}
        }
    }

    pub(crate) fn operation_customize_reset_confirm_visible(&self) -> bool {
        self.operation_customize_state
            .as_ref()
            .is_some_and(|s| s.operation_view.reset_confirm)
    }
    fn draw_operation_customize_reset_confirm(&mut self, ctx: &egui::Context) {
        if !self.operation_customize_reset_confirm_visible() {
            super::modal_backdrop::confirmation_was_open(
                ctx,
                egui::Id::unique("operation_customize_reset_confirm"),
                false,
            );
            return;
        }
        let result = draw_changes_confirm(
            ctx,
            "operation_customize_reset_confirm",
            "操作の設定をすべて既定に戻しますか。",
            "",
            None,
            "既定に戻す",
            "やめる",
            self.dialog_escape_pressed(ctx),
        );
        if let Some(accepted) = result {
            if let Some(state) = self.operation_customize_state.as_mut() {
                if accepted {
                    crate::operation_customize_share::OperationCustomizeBundle::defaults()
                        .apply_to(&mut state.settings);
                    operation_customize::close_edit(state);
                }
                state.operation_view.reset_confirm = false;
            }
        }
    }

    fn draw_operation_customize_discard_confirm(&mut self, ctx: &egui::Context) {
        if !self.show_operation_customize_discard_confirm {
            super::modal_backdrop::confirmation_was_open(
                ctx,
                egui::Id::unique("operation_customize_discard_changes_confirm"),
                false,
            );
            return;
        }
        match draw_discard_changes_confirm(
            ctx,
            "operation_customize_discard_changes_confirm",
            "操作カスタマイズの変更を破棄しますか？",
            "OK で適用していない割り当て変更があります。",
            self.dialog_escape_pressed(ctx),
        ) {
            Some(true) => self.discard_operation_customize_dialog(),
            Some(false) => self.show_operation_customize_discard_confirm = false,
            None => {}
        }
    }

    fn preferences_commit_state(&self) -> PreferencesState {
        PreferencesState::for_commit(
            &self.settings,
            #[cfg(windows)]
            &self.vst3_discovered,
        )
    }

    /// Install a same-frame commit draft without querying display-only state.
    /// The caller must admit the request before installing it, then call
    /// `commit_preferences_dialog` before returning to the UI loop.
    pub(crate) fn install_headless_preferences_state(&mut self, candidate: Settings) {
        debug_assert!(self.pref_state.is_none());
        let mut state = self.preferences_commit_state();
        state.settings = candidate.preferences_snapshot();
        self.pref_state = Some(Box::new(state));
    }

    fn ensure_preferences_state(&mut self) {
        if self.pref_state.is_none() {
            if !self.settings.preferences_restore_position {
                self.preferences_view_position = PreferencesViewPosition::default();
            }
            let ai_runtime = self.ai_runtime_init.ready_runtime();
            let trt_worker_snapshot = self.ai_runtime_init.trt_worker_lifecycle().snapshot();
            let external_tool_target = crate::external_tool::LaunchTarget::from_grid_item(
                self.fullscreen_idx
                    .or(self.selected)
                    .and_then(|index| self.items.get(index)),
            );
            let mut new_state = self.preferences_commit_state();
            new_state.enrich_for_display(
                &self.settings,
                external_tool_target,
                ai_runtime.as_deref(),
                trt_worker_snapshot,
                self.audio_normalize_db.is_some(),
                self.audio_normalize_db
                    .as_ref()
                    .map(|db| db.count())
                    .unwrap_or(0),
                self.book_resume_entry_count(),
                self.reading_history_db
                    .as_ref()
                    .map(|db| db.count())
                    .unwrap_or(0),
            );
            new_state.favorite_view_state_entry_count = self.favorite_view_states.len();
            if let Some(view) = &self.preferences_view_position.in_page {
                view.restore(&mut new_state);
            } else {
                new_state
                    .expanded
                    .insert(preference_category(self.preferences_view_position.page).0);
            }
            new_state.selected = self.preferences_view_position.page;
            new_state.right_panel_scroll_generation =
                self.preferences_right_panel_scroll_sequence.wrapping_add(1);
            self.pref_state = Some(Box::new(new_state));
        }
    }

    /// The draw pass builds the dialog state; logic tests build it without a frame.
    #[cfg(test)]
    pub(crate) fn ensure_preferences_state_for_test(&mut self) {
        self.ensure_preferences_state();
    }

    #[cfg(test)]
    pub(crate) fn set_visibility_preferences_for_test(
        &mut self,
        visibility: crate::file_type_visibility::FileTypeVisibility,
    ) {
        let mut state = PreferencesState::from_settings(
            &self.settings,
            crate::external_tool::LaunchTarget::None,
            None,
            self.ai_runtime_init.trt_worker_lifecycle().snapshot(),
            false,
            0,
            0,
            0,
        );
        state.settings.file_type_visibility = visibility;
        self.pref_state = Some(Box::new(state));
        self.show_preferences = true;
    }

    pub(crate) fn admit_global_settings_commit(&self) -> bool {
        // Check admission under Remote's session lock, but commit outside it.
        // Admission through commit is synchronous on the UI thread. In production,
        // only service_remote_session_requests on that thread calls finish_acquire,
        // so RemoteActive cannot begin between this check and the commit.
        self.remote_session_handle()
            .is_none_or(|session| session.with_local_composition_admission(|| ()).is_ok())
    }

    pub(crate) fn apply_preferences_dialog(&mut self, ctx: &egui::Context) {
        if !self.admit_global_settings_commit() {
            self.show_feedback_warning("mIV Remote の使用中は設定を変更できません".into());
            return;
        }
        self.commit_preferences_dialog(ctx);
    }

    /// Commit a draft already admitted on the UI thread, without returning to
    /// the UI loop between admission and commit. UI entry points use
    /// `apply_preferences_dialog` to admit the request first.
    pub(crate) fn commit_preferences_dialog(&mut self, ctx: &egui::Context) {
        if self.agent_registration_dialog_open() {
            return;
        }
        if self.book_append_undo_in_progress()
            && let Some(state) = self.pref_state.as_ref()
        {
            // Project the same merge without consuming live state or the
            // dialog's asset transaction. A rejected Apply keeps its draft.
            let mut edited = state.settings.clone();
            let mut live = (*self.settings).clone();
            prepare_preferences_edited_settings_for_commit(
                &mut edited,
                state.initial_video_normal_wheel_settings,
                state.initial_ring_shortcuts.seekbar_wheel_settings(),
                state.initial_fullscreen_primary_click,
                &mut live,
            );
            if preferences_change_book_append_write_settings(&self.settings, &edited) {
                self.show_feedback_warning("本への追加を取り消しています".into());
                return;
            }
        }
        self.admit_browser_integration_settings_change(ctx);
        name_colors::clear_hex_editor(ctx);
        if let Some(mut state) = self.pref_state.take() {
            if crate::hq_model_addon::mode_requires_download(
                state.settings.ai_feature_mode,
                self.hq_setup.allows_high_quality(),
            ) {
                state.settings.ai_feature_mode = self.settings.ai_feature_mode;
                self.request_hq_model_setup(ctx);
            }
            if crate::hq_model_addon::slots_use_extra_models(&state.settings.upscale_select_slots)
                && state.settings.upscale_select_slots != self.settings.upscale_select_slots
            {
                self.request_extra_hq_model_setup(ctx);
            }
            let old_dup = (
                self.settings.same_name_folder_book,
                self.settings.skip_archive_if_zip_exists,
                self.settings.skip_epub_if_pdf_exists,
                self.settings.skip_image_if_video_exists,
                self.settings.skip_duplicate_images,
                self.settings.image_ext_priority.clone(),
                self.settings.video_thumb_use_sidecar_image,
                self.settings.archive_file_handling_resolved(),
                self.settings.epub_file_handling,
            );
            let old_grid_display_order = self.settings.grid_display_order.clone();
            let old_thumb_container_icon_kinds = self.settings.thumb_container_icon_kinds;
            let old_rating_sort_unrated_position = self.settings.rating_sort_unrated_position;
            let old_show_hidden_files = self.settings.show_hidden_files;
            let old_books_root = self.settings.books_root_path();
            let file_type_visibility_changed =
                self.settings.file_type_visibility != state.settings.file_type_visibility;
            let folder_thumb_layout_changed =
                self.settings.folder_thumb_layout != state.settings.folder_thumb_layout;

            let old_susie = (
                self.settings.susie_enabled,
                self.settings.susie_allow_parallel,
            );

            let old_pause_minimized = self.settings.pause_indexer_while_minimized;

            // 動画ループモード変更を検出してフルスクリーン中の player に反映する
            let old_loop_mode = self.settings.video_loop_mode;

            // AI バックエンド設定変更を検出してホットリロードトリガに使う
            let old_ai_backend = self.settings.ai_backend.clone();
            let new_ai_backend = state.settings.ai_backend.clone();
            let old_ai_feature_mode = self.settings.ai_feature_mode;
            let old_reading_history_limit = self.settings.reading_history_limit;
            let old_keymap_settings = self.settings.keymap.clone();
            let old_fullscreen_side_panel_mode =
                self.settings.fullscreen_side_panel_mode.normalized();
            let old_final_cover_spread_enabled = self.settings.final_cover_spread_enabled;
            let old_auto_view_trim_default_enabled = self.settings.auto_view_trim_default_enabled;
            let old_singleton_spread_placement_enabled = (
                self.settings.singleton_spread_first_enabled,
                self.settings.singleton_spread_last_enabled,
            );
            let old_page_alone_enabled = (
                self.settings.page_after_cover_alone_enabled,
                self.settings.last_page_alone_enabled,
            );
            let old_ui_font = self.settings.ui_font.clone();
            let old_creative_luts = self.settings.creative_luts.clone();
            let mut creative_lut_transaction = std::mem::take(&mut state.creative_lut_transaction);

            // AI 処理サイズ上限の変更検出 (final AI cache / failed / pending の
            // 無効化トリガに使う)
            let old_ai_size_limits = preferences_ai_size_limits(&self.settings);
            let old_upscale_select_slots = self.settings.upscale_select_slots.clone();
            let old_retained_final_ai_cache_budget = (
                self.settings.retained_final_ai_cache_max_entries,
                self.settings.retained_final_ai_cache_max_mib,
            );
            let old_edit_preview_cache = (
                self.settings.edit_preview_cache_enabled,
                self.settings.edit_preview_cache_max_bytes,
            );
            let old_edit_restore_prompt_enabled = self.settings.edit_restore_prompt_enabled;
            #[cfg(windows)]
            let old_video_seek_strip_min_interval_secs =
                self.settings.video_seek_strip_min_interval_secs;
            #[cfg(windows)]
            let old_video_seek_strip_waveform_span_secs =
                self.settings.video_seek_strip_waveform_span_secs;

            // VST3 enable 状態 + チェーン構成の変化を検出してホットリロード。
            let old_vst3_enabled = self.settings.vst3_enabled;
            let new_vst3_enabled = state.settings.vst3_enabled;
            #[cfg(windows)]
            let old_vst3_chain: Vec<String> = self
                .settings
                .vst3_plugins
                .iter()
                .map(|e| e.path.clone())
                .collect();
            #[cfg(windows)]
            let new_vst3_chain: Vec<String> = state
                .settings
                .vst3_plugins
                .iter()
                .map(|e| e.path.clone())
                .collect();
            #[cfg(windows)]
            let old_detached_open_images_in_window =
                self.settings.detached_viewer_open_images_in_window;
            #[cfg(windows)]
            let old_fullfeature_media_window = self.settings.fullfeature_media_window;
            // VST3 ページで再スキャンした候補を App 側に反映
            #[cfg(windows)]
            let new_vst3_discovered = state.vst3_discovered.clone();

            // ダイアログを開いた時点の `state.settings` は self.settings の snapshot。
            // 開いている間に他ダイアログ (お気に入り編集 / タグ編集 / 補正プリセット /
            // 開いたアプリ履歴等) や runtime (ツールバー選択 / ウィンドウ移動 / レーティング
            // フィルタ) が変えたフィールドは state.settings 側に反映されないため、そのまま
            // *self.settings = state.settings を実行するとそれらの変更が消える。
            // 対策: 環境設定が管理しないフィールドを self.settings の最新値で state に
            // 移送してから全体差し替えする。新しく「環境設定 UI から触らない」フィールドを
            // Settings に追加した場合はここにも追記が必要。
            // Only accepted OK clears invalidate captured media updates. Draft edits,
            // unsaved-change comparisons and Cancel leave the live generation alone.
            if state.video_media_memory_clear_requested {
                self.advance_media_memory_clear_generation();
            }
            prepare_preferences_state_settings_for_commit(&mut state, &mut self.settings);
            let cover_auto_crop_changed = cover_auto_crop_changed(&self.settings, &state.settings);
            self.install_preferences_settings(state.settings);
            self.refresh_slideshow_sequence();
            if old_thumb_container_icon_kinds != self.settings.thumb_container_icon_kinds {
                let new = self.settings.thumb_container_icon_kinds;
                let turned_off = crate::grid_item::ContainerIconKinds {
                    folder: old_thumb_container_icon_kinds.folder && !new.folder,
                    archive: old_thumb_container_icon_kinds.archive && !new.archive,
                    pdf_epub: old_thumb_container_icon_kinds.pdf_epub && !new.pdf_epub,
                };
                if turned_off != crate::grid_item::ContainerIconKinds::NONE {
                    // Restore only the mounted list's suppressed display states.
                    // Requests, caches, pins and parked viewer contexts keep their owners.
                    for (item, thumb) in self.items.iter().zip(self.thumbnails.iter_mut()) {
                        if crate::grid_item::container_icon_only(item, turned_off)
                            && matches!(thumb, crate::grid_item::ThumbnailState::NoArt)
                        {
                            *thumb = crate::grid_item::ThumbnailState::Pending;
                        }
                    }
                }
                ctx.request_repaint();
            }
            if old_auto_view_trim_default_enabled != self.settings.auto_view_trim_default_enabled {
                #[cfg(windows)]
                self.invalidate_auto_view_trim_display_in_parked_contexts();
                if self.view_trim_book_preference
                    == crate::view_trim::ViewTrimBookPreference::FollowGlobal
                {
                    if let Some(idx) = self.fullscreen_idx {
                        self.reanchor_continuous_reading_after_view_trim_change(idx);
                    }
                    ctx.request_repaint();
                }
            }
            if old_final_cover_spread_enabled != self.settings.final_cover_spread_enabled {
                self.invalidate_final_cover_after_shared_input_change(
                    ctx,
                    crate::app::FinalCoverSharedInputChange::GlobalDefault,
                );
            }
            let first_endpoint_changed = old_singleton_spread_placement_enabled.0
                != self.settings.singleton_spread_first_enabled;
            let last_endpoint_changed = old_singleton_spread_placement_enabled.1
                != self.settings.singleton_spread_last_enabled;
            if first_endpoint_changed || last_endpoint_changed {
                #[cfg(windows)]
                self.invalidate_singleton_spread_placement_in_parked_contexts(
                    first_endpoint_changed,
                    last_endpoint_changed,
                );
                if first_endpoint_changed
                    && self.singleton_spread_endpoint_preferences.first
                        == crate::settings::SingletonSpreadPlacementPreference::FollowGlobal
                    || last_endpoint_changed
                        && self.singleton_spread_endpoint_preferences.last
                            == crate::settings::SingletonSpreadPlacementPreference::FollowGlobal
                {
                    self.invalidate_singleton_spread_placement_display(ctx);
                }
            }
            let after_cover_changed =
                old_page_alone_enabled.0 != self.settings.page_after_cover_alone_enabled;
            let last_page_changed =
                old_page_alone_enabled.1 != self.settings.last_page_alone_enabled;
            if after_cover_changed || last_page_changed {
                #[cfg(windows)]
                self.invalidate_page_alone_in_parked_contexts(
                    after_cover_changed,
                    last_page_changed,
                );
                if self.spread_mode.has_cover()
                    && (after_cover_changed
                        && self.page_alone_preferences.after_cover
                            == crate::settings::PageAlonePreference::FollowGlobal
                        || last_page_changed
                            && self.page_alone_preferences.last
                                == crate::settings::PageAlonePreference::FollowGlobal)
                {
                    crate::app::spread_shift_owner::retire_spread_step(&mut self.spread_step);
                    self.similar_panel.reset_info_target();
                    self.invalidate_singleton_spread_placement_display(ctx);
                }
            }
            #[cfg(windows)]
            if old_video_seek_strip_min_interval_secs.to_bits()
                != self.settings.video_seek_strip_min_interval_secs.to_bits()
            {
                self.rebuild_video_seek_strip_adopted_list();
            }
            #[cfg(windows)]
            if old_video_seek_strip_waveform_span_secs.to_bits()
                != self.settings.video_seek_strip_waveform_span_secs.to_bits()
            {
                self.rebuild_video_seek_strip_waveform_span();
            }
            self.sync_content_identity_detection_setting(old_edit_restore_prompt_enabled);
            if old_creative_luts != self.settings.creative_luts {
                if self
                    .settings
                    .video_adjustments
                    .creative_lut
                    .id
                    .is_some_and(|id| {
                        !self
                            .settings
                            .creative_luts
                            .iter()
                            .any(|entry| entry.id == id)
                    })
                {
                    self.settings.video_adjustments.creative_lut.id = None;
                }
                self.creative_lut_library
                    .reload(&self.settings.creative_luts);
                self.clear_all_final_pipeline_caches(
                    crate::app::FinalPipelineInvalidation::CreativeLutSettingsChanged,
                );
                #[cfg(windows)]
                self.sync_native_video_grade();
            }
            if old_ui_font != self.settings.ui_font {
                #[cfg(windows)]
                {
                    // detached viewer / native HUD はそれぞれ独立した egui Context を
                    // 持つため、表示倍率変更と同じ正規 teardown 経路で閉じる。
                    // 再度開いた時点で新しいフォント設定を使って生成される。
                    if let Err(error) = self.close_all_viewer_sessions_with_cause(
                        ctx,
                        crate::app::ViewerCloseCause::Replaced,
                    ) {
                        crate::logger::log(format!("ui_font_viewer_close_failed: {error:?}"));
                    }
                    self.request_main_font_update();
                }
                #[cfg(not(windows))]
                crate::ui_fonts::configure_fonts_with_settings(ctx, &self.settings.ui_font);
            }
            if old_fullscreen_side_panel_mode
                != self.settings.fullscreen_side_panel_mode.normalized()
            {
                self.reset_fs_side_panel_runtime_for_mode_change();
            }
            if old_keymap_settings != self.settings.keymap {
                let keymap = crate::keymap::Keymap::from_settings(&self.settings.keymap);
                for warning in keymap.warnings() {
                    crate::logger::log(format!("[keymap] {warning}"));
                }
                keymap.install_global_native_video_shortcuts();
                self.keymap = keymap;
            }
            #[cfg(windows)]
            if (old_detached_open_images_in_window
                != self.settings.detached_viewer_open_images_in_window
                || old_fullfeature_media_window != self.settings.fullfeature_media_window)
                && self
                    .close_all_detached_viewers_for_mode_change(ctx)
                    .unwrap_or(true)
            {
                self.show_feedback_warning(
                    "別ウィンドウの表示モードを変更したため、開いていた別ウィンドウを閉じました"
                        .to_string(),
                );
            }
            #[cfg(windows)]
            if old_detached_open_images_in_window
                != self.settings.detached_viewer_open_images_in_window
                || old_fullfeature_media_window != self.settings.fullfeature_media_window
            {
                self.rehydrate_main_after_viewer_mode_change();
            }
            // (フォルダ履歴 / A・B 記憶のクリアは v2.0.0 でフォルダバーの右クリック
            //  メニューへ移動。環境設定 OK 経路でのクリア要求は廃止。)
            if old_reading_history_limit != self.settings.reading_history_limit {
                if let Some(writer) = &self.reading_history_writer {
                    writer.prune(self.settings.reading_history_limit);
                } else if let Some(db) = self.reading_history_db.as_ref() {
                    if let Err(e) = db.prune(self.settings.reading_history_limit) {
                        crate::logger::log(format!("reading-history prune failed: {e}"));
                    }
                }
                if self.items_are_reading_history_view {
                    self.enter_reading_history();
                }
            }
            if !self.settings.save_checked() {
                self.show_feedback_warning("設定を保存できませんでした。再起動すると今回の変更が残らない可能性があります。".to_owned());
            }
            creative_lut_transaction.commit();

            #[cfg(windows)]
            self.sync_all_native_chrome_policy();

            if let Some(service) = &self.edit_preview_cache {
                if !self.settings.edit_preview_cache_enabled {
                    if old_edit_preview_cache.0 {
                        service.clear();
                    }
                } else if old_edit_preview_cache
                    != (
                        self.settings.edit_preview_cache_enabled,
                        self.settings.edit_preview_cache_max_bytes,
                    )
                {
                    service.prune(self.settings.edit_preview_cache_max_bytes.max(1_000_000));
                }
            }

            // 動画ループモードが変わったらフルスクリーン中の player に反映する
            #[cfg(windows)]
            if old_loop_mode != self.settings.video_loop_mode {
                if let Some(idx) = self.fullscreen_idx {
                    self.apply_loop_mode_to_player(idx);
                }
            }
            #[cfg(not(windows))]
            let _ = old_loop_mode;

            // 「常駐中はインデックス更新を一時停止する」が変わったらトレイの checkmark も
            // 同期する (お気に入り編集ダイアログと同じチェックボックス項目への二重経路)。
            if old_pause_minimized != self.settings.pause_indexer_while_minimized {
                self.sync_tray_pause_check();
            }

            // AI バックエンド変更のホットリロード処理 (Phase 3)
            if old_ai_backend != new_ai_backend {
                self.apply_ai_backend_change(new_ai_backend.as_deref());
            }
            if old_ai_feature_mode != self.settings.ai_feature_mode {
                self.apply_ai_feature_mode_change();
            }
            let new_ai_size_limits = preferences_ai_size_limits(&self.settings);
            if old_ai_size_limits != new_ai_size_limits
                || old_upscale_select_slots != self.settings.upscale_select_slots
            {
                self.apply_ai_size_limit_change();
            }
            let new_retained_final_ai_cache_budget = (
                self.settings.retained_final_ai_cache_max_entries,
                self.settings.retained_final_ai_cache_max_mib,
            );
            if old_retained_final_ai_cache_budget != new_retained_final_ai_cache_budget {
                self.prune_retained_final_ai_cache_to_settings();
            }

            // 同名ファイル設定が変更された場合はフォルダを再読み込み
            // (Phase 5.3: video_thumb_use_sidecar_image も含む — 切り替え時に
            // video_thumb_overrides を作り直すため)
            let new_dup = (
                self.settings.same_name_folder_book,
                self.settings.skip_archive_if_zip_exists,
                self.settings.skip_epub_if_pdf_exists,
                self.settings.skip_image_if_video_exists,
                self.settings.skip_duplicate_images,
                self.settings.image_ext_priority.clone(),
                self.settings.video_thumb_use_sidecar_image,
                self.settings.archive_file_handling_resolved(),
                self.settings.epub_file_handling,
            );
            let duplicate_settings_changed = old_dup != new_dup;
            let file_visibility_changed = old_show_hidden_files != self.settings.show_hidden_files;
            let books_root_changed = old_books_root != self.settings.books_root_path();
            let grid_display_order_changed =
                old_grid_display_order != self.settings.grid_display_order;
            let rating_sort_position_changed = old_rating_sort_unrated_position
                != self.settings.rating_sort_unrated_position
                && self.settings.sort_order.is_rating();
            if file_type_visibility_changed
                || cover_auto_crop_changed
                || folder_thumb_layout_changed
            {
                self.apply_file_type_visibility_change(ctx);
            } else if duplicate_settings_changed || file_visibility_changed || books_root_changed {
                self.reload_current_folder_preserving_override();
            } else if grid_display_order_changed || rating_sort_position_changed {
                self.apply_sort_change_reload();
            }

            // VST3 enable 状態 / チェーン構成の変化反映
            #[cfg(windows)]
            {
                self.vst3_discovered = new_vst3_discovered;
                let chain_changed = old_vst3_chain != new_vst3_chain;
                if old_vst3_enabled != new_vst3_enabled {
                    if new_vst3_enabled {
                        self.kick_off_vst3_chain_rebuild();
                    } else {
                        // VST3 OFF へのトグル: bridge teardown 前に内部状態と
                        // ウィンドウ位置を保存 (= 次回 ON 時の復元用)。
                        // T22: UI スレッドなので 2 秒に制限
                        let states = self
                            .snapshot_vst3_states_into_settings(std::time::Duration::from_secs(2));
                        let positions = self.snapshot_vst3_window_positions_into_settings();
                        if states > 0 || positions > 0 {
                            self.settings.save();
                        }
                        self.dsp_bridge.disable();
                    }
                } else if chain_changed && new_vst3_enabled {
                    self.kick_off_vst3_chain_rebuild();
                }
            }
            #[cfg(not(windows))]
            let _ = (old_vst3_enabled, new_vst3_enabled);

            let new_susie = (
                self.settings.susie_enabled,
                self.settings.susie_allow_parallel,
            );
            if old_susie != new_susie {
                crate::susie_loader::reload(
                    self.settings.susie_enabled,
                    self.settings.susie_allow_parallel,
                );
                // 対応拡張子が変わる可能性があるので現在のフォルダを再読み込み
                self.reload_current_folder_preserving_override();
            }
        }
        self.show_preferences = false;
        self.show_preferences_discard_confirm = false;
    }

    fn preferences_child_blocks_parent(&self, ctx: &egui::Context) -> bool {
        self.user_upscale_blocks_preferences_keys(ctx)
            || self.preferences_transfer_dialog_open()
            || self.agent_registration_dialog_open()
            || self.vlm_setup.modal_open()
            || self.tagger_modal_before_draw
            || self.tagger_setup.modal_open()
            || self.hq_setup.modal_open()
            || self
                .trt_install_state
                .as_ref()
                .is_some_and(|state| state.modal_open())
            || ((!self.viewer_session_blocks_main_window() && !self.viewer_mutation_modal_active())
                && self
                    .editing_addon_install_state
                    .as_ref()
                    .is_some_and(|state| state.modal_open()))
            || (self.main_setup_dialogs_visible()
                && ((self.depth_addon_dialog_on_main() && self.depth_setup.modal_open())
                    || (self.mangajanai_addon_dialog_on_main()
                        && self.mangajanai_setup.modal_open())
                    || (self.sana_colorize_dialog_on_main()
                        && self.sana_colorize_setup.modal_open())))
            || self.preferences_asr_confirmation_open()
            || self.show_preferences_discard_confirm
            || self.pref_state.as_ref().is_some_and(|state| {
                state.folder_background_confirmation.is_some()
                    || state.operation_script_confirmation.is_some()
                    || state.trt_cache_delete_confirm_open
                    || state.editing_addon_delete_confirm_open
                    || state.audio_normalize_clear_confirm_open
                    || state.favorite_view_state_clear_confirm_open
            })
    }

    fn preferences_asr_confirmation_open(&self) -> bool {
        #[cfg(windows)]
        {
            self.asr_setup.modal_open()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub(crate) fn show_preferences_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_preferences {
            // The discard confirmation is a child of this window and only drawn
            // below. Model downloads close Preferences directly, so a leftover
            // flag would keep holding all input with nothing on screen.
            self.show_preferences_discard_confirm = false;
            return;
        }

        // 初回: 一時コピーを作成
        self.ensure_preferences_state();
        let trt_size_error = self
            .pref_state
            .as_mut()
            .and_then(|state| state.poll_trt_sizes(ctx));
        if let Some(message) = trt_size_error {
            self.show_feedback_warning(message);
        }
        if let Some(state) = self.pref_state.as_mut() {
            state.search_input_history_entry_count = self.settings.search_input_history.len();
        }
        self.refresh_vlm_preferences(ctx);
        self.refresh_tagger_preferences(ctx);
        self.refresh_depth_preferences();
        self.refresh_manga_preferences();
        self.refresh_sana_colorize_preferences();
        // A fresh draft gets a fresh ScrollArea id, with one explicit restore.
        // This also works when close and reopen happen without a hidden frame.
        let mut restore_scroll_y = (self
            .pref_state
            .as_ref()
            .unwrap()
            .right_panel_scroll_generation
            != self.preferences_right_panel_scroll_sequence)
            .then_some(self.preferences_view_position.scroll_y);
        let favorite_view_state_active = self.settings.active_favorite_view_id().is_some();
        let clipboard_capture_startup_failed = self.clipboard_capture_startup_failed();
        if let Some(state) = self.pref_state.as_mut() {
            state.diag_export_view = self.diagnostics_export.view();
            state.hq_admission = self.hq_setup.admission();
            state.operation_script_view =
                operation_script::OperationScriptView::from_loader(&self.operation_script.state);
            state.operation_script_committed_enabled = self.settings.operation_script_enabled;
            state.clipboard_capture_startup_failed = clipboard_capture_startup_failed;
            state.clipboard_capture_default_output_dir =
                crate::clipboard_capture::default_destination();
            state.poll_clipboard_capture_folder_task();
            state.favorite_view_state_entry_count = self.favorite_view_states.len();
            state.favorite_view_state_active = favorite_view_state_active;
        }

        if let Some(requested) = self.preferences_requested_page.take() {
            if let Some(state) = self.pref_state.as_mut() {
                state.selected = requested.page;
                state.expanded.insert(preference_category(state.selected).0);
                state.right_panel_scroll_generation =
                    state.right_panel_scroll_generation.wrapping_add(1);
                restore_scroll_y = Some(0.0);
                state.pending_anchor = requested.anchor;
                state.highlight = None;
                state.showing_results = false;
                // 項目まで指定された要求は、検索結果から飛んだときと同じ
                // スクロール + 一時強調を通す。ここで別の見せ方を作らない。
            }
        }

        // 毎フレーム refresh: auto-bypass されたスロットを取得して PreferencesState に反映。
        // VST3 ページ下部の赤字警告表示用。最新状態を見せたいので毎フレーム更新する
        // (= ユーザーが手動で再 ON した瞬間に警告が消える等、即時反映)。
        #[cfg(windows)]
        if let Some(state) = self.pref_state.as_mut() {
            let sample_rate = self.dsp_bridge.sample_rate();
            state.vst3_auto_bypassed = self
                .dsp_bridge
                .slots()
                .into_iter()
                .filter(|s| s.auto_bypassed_for_latency && s.bypass)
                .map(|s| {
                    let ms = if sample_rate > 0 {
                        s.latency_samples as f64 / sample_rate as f64 * 1000.0
                    } else {
                        0.0
                    };
                    (s.plugin_name.unwrap_or_else(|| "(不明)".to_string()), ms)
                })
                .collect();
        }

        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let mut settings_window = None;

        let transfer_dialog_open = self.preferences_transfer_dialog_open();
        let collection_reorder_open = self.collection_reorder_open();
        let operation_script_confirm_open = self
            .pref_state
            .as_ref()
            .is_some_and(|state| state.operation_script_confirmation.is_some());
        let child_blocks_parent = self.preferences_child_blocks_parent(ctx);
        let popup_key = egui::Id::unique("preferences_blocking_child");
        let first_blocking_pass = ctx.data_mut(|data| {
            let previous = data.get_temp::<bool>(popup_key).unwrap_or(false);
            data.insert_temp(popup_key, child_blocks_parent);
            child_blocks_parent && !previous
        });
        if first_blocking_pass {
            egui::Popup::close_all(ctx);
        }
        let child_escape = self.dialog_escape_pressed(ctx);
        let dialog_pos = ctx.content_rect().min + egui::vec2(60.0, 40.0);
        let safe_rect = ctx.content_rect().shrink2(egui::vec2(24.0, 32.0));
        let safe_size = safe_rect.size().max(egui::Vec2::ZERO);
        let size_key = egui::Id::unique("preferences_window_size").with(ctx.viewport_id());
        let previous_size = ctx.data_mut(|data| data.get_temp::<PreferencesWindowSize>(size_key));
        let screen_changed = previous_size.is_some_and(|size| size.screen != safe_size);
        let mut minimum_size = egui::vec2(PREFERENCES_MIN_WIDTH, 0.0);
        if screen_changed {
            minimum_size = minimum_size.max(previous_size.unwrap().desired);
        }
        let enter_pressed = !child_blocks_parent && self.dialog_enter_pressed(ctx);
        let escape_pressed = !child_blocks_parent && child_escape;

        let dialog_started = crate::perf::is_enabled().then(std::time::Instant::now);
        let mut dialog_page = None;
        let window_response = egui::Window::new("環境設定")
            .drag_area(egui::WindowDrag::Anywhere)
            .close_button_enabled(!child_blocks_parent)
            .movable(!child_blocks_parent)
            .resizable(!child_blocks_parent)
            .open(&mut open)
            .collapsible(false)
            .default_pos(dialog_pos)
            .default_size([720.0, 520.0])
            .min_size(minimum_size.min(safe_size))
            .max_size(safe_size)
            .constrain_to(safe_rect)
            .show(ctx, |ui| {
                // max_rect is Resize's content budget, without the window frame.
                let observed = ui.max_rect().size();
                if child_blocks_parent {
                    super::modal_backdrop::disable_without_fade(ui);
                }
                let state = self.pref_state.as_mut().unwrap();
                #[cfg(windows)]
                {
                    state.audio_plugin_startup = self.audio_plugin_migration.gate();
                }
                state.poll_external_tool_workers(ctx);
                let lifecycle = self.ai_runtime_init.trt_worker_lifecycle();
                state.saved_ai_backend = self
                    .settings
                    .ai_backend
                    .as_deref()
                    .and_then(crate::ai::AiBackend::from_str)
                    .unwrap_or_default();
                if state.selected == PreferencesPage::AiBackend && state.trt_pack_installed {
                    state.trt_builtin_engines = lifecycle.builtin_engine_set();
                    if state.trt_builtin_engines.is_none() {
                        lifecycle.request_builtin_engine_set();
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(100));
                    }
                }
                state.trt_worker_phase = lifecycle.snapshot().phase;
                if trt_current_backend_needs_repaint(state.selected, state.trt_worker_phase) {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                }
                if state.ui_font_catalog_started {
                    state.poll_ui_font_tasks(ctx);
                }

                // ── メインエリア: 左ツリー + 右パネル ──
                let draw_footer = |ui: &mut egui::Ui, state: &PreferencesState| {
                    draw_preferences_footer(
                        ui,
                        state,
                        collection_reorder_open,
                        transfer_dialog_open,
                    )
                };
                let footer =
                    super::measured_footer::MeasuredFooter::new(ui, |ui| draw_footer(ui, state));
                let available = ui.available_size();
                let main_height = footer.body_height_at_least(ui, 200.0);
                let tree_width = 180.0;

                // StripBuilder の代わりに手動で左右分割
                // 左ツリーを child_ui で配置し、残りを右パネルにする
                let outer_rect = ui.available_rect_before_wrap();
                let left_rect =
                    egui::Rect::from_min_size(outer_rect.min, egui::vec2(tree_width, main_height));
                let right_rect = egui::Rect::from_min_size(
                    egui::pos2(outer_rect.min.x + tree_width + 8.0, outer_rect.min.y),
                    egui::vec2(
                        (outer_rect.width() - tree_width - 8.0).max(100.0),
                        main_height,
                    ),
                );

                // 左ツリー
                let mut left_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(left_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                let selected_before_tree = state.selected;
                let search_field = draw_preference_search(&mut left_ui, state);
                let tree_height = left_ui.available_height().max(0.0);
                egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .id_salt("pref_tree")
                    .max_height(tree_height)
                    .auto_shrink([false, false])
                    .show(&mut left_ui, |ui| {
                        ui.set_min_width(tree_width - 12.0);
                        draw_tree(ui, state);
                    });
                super::measured_footer::MeasuredFooter::record_body(ui, left_ui.min_rect());
                advance_preferences_scroll_generation(
                    selected_before_tree,
                    state.selected,
                    &mut state.right_panel_scroll_generation,
                );
                if selected_before_tree != state.selected {
                    restore_scroll_y = None;
                }

                // 区切り線
                let sep_x = outer_rect.min.x + tree_width + 3.0;
                ui.painter().vline(
                    sep_x,
                    outer_rect.min.y..=outer_rect.min.y + main_height,
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );

                let mut right_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                // 右パネルは solid スクロールバーで実幅を確保する。既定の floating
                // スクロールバーは本文上に重なるため、右端ボタンや区切り線が読みにくくなる。
                right_ui.spacing_mut().scroll = pref_panel_scroll_style();
                let mut command_capture_waiting = false;
                if enter_pressed
                    && state.showing_results
                    && (search_field.has_focus() || ctx.memory(|memory| memory.focused().is_none()))
                {
                    let first = search_preferences(&state.search_query, preference_category)
                        .into_iter()
                        .next();
                    if let Some(entry) = first {
                        select_preference_search_result(state, entry);
                        restore_scroll_y = None;
                    }
                }
                let rendered_page = state.selected;
                let rendered_generation = state.right_panel_scroll_generation;
                let rendered_results = state.showing_results;
                if dialog_started.is_some() {
                    dialog_page = Some((rendered_page, rendered_results));
                }
                let mut scroll = egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .id_salt(("pref_panel", state.right_panel_scroll_generation))
                    .scroll_bar_visibility(
                        egui::containers::scroll_area::ScrollBarVisibility::AlwaysVisible,
                    )
                    .auto_shrink([false, false])
                    .max_height(main_height);
                if let Some(scroll_y) = restore_scroll_y {
                    scroll = scroll.vertical_scroll_offset(scroll_y);
                }
                let output = scroll.show(&mut right_ui, |ui| {
                    ui.set_width(ui.available_width());
                    #[cfg(test)]
                    footer_state_tests::body_input(ui, state, false);
                    command_capture_waiting = state.operation_edit.capturing();
                    if state.showing_results {
                        let query = state.search_query.clone();
                        match draw_preference_search_results(ui, &query) {
                            Some(PreferenceSearchSelection::Page(entry)) => {
                                select_preference_search_result(state, entry);
                            }
                            Some(PreferenceSearchSelection::Window(window)) => {
                                settings_window = Some(window);
                            }
                            None => {}
                        }
                    } else {
                        draw_page(ui, state, enter_pressed);
                    }
                });
                #[cfg(test)]
                ctx.data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("preferences_right_panel_layout"),
                        (
                            rendered_page,
                            crate::test_ui::scroll_layout::ScrollLayout::from_output(&output),
                        ),
                    );
                });
                super::measured_footer::MeasuredFooter::record_body_end(&right_ui);
                // ScrollArea clamps its output against the current content and viewport.
                // Capture before any close path drops the draft; never associate a result
                // list's offset with the page selected by a click inside that list.
                if self.settings.preferences_restore_position
                    && !rendered_results
                    && rendered_page == state.selected
                    && rendered_generation == state.right_panel_scroll_generation
                {
                    self.preferences_view_position.page = rendered_page;
                    self.preferences_view_position.scroll_y = output.state.clamped_offset().y;
                }
                if self.settings.preferences_restore_position {
                    let rendered_page = (!rendered_results
                        && rendered_page == state.selected
                        && rendered_generation == state.right_panel_scroll_generation)
                        .then_some(rendered_page);
                    self.preferences_view_position.in_page = Some(PreferencesInPageView::capture(
                        state,
                        self.preferences_view_position.in_page.as_ref(),
                        rendered_page,
                    ));
                }

                // 全体の高さを確保
                ui.allocate_space(egui::vec2(available.x, main_height));

                // Esc でキャンセル (IME 変換中はスキップ)
                if escape_pressed && !command_capture_waiting {
                    if state.showing_results || !state.search_query.is_empty() {
                        state.search_query.clear();
                        state.showing_results = false;
                    } else {
                        cancel = true;
                    }
                }

                let intent = footer.show(ui, |ui| draw_footer(ui, state));
                apply |= intent.0;
                cancel |= intent.1;
                observed
            });
        if let Some(response) = window_response
            && let Some(observed) = response.inner
        {
            // Window's size setters use the outer footprint, including the frame
            // and title bar. Detect changes in Resize's inner budget, then save
            // the outer size from this same pass for the next screen change.
            let outer_size = response.response.rect.size();
            let mut size = previous_size.unwrap_or(PreferencesWindowSize {
                screen: safe_size,
                desired: egui::vec2(720.0, 520.0).max(outer_size),
                observed,
            });
            if !screen_changed {
                for axis in 0..2 {
                    if observed[axis] != size.observed[axis] {
                        size.desired[axis] = outer_size[axis];
                    }
                }
            }
            size.screen = safe_size;
            size.observed = observed;
            ctx.data_mut(|data| data.insert_temp(size_key, size));
        }

        let child_blocks_parent = child_blocks_parent || self.preferences_child_blocks_parent(ctx);
        if let Some(state) = self.pref_state.as_mut() {
            pages::draw_confirmations(ctx, state, child_escape);
        }

        // A child can be requested after its renderer ran on the previous
        // pass. Discard parent click/close results even before egui's retained
        // modal layer can block an already-held pointer's release.
        if child_blocks_parent {
            apply = false;
            cancel = false;
            open = true;
        }

        if let Some(started) = dialog_started {
            let dialog_ms = started.elapsed().as_secs_f64() * 1000.0;
            let state = self.pref_state.as_ref().unwrap();
            let (page, search_results) =
                dialog_page.unwrap_or((state.selected, state.showing_results));
            crate::perf::event(
                "ui",
                "dialog_frame",
                None,
                self.input_seq,
                &[
                    ("n", self.frame_counter.into()),
                    ("dialog", "preferences".into()),
                    ("page", format!("{page:?}").into()),
                    ("search_results", search_results.into()),
                    ("dialog_ms", dialog_ms.into()),
                ],
            );
        }

        if let Some(state) = self.pref_state.as_ref() {
            self.preferences_right_panel_scroll_sequence = state.right_panel_scroll_generation;
        }
        if let Some(window) = settings_window {
            match window {
                search_index::SettingsWindow::AgentIntegration => {
                    self.open_agent_integration_dialog()
                }
                search_index::SettingsWindow::RemoteConnection => {
                    self.open_remote_connection_dialog()
                }
            }
        }
        if self
            .pref_state
            .as_mut()
            .is_some_and(|state| std::mem::take(&mut state.hq_model_setup_requested))
        {
            self.request_extra_hq_model_setup(ctx);
        }
        if let Some(action) = self
            .pref_state
            .as_mut()
            .and_then(|state| state.user_models.action.take())
        {
            self.apply_user_model_management(ctx, action);
            open = true;
            apply = false;
            cancel = false;
        }
        self.show_user_upscale_models(ctx);
        let external_launch = self
            .pref_state
            .as_mut()
            .and_then(|state| state.external_tool_launch_requested.take());
        if let Some((tool, target)) = external_launch {
            self.queue_external_tool_launch(ctx, &tool, &target);
        }

        let mut close_requested_this_frame = false;
        let submit_diagnostics = self
            .pref_state
            .as_mut()
            .is_some_and(|state| std::mem::take(&mut state.diag_export_submit));
        if submit_diagnostics {
            self.diagnostics_export.submit(ctx);
        }

        self.submit_browser_integration_preferences(ctx);
        // Existing and newly requested children own the entire pass, including
        // a child that closes later below. Use the same boundary as the Window.
        if child_blocks_parent || self.preferences_child_blocks_parent(ctx) {
            apply = false;
            cancel = false;
            open = true;
        }
        let script_confirmation = self
            .pref_state
            .as_ref()
            .and_then(|state| state.operation_script_confirmation);
        if let Some(confirmation) = script_confirmation {
            let enter = self.dialog_enter_pressed(ctx);
            // The initiating frame's Escape belongs to the parent input that
            // opened this child. Only an already-open child may cancel on it.
            let escape = operation_script_confirm_open && self.dialog_escape_pressed(ctx);
            if let Some(accepted) =
                operation_script::draw_confirmation(ctx, confirmation, enter, escape)
            {
                let state = self.pref_state.as_mut().unwrap();
                state.operation_script_confirmation = None;
                if accepted {
                    match confirmation {
                        operation_script::Confirmation::Enable => {
                            state.settings.operation_script_enabled = true;
                            state.settings.operation_script_notice_confirmed = true;
                        }
                        operation_script::Confirmation::Reset => {
                            state.operation_script_actions.reset = true;
                        }
                    }
                }
            }
        }
        let script_actions = self
            .pref_state
            .as_mut()
            .map(|state| std::mem::take(&mut state.operation_script_actions))
            .unwrap_or_default();
        if script_actions.open {
            self.operation_script
                .enqueue_open_user_script(&crate::data_dir::get(), ctx);
        }
        if script_actions.reset {
            self.operation_script
                .enqueue_reset_user_script(&crate::data_dir::get(), ctx);
        }
        if script_actions.reload && self.settings.operation_script_enabled {
            self.operation_script.reload(&crate::data_dir::get(), ctx);
        }
        if apply {
            let state = self.pref_state.as_mut().unwrap();
            let themes = crate::folder_cell_background::newly_painted_low_contrast(
                &self.settings.folder_cell_background,
                &state.settings.folder_cell_background,
            );
            if !themes.is_empty() {
                state.folder_background_confirmation = Some(themes);
                apply = false;
            }
        }
        // The modal owns close/key decisions even in its opening and closing frame.
        if let Some(state) = self.pref_state.as_mut()
            && let Some(themes) = state.folder_background_confirmation.as_ref()
        {
            cancel = false;
            open = true;
            if let Some(confirmed) =
                draw_folder_background_confirm(ctx, &state.settings.folder_cell_background, themes)
            {
                state.folder_background_confirmation = None;
                if confirmed {
                    apply = true;
                } else {
                    let entry = search_index::PREF_SEARCH_INDEX
                        .iter()
                        .find(|entry| entry.anchor == "thumbnail/folder-background")
                        .expect("folder background search entry");
                    select_preference_search_result(state, entry);
                }
            }
        }
        if apply {
            self.apply_preferences_dialog(ctx);
        } else if cancel || !open {
            name_colors::clear_hex_editor(ctx);
            close_requested_this_frame = true;
            self.request_close_preferences_dialog();
        }

        if !close_requested_this_frame && !transfer_dialog_open {
            self.draw_preferences_discard_confirm(ctx);
        }

        let clear_favorite_view_states_requested = self
            .pref_state
            .as_mut()
            .is_some_and(|state| std::mem::take(&mut state.favorite_view_state_clear_requested));
        if clear_favorite_view_states_requested {
            let deleted = self.clear_all_favorite_view_states();
            if !self.book_append_undo_in_progress()
                && let Some(state) = self.pref_state.as_mut()
            {
                state.favorite_view_state_entry_count = self.favorite_view_states.len();
                state.favorite_view_state_clear_result =
                    Some(format!("保存済みの表示状態を {deleted} 件クリアしました。"));
            }
        }

        let mut clear_audio_normalize_requested = false;
        if let Some(ps) = self.pref_state.as_mut() {
            if ps.audio_normalize_clear_requested {
                ps.audio_normalize_clear_requested = false;
                clear_audio_normalize_requested = true;
            }
        }
        if clear_audio_normalize_requested {
            let result = match self.audio_normalize_db.as_ref() {
                Some(db) => match db.clear_all() {
                    Ok(deleted) => {
                        let remaining = db.count();
                        crate::logger::log(format!(
                            "[audio_normalize] cleared {deleted} cached measurements"
                        ));
                        Ok((deleted, remaining))
                    }
                    Err(e) => Err(format!("{e}")),
                },
                None => Err("音量ノーマライズ測定値 DB を開けませんでした".to_string()),
            };

            if let Some(ps) = self.pref_state.as_mut() {
                match result {
                    Ok((deleted, remaining)) => {
                        ps.audio_normalize_entry_count = remaining;
                        ps.audio_normalize_clear_result = Some(format!(
                            "音量ノーマライズ測定値を {deleted} 件削除しました。"
                        ));
                    }
                    Err(err) => {
                        ps.audio_normalize_clear_result =
                            Some(format!("音量ノーマライズ測定値の削除に失敗しました: {err}"));
                    }
                }
            }
        }

        // 履歴と復元ページ: ZIP/PDF 読書位置クリア (one-shot)。
        let mut clear_book_resume_requested = false;
        if let Some(ps) = self.pref_state.as_mut() {
            if ps.book_resume_clear_requested {
                ps.book_resume_clear_requested = false;
                clear_book_resume_requested = true;
            }
        }
        if clear_book_resume_requested {
            self.clear_book_resume_async();
        }

        // 履歴と復元ページ: 検索欄の入力履歴消去 (one-shot)。
        self.apply_search_input_history_clear_request();

        // 履歴と復元ページ: 閲覧履歴クリア (one-shot)。
        self.apply_reading_history_clear_request();

        self.apply_trt_pack_requests(ctx);

        // 「編集用追加ファイルをダウンロード / 更新」ボタンが押されていたら、環境設定を
        // 閉じて editing addon install dialog を開く (TRT と同じ即時実行フロー)。
        if let Some(ps) = self.pref_state.as_mut() {
            if ps.start_editing_addon_install_requested {
                ps.start_editing_addon_install_requested = false;
                self.pref_state = None;
                self.show_preferences = false;
                // 環境設定から明示的に要求したので、このセッションの辞退フラグは解除して
                // 確実に確認ダイアログを開く。
                self.editing_addon_declined_session = false;
                self.editing_addon_install_state =
                    Some(crate::ui_dialogs::editing_addon::EditingAddonInstallState::new());
            }
        }

        // 「編集用追加ファイルを削除」が確定されていたら背景削除する。
        if let Some(ps) = self.pref_state.as_mut() {
            if ps.uninstall_editing_addon_requested {
                ps.uninstall_editing_addon_requested = false;
                self.uninstall_editing_addon_now();
            }
        }

        self.process_vlm_preferences_requests(ctx);
        self.process_tagger_preferences_requests(ctx);
        let (reload_dictionary, open_dictionary_folder) = self
            .pref_state
            .as_mut()
            .map(|state| {
                (
                    std::mem::take(&mut state.auto_tag_dictionary_reload_requested),
                    std::mem::take(&mut state.auto_tag_dictionary_folder_requested),
                )
            })
            .unwrap_or_default();
        if reload_dictionary {
            self.request_auto_tag_dictionary_reload(ctx);
        }
        if open_dictionary_folder {
            self.open_auto_tag_dictionary_folder(ctx);
        }
        self.process_depth_preferences_requests(ctx);
        self.process_manga_preferences_requests(ctx);
        self.process_sana_colorize_preferences_requests(ctx);

        // 「インストール先を開く」が押されていたら Explorer で開く。
        if let Some(ps) = self.pref_state.as_mut() {
            if ps.open_editing_addon_folder_requested {
                ps.open_editing_addon_folder_requested = false;
                self.open_editing_addon_folder();
            }
        }
    }

    pub(crate) fn show_operation_customize_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_operation_customize {
            return;
        }

        if self.operation_customize_state.is_none() {
            let ai_runtime = self.ai_runtime_init.ready_runtime();
            let trt_worker_snapshot = self.ai_runtime_init.trt_worker_lifecycle().snapshot();
            let mut state = PreferencesState::from_settings(
                &self.settings,
                crate::external_tool::LaunchTarget::None,
                ai_runtime.as_deref(),
                trt_worker_snapshot,
                self.audio_normalize_db.is_some(),
                self.audio_normalize_db
                    .as_ref()
                    .map(|db| db.count())
                    .unwrap_or(0),
                self.book_resume_entry_count(),
                self.reading_history_db
                    .as_ref()
                    .map(|db| db.count())
                    .unwrap_or(0),
            );
            state.operation_tab = OperationCustomizeTab::Commands;
            self.operation_customize_state = Some(Box::new(state));
        }

        let child_blocks_parent = self.show_operation_customize_discard_confirm
            || self.operation_customize_reset_confirm_visible()
            || self
                .operation_customize_state
                .as_ref()
                .is_some_and(|s| s.operation_edit.recorder().is_some());
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        // Foreground IME or a transfer Modal owns these events before assignment capture.
        let keyboard_capture_blocked = child_blocks_parent
            || self.ime_input_active(ctx)
            || self.preferences_transfer_dialog_open();
        let escape_pressed = self.dialog_escape_pressed(ctx);
        if escape_pressed
            && !keyboard_capture_blocked
            && !self.show_settings_restore
            && let Some(state) = self.operation_customize_state.as_mut()
            && !state.operation_edit.capturing()
            && state.operation_edit.recorder().is_none()
            && state.operation_edit.take_proposal().is_some()
        {
            Self::consume_dialog_key(ctx, egui::Key::Escape);
        }
        let content_rect = ctx.content_rect();
        let safe_rect = content_rect.shrink2(egui::vec2(24.0, 32.0));
        let safe_size = safe_rect.size().max(egui::vec2(360.0, 300.0));
        let dialog_size = operation_customize::DIALOG_SIZE.min(safe_size);
        let min_dialog_size = egui::vec2(560.0, 420.0).min(safe_size);
        let dialog_rect = egui::Rect::from_center_size(safe_rect.center(), dialog_size);

        let dialog_started = crate::perf::is_enabled().then(std::time::Instant::now);
        egui::Window::new("操作カスタマイズ")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("operation_customize_dialog_v2"))
            .close_button_enabled(!child_blocks_parent)
            .movable(!child_blocks_parent)
            .open(&mut open)
            .collapsible(false)
            .resizable(!child_blocks_parent)
            .default_pos(dialog_rect.min)
            .default_size(dialog_size)
            .min_size(min_dialog_size)
            .max_size(safe_size)
            .constrain_to(safe_rect)
            .show(ctx, |ui| {
                if child_blocks_parent {
                    super::modal_backdrop::disable_without_fade(ui);
                }
                let state = self.operation_customize_state.as_mut().unwrap();

                let intent = operation_customize::contents(ui, state, keyboard_capture_blocked);
                apply |= intent.0;
                cancel |= intent.1;
                operation_customize::apply_footer_intent(state, intent.2);
            });

        if let Some(started) = dialog_started {
            let dialog_ms = started.elapsed().as_secs_f64() * 1000.0;
            let state = self.operation_customize_state.as_ref().unwrap();
            let page = format!("{:?}", state.operation_view.input);
            crate::perf::event(
                "ui",
                "dialog_frame",
                None,
                self.input_seq,
                &[
                    ("n", self.frame_counter.into()),
                    ("dialog", "operation_customize".into()),
                    ("tab", format!("{:?}", state.operation_tab).into()),
                    ("page", page.into()),
                    ("dialog_ms", dialog_ms.into()),
                ],
            );
        }

        if let Some(state) = self.operation_customize_state.as_mut() {
            draw_mouse_gesture_recorder_dialog(ctx, state);
        }

        let share_requested = self
            .operation_customize_state
            .as_mut()
            .is_some_and(|state| std::mem::take(&mut state.operation_view.share_requested));
        if share_requested
            && self
                .operation_customize_state
                .as_ref()
                .is_some_and(|s| !s.operation_share_dirty())
        {
            self.operation_customize_state = None;
            self.show_operation_customize = false;
            self.show_operation_customize_discard_confirm = false;
            self.open_operation_customize_share_dialog();
            return;
        }

        if child_blocks_parent {
            apply = false;
            cancel = false;
            open = true;
        }
        let mut close_requested_this_frame = false;
        if apply {
            if let Some(state) = self.operation_customize_state.take() {
                self.apply_operation_customize_state(state);
            }
            self.show_operation_customize = false;
            self.show_operation_customize_discard_confirm = false;
        } else if cancel || !open {
            close_requested_this_frame = true;
            self.request_close_operation_customize_dialog();
        }

        if !close_requested_this_frame {
            self.draw_operation_customize_discard_confirm(ctx);
            self.draw_operation_customize_reset_confirm(ctx);
        }
    }

    fn operation_customize_edited_bundle(
        &self,
        state: &PreferencesState,
    ) -> crate::operation_customize_share::OperationCustomizeBundle {
        let mut bundle = crate::operation_customize_share::OperationCustomizeBundle::from_settings(
            &state.settings,
        )
        .with_preferences_owned_settings(&self.settings);
        bundle.fullscreen_primary_click = resolve_dialog_edited_value(
            state.initial_fullscreen_primary_click,
            bundle.fullscreen_primary_click,
            self.settings.fullscreen_primary_click,
        );
        bundle.gamepad_enabled = resolve_dialog_edited_value(
            state.initial_gamepad_enabled,
            bundle.gamepad_enabled,
            self.settings.gamepad_enabled,
        );
        bundle.keymap = resolve_dialog_edited_value(
            &state.initial_keymap,
            &bundle.keymap,
            &self.settings.keymap,
        )
        .clone();
        let wheel_settings = resolve_dialog_edited_value(
            state.initial_video_normal_wheel_settings,
            bundle.ring_shortcuts.video_normal_wheel_settings(),
            self.settings.ring_shortcuts.video_normal_wheel_settings(),
        );
        let seekbar_wheel_settings = resolve_dialog_edited_value(
            state.initial_ring_shortcuts.seekbar_wheel_settings(),
            bundle.ring_shortcuts.seekbar_wheel_settings(),
            self.settings.ring_shortcuts.seekbar_wheel_settings(),
        );
        // Resolve the shared wheel triple separately from the remaining ring
        // group. Editing only the wheel must not discard an imported ring map.
        let mut edited_ring = bundle.ring_shortcuts.clone();
        let mut live_ring = self.settings.ring_shortcuts.clone();
        edited_ring.set_video_normal_wheel_settings(state.initial_video_normal_wheel_settings);
        live_ring.set_video_normal_wheel_settings(state.initial_video_normal_wheel_settings);
        edited_ring
            .set_seekbar_wheel_settings(state.initial_ring_shortcuts.seekbar_wheel_settings());
        live_ring.set_seekbar_wheel_settings(state.initial_ring_shortcuts.seekbar_wheel_settings());
        bundle.ring_shortcuts =
            resolve_dialog_edited_value(&state.initial_ring_shortcuts, &edited_ring, &live_ring)
                .clone();
        bundle
            .ring_shortcuts
            .set_video_normal_wheel_settings(wheel_settings);
        bundle
            .ring_shortcuts
            .set_seekbar_wheel_settings(seekbar_wheel_settings);
        bundle
    }

    fn apply_operation_customize_state(&mut self, state: Box<PreferencesState>) {
        let bundle = self.operation_customize_edited_bundle(&state);
        self.apply_operation_customize_bundle_with_screens(bundle, state.assignment_screens);
    }

    pub(crate) fn apply_operation_customize_bundle(
        &mut self,
        bundle: crate::operation_customize_share::OperationCustomizeBundle,
    ) {
        self.apply_operation_customize_bundle_with_screens(
            bundle,
            crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
        );
    }

    fn apply_operation_customize_bundle_with_screens(
        &mut self,
        mut bundle: crate::operation_customize_share::OperationCustomizeBundle,
        opened: &[crate::keymap::OperationScreenId],
    ) {
        let old_keymap_settings = self.settings.keymap.clone();
        let old_ring_shortcuts = self.settings.ring_shortcuts.clone();
        bundle.ring_shortcuts.sanitize_with_screens(opened);
        bundle.apply_to(&mut self.settings);

        if old_keymap_settings != self.settings.keymap {
            let keymap = crate::keymap::Keymap::from_settings(&self.settings.keymap);
            for warning in keymap.warnings() {
                crate::logger::log(format!("[keymap] {warning}"));
            }
            keymap.install_global_native_video_shortcuts();
            self.keymap = keymap;
            #[cfg(windows)]
            {
                self.native_overlay_shortcut_help_cache = None;
            }
        }
        if old_ring_shortcuts != self.settings.ring_shortcuts {
            #[cfg(windows)]
            {
                self.set_native_video_ring_guide_overlay(None);
                self.set_native_video_ring_picker_overlay(None);
                self.sync_all_native_chrome_policy();
            }
        }
        self.settings.save();
    }

    /// 編集用追加パック削除フロー本体。
    /// - `active.json` を即削除 (= `addon_status()` が即 Missing になる、フォントは次回ベイクで外れる)
    /// - フォントキャッシュを無効化
    /// - 大きいモデルを含む `packs/` / `downloads/` の削除は背景 thread (UI を止めない、CLAUDE.md)
    pub(crate) fn uninstall_editing_addon_now(&mut self) {
        // 1. active pointer を先に外す (= 機能側は即「未導入」扱いになる)。
        let _ = std::fs::remove_file(crate::editing_addon::active_pointer_path());
        // 2. フォント / 被写体マットキャッシュ無効化。
        //    active pointer を外した後なので refresh は None になり、被写体マスク生成が即 disabled になる。
        self.invalidate_comic_fonts(crate::app::comic_fonts::FontInvalidation::SourcesChanged);
        // フォントソースが変わったので見本 / オノマトペプレビュー + 焼き済み注釈
        // (comic_cache) も無効化する (Codex P2)。
        self.font_sample_cache.clear();
        self.font_sample_failed.clear();
        self.onomatopoeia_thumb_cache.clear();
        self.mark_comic_dirty();
        // フォントソースは全ページに影響するので、比較 (Wipe/Diff) のピン留め側を含む準備済み
        // ピクセルも無効化する (mark_comic_dirty は現在ページしか落とさない、Codex P2)。
        self.invalidate_all_compare_prepared();
        self.refresh_subject_matte_path();
        crate::logger::log(
            "[editing pack] 削除を開始 (active.json 解除 + フォント/被写体マットキャッシュ無効化)"
                .to_string(),
        );
        // 3. pack ディレクトリ / DL 残骸の削除は背景 thread に逃がす
        //    (BiRefNet ~490MB を含むため remove_dir_all は数秒かかり得る)。
        let packs = crate::editing_addon::packs_root();
        let downloads = crate::editing_addon::downloads_dir();
        std::thread::Builder::new()
            .name("editing-pack-uninstall".to_string())
            .spawn(move || {
                for dir in [packs, downloads] {
                    match std::fs::remove_dir_all(&dir) {
                        Ok(()) => crate::logger::log(format!(
                            "[editing pack] 削除しました: {}",
                            dir.display()
                        )),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => crate::logger::log(format!(
                            "[editing pack] 削除に失敗: {} ({e})",
                            dir.display()
                        )),
                    }
                }
            })
            .ok();
    }

    /// 編集用追加パックのインストール先 (`%APPDATA%/mimageviewer/addons/editing/`) を
    /// Explorer で開く。未作成なら作ってから開く。
    pub(crate) fn open_editing_addon_folder(&mut self) {
        let dir = crate::editing_addon::addon_root();
        let _ = std::fs::create_dir_all(&dir);
        crate::ui_helpers::open_external_player(&dir);
    }

    /// 取得・更新・削除の要求を一度消費し、画面の所有者との重複を防ぐ。
    pub(crate) fn apply_trt_pack_requests(&mut self, ctx: &egui::Context) {
        let Some(state) = self.pref_state.as_mut() else {
            return;
        };
        // 要求は先に消費する。取得の画面が存在する間は終端の表示中も含め保留しない。
        let operation = state.trt_install_requested.take();
        let uninstall = std::mem::take(&mut state.uninstall_trt_pack_requested);
        if operation.is_none() && !uninstall {
            return;
        }
        if self.trt_install_state.is_some() {
            crate::logger::log(
                "[AI] TensorRT 取得の画面があるため削除・取得・更新の要求を破棄しました",
            );
            return;
        }
        if self
            .ai_runtime_init
            .trt_worker_lifecycle()
            .snapshot()
            .is_pack_uninstalling()
        {
            if operation == Some(crate::ai::tensorrt_installer::InstallOperation::Install) {
                state.trt_install_requested = operation;
                // 遅延予約は各passで初期化される。保持し直したpassで必ず予約し、
                // 最終passの累積番号を持つcallbackをeframeへ渡す。
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            } else {
                crate::logger::log("[AI] TensorRT 削除中のため削除・更新の要求を破棄しました");
            }
            return;
        }
        if uninstall {
            let _ = self.uninstall_trt_pack_now();
            return;
        }
        if let Some(operation) = operation {
            // 新規取得は従来の入口。更新では環境設定を閉じず未保存の編集を保持する。
            let target_sm = if operation == crate::ai::tensorrt_installer::InstallOperation::Install
            {
                self.pref_state = None;
                self.show_preferences = false;
                #[cfg(not(test))]
                let sm = crate::gpu_info::query_primary_gpu_sm();
                #[cfg(test)]
                let sm = None; // headlessの要求受付テストではGPUを照会しない。
                sm
            } else {
                None // 更新の既存パック確認は取得thread。UIでGPUやファイルを調べない。
            };
            self.trt_install_state = Some(match operation {
                crate::ai::tensorrt_installer::InstallOperation::Install => {
                    crate::ui_dialogs::trt_install::TrtInstallState::new(target_sm)
                }
                crate::ai::tensorrt_installer::InstallOperation::Update => {
                    crate::ui_dialogs::trt_install::TrtInstallState::for_operation(
                        target_sm, operation,
                    )
                }
            });
        }
    }

    /// TRT パック削除。lifecycleのretire barrierの後でだけ背景threadがファイルを消す。
    pub(crate) fn uninstall_trt_pack_now(&mut self) -> bool {
        // Install completion atomically publishes the new pack before notifying App. Do not let
        // a pre-existing install dialog race that publish with directory removal. New install
        // install requests remain on the preferences draft until PackUninstalling ends.
        if self.trt_install_state.is_some() {
            crate::logger::log("[AI] TensorRT インストール処理中のためパック削除を開始しません");
            return false;
        }
        // 1. 新しい route/start を先に止める。permit の barrier は既存 route lease と
        // lifecycle start task、reaper の child shutdown がすべて終わった時だけ開く。
        let lifecycle = self.ai_runtime_init.trt_worker_lifecycle();
        let Some(uninstall_permit) = lifecycle.begin_pack_uninstall() else {
            crate::logger::log("[AI] TensorRT 削除は既に終了処理中のため開始しません");
            return false;
        };
        self.trt_worker_notice = None;

        // 2. live settings を DirectML に固定 → save (UI thread、瞬時)
        let was_trt =
            self.settings.ai_backend.as_deref() == Some(crate::ai::AiBackend::TensorRt.as_str());
        if was_trt {
            self.settings.ai_backend = Some(crate::ai::AiBackend::DirectMl.as_str().to_string());
            self.settings.save();
            crate::logger::log(
                "[AI] AI バックエンドを DirectML に切替しました (TRT パック削除後)".to_string(),
            );
        }
        if let Some(state) = self.pref_state.as_mut() {
            state.trt_pack_installed = false;
            state.trt_sizes_pending = None;
            state.trt_builtin_engines = None;
            state.trt_pack_size_mib = 0;
            state.trt_engine_cache_size_mib = 0;
            state.trt_worker_phase = crate::ai::trt_worker_lifecycle::TrtWorkerPhase::Disabled;
            state.current_runtime_fallback_reason = None;
            state.settings.ai_backend = Some(crate::ai::AiBackend::DirectMl.as_str().to_string());
        }

        // 3. ファイル削除は背景 thread に逃がす。PackUninstalling 中の新規取得要求は
        // 同じ環境設定で保持し、完了後に確認画面へ進む。更新要求は破棄する。
        // backend/pack rearm も owner が削除完了まで start しない。
        let pack_dir = crate::ai::tensorrt_pack::pack_dir();
        let engine_cache_dir = crate::ai::tensorrt_pack::engine_cache_dir();
        let uninstall_work = std::sync::Arc::new(std::sync::Mutex::new(Some((
            uninstall_permit,
            pack_dir,
            engine_cache_dir,
        ))));
        let worker_work = std::sync::Arc::clone(&uninstall_work);
        let spawned = std::thread::Builder::new()
            .name("trt-pack-uninstall".to_string())
            .spawn(move || {
                let Some((permit, pack_dir, engine_cache_dir)) = worker_work
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .take()
                else {
                    return;
                };
                permit.wait_for_retirement();
                if !permit.is_current() {
                    crate::logger::log(
                        "[AI] TensorRT 削除は lifecycle revision 更新後のため破棄しました",
                    );
                    return;
                }
                for dir in [pack_dir, engine_cache_dir] {
                    match std::fs::remove_dir_all(&dir) {
                        Ok(()) => {
                            crate::logger::log(format!(
                                "[AI] TensorRT を削除しました: {}",
                                dir.display()
                            ));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => {
                            crate::logger::log(format!(
                                "[AI] TensorRT 削除に失敗: {} ({e})",
                                dir.display()
                            ));
                        }
                    }
                }
                permit.complete();
            });
        if let Err(error) = spawned {
            crate::logger::log(format!(
                "[AI] TensorRT 削除 worker を開始できませんでした: {error}"
            ));
            if let Some((permit, _, _)) = uninstall_work
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
            {
                permit.complete();
            }
        }
        true
    }
}

// ── ツリー描画 ──────────────────────────────────────────────────

fn draw_operation_customize_tabs(ui: &mut egui::Ui, state: &mut PreferencesState) {
    operation_customize::tabs(ui, state);
}
fn draw_operation_customize_page(ui: &mut egui::Ui, state: &mut PreferencesState, blocked: bool) {
    operation_customize::draw(ui, state, blocked);
}

fn draw_tree(ui: &mut egui::Ui, state: &mut PreferencesState) {
    for cat in TREE {
        if cat.children.is_empty() {
            // リーフカテゴリ（直接ページを持つ）
            if let Some(page) = cat.page {
                let selected = state.selected == page;
                if ui.selectable_label(selected, cat.label).clicked() {
                    state.selected = page;
                    state.showing_results = false;
                }
            }
        } else {
            // 子を持つカテゴリ
            let is_expanded = state.expanded.contains(cat.label);
            let icon = if is_expanded { "▼ " } else { "▶ " };
            let header_text = format!("{}{}", icon, cat.label);

            // カテゴリヘッダ: クリックで展開/折り畳み
            // カテゴリ自体がページを持つ場合は選択もする
            let is_cat_selected = cat.page.is_some_and(|p| state.selected == p);
            let resp =
                ui.selectable_label(is_cat_selected, egui::RichText::new(header_text).strong());
            if resp.clicked() {
                if is_expanded {
                    state.expanded.remove(cat.label);
                } else {
                    state.expanded.insert(cat.label);
                }
                if let Some(page) = cat.page {
                    state.selected = page;
                    state.showing_results = false;
                } else if !is_expanded
                    && !cat.children.contains(&state.selected)
                    && let Some(&first_child) = cat.children.first()
                {
                    state.selected = first_child;
                    state.showing_results = false;
                }
            }

            // 子ページ
            if is_expanded {
                for &child in cat.children {
                    let selected = state.selected == child;
                    let text = format!("    {}", child.label());
                    if ui.selectable_label(selected, text).clicked() {
                        state.selected = child;
                        state.showing_results = false;
                    }
                }
            }
        }
    }
}

// ── 右パネル ページ描画 ─────────────────────────────────────────

fn draw_page(ui: &mut egui::Ui, state: &mut PreferencesState, enter_pressed: bool) {
    ui.heading(state.selected.label());
    ui.add_space(8.0);

    match state.selected {
        PreferencesPage::General => page_general(ui, state),
        PreferencesPage::Font => page_font(ui, state),
        PreferencesPage::Startup => page_startup(ui, state),
        PreferencesPage::ExternalTools => page_external_tools(ui, state),
        PreferencesPage::ExplorerIntegration => page_explorer_integration(ui, state),
        PreferencesPage::Thumbnail => page_thumbnail(ui, state),
        PreferencesPage::Slideshow => page_slideshow(ui, state),
        PreferencesPage::Capture => page_capture(ui, state),
        PreferencesPage::ClipboardCapture => page_clipboard_capture(ui, state),
        PreferencesPage::BrowserIntegration => browser_integration::page(ui, state),
        PreferencesPage::BakeStage => page_bake_stage(ui, state),
        PreferencesPage::CreativeLut => page_creative_lut(ui, state),
        PreferencesPage::MenuLayout => page_menu_layout(ui, state),
        PreferencesPage::ContextMenuLayout => page_context_menu_layout(ui, state),
        PreferencesPage::Parallelism => page_parallelism(ui, state),
        PreferencesPage::Prefetch => page_prefetch(ui, state),
        PreferencesPage::GpuMemory => page_gpu_memory(ui, state),
        PreferencesPage::AiBackend => page_ai_backend(ui, state),
        PreferencesPage::AiCaption => page_ai_caption(ui, state),
        PreferencesPage::AiTagging => page_ai_tagging(ui, state),
        PreferencesPage::DepthAddon => page_depth_addon(ui, state),
        PreferencesPage::MangaAddon => page_manga_addon(ui, state),
        PreferencesPage::SanaColorizeAddon => page_sana_colorize_addon(ui, state),
        PreferencesPage::Cache => page_cache(ui, state),
        PreferencesPage::Folder => page_folder(ui, state),
        PreferencesPage::Book => page_book(ui, state),
        PreferencesPage::DuplicateFiles => page_duplicate_files(ui, state),
        PreferencesPage::FileTypeVisibility => page_file_type_visibility(ui, state),
        PreferencesPage::ExifDisplay => page_exif_display(ui, state, enter_pressed),
        PreferencesPage::SpreadMode => page_spread_mode(ui, state),
        PreferencesPage::PlaybackResume => page_playback_resume(ui, state),
        PreferencesPage::SusiePlugins => page_susie_plugins(ui, state),
        PreferencesPage::RawDevelop => page_raw_develop(ui, state),
        PreferencesPage::IndexerSpeed => page_indexer_speed(ui, state),
        PreferencesPage::TrayResidency => page_tray_residency(ui, state),
        PreferencesPage::Rating => page_rating(ui, state),
        PreferencesPage::UpdateCheck => page_update_check(ui, state),
        PreferencesPage::Video => page_video(ui, state),
        PreferencesPage::Vst3 => page_vst3(ui, state),
        PreferencesPage::EditingAddon => page_editing_addon(ui, state),
        PreferencesPage::OperationScript => operation_script::page(ui, state),
        PreferencesPage::Developer => page_developer(ui, state),
    }
}

// 個別ページ実装は `preferences/pages.rs` に分離。

pub(crate) fn draw_raw_settings_snapshot_fixture(ui: &mut egui::Ui) {
    let mut state = PreferencesState::from_settings(
        &Settings::default(),
        crate::external_tool::LaunchTarget::None,
        None,
        crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot(),
        false,
        0,
        0,
        0,
    );
    state.selected = PreferencesPage::RawDevelop;
    draw_page(ui, &mut state, false);
}

pub fn draw_book_cover_only_snapshot_fixture(ui: &mut egui::Ui) {
    let mut state = PreferencesState::from_settings(
        &Settings {
            cache_book_cover_only: true,
            ..Settings::default()
        },
        crate::external_tool::LaunchTarget::None,
        None,
        crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot(),
        false,
        0,
        0,
        0,
    );
    pages::book_cover_only_setting(ui, &mut state);
}

pub fn draw_file_type_visibility_snapshot_fixture(ui: &mut egui::Ui) {
    let mut state = PreferencesState::from_settings(
        &Settings::default(),
        crate::external_tool::LaunchTarget::None,
        None,
        crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot(),
        false,
        0,
        0,
        0,
    );
    state.selected = PreferencesPage::FileTypeVisibility;
    state
        .settings
        .file_type_visibility
        .excluded_categories
        .insert(crate::file_type_visibility::FileTypeCategory::Raw);
    state
        .settings
        .file_type_visibility
        .excluded_extensions
        .insert("png".into());
    draw_page(ui, &mut state, false);
}

/// Exercises the real draft, controls, OK handler, and SQLite persistence for
/// the fullscreen handler tests. The caller supplies a disposable App test profile.
#[cfg(test)]
pub(crate) fn commit_in_page_scroll_preferences_ui_for_test(
    app: &mut App,
    data_dir: &Path,
) -> Settings {
    use crate::settings::{
        FullscreenNScrollOrder, FullscreenUpDownKeyAction, FullscreenWheelAction,
    };
    use egui_kittest::kittest::Queryable;

    app.open_preferences_page(PreferencesPage::SpreadMode);
    {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app| app.show_preferences_dialog(&root_ui.ctx().clone()),
                &mut *app,
            );
        harness.run_steps(3);
        for (label, selected) in [
            ("上下キー", "ページ内スクロール"),
            ("通常のホイール", "ページ内スクロール"),
            ("N 字スクロールの順序", "横優先 (Z 字)"),
        ] {
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, label)
                .scroll_to_me();
            harness.run_steps(3);
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, label)
                .click();
            harness.run_steps(3);
            harness
                .get_by_role_and_label(egui::accesskit::Role::Button, selected)
                .click();
            harness.run_steps(3);
        }
        let draft = &harness.state().pref_state.as_ref().unwrap().settings;
        assert_eq!(
            draft.fullscreen_up_down_key_action,
            FullscreenUpDownKeyAction::InPageScroll
        );
        assert_eq!(
            draft.fullscreen_wheel_action,
            FullscreenWheelAction::InPageScroll
        );
        assert_eq!(
            draft.fullscreen_n_scroll_order,
            FullscreenNScrollOrder::HorizontalFirst
        );
        assert_eq!(
            harness.state().settings.fullscreen_up_down_key_action,
            FullscreenUpDownKeyAction::PageTurn
        );
        assert_eq!(
            harness.state().settings.fullscreen_wheel_action,
            FullscreenWheelAction::PageTurn
        );
        assert_eq!(
            harness.state().settings.fullscreen_n_scroll_order,
            FullscreenNScrollOrder::VerticalFirst
        );
        // This is the production OK route: prepare_preferences_state_settings_for_commit,
        // install_preferences_settings, and save are called by apply_preferences_dialog.
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().show_preferences);
    }
    assert_eq!(
        app.settings.fullscreen_up_down_key_action,
        FullscreenUpDownKeyAction::InPageScroll
    );
    assert_eq!(
        app.settings.fullscreen_wheel_action,
        FullscreenWheelAction::InPageScroll
    );
    assert_eq!(
        app.settings.fullscreen_n_scroll_order,
        FullscreenNScrollOrder::HorizontalFirst
    );
    let db = crate::settings_db::SettingsDb::open(data_dir).unwrap();
    let persisted = db.load_into_settings().unwrap();
    assert_eq!(
        persisted.fullscreen_up_down_key_action,
        app.settings.fullscreen_up_down_key_action
    );
    assert_eq!(
        persisted.fullscreen_wheel_action,
        app.settings.fullscreen_wheel_action
    );
    assert_eq!(
        persisted.fullscreen_n_scroll_order,
        app.settings.fullscreen_n_scroll_order
    );
    persisted
}

fn trt_current_backend_needs_repaint(
    page: PreferencesPage,
    phase: crate::ai::trt_worker_lifecycle::TrtWorkerPhase,
) -> bool {
    page == PreferencesPage::AiBackend
        && phase == crate::ai::trt_worker_lifecycle::TrtWorkerPhase::Starting
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section1202_inline_operation_editor_reopens_inside_parent_and_receives_input() {
        use crate::keymap::KeyAction;
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1800.0, 1100.0))
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run();
        let action = KeyAction::GridCopyFiles;
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .operation_view
            .filters
            .command_filter = crate::keymap::compact_key_action_label(action);
        h.run();
        let row = format!(
            "操作を選ぶ: {} / {}",
            action.context().description(),
            crate::keymap::compact_key_action_label(action)
        );
        h.query_all_by_label_contains(&row).next().unwrap().click();
        h.run();
        let parent = egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("operation_customize_dialog_v2"),
        );
        let before = serde_json::to_value(
            &h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings,
        )
        .unwrap();
        for _ in 0..2 {
            h.get_by_label("キーを追加").scroll_to_me();
            h.run();
            let button = h.get_by_label("キーを追加");
            let id = unsafe {
                egui::Id::from_high_entropy_bits(
                    (u128::from(button.accesskit_node().id()) >> 64) as u64,
                )
            };
            assert_eq!(h.ctx.read_response(id).unwrap().layer_id, parent);
            button.click();
            h.run();
            assert!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .operation_edit
                    .key_open()
            );
            h.get_by_label("キー 1");
            h.get_by_label("キーを追加").scroll_to_me();
            h.run();
            h.get_by_label("キーを追加").click();
            h.run();
            let state = h.state().operation_customize_state.as_ref().unwrap();
            assert!(!state.operation_edit.key_open());
            assert!(!state.operation_edit.capturing());
            assert!(h.query_by_label("キー 1").is_none());
            assert_eq!(serde_json::to_value(&state.settings).unwrap(), before);
            assert!(h.state().show_operation_customize);
        }
    }

    #[test]
    fn trt_1159_current_backend_repaint_only_while_visible_and_starting() {
        use crate::ai::trt_worker_lifecycle::TrtWorkerPhase;

        for page in [PreferencesPage::AiBackend, PreferencesPage::General] {
            for (phase, starting) in [
                (TrtWorkerPhase::Disabled, false),
                (TrtWorkerPhase::Eligible, false),
                (TrtWorkerPhase::Starting, true),
                (TrtWorkerPhase::Attached, false),
                (TrtWorkerPhase::Failed, false),
            ] {
                assert_eq!(
                    trt_current_backend_needs_repaint(page, phase),
                    page == PreferencesPage::AiBackend && starting,
                    "page={page:?}, phase={phase:?}"
                );
            }
        }
    }

    #[test]
    fn trt_stage2c_size_result_refreshes_only_pack_projection() {
        let mut state = PreferencesState::for_trt_ui_test(&Settings::default());
        state.settings.ai_backend = Some("cpu".into());
        state.trt_install_succeeded(false, Some("directml"));
        let (tx, rx) = std::sync::mpsc::channel();
        state.trt_sizes_pending = Some(rx);
        tx.send((2247, 305)).unwrap();
        assert_eq!(state.poll_trt_sizes(&egui::Context::default()), None);
        assert_eq!(
            (state.trt_pack_size_mib, state.trt_engine_cache_size_mib),
            (2247, 305)
        );
        assert!(state.trt_sizes_pending.is_none());
        assert!(state.trt_pack_installed);
        assert_eq!(state.settings.ai_backend.as_deref(), Some("cpu"));
    }

    #[test]
    fn trt_stage2c_pending_backend_change_is_independent_of_worker_activity() {
        use crate::ai::AiBackend;
        use crate::ai::trt_worker_lifecycle::TrtWorkerPhase;

        let mut settings = Settings::default();
        settings.ai_backend = Some("tensorrt".into());
        let mut state = PreferencesState::for_trt_ui_test(&settings);
        for phase in [
            TrtWorkerPhase::Disabled,
            TrtWorkerPhase::Eligible,
            TrtWorkerPhase::Starting,
            TrtWorkerPhase::Attached,
            TrtWorkerPhase::Failed,
        ] {
            state.trt_worker_phase = phase;
            assert!(!state.ai_backend_change_pending(AiBackend::TensorRt));
            assert!(state.ai_backend_change_pending(AiBackend::DirectMl));
        }
    }

    fn assert_empty_preferences_lut_transaction(state: &PreferencesState) {
        match &state.creative_lut_transaction.state {
            CreativeLutTransactionState::Editing { created, removed } => {
                assert!(created.is_empty());
                assert!(removed.is_empty());
            }
            CreativeLutTransactionState::Committed => panic!("new draft was already committed"),
        }
    }

    fn assert_no_preferences_display_enrichment(state: &PreferencesState) {
        assert_eq!(state.gpu_vendor, None);
        assert_eq!(state.vram_mib, None);
        assert_eq!(
            state.trt_worker_phase,
            crate::ai::trt_worker_lifecycle::TrtWorkerPhase::Disabled
        );
        assert_eq!(state.current_runtime_fallback_reason, None);
        assert!(!state.trt_pack_installed);
        assert_eq!(state.trt_pack_size_mib, 0);
        assert_eq!(state.trt_engine_cache_size_mib, 0);
        assert_eq!(
            state.editing_addon_status,
            crate::editing_addon::AddonStatus::Missing
        );
        assert_eq!(state.editing_addon_size_mib, 0);
        assert_eq!(state.editing_addon_font_count, 0);
        assert!(state.editing_addon_subject_model.is_empty());
        assert_eq!(state.clipboard_capture_default_output_dir, None);
        assert!(!state.audio_normalize_db_available);
        assert_eq!(state.audio_normalize_entry_count, 0);
        assert_eq!(state.book_resume_entry_count, 0);
        assert_eq!(state.reading_history_entry_count, 0);
        assert_eq!(state.favorite_view_state_entry_count, 0);
        assert!(!state.ui_font_catalog_started);
    }

    #[test]
    fn preferences_commit_initializer_uses_standard_snapshot_and_empty_transaction() {
        use crate::settings::FavoriteViewState;
        let common = preference_view_state_variant(0);
        let favorite = preference_view_state_variant(1);
        let mut settings = Settings::default();
        settings.parallelism = Parallelism::Manual(7);
        settings.ring_shortcuts.video_normal_wheel_action =
            crate::ring_shortcut::VideoNormalWheelActionId::AdjustVolume;
        settings.book_root = Some(PathBuf::from(r"C:\sentinel\books"));
        common.apply_to_settings(&mut settings);
        settings.apply_favorite_view_overlay(uuid::Uuid::new_v4(), &favorite);
        let expected = settings.preferences_snapshot();
        let display_calls = PREFERENCES_DISPLAY_ENRICHMENT_CALLS.with(|calls| calls.get());

        let state = PreferencesState::for_commit(
            &settings,
            #[cfg(windows)]
            &[],
        );

        assert_eq!(
            serde_json::to_value(&state.settings).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        assert_eq!(FavoriteViewState::from_settings(&state.settings), common);
        assert_eq!(state.settings.active_favorite_view_id(), None);
        assert_eq!(
            state.initial_video_normal_wheel_settings.action,
            crate::ring_shortcut::VideoNormalWheelActionId::AdjustVolume
        );
        assert!(!state.video_media_memory_clear_requested);
        assert_empty_preferences_lut_transaction(&state);
        #[cfg(windows)]
        assert!(state.vst3_discovered.is_empty());
        assert_no_preferences_display_enrichment(&state);
        assert_eq!(
            PREFERENCES_DISPLAY_ENRICHMENT_CALLS.with(|calls| calls.get()),
            display_calls
        );
    }

    #[test]
    fn preferences_headless_initializer_keeps_live_baseline_and_skips_display_discovery() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.ring_shortcuts.video_normal_wheel_action =
            crate::ring_shortcut::VideoNormalWheelActionId::NavigateItems;
        let mut candidate = app.settings.preferences_snapshot();
        candidate.ring_shortcuts.video_normal_wheel_action =
            crate::ring_shortcut::VideoNormalWheelActionId::AdjustVolume;
        candidate.parallelism = Parallelism::Manual(7);
        let expected = serde_json::to_value(&candidate).unwrap();
        let display_calls = PREFERENCES_DISPLAY_ENRICHMENT_CALLS.with(|calls| calls.get());

        app.install_headless_preferences_state(candidate);

        let state = app.pref_state.as_ref().unwrap();
        assert_eq!(serde_json::to_value(&state.settings).unwrap(), expected);
        assert_eq!(
            state.initial_video_normal_wheel_settings.action,
            crate::ring_shortcut::VideoNormalWheelActionId::NavigateItems
        );
        assert!(!state.video_media_memory_clear_requested);
        assert_empty_preferences_lut_transaction(state);
        assert_no_preferences_display_enrichment(state);
        assert!(!app.show_preferences);
        assert_eq!(
            PREFERENCES_DISPLAY_ENRICHMENT_CALLS.with(|calls| calls.get()),
            display_calls
        );
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            crate::ring_shortcut::VideoNormalWheelActionId::NavigateItems
        );
    }

    #[cfg(windows)]
    #[test]
    fn preferences_headless_initializer_clones_live_vst3_candidates() {
        let mut app = crate::app::setup_app_for_test();
        app.vst3_discovered = vec![crate::video::dsp::DiscoveredPlugin {
            path: PathBuf::from(r"C:\fake\Sentinel.vst3"),
            display_name: "Sentinel effect".to_owned(),
            audio_input_buses: Some(1),
            audio_output_buses: Some(2),
            event_input_buses: Some(3),
            event_output_buses: Some(4),
            audio_input_channels: Some(5),
            audio_output_channels: Some(6),
            usable_audio_effect: Some(true),
            probe_error: Some("sentinel probe status".to_owned()),
        }];
        let expected = format!("{:?}", app.vst3_discovered);
        let candidate = app.settings.preferences_snapshot();
        app.install_headless_preferences_state(candidate);
        assert_eq!(
            format!("{:?}", app.pref_state.as_ref().unwrap().vst3_discovered),
            expected
        );
        app.vst3_discovered[0].display_name = "changed live candidate".to_owned();
        assert_eq!(
            app.pref_state.as_ref().unwrap().vst3_discovered[0].display_name,
            "Sentinel effect"
        );
    }

    #[test]
    fn preferences_display_initializer_retains_dialog_initial_values() {
        let mut settings = Settings::default();
        settings.parallelism = Parallelism::Manual(7);
        settings.capture_output_dir = Some(PathBuf::from(r"C:\sentinel\capture"));
        settings.clipboard_capture_output_dir = Some(PathBuf::from(r"C:\sentinel\clipboard"));
        settings.book_root = Some(PathBuf::from(r"C:\sentinel\books"));
        settings.startup_folder_path = Some(PathBuf::from(r"C:\sentinel\startup"));
        settings.ring_shortcuts.video_normal_wheel_action =
            crate::ring_shortcut::VideoNormalWheelActionId::AdjustVolume;
        let target =
            crate::external_tool::LaunchTarget::RealFile(PathBuf::from(r"C:\sentinel\photo.PNG"));
        let display_calls = PREFERENCES_DISPLAY_ENRICHMENT_CALLS.with(|calls| calls.get());

        let state = PreferencesState::from_settings(
            &settings,
            target.clone(),
            None,
            disabled_trt_worker_snapshot(),
            true,
            13,
            17,
            19,
        );

        assert_eq!(
            PREFERENCES_DISPLAY_ENRICHMENT_CALLS.with(|calls| calls.get()),
            display_calls + 1
        );
        assert_eq!(
            serde_json::to_value(&state.settings).unwrap(),
            serde_json::to_value(settings.preferences_snapshot()).unwrap()
        );
        assert_eq!(state.manual_threads, 7);
        assert_eq!(
            state.auto_thread_count,
            (std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
                / 2)
            .max(1)
        );
        assert_eq!(state.external_tool_target, target);
        assert_eq!(state.external_tool_association_ext, "png");
        assert_eq!(
            state.capture_output_dir_input,
            settings
                .capture_output_dir
                .as_ref()
                .unwrap()
                .display()
                .to_string()
        );
        assert_eq!(
            state.clipboard_capture_output_dir_input,
            settings
                .clipboard_capture_output_dir
                .as_ref()
                .unwrap()
                .display()
                .to_string()
        );
        assert_eq!(
            state.book_root_input,
            settings.book_root.as_ref().unwrap().display().to_string()
        );
        assert_eq!(
            state.startup_folder_path_input,
            settings
                .startup_folder_path
                .as_ref()
                .unwrap()
                .display()
                .to_string()
        );
        assert!(state.audio_normalize_db_available);
        assert_eq!(state.audio_normalize_entry_count, 13);
        assert_eq!(state.book_resume_entry_count, 17);
        assert_eq!(state.reading_history_entry_count, 19);
        assert_eq!(state.selected, PreferencesPage::General);
        assert_eq!(
            state.initial_video_normal_wheel_settings.action,
            crate::ring_shortcut::VideoNormalWheelActionId::AdjustVolume
        );
        assert!(!state.video_media_memory_clear_requested);
        assert_empty_preferences_lut_transaction(&state);
    }

    #[test]
    fn search_input_history_preferences_commit_keeps_live_and_clears_when_disabled() {
        use crate::ui_pinned_search::PinnedSearchKind as Kind;
        for save in [true, false] {
            let mut live = Settings::default();
            live.search_input_history.record(Kind::Local, "old draft");
            let mut draft = live.preferences_snapshot();
            draft.save_search_input_history = save;
            live.search_input_history.record(Kind::Local, "latest live");
            prepare_preferences_settings_for_commit(&mut draft, &mut live);
            assert_eq!(draft.save_search_input_history, save);
            if save {
                assert_eq!(
                    draft.search_input_history.entries(Kind::Local),
                    ["latest live", "old draft"]
                );
            } else {
                assert_eq!(draft.search_input_history.len(), 0);
            }
        }
    }

    #[test]
    fn search_input_history_clear_is_immediate_one_shot_and_cannot_be_restored_by_ok() {
        use crate::ui_pinned_search::PinnedSearchKind as Kind;
        let mut app = crate::app::setup_app_for_test();
        for kind in Kind::ALL {
            app.settings
                .search_input_history
                .record(kind, "miv-history-sentinel-756");
        }
        app.open_preferences_page(PreferencesPage::PlaybackResume);
        app.ensure_preferences_state();
        app.pref_state
            .as_mut()
            .unwrap()
            .search_input_history_clear_requested = true;
        app.apply_search_input_history_clear_request();
        assert_eq!(app.settings.search_input_history.len(), 0);
        let state = app.pref_state.as_ref().unwrap();
        assert!(!state.search_input_history_clear_requested);
        assert_eq!(state.search_input_history_entry_count, 0);
        assert_eq!(state.settings.search_input_history.len(), 0);
        assert_eq!(
            state.search_input_history_clear_result.as_deref(),
            Some("検索欄の入力履歴を 4 件消去しました。")
        );
        app.settings
            .search_input_history
            .record(Kind::Local, "later record");
        app.apply_search_input_history_clear_request();
        assert_eq!(
            app.settings.search_input_history.entries(Kind::Local),
            ["later record"]
        );
        let mut draft = app.pref_state.take().unwrap().settings;
        prepare_preferences_settings_for_commit(&mut draft, &mut app.settings);
        assert_eq!(
            draft.search_input_history.entries(Kind::Local),
            ["later record"]
        );
    }

    #[test]
    fn reading_history_preferences_clear_keeps_result_and_is_one_shot() {
        use crate::reading_history_db::{ReadingHistoryEntry, ReadingHistoryKind};
        let mut app = crate::app::setup_app_for_test();
        let entry = ReadingHistoryEntry::new(
            std::path::PathBuf::from("C:/preferences-clear/book.zip"),
            ReadingHistoryKind::Zip,
            None,
            "book.zip".into(),
            Some(1),
            Some(2),
        );
        app.reading_history_db
            .as_ref()
            .unwrap()
            .upsert(entry.clone(), 1000)
            .unwrap();
        app.open_preferences_page(PreferencesPage::PlaybackResume);
        app.ensure_preferences_state();
        app.pref_state
            .as_mut()
            .unwrap()
            .reading_history_clear_requested = true;
        app.apply_reading_history_clear_request();
        assert_eq!(app.reading_history_db.as_ref().unwrap().count(), 0);
        assert!(!app.reading_history_clear_dialog_visible());
        let state = app.pref_state.as_ref().unwrap();
        assert!(!state.reading_history_clear_requested);
        assert_eq!(state.reading_history_entry_count, 0);
        assert_eq!(
            state.reading_history_clear_result.as_deref(),
            Some("閲覧履歴を 1 件削除しました。")
        );
        app.reading_history_db
            .as_ref()
            .unwrap()
            .upsert(entry, 1000)
            .unwrap();
        app.apply_reading_history_clear_request();
        assert_eq!(app.reading_history_db.as_ref().unwrap().count(), 1);
    }

    #[test]
    fn cache_book_cover_only_preferences_ok_persists_and_drives_worker_catalog() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        app.settings.cache_policy = crate::settings::CachePolicy::Always;
        app.open_preferences_page(PreferencesPage::Cache);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 900.0))
            .build_ui_state(
                |root_ui, app| app.show_preferences_dialog(&root_ui.ctx().clone()),
                app,
            );
        harness.run_steps(3);
        harness
            .get_by_label("本 (ZIP・PDF など) は表紙のサムネイルだけ保存する")
            .click();
        harness.run_steps(2);
        assert!(!harness.state().settings.cache_book_cover_only);
        assert!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .cache_book_cover_only
        );
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().show_preferences);
        assert!(harness.state().settings.cache_book_cover_only);
        let directory = harness.state().tmp.path().to_path_buf();
        let persisted = crate::settings_db::SettingsDb::open(&directory)
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert!(persisted.cache_book_cover_only);
        crate::app::tests::assert_cache_book_cover_only_worker_catalog_contract(
            &mut harness.state_mut().app,
            &directory,
        );
    }

    #[test]
    fn section1445_cache_text_survives_direct_tree_switch_and_ok() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        app.settings.cache_policy = crate::settings::CachePolicy::Auto;
        app.settings.cache_threshold_ms = 60;
        app.open_preferences_page(PreferencesPage::Cache);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 900.0))
            .build_ui_state(
                |root_ui, app| app.show_preferences_dialog(&root_ui.ctx().clone()),
                app,
            );
        harness.run_steps(3);
        let label = "時間しきい値 (decode + display の合計がこれ以上ならキャッシュ):";
        let slider_rect = harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, label)
            .rect();
        let editor = harness
            .query_by_role_and_label(egui::accesskit::Role::SpinButton, label)
            .unwrap_or_else(|| {
                panic!(
                    "Auto cache time editor missing; slider={slider_rect:?}; numeric nodes={:#?}",
                    harness
                        .get_all_by_role(egui::accesskit::Role::SpinButton)
                        .collect::<Vec<_>>()
                )
            });
        let editor_rect = editor.rect();
        assert!(
            editor_rect.left() >= slider_rect.right()
                && editor_rect.top() <= slider_rect.bottom()
                && slider_rect.top() <= editor_rect.bottom(),
            "named editor must be beside its slider: slider={slider_rect:?}, editor={editor_rect:?}"
        );
        editor.click();
        harness.run_steps(2);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.event(egui::Event::Text("2".into()));
        harness.run_steps(2);
        harness.event(egui::Event::Text("5".into()));
        harness.run_steps(2);

        // draw_tree switches the page before the old numeric editor is drawn.
        harness.get_by_label("全体設定").click();
        harness.run_steps(3);
        assert_eq!(
            harness.state().pref_state.as_ref().unwrap().selected,
            PreferencesPage::General
        );
        harness.get_by_label("    キャッシュ").click();
        harness.run_steps(3);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .cache_threshold_ms,
            25
        );
        assert_eq!(harness.state().settings.cache_threshold_ms, 60);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().show_preferences);
        assert!(harness.state().pref_state.is_none());
        assert_eq!(harness.state().settings.cache_threshold_ms, 25);
    }

    #[test]
    fn folder_thumb_layout_preferences_edit_cancel_ok_reload_and_request() {
        use crate::settings::FolderThumbLayout;
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("folder-layout-preferences");
        std::fs::create_dir_all(folder.join("child")).unwrap();
        app.load_folder_and_finish_for_test(folder.clone());
        let idx = app
            .items
            .iter()
            .position(|item| item.name() == "child")
            .unwrap();
        let single_key = app
            .folder_grid_request_for_test(idx)
            .unwrap()
            .cache_key_override
            .unwrap();
        assert!(single_key.starts_with("folderthumb:auto-v3:"));
        app.open_preferences_request(PreferencesOpenRequest::anchored(
            PreferencesPage::Folder,
            "folder/thumbnail-layout",
        ));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 900.0))
            .build_ui_state(
                |ui, app| app.show_preferences_dialog(&ui.ctx().clone()),
                app,
            );
        harness.run_steps(3);
        let original_generation = harness.state().items_generation;
        for cancel in [true, false] {
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "表示する枚数")
                .click();
            harness.run_steps(2);
            harness.get_by_label("最大 4 枚").click();
            harness.run_steps(2);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .folder_thumb_layout,
                FolderThumbLayout::Grid4
            );
            assert_eq!(
                harness.state().settings.folder_thumb_layout,
                FolderThumbLayout::Single
            );
            harness
                .get_by_label(if cancel { "キャンセル" } else { "  OK  " })
                .click();
            harness.run_steps(3);
            if cancel {
                harness.get_by_label("破棄して閉じる").click();
                harness.run_steps(2);
                assert_eq!(
                    harness.state().settings.folder_thumb_layout,
                    FolderThumbLayout::Single
                );
                assert_eq!(harness.state().items_generation, original_generation);
                harness
                    .state_mut()
                    .open_preferences_request(PreferencesOpenRequest::anchored(
                        PreferencesPage::Folder,
                        "folder/thumbnail-layout",
                    ));
                harness.run_steps(3);
            }
        }
        assert!(!harness.state().show_preferences);
        assert_eq!(
            harness.state().settings.folder_thumb_layout,
            FolderThumbLayout::Grid4
        );
        assert_eq!(
            Settings::load().folder_thumb_layout,
            FolderThumbLayout::Grid4
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let ctx = harness.ctx.clone();
        while harness.state().items_generation == original_generation {
            harness
                .state_mut()
                .poll_current_view_order_refresh_for_test(&ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "layout reload did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(harness.state().items_generation > original_generation);
        assert_eq!(
            harness.state().current_folder.as_deref(),
            Some(folder.as_path())
        );
        let idx = harness
            .state()
            .items
            .iter()
            .position(|item| item.name() == "child")
            .unwrap();
        let request = harness.state().folder_grid_request_for_test(idx).unwrap();
        assert!(
            request
                .cache_key_override
                .as_deref()
                .unwrap()
                .starts_with("folderthumb:grid4-v1:")
        );
        assert_ne!(
            request.cache_key_override.as_deref(),
            Some(single_key.as_str())
        );
        assert!(request.auto_cover_crop.is_none());
    }

    #[test]
    fn upscale_select_preferences_ok_publishes_and_cancel_leaves_owner_unchanged() {
        use crate::ai::upscale_selection::UpscaleRequest;
        use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
        let mut app = crate::app::setup_app_for_test();
        app.upscale_selection.begin_user_loading();
        let user_request = UpscaleRequest::Model(crate::ai::model_catalog::UpscaleModelRef::User(
            crate::ai::model_catalog::UserModelId([1; 16]),
        ));
        let capture_slot = |app: &App| {
            app.upscale_selection
                .capture()
                .try_admit(UpscaleRequest::SelectSlot(1), None)
                .expect("non-user slot must not wait for the user registry")
                .snapshot
                .expect("slot admission captures its definitions")
        };
        let slot = UpscaleSelectSlot {
            name: "写真".into(),
            rule: UpscaleSelectRule::Size {
                metric: SelectionSizeMetric::LongEdge,
                threshold: 2048,
                at_least: Some("missing-model".into()),
                below: None,
            },
        };
        let initial = capture_slot(&app);
        assert!(
            app.upscale_selection
                .capture()
                .try_admit(user_request.clone(), None)
                .is_none()
        );
        app.open_preferences_page(PreferencesPage::AiBackend);
        app.ensure_preferences_state();
        app.pref_state
            .as_mut()
            .unwrap()
            .settings
            .upscale_select_slots[0] = Some(slot.clone());
        app.discard_preferences_dialog();
        assert!(app.settings.upscale_select_slots[0].is_none());
        let after_cancel = capture_slot(&app);
        assert_eq!(after_cancel.revision, initial.revision);
        assert_eq!(after_cancel.slots, initial.slots);
        app.open_preferences_page(PreferencesPage::AiBackend);
        app.ensure_preferences_state();
        app.pref_state
            .as_mut()
            .unwrap()
            .settings
            .upscale_select_slots[0] = Some(slot.clone());
        app.apply_preferences_dialog(&egui::Context::default());
        assert_eq!(app.settings.upscale_select_slots[0], Some(slot));
        let after_ok = capture_slot(&app);
        assert!(
            app.upscale_selection
                .capture()
                .try_admit(user_request, None)
                .is_none(),
            "saving slot definitions must not finish registry loading"
        );
        assert_eq!(after_ok.slots, app.settings.upscale_select_slots);
        assert_ne!(after_ok.revision, initial.revision);
        assert_eq!(
            Settings::load().upscale_select_slots,
            app.settings.upscale_select_slots
        );
        app.open_preferences_page(PreferencesPage::AiBackend);
        app.ensure_preferences_state();
        assert_eq!(
            app.pref_state
                .as_ref()
                .unwrap()
                .settings
                .upscale_select_slots,
            after_ok.slots
        );
        app.discard_preferences_dialog();
    }

    #[test]
    fn ai_upscale_resident_limit_preferences_edit_cancel_and_ok_update_runtime() {
        use egui_kittest::kittest::Queryable;
        let label = "AI の拡大モデルを読み込んだままにする数:";
        let mut app = crate::app::setup_app_for_test();
        let runtime = std::sync::Arc::new(crate::ai::runtime::AiRuntime::empty_for_test());
        app.ai_runtime_init =
            crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(runtime.clone());
        app.open_preferences_page(PreferencesPage::GpuMemory);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 900.0))
            .build_ui_state(
                |ui, app| app.show_preferences_dialog(&ui.ctx().clone()),
                app,
            );
        harness.run_steps(3);
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, label)
            .click();
        harness.run_steps(2);
        harness.get_by_label("5 (上限)").click();
        harness.run_steps(2);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .ai_upscale_resident_limit,
            5
        );
        assert_eq!(harness.state().settings.ai_upscale_resident_limit, 3);
        assert_eq!(runtime.upscale_resident_limit(), 3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(2);
        assert!(harness.state().show_preferences_discard_confirm);
        harness.state_mut().discard_preferences_dialog();
        assert_eq!(runtime.upscale_resident_limit(), 3);
        assert_eq!(harness.state().settings.ai_upscale_resident_limit, 3);
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::GpuMemory);
        harness.run_steps(3);
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, label)
            .click();
        harness.run_steps(2);
        harness.get_by_label("5 (上限)").click();
        harness.run_steps(2);
        // OK must publish without taking the GPU-session mutex.
        runtime.hold_sessions_for_test(|| {
            harness.get_by_label("  OK  ").click();
            harness.run_steps(3);
        });
        assert_eq!(harness.state().settings.ai_upscale_resident_limit, 5);
        assert_eq!(runtime.upscale_resident_limit(), 5);
        assert!(!harness.state().show_preferences);
    }

    #[test]
    fn section1445_gpu_partial_text_changes_only_draft_until_ok_and_cancel_discards() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        app.settings.gpu_memory_percent = 50;
        app.open_preferences_page(PreferencesPage::GpuMemory);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 900.0))
            .build_ui_state(
                |root_ui, app| app.show_preferences_dialog(&root_ui.ctx().clone()),
                app,
            );
        harness.run_steps(3);
        let live_budget = harness.state().vram_pool_budget();
        harness
            .get_by_role(egui::accesskit::Role::SpinButton)
            .click();
        harness.run_steps(2);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.event(egui::Event::Text("2".into()));
        harness.run_steps(2);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .gpu_memory_percent,
            0,
            "the first digit follows the released live-rounding behavior in the draft"
        );
        assert_eq!(harness.state().settings.gpu_memory_percent, 50);
        assert_eq!(harness.state().vram_pool_budget(), live_budget);
        harness.event(egui::Event::Text("5".into()));
        harness.run_steps(2);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .gpu_memory_percent,
            25
        );
        assert_eq!(harness.state().vram_pool_budget(), live_budget);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(2);
        assert!(harness.state().show_preferences_discard_confirm);
        // The existing confirmed-discard handler owns dropping the draft.
        harness.state_mut().discard_preferences_dialog();
        assert!(harness.state().pref_state.is_none());
        assert_eq!(harness.state().settings.gpu_memory_percent, 50);
        assert_eq!(harness.state().vram_pool_budget(), live_budget);

        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::GpuMemory);
        harness.run_steps(3);
        harness
            .get_by_role(egui::accesskit::Role::SpinButton)
            .click();
        harness.run_steps(2);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.event(egui::Event::Text("25".into()));
        harness.run_steps(2);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert_eq!(harness.state().settings.gpu_memory_percent, 25);
        assert_eq!(
            harness.state().vram_pool_budget(),
            crate::vram_budget::VramPoolBudget::from_percent(
                25,
                harness.state().vram_budget_mode(),
            )
        );
    }

    fn preferences_append_receipt(
        app: &crate::app::AppTestEnvForTest,
    ) -> crate::book_append_undo::BookAppendUndoReceipt {
        let root = app.tmp.path().join("preferences-receipt-books");
        let folder = root.join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let mut builder =
            crate::book_append_undo::AppendReceiptBuilder::begin(&root, &folder, "book".into())
                .unwrap();
        let page = folder.join("0001_page.jpg");
        std::fs::write(&page, b"generated page").unwrap();
        builder.record(&page).unwrap();
        crate::book_append_undo::BookAppendUndoReceipt {
            files: builder.finish().unwrap(),
            operation_id: 1,
            source_context: app.virtual_list_context_id(),
            accepted_revision: app.book_append_undo_revision,
        }
    }

    #[test]
    fn compiled_book_preferences_root_change_reloads_only_after_effective_change() {
        for change_root in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let parent = app.tmp.path().join("new-shelf");
            let folder = parent.join("book");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(
                folder.join("1.png"),
                include_bytes!("../../testdata/rating-sort/01-one.png"),
            )
            .unwrap();
            std::fs::write(folder.join("2.mp4"), b"video fixture").unwrap();
            app.load_folder_and_finish_for_test(folder.clone());
            assert!(!app.current_context_is_compiled_book());
            assert!(
                app.top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
            );
            let mut edited = app.settings.preferences_snapshot();
            edited.book_root = Some(if change_root {
                parent.clone()
            } else {
                app.settings.books_root_path()
            });
            app.install_headless_preferences_state(edited);
            app.apply_preferences_dialog(&egui::Context::default());
            assert_eq!(
                app.top_level_grid_view
                    .history_navigation_transition()
                    .is_some(),
                change_root,
            );
            if change_root {
                assert_eq!(app.settings.books_root_path(), parent);
                app.finish_physical_navigation_for_test();
                assert!(app.current_context_is_compiled_book());
            }
        }
    }

    #[test]
    fn section1373_preferences_root_change_expires_receipt_but_same_root_and_appearance_do_not() {
        let mut app = crate::app::setup_app_for_test();
        app.book_append_undo_receipt = Some(preferences_append_receipt(&app));
        let shelf_scope = app.shelf_scope();
        let revision = app.book_append_undo_revision;
        let mut same = (*app.settings).clone();
        same.book_root = Some(app.settings.books_root_path());
        same.show_toolbar_bookshelf = !same.show_toolbar_bookshelf;
        app.install_preferences_settings(same);
        assert!(app.shelf_scope_current(&shelf_scope));
        assert_eq!(app.book_append_undo_revision, revision);
        assert!(app.book_append_undo_receipt.is_some());

        let mut changed = (*app.settings).clone();
        let new_root = app.tmp.path().join("new-preferences-books");
        changed.book_root = Some(new_root.clone());
        app.install_preferences_settings(changed);
        assert!(!app.shelf_scope_current(&shelf_scope));
        assert_eq!(app.settings.books_root_path(), new_root);
        assert_eq!(app.book_append_undo_revision, revision + 1);
        assert!(app.book_append_undo_receipt.is_none());
    }

    #[test]
    fn section1373_preferences_output_change_rejects_only_pending_undo_without_installing() {
        for undo_pending in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let receipt = preferences_append_receipt(&app);
            app.book_append_undo_receipt = Some(receipt.clone());
            let (_tx, rx) = std::sync::mpsc::channel();
            app.book_op_pending = Some(crate::books::BookOpPending {
                rx,
                shelf_scope: None,
                intent: if undo_pending {
                    crate::books::BookOpIntent::UndoAppend { receipt }
                } else {
                    crate::books::BookOpIntent::SourceMutation
                },
            });
            let before = (*app.settings).clone();
            let revision = app.book_append_undo_revision;
            let mut changed = before.clone();
            changed.capture_format = crate::capture::CaptureFormat::Jpeg75;
            changed.book_root = Some(app.tmp.path().join("changed-settings-books"));
            app.install_preferences_settings(changed.clone());
            if undo_pending {
                assert_eq!(
                    ui_font_settings_key(&app.settings.ui_font),
                    ui_font_settings_key(&before.ui_font)
                );
                assert!(settings_equal_for_close_prompt(&app.settings, &before));
                assert_eq!(app.book_append_undo_revision, revision);
                assert!(app.book_append_undo_receipt.is_some());
            } else {
                assert_eq!(app.settings.capture_format, changed.capture_format);
                assert_eq!(app.settings.books_root_path(), changed.books_root_path());
                assert_eq!(app.book_append_undo_revision, revision + 1);
                assert!(app.book_append_undo_receipt.is_none());
            }
        }
    }

    #[test]
    fn file_type_visibility_page_edits_draft_and_all_show_reset() {
        use egui_kittest::kittest::Queryable;
        let live = Settings::default();
        let mut state = preferences_state_for_test(&live);
        state.selected = PreferencesPage::FileTypeVisibility;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 650.0))
            .build_ui_state(
                |root_ui, state| {
                    egui::CentralPanel::default().show(root_ui, |ui| draw_page(ui, state, false));
                },
                state,
            );
        harness.run();
        harness.get_by_label("RAW").click();
        harness.run();
        assert!(
            harness
                .state()
                .settings
                .file_type_visibility
                .excluded_categories
                .contains(&crate::file_type_visibility::FileTypeCategory::Raw)
        );
        assert!(live.file_type_visibility.is_all_visible());
        harness.state_mut().file_type_extension_input = "../png".into();
        harness.get_by_label("非表示に追加").click();
        harness.run();
        assert!(harness.state().file_type_extension_error.is_some());
        assert!(
            harness
                .state()
                .settings
                .file_type_visibility
                .excluded_extensions
                .is_empty()
        );
        harness.state_mut().file_type_extension_input = ".PNG".into();
        harness.get_by_label("非表示に追加").click();
        harness.run();
        assert!(
            harness
                .state()
                .settings
                .file_type_visibility
                .excluded_extensions
                .contains("png")
        );
        assert!(harness.state().file_type_extension_error.is_none());
        harness.get_by_label("すべて表示に戻す").click();
        harness.run();
        assert!(
            harness
                .state()
                .settings
                .file_type_visibility
                .is_all_visible()
        );
    }

    #[test]
    fn manga_size_limit_preferences_conflicts_with_append_undo_and_takes_broad_invalidation() {
        use crate::ai::upscale::AiProcessSizeLimit;

        let live = Settings::default();
        let mut edited = live.clone();
        edited.manga_upscale_size_limit = AiProcessSizeLimit::square(8192);
        assert!(preferences_change_book_append_write_settings(
            &live, &edited
        ));
        assert!(preferences_change_book_append_write_settings(
            &edited, &live
        ));
        assert_ne!(
            preferences_ai_size_limits(&live),
            preferences_ai_size_limits(&edited)
        );
        edited.manga_upscale_size_limit = live.manga_upscale_size_limit;
        edited.ai_upscale_size_limit = Some(AiProcessSizeLimit::square(4096));
        assert_ne!(
            preferences_ai_size_limits(&live),
            preferences_ai_size_limits(&edited)
        );
        edited.ai_upscale_size_limit = live.ai_upscale_size_limit;
        edited.ai_denoise_size_limit = Some(AiProcessSizeLimit::square(4096));
        assert_ne!(
            preferences_ai_size_limits(&live),
            preferences_ai_size_limits(&edited)
        );
    }

    #[test]
    fn auto_view_trim_default_is_a_preferences_book_append_write_setting() {
        let live = Settings::default();
        let mut edited = live.clone();
        assert!(!preferences_change_book_append_write_settings(
            &live, &edited
        ));
        edited.auto_view_trim_default_enabled = true;
        assert!(preferences_change_book_append_write_settings(
            &live, &edited
        ));
        assert!(preferences_change_book_append_write_settings(
            &edited, &live
        ));
    }

    #[test]
    fn auto_view_trim_default_preferences_cancel_ok_save_and_reopen() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        assert!(!app.settings.auto_view_trim_default_enabled);
        app.open_preferences_request(PreferencesOpenRequest::anchored(
            PreferencesPage::SpreadMode,
            "spread/auto-view-trim",
        ));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| app.show_preferences_dialog(&root_ui.ctx().clone()),
                app,
            );
        for (cancel, expected) in [(true, false), (false, true), (false, false)] {
            if !harness.state().show_preferences {
                harness
                    .state_mut()
                    .open_preferences_request(PreferencesOpenRequest::anchored(
                        PreferencesPage::SpreadMode,
                        "spread/auto-view-trim",
                    ));
            }
            harness.run_steps(5);
            assert!(!harness.state().preferences_dialog_has_unsaved_changes());
            harness
                .get_by_label("自動余白カットを標準で有効にする")
                .click();
            harness.run();
            assert!(harness.state().preferences_dialog_has_unsaved_changes());
            // The live value changes only at OK, never while editing a draft.
            let before = harness.state().settings.auto_view_trim_default_enabled;
            harness
                .get_by_label(if cancel { "キャンセル" } else { "  OK  " })
                .click();
            harness.run();
            if cancel {
                assert!(harness.state().show_preferences_discard_confirm);
                assert_eq!(
                    harness.state().settings.auto_view_trim_default_enabled,
                    before
                );
                harness.get_by_label("破棄して閉じる").click();
                harness.run();
            }
            assert!(!harness.state().show_preferences);
            assert_eq!(
                harness.state().settings.auto_view_trim_default_enabled,
                expected
            );
            assert_eq!(Settings::load().auto_view_trim_default_enabled, expected);
            harness
                .state_mut()
                .open_preferences_request(PreferencesOpenRequest::anchored(
                    PreferencesPage::SpreadMode,
                    "spread/auto-view-trim",
                ));
            harness.run_steps(5);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .auto_view_trim_default_enabled,
                expected
            );
            assert!(!harness.state().preferences_dialog_has_unsaved_changes());
        }
    }

    #[test]
    fn file_type_visibility_preferences_cancel_ok_save_and_reopen() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        app.open_preferences_request(PreferencesOpenRequest::FILE_TYPE_VISIBILITY);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        harness.run();
        harness.get_by_label("RAW").click();
        harness.run();
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.get_by_label("破棄して閉じる").click();
        harness.run();
        assert!(
            harness
                .state()
                .settings
                .file_type_visibility
                .is_all_visible()
        );
        harness
            .state_mut()
            .open_preferences_request(PreferencesOpenRequest::FILE_TYPE_VISIBILITY);
        harness.run();
        harness.get_by_label("RAW").click();
        harness.run();
        harness.get_by_label("  OK  ").click();
        harness.run();
        let expected = harness.state().settings.file_type_visibility.clone();
        assert!(
            expected
                .excluded_categories
                .contains(&crate::file_type_visibility::FileTypeCategory::Raw)
        );
        assert_eq!(Settings::load().file_type_visibility, expected);
        harness
            .state_mut()
            .open_preferences_request(PreferencesOpenRequest::FILE_TYPE_VISIBILITY);
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .file_type_visibility,
            expected
        );
    }

    #[test]
    fn details_name_colors_preferences_ok_validation_save_and_cancel() {
        use crate::details_name_colors::DetailsNameColor;
        use egui_kittest::kittest::{NodeT, Queryable};

        let mut app = crate::app::setup_app_for_test();
        let old = app.settings.details_name_colors.clone();
        app.open_preferences_page(PreferencesPage::General);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        harness.run();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .details_name_colors
            .colors[0] = DetailsNameColor::Custom {
            light: [255, 255, 255],
            dark: [214, 186, 102],
        };
        harness.run();
        assert!(
            harness
                .get_by_label("  OK  ")
                .accesskit_node()
                .is_disabled()
        );
        assert_eq!(harness.state().settings.details_name_colors, old);
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .details_name_colors
            .colors[0] = DetailsNameColor::Custom {
            light: [168, 126, 0],
            dark: [214, 186, 102],
        };
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .details_name_colors
            .enabled = false;
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .text_contrast = crate::settings::TextContrast::Strong;
        let expected = harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .settings
            .details_name_colors
            .clone();
        harness.run();
        // The accepted yellow has hover contrast <3, which must not block OK.
        assert!(
            !harness
                .get_by_label("  OK  ")
                .accesskit_node()
                .is_disabled()
        );
        harness.get_by_label("  OK  ").click();
        harness.run();
        assert!(!harness.state().show_preferences);
        assert_eq!(harness.state().settings.details_name_colors, expected);
        let loaded = crate::settings::Settings::load();
        assert_eq!(loaded.details_name_colors, expected);
        assert_eq!(loaded.text_contrast, crate::settings::TextContrast::Strong);
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::General);
        harness.run();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .details_name_colors = Default::default();
        harness.run();
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.get_by_label("破棄して閉じる").click();
        harness.run();
        assert!(!harness.state().show_preferences);
        assert_eq!(harness.state().settings.details_name_colors, expected);
        assert_eq!(
            crate::settings::Settings::load().details_name_colors,
            expected
        );
    }

    #[test]
    fn raw_review_preferences_ok_saves_reloads_and_applies_executor_and_source_change() {
        use crate::app::raw_page_store::{RawDevelopPhase, RawInstalledStage, RawPageLoadState};
        use crate::raw::RawBrightness;
        use egui_kittest::kittest::Queryable;
        for executor_closed in [false, true] {
            let mut app = crate::app::raw_page_store::tests::app_with_raw_and_jpeg();
            let ctx = egui::Context::default();
            let image = std::sync::Arc::new(egui::ColorImage::filled([3, 2], egui::Color32::GRAY));
            let tex = ctx.load_texture(
                "raw-settings-source",
                image.as_ref().clone(),
                egui::TextureOptions::LINEAR,
            );
            app.fs_cache.insert(
                0,
                crate::fs_animation::FsCacheEntry::Static {
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    tex,
                    pixels: image,
                    source_dims: Some([12000, 8000]),
                    load_seq: 1,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            let page = app.raw_pages.page_mut(0).unwrap();
            page.stage = RawInstalledStage::Developed;
            *page.develop.lock().unwrap() = RawDevelopPhase::Done;
            let old_parallelism = app.settings.raw_develop_parallelism;
            app.raw_develop_executor
                .set_parallelism(old_parallelism as usize)
                .unwrap();
            let old_generation = app.input_generation.get(&0).copied().unwrap_or(0);
            assert_eq!(
                app.raw_develop_executor.desired_parallelism_for_test(),
                old_parallelism as usize
            );
            if executor_closed {
                app.raw_develop_executor.shutdown();
            }
            app.open_preferences_page(PreferencesPage::RawDevelop);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1100.0, 850.0))
                .build_ui_state(
                    |root_ui, app| {
                        let ctx = &root_ui.ctx().clone();
                        app.show_preferences_dialog(ctx)
                    },
                    app,
                );
            harness.run();
            harness.get_by_label("補正しない").click();
            harness.run();
            // Select the actual RAW DragValue by its unique allowed range, focus
            // its numeric editor, and replace the selected text. No draft writes.
            harness
                .get_by(|node| {
                    node.min_numeric_value() == Some(1.0) && node.max_numeric_value() == Some(10.0)
                })
                .focus();
            harness.run();
            harness
                .get_by(|node| {
                    node.min_numeric_value() == Some(1.0) && node.max_numeric_value() == Some(10.0)
                })
                .type_text("1");
            harness.run();
            harness.get_by_label("補正しない").click();
            harness.run();
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .raw_develop_parallelism,
                1
            );
            assert_eq!(
                harness.state().settings.raw_develop_parallelism,
                old_parallelism
            );
            assert_eq!(
                harness
                    .state()
                    .raw_develop_executor
                    .desired_parallelism_for_test(),
                old_parallelism as usize
            );
            assert_eq!(
                harness.state().settings.raw_brightness,
                RawBrightness::MatchPreview
            );
            assert_eq!(
                harness.state().raw_pages.classify(0),
                RawPageLoadState::Developed
            );
            harness.get_by_label("  OK  ").click();
            harness.run();
            let expected_parallelism = if executor_closed { old_parallelism } else { 1 };
            let app = harness.state();
            assert!(!app.show_preferences);
            assert_eq!(app.settings.raw_develop_parallelism, expected_parallelism);
            assert_eq!(
                app.raw_develop_executor.desired_parallelism_for_test(),
                expected_parallelism as usize
            );
            assert_eq!(app.settings.raw_brightness, RawBrightness::None);
            assert_eq!(
                app.raw_pages.classify(0),
                RawPageLoadState::PreviewNotRequested
            );
            assert!(app.fs_cache.get(&0).is_none());
            assert!(app.input_generation.get(&0).copied().unwrap_or(0) > old_generation);
            let saved = crate::settings::Settings::load();
            assert_eq!(saved.raw_brightness, RawBrightness::None);
            assert_eq!(saved.raw_develop_parallelism, expected_parallelism);
            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::RawDevelop);
            harness.run();
            let reopened = &harness.state().pref_state.as_ref().unwrap().settings;
            assert_eq!(reopened.raw_brightness, saved.raw_brightness);
            assert_eq!(
                reopened.raw_develop_parallelism,
                saved.raw_develop_parallelism
            );
        }
    }

    #[test]
    fn preferences_books_root_change_submits_new_exclusion_to_name_owner() {
        let mut app = crate::app::setup_app_for_test();
        let favorite_root = app.tmp.path().join("preference-name-root");
        std::fs::create_dir_all(&favorite_root).unwrap();
        std::fs::write(favorite_root.join("indexed.zip"), b"").unwrap();
        app.settings.book_root = Some(app.tmp.path().join("old-books-root"));
        let mut favorite =
            crate::settings::FavoriteEntry::new("name owner".into(), favorite_root.clone());
        favorite.auto_index_structure = true;
        let favorite_id = favorite.id;
        app.settings.favorites = vec![favorite];
        app.activity_gate = Arc::new(crate::activity_gate::ActivityGate::new(0));
        let db = app.search_index_db.as_ref().cloned().unwrap();
        app.spawn_initial_name_index_supervisors();
        let wait = |app: &App, expected_rows: u64| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let complete = app
                    .name_index_manager
                    .as_ref()
                    .unwrap()
                    .all_initial_scans_done();
                if complete && db.count_for_favorite(&favorite_root).unwrap() == expected_rows {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "name owner did not apply preferences exclusion"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        wait(&app, 1);
        let mut edited = (*app.settings).clone();
        edited.book_root = Some(favorite_root.clone());
        app.install_preferences_settings(edited);
        wait(&app, 0);
        let stats = app.name_index_stats_by_id();
        assert_eq!(
            stats[&favorite_id].last_full_scan,
            Some(crate::name_index_supervisor::NameFullScanOutcome::Complete)
        );
    }

    #[test]
    fn preferences_unchanged_effective_books_root_does_not_submit_index_configuration() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.book_root = None;
        assert!(app.name_index_manager.is_none());
        let mut edited = (*app.settings).clone();
        // None と明示的 default の保存値が違っても、実効除外 root は同じ。
        edited.book_root = Some(app.settings.books_root_path());
        app.install_preferences_settings(edited);
        assert!(
            app.name_index_manager.is_none(),
            "unchanged exclusion must not start/reconfigure the name owner"
        );
    }

    fn disabled_trt_worker_snapshot() -> crate::ai::trt_worker_lifecycle::TrtWorkerSnapshot {
        crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot()
    }

    #[test]
    fn section292_sort_placements_survive_toolbar_ui_preferences_ok_save_and_reopen() {
        use egui_kittest::kittest::Queryable;
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
        };
        let mut env = crate::app::setup_app_for_test();
        let boot = crate::settings_db::boot_settings_db(env.tmp.path());
        assert!(boot.db.is_some());
        env.settings.toolbar_section_order.reverse();
        env.settings.toolbar_sort_display = crate::settings::ToolbarSectionDisplay::Buttons;
        env.settings.toolbar_sort_items = vec![crate::settings::SortOrder::DateDesc];
        let order = env.settings.toolbar_section_order.clone();
        let app = Rc::new(RefCell::new(env));
        for (top, facet) in [(true, true), (false, false), (false, true), (true, false)] {
            let mut state = preferences_state_for_test(&app.borrow().settings);
            // The actual toolbar UI edits live settings while Preferences holds an older copy.
            app.borrow_mut().settings.show_toolbar_sort = !top;
            app.borrow_mut().settings.show_facet_sort = !facet;
            let render = Rc::clone(&app);
            let fonts = Cell::new(false);
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(500.0, 650.0))
                .build_ui(move |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts.replace(true) {
                        crate::ui_fonts::configure_fonts(ctx);
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        render
                            .borrow_mut()
                            .draw_toolbar_visibility_menu(ui, false, false)
                    });
                });
            harness.run();
            harness.get_by_label("ソート (上部ツールバー)").click();
            harness.run();
            harness.get_by_label("ソート (絞り込みバー右側)").click();
            harness.run();
            let mut app = app.borrow_mut();
            assert_eq!(
                (app.settings.show_toolbar_sort, app.settings.show_facet_sort),
                (top, facet)
            );
            prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
            *app.settings = state.settings;
            app.settings.save();
            let loaded = crate::settings_db::SettingsDb::open(app.tmp.path())
                .unwrap()
                .load_into_settings()
                .unwrap();
            let reopened = preferences_state_for_test(&loaded);
            assert_eq!(
                (
                    reopened.settings.show_toolbar_sort,
                    reopened.settings.show_facet_sort
                ),
                (top, facet)
            );
            assert_eq!(reopened.settings.toolbar_section_order, order);
            assert_eq!(
                reopened.settings.toolbar_sort_display,
                crate::settings::ToolbarSectionDisplay::Buttons
            );
            assert_eq!(
                reopened.settings.toolbar_sort_items,
                vec![crate::settings::SortOrder::DateDesc]
            );
        }
    }

    #[test]
    fn section207_folder_layout_survives_toolbar_ui_preferences_ok_db_and_reopen() {
        use crate::settings::ToolbarSectionId as TS;
        use egui_kittest::kittest::Queryable;
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
        };
        let env = crate::app::setup_app_for_test();
        let boot = crate::settings_db::boot_settings_db(env.tmp.path());
        assert!(boot.db.is_some());
        let app = Rc::new(RefCell::new(env));
        for enabled in [false, true, false] {
            let mut state = preferences_state_for_test(&app.borrow().settings);
            let render = Rc::clone(&app);
            let fonts = Cell::new(false);
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(600.0, 1050.0))
                .build_ui(move |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts.replace(true) {
                        crate::ui_fonts::configure_fonts(ctx);
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        render
                            .borrow_mut()
                            .draw_section_settings_menu(ui, TS::Folder);
                    });
                });
            harness.run();
            harness.get_by_label("行頭に表示").click();
            harness.run();
            harness.get_by_label("ドラッグで並べ替えを許可").click();
            harness.run();
            harness.get_by_label("履歴の戻る/進む (←/→)").click();
            harness.run();
            let mut app = app.borrow_mut();
            assert_eq!(
                app.settings.toolbar_section_new_row.contains(&TS::Folder),
                enabled
            );
            app.settings.toolbar_section_order =
                TS::default_order().iter().copied().rev().collect();
            let order = app.settings.toolbar_section_order.clone();
            let rows = app.settings.toolbar_section_new_row.clone();
            let drag = app.settings.toolbar_section_drag_enabled;
            let history = app.settings.show_address_bar_history_nav;
            prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
            *app.settings = state.settings;
            app.settings.save();
            let loaded = crate::settings_db::SettingsDb::open(app.tmp.path())
                .unwrap()
                .load_into_settings()
                .unwrap();
            let reopened = preferences_state_for_test(&loaded);
            assert_eq!(reopened.settings.toolbar_section_order, order);
            assert_eq!(reopened.settings.toolbar_section_new_row, rows);
            assert_eq!(reopened.settings.toolbar_section_drag_enabled, drag);
            assert_eq!(reopened.settings.show_address_bar_history_nav, history);
            assert!(reopened.settings.toolbar_folder_section_migrated);
            assert!(reopened.settings.show_facet_sort);
            assert!(!reopened.settings.show_toolbar_sort);
        }
    }

    #[test]
    fn section1409_pins_survive_toolbar_ui_preferences_ok_save_reload() {
        use crate::ui_pinned_search::PinnedSearchKind as Kind;
        use egui_kittest::kittest::Queryable;
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
        };
        let env = crate::app::setup_app_for_test();
        assert!(
            crate::settings_db::boot_settings_db(env.tmp.path())
                .db
                .is_some()
        );
        let app = Rc::new(RefCell::new(env));
        for expected in [true, false] {
            let mut state = preferences_state_for_test(&app.borrow().settings);
            app.borrow_mut().settings.toolbar_section_order =
                Kind::ALL.into_iter().map(Kind::section).rev().collect();
            app.borrow_mut().settings.toolbar_section_new_row = vec![Kind::Metadata.section()];
            let order = app.borrow().settings.toolbar_section_order.clone();
            let render = app.clone();
            let fonts = Cell::new(false);
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(500.0, 800.0))
                .build_ui(move |root| {
                    if !fonts.replace(true) {
                        crate::ui_fonts::configure_fonts(root.ctx());
                        root.ctx().request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root, |ui| {
                        render
                            .borrow_mut()
                            .draw_toolbar_visibility_menu(ui, false, false)
                    });
                });
            harness.run();
            for label in [
                "コンテナ検索欄",
                "現在地の絞り込み欄",
                "アイテム検索欄",
                "Everything 検索欄",
            ] {
                harness.get_by_label(label).click();
                harness.run();
            }
            let mut app = app.borrow_mut();
            assert!(
                Kind::ALL
                    .into_iter()
                    .all(|kind| kind.pinned(&app.settings) == expected)
            );
            prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
            *app.settings = state.settings;
            app.settings.save();
            let loaded = crate::settings_db::SettingsDb::open(app.tmp.path())
                .unwrap()
                .load_into_settings()
                .unwrap();
            assert!(
                Kind::ALL
                    .into_iter()
                    .all(|kind| kind.pinned(&loaded) == expected)
            );
            assert_eq!(loaded.toolbar_section_order, order);
            assert_eq!(loaded.toolbar_section_new_row, [Kind::Metadata.section()]);
        }
    }

    pub(super) fn preferences_state_for_test(
        settings: &crate::settings::Settings,
    ) -> PreferencesState {
        PreferencesState::from_settings(
            settings,
            crate::external_tool::LaunchTarget::None,
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        )
    }

    #[test]
    fn image_ext_priority_preferences_exposes_new_raw_entries_after_sqlite_load() {
        use crate::settings::Settings;
        let app = crate::app::setup_app_for_test();
        let mut saved = (*app.settings).clone();
        saved.image_ext_priority.truncate(27);
        saved.save();
        let loaded = Settings::load();
        let preferences = preferences_state_for_test(&loaded);
        assert_eq!(
            preferences.settings.image_ext_priority,
            crate::settings::default_image_ext_priority()
        );
        assert_eq!(
            &preferences.settings.image_ext_priority[27..],
            ["crw", "srw", "3fr", "erf", "kdc", "dcr", "mrw", "mos"]
        );
    }

    fn saved_audio_choice_for_preferences_test(
        index: usize,
    ) -> crate::video::SavedAudioTrackChoice {
        crate::video::SavedAudioTrackChoice {
            stream_index: index,
            codec: "aac".to_owned(),
            language: None,
            channels: Some(2),
            title: None,
        }
    }

    #[test]
    fn file_organize_destinations_preferences_ok_save_db_reread_reopen_and_cancel() {
        use crate::settings::FileOrganizeDestination;
        let mut app = crate::app::setup_app_for_test();
        let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
        assert!(
            db.load_into_settings()
                .unwrap()
                .file_organize_destinations
                .is_empty()
        );
        let mut state = preferences_state_for_test(&app.settings);
        state.settings.show_location_file_organize_destinations = false;
        state
            .settings
            .file_organize_destinations
            .push(FileOrganizeDestination::from_path(
                app.tmp.path().join("absent"),
            ));
        state
            .settings
            .file_organize_destinations
            .push(FileOrganizeDestination::from_path(
                app.tmp.path().join("second"),
            ));
        state
            .settings
            .file_organize_destinations
            .push(FileOrganizeDestination::from_path(
                app.tmp.path().join("removed"),
            ));
        state.settings.file_organize_destinations.remove(2);
        state.settings.file_organize_destinations[0].name = "保管".into();
        state.settings.file_organize_destinations[0].path = app.tmp.path().join("edited absent");
        state.settings.file_organize_destinations.swap(0, 1);
        let expected = state.settings.file_organize_destinations.clone();
        let toolbar = app.settings.toolbar_section_order.clone();
        let favorite_path = app.tmp.path().join("favorite");
        app.settings
            .favorites
            .push(crate::settings::FavoriteEntry::new(
                "live favorite".into(),
                favorite_path,
            ));
        let favorite_id = app.settings.favorites[0].id;
        prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
        app.install_preferences_settings(state.settings);
        assert_eq!(app.settings.file_organize_destinations, expected);
        assert!(!app.settings.show_location_file_organize_destinations);
        assert_eq!(app.settings.favorites[0].id, favorite_id);
        assert_eq!(app.settings.toolbar_section_order, toolbar);
        assert!(app.settings.save_checked());
        let persisted = db.load_into_settings().unwrap();
        let mut reopened = preferences_state_for_test(&persisted);
        assert!(!reopened.settings.show_location_file_organize_destinations);
        reopened.settings.show_location_file_organize_destinations = true;
        assert_eq!(reopened.settings.file_organize_destinations, expected);
        reopened.settings.file_organize_destinations.clear();
        drop(reopened); // 本番 Cancel と同じく draft を捨てるだけ。
        assert!(!app.settings.show_location_file_organize_destinations);
        assert!(
            !db.load_into_settings()
                .unwrap()
                .show_location_file_organize_destinations
        );
        assert_eq!(app.settings.file_organize_destinations, expected);
        assert_eq!(
            db.load_into_settings().unwrap().file_organize_destinations,
            expected
        );
        let mut empty = preferences_state_for_test(&persisted);
        empty.settings.file_organize_destinations.clear();
        prepare_preferences_state_settings_for_commit(&mut empty, &mut app.settings);
        app.install_preferences_settings(empty.settings);
        assert!(app.settings.save_checked());
        assert!(
            preferences_state_for_test(&db.load_into_settings().unwrap())
                .settings
                .file_organize_destinations
                .is_empty()
        );
    }

    #[test]
    fn file_organize_destinations_preferences_ok_save_failure_keeps_memory_db_and_notifies() {
        use crate::settings::FileOrganizeDestination;
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        app.settings.file_organize_destinations = vec![FileOrganizeDestination::from_path(
            app.tmp.path().join("saved destination"),
        )];
        assert!(app.settings.save_checked());
        let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
        let persisted_before = serde_json::to_value(db.load_into_settings().unwrap()).unwrap();
        let saved_generation = crate::settings::save_generation();
        let edited = vec![FileOrganizeDestination {
            name: "今回の整理先".into(),
            path: app.tmp.path().join("edited destination"),
        }];

        app.open_preferences_page(PreferencesPage::Folder);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        harness.run();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .file_organize_destinations = edited.clone();
        harness.run();
        // The App fixture holds the process-global test lock and clears this flag
        // on drop, including a panic. Exercise the real OK button and save boundary.
        crate::settings_db::set_save_suppressed(true);
        harness.get_by_label("  OK  ").click();
        harness.run();

        assert!(!harness.state().show_preferences);
        assert!(harness.state().pref_state.is_none());
        assert_eq!(harness.state().settings.file_organize_destinations, edited);
        let notice = &harness.state().fs_feedback_toast.as_ref().unwrap().0;
        assert!(notice.contains("設定を保存できませんでした"));
        assert!(notice.contains("今回の変更が残らない可能性があります"));
        assert!(crate::settings_db::save_suppressed());
        assert_eq!(crate::settings::save_generation(), saved_generation);
        assert_eq!(
            serde_json::to_value(db.load_into_settings().unwrap()).unwrap(),
            persisted_before
        );

        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Folder);
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .file_organize_destinations,
            edited
        );
    }

    #[test]
    fn file_organize_destinations_input_validation() {
        use crate::settings::{FileOrganizeDestination, validate_file_organize_destinations};
        let mut item = FileOrganizeDestination::from_path(PathBuf::from(r"C:\offline\保管"));
        assert!(item.validate().is_ok());
        item.path = PathBuf::from(r"\\server\share\offline");
        assert!(item.validate().is_ok());
        assert!(validate_file_organize_destinations(&[item.clone(), item.clone()]).is_ok());
        for path in [
            "",
            "relative",
            r"C:relative",
            r"\root-relative",
            "C:\\nul\0path",
        ] {
            item.path = PathBuf::from(path);
            assert!(item.validate().is_err(), "{path:?}");
        }
        item.path = PathBuf::from(r"D:\");
        item.name = "  \t".into();
        assert!(item.validate().is_err());
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.file_organize_destinations.is_empty());
    }

    #[test]
    fn resume_meter_preferences_watched_live_ok_save_reopen_cancel_and_clear() {
        let mut app = crate::app::setup_app_for_test();
        let key = |name| crate::adjustment_db::normalize_path(&app.tmp.path().join(name));
        let old_key = key("old-watched.mkv");
        let video_key = key("watched.mkv");
        let audio_key = key("watched.mp3");
        let resume_key = key("in-progress.mkv");
        let later_key = key("later-watched.mkv");
        let after_clear_key = key("after-clear-watched.mp3");
        app.settings.video_watched_to_end.insert(old_key.clone());
        app.settings.video_resume_positions.insert(
            resume_key.clone(),
            crate::settings::VideoResumePosition::Media(18.0),
        );
        app.settings.video_audio_track_choices.insert(
            video_key.clone(),
            saved_audio_choice_for_preferences_test(2),
        );

        let mut state = preferences_state_for_test(&app.settings);
        state.settings.thumb_show_resume_meter = false;
        // Viewing continues while the draft contains an old watched set.
        app.settings.video_watched_to_end.remove(&old_key);
        app.settings.video_watched_to_end.insert(video_key.clone());
        app.settings.video_watched_to_end.insert(audio_key.clone());
        assert!(state.settings.video_watched_to_end.contains(&old_key));
        assert!(!state.settings.video_watched_to_end.contains(&video_key));
        prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
        app.install_preferences_settings(state.settings);
        app.settings.save();

        let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
        let persisted = db.load_into_settings().unwrap();
        let expected = std::collections::HashSet::from([video_key.clone(), audio_key.clone()]);
        assert_eq!(persisted.video_watched_to_end, expected);
        let mut reopened = preferences_state_for_test(&persisted);
        assert_eq!(reopened.settings.video_watched_to_end, expected);
        assert!(!reopened.settings.thumb_show_resume_meter);

        reopened.clear_video_media_memory();
        assert!(reopened.settings.video_watched_to_end.is_empty());
        app.settings.video_watched_to_end.insert(later_key.clone());
        app.pref_state = Some(Box::new(reopened));
        app.discard_preferences_dialog();
        assert!(app.settings.video_watched_to_end.contains(&later_key));
        assert!(app.settings.video_watched_to_end.contains(&video_key));
        assert!(app.settings.video_watched_to_end.contains(&audio_key));
        assert!(
            app.settings
                .video_resume_positions
                .contains_key(&resume_key)
        );
        assert!(
            app.settings
                .video_audio_track_choices
                .contains_key(&video_key)
        );
        app.settings.save();
        let persisted = db.load_into_settings().unwrap();
        assert_eq!(
            persisted.video_watched_to_end,
            app.settings.video_watched_to_end
        );
        let mut state = preferences_state_for_test(&persisted);

        state.clear_video_media_memory();
        // An explicit clear wins over records added after the user requested it.
        app.settings.video_watched_to_end.insert(after_clear_key);
        prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
        app.install_preferences_settings(state.settings);
        app.settings.save();
        let persisted = db.load_into_settings().unwrap();
        let reopened = preferences_state_for_test(&persisted);
        assert!(reopened.settings.video_watched_to_end.is_empty());
        assert!(reopened.settings.video_resume_positions.is_empty());
        assert!(reopened.settings.video_audio_track_choices.is_empty());
    }

    #[test]
    fn saved_position_preferences_only_accepted_ok_advances_media_clear_generation() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let generation = app.media_memory_clear_generation;
        let mut state = preferences_state_for_test(&app.settings);
        state.clear_video_media_memory();
        app.pref_state = Some(Box::new(state));
        let _ = app.preferences_dialog_has_unsaved_changes(); // Preview must not advance it.
        assert_eq!(app.media_memory_clear_generation, generation);
        app.discard_preferences_dialog();
        assert_eq!(app.media_memory_clear_generation, generation);
        let mut state = preferences_state_for_test(&app.settings);
        state.clear_video_media_memory();
        app.pref_state = Some(Box::new(state));
        app.apply_preferences_dialog(&ctx);
        assert_eq!(app.media_memory_clear_generation, generation + 1);
        app.pref_state = Some(Box::new(preferences_state_for_test(&app.settings)));
        app.apply_preferences_dialog(&ctx);
        assert_eq!(app.media_memory_clear_generation, generation + 1);
    }

    #[test]
    fn thumb_type_icon_preferences_ok_and_cancel() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::Thumbnail);
        let initial = crate::settings::DEFAULT_THUMB_SHOW_TYPE_ICON;
        let label = "サムネイルに種類アイコンを表示する";
        assert_eq!(harness.state().settings.thumb_show_type_icon, initial);
        harness.get_by_label(label).click();
        harness.run_steps(3);
        assert_eq!(harness.state().settings.thumb_show_type_icon, initial);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert_eq!(harness.state().settings.thumb_show_type_icon, !initial);
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().thumb_show_type_icon,
            !initial
        );
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Thumbnail);
        harness.run_steps(3);
        harness.get_by_label(label).click();
        harness.run_steps(3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.get_by_label("破棄して閉じる").click();
        harness.run_steps(3);
        assert_eq!(harness.state().settings.thumb_show_type_icon, !initial);
        assert_eq!(
            db.load_into_settings().unwrap().thumb_show_type_icon,
            !initial
        );
    }

    #[test]
    fn folder_cell_background_preferences_reselect_escape_and_backdrop_keep_draft() {
        use egui_kittest::kittest::Queryable;
        for dismiss in ["button", "escape", "backdrop"] {
            let mut harness = preferences_view_harness(PreferencesPage::General);
            let live = harness.state().settings.preferences_snapshot();
            let draft = {
                let state = harness.state_mut().pref_state.as_mut().unwrap();
                state.settings.folder_cell_background.enabled = true;
                state.settings.folder_cell_background.light = [255, 230, 140];
                state.settings.thumb_show_type_icon = !live.thumb_show_type_icon;
                state.settings.preferences_snapshot()
            };
            harness.run_steps(3);
            harness.get_by_label("  OK  ").click();
            harness.run_steps(3);
            let ratio = crate::folder_cell_background::display_text_contrast(
                draft.folder_cell_background.min_text_contrast(false),
            );
            let message = format!(
                "Light の色は文字とのコントラスト比が {ratio} (4.5:1 未満) です。検索結果のフォルダの場所や件数が読みにくくなることがあります。"
            );
            assert!(harness.get_by_label(&message).rect().is_positive());
            assert!(!harness.ctx.memory(|memory| memory.allows_interaction(
                crate::ui_dialogs::modal_backdrop::test_support::window_layer("環境設定")
            )));
            assert!(settings_equal_for_close_prompt(
                &harness.state().settings,
                &live
            ));
            // Enter belongs to the modal; it cannot commit the draft through Preferences.
            harness.key_press(egui::Key::Enter);
            harness.run_steps(3);
            assert!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .folder_background_confirmation
                    .is_some()
            );
            assert!(settings_equal_for_close_prompt(
                &harness.state().settings,
                &live
            ));
            match dismiss {
                "button" => harness.get_by_label("色を選び直す").click(),
                "escape" => harness.key_press(egui::Key::Escape),
                "backdrop" => {
                    let pos = egui::pos2(5.0, 5.0);
                    harness.event(egui::Event::PointerMoved(pos));
                    for pressed in [true, false] {
                        harness.event(egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        });
                        harness.run_steps(1);
                    }
                }
                _ => unreachable!(),
            }
            harness.run_steps(3);
            assert!(harness.state().show_preferences, "{dismiss}");
            assert!(
                !harness.state().show_preferences_discard_confirm,
                "{dismiss}"
            );
            let state = harness.state().pref_state.as_ref().unwrap();
            assert!(state.folder_background_confirmation.is_none(), "{dismiss}");
            assert_eq!(state.selected, PreferencesPage::Thumbnail, "{dismiss}");
            assert_eq!(
                state.highlight.map(|value| value.0),
                Some("thumbnail/folder-background")
            );
            assert!(
                settings_equal_for_close_prompt(&state.settings, &draft),
                "{dismiss}"
            );
            assert!(settings_equal_for_close_prompt(
                &harness.state().settings,
                &live
            ));
        }
    }

    #[test]
    fn folder_cell_background_preferences_unchanged_and_disabled_skip_confirmation() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::General);
        // OFF retains low-contrast colors without asking.
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .folder_cell_background
            .light = [255, 230, 140];
        harness.run_steps(3);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().show_preferences);
        assert_eq!(
            harness.state().settings.folder_cell_background.light,
            [255, 230, 140]
        );
        assert!(!harness.state().settings.folder_cell_background.enabled);
        // Enabling that retained color starts painting it, so OK must ask.
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::General);
        harness.run_steps(3);
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .folder_cell_background
            .enabled = true;
        harness.run_steps(3);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().settings.folder_cell_background.enabled);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .folder_background_confirmation,
            Some(vec![false])
        );
        harness.get_by_label("この色で設定").click();
        harness.run_steps(3);
        assert!(!harness.state().show_preferences);
        // Another preference changes without asking about the same live color again.
        let before = harness.state().settings.thumb_show_type_icon;
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::General);
        harness.run_steps(3);
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .thumb_show_type_icon = !before;
        harness.run_steps(3);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().show_preferences);
        assert!(harness.state().settings.folder_cell_background.enabled);
        assert_eq!(
            harness.state().settings.folder_cell_background.light,
            [255, 230, 140]
        );
        assert_eq!(harness.state().settings.thumb_show_type_icon, !before);
    }

    #[test]
    fn folder_cell_background_preferences_confirm_applies_saves_and_paints() {
        use egui_kittest::kittest::{NodeT, Queryable};
        fn collect_rects(
            shape: &egui::Shape,
            clip: egui::Rect,
            transform: egui::emath::TSTransform,
            rects: &mut Vec<(egui::Rect, egui::Color32, egui::Rect)>,
        ) {
            match shape {
                egui::Shape::Rect(rect) => rects.push((transform * rect.rect, rect.fill, clip)),
                egui::Shape::Vec(children) => {
                    for child in children {
                        collect_rects(child, clip, transform, rects);
                    }
                }
                _ => {}
            }
        }

        fn assert_grid_background(
            harness: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
            previous_probe: Option<egui::Pos2>,
        ) -> egui::Pos2 {
            let app = harness.state();
            assert_eq!(
                app.settings.grid_view_mode,
                crate::settings::GridViewMode::Thumbnail
            );
            assert_eq!(app.items.len(), 1);
            assert!(matches!(
                &app.items[0],
                crate::grid_item::GridItem::Folder(_)
            ));
            assert!(!app.items_are_drive_list);
            assert_eq!(app.selected, None);
            assert!(app.checked.is_empty());
            let response = harness
                .ctx
                .data(|data| {
                    data.get_temp::<egui::Response>(egui::Id::unique((
                        "grid_cell_input_response",
                        app.grid_scroll_context_id(),
                        0usize,
                    )))
                })
                .expect("production thumbnail grid must publish the folder cell");
            let dark = harness
                .ctx
                .data(|data| {
                    data.get_temp::<bool>(egui::Id::unique("folder_background_test_grid_dark"))
                })
                .expect("production grid theme must be recorded in the drawing pass");
            let setting = &app.settings.folder_cell_background;
            let expected = if setting.enabled {
                setting.color(dark)
            } else {
                crate::folder_cell_background::cell_background(
                    setting,
                    &app.items[0],
                    app.items_are_drive_list,
                    dark,
                    false,
                    false,
                )
            };
            let cell_transform = harness
                .ctx
                .layer_transform_to_global(response.layer_id)
                .unwrap_or(egui::emath::TSTransform::IDENTITY);
            let cell = cell_transform * response.rect;
            // Probe the empty area left of the icon, away from the corner mark and filename.
            // Reuse this screen position after OFF instead of accepting any white panel.
            let probe = previous_probe
                .unwrap_or_else(|| cell.center() - egui::vec2(cell.width() * 0.25, 0.0));
            let mut rects = Vec::new();
            for clipped in &harness.output().shapes {
                collect_rects(
                    &clipped.shape,
                    clipped.clip_rect,
                    clipped.transform_after_tessellation,
                    &mut rects,
                );
            }
            let overlapping: Vec<_> = rects
                .iter()
                .enumerate()
                .filter(|(_, (rect, _, _))| rect.intersects(cell))
                .collect();
            // Shapes are in paint order. The last filled Rect covering the probe
            // owns its background; an earlier panel fill cannot satisfy OFF.
            let top_fill = rects.iter().rev().find_map(|(rect, fill, clip)| {
                (fill.a() > 0 && rect.contains(probe) && clip.contains(probe)).then_some(*fill)
            });
            assert!(
                cell.is_positive() && cell.contains(probe) && top_fill == Some(expected),
                "production folder cell must use {expected:?}; cell_local={:?}; cell={cell:?}; \
                 probe={probe:?}; cell_transform={cell_transform:?}; top_fill={top_fill:?}; \
                 enabled={}; input_allowed={}; dark={}; setting={:?}; shape_count={}; \
                 overlapping Rects in paint order (index, (rect, fill, clip))={overlapping:#?}",
                response.rect,
                response.enabled(),
                app.grid_item_input_allowed(),
                dark,
                app.settings.folder_cell_background,
                harness.output().shapes.len(),
            );
            probe
        }

        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("folder-background-grid");
        std::fs::create_dir_all(folder.join("写真")).unwrap();
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.ui_theme = crate::settings::UiTheme::Light;
        app.load_folder_and_finish_for_test(folder);
        app.finish_page_identity_preparation_for_test();
        app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
        app.settings.grid_cols = 4;
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Failed; app.items.len()];
        app.selected = None;
        app.checked.clear();
        app.open_preferences_page(PreferencesPage::Thumbnail);
        // Harness は setup 後に既定 Dark を適用し、この fixture は render_apply_theme を通らない。
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Light);
            })
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                    // Closing Preferences resumes the real listing in this same Context.
                    if app.show_preferences {
                        app.show_preferences_dialog(&root_ui.ctx().clone());
                    } else {
                        let dark = root_ui.visuals().dark_mode;
                        root_ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                egui::Id::unique("folder_background_test_grid_dark"),
                                dark,
                            );
                        });
                        let _ = app.render_grid(root_ui);
                    }
                },
                app,
            );
        harness.run_steps(3);
        let label = "フォルダのセルの背景に色を付ける";
        let hex = "フォルダ背景 Light HEX";
        harness.get_by_label(label).click();
        harness.run_steps(3);
        // Exercise the real editor; no direct writes into the draft.
        harness.get_by_label(hex).focus();
        harness.run_steps(3);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run_steps(3);
        harness.get_by_label(hex).type_text("FFF");
        harness.run_steps(3);
        assert!(
            harness
                .get_by_label("  OK  ")
                .accesskit_node()
                .is_disabled()
        );
        assert!(!harness.state().settings.folder_cell_background.enabled);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run_steps(3);
        harness.get_by_label(hex).type_text("FFE68C");
        harness.run_steps(3);
        assert!(
            !harness
                .get_by_label("  OK  ")
                .accesskit_node()
                .is_disabled()
        );
        let dark_hex = "フォルダ背景 Dark HEX";
        harness.get_by_label(dark_hex).focus();
        harness.run_steps(3);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run_steps(3);
        harness.get_by_label(dark_hex).type_text("1E2314");
        harness.run_steps(3);
        assert!(
            !harness
                .get_by_label("  OK  ")
                .accesskit_node()
                .is_disabled()
        );
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(harness.state().show_preferences);
        assert!(!harness.state().settings.folder_cell_background.enabled);
        assert!(
            harness
                .get_by_label("フォルダの背景色の確認")
                .rect()
                .is_positive()
        );
        let before = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert!(
            !before
                .load_into_settings()
                .unwrap()
                .folder_cell_background
                .enabled
        );
        harness.get_by_label("この色で設定").click();
        harness.run_steps(3);
        let expected = crate::folder_cell_background::FolderCellBackground {
            enabled: true,
            light: [255, 230, 140],
            dark: [30, 35, 20],
        };
        assert!(!harness.state().show_preferences);
        assert_eq!(harness.state().settings.folder_cell_background, expected);
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().folder_cell_background,
            expected
        );
        let mut probe = Some(assert_grid_background(&harness, None));
        for (theme, dark) in [
            (crate::os_theme::ResolvedTheme::Light, false),
            (crate::os_theme::ResolvedTheme::Dark, true),
        ] {
            crate::os_theme::apply_resolved(&harness.ctx, theme);
            harness.run_steps(3);
            assert_eq!(
                harness.ctx.data(|data| data
                    .get_temp::<bool>(egui::Id::unique("folder_background_test_grid_dark"))),
                Some(dark)
            );
            probe = Some(assert_grid_background(&harness, probe));
        }
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Thumbnail);
        harness.run_steps(3);
        harness.get_by_label(label).click();
        harness.run_steps(3);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().settings.folder_cell_background.enabled);
        assert_eq!(
            harness.state().settings.folder_cell_background,
            crate::folder_cell_background::FolderCellBackground {
                enabled: false,
                ..expected
            }
        );
        for (theme, dark) in [
            (crate::os_theme::ResolvedTheme::Light, false),
            (crate::os_theme::ResolvedTheme::Dark, true),
        ] {
            crate::os_theme::apply_resolved(&harness.ctx, theme);
            harness.run_steps(3);
            assert_eq!(
                harness.ctx.data(|data| data
                    .get_temp::<bool>(egui::Id::unique("folder_background_test_grid_dark"))),
                Some(dark)
            );
            probe = Some(assert_grid_background(&harness, probe));
        }
    }

    #[test]
    fn favorite_cover_auto_crop_preferences_reload_uses_live_favorite_on_scope() {
        use crate::settings::{FavoriteCoverAutoCropPreference, FavoriteEntry};
        let mut before = Settings::default();
        before.thumb_cover_auto_crop = false;
        let mut favorite = FavoriteEntry::new("books".into(), PathBuf::from(r"C:\books"));
        favorite.cover_auto_crop = FavoriteCoverAutoCropPreference::On;
        before.favorites.push(favorite);
        let mut after = before.clone();
        after.thumb_cover_auto_crop_binding = crate::settings::ReadingDirection::Ltr;
        assert!(cover_auto_crop_changed(&before, &after));
        after = before.clone();
        after.thumb_cover_auto_crop_folders = !before.thumb_cover_auto_crop_folders;
        assert!(cover_auto_crop_changed(&before, &after));
        after = before.clone();
        after.favorites[0].cover_auto_crop = FavoriteCoverAutoCropPreference::Off;
        assert!(cover_auto_crop_changed(&before, &after));
    }

    #[test]
    fn thumb_cover_auto_crop_binding_reload_ignores_reading_direction_and_disabled_binding() {
        use crate::settings::ReadingDirection::{Ltr, Rtl};
        for enabled in [false, true] {
            let before = Settings {
                thumb_cover_auto_crop: enabled,
                ..Settings::default()
            };
            let mut after = before.clone();
            after.default_reading_direction = Rtl;
            assert!(!cover_auto_crop_changed(&before, &after));
            after.thumb_cover_auto_crop_binding = Ltr;
            assert_eq!(cover_auto_crop_changed(&before, &after), enabled);
            after.thumb_cover_auto_crop = !enabled;
            assert!(cover_auto_crop_changed(&before, &after));
        }
    }

    #[test]
    fn thumb_cover_auto_crop_folders_reload_only_when_automatic_is_enabled() {
        for enabled in [false, true] {
            for folders in [false, true] {
                let before = Settings {
                    thumb_cover_auto_crop: enabled,
                    thumb_cover_auto_crop_folders: folders,
                    ..Settings::default()
                };
                let mut after = before.clone();
                after.thumb_cover_auto_crop_folders = !folders;
                assert_eq!(cover_auto_crop_changed(&before, &after), enabled);
                assert_eq!(cover_auto_crop_changed(&after, &before), enabled);
                after.thumb_cover_auto_crop = !enabled;
                assert!(cover_auto_crop_changed(&before, &after));
            }
        }
    }

    #[test]
    fn thumb_cover_auto_crop_folders_preferences_disabled_ok_cancel_save_and_reopen() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness = preferences_view_harness(PreferencesPage::Thumbnail);
        let automatic = "つながった表紙から表表紙を自動で切り出す (書庫・PDF の本)";
        let folders = "画像フォルダの本も対象にする";
        assert!(harness.get_by_label(folders).accesskit_node().is_disabled());
        harness.get_by_label(automatic).scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label(automatic).click();
        harness.run_steps(3);
        assert!(!harness.get_by_label(folders).accesskit_node().is_disabled());
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Thumbnail);
        harness.run_steps(3);
        for (cancel, expected) in [(true, false), (false, true), (true, true)] {
            harness.get_by_label(folders).scroll_to_me();
            harness.run_steps(3);
            harness.get_by_label(folders).click();
            harness.run_steps(3);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .thumb_cover_auto_crop_folders,
                !harness.state().settings.thumb_cover_auto_crop_folders
            );
            harness
                .get_by_label(if cancel { "キャンセル" } else { "  OK  " })
                .click();
            harness.run_steps(3);
            if cancel {
                harness.get_by_label("破棄して閉じる").click();
                harness.run_steps(3);
            }
            assert_eq!(
                harness.state().settings.thumb_cover_auto_crop_folders,
                expected
            );
            assert_eq!(
                db.load_into_settings()
                    .unwrap()
                    .thumb_cover_auto_crop_folders,
                expected
            );
            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::Thumbnail);
            harness.run_steps(3);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .thumb_cover_auto_crop_folders,
                expected
            );
        }
        harness.get_by_label(automatic).scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label(automatic).click();
        harness.run_steps(3);
        assert!(harness.get_by_label(folders).accesskit_node().is_disabled());
        assert!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .thumb_cover_auto_crop_folders
        );
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        let saved = db.load_into_settings().unwrap();
        assert!(!saved.thumb_cover_auto_crop);
        assert!(saved.thumb_cover_auto_crop_folders);
    }

    #[test]
    fn thumb_cover_auto_crop_binding_preferences_disabled_ok_cancel_save_and_reopen() {
        use crate::settings::ReadingDirection::{Ltr, Rtl};
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness = preferences_view_harness(PreferencesPage::Thumbnail);
        let toggle = "つながった表紙から表表紙を自動で切り出す (書庫・PDF の本)";
        for label in ["右綴じ", "左綴じ"] {
            assert!(harness.get_by_label(label).accesskit_node().is_disabled());
        }
        harness.get_by_label(toggle).scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label(toggle).click();
        harness.run_steps(3);
        for label in ["右綴じ", "左綴じ"] {
            assert!(!harness.get_by_label(label).accesskit_node().is_disabled());
        }
        harness.get_by_label("左綴じ").scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("左綴じ").click();
        harness.run_steps(3);
        assert_eq!(harness.state().settings.thumb_cover_auto_crop_binding, Rtl);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert_eq!(harness.state().settings.thumb_cover_auto_crop_binding, Ltr);
        assert_eq!(
            db.load_into_settings()
                .unwrap()
                .thumb_cover_auto_crop_binding,
            Ltr
        );
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Thumbnail);
        harness.run_steps(3);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .thumb_cover_auto_crop_binding,
            Ltr
        );
        harness.get_by_label("右綴じ").scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("右綴じ").click();
        harness.run_steps(3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.get_by_label("破棄して閉じる").click();
        harness.run_steps(3);
        assert_eq!(harness.state().settings.thumb_cover_auto_crop_binding, Ltr);
        assert_eq!(
            db.load_into_settings()
                .unwrap()
                .thumb_cover_auto_crop_binding,
            Ltr
        );
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Thumbnail);
        harness.run_steps(3);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .thumb_cover_auto_crop_binding,
            Ltr
        );
    }

    #[test]
    fn thumb_cover_auto_crop_preferences_ok_cancel_save_and_reopen() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::Thumbnail);
        let label = "つながった表紙から表表紙を自動で切り出す (書庫・PDF の本)";
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        for (cancel, expected) in [(true, false), (false, true), (true, true), (false, false)] {
            harness.get_by_label(label).scroll_to_me();
            harness.run_steps(3);
            harness.get_by_label(label).click();
            harness.run_steps(3);
            let before = harness.state().settings.thumb_cover_auto_crop;
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .thumb_cover_auto_crop,
                !before
            );
            harness
                .get_by_label(if cancel { "キャンセル" } else { "  OK  " })
                .click();
            harness.run_steps(3);
            if cancel {
                harness.get_by_label("破棄して閉じる").click();
                harness.run_steps(3);
            }
            assert_eq!(harness.state().settings.thumb_cover_auto_crop, expected);
            assert_eq!(
                db.load_into_settings().unwrap().thumb_cover_auto_crop,
                expected
            );
            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::Thumbnail);
            harness.run_steps(3);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .thumb_cover_auto_crop,
                expected
            );
        }
    }

    #[test]
    fn preferences_narrow_layout_all_pages_fit_and_actions_visible() {
        use crate::test_ui::scroll_layout::ScrollLayout;
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness =
            preferences_view_harness_with_combo_reference(PreferencesPage::General, true);
        let window_id = preferences_window_id_for_test();
        let before = harness
            .ctx
            .memory(|memory| memory.area_rect(window_id))
            .unwrap();
        let start = before.right_center();
        let end = start - egui::vec2(before.width(), 0.0);
        harness.hover_at(start);
        harness.run_steps(2);
        harness.drag_at(start);
        harness.run_steps(2);
        harness.hover_at(end);
        harness.run_steps(3);
        harness.drop_at(end);
        harness.run_steps(4);
        let narrow = harness
            .ctx
            .memory(|memory| memory.area_rect(window_id))
            .unwrap();
        assert!(
            (narrow.width() - PREFERENCES_MIN_WIDTH).abs() <= 1.0,
            "minimum width not reached: before={before:?}, after={narrow:?}, configured={PREFERENCES_MIN_WIDTH}"
        );
        assert!(PREFERENCES_MIN_WIDTH <= 640.0);
        let mut failures = Vec::new();
        for &page in PreferencesPage::ALL {
            // Use the explicit page-open path, which restores the top instead
            // of carrying the previous page's saved scroll offset into this one.
            harness.state_mut().open_preferences_page(page);
            harness.run_steps(4);
            let mut width_reported = false;
            // Visit the entire page so ComboBoxes below the first viewport are checked too.
            for step in 0..128 {
                let (rendered, layout) = harness
                    .ctx
                    .data(|data| {
                        data.get_temp::<(PreferencesPage, ScrollLayout)>(egui::Id::unique(
                            "preferences_right_panel_layout",
                        ))
                    })
                    .expect("production preferences ScrollArea");
                assert_eq!(rendered, page);
                if step == 0 {
                    assert_eq!(
                        layout.offset.y, 0.0,
                        "page={page:?}: scan must start at the top: {layout:?}"
                    );
                }
                let tolerance = 1.0 / harness.ctx.pixels_per_point();
                if layout.content.x > layout.inner.width() + tolerance && !width_reported {
                    width_reported = true;
                    failures.push(format!("page={page:?} ({}) step={step}: content width {} > viewport {}; layout={layout:?}",
                        page.label(), layout.content.x, layout.inner.width()));
                    for role in [
                        egui::accesskit::Role::Label,
                        egui::accesskit::Role::ComboBox,
                        egui::accesskit::Role::Button,
                        egui::accesskit::Role::TextInput,
                    ] {
                        for node in harness.query_all_by_role(role) {
                            let rect = node.rect();
                            if rect.left() >= layout.inner.left()
                                && rect.top() >= layout.inner.top() - tolerance
                                && rect.top() < layout.inner.bottom()
                                && rect.bottom() > layout.inner.top()
                                && rect.right() > layout.inner.right() + tolerance
                            {
                                failures.push(format!(
                                    "page={page:?}: overflowing {role:?}, rect={rect:?}, node={:?}",
                                    node.accesskit_node()
                                ));
                            }
                        }
                    }
                }
                // ComboBox uses ButtonStyle's frame padding, text and icon height,
                // not just spacing.interact_size.y (vendor/egui combo_box.rs).
                let row_height = harness
                    .ctx
                    .data(|data| {
                        data.get_temp::<f32>(egui::Id::unique(
                            "preferences_single_line_combo_height",
                        ))
                    })
                    .expect("single-line reference ComboBox in this harness");
                for combo in harness.query_all_by_role(egui::accesskit::Role::ComboBox) {
                    let rect = combo.rect();
                    if rect.left() >= layout.inner.left() - tolerance
                        && rect.top() >= layout.inner.top() - tolerance
                        && rect.top() < layout.inner.bottom()
                        && rect.bottom() > layout.inner.top()
                        && rect.height() > row_height + tolerance
                    {
                        failures.push(format!("page={page:?} ({}) step={step}: ComboBox value={:?}, rect={rect:?}, one-row height={row_height}, node={:?}",
                            page.label(), combo.value(), combo.accesskit_node()));
                    }
                }
                for label in ["  OK  ", "キャンセル"] {
                    let rect = harness.get_by_label(label).rect();
                    if !harness.ctx.content_rect().contains_rect(rect) || !rect.is_positive() {
                        failures.push(format!(
                            "page={page:?}: action {label:?} outside 1093x614 screen: {rect:?}"
                        ));
                    }
                }
                let max_offset = (layout.content.y - layout.inner.height()).max(0.0);
                if layout.offset.y + tolerance >= max_offset {
                    break;
                }
                assert!(step < 127, "page={page:?}: failed to reach end: {layout:?}");
                harness.hover_at(layout.inner.center());
                harness.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -layout.inner.height() * 0.8),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                });
                harness.run_steps(6);
            }
        }
        assert!(
            failures.is_empty(),
            "narrow preferences at {PREFERENCES_MIN_WIDTH}px:\n{}",
            failures.join("\n")
        );
    }

    crate::test_parts::in_parts!(preferences_context_menu_layout_default_and_minimum_width_fit_and_controls_work => context_menu_layout_at_unit_scale [default_width minimum_width]);
    fn context_menu_layout_at_unit_scale(part: usize, parts: usize) {
        check_preferences_context_menu_layout_at_pixels_per_point(1.0, part, parts);
    }

    crate::test_parts::in_parts!(preferences_context_menu_layout_fractional_scale_fit_and_controls_work => context_menu_layout_at_fractional_scale [default_width minimum_width]);
    fn context_menu_layout_at_fractional_scale(part: usize, parts: usize) {
        // A one-row Galley can round taller than the combo at 1.4; the old
        // height comparison then moved even these short inline notes below it.
        // Keep the full scene/width matrix: fractional text rounding affects
        // inline notes, adjacent rows and control alignment through the same path.
        check_preferences_context_menu_layout_at_pixels_per_point(1.4, part, parts);
    }

    fn check_preferences_context_menu_layout_at_pixels_per_point(
        pixels_per_point: f32,
        part: usize,
        parts: usize,
    ) {
        use crate::context_menu_model::{
            ContextMenuItemId, ContextMenuLayoutSettings, ContextMenuParentId,
            ContextMenuPreviewItemState, ContextMenuPreviewScenario, ContextMenuSeparatorBefore,
            context_menu_layout_preview,
        };
        use crate::test_ui::scroll_layout::ScrollLayout;
        use egui_kittest::kittest::{NodeT, Queryable};

        fn collect_text_rows(
            shape: &egui::Shape,
            transform: egui::emath::TSTransform,
            rows: &mut HashMap<String, Vec<egui::Rect>>,
        ) {
            match shape {
                egui::Shape::Text(text) => {
                    rows.insert(
                        text.galley.text().to_owned(),
                        text.galley
                            .rows
                            .iter()
                            .map(|row| transform * row.rect().translate(text.pos.to_vec2()))
                            .collect(),
                    );
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect_text_rows(shape, transform, rows);
                    }
                }
                _ => {}
            }
        }

        for width in crate::test_parts::rows_of([720.0, PREFERENCES_MIN_WIDTH], part, parts) {
            // Fix the actual production Window before opening the page. Checking
            // only content against a Window that already grew would miss this bug.
            let mut harness =
                preferences_view_harness_with_combo_reference(PreferencesPage::General, true);
            harness
                .input_mut()
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(pixels_per_point);
            harness.run_steps(3);
            assert_eq!(harness.ctx.pixels_per_point(), pixels_per_point);
            let window_id = preferences_window_id_for_test();
            let before = harness
                .ctx
                .memory(|memory| memory.area_rect(window_id))
                .unwrap();
            let start = before.right_center();
            let end = start + egui::vec2(width - before.width(), 0.0);
            harness.hover_at(start);
            harness.run_steps(2);
            harness.drag_at(start);
            harness.run_steps(2);
            harness.hover_at(end);
            harness.run_steps(3);
            harness.drop_at(end);
            harness.run_steps(4);
            let fixed = harness
                .ctx
                .memory(|memory| memory.area_rect(window_id))
                .unwrap();
            assert!(
                (fixed.width() - width).abs() <= 1.0,
                "ppp={pixels_per_point}, width={width}: {fixed:?}"
            );

            for &scenario in ContextMenuPreviewScenario::ALL {
                harness
                    .state_mut()
                    .open_preferences_page(PreferencesPage::ContextMenuLayout);
                let state = harness.state_mut().pref_state.as_mut().unwrap();
                state.context_menu_preview_scenario = scenario;
                state.settings.context_menu_layout = ContextMenuLayoutSettings::default();
                state
                    .settings
                    .context_menu_layout
                    .set_visible(ContextMenuItemId::CopyFiles, false);
                state.settings.context_menu_layout.set_separator_before(
                    ContextMenuItemId::CopyImageToClipboard,
                    ContextMenuSeparatorBefore::Present,
                );
                for &parent in ContextMenuParentId::ALL {
                    state.context_menu_expanded.insert(parent, true);
                }
                harness.run_steps(6);
                assert_eq!(harness.ctx.pixels_per_point(), pixels_per_point);
                let layout_settings = harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .context_menu_layout
                    .clone();
                let preview = context_menu_layout_preview(scenario, &layout_settings);
                let orders: Vec<_> = ContextMenuParentId::ALL
                    .iter()
                    .map(|&parent| layout_settings.resolved_order(parent))
                    .collect();
                let row_height = harness
                    .ctx
                    .data(|data| {
                        data.get_temp::<f32>(egui::Id::unique(
                            "preferences_single_line_combo_height",
                        ))
                    })
                    .unwrap();
                let (status_height, item_spacing_y) = harness
                    .ctx
                    .data(|data| {
                        data.get_temp::<(f32, f32)>(egui::Id::unique(
                            "preferences_context_menu_line_heights",
                        ))
                    })
                    .unwrap();
                // At the default width these short names and statuses fit on
                // one row. The checks below also cover wrapping at minimum width.
                let inline_statuses: &[(ContextMenuItemId, &str)] = match (width == 720.0, scenario)
                {
                    (true, ContextMenuPreviewScenario::GridImageWithDynamicApps) => &[
                        (ContextMenuItemId::CutFiles, "切り取りはこの場面で先頭"),
                        (ContextMenuItemId::CopyFiles, "コピーは項目非表示中"),
                    ],
                    (true, ContextMenuPreviewScenario::FullscreenVideo) => &[(
                        ContextMenuItemId::CopyEditBundle,
                        "編集内容をコピーはこの場面で対象外",
                    )],
                    _ => &[],
                };
                for &(item, status_label) in inline_statuses {
                    let checkbox = harness.get_by_label(item.label()).rect();
                    let status = harness.get_by_label(status_label).rect();
                    assert!(
                        checkbox.y_range().contains(status.center().y)
                            && status.left() >= checkbox.right(),
                        "ppp={pixels_per_point}, width={width}, scenario={scenario:?}, item={item:?}: \
                         short item and status should share a row: {checkbox:?}, {status:?}"
                    );
                }
                let mut wrapped_status_items = std::collections::HashSet::new();
                let mut first_line_checked = std::collections::HashSet::new();
                for step in 0..128 {
                    let (_, layout) = harness
                        .ctx
                        .data(|data| {
                            data.get_temp::<(PreferencesPage, ScrollLayout)>(egui::Id::unique(
                                "preferences_right_panel_layout",
                            ))
                        })
                        .unwrap();
                    let tolerance = 1.0 / harness.ctx.pixels_per_point();
                    let mut painted_rows = HashMap::new();
                    for clipped in &harness.output().shapes {
                        collect_text_rows(
                            &clipped.shape,
                            clipped.transform_after_tessellation,
                            &mut painted_rows,
                        );
                    }
                    // Before the fix Grid centered a fixed-height child whose wrapped
                    // contents grew below its row; wrapping Labels also split status text.
                    for order in &orders {
                        let mut rows = Vec::new();
                        for &item in order {
                            let checkbox = harness.get_by_label(item.label()).rect();
                            let preview_rect = harness
                                .ctx
                                .data(|data| {
                                    data.get_temp::<egui::Rect>(egui::Id::unique((
                                        "context_menu_item_preview",
                                        item,
                                    )))
                                })
                                .unwrap();
                            let mut item_parts = vec![preview_rect, checkbox];
                            let (status_label, separator_suffix) = match preview.state(item) {
                                ContextMenuPreviewItemState::Unavailable => (
                                    Some(format!("{}はこの場面で対象外", item.label())),
                                    "（この場面では対象外）",
                                ),
                                ContextMenuPreviewItemState::Hidden => (
                                    Some(format!("{}は項目非表示中", item.label())),
                                    "（項目が非表示）",
                                ),
                                ContextMenuPreviewItemState::First => (
                                    Some(format!("{}はこの場面で先頭", item.label())),
                                    "（先頭のため非表示）",
                                ),
                                ContextMenuPreviewItemState::Available { .. } => (None, ""),
                            };
                            if let Some(label) = status_label {
                                let status = harness.get_by_label(&label).rect();
                                assert!(
                                    status.is_positive()
                                        && status.height() <= status_height + tolerance,
                                    "ppp={pixels_per_point}, width={width}, scenario={scenario:?}, item={item:?}: \
                                     status must stay on one line: {status:?}, height={status_height}"
                                );
                                if let Some(text_rows) = painted_rows.get(item.label()) {
                                    let text_bottom = text_rows.last().unwrap().bottom();
                                    if status.top() >= text_bottom - tolerance {
                                        // Automatic wrapping inherited the multi-line Checkbox's
                                        // height and centered the small note in that tall row.
                                        let gap = status.top() - text_bottom;
                                        assert!(
                                            (gap - item_spacing_y).abs() <= tolerance,
                                            "ppp={pixels_per_point}, width={width}, scenario={scenario:?}, item={item:?}: \
                                             wrapped note must follow the last text row directly: \
                                             text_bottom={text_bottom}, status={status:?}, \
                                             gap={gap}, spacing={item_spacing_y}"
                                        );
                                        if text_rows.len() > 1 {
                                            wrapped_status_items.insert(item);
                                        }
                                    } else {
                                        assert_eq!(
                                            text_rows.len(),
                                            1,
                                            "ppp={pixels_per_point}, width={width}, scenario={scenario:?}, item={item:?}: \
                                             a note following multi-line text must start below it"
                                        );
                                    }
                                }
                                item_parts.push(status);
                            }
                            let mut controls = vec![
                                harness
                                    .get_by_label(&format!(
                                        "{}の前の区切り線{separator_suffix}",
                                        item.label()
                                    ))
                                    .rect(),
                            ];
                            if order.len() > 1 {
                                for direction in ["上", "下"] {
                                    controls.push(
                                        harness
                                            .get_by_label(&format!(
                                                "{}を{direction}へ",
                                                item.label()
                                            ))
                                            .rect(),
                                    );
                                }
                            }
                            if layout_settings.separator_before(item)
                                != ContextMenuSeparatorBefore::Inherit
                            {
                                controls.push(
                                    harness
                                        .get_by_label(&format!(
                                            "{}の区切り線を既定に戻す",
                                            item.label()
                                        ))
                                        .rect(),
                                );
                            }
                            if let Some(text_rows) = painted_rows.get(item.label()) {
                                // Use the actual painted text row, not a height assumed from
                                // the Checkbox or the implementation's first-line reference.
                                let first_line_center = text_rows.first().unwrap().center().y;
                                for control in &controls {
                                    assert!(
                                        control.is_positive()
                                            && (control.center().y - first_line_center).abs()
                                                <= tolerance,
                                        "ppp={pixels_per_point}, width={width}, scenario={scenario:?}, item={item:?}: \
                                         controls must align with the checkbox's first line: \
                                         checkbox={checkbox:?}, center={first_line_center}, {control:?}"
                                    );
                                }
                                first_line_checked.insert(item);
                            }
                            let mut all_parts = item_parts.clone();
                            all_parts.extend(controls);
                            rows.push((item, item_parts, all_parts));
                        }
                        for pair in rows.windows(2) {
                            for part in &pair[0].1 {
                                for next_part in &pair[1].2 {
                                    assert!(
                                        part.bottom() <= next_part.top() + tolerance,
                                        "ppp={pixels_per_point}, width={width}, scenario={scenario:?}, step={step}: \
                                         {:?} {part:?} overlaps next row {:?} {next_part:?}",
                                        pair[0].0,
                                        pair[1].0
                                    );
                                }
                            }
                        }
                    }
                    let window = harness
                        .ctx
                        .memory(|memory| memory.area_rect(window_id))
                        .unwrap();
                    assert!(
                        (window.width() - width).abs() <= tolerance,
                        "ppp={pixels_per_point}, width={width}, scenario={scenario:?}: Window grew to {window:?}"
                    );
                    assert!(
                        layout.content.x <= layout.inner.width() + tolerance,
                        "ppp={pixels_per_point}, width={width}, scenario={scenario:?}, step={step}: {layout:?}"
                    );
                    for role in [
                        egui::accesskit::Role::CheckBox,
                        egui::accesskit::Role::Label,
                        egui::accesskit::Role::Button,
                        egui::accesskit::Role::ComboBox,
                    ] {
                        for node in harness.query_all_by_role(role) {
                            let rect = node.rect();
                            if rect.left() >= layout.inner.left() - tolerance
                                && rect.top() >= layout.inner.top() - tolerance
                                && rect.bottom() <= layout.inner.bottom() + tolerance
                            {
                                assert!(
                                    rect.right() <= layout.inner.right() + tolerance,
                                    "ppp={pixels_per_point}, width={width}, scenario={scenario:?}, {role:?}: {rect:?}, node={:?}",
                                    node.accesskit_node()
                                );
                                if role == egui::accesskit::Role::ComboBox {
                                    assert!(
                                        rect.height() <= row_height + tolerance,
                                        "ppp={pixels_per_point}, width={width}, scenario={scenario:?}: multi-line combo {rect:?}"
                                    );
                                }
                            }
                        }
                    }
                    for label in ["  OK  ", "キャンセル"] {
                        let rect = harness.get_by_label(label).rect();
                        assert!(
                            rect.is_positive() && harness.ctx.content_rect().contains_rect(rect)
                        );
                    }
                    let max_offset = (layout.content.y - layout.inner.height()).max(0.0);
                    if layout.offset.y + tolerance >= max_offset {
                        break;
                    }
                    assert!(step < 127, "failed to reach end: {layout:?}");
                    harness.hover_at(layout.inner.center());
                    harness.event(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -layout.inner.height() * 0.8),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    });
                    harness.run_steps(6);
                }
                for &item in orders.iter().flatten() {
                    assert!(
                        first_line_checked.contains(&item),
                        "ppp={pixels_per_point}, width={width}, scenario={scenario:?}: text row was never painted: {item:?}"
                    );
                }
                if width == PREFERENCES_MIN_WIDTH
                    && scenario == ContextMenuPreviewScenario::GridPdfPage
                {
                    for item in [
                        ContextMenuItemId::OrganizeFiles,
                        ContextMenuItemId::CombineReopen,
                    ] {
                        assert!(
                            wrapped_status_items.contains(&item),
                            "exercise the reported multi-line item and following note: {item:?}"
                        );
                    }
                }
            }

            let item = ContextMenuItemId::OpenFolderInExplorer;
            let state = harness.state_mut().pref_state.as_mut().unwrap();
            state.context_menu_preview_scenario = ContextMenuPreviewScenario::GridImage;
            state.settings.context_menu_layout = ContextMenuLayoutSettings::default();
            harness.run_steps(4);
            let separator_label = format!("{}の前の区切り線", item.label());
            harness.get_by_label(&separator_label).scroll_to_me();
            harness.run_steps(4);
            let checkbox = harness.get_by_label(item.label()).rect();
            let combo = harness.get_by_label(&separator_label).rect();
            assert!(
                checkbox.height() > combo.height(),
                "ppp={pixels_per_point}, width={width}: exercise a wrapped item, checkbox={checkbox:?}, combo={combo:?}"
            );
            let (_, layout) = harness
                .ctx
                .data(|data| {
                    data.get_temp::<(PreferencesPage, ScrollLayout)>(egui::Id::unique(
                        "preferences_right_panel_layout",
                    ))
                })
                .unwrap();
            for label in [separator_label.clone(), format!("{}を下へ", item.label())] {
                assert!(
                    layout
                        .inner
                        .contains_rect(harness.get_by_label(&label).rect()),
                    "{label}"
                );
            }
            harness.get_by_label(&separator_label).click();
            harness.run_steps(3);
            harness.get_by_label("表示").click();
            harness.run_steps(3);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .context_menu_layout
                    .separator_before(item),
                ContextMenuSeparatorBefore::Present
            );

            let order_before = harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .context_menu_layout
                .resolved_order(ContextMenuParentId::Root);
            let index = order_before
                .iter()
                .position(|&value| value == item)
                .unwrap();
            harness
                .get_by_label(&format!("{}を下へ", item.label()))
                .click();
            harness.run_steps(4);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .context_menu_layout
                    .resolved_order(ContextMenuParentId::Root)[index + 1],
                item
            );
            harness.get_by_label(item.label()).scroll_to_me();
            harness.run_steps(3);
            harness.get_by_label(item.label()).click();
            harness.run_steps(3);
            assert!(
                !harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .context_menu_layout
                    .is_visible(item)
            );
            assert!(
                harness
                    .get_by_label(&format!("{}は項目非表示中", item.label()))
                    .rect()
                    .is_positive()
            );
            let reset = format!("{}の区切り線を既定に戻す", item.label());
            harness.get_by_label(&reset).scroll_to_me();
            harness.run_steps(3);
            harness.get_by_label(&reset).click();
            harness.run_steps(3);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .context_menu_layout
                    .separator_before(item),
                ContextMenuSeparatorBefore::Inherit
            );
        }
    }

    #[test]
    fn preferences_minimum_width_is_clamped_to_small_screen() {
        let mut harness = preferences_view_harness(PreferencesPage::General);
        harness.set_size(egui::vec2(500.0, 614.0));
        harness.run_steps(5);
        let window = harness
            .ctx
            .memory(|memory| memory.area_rect(preferences_window_id_for_test()))
            .unwrap();
        assert!(
            window.width() <= 500.0 - 48.0 + 1.0,
            "clamped window={window:?}"
        );
    }

    #[test]
    fn preferences_restores_size_after_screen_clamp_settles() {
        let mut harness = preferences_view_harness(PreferencesPage::General);
        harness.run_steps(5);
        let rect = |ctx: &egui::Context| {
            ctx.memory(|memory| memory.area_rect(preferences_window_id_for_test()).unwrap())
        };
        let before = rect(&harness.ctx).size();
        harness.set_size(egui::vec2(550.0, 400.0));
        harness.run_steps(10);
        assert!(rect(&harness.ctx).width() < before.x);
        harness.set_size(egui::vec2(1093.0, 614.0));
        harness.run_steps(5);
        let restored = rect(&harness.ctx).size();
        assert!(
            (restored - before).abs().max_elem() <= 1.0,
            "before={before:?}, restored={restored:?}"
        );
    }

    #[test]
    fn preferences_opened_at_200_percent_restores_default_at_100_percent() {
        let mut app = crate::app::setup_app_for_test();
        app.open_preferences_page(PreferencesPage::General);
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Dark);
        let mut draw = |zoom: f32| {
            ctx.set_zoom_factor(zoom);
            for _ in 0..10 {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1093.0, 614.0) / ctx.zoom_factor(),
                        )),
                        ..Default::default()
                    },
                    |root| app.show_preferences_dialog(root.ctx()),
                );
                crate::egui_output::discard_headless_output(output);
            }
            ctx.memory(|memory| {
                memory
                    .area_rect(preferences_window_id_for_test())
                    .unwrap()
                    .size()
            })
        };
        let small = draw(2.0);
        assert!(small.x < 720.0 && small.y < 520.0);
        let restored = draw(1.0);
        assert!(restored.x >= 720.0 && restored.y >= 520.0, "{restored:?}");
    }

    #[test]
    fn preferences_page_switches_at_large_scale_restore_default_at_100_percent() {
        for zoom in [1.5, 2.0] {
            let mut app = crate::app::setup_app_for_test();
            app.open_preferences_page(PreferencesPage::General);
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Dark);
            let draw = |app: &mut App, zoom: f32| {
                ctx.set_zoom_factor(zoom);
                for _ in 0..10 {
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1093.0, 614.0) / ctx.zoom_factor(),
                            )),
                            ..Default::default()
                        },
                        |root| app.show_preferences_dialog(root.ctx()),
                    );
                    crate::egui_output::discard_headless_output(output);
                }
                ctx.memory(|memory| {
                    memory
                        .area_rect(preferences_window_id_for_test())
                        .unwrap()
                        .size()
                })
            };
            draw(&mut app, zoom);
            for page in [
                PreferencesPage::Thumbnail,
                PreferencesPage::Slideshow,
                PreferencesPage::Folder,
            ] {
                app.open_preferences_page(page);
                draw(&mut app, zoom);
                assert_eq!(app.pref_state.as_ref().unwrap().selected, page);
            }
            let restored = draw(&mut app, 1.0);
            assert!(
                restored.x >= 720.0 && restored.y >= 520.0,
                "opened at {zoom}: restored outer size={restored:?}"
            );
        }
    }

    #[test]
    fn preferences_user_resized_window_survives_screen_clamp_and_reopen() {
        let mut harness = preferences_view_harness(PreferencesPage::General);
        let screen = egui::vec2(1400.0, 1000.0);
        harness.set_size(screen);
        harness.run_steps(5);
        let rect = |ctx: &egui::Context| {
            ctx.memory(|memory| memory.area_rect(preferences_window_id_for_test()).unwrap())
        };
        let before = rect(&harness.ctx);
        let start = before.right_bottom() - egui::vec2(2.0, 2.0);
        let end = start + egui::vec2(120.0, 110.0);
        // Use the real corner hit target; viewport changes alone do not verify
        // that the user's own window size replaces the initial desired size.
        harness.event(egui::Event::PointerMoved(start));
        harness.run_steps(1);
        harness.event(egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
        harness.event(egui::Event::PointerMoved(end));
        harness.run_steps(1);
        harness.event(egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(5);
        let chosen = rect(&harness.ctx).size();
        assert!(chosen.x > before.width() + 80.0);
        assert!(chosen.y > before.height() + 70.0);

        let ctx = harness.ctx.clone();
        for zoom in [2.0, 1.0] {
            ctx.set_zoom_factor(zoom);
            for _ in 0..10 {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            screen / ctx.zoom_factor(),
                        )),
                        ..Default::default()
                    },
                    |root| harness.state_mut().show_preferences_dialog(root.ctx()),
                );
                crate::egui_output::discard_headless_output(output);
            }
            let size = rect(&ctx).size();
            if zoom == 2.0 {
                assert!(size.x < chosen.x && size.y < chosen.y);
            } else {
                assert!(
                    (size - chosen).abs().max_elem() * ctx.pixels_per_point() <= 1.0,
                    "chosen outer size={chosen:?}, restored outer size={size:?}"
                );
            }
        }

        harness.set_size(egui::vec2(550.0, 400.0));
        harness.run_steps(10);
        let clamped = rect(&harness.ctx).size();
        assert!(clamped.x < chosen.x && clamped.y < chosen.y);
        harness.set_size(screen);
        harness.run_steps(5);
        assert!(
            (rect(&harness.ctx).size() - chosen).abs().max_elem() <= 1.0,
            "chosen={chosen:?}, restored={:?}",
            rect(&harness.ctx)
        );
        harness.state_mut().request_close_preferences_dialog();
        harness.state_mut().show_preferences = true;
        harness.run_steps(5);
        assert!(
            (rect(&harness.ctx).size() - chosen).abs().max_elem() <= 1.0,
            "chosen={chosen:?}, reopened={:?}",
            rect(&harness.ctx)
        );
    }

    #[test]
    fn container_icon_kinds_preferences_small_dialog_controls_reachable() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::Thumbnail);
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1093.0, 614.0));
        // Reach the controls through the actual dialog's scroll area after visiting its end.
        harness.get_by_label("名前の文字サイズ:").scroll_to_me();
        harness.run_steps(3);
        for label in ["実フォルダ", "書庫 (ZIP・RAR など)", "PDF・EPUB"] {
            harness
                .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
                .scroll_to_me();
            harness.run_steps(3);
            assert!(
                bounds.contains_rect(
                    harness
                        .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
                        .rect()
                )
            );
            assert!(bounds.contains_rect(harness.get_by_label("  OK  ").rect()));
            assert!(bounds.contains_rect(harness.get_by_label("キャンセル").rect()));
            harness
                .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
                .click();
            harness.run_steps(3);
        }
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .thumb_container_icon_kinds,
            crate::grid_item::ContainerIconKinds::ALL
        );
        assert_eq!(
            harness.state().settings.thumb_container_icon_kinds,
            crate::grid_item::ContainerIconKinds::NONE
        );
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert_eq!(
            harness.state().settings.thumb_container_icon_kinds,
            crate::grid_item::ContainerIconKinds::ALL
        );
    }

    /// The favorite view state section comes after the category order grid and
    /// the name color table. At narrow widths those tables are wider than the
    /// page and widen its region; the section must still wrap to the visible
    /// width (sub-PC request 56, 2026-11-15).
    #[test]
    fn favorite_view_state_section_wraps_to_the_visible_width_after_wide_tables() {
        use egui_kittest::kittest::Queryable;
        const WIDTH: f32 = 220.0;
        let mut state = preferences_state_for_test(&Settings::default());
        state.favorite_view_state_entry_count = 3;
        state.favorite_view_state_active = true;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(WIDTH, 600.0))
            .build_ui_state(
                |root_ui, state| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .show(ui, |ui| pages::page_thumbnail(ui, state));
                    });
                },
                state,
            );
        harness.run_steps(3);
        let category_grid_right = harness
            .get_by_role_and_label(egui::accesskit::Role::RadioButton, "動画・音声 / 1")
            .rect()
            .right();
        assert!(
            category_grid_right > WIDTH,
            "fixture must keep a table wider than the page: {category_grid_right}"
        );
        let checkbox = harness
            .get_by_role_and_label(
                egui::accesskit::Role::CheckBox,
                "お気に入りごとに表示状態を記憶する",
            )
            .rect();
        let clear = harness
            .get_by_role_and_label(
                egui::accesskit::Role::Button,
                "保存済みの表示状態をすべてクリア…",
            )
            .rect();
        let count = harness.get_by_label("保存済み: 3 件").rect();
        for rect in [checkbox, clear, count] {
            assert!(rect.right() <= WIDTH, "{rect:?}");
        }
    }

    #[test]
    fn container_icon_kinds_preferences_narrow_row_wraps() {
        use egui_kittest::kittest::Queryable;
        let state = preferences_state_for_test(&Settings::default());
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(285.0, 600.0))
            .build_ui_state(
                |root_ui, state| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .show(ui, |ui| pages::page_thumbnail(ui, state));
                    });
                },
                state,
            );
        harness.run_steps(3);
        let folder = harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, "実フォルダ")
            .rect();
        let archive = harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, "書庫 (ZIP・RAR など)")
            .rect();
        let pdf = harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, "PDF・EPUB")
            .rect();
        assert!(
            pdf.top() > folder.top(),
            "checkboxes must wrap at narrow widths"
        );
        for rect in [folder, archive, pdf] {
            assert!(rect.left() >= 0.0 && rect.right() <= 285.0, "{rect:?}");
        }
    }

    #[test]
    fn thumb_container_icon_kinds_preferences_ok_cancel_save_and_reopen() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::Thumbnail);
        let label = "実フォルダ";
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        for (cancel, expected) in [(true, false), (false, true), (true, true), (false, false)] {
            if !harness.state().show_preferences {
                harness
                    .state_mut()
                    .open_preferences_page(PreferencesPage::Thumbnail);
                harness.run_steps(3);
            }
            let before = harness.state().settings.thumb_container_icon_kinds.folder;
            assert!(!harness.state().preferences_dialog_has_unsaved_changes());
            harness
                .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
                .scroll_to_me();
            harness.run_steps(3);
            harness
                .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
                .click();
            harness.run_steps(3);
            assert_eq!(
                harness.state().settings.thumb_container_icon_kinds.folder,
                before
            );
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .thumb_container_icon_kinds
                    .folder,
                !before
            );
            harness
                .get_by_label(if cancel { "キャンセル" } else { "  OK  " })
                .click();
            harness.run_steps(3);
            if cancel {
                harness.get_by_label("破棄して閉じる").click();
                harness.run_steps(3);
            }
            assert!(!harness.state().show_preferences);
            assert_eq!(
                harness.state().settings.thumb_container_icon_kinds.folder,
                expected
            );
            assert_eq!(
                db.load_into_settings()
                    .unwrap()
                    .thumb_container_icon_kinds
                    .folder,
                expected
            );
            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::Thumbnail);
            harness.run_steps(3);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .thumb_container_icon_kinds
                    .folder,
                expected
            );
        }
    }

    #[test]
    fn thumb_container_icon_kinds_preferences_restore_only_current_container_no_art() {
        use crate::grid_item::{GridItem, ThumbnailState};
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.current_folder = None;
        app.items = vec![
            GridItem::Folder("C:/books".into()),
            GridItem::ZipFile("C:/book.zip".into()),
            GridItem::PdfFile("C:/book.pdf".into()),
            GridItem::Folder("C:/pending".into()),
            GridItem::Folder("C:/failed".into()),
            GridItem::Image("C:/picture.png".into()),
            GridItem::Audio("C:/song.mp3".into()),
        ];
        app.thumbnails = vec![
            ThumbnailState::NoArt,
            ThumbnailState::NoArt,
            ThumbnailState::Evicted,
            ThumbnailState::Pending,
            ThumbnailState::Failed,
            ThumbnailState::NoArt,
            ThumbnailState::NoArt,
        ];
        app.selected = Some(1);
        app.grid_scroll.set_position(200.0);
        let scroll = app.grid_scroll.clone();
        let items = app.items.clone();
        let generation = app.items_generation;
        let state = |settings: &Settings, enabled| {
            let mut state = preferences_state_for_test(settings);
            state.settings.thumb_container_icon_kinds = if enabled {
                crate::grid_item::ContainerIconKinds::ALL
            } else {
                crate::grid_item::ContainerIconKinds::NONE
            };
            Box::new(state)
        };
        app.pref_state = Some(state(&app.settings, true));
        app.apply_preferences_dialog(&ctx);
        assert_eq!(
            app.settings.thumb_container_icon_kinds,
            crate::grid_item::ContainerIconKinds::ALL
        );
        assert!(matches!(app.thumbnails[0], ThumbnailState::NoArt));
        assert!(matches!(app.thumbnails[2], ThumbnailState::Evicted));

        // Cancel preserves both the live option and the suppressed display state.
        app.pref_state = Some(state(&app.settings, false));
        app.discard_preferences_dialog();
        assert_eq!(
            app.settings.thumb_container_icon_kinds,
            crate::grid_item::ContainerIconKinds::ALL
        );
        assert!(matches!(app.thumbnails[0], ThumbnailState::NoArt));
        app.pref_state = Some(state(&app.settings, false));
        app.apply_preferences_dialog(&ctx);
        assert_eq!(
            app.settings.thumb_container_icon_kinds,
            crate::grid_item::ContainerIconKinds::NONE
        );
        assert!(matches!(app.thumbnails[0], ThumbnailState::Pending));
        assert!(matches!(app.thumbnails[1], ThumbnailState::Pending));
        assert!(matches!(app.thumbnails[2], ThumbnailState::Evicted));
        assert!(matches!(app.thumbnails[3], ThumbnailState::Pending));
        assert!(matches!(app.thumbnails[4], ThumbnailState::Failed));
        assert!(matches!(app.thumbnails[5], ThumbnailState::NoArt));
        assert!(matches!(app.thumbnails[6], ThumbnailState::NoArt));
        assert!(app.current_folder.is_none());
        assert_eq!(app.items, items);
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.selected, Some(1));
        assert_eq!(app.grid_scroll, scroll);
    }

    #[test]
    fn thumb_image_names_preferences_toggle_ok_saves_and_cancel_preserves_grid_style() {
        use crate::thumb_overlay_layout::ThumbnailNameStyle;
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        app.settings.thumb_show_image_names = false;
        let mut harness = preferences_view_harness_from_app(PreferencesPage::Thumbnail, false, app);
        assert!(!ThumbnailNameStyle::from_settings(&harness.state().settings).include_image_names);
        let generation = harness.state().items_generation;
        harness
            .get_by_label("画像のファイル名を表示する")
            .scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("画像のファイル名を表示する").click();
        harness.run_steps(3);
        assert!(harness.state().preferences_dialog_has_unsaved_changes());
        assert!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .thumb_show_image_names
        );
        assert!(!harness.state().settings.thumb_show_image_names);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(harness.state().settings.thumb_show_image_names);
        assert_eq!(harness.state().items_generation, generation);
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert!(db.load_into_settings().unwrap().thumb_show_image_names);

        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let layout = crate::app::layout_cell_overlays(
                ui.painter(),
                egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(240.0, 180.0)),
                Default::default(),
                0,
                &crate::grid_item::GridItem::Image("photos/sakura.png".into()),
                &crate::grid_item::ThumbnailState::Pending,
                &[],
                None,
                None,
                false,
                crate::settings::VideoThumbnailIndicator::default(),
                crate::settings::AudioThumbnailIndicator::default(),
                false,
                None,
                None,
                None,
                false,
                ThumbnailNameStyle::from_settings(&harness.state().settings),
                false,
                false,
            );
            assert_eq!(layout.bottom_left.filename.unwrap().text, "sakura.png");
        });
        drop(crate::test_ui::headless_paint_output(output));

        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Thumbnail);
        harness.run_steps(3);
        harness
            .get_by_label("画像のファイル名を表示する")
            .scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("画像のファイル名を表示する").click();
        harness.run_steps(3);
        assert!(
            !harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .thumb_show_image_names
        );
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.get_by_label("破棄して閉じる").click();
        harness.run_steps(3);
        assert!(ThumbnailNameStyle::from_settings(&harness.state().settings).include_image_names);
        assert!(db.load_into_settings().unwrap().thumb_show_image_names);
        assert_eq!(harness.state().items_generation, generation);

        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Thumbnail);
        harness.run_steps(3);
        harness
            .get_by_label("画像のファイル名を表示する")
            .scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("画像のファイル名を表示する").click();
        harness.run_steps(3);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().settings.thumb_show_image_names);
        assert!(!db.load_into_settings().unwrap().thumb_show_image_names);
        assert_eq!(harness.state().items_generation, generation);
    }

    #[test]
    fn thumb_name_width_preferences_ok_reaches_grid_layout_and_cancel_preserves_it() {
        use crate::thumb_overlay_layout::ThumbnailNameStyle;
        use egui_kittest::kittest::Queryable;

        let mut harness = preferences_view_harness(PreferencesPage::Thumbnail);
        harness
            .get_by_label("ファイル名の表示幅を優先する")
            .scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("ファイル名の表示幅を優先する").click();
        harness.run_steps(3);
        assert!(!harness.state().settings.thumb_name_prioritize_width);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(harness.state().settings.thumb_name_prioritize_width);
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert!(db.load_into_settings().unwrap().thumb_name_prioritize_width);

        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                let cell =
                    egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(300.0, 180.0));
                let layout = crate::app::layout_cell_overlays(
                    ui.painter(),
                    cell,
                    Default::default(),
                    0,
                    &crate::grid_item::GridItem::ZipFile("abcdefghijklmnopqrstuvwx.zip".into()),
                    &crate::grid_item::ThumbnailState::Pending,
                    &[],
                    None,
                    None,
                    false,
                    crate::settings::VideoThumbnailIndicator::default(),
                    crate::settings::AudioThumbnailIndicator::default(),
                    false,
                    None,
                    None,
                    None,
                    false,
                    ThumbnailNameStyle::from_settings(&harness.state().settings),
                    false,
                    false,
                );
                let filename = layout.bottom_left.filename.unwrap();
                assert_eq!(filename.text, "abcdefghijklmnopqrstuvwx.zip");
                assert_eq!(filename.rect.center().x, cell.center().x);
                assert!(layout.bottom_left.container.unwrap().rect.max.y < filename.rect.min.y);
            });
        });
        let _ = crate::test_ui::headless_paint_output(output);
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Thumbnail);
        harness.run_steps(3);
        harness
            .get_by_label("ファイル名の表示幅を優先する")
            .scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("ファイル名の表示幅を優先する").click();
        harness.run_steps(3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.get_by_label("破棄して閉じる").click();
        harness.run_steps(3);
        assert!(harness.state().settings.thumb_name_prioritize_width);
        assert!(db.load_into_settings().unwrap().thumb_name_prioritize_width);
    }

    #[test]
    fn top_bar_name_display_preferences_narrow_rows_keep_label_and_combo_single_line() {
        use egui_kittest::kittest::Queryable;
        // The first width is the intentionally narrower snapshot stress case. The
        // second mirrors the minimum Window's pane, margins and solid scrollbar.
        for width in [300.0, PREFERENCES_MIN_WIDTH - 180.0 - 8.0] {
            for &mode in crate::settings::TopBarNameDisplay::all() {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(width, 220.0))
                    .build_ui_state(|root_ui, value| {
                        crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                            egui::CentralPanel::default()
                                .frame(egui::Frame::window(root_ui.style()))
                                .show(root_ui, |ui| {
                                    ui.spacing_mut().scroll = pref_panel_scroll_style();
                                    egui::ScrollArea::vertical()
                                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            pages::draw_top_bar_name_display_setting(ui, value);
                                            ui.separator();
                                            let reference = egui::ComboBox::from_id_salt("top_bar_single_line_reference")
                                                .selected_text("標準")
                                                .show_ui(ui, |_| {});
                                            crate::ui_helpers::set_accessibility_label(&reference.response, "1 行のコンボの高さの基準");
                                        });
                                });
                        });
                    }, mode);
                harness.run_steps(3);
                let label = harness
                    .get_by_role_and_label(egui::accesskit::Role::Label, "上部バーの名前表示")
                    .rect();
                let combo = harness
                    .get_by_role_and_label(egui::accesskit::Role::ComboBox, "上部バーの名前表示")
                    .rect();
                let reference = harness
                    .get_by_role_and_label(
                        egui::accesskit::Role::ComboBox,
                        "1 行のコンボの高さの基準",
                    )
                    .rect();
                assert!(
                    label.height() <= reference.height() + 1.0,
                    "width={width} mode={mode:?} label={label:?} reference={reference:?}"
                );
                assert!(
                    (combo.height() - reference.height()).abs() <= 1.0,
                    "width={width} mode={mode:?} combo={combo:?} reference={reference:?}"
                );
                assert!(label.left() >= 0.0 && label.right() <= width, "{label:?}");
                assert!(combo.left() >= 0.0 && combo.right() <= width, "{combo:?}");
                assert!(!label.intersects(combo), "label={label:?} combo={combo:?}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn top_bar_name_display_preferences_ok_updates_bar_cancel_preserves_and_db_roundtrips() {
        // Keep the headless immediate renderer local to a disposable test thread.
        std::thread::spawn(|| {
            use crate::settings::TopBarNameDisplay;
            use crate::ui_fullscreen::top_bar_name_tests::TopBarNameViewer;
            use egui_kittest::kittest::Queryable;
            let _input = crate::key_input::lock_test_input();
            let viewer = TopBarNameViewer::new();
            let mut app = crate::app::setup_app_for_test();
            viewer.seed(&mut app, true);
            let initial = viewer.frame(&mut app, vec![]);
            TopBarNameViewer::assert_name(
                &initial,
                TopBarNameViewer::FULL,
                TopBarNameViewer::SHORT,
            );
            let generation = app.items_generation;
            let mut harness =
                preferences_view_harness_from_app(PreferencesPage::SpreadMode, false, app);
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "上部バーの名前表示")
                .click();
            harness.run_steps(3);
            harness.get_by_label("ファイル名のみ").click();
            harness.run_steps(3);
            assert_eq!(
                harness.state().settings.top_bar_name_display,
                TopBarNameDisplay::FullPath
            );
            harness.get_by_label("  OK  ").click();
            harness.run_steps(3);
            assert!(!harness.state().show_preferences);
            assert_eq!(
                harness.state().settings.top_bar_name_display,
                TopBarNameDisplay::FileNameOnly
            );
            let committed = viewer.frame(harness.state_mut(), vec![]);
            TopBarNameViewer::assert_name(
                &committed,
                TopBarNameViewer::SHORT,
                TopBarNameViewer::FULL,
            );
            let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().top_bar_name_display,
                TopBarNameDisplay::FileNameOnly
            );
            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::SpreadMode);
            harness.run_steps(3);
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "上部バーの名前表示")
                .click();
            harness.run_steps(3);
            // Cancel an edit that would visibly change this window's bar if applied.
            harness.get_by_label("フルパス").click();
            harness.run_steps(3);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .top_bar_name_display,
                TopBarNameDisplay::FullPath
            );
            harness.get_by_label("キャンセル").click();
            harness.run_steps(3);
            harness.get_by_label("破棄して閉じる").click();
            harness.run_steps(3);
            assert!(!harness.state().show_preferences);
            assert_eq!(
                harness.state().settings.top_bar_name_display,
                TopBarNameDisplay::FileNameOnly
            );
            let cancelled = viewer.frame(harness.state_mut(), vec![]);
            TopBarNameViewer::assert_name(
                &cancelled,
                TopBarNameViewer::SHORT,
                TopBarNameViewer::FULL,
            );
            assert_eq!(
                db.load_into_settings().unwrap().top_bar_name_display,
                TopBarNameDisplay::FileNameOnly
            );
            assert_eq!(harness.state().items_generation, generation);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn thumb_name_preferences_combobox_ok_save_reload_and_cancel() {
        use egui_kittest::kittest::Queryable;

        let mut harness = preferences_view_harness(PreferencesPage::Thumbnail);
        assert!(!harness.state().preferences_dialog_has_unsaved_changes());
        let scale = harness.state().settings.ui_scale_factor;
        harness.get_by_label("名前の文字サイズ:").scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("名前の文字サイズ:").click();
        harness.run_steps(3);
        harness.get_by_label("175%").click();
        harness.run_steps(3);
        harness.get_by_label("名前の最大行数:").scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("名前の最大行数:").click();
        harness.run_steps(3);
        harness.get_by_label("4 行").click();
        harness.run_steps(3);
        assert!(harness.state().preferences_dialog_has_unsaved_changes());
        assert_eq!(harness.state().settings.thumb_name_font_scale_percent, 100);
        assert_eq!(harness.state().settings.thumb_name_max_lines, 1);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().show_preferences);
        assert_eq!(harness.state().settings.thumb_name_font_scale_percent, 175);
        assert_eq!(harness.state().settings.thumb_name_max_lines, 4);
        assert_eq!(harness.state().settings.ui_scale_factor, scale);

        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        let persisted = db.load_into_settings().unwrap();
        assert_eq!(persisted.thumb_name_font_scale_percent, 175);
        assert_eq!(persisted.thumb_name_max_lines, 4);
        assert_eq!(persisted.ui_scale_factor, scale);
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Thumbnail);
        harness.run_steps(3);
        assert!(!harness.state().preferences_dialog_has_unsaved_changes());
        harness.get_by_label("名前の文字サイズ:").scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("名前の文字サイズ:").click();
        harness.run_steps(3);
        harness.get_by_label("125%").click();
        harness.run_steps(3);
        harness.get_by_label("名前の最大行数:").scroll_to_me();
        harness.run_steps(3);
        harness.get_by_label("名前の最大行数:").click();
        harness.run_steps(3);
        harness.get_by_label("2 行").click();
        harness.run_steps(3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        assert!(harness.state().show_preferences_discard_confirm);
        harness.get_by_label("破棄して閉じる").click();
        harness.run_steps(3);
        assert!(!harness.state().show_preferences);
        assert_eq!(harness.state().settings.thumb_name_font_scale_percent, 175);
        assert_eq!(harness.state().settings.thumb_name_max_lines, 4);
        let after_cancel = db.load_into_settings().unwrap();
        assert_eq!(after_cancel.thumb_name_font_scale_percent, 175);
        assert_eq!(after_cancel.thumb_name_max_lines, 4);
    }

    #[test]
    fn page_count_883_preferences_toggle_invalidates_requirements_and_unchanged_ok_preserves_state()
    {
        use crate::app::LazyColumnState;
        use crate::grid_item::GridItem;

        let mut app = crate::app::setup_app_for_test();
        app.install_new_items(
            vec![GridItem::ZipFile(std::path::PathBuf::from("book.zip"))],
            vec![Some((1, 10))],
        );
        app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
        app.settings.thumb_show_media_duration = false;
        app.settings.thumb_show_resume_meter = false;
        app.settings.thumb_show_page_count = false;
        app.settings.selection_info_display_mode =
            crate::settings::SelectionInfoDisplayMode::Hidden;
        app.selected = None;
        app.items_are_drive_list = false;
        app.ai_model_facet_requested = false;
        app.details_image_dims_state = LazyColumnState::Disabled;

        let mut state = preferences_state_for_test(&app.settings);
        state.settings.thumb_show_page_count = true;
        prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
        app.install_preferences_settings(state.settings);
        assert_eq!(app.details_image_dims_state, LazyColumnState::NotRequested);
        assert!(app.settings.thumb_show_page_count);

        app.details_image_dims_state = LazyColumnState::Ready { failed: 0 };
        let unchanged_settings = (*app.settings).clone();
        app.install_preferences_settings(unchanged_settings);
        assert_eq!(
            app.details_image_dims_state,
            LazyColumnState::Ready { failed: 0 }
        );

        let mut state = preferences_state_for_test(&app.settings);
        state.settings.thumb_show_page_count = false;
        prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
        app.install_preferences_settings(state.settings);
        assert_eq!(app.details_image_dims_state, LazyColumnState::Disabled);
    }

    #[test]
    fn resume_meter_preferences_toggle_requeues_media_metadata_with_duration_badge_off() {
        use crate::app::LazyColumnState;
        use crate::grid_item::GridItem;

        for item in [
            GridItem::Video(std::path::PathBuf::from("resume-meter-video.mkv")),
            GridItem::Audio(std::path::PathBuf::from("resume-meter-audio.mp3")),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.install_new_items(vec![item], vec![Some((1, 10))]);
            app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
            app.settings.thumb_show_media_duration = false;
            app.settings.thumb_show_page_count = false;
            app.settings.thumb_show_resume_meter = false;
            app.selected = None;
            app.items_are_drive_list = false;
            app.ai_model_facet_requested = false;
            app.details_image_dims_state = LazyColumnState::Ready { failed: 0 };

            let mut state = preferences_state_for_test(&app.settings);
            state.settings.thumb_show_resume_meter = true;
            prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
            app.install_preferences_settings(state.settings);
            assert_eq!(app.details_image_dims_state, LazyColumnState::NotRequested);
            assert!(!app.settings.thumb_show_media_duration);

            // An unchanged OK must preserve the completed scan state.
            app.details_image_dims_state = LazyColumnState::Ready { failed: 0 };
            let unchanged = (*app.settings).clone();
            app.install_preferences_settings(unchanged);
            assert_eq!(
                app.details_image_dims_state,
                LazyColumnState::Ready { failed: 0 }
            );

            let mut state = preferences_state_for_test(&app.settings);
            state.settings.thumb_show_resume_meter = false;
            prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
            app.install_preferences_settings(state.settings);
            assert_eq!(app.details_image_dims_state, LazyColumnState::Disabled);
        }
    }

    #[test]
    fn fullscreen_in_page_scroll_preferences_ui_ok_save_reread_reopen_and_cancel() {
        use crate::settings::{
            FullscreenNScrollOrder, FullscreenUpDownKeyAction, FullscreenWheelAction,
        };

        let mut app = crate::app::setup_app_for_test();
        let data_dir = app.tmp.path().to_path_buf();
        let persisted = commit_in_page_scroll_preferences_ui_for_test(&mut app, &data_dir);
        let mut reopened = preferences_state_for_test(&persisted);
        assert_eq!(
            reopened.settings.fullscreen_up_down_key_action,
            FullscreenUpDownKeyAction::InPageScroll
        );
        assert_eq!(
            reopened.settings.fullscreen_wheel_action,
            FullscreenWheelAction::InPageScroll
        );
        assert_eq!(
            reopened.settings.fullscreen_n_scroll_order,
            FullscreenNScrollOrder::HorizontalFirst
        );
        reopened.settings.fullscreen_up_down_key_action = FullscreenUpDownKeyAction::PageTurn;
        reopened.settings.fullscreen_wheel_action = FullscreenWheelAction::PageTurn;
        reopened.settings.fullscreen_n_scroll_order = FullscreenNScrollOrder::VerticalFirst;
        app.pref_state = Some(Box::new(reopened));
        app.discard_preferences_dialog();
        assert_eq!(
            app.settings.fullscreen_up_down_key_action,
            FullscreenUpDownKeyAction::InPageScroll
        );
        assert_eq!(
            app.settings.fullscreen_wheel_action,
            FullscreenWheelAction::InPageScroll
        );
        assert_eq!(
            app.settings.fullscreen_n_scroll_order,
            FullscreenNScrollOrder::HorizontalFirst
        );
        let after_cancel = crate::settings_db::SettingsDb::open(&data_dir)
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert_eq!(
            after_cancel.fullscreen_up_down_key_action,
            app.settings.fullscreen_up_down_key_action
        );
        assert_eq!(
            after_cancel.fullscreen_wheel_action,
            app.settings.fullscreen_wheel_action
        );
        assert_eq!(
            after_cancel.fullscreen_n_scroll_order,
            app.settings.fullscreen_n_scroll_order
        );
    }

    #[test]
    fn resume_meter_preferences_ok_save_db_reread_reopen_and_cancel() {
        use crate::settings::FullscreenSeekDirection;

        let mut app = crate::app::setup_app_for_test();
        assert!(app.settings.thumb_show_resume_meter);
        let video_path = app.tmp.path().join("resume-meter-video.mkv");
        let audio_path = app.tmp.path().join("resume-meter-audio.mp3");
        let video_key = crate::adjustment_db::normalize_path(&video_path);
        let audio_key = crate::adjustment_db::normalize_path(&audio_path);
        for (enabled, direction) in [
            (false, FullscreenSeekDirection::LeftToRight),
            (true, FullscreenSeekDirection::FollowReading),
        ] {
            app.settings.video_resume_positions.insert(
                video_key.clone(),
                crate::settings::VideoResumePosition::Media(7.0),
            );
            app.settings.video_resume_positions.insert(
                audio_key.clone(),
                crate::settings::VideoResumePosition::Media(9.0),
            );
            let mut state = preferences_state_for_test(&app.settings);
            state.settings.thumb_show_resume_meter = enabled;
            state.settings.fullscreen_seek_direction = direction;

            // Both video and audio advance while the draft still contains their old positions.
            for (idx, path, position) in
                [(0, video_path.clone(), 18.0), (1, audio_path.clone(), 28.0)]
            {
                app.fs_cache.insert(
                    idx,
                    crate::fs_animation::FsCacheEntry::Video {
                        player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                            path, position,
                        )),
                        load_seq: 0,
                    },
                );
            }
            app.save_all_video_resume_positions();
            assert_eq!(
                state
                    .settings
                    .video_resume_positions
                    .get(&video_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&7.0)
            );
            assert_eq!(
                state
                    .settings
                    .video_resume_positions
                    .get(&audio_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&9.0)
            );

            // Runtime and other-dialog changes made after opening Preferences must survive OK.
            let width = app.settings.details_name_width + 17.0;
            app.settings.details_name_width = width;
            let favorite = crate::settings::FavoriteEntry::new(
                "during preferences".to_owned(),
                app.tmp.path().join("favorite"),
            );
            let favorite_id = favorite.id;
            app.settings.favorites = vec![favorite];
            prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
            app.install_preferences_settings(state.settings);
            assert_eq!(app.settings.thumb_show_resume_meter, enabled);
            assert_eq!(app.settings.fullscreen_seek_direction, direction);
            assert_eq!(app.settings.details_name_width, width);
            assert_eq!(app.settings.favorites[0].id, favorite_id);
            assert_eq!(
                app.settings
                    .video_resume_positions
                    .get(&video_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&18.0)
            );
            assert_eq!(
                app.settings
                    .video_resume_positions
                    .get(&audio_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&28.0)
            );
            app.settings.save();

            // Read the actual persisted DB, then construct a new real Preferences draft.
            let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
            let persisted = db.load_into_settings().unwrap();
            assert_eq!(persisted.thumb_show_resume_meter, enabled);
            assert_eq!(persisted.fullscreen_seek_direction, direction);
            assert_eq!(
                persisted
                    .video_resume_positions
                    .get(&video_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&18.0)
            );
            assert_eq!(
                persisted
                    .video_resume_positions
                    .get(&audio_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&28.0)
            );
            let mut reopened = preferences_state_for_test(&persisted);
            assert_eq!(reopened.settings.thumb_show_resume_meter, enabled);
            assert_eq!(reopened.settings.fullscreen_seek_direction, direction);

            reopened.settings.thumb_show_resume_meter = !enabled;
            reopened.settings.fullscreen_seek_direction =
                if direction == FullscreenSeekDirection::LeftToRight {
                    FullscreenSeekDirection::FollowReading
                } else {
                    FullscreenSeekDirection::LeftToRight
                };
            app.pref_state = Some(Box::new(reopened));
            app.discard_preferences_dialog();
            assert_eq!(app.settings.thumb_show_resume_meter, enabled);
            assert_eq!(app.settings.fullscreen_seek_direction, direction);
            assert_eq!(
                app.settings
                    .video_resume_positions
                    .get(&video_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&18.0)
            );
            assert_eq!(
                app.settings
                    .video_resume_positions
                    .get(&audio_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&28.0)
            );
            let after_cancel = db.load_into_settings().unwrap();
            assert_eq!(after_cancel.thumb_show_resume_meter, enabled);
            assert_eq!(after_cancel.fullscreen_seek_direction, direction);
            assert_eq!(
                after_cancel
                    .video_resume_positions
                    .get(&video_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&18.0)
            );
            assert_eq!(
                after_cancel
                    .video_resume_positions
                    .get(&audio_key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&28.0)
            );
            assert_eq!(
                preferences_state_for_test(&after_cancel)
                    .settings
                    .thumb_show_resume_meter,
                enabled
            );
        }
    }

    #[test]
    fn resume_meter_preferences_missing_setting_and_default_draft_are_on() {
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(
            preferences_state_for_test(&missing)
                .settings
                .thumb_show_resume_meter
        );
        assert!(
            preferences_state_for_test(&Settings::default())
                .settings
                .thumb_show_resume_meter
        );

        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        drop(db);
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'thumb_show_resume_meter'",
            [],
        )
        .unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(temp.path()).unwrap();
        assert!(
            preferences_state_for_test(&db.load_into_settings().unwrap())
                .settings
                .thumb_show_resume_meter
        );
    }

    #[test]
    fn preferences_ok_keeps_track_choice_confirmed_while_dialog_is_open() {
        let mut app = crate::app::setup_app_for_test();
        let key = crate::adjustment_db::normalize_path(std::path::Path::new("media/confirmed.mkv"));
        let state = preferences_state_for_test(&app.settings);
        app.settings
            .video_audio_track_choices
            .insert(key.clone(), saved_audio_choice_for_preferences_test(2));
        app.pref_state = Some(Box::new(state));
        assert!(!app.preferences_dialog_has_unsaved_changes());
        let mut state = app.pref_state.take().unwrap();
        prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
        *app.settings = state.settings;
        assert_eq!(
            app.settings.video_audio_track_choices.get(&key),
            Some(&saved_audio_choice_for_preferences_test(2))
        );
    }

    #[test]
    fn preferences_ok_and_cancel_keep_resume_position_saved_while_dialog_is_open() {
        let path = std::path::PathBuf::from("media/resume-during-preferences.mkv");
        let key = crate::adjustment_db::normalize_path(&path);
        for commit in [true, false] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.video_resume_positions.insert(
                key.clone(),
                crate::settings::VideoResumePosition::Media(7.0),
            );
            let state = preferences_state_for_test(&app.settings);
            let player = crate::video::VideoPlayer::disconnected_for_test(path.clone(), 18.0);
            app.fs_cache.insert(
                0,
                crate::fs_animation::FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
            // 周期保存と close 時保存が共有する App の書き手を、ダイアログ表示中に実行。
            app.save_all_video_resume_positions();
            assert_eq!(
                app.settings
                    .video_resume_positions
                    .get(&key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&18.0)
            );

            if commit {
                let mut state = state;
                prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
                *app.settings = state.settings;
            } else {
                app.pref_state = Some(Box::new(state));
                assert!(!app.preferences_dialog_has_unsaved_changes());
                app.discard_preferences_dialog();
            }
            assert_eq!(
                app.settings
                    .video_resume_positions
                    .get(&key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&18.0)
            );
        }
    }

    #[test]
    fn preferences_ok_and_cancel_do_not_restore_media_memory_cleared_live() {
        for commit in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let key = "media/cleared-live.mkv".to_owned();
            app.settings.video_resume_positions.insert(
                key.clone(),
                crate::settings::VideoResumePosition::Media(18.0),
            );
            app.settings.video_watched_to_end.insert(key.clone());
            app.settings
                .video_audio_track_choices
                .insert(key, saved_audio_choice_for_preferences_test(2));
            let mut state = preferences_state_for_test(&app.settings);
            app.execute_saved_position_clear(
                crate::keymap::KeyAction::ClearVideoMediaMemory,
                crate::app::ActionSurface::MainWindow,
            );
            assert!(
                !state.settings.video_resume_positions.is_empty(),
                "draft is stale"
            );
            if commit {
                prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
                app.install_preferences_settings(state.settings);
            } else {
                app.pref_state = Some(Box::new(state));
                app.discard_preferences_dialog();
            }
            assert!(app.settings.video_resume_positions.is_empty());
            assert!(app.settings.video_watched_to_end.is_empty());
            assert!(app.settings.video_audio_track_choices.is_empty());
        }
    }

    #[test]
    fn preferences_ok_and_cancel_follow_live_track_choice_delete_and_rename() {
        let old_path = std::path::Path::new("media/old.mkv");
        let new_path = std::path::Path::new("media/new.mkv");
        let old_key = crate::adjustment_db::normalize_path(old_path);
        let new_key = crate::adjustment_db::normalize_path(new_path);
        for rename in [false, true] {
            for commit in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                app.settings
                    .video_audio_track_choices
                    .insert(old_key.clone(), saved_audio_choice_for_preferences_test(2));
                let state = preferences_state_for_test(&app.settings);
                if rename {
                    app.migrate_video_resume_positions_for_renamed_path(old_path, new_path);
                } else {
                    app.purge_video_resume_positions_for_removed_paths(&[old_path.to_path_buf()]);
                }
                let expected = app.settings.video_audio_track_choices.clone();
                if commit {
                    let mut state = state;
                    prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
                    *app.settings = state.settings;
                } else {
                    app.pref_state = Some(Box::new(state));
                    app.discard_preferences_dialog();
                }
                assert_eq!(app.settings.video_audio_track_choices, expected);
                assert_eq!(
                    app.settings
                        .video_audio_track_choices
                        .contains_key(&old_key),
                    false
                );
                assert_eq!(
                    app.settings
                        .video_audio_track_choices
                        .contains_key(&new_key),
                    rename
                );
            }
        }
    }

    #[test]
    fn preferences_cancel_keeps_confirmed_choice_and_clear_ok_clears_both_maps() {
        let mut app = crate::app::setup_app_for_test();
        let key = crate::adjustment_db::normalize_path(std::path::Path::new("media/clear.mkv"));
        let state = preferences_state_for_test(&app.settings);
        app.settings
            .video_audio_track_choices
            .insert(key.clone(), saved_audio_choice_for_preferences_test(2));
        app.pref_state = Some(Box::new(state));
        app.discard_preferences_dialog();
        assert!(app.settings.video_audio_track_choices.contains_key(&key));

        let mut state = preferences_state_for_test(&app.settings);
        state.clear_video_media_memory();
        app.settings.video_resume_positions.insert(
            key.clone(),
            crate::settings::VideoResumePosition::Media(12.0),
        );
        app.settings.video_audio_track_choices.insert(
            "later.mkv".to_owned(),
            saved_audio_choice_for_preferences_test(3),
        );
        prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
        *app.settings = state.settings;
        assert!(app.settings.video_resume_positions.is_empty());
        assert!(app.settings.video_audio_track_choices.is_empty());
    }

    #[test]
    fn preferences_projects_attached_owner_while_main_runtime_is_dormant() {
        let state = PreferencesState::from_settings(
            &crate::settings::Settings::default(),
            crate::external_tool::LaunchTarget::None,
            None,
            crate::ai::trt_worker_lifecycle::TrtWorkerSnapshot::attached_for_projection_test(),
            false,
            0,
            0,
            0,
        );

        assert_eq!(
            state.trt_worker_phase,
            crate::ai::trt_worker_lifecycle::TrtWorkerPhase::Attached
        );
        assert!(state.current_runtime_fallback_reason.is_none());
    }

    fn operation_customize_with_edited_primary_click()
    -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        app.settings.fullscreen_primary_click =
            crate::settings::FullscreenPrimaryClickMode::PageTurn;
        assert!(app.settings.save_checked());
        app.show_operation_customize = true;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1200.0, 950.0))
            .build_ui_state(
                |root_ui, app| app.show_operation_customize_dialog(root_ui.ctx()),
                app,
            );
        harness.run();
        harness.get_by_label("動きの設定").click();
        harness.run();
        harness
            .get_by_label("クリックでは送らず、ダブルクリックで閉じる")
            .scroll_to_me();
        harness.run();
        harness
            .get_by_label("クリックでは送らず、ダブルクリックで閉じる")
            .click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .fullscreen_primary_click,
            crate::settings::FullscreenPrimaryClickMode::DoubleClickClose
        );
        assert_eq!(
            harness.state().settings.fullscreen_primary_click,
            crate::settings::FullscreenPrimaryClickMode::PageTurn,
            "ラジオを選んだだけでは未適用"
        );
        harness
    }

    #[test]
    fn operation_customize_primary_click_radio_ok_persists_to_settings_db() {
        use crate::settings::FullscreenPrimaryClickMode;
        use egui_kittest::kittest::Queryable;

        let mut harness = operation_customize_with_edited_primary_click();
        harness.get_by_label("  OK  ").click();
        harness.run();
        assert!(!harness.state().show_operation_customize);
        assert!(harness.state().operation_customize_state.is_none());
        assert_eq!(
            harness.state().settings.fullscreen_primary_click,
            FullscreenPrimaryClickMode::DoubleClickClose
        );
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().fullscreen_primary_click,
            FullscreenPrimaryClickMode::DoubleClickClose
        );

        harness.state_mut().show_operation_customize = true;
        harness.run();
        assert_eq!(
            harness
                .state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .fullscreen_primary_click,
            FullscreenPrimaryClickMode::DoubleClickClose
        );
        assert!(
            !harness
                .state()
                .operation_customize_dialog_has_unsaved_changes()
        );
    }

    #[test]
    fn operation_customize_primary_click_radio_cancel_prompts_before_discard() {
        use crate::settings::FullscreenPrimaryClickMode;
        use egui_kittest::kittest::Queryable;

        let mut harness = operation_customize_with_edited_primary_click();
        harness.get_by_label("キャンセル").click();
        harness.run();
        assert!(harness.state().show_operation_customize);
        assert!(harness.state().show_operation_customize_discard_confirm);
        assert!(
            harness
                .query_by_label("操作カスタマイズの変更を破棄しますか？")
                .is_some()
        );
        harness.get_by_label("破棄して閉じる").click();
        harness.run();
        assert!(!harness.state().show_operation_customize);
        assert!(harness.state().operation_customize_state.is_none());
        assert_eq!(
            harness.state().settings.fullscreen_primary_click,
            FullscreenPrimaryClickMode::PageTurn
        );
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().fullscreen_primary_click,
            FullscreenPrimaryClickMode::PageTurn
        );
    }

    #[test]
    fn operation_customize_edited_bundle_preserves_live_menu_layouts() {
        let mut app = crate::app::setup_app_for_test();
        let state = preferences_state_for_test(&app.settings);
        app.settings
            .menu_layout
            .hidden_commands
            .push("SettingsOperationCustomize".into());
        app.settings.context_menu_layout.set_visible(
            crate::context_menu_model::ContextMenuItemId::CopyPath,
            false,
        );
        let menu_layout = app.settings.menu_layout.clone();
        let context_menu_layout = app.settings.context_menu_layout.clone();
        app.operation_customize_state = Some(Box::new(state));
        assert!(!app.operation_customize_dialog_has_unsaved_changes());
        let state = app.operation_customize_state.take().unwrap();
        app.apply_operation_customize_state(state);
        assert_eq!(app.settings.menu_layout, menu_layout);
        assert_eq!(app.settings.context_menu_layout, context_menu_layout);
    }

    /// 操作カスタマイズで切った設定が、OK で本体へ届く。
    ///
    /// この経路は編集した `Settings` を丸ごと採用せず、**bundle へ写した項目だけ**を
    /// 反映する。写し忘れると、画面では切れているのに保存されず、開き直すと戻る
    /// (2026-09-02 実機報告)。未保存判定にも同じ写し忘れが効くので、閉じるときの
    /// 確認も出ないまま黙って捨てられる。
    #[test]
    fn turning_the_gamepad_off_in_the_dialog_reaches_the_app() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;

        let mut state = PreferencesState::from_settings(
            &app.settings,
            crate::external_tool::LaunchTarget::None,
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        );
        state.settings.gamepad_enabled = false;

        app.operation_customize_state = Some(Box::new(state));
        assert!(
            app.operation_customize_dialog_has_unsaved_changes(),
            "切った状態は未保存の変更として数える"
        );

        let state = app.operation_customize_state.take().unwrap();
        app.apply_operation_customize_state(state);
        assert!(!app.settings.gamepad_enabled, "OK で本体へ届く");
    }

    #[test]
    fn normal_wheel_three_values_merge_as_one_group_in_both_dialogs() {
        use crate::ring_shortcut::{VideoNormalWheelActionId, VideoNormalWheelSettings};

        let initial = VideoNormalWheelSettings {
            action: VideoNormalWheelActionId::NavigateItems,
            seek_secs: 11,
            alt_seek_secs: 41,
        };
        let live = VideoNormalWheelSettings {
            action: VideoNormalWheelActionId::Seek,
            seek_secs: 23,
            alt_seek_secs: 83,
        };
        for preferences in [false, true] {
            // Changing any member selects the whole edited group; untouched and
            // fully reverted drafts select the whole live group.
            for member in ["untouched", "reverted", "action", "seek", "alt_seek"] {
                let mut app = crate::app::setup_app_for_test();
                app.settings
                    .ring_shortcuts
                    .set_video_normal_wheel_settings(initial);
                let mut state = preferences_state_for_test(&app.settings);
                assert_eq!(state.initial_video_normal_wheel_settings, initial);
                let mut edited = initial;
                match member {
                    "action" => edited.action = VideoNormalWheelActionId::AdjustVolume,
                    "seek" => edited.seek_secs = 17,
                    "alt_seek" => edited.alt_seek_secs = 67,
                    "reverted" => {
                        state
                            .settings
                            .ring_shortcuts
                            .set_video_normal_wheel_settings(live);
                    }
                    _ => {}
                }
                state
                    .settings
                    .ring_shortcuts
                    .set_video_normal_wheel_settings(edited);
                app.settings
                    .ring_shortcuts
                    .set_video_normal_wheel_settings(live);
                let expected = if edited == initial { live } else { edited };
                if preferences {
                    app.pref_state = Some(Box::new(state));
                    assert_eq!(
                        app.preferences_dialog_has_unsaved_changes(),
                        edited != initial,
                        "{member}"
                    );
                    let mut state = app.pref_state.take().unwrap();
                    prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
                    assert_eq!(
                        state.settings.ring_shortcuts.video_normal_wheel_settings(),
                        expected,
                        "{member}"
                    );
                } else {
                    app.operation_customize_state = Some(Box::new(state));
                    assert_eq!(
                        app.operation_customize_dialog_has_unsaved_changes(),
                        edited != initial,
                        "{member}"
                    );
                    let state = app.operation_customize_state.take().unwrap();
                    app.apply_operation_customize_state(state);
                    assert_eq!(
                        app.settings.ring_shortcuts.video_normal_wheel_settings(),
                        expected,
                        "{member}"
                    );
                }
            }
        }
    }

    #[test]
    fn normal_wheel_group_cancel_and_reopen_keep_both_seek_amounts() {
        use crate::ring_shortcut::{VideoNormalWheelActionId, VideoNormalWheelSettings};
        use egui_kittest::kittest::Queryable;
        for preferences in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let initial = VideoNormalWheelSettings {
                action: VideoNormalWheelActionId::Seek,
                seek_secs: 11,
                alt_seek_secs: 41,
            };
            app.settings
                .ring_shortcuts
                .set_video_normal_wheel_settings(initial);
            if preferences {
                app.open_preferences_page(PreferencesPage::Video);
            } else {
                app.show_operation_customize = true;
            }
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1200.0, 950.0))
                .build_ui_state(
                    move |root_ui, app| {
                        if preferences {
                            app.show_preferences_dialog(root_ui.ctx());
                        } else {
                            app.show_operation_customize_dialog(root_ui.ctx());
                        }
                    },
                    app,
                );
            harness.run();
            if !preferences {
                harness.get_by_label("動きの設定").click();
                harness.run();
            }
            let draft = if preferences {
                harness.state_mut().pref_state.as_mut().unwrap()
            } else {
                harness
                    .state_mut()
                    .operation_customize_state
                    .as_mut()
                    .unwrap()
            };
            draft
                .settings
                .ring_shortcuts
                .set_video_normal_wheel_settings(VideoNormalWheelSettings {
                    action: VideoNormalWheelActionId::AdjustVolume,
                    seek_secs: 19,
                    alt_seek_secs: 79,
                });
            harness.run();
            harness.get_by_label("キャンセル").click();
            harness.run();
            assert!(if preferences {
                harness.state().show_preferences_discard_confirm
            } else {
                harness.state().show_operation_customize_discard_confirm
            });
            harness.get_by_label("破棄して閉じる").click();
            harness.run();
            assert!(if preferences {
                !harness.state().show_preferences && harness.state().pref_state.is_none()
            } else {
                !harness.state().show_operation_customize
                    && harness.state().operation_customize_state.is_none()
            });
            assert_eq!(
                harness
                    .state()
                    .settings
                    .ring_shortcuts
                    .video_normal_wheel_settings(),
                initial
            );
            if preferences {
                harness
                    .state_mut()
                    .open_preferences_page(PreferencesPage::Video);
            } else {
                harness.state_mut().show_operation_customize = true;
            }
            harness.run();
            if !preferences {
                harness.get_by_label("動きの設定").click();
                harness.run();
            }
            let reopened = if preferences {
                harness.state().pref_state.as_ref().unwrap()
            } else {
                harness.state().operation_customize_state.as_ref().unwrap()
            };
            assert_eq!(reopened.initial_video_normal_wheel_settings, initial);
            assert_eq!(
                reopened
                    .settings
                    .ring_shortcuts
                    .video_normal_wheel_settings(),
                initial
            );
            assert_eq!(
                harness
                    .state()
                    .settings
                    .ring_shortcuts
                    .video_normal_wheel_settings(),
                initial
            );
        }
    }

    #[test]
    fn video_normal_wheel_setting_survives_both_settings_dialog_commit_paths() {
        use crate::ring_shortcut::VideoNormalWheelActionId;

        let mut app = crate::app::setup_app_for_test();
        let mut operation_state = preferences_state_for_test(&app.settings);
        operation_state
            .settings
            .ring_shortcuts
            .video_normal_wheel_action = VideoNormalWheelActionId::AdjustVolume;
        app.apply_operation_customize_state(Box::new(operation_state));
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            VideoNormalWheelActionId::AdjustVolume,
            "操作カスタマイズの OK 経路は通常ホイール設定を本体へ渡す"
        );

        let mut preferences_state = preferences_state_for_test(&app.settings);
        preferences_state
            .settings
            .ring_shortcuts
            .video_normal_wheel_action = VideoNormalWheelActionId::NavigateItems;
        app.pref_state = Some(Box::new(preferences_state));
        assert!(
            app.preferences_dialog_has_unsaved_changes(),
            "Videoページで変えた通常ホイール設定は未保存変更として扱う"
        );
        let mut preferences_state = app.pref_state.take().unwrap();
        prepare_preferences_state_settings_for_commit(&mut preferences_state, &mut app.settings);
        assert_eq!(
            preferences_state
                .settings
                .ring_shortcuts
                .video_normal_wheel_action,
            VideoNormalWheelActionId::NavigateItems,
            "環境設定の全体差し替え前処理は、Videoページで編集した値を保持する"
        );
        *app.settings = preferences_state.settings;
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            VideoNormalWheelActionId::NavigateItems,
            "環境設定の OK 経路は通常ホイール設定を本体へ渡す"
        );

        let mut unchanged_preferences = preferences_state_for_test(&app.settings);
        app.settings.ring_shortcuts.video_normal_wheel_action =
            VideoNormalWheelActionId::AdjustVolume;
        prepare_preferences_state_settings_for_commit(
            &mut unchanged_preferences,
            &mut app.settings,
        );
        assert_eq!(
            unchanged_preferences
                .settings
                .ring_shortcuts
                .video_normal_wheel_action,
            VideoNormalWheelActionId::AdjustVolume,
            "Videoページで未変更なら、操作カスタマイズ側の新しい値を巻き戻さない"
        );
    }

    #[test]
    fn audio_device_selection_ok_save_reload_reaches_next_open() {
        audio_output_selection_ok_save_reload(false);
    }
    #[test]
    fn exclusive_selection_ok_save_reload_keeps_running_rate_for_next_open() {
        audio_output_selection_ok_save_reload(true);
    }
    #[test]
    fn exclusive_rate_auto_reset_ok_persists_and_cancel_preserves_saved_selection() {
        use crate::video::audio_device::{OutputDeviceInfo, RunningOutput};
        use egui_kittest::kittest::Queryable;
        for save in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.audio_output_mode = crate::settings::AudioOutputMode::WasapiExclusive;
            app.settings.audio_output_device_id = Some("wide".into());
            app.settings.audio_output_device_label = "wide".into();
            app.settings.audio_output_sample_rate = Some(48_000);
            let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
            db.save_full(&app.settings).unwrap();
            let devices = vec![
                OutputDeviceInfo {
                    id: "wide".into(),
                    label: "wide".into(),
                    mix_rate: Some(48_000),
                    exclusive_default_rate: Some(48_000),
                    exclusive_rates: vec![48_000],
                    is_default: true,
                },
                OutputDeviceInfo {
                    id: "narrow".into(),
                    label: "narrow".into(),
                    mix_rate: Some(44_100),
                    exclusive_default_rate: Some(44_100),
                    exclusive_rates: vec![44_100],
                    is_default: false,
                },
            ];
            let notice = "48 kHz を排他で使えない機器が選ばれたため、「機器の既定」に戻しました。";
            let mut state = preferences_state_for_test(&app.settings);
            state.audio_output_devices.list = audio_output::DeviceList::Ready(devices.clone());
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(700.0, 700.0))
                .build_ui(|ui| {
                    audio_output::draw_with_rate(
                        ui,
                        &mut state.settings,
                        &mut state.audio_output_devices,
                        Some(RunningOutput::default()),
                    );
                });
            harness.run();
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "出力機器:")
                .click();
            harness.run();
            harness.get_by_label("narrow").click();
            harness.run();
            assert!(harness.query_by_label(notice).is_some());
            drop(harness);
            assert_eq!(state.settings.audio_output_sample_rate, None);
            app.pref_state = Some(Box::new(state));
            if save {
                app.commit_preferences_dialog(&egui::Context::default());
            } else {
                app.discard_preferences_dialog();
            }
            let restored = db.load_into_settings().unwrap();
            assert_eq!(
                restored.audio_output_sample_rate,
                if save { None } else { Some(48_000) }
            );
            assert_eq!(
                restored.audio_output_device_id.as_deref(),
                Some(if save { "narrow" } else { "wide" })
            );
            assert_eq!(
                app.settings.audio_output_sample_rate,
                restored.audio_output_sample_rate
            );
            assert_eq!(
                app.settings.audio_output_device_id,
                restored.audio_output_device_id
            );
            let mut reopened = preferences_state_for_test(&restored);
            reopened.audio_output_devices.list = audio_output::DeviceList::Ready(devices);
            let mut display = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(700.0, 700.0))
                .build_ui(|ui| {
                    audio_output::draw_with_rate(
                        ui,
                        &mut reopened.settings,
                        &mut reopened.audio_output_devices,
                        Some(RunningOutput::default()),
                    );
                });
            display.run();
            assert!(display.query_by_label(notice).is_none());
        }
    }

    fn audio_output_selection_ok_save_reload(exclusive: bool) {
        use crate::video::audio_device::*;
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
        let mut state = preferences_state_for_test(&app.settings);
        state.settings.audio_output_sample_rate = Some(192_000);
        state.audio_output_devices.list = audio_output::DeviceList::Ready(vec![OutputDeviceInfo {
            exclusive_rates: vec![44_100, 48_000, 96_000],
            exclusive_default_rate: Some(44_100),
            id: "fake-device".into(),
            label: "Fake output".into(),
            mix_rate: Some(44_100),
            is_default: false,
        }]);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(620.0, 600.0))
            .build_ui(|ui| {
                audio_output::draw_with_rate(
                    ui,
                    &mut state.settings,
                    &mut state.audio_output_devices,
                    Some(RunningOutput {
                        sample_rate: 96_000,
                        endpoint: None,
                    }),
                );
            });
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "出力機器:")
            .click();
        harness.run();
        harness.get_by_label("Fake output").click();
        harness.run();
        if exclusive {
            harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, "WASAPI 排他")
                .click();
            harness.run();
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "サンプルレート:")
                .click();
            harness.run();
            harness.get_by_label("44.1 kHz").click();
            harness.run();
        }
        drop(harness);
        app.pref_state = Some(Box::new(state));
        app.commit_preferences_dialog(&egui::Context::default());
        let restored = db.load_into_settings().unwrap();
        assert_eq!(
            restored.audio_output_device_id.as_deref(),
            Some("fake-device")
        );
        assert_eq!(restored.audio_output_device_label, "Fake output");
        assert_eq!(
            restored.audio_output_sample_rate,
            Some(if exclusive { 44_100 } else { 192_000 })
        );
        assert_eq!(
            restored.audio_output_mode,
            if exclusive {
                crate::settings::AudioOutputMode::WasapiExclusive
            } else {
                crate::settings::AudioOutputMode::Shared
            }
        );
        let mut reopened = preferences_state_for_test(&restored);
        reopened.audio_output_devices.list =
            audio_output::DeviceList::Ready(vec![OutputDeviceInfo {
                exclusive_rates: vec![44_100, 48_000, 96_000],
                exclusive_default_rate: Some(44_100),
                id: "fake-device".into(),
                label: "Fake output".into(),
                mix_rate: Some(44_100),
                is_default: false,
            }]);
        let mut display = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(620.0, 600.0))
            .build_ui(|ui| {
                audio_output::draw_with_rate(
                    ui,
                    &mut reopened.settings,
                    &mut reopened.audio_output_devices,
                    Some(RunningOutput {
                        sample_rate: 96_000,
                        endpoint: None,
                    }),
                );
            });
        display.run();
        assert_eq!(
            display
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "出力機器:")
                .value()
                .as_deref(),
            Some("Fake output")
        );
        assert!(
            display
                .query_by_label("いま動いているレート: 96 kHz (mIV の起動のときに決まります)")
                .is_some()
        );
        assert!(
            display
                .query_by_label("サンプルレートは、mIV を再起動すると反映されます")
                .is_some()
        );
        assert!(
            display
                .query_by_label(if exclusive {
                    "次のレート: 44.1 kHz"
                } else {
                    "次の起動時の機器の既定 (今は 44.1 kHz)"
                })
                .is_some()
        );
        drop(display);
        app.install_preferences_settings(restored);
        let opened = open_selected_fake_for_test(app.next_audio_output_selection(), 96_000);
        let OutputState::Ready { format, .. } = opened else {
            panic!("fake open failed")
        };
        assert_eq!(format.sample_rate, 96_000);
        assert_eq!(format.endpoint_id, "fake-device");
        assert_eq!(format.label, "Fake output");
        assert_eq!(
            format.backend,
            if exclusive {
                BackendKind::WasapiExclusive
            } else {
                BackendKind::SharedCpal
            }
        );
    }

    #[test]
    fn normal_wheel_three_way_merge_is_symmetric_between_both_dialogs() {
        use crate::ring_shortcut::VideoNormalWheelActionId;

        let mut app = crate::app::setup_app_for_test();
        app.settings.ring_shortcuts.video_normal_wheel_action =
            VideoNormalWheelActionId::NavigateItems;
        app.settings.ring_shortcuts.mouse_ring_help_visible = true;

        // 操作カスタマイズを先に開き、環境設定が同じ項目を保存したあとで、別の
        // ring 項目だけを変更して OK にする。通常ホイールは新しい live 値を保つ。
        let mut operation_state = preferences_state_for_test(&app.settings);
        operation_state
            .settings
            .ring_shortcuts
            .mouse_ring_help_visible = false;
        operation_state
            .settings
            .ring_shortcuts
            .video_normal_wheel_action = VideoNormalWheelActionId::AdjustVolume;
        operation_state
            .settings
            .ring_shortcuts
            .video_normal_wheel_action = VideoNormalWheelActionId::NavigateItems;
        app.settings.ring_shortcuts.video_normal_wheel_action =
            VideoNormalWheelActionId::AdjustVolume;
        app.operation_customize_state = Some(Box::new(operation_state));
        assert!(
            app.operation_customize_dialog_has_unsaved_changes(),
            "別の ring 項目の編集は未保存のまま数える"
        );
        let operation_state = app.operation_customize_state.take().unwrap();
        app.apply_operation_customize_state(operation_state);
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            VideoNormalWheelActionId::AdjustVolume,
            "操作カスタマイズで未変更または元へ戻した通常ホイールは live 値を保つ"
        );
        assert!(
            !app.settings.ring_shortcuts.mouse_ring_help_visible,
            "操作カスタマイズで実際に変えた別の ring 項目は保存する"
        );

        // 逆向きも同じ。環境設定を開いたあとで操作カスタマイズが ring の別項目を
        // 保存しても、Video ページで明示変更した通常ホイールだけが勝つ。
        let mut preferences_state = preferences_state_for_test(&app.settings);
        preferences_state
            .settings
            .ring_shortcuts
            .video_normal_wheel_action = VideoNormalWheelActionId::NavigateItems;
        app.settings.ring_shortcuts.mouse_ring_help_visible = true;
        prepare_preferences_state_settings_for_commit(&mut preferences_state, &mut app.settings);
        *app.settings = preferences_state.settings;
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            VideoNormalWheelActionId::NavigateItems,
            "環境設定で明示変更した通常ホイールは OK 時に勝つ"
        );
        assert!(
            app.settings.ring_shortcuts.mouse_ring_help_visible,
            "環境設定が所有しない別の ring 項目は live 値を保つ"
        );
    }

    #[test]
    fn normal_wheel_unchanged_cancel_and_reopen_use_each_dialog_session_base() {
        use crate::ring_shortcut::VideoNormalWheelActionId;

        let mut app = crate::app::setup_app_for_test();
        app.settings.ring_shortcuts.video_normal_wheel_action =
            VideoNormalWheelActionId::NavigateItems;

        let untouched_operation = preferences_state_for_test(&app.settings);
        app.settings.ring_shortcuts.video_normal_wheel_action =
            VideoNormalWheelActionId::AdjustVolume;
        app.operation_customize_state = Some(Box::new(untouched_operation));
        assert!(
            !app.operation_customize_dialog_has_unsaved_changes(),
            "他方のダイアログだけが変更した値を、操作カスタマイズの未保存変更にしない"
        );
        let untouched_operation = app.operation_customize_state.take().unwrap();
        app.apply_operation_customize_state(untouched_operation);
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            VideoNormalWheelActionId::AdjustVolume
        );

        let mut cancelled_preferences = preferences_state_for_test(&app.settings);
        cancelled_preferences
            .settings
            .ring_shortcuts
            .video_normal_wheel_action = VideoNormalWheelActionId::NavigateItems;
        drop(cancelled_preferences);
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            VideoNormalWheelActionId::AdjustVolume,
            "キャンセルは live 設定を変えない"
        );

        let reopened_preferences = preferences_state_for_test(&app.settings);
        assert_eq!(
            reopened_preferences
                .initial_video_normal_wheel_settings
                .action,
            VideoNormalWheelActionId::AdjustVolume,
            "開き直した編集 session は現在の live 値を基準にする"
        );
        app.settings.ring_shortcuts.video_normal_wheel_action =
            VideoNormalWheelActionId::NavigateItems;
        app.pref_state = Some(Box::new(reopened_preferences));
        assert!(
            !app.preferences_dialog_has_unsaved_changes(),
            "他方のダイアログだけが変更した値を、環境設定の未保存変更にしない"
        );
        let mut reopened_preferences = app.pref_state.take().unwrap();
        prepare_preferences_state_settings_for_commit(&mut reopened_preferences, &mut app.settings);
        assert_eq!(
            reopened_preferences
                .settings
                .ring_shortcuts
                .video_normal_wheel_action,
            VideoNormalWheelActionId::NavigateItems,
            "開き直し後も、その session で未変更なら新しい live 値を保つ"
        );

        let mut cancelled_operation = preferences_state_for_test(&app.settings);
        cancelled_operation
            .settings
            .ring_shortcuts
            .video_normal_wheel_action = VideoNormalWheelActionId::AdjustVolume;
        drop(cancelled_operation);
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            VideoNormalWheelActionId::NavigateItems,
            "操作カスタマイズのキャンセルも live 設定を変えない"
        );

        app.settings.ring_shortcuts.video_normal_wheel_action =
            VideoNormalWheelActionId::AdjustVolume;
        let reopened_operation = preferences_state_for_test(&app.settings);
        app.settings.ring_shortcuts.video_normal_wheel_action =
            VideoNormalWheelActionId::NavigateItems;
        app.operation_customize_state = Some(Box::new(reopened_operation));
        assert!(
            !app.operation_customize_dialog_has_unsaved_changes(),
            "操作カスタマイズの再表示も、その session の基準値で外部変更を判定する"
        );
        let reopened_operation = app.operation_customize_state.take().unwrap();
        app.apply_operation_customize_state(reopened_operation);
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            VideoNormalWheelActionId::NavigateItems
        );

        let mut imported =
            crate::operation_customize_share::OperationCustomizeBundle::from_settings(
                &app.settings,
            );
        imported.ring_shortcuts.video_normal_wheel_action = VideoNormalWheelActionId::AdjustVolume;
        app.apply_operation_customize_bundle(imported);
        assert_eq!(
            app.settings.ring_shortcuts.video_normal_wheel_action,
            VideoNormalWheelActionId::AdjustVolume,
            "編集 session の基準値を持たない明示bundle適用には3-way解決を適用しない"
        );
    }

    #[test]
    fn video_mouse_seek_survives_open_cancel_and_unrelated_commit() {
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId, RingShortcutContext};

        let context = RingShortcutContext::VideoFullscreen;
        let mut app = crate::app::setup_app_for_test();
        app.settings
            .ring_shortcuts
            .mouse_button_profile_mut(context)
            .back = RingActionId::VideoSeekBackLarge;

        let mut cancelled = preferences_state_for_test(&app.settings);
        cancelled
            .settings
            .ring_shortcuts
            .mouse_button_profile_mut(context)
            .sanitize(context);
        cancelled
            .settings
            .ring_shortcuts
            .mouse_button_profile_mut(context)
            .back = RingActionId::VideoMute;
        drop(cancelled);
        assert_eq!(
            app.settings
                .ring_shortcuts
                .mouse_button_profile(context)
                .action(MouseButtonSlot::Back),
            RingActionId::VideoSeekBackLarge,
            "Cancel must leave the saved value untouched"
        );

        let reopened = preferences_state_for_test(&app.settings);
        assert_eq!(
            reopened
                .settings
                .ring_shortcuts
                .mouse_button_profile(context)
                .action(MouseButtonSlot::Back),
            RingActionId::VideoSeekBackLarge,
            "reopening must show the saved value"
        );

        let mut unrelated_commit = preferences_state_for_test(&app.settings);
        unrelated_commit
            .settings
            .ring_shortcuts
            .mouse_ring_help_visible = !app.settings.ring_shortcuts.mouse_ring_help_visible;
        app.apply_operation_customize_state(Box::new(unrelated_commit));
        assert_eq!(
            app.settings
                .ring_shortcuts
                .mouse_button_profile(context)
                .action(MouseButtonSlot::Back),
            RingActionId::VideoSeekBackLarge,
            "an unrelated OK must not sanitize the saved value to None"
        );

        let mut replacement = preferences_state_for_test(&app.settings);
        replacement
            .settings
            .ring_shortcuts
            .mouse_button_profile_mut(context)
            .back = RingActionId::VideoMute;
        app.apply_operation_customize_state(Box::new(replacement));
        assert_eq!(
            app.settings
                .ring_shortcuts
                .mouse_button_profile(context)
                .action(MouseButtonSlot::Back),
            RingActionId::VideoMute,
            "the user can replace the saved value with another available action"
        );
    }

    #[test]
    fn normal_wheel_merge_preserves_existing_preferences_commit_routing() {
        use crate::ring_shortcut::VideoNormalWheelActionId;

        let mut live = crate::settings::Settings::default();
        let standard = preference_view_state_variant(0);
        let active = preference_view_state_variant(1);
        standard.apply_to_settings(&mut live);
        live.apply_favorite_view_overlay(uuid::Uuid::from_u128(42), &active);

        let mut state = preferences_state_for_test(&live);
        state.settings.ring_shortcuts.video_normal_wheel_action =
            VideoNormalWheelActionId::AdjustVolume;

        let mut expected = state.settings.clone();
        let mut expected_live = live.clone();
        prepare_preferences_settings_for_commit(&mut expected, &mut expected_live);
        expected.ring_shortcuts.video_normal_wheel_action = VideoNormalWheelActionId::AdjustVolume;

        let mut actual_live = live;
        prepare_preferences_state_settings_for_commit(&mut state, &mut actual_live);
        assert_eq!(
            serde_json::to_value(&state.settings).unwrap(),
            serde_json::to_value(&expected).unwrap(),
            "通常ホイールの3-way解決以外は既存の環境設定commit routingと同一"
        );
    }

    #[test]
    fn associated_app_candidates_come_only_from_current_handlers() {
        let handlers = vec![
            crate::open_with::AppHandler {
                display_name: "Photos".to_string(),
                handler_id: "photos.app".to_string(),
                is_recommended: false,
            },
            crate::open_with::AppHandler {
                display_name: "Same legacy target".to_string(),
                handler_id: r"c:\tools\VIEWER.exe".to_string(),
                is_recommended: false,
            },
            crate::open_with::AppHandler {
                display_name: "Paint".to_string(),
                handler_id: "Paint.App".to_string(),
                is_recommended: false,
            },
        ];

        let candidates = external_tool_launch_candidates(&handlers);

        assert_eq!(candidates.len(), 3);
        assert_eq!(candidates[0].display_name, "Photos");
        assert_eq!(candidates[1].display_name, "Same legacy target");
        assert_eq!(
            candidates[2],
            ExternalToolLaunchCandidate {
                display_name: "Paint".to_string(),
                launch: crate::external_tool::ExternalToolLaunch::Association {
                    handler_id: "Paint.App".to_string(),
                },
                is_recommended: false,
            }
        );
        assert!(external_tool_launch_candidates(&[]).is_empty());
    }

    #[test]
    fn settings_page_add_keeps_tools_beyond_the_ten_key_slots() {
        let mut settings = crate::settings::Settings::default();
        settings.external_tools = (1..=10)
            .map(|id| {
                let mut tool = crate::external_tool::ExternalTool::defaults_for_viewing();
                tool.id = crate::external_tool::ExternalToolId(id);
                tool
            })
            .collect();
        let mut state = PreferencesState::from_settings(
            &settings,
            crate::external_tool::LaunchTarget::None,
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        );
        let duplicate = crate::external_tool::ExternalTool::defaults_for_viewing();

        state.add_external_tool(duplicate.clone());
        state.add_external_tool(duplicate);

        assert_eq!(state.settings.external_tools.len(), 12);
        assert_eq!(
            state.settings.external_tools[10].id,
            crate::external_tool::ExternalToolId(11)
        );
        assert_eq!(
            state.settings.external_tools[11].id,
            crate::external_tool::ExternalToolId(12)
        );
    }

    #[test]
    fn preferences_search_results_snapshot() {
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(560.0, 320.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_width(ui.available_width());
                        let _ = draw_preference_search_results(ui, "GPU");
                    });
                });
            });
        harness.run();
        harness.snapshot("preferences_search_results");
    }

    #[test]
    fn preferences_search_window_hints_snapshot() {
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(620.0, 320.0))
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
            })
            .build_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let _ = draw_preference_search_results(ui, "PIN");
                    ui.separator();
                    let _ = draw_preference_search_results(ui, "AI 連携");
                });
            });
        harness.run();
        harness.snapshot("preferences_search_window_hints");
    }

    #[test]
    fn preferences_search_hint_buttons_open_the_destination_without_applying_the_draft() {
        use egui_kittest::kittest::Queryable;
        for (query, window, keyboard) in [
            (
                "AI 連携",
                search_index::SettingsWindow::AgentIntegration,
                false,
            ),
            ("PIN", search_index::SettingsWindow::RemoteConnection, false),
            ("登録", search_index::SettingsWindow::AgentIntegration, true),
        ] {
            let mut app = crate::app::setup_app_for_test();
            // Like other direct links in Preferences, search destinations do not
            // depend on the user's choice to hide their Settings-menu entries.
            app.settings.menu_layout.hidden_commands.extend([
                "SettingsAgentIntegration".into(),
                "SettingsRemoteConnection".into(),
            ]);
            let applied = app.settings.notification_duration;
            app.open_preferences_page(PreferencesPage::General);
            app.ensure_preferences_state();
            let draft = app.pref_state.as_mut().unwrap();
            draft.settings.notification_duration =
                if applied == crate::settings::NotificationDuration::Short {
                    crate::settings::NotificationDuration::Long
                } else {
                    crate::settings::NotificationDuration::Short
                };
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(1093.0, 614.0))
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui_state(
                    |ui, app| app.show_preferences_dialog(&ui.ctx().clone()),
                    app,
                );
            harness.run_steps(3);
            // Opening a requested page first consumes its initial navigation.
            let draft = harness.state_mut().pref_state.as_mut().unwrap();
            draft.search_query = query.into();
            draft.showing_results = true;
            harness.run_steps(3);
            assert!(harness.query_by_label(window.hint()).is_some(), "{query}");
            assert!(harness.query_by_label("一致する設定がありません").is_none());
            if keyboard {
                harness.get_by_label(window.button_label()).focus();
                harness.run_steps(1);
                harness.key_press(egui::Key::Enter);
            } else {
                harness.get_by_label(window.button_label()).click();
            }
            harness.run_steps(2);
            let app = harness.state();
            assert_eq!(
                app.agent_integration_dialog.is_some(),
                window == search_index::SettingsWindow::AgentIntegration
            );
            assert_eq!(
                app.remote_connection_dialog_open(),
                window == search_index::SettingsWindow::RemoteConnection
            );
            assert!(app.show_preferences);
            assert_eq!(app.settings.notification_duration, applied);
            assert_ne!(
                app.pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .notification_duration,
                applied
            );
        }
    }

    #[test]
    fn preferences_context_menu_layout_snapshot() {
        use egui_kittest::kittest::Queryable;

        let mut layout = crate::context_menu_model::ContextMenuLayoutSettings::default();
        layout.set_separator_before(
            crate::context_menu_model::ContextMenuItemId::CopyFiles,
            crate::context_menu_model::ContextMenuSeparatorBefore::Present,
        );
        let mut scenario =
            crate::context_menu_model::ContextMenuPreviewScenario::GridImageWithDynamicApps;
        let mut fonts_ready = false;
        let mut expanded = HashMap::new();
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(620.0, 700.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                draw_context_menu_layout_settings(
                                    ui,
                                    &mut layout,
                                    &mut scenario,
                                    &mut expanded,
                                    0,
                                );
                            });
                    });
                });
            });
        harness.run();
        harness.snapshot("preferences_context_menu_layout");
        harness
            .get_by_label("「アプリケーションで開く…」内の項目")
            .scroll_to_me();
        harness.run();
        harness
            .get_by_label("「アプリケーションで開く…」内の項目")
            .click();
        harness.run();
        harness.get_by_label("外部ツールの設定…").scroll_to_me();
        harness.run();
        harness.snapshot("preferences_context_menu_layout_open_with");
    }

    #[test]
    fn preferences_context_menu_layout_narrow_pdf_page_snapshot() {
        let mut layout = crate::context_menu_model::ContextMenuLayoutSettings::default();
        let mut scenario = crate::context_menu_model::ContextMenuPreviewScenario::GridPdfPage;
        let mut expanded = HashMap::new();
        // Mirror the minimum Window's right pane: 180pt navigation, 8pt gap,
        // Window margins and the production pane's solid, always-visible scrollbar.
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(PREFERENCES_MIN_WIDTH - 180.0 - 8.0, 700.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    crate::os_theme::apply_resolved(
                        root_ui.ctx(),
                        crate::os_theme::ResolvedTheme::Dark,
                    );
                    egui::CentralPanel::default()
                        .frame(egui::Frame::window(root_ui.style()))
                        .show(root_ui, |ui| {
                            ui.spacing_mut().scroll = pref_panel_scroll_style();
                            egui::ScrollArea::vertical()
                                .scroll_bar_visibility(
                                    egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                                )
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    draw_context_menu_layout_settings(
                                        ui,
                                        &mut layout,
                                        &mut scenario,
                                        &mut expanded,
                                        0,
                                    );
                                });
                        });
                });
            });
        harness.run();
        harness.snapshot("preferences_context_menu_layout_narrow_pdf_page");
    }

    #[test]
    fn opening_context_menu_page_and_switching_preview_scene_do_not_edit_settings() {
        use egui_kittest::kittest::Queryable;

        let mut state = preferences_state_for_test(&crate::settings::Settings::default());
        state.selected = PreferencesPage::ContextMenuLayout;
        let expected = serde_json::to_value(&state.settings).unwrap();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 520.0))
            .build_ui_state(
                |root_ui, state| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                page_context_menu_layout(ui, state);
                            });
                    });
                },
                state,
            );

        harness.run();
        assert_eq!(
            serde_json::to_value(&harness.state().settings).unwrap(),
            expected
        );
        assert!(
            harness
                .query_by_label("新しいフォルダ…はこの場面で対象外")
                .is_some(),
            "file preview must explain why folder-background commands do not appear"
        );
        harness.get_by_label("確認する表示場面").click();
        harness.run();
        harness.get_by_label("一覧：通常フォルダの余白").click();
        harness.run();
        assert_eq!(
            harness.state().context_menu_preview_scenario,
            crate::context_menu_model::ContextMenuPreviewScenario::GridFolderBackground
        );
        assert!(
            harness
                .query_by_label("AI 説明文を作るはこの場面で先頭")
                .is_some()
        );
        assert!(
            harness
                .query_by_label("AI 説明文を作るの前の区切り線（先頭のため非表示）")
                .is_some()
        );
        assert!(
            harness
                .query_by_label("新しいフォルダ…の前の区切り線")
                .is_some()
        );
        assert_eq!(
            serde_json::to_value(&harness.state().settings).unwrap(),
            expected,
            "preview browsing must not make the preferences session dirty"
        );
    }

    #[test]
    fn preferences_parallelism_pdf_count_snapshot() {
        music_bass_threads_1162_snapshot(
            crate::settings::MusicBassAnalysis::Light,
            "preferences_parallelism_pdf_count",
        );
    }

    fn music_bass_threads_1162_snapshot(mode: crate::settings::MusicBassAnalysis, name: &str) {
        let mut state = PreferencesState::from_settings(
            &crate::settings::Settings::default(),
            crate::external_tool::LaunchTarget::None,
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        );
        // from_settings reads the machine's core count for the "auto" label and the
        // disabled manual field (half of available_parallelism). Pin both to the value the
        // committed snapshot was taken with (24-thread machine) so the image does not
        // depend on the PC that runs the test (section 1.973).
        state.auto_thread_count = 12;
        state.manual_threads = 12;
        state.settings.music_bass_analysis = mode;
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(560.0, 580.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_width(ui.available_width());
                        page_parallelism(ui, &mut state);
                    });
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn preferences_selects_epub_association_from_selected_book() {
        let state = PreferencesState::from_settings(
            &crate::settings::Settings::default(),
            crate::external_tool::LaunchTarget::RealFile(PathBuf::from(r"E:\books\book.EPUB")),
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        );
        assert_eq!(state.external_tool_association_ext, "epub");
        assert!(
            pages::association_extension_groups()
                .iter()
                .any(|(_, extensions)| extensions.contains(&"epub"))
        );
    }

    #[test]
    fn preferences_duplicate_files_epub_option_snapshot() {
        let mut state = PreferencesState::from_settings(
            &crate::settings::Settings::default(),
            crate::external_tool::LaunchTarget::None,
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        );
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(780.0, 300.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_width(ui.available_width());
                        page_duplicate_files(ui, &mut state);
                    });
                });
            });
        harness.run();
        harness.snapshot("preferences_duplicate_files_epub_option");
    }

    fn preferences_mouse_buttons_snapshot(
        mode: crate::settings::FullscreenPrimaryClickMode,
        name: &str,
    ) {
        let settings = crate::settings::Settings {
            fullscreen_primary_click: mode,
            ..crate::settings::Settings::default()
        };
        let mut state = PreferencesState::from_settings(
            &settings,
            crate::external_tool::LaunchTarget::None,
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        );
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(620.0, 740.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_width(ui.available_width());
                        page_mouse_buttons(ui, &mut state);
                    });
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn preferences_mouse_buttons_snapshot_page_turn() {
        preferences_mouse_buttons_snapshot(
            crate::settings::FullscreenPrimaryClickMode::PageTurn,
            "preferences_mouse_buttons_page_turn",
        );
    }

    #[test]
    fn preferences_mouse_buttons_snapshot_double_click_close() {
        preferences_mouse_buttons_snapshot(
            crate::settings::FullscreenPrimaryClickMode::DoubleClickClose,
            "preferences_mouse_buttons_double_click_close",
        );
    }

    #[test]
    fn preferences_recycle_bin_delete_confirmation_snapshot() {
        let mut settings = crate::settings::Settings::default();
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(560.0, 230.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_width(ui.available_width());
                        draw_recycle_bin_delete_confirmation_setting(ui, &mut settings);
                    });
                });
            });
        harness.run();
        harness.snapshot("preferences_recycle_bin_delete_confirmation");
    }

    #[test]
    fn preferences_folder_edit_restore_snapshot() {
        let mut state = PreferencesState::from_settings(
            &crate::settings::Settings::default(),
            crate::external_tool::LaunchTarget::None,
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        );
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(620.0, 680.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                page_folder(ui, &mut state);
                            });
                    });
                });
            });
        harness.run();
        harness.snapshot("preferences_folder_edit_restore");
    }

    #[test]
    fn preferences_viewer_notice_visibility_snapshot() {
        let mut state = PreferencesState::from_settings(
            &crate::settings::Settings::default(),
            crate::external_tool::LaunchTarget::None,
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        );
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(560.0, 360.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                page_spread_mode(ui, &mut state);
                            });
                    });
                });
            });
        harness.run();
        harness.snapshot("preferences_viewer_notice_visibility");
    }

    #[test]
    fn auto_view_trim_default_setting_snapshot_light_off() {
        auto_view_trim_default_setting_snapshot(
            "preferences_auto_view_trim_default_light_off",
            crate::os_theme::ResolvedTheme::Light,
            false,
        );
    }

    #[test]
    fn auto_view_trim_default_setting_snapshot_dark_on() {
        auto_view_trim_default_setting_snapshot(
            "preferences_auto_view_trim_default_dark_on",
            crate::os_theme::ResolvedTheme::Dark,
            true,
        );
    }

    fn auto_view_trim_default_setting_snapshot(
        name: &str,
        theme: crate::os_theme::ResolvedTheme,
        mut enabled: bool,
    ) {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(400.0, 100.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    crate::os_theme::apply_resolved(root_ui.ctx(), theme);
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        draw_auto_view_trim_default_setting(ui, &mut enabled);
                    });
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn spread_page_supplement_setting_snapshot() {
        let mut enabled = true;
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(540.0, 100.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_width(ui.available_width());
                        draw_final_cover_spread_setting(ui, &mut enabled);
                    });
                });
            });
        harness.run();
        harness.snapshot("preferences_final_cover_spread_setting");
    }

    fn singleton_spread_placement_setting_snapshot_with_theme(
        name: &str,
        theme: crate::os_theme::ResolvedTheme,
        animation_enabled: bool,
    ) {
        let mut first_enabled = false;
        let mut last_enabled = true;
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(540.0, 180.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, theme);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.set_width(ui.available_width());
                        draw_singleton_spread_placement_setting(
                            ui,
                            &mut first_enabled,
                            &mut last_enabled,
                            animation_enabled,
                        );
                    });
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn singleton_spread_placement_setting_snapshot() {
        singleton_spread_placement_setting_snapshot_with_theme(
            "preferences_singleton_spread_placement_setting",
            crate::os_theme::ResolvedTheme::Dark,
            false,
        );
    }

    #[test]
    fn singleton_spread_placement_setting_snapshot_light_off() {
        singleton_spread_placement_setting_snapshot_with_theme(
            "preferences_singleton_spread_placement_setting_light_off",
            crate::os_theme::ResolvedTheme::Light,
            false,
        );
    }

    #[test]
    fn singleton_spread_placement_setting_snapshot_light_on() {
        singleton_spread_placement_setting_snapshot_with_theme(
            "preferences_singleton_spread_placement_setting_light_on",
            crate::os_theme::ResolvedTheme::Light,
            true,
        );
    }

    #[test]
    fn singleton_spread_placement_setting_snapshot_dark_on() {
        singleton_spread_placement_setting_snapshot_with_theme(
            "preferences_singleton_spread_placement_setting_dark_on",
            crate::os_theme::ResolvedTheme::Dark,
            true,
        );
    }

    fn still_seek_strip_height_settings_snapshot(size: egui::Vec2, name: &str) {
        let mut settings = crate::settings::Settings {
            still_seek_strip_visible: true,
            ..crate::settings::Settings::default()
        };
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(size)
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                draw_still_seek_strip_settings(ui, &mut settings);
                                draw_still_seek_preview_size_settings(ui, &mut settings);
                            });
                    });
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn preferences_still_seek_strip_height_settings_snapshot_regular_width() {
        still_seek_strip_height_settings_snapshot(
            egui::vec2(520.0, 660.0),
            "preferences_still_seek_strip_height_regular",
        );
    }

    #[test]
    fn preferences_still_seek_strip_height_settings_snapshot_narrow_width() {
        still_seek_strip_height_settings_snapshot(
            egui::vec2(280.0, 720.0),
            "preferences_still_seek_strip_height_narrow",
        );
    }

    fn video_seek_strip_height_settings_snapshot(size: egui::Vec2, name: &str) {
        let mut settings = crate::settings::Settings::default();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
            })
            .with_size(size)
            .build_ui(|root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                draw_video_seek_strip_height_settings(ui, &mut settings);
                                draw_video_seek_preview_size_settings(ui, &mut settings);
                            });
                    });
                });
            });
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn time_millis_1354_preferences_checkbox() {
        use egui_kittest::kittest::Queryable;
        let mut state = preferences_state_for_test(&Settings::default());
        state.selected = PreferencesPage::Video;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 4000.0))
            .build_ui_state(
                |root_ui, state| {
                    egui::CentralPanel::default().show(root_ui, |ui| draw_page(ui, state, false));
                },
                state,
            );
        harness.run();
        assert!(!harness.state().settings.video_time_show_millis);
        harness
            .get_by_label("再生時間を小数点以下 3 桁まで表示する")
            .click();
        harness.run();
        assert!(harness.state().settings.video_time_show_millis);
    }

    #[test]
    fn preferences_video_seek_strip_height_settings_snapshot_regular_width() {
        video_seek_strip_height_settings_snapshot(
            egui::vec2(520.0, 620.0),
            "preferences_video_seek_strip_height_regular",
        );
    }

    #[test]
    fn preferences_video_seek_strip_height_settings_snapshot_narrow_width() {
        video_seek_strip_height_settings_snapshot(
            egui::vec2(280.0, 680.0),
            "preferences_video_seek_strip_height_narrow",
        );
    }

    fn assert_selection_bar_matches_details(settings: &crate::settings::Settings) {
        assert_eq!(
            settings.details_selection_bar_column_order,
            settings.details_column_order
        );
        assert_eq!(
            settings.details_selection_bar_column_widths,
            settings.details_column_widths
        );
        assert_eq!(
            settings.details_selection_bar_show_size,
            settings.details_show_size
        );
        assert_eq!(
            settings.details_selection_bar_show_created,
            settings.details_show_created
        );
        assert_eq!(
            settings.details_selection_bar_name_width_auto,
            settings.details_name_width_auto
        );
        assert_eq!(
            settings.details_selection_bar_name_width,
            settings.details_name_width
        );
    }

    #[test]
    fn preferences_scroll_generation_changes_only_on_page_switch() {
        let mut generation = 7;
        advance_preferences_scroll_generation(
            PreferencesPage::General,
            PreferencesPage::General,
            &mut generation,
        );
        assert_eq!(generation, 7);

        advance_preferences_scroll_generation(
            PreferencesPage::General,
            PreferencesPage::SpreadMode,
            &mut generation,
        );
        assert_eq!(generation, 8);
    }

    fn preferences_position_harness()
    -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        app.open_preferences_page(PreferencesPage::Cache);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        harness.run();
        harness.get_by_label("確認せず変換する").scroll_to_me();
        harness.run();
        assert!(harness.state().preferences_view_position.scroll_y > 100.0);
        harness
    }

    fn preferences_window_id_for_test() -> egui::Id {
        // Window::new hashes Atoms::text() (Option<Cow<str>>), not the bare title.
        // Derive that same ID without changing the product's persisted window state.
        let title = egui::Atoms::new("環境設定");
        egui::Id::unique(title.text())
    }

    pub(super) fn preferences_view_harness(
        page: PreferencesPage,
    ) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
        preferences_view_harness_with_combo_reference(page, false)
    }

    fn preferences_view_harness_with_combo_reference(
        page: PreferencesPage,
        measure_combo: bool,
    ) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
        let mut app = crate::app::setup_app_for_test();
        app.settings.external_tools = (1..=2)
            .map(|id| crate::external_tool::ExternalTool {
                id: crate::external_tool::ExternalToolId(id),
                name: format!("Tool {id}"),
                ..crate::external_tool::ExternalTool::defaults_for_viewing()
            })
            .collect();
        preferences_view_harness_from_app(page, measure_combo, app)
    }

    fn preferences_view_harness_from_app(
        page: PreferencesPage,
        measure_combo: bool,
        mut app: crate::app::AppTestEnvForTest,
    ) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
        app.open_preferences_page(page);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
            })
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                move |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx);
                    if measure_combo {
                        // Same Context, fonts and style as the preferences page,
                        // outside the right pane and unable to intercept input.
                        let reference =
                            egui::Area::new(egui::Id::unique("preferences_reference_combo"))
                                .order(egui::Order::Background)
                                .fixed_pos(egui::Pos2::ZERO)
                                .interactable(false)
                                .show(ctx, |ui| {
                                    ui.set_width(256.0);
                                    let combo = egui::ComboBox::from_id_salt("single_line")
                                        .selected_text("標準")
                                        .show_ui(ui, |_| {});
                                    crate::ui_helpers::set_accessibility_label(
                                        &combo.response,
                                        "1 行のコンボの高さの基準",
                                    );
                                    let status = ui.add(
                                        egui::Label::new(egui::RichText::new("対象外").small())
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                    (
                                        combo.response.rect.height(),
                                        (status.rect.height(), ui.spacing().item_spacing.y),
                                    )
                                });
                        ctx.data_mut(|data| {
                            data.insert_temp(
                                egui::Id::unique("preferences_single_line_combo_height"),
                                reference.inner.0,
                            );
                            data.insert_temp(
                                egui::Id::unique("preferences_context_menu_line_heights"),
                                reference.inner.1,
                            );
                        });
                    }
                },
                app,
            );
        // External-tool path checks repaint while their worker is pending.
        // These navigation tests need rendered transitions, not worker quiescence.
        harness.run_steps(3);
        harness
    }

    #[test]
    fn preferences_view_external_tool_selection_remembers_all_close_paths_and_falls_back() {
        use crate::external_tool::ExternalToolId;
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::ExternalTools);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .external_tool_selected,
            Some(ExternalToolId(1))
        );
        for close in ["ok", "cancel", "window", "escape"] {
            harness.get_by_label("Tool 2").click();
            harness.run_steps(3);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .external_tool_selected,
                Some(ExternalToolId(2))
            );
            match close {
                "ok" => harness.get_by_label("  OK  ").click(),
                "cancel" => harness.get_by_label("キャンセル").click(),
                "window" => harness.get_by_label("Close window").click(),
                "escape" => harness.event(egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }),
                _ => unreachable!(),
            }
            harness.run_steps(3);
            assert!(harness.state().pref_state.is_none());
            harness.state_mut().show_preferences = true;
            harness.run_steps(3);
            let state = harness.state().pref_state.as_ref().unwrap();
            assert_eq!(
                state.external_tool_selected,
                Some(ExternalToolId(2)),
                "{close}"
            );
            assert_eq!(
                state.external_tool_editor_loaded_for,
                Some(ExternalToolId(2))
            );
        }
        // Selection survives discarded edits; editor values are loaded from live settings.
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .external_tools[1]
            .name = "Unsaved tool".into();
        harness.run_steps(3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.get_by_label("破棄して閉じる").click();
        harness.run_steps(3);
        harness.state_mut().show_preferences = true;
        harness.run_steps(3);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .external_tools[1]
                .name,
            "Tool 2"
        );
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.state_mut().settings.external_tools.pop();
        harness.state_mut().show_preferences = true;
        harness.run_steps(3);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .external_tool_selected,
            Some(ExternalToolId(1))
        );
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.state_mut().settings.external_tools.clear();
        harness.state_mut().show_preferences = true;
        harness.run_steps(3);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .external_tool_selected,
            None
        );
    }

    #[test]
    fn preferences_view_choices_survive_close_and_page_changes_without_preserving_drafts() {
        use crate::{
            context_menu_model::{ContextMenuParentId, ContextMenuPreviewScenario},
            exif_reader::TagGroup,
            keymap::TopMenuId,
        };
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::ExternalTools);
        {
            let state = harness.state_mut().pref_state.as_mut().unwrap();
            state.expanded.insert("表示");
            state.external_tool_association_ext = "png".into();
            state.ui_font_filter = "Meiryo".into();
            state.context_menu_preview_scenario = ContextMenuPreviewScenario::FullscreenVideo;
            state.menu_expanded.insert(TopMenuId::File, false);
            state
                .context_menu_expanded
                .insert(ContextMenuParentId::OpenWith, true);
            state.exif_collapsed_groups.insert(TagGroup::Camera);
            state.vst3_filter = "EQ".into();
            #[cfg(windows)]
            {
                state.vst3_show_unusable = true;
            }
            state.file_type_extension_input = "unfinished".into();
            state.exif_add_tag_input = "unfinished".into();
            state.external_tool_message = Some("old result".into());
        }
        harness.run_steps(3);
        // Viewing another page starts at its top, but keeps other page choices.
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Startup);
        harness.run_steps(3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.state_mut().show_preferences = true;
        harness.run_steps(3);
        let state = harness.state().pref_state.as_ref().unwrap();
        assert_eq!(state.selected, PreferencesPage::Startup);
        assert!(state.expanded.contains("表示"));
        assert_eq!(state.external_tool_association_ext, "png");
        assert_eq!(state.ui_font_filter, "Meiryo");
        assert_eq!(
            state.context_menu_preview_scenario,
            ContextMenuPreviewScenario::FullscreenVideo
        );
        assert_eq!(state.menu_expanded.get(&TopMenuId::File), Some(&false));
        assert_eq!(
            state
                .context_menu_expanded
                .get(&ContextMenuParentId::OpenWith),
            Some(&true)
        );
        assert!(state.exif_collapsed_groups.contains(&TagGroup::Camera));
        assert_eq!(state.vst3_filter, "EQ");
        #[cfg(windows)]
        assert!(state.vst3_show_unusable);
        assert!(state.file_type_extension_input.is_empty());
        assert!(state.exif_add_tag_input.is_empty());
        assert!(state.external_tool_message.is_none());
    }

    #[test]
    fn preferences_view_unvisited_external_page_uses_current_context_defaults() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::General);
        assert!(
            harness
                .state()
                .preferences_view_position
                .in_page
                .as_ref()
                .unwrap()
                .external_tools
                .is_none()
        );
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        {
            let app = harness.state_mut();
            app.settings.external_tools.swap(0, 1);
            app.items = vec![crate::grid_item::GridItem::Image(PathBuf::from(
                r"C:\fake\image.png",
            ))];
            app.selected = Some(0);
            app.open_preferences_page(PreferencesPage::ExternalTools);
        }
        harness.run_steps(3);
        let state = harness.state().pref_state.as_ref().unwrap();
        assert_eq!(
            state.external_tool_selected,
            Some(crate::external_tool::ExternalToolId(2))
        );
        assert_eq!(state.external_tool_association_ext, "png");
        assert!(
            harness
                .state()
                .preferences_view_position
                .in_page
                .as_ref()
                .unwrap()
                .external_tools
                .is_some()
        );
    }

    #[test]
    fn preferences_view_off_and_reenabled_on_clear_all_choices() {
        use crate::{
            context_menu_model::{ContextMenuParentId, ContextMenuPreviewScenario},
            exif_reader::TagGroup,
            keymap::TopMenuId,
        };
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::ExternalTools);
        harness.get_by_label("Tool 2").click();
        harness.run_steps(3);
        {
            let state = harness.state_mut().pref_state.as_mut().unwrap();
            state.ui_font_filter = "Meiryo".into();
            state.vst3_filter = "EQ".into();
            state.duplicate_priority_scroll_y = 123.0;
            state.vst3_picker_scroll_y = 456.0;
            state.external_tool_association_ext = "png".into();
            state.context_menu_preview_scenario = ContextMenuPreviewScenario::FullscreenVideo;
            state.menu_expanded.insert(TopMenuId::File, false);
            state
                .context_menu_expanded
                .insert(ContextMenuParentId::OpenWith, true);
            state.exif_collapsed_groups.insert(TagGroup::Camera);
            state.expanded.insert("表示");
            #[cfg(windows)]
            {
                state.vst3_show_unusable = true;
            }
            state.settings.preferences_restore_position = false;
        }
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(harness.state().preferences_view_position.in_page.is_none());
        for enable in [false, true] {
            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::ExternalTools);
            harness.run_steps(3);
            let state = harness.state().pref_state.as_ref().unwrap();
            assert_eq!(
                state.external_tool_selected,
                Some(crate::external_tool::ExternalToolId(1))
            );
            assert!(state.ui_font_filter.is_empty());
            assert!(state.vst3_filter.is_empty());
            assert_eq!(state.duplicate_priority_scroll_y, 0.0);
            assert_eq!(state.vst3_picker_scroll_y, 0.0);
            assert_eq!(state.external_tool_association_ext, "jpg");
            assert_eq!(
                state.context_menu_preview_scenario,
                ContextMenuPreviewScenario::default()
            );
            assert!(!state.expanded.contains("表示"));
            assert!(state.menu_expanded.is_empty());
            assert!(state.context_menu_expanded.is_empty());
            assert!(state.exif_collapsed_groups.is_empty());
            #[cfg(windows)]
            assert!(!state.vst3_show_unusable);
            harness.get_by_label("Tool 2").click();
            harness.run_steps(3);
            harness
                .state_mut()
                .pref_state
                .as_mut()
                .unwrap()
                .settings
                .preferences_restore_position = enable;
            harness.get_by_label("  OK  ").click();
            harness.run_steps(3);
        }
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::ExternalTools);
        harness.run_steps(3);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .external_tool_selected,
            Some(crate::external_tool::ExternalToolId(1))
        );
        harness.get_by_label("Tool 2").click();
        harness.run_steps(3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.state_mut().show_preferences = true;
        harness.run_steps(3);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .external_tool_selected,
            Some(crate::external_tool::ExternalToolId(2))
        );
    }

    #[test]
    fn preferences_view_real_headers_off_then_on_does_not_revive_egui_state() {
        use crate::{context_menu_model::ContextMenuParentId, keymap::TopMenuId};
        use egui_kittest::kittest::Queryable;

        for (page, header, body) in [
            (
                PreferencesPage::MenuLayout,
                format!("{} の項目", TopMenuId::File.label()),
                crate::keymap::menu_command_spec(crate::keymap::MenuCommandId::FileOpenFolder)
                    .unwrap()
                    .label,
            ),
            (
                PreferencesPage::ContextMenuLayout,
                ContextMenuParentId::Root.label().to_owned(),
                crate::context_menu_model::ContextMenuItemId::CutFiles.label(),
            ),
        ] {
            let mut harness = preferences_view_harness(page);
            assert!(
                harness.query_by_label(body).is_some(),
                "{page:?}: default open"
            );
            harness.get_by_label(&header).click();
            harness.run();
            assert!(
                harness.query_by_label(body).is_none(),
                "{page:?}: ON collapse"
            );
            harness.get_by_label("キャンセル").click();
            harness.run();

            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::General);
            harness.run();
            // General settings can extend below the right pane's clip rect.
            // Scroll before sending the pointer click, including after reopening.
            harness
                .get_by_label("環境設定を開き直したときに前回の位置を復元する")
                .scroll_to_me();
            harness.run();
            harness
                .get_by_label("環境設定を開き直したときに前回の位置を復元する")
                .click();
            harness.run();
            harness.get_by_label("  OK  ").click();
            harness.run();
            assert!(!harness.state().settings.preferences_restore_position);
            assert!(harness.state().preferences_view_position.in_page.is_none());

            // Re-render the real header in the same egui Context, not just its map.
            harness.state_mut().open_preferences_page(page);
            harness.run();
            assert!(
                harness.query_by_label(body).is_some(),
                "{page:?}: OFF default"
            );
            // OFF remains interactive, but this new collapse must also be discarded.
            harness.get_by_label(&header).click();
            harness.run();
            assert!(
                harness.query_by_label(body).is_none(),
                "{page:?}: OFF collapse"
            );
            harness.get_by_label("キャンセル").click();
            harness.run();
            harness.state_mut().open_preferences_page(page);
            harness.run();
            assert!(
                harness.query_by_label(body).is_some(),
                "{page:?}: OFF reopen"
            );

            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::General);
            harness.run();
            harness
                .get_by_label("環境設定を開き直したときに前回の位置を復元する")
                .scroll_to_me();
            harness.run();
            harness
                .get_by_label("環境設定を開き直したときに前回の位置を復元する")
                .click();
            harness.run();
            harness.get_by_label("  OK  ").click();
            harness.run();
            assert!(harness.state().settings.preferences_restore_position);
            harness.state_mut().open_preferences_page(page);
            harness.run();
            assert!(
                harness.query_by_label(body).is_some(),
                "{page:?}: ON no revival"
            );
            harness.get_by_label("キャンセル").click();
            harness.run();
            harness.state_mut().show_preferences = true;
            harness.run();
            assert!(
                harness.query_by_label(body).is_some(),
                "{page:?}: fresh ON snapshot"
            );
        }
    }

    #[test]
    fn preferences_view_menu_and_exif_header_clicks_are_restored() {
        use crate::{
            context_menu_model::ContextMenuParentId, exif_reader::TagGroup, keymap::TopMenuId,
        };
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::MenuLayout);
        let label = format!("{} の項目", TopMenuId::File.label());
        harness.get_by_label(&label).click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .menu_expanded
                .get(&TopMenuId::File),
            Some(&false)
        );
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .menu_expanded
                .get(&TopMenuId::File),
            Some(&false)
        );
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::ContextMenuLayout);
        harness.run();
        harness
            .get_by_label(ContextMenuParentId::OpenWith.label())
            .scroll_to_me();
        harness.run();
        harness
            .get_by_label(ContextMenuParentId::OpenWith.label())
            .click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .context_menu_expanded
                .get(&ContextMenuParentId::OpenWith),
            Some(&true)
        );
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .context_menu_expanded
                .get(&ContextMenuParentId::OpenWith),
            Some(&true)
        );
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::ExifDisplay);
        harness.run();
        let header = harness.get_by_label_contains("▼ カメラ");
        header.click();
        harness.run();
        assert!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .exif_collapsed_groups
                .contains(&TagGroup::Camera)
        );
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().show_preferences = true;
        harness.run();
        harness.get_by_label_contains("▶ カメラ");
        assert!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .exif_collapsed_groups
                .contains(&TagGroup::Camera)
        );
    }

    #[test]
    fn preferences_view_tree_expansion_restores_and_explicit_and_search_navigation_win() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::ExternalTools);
        harness.get_by_label("Tool 2").click();
        harness.run_steps(3);
        let category = preference_category(PreferencesPage::ExternalTools).0;
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .expanded
            .remove(category);
        harness.run_steps(3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        harness.state_mut().show_preferences = true;
        harness.run_steps(3);
        assert!(
            !harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .expanded
                .contains(category)
        );
        // Explicit requests override remembered page/scroll and open the target category.
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::ExternalTools);
        harness.run_steps(3);
        assert!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .expanded
                .contains(category)
        );
        harness
            .state_mut()
            .open_preferences_request(PreferencesOpenRequest::anchored(
                PreferencesPage::Cache,
                "cache/epub-handling",
            ));
        harness.run_steps(1);
        assert_eq!(
            harness.state().pref_state.as_ref().unwrap().selected,
            PreferencesPage::Cache
        );
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .highlight
                .unwrap()
                .0,
            "cache/epub-handling"
        );
        harness.state_mut().pref_state.as_mut().unwrap().highlight = None;
        harness.run_steps(3);
        {
            let state = harness.state_mut().pref_state.as_mut().unwrap();
            state.search_query = "外部ツール".into();
            state.showing_results = true;
            state.expanded.remove(category);
        }
        harness.run_steps(3);
        let entry = search_preferences("外部ツール", preference_category)
            .into_iter()
            .next()
            .unwrap();
        harness.event(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
        let state = harness.state().pref_state.as_ref().unwrap();
        assert_eq!(state.selected, entry.page);
        assert_eq!(state.highlight.unwrap().0, entry.anchor);
        assert!(state.expanded.contains(category));
        assert_eq!(
            state.external_tool_selected,
            Some(crate::external_tool::ExternalToolId(2))
        );
    }

    #[test]
    fn preferences_view_duplicate_priority_inner_scroll_reopens_clamps_and_resets_when_off() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_view_harness(PreferencesPage::DuplicateFiles);
        let extensions: Vec<_> = (0..40).map(|i| format!("testext{i}")).collect();
        {
            let app = harness.state_mut();
            app.settings.skip_duplicate_images = true;
            app.settings.image_ext_priority = extensions.clone();
            let state = app.pref_state.as_mut().unwrap();
            state.settings.skip_duplicate_images = true;
            state.settings.image_ext_priority = extensions;
        }
        harness.run();
        harness.get_by_label("testext39").scroll_to_me();
        harness.run();
        let y = harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .duplicate_priority_scroll_y;
        assert!(y > 100.0);
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert!(
            (harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .duplicate_priority_scroll_y
                - y)
                .abs()
                < 1.0
        );
        // Smaller content clamps immediately through the same ScrollArea output.
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().settings.image_ext_priority.truncate(2);
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .duplicate_priority_scroll_y,
            0.0
        );
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().settings.preferences_restore_position = false;
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::DuplicateFiles);
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .duplicate_priority_scroll_y,
            0.0
        );
    }

    #[cfg(windows)]
    #[test]
    fn preferences_view_vst3_picker_inner_scroll_reopens_clamps_and_resets_when_off() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        app.settings.vst3_enabled = true;
        app.vst3_discovered = (0..40)
            .map(|i| crate::video::dsp::DiscoveredPlugin {
                path: PathBuf::from(format!(r"C:\fake\Effect {i}.vst3")),
                display_name: format!("Effect {i}"),
                audio_input_buses: None,
                audio_output_buses: None,
                event_input_buses: None,
                event_output_buses: None,
                audio_input_channels: None,
                audio_output_channels: None,
                usable_audio_effect: None,
                probe_error: None,
            })
            .collect();
        app.open_preferences_page(PreferencesPage::Vst3);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        harness.run();
        harness.get_by_label("Effect 39").scroll_to_me();
        harness.run();
        let y = harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .vst3_picker_scroll_y;
        assert!(y > 100.0);
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert!(
            (harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .vst3_picker_scroll_y
                - y)
                .abs()
                < 1.0
        );
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().vst3_discovered.truncate(2);
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .vst3_picker_scroll_y,
            0.0
        );
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().settings.preferences_restore_position = false;
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Vst3);
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .vst3_picker_scroll_y,
            0.0
        );
    }

    fn assert_preferences_position(
        harness: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
        page: PreferencesPage,
        scroll_y: f32,
    ) {
        assert_eq!(harness.state().pref_state.as_ref().unwrap().selected, page);
        assert_eq!(harness.state().preferences_view_position.page, page);
        assert!(
            (harness.state().preferences_view_position.scroll_y - scroll_y).abs() < 1.0,
            "expected {scroll_y}, got {:?}",
            harness.state().preferences_view_position,
        );
    }

    #[test]
    fn preferences_position_setting_off_starts_at_top_on_every_close_path() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_position_harness();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .preferences_restore_position = false;
        harness.get_by_label("  OK  ").click();
        harness.run();
        assert!(!harness.state().settings.preferences_restore_position);
        assert_eq!(
            harness.state().preferences_view_position.page,
            PreferencesPage::General
        );
        assert_eq!(harness.state().preferences_view_position.scroll_y, 0.0);
        harness.state_mut().show_preferences = true;
        harness.run();
        let top_rect = harness.get_by_label("テーマ").rect();
        for close in ["ok", "cancel", "window", "escape"] {
            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::Cache);
            harness.run();
            harness.get_by_label("確認せず変換する").scroll_to_me();
            harness.run();
            assert_eq!(
                harness.state().pref_state.as_ref().unwrap().selected,
                PreferencesPage::Cache
            );
            assert_eq!(harness.state().preferences_view_position.scroll_y, 0.0);
            match close {
                "ok" => harness.get_by_label("  OK  ").click(),
                "cancel" => harness.get_by_label("キャンセル").click(),
                "window" => harness.get_by_label("Close window").click(),
                "escape" => harness.event(egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }),
                _ => unreachable!(),
            }
            harness.run();
            assert!(!harness.state().show_preferences);
            harness.state_mut().show_preferences = true;
            harness.run();
            assert_preferences_position(&harness, PreferencesPage::General, 0.0);
            assert_eq!(harness.get_by_label("テーマ").rect(), top_rect);
        }
    }

    #[test]
    fn preferences_position_checkbox_toggle_applies_on_ok_and_cancel_keeps_setting() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_position_harness();
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::General);
        harness.run();
        let label = "環境設定を開き直したときに前回の位置を復元する";
        // Keep exercising pointer input even when preceding settings grow.
        harness.get_by_label(label).scroll_to_me();
        harness.run();
        harness.get_by_label(label).click();
        harness.run();
        assert!(
            !harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .preferences_restore_position
        );
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.get_by_label("破棄して閉じる").click();
        harness.run();
        assert!(harness.state().settings.preferences_restore_position);
        harness.state_mut().show_preferences = true;
        harness.run();
        harness.get_by_label(label).scroll_to_me();
        harness.run();
        harness.get_by_label(label).click();
        harness.run();
        harness.get_by_label("  OK  ").click();
        harness.run();
        assert!(!harness.state().settings.preferences_restore_position);
        assert_eq!(harness.state().preferences_view_position.scroll_y, 0.0);
        harness.state_mut().show_preferences = true;
        harness.run();
        harness.get_by_label(label).scroll_to_me();
        harness.run();
        harness.get_by_label(label).click();
        harness.run();
        harness.get_by_label("  OK  ").click();
        harness.run();
        assert!(harness.state().settings.preferences_restore_position);
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_preferences_position(&harness, PreferencesPage::General, 0.0);
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Cache);
        harness.run();
        harness.get_by_label("確認せず変換する").scroll_to_me();
        harness.run();
        let position = harness.state().preferences_view_position.clone();
        assert!(position.scroll_y > 100.0);
        harness.state_mut().request_close_preferences_dialog();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_preferences_position(&harness, position.page, position.scroll_y);
    }

    #[test]
    fn clipboard_bake_stage_ui_ok_save_and_reload_preserves_selected_stage() {
        use crate::bake_stage::BakeStage;
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        assert!(
            crate::settings_db::boot_settings_db(app.tmp.path())
                .db
                .is_some()
        );
        app.open_preferences_page(PreferencesPage::BakeStage);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app| app.show_preferences_dialog(&root_ui.ctx().clone()),
                app,
            );
        harness.run();
        for stage in BakeStage::ALL {
            harness
                .get_by_label(&format!("クリップボードへコピー / {}", stage.label()))
                .click();
            harness.run();
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .bake_stage_clipboard,
                stage
            );
            harness.get_by_label("  OK  ").click();
            harness.run();
            assert!(!harness.state().show_preferences);
            assert_eq!(harness.state().settings.bake_stage_clipboard, stage);
            let loaded = crate::settings_db::SettingsDb::open(harness.state().tmp.path())
                .unwrap()
                .load_into_settings()
                .unwrap();
            assert_eq!(loaded.bake_stage_clipboard, stage);
            harness.state_mut().settings.bake_stage_clipboard = loaded.bake_stage_clipboard;
            harness
                .state_mut()
                .open_preferences_page(PreferencesPage::BakeStage);
            harness.run();
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .bake_stage_clipboard,
                stage
            );
        }
    }

    #[test]
    fn clipboard_bake_stage_preferences_snapshot() {
        use egui_kittest::kittest::Queryable;

        let state = preferences_state_for_test(&crate::settings::Settings::default());
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(590.0, 365.0))
            .build_ui_state(
                |root_ui, state| {
                    crate::os_theme::apply_resolved(
                        root_ui.ctx(),
                        crate::os_theme::ResolvedTheme::Dark,
                    );
                    egui::CentralPanel::default().show(root_ui, |ui| page_bake_stage(ui, state));
                },
                state,
            );
        harness.run();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(590.0, 365.0));
        for stage in crate::bake_stage::BakeStage::ALL {
            assert!(
                bounds.contains_rect(
                    harness
                        .get_by_label(&format!("クリップボードへコピー / {}", stage.label()))
                        .rect()
                )
            );
        }
        harness.snapshot("clipboard_bake_stage_preferences");
    }

    #[test]
    fn preferences_position_setting_off_explicit_anchor_and_search_override() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        app.settings.preferences_restore_position = false;
        app.show_preferences = true;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        harness.run();
        assert_preferences_position(&harness, PreferencesPage::General, 0.0);
        harness
            .state_mut()
            .open_preferences_request(PreferencesOpenRequest::EPUB_HANDLING);
        harness.run_steps(1);
        let state = harness.state().pref_state.as_ref().unwrap();
        assert_eq!(state.selected, PreferencesPage::Cache);
        assert_eq!(state.highlight.unwrap().0, "cache/epub-handling");
        harness.state_mut().pref_state.as_mut().unwrap().highlight = None;
        harness.run();
        // The anchor really scrolls the page while OFF; memory remains cleared.
        let anchor_y = harness.get_by_label("確認せず変換する").rect().top();
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Cache);
        harness.run();
        assert!(harness.get_by_label("確認せず変換する").rect().top() > anchor_y + 100.0);
        let state = harness.state_mut().pref_state.as_mut().unwrap();
        state.search_query = "前回の位置".into();
        state.showing_results = true;
        harness.run();
        harness.event(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
        let state = harness.state().pref_state.as_ref().unwrap();
        assert_eq!(state.selected, PreferencesPage::General);
        assert_eq!(state.highlight.unwrap().0, "general/restore-position");
        assert_eq!(harness.state().preferences_view_position.scroll_y, 0.0);
    }

    #[test]
    fn preferences_position_reopen_after_ok_cancel_window_close_and_escape() {
        use egui_kittest::kittest::Queryable;
        for close in ["ok", "cancel", "window", "escape"] {
            let mut harness = preferences_position_harness();
            let position = harness.state().preferences_view_position.clone();
            let old = harness.state().settings.same_name_folder_book;
            harness
                .state_mut()
                .pref_state
                .as_mut()
                .unwrap()
                .settings
                .same_name_folder_book =
                crate::same_name_folder_book::SameNameFolderBookPolicy::PreferFolder;
            match close {
                "ok" => harness.get_by_label("  OK  ").click(),
                "cancel" => harness.get_by_label("キャンセル").click(),
                "window" => harness.get_by_label("Close window").click(),
                "escape" => harness.event(egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }),
                _ => unreachable!(),
            }
            harness.run();
            if close != "ok" {
                assert!(harness.state().show_preferences_discard_confirm);
                harness.get_by_label("破棄して閉じる").click();
                harness.run();
            }
            assert!(!harness.state().show_preferences);
            assert!(harness.state().pref_state.is_none());
            assert_eq!(
                harness.state().settings.same_name_folder_book,
                if close == "ok" {
                    crate::same_name_folder_book::SameNameFolderBookPolicy::PreferFolder
                } else {
                    old
                }
            );
            harness.state_mut().show_preferences = true;
            harness.run();
            assert_preferences_position(&harness, position.page, position.scroll_y);
        }
    }

    #[test]
    fn preferences_position_reopen_without_hidden_frame_and_new_process_default() {
        let mut harness = preferences_position_harness();
        let position = harness.state().preferences_view_position.clone();
        // Exercise the same handler as an unchanged Cancel/title close, immediately
        // followed by any ordinary menu/toolbar/key/gamepad open flag.
        harness.state_mut().request_close_preferences_dialog();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_preferences_position(&harness, position.page, position.scroll_y);
        harness.state_mut().discard_preferences_dialog();
        drop(harness);
        let mut app = crate::app::setup_app_for_test();
        app.show_preferences = true;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        harness.run();
        assert_preferences_position(&harness, PreferencesPage::General, 0.0);
    }

    #[test]
    fn preferences_position_tree_switch_then_reopen_starts_at_top() {
        use egui_kittest::kittest::Queryable;
        let mut harness = preferences_position_harness();
        harness.get_by_label("全体設定").click();
        harness.run();
        assert_preferences_position(&harness, PreferencesPage::General, 0.0);
        harness.get_by_label("キャンセル").click();
        harness.run();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_preferences_position(&harness, PreferencesPage::General, 0.0);
    }

    #[test]
    fn preferences_position_explicit_page_and_anchor_override_memory() {
        let mut harness = preferences_position_harness();
        for page in [PreferencesPage::Cache, PreferencesPage::General] {
            harness.state_mut().request_close_preferences_dialog();
            harness.state_mut().open_preferences_page(page);
            harness.run();
            assert_preferences_position(&harness, page, 0.0);
        }
        harness
            .state_mut()
            .open_preferences_request(PreferencesOpenRequest::EPUB_HANDLING);
        harness.run_steps(1);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .highlight
                .unwrap()
                .0,
            "cache/epub-handling"
        );
        harness.state_mut().pref_state.as_mut().unwrap().highlight = None;
        harness.run();
        assert!(harness.state().preferences_view_position.scroll_y > 100.0);
        // A page-only request while already open also overrides an anchor/offset.
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Cache);
        harness.run();
        assert_preferences_position(&harness, PreferencesPage::Cache, 0.0);
    }

    #[test]
    fn preferences_position_search_jump_overrides_and_results_do_not_replace_page() {
        let mut harness = preferences_position_harness();
        let position = harness.state().preferences_view_position.clone();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .search_query = "テーマ".into();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .showing_results = true;
        harness.run();
        assert_preferences_position(&harness, position.page, position.scroll_y);
        let entry = search_preferences("テーマ", preference_category)
            .into_iter()
            .next()
            .unwrap();
        harness.event(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
        assert_eq!(
            harness.state().pref_state.as_ref().unwrap().selected,
            entry.page
        );
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .highlight
                .unwrap()
                .0,
            entry.anchor
        );
        harness.state_mut().pref_state.as_mut().unwrap().highlight = None;
        harness.run();
        let position = harness.state().preferences_view_position.clone();
        assert_preferences_position(&harness, PreferencesPage::General, 0.0);
        harness.state_mut().discard_preferences_dialog();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_preferences_position(&harness, position.page, position.scroll_y);
    }

    #[test]
    fn preferences_position_clamps_when_content_changes() {
        let mut harness = preferences_position_harness();
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::General);
        harness.run();
        // Transient import feedback can make a page much taller; it disappears
        // with the draft. Restore must use the new page's actual scroll range.
        harness.state_mut().discard_preferences_dialog();
        harness.state_mut().preferences_view_position.scroll_y = 100_000.0;
        harness.state_mut().ensure_preferences_state();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .transfer_feedback = Some(PreferencesTransferFeedback::Failed(
            "長い取り込み結果\n".repeat(120),
        ));
        harness.state_mut().show_preferences = true;
        harness.run();
        let tall_content_limit = harness.state().preferences_view_position.scroll_y;
        assert!(tall_content_limit > 1000.0 && tall_content_limit < 100_000.0);
        harness.state_mut().request_close_preferences_dialog();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert!(harness.state().preferences_view_position.scroll_y < tall_content_limit - 1000.0);
        assert!(harness.state().preferences_view_position.scroll_y >= 0.0);
        let clamped = harness.state().preferences_view_position.scroll_y;
        harness.state_mut().request_close_preferences_dialog();
        harness.state_mut().show_preferences = true;
        harness.run();
        assert_preferences_position(&harness, PreferencesPage::General, clamped);
    }

    #[test]
    fn preferences_position_clamps_when_dialog_height_changes() {
        let mut app = crate::app::setup_app_for_test();
        app.preferences_view_position = PreferencesViewPosition {
            page: PreferencesPage::Cache,
            scroll_y: 100_000.0,
            ..Default::default()
        };
        app.show_preferences = true;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 900.0))
            .build_ui_state(
                |root_ui, (app, saved_ctx)| {
                    let ctx = &root_ui.ctx().clone();
                    *saved_ctx = ctx.clone();
                    app.show_preferences_dialog(ctx);
                },
                (app, egui::Context::default()),
            );
        harness.run();
        let before_y = harness.state().0.preferences_view_position.scroll_y;
        let window_id = egui::Id::unique(Some("環境設定"));
        let before_rect = harness
            .state()
            .1
            .memory(|memory| memory.area_rect(window_id).unwrap());
        let start = before_rect.right_bottom() - egui::vec2(2.0, 2.0);
        let end = start + egui::vec2(0.0, 120.0);
        // Resize the actual egui Window using headless input, keeping page
        // content and width fixed. Merely growing the app viewport is insufficient.
        harness.event(egui::Event::PointerMoved(start));
        harness.run_steps(1);
        harness.event(egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
        harness.event(egui::Event::PointerMoved(end));
        harness.run_steps(1);
        harness.event(egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run();
        let after_rect = harness
            .state()
            .1
            .memory(|memory| memory.area_rect(window_id).unwrap());
        assert!(after_rect.height() > before_rect.height() + 80.0);
        let clamped = harness.state().0.preferences_view_position.scroll_y;
        assert!(clamped >= 0.0 && clamped < before_y - 80.0);
        harness.state_mut().0.request_close_preferences_dialog();
        harness.state_mut().0.show_preferences = true;
        harness.run();
        assert_eq!(
            harness.state().0.pref_state.as_ref().unwrap().selected,
            PreferencesPage::Cache
        );
        assert!((harness.state().0.preferences_view_position.scroll_y - clamped).abs() < 1.0);
    }

    #[test]
    fn raw_develop_page_follows_susie_in_file_processing() {
        let (label, category_idx, raw_idx) = preference_category(PreferencesPage::RawDevelop);
        assert_eq!(label, "ファイル処理");
        let category = &TREE[category_idx];
        assert_eq!(
            category.children[raw_idx - 1],
            PreferencesPage::SusiePlugins
        );
        assert!(PreferencesPage::ALL.contains(&PreferencesPage::RawDevelop));
    }

    #[test]
    fn shared_sidecar_checkbox_lives_on_thumbnail_page_and_edits_one_setting() {
        use egui_kittest::kittest::Queryable;
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let mut state = preferences_state_for_test(&Settings::default());
        state.selected = PreferencesPage::Thumbnail;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 2400.0))
            .build_ui_state(
                |root_ui, state| {
                    egui::CentralPanel::default().show(root_ui, |ui| draw_page(ui, state, false));
                },
                state,
            );
        harness.run();
        let label = "同名の画像をサムネイルに使う（動画・音声）";
        assert!(
            harness.query_by_label(label).is_some(),
            "shared setting must be on the Thumbnail page"
        );
        assert_eq!(preference_category(PreferencesPage::Thumbnail).0, "表示");
        harness.get_by_label(label).click();
        harness.run();
        assert!(!harness.state().settings.video_thumb_use_sidecar_image);
        assert!(harness.state().settings.skip_image_if_video_exists);
        harness.state_mut().selected = PreferencesPage::Video;
        harness.run();
        assert!(
            harness.query_by_label(label).is_none(),
            "shared setting must have one UI location"
        );
        harness.state_mut().selected = PreferencesPage::Thumbnail;
        harness.run();
        assert!(!harness.state().settings.video_thumb_use_sidecar_image);
        harness.get_by_label(label).click();
        harness.run();
        assert!(harness.state().settings.video_thumb_use_sidecar_image);
        assert!(harness.state().settings.skip_image_if_video_exists);
    }

    #[test]
    fn music_bass_threads_1162_preferences_edit_ok_and_search() {
        use crate::settings::MusicBassAnalysis;
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut harness = preferences_view_harness(PreferencesPage::Parallelism);
        assert_eq!(
            harness.state().settings.music_bass_analysis,
            MusicBassAnalysis::Light
        );
        harness
            .get_by_label(MusicBassAnalysis::Fast.label())
            .click_accesskit();
        harness.run_steps(3);
        assert_eq!(
            harness.state().settings.music_bass_analysis,
            MusicBassAnalysis::Light
        );
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .music_bass_analysis,
            MusicBassAnalysis::Fast
        );
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert_eq!(
            harness.state().settings.music_bass_analysis,
            MusicBassAnalysis::Fast
        );
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().music_bass_analysis,
            MusicBassAnalysis::Fast
        );
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Parallelism);
        harness.run_steps(3);
        harness
            .get_by_label(MusicBassAnalysis::Off.label())
            .click_accesskit();
        harness.run_steps(3);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        assert!(harness.state().show_preferences_discard_confirm);
        harness.get_by_label("破棄して閉じる").click();
        harness.run_steps(3);
        assert!(harness.state().pref_state.is_none());
        assert_eq!(
            harness.state().settings.music_bass_analysis,
            MusicBassAnalysis::Fast
        );
        assert_eq!(
            db.load_into_settings().unwrap().music_bass_analysis,
            MusicBassAnalysis::Fast
        );

        // §1.1162: edit -> OK -> the real next-open worker, not only serialization.
        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Parallelism);
        harness.run_steps(3);
        harness
            .get_by_label(MusicBassAnalysis::Off.label())
            .click_accesskit();
        harness.run_steps(3);
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .music_bass_analysis,
            MusicBassAnalysis::Off
        );
        assert!(
            !harness
                .get_by_label("  OK  ")
                .accesskit_node()
                .is_disabled(),
            "OK disabled after reopen"
        );
        harness.get_by_label("  OK  ").click_accesskit();
        harness.run_steps(3);
        assert!(
            harness.state().pref_state.is_none(),
            "OK did not close the dialog"
        );
        assert_eq!(
            harness.state().settings.music_bass_analysis,
            MusicBassAnalysis::Off
        );
        assert_eq!(
            db.load_into_settings().unwrap().music_bass_analysis,
            MusicBassAnalysis::Off
        );
        let path = std::fs::canonicalize("testdata/audio-tail/tail30ms.wav").unwrap();
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_opened_audio_stream_for_test(0, 0);
        let app = harness.state_mut();
        app.fs_cache.insert(
            0,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 1,
            },
        );
        app.ensure_music_analysis(0, &path, None);
        let pending = app.music_analysis_pending.take().unwrap();
        assert!(!pending.bass_from_cache);
        let mut completed = false;
        loop {
            match pending.rx.recv_timeout(std::time::Duration::from_secs(30)) {
                Ok(crate::app::MusicAnalysisMsg::Bass(_)) => panic!("Off must not compute bass"),
                Ok(crate::app::MusicAnalysisMsg::TimelineComplete { .. }) => completed = true,
                Ok(crate::app::MusicAnalysisMsg::Timeline(Err(error))) => panic!("decode: {error}"),
                Ok(_) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(error) => panic!("worker: {error}"),
            }
        }
        assert!(completed);
        assert!(app.music_bass.is_none());

        for query in [
            "音楽",
            "ベース",
            "調",
            "解析しない",
            "music bass",
            "少なめ",
            "多め",
        ] {
            assert!(
                search_preferences(query, preference_category)
                    .iter()
                    .any(|entry| {
                        entry.page == PreferencesPage::Parallelism
                            && entry.anchor == "parallelism/music_bass"
                    }),
                "missing music analysis search result for {query}"
            );
        }
    }

    #[test]
    fn raw_controls_only_appear_on_dedicated_page() {
        use egui_kittest::kittest::Queryable;
        let mut state = preferences_state_for_test(&Settings::default());
        state.selected = PreferencesPage::Parallelism;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 400.0))
            .build_ui_state(
                |root_ui, state| {
                    egui::CentralPanel::default().show(root_ui, |ui| draw_page(ui, state, false));
                },
                state,
            );
        harness.run();
        assert!(harness.query_by_label("プレビューに合わせる").is_none());
        assert!(harness.query_by_label("PDF の同時処理数").is_some());
        harness.state_mut().selected = PreferencesPage::RawDevelop;
        harness.run();
        assert!(harness.query_by_label("RAW 現像").is_some());
        assert!(harness.query_by_label("プレビューに合わせる").is_some());
        assert!(harness.query_by_label("補正しない").is_some());
        assert!(harness.query_by_label("PDF の同時処理数").is_none());
    }

    #[test]
    fn font_page_is_under_display_not_general() {
        let display = TREE
            .iter()
            .find(|category| category.label == "表示")
            .expect("display category should exist");
        assert!(display.children.contains(&PreferencesPage::Font));

        let general = TREE
            .iter()
            .find(|category| category.label == "全体設定")
            .expect("general category should exist");
        assert_eq!(general.page, Some(PreferencesPage::General));
        assert!(!general.children.contains(&PreferencesPage::Font));
    }

    #[test]
    fn preferences_commit_copies_live_details_columns_after_non_preference_merge() {
        let mut live = crate::settings::Settings::default();
        live.details_selection_bar_mode = crate::settings::DetailsSelectionBarMode::SameAsDetails;
        live.details_column_order = vec![
            crate::settings::DetailsColumnId::Kind,
            crate::settings::DetailsColumnId::Name,
        ];
        live.details_column_widths = vec![crate::settings::DetailsColumnWidth {
            column: crate::settings::DetailsColumnId::Kind,
            width: 215.0,
        }];
        live.details_show_size = false;
        live.details_show_created = true;
        live.details_name_width_auto = false;
        live.details_name_width = 287.0;
        live.details_selection_bar_column_order = vec![crate::settings::DetailsColumnId::Name];
        live.details_selection_bar_name_width = 99.0;

        // ダイアログを開いた時点の snapshot は古い A/C を持つが、モードだけ Dedicated に編集。
        let mut edited = crate::settings::Settings::default();
        edited.details_selection_bar_mode = crate::settings::DetailsSelectionBarMode::Dedicated;

        prepare_preferences_settings_for_commit(&mut edited, &mut live);

        assert_eq!(
            edited.details_selection_bar_mode,
            crate::settings::DetailsSelectionBarMode::Dedicated
        );
        assert_selection_bar_matches_details(&edited);
        assert_eq!(
            edited.details_selection_bar_column_order[0],
            crate::settings::DetailsColumnId::Kind,
            "copy must use the latest live A after non-preference fields are merged"
        );
    }

    #[test]
    fn preferences_commit_reentering_dedicated_mode_overwrites_previous_bar_columns() {
        let mut live = crate::settings::Settings::default();
        live.details_selection_bar_mode = crate::settings::DetailsSelectionBarMode::Dedicated;
        live.details_selection_bar_column_order = vec![crate::settings::DetailsColumnId::Name];
        live.details_selection_bar_name_width = 111.0;

        let mut shared = live.clone();
        shared.details_selection_bar_mode = crate::settings::DetailsSelectionBarMode::SameAsDetails;
        prepare_preferences_settings_for_commit(&mut shared, &mut live);
        assert_eq!(
            shared.details_selection_bar_column_order,
            vec![crate::settings::DetailsColumnId::Name],
            "leaving Dedicated must preserve C"
        );

        shared.details_column_order = vec![
            crate::settings::DetailsColumnId::Size,
            crate::settings::DetailsColumnId::Name,
        ];
        shared.details_column_widths = vec![crate::settings::DetailsColumnWidth {
            column: crate::settings::DetailsColumnId::Size,
            width: 246.0,
        }];
        shared.details_name_width_auto = false;
        shared.details_name_width = 333.0;
        shared.details_selection_bar_column_order = vec![crate::settings::DetailsColumnId::Kind];
        shared.details_selection_bar_name_width = 77.0;

        let mut dedicated_again = shared.clone();
        dedicated_again.details_selection_bar_mode =
            crate::settings::DetailsSelectionBarMode::Dedicated;
        prepare_preferences_settings_for_commit(&mut dedicated_again, &mut shared);

        assert_selection_bar_matches_details(&dedicated_again);
        assert_eq!(
            dedicated_again.details_selection_bar_column_order[0],
            crate::settings::DetailsColumnId::Size,
            "re-entering Dedicated must overwrite stale C from the latest A"
        );
        assert_eq!(dedicated_again.details_selection_bar_name_width, 333.0);
    }

    fn preference_view_state_variant(variant: usize) -> crate::settings::FavoriteViewState {
        use crate::settings::{
            FavoriteViewState, GridDisplayOrder, GridItemDisplayKind, GridViewMode, ReadingFlow,
            SortOrder, SpreadMode, ThumbAspect,
        };

        match variant {
            0 => FavoriteViewState {
                grid_view_mode: GridViewMode::Thumbnail,
                grid_cols: 3,
                thumb_aspect: ThumbAspect::Square,
                thumb_aspect_auto: false,
                grid_display_order: GridDisplayOrder::default(),
                sort_order: SortOrder::FileName,
                default_spread_mode: SpreadMode::Single,
                default_reading_flow: ReadingFlow::Paged,
                fullscreen_specified_scale: Some(
                    crate::settings::FullscreenSpecifiedScale::default(),
                ),
            },
            1 => FavoriteViewState {
                grid_view_mode: GridViewMode::Details,
                grid_cols: 5,
                thumb_aspect: ThumbAspect::Landscape16x9,
                thumb_aspect_auto: true,
                grid_display_order: GridDisplayOrder::from_rows([
                    vec![GridItemDisplayKind::VideoAudio],
                    vec![GridItemDisplayKind::Image],
                    vec![GridItemDisplayKind::Archive],
                    vec![GridItemDisplayKind::Folder],
                ]),
                sort_order: SortOrder::DateDesc,
                default_spread_mode: SpreadMode::RtlCover,
                default_reading_flow: ReadingFlow::Horizontal,
                fullscreen_specified_scale: Some(crate::settings::FullscreenSpecifiedScale {
                    width: crate::settings::SpecifiedScaleAxisSetting::disabled(
                        crate::settings::SpecifiedScaleAxis::PercentTenths(800),
                    ),
                    height: crate::settings::SpecifiedScaleAxisSetting::enabled(
                        crate::settings::SpecifiedScaleAxis::LogicalPixels(800),
                    ),
                }),
            },
            _ => FavoriteViewState {
                grid_view_mode: GridViewMode::Thumbnail,
                grid_cols: 6,
                thumb_aspect: ThumbAspect::Portrait2x3,
                thumb_aspect_auto: false,
                grid_display_order: GridDisplayOrder::from_rows([
                    vec![GridItemDisplayKind::Image, GridItemDisplayKind::VideoAudio],
                    vec![GridItemDisplayKind::Folder],
                    vec![GridItemDisplayKind::Archive],
                    vec![],
                ]),
                sort_order: SortOrder::Numeric,
                default_spread_mode: SpreadMode::Ltr,
                default_reading_flow: ReadingFlow::Vertical,
                fullscreen_specified_scale: Some(crate::settings::FullscreenSpecifiedScale {
                    width: crate::settings::SpecifiedScaleAxisSetting::disabled(
                        crate::settings::SpecifiedScaleAxis::PercentTenths(800),
                    ),
                    height: crate::settings::SpecifiedScaleAxisSetting::disabled(
                        crate::settings::SpecifiedScaleAxis::PercentTenths(800),
                    ),
                }),
            },
        }
    }

    #[test]
    fn preferences_commit_routes_all_favorite_view_fields_to_standard_values() {
        use crate::settings::{DetailsColumnId, FavoriteViewState, Settings};

        let common = preference_view_state_variant(0);
        let favorite = preference_view_state_variant(1);
        let edited_standard = preference_view_state_variant(2);
        let favorite_id = uuid::Uuid::new_v4();

        let mut live = Settings::default();
        common.apply_to_settings(&mut live);
        live.remember_favorite_view_state = true;
        live.thumb_tooltip_show_filename = true;
        live.details_column_order = vec![DetailsColumnId::Name];
        live.apply_favorite_view_overlay(favorite_id, &favorite);

        let mut edited = live.preferences_snapshot();
        assert_eq!(FavoriteViewState::from_settings(&edited), common);
        edited_standard.apply_to_settings(&mut edited);
        edited.thumb_tooltip_show_filename = false;
        edited.details_column_order = vec![DetailsColumnId::Size];

        prepare_preferences_settings_for_commit(&mut edited, &mut live);

        assert_eq!(FavoriteViewState::from_settings(&edited), favorite);
        assert_eq!(
            FavoriteViewState::from_settings(&edited.preferences_snapshot()),
            edited_standard
        );
        assert_eq!(edited.active_favorite_view_id(), Some(favorite_id));
        assert!(!edited.thumb_tooltip_show_filename);
        assert_eq!(edited.details_column_order, vec![DetailsColumnId::Name]);
    }

    #[test]
    fn preferences_commit_without_an_overlay_keeps_using_edited_values() {
        use crate::settings::{DetailsColumnId, FavoriteViewState, Settings};

        let edited_standard = preference_view_state_variant(2);
        for remember in [false, true] {
            let mut live = Settings::default();
            preference_view_state_variant(0).apply_to_settings(&mut live);
            live.remember_favorite_view_state = remember;
            live.details_column_order = vec![DetailsColumnId::Name];

            let mut edited = live.preferences_snapshot();
            edited_standard.apply_to_settings(&mut edited);
            edited.thumb_tooltip_show_filename = false;
            edited.details_column_order = vec![DetailsColumnId::Size];
            prepare_preferences_settings_for_commit(&mut edited, &mut live);

            assert_eq!(FavoriteViewState::from_settings(&edited), edited_standard);
            assert!(edited.active_favorite_view_id().is_none());
            assert!(!edited.thumb_tooltip_show_filename);
            assert_eq!(edited.details_column_order, vec![DetailsColumnId::Name]);
        }
    }

    #[test]
    fn specified_scale_preferences_install_updates_inheritance_and_preserves_explicit_favorite() {
        use crate::settings::{FavoriteViewState, FullscreenSpecifiedScale, SpecifiedScaleAxis};

        for explicit in [
            None,
            Some(FullscreenSpecifiedScale {
                width: crate::settings::SpecifiedScaleAxisSetting::disabled(
                    crate::settings::SpecifiedScaleAxis::PercentTenths(800),
                ),
                height: crate::settings::SpecifiedScaleAxisSetting::disabled(
                    crate::settings::SpecifiedScaleAxis::PercentTenths(800),
                ),
            }),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.remember_favorite_view_state = true;
            app.settings.fullscreen_specified_scale_max_tenths = 80;
            let id = uuid::Uuid::new_v4();
            let mut stored = FavoriteViewState::from_settings(&app.settings);
            stored.fullscreen_specified_scale = explicit;
            app.favorite_view_states.insert(id, stored.clone());
            app.settings.apply_favorite_view_overlay(id, &stored);
            let new_common = FullscreenSpecifiedScale {
                width: crate::settings::SpecifiedScaleAxisSetting::enabled(
                    SpecifiedScaleAxis::LogicalPixels(800),
                ),
                height: crate::settings::SpecifiedScaleAxisSetting::enabled(
                    SpecifiedScaleAxis::PercentTenths(250),
                ),
            };
            let mut edited = app.settings.preferences_snapshot();
            edited.fullscreen_specified_scale = new_common;
            edited.fullscreen_specified_scale_max_tenths = 25;
            assert_eq!(app.settings.fullscreen_specified_scale_max_tenths, 80);
            prepare_preferences_settings_for_commit(&mut edited, &mut app.settings);
            assert_eq!(edited.fullscreen_specified_scale_max_tenths, 25);
            app.install_preferences_settings(edited);
            assert_eq!(app.settings.fullscreen_specified_scale_max_tenths, 25);
            assert_eq!(
                app.settings
                    .preferences_snapshot()
                    .fullscreen_specified_scale_max_tenths,
                25
            );
            assert_eq!(app.settings.common_fullscreen_specified_scale(), new_common);
            assert_eq!(
                app.settings.fullscreen_specified_scale,
                explicit.unwrap_or(new_common)
            );
            assert_eq!(app.favorite_view_states.get(&id), Some(&stored));
            assert_eq!(app.settings.active_favorite_view_id(), Some(id));
        }
    }

    #[cfg(windows)]
    #[test]
    fn specified_scale_preferences_mode_exit_reentry_invalidates_mounted_and_parked_units() {
        use crate::settings::FullscreenFitMode;
        use crate::ui_fullscreen::{ContinuousReadingUnitSpec, ContinuousSpecifiedFitReference};

        let mut app = crate::app::setup_app_for_test();
        app.settings.fullscreen_fit_mode = FullscreenFitMode::SpecifiedScale;
        let seed = |owner: &mut App| {
            owner.fs_continuous_fit_reference = ContinuousSpecifiedFitReference::Specified {
                unit: ContinuousReadingUnitSpec::pages(7, vec![7, 8]),
                settings: Default::default(),
                limits: Default::default(),
                base: None,
            };
            owner.fs_zoom = 1.7;
            owner.fs_vertical_scroll = 123.0;
        };
        let parked = app.build_window_context_for_test(13420, seed);
        seed(&mut app);

        // Applying an unchanged mode preserves the selected reference.
        let unchanged = (*app.settings).clone();
        app.install_preferences_settings(unchanged);
        assert!(matches!(
            app.fs_continuous_fit_reference,
            ContinuousSpecifiedFitReference::Specified { .. }
        ));
        app.with_window_context_for_test(parked, |owner| {
            assert!(matches!(
                owner.fs_continuous_fit_reference,
                ContinuousSpecifiedFitReference::Specified { .. }
            ));
        });

        let mut edited = (*app.settings).clone();
        edited.fullscreen_fit_mode = FullscreenFitMode::Page;
        app.install_preferences_settings(edited);
        assert!(matches!(
            app.fs_continuous_fit_reference,
            ContinuousSpecifiedFitReference::Legacy
        ));

        // No layout or parked mount takes place between exit and re-entry.
        let mut edited = (*app.settings).clone();
        edited.fullscreen_fit_mode = FullscreenFitMode::SpecifiedScale;
        app.install_preferences_settings(edited);
        assert!(matches!(
            app.fs_continuous_fit_reference,
            ContinuousSpecifiedFitReference::Legacy
        ));
        assert_eq!(app.fs_zoom, 1.7);
        assert_eq!(app.fs_vertical_scroll, 123.0);
        app.with_window_context_for_test(parked, |owner| {
            assert!(matches!(
                owner.fs_continuous_fit_reference,
                ContinuousSpecifiedFitReference::Legacy
            ));
            assert_eq!(owner.fs_zoom, 1.7);
            assert_eq!(owner.fs_vertical_scroll, 123.0);
        });
    }

    #[test]
    #[expect(
        deprecated,
        reason = "Exercise retained IME compatibility notifications and cancellation ordering"
    )]
    fn specified_scale_preferences_numeric_editor_ime_enter_escape_keeps_dialog_open() {
        use crate::settings::{FullscreenSpecifiedScale, SpecifiedScaleAxis};
        use egui_kittest::kittest::Queryable;

        for (key, maximum) in [
            (egui::Key::Enter, 32768.0),
            (egui::Key::Escape, 32768.0),
            (egui::Key::Enter, 20.0),
            (egui::Key::Escape, 20.0),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.fullscreen_specified_scale = FullscreenSpecifiedScale {
                width: crate::settings::SpecifiedScaleAxisSetting::enabled(
                    SpecifiedScaleAxis::LogicalPixels(800),
                ),
                height: crate::settings::SpecifiedScaleAxisSetting::enabled(
                    SpecifiedScaleAxis::PercentTenths(800),
                ),
            };
            let original = app.settings.fullscreen_specified_scale;
            app.open_preferences_request(PreferencesOpenRequest::anchored(
                PreferencesPage::SpreadMode,
                "spread/specified-scale",
            ));
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1100.0, 850.0))
                .build_ui_state(
                    |root_ui, app| {
                        let ctx = &root_ui.ctx().clone();
                        crate::ime_focus::install_ime_input_policy(ctx);
                        app.show_preferences_dialog(ctx);
                    },
                    app,
                );
            // The anchor highlight deliberately repaints for a bounded time.
            // Finish the initial scroll frames, then clear only that visual
            // test decoration before checking the real numeric input handler.
            harness.run_steps(5);
            harness.state_mut().pref_state.as_mut().unwrap().highlight = None;
            harness
                .get_by(|node| {
                    node.min_numeric_value() == Some(1.0)
                        && node.max_numeric_value() == Some(maximum)
                })
                .scroll_to_me();
            harness.run();
            harness
                .get_by(|node| {
                    node.min_numeric_value() == Some(1.0)
                        && node.max_numeric_value() == Some(maximum)
                })
                .focus();
            harness.run();
            assert!(
                harness
                    .get_by(|node| {
                        node.min_numeric_value() == Some(1.0)
                            && node.max_numeric_value() == Some(maximum)
                    })
                    .is_focused()
            );
            harness.input_mut().events.extend([
                egui::Event::Ime(egui::ImeEvent::Enabled),
                egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "１２".into(),
                    active_range_chars: None,
                }),
            ]);
            harness.run();
            harness.key_press(key);
            harness.run();
            assert!(
                harness.state().show_preferences,
                "IME {key:?} must not close the preferences dialog; max={maximum}"
            );
            assert_eq!(
                harness
                    .state()
                    .settings
                    .fullscreen_specified_scale_max_tenths,
                50
            );
            assert!(!harness.state().show_preferences_discard_confirm);
            assert!(harness.state().pref_state.is_some());
            assert_eq!(
                harness.state().settings.fullscreen_specified_scale,
                original
            );
            assert!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .fullscreen_specified_scale
                    .is_valid()
            );
        }
    }

    #[test]
    fn unrated_position_survives_preferences_ok_save_reopen_and_orders_folder() {
        use crate::rating_sort::{
            ListingOrderRequest, RatingSortDirection, RatingSortSpec, RatingSortUnratedPosition,
        };
        use crate::settings::{Settings, SortOrder};

        let mut app = crate::app::setup_app_for_test();
        app.settings.sort_order = SortOrder::RatingDesc;
        let folder = app.tmp.path().join("preferences-unrated-position");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["one.jpg", "unrated.jpg", "two.jpg"] {
            std::fs::write(folder.join(name), b"image").unwrap();
        }
        for (name, stars) in [("one.jpg", 1), ("two.jpg", 2)] {
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(
                    &crate::adjustment_db::normalize_path(&folder.join(name)),
                    stars,
                    None,
                )
                .unwrap();
        }

        let mut state = preferences_state_for_test(&app.settings);
        state.settings.rating_sort_unrated_position = RatingSortUnratedPosition::BelowAll;
        prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
        *app.settings = state.settings;
        app.settings.save();

        let reloaded = Settings::load();
        let reopened = preferences_state_for_test(&reloaded);
        assert_eq!(
            reopened.settings.rating_sort_unrated_position,
            RatingSortUnratedPosition::BelowAll,
        );
        assert_eq!(
            ListingOrderRequest::from_settings(&reloaded),
            ListingOrderRequest::Rating(RatingSortSpec {
                direction: RatingSortDirection::Desc,
                unrated_position: RatingSortUnratedPosition::BelowAll,
            }),
        );
        *app.settings = reloaded;
        app.load_folder_and_finish_for_test(folder);
        assert_eq!(
            app.items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["two.jpg", "one.jpg", "unrated.jpg"],
        );
    }

    #[test]
    #[cfg(windows)]
    fn effetune_pre_limiter_preferences_checkbox_ok_save_reload_consumers() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        // Retain consumers BEFORE opening preferences: an existing player/pump
        // and existing Remote admission/generation must see OK without reopening.
        let chain = app.local_audio_dsp_chain();
        let sibling_chain = app.local_audio_dsp_chain();
        let remote = app.remote_clockless_audio_processing(1.0);
        let generation = remote.for_remote_generation(13, 1);
        app.open_preferences_request(PreferencesOpenRequest::anchored(
            PreferencesPage::Video,
            "video/effetune-input-limit",
        ));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        // The search anchor intentionally animates a highlight; settle the scroll
        // then stop that animation before querying controls in this headless test.
        harness.run_steps(5);
        harness.state_mut().pref_state.as_mut().unwrap().highlight = None;
        harness.run();
        harness
            .get_by_label("mIV Sound に渡す前に 0dB を超える音を抑える")
            .click();
        harness.run();
        assert!(
            !harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .effetune_pre_limiter_enabled
        );
        assert!(harness.state().settings.effetune_pre_limiter_enabled);
        assert!(chain.effetune.pre_limiter_enabled());
        assert!(remote.effetune_pre_limiter_enabled());
        harness.get_by_label("  OK  ").click();
        harness.run();
        assert!(!harness.state().show_preferences);
        assert!(!harness.state().settings.effetune_pre_limiter_enabled);
        let reloaded = Settings::load();
        assert!(!reloaded.effetune_pre_limiter_enabled);
        *harness.state_mut().settings = reloaded;
        assert!(!chain.effetune.pre_limiter_enabled());
        assert!(!sibling_chain.effetune.pre_limiter_enabled());
        assert!(!remote.effetune_pre_limiter_enabled());
        assert!(!generation.effetune_pre_limiter_enabled());
        // Exercise the existing local consumer's shared live value.
        let input = [1.28, -1.27].repeat(12);
        let mut limiter = crate::video::audio::EffetuneInputLimiter::new(1_000);
        let (samples, latency) = limiter.prepare(&input, 1, chain.effetune.pre_limiter_enabled());
        assert_eq!(&samples[10..], &input[..input.len() - 10]);
        assert_eq!(latency, 0.005);
        assert!(
            !harness
                .state()
                .remote_clockless_audio_processing(1.0)
                .effetune_pre_limiter_enabled()
        );
        let mut enabled = (*harness.state().settings).clone();
        enabled.effetune_pre_limiter_enabled = true;
        harness.state_mut().install_preferences_settings(enabled);
        assert!(chain.effetune.pre_limiter_enabled());
        assert!(sibling_chain.effetune.pre_limiter_enabled());
        assert!(remote.effetune_pre_limiter_enabled());
        assert!(generation.effetune_pre_limiter_enabled());
        let (samples, latency) = limiter.prepare(&input, 1, chain.effetune.pre_limiter_enabled());
        assert!(samples[12..].iter().all(|sample| sample.abs() <= 1.0));
        assert_eq!(latency, 0.005);
    }

    #[test]
    #[cfg(windows)]
    fn effetune_pre_limiter_loaded_preferences_initialize_shared_owner() {
        let app = crate::app::setup_app_for_test();
        let mut settings = (*app.settings).clone();
        settings.effetune_pre_limiter_enabled = false;
        let app = crate::app::App::from_settings_for_test(
            settings,
            crate::app::tests::AiRuntimeFixture::NotStarted,
        );
        assert!(!app.local_audio_dsp_chain().effetune.pre_limiter_enabled());
        assert!(
            !app.remote_clockless_audio_processing(1.0)
                .effetune_pre_limiter_enabled()
        );
    }

    #[test]
    #[cfg(windows)]
    fn effetune_auto_open_preferences_cancel_ok_save_reload() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        assert!(!app.settings.effetune_auto_open_on_video);
        app.open_preferences_request(PreferencesOpenRequest::anchored(
            PreferencesPage::Video,
            "video/effetune-auto-open",
        ));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        for cancel in [true, false] {
            if !harness.state().show_preferences {
                harness
                    .state_mut()
                    .open_preferences_request(PreferencesOpenRequest::anchored(
                        PreferencesPage::Video,
                        "video/effetune-auto-open",
                    ));
            }
            harness.run_steps(5);
            harness.state_mut().pref_state.as_mut().unwrap().highlight = None;
            harness.run();
            let before = harness.state().effetune.auto_reader().unwrap().snapshot();
            harness
                .get_by_label("起動後の最初の動画再生で音響調整の窓を自動で開く")
                .click();
            harness.run();
            assert!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .effetune_auto_open_on_video
            );
            assert!(!harness.state().settings.effetune_auto_open_on_video);
            assert_eq!(
                harness.state().effetune.auto_reader().unwrap().snapshot(),
                before
            );
            harness
                .get_by_label(if cancel { "キャンセル" } else { "  OK  " })
                .click();
            harness.run();
            if cancel {
                assert!(harness.state().show_preferences_discard_confirm);
                assert_eq!(
                    harness.state().effetune.auto_reader().unwrap().snapshot(),
                    before
                );
                harness.get_by_label("破棄して閉じる").click();
                harness.run();
            }
            assert!(!harness.state().show_preferences);
            assert_eq!(
                harness.state().settings.effetune_auto_open_on_video,
                !cancel
            );
            let after = harness.state().effetune.auto_reader().unwrap().snapshot();
            if cancel {
                assert_eq!(after, before);
            } else {
                assert_ne!(after.revision, before.revision);
                assert!(Settings::load().effetune_auto_open_on_video);
            }
        }
        let mut disabled = (*harness.state().settings).clone();
        disabled.effetune_auto_open_on_video = false;
        let before = harness.state().effetune.auto_reader().unwrap().snapshot();
        harness.state_mut().install_preferences_settings(disabled);
        let after = harness.state().effetune.auto_reader().unwrap().snapshot();
        assert!(!after.allowed);
        assert_ne!(after.revision, before.revision);
    }

    #[test]
    #[cfg(windows)]
    fn effetune_taskbar_preferences_cancel_ok_save_reload() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        assert!(app.settings.effetune_show_in_taskbar);
        assert!(app.effetune.show_in_taskbar());
        app.open_preferences_request(PreferencesOpenRequest::anchored(
            PreferencesPage::Video,
            "video/effetune-taskbar",
        ));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        for (cancel, enabled) in [(true, false), (false, false), (false, true)] {
            if !harness.state().show_preferences {
                harness
                    .state_mut()
                    .open_preferences_request(PreferencesOpenRequest::anchored(
                        PreferencesPage::Video,
                        "video/effetune-taskbar",
                    ));
            }
            harness.run_steps(5);
            harness.state_mut().pref_state.as_mut().unwrap().highlight = None;
            harness.run();
            harness
                .get_by_label("音響調整の窓をタスクバーに表示する")
                .click();
            harness.run();
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .effetune_show_in_taskbar,
                enabled
            );
            assert_eq!(harness.state().settings.effetune_show_in_taskbar, !enabled);
            assert_eq!(harness.state().effetune.show_in_taskbar(), !enabled);
            harness
                .get_by_label(if cancel { "キャンセル" } else { "  OK  " })
                .click();
            harness.run();
            if cancel {
                assert!(harness.state().show_preferences_discard_confirm);
                assert!(harness.state().effetune.show_in_taskbar());
                harness.get_by_label("破棄して閉じる").click();
                harness.run();
            }
            assert!(!harness.state().show_preferences);
            let expected = if cancel { !enabled } else { enabled };
            assert_eq!(harness.state().settings.effetune_show_in_taskbar, expected);
            assert_eq!(harness.state().effetune.show_in_taskbar(), expected);
            if !cancel {
                let reloaded = Settings::load();
                assert_eq!(reloaded.effetune_show_in_taskbar, enabled);
                assert_eq!(
                    crate::app::App::from_settings_for_test(
                        reloaded,
                        crate::app::tests::AiRuntimeFixture::NotStarted,
                    )
                    .effetune
                    .show_in_taskbar(),
                    enabled
                );
            }
        }
    }

    #[test]
    #[cfg(all(windows, feature = "portable"))]
    fn effetune_taskbar_preferences_portable_exposes_control_and_keeps_value() {
        use egui_kittest::kittest::Queryable;
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let settings = Settings {
            effetune_show_in_taskbar: false,
            ..Settings::default()
        };
        let mut state = preferences_state_for_test(&settings);
        state.selected = PreferencesPage::Video;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 2400.0))
            .build_ui_state(
                |root_ui, state| {
                    let ctx = &root_ui.ctx().clone();
                    egui::CentralPanel::default().show(root_ui, |ui| draw_page(ui, state, false));
                },
                state,
            );
        harness.run();
        assert!(
            harness
                .query_by_label("音響調整の窓をタスクバーに表示する")
                .is_some()
        );
        assert!(!harness.state().settings.effetune_show_in_taskbar);
    }

    #[test]
    #[cfg(windows)]
    fn effetune_minimized_preferences_ok_publishes_saved_policy() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        app.settings.effetune_keep_visible_when_minimized = true;
        let app = crate::app::App::from_settings_for_test(
            (*app.settings).clone(),
            crate::app::tests::AiRuntimeFixture::NotStarted,
        );
        assert!(app.effetune.keep_visible_when_minimized());
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        for enabled in [false, true] {
            harness
                .state_mut()
                .open_preferences_request(PreferencesOpenRequest::anchored(
                    PreferencesPage::Video,
                    "video/effetune-minimized",
                ));
            harness.run_steps(5);
            harness.state_mut().pref_state.as_mut().unwrap().highlight = None;
            harness.run();
            harness
                .get_by_label("メインウィンドウを最小化しても音響調整の窓を表示したままにする")
                .click();
            harness.run();
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .effetune_keep_visible_when_minimized,
                enabled
            );
            assert_eq!(
                harness.state().effetune.keep_visible_when_minimized(),
                !enabled
            );
            harness.get_by_label("  OK  ").click();
            harness.run();
            assert!(!harness.state().show_preferences);
            assert_eq!(
                harness
                    .state()
                    .settings
                    .effetune_keep_visible_when_minimized,
                enabled
            );
            assert_eq!(
                harness.state().effetune.keep_visible_when_minimized(),
                enabled
            );
            assert_eq!(
                Settings::load().effetune_keep_visible_when_minimized,
                enabled
            );
        }
    }

    #[test]
    fn epub_handling_preferences_cancel_ok_reload_reset_and_listing_effect() {
        use crate::settings::{ArchiveFileHandling, EpubFileHandling, Settings};
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        app.settings
            .set_archive_file_handling(ArchiveFileHandling::Convert);
        let folder = app.tmp.path().join("epub-handling-preferences");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("book.epub"), b"book").unwrap();
        std::fs::write(folder.join("archive.7z"), b"archive").unwrap();

        app.open_preferences_page(PreferencesPage::Cache);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        harness.run();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .epub_file_handling = EpubFileHandling::Ignore;
        harness.run();
        harness.get_by_label("キャンセル").click();
        harness.run();
        assert!(harness.state().show_preferences_discard_confirm);
        harness.get_by_label("破棄して閉じる").click();
        harness.run();
        assert!(!harness.state().show_preferences);
        assert_eq!(
            harness.state().settings.epub_file_handling,
            EpubFileHandling::Ask
        );

        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Cache);
        harness.run();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .epub_file_handling = EpubFileHandling::Ignore;
        harness.run();
        harness.get_by_label("  OK  ").click();
        harness.run();
        assert!(!harness.state().show_preferences);
        assert_eq!(
            harness.state().settings.epub_file_handling,
            EpubFileHandling::Ignore
        );

        let reloaded = Settings::load();
        assert_eq!(reloaded.epub_file_handling, EpubFileHandling::Ignore);
        assert_eq!(reloaded.archive_file_handling, ArchiveFileHandling::Convert);
        let scan =
            crate::app::folder_scan::scan_directory_with_settings(&folder, &reloaded).unwrap();
        assert!(scan.folders.iter().all(|entry| !matches!(&entry.item, crate::grid_item::GridItem::PdfFile(path) if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("epub")))));
        assert!(scan.folders.iter().any(|entry| matches!(
            entry.item,
            crate::grid_item::GridItem::ConvertibleArchive { .. }
        )));
        assert_eq!(scan.omitted.counts.ignored_epub, 1);

        harness
            .state_mut()
            .open_preferences_page(PreferencesPage::Cache);
        harness.run();
        pages::reset_epub_file_handling(
            &mut harness.state_mut().pref_state.as_mut().unwrap().settings,
        );
        harness.run();
        harness.get_by_label("  OK  ").click();
        harness.run();
        let restored = Settings::load();
        assert_eq!(restored.epub_file_handling, EpubFileHandling::Ask);
        assert_eq!(restored.archive_file_handling, ArchiveFileHandling::Convert);
        let scan =
            crate::app::folder_scan::scan_directory_with_settings(&folder, &restored).unwrap();
        assert!(scan.folders.iter().any(|entry| matches!(&entry.item, crate::grid_item::GridItem::PdfFile(path) if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("epub")))));
    }

    #[test]
    fn ignoring_open_epub_on_preferences_ok_does_not_select_same_named_item_in_next_book() {
        use crate::grid_item::GridItem;
        use crate::settings::EpubFileHandling;
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        let epub = app.tmp.path().join("open-book.epub");
        std::fs::write(&epub, b"book").unwrap();
        app.current_folder = Some(epub.clone());
        app.address = epub.to_string_lossy().into_owned();
        app.items = vec![
            GridItem::PdfPage {
                pdf_path: epub.clone(),
                page_num: 0,
                content_type: None,
            },
            GridItem::PdfPage {
                pdf_path: epub.clone(),
                page_num: 2,
                content_type: None,
            },
        ];
        app.visible_indices = vec![0, 1];
        app.selected = Some(1);
        app.open_preferences_page(PreferencesPage::Cache);

        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        harness.run();
        harness
            .state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .epub_file_handling = EpubFileHandling::Ignore;
        harness.run();
        harness.get_by_label("  OK  ").click();
        harness.run();

        assert_eq!(
            harness.state().settings.epub_file_handling,
            EpubFileHandling::Ignore
        );
        assert_eq!(
            harness.state().current_folder.as_deref(),
            Some(epub.as_path())
        );
        assert_eq!(harness.state().selected, Some(1));
        assert_eq!(harness.state().select_after_load, None);

        let next_book = harness.state().tmp.path().join("next-book");
        std::fs::create_dir_all(next_book.join("A")).unwrap();
        std::fs::create_dir_all(next_book.join("Page 3")).unwrap();
        harness
            .state_mut()
            .load_folder_and_finish_for_test(next_book);
        let same_name = harness
            .state()
            .items
            .iter()
            .position(|item| item.name() == "Page 3")
            .unwrap();
        assert_ne!(harness.state().selected, Some(same_name));
    }

    #[test]
    fn archive_and_epub_handling_ok_use_same_history_reload_timing() {
        use crate::reading_history_db::{ReadingHistoryEntry, ReadingHistoryKind};
        use crate::settings::{ArchiveFileHandling, EpubFileHandling};
        use egui_kittest::kittest::Queryable;

        let apply = |change_epub: bool| {
            let mut app = crate::app::setup_app_for_test();
            app.settings
                .set_archive_file_handling(ArchiveFileHandling::Ask);
            app.settings.epub_file_handling = EpubFileHandling::Ask;
            app.reading_history_db = None;
            app.folder_thumb_pin_db = None;
            app.items_are_reading_history_view = true;
            app.current_folder = Some(crate::app::reading_history_synthetic_path());
            for name in ["book.epub", "book.pdf"] {
                let path = app.tmp.path().join(name);
                let entry = ReadingHistoryEntry::new(
                    path.clone(),
                    ReadingHistoryKind::Pdf,
                    None,
                    name.into(),
                    None,
                    None,
                );
                app.reading_history_rows.insert(entry.key.clone(), entry);
                app.items.push(crate::grid_item::GridItem::PdfFile(path));
            }
            app.rebuild_visible_indices();
            assert_eq!(app.visible_indices, vec![0, 1]);

            app.open_preferences_page(PreferencesPage::Cache);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1100.0, 850.0))
                .build_ui_state(
                    |root_ui, app| {
                        let ctx = &root_ui.ctx().clone();
                        app.show_preferences_dialog(ctx)
                    },
                    app,
                );
            harness.run();
            let settings = &mut harness.state_mut().pref_state.as_mut().unwrap().settings;
            if change_epub {
                settings.epub_file_handling = EpubFileHandling::Ignore;
            } else {
                settings.set_archive_file_handling(ArchiveFileHandling::Ignore);
            }
            harness.run();
            harness.get_by_label("  OK  ").click();
            harness.run();
            (
                harness.state().visible_indices.clone(),
                harness.state().items.len(),
                harness.state().reading_history_rows.len(),
                harness.state().items_are_reading_history_view,
            )
        };

        let archive = apply(false);
        let epub = apply(true);
        assert_eq!(archive, epub);
        assert_eq!(archive.0, vec![0, 1]);
        assert_eq!(archive.2, 2);
    }

    #[test]
    fn epub_handling_cache_page_radio_and_reset_edit_only_epub_setting() {
        use egui_kittest::kittest::Queryable;

        let mut state = preferences_state_for_test(&crate::settings::Settings::default());
        state
            .settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ignore);
        state.selected = PreferencesPage::Cache;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(760.0, 950.0))
            .build_ui_state(
                |root_ui, state| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .show(ui, |ui| {
                                pages::page_cache(ui, state);
                            });
                    });
                },
                state,
            );
        harness.run();
        harness.get_by_label("確認せず変換する").scroll_to_me();
        harness.run();
        harness.get_by_label("確認せず変換する").click();
        harness.run();
        assert_eq!(
            harness.state().settings.epub_file_handling,
            crate::settings::EpubFileHandling::Convert
        );
        assert_eq!(
            harness.state().settings.archive_file_handling,
            crate::settings::ArchiveFileHandling::Ignore
        );
        harness.get_by_label("既定値に戻す").scroll_to_me();
        harness.run();
        harness.get_by_label("既定値に戻す").click();
        harness.run();
        assert_eq!(
            harness.state().settings.epub_file_handling,
            crate::settings::EpubFileHandling::Ask
        );
        assert_eq!(
            harness.state().settings.archive_file_handling,
            crate::settings::ArchiveFileHandling::Ignore
        );
    }

    #[test]
    fn preferences_snapshot_and_close_prompt_compare_standard_values() {
        use crate::settings::{FavoriteViewState, Settings};

        let common = preference_view_state_variant(0);
        let favorite = preference_view_state_variant(1);
        let mut live = Settings::default();
        common.apply_to_settings(&mut live);
        live.apply_favorite_view_overlay(uuid::Uuid::new_v4(), &favorite);

        let state = PreferencesState::from_settings(
            &live,
            crate::external_tool::LaunchTarget::None,
            None,
            disabled_trt_worker_snapshot(),
            false,
            0,
            0,
            0,
        );
        assert!(state.favorite_view_state_active);
        assert_eq!(FavoriteViewState::from_settings(&state.settings), common);

        let mut unchanged = state.settings.clone();
        let mut unchanged_live = live.clone();
        prepare_preferences_settings_for_commit(&mut unchanged, &mut unchanged_live);
        assert!(settings_equal_for_close_prompt(&unchanged, &live));

        let mut changed = state.settings;
        preference_view_state_variant(2).apply_to_settings(&mut changed);
        let mut changed_live = live.clone();
        prepare_preferences_settings_for_commit(&mut changed, &mut changed_live);
        assert!(!settings_equal_for_close_prompt(&changed, &live));
    }

    #[test]
    fn hq_preferences_labels_refresh_while_open_without_changing_the_draft() {
        use crate::hq_model_addon::{Admission, InstalledModels, Source, StartupCheck};
        use crate::settings::AiFeatureMode;
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        app.settings.ai_feature_mode = AiFeatureMode::Light;
        app.open_preferences_request(PreferencesOpenRequest {
            page: PreferencesPage::General,
            anchor: Some("general/ai-processing"),
        });
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 1000.0))
            .build_ui_state(
                |root_ui, app| app.show_preferences_dialog(&root_ui.ctx().clone()),
                app,
            );
        for check in [
            StartupCheck::Missing,
            StartupCheck::Incomplete("injected verification failure".into()),
            StartupCheck::Available(InstalledModels {
                source: Source::Local,
                root: "unused".into(),
            }),
            StartupCheck::Available(InstalledModels {
                source: Source::Downloaded,
                root: "unused".into(),
            }),
        ] {
            let admission = check.admission();
            harness.state_mut().install_hq_startup(&check, None);
            harness.run_steps(2);
            let state = harness.state().pref_state.as_ref().unwrap();
            assert_eq!(state.hq_admission, admission);
            assert_eq!(state.settings.ai_feature_mode, AiFeatureMode::Light);
            assert_eq!(
                harness.state().settings.ai_feature_mode,
                AiFeatureMode::Light
            );
            for &mode in AiFeatureMode::all() {
                harness.get_by_label(&crate::hq_model_addon::mode_choice_label(mode, admission));
            }
        }
        assert_eq!(
            harness.state().pref_state.as_ref().unwrap().hq_admission,
            Admission::Downloaded,
        );
    }

    #[test]
    fn clipboard_capture_picker_result_on_another_page_is_polled_before_ok_commit() {
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        app.open_preferences_page(PreferencesPage::ClipboardCapture);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 850.0))
            .build_ui_state(
                |root_ui, app| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_preferences_dialog(ctx)
                },
                app,
            );
        // Opening requests the page; the first dialog frame creates its draft.
        harness.run();
        let (tx, rx) = mpsc::channel();
        let state = harness.state_mut().pref_state.as_mut().unwrap();
        assert_eq!(state.selected, PreferencesPage::ClipboardCapture);
        state.clipboard_capture_folder_task = Some(rx);
        state.selected = PreferencesPage::Cache;
        harness.run();
        let state = harness.state().pref_state.as_ref().unwrap();
        assert_eq!(state.selected, PreferencesPage::Cache);
        assert!(!state.clipboard_capture_folder_apply_ready());
        assert_eq!(state.settings.clipboard_capture_output_dir, None);

        // A click while the picker owns the draft cannot close or commit it.
        harness.get_by_label("  OK  ").click();
        harness.run();
        assert!(harness.state().show_preferences);
        assert!(harness.state().pref_state.is_some());

        let selected = harness.state().tmp.path().join("clipboard-picker-result");
        tx.send(Ok(ClipboardCaptureFolderResult::Selected(Some(
            selected.clone(),
        ))))
        .unwrap();
        harness.run();
        let state = harness.state().pref_state.as_ref().unwrap();
        assert_eq!(state.selected, PreferencesPage::Cache);
        assert!(state.clipboard_capture_folder_apply_ready());
        assert_eq!(
            state.settings.clipboard_capture_output_dir,
            Some(selected.clone())
        );
        assert_eq!(
            state.clipboard_capture_output_dir_input,
            selected.display().to_string()
        );
        harness.get_by_label("  OK  ").click();
        harness.run();
        assert!(!harness.state().show_preferences);
        assert_eq!(
            harness.state().settings.clipboard_capture_output_dir,
            Some(selected)
        );
    }
    #[test]
    fn clipboard_capture_picker_cancel_error_and_disconnect_release_apply_gate() {
        for result in [
            Some(Ok(ClipboardCaptureFolderResult::Selected(None))),
            Some(Err("選択失敗".to_owned())),
            None,
        ] {
            let mut state = preferences_state_for_test(&Settings::default());
            let original = PathBuf::from("C:/original-clipboard-output");
            state.settings.clipboard_capture_output_dir = Some(original.clone());
            state.clipboard_capture_output_dir_input = original.display().to_string();
            state.selected = PreferencesPage::Cache;
            let (tx, rx) = mpsc::channel();
            state.clipboard_capture_folder_task = Some(rx);
            if let Some(result) = result {
                tx.send(result).unwrap();
            }
            drop(tx);
            state.poll_clipboard_capture_folder_task();
            assert!(state.clipboard_capture_folder_apply_ready());
            assert_eq!(
                state.settings.clipboard_capture_output_dir,
                Some(original.clone())
            );
            assert_eq!(
                state.clipboard_capture_output_dir_input,
                original.display().to_string()
            );
        }
    }
}
#[cfg(test)]
#[path = "preferences/spread_step_tests.rs"]
mod spread_step_tests;

#[cfg(test)]
#[path = "preferences/addon_confirmation_test_support.rs"]
pub(crate) mod addon_confirmation_test_support;

#[cfg(test)]
#[path = "preferences/child_confirmation_tests.rs"]
mod child_confirmation_tests;

fn draw_preferences_footer(
    ui: &mut egui::Ui,
    state: &PreferencesState,
    collection_reorder_open: bool,
    transfer_dialog_open: bool,
) -> (bool, bool) {
    let font_ready = state.ui_font_apply_ready();
    let lut_ready = state.creative_lut_import_rx.is_none();
    let clipboard_folder_ready = state.clipboard_capture_folder_apply_ready();
    let organize_validation = crate::settings::validate_file_organize_destinations(
        &state.settings.file_organize_destinations,
    );
    let valid_name_colors = state.settings.details_name_colors.valid_standard_custom();
    let hex_ready = name_colors::hex_input_ready(ui.ctx());
    let mut apply = false;
    let mut cancel = false;
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let ok = ui.add_enabled(
            font_ready
                && lut_ready
                && clipboard_folder_ready
                && organize_validation.is_ok()
                && !collection_reorder_open
                && valid_name_colors
                && hex_ready,
            egui::Button::new("  OK  "),
        );
        #[cfg(test)]
        if !ui.is_sizing_pass() {
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    egui::Id::unique("preferences_footer_ok_enabled"),
                    ok.enabled(),
                )
            });
        }
        #[cfg(all(windows, feature = "test-script"))]
        if !ui.is_sizing_pass() {
            crate::test_script::register_clickable_widget("OK", &ok);
        }
        if ok.clicked() {
            apply = true;
            // (note: 「TRT 全エンジンビルド」ボタンのフラグは下のブロックで処理する)
        }
        if ui
            .add_enabled(!transfer_dialog_open, egui::Button::new("キャンセル"))
            .clicked()
        {
            cancel = true;
        }
        if transfer_dialog_open {
            ui.small("設定ファイルのダイアログを閉じると操作できます。");
        } else if !font_ready {
            ui.small("フォントの準備完了後に適用できます。");
        } else if !lut_ready {
            ui.small("LUTのコピー完了後に適用できます。");
        } else if !clipboard_folder_ready {
            ui.small("保存先フォルダの操作完了後に適用できます。");
        } else if let Err(error) = &organize_validation {
            ui.colored_label(ui.visuals().error_fg_color, error);
        } else if !hex_ready {
            ui.colored_label(
                ui.visuals().error_fg_color,
                "色: HEX は6桁で指定してください",
            );
        } else if !valid_name_colors {
            ui.colored_label(
                ui.visuals().error_fg_color,
                "名前色: 通常行は3:1以上の色を指定してください",
            );
        }
    });
    (apply, cancel)
}

fn draw_operation_customize_footer(
    ui: &mut egui::Ui,
    state: &PreferencesState,
) -> (bool, bool, bool) {
    let capture_waiting = state.operation_edit.capturing();
    let message = if capture_waiting {
        Some("キー入力待ち中です。Esc で入力待ちだけをキャンセルできます。".to_owned())
    } else if let Some(error) = &state.command_edit_error {
        let losses = error
            .lines()
            .filter(|s| s.ends_with("はキーが無くなります"))
            .count();
        if losses > 0 {
            Some(format!("{} 件の操作のキーが無くなります", losses))
        } else if !state.operation_edit.key_open() {
            Some("キーの変更について本文の通知を確認してください".to_owned())
        } else {
            None
        }
    } else if !state.operation_edit.key_open() {
        state.command_edit_notice.clone()
    } else {
        None
    };
    #[cfg(test)]
    if !ui.is_sizing_pass() {
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("operation_footer_capture_waiting"),
                capture_waiting,
            )
        });
    }
    let mut apply = false;
    let mut cancel = false;
    let mut reset = false;
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if operation_customize::apply_button(ui, state).clicked() {
            apply = true;
        }
        if ui.button("キャンセル").clicked() {
            cancel = true;
        }
        reset = ui
            .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let reset = operation_customize::footer(ui, state);
                let size = egui::vec2(ui.available_width().max(0.0), ui.spacing().interact_size.y);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                if let Some(message) = message.as_deref().filter(|_| rect.width() > 0.0) {
                    let response = ui.put(rect, egui::Label::new(message).truncate());
                    crate::ui_helpers::set_accessibility_label_with(&response, || {
                        message.to_owned()
                    });
                    response.on_hover_text(message);
                }
                reset
            })
            .inner;
    });
    (apply, cancel, reset)
}

#[cfg(test)]
#[path = "preferences/footer_state_tests.rs"]
mod footer_state_tests;
