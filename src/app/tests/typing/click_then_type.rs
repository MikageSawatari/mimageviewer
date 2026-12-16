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
}

impl Field {
    fn new(initial: &str, hint: bool, focused: bool) -> Self {
        let mut field = Self {
            ctx: egui::Context::default(),
            text: initial.to_owned(),
            hint,
            id: egui::Id::NULL,
            rect: egui::Rect::NOTHING,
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
        let mut id = egui::Id::NULL;
        let mut rect = egui::Rect::NOTHING;
        ctx.run_ui(raw(events), |ui| {
            let mut edit = egui::TextEdit::singleline(&mut *text).desired_width(280.0);
            if hint {
                edit = edit.hint_text(HINT);
            }
            let response = ui.add(edit);
            id = response.id;
            rect = response.rect;
        })
        .drop_without_applying_deltas();
        self.id = id;
        self.rect = rect;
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
#[ignore = "§1.1115 design §4.3/§4.4: focus moving to the field in the pass of the press is out of scope; separate backlog item"]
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
