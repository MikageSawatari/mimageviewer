//! Exercise the production annotation editors with per-character numeric input.
//! These tests draw egui only; they do not open the app, workers or a GPU renderer.
use super::*;
use crate::ui_helpers::panel_slider::{
    PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records,
};
use egui_kittest::kittest::{NodeT, Queryable};

struct EditorState<S> {
    data: S,
    preceding_row: bool,
    records: Vec<PanelSliderRecord>,
}

fn numeric_editor(record: &PanelSliderRecord, rect: egui::Rect) -> bool {
    record.rect.expand(1.0).contains(rect.center())
        && rect.left() >= record.rail_rect.right() - 1.0
        && rect.bottom() > record.rail_rect.top()
        && rect.top() < record.rail_rect.bottom()
}

/// Return the constructor lines whose real numeric editor accepted the input.
fn exercise<S: Clone + 'static>(
    case: &str,
    data: S,
    draw: impl Fn(&mut egui::Ui, &mut S) + 'static,
) -> HashSet<u32> {
    let original = data.clone();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 6000.0))
        .build_ui_state(
            move |ui, state: &mut EditorState<S>| {
                begin_panel_slider_recording();
                ui.set_max_width(580.0);
                if state.preceding_row {
                    ui.label("Annotation numeric input preceding status row");
                }
                draw(ui, &mut state.data);
                state.records = take_panel_slider_records();
            },
            EditorState {
                data,
                preceding_row: false,
                records: Vec::new(),
            },
        );
    harness.run_steps(3);
    let mut tested = HashSet::new();
    let mut lines = HashSet::new();
    loop {
        let mut ids = HashSet::new();
        for record in &harness.state().records {
            assert!(
                ids.insert(record.id),
                "{case}: duplicate component ID for {} at {}:{}",
                record.label,
                record.source_file,
                record.source_line
            );
            assert_eq!(
                record.reset_to, None,
                "annotation fields have no reset button"
            );
        }
        let Some(record) = harness
            .state()
            .records
            .iter()
            .find(|record| record.enabled && !tested.contains(&record.id))
            .cloned()
        else {
            break;
        };
        tested.insert(record.id);
        lines.insert(record.source_line);
        let detail = format!("{case}: {} at line {}", record.label, record.source_line);
        assert!(
            record
                .sample_input
                .chars()
                .filter(char::is_ascii_digit)
                .count()
                >= 3,
            "{detail}: require at least three digits"
        );
        {
            let editors: Vec<_> = harness
                .get_all_by_role(egui::accesskit::Role::SpinButton)
                .filter(|node| numeric_editor(&record, node.rect()))
                .collect();
            assert_eq!(editors.len(), 1, "{detail}: identify the real number field");
            editors[0].click();
        }
        harness.run_steps(2);
        let focused = harness
            .ctx
            .memory(|memory| memory.focused())
            .expect("numeric focus");
        assert!(
            harness
                .get_all_by_role(egui::accesskit::Role::SpinButton)
                .any(|node| numeric_editor(&record, node.rect()) && node.is_focused()),
            "{detail}: the clicked number must own focus"
        );
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run_steps(1);
        for character in record.sample_input.chars() {
            let preceding_row = harness.state().preceding_row;
            harness.state_mut().preceding_row = !preceding_row;
            harness.event(egui::Event::Text(character.to_string()));
            harness.run_steps(2);
            assert_eq!(
                harness.ctx.memory(|memory| memory.focused()),
                Some(focused),
                "{detail}: focus lost while typing {character:?}"
            );
            assert!(
                harness
                    .state()
                    .records
                    .iter()
                    .any(|current| current.id == record.id),
                "{detail}: component ID changed with preceding conditional row"
            );
        }
        let current = harness
            .state()
            .records
            .iter()
            .find(|current| current.id == record.id)
            .unwrap();
        assert!(
            (current.value - record.sample_value).abs()
                <= 1e-5 * record.sample_value.abs().max(1.0),
            "{detail}: typed {:?}, expected {}, stored {}",
            record.sample_input,
            record.sample_value,
            current.value
        );
        harness.state_mut().data = original.clone();
        harness.run_steps(2);
    }
    assert!(
        !lines.is_empty(),
        "{case}: renderer must expose numeric controls"
    );
    lines
}

fn full_text() -> TextBlock {
    TextBlock {
        outline: Some(StrokeStyle::default()),
        extra_outlines: vec![StrokeStyle::default(), StrokeStyle::default()],
        shadow: Some(TextShadowStyle::default()),
        glow: Some(TextGlowStyle::default()),
        background: Some(TextBackgroundStyle::default()),
        echo: Some(TextEchoStyle::default()),
        ..Default::default()
    }
}

