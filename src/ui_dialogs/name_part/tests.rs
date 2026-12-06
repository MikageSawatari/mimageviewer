//! Headless input tests for the real App-owned dialog and its handoffs.
use super::*;
use crate::app::{ActionSurface, AppTestEnvForTest};
use crate::grid_item::GridItem;
use crate::keymap::{Chord, KeyAction, KeyName, Keymap, KeymapSettings};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

const NAME: &str = "[作者A] シリーズB 第03話";
const WORD: &str = "シリーズB";

struct State {
    app: AppTestEnvForTest,
    open: bool,
    copied: Vec<String>,
    navigation_returned: bool,
}

fn fixture(pinned: bool) -> AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    app.settings.show_toolbar_search_local = pinned;
    app.settings.show_toolbar_search_metadata = pinned;
    app.settings.show_toolbar_search_everything = pinned;
    let target = app.tmp.path().join(format!("{NAME}.png"));
    let other = app.tmp.path().join("other.png");
    image::RgbImage::new(2, 3).save(&target).unwrap();
    image::RgbImage::new(2, 3).save(&other).unwrap();
    app.items = vec![GridItem::Image(target), GridItem::Image(other)];
    app.visible_indices = vec![0, 1];
    app.selected = Some(0);
    app
}

fn harness(app: AppTestEnvForTest, open: bool) -> Harness<'static, State> {
    crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
            crate::egui_focus_policy::install_tab_shortcut_focus_policy(ctx);
        })
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(
            |ui, state: &mut State| {
                let ctx = ui.ctx();
                if std::mem::take(&mut state.open) {
                    state.app.open_name_part_dialog(ctx, 0);
                }
                state.app.update_ime_state(ctx);
                state.navigation_returned |= state.app.handle_name_part_keys_for_test(ctx);
                state.app.show_name_part_dialog(ctx);
                ctx.output_mut(|output| {
                    for command in std::mem::take(&mut output.commands) {
                        if let egui::OutputCommand::CopyText(text) = command {
                            state.copied.push(text);
                        }
                    }
                });
            },
            State {
                app,
                open,
                copied: Vec::new(),
                navigation_returned: false,
            },
        )
}

fn dialog<'a>(h: &'a Harness<'_, State>) -> &'a NamePartDialog {
    h.state()
        .app
        .name_part_dialog
        .as_ref()
        .expect("open name dialog")
}

fn selected<'a>(h: &'a Harness<'_, State>) -> &'a str {
    dialog(h).selected_text()
}

fn cursor_range(h: &Harness<'_, State>) -> (usize, usize) {
    let state = egui::TextEdit::load_state(&h.ctx, NamePartDialog::input_id()).unwrap();
    let range = state.cursor.char_range().unwrap().as_sorted_char_range();
    (range.start.0, range.end.0)
}

fn key(h: &mut Harness<'_, State>, key: egui::Key, modifiers: egui::Modifiers) {
    h.input_mut()
        .events
        .push(egui::Event::ModifiersChanged(modifiers));
    h.input_mut()
        .events
        .extend([true, false].map(|pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        }));
    h.step();
}

fn click(h: &mut Harness<'_, State>, label: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, label)
        .click();
    h.run_steps(3);
}

fn select_word(h: &mut Harness<'_, State>) {
    click(h, WORD);
    h.run_steps(5);
    assert_eq!(selected(h), WORD);
}

fn drag_word(h: &mut Harness<'_, State>) {
    // Use the actual painted galley, including TextEdit's own inset, instead
    // of guessing font widths or padding from the outer widget rectangle.
    let text = h
        .output()
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == NAME => Some(text.clone()),
            _ => None,
        })
        .expect("the read-only name is painted");
    let at = |index| {
        let cursor = text.galley.pos_from_cursor(egui::text::CCursor::new(index));
        text.pos + egui::vec2(cursor.min.x, text.galley.size().y * 0.5)
    };
    let (start, end) = (at(6), at(11));
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.input_mut()
        .events
        .extend([egui::Event::PointerMoved(start), pointer(start, true)]);
    h.step();
    h.input_mut().events.push(egui::Event::PointerMoved(end));
    h.step();
    // This is the drag-move frame itself: output.cursor_range used to lag it.
    assert_eq!(dialog(h).selection, (6, 11));
    assert_eq!(selected(h), WORD);
    h.input_mut().events.push(pointer(end, false));
    h.step();
}

