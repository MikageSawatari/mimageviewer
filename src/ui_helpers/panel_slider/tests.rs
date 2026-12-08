use super::*;

struct InputTest {
    ctx: egui::Context,
    value: u8,
    default: Option<u8>,
    enabled: bool,
    step: f64,
    preceding_row: bool,
    changed: bool,
    dragged: bool,
    frame: u64,
    record: Option<PanelSliderRecord>,
    text: Vec<String>,
    knob: Option<egui::Pos2>,
}

fn collect_shapes(
    shape: &egui::Shape,
    rail: egui::Rect,
    text: &mut Vec<String>,
    knob: &mut Option<egui::Pos2>,
) {
    match shape {
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                collect_shapes(shape, rail, text, knob);
            }
        }
        egui::Shape::Text(shape) => text.push(shape.galley.job.text.clone()),
        egui::Shape::Circle(shape) if rail.contains(shape.center) && shape.radius >= 4.0 => {
            *knob = Some(shape.center)
        }
        _ => {}
    }
}

impl InputTest {
    fn new(default: Option<u8>) -> Self {
        let mut test = Self {
            ctx: egui::Context::default(),
            value: 40,
            default,
            enabled: true,
            step: 1.0,
            preceding_row: false,
            changed: false,
            dragged: false,
            frame: 0,
            record: None,
            text: Vec::new(),
            knob: None,
        };
        test.frame(Vec::new());
        test.frame(Vec::new());
        test
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        self.frame += 1;
        let ctx = self.ctx.clone();
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500.0, 250.0),
                )),
                time: Some(self.frame as f64 / 60.0),
                events,
                ..Default::default()
            },
            |ui| {
                begin_panel_slider_recording();
                if self.preceding_row {
                    ui.label("Before");
                }
                let mut slider = PanelSlider::new(&mut self.value, 0..=200)
                    .accessibility_label("Value")
                    .step_by(self.step);
                if let Some(default) = self.default {
                    slider = slider.reset_to(default);
                }
                let response = ui.add_enabled(self.enabled, slider);
                self.changed = response.changed();
                self.dragged = response.dragged();
                self.record = take_panel_slider_records().pop();
            },
        );
        self.text.clear();
        self.knob = None;
        let rail = self.record.as_ref().unwrap().rail_rect;
        for shape in &output.shapes {
            collect_shapes(&shape.shape, rail, &mut self.text, &mut self.knob);
        }
        output.drop_without_applying_deltas();
    }

    fn click(&mut self, pos: egui::Pos2) {
        self.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        self.frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
    }

    fn double_click(&mut self, pos: egui::Pos2) {
        self.click(pos);
        self.click(pos);
    }

    fn edit(&mut self) -> egui::Id {
        let rect = self.record.as_ref().unwrap().rect;
        self.click(egui::pos2(rect.right() - 5.0, rect.center().y));
        self.ctx
            .memory(|memory| memory.focused())
            .expect("number click enters editing")
    }
}

#[test]
fn panel_slider_knob_and_rail_double_click_reset_and_report_change() {
    for on_knob in [true, false] {
        let mut test = InputTest::new(Some(100));
        let rail = test.record.as_ref().unwrap().rail_rect;
        let pos = if on_knob {
            test.knob.expect("the painted slider handle must be found")
        } else {
            egui::pos2(rail.right() - 10.0, rail.center().y)
        };
        test.double_click(pos);
        assert_eq!(test.value, 100, "knob={on_knob}");
        assert!(test.changed, "reset must reach adjustment bookkeeping");
    }
}

#[test]
fn panel_slider_number_double_click_edits_without_reset() {
    let mut test = InputTest::new(Some(100));
    let rect = test.record.as_ref().unwrap().rect;
    test.double_click(egui::pos2(rect.right() - 5.0, rect.center().y));
    assert_eq!(test.value, 40);
    assert!(test.ctx.memory(|memory| memory.focused().is_some()));
    assert!(!test.changed);
}

#[test]
fn panel_slider_without_default_and_disabled_slider_do_not_reset() {
    for default in [None, Some(100)] {
        let mut test = InputTest::new(default);
        if default.is_some() {
            test.enabled = false;
            test.frame(Vec::new());
        }
        let knob = test.knob.expect("painted handle");
        test.double_click(knob);
        assert_eq!(test.value, 40);
        assert!(!test.changed);
    }
}

#[test]
fn panel_slider_step_input_keeps_text_and_focus_when_preceding_row_changes() {
    let mut test = InputTest::new(Some(100));
    test.step = 5.0;
    test.frame(Vec::new());
    let id = test.record.as_ref().unwrap().id;
    let editor = test.edit();
    test.preceding_row = true;
    test.frame(vec![egui::Event::Text("2".into())]);
    assert_eq!(test.value, 0, "step rounding is immediate");
    assert!(
        test.text.iter().any(|text| text == "2"),
        "rounding must preserve the partial text: {:?}",
        test.text
    );
    assert_eq!(test.ctx.memory(|memory| memory.focused()), Some(editor));
    assert_eq!(test.record.as_ref().unwrap().id, id);
    test.preceding_row = false;
    test.frame(vec![egui::Event::Text("5".into())]);
    assert_eq!(test.value, 25);
    assert!(test.changed);
    assert!(!test.dragged);
    assert_eq!(test.ctx.memory(|memory| memory.focused()), Some(editor));
    let record = test.record.as_ref().unwrap();
    assert!(record.integral);
    assert_eq!(record.step, Some(5.0));
    assert_eq!(record.reset_to, Some(100.0));
    assert!(!record.custom_parser);
}

#[test]
fn panel_slider_drag_still_reports_change_and_dragging() {
    let mut test = InputTest::new(Some(100));
    let start = test.knob.expect("painted handle");
    test.frame(vec![
        egui::Event::PointerMoved(start),
        egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    let target = start + egui::vec2(45.0, 0.0);
    test.frame(vec![egui::Event::PointerMoved(target)]);
    assert!(test.dragged);
    assert!(test.changed);
    assert_ne!(test.value, 40);
}
