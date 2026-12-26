//! Static scenarios use the production draft and renderers, without App or workers.
use super::*;
use crate::keymap::{Chord, KeyName};
use crate::ring_shortcut::{MouseGestureBinding, MouseGestureDirection as D};
pub const ALL_SCREENS: &[Screen] = crate::assigned_route::NEW_ASSIGNMENT_SCREENS;
pub struct OperationCustomizeSnapshot {
    state: PreferencesState,
}
impl OperationCustomizeSnapshot {
    pub fn new(scene: &str) -> Self {
        let mut state = PreferencesState::from_settings(
            &Settings::default(),
            crate::external_tool::LaunchTarget::None,
            None,
            crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new().snapshot(),
            false,
            0,
            0,
            0,
        );
        state.assignment_screens = ALL_SCREENS;
        state.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
            KeyAction::GridCopyFiles,
        ));
        state.operation_view.targets = vec![Screen::Grid];
        match scene {
            // What the user sees first: no operation is chosen yet.
            "opened" => {
                state.operation_view.selected = None;
                state.operation_view.targets.clear();
            }
            "unassigned" | "closed" => {
                for s in model::screens(state.assignment_screens) {
                    for b in [
                        MouseButtonSlot::Back,
                        MouseButtonSlot::Forward,
                        MouseButtonSlot::Middle,
                    ] {
                        model::write(
                            &mut state.settings.ring_shortcuts,
                            s,
                            &Input::Button(b),
                            Some(RingActionId::None),
                        );
                    }
                    for &d in RingDirection::all() {
                        model::write(
                            &mut state.settings.ring_shortcuts,
                            s,
                            &Input::Ring(d),
                            Some(RingActionId::None),
                        );
                    }
                }
                for &c in RightDragContext::all() {
                    state
                        .settings
                        .ring_shortcuts
                        .mouse_gesture_profile_mut(c)
                        .bindings
                        .clear();
                }
                if scene == "closed" {
                    state.assignment_screens = &[];
                }
            }
            "ux_gesture_disabled" | "ux_gesture_ring" => {
                state.operation_tab = OperationCustomizeTab::Input;
                state.operation_view.input = Input::Gesture(vec![D::Down]);
                state.operation_view.input_screen = None;
                for context in [
                    RightDragContext::Grid,
                    RightDragContext::ImageFullscreen,
                    RightDragContext::VideoFullscreen,
                ] {
                    state.settings.ring_shortcuts.set_right_drag_mode(
                        context,
                        if scene == "ux_gesture_disabled" {
                            crate::ring_shortcut::RightDragMode::Disabled
                        } else {
                            crate::ring_shortcut::RightDragMode::RingShortcut
                        },
                    );
                }
            }
            "ux_right_drag_choice" | "ux_ring_pad" => {
                state.operation_tab = OperationCustomizeTab::Input;
                state.operation_view.input = if scene == "ux_ring_pad" {
                    Input::Ring(RingDirection::Up)
                } else {
                    Input::Gesture(vec![D::Down])
                };
                state.operation_view.input_screen = None;
                state.settings.gamepad_enabled = true;
                for (c, mode) in [
                    (
                        RightDragContext::Grid,
                        crate::ring_shortcut::RightDragMode::Disabled,
                    ),
                    (
                        RightDragContext::ImageFullscreen,
                        crate::ring_shortcut::RightDragMode::MouseGesture,
                    ),
                    (
                        RightDragContext::VideoFullscreen,
                        crate::ring_shortcut::RightDragMode::RingShortcut,
                    ),
                ] {
                    state.settings.ring_shortcuts.set_right_drag_mode(
                        c,
                        if scene == "ux_ring_pad" {
                            crate::ring_shortcut::RightDragMode::Disabled
                        } else {
                            mode
                        },
                    );
                }
            }
            "ux_inactive_table" | "ux_inactive_no_pad" => {
                state.settings.gamepad_enabled = scene != "ux_inactive_no_pad";
                for &screen in model::PRIMARY {
                    for input in [
                        Input::Button(MouseButtonSlot::Back),
                        Input::Button(MouseButtonSlot::Forward),
                        Input::Button(MouseButtonSlot::Middle),
                    ]
                    .into_iter()
                    .chain(RingDirection::all().iter().copied().map(Input::Ring))
                    {
                        model::write(
                            &mut state.settings.ring_shortcuts,
                            screen,
                            &input,
                            Some(RingActionId::None),
                        );
                    }
                    model::gesture_rows_mut(&mut state.settings.ring_shortcuts, screen).clear();
                }
                state.operation_view.filters.command_assignment_filter =
                    CommandAssignmentFilter::Assigned;
                state.operation_view.filters.command_filter = "スクリプト操作".into();
                state.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
                    KeyAction::ScriptSlot3,
                ));
                state.operation_view.targets = model::PRIMARY.to_vec();
                for (screen, input, action) in [
                    (
                        Screen::Grid,
                        Input::Gesture(vec![D::Right]),
                        RingActionId::ScriptSlot1,
                    ),
                    (
                        Screen::Image,
                        Input::Gesture(vec![D::Down]),
                        RingActionId::ScriptSlot2,
                    ),
                    (
                        Screen::Grid,
                        Input::Gesture(vec![D::Left]),
                        RingActionId::ScriptSlot3,
                    ),
                    (
                        Screen::Image,
                        Input::Gesture(vec![D::Left]),
                        RingActionId::ScriptSlot3,
                    ),
                    (
                        Screen::Image,
                        Input::Ring(RingDirection::Up),
                        RingActionId::ScriptSlot4,
                    ),
                ] {
                    model::write(
                        &mut state.settings.ring_shortcuts,
                        screen,
                        &input,
                        Some(action),
                    );
                }
                state.settings.ring_shortcuts.set_right_drag_mode(
                    RightDragContext::Grid,
                    crate::ring_shortcut::RightDragMode::MouseGesture,
                );
                state.settings.ring_shortcuts.set_right_drag_mode(
                    RightDragContext::ImageFullscreen,
                    crate::ring_shortcut::RightDragMode::Disabled,
                );
            }
            "ux_script_overlap" => {
                for key in [KeyAction::GridScriptSlot1, KeyAction::ScriptSlot1] {
                    state
                        .settings
                        .keymap
                        .set_override_chords(key, vec![Chord::key(KeyName::F13)]);
                }
                state.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
                    KeyAction::GridScriptSlot1,
                ));
                state.operation_view.filters.command_key_filter =
                    Chord::key(KeyName::F13).display_name();
            }
            "ux_operation_status" => {
                state.operation_view.targets = vec![Screen::Grid];
                for input in [
                    Input::Gesture(vec![D::Right]),
                    Input::Ring(RingDirection::Up),
                ] {
                    model::write(
                        &mut state.settings.ring_shortcuts,
                        Screen::Grid,
                        &input,
                        Some(RingActionId::CopyFiles),
                    );
                }
                state.settings.ring_shortcuts.set_right_drag_mode(
                    RightDragContext::Grid,
                    crate::ring_shortcut::RightDragMode::RingShortcut,
                );
            }
            "ux_long_confirmation" => {
                let mut p = model::Proposal::new(
                    &state.settings.ring_shortcuts,
                    Input::Button(MouseButtonSlot::Back),
                    RingActionId::CopyFiles,
                    &[Screen::Grid],
                    state.assignment_screens,
                    false,
                );
                let change = p.changes[0].clone();
                p.changes = vec![change; 24];
                state.operation_edit.set_proposal(Some(p));
            }
            "target_assignments" | "target_menu" | "target_empty" => {
                state.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
                    KeyAction::FsOpenFolderInExplorer,
                ));
                state.operation_view.targets = if scene == "target_empty" {
                    vec![]
                } else {
                    vec![Screen::Image, Screen::Video]
                };
                for screen in [Screen::Image, Screen::Video, Screen::Erase] {
                    model::write(
                        &mut state.settings.ring_shortcuts,
                        screen,
                        &Input::Button(MouseButtonSlot::Back),
                        Some(RingActionId::Key(KeyAction::FsOpenFolderInExplorer)),
                    );
                    model::write(
                        &mut state.settings.ring_shortcuts,
                        screen,
                        &Input::Gesture(vec![D::Right]),
                        Some(RingActionId::Key(KeyAction::FsOpenFolderInExplorer)),
                    );
                }
            }
            "family_closed" | "family_open" | "family_conflict" | "family_candidates"
            | "height_keys" | "height_recorded" => {
                state.operation_view.selected = None;
                if scene == "family_open" {
                    state.operation_view.open_families.insert(0);
                    state.operation_view.filters.category =
                        KeyAction::ScriptSlot1.assignment_category().into();
                }
                if scene == "family_conflict" {
                    state.operation_view.filters.category =
                        KeyAction::ScriptSlot1.assignment_category().into();
                    for key in [KeyAction::ScriptSlot1, KeyAction::ScriptSlot2] {
                        state
                            .settings
                            .keymap
                            .set_override_chords(key, vec![Chord::key(KeyName::F24)]);
                    }
                }
                if scene == "family_candidates" {
                    state.operation_view.filters.candidate_category =
                        KeyAction::ScriptSlot1.assignment_category().into();
                    state.operation_tab = OperationCustomizeTab::Input;
                    state.operation_view.input = Input::Button(MouseButtonSlot::Back);
                    state.operation_view.input_screen = Some(Screen::Image);
                }
                if scene == "height_keys" {
                    state.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
                        KeyAction::GridCopyFiles,
                    ));
                    state.operation_view.targets = vec![Screen::Grid];
                    open_key_edit(&mut state, KeyAction::GridCopyFiles);
                }
                if scene == "height_recorded" {
                    state.operation_tab = OperationCustomizeTab::Input;
                    state.operation_view.input =
                        Input::Gesture(vec![D::Up, D::Left, D::Down, D::Right, D::Up]);
                    state.operation_view.input_screen = Some(Screen::Image);
                    state.settings.ring_shortcuts.set_right_drag_mode(
                        RightDragContext::ImageFullscreen,
                        crate::ring_shortcut::RightDragMode::Disabled,
                    );
                }
            }
            "peer_conflict" | "peer_removed" | "keyedit_error" | "record_grouped" => {
                state.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
                    KeyAction::GridCopyFiles,
                ));
                state.operation_view.targets = vec![Screen::Grid];
                for key in [KeyAction::GridCopyFiles, KeyAction::GridCopyPath] {
                    state
                        .settings
                        .keymap
                        .set_override_chords(key, vec![Chord::key(KeyName::F13)]);
                }
                if scene == "peer_removed" {
                    key_status::remove_peer_key(
                        &mut state,
                        KeyAction::GridCopyPath,
                        Chord::key(KeyName::F13),
                    );
                }
                if scene == "keyedit_error" {
                    open_key_edit(&mut state, KeyAction::GridCopyFiles);
                    state.key_edit_mut().inputs[1] = "not-a-key".into();
                    finish_key_edit(&mut state);
                }
                if scene == "record_grouped" {
                    state.operation_tab = OperationCustomizeTab::Input;
                    state.operation_view.input_screen = None;
                    by_input::record(&mut state, None);
                }
            }
            "many" => {
                for s in model::screens(state.assignment_screens) {
                    for b in [
                        MouseButtonSlot::Back,
                        MouseButtonSlot::Forward,
                        MouseButtonSlot::Middle,
                    ] {
                        model::write(
                            &mut state.settings.ring_shortcuts,
                            s,
                            &Input::Button(b),
                            Some(RingActionId::CopyFiles),
                        );
                    }
                }
            }
            "replace" => {
                assert_ne!(
                    state.settings.ring_shortcuts.mouse_buttons_grid.back,
                    RingActionId::None
                );
                state.operation_edit.set_proposal(Some(model::Proposal::new(
                    &state.settings.ring_shortcuts,
                    Input::Button(MouseButtonSlot::Back),
                    RingActionId::CopyFiles,
                    &[Screen::Grid],
                    state.assignment_screens,
                    false,
                )));
            }
            "conflict" => {
                state.operation_view.filters.input_filter = 5;
                state
                    .settings
                    .keymap
                    .set_override_chords(KeyAction::GridCopyFiles, vec![Chord::key(KeyName::F13)]);
                state
                    .settings
                    .keymap
                    .set_override_chords(KeyAction::GridCopyPath, vec![Chord::key(KeyName::F13)]);
            }
            "operation_video_dark" => {
                state.operation_tab = OperationCustomizeTab::Commands;
                state.operation_view.filters.filter_screen = Some(Screen::Video);
                state.operation_view.filters.category = "再生".into();
                state.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
                    KeyAction::VideoPlayPause,
                ));
                state.operation_view.targets = vec![Screen::Video];
                for input in [
                    Input::Button(MouseButtonSlot::Middle),
                    Input::Ring(RingDirection::Up),
                ] {
                    model::write(
                        &mut state.settings.ring_shortcuts,
                        Screen::Video,
                        &input,
                        Some(RingActionId::Key(KeyAction::VideoPlayPause)),
                    );
                }
                model::write(
                    &mut state.settings.ring_shortcuts,
                    Screen::Video,
                    &Input::Gesture(vec![D::Left, D::Up]),
                    Some(RingActionId::VideoMute),
                );
            }
            "input_back_screens_dark" => {
                state.operation_tab = OperationCustomizeTab::Input;
                state.operation_view.input_screen = Some(Screen::Image);
                state.settings.ring_shortcuts.mouse_buttons_image.back =
                    RingActionId::ImageSlideshow;
                state.settings.ring_shortcuts.mouse_buttons_video.back = RingActionId::VideoMute;
            }
            "input_gestures_long_dark" => {
                state.operation_tab = OperationCustomizeTab::Input;
                state.operation_view.input = Input::Gestures;
                state.operation_view.input_screen = Some(Screen::Image);
                state.settings.ring_shortcuts.mouse_gestures_image.bindings = (0..8)
                    .map(|n| {
                        MouseGestureBinding::new(
                            (0..8).map(|i| D::all()[(i + n) % 4]).collect(),
                            RingActionId::CopyFiles,
                        )
                    })
                    .collect();
            }
            "input_gestures_repeated_dark" => {
                state.operation_tab = OperationCustomizeTab::Input;
                state.operation_view.input = Input::Gestures;
                state.operation_view.input_screen = Some(Screen::Image);
                state.settings.ring_shortcuts.mouse_gestures_image.bindings = vec![
                    MouseGestureBinding::new(vec![D::Up], RingActionId::CopyFiles),
                    MouseGestureBinding::new(vec![D::Up], RingActionId::ImageSlideshow),
                    MouseGestureBinding::new(vec![D::Right], RingActionId::None),
                ];
            }
            "behavior" => {
                state.operation_tab = OperationCustomizeTab::Settings;
            }
            _ => {
                state.operation_tab = OperationCustomizeTab::Input;
                if scene == "different" {
                    state.operation_view.expanded_screens = true;
                    model::write(
                        &mut state.settings.ring_shortcuts,
                        Screen::Image,
                        &Input::Button(MouseButtonSlot::Back),
                        Some(RingActionId::ImageSlideshow),
                    );
                    model::write(
                        &mut state.settings.ring_shortcuts,
                        Screen::Video,
                        &Input::Button(MouseButtonSlot::Back),
                        Some(RingActionId::None),
                    );
                    model::write(
                        &mut state.settings.ring_shortcuts,
                        Screen::Erase,
                        &Input::Button(MouseButtonSlot::Back),
                        Some(RingActionId::None),
                    );
                    model::write(
                        &mut state.settings.ring_shortcuts,
                        Screen::Crop,
                        &Input::Button(MouseButtonSlot::Back),
                        Some(RingActionId::Key(KeyAction::CropExecute)),
                    );
                    state.operation_view.input_screen = Some(Screen::Image);
                }
                if scene == "grouped" {
                    state.operation_view.input = Input::Button(MouseButtonSlot::Middle);
                    state.operation_edit.set_proposal(Some(model::Proposal::new(
                        &state.settings.ring_shortcuts,
                        Input::Button(MouseButtonSlot::Middle),
                        RingActionId::CopyFiles,
                        model::PRIMARY,
                        state.assignment_screens,
                        true,
                    )));
                }
                if scene == "ring" {
                    state.operation_view.input = Input::Ring(RingDirection::all()[0]);
                }
                if scene == "gestures" {
                    state.operation_view.expanded_gestures = true;
                    let pattern = vec![D::Left, D::Down];
                    state
                        .settings
                        .ring_shortcuts
                        .mouse_gestures_image
                        .bindings
                        .extend((0..10).map(|_| {
                            MouseGestureBinding::new(pattern.clone(), RingActionId::CopyFiles)
                        }));
                    state.operation_view.input = Input::Gesture(pattern);
                    state.operation_view.input_screen = Some(Screen::Image);
                }
                if scene == "keys" {
                    for a in [
                        KeyAction::GridCopyFiles,
                        KeyAction::GridCopyPath,
                        KeyAction::ScriptSlot1,
                        KeyAction::GridScriptSlot1,
                    ] {
                        state
                            .settings
                            .keymap
                            .set_override_chords(a, vec![Chord::key(KeyName::F13)]);
                    }
                    state.operation_view.input = Input::Keyboard;
                    state.operation_view.key_input = Chord::key(KeyName::F13).display_name();
                }
            }
        }
        if matches!(scene, "unassigned" | "many" | "replace") {
            state.operation_view.filters.filter_screen = Some(Screen::Grid);
            state.operation_view.filters.category = "ファイル".into();
            state.operation_view.filters.command_filter =
                row_owner::key_label(KeyAction::GridCopyFiles);
        }
        if scene == "many" {
            state.settings.keymap.set_override_chords(
                KeyAction::GridCopyFiles,
                vec![Chord::key(KeyName::F13), Chord::key(KeyName::F14)],
            );
            let pattern = vec![D::Left, D::Down];
            model::write(
                &mut state.settings.ring_shortcuts,
                Screen::Grid,
                &Input::Gesture(pattern),
                Some(RingActionId::CopyFiles),
            );
            model::write(
                &mut state.settings.ring_shortcuts,
                Screen::Grid,
                &Input::Ring(RingDirection::Up),
                Some(RingActionId::CopyFiles),
            );
        }
        Self { state }
    }
    #[cfg(test)]
    pub(crate) fn into_state(self) -> PreferencesState {
        self.state
    }
    pub fn draw(&mut self, ctx: &egui::Context) {
        let safe = ctx.content_rect().shrink2(egui::vec2(24.0, 32.0));
        egui::Window::new("操作カスタマイズ")
            .id(egui::Id::unique("operation_customize_dialog_v2"))
            .collapsible(false)
            .default_pos(
                egui::Rect::from_center_size(safe.center(), DIALOG_SIZE.min(safe.size())).min,
            )
            .default_size(DIALOG_SIZE.min(safe.size()))
            .max_size(safe.size())
            .show(ctx, |ui| {
                let intent = contents(ui, &mut self.state, true);
                apply_footer_intent(&mut self.state, intent.2);
            });
        controls::draw_mouse_gesture_recorder_dialog(ctx, &mut self.state);
    }
}