fn assert_draft_only(h: &Harness<'_, State>, target: Kind, expected: &str) {
    let app = &h.state().app;
    assert!(app.name_part_dialog.is_none());
    assert!(app.edit_owner(target));
    assert_eq!(app.search_draft(target), expected);
    assert!(app.search_pending.is_none());
    assert!(app.search_filter.is_none());
    assert!(app.global_search.pending.is_none());
    assert!(app.global_search.last_change_at.is_none());
    assert!(app.global_search.last_executed.is_empty());
    assert!(!app.global_search.is_searching());
    assert!(h.state().copied.is_empty());
    assert!(!app.show_tag_apply);
}

#[test]
fn name_part_helper_snapshots_name_parts_availability_and_selects_all_on_first_draw() {
    let _input = crate::key_input::lock_test_input();
    let mut app = fixture(false);
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput::default());
    let availability = SEARCH_TARGETS.map(|(kind, _)| app.search_with_text_menu_availability(kind));
    app.open_name_part_dialog(&ctx, 0);
    let before = app.name_part_dialog.as_ref().unwrap();
    assert_eq!(before.name, NAME);
    assert_eq!(
        before
            .parts
            .iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>(),
        ["作者A", WORD, "第03話"]
    );
    assert_eq!(before.search, availability);
    assert!(before.tag.is_ok());
    assert_eq!(before.owner.index, 0);
    assert_eq!(before.owner.items_generation, app.items_generation);
    assert_eq!(before.owner.context_id, app.collection_grid_context_id());
    // The source may be replaced after capture; display/search use the captured name.
    let replacement = app.tmp.path().join("replaced.png");
    app.items[0] = GridItem::Image(replacement);
    ctx.end_pass().drop_without_applying_deltas();
    let h = harness(app, false);
    assert_eq!(dialog(&h).name, NAME);
    assert_eq!(dialog(&h).selection, (0, NAME.chars().count()));
    assert_eq!(cursor_range(&h), (0, NAME.chars().count()));
    assert!(
        h.ctx
            .memory(|memory| memory.has_focus(NamePartDialog::input_id()))
    );
    assert!(dialog(&h).focus_request.is_none());
}

#[test]
fn name_part_rebound_grid_key_opens_the_same_captured_dialog() {
    let _input = crate::key_input::lock_test_input();
    let mut app = fixture(false);
    let mut settings = KeymapSettings::default();
    settings.set_override_chords(
        KeyAction::GridUseNamePart,
        vec![Chord::ctrl_shift(KeyName::F)],
    );
    app.keymap = Keymap::from_settings(&settings);
    let mut h = harness(app, false);
    assert!(h.state().app.name_part_dialog.is_none());
    key(
        &mut h,
        egui::Key::F,
        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
    );
    assert_eq!(dialog(&h).name, NAME);
    assert_eq!(selected(&h), NAME);
    assert_eq!(cursor_range(&h), (0, NAME.chars().count()));
    assert!(!h.state().app.global_search.active);
    assert!(!h.state().app.show_search_bar);
}

