//! §1.1115: a pointer press and the characters typed right after it can arrive
//! in the same egui pass (the sub PC's screen-operation tool clicks the tag
//! field and types without waiting). egui's TextEdit applies the pass's
//! keyboard / Text events first and the press afterwards, so the caret move of
//! the press lands after the characters that chronologically followed it.
//! For an empty field with hint text the press is hit-tested against the stale
//! empty galley, which puts the caret at 0: typed `tag` becomes `agt`.
//!
//! These tests describe the chronological contract for a press on a field that
//! already has focus: input typed before the press goes to the old caret, input
//! typed after it goes to the pressed position. The design is
//! docs/text-edit-press-order-1115-plan.md (§3 lists which tests fail on the
//! code of 2026-12-16 and which only pin the current order).
use super::*;

const HINT: &str = "作品名・作者名など";

fn raw(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        focused: true,
        events,
        ..Default::default()
    }
}

/// One TextEdit without App; bare Context by default, optional shared IME policy.
struct Field {
    ctx: egui::Context,
    text: String,
    hint: bool,
    id: egui::Id,
    rect: egui::Rect,
    output: Option<egui::text_edit::TextEditOutput>,
    multiline: bool,
    password: bool,
    time: Option<f64>,
    auto_width: bool,
    neighbor: bool,
    neighbor_id: egui::Id,
    consume_during_layout: bool,
    focus_during_pass: bool,
    accesskit_selection: Option<(usize, usize)>,
    ime_output: Option<egui::output::IMEOutput>,
    interrupt_before_edit: bool,
    focus_during_layout: bool,
    read_only: bool,
    second_field: bool,
    second_text: String,
}

impl Field {
    fn new(initial: &str, hint: bool, focused: bool) -> Self {
        Self::with_context(initial, hint, focused, egui::Context::default())
    }

    fn with_ime_policy(initial: &str, hint: bool) -> Self {
        let ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        Self::with_context(initial, hint, true, ctx)
    }

    fn with_tab_policy(initial: &str, hint: bool) -> Self {
        let ctx = egui::Context::default();
        crate::egui_focus_policy::install_tab_shortcut_focus_policy(&ctx);
        Self::with_context(initial, hint, true, ctx)
    }

    fn with_context(initial: &str, hint: bool, focused: bool, ctx: egui::Context) -> Self {
        let mut field = Self {
            ctx,
            text: initial.to_owned(),
            hint,
            id: egui::Id::NULL,
            rect: egui::Rect::NOTHING,
            output: None,
            multiline: false,
            password: false,
            time: None,
            auto_width: false,
            neighbor: false,
            neighbor_id: egui::Id::NULL,
            consume_during_layout: false,
            focus_during_pass: false,
            accesskit_selection: None,
            ime_output: None,
            interrupt_before_edit: false,
            focus_during_layout: false,
            read_only: false,
            second_field: false,
            second_text: String::new(),
        };
        field.pass(Vec::new());
        if focused {
            let id = field.id;
            field.ctx.memory_mut(|memory| memory.request_focus(id));
            // Let TextEdit observe the focus and store a caret at the end.
            field.pass(Vec::new());
            field.pass(Vec::new());
            assert!(field.ctx.memory(|memory| memory.has_focus(id)));
        }
        field
    }

    fn pass(&mut self, events: Vec<egui::Event>) {
        let ctx = self.ctx.clone();
        let text = &mut self.text;
        let read_only_text = text.clone();
        let read_only = self.read_only;
        let second_field = self.second_field;
        let second_text = &mut self.second_text;
        let hint = self.hint;
        let multiline = self.multiline;
        let password = self.password;
        let auto_width = self.auto_width;
        let neighbor = self.neighbor;
        let consume_during_layout = self.consume_during_layout;
        let mut neighbor_id = egui::Id::NULL;
        let requested_id = self.id;
        let focus_during_pass = std::mem::take(&mut self.focus_during_pass);
        let interrupt_before_edit = std::mem::take(&mut self.interrupt_before_edit);
        let focus_during_layout = std::mem::take(&mut self.focus_during_layout);
        let mut id = egui::Id::NULL;
        let mut rect = egui::Rect::NOTHING;
        let mut output = None;
        let mut input = raw(events);
        input.time = self.time;
        input.input_clock = self.time;
        let mut frame = ctx.run_ui(input, |ui| {
            if focus_during_pass {
                ui.memory_mut(|m| m.request_focus(requested_id));
            }
            if interrupt_before_edit {
                ui.memory_mut(|m| m.interrupt_ime());
            }
            if focus_during_layout {
                // Exercise the top-of-show IME owner snapshot, before handle_events.
                ui.memory_mut(|m| m.surrender_focus(requested_id));
            }
            let mut layouts = 0;
            let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _: f32| {
                layouts += 1;
                if focus_during_layout && layouts == 1 {
                    ui.memory_mut(|m| m.request_focus(requested_id));
                }
                if layouts == 2 {
                    ui.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::F1);
                    });
                }
                ui.fonts_mut(|f| {
                    f.layout_no_wrap(
                        text.as_str().into(),
                        egui::FontId::default(),
                        egui::Color32::WHITE,
                    )
                })
            };
            let mut immutable = read_only_text.as_str();
            let text: &mut dyn egui::TextBuffer = if read_only {
                &mut immutable
            } else {
                &mut *text
            };
            let mut edit = if multiline {
                egui::TextEdit::multiline(&mut *text)
            } else {
                egui::TextEdit::singleline(&mut *text)
            }
            .desired_width(280.0)
            .password(password);
            if auto_width {
                edit = edit.desired_width(24.0).clip_text(false);
            }
            if hint {
                edit = edit.hint_text(HINT);
            }
            if consume_during_layout || focus_during_layout {
                edit = edit.layouter(&mut layouter);
            }
            let result = edit.show(ui);
            id = result.response.id;
            rect = result.response.rect;
            if neighbor {
                neighbor_id = ui
                    .put(
                        egui::Rect::from_min_size(
                            egui::pos2(rect.right(), rect.top()),
                            egui::vec2(30.0, rect.height()),
                        ),
                        egui::Button::new("neighbor"),
                    )
                    .id;
            }
            output = Some(result);
            if second_field {
                neighbor_id = egui::TextEdit::singleline(&mut *second_text)
                    .show(ui)
                    .response
                    .id;
            }
        });
        self.accesskit_selection = frame
            .platform_output
            .accesskit_update
            .take()
            .and_then(|tree| {
                tree.nodes
                    .iter()
                    .find(|(node, _)| *node == id.accesskit_id())
                    .and_then(|(_, node)| node.text_selection())
                    .map(|s| (s.focus.character_index, s.anchor.character_index))
            });
        self.ime_output = frame.platform_output.ime;
        frame.drop_without_applying_deltas();
        self.neighbor_id = neighbor_id;
        self.id = id;
        self.rect = rect;
        self.output = output;
    }

    fn range(&self) -> egui::text::CCursorRange {
        egui::TextEdit::load_state(&self.ctx, self.id)
            .unwrap()
            .cursor
            .char_range()
            .unwrap()
    }

    fn assert_cursor(&self, primary: usize, secondary: usize) {
        let range = self.range();
        assert_eq!(
            (range.primary.index, range.secondary.index),
            (
                egui::text::CharIndex(primary),
                egui::text::CharIndex(secondary)
            )
        );
    }

    fn assert_ime_interrupt(&self, expected: bool) {
        assert_eq!(
            self.ime_output
                .expect("focused field must publish IME output")
                .should_interrupt_composition,
            expected
        );
    }

    fn assert_output_cursor(&self, primary: usize, secondary: usize) {
        let range = self.output.as_ref().unwrap().cursor_range.unwrap();
        assert_eq!(
            (range.primary.index.0, range.secondary.index.0),
            (primary, secondary)
        );
    }

    fn select(&mut self, a: usize, b: usize) {
        let mut state = egui::TextEdit::load_state(&self.ctx, self.id).unwrap();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(a),
                egui::text::CCursor::new(b),
            )));
        state.store(&self.ctx, self.id);
    }

    fn position(&self, index: usize) -> egui::Pos2 {
        let output = self.output.as_ref().unwrap();
        output.galley_pos
            + output
                .galley
                .pos_from_cursor(egui::text::CCursor::new(index))
                .center()
                .to_vec2()
    }

    fn hover(&mut self, pos: egui::Pos2) {
        self.pass(vec![egui::Event::PointerMoved(pos)]);
    }

    /// Press, release and the first characters, all in one pass.
    fn click_and_type_in_one_pass(&mut self, pos: egui::Pos2, typed: &str) {
        self.pass(vec![
            pointer(pos, true),
            pointer(pos, false),
            egui::Event::Text(typed.into()),
        ]);
    }

    fn type_text(&mut self, typed: &str) {
        self.pass(vec![egui::Event::Text(typed.into())]);
    }
}

