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
    let declarations = result.clone();
    for name in [
        "operation_customize_width_tabs",
        "operation_customize_width_commands",
        "operation_customize_width_candidates",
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
        for prefix in if name.ends_with("tabs") {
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
        } {
            case.row_families.push(RowFamily {
                role: Role::Button,
                prefix,
                reason: "Repeated rows are observed during the tab/search sequence",
            });
        }
        result.push(case);
    }
    result
}
#[test]
fn dialog_stability_operation_customize_width_tabs() {
    super::super::run("operation_customize_width_tabs");
}
#[test]
fn dialog_stability_operation_customize_width_commands() {
    super::super::run("operation_customize_width_commands");
}
#[test]
fn dialog_stability_operation_customize_width_candidates() {
    super::super::run("operation_customize_width_candidates");
}
#[test]
fn dialog_stability_operation_customize_discard() {
    super::super::run("operation_customize_discard");
}

macro_rules! tests { ($($test:ident => $name:literal),* $(,)?) => { $(#[test] fn $test() { super::super::run($name); })* }; }
tests! {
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