#[test]
fn name_part_rebound_key_respects_text_ime_modal_pane_and_grid_entry_ownership() {
    let _input = crate::key_input::lock_test_input();
    for blocked in [
        "text",
        "ime",
        "modal",
        "checked",
        "bookmark",
        "history",
        "fullscreen",
        "pane",
        "no_selection",
    ] {
        let mut app = fixture(false);
        let mut settings = KeymapSettings::default();
        settings.set_override_chords(
            KeyAction::GridUseNamePart,
            vec![Chord::ctrl_shift(KeyName::F)],
        );
        app.keymap = Keymap::from_settings(&settings);
        match blocked {
            "modal" => app.show_stats_dialog = true,
            "checked" => {
                app.checked.insert(0);
            }
            "bookmark" => app.items_are_bookmark_view = true,
            "history" => app.items_are_reading_history_view = true,
            "fullscreen" => app.fullscreen_idx = Some(0),
            "pane" => {
                app.settings.folder_tree_pane_visible = true;
                app.folder_pane.has_focus = true;
            }
            "no_selection" => app.selected = None,
            _ => {}
        }
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F,
                physical_key: Some(egui::Key::F),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
            }],
            ..Default::default()
        });
        if matches!(blocked, "text" | "ime") {
            crate::keyboard_input::cache_keyboard_owner(
                &ctx,
                crate::keyboard_input::KeyboardOwner::TextInput {
                    viewport: egui::ViewportId::ROOT,
                    widget_id: egui::Id::unique("name-part-text-owner"),
                    phase: if blocked == "ime" {
                        crate::keyboard_input::TextInputPhase::ImeComposing
                    } else {
                        crate::keyboard_input::TextInputPhase::Focused
                    },
                },
            );
        }
        assert!(!app.handle_name_part_keys_for_test(&ctx), "{blocked}");
        assert!(app.name_part_dialog.is_none(), "{blocked}");
        assert!(!app.global_search.active, "{blocked}");
        assert!(!app.show_search_bar, "{blocked}");
        ctx.end_pass().drop_without_applying_deltas();
    }
}

#[test]
fn name_part_helper_rejects_ineligible_views_items_and_nonroot_viewport() {
    let _input = crate::key_input::lock_test_input();
    for blocked in [
        "checked",
        "fullscreen",
        "bookmark",
        "history",
        "pdf_page",
        "stack",
        "empty",
        "detached",
        "modal",
    ] {
        let mut app = fixture(false);
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        match blocked {
            "checked" => {
                app.checked.insert(0);
            }
            "fullscreen" => app.fullscreen_idx = Some(0),
            "bookmark" => app.items_are_bookmark_view = true,
            "history" => app.items_are_reading_history_view = true,
            "pdf_page" => {
                app.items[0] = GridItem::PdfPage {
                    pdf_path: app.tmp.path().join("book.pdf"),
                    page_num: 0,
                    content_type: None,
                }
            }
            "stack" => {
                app.items[0] = GridItem::Stack {
                    key: "stack".into(),
                    representative: app.tmp.path().join("one.png"),
                    count: 2,
                }
            }
            "empty" => app.items[0] = GridItem::Image(std::path::PathBuf::new()),
            "modal" => app.show_stats_dialog = true,
            "detached" => {
                let id = egui::ViewportId::from_hash_of("name-part-detached-test");
                input.viewport_id = id;
                input.viewports.insert(
                    id,
                    egui::ViewportInfo {
                        parent: Some(egui::ViewportId::ROOT),
                        ..Default::default()
                    },
                );
            }
            _ => unreachable!(),
        }
        ctx.begin_pass(input);
        app.open_name_part_dialog(&ctx, 0);
        assert!(app.name_part_dialog.is_none(), "{blocked}");
        assert!(!app.show_tag_apply, "{blocked}");
        assert!(!app.global_search.active, "{blocked}");
        ctx.end_pass().drop_without_applying_deltas();
    }
}

#[test]
fn name_part_actual_word_click_survives_frames_and_hands_each_search_a_draft_only() {
    let _input = crate::key_input::lock_test_input();
    for pinned in [false, true] {
        for (target, label) in SEARCH_TARGETS {
            let mut h = harness(fixture(pinned), true);
            h.run_steps(3);
            let items = h.state().app.items.clone();
            select_word(&mut h);
            assert!(!h.get_by_label(label).accesskit_node().is_disabled());
            click(&mut h, label);
            assert_draft_only(&h, target, WORD);
            assert_eq!(h.state().app.items, items);
        }
    }
}

#[test]
fn name_part_actual_word_click_survives_frames_and_copies_only_the_word() {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness(fixture(false), true);
    h.run_steps(3);
    select_word(&mut h);
    click(&mut h, "コピー");
    assert!(h.state().app.name_part_dialog.is_none());
    assert_eq!(h.state().copied, [WORD]);
    assert!(!h.state().app.show_tag_apply);
    assert!(!h.state().app.global_search.active);
    assert!(!h.state().app.show_search_bar);
}