#[test]
fn click_then_type_same_pass_empty_hint_field_keeps_first_char_first() {
    // The observed case: the tag field already has focus (it is auto-focused
    // while nothing else is focused) and is empty, so its hint text is shown.
    let mut field = Field::new("", true, true);
    let center = field.rect.center();
    field.hover(center);
    field.click_and_type_in_one_pass(center, "t");
    field.type_text("ag");
    assert_eq!(field.text, "tag");
}

#[test]
fn click_then_type_same_pass_empty_field_without_hint_control() {
    // Control: without hint text TextEdit hit-tests the press against the
    // galley that already contains `t`, and the click right of the text maps to
    // its end, so the order defect is not visible here.
    let mut field = Field::new("", false, true);
    let center = field.rect.center();
    field.hover(center);
    field.click_and_type_in_one_pass(center, "t");
    field.type_text("ag");
    assert_eq!(field.text, "tag");
}

#[test]
fn click_then_type_same_pass_nonempty_field_inserts_at_clicked_position() {
    // Same order defect with existing text: `x` was typed after clicking in
    // front of `abc`, so it belongs in front of `abc` like the later `y`.
    let mut field = Field::new("abc", false, true);
    let before_text = egui::pos2(field.rect.left() + 1.0, field.rect.center().y);
    field.hover(before_text);
    field.click_and_type_in_one_pass(before_text, "x");
    field.type_text("y");
    assert_eq!(field.text, "xyabc");
}

/// Text typed before the press in the same pass: one Text event, then the press.
fn type_then_click_in_one_pass(field: &mut Field, typed: &str, pos: egui::Pos2) {
    field.pass(vec![
        egui::Event::Text(typed.into()),
        pointer(pos, true),
        pointer(pos, false),
    ]);
}

#[test]
fn click_then_type_text_before_press_on_empty_hint_field() {
    // Reverse order of the observed case: `t` is typed first, then the field is
    // clicked right of `t`. The press must be hit-tested against the galley that
    // already contains `t`, not the stale empty hint-text galley.
    let mut field = Field::new("", true, true);
    let center = field.rect.center();
    field.hover(center);
    type_then_click_in_one_pass(&mut field, "t", center);
    field.type_text("ag");
    assert_eq!(field.text, "tag");
}

#[test]
fn click_then_type_text_before_press_keeps_old_caret() {
    // Pair of the non-empty case: `x` was typed at the old caret (end) before
    // clicking in front of `abc`, so only the later `y` goes to the front.
    let mut field = Field::new("abc", false, true);
    let before_text = egui::pos2(field.rect.left() + 1.0, field.rect.center().y);
    field.hover(before_text);
    type_then_click_in_one_pass(&mut field, "x", before_text);
    field.type_text("y");
    assert_eq!(field.text, "yabcx");
}

#[test]
fn click_then_type_text_before_press_release_next_pass_on_empty_hint_field() {
    // As above, but the release arrives in the next pass with the rest of the
    // text, so no edit input follows the press in its own pass (design §4.1
    // part 1: the hit-test galley alone must already be the applied one).
    let mut field = Field::new("", true, true);
    let center = field.rect.center();
    field.hover(center);
    field.pass(vec![egui::Event::Text("t".into()), pointer(center, true)]);
    field.pass(vec![pointer(center, false), egui::Event::Text("ag".into())]);
    assert_eq!(field.text, "tag");
}

#[test]
fn click_then_type_shift_after_press_keeps_existing_text() {
    // out of scope: pinned to the pre-change result
    // Pin (design §4.1 condition 6, review r2 P1-1): Shift pressed after a plain
    // click and before an upper-case letter, all in one pass. The press is then
    // handled as a Shift-click by pointer_interaction (it reads the pass's final
    // modifiers); the letter must not replace the existing text with it.
    let mut field = Field::new("abc", false, true);
    let before_text = egui::pos2(field.rect.left() + 1.0, field.rect.center().y);
    field.hover(before_text);
    field.pass(vec![
        pointer(before_text, true),
        pointer(before_text, false),
        egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
        egui::Event::Text("X".into()),
    ]);
    // The current order: `X` at the old caret (end), then the Shift-click.
    assert_eq!(field.text, "abcX");
}

#[test]
fn click_then_type_enter_before_press_keeps_committed_text() {
    // out of scope: pinned to the pre-change result
    // Pin (design §4.1 condition 7, review r2 P1-2): Enter ends the input of a
    // single-line field before the press, so the text a caller commits on Enter
    // (e.g. the tag apply dialog) must not gain the characters typed after the
    // press in the same pass.
    let mut field = Field::new("abc", false, true);
    let before_text = egui::pos2(field.rect.left() + 1.0, field.rect.center().y);
    field.hover(before_text);
    field.pass(vec![
        key(egui::Key::Enter, true, egui::Modifiers::NONE),
        pointer(before_text, true),
        pointer(before_text, false),
        egui::Event::Text("x".into()),
    ]);
    assert_eq!(field.text, "abc");
}

#[test]
fn click_then_type_double_click_on_empty_hint_field_is_unchanged() {
    // out of scope: pinned to the pre-change result
    // Pin (design §4.1 common condition 5, review r3 P1-1): a double click is
    // out of scope for both parts of the fix. Hit-testing the word selection
    // against the galley that already contains `t` would select `t` and let
    // the next `ag` replace it, so the current result must stay as it is.
    let mut field = Field::new("", true, true);
    let center = field.rect.center();
    field.hover(center);
    field.pass(vec![pointer(center, true), pointer(center, false)]);
    field.click_and_type_in_one_pass(center, "t");
    field.assert_cursor(0, 0);
    field.type_text("ag");
    assert_eq!(field.text, "agt");
}

#[test]
#[ignore = "§1.1116: the press that focuses the field drops the same pass's characters (out of §1.1115 scope)"]
fn click_then_type_same_pass_unfocused_field_keeps_first_char() {
    // When the click is what focuses the field, the characters of the same
    // pass are processed before the press grants focus and are dropped.
    let mut field = Field::new("", true, false);
    let center = field.rect.center();
    field.hover(center);
    field.click_and_type_in_one_pass(center, "t");
    field.type_text("ag");
    assert_eq!(field.text, "tag");
}

