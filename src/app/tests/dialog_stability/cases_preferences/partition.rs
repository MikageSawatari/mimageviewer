//! Partition explicit declarations below the action cap; never infer actions from widgets.
use super::*;
fn exif_open(app: &mut App, index: usize) {
    preferences(app, PreferencesPage::ExifDisplay);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_group("exif-open", index);
}
fn exif_shooting(app: &mut App, _: &egui::Context) {
    exif_open(app, 1);
}
fn exif_image(app: &mut App, _: &egui::Context) {
    exif_open(app, 2);
}
fn exif_gps(app: &mut App, _: &egui::Context) {
    exif_open(app, 3);
}
pub(super) fn cases(input: Vec<Case>) -> Vec<Case> {
    let mut result = Vec::new();
    for case in input {
        let names: &'static [&'static str] = match case.name {
            "preferences_thumbnail" => &[
                "preferences_thumbnail",
                "preferences_thumbnail_part2",
                "preferences_thumbnail_part3",
                "preferences_thumbnail_part4",
            ],
            "preferences_spread_mode" => &[
                "preferences_spread_mode",
                "preferences_spread_mode_part2",
                "preferences_spread_mode_part3",
                "preferences_spread_mode_part4",
            ],
            "preferences_context_menu_layout" => &[
                "preferences_context_menu_layout",
                "preferences_context_menu_layout_part2",
                "preferences_context_menu_layout_part3",
                "preferences_context_menu_layout_part4",
                "preferences_context_menu_layout_part5",
            ],
            "preferences_exif_shooting" => &[
                "preferences_exif_shooting",
                "preferences_exif_shooting_part2",
                "preferences_exif_shooting_part3",
            ],
            "preferences_exif_image" => &["preferences_exif_image", "preferences_exif_image_part2"],
            "preferences_exif_gps" => &["preferences_exif_gps", "preferences_exif_gps_part2"],
            _ => {
                result.push(case);
                continue;
            }
        };
        assert!(case.phases.is_empty());
        let (mut group, mut weight, mut row) = (0, 0, 0);
        let groups: Vec<_> = case
            .choices
            .iter()
            .map(|choice| {
                let cost = match &choice.action {
                    ChoiceAction::Click if choice.role == Role::CheckBox => 2,
                    ChoiceAction::Click | ChoiceAction::ClickWitness(_) => 1,
                    ChoiceAction::Combo(items) => items.len(),
                    _ => 0,
                };
                if case.name == "preferences_context_menu_layout" {
                    // ContextMenuItemId::ALL contains 47 Root rows. Ten rows per
                    // partition cost at most 40 (checkbox round trip + separator).
                    if choice.role == Role::CheckBox {
                        group = row / 10;
                        row += 1;
                    }
                    return group;
                }
                if cost != 0 && weight + cost > 40 {
                    group += 1;
                    weight = 0;
                }
                weight += cost;
                group
            })
            .collect();
        // Source-derived costs: Thumbnail 40/40/40/1; Spread 40/38/39/38;
        // Shooting 39/40/18; Image 39/28; GPS 39/26. No empty idle partitions.
        assert_eq!(
            group + 1,
            names.len(),
            "partition declaration drift for {}",
            case.name
        );
        for (index, &name) in names.iter().enumerate() {
            let choices = case
                .choices
                .iter()
                .zip(&groups)
                .map(|(choice, &owner)| {
                    let action = if owner != index
                        && matches!(
                            choice.action,
                            ChoiceAction::Click
                                | ChoiceAction::ClickWitness(_)
                                | ChoiceAction::Combo(_)
                        ) {
                        ChoiceAction::Skip(
                            "Explicit control is exercised in a sibling partition of this page",
                        )
                    } else {
                        match &choice.action {
                            ChoiceAction::Click => ChoiceAction::Click,
                            ChoiceAction::ClickWitness(witness) => {
                                ChoiceAction::ClickWitness(*witness)
                            }
                            ChoiceAction::Combo(items) => ChoiceAction::Combo(*items),
                            ChoiceAction::Skip(reason) => ChoiceAction::Skip(*reason),
                            ChoiceAction::NotShown(reason) => ChoiceAction::NotShown(*reason),
                        }
                    };
                    Choice {
                        role: choice.role,
                        text: choice.text,
                        occurrence: choice.occurrence,
                        action,
                    }
                })
                .collect();
            let open = if index == 0 {
                case.open
            } else {
                match case.name {
                    "preferences_exif_shooting" => exif_shooting,
                    "preferences_exif_image" => exif_image,
                    "preferences_exif_gps" => exif_gps,
                    _ => case.open,
                }
            };
            result.push(Case {
                name,
                reason: case.reason,
                area: case.area,
                marker: case.marker,
                open,
                ready: case.ready,
                choices,
                phases: Vec::new(),
                before_frame: case.before_frame,
                scroll_partition: case.scroll_partition,
            });
        }
    }
    result
}
macro_rules! tests { ($($test:ident => $name:literal),* $(,)?) => { $(#[test] fn $test() { super::super::run($name); })* }; }
tests! {
    dialog_stability_preferences_thumbnail_part2 => "preferences_thumbnail_part2",
    dialog_stability_preferences_thumbnail_part3 => "preferences_thumbnail_part3",
    dialog_stability_preferences_thumbnail_part4 => "preferences_thumbnail_part4",
    dialog_stability_preferences_spread_mode_part2 => "preferences_spread_mode_part2",
    dialog_stability_preferences_spread_mode_part3 => "preferences_spread_mode_part3",
    dialog_stability_preferences_spread_mode_part4 => "preferences_spread_mode_part4",
    dialog_stability_preferences_context_menu_layout_part2 => "preferences_context_menu_layout_part2",
    dialog_stability_preferences_context_menu_layout_part3 => "preferences_context_menu_layout_part3",
    dialog_stability_preferences_context_menu_layout_part4 => "preferences_context_menu_layout_part4",
    dialog_stability_preferences_context_menu_layout_part5 => "preferences_context_menu_layout_part5",
    dialog_stability_preferences_exif_shooting_part2 => "preferences_exif_shooting_part2",
    dialog_stability_preferences_exif_shooting_part3 => "preferences_exif_shooting_part3",
    dialog_stability_preferences_exif_image_part2 => "preferences_exif_image_part2",
    dialog_stability_preferences_exif_gps_part2 => "preferences_exif_gps_part2",
}