#[test]
fn name_part_actual_word_click_prefills_existing_tag_dialog_for_captured_item_only() {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness(fixture(false), true);
    h.run_steps(3);
    let path = match &h.state().app.items[0] {
        GridItem::Image(path) => path.clone(),
        _ => unreachable!(),
    };
    select_word(&mut h);
    click(&mut h, "タグに使う");
    assert!(h.state().app.name_part_dialog.is_none());
    assert!(h.state().app.show_tag_apply);
    assert_eq!(h.state().app.tag_apply_input, WORD);
    assert_eq!(h.state().app.selected, Some(0));
    assert_eq!(
        h.state().app.tag_target_paths(ActionSurface::MainWindow),
        [path]
    );
    assert!(h.state().copied.is_empty());
    assert!(!h.state().app.global_search.active);
}

#[test]
fn name_part_tag_click_rejects_each_stale_owner_boundary() {
    let _input = crate::key_input::lock_test_input();
    for changed in ["generation", "context", "selection", "checked"] {
        let mut h = harness(fixture(false), true);
        h.run_steps(3);
        select_word(&mut h);
        match changed {
            "generation" => h.state_mut().app.items_generation += 1,
            "context" => {
                h.state_mut()
                    .app
                    .name_part_dialog
                    .as_mut()
                    .unwrap()
                    .owner
                    .context_id = ViewerContextId::for_test(u64::MAX)
            }
            "selection" => h.state_mut().app.selected = Some(1),
            "checked" => {
                h.state_mut().app.checked.insert(0);
            }
            _ => unreachable!(),
        }
        click(&mut h, "タグに使う");
        assert!(h.state().app.name_part_dialog.is_none(), "{changed}");
        assert!(!h.state().app.show_tag_apply, "{changed}");
        assert!(h.state().app.tag_apply_input.is_empty(), "{changed}");
        assert!(h.state().copied.is_empty(), "{changed}");
    }
}

#[test]
fn name_part_virtual_image_disables_tag_but_still_allows_copy() {
    let _input = crate::key_input::lock_test_input();
    let mut app = fixture(false);
    let archive = app.tmp.path().join("book.zip");
    app.items[0] = GridItem::ZipImage {
        zip_path: archive,
        entry_name: format!("nested/{NAME}.png"),
    };
    let mut h = harness(app, true);
    h.run_steps(3);
    assert_eq!(dialog(&h).name, NAME);
    assert!(dialog(&h).tag.is_err());
    assert!(h.get_by_label("タグに使う").accesskit_node().is_disabled());
    assert!(!h.get_by_label("コピー").accesskit_node().is_disabled());
    click(&mut h, "タグに使う");
    assert!(h.state().app.name_part_dialog.is_some());
    assert!(!h.state().app.show_tag_apply);
    click(&mut h, "コピー");
    assert_eq!(h.state().copied, [NAME]);
}

#[test]
fn name_part_actual_field_click_collapses_selection_and_disables_all_five_actions() {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness(fixture(false), true);
    h.run_steps(3);
    select_word(&mut h);
    h.get_by_role(egui::accesskit::Role::TextInput).click();
    h.run_steps(3);
    assert!(selected(&h).is_empty());
    let range = cursor_range(&h);
    assert_eq!(range.0, range.1);
    for label in SEARCH_TARGETS
        .map(|(_, label)| label)
        .into_iter()
        .chain(["コピー", "タグに使う"])
    {
        assert!(
            h.get_by_label(label).accesskit_node().is_disabled(),
            "{label}"
        );
        click(&mut h, label);
        assert!(h.state().app.name_part_dialog.is_some(), "{label}");
    }
    assert!(h.state().copied.is_empty());
    assert!(!h.state().app.show_tag_apply);
    assert!(!h.state().app.global_search.active);
    assert!(!h.state().app.show_search_bar);
}

