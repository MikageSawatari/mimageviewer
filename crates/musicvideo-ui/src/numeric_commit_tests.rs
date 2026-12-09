//! Real modulator/gradient widgets: coupled values publish only on numeric commit.
use super::*;
use egui::{Event, Key, Modifiers, Pos2, Rect};
use musicvideo_core::{BandCalibration, BandRange, ModulatorSource, new_band_energy_modulator};
use std::cell::RefCell;

#[derive(Clone)]
struct Record {
    field: &'static str,
    index: usize,
    rect: Rect,
}

thread_local! {
    static RECORDS: RefCell<Option<Vec<Record>>> = const { RefCell::new(None) };
}

pub(crate) fn record(field: &'static str, index: usize, response: &egui::Response) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(records) = records {
            records.push(Record {
                field,
                index,
                rect: response.rect,
            });
        }
    });
}

#[derive(Clone, Copy, Debug)]
enum Field {
    HzLow,
    HzHigh,
    PercentLow,
    PercentHigh,
    Floor,
    Ceiling,
    Gradient(usize),
}

const FIELDS: [Field; 8] = [
    Field::HzLow,
    Field::HzHigh,
    Field::PercentLow,
    Field::PercentHigh,
    Field::Floor,
    Field::Ceiling,
    Field::Gradient(0),
    Field::Gradient(1),
];

impl Field {
    fn record_key(self) -> (&'static str, usize) {
        match self {
            Self::HzLow => ("hz_low", 0),
            Self::HzHigh => ("hz_high", 0),
            Self::PercentLow => ("percent_low", 0),
            Self::PercentHigh => ("percent_high", 0),
            Self::Floor => ("manual_floor", 0),
            Self::Ceiling => ("manual_ceiling", 0),
            Self::Gradient(index) => ("gradient_stop", index),
        }
    }

    fn input(self) -> &'static str {
        match self {
            Self::HzLow => "250",
            Self::HzHigh => "150",
            Self::PercentLow => "95",
            Self::PercentHigh => "25",
            Self::Floor => "0.9",
            Self::Ceiling => "0.25",
            Self::Gradient(0) => "0.9",
            Self::Gradient(_) => "0.05",
        }
    }

    fn expected(self) -> Vec<f32> {
        match self {
            Self::HzLow => vec![250.0, 250.01],
            Self::HzHigh => vec![200.0, 200.01],
            Self::PercentLow => vec![95.0, 95.1],
            Self::PercentHigh => vec![50.0, 50.1],
            Self::Floor => vec![0.9, 0.901],
            Self::Ceiling => vec![0.4, 0.401],
            Self::Gradient(0) => vec![0.8, 0.9],
            Self::Gradient(_) => vec![0.05, 0.1],
        }
    }
}

struct Harness {
    context: egui::Context,
    project: Project,
    editor_state: EditorState,
    stops: GradientStops,
    field: Field,
    output: egui::FullOutput,
    records: Vec<Record>,
    blur: Rect,
    time: f64,
    changes: usize,
}

