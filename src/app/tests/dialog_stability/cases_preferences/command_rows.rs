//! Representatives use the production row builders; every row remains drawn.
use super::*;
fn inventory(app: &mut App, overview: bool) -> Representative {
    // Preserve the live context/search/assignment filters before and after choices.
    let state = app
        .operation_customize_state
        .as_mut()
        .expect("open operation dialog draft");
    let (all, selected) = state.dialog_stability_command_inventory(overview);
    Representative {
        max_positions: Some(3),
        max_hover_centers: Some(3),
        kind: if overview {
            "command overview rows"
        } else {
            "keyboard rows"
        },
        source: "preferences/pages.rs::cached_command_rows -> command_overview_rows_with_overrides / command_list_rows",
        all,
        selected,
        reason: "First, last, longest operation and assignment text, plus each actual target/context/assignment-count/status shape; omitted rows remain rendered but are not individually hovered",
    }
}
pub(super) fn commands(app: &mut App) -> Representative {
    inventory(app, true)
}
pub(super) fn keyboard(app: &mut App) -> Representative {
    inventory(app, false)
}