#[test]
fn name_part_modal_blocks_grid_keys_enter_and_escape_without_underlying_action() {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness(fixture(false), true);
    h.run_steps(3);
    let items = h.state().app.items.clone();
    assert!(h.state().app.common_modal_dialog_open());
    for pressed in [egui::Key::Space, egui::Key::ArrowDown, egui::Key::Enter] {
        key(&mut h, pressed, egui::Modifiers::NONE);
        assert!(h.state().app.name_part_dialog.is_some(), "{pressed:?}");
        assert_eq!(h.state().app.selected, Some(0));
        assert!(h.state().app.checked.is_empty());
        assert!(h.state().app.fullscreen_idx.is_none());
        assert_eq!(h.state().app.items, items);
        assert!(!h.state().app.show_tag_apply);
        assert!(!h.state().app.global_search.active);
        assert!(h.state().copied.is_empty());
        assert!(!h.state().navigation_returned);
    }
    key(&mut h, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(h.state().app.name_part_dialog.is_none());
    assert_eq!(h.state().app.selected, Some(0));
    assert!(h.state().app.fullscreen_idx.is_none());
    assert!(h.state().app.checked.is_empty());
    assert_eq!(h.state().app.items, items);
    assert!(h.state().copied.is_empty());
    assert!(!h.state().navigation_returned);
}

#[test]
fn name_part_close_button_discards_selection_without_any_handoff() {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness(fixture(false), true);
    h.run_steps(3);
    select_word(&mut h);
    click(&mut h, "閉じる");
    assert!(h.state().app.name_part_dialog.is_none());
    assert!(h.state().copied.is_empty());
    assert!(!h.state().app.show_tag_apply);
    assert!(!h.state().app.global_search.active);
    assert!(!h.state().app.show_search_bar);
}

#[test]
fn name_part_unavailable_search_targets_are_snapshotted_and_disabled() {
    let _input = crate::key_input::lock_test_input();
    let mut app = fixture(false);
    app.ensure_search_session(Kind::Metadata);
    let mut h = harness(app, true);
    h.run_steps(3);
    for target in [Kind::Metadata, Kind::Local] {
        let index = SEARCH_TARGETS
            .iter()
            .position(|(kind, _)| *kind == target)
            .unwrap();
        let label = SEARCH_TARGETS[index].1;
        assert!(dialog(&h).search[index].is_err(), "{target:?}");
        assert!(
            h.get_by_label(label).accesskit_node().is_disabled(),
            "{target:?}"
        );
        click(&mut h, label);
        assert!(h.state().app.name_part_dialog.is_some());
        assert!(h.state().app.search_draft(target).is_empty());
    }
    // A disabled search destination does not stop selection or copying.
    select_word(&mut h);
    click(&mut h, "コピー");
    assert_eq!(h.state().copied, [WORD]);
}

#[test]
fn name_part_immediate_arrows_after_open_and_word_click_keep_field_focus_and_apply() {
    let _input = crate::key_input::lock_test_input();
    for after_word in [false, true] {
        for pressed in [
            egui::Key::ArrowDown,
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
        ] {
            let mut h = harness(fixture(false), true);
            if after_word {
                h.run_steps(3);
                h.get_by_role_and_label(egui::accesskit::Role::Button, WORD)
                    .click();
                // step delivers exactly the queued move/press/release; no idle frame.
                h.step();
                assert_eq!(selected(&h), WORD);
            }
            let before = dialog(&h).selection;
            assert!(dialog(&h).focus_request.is_none());
            assert!(
                h.ctx
                    .memory(|memory| memory.has_focus(NamePartDialog::input_id()))
            );
            // Shift preserves a range, and lets us distinguish an applied arrow
            // from a focus request that silently drops this first input.
            key(&mut h, pressed, egui::Modifiers::SHIFT);
            assert!(
                h.ctx
                    .memory(|memory| memory.has_focus(NamePartDialog::input_id())),
                "word={after_word}, {pressed:?}"
            );
            let expected = match pressed {
                egui::Key::ArrowLeft => (before.0, before.1 - 1),
                egui::Key::ArrowRight => (before.0, (before.1 + 1).min(NAME.chars().count())),
                // On a single line Down extends the active end to end-of-line.
                egui::Key::ArrowDown => (before.0, NAME.chars().count()),
                _ => unreachable!(),
            };
            assert_eq!(
                dialog(&h).selection,
                expected,
                "word={after_word}, {pressed:?}"
            );
            assert_eq!(cursor_range(&h), expected, "word={after_word}, {pressed:?}");
            assert_eq!(h.state().app.selected, Some(0));
        }
    }
}

#[test]
fn name_part_actual_drag_then_immediate_copy_uses_post_pointer_selection() {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness(fixture(false), true);
    h.run_steps(3);
    drag_word(&mut h);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "コピー")
        .click();
    h.step();
    assert!(h.state().app.name_part_dialog.is_none());
    assert_eq!(h.state().copied, [WORD]);
}

