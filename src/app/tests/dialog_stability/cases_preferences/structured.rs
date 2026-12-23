//! Split long static registries at their production group boundaries.
use super::*;
use crate::context_menu_model::{
    ContextMenuLayoutSettings, ContextMenuParentId, ContextMenuPreviewItemState,
    ContextMenuPreviewScenario, context_menu_layout_preview,
};
use crate::exif_reader::TagGroup;
use crate::keymap::TopMenuId;

pub(super) fn exif_choices(group: TagGroup) -> Vec<Choice> {
    let mut result = Vec::new();
    // pages.rs:11556: header changes only collapsed group state; tags change only draft.
    for &current in TagGroup::ordered() {
        let count = crate::exif_reader::known_tags_in_group(current).count();
        let initial = leak(format!("▶ {}  (0/{count} 非表示)", current.display_name()));
        result.push(if current == group {
            Choice::click(Role::Button, initial)
        } else {
            Choice::skip(
                Role::Button,
                initial,
                "EXIF group has a separate bounded case",
            )
        });
        for hidden in 0..=count {
            result.push(Choice::skip(
                Role::Button,
                leak(format!(
                    "▼ {}  ({hidden}/{count} 非表示)",
                    current.display_name()
                )),
                "Same header already opened from the fixed initial state",
            ));
        }
    }
    for tag in crate::exif_reader::known_tags_in_group(group) {
        result.push(Choice::click(
            Role::CheckBox,
            leak(format!("{}  —  {}", tag.name, tag.display)),
        ));
    }
    result
}

pub(super) fn menu_choices(group: TopMenuId) -> Vec<Choice> {
    let mut result = Vec::new();
    // pages.rs:5976/6000/6023: visibility and expansion change only the menu draft.
    for &top in TopMenuId::ALL {
        result.push(Choice::click(Role::CheckBox, top.label()));
        let text = leak(format!("{} の項目", top.label()));
        result.push(if top == group {
            Choice::click(Role::DisclosureTriangle, text)
        } else {
            Choice::skip(
                Role::DisclosureTriangle,
                text,
                "Menu group has its own bounded case",
            )
        });
    }
    for (occurrence, command) in crate::keymap::menu_commands_for_parent(group).enumerate() {
        let mut choice = if crate::keymap::menu_command_can_be_hidden(command.id) {
            Choice::click(Role::CheckBox, "")
        } else {
            Choice::skip(
                Role::CheckBox,
                "",
                "pages.rs:6023: Preferences entry is deliberately disabled",
            )
        };
        choice.occurrence = occurrence;
        result.push(choice);
    }
    result
}

pub(super) fn context_choices(group: ContextMenuParentId) -> Vec<Choice> {
    let mut result = Vec::new();
    let layout = ContextMenuLayoutSettings::default();
    let scenario = ContextMenuPreviewScenario::default();
    let preview = context_menu_layout_preview(scenario, &layout);
    // pages.rs:6125: scenario previews use immutable pure model data.
    result.push(Choice::skip(
        Role::ComboBox,
        "確認する表示場面",
        "Scenario selector has an independent case so per-row separator availability stays fixed",
    ));
    for &parent in ContextMenuParentId::ALL {
        // pages.rs:6173: other parents are measured independently.
        result.push(Choice::skip(
            Role::DisclosureTriangle,
            parent.label(),
            "Parent expansion has a separate case",
        ));
    }
    for item in layout.resolved_order(group) {
        // pages.rs:6280: item checkbox edits visibility only, never invokes that command.
        result.push(Choice::click(Role::CheckBox, item.label()));
        let label = leak(format!("{}の前の区切り線", item.label()));
        let action = preview.state(item);
        if matches!(action, ContextMenuPreviewItemState::Available { .. }) {
            // pages.rs:6450: separator alternatives edit layout only.
            result.push(Choice::combo(label, &["非表示", "表示"]));
        } else {
            result.push(Choice::skip(
                Role::ComboBox,
                label,
                "Disabled/non-combo separator in this fixed preview scenario",
            ));
        }
    }
    result
}

