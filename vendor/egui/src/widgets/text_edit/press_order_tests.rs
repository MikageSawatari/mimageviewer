//! §1.1115: observe the crate-private navigation request without widening the API.
use crate::{
    Context, Event, FocusDirection, Id, Key, Modifiers, PointerButton, RawInput, Rect, TextEdit,
};

#[test]
fn tab_policy_clears_direction_before_text_edit_press_order() {
    let ctx = Context::default();
    ctx.on_begin_pass(
        "1115_tab_policy",
        std::sync::Arc::new(|ui| {
            let tab = ui.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::Key {
                            key: Key::Tab,
                            pressed: true,
                            ..
                        }
                    )
                })
            });
            if tab {
                // Exactly the operation performed by mIV's Tab policy.
                ui.memory_mut(|m| m.move_focus(FocusDirection::None));
            }
        }),
    );
    let id = Id::unique("1115_policy_field");
    let mut text = "abc".to_owned();
    let mut pass = |events: Vec<Event>| {
        let tab = events.iter().any(|e| {
            matches!(
                e,
                Event::Key {
                    key: Key::Tab,
                    pressed: true,
                    ..
                }
            )
        });
        let mut checked_at_layout = false;
        let mut rect = Rect::NOTHING;
        let output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(
                    crate::Pos2::ZERO,
                    crate::vec2(800.0, 600.0),
                )),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                let mut layouter = |ui: &crate::Ui, text: &dyn crate::TextBuffer, _: f32| {
                    if tab {
                        // TextEdit calls this immediately before handle_events reads
                        // the plan's condition 10, with no intervening focus mutation.
                        assert_eq!(ui.memory(|m| m.focus_direction()), FocusDirection::None);
                        checked_at_layout = true;
                    }
                    ui.fonts_mut(|f| {
                        f.layout_no_wrap(
                            text.as_str().to_owned(),
                            crate::FontId::default(),
                            crate::Color32::WHITE,
                        )
                    })
                };
                rect = TextEdit::singleline(&mut text)
                    .id(id)
                    .desired_width(280.0)
                    .layouter(&mut layouter)
                    .show(ui)
                    .response
                    .rect;
            },
        );
        output.drop_without_applying_deltas();
        if tab {
            assert!(checked_at_layout);
        }
        rect
    };
    pass(vec![]);
    ctx.memory_mut(|m| m.request_focus(id));
    pass(vec![]);
    pass(vec![]);
    let rect = pass(vec![]);
    let p = crate::pos2(rect.left() + 1.0, rect.center().y);
    pass(vec![Event::PointerMoved(p)]);
    let pointer = |pressed| Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    pass(vec![
        pointer(true),
        pointer(false),
        Event::Text("x".into()),
        Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    assert_eq!(text, "xabc");
    let range = TextEdit::load_state(&ctx, id)
        .unwrap()
        .cursor
        .char_range()
        .unwrap();
    assert_eq!((range.primary.index.0, range.secondary.index.0), (1, 1));
    assert!(ctx.memory(|m| m.has_focus(id)));
}
