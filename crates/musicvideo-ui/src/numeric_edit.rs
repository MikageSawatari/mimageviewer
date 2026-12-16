//! Pair constraints belong in the setter so DragValue remembers the stored
//! boundary value while preserving the user's partial text.
use std::ops::RangeInclusive;

pub(crate) fn set_bounded(value: &mut f32, input: f64, bounds: Option<&RangeInclusive<f32>>) {
    if let Some(bounds) = bounds.filter(|_| input.is_finite()) {
        *value = input.clamp(*bounds.start() as f64, *bounds.end() as f64) as f32;
    }
}

pub(crate) fn drag_value<'a>(
    value: &'a mut f32,
    bounds: Option<RangeInclusive<f32>>,
) -> egui::DragValue<'a> {
    egui::DragValue::from_get_set(move |input| {
        if let Some(input) = input {
            set_bounded(value, input, bounds.as_ref());
        }
        *value as f64
    })
    .clamp_existing_to_range(false)
}

pub(crate) fn slider<'a>(
    value: &'a mut f32,
    bounds: Option<RangeInclusive<f32>>,
    absolute: RangeInclusive<f64>,
) -> egui::Slider<'a> {
    egui::Slider::from_get_set(absolute, move |input| {
        if let Some(input) = input {
            set_bounded(value, input, bounds.as_ref());
        }
        *value as f64
    })
    .clamping(egui::SliderClamping::Edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use musicvideo_core::{ModulatorPair, PairSide};

    struct Input {
        ctx: egui::Context,
        value: f32,
        bounds: Option<RangeInclusive<f32>>,
        absolute: RangeInclusive<f64>,
        slider: bool,
        id: egui::Id,
        rect: egui::Rect,
        text: Vec<String>,
        changed: bool,
        time: f64,
    }

    impl Input {
        fn new(
            value: f32,
            bounds: Option<RangeInclusive<f32>>,
            absolute: RangeInclusive<f64>,
            slider: bool,
        ) -> Self {
            let mut input = Self {
                ctx: crate::test_context(),
                value,
                bounds,
                absolute,
                slider,
                id: egui::Id::NULL,
                rect: egui::Rect::NOTHING,
                text: vec![],
                changed: false,
                time: 0.0,
            };
            input.frame(vec![]);
            input
        }
        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.1;
            let output = crate::headless_paint_output(self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600.0, 200.0),
                    )),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let response = if self.slider {
                            ui.add(slider(
                                &mut self.value,
                                self.bounds.clone(),
                                self.absolute.clone(),
                            ))
                        } else {
                            ui.add(
                                drag_value(&mut self.value, self.bounds.clone())
                                    .range(self.absolute.clone())
                                    .speed(0.01),
                            )
                        };
                        self.id = response.id;
                        self.rect = response.rect;
                        self.changed = response.changed();
                        let _ = ui.button("Outside");
                    });
                },
            ));
            fn collect(shape: &egui::epaint::Shape, text: &mut Vec<String>) {
                match shape {
                    egui::epaint::Shape::Text(shape) => text.push(shape.galley.text().to_owned()),
                    egui::epaint::Shape::Vec(shapes) => {
                        for shape in shapes {
                            collect(shape, text);
                        }
                    }
                    _ => {}
                }
            }
            self.text.clear();
            for shape in output.shapes {
                collect(&shape.shape, &mut self.text);
            }
        }
        fn focus(&mut self) {
            if self.slider {
                let pos = egui::pos2(self.rect.right() - 3.0, self.rect.center().y);
                for pressed in [true, false] {
                    self.frame(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                }
            } else {
                self.ctx.memory_mut(|memory| memory.request_focus(self.id));
                self.frame(vec![]);
            }
            let id = self
                .ctx
                .memory(|memory| memory.focused())
                .expect("numeric text focus");
            let mut state = egui::text_edit::TextEditState::load(&self.ctx, id).unwrap();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(100),
                )));
            state.store(&self.ctx, id);
        }
        fn type_text(&mut self, text: &str) {
            self.focus();
            let mut partial = String::new();
            for character in text.chars() {
                partial.push(character);
                self.frame(vec![egui::Event::Text(character.to_string())]);
                self.frame(vec![]);
                assert!(
                    self.text.contains(&partial),
                    "partial {partial:?}, painted {:?}",
                    self.text
                );
            }
        }
    }

    #[test]
    fn modulator_numeric_pair_handlers_keep_partial_text_and_stop_at_sibling() {
        for (pair, sibling, value, absolute, text, is_slider) in [
            (
                ModulatorPair::Hertz,
                40.0,
                120.0,
                1.0..=24_000.0,
                "25.5",
                false,
            ),
            (
                ModulatorPair::Percentile,
                50.0,
                95.0,
                1.0..=100.0,
                "25.5",
                false,
            ),
            (ModulatorPair::Manual, 0.3, 0.8, 0.001..=1.0, "0.25", true),
        ] {
            let bounds = pair.edit_range(PairSide::High, sibling).unwrap();
            let boundary = *bounds.start();
            let mut input = Input::new(value, Some(bounds), absolute, is_slider);
            input.type_text(text);
            assert_eq!(input.value, boundary);
            // Leaving the field redraws the stored boundary, without rewriting it.
            input.ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
            input.frame(vec![]);
            input.frame(vec![]);
            assert_eq!(input.value, boundary);
            assert!(!input.changed);
        }
    }

    #[test]
    fn pair_handlers_do_not_write_on_display_or_empty_bounds() {
        for slider_widget in [false, true] {
            let empty = if slider_widget {
                // This saved manual pair is valid but narrower than the edit gap.
                (
                    0.0005,
                    ModulatorPair::Manual.edit_range(PairSide::Low, 0.0006),
                    0.0..=0.999,
                )
            } else {
                (
                    1.005,
                    ModulatorPair::Hertz.edit_range(PairSide::Low, 1.006),
                    1.0..=24_000.0,
                )
            };
            assert!(empty.1.is_none());
            for (value, bounds, absolute) in [(30_000.0, Some(1.0..=99.99), 1.0..=24_000.0), empty]
            {
                let mut input = Input::new(value, bounds, absolute, slider_widget);
                input.frame(vec![]);
                assert_eq!(input.value, value);
                assert!(!input.changed);
                if input.bounds.is_none() {
                    input.type_text("9");
                    assert_eq!(input.value, value);
                    assert!(!input.changed);
                    use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
                    let numeric_id = input.ctx.memory(|memory| memory.focused()).unwrap();
                    for (action, data) in [
                        (Action::Increment, None),
                        (Action::Decrement, None),
                        (Action::SetValue, Some(ActionData::NumericValue(9.0))),
                    ] {
                        input.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
                            action,
                            target_tree: TreeId::ROOT,
                            target_node: numeric_id.accesskit_id(),
                            data,
                        })]);
                        assert_eq!(input.value, value);
                        assert!(!input.changed);
                    }
                    for key in [egui::Key::ArrowUp, egui::Key::ArrowDown] {
                        for pressed in [true, false] {
                            input.frame(vec![egui::Event::Key {
                                key,
                                physical_key: None,
                                pressed,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            }]);
                            assert_eq!(input.value, value);
                            assert!(!input.changed);
                        }
                    }
                    input
                        .ctx
                        .memory_mut(|memory| memory.surrender_focus(numeric_id));
                    input.frame(vec![]);
                    // The Slider's right edge is its numeric DragValue; the
                    // left part is the rail. Exercise both, in both directions.
                    let numeric = if slider_widget {
                        egui::pos2(input.rect.right() - 3.0, input.rect.center().y)
                    } else {
                        input.rect.center()
                    };
                    let mut starts = vec![numeric];
                    if slider_widget {
                        starts.push(egui::pos2(input.rect.left() + 50.0, input.rect.center().y));
                    }
                    for start in starts {
                        for delta in [-500.0, 500.0] {
                            input.frame(vec![
                                egui::Event::PointerMoved(start),
                                egui::Event::PointerButton {
                                    pos: start,
                                    button: egui::PointerButton::Primary,
                                    pressed: true,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ]);
                            assert_eq!(input.value, value);
                            assert!(!input.changed);
                            let end = start + egui::vec2(delta, 0.0);
                            input.frame(vec![egui::Event::PointerMoved(end)]);
                            assert_eq!(input.value, value);
                            assert!(!input.changed);
                            input.frame(vec![egui::Event::PointerButton {
                                pos: end,
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                modifiers: egui::Modifiers::NONE,
                            }]);
                            assert_eq!(input.value, value);
                            assert!(!input.changed);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn gradient_position_handler_keeps_row_identity_at_neighbor() {
        let mut input = Input::new(0.1, Some(0.0..=0.8), 0.0..=1.0, false);
        input.type_text("0.9");
        assert_eq!(input.value, 0.8);
    }
    #[test]
    fn modulator_pair_arrows_accessibility_and_drags_stop_at_sibling() {
        use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
        for slider_widget in [false, true] {
            let bounds = ModulatorPair::Manual
                .edit_range(PairSide::Low, 0.501)
                .unwrap();
            let boundary = *bounds.end();
            let mut input = Input::new(boundary, Some(bounds), 0.0..=0.999, slider_widget);
            for (action, data) in [
                (Action::Increment, None),
                (Action::SetValue, Some(ActionData::NumericValue(0.9))),
            ] {
                input.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action,
                    target_tree: TreeId::ROOT,
                    target_node: input.id.accesskit_id(),
                    data,
                })]);
                assert_eq!(input.value, boundary);
                assert!(!input.changed);
            }
            input.focus();
            input.frame(vec![egui::Event::Key {
                key: egui::Key::ArrowUp,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            assert_eq!(input.value, boundary);
            assert!(!input.changed);
            input.ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
            input.frame(vec![]);
            let start = if slider_widget {
                egui::pos2(input.rect.left() + 50.0, input.rect.center().y)
            } else {
                input.rect.center()
            };
            input.frame(vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            let end = start + egui::vec2(500.0, 0.0);
            input.frame(vec![egui::Event::PointerMoved(end)]);
            assert_eq!(input.value, boundary);
            input.frame(vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        let sibling = 0.299_f32;
        let bounds = ModulatorPair::Manual
            .edit_range(PairSide::High, sibling)
            .unwrap();
        let boundary = *bounds.start();
        // The production bound is f32 addition, not the rounded decimal 0.3.
        assert_eq!(boundary, sibling + 0.001_f32);
        assert!(boundary < 0.3_f32);
        let mut input = Input::new(0.3, Some(bounds), 0.001..=1.0, false);
        input.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::Decrement,
            target_tree: TreeId::ROOT,
            target_node: input.id.accesskit_id(),
            data: None,
        })]);
        assert_eq!(input.value, boundary);
        assert!(
            input.changed,
            "decrement moves from decimal 0.3 to the f32 boundary"
        );
        assert_eq!(
            musicvideo_core::normalized_modulator_pair(sibling, input.value),
            (sibling, boundary)
        );
    }

    #[test]
    fn mv_undo_restores_sibling_without_replaying_old_numeric_text_or_losing_redo() {
        use musicvideo_core::{ModulatorSource, default_project, new_band_energy_modulator};
        fn manual_values(project: &mut musicvideo_core::Project) -> (&mut f32, &mut f32) {
            match &mut project.modulators[0].source {
                ModulatorSource::BandEnergy { floor, ceiling, .. }
                | ModulatorSource::BandOnset { floor, ceiling, .. } => (floor, ceiling),
            }
        }
        let mut project = default_project(10.0);
        let modulator = new_band_energy_modulator(&project);
        project.modulators.push(modulator);
        let (floor, ceiling) = manual_values(&mut project);
        *floor = 0.5;
        *ceiling = 0.8;
        let mut state = crate::EditorState::default();
        let checkpoint = state.begin_external_edit(&project);
        *manual_values(&mut project).1 = 0.501;
        assert!(state.finish_external_edit(&project, checkpoint));
        let mut input = Input::new(
            0.5,
            ModulatorPair::Manual.edit_range(PairSide::Low, 0.501),
            0.0..=0.999,
            true,
        );
        input.type_text("0.9");
        assert_eq!(input.value, 0.5);
        assert!(state.undo(&mut project));
        assert!(state.can_redo());
        let ceiling = *manual_values(&mut project).1;
        assert_eq!(ceiling, 0.8);
        input.bounds = ModulatorPair::Manual.edit_range(PairSide::Low, ceiling);
        let checkpoint = state.begin_external_edit(&project);
        input.ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        input.frame(vec![]);
        input.frame(vec![]);
        *manual_values(&mut project).0 = input.value;
        assert_eq!(input.value, 0.5);
        assert!(!state.finish_external_edit(&project, checkpoint));
        assert!(state.can_redo());
        assert!(state.redo(&mut project));
        assert_eq!(*manual_values(&mut project).1, 0.501);
    }
}
