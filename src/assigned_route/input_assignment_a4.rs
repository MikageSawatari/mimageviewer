use super::*;
use std::collections::BTreeSet;

#[test]
fn assigned_video_inventory_uses_actual_screen_canonical_results() {
    let documented: BTreeSet<_> = include_str!("../../docs/input-assignment-1212-a4-actions.md")
        .lines()
        .filter_map(|line| {
            line.strip_prefix("| `")
                .and_then(|line| line.split('`').next())
        })
        .collect();
    for input in AssignmentInput::all() {
        let actual: BTreeSet<_> = KeyAction::all()
            .iter()
            .copied()
            .filter(|action| {
                action.is_user_facing()
                    && action.trigger() == KeyTrigger::Press
                    && action_screens(*action).contains(&Screen::Video)
                    && matches!(
                        canonical(RingActionId::Key(*action), Screen::Video, input),
                        RingActionId::Key(_)
                    )
            })
            .map(|action| action.ini_name())
            .collect();
        assert_eq!(actual, documented, "Video canonical input={input:?}");
        assert_eq!(actual.len(), 98);
        for key in KeyAction::all().iter().copied().filter(|key| {
            key.is_user_facing()
                && key.trigger() == KeyTrigger::Press
                && action_screens(*key).contains(&Screen::Video)
        }) {
            assert!(
                runtime_action_allowed(&RingActionId::Key(key), Screen::Video, input),
                "{key:?}: Video/{input:?}"
            );
        }
        for kind in [
            RouteKind::Video,
            RouteKind::Legacy,
            RouteKind::LegacyLocation,
        ] {
            assert_eq!(
                connection(Screen::Video, input, kind),
                Connection::Connected
            );
        }
    }
    assert_eq!(NEW_ASSIGNMENT_SCREENS, Screen::all().collect::<Vec<_>>());
}

#[test]
fn speed_fine_1438_assignment_screens_and_routes_match_preset_steps() {
    for (coarse, fine) in [
        (KeyAction::VideoSpeedUp, KeyAction::VideoSpeedFineUp),
        (KeyAction::VideoSpeedDown, KeyAction::VideoSpeedFineDown),
    ] {
        assert_eq!(action_screens(fine), action_screens(coarse));
        for screen in Screen::all() {
            for input in AssignmentInput::all() {
                assert_eq!(
                    runtime_action_allowed(&RingActionId::Key(fine), screen, input),
                    runtime_action_allowed(&RingActionId::Key(coarse), screen, input),
                    "{screen:?}/{input:?}",
                );
                assert_eq!(
                    matches!(
                        canonical(RingActionId::Key(fine), screen, input),
                        RingActionId::Key(_)
                    ),
                    matches!(
                        canonical(RingActionId::Key(coarse), screen, input),
                        RingActionId::Key(_)
                    ),
                );
            }
        }
    }
}