fn scenario_open(app: &mut App, _: &egui::Context) {
    grouped(app, PreferencesPage::ContextMenuLayout, "context", 0);
}
pub(super) fn scenario_case() -> Case {
    let mut case = make(
        "preferences_context_scenario",
        "preferences",
        || super::super::window("環境設定"),
        "右クリックメニュー",
        scenario_open,
    );
    case.choices = navigation();
    let mut choices = context_choices(ContextMenuParentId::Root);
    for choice in &mut choices {
        if choice.text == "確認する表示場面" {
            choice.action = ChoiceAction::Combo(Box::leak(Box::new([
                ContextMenuPreviewScenario::ALL[1].label(),
                ContextMenuPreviewScenario::ALL[0].label(),
                ContextMenuPreviewScenario::ALL.last().unwrap().label(),
            ])));
        } else if matches!(
            choice.action,
            ChoiceAction::Click | ChoiceAction::ClickWitness(_) | ChoiceAction::Combo(_)
        ) {
            choice.action = ChoiceAction::Skip("Row control has a separate fixed-scenario case");
        }
    }
    case.choices.extend(choices);
    case
}
#[test]
fn dialog_stability_preferences_context_scenario() {
    super::super::run("preferences_context_scenario");
}
pub(super) fn expansion_case() -> Case {
    let mut case = make(
        "preferences_context_expansion",
        "preferences",
        || super::super::window("環境設定"),
        "右クリックメニュー",
        scenario_open,
    );
    case.choices = navigation();
    for &parent in ContextMenuParentId::ALL {
        let mut choices = context_choices(parent);
        for choice in &mut choices {
            if choice.role == Role::DisclosureTriangle {
                // pages.rs:6173: explicit parent-state expansion only; no menu action runs.
                choice.action = ChoiceAction::Click;
            } else if matches!(
                choice.action,
                ChoiceAction::Click | ChoiceAction::ClickWitness(_) | ChoiceAction::Combo(_)
            ) {
                choice.action =
                    ChoiceAction::Skip("Row control has a separate bounded parent case");
            }
        }
        case.choices.extend(choices);
    }
    case
}
#[test]
fn dialog_stability_preferences_context_expansion() {
    super::super::run("preferences_context_expansion");
}

fn grouped(app: &mut App, page: PreferencesPage, kind: &str, index: usize) {
    preferences(app, page);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_group(kind, index);
}

macro_rules! group_cases {
    ($($open:ident, $test:ident, $name:literal, $page:ident, $kind:literal, $index:literal, $choices:expr);* $(;)?) => {
        $(fn $open(app: &mut App, _: &egui::Context) { grouped(app, PreferencesPage::$page, $kind, $index); }
        #[test] fn $test() { super::super::run($name); })*
        pub(super) fn cases() -> Vec<Case> { vec![$({
            let mut case = make($name, "preferences", || super::super::window("環境設定"), "環境設定", $open);
            case.choices = navigation(); case.choices.extend($choices); case
        }),*] }
    }
}
group_cases! {
    exif_shooting, dialog_stability_preferences_exif_shooting, "preferences_exif_shooting", ExifDisplay, "exif", 1, exif_choices(TagGroup::Shooting);
    exif_image, dialog_stability_preferences_exif_image, "preferences_exif_image", ExifDisplay, "exif", 2, exif_choices(TagGroup::Image);
    exif_gps, dialog_stability_preferences_exif_gps, "preferences_exif_gps", ExifDisplay, "exif", 3, exif_choices(TagGroup::Gps);
    exif_other, dialog_stability_preferences_exif_other, "preferences_exif_other", ExifDisplay, "exif", 4, exif_choices(TagGroup::Other);
    menu_favorites, dialog_stability_preferences_menu_favorites, "preferences_menu_favorites", MenuLayout, "menu", 1, menu_choices(TopMenuId::Favorites);
    menu_smart, dialog_stability_preferences_menu_smart, "preferences_menu_smart", MenuLayout, "menu", 2, menu_choices(TopMenuId::SmartFolders);
    menu_books, dialog_stability_preferences_menu_books, "preferences_menu_books", MenuLayout, "menu", 3, menu_choices(TopMenuId::Books);
    menu_collections, dialog_stability_preferences_menu_collections, "preferences_menu_collections", MenuLayout, "menu", 4, menu_choices(TopMenuId::Collections);
    menu_tags, dialog_stability_preferences_menu_tags, "preferences_menu_tags", MenuLayout, "menu", 5, menu_choices(TopMenuId::Tags);
    menu_tools, dialog_stability_preferences_menu_tools, "preferences_menu_tools", MenuLayout, "menu", 6, menu_choices(TopMenuId::Tools);
    menu_settings, dialog_stability_preferences_menu_settings, "preferences_menu_settings", MenuLayout, "menu", 7, menu_choices(TopMenuId::Settings);
    menu_help, dialog_stability_preferences_menu_help, "preferences_menu_help", MenuLayout, "menu", 8, menu_choices(TopMenuId::Help);
    context_open_with, dialog_stability_preferences_context_open_with, "preferences_context_open_with", ContextMenuLayout, "context", 1, context_choices(ContextMenuParentId::OpenWith);
    context_search, dialog_stability_preferences_context_search, "preferences_context_search", ContextMenuLayout, "context", 2, context_choices(ContextMenuParentId::SearchByName);
}