impl Harness {
    fn new(field: Field) -> Self {
        let mut project = musicvideo_core::default_project(10.0);
        let mut modulator = new_band_energy_modulator(&project);
        let (range, calibration, floor, ceiling) = match &mut modulator.source {
            ModulatorSource::BandEnergy {
                range,
                calibration,
                floor,
                ceiling,
                ..
            }
            | ModulatorSource::BandOnset {
                range,
                calibration,
                floor,
                ceiling,
                ..
            } => (range, calibration, floor, ceiling),
        };
        *range = if matches!(field, Field::HzHigh) {
            BandRange::Hz {
                low_hz: 200.0,
                high_hz: 400.0,
            }
        } else {
            BandRange::Hz {
                low_hz: 40.0,
                high_hz: 200.0,
            }
        };
        *floor = if matches!(field, Field::Ceiling) {
            0.4
        } else {
            0.1
        };
        *ceiling = 0.8;
        *calibration = match field {
            Field::PercentLow => BandCalibration::Auto {
                low_percentile: 10.0,
                high_percentile: 90.0,
            },
            Field::PercentHigh => BandCalibration::Auto {
                low_percentile: 50.0,
                high_percentile: 90.0,
            },
            _ => BandCalibration::Manual,
        };
        project.modulators = vec![modulator];
        let mut editor_state = EditorState::default();
        editor_state.reset_for_project(&project);
        editor_state.set_inspector_tab(InspectorTab::Modulators);
        let mut result = Self {
            context: crate::test_context(),
            project,
            editor_state,
            stops: GradientStops::new(vec![
                GradientStop {
                    position: 0.1,
                    color: Rgba8::new(10, 20, 30, 255),
                },
                GradientStop {
                    position: 0.8,
                    color: Rgba8::new(40, 50, 60, 255),
                },
            ])
            .unwrap(),
            field,
            output: Default::default(),
            records: Vec::new(),
            blur: Rect::NOTHING,
            time: 0.0,
            changes: 0,
        };
        for _ in 0..3 {
            result.frame(Vec::new());
        }
        assert_eq!(result.changes, 0, "valid starting fixture: {field:?}");
        result
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        RECORDS.with_borrow_mut(|records| *records = Some(Vec::new()));
        self.output = crate::headless_paint_output(self.context.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1100.0, 1600.0))),
                events,
                time: Some(self.time),
                ..Default::default()
            },
            |context| {
                RECORDS.with_borrow_mut(|records| records.as_mut().unwrap().clear());
                egui::CentralPanel::default().show(context, |ui| {
                    // Keep the blur target outside the inspector's fill-height ScrollArea.
                    self.blur = ui.button("Finish editing").rect;
                    let changed = if matches!(self.field, Field::Gradient(_)) {
                        edit_gradient_stops(ui, &mut self.stops)
                    } else {
                        let prepared = self.editor_state.begin_frame(ui.ctx(), &mut self.project);
                        let mut properties = prepared.properties();
                        properties.inspector(ui, 0.0, &[], &[]);
                        properties.finish().project_changed
                    };
                    self.changes += usize::from(changed);
                });
            },
        ));
        self.records = RECORDS.with_borrow_mut(|records| records.take().unwrap());
    }

    fn model(&self) -> Vec<f32> {
        if matches!(self.field, Field::Gradient(_)) {
            return self
                .stops
                .as_slice()
                .iter()
                .map(|stop| stop.position)
                .collect();
        }
        let (range, calibration, floor, ceiling) = match &self.project.modulators[0].source {
            ModulatorSource::BandEnergy {
                range,
                calibration,
                floor,
                ceiling,
                ..
            }
            | ModulatorSource::BandOnset {
                range,
                calibration,
                floor,
                ceiling,
                ..
            } => (range, calibration, floor, ceiling),
        };
        match self.field {
            Field::HzLow | Field::HzHigh => {
                let BandRange::Hz { low_hz, high_hz } = range else {
                    unreachable!()
                };
                vec![*low_hz, *high_hz]
            }
            Field::PercentLow | Field::PercentHigh => {
                let BandCalibration::Auto {
                    low_percentile,
                    high_percentile,
                } = calibration
                else {
                    unreachable!()
                };
                vec![*low_percentile, *high_percentile]
            }
            Field::Floor | Field::Ceiling => vec![*floor, *ceiling],
            Field::Gradient(_) => unreachable!(),
        }
    }

    fn record(&self) -> &Record {
        let (field, index) = self.field.record_key();
        let mut matching = self
            .records
            .iter()
            .filter(|record| record.field == field && record.index == index);
        let record = matching.next().expect("real numeric control rendered");
        assert!(matching.next().is_none(), "one target numeric control");
        record
    }

    fn pointer(&mut self, pos: Pos2, pressed: bool) {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }

    fn focus(&mut self) -> egui::Id {
        let rect = self.record().rect;
        let pos = if matches!(self.field, Field::Floor | Field::Ceiling) {
            let initial = self.model()[usize::from(matches!(self.field, Field::Ceiling))];
            let mut values = Vec::new();
            fn collect(shape: &egui::Shape, outer: Rect, value: f32, out: &mut Vec<Rect>) {
                match shape {
                    egui::Shape::Text(text) => {
                        let rect = text.galley.rect.translate(text.pos.to_vec2());
                        if outer.contains(rect.center())
                            && text
                                .galley
                                .text()
                                .parse::<f32>()
                                .is_ok_and(|parsed| (parsed - value).abs() < 1e-5)
                        {
                            out.push(rect);
                        }
                    }
                    egui::Shape::Vec(children) => {
                        for shape in children {
                            collect(shape, outer, value, out);
                        }
                    }
                    _ => {}
                }
            }
            for shape in &self.output.shapes {
                collect(&shape.shape, rect, initial, &mut values);
            }
            assert_eq!(
                values.len(),
                1,
                "one painted numeric value for {:?}",
                self.field
            );
            values[0].center()
        } else {
            rect.center()
        };
        self.pointer(pos, true);
        self.pointer(pos, false);
        self.frame(Vec::new());
        let id = self
            .context
            .memory(|memory| memory.focused())
            .expect("numeric editor focused");
        self.key(Key::A, Modifiers::COMMAND);
        assert_eq!(self.context.memory(|memory| memory.focused()), Some(id));
        id
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }

    fn type_without_publishing(&mut self) {
        let initial = self.model();
        let id = self.focus();
        for character in self.field.input().chars() {
            self.frame(vec![Event::Text(character.to_string())]);
            self.frame(Vec::new());
            assert_eq!(
                self.model(),
                initial,
                "{:?}: typing {character:?} must not publish",
                self.field
            );
            assert_eq!(
                self.changes, 0,
                "{:?}: no changed/undo/preview admission while typing",
                self.field
            );
            assert!(
                !self.editor_state.can_undo(),
                "{:?}: typing must not create project undo",
                self.field
            );
            assert_eq!(self.context.memory(|memory| memory.focused()), Some(id));
        }
    }

    fn assert_committed(&self) {
        let expected = self.field.expected();
        let actual = self.model();
        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.iter().zip(&expected) {
            assert!(
                (*actual - *expected).abs() < 2e-4,
                "{:?}: committed/normalized {actual}, expected {expected}",
                self.field
            );
        }
        assert_eq!(
            self.changes, 1,
            "{:?}: one change after numeric commit",
            self.field
        );
    }

    fn assert_undo_restores(&mut self, initial: &[f32]) {
        if !matches!(self.field, Field::Gradient(_)) {
            assert!(self.editor_state.can_undo());
            assert!(self.editor_state.undo(&mut self.project));
            assert_eq!(self.model().as_slice(), initial);
            assert!(
                !self.editor_state.can_undo(),
                "one committed numeric edit is one project undo"
            );
        }
    }
}