/// The product path of the report: the real tag apply dialog in App frames.
#[test]
fn typing_tag_apply_click_then_type_same_pass() {
    let mut h = dialogs::tag_apply_absent_harness();
    h.stage = "click the focused empty tag field and type in the same pass".into();
    let target = probe::fields()
        .iter()
        .rev()
        .find(|field| field.id == h.id)
        .map(|field| {
            // The harness setup already clicked the center. Click well right of
            // it (beyond max_click_dist) so this is a single click, not the
            // second click of a double click (design §3, review r1 P3-2).
            egui::pos2(field.rect.right() - 20.0, field.rect.center().y)
        })
        .expect("tag field drawn");
    h.tick(vec![egui::Event::PointerMoved(target)]);
    h.expected.push('t');
    h.tick(vec![
        pointer(target, true),
        pointer(target, false),
        key(egui::Key::T, true, egui::Modifiers::NONE),
        egui::Event::Text("t".into()),
    ]);
    h.tick(vec![key(egui::Key::T, false, egui::Modifiers::NONE)]);
    h.type_text("ag");
}

#[test]
fn click_then_type_prefix_and_suffix_hint_cursor() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![
        egui::Event::Text("t".into()),
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("ag".into()),
    ]);
    assert_eq!(f.text, "tag");
    f.assert_cursor(3, 3);
    assert_eq!(f.output.as_ref().unwrap().cursor_range, Some(f.range()));
    assert!(f.output.as_ref().unwrap().response.changed());
}

#[test]
fn click_then_type_prefix_and_suffix_existing_cursor() {
    let mut f = Field::new("abc", false, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        egui::Event::Text("x".into()),
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("y".into()),
    ]);
    assert_eq!(f.text, "yabcx");
    f.assert_cursor(1, 1);
    assert_eq!(f.output.as_ref().unwrap().cursor_range, Some(f.range()));
}

#[test]
fn click_then_type_part_one_output_matches_stored_selection() {
    let mut f = Field::new("", true, true);
    // Obtain a stable character boundary with the same font/layouter, then empty again.
    f.type_text("abc");
    f.pass(vec![]); // The hint pass still paints the empty galley; refresh it before hit-testing.
    let p = f.position(1);
    f.text.clear();
    f.select(0, 0);
    f.pass(vec![]);
    f.hover(p);
    type_then_click_in_one_pass(&mut f, "abc", p);
    assert_eq!(f.text, "abc");
    f.assert_cursor(1, 1);
    assert_eq!(f.output.as_ref().unwrap().cursor_range, Some(f.range()));
}

#[test]
fn click_then_type_triple_click_hint_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    for _ in 0..2 {
        f.pass(vec![pointer(p, true), pointer(p, false)]);
    }
    f.click_and_type_in_one_pass(p, "t");
    // Old pointer_interaction selects a line in the empty paint galley: 0..0.
    f.assert_cursor(0, 0);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
    f.assert_cursor(2, 2);
}

fn other_button(p: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: p,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn click_then_type_right_click_preserves_selection() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("abc", false, true);
    let p = f.position(1);
    f.select(0, 2);
    f.hover(p);
    f.pass(vec![other_button(p, egui::PointerButton::Secondary, true)]);
    // §1.691 returns false for a non-primary press inside the inclusive selection.
    f.assert_cursor(2, 0);
    f.pass(vec![other_button(p, egui::PointerButton::Secondary, false)]);
    f.type_text("x");
    assert_eq!(f.text, "xc");
    f.assert_cursor(1, 1);
    let mut f = Field::new("abc", false, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        other_button(p, egui::PointerButton::Secondary, true),
        egui::Event::Text("x".into()),
    ]);
    // Old events appends x before the secondary press moves the caret to zero.
    assert_eq!(f.text, "abcx");
    f.assert_cursor(0, 0);
}

#[test]
fn click_then_type_two_presses_hint_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    let q = p + egui::vec2(20.0, 0.0);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        pointer(q, true),
        pointer(q, false),
        egui::Event::Text("t".into()),
    ]);
    // Old events inserts t first; all clicks on the empty paint galley map to 0.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
    f.assert_cursor(2, 2);
}

#[test]
fn click_then_type_multiline_hint_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    f.multiline = true;
    f.pass(vec![]);
    let p = f.rect.center();
    f.hover(p);
    f.click_and_type_in_one_pass(p, "t");
    // Multiline retains the old events-first / empty hint galley order.
    f.assert_cursor(0, 0);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
}

#[test]
fn click_then_type_ime_press_commit_disabled_empty_preedit_unchanged() {
    // out of scope: pinned to the pre-change result
    #[allow(deprecated)]
    let endings = [
        egui::ImeEvent::Commit("z".into()),
        egui::ImeEvent::Disabled,
        egui::ImeEvent::Preedit {
            text: "".into(),
            active_range_chars: None,
        },
    ];
    for ending in endings {
        let mut f = Field::new("", true, true);
        let p = f.rect.center();
        f.hover(p);
        let expected = match &ending {
            egui::ImeEvent::Commit(_) => "z",
            egui::ImeEvent::Preedit { .. } => "",
            _ => "t",
        };
        f.pass(vec![
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "t".into(),
                active_range_chars: None,
            }),
            pointer(p, true),
            pointer(p, false),
            egui::Event::Ime(ending),
        ]);
        // Old events handles all IME first (Disabled is a no-op), then empty-galley press.
        assert_eq!(f.text, expected);
        f.assert_cursor(0, 0);
        f.type_text("ag");
        assert_eq!(f.text, format!("ag{expected}"));
    }
}

#[test]
fn click_then_type_drag_across_boundary_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    f.neighbor = true;
    f.pass(vec![]);
    let p = egui::pos2(f.rect.right() - 2.0, f.rect.center().y);
    let q = p + egui::vec2(4.0, 0.0);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        egui::Event::PointerMoved(q),
        egui::Event::Text("t".into()),
    ]);
    assert_eq!(f.ctx.drag_started_id(), Some(f.id));
    // Old hover fails outside the widget; drag updates against the empty paint galley.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.pass(vec![pointer(q, false)]);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
}

#[test]
fn click_then_type_secondary_held_before_primary_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![other_button(p, egui::PointerButton::Secondary, true)]);
    f.click_and_type_in_one_pass(p, "t");
    // Existing secondary hold excludes reordering; old hint hit-test sets caret to zero.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.pass(vec![other_button(p, egui::PointerButton::Secondary, false)]);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
}

#[test]
fn click_then_type_password_hint_keeps_order() {
    let mut f = Field::new("", true, true);
    f.password = true;
    f.pass(vec![]);
    let p = f.rect.center();
    f.hover(p);
    f.click_and_type_in_one_pass(p, "t");
    f.assert_cursor(1, 1);
    f.type_text("ag");
    assert_eq!(f.text, "tag");
    assert!(!f.output.as_ref().unwrap().galley.text().contains("tag"));
}

#[test]
fn click_then_type_arrow_after_press_retains_focus() {
    let mut f = Field::new("abc", false, true);
    f.neighbor = true;
    f.pass(vec![]);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.click_and_type_in_one_pass(p, "x");
    f.assert_cursor(1, 1);
    f.pass(vec![key(
        egui::Key::ArrowRight,
        true,
        egui::Modifiers::NONE,
    )]);
    assert_eq!(f.text, "xabc");
    f.assert_cursor(2, 2);
    assert!(f.ctx.memory(|m| m.has_focus(f.id)));
    assert_eq!(f.output.as_ref().unwrap().cursor_range, Some(f.range()));
}

