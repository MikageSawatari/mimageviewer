use super::*;
use crate::ring_shortcut::RightDragMode;

// Same surfaces as current_right_drag_context and the page overview guide.
pub(super) fn right_drag_context(screen: Screen) -> RightDragContext {
    if screen.is_edit() {
        RightDragContext::EditMode
    } else {
        match screen {
            Screen::Grid => RightDragContext::Grid,
            Screen::Video => RightDragContext::VideoFullscreen,
            _ => RightDragContext::ImageFullscreen,
        }
    }
}

/// This is availability of the assigned input; routing still checks the action.
pub(super) fn input_works(
    settings: &crate::settings::Settings,
    screen: Screen,
    kind: route::AssignmentInput,
) -> bool {
    use route::AssignmentInput::*;
    match kind {
        MouseButton => true,
        Gesture => {
            settings
                .ring_shortcuts
                .right_drag_mode(right_drag_context(screen))
                == RightDragMode::MouseGesture
        }
        Ring => {
            !screen.is_edit()
                && (settings.gamepad_enabled
                    || settings
                        .ring_shortcuts
                        .right_drag_mode(right_drag_context(screen))
                        == RightDragMode::RingShortcut)
        }
    }
}
