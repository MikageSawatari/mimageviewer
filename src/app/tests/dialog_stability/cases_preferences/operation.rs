//! Real App frames of the operation editor and its child windows.
use super::*;
use crate::ui_dialogs::preferences::{OperationCustomizeTab, operation_customize};
mod by_input;
mod by_operation;
mod checks;
mod settings_and_recorder;
fn state(app: &mut App) -> &mut PreferencesState {
    app.operation_customize_state.as_mut().unwrap()
}
fn open_snapshot(app: &mut App, scene: &str) {
    app.operation_customize_state = Some(Box::new(
        operation_customize::snapshots::OperationCustomizeSnapshot::new(scene).into_state(),
    ));
    app.show_operation_customize = true;
}
fn init(app: &mut App, tab: OperationCustomizeTab) {
    let mut draft = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    draft.operation_tab = tab;
    app.operation_customize_state = Some(Box::new(draft));
    app.show_operation_customize = true;
}
fn base(name: &'static str, tab: OperationCustomizeTab) -> Case {
    let open: fn(&mut App, &egui::Context) = match tab {
        OperationCustomizeTab::Commands => |app, _| init(app, OperationCustomizeTab::Commands),
        OperationCustomizeTab::Input => |app, _| init(app, OperationCustomizeTab::Input),
        OperationCustomizeTab::Settings => |app, _| init(app, OperationCustomizeTab::Settings),
    };
    let mut case = make(
        name,
        "operation_customize",
        || egui::Id::unique("operation_customize_dialog_v2"),
        "操作カスタマイズ",
        open,
    );
    for family in crate::keymap::OPERATION_FAMILIES {
        case.row_families.push(RowFamily {
            may_be_absent: true,
            role: Role::Button,
            prefix: family.title,
            reason: "Numbered families are required and toggled in family_toggle",
        });
    }
    for (role, prefix) in [
        (Role::Button, "相手から外す: "),
        (Role::CheckBox, "追加先: "),
    ] {
        case.row_families.push(RowFamily {
            may_be_absent: true,
            role,
            prefix,
            reason: "Required in conflict or target_menu",
        });
    }
    for prefix in [
        "一覧 / 右ドラッグ: ",
        "画像・ページ一覧 / 右ドラッグ: ",
        "画像 / 右ドラッグ: ",
        "動画・音声 / 右ドラッグ: ",
        "編集画面 / 右ドラッグ: ",
    ] {
        case.row_families.push(RowFamily {
            may_be_absent: true,
            role: Role::Button,
            prefix,
            reason: "Required in right_drag_choices or right_drag_edit_choices",
        });
    }
    case.position_budget = Some((3, 3));
    case.ordered_choices = true;

    for text in [
        "操作から探す",
        "入力から決める",
        "動きの設定",
        "  OK  ",
        "キャンセル",
    ] {
        case.choices.push(Choice::skip(
            Role::Button,
            text,
            "Keep this measured draft and tab open; never apply settings",
        ));
    }
    case
}
fn anchors(extra: &[(Role, &'static str)]) -> Vec<Anchor> {
    let mut result = vec![
        Anchor::Widget(Role::Button, "  OK  "),
        Anchor::Widget(Role::Button, "キャンセル"),
    ];
    result.extend(extra.iter().map(|&(role, text)| Anchor::Widget(role, text)));
    result
}
fn discard(app: &mut App, _: &egui::Context) {
    app.operation_customize_state = Some(Box::new(PreferencesState::for_dialog_stability(
        &app.settings,
        PreferencesPage::General,
    )));
    app.show_operation_customize = true;
    app.show_operation_customize_discard_confirm = true;
}
pub(super) fn cases() -> Vec<Case> {
    let mut result = vec![make(
        "operation_customize_discard",
        "operation_customize",
        // preferences::draw_changes_confirm receives this explicit Modal ID from its owner.
        || egui::Id::unique("operation_customize_discard_changes_confirm"),
        "操作カスタマイズの変更を破棄しますか？",
        discard,
    )];
    result.extend(by_operation::cases());
    result.extend(by_input::cases());
    result.extend(settings_and_recorder::cases());
    for name in [
        "operation_customize_right_drag_choices",
        "operation_customize_right_drag_edit_choices",
        "operation_customize_right_drag_image_choices",
    ] {
        let mut case = by_input::right_drag_pane(name);
        case.open = if name.ends_with("image_choices") {
            |app, _| {
                open_snapshot(app, "ux_right_drag_choice");
                let s = state(app);
                s.assignment_screens = &[];
                s.operation_view.input_screen = Some(crate::keymap::OperationScreenId::Image);
            }
        } else if name.ends_with("edit_choices") {
            |app, _| {
                open_snapshot(app, "ux_right_drag_choice");
                let s = state(app);
                s.operation_view.input = operation_customize::model::Input::EditCommonProfiles;
            }
        } else {
            |app, _| open_snapshot(app, "ux_right_drag_choice")
        };
        for prefix in if name.ends_with("image_choices") {
            vec!["画像 / 右ドラッグ: "]
        } else if name.ends_with("edit_choices") {
            vec!["編集画面 / 右ドラッグ: "]
        } else {
            vec![
                "一覧 / 右ドラッグ: ",
                "画像・ページ一覧 / 右ドラッグ: ",
                "動画・音声 / 右ドラッグ: ",
            ]
        } {
            case.row_families
                .iter_mut()
                .find(|f| f.prefix == prefix)
                .unwrap()
                .may_be_absent = false;
            for mode in ["未使用", "ジェスチャ", "リング"] {
                let label = Box::leak(format!("{prefix}{mode}").into_boxed_str());
                case.choices.push(if prefix == "編集画面 / 右ドラッグ: " && mode == "リング" {
                    Choice::skip(Role::Button,label,"Editing has no ring; the disabled control is checked by ux_right_drag_edit_ring_is_disabled")
                } else { Choice::click(Role::Button,label) });
            }
        }
        result.push(case);
    }
    let declarations = result.clone();
    for name in [
        "operation_customize_width_tabs",
        "operation_customize_width_commands",
        "operation_customize_width_candidates",
        "operation_customize_width_fresh",
        "operation_customize_width_narrow",
    ] {
        let mut case = base(name, OperationCustomizeTab::Commands);
        case.open = if name.ends_with("candidates") {
            |app, _| {
                init(app, OperationCustomizeTab::Input);
                checks::compact_candidates(app);
            }
        } else {
            |app, _| {
                init(app, OperationCustomizeTab::Commands);
                checks::compact_candidates(app);
            }
        };
        if name.ends_with("fresh") {
            case.open = |app, _| init(app, OperationCustomizeTab::Commands);
        }
        case.position_budget = Some((1, 3));
        case.exercise = Some(checks::width);
        for source in &declarations {
            for choice in &source.choices {
                if !case.choices.iter().any(|c| c.name() == choice.name()) {
                    let mut choice = choice.clone();
                    choice.action = ChoiceAction::Skip(
                        "Sequence exercises tabs and searches; no unrelated setting is applied",
                    );
                    case.choices.push(choice);
                }
            }
        }
        for prefix in
            if name.ends_with("tabs") || name.ends_with("fresh") || name.ends_with("narrow") {
                vec![
                    "操作を選ぶ: ",
                    "入力を選ぶ: ",
                    "リングの方向を選ぶ: ",
                    "まとめて割り当てる: ",
                ]
            } else if name.ends_with("candidates") {
                vec![
                    "入力を選ぶ: ",
                    "リングの方向を選ぶ: ",
                    "まとめて割り当てる: ",
                ]
            } else {
                vec!["操作を選ぶ: "]
            }
        {
            case.row_families.push(RowFamily {
                may_be_absent: false,
                role: Role::Button,
                prefix,
                reason: "Repeated rows are observed during the tab/search sequence",
            });
        }
        if name.ends_with("narrow") {
            case.row_families
                .retain(|f| f.prefix.starts_with("操作") || f.prefix.starts_with("まとめ"));
        }
        result.push(case);
    }
    result
}
macro_rules! tests { ($($test:ident => $name:literal),* $(,)?) => { $(#[test] fn $test() { super::super::run($name); })* }; }
tests! {
    dialog_stability_operation_customize_right_drag_image_choices => "operation_customize_right_drag_image_choices",
    dialog_stability_operation_customize_right_drag_choices => "operation_customize_right_drag_choices",
    dialog_stability_operation_customize_right_drag_edit_choices => "operation_customize_right_drag_edit_choices",
    dialog_stability_operation_customize_discard => "operation_customize_discard",
    dialog_stability_operation_customize_width_tabs => "operation_customize_width_tabs",
    dialog_stability_operation_customize_width_tabs_small => "operation_customize_width_tabs_small",
    dialog_stability_operation_customize_width_tabs_125 => "operation_customize_width_tabs_125",
    dialog_stability_operation_customize_width_tabs_100 => "operation_customize_width_tabs_100",
    dialog_stability_operation_customize_width_tabs_110 => "operation_customize_width_tabs_110",
    dialog_stability_operation_customize_width_tabs_130 => "operation_customize_width_tabs_130",
    dialog_stability_operation_customize_width_tabs_150 => "operation_customize_width_tabs_150",
    dialog_stability_operation_customize_width_tabs_170 => "operation_customize_width_tabs_170",
    dialog_stability_operation_customize_width_tabs_200 => "operation_customize_width_tabs_200",
    dialog_stability_operation_customize_width_commands => "operation_customize_width_commands",
    dialog_stability_operation_customize_width_commands_small => "operation_customize_width_commands_small",
    dialog_stability_operation_customize_width_commands_125 => "operation_customize_width_commands_125",
    dialog_stability_operation_customize_width_commands_100 => "operation_customize_width_commands_100",
    dialog_stability_operation_customize_width_commands_170 => "operation_customize_width_commands_170",
    dialog_stability_operation_customize_width_commands_200 => "operation_customize_width_commands_200",
    dialog_stability_operation_customize_width_candidates => "operation_customize_width_candidates",
    dialog_stability_operation_customize_width_candidates_small => "operation_customize_width_candidates_small",
    dialog_stability_operation_customize_width_candidates_125 => "operation_customize_width_candidates_125",
    dialog_stability_operation_customize_width_candidates_100 => "operation_customize_width_candidates_100",
    dialog_stability_operation_customize_width_candidates_170 => "operation_customize_width_candidates_170",
    dialog_stability_operation_customize_width_candidates_200 => "operation_customize_width_candidates_200",
    dialog_stability_operation_customize_width_fresh => "operation_customize_width_fresh",
    dialog_stability_operation_customize_width_fresh_small => "operation_customize_width_fresh_small",
    dialog_stability_operation_customize_width_fresh_125 => "operation_customize_width_fresh_125",
    dialog_stability_operation_customize_width_fresh_110 => "operation_customize_width_fresh_110",
    dialog_stability_operation_customize_width_fresh_130 => "operation_customize_width_fresh_130",
    dialog_stability_operation_customize_width_fresh_150 => "operation_customize_width_fresh_150",
    dialog_stability_operation_customize_width_fresh_170 => "operation_customize_width_fresh_170",
    dialog_stability_operation_customize_width_fresh_200 => "operation_customize_width_fresh_200",
    dialog_stability_operation_customize_width_narrow => "operation_customize_width_narrow",
    dialog_stability_operation_customize_width_narrow_125 => "operation_customize_width_narrow_125",
    dialog_stability_operation_customize_width_narrow_130 => "operation_customize_width_narrow_130",

    dialog_stability_operation_customize_selected_ring => "operation_customize_selected_ring",
    dialog_stability_operation_customize_selected_ring_small => "operation_customize_selected_ring_small",
    dialog_stability_operation_customize_assignments_change => "operation_customize_assignments_change",
    dialog_stability_operation_customize_browse => "operation_customize_browse",
    dialog_stability_operation_customize_conflict => "operation_customize_conflict",
    dialog_stability_operation_customize_conflict_only => "operation_customize_conflict_only",
    dialog_stability_operation_customize_key_edit => "operation_customize_key_edit",
    dialog_stability_operation_customize_key_notice => "operation_customize_key_notice",
    dialog_stability_operation_customize_replace_confirm => "operation_customize_replace_confirm",
    dialog_stability_operation_customize_select_rows => "operation_customize_select_rows",
    dialog_stability_operation_customize_selected => "operation_customize_selected",
    dialog_stability_operation_customize_target_menu => "operation_customize_target_menu",
    dialog_stability_operation_customize_target_menu_small => "operation_customize_target_menu_small",
    dialog_stability_operation_customize_family_toggle => "operation_customize_family_toggle",
    dialog_stability_operation_customize_family_toggle_small => "operation_customize_family_toggle_small",

    dialog_stability_operation_customize_input_button => "operation_customize_input_button",
    dialog_stability_operation_customize_input_choose => "operation_customize_input_choose",
    dialog_stability_operation_customize_input_edit_common => "operation_customize_input_edit_common",
    dialog_stability_operation_customize_input_gamepad => "operation_customize_input_gamepad",
    dialog_stability_operation_customize_input_gesture => "operation_customize_input_gesture",
    dialog_stability_operation_customize_input_gestures => "operation_customize_input_gestures",
    dialog_stability_operation_customize_input_gestures_repeated => "operation_customize_input_gestures_repeated",
    dialog_stability_operation_customize_input_group_confirm => "operation_customize_input_group_confirm",
    dialog_stability_operation_customize_input_keyboard => "operation_customize_input_keyboard",
    dialog_stability_operation_customize_input_keyboard_candidates => "operation_customize_input_keyboard_candidates",
    dialog_stability_operation_customize_input_ring => "operation_customize_input_ring",
    dialog_stability_operation_customize_input_screens => "operation_customize_input_screens",
    dialog_stability_operation_customize_input_switch => "operation_customize_input_switch",
    dialog_stability_operation_customize_assignments_change_small => "operation_customize_assignments_change_small",
    dialog_stability_operation_customize_browse_small => "operation_customize_browse_small",
    dialog_stability_operation_customize_conflict_small => "operation_customize_conflict_small",
    dialog_stability_operation_customize_conflict_only_small => "operation_customize_conflict_only_small",
    dialog_stability_operation_customize_key_edit_small => "operation_customize_key_edit_small",
    dialog_stability_operation_customize_key_notice_small => "operation_customize_key_notice_small",
    dialog_stability_operation_customize_replace_confirm_small => "operation_customize_replace_confirm_small",
    dialog_stability_operation_customize_select_rows_small => "operation_customize_select_rows_small",
    dialog_stability_operation_customize_selected_small => "operation_customize_selected_small",
    dialog_stability_operation_customize_input_button_small => "operation_customize_input_button_small",
    dialog_stability_operation_customize_input_choose_small => "operation_customize_input_choose_small",
    dialog_stability_operation_customize_input_edit_common_small => "operation_customize_input_edit_common_small",
    dialog_stability_operation_customize_input_gamepad_small => "operation_customize_input_gamepad_small",
    dialog_stability_operation_customize_input_gesture_small => "operation_customize_input_gesture_small",
    dialog_stability_operation_customize_input_gestures_small => "operation_customize_input_gestures_small",
    dialog_stability_operation_customize_input_gestures_repeated_small => "operation_customize_input_gestures_repeated_small",
    dialog_stability_operation_customize_input_group_confirm_small => "operation_customize_input_group_confirm_small",
    dialog_stability_operation_customize_input_keyboard_small => "operation_customize_input_keyboard_small",
    dialog_stability_operation_customize_input_keyboard_candidates_small => "operation_customize_input_keyboard_candidates_small",
    dialog_stability_operation_customize_input_ring_small => "operation_customize_input_ring_small",
    dialog_stability_operation_customize_input_screens_small => "operation_customize_input_screens_small",
    dialog_stability_operation_customize_input_switch_small => "operation_customize_input_switch_small",
    dialog_stability_operation_customize_recorder_recorded_small => "operation_customize_recorder_recorded_small",
    dialog_stability_operation_customize_recorder_rerecord_small => "operation_customize_recorder_rerecord_small",
    dialog_stability_operation_customize_settings_small => "operation_customize_settings_small",
    dialog_stability_operation_customize_settings_reset_small => "operation_customize_settings_reset_small",
    dialog_stability_operation_customize_settings_right_drag_small => "operation_customize_settings_right_drag_small",
    dialog_stability_operation_customize_settings_share_blocked_small => "operation_customize_settings_share_blocked_small",
}