#[test]
fn click_then_type_undo_redo_after_reordered_edit() {
    let mut f = Field::new("abc", false, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.click_and_type_in_one_pass(p, "x");
    assert_eq!(f.text, "xabc");
    // Both halves belong to one undo feed pair: undo restores the pre-pass buffer.
    f.pass(vec![key(egui::Key::Z, true, egui::Modifiers::COMMAND)]);
    assert_eq!(f.text, "abc");
    f.assert_cursor(3, 3);
    f.pass(vec![key(egui::Key::Y, true, egui::Modifiers::COMMAND)]);
    assert_eq!(f.text, "xabc");
    f.assert_cursor(1, 1);
}

#[test]
fn click_then_type_other_field_both_draw_orders_and_release_passes() {
    // out of scope: pinned to the pre-change result
    for source_first in [true, false] {
        for release_now in [true, false] {
            for surrender in [
                egui::SurrenderFocusOn::Never,
                egui::SurrenderFocusOn::Presses,
                egui::SurrenderFocusOn::Clicks,
            ] {
                let ctx = egui::Context::default();
                ctx.options_mut(|o| o.input_options.surrender_focus_on = surrender);
                let ids = [
                    egui::Id::unique("source1115"),
                    egui::Id::unique("target1115"),
                ];
                let mut texts = [String::new(), String::new()];
                let mut rects = [egui::Rect::NOTHING; 2];
                let order = if source_first { [0, 1] } else { [1, 0] };
                let mut pass = |events| {
                    ctx.run_ui(raw(events), |ui| {
                        for n in order {
                            rects[n] = egui::TextEdit::singleline(&mut texts[n])
                                .id(ids[n])
                                .hint_text(HINT)
                                .desired_width(280.0)
                                .show(ui)
                                .response
                                .rect;
                        }
                    })
                    .drop_without_applying_deltas();
                    (texts.clone(), rects)
                };
                pass(vec![]);
                ctx.memory_mut(|m| m.request_focus(ids[0]));
                pass(vec![]);
                let (_, r) = pass(vec![]);
                let p = r[1].center();
                pass(vec![egui::Event::PointerMoved(p)]);
                let mut events = vec![pointer(p, true)];
                if release_now {
                    events.push(pointer(p, false));
                }
                events.push(egui::Event::Text("t".into()));
                let (after_press, _) = pass(events);
                // Old order: source draws first -> it sees t only if read_response keeps focus.
                // Target draws first -> it gains focus before source runs, and neither sees t.
                let source_receives = source_first
                    && match surrender {
                        egui::SurrenderFocusOn::Never => true,
                        egui::SurrenderFocusOn::Clicks => !release_now,
                        egui::SurrenderFocusOn::Presses => false,
                    };
                assert_eq!(
                    after_press,
                    [if source_receives { "t" } else { "" }.to_owned(), "".into()]
                );
                let mut events = vec![];
                if !release_now {
                    events.push(pointer(p, false));
                }
                events.push(egui::Event::Text("ag".into()));
                let (after_release, _) = pass(events);
                assert_eq!(after_release, [after_press[0].clone(), "ag".into()]);
                let range = egui::TextEdit::load_state(&ctx, ids[1])
                    .unwrap()
                    .cursor
                    .char_range()
                    .unwrap();
                // On a later release pass the target's newly nonempty galley maps to its end.
                assert_eq!(range.primary.index, egui::text::CharIndex(2));
            }
        }
    }
}

#[test]
fn click_then_type_middle_click_paste_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("abc", false, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        egui::Event::MiddleClickPaste {
            pos: p,
            text: "m".into(),
        },
        egui::Event::Text("x".into()),
    ]);
    // Old events appends x, press moves to zero, then PRIMARY paste inserts m there.
    assert_eq!(f.text, "mabcx");
    f.assert_cursor(1, 1);
    f.type_text("y");
    assert_eq!(f.text, "myabcx");
}

#[test]
fn click_then_type_shift_click_hint_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![
        egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
        egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::SHIFT,
        },
        egui::Event::Text("t".into()),
    ]);
    // Old hint galley clamps the Shift anchor and pointer to 0.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.pass(vec![
        pointer(p, false),
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
}

#[test]
fn click_then_type_positionless_release_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("abc", false, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        egui::Event::PointerGone,
        egui::Event::PointerButtonReleased {
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::Text("x".into()),
    ]);
    // No interact position -> old pointer handling is skipped, events retains caret 4.
    assert_eq!(f.text, "abcx");
    f.assert_cursor(4, 4);
    f.type_text("ag");
    assert_eq!(f.text, "abcxag");
}

#[test]
fn click_then_type_long_hold_release_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("abc", false, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.time = Some(10.0);
    f.hover(p);
    // Native edge timestamps make a non-click release inside a single pass.
    f.pass(vec![
        egui::Event::PointerButtonTime {
            button: egui::PointerButton::Primary,
            pressed: true,
            time: 0.0,
        },
        pointer(p, true),
        egui::Event::PointerButtonTime {
            button: egui::PointerButton::Primary,
            pressed: false,
            time: 5.0,
        },
        pointer(p, false),
        egui::Event::Text("x".into()),
    ]);
    assert!(!f.ctx.input(|i| i.pointer.any_click()));
    // Old non-click release has neither clicked, held nor drag-stopped Response:
    // interact_pointer_pos is absent, so the events-first caret remains at 4.
    assert_eq!(f.text, "abcx");
    f.assert_cursor(4, 4);
    f.type_text("ag");
    assert_eq!(f.text, "abcxag");
}

#[test]
fn click_then_type_release_side_double_click_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    let q = p + egui::vec2(7.0, 0.0);
    f.hover(p);
    f.pass(vec![pointer(p, true), pointer(p, false)]);
    f.pass(vec![egui::Event::PointerMoved(q)]);
    f.pass(vec![
        pointer(q, true),
        egui::Event::PointerMoved(p + egui::vec2(2.0, 0.0)),
        pointer(p + egui::vec2(2.0, 0.0), false),
        egui::Event::Text("t".into()),
    ]);
    assert!(f.output.as_ref().unwrap().response.double_clicked());
    // Release counts as double although press is outside max_click_dist; old empty word is 0..0.
    f.assert_cursor(0, 0);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
}

#[test]
fn click_then_type_focus_acquired_during_pass_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, false);
    let p = f.rect.center();
    f.hover(p);
    f.focus_during_pass = true;
    f.click_and_type_in_one_pass(p, "t");
    // has_focus alone is insufficient: old events inserts t then empty hint hit-test sets 0.
    f.assert_cursor(0, 0);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
}

#[test]
fn click_then_type_enter_after_press_finishes_suffix() {
    let mut f = Field::new("abc", false, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("x".into()),
        key(egui::Key::Enter, true, egui::Modifiers::NONE),
        egui::Event::Text("y".into()),
    ]);
    assert_eq!(f.text, "xabc");
    f.assert_cursor(1, 1);
    assert!(!f.ctx.memory(|m| m.has_focus(f.id)));
}

#[test]
fn click_then_type_tab_after_press_moves_focus() {
    let mut f = Field::new("abc", false, true);
    f.neighbor = true;
    f.pass(vec![]);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("x".into()),
        key(egui::Key::Tab, true, egui::Modifiers::NONE),
    ]);
    // Memory applies Tab movement regardless of TextEdit event order; old and new focus results agree.
    assert!(!f.ctx.memory(|m| m.has_focus(f.id)));
    assert!(!f.ctx.memory(|m| m.has_focus(f.neighbor_id)));
    let text_after_press = f.text.clone();
    let range_after_press = f.range();
    let output_range_after_press = f.output.as_ref().unwrap().cursor_range;
    f.pass(vec![]);
    assert!(!f.ctx.memory(|m| m.has_focus(f.id)));
    // r6 condition 10 returns to Whole: x goes to the old end, then press to 0.
    assert_eq!(text_after_press, "abcx");
    assert_eq!(
        (
            range_after_press.primary.index.0,
            range_after_press.secondary.index.0
        ),
        (0, 0)
    );
    let output_range = output_range_after_press.unwrap();
    assert_eq!(
        (output_range.primary.index.0, output_range.secondary.index.0),
        (4, 4)
    );
    assert_eq!(f.text, "abcx");
    f.assert_cursor(0, 0);
}

