use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn edit_legacy_audit_covers_every_id_screen_and_pointer_input() {
    let rows: BTreeMap<_, _> =
        include_str!("../../docs/input-assignment-1212/edit-legacy-actions.md")
            .lines()
            .filter(|line| line.starts_with("| `"))
            .map(|line| {
                let cells: Vec<_> = line.split('|').map(str::trim).collect();
                (cells[1].trim_matches('`').to_owned(), cells[2..8].to_vec())
            })
            .collect();
    let actions: BTreeMap<_, _> = RingShortcutContext::all()
        .iter()
        .flat_map(|&context| RingActionId::available_for_context(context))
        .map(|action| (action.as_str().to_owned(), action))
        .collect();
    assert_eq!(
        actions.keys().collect::<BTreeSet<_>>(),
        rows.keys().collect::<BTreeSet<_>>(),
        "Every legacy ID, including newly added IDs, needs an explicit audit row"
    );
    for (name, action) in actions {
        for (column, screen) in [
            Screen::Erase,
            Screen::Conceal,
            Screen::Crop,
            Screen::SnsSplit,
            Screen::Text,
            Screen::LocalAdjust,
        ]
        .into_iter()
        .enumerate()
        {
            let classes: Vec<_> = rows[&name][column].split('/').collect();
            assert_eq!(classes.len(), 2);
            for (index, input) in [AssignmentInput::MouseButton, AssignmentInput::Gesture]
                .into_iter()
                .enumerate()
            {
                let route = assigned_route(&action, screen, input, NEW_ASSIGNMENT_SCREENS);
                let expected = match classes[index] {
                    "W" | "C" => Ok(()),
                    "D" => Err(Unavailable::Editing),
                    "S" => Err(Unavailable::EditingSafety),
                    "X" => Err(Unavailable::WrongScreen(screen)),
                    other => panic!("unclassified {name}: {other}"),
                };
                assert_eq!(route.selectable, expected, "{name} {screen:?} {input:?}");
                assert_eq!(
                    route.execution.map(|_| ()),
                    expected,
                    "{name} {screen:?} {input:?}"
                );
                if classes[index] == "D" {
                    let inherited = route_for(
                        &action,
                        screen,
                        input,
                        NEW_ASSIGNMENT_SCREENS,
                        AssignmentScope::ExistingOrInherited,
                    );
                    assert!(inherited.retain, "{name}");
                    assert_eq!(inherited.execution, Err(Unavailable::Editing));
                }
            }
        }
    }
}