#[test]
fn name_part_enter_on_a_focused_action_does_not_activate_it() {
    let _input = crate::key_input::lock_test_input();
    for label in
        SEARCH_TARGETS
            .map(|(_, label)| label)
            .into_iter()
            .chain(["コピー", "タグに使う", "閉じる"])
    {
        let mut h = harness(fixture(false), true);
        h.run_steps(3);
        // App-wide policy disables Tab traversal. Set this exceptional focus
        // through the widget's actual AccessKit focus action, then send Enter.
        let button = h.get_by_role_and_label(egui::accesskit::Role::Button, label);
        // SAFETY: this value comes from the actual egui widget's hashed Id.
        let button_id = unsafe {
            egui::Id::from_high_entropy_bits(
                (u128::from(button.accesskit_node().id()) >> 64) as u64,
            )
        };
        button.focus();
        h.step();
        assert!(
            h.ctx.memory(|memory| memory.has_focus(button_id)),
            "focus reaches {label}"
        );
        key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
        assert!(h.state().app.name_part_dialog.is_some(), "{label}");
        assert!(h.state().copied.is_empty(), "{label}");
        assert!(!h.state().app.show_tag_apply, "{label}");
        assert!(!h.state().app.global_search.active, "{label}");
        assert!(!h.state().app.show_search_bar, "{label}");
        assert!(!h.state().navigation_returned, "{label}");
    }
}

#[test]
fn name_part_plain_arrows_immediately_after_open_word_click_field_click_and_drag_stay_in_field() {
    let _input = crate::key_input::lock_test_input();
    for input_source in ["open", "word", "field", "drag"] {
        for pressed in [
            egui::Key::ArrowDown,
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
        ] {
            let mut h = harness(fixture(false), true);
            if input_source != "open" {
                h.run_steps(3);
            }
            match input_source {
                "word" => {
                    h.get_by_role_and_label(egui::accesskit::Role::Button, WORD)
                        .click();
                    h.step();
                    assert_eq!(selected(&h), WORD);
                }
                "field" => {
                    h.get_by_role(egui::accesskit::Role::TextInput).click();
                    h.step();
                    assert!(selected(&h).is_empty());
                }
                "drag" => drag_word(&mut h),
                "open" => {}
                _ => unreachable!(),
            }
            let before = dialog(&h).selection;
            // No idle frame between completing the pointer action and this
            // unmodified arrow (which otherwise triggers focus traversal).
            key(&mut h, pressed, egui::Modifiers::NONE);
            assert!(
                h.ctx
                    .memory(|memory| memory.has_focus(NamePartDialog::input_id())),
                "{input_source}, {pressed:?}"
            );
            let expected = match pressed {
                egui::Key::ArrowLeft if before.0 != before.1 => before.0,
                egui::Key::ArrowRight if before.0 != before.1 => before.1,
                egui::Key::ArrowLeft => before.0.saturating_sub(1),
                egui::Key::ArrowRight => (before.1 + 1).min(NAME.chars().count()),
                egui::Key::ArrowDown => NAME.chars().count(),
                _ => unreachable!(),
            };
            assert_eq!(
                dialog(&h).selection,
                (expected, expected),
                "{input_source}, {pressed:?}"
            );
            assert_eq!(
                cursor_range(&h),
                (expected, expected),
                "{input_source}, {pressed:?}"
            );
            assert_eq!(h.state().app.selected, Some(0));
            assert!(!h.state().navigation_returned);
        }
    }
}
