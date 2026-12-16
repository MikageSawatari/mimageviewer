//! Exercise the production inspector, including change propagation and history.
use super::*;

struct SourceEditor {
    context: egui::Context,
    project: Project,
    state: crate::EditorState,
    text: Vec<(String, egui::Rect)>,
    time: f64,
    changed: bool,
}

fn pair_values(modulator: &mut Modulator, pair: ModulatorPair) -> (&mut f32, &mut f32) {
    let (range, floor, ceiling, calibration) = match &mut modulator.source {
        ModulatorSource::BandEnergy {
            range,
            floor,
            ceiling,
            calibration,
            ..
        }
        | ModulatorSource::BandOnset {
            range,
            floor,
            ceiling,
            calibration,
            ..
        } => (range, floor, ceiling, calibration),
    };
    match pair {
        ModulatorPair::Hertz => match range {
            BandRange::Hz { low_hz, high_hz } => (low_hz, high_hz),
            _ => panic!("expected Hz source"),
        },
        ModulatorPair::Percentile => match calibration {
            BandCalibration::Auto {
                low_percentile,
                high_percentile,
            } => (low_percentile, high_percentile),
            _ => panic!("expected automatic calibration"),
        },
        ModulatorPair::Manual => (floor, ceiling),
    }
}

impl SourceEditor {
    fn new(kind: BandSourceKind, pair: ModulatorPair, low: f32, high: f32) -> Self {
        let mut project = musicvideo_core::default_project(10.0);
        let mut modulator = new_band_energy_modulator(&project);
        set_source_kind(&mut modulator.source, kind);
        if matches!(pair, ModulatorPair::Manual) {
            match &mut modulator.source {
                ModulatorSource::BandEnergy { calibration, .. }
                | ModulatorSource::BandOnset { calibration, .. } => {
                    *calibration = BandCalibration::Manual;
                }
            }
        }
        let (saved_low, saved_high) = pair_values(&mut modulator, pair);
        *saved_low = low;
        *saved_high = high;
        project.modulators.push(modulator);
        let mut editor = Self {
            context: crate::test_context(),
            project,
            state: crate::EditorState::default(),
            text: vec![],
            time: 0.0,
            changed: false,
        };
        editor
            .state
            .set_inspector_tab(crate::InspectorTab::Modulators);
        // Settle the production collapsing headers and scroll layout.
        for _ in 0..3 {
            editor.frame(vec![]);
        }
        assert!(!editor.changed);
        assert_eq!(editor.state.history_depths(), (0, 0));
        editor
    }

    fn values(&mut self, pair: ModulatorPair) -> (f32, f32) {
        let (low, high) = pair_values(&mut self.project.modulators[0], pair);
        (*low, *high)
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 0.1;
        let context = self.context.clone();
        let output = crate::headless_paint_output(context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 1400.0),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |context| {
                let mut frame = self
                    .state
                    .begin_frame(context, &mut self.project)
                    .properties();
                egui::CentralPanel::default().show(context, |ui| {
                    frame.inspector(ui, 0.0, &[], &[]);
                });
                self.changed = frame.finish().project_changed;
            },
        ));
        fn collect(shape: &egui::Shape, text: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(shape) => text.push((
                    shape.galley.text().to_owned(),
                    shape.galley.rect.translate(shape.pos.to_vec2()),
                )),
                egui::Shape::Vec(shapes) => {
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

    fn click(&mut self, pos: egui::Pos2) {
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
        self.frame(vec![]);
    }

    fn focus_value(&mut self, value: f32) {
        let pos = self
            .text
            .iter()
            .find(|(text, _)| text.parse::<f32>() == Ok(value))
            .unwrap_or_else(|| panic!("missing numeric value {value}: {:?}", self.text))
            .1
            .center();
        self.click(pos);
        let id = self
            .context
            .memory(|memory| memory.focused())
            .expect("numeric focus");
        let mut state = egui::text_edit::TextEditState::load(&self.context, id)
            .expect("production numeric text editor");
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(100),
            )));
        state.store(&self.context, id);
    }

    fn assert_text(&self, partial: &str) {
        assert!(
            self.text.iter().any(|(text, _)| text == partial),
            "partial {partial:?} was replaced: {:?}",
            self.text
        );
    }

    fn type_text(&mut self, text: &str) {
        let mut partial = String::new();
        for character in text.chars() {
            partial.push(character);
            self.frame(vec![egui::Event::Text(character.to_string())]);
            self.assert_text(&partial);
            self.frame(vec![]);
            self.assert_text(&partial);
        }
    }

    fn blur(&mut self) {
        self.context.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        self.frame(vec![]);
        self.frame(vec![]);
    }
}