#[test]
fn numeric_commit_musicvideo_coupled_fields_publish_once_on_enter() {
    for field in FIELDS {
        let mut harness = Harness::new(field);
        let initial = harness.model();
        harness.type_without_publishing();
        harness.key(Key::Enter, Modifiers::NONE);
        harness.frame(Vec::new());
        harness.assert_committed();
        harness.assert_undo_restores(&initial);
    }
}

#[test]
fn numeric_commit_musicvideo_coupled_fields_cancel_on_escape() {
    for field in FIELDS {
        let mut harness = Harness::new(field);
        let initial = harness.model();
        harness.type_without_publishing();
        harness.key(Key::Escape, Modifiers::NONE);
        harness.frame(Vec::new());
        assert_eq!(
            harness.model(),
            initial,
            "{field:?}: Escape cancels the whole draft"
        );
        assert_eq!(harness.changes, 0);
        assert!(!harness.editor_state.can_undo());
    }
}

#[test]
fn numeric_commit_musicvideo_coupled_fields_publish_once_on_blur() {
    for field in FIELDS {
        let mut harness = Harness::new(field);
        let initial = harness.model();
        harness.type_without_publishing();
        let pos = harness.blur.center();
        harness.pointer(pos, true);
        harness.pointer(pos, false);
        harness.frame(Vec::new());
        harness.assert_committed();
        harness.assert_undo_restores(&initial);
    }
}

#[test]
fn numeric_commit_musicvideo_drag_and_slider_rail_remain_immediate() {
    for field in FIELDS {
        let mut harness = Harness::new(field);
        let initial = harness.model();
        let rect = harness.record().rect;
        let pos = if matches!(field, Field::Floor | Field::Ceiling) {
            egui::pos2(rect.left() + 30.0, rect.center().y)
        } else {
            rect.center()
        };
        harness.pointer(pos, true);
        harness.frame(vec![Event::PointerMoved(pos + egui::vec2(40.0, 0.0))]);
        assert_ne!(
            harness.model(),
            initial,
            "{field:?}: drag must publish before pointer release"
        );
        assert!(harness.changes > 0);
        harness.pointer(pos + egui::vec2(40.0, 0.0), false);
    }
}

#[test]
fn numeric_commit_musicvideo_ime_commit_keeps_numeric_draft_until_enter() {
    for field in [Field::HzHigh, Field::Ceiling, Field::Gradient(0)] {
        let mut harness = Harness::new(field);
        let initial = harness.model();
        let id = harness.focus();
        for event in [
            egui::ImeEvent::Enabled,
            egui::ImeEvent::Preedit {
                text: field.input().to_owned(),
                active_range_chars: None,
            },
            egui::ImeEvent::Commit(field.input().to_owned()),
            egui::ImeEvent::Disabled,
        ] {
            harness.frame(vec![Event::Ime(event)]);
            assert_eq!(
                harness.model(),
                initial,
                "{field:?}: IME commits text, not the numeric model"
            );
            assert_eq!(harness.changes, 0);
            assert_eq!(harness.context.memory(|memory| memory.focused()), Some(id));
        }
        harness.key(Key::Enter, Modifiers::NONE);
        harness.frame(Vec::new());
        harness.assert_committed();
        harness.assert_undo_restores(&initial);
    }
}