#[test]
fn click_then_type_hint_accesskit_selection_catches_up_next_pass() {
    let mut f = Field::new("", true, true);
    f.ctx.enable_accesskit();
    f.pass(vec![]);
    let p = f.rect.center();
    f.hover(p);
    f.click_and_type_in_one_pass(p, "t");
    f.assert_cursor(1, 1);
    // The paint galley is intentionally empty in the hint pass; AccessKit uses that galley.
    assert_eq!(f.accesskit_selection, Some((0, 0)));
    f.pass(vec![]);
    assert_eq!(f.accesskit_selection, Some((1, 1)));
}

#[test]
fn click_then_type_auto_width_paste_next_pass_geometry() {
    let mut f = Field::new("abc", false, true);
    f.auto_width = true;
    f.pass(vec![]);
    let old_width = f.rect.width();
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    let pasted = "long pasted text ".repeat(8);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        egui::Event::Paste(pasted.clone()),
    ]);
    assert_eq!(f.text, format!("{pasted}abc"));
    f.assert_cursor(pasted.len(), pasted.len());
    f.pass(vec![]);
    let output = f.output.as_ref().unwrap();
    assert!(f.rect.width() > old_width);
    assert!(output.galley.size().x <= output.text_clip_rect.width() + 1.0);
    // Public geometry observes the horizontal offset: the final caret must be inside the clip.
    let caret = output.galley_pos
        + output
            .galley
            .pos_from_cursor(f.range().primary)
            .center()
            .to_vec2();
    assert!(output.text_clip_rect.expand(1.0).contains(caret));
}

#[test]
fn click_then_type_shift_after_left_press_empty_hint_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
        egui::Event::Text("X".into()),
    ]);
    // Old events inserts X before Shift-click reads the empty paint galley: both ends clamp to 0.
    assert_eq!(f.text, "X");
    f.assert_cursor(0, 0);
    f.pass(vec![
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        egui::Event::Text("ag".into()),
    ]);
    assert_eq!(f.text, "agX");
    f.assert_cursor(2, 2);
}

#[test]
fn click_then_type_undo_in_suffix_uses_single_feed_pair() {
    let mut f = Field::new("abc", false, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("x".into()),
        key(egui::Key::Z, true, egui::Modifiers::COMMAND),
    ]);
    assert_eq!(f.text, "abc");
    f.assert_cursor(3, 3);
}

#[test]
fn click_then_type_long_hold_without_release_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.time = Some(10.0);
    f.hover(p);
    f.pass(vec![
        egui::Event::PointerButtonTime {
            button: egui::PointerButton::Primary,
            pressed: true,
            time: 0.0,
        },
        pointer(p, true),
        egui::Event::Text("t".into()),
    ]);
    assert!(!f.ctx.input(|i| i.pointer.could_any_button_be_click()));
    // Old held Response has a pointer position; the empty hint galley moves caret back to 0.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
    // Still held, so the drag extends the selection to the pointer, as in the old code.
    f.assert_cursor(3, 2);
}

#[test]
fn click_then_type_carried_ime_composition_press_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    #[allow(deprecated)]
    f.pass(vec![
        egui::Event::Ime(egui::ImeEvent::Enabled),
        egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "t".into(),
            active_range_chars: None,
        }),
    ]);
    f.pass(vec![]); // Paint the composition before pressing at its end.
    let p = f.position(1);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("x".into()),
    ]);
    // Old Text replaces the selected preedit t, then the press maps to the end of x.
    assert_eq!(f.text, "x");
    f.assert_cursor(1, 1);
    f.assert_ime_interrupt(true);
}

#[test]
fn click_then_type_press_shift_released_before_text_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("abc", false, true);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::SHIFT,
        },
        pointer(p, false),
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        egui::Event::Text("x".into()),
    ]);
    // Old events appends x; pointer_interaction reads final Shift=false and collapses at zero.
    assert_eq!(f.text, "abcx");
    f.assert_cursor(0, 0);
}

#[test]
fn click_then_type_press_side_double_click_unchanged() {
    // out of scope: pinned to the pre-change result
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![pointer(p, true), pointer(p, false)]);
    let q = p + egui::vec2(2.0, 0.0);
    let r = p + egui::vec2(7.0, 0.0);
    f.hover(q);
    f.pass(vec![
        pointer(q, true),
        egui::Event::PointerMoved(r),
        pointer(r, false),
        egui::Event::Text("t".into()),
    ]);
    assert!(!f.output.as_ref().unwrap().response.double_clicked());
    // Release is single, but SelectGranularity::of_press uses the double-counted press.
    f.assert_cursor(0, 0);
    f.type_text("ag");
    assert_eq!(f.text, "agt");
}

#[test]
fn click_then_type_uses_press_position_not_release_position() {
    let mut f = Field::new("abc", false, true);
    let p = f.position(1);
    let q = p + egui::vec2(5.0, 0.0);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        egui::Event::PointerMoved(q),
        pointer(q, false),
        egui::Event::Text("x".into()),
    ]);
    assert_eq!(f.text, "axbc");
    f.assert_cursor(2, 2);
}

#[test]
fn click_then_type_filtered_key_before_raw_press_boundary() {
    for modifiers in [egui::Modifiers::NONE, egui::Modifiers::CTRL] {
        let mut f = Field::new("abc", false, true);
        let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
        f.hover(p);
        f.pass(vec![
            key(egui::Key::Tab, true, modifiers),
            key(egui::Key::Tab, false, modifiers),
            pointer(p, true),
            key(egui::Key::ArrowRight, true, egui::Modifiers::NONE),
            pointer(p, false),
        ]);
        // Both Tabs are filtered out. Reusing raw index 2 on that list would apply ArrowRight before the press.
        // Old result: ArrowRight at the end does nothing, then the press places the caret at 0.
        assert_eq!(f.text, "abc");
        // Plain Tab navigates and stays Whole. Ctrl+Tab does not navigate: splitting
        // must use the raw boundary, not raw index 2 on the filtered event list.
        let expected = if modifiers.ctrl { 1 } else { 0 };
        f.assert_cursor(expected, expected);
    }
}

#[test]
fn click_then_type_snapshot_survives_layouter_consuming_key() {
    let mut f = Field::new("", true, true);
    f.consume_during_layout = true;
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![
        egui::Event::Text("t".into()),
        key(egui::Key::F1, true, egui::Modifiers::NONE),
        key(egui::Key::F1, true, egui::Modifiers::NONE),
        key(egui::Key::F1, true, egui::Modifiers::NONE),
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("ag".into()),
    ]);
    assert!(!f.ctx.input(|i| i.key_pressed(egui::Key::F1)));
    assert_eq!(f.text, "tag");
    f.assert_cursor(3, 3);
}