#[test]
fn source_editor_pair_inputs_keep_partial_text_and_sibling_in_actual_inspector() {
    for kind in [BandSourceKind::Energy, BandSourceKind::Onset] {
        for (pair, low, high, low_text, high_text) in [
            (ModulatorPair::Hertz, 40.0, 120.0, "250", "25.5"),
            (ModulatorPair::Percentile, 50.0, 95.0, "99.9", "25.5"),
            (ModulatorPair::Manual, 0.3, 0.8, ".9", ".25"),
        ] {
            for (side, text) in [(PairSide::Low, low_text), (PairSide::High, high_text)] {
                let mut editor = SourceEditor::new(kind, pair, low, high);
                let (value, sibling) = match side {
                    PairSide::Low => (low, high),
                    PairSide::High => (high, low),
                };
                let bounds = pair.edit_range(side, sibling).unwrap();
                editor.focus_value(value);
                let mut partial = String::new();
                let mut expected = value;
                for character in text.chars() {
                    partial.push(character);
                    editor.frame(vec![egui::Event::Text(character.to_string())]);
                    if let Ok(input) = partial.parse::<f64>() {
                        expected = input.clamp(*bounds.start() as f64, *bounds.end() as f64) as f32;
                    }
                    for _ in 0..2 {
                        editor.assert_text(&partial);
                        let expected_pair = match side {
                            PairSide::Low => (expected, sibling),
                            PairSide::High => (sibling, expected),
                        };
                        assert_eq!(editor.values(pair), expected_pair);
                        editor.frame(vec![]);
                    }
                }
                editor.blur();
                assert!(!editor.changed);
                assert_eq!(editor.state.history_depths(), (1, 0));
                assert!(editor.state.undo(&mut editor.project));
                assert_eq!(editor.values(pair), (low, high));
            }
        }
    }
}

#[test]
fn source_editor_manual_undo_sibling_then_blur_keeps_redo_through_finish() {
    for kind in [BandSourceKind::Energy, BandSourceKind::Onset] {
        // Each attempted value is clamped back to the unchanged edited side.
        // A leading '.' is essential: typing '0' would create its own edit.
        for (side, low, high, sibling_text, attempted) in [
            (PairSide::Low, 0.5, 0.8, ".501", ".9"),
            (PairSide::High, 0.2, 0.5, ".499", ".1"),
        ] {
            let mut editor = SourceEditor::new(kind, ModulatorPair::Manual, low, high);
            editor.focus_value(match side {
                PairSide::Low => high,
                PairSide::High => low,
            });
            editor.type_text(sibling_text);
            editor.blur();
            assert_eq!(editor.state.history_depths(), (1, 0));
            let constrained = editor.project.clone();
            editor.focus_value(match side {
                PairSide::Low => low,
                PairSide::High => high,
            });
            editor.type_text(attempted);
            assert_eq!(editor.project, constrained);
            assert_eq!(editor.state.history_depths(), (1, 0));
            assert!(
                editor
                    .state
                    .undo_in_context(&editor.context, &mut editor.project)
            );
            assert_eq!(editor.values(ModulatorPair::Manual), (low, high));
            assert_eq!(editor.state.history_depths(), (0, 1));
            // The actual inspector and finish run on both lost-focus passes.
            editor.blur();
            assert!(!editor.changed);
            assert_eq!(editor.values(ModulatorPair::Manual), (low, high));
            assert_eq!(editor.state.history_depths(), (0, 1));
            assert!(
                editor
                    .state
                    .redo_in_context(&editor.context, &mut editor.project)
            );
            assert_eq!(editor.project, constrained);
            assert_eq!(editor.state.history_depths(), (1, 0));
        }
    }
}

#[test]
fn hz_note_conversion_uses_the_normalized_saved_pair() {
    let ordered = hz_range_to_midi(220.0, 880.0);
    assert_eq!(ordered, (57, 81));
    assert_eq!(hz_range_to_midi(880.0, 220.0), ordered);
    // Preserve the existing midpoint behavior for an ordered sub-semitone band.
    assert_eq!(hz_range_to_midi(441.0, 442.0), (69, 69));

    let mut editor = SourceEditor::new(BandSourceKind::Energy, ModulatorPair::Hertz, 880.0, 220.0);
    assert_eq!(editor.values(ModulatorPair::Hertz), (880.0, 220.0));
    let pos = editor
        .text
        .iter()
        .find(|(text, _)| text == "音名")
        .unwrap()
        .1
        .center();
    editor.click(pos);
    match editor.project.modulators[0].source {
        ModulatorSource::BandEnergy {
            range:
                BandRange::Semitone {
                    low_midi,
                    high_midi,
                },
            ..
        } => {
            assert_eq!((low_midi, high_midi), ordered);
        }
        _ => panic!("Hz-to-note radio did not convert the source"),
    }
    assert_eq!(editor.state.history_depths(), (1, 0));
}
