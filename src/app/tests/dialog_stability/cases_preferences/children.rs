//! Child windows are assembled directly; destructive/closing actions are never clicked.
use super::*;
fn seed(app: &mut App) {
    preferences(app, PreferencesPage::General);
}
fn preferences_folder_background(app: &mut App, _: &egui::Context) {
    seed(app);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_confirmation("folder_background");
}
fn preferences_script_enable(app: &mut App, _: &egui::Context) {
    seed(app);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_confirmation("script_enable");
}
fn preferences_script_reset(app: &mut App, _: &egui::Context) {
    seed(app);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_confirmation("script_reset");
}
fn preferences_trt_delete(app: &mut App, _: &egui::Context) {
    seed(app);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_confirmation("trt_delete");
}
fn preferences_editing_delete(app: &mut App, _: &egui::Context) {
    seed(app);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_confirmation("editing_delete");
}
fn preferences_audio_clear(app: &mut App, _: &egui::Context) {
    seed(app);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_confirmation("audio_clear");
}
fn preferences_favorite_clear(app: &mut App, _: &egui::Context) {
    seed(app);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_confirmation("favorite_clear");
}
fn discard(app: &mut App, _: &egui::Context) {
    seed(app);
    app.show_preferences_discard_confirm = true;
}
fn hq(app: &mut App, ctx: &egui::Context) {
    seed(app);
    app.request_hq_model_setup(ctx);
}
fn settings_restore_list(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability("list"),
    );
    app.show_settings_restore = true;
}
fn settings_restore_operation_list(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability(
            "operation_list",
        ),
    );
    app.show_settings_restore = true;
}
fn settings_restore_restore_confirm(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability(
            "restore_confirm",
        ),
    );
    app.show_settings_restore = true;
}
fn settings_restore_reset_confirm(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability(
            "reset_confirm",
        ),
    );
    app.show_settings_restore = true;
}
fn settings_restore_recoverable(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability(
            "recoverable",
        ),
    );
    app.show_settings_restore = true;
}
fn settings_restore_terminal(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability("terminal"),
    );
    app.show_settings_restore = true;
}
fn settings_restore_operation_export(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability(
            "operation_export",
        ),
    );
    app.show_settings_restore = true;
}
fn settings_restore_operation_diff(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability(
            "operation_diff",
        ),
    );
    app.show_settings_restore = true;
}
fn settings_restore_operation_import(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability(
            "operation_import",
        ),
    );
    app.show_settings_restore = true;
}
fn settings_restore_operation_reset(app: &mut App, _: &egui::Context) {
    // settings_restore.rs:422 open entry scans settings backups; bypass it.
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability(
            "operation_reset",
        ),
    );
    app.show_settings_restore = true;
}
fn preferences_transfer_import(app: &mut App, _: &egui::Context) {
    app.show_settings_restore = true;
    app.settings_restore_state.preferences_transfer = Some(Box::new(
        crate::ui_dialogs::preferences::PreferencesTransferState::Explanation {
            action: crate::ui_dialogs::preferences::PreferencesTransferAction::Import,
            feedback: None,
        },
    ));
}
fn preferences_transfer_export(app: &mut App, _: &egui::Context) {
    app.show_settings_restore = true;
    app.settings_restore_state.preferences_transfer = Some(Box::new(
        crate::ui_dialogs::preferences::PreferencesTransferState::Explanation {
            action: crate::ui_dialogs::preferences::PreferencesTransferAction::Export,
            feedback: None,
        },
    ));
}
fn preferences_transfer_exported(app: &mut App, _: &egui::Context) {
    app.show_settings_restore = true;
    app.settings_restore_state.preferences_transfer = Some(Box::new(
        crate::ui_dialogs::preferences::PreferencesTransferState::Exported {
            item_count: 42,
            issues: vec![],
        },
    ));
}
fn family_running(app: &mut App, ctx: &egui::Context) {
    app.show_settings_restore = true;
    let release = app.settings_restore_state.dialog_stability_running();
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique("settings-family-inert-release"), release)
    });
}
#[test]
fn dialog_stability_settings_restore_family_running() {
    super::super::run("settings_restore_family_running");
}
fn restore_ok(app: &mut App, _: &egui::Context) {
    app.show_settings_restore = true;
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability(
            "restore_ok",
        ),
    );
}
fn reset_ok(app: &mut App, _: &egui::Context) {
    app.show_settings_restore = true;
    app.settings_restore_state = Box::new(
        crate::ui_dialogs::settings_restore::SettingsRestoreState::for_dialog_stability("reset_ok"),
    );
}
fn importing(app: &mut App, ctx: &egui::Context) {
    app.show_settings_restore = true;
    let sender = app.hold_preferences_transfer_for_test();
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("inert-preferences-import"), sender));
}
fn exporting(app: &mut App, ctx: &egui::Context) {
    app.show_settings_restore = true;
    let (sender, receiver) = std::sync::mpsc::channel();
    app.settings_restore_state.preferences_transfer = Some(Box::new(
        crate::ui_dialogs::preferences::PreferencesTransferState::Exporting(receiver),
    ));
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("inert-preferences-export"), sender));
}
fn export_complete(app: &mut App, _: &egui::Context) {
    // transfer.rs:138: same completion projection, without invoking the file worker.
    app.settings_restore_state.preferences_transfer = Some(Box::new(
        crate::ui_dialogs::preferences::PreferencesTransferState::Exported {
            item_count: 42,
            issues: Vec::new(),
        },
    ));
}
fn export_complete_ready(app: &App, snapshot: &probe::Snapshot) -> bool {
    matches!(app.settings_restore_state.preferences_transfer.as_deref(),
        Some(crate::ui_dialogs::preferences::PreferencesTransferState::Exported { item_count: 42, issues }) if issues.is_empty())
        && snapshot
            .widgets
            .iter()
            .any(|widget| widget.role == Role::Button && widget.text == "閉じる" && widget.enabled)
}
pub(super) fn cases() -> Vec<Case> {
    let mut result = Vec::new();
    result.push(make(
        "settings_restore_ok",
        "settings_restore",
        // settings_restore.rs::show_settings_restore_result_dialog passes this explicit startup-modal ID.
        || egui::Id::unique("settings_restore_result_modal"),
        "復元が完了しました",
        restore_ok,
    ));
    result.push(make(
        "settings_reset_ok",
        "settings_restore",
        // settings_restore.rs::show_settings_restore_result_dialog passes this explicit startup-modal ID.
        || egui::Id::unique("settings_restore_result_modal"),
        "リセットが完了しました",
        reset_ok,
    ));
    result.push(make(
        "preferences_transfer_importing",
        "settings_restore",
        // preferences/transfer.rs::show_preferences_transfer_dialog constructs Modal::new with this ID.
        || egui::Id::unique("preferences_transfer_dialog"),
        "環境設定の取り込み",
        importing,
    ));
    result.push(make(
        "preferences_transfer_exporting",
        "settings_restore",
        // preferences/transfer.rs::show_preferences_transfer_dialog constructs Modal::new with this ID.
        || egui::Id::unique("preferences_transfer_dialog"),
        "環境設定の書き出し",
        exporting,
    ));
    result.push(make(
        "settings_restore_family_running",
        "settings_restore",
        // settings_restore.rs::show_settings_family_running_dialog passes this explicit startup-modal ID.
        || egui::Id::unique("settings_family_operation_modal"),
        "設定ファイルを準備しています…",
        family_running,
    ));
    {
        let case = make(
            "preferences_folder_background",
            "preferences",
            // preferences.rs::draw_folder_background_confirm / pages.rs::draw_confirmations uses this explicit Modal/ModalWindow ID.
            || egui::Id::unique("folder_background_confirm"),
            "フォルダの背景色の確認",
            preferences_folder_background,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_script_enable",
            "preferences",
            // preferences/operation_script.rs::draw_confirmation constructs Modal::new with this ID.
            || egui::Id::unique("operation_script_confirmation"),
            "操作のスクリプトを使いますか？",
            preferences_script_enable,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_script_reset",
            "preferences",
            // preferences/operation_script.rs::draw_confirmation constructs Modal::new with this ID.
            || egui::Id::unique("operation_script_confirmation"),
            "スクリプトを既定に戻しますか？",
            preferences_script_reset,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_trt_delete",
            "preferences",
            // preferences.rs::draw_folder_background_confirm / pages.rs::draw_confirmations uses this explicit Modal/ModalWindow ID.
            || egui::Id::unique("preferences_trt_cache_delete_confirm_open"),
            "TensorRT パック削除の確認",
            preferences_trt_delete,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_editing_delete",
            "preferences",
            // preferences.rs::draw_folder_background_confirm / pages.rs::draw_confirmations uses this explicit Modal/ModalWindow ID.
            || egui::Id::unique("preferences_editing_addon_delete_confirm_open"),
            "編集用追加ファイル削除の確認",
            preferences_editing_delete,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_audio_clear",
            "preferences",
            // preferences.rs::draw_folder_background_confirm / pages.rs::draw_confirmations uses this explicit Modal/ModalWindow ID.
            || egui::Id::unique("preferences_audio_normalize_clear_confirm_open"),
            "音量ノーマライズ測定値のクリア",
            preferences_audio_clear,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_favorite_clear",
            "preferences",
            // preferences.rs::draw_folder_background_confirm / pages.rs::draw_confirmations uses this explicit Modal/ModalWindow ID.
            || egui::Id::unique("favorite_view_state_clear_confirm"),
            "お気に入りの表示状態をすべてクリアしますか？",
            preferences_favorite_clear,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_discard",
            "preferences",
            // preferences.rs::draw_discard_changes_confirm receives this explicit Modal ID from its owner.
            || egui::Id::unique("preferences_discard_changes_confirm"),
            "環境設定の変更を破棄しますか？",
            discard,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_hq_confirm",
            "preferences",
            // hq_model_addon.rs::draw_dialog explicitly sets .id("hq_model_dialog").
            || egui::Id::unique("hq_model_dialog"),
            "高画質モードの追加モデル",
            hq,
        );
        result.push(case);
    }
    {
        let mut case = make(
            "settings_restore_list",
            "settings_restore",
            || super::super::window("設定の復元"),
            "設定の復元",
            settings_restore_list,
        );
        // settings_restore.rs:1000 tabs change only in-memory UI state.
        case.choices.extend([
            Choice::click(Role::Button, "設定の復元"),
            Choice::click(Role::Button, "操作カスタマイズ"),
        ]);
        result.push(case);
    }
    {
        let mut case = make(
            "settings_restore_operation_list",
            "settings_restore",
            || super::super::window("設定の復元"),
            "操作カスタマイズ",
            settings_restore_operation_list,
        );
        // settings_restore.rs:1000 tabs change only in-memory UI state.
        case.choices.extend([
            Choice::click(Role::Button, "設定の復元"),
            Choice::click(Role::Button, "操作カスタマイズ"),
        ]);
        result.push(case);
    }
    {
        let case = make(
            "settings_restore_restore_confirm",
            "settings_restore",
            // settings_restore.rs uses ModalWindow::new with this explicit tuple ID.
            || egui::Id::unique(("settings_restore_confirm_window", "設定を復元")),
            "設定を復元",
            settings_restore_restore_confirm,
        );
        result.push(case);
    }
    {
        let case = make(
            "settings_restore_reset_confirm",
            "settings_restore",
            // settings_restore.rs uses ModalWindow::new with this explicit tuple ID.
            || egui::Id::unique(("settings_restore_confirm_window", "設定を完全リセット")),
            "設定を完全リセット",
            settings_restore_reset_confirm,
        );
        result.push(case);
    }
    {
        let case = make(
            "settings_restore_recoverable",
            "settings_restore",
            // settings_restore.rs::show_settings_restore_result_dialog passes this explicit startup-modal ID.
            || egui::Id::unique("settings_restore_result_modal"),
            "エラー",
            settings_restore_recoverable,
        );
        result.push(case);
    }
    {
        let case = make(
            "settings_restore_terminal",
            "settings_restore",
            // settings_restore.rs::show_settings_restore_result_dialog passes this explicit startup-modal ID.
            || egui::Id::unique("settings_restore_result_modal"),
            "致命的なエラー",
            settings_restore_terminal,
        );
        result.push(case);
    }
    {
        let case = make(
            "settings_restore_operation_export",
            "settings_restore",
            || {
                egui::Id::unique((
                    "settings_restore_operation_window",
                    "操作カスタマイズを書き出す",
                ))
            },
            "操作カスタマイズを書き出す",
            settings_restore_operation_export,
        );
        result.push(case);
    }
    {
        let mut case = make(
            "settings_restore_operation_diff",
            "settings_restore",
            || {
                egui::Id::unique((
                    "settings_restore_operation_window",
                    "操作カスタマイズの差分",
                ))
            },
            "操作カスタマイズの差分",
            settings_restore_operation_diff,
        );
        // settings_restore.rs:1265: cached comparisons; previous result is preseeded.
        case.choices.extend([
            Choice::click(Role::Button, "標準"),
            Choice::click(Role::Button, "前世代"),
        ]);
        case.choices.push(Choice::skip(
            Role::Button,
            "現在",
            "Current source comparison is deliberately disabled by settings_restore.rs:1269",
        ));
        result.push(case);
    }
    {
        let mut case = make(
            "settings_restore_operation_import",
            "settings_restore",
            || {
                egui::Id::unique((
                    "settings_restore_operation_window",
                    "操作カスタマイズを取り込む",
                ))
            },
            "操作カスタマイズを取り込む",
            settings_restore_operation_import,
        );
        // settings_restore.rs:1375: expands synthetic warnings, no file work.
        case.choices.push(Choice::click(
            Role::DisclosureTriangle,
            "読み込み時の注意: 1 件",
        ));
        result.push(case);
    }
    {
        let case = make(
            "settings_restore_operation_reset",
            "settings_restore",
            || {
                egui::Id::unique((
                    "settings_restore_operation_window",
                    "操作カスタマイズを初期値に戻す",
                ))
            },
            "操作カスタマイズを初期値に戻す",
            settings_restore_operation_reset,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_transfer_import",
            "settings_restore",
            // preferences/transfer.rs::show_preferences_transfer_dialog constructs Modal::new with this ID.
            || egui::Id::unique("preferences_transfer_dialog"),
            "環境設定の取り込み",
            preferences_transfer_import,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_transfer_export",
            "settings_restore",
            // preferences/transfer.rs::show_preferences_transfer_dialog constructs Modal::new with this ID.
            || egui::Id::unique("preferences_transfer_dialog"),
            "環境設定の書き出し",
            preferences_transfer_export,
        );
        result.push(case);
    }
    {
        let case = make(
            "preferences_transfer_exported",
            "settings_restore",
            // preferences/transfer.rs::show_preferences_transfer_dialog constructs Modal::new with this ID.
            || egui::Id::unique("preferences_transfer_dialog"),
            "環境設定の書き出し",
            preferences_transfer_exported,
        );
        result.push(case);
    }
    for case in &mut result {
        if case.name == "preferences_transfer_exporting" {
            case.phases.push(Phase {
                condition: Some(export_complete_ready),
                name: "export complete",
                marker: "42",
                apply: export_complete,
                // Busy has no action row; completion introduces Close. The modal's
                // own position must still remain fixed and is compared by the harness.
                anchors: vec![Anchor::None(
                    "Completion introduces the Close row; busy has no matching action",
                )],
                allow_width: None,
                exercise_choices: false,
                idle_frames: 60,
                expect_disabled: None,
                input: None,
                expect_visible: None,
                scroll_before: None,
                reveal: Vec::new(),
            });
        }
    }
    result
}
#[test]
fn dialog_stability_preferences_folder_background() {
    super::super::run("preferences_folder_background");
}
#[test]
fn dialog_stability_preferences_script_enable() {
    super::super::run("preferences_script_enable");
}
#[test]
fn dialog_stability_preferences_script_reset() {
    super::super::run("preferences_script_reset");
}
#[test]
fn dialog_stability_preferences_trt_delete() {
    super::super::run("preferences_trt_delete");
}
#[test]
fn dialog_stability_preferences_editing_delete() {
    super::super::run("preferences_editing_delete");
}
#[test]
fn dialog_stability_preferences_audio_clear() {
    super::super::run("preferences_audio_clear");
}
#[test]
fn dialog_stability_preferences_favorite_clear() {
    super::super::run("preferences_favorite_clear");
}
#[test]
fn dialog_stability_preferences_discard() {
    super::super::run("preferences_discard");
}
#[test]
fn dialog_stability_preferences_hq_confirm() {
    super::super::run("preferences_hq_confirm");
}
#[test]
fn dialog_stability_settings_restore_list() {
    super::super::run("settings_restore_list");
}
#[test]
fn dialog_stability_settings_restore_operation_list() {
    super::super::run("settings_restore_operation_list");
}
#[test]
fn dialog_stability_settings_restore_restore_confirm() {
    super::super::run("settings_restore_restore_confirm");
}
#[test]
fn dialog_stability_settings_restore_reset_confirm() {
    super::super::run("settings_restore_reset_confirm");
}
#[test]
fn dialog_stability_settings_restore_recoverable() {
    super::super::run("settings_restore_recoverable");
}
#[test]
fn dialog_stability_settings_restore_terminal() {
    super::super::run("settings_restore_terminal");
}
#[test]
fn dialog_stability_settings_restore_operation_export() {
    super::super::run("settings_restore_operation_export");
}
#[test]
fn dialog_stability_settings_restore_operation_diff() {
    super::super::run("settings_restore_operation_diff");
}
#[test]
fn dialog_stability_settings_restore_operation_import() {
    super::super::run("settings_restore_operation_import");
}
#[test]
fn dialog_stability_settings_restore_operation_reset() {
    super::super::run("settings_restore_operation_reset");
}
#[test]
fn dialog_stability_preferences_transfer_import() {
    super::super::run("preferences_transfer_import");
}
#[test]
fn dialog_stability_preferences_transfer_export() {
    super::super::run("preferences_transfer_export");
}
#[test]
fn dialog_stability_preferences_transfer_exported() {
    super::super::run("preferences_transfer_exported");
}

#[test]
fn dialog_stability_settings_restore_ok() {
    super::super::run("settings_restore_ok");
}

#[test]
fn dialog_stability_settings_reset_ok() {
    super::super::run("settings_reset_ok");
}

#[test]
fn dialog_stability_preferences_transfer_importing() {
    super::super::run("preferences_transfer_importing");
}

#[test]
fn dialog_stability_preferences_transfer_exporting() {
    super::super::run("preferences_transfer_exporting");
}
