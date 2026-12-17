//! §1.1031: live text is never replayed after the setter's bounds change.
use super::*;
use crate::{Context, Event, ImeEvent, RawInput};

struct Editor {
    ctx: Context,
    id: Id,
    value: f64,
    upper: f64,
    live: bool,
    custom: bool,
    writes: usize,
    frame: u64,
}

impl Editor {
    fn new(live: bool, custom: bool) -> Self {
        let mut editor = Self {
            ctx: Context::default(),
            id: Id::NULL,
            value: 0.5,
            upper: 0.5,
            live,
            custom,
            writes: 0,
            frame: 0,
        };
        editor.pass(vec![]);
        editor.ctx.memory_mut(|m| m.request_focus(editor.id));
        editor.pass(vec![]);
        editor.pass(vec![]);
        editor
    }

    fn pass(&mut self, events: Vec<Event>) {
        self.frame += 1;
        self.ctx
            .clone()
            .run_ui(
                RawInput {
                    screen_rect: Some(crate::Rect::from_min_size(
                        crate::Pos2::ZERO,
                        crate::vec2(400.0, 200.0),
                    )),
                    time: Some(self.frame as f64 / 60.0),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    let upper = self.upper;
                    let value = &mut self.value;
                    let writes = &mut self.writes;
                    let mut widget = DragValue::from_get_set(|new| {
                        if let Some(new) = new {
                            *writes += 1;
                            *value = new.clamp(0.0, upper);
                        }
                        *value
                    })
                    .range(0.0..=1.0)
                    .clamp_existing_to_range(false)
                    .update_while_editing(self.live);
                    if self.custom {
                        widget =
                            widget.custom_parser(|text| text.trim_end_matches('%').parse().ok());
                    }
                    self.id = ui.add(widget).id;
                },
            )
            .drop_without_applying_deltas();
    }

    fn replace(&mut self, text: &str) {
        let mut state = crate::TextEdit::load_state(&self.ctx, self.id).unwrap();
        state
            .cursor
            .set_char_range(Some(crate::text::CCursorRange::two(
                crate::text::CCursor::new(0),
                crate::text::CCursor::new(
                    self.ctx
                        .data_mut(|d| d.get_temp::<EditState>(self.id))
                        .unwrap()
                        .text
                        .chars()
                        .count(),
                ),
            )));
        state.store(&self.ctx, self.id);
        self.pass(vec![Event::Text(text.into())]);
    }

    fn blur(&mut self) {
        self.ctx.memory_mut(|m| m.surrender_focus(self.id));
        self.pass(vec![]);
        self.pass(vec![]);
    }
}

#[test]
fn section1031_live_blur_does_not_replay_text_after_bounds_restore() {
    for custom in [false, true] {
        let mut editor = Editor::new(true, custom);
        editor.replace(if custom { "0.9%" } else { "0.9" });
        assert_eq!(editor.value, 0.5);
        let writes = editor.writes;
        // Undo changes only the sibling, leaving this editor's saved value unchanged.
        editor.upper = 0.799;
        editor.blur();
        assert_eq!(editor.value, 0.5);
        assert_eq!(editor.writes, writes);
        assert!(
            editor
                .ctx
                .data_mut(|d| d.get_temp::<EditState>(editor.id))
                .is_none()
        );
    }
}

#[test]
fn section1031_deferred_blur_still_applies_text() {
    for custom in [false, true] {
        let mut editor = Editor::new(false, custom);
        editor.replace(if custom { "0.9%" } else { "0.9" });
        assert_eq!(editor.value, 0.5);
        editor.upper = 0.799;
        editor.blur();
        assert_eq!(editor.value, 0.799);
        assert!(editor.writes > 0);
    }
}

#[test]
fn section1031_ime_commit_and_enter_still_apply_live_text() {
    let mut editor = Editor::new(true, false);
    editor.replace("");
    editor.upper = 1.0;
    editor.pass(vec![
        Event::Ime(ImeEvent::Commit("0.25".into())),
        Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    editor.pass(vec![]);
    assert_eq!(editor.value, 0.25);
}

#[test]
fn section1031_ime_commit_and_click_still_apply_live_text() {
    let mut editor = Editor::new(true, false);
    editor.replace("");
    editor.upper = 1.0;
    let pos = crate::pos2(300.0, 150.0);
    editor.pass(vec![
        Event::Ime(ImeEvent::Commit("0.25".into())),
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: crate::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    editor.pass(vec![Event::PointerButton {
        pos,
        button: crate::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    editor.pass(vec![]);
    assert_eq!(editor.value, 0.25);
}

#[test]
fn section1031_drag_value_numeric_actions_stop_at_sibling() {
    use crate::accesskit::{Action, ActionData, ActionRequest, TreeId};
    for (action, data) in [
        (Action::Increment, None),
        (Action::SetValue, Some(ActionData::NumericValue(0.9))),
    ] {
        let mut editor = Editor::new(true, false);
        editor.pass(vec![Event::AccessKitActionRequest(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: editor.id.accesskit_id(),
            data,
        })]);
        assert_eq!(editor.value, 0.5);
        assert_eq!(editor.upper, 0.5);
    }
    let mut editor = Editor::new(true, false);
    editor.pass(vec![Event::Key {
        key: Key::ArrowUp,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert_eq!(editor.value, 0.5);
    editor.value = 0.0;
    editor.pass(vec![Event::AccessKitActionRequest(ActionRequest {
        action: Action::Decrement,
        target_tree: TreeId::ROOT,
        target_node: editor.id.accesskit_id(),
        data: None,
    })]);
    assert_eq!(editor.value, 0.0);
}

#[test]
fn section1031_drag_value_drawing_external_value_never_writes() {
    let mut editor = Editor::new(true, false);
    editor.blur();
    editor.value = 30_000.0;
    let writes = editor.writes;
    editor.pass(vec![]);
    editor.pass(vec![]);
    assert_eq!(editor.value, 30_000.0);
    assert_eq!(editor.writes, writes);
}