#[test]
fn click_then_type_tag_enter_before_press_commits_old_draft() {
    // out of scope: pinned to the pre-change result
    let mut h = dialogs::tag_apply_absent_harness();
    h.type_text("rzz");
    let p = probe::fields()
        .into_iter()
        .rev()
        .find(|f| f.id == h.id)
        .map(|field| egui::pos2(field.rect.right() - 20.0, field.rect.center().y))
        .unwrap();
    // Stay well away from the setup click at the center, so double-click exclusion cannot mask Enter.
    h.tick(vec![egui::Event::PointerMoved(p)]);
    // This pass commits and clears the draft; the typing harness's end-caret contract is inapplicable.
    h.checks = FieldChecks::Opening;
    h.tick(vec![
        key(egui::Key::Enter, true, egui::Modifiers::NONE),
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("x".into()),
    ]);
    // Old events stops at Enter, so tag_apply normalizes rzz and then clears the field.
    assert_eq!(h.env.tag_apply_input, "");
    let labels: Vec<_> = h
        .env
        .pending_tag_undos
        .values()
        .map(|pending| pending.summary.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(labels, ["#rzz"]);
}

// §1.1115 §9: Enabled is the Windows start-composition witness. Bare Context
// tests do not simulate the OS reacting to should_interrupt_composition.
#[allow(deprecated)]
fn ime_enabled() -> egui::Event {
    egui::Event::Ime(egui::ImeEvent::Enabled)
}

#[allow(deprecated)]
fn ime_disabled() -> egui::Event {
    egui::Event::Ime(egui::ImeEvent::Disabled)
}

fn ime_preedit(text: &str) -> egui::Event {
    egui::Event::Ime(egui::ImeEvent::Preedit {
        text: text.into(),
        active_range_chars: None,
    })
}

fn ime_commit(text: &str) -> egui::Event {
    egui::Event::Ime(egui::ImeEvent::Commit(text.into()))
}

fn ime_click(pos: egui::Pos2, preedit: &str) -> Vec<egui::Event> {
    vec![
        pointer(pos, true),
        pointer(pos, false),
        ime_enabled(),
        ime_preedit(preedit),
    ]
}

fn finish_tagi(f: &mut Field) {
    for text in ["た", "たg", "たぎ"] {
        f.pass(vec![ime_preedit(text)]);
        assert_eq!(f.text, text);
        f.assert_cursor(text.chars().count(), 0);
    }
    f.pass(vec![ime_preedit(""), ime_commit("たぎ")]);
    assert_eq!(f.text, "たぎ");
    f.assert_cursor(2, 2);
    f.pass(vec![ime_disabled()]);
    assert_eq!(f.text, "たぎ");
    f.assert_cursor(2, 2);
}

#[test]
fn click_then_type_ime_empty_hint_composition_continues() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(ime_click(p, "t"));
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 0);
    f.assert_ime_interrupt(false);
    finish_tagi(&mut f);
}

#[test]
fn click_then_type_ime_trailing_modifiers_none_keeps_composition() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    let mut events = ime_click(p, "t");
    // App's resync appends this even when the modifier value is unchanged.
    events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    f.pass(events);
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 0);
    f.assert_ime_interrupt(false);
    finish_tagi(&mut f);
}

#[test]
fn click_then_type_ime_trailing_shift_unchanged() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    let mut events = ime_click(p, "t");
    events.push(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    f.pass(events);
    // Derived from pre-r5 code, not measured: condition 6 keeps this Whole.
    // Preedit selects t, then Shift-click clamps both ends to the empty hint
    // galley at 0 and changes its purpose to Selection, requesting interruption.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
    f.pass(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
    for text in ["た", "たg", "たぎ"] {
        f.pass(vec![ime_preedit(text)]);
        assert_eq!(f.text, format!("{text}t"));
        f.assert_cursor(text.chars().count(), 0);
    }
    f.pass(vec![ime_preedit(""), ime_commit("たぎ"), ime_disabled()]);
    assert_eq!(f.text, "たぎt");
    f.assert_cursor(2, 2);
}

#[test]
fn click_then_type_ime_two_preedits_in_press_pass() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    let mut events = ime_click(p, "t");
    events.push(ime_preedit("た"));
    f.pass(events);
    assert_eq!(f.text, "た");
    f.assert_cursor(1, 0);
    f.assert_ime_interrupt(false);
    f.pass(vec![ime_preedit("たぐ")]);
    assert_eq!(f.text, "たぐ");
    f.assert_cursor(2, 0);
    f.pass(vec![ime_preedit(""), ime_commit("たぐ"), ime_disabled()]);
    assert_eq!(f.text, "たぐ");
    f.assert_cursor(2, 2);
}

#[test]
fn click_then_type_ime_existing_text_inserts_at_press() {
    let mut f = Field::new("abcdef", false, true);
    let p = f.position(3);
    f.hover(p);
    f.pass(ime_click(p, "z"));
    assert_eq!(f.text, "abczdef");
    f.assert_cursor(4, 3);
    f.assert_ime_interrupt(false);
    f.pass(vec![ime_commit("ず")]);
    assert_eq!(f.text, "abcずdef");
    f.assert_cursor(4, 4);
}

#[test]
fn click_then_type_ime_enabled_only_after_press() {
    let mut f = Field::new("abcdef", false, true);
    let p = f.position(3);
    f.hover(p);
    f.pass(vec![pointer(p, true), pointer(p, false), ime_enabled()]);
    assert_eq!(f.text, "abcdef");
    f.assert_cursor(3, 3);
    f.assert_ime_interrupt(false);
    f.pass(vec![ime_preedit("z")]);
    assert_eq!(f.text, "abczdef");
    f.assert_cursor(4, 3);
    f.pass(vec![ime_commit("ず")]);
    assert_eq!(f.text, "abcずdef");
    f.assert_cursor(4, 4);
}

#[test]
fn click_then_type_ime_before_press_unchanged() {
    // Derived from the old Whole path, not measured: preedit first, then the
    // empty hint galley collapses the range and turns it into Selection.
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![
        ime_enabled(),
        ime_preedit("t"),
        pointer(p, true),
        pointer(p, false),
    ]);
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
    f.pass(vec![ime_preedit(""), ime_disabled()]);
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
}

#[test]
fn click_then_type_ime_nonowner_snapshot_unchanged() {
    let mut f = Field::new("abcdef", false, true);
    let p = f.position(3);
    f.hover(p);
    // The layouter restores focus after show_returning_text snapshots false.
    // Both old and new ignore the Ime events; request_focus still interrupts.
    f.focus_during_layout = true;
    f.pass(ime_click(p, "z"));
    assert_eq!(f.text, "abcdef");
    f.assert_cursor(3, 3);
    f.assert_ime_interrupt(true);
    // Whole publishes events' pre-press range, independently of the stored
    // post-press caret. Removing the owner check wrongly splits and yields 3.
    f.assert_output_cursor(6, 6);
    f.pass(vec![ime_preedit("")]);
    assert_eq!(f.text, "abcdef");
    f.assert_cursor(3, 3);
}

#[test]
fn click_then_type_ime_off_press_still_interrupts() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.click_and_type_in_one_pass(p, "t");
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 1);
    f.assert_ime_interrupt(true);
}

#[test]
fn click_then_type_ime_release_next_pass_unchanged() {
    // Derived old result: no same-pass release => Whole. A later click clears
    // the purpose again, and bare Disabled does not remove ordinary text.
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![pointer(p, true), ime_enabled(), ime_preedit("t")]);
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
    f.pass(vec![pointer(p, false)]);
    assert!(f.output.as_ref().unwrap().response.clicked());
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.pass(vec![ime_disabled()]);
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
}

#[test]
fn click_then_type_ime_held_drag_unchanged() {
    // Derived old result: z is appended before press at 3; the later drag
    // selects defz. The next preedit replaces that selection even on old code.
    let mut f = Field::new("abcdef", false, true);
    let p = f.position(3);
    f.hover(p);
    f.pass(vec![pointer(p, true), ime_enabled(), ime_preedit("z")]);
    assert_eq!(f.text, "abcdefz");
    f.assert_cursor(3, 3);
    f.assert_ime_interrupt(true);
    let end = f.position(7);
    f.pass(vec![egui::Event::PointerMoved(end)]);
    assert_eq!(f.text, "abcdefz");
    f.assert_cursor(7, 3);
    f.pass(vec![ime_preedit("zu")]);
    assert_eq!(f.text, "abczu");
    f.assert_cursor(5, 3);
}

