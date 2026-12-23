//! Every case draws the complete production command inventory. Only the
//! Harness-owned idle/hover scroll interval is divided into 48 pieces; row
//! neighbors, content height and scroll endpoints remain those of the product.
use super::*;
const PARTS: usize = 48;
fn open(app: &mut App, overview: bool) {
    let mut state = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    state.operation_tab = if overview {
        OperationCustomizeTab::Commands
    } else {
        OperationCustomizeTab::Keyboard
    };
    app.operation_customize_state = Some(Box::new(state));
    app.show_operation_customize = true;
}
fn case(
    name: &'static str,
    overview: bool,
    part: usize,
    open: fn(&mut App, &egui::Context),
) -> Case {
    let base = if overview {
        "operation_customize_commands"
    } else {
        "operation_customize_keyboard"
    };
    // preferences.rs::show_operation_customize_dialog explicitly sets this .id().
    let mut case = make(
        base,
        "operation_customize",
        || egui::Id::unique("operation_customize_dialog_v2"),
        "操作カスタマイズ",
        open,
    );
    case.choices = operation::tabs();
    operation_controls::augment(&mut case);
    for choice in &mut case.choices {
        if matches!(
            choice.action,
            ChoiceAction::Click | ChoiceAction::ClickWitness(_) | ChoiceAction::Combo(_)
        ) {
            choice.action = ChoiceAction::Skip(
                "Selector is exercised in the original commands/keyboard case; this case owns an idle/hover scroll interval of the full list",
            );
        }
    }
    case.name = name;
    case.scroll_partition = Some((part, PARTS));
    case
}
macro_rules! row_cases {
    ($($open:ident, $test:ident, $name:literal, $overview:literal, $part:literal);* $(;)?) => {
        $(fn $open(app: &mut App, _: &egui::Context) { open(app, $overview); }
        #[test] fn $test() { super::super::run($name); })*
        pub(super) fn cases() -> Vec<Case> {
            let cases = vec![$(case($name, $overview, $part, $open)),*];
            assert_eq!(cases.len(), 2 * PARTS);
            cases
        }
    }
}
row_cases! {
    commands1, dialog_stability_operation_customize_commands_rows01, "operation_customize_commands_rows01", true, 0;
    commands2, dialog_stability_operation_customize_commands_rows02, "operation_customize_commands_rows02", true, 1;
    commands3, dialog_stability_operation_customize_commands_rows03, "operation_customize_commands_rows03", true, 2;
    commands4, dialog_stability_operation_customize_commands_rows04, "operation_customize_commands_rows04", true, 3;
    commands5, dialog_stability_operation_customize_commands_rows05, "operation_customize_commands_rows05", true, 4;
    commands6, dialog_stability_operation_customize_commands_rows06, "operation_customize_commands_rows06", true, 5;
    commands7, dialog_stability_operation_customize_commands_rows07, "operation_customize_commands_rows07", true, 6;
    commands8, dialog_stability_operation_customize_commands_rows08, "operation_customize_commands_rows08", true, 7;
    commands9, dialog_stability_operation_customize_commands_rows09, "operation_customize_commands_rows09", true, 8;
    commands10, dialog_stability_operation_customize_commands_rows10, "operation_customize_commands_rows10", true, 9;
    commands11, dialog_stability_operation_customize_commands_rows11, "operation_customize_commands_rows11", true, 10;
    commands12, dialog_stability_operation_customize_commands_rows12, "operation_customize_commands_rows12", true, 11;
    commands13, dialog_stability_operation_customize_commands_rows13, "operation_customize_commands_rows13", true, 12;
    commands14, dialog_stability_operation_customize_commands_rows14, "operation_customize_commands_rows14", true, 13;
    commands15, dialog_stability_operation_customize_commands_rows15, "operation_customize_commands_rows15", true, 14;
    commands16, dialog_stability_operation_customize_commands_rows16, "operation_customize_commands_rows16", true, 15;
    commands17, dialog_stability_operation_customize_commands_rows17, "operation_customize_commands_rows17", true, 16;
    commands18, dialog_stability_operation_customize_commands_rows18, "operation_customize_commands_rows18", true, 17;
    commands19, dialog_stability_operation_customize_commands_rows19, "operation_customize_commands_rows19", true, 18;
    commands20, dialog_stability_operation_customize_commands_rows20, "operation_customize_commands_rows20", true, 19;
    commands21, dialog_stability_operation_customize_commands_rows21, "operation_customize_commands_rows21", true, 20;
    commands22, dialog_stability_operation_customize_commands_rows22, "operation_customize_commands_rows22", true, 21;
    commands23, dialog_stability_operation_customize_commands_rows23, "operation_customize_commands_rows23", true, 22;
    commands24, dialog_stability_operation_customize_commands_rows24, "operation_customize_commands_rows24", true, 23;
    commands25, dialog_stability_operation_customize_commands_rows25, "operation_customize_commands_rows25", true, 24;
    commands26, dialog_stability_operation_customize_commands_rows26, "operation_customize_commands_rows26", true, 25;
    commands27, dialog_stability_operation_customize_commands_rows27, "operation_customize_commands_rows27", true, 26;
    commands28, dialog_stability_operation_customize_commands_rows28, "operation_customize_commands_rows28", true, 27;
    commands29, dialog_stability_operation_customize_commands_rows29, "operation_customize_commands_rows29", true, 28;
    commands30, dialog_stability_operation_customize_commands_rows30, "operation_customize_commands_rows30", true, 29;
    commands31, dialog_stability_operation_customize_commands_rows31, "operation_customize_commands_rows31", true, 30;
    commands32, dialog_stability_operation_customize_commands_rows32, "operation_customize_commands_rows32", true, 31;
    commands33, dialog_stability_operation_customize_commands_rows33, "operation_customize_commands_rows33", true, 32;
    commands34, dialog_stability_operation_customize_commands_rows34, "operation_customize_commands_rows34", true, 33;
    commands35, dialog_stability_operation_customize_commands_rows35, "operation_customize_commands_rows35", true, 34;
    commands36, dialog_stability_operation_customize_commands_rows36, "operation_customize_commands_rows36", true, 35;
    commands37, dialog_stability_operation_customize_commands_rows37, "operation_customize_commands_rows37", true, 36;
    commands38, dialog_stability_operation_customize_commands_rows38, "operation_customize_commands_rows38", true, 37;
    commands39, dialog_stability_operation_customize_commands_rows39, "operation_customize_commands_rows39", true, 38;
    commands40, dialog_stability_operation_customize_commands_rows40, "operation_customize_commands_rows40", true, 39;
    commands41, dialog_stability_operation_customize_commands_rows41, "operation_customize_commands_rows41", true, 40;
    commands42, dialog_stability_operation_customize_commands_rows42, "operation_customize_commands_rows42", true, 41;
    commands43, dialog_stability_operation_customize_commands_rows43, "operation_customize_commands_rows43", true, 42;
    commands44, dialog_stability_operation_customize_commands_rows44, "operation_customize_commands_rows44", true, 43;
    commands45, dialog_stability_operation_customize_commands_rows45, "operation_customize_commands_rows45", true, 44;
    commands46, dialog_stability_operation_customize_commands_rows46, "operation_customize_commands_rows46", true, 45;
    commands47, dialog_stability_operation_customize_commands_rows47, "operation_customize_commands_rows47", true, 46;
    commands48, dialog_stability_operation_customize_commands_rows48, "operation_customize_commands_rows48", true, 47;
    keyboard1, dialog_stability_operation_customize_keyboard_rows01, "operation_customize_keyboard_rows01", false, 0;
    keyboard2, dialog_stability_operation_customize_keyboard_rows02, "operation_customize_keyboard_rows02", false, 1;
    keyboard3, dialog_stability_operation_customize_keyboard_rows03, "operation_customize_keyboard_rows03", false, 2;
    keyboard4, dialog_stability_operation_customize_keyboard_rows04, "operation_customize_keyboard_rows04", false, 3;
    keyboard5, dialog_stability_operation_customize_keyboard_rows05, "operation_customize_keyboard_rows05", false, 4;
    keyboard6, dialog_stability_operation_customize_keyboard_rows06, "operation_customize_keyboard_rows06", false, 5;
    keyboard7, dialog_stability_operation_customize_keyboard_rows07, "operation_customize_keyboard_rows07", false, 6;
    keyboard8, dialog_stability_operation_customize_keyboard_rows08, "operation_customize_keyboard_rows08", false, 7;
    keyboard9, dialog_stability_operation_customize_keyboard_rows09, "operation_customize_keyboard_rows09", false, 8;
    keyboard10, dialog_stability_operation_customize_keyboard_rows10, "operation_customize_keyboard_rows10", false, 9;
    keyboard11, dialog_stability_operation_customize_keyboard_rows11, "operation_customize_keyboard_rows11", false, 10;
    keyboard12, dialog_stability_operation_customize_keyboard_rows12, "operation_customize_keyboard_rows12", false, 11;
    keyboard13, dialog_stability_operation_customize_keyboard_rows13, "operation_customize_keyboard_rows13", false, 12;
    keyboard14, dialog_stability_operation_customize_keyboard_rows14, "operation_customize_keyboard_rows14", false, 13;
    keyboard15, dialog_stability_operation_customize_keyboard_rows15, "operation_customize_keyboard_rows15", false, 14;
    keyboard16, dialog_stability_operation_customize_keyboard_rows16, "operation_customize_keyboard_rows16", false, 15;
    keyboard17, dialog_stability_operation_customize_keyboard_rows17, "operation_customize_keyboard_rows17", false, 16;
    keyboard18, dialog_stability_operation_customize_keyboard_rows18, "operation_customize_keyboard_rows18", false, 17;
    keyboard19, dialog_stability_operation_customize_keyboard_rows19, "operation_customize_keyboard_rows19", false, 18;
    keyboard20, dialog_stability_operation_customize_keyboard_rows20, "operation_customize_keyboard_rows20", false, 19;
    keyboard21, dialog_stability_operation_customize_keyboard_rows21, "operation_customize_keyboard_rows21", false, 20;
    keyboard22, dialog_stability_operation_customize_keyboard_rows22, "operation_customize_keyboard_rows22", false, 21;
    keyboard23, dialog_stability_operation_customize_keyboard_rows23, "operation_customize_keyboard_rows23", false, 22;
    keyboard24, dialog_stability_operation_customize_keyboard_rows24, "operation_customize_keyboard_rows24", false, 23;
    keyboard25, dialog_stability_operation_customize_keyboard_rows25, "operation_customize_keyboard_rows25", false, 24;
    keyboard26, dialog_stability_operation_customize_keyboard_rows26, "operation_customize_keyboard_rows26", false, 25;
    keyboard27, dialog_stability_operation_customize_keyboard_rows27, "operation_customize_keyboard_rows27", false, 26;
    keyboard28, dialog_stability_operation_customize_keyboard_rows28, "operation_customize_keyboard_rows28", false, 27;
    keyboard29, dialog_stability_operation_customize_keyboard_rows29, "operation_customize_keyboard_rows29", false, 28;
    keyboard30, dialog_stability_operation_customize_keyboard_rows30, "operation_customize_keyboard_rows30", false, 29;
    keyboard31, dialog_stability_operation_customize_keyboard_rows31, "operation_customize_keyboard_rows31", false, 30;
    keyboard32, dialog_stability_operation_customize_keyboard_rows32, "operation_customize_keyboard_rows32", false, 31;
    keyboard33, dialog_stability_operation_customize_keyboard_rows33, "operation_customize_keyboard_rows33", false, 32;
    keyboard34, dialog_stability_operation_customize_keyboard_rows34, "operation_customize_keyboard_rows34", false, 33;
    keyboard35, dialog_stability_operation_customize_keyboard_rows35, "operation_customize_keyboard_rows35", false, 34;
    keyboard36, dialog_stability_operation_customize_keyboard_rows36, "operation_customize_keyboard_rows36", false, 35;
    keyboard37, dialog_stability_operation_customize_keyboard_rows37, "operation_customize_keyboard_rows37", false, 36;
    keyboard38, dialog_stability_operation_customize_keyboard_rows38, "operation_customize_keyboard_rows38", false, 37;
    keyboard39, dialog_stability_operation_customize_keyboard_rows39, "operation_customize_keyboard_rows39", false, 38;
    keyboard40, dialog_stability_operation_customize_keyboard_rows40, "operation_customize_keyboard_rows40", false, 39;
    keyboard41, dialog_stability_operation_customize_keyboard_rows41, "operation_customize_keyboard_rows41", false, 40;
    keyboard42, dialog_stability_operation_customize_keyboard_rows42, "operation_customize_keyboard_rows42", false, 41;
    keyboard43, dialog_stability_operation_customize_keyboard_rows43, "operation_customize_keyboard_rows43", false, 42;
    keyboard44, dialog_stability_operation_customize_keyboard_rows44, "operation_customize_keyboard_rows44", false, 43;
    keyboard45, dialog_stability_operation_customize_keyboard_rows45, "operation_customize_keyboard_rows45", false, 44;
    keyboard46, dialog_stability_operation_customize_keyboard_rows46, "operation_customize_keyboard_rows46", false, 45;
    keyboard47, dialog_stability_operation_customize_keyboard_rows47, "operation_customize_keyboard_rows47", false, 46;
    keyboard48, dialog_stability_operation_customize_keyboard_rows48, "operation_customize_keyboard_rows48", false, 47;
}
