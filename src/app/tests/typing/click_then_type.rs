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

/// A bare egui Context with one single-line TextEdit; no App, no IME helper.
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
    focus_during_pass: bool,
    accesskit_selection: Option<(usize, usize)>,
}

impl Field {
    fn new(initial: &str, hint: bool, focused: bool) -> Self {
        let mut field = Self {
            ctx: egui::Context::default(),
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
            focus_during_pass: false,
            accesskit_selection: None,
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
        let hint = self.hint;
        let multiline = self.multiline;
        let password = self.password;
        let auto_width = self.auto_width;
        let neighbor = self.neighbor;
        let requested_id = self.id;
        let focus_during_pass = std::mem::take(&mut self.focus_during_pass);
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
            let result = edit.show(ui);
            id = result.response.id;
            rect = result.response.rect;
            if neighbor {
                ui.put(
                    egui::Rect::from_min_size(
                        egui::pos2(rect.right(), rect.top()),
                        egui::vec2(30.0, rect.height()),
                    ),
                    egui::Button::new("neighbor"),
                );
            }
            output = Some(result);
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
        frame.drop_without_applying_deltas();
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
    // Pin (design §4.1 common condition 5, review r3 P1-1): a double click is
    // out of scope for both parts of the fix. Hit-testing the word selection
    // against the galley that already contains `t` would select `t` and let
    // the next `ag` replace it, so the current result must stay as it is.
    let mut field = Field::new("", true, true);
    let center = field.rect.center();
    field.hover(center);
    field.pass(vec![pointer(center, true), pointer(center, false)]);
    field.click_and_type_in_one_pass(center, "t");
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
    let mut h = dialogs::tag_apply_harness();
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
    h.expected.push('a');
    h.tick(vec![
        pointer(target, true),
        pointer(target, false),
        key(egui::Key::A, true, egui::Modifiers::NONE),
        egui::Event::Text("a".into()),
    ]);
    h.tick(vec![key(egui::Key::A, false, egui::Modifiers::NONE)]);
    h.type_text("lp");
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
}

#[test]
fn click_then_type_two_presses_hint_unchanged() {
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
    let p = egui::pos2(f.rect.left() + 1.0, f.rect.center().y);
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        pointer(p, false),
        key(egui::Key::ArrowRight, true, egui::Modifiers::NONE),
    ]);
    f.assert_cursor(1, 1);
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
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
    f.hover(p);
    f.pass(vec![
        pointer(p, true),
        egui::Event::PointerGone,
        egui::Event::PointerButtonReleased {
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::Text("t".into()),
    ]);
    // No interact position -> old pointer handling is skipped, events retains caret 1.
    assert_eq!(f.text, "t");
    f.assert_cursor(1, 1);
    f.type_text("ag");
    assert_eq!(f.text, "tag");
}

#[test]
fn click_then_type_long_hold_release_unchanged() {
    let mut f = Field::new("", true, true);
    let p = f.rect.center();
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
        egui::Event::Text("t".into()),
    ]);
    assert!(!f.ctx.input(|i| i.pointer.any_click()));
    // Old non-click release has neither clicked, held nor drag-stopped Response:
    // interact_pointer_pos is absent, so the events-first caret remains at 1.
    f.assert_cursor(1, 1);
    f.type_text("ag");
    assert_eq!(f.text, "tag");
}

#[test]
fn click_then_type_release_side_double_click_unchanged() {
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
    // TextEdit filters Tab out; Memory handles traversal. With only one field focus may wrap.
    assert_eq!(f.output.as_ref().unwrap().cursor_range, Some(f.range()));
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