#[test]
fn annotation_panel_sliders_all_callsites_accept_separate_digits_with_conditional_rows() {
    let mut lines = HashSet::new();
    lines.extend(exercise(
        "text style and repeated outer outlines",
        full_text(),
        |ui, text| {
            text_block_ui(ui, text, &mut false, &mut false, true);
        },
    ));
    for shape in ShapeKind::ALL {
        let bubble = BubbleObject {
            shape: shape.to_shape(120.0, 70.0),
            auto_size: false,
            fill: Some(Rgba::WHITE),
            ..Default::default()
        };
        lines.extend(exercise(shape.label(), bubble, |ui, bubble| {
            bubble_body_ui(ui, bubble, &mut false);
        }));
    }
    lines.extend(exercise(
        "marker",
        BubbleObject {
            shape: ShapeKind::RoundRect.to_shape(120.0, 24.0),
            blend: FillBlend::Multiply,
            fill: Some(Rgba::WHITE),
            ..Default::default()
        },
        |ui, bubble| marker_bubble_body_ui(ui, bubble, &mut false),
    ));
    lines.extend(exercise(
        "annotation arrow",
        BubbleObject {
            shape: ShapeKind::Arrow.to_shape(120.0, 30.0),
            ..Default::default()
        },
        |ui, bubble| annotation_arrow_body_ui(ui, bubble, &mut false),
    ));
    let mut tail = default_bubble_tail((200.0, 220.0));
    tail.base_auto = false;
    lines.extend(exercise(
        "tail",
        BubbleObject {
            tail: Some(tail),
            ..Default::default()
        },
        |ui, bubble| bubble_tail_ui(ui, bubble, &mut false),
    ));
    for kind in [DecoKind::Sparkle, DecoKind::Flower] {
        lines.extend(exercise(
            "repeated decoration layers",
            BubbleObject {
                decorations: vec![
                    DecorationLayer {
                        kind,
                        ..Default::default()
                    };
                    2
                ],
                ..Default::default()
            },
            |ui, bubble| bubble_deco_ui(ui, bubble, &mut false),
        ));
    }
    for size_mode in [SizeMode::Inset, SizeMode::FullWidth] {
        lines.extend(exercise(
            "window body",
            MessageWindowObject {
                size_mode,
                fill_mode: FillMode::Solid,
                frame: FrameStyle::DoubleLine,
                ..Default::default()
            },
            |ui, window| window_body_ui(ui, window, &mut false),
        ));
    }
    let mut window = MessageWindowObject::default();
    window.name_plate.mode = NamePlateMode::Boxed;
    window.portrait.side = PortraitSide::Left;
    lines.extend(exercise("window parts", window, |ui, window| {
        window_parts_ui(ui, window, &mut false);
    }));
    let mut object = AnnotationObject::new_stamp(
        1,
        (0.0, 0.0),
        StampObject {
            outline: Some(StrokeStyle::default()),
            ..Default::default()
        },
    );
    object.rotation_rad = 0.3;
    lines.extend(exercise("rotation and stamp", object, |ui, object| {
        let mut name = String::new();
        let mut requests = PresetRequests::default();
        let mut presets = PresetCtx {
            text: &[],
            shape: &[],
            window: &[],
            name_input: &mut name,
            reqs: &mut requests,
        };
        edit_object_ui(
            ui,
            object,
            &mut TextPropTab::Body,
            &mut false,
            &mut false,
            &mut false,
            &mut presets,
            &mut HashMap::new(),
            false,
        );
    }));
    let source = include_str!("../ui_text.rs");
    let missing: Vec<_> = source
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            (line.contains("PanelSlider::new(") && !lines.contains(&((index + 1) as u32)))
                .then_some((index + 1, line.trim()))
        })
        .collect();
    assert!(
        missing.is_empty(),
        "unexercised annotation numeric callsites: {missing:?}"
    );
}

/// Exercise a surviving field while actual preceding product controls appear
/// and disappear, in addition to the generic row insertion above.
#[test]
fn annotation_glow_input_survives_preceding_shadow_controls() {
    let text = crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows(
        TextBlock {
            glow: Some(TextGlowStyle::default()),
            ..Default::default()
        },
        "半径",
        "025",
        25.0,
        |ui, text, preceding| {
            text.shadow = preceding.then(TextShadowStyle::default);
            text_effects_ui(ui, text, &mut false);
        },
    );
    assert_eq!(text.glow.unwrap().radius_px, 25.0);
}

#[test]
fn annotation_window_corner_input_survives_preceding_size_controls() {
    let window = crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows(
        MessageWindowObject::default(),
        "角丸",
        "025",
        25.0,
        |ui, window, preceding| {
            window.size_mode = if preceding {
                SizeMode::Inset
            } else {
                SizeMode::AutoFitText
            };
            window_body_ui(ui, window, &mut false);
        },
    );
    assert_eq!(window.corner_px, 25.0);
}

#[test]
fn annotation_portrait_input_survives_preceding_name_plate_controls() {
    let mut window = MessageWindowObject::default();
    window.portrait.side = PortraitSide::Left;
    let window = crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows(
        window,
        "幅",
        "125",
        125.0,
        |ui, window, preceding| {
            window.name_plate.mode = if preceding {
                NamePlateMode::Boxed
            } else {
                NamePlateMode::None
            };
            window_parts_ui(ui, window, &mut false);
        },
    );
    assert_eq!(window.portrait.width_px, 125.0);
}

#[test]
fn annotation_decoration_input_survives_preceding_layer_kind_controls() {
    let bubble = BubbleObject {
        decorations: vec![
            DecorationLayer {
                kind: DecoKind::Bubble,
                ..Default::default()
            },
            DecorationLayer {
                kind: DecoKind::Sparkle,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let bubble = crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows(
        bubble,
        "とがり数",
        "007",
        7.0,
        |ui, bubble, preceding| {
            bubble.decorations[0].kind = if preceding {
                DecoKind::Flower
            } else {
                DecoKind::Bubble
            };
            bubble_deco_ui(ui, bubble, &mut false);
        },
    );
    assert_eq!(bubble.decorations[1].points, 7);
}
