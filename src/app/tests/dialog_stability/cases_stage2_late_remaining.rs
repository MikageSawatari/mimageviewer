//! Fixed confirmations and navigation snapshots.
use super::cases_stage2_late::{case, phase};
use super::*;
use egui::accesskit::Role;

pub(super) fn cases() -> Vec<Case> {
    let mut epub = case(
        "epub_convert",
        "次回から表示しない",
        || egui::Id::unique("epub_convert_dialog"),
        |app, ctx| {
            app.epub_convert = Some(
                crate::ui_dialogs::epub_convert::EpubConvertState::dialog_stability_confirm(
                    app, ctx,
                ),
            )
        },
        vec![
            // epub_convert.rs:928: changes the confirmation draft; no conversion, saving or retry is submitted.
            Choice::click(Role::CheckBox, "次回から表示しない"),
        ],
    );
    epub.phases = vec![
        phase(
            "converting",
            "変換を準備しています...",
            |app, _| {
                app.epub_convert.as_mut().unwrap().phase =
                    crate::ui_dialogs::epub_convert::EpubConvertPhase::Converting(None)
            },
            vec![Anchor::Footer(Role::Button, "キャンセル")],
        ),
        phase(
            "saving",
            "PDF の保存を準備しています...",
            |app, _| {
                app.epub_convert.as_mut().unwrap().phase =
                    crate::ui_dialogs::epub_convert::EpubConvertPhase::Saving(None)
            },
            vec![Anchor::Footer(Role::Button, "キャンセル")],
        ),
        phase(
            "error",
            "固定の変換エラー",
            |app, _| {
                app.epub_convert.as_mut().unwrap().phase =
                    crate::ui_dialogs::epub_convert::EpubConvertPhase::Error(
                        "固定の変換エラー".into(),
                    )
            },
            vec![Anchor::None(
                "Error replaces the cancellation row with Retry and Close",
            )],
        ),
    ];
    let mut additional = Vec::new();
    for (name, kind, marker, area) in [
        (
            "edit_bundle_bulk_paste_confirm",
            0,
            "上書きして貼り付け",
            "edit_bundle_bulk_paste_confirm",
        ),
        (
            "edit_bundle_bulk_waiting",
            1,
            "補正レイヤーの保存完了を待っています…",
            "edit_bundle_local_adjust_fence",
        ),
        (
            "edit_bundle_bulk_running",
            2,
            "「固定のコピー元」の編集内容を貼り付けています…",
            "edit_bundle_bulk_progress",
        ),
    ] {
        let open: fn(&mut App, &egui::Context) = match kind {
            0 => |app, ctx| {
                app.edit_bundle_bulk_pending = Some(Box::new(
                    crate::edit_bundle_bulk::BulkPageEditPending::dialog_stability_other(ctx, 0),
                ))
            },
            1 => |app, ctx| {
                app.edit_bundle_bulk_pending = Some(Box::new(
                    crate::edit_bundle_bulk::BulkPageEditPending::dialog_stability_other(ctx, 1),
                ))
            },
            _ => |app, ctx| {
                app.edit_bundle_bulk_pending = Some(Box::new(
                    crate::edit_bundle_bulk::BulkPageEditPending::dialog_stability_other(ctx, 2),
                ))
            },
        };
        let area: fn() -> egui::Id = match area {
            "edit_bundle_bulk_paste_confirm" => {
                || egui::Id::unique("edit_bundle_bulk_paste_confirm")
            }
            "edit_bundle_local_adjust_fence" => {
                || egui::Id::unique("edit_bundle_local_adjust_fence")
            }
            _ => || egui::Id::unique("edit_bundle_bulk_progress"),
        };
        let mut c = case(
            name,
            marker,
            area,
            open,
            if kind == 0 {
                vec![
                    // edit_bundle_bulk.rs::show_bulk_page_edit_dialog: confirmation submits real editing work and is never pressed.
                    Choice::skip(
                        Role::Button,
                        "上書きして貼り付け",
                        "Would submit the bulk edit worker",
                    ),
                ]
            } else {
                vec![]
            },
        );
        c.reason = Some("edit_bundle_bulk_pending");
        additional.push(c);
    }
    let mut out = vec![
        epub,
        case(
            "delete_confirm",
            "検証対象を削除しますか？",
            || egui::Id::unique("delete_confirm_modal"),
            |app, _| {
                app.settings.skip_recycle_bin_delete_confirmation = false;
                let item = GridItem::Image(crate::data_dir::get().join("dialog-delete.png"));
                app.delete_targets = vec![
                    crate::ui_dialogs::context_menu::DeleteTarget::from_grid_item(&item).unwrap(),
                ];
                // Bypass classification entirely; neither deletion nor filesystem type lookup is called.
                app.delete_confirm_stage = Some(
                    crate::ui_dialogs::context_menu::DeleteConfirmStage::ask_with_label_for_test(
                        "検証対象を削除しますか？".into(),
                    ),
                );
                app.show_delete_confirm = true;
            },
            vec![],
        ),
        case(
            "edit_bundle_bulk_pending",
            "この操作は元に戻せません。★とタグは変更しません。",
            || egui::Id::unique("edit_bundle_bulk_reset_confirm"),
            |app, _| {
                app.edit_bundle_bulk_pending = Some(Box::new(
                    crate::edit_bundle_bulk::BulkPageEditPending::dialog_stability_reset(),
                ))
            },
            [
                "補正 1 件",
                "消しゴム 1 件",
                "モザイク 1 件",
                "補正レイヤー 1 件",
                "注釈 1 件",
                "切り取り 1 件",
                "回転 1 件",
            ]
            .into_iter()
            .map(|text| {
                // edit_bundle_bulk.rs:1369..1407/1591: changes only reset-kind draft flags; Reset never executes.
                Choice::click(Role::CheckBox, text)
            })
            .collect(),
        ),
        case(
            "smart_folder_pending",
            "スマートフォルダを走査中...",
            || egui::Id::unique("smart_folder_progress_modal"),
            |app, ctx| app.dialog_stability_smart(ctx, 0),
            vec![],
        ),
        case(
            "smart_folder_prepare_pending",
            "スマートフォルダを走査中...",
            || egui::Id::unique("smart_folder_progress_modal"),
            |app, ctx| app.dialog_stability_smart(ctx, 1),
            vec![],
        ),
        case(
            "smart_folder_confirm_pending",
            "スマートフォルダを表示",
            || egui::Id::unique("smart_folder_large_confirm"),
            |app, ctx| app.dialog_stability_smart(ctx, 2),
            vec![],
        ),
        case(
            "smart_folder_transition",
            "スマートフォルダを走査中...",
            || egui::Id::unique("smart_folder_transition_progress_modal"),
            |app, ctx| app.dialog_stability_smart(ctx, 3),
            vec![],
        ),
    ];
    let mut confirm = case(
        "smart_folder_transition_confirm",
        "スマートフォルダを表示",
        || egui::Id::unique("smart_folder_transition_large_confirm"),
        |app, ctx| app.dialog_stability_smart(ctx, 4),
        vec![],
    );
    confirm.reason = Some("smart_folder_transition");
    out.push(confirm);
    let mut measuring = case(
        "delete_confirm_measuring",
        "大きさを確認しています…",
        || egui::Id::unique("delete_confirm_modal"),
        |app, _| {
            // No measurement thread, Shell or filesystem query; the result never arrives.
            let item = GridItem::Image(crate::data_dir::get().join("dialog-delete.png"));
            app.delete_targets =
                vec![crate::ui_dialogs::context_menu::DeleteTarget::from_grid_item(&item).unwrap()];
            app.delete_confirm_stage =
                Some(crate::ui_dialogs::context_menu::DeleteConfirmStage::measuring_for_test());
            app.show_delete_confirm = true;
        },
        vec![],
    );
    measuring.reason = Some("delete_confirm");
    out.push(measuring);
    let mut many = case(
        "delete_confirm_many",
        "削除の確認",
        || egui::Id::unique("delete_confirm_modal"),
        delete_many::open,
        vec![
            Choice::skip(
                Role::Button,
                "削除[Y]",
                "Starts Shell deletion; wheel-only fixture never confirms",
            ),
            Choice::skip(
                Role::Button,
                "キャンセル[N]",
                "Keep the confirmation visible throughout the wheel sequence",
            ),
        ],
    );
    many.reason = Some("delete_confirm");
    many.before_frame = Some(|app, _| delete_many::safe(app));
    many.exercise = Some(delete_many::exercise);
    let mut long = many.clone();
    long.name = "delete_confirm_many_long";
    long.origin = long.name;
    long.opening_group = long.name;
    long.open = delete_many::open_long;
    let mut fresh = many.clone();
    fresh.name = "delete_confirm_many_fresh";
    fresh.origin = fresh.name;
    fresh.opening_group = fresh.name;
    out.push(many);
    out.push(long);
    out.push(fresh);
    out.extend(additional);
    out.extend(super::cases_stage2_late_export::cases());
    out
}
pub(super) const COVERAGE: &[(&str, &[&str])] = &[
    ("epub_convert", &["epub_convert"]),
    (
        "delete_confirm",
        &[
            "delete_confirm",
            "delete_confirm_measuring",
            "delete_confirm_many",
            "delete_confirm_many_long",
            "delete_confirm_many_fresh",
        ],
    ),
    (
        "edit_bundle_bulk_pending",
        &[
            "edit_bundle_bulk_pending",
            "edit_bundle_bulk_paste_confirm",
            "edit_bundle_bulk_waiting",
            "edit_bundle_bulk_running",
        ],
    ),
    ("smart_folder_pending", &["smart_folder_pending"]),
    (
        "smart_folder_prepare_pending",
        &["smart_folder_prepare_pending"],
    ),
    (
        "smart_folder_confirm_pending",
        &["smart_folder_confirm_pending"],
    ),
    (
        "smart_folder_transition",
        &["smart_folder_transition", "smart_folder_transition_confirm"],
    ),
];
pub(super) const UNAVAILABLE: &[(&str, &str)] = &[];
macro_rules! tests { ($($name:ident),* $(,)?) => { $(#[test] fn $name() { super::run(stringify!($name).strip_prefix("dialog_stability_").unwrap()); })* }; }
tests! { dialog_stability_epub_convert, dialog_stability_delete_confirm, dialog_stability_delete_confirm_measuring, dialog_stability_delete_confirm_many, dialog_stability_delete_confirm_many_long, dialog_stability_delete_confirm_many_fresh, dialog_stability_edit_bundle_bulk_pending,
dialog_stability_edit_bundle_bulk_paste_confirm, dialog_stability_edit_bundle_bulk_waiting, dialog_stability_edit_bundle_bulk_running,
dialog_stability_smart_folder_pending, dialog_stability_smart_folder_prepare_pending,
dialog_stability_smart_folder_confirm_pending, dialog_stability_smart_folder_transition, dialog_stability_smart_folder_transition_confirm }
