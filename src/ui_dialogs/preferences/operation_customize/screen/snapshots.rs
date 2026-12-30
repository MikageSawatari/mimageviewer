use super::*;
pub struct OperationScreenSnapshot {
    pub(crate) settings: Settings,
    pub(crate) state: State,
}
impl OperationScreenSnapshot {
    pub fn install_input_policy(ctx: &egui::Context) {
        crate::ime_focus::install_ime_input_policy(ctx);
    }
    pub fn new(scene: &str) -> Self {
        let visual = scene.starts_with("visual_");
        let scene = scene.strip_prefix("visual_").unwrap_or(scene);
        if scene.starts_with("input_") {
            return super::input::snapshot(scene);
        }
        if scene.starts_with("settings_") {
            return super::settings_page::snapshot(scene);
        }
        let mut settings = Settings::default();
        let own = KeyAction::GridMinimizeWindow;
        let key = Chord::key(crate::keymap::KeyName::F13);
        settings.keymap.set_override_chords(own, vec![key]);
        settings
            .keymap
            .set_override_chords(KeyAction::GridCopyPath, vec![key]);
        let mut state = State::new(&settings);
        let target = Target::Key(own);
        let assignments = [
            change::Input::Button(MouseButtonSlot::Middle),
            change::Input::Gesture(vec![
                MouseGestureDirection::Left,
                MouseGestureDirection::Down,
            ]),
            change::Input::Ring(RingDirection::Down),
        ]
        .into_iter()
        .map(|input| change::Assignment {
            destination: change::Destination::Screen(Screen::Grid),
            input,
            choice: change::Choice::Action(RingActionId::MinimizeWindow),
        })
        .collect();
        settings.ring_shortcuts = change::calculate(
            &settings.ring_shortcuts,
            &change::Request::Assign(assignments),
            OPEN,
        )
        .expect("stage 2 snapshot assignments must be accepted")
        .settings;
        state.initial = OperationCustomizeBundle::from_settings(&settings);
        state.selected = Some(target.clone());
        if scene == "empty" {
            state.selected = None;
        }
        if scene == "family" {
            state.selected = Some(Target::Key(KeyAction::GridScriptSlot1));
            settings
                .keymap
                .set_override_chords(KeyAction::GridScriptSlot1, vec![key]);
            settings.keymap.set_override_chords(
                KeyAction::GridScriptSlot3,
                vec![Chord::key(crate::keymap::KeyName::F14)],
            );
        }
        if scene == "filtered" {
            state.filters.name = row_owner::key_label(own).into();
        }
        if scene == "key_overlap" {
            settings.keymap.set_override_chords(
                KeyAction::GridCopyPath,
                vec![Chord::key(crate::keymap::KeyName::F14)],
            );
        }
        if scene.starts_with("key_") {
            let mut k = KeyPick::new(own);
            if scene != "key_before" {
                k.select(
                    Chord::key(if scene == "key_unused" {
                        crate::keymap::KeyName::F24
                    } else {
                        crate::keymap::KeyName::F14
                    })
                    .display_name(),
                );
            }
            if scene == "key_overlap" {
                k.remove_peers = true;
            }
            if scene == "key_fixed" {
                k.mode = EntryMode::Text;
                if let controls::KeyboardPickerCell::Disabled(name) =
                    controls::keyboard_picker_navigation_rows()[0][0]
                {
                    k.select(name.into());
                }
            }
            state.small = SmallWindow::KeyPick(k);
        }
        if scene == "full" {
            settings.keymap.set_override_chords(
                own,
                vec![
                    key,
                    Chord::key(crate::keymap::KeyName::F14),
                    Chord::key(crate::keymap::KeyName::F15),
                ],
            );
        }
        if scene == "button" || scene == "direction" {
            state.small = SmallWindow::InputAdd(add(
                &settings,
                &state,
                &target,
                if scene == "button" {
                    route::AssignmentInput::MouseButton
                } else {
                    route::AssignmentInput::Ring
                },
            ));
        }
        if scene.starts_with("draw") {
            let mut a = add(&settings, &state, &target, route::AssignmentInput::Gesture);
            let pattern = if scene == "draw_before" {
                vec![]
            } else if scene == "draw_used" {
                vec![MouseGestureDirection::Up]
            } else {
                vec![
                    MouseGestureDirection::Right,
                    MouseGestureDirection::Up,
                    MouseGestureDirection::Left,
                ]
            };
            a.selected = (!pattern.is_empty()).then(|| change::Input::Gesture(pattern.clone()));
            state.small = SmallWindow::GestureDraw(GestureDraw {
                purpose: GestureUse::Assign,
                add: a,
                points: preview_points(&pattern),
                pattern,
                replace: false,
            });
        }
        if scene == "discard" {
            state.small = SmallWindow::Confirm(Confirm::Discard);
        }
        if scene == "remove" {
            state.small = SmallWindow::Confirm(Confirm::Remove(change::Request::Assign(
                vec![Screen::Grid, Screen::Image]
                    .into_iter()
                    .map(|screen| change::Assignment {
                        destination: change::Destination::Screen(screen),
                        input: change::Input::Button(MouseButtonSlot::Back),
                        choice: change::Choice::None,
                    })
                    .collect(),
            )));
        }
        if visual
            && matches!(
                scene,
                "detail"
                    | "button"
                    | "button_after"
                    | "button_linked"
                    | "button_separate"
                    | "draw_before"
                    | "draw_after"
                    | "draw_used"
            )
        {
            settings
                .keymap
                .remove_override(KeyAction::GridMinimizeWindow);
            let own = KeyAction::ToggleDetachedViewerMode;
            let action = RingActionId::Key(own);
            let target = Target::Key(own);
            settings
                .keymap
                .set_override_chords(own, vec![key, Chord::key(crate::keymap::KeyName::F15)]);
            let mut a = Vec::new();
            for screen in [Screen::Grid, Screen::Image, Screen::Video] {
                for input in [
                    change::Input::Button(MouseButtonSlot::Middle),
                    change::Input::Ring(RingDirection::Down),
                    change::Input::Gesture(vec![
                        MouseGestureDirection::Down,
                        MouseGestureDirection::Right,
                    ]),
                ] {
                    a.push(change::Assignment {
                        destination: change::Destination::Screen(screen),
                        input,
                        choice: change::Choice::Action(action.clone()),
                    });
                }
            }
            a.push(change::Assignment {
                destination: change::Destination::Screen(Screen::Image),
                input: change::Input::Gesture(vec![
                    MouseGestureDirection::Left,
                    MouseGestureDirection::Up,
                ]),
                choice: change::Choice::Action(action),
            });
            settings.ring_shortcuts =
                change::calculate(&settings.ring_shortcuts, &change::Request::Assign(a), OPEN)
                    .expect("visual fixture routes")
                    .settings;
            settings
                .ring_shortcuts
                .set_right_drag_mode(RightDragContext::Grid, RightDragMode::MouseGesture);
            state.selected = Some(target.clone());
            if scene.starts_with("button") {
                if scene == "button_linked" || scene == "button_separate" {
                    settings.ring_shortcuts = change::calculate(
                        &settings.ring_shortcuts,
                        &change::Request::Assign(vec![change::Assignment {
                            destination: change::Destination::Screen(Screen::Image),
                            input: change::Input::Button(MouseButtonSlot::Middle),
                            choice: change::Choice::None,
                        }]),
                        OPEN,
                    )
                    .unwrap()
                    .settings;
                }
                let mut a = add(
                    &settings,
                    &state,
                    &target,
                    route::AssignmentInput::MouseButton,
                );
                if scene == "button_linked" || scene == "button_separate" {
                    a.selected = Some(change::Input::Button(MouseButtonSlot::Middle));
                }
                if scene == "button_separate" {
                    settings.ring_shortcuts = change::calculate(
                        &settings.ring_shortcuts,
                        &change::Request::Assign(vec![change::Assignment {
                            destination: change::Destination::Screen(Screen::PageOverview),
                            input: change::Input::Button(MouseButtonSlot::Middle),
                            choice: change::Choice::Action(RingActionId::ToggleDetachedViewer),
                        }]),
                        OPEN,
                    )
                    .unwrap()
                    .settings;
                }
                if scene == "button_after" {
                    a.selected = Some(change::Input::Button(MouseButtonSlot::Back));
                }
                state.small = SmallWindow::InputAdd(a);
            }
            let gesture_add = add(&settings, &state, &target, route::AssignmentInput::Gesture);
            if let SmallWindow::GestureDraw(g) = &mut state.small {
                g.add = gesture_add;
                g.add.selected =
                    (!g.pattern.is_empty()).then(|| change::Input::Gesture(g.pattern.clone()));
            }
        }
        state.initial = OperationCustomizeBundle::from_settings(&settings);
        state.reveal = state.selected.clone().map(Reveal::Operation);
        Self { settings, state }
    }
    pub fn draw(&mut self, ctx: &egui::Context) {
        let _ = show(
            ctx,
            &mut self.settings,
            &mut self.state,
            !crate::ime_focus::ime_input_active(ctx),
        );
    }
}

fn preview_points(pattern: &[MouseGestureDirection]) -> Vec<egui::Pos2> {
    if pattern.is_empty() {
        return vec![];
    }
    let mut pos = egui::pos2(80.0, 60.0);
    let mut points = vec![pos];
    for direction in pattern {
        pos += match direction {
            MouseGestureDirection::Up => egui::vec2(0.0, -40.0),
            MouseGestureDirection::Down => egui::vec2(0.0, 40.0),
            MouseGestureDirection::Left => egui::vec2(-40.0, 0.0),
            MouseGestureDirection::Right => egui::vec2(40.0, 0.0),
        };
        points.push(pos);
    }
    points
}