#[test]
fn click_then_type_ime_selected_stale_preedit_commit_unchanged() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![pointer(p, true)]);
    assert_eq!(f.text, "");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
    f.pass(vec![pointer(p, false), ime_enabled(), ime_preedit("t")]);
    // Whole inserts a selected preedit, then clicked() changes its purpose
    // to Selection without collapsing it. The next press must stay Whole.
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 0);
    let q = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(q);
    f.pass(vec![
        pointer(q, true),
        pointer(q, false),
        ime_preedit(""),
        ime_commit("た"),
    ]);
    // Derived old result: empty preedit is ignored; Commit replaces t, then
    // pointer_interaction collapses at q. Moving the press first would leave t.
    assert_eq!(f.text, "た");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
}

fn ime_selection_request(id: egui::Id) -> egui::Event {
    use egui::accesskit::{Action, ActionData, ActionRequest, TextPosition, TextSelection, TreeId};
    let position = |character_index| TextPosition {
        node: id.with(0_usize).with(0_usize).accesskit_id(),
        character_index,
    };
    egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::SetTextSelection,
        target_node: id.accesskit_id(),
        target_tree: TreeId::ROOT,
        data: Some(ActionData::SetTextSelection(TextSelection {
            anchor: position(1),
            focus: position(2),
        })),
    })
}

#[test]
fn click_then_type_ime_mixed_selection_unchanged() {
    for accesskit in [true, false] {
        let mut f = Field::new("abcdef", false, true);
        f.ctx.enable_accesskit();
        f.pass(vec![]);
        let p = f.position(3);
        f.hover(p);
        let mut events = ime_click(p, "z");
        events.push(if accesskit {
            ime_selection_request(f.id)
        } else {
            key(egui::Key::A, true, egui::Modifiers::COMMAND)
        });
        f.pass(events);
        // Derived old result: Whole appends z, changes selection, then the
        // press collapses at 3 and sets Selection. Cancel must leave b intact.
        assert_eq!(f.text, "abcdefz");
        f.assert_cursor(3, 3);
        f.assert_ime_interrupt(true);
        f.pass(vec![ime_preedit("")]);
        assert_eq!(f.text, "abcdefz");
        f.assert_cursor(3, 3);
    }
}

#[test]
fn click_then_type_ime_first_event_not_enabled_unchanged() {
    let first_events = [
        ime_disabled(),
        ime_preedit(""),
        ime_preedit("t"),
        ime_commit("た"),
        egui::Event::Ime(egui::ImeEvent::DeleteSurrounding {
            before_chars: 0,
            after_chars: 0,
        }),
    ];
    for (first, expected) in first_events.into_iter().zip(["", "", "t", "た", ""]) {
        let mut f = Field::new("", true, true);
        let p = f.rect.center();
        f.hover(p);
        f.pass(vec![pointer(p, true), pointer(p, false), first]);
        // Whole's empty paint galley maps to 0 even after Preedit/Commit.
        assert_eq!(f.text, expected);
        f.assert_cursor(0, 0);
        f.assert_ime_interrupt(true);
    }
    // Enabled in an earlier pass is not a new-composition witness for this click.
    let mut f = Field::new("", true, true);
    f.pass(vec![ime_enabled()]);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![pointer(p, true), pointer(p, false), ime_preedit("t")]);
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
}

#[test]
fn click_then_type_ime_disabled_then_enabled_after_press_unchanged() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        ime_disabled(),
        ime_enabled(),
        ime_preedit("t"),
    ]);
    // 4041d85a7 Whole: Enabled after Disabled does not change the first witness.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
}

#[test]
fn click_then_type_ime_read_only_unchanged() {
    let mut f = Field::new("abcdef", false, true);
    f.read_only = true;
    f.pass(vec![]);
    let p = f.position(3);
    f.hover(p);
    f.pass(ime_click(p, "t"));
    // 4041d85a7 Whole: &str ignores mutations, events publishes 6, pointer stores 3.
    assert_eq!(f.text, "abcdef");
    f.assert_cursor(3, 3);
    f.assert_output_cursor(6, 6);
    // Read-only editors do not publish platform IME output.
    assert!(f.ime_output.is_none());
}

#[test]
fn click_then_type_tab_with_second_field_whole_unchanged() {
    // Plain egui without mIV's Tab policy: navigation remains enabled.
    let mut f = Field::new("", true, true);
    f.second_field = true;
    f.pass(vec![]);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("x".into()),
        key(egui::Key::Tab, true, egui::Modifiers::NONE),
    ]);
    // Derived from pre-§1.1115 Whole, not measured: events inserts x before
    // allocation handles Tab, and the empty hint hit-test stores caret 0.
    // request_focus restores this field but leaves give_to_next set; the
    // second field takes focus, then surrenders it due to the click elsewhere.
    // The leftover text is the existing §1.1116 same-pass input-owner problem.
    assert_eq!(f.text, "x");
    f.assert_cursor(0, 0);
    f.assert_output_cursor(1, 1);
    f.assert_ime_interrupt(true);
    assert_eq!(f.second_text, "");
    assert_ne!(f.neighbor_id, egui::Id::NULL);
    assert_eq!(f.ctx.memory(|m| m.focused()), None);
}

#[test]
fn click_then_type_tab_policy_preserves_ime_off_press_order() {
    let mut f = Field::with_tab_policy("abc", false);
    f.second_field = true;
    f.pass(vec![]);
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        egui::Event::Text("x".into()),
        key(egui::Key::Tab, true, egui::Modifiers::NONE),
    ]);
    assert_eq!(f.text, "xabc");
    f.assert_cursor(1, 1);
    f.assert_output_cursor(1, 1);
    f.assert_ime_interrupt(true);
    assert!(f.ctx.memory(|m| m.has_focus(f.id)));
    assert!(!f.ctx.memory(|m| m.has_focus(f.neighbor_id)));
    assert_eq!(f.second_text, "");
}

#[test]
fn click_then_type_tab_policy_ime_still_uses_whole() {
    let mut f = Field::with_tab_policy("", true);
    f.second_field = true;
    f.pass(vec![]);
    let p = f.rect.center();
    f.hover(p);
    let mut events = ime_click(p, "t");
    events.push(key(egui::Key::Tab, true, egui::Modifiers::NONE));
    f.pass(events);
    // Derived from source, not measured: policy cancels traversal, but raw 9d
    // still excludes the pressed Tab. Whole preedit precedes the hint hit-test.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_output_cursor(1, 0);
    f.assert_ime_interrupt(true);
    assert!(f.ctx.memory(|m| m.has_focus(f.id)));
    assert!(!f.ctx.memory(|m| m.has_focus(f.neighbor_id)));
    assert_eq!(f.second_text, "");
}

#[test]
fn click_then_type_ime_tab_with_second_field_whole_unchanged() {
    // Plain egui without mIV's Tab policy: navigation remains enabled.
    let mut f = Field::new("", true, true);
    f.second_field = true;
    f.pass(vec![]);
    let p = f.rect.center();
    f.hover(p);
    let mut events = ime_click(p, "t");
    events.push(key(egui::Key::Tab, true, egui::Modifiers::NONE));
    f.pass(events);
    // Same pre-§1.1115 Whole focus sequence as the IME-off test above.
    // Preedit's output range precedes the press, which turns the stored range
    // into Selection at 0. Neither field ends focused; ordinary t stays behind.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_output_cursor(1, 0);
    f.assert_ime_interrupt(true);
    assert_eq!(f.second_text, "");
    assert_ne!(f.neighbor_id, egui::Id::NULL);
    assert_eq!(f.ctx.memory(|m| m.focused()), None);
}

#[test]
fn click_then_type_ime_tab_after_preedit_without_second_field_unchanged() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    let mut events = ime_click(p, "t");
    events.push(key(egui::Key::Tab, true, egui::Modifiers::NONE));
    f.pass(events);
    // 4041d85a7 Whole: preedit first, empty hint hit-test second. The click
    // requests focus back; without a later focusable widget it stays here.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
    assert!(f.ctx.memory(|m| m.has_focus(f.id)));
    f.pass(vec![ime_preedit("")]);
    assert_eq!(f.text, "t");
}

