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

fn collect_text(shape: &egui::Shape, text: &mut Vec<String>) {
    match shape {
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text(shape, text);
            }
        }
        egui::Shape::Text(shape) => text.push(shape.galley.job.text.clone()),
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
        self.knob = self
            .record
            .as_ref()
            .unwrap()
            .handle_rect
            .map(|rect| rect.center());
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut self.text);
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
    for shape in [
        egui::style::HandleShape::Circle,
        egui::style::HandleShape::Rect { aspect_ratio: 0.75 },
    ] {
        for on_knob in [true, false] {
            let mut test = InputTest::new(Some(100));
            test.ctx
                .all_styles_mut(|style| style.visuals.handle_shape = shape);
            test.frame(Vec::new());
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

#[derive(Clone, Copy, Debug)]
enum ReleasedOuterConstraint {
    RadialMask,
    SpeedLines,
}

impl ReleasedOuterConstraint {
    fn range(self) -> RangeInclusive<f32> {
        match self {
            Self::RadialMask => 0.0..=1.5,
            Self::SpeedLines => 0.02..=1.0,
        }
    }

    fn normalize(self, value: f32) -> f32 {
        // The same caller-owned constraints exist before PanelSlider (89d2dc89f):
        // draw_local_mask_editor and draw_focus_motion_effect_params respectively.
        match self {
            Self::RadialMask => value.max(0.1 + 0.001),
            Self::SpeedLines if value < 0.16 => 0.16 + 0.02,
            Self::SpeedLines => value,
        }
    }
}

fn enter_with_released_constraint(
    case: ReleasedOuterConstraint,
    shared: bool,
    text: &str,
) -> (f32, usize) {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(400.0, 200.0))
        .build_ui_state(
            move |ui, state: &mut (f32, usize)| {
                // Both original callsites are linear, with no step/custom formatter/parser.
                // Keep layout fixed here: compare value handling, not the old auto-ID bug.
                if shared {
                    ui.add(PanelSlider::new(&mut state.0, case.range()).text("Outer"));
                } else {
                    ui.add(egui::Slider::new(&mut state.0, case.range()).text("Outer"));
                }
                let normalized = case.normalize(state.0);
                if normalized != state.0 {
                    state.1 += 1;
                    state.0 = normalized;
                }
            },
            (0.9_f32, 0_usize),
        );
    harness.run_steps(3);
    harness
        .get_by_role(egui::accesskit::Role::SpinButton)
        .click();
    harness.run_steps(2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run_steps(1);
    for character in text.chars() {
        harness.event(egui::Event::Text(character.to_string()));
        harness.run_steps(2);
        assert!(
            harness
                .get_by_role(egui::accesskit::Role::SpinButton)
                .is_focused()
        );
    }
    *harness.state()
}

#[test]
fn panel_slider_numeric_sample_avoids_released_cross_field_normalization() {
    for case in [
        ReleasedOuterConstraint::RadialMask,
        ReleasedOuterConstraint::SpeedLines,
    ] {
        let old = enter_with_released_constraint(case, false, "0.25");
        let shared = enter_with_released_constraint(case, true, "0.25");
        assert!(
            old.1 > 0,
            "{case:?}: leading zero triggers the released constraint"
        );
        assert_ne!(
            old.0, 0.25,
            "the old renderer also replaces the interrupted text"
        );
        assert_eq!(
            shared, old,
            "{case:?}: migration preserves the released behavior"
        );
        let (text, target, custom) = sample_input::<f32>(&case.range(), None, None, None);
        assert_eq!(text, ".250");
        assert_eq!(target, 0.25);
        assert!(!custom);
        for shared in [false, true] {
            let actual = enter_with_released_constraint(case, shared, &text);
            assert_eq!(
                actual,
                (0.25, 0),
                "{case:?}, shared={shared}: every parsed prefix is valid"
            );
        }
    }
}