#[test]
fn click_then_type_ime_shift_tab_released_before_pass_end_unchanged() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    let mut events = ime_click(p, "t");
    events.extend([
        egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
        key(egui::Key::Tab, true, egui::Modifiers::SHIFT),
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
    f.pass(events);
    // Final Shift=false does not erase begin_pass's Previous request.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
    assert!(f.ctx.memory(|m| m.has_focus(f.id)));
}

#[test]
fn click_then_type_ime_tab_before_press_unchanged() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    let mut events = vec![key(egui::Key::Tab, true, egui::Modifiers::NONE)];
    events.extend(ime_click(p, "t"));
    f.pass(events);
    // Outside 9d's suffix, but common condition 10 / 9e rejects navigation.
    assert_eq!(f.text, "t");
    f.assert_cursor(0, 0);
    f.assert_ime_interrupt(true);
    assert!(f.ctx.memory(|m| m.has_focus(f.id)));
}

#[test]
fn click_then_type_ime_filtered_pressed_keys_without_navigation_unchanged() {
    for key_code in [egui::Key::Tab, egui::Key::ArrowRight, egui::Key::Escape] {
        let mut f = Field::new("", true, true);
        let p = f.rect.center();
        f.hover(p);
        let mut events = ime_click(p, "t");
        // Ctrl prevents begin_pass from producing a navigation direction, but
        // Tab/Escape are filtered out; singleline passes ArrowRight. Raw 9d
        // excludes all three pressed keys independently of the field filter.
        events.push(key(key_code, true, egui::Modifiers::CTRL));
        f.pass(events);
        assert_eq!(f.text, "t");
        f.assert_cursor(0, 0);
        f.assert_ime_interrupt(true);
        assert!(f.ctx.memory(|m| m.has_focus(f.id)));
    }
}

#[test]
fn click_then_type_ime_timed_windows_click() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.time = Some(9.9);
    f.hover(p);
    // As in the long-hold test, Field::time sets both clocks; these edges
    // describe a 50ms click, not the age of the pass or a synthetic untimed click.
    f.time = Some(10.06);
    f.pass(vec![
        egui::Event::PointerButtonTime {
            button: egui::PointerButton::Primary,
            pressed: true,
            time: 10.0,
        },
        pointer(p, true),
        egui::Event::PointerButtonTime {
            button: egui::PointerButton::Primary,
            pressed: false,
            time: 10.05,
        },
        pointer(p, false),
        ime_enabled(),
        ime_preedit("t"),
    ]);
    assert!(f.output.as_ref().unwrap().response.clicked());
    assert!(!f.output.as_ref().unwrap().response.double_clicked());
    assert!(f.ctx.input(|i| i.pointer.button_edges().any(|edge| {
        !edge.pressed
            && matches!(edge.click, Some((_, 1)))
            && edge
                .time
                .input
                .is_some_and(|time| (time - 10.05).abs() < 1e-6)
    })));
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 0);
    f.assert_ime_interrupt(false);
    finish_tagi(&mut f);
}

#[test]
fn click_then_type_ime_release_after_preedit_same_pass() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        ime_enabled(),
        ime_preedit("t"),
        pointer(p, false),
    ]);
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 0);
    f.assert_ime_interrupt(false);
    finish_tagi(&mut f);
}

#[test]
fn click_then_type_ime_preserves_other_interrupt_request() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.interrupt_before_edit = true;
    f.pass(ime_click(p, "t"));
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 0);
    f.assert_ime_interrupt(true);
    f.pass(vec![ime_preedit("")]);
    assert_eq!(f.text, "");
    f.assert_cursor(0, 0);
}

#[test]
fn click_then_type_ime_normalized_commit() {
    let mut f = Field::with_ime_policy("", true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(ime_click(p, "t"));
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 0);
    f.assert_ime_interrupt(false);
    for text in ["た", "たg", "たぎ"] {
        f.pass(vec![ime_preedit(text)]);
        assert_eq!(f.text, text);
        f.assert_cursor(text.chars().count(), 0);
    }
    let events = vec![ime_commit("たぎ"), ime_disabled()];
    f.pass(events.clone());
    assert_eq!(f.ctx.input(|i| i.events.clone()), events);
    assert_eq!(f.text, "たぎ");
    f.assert_cursor(2, 2);
}

#[test]
fn click_then_type_ime_normalized_cancel() {
    for initial in ["", "abcdef"] {
        for disabled in [true, false] {
            let mut f = Field::with_ime_policy(initial, initial.is_empty());
            let index = if initial.is_empty() { 0 } else { 3 };
            let p = if initial.is_empty() {
                f.rect.center()
            } else {
                f.position(index)
            };
            f.hover(p);
            f.pass(ime_click(p, "t"));
            assert_eq!(f.text, if initial.is_empty() { "t" } else { "abctdef" });
            f.assert_cursor(index + 1, index);
            f.assert_ime_interrupt(false);
            f.pass(vec![ime_preedit("た")]);
            assert_eq!(
                f.text,
                if initial.is_empty() {
                    "た"
                } else {
                    "abcたdef"
                }
            );
            f.assert_cursor(index + 1, index);
            let end = if disabled {
                ime_disabled()
            } else {
                ime_commit("")
            };
            f.pass(vec![end.clone()]);
            // Check the normalization itself, not just empty Commit's own cancel.
            assert_eq!(
                f.ctx.input(|i| i.events.clone()),
                vec![ime_preedit(""), end]
            );
            assert_eq!(f.text, initial);
            f.assert_cursor(index, index);
        }
    }
}

#[test]
fn click_then_type_ime_candidate_rect_catches_up_next_pass() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(ime_click(p, "t"));
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 0);
    f.assert_ime_interrupt(false);
    let first_rect = f.ime_output.unwrap().cursor_rect;
    f.pass(vec![]);
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 0);
    let rect = f.ime_output.unwrap().cursor_rect;
    assert!(rect.center().x > first_rect.center().x);
    assert!((rect.center().x - f.position(1).x).abs() <= 1.0);
    assert!((rect.center().y - f.position(1).y).abs() <= 1.0);
}

#[test]
fn typing_tag_apply_click_then_type_ime_same_pass() {
    let mut h = dialogs::tag_apply_absent_harness();
    let p = probe::fields()
        .into_iter()
        .rev()
        .find(|field| field.id == h.id)
        .map(|field| egui::pos2(field.rect.right() - 20.0, field.rect.center().y))
        .expect("tag field drawn");
    h.tick(vec![egui::Event::PointerMoved(p)]);
    // Capture platform output on the actual App press frame; tick() otherwise
    // drops it. Later frames use the harness's normal composition assertions.
    h.frame += 1;
    probe::begin_frame();
    let mut input = raw(ime_click(p, "t"));
    input.screen_rect = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(1600.0, 900.0),
    ));
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .focused = Some(true);
    let frame = h.backend.update(&mut h.env.app, input);
    assert!(
        !frame
            .platform_output
            .ime
            .unwrap()
            .should_interrupt_composition
    );
    frame.drop_without_applying_deltas();
    assert!(
        probe::take_actions().is_empty(),
        "IME input became an App shortcut"
    );
    h.expected = "t".into();
    h.composition_start = Some(0);
    h.assert_field();
    for text in ["た", "たg", "たぎ"] {
        h.expected = text.into();
        h.tick(vec![ime_preedit(text)]);
    }
    h.composition_start = None;
    h.tick(vec![ime_preedit(""), ime_commit("たぎ"), ime_disabled()]);
    assert_eq!(h.env.tag_apply_input, "たぎ");
}
