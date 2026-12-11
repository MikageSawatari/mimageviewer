//! `show_open_folder_dialog_window` ダイアログの実装。
//!
//! アドレスバーを非表示にしている場合でも、フォルダを直接入力して
//! 開けるようにするためのモーダルダイアログ。「ファイル → フォルダを開く…」
//! メニューから呼ばれる。
//!
//! `update()` から `self.show_open_folder_dialog_window(ctx)` で呼ばれ、
//! 決定されたパスを返す (呼び出し側で `load_folder` へ渡す)。

#![allow(unused_imports)]

use std::path::PathBuf;

use eframe::egui;

use crate::app::App;

impl App {
    pub(crate) fn open_folder_dialog_from_current_location(&mut self) {
        self.open_folder_input = self
            .current_folder
            .as_deref()
            .map(|location| {
                self.destination_directory_for_location(location, location)
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default();
        self.open_folder_dialog.open();
    }

    pub(crate) fn show_open_folder_dialog_window(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<PathBuf> {
        if !self.open_folder_dialog.is_open() {
            return None;
        }

        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let dialog_pos = ctx.content_rect().min + egui::vec2(80.0, 60.0);
        let enter_pressed = self.dialog_enter_pressed(ctx);
        let escape_pressed = self.dialog_escape_pressed(ctx);

        egui::Window::new("フォルダを開く")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_pos(dialog_pos)
            .show(ctx, |ui| {
                ui.set_min_width(520.0);
                ui.label("開きたいフォルダのパスを入力してください:");
                ui.add_space(4.0);

                let mut output = crate::ime_focus::show_singleline(
                    ui,
                    &mut self.open_folder_input,
                    None,
                    |edit| {
                        edit.desired_width(f32::INFINITY)
                            .hint_text(r"例: C:\Users\you\Pictures")
                    },
                );
                crate::ui_helpers::singleline_text_edit_context_menu(
                    ui,
                    &mut output,
                    &mut self.open_folder_input,
                );
                let can_focus = output.response.has_focus() || ui.memory(|m| m.focused().is_none());
                crate::ime_focus::select_all_on_dialog_open(
                    &mut output,
                    &mut self.open_folder_dialog,
                    can_focus,
                );
                let resp = output.response;
                if !resp.has_focus() && can_focus && !crate::ime_focus::ime_input_active(ctx) {
                    crate::ime_focus::request_singleline_focus(&resp);
                }
                // Enter で決定（フォーカス中 or フォーカスを失った瞬間）
                if enter_pressed && (resp.has_focus() || resp.lost_focus()) {
                    apply = true;
                }

                // エラーメッセージ
                if let Some(ref err) = self.open_folder_error {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(err)
                            .color(crate::ui_helpers::ERROR_TEXT_COLOR)
                            .size(crate::ui_helpers::ERROR_TEXT_SIZE),
                    );
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let can_apply = !self.open_folder_input.trim().is_empty();
                    if ui
                        .add_enabled(can_apply, egui::Button::new("  開く  "))
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button("キャンセル").clicked() {
                        cancel = true;
                    }
                });
                // Esc でキャンセル (IME 変換中は dialog_escape_pressed が false を返す)
                if escape_pressed {
                    cancel = true;
                }
            });

        let mut result: Option<PathBuf> = None;
        if apply {
            let input = self.open_folder_input.trim().to_string();
            if !input.is_empty() {
                let p = crate::path_key::normalize_input_path(std::path::Path::new(&input));
                if p.exists() {
                    if let Some(resolved) = crate::folder_tree::resolve_openable_path(&p) {
                        result = Some(resolved);
                        self.open_folder_dialog.close();
                        self.open_folder_input.clear();
                        self.open_folder_error = None;
                    } else {
                        self.open_folder_error =
                            Some(format!("開けるフォルダが見つかりません: {input}"));
                    }
                } else {
                    self.open_folder_error = Some(format!("パスが存在しません: {input}"));
                }
            }
        } else if cancel || !open {
            self.open_folder_dialog.close();
            self.open_folder_input.clear();
            self.open_folder_error = None;
        }

        result
    }
}

#[cfg(test)]
mod ime_handler_tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    #[test]
    fn open_folder_initial_directory_1014_uses_original_parent_and_preserves_plain_locations() {
        let mut app = crate::app::setup_app_for_test();
        for extension in ["rar", "7z", "lzh"] {
            let original = app.tmp.path().join(format!("Library/book.{extension}"));
            app.current_folder = Some(crate::archive_cache::cache_zip_path_for_data_dir(
                app.tmp.path(),
                &original,
            ));
            app.archive_source_override = Some(original.clone());
            app.open_folder_dialog_from_current_location();
            assert!(app.open_folder_dialog.is_open());
            assert_eq!(
                app.open_folder_input,
                original.parent().unwrap().to_string_lossy()
            );
            app.open_folder_dialog.close();
        }
        app.archive_source_override = None;
        for location in ["Pictures", "Library/book.zip", "Library/book.pdf"] {
            let location = app.tmp.path().join(location);
            app.current_folder = Some(location.clone());
            app.open_folder_dialog_from_current_location();
            assert_eq!(app.open_folder_input, location.to_string_lossy());
            app.open_folder_dialog.close();
        }
        app.current_folder = None;
        app.open_folder_dialog_from_current_location();
        assert!(app.open_folder_input.is_empty());
    }

    #[derive(Clone, Copy, Debug)]
    enum Dialog {
        Tags,
        OpenFolder,
        Password,
    }

    #[expect(
        deprecated,
        reason = "Exercise retained IME compatibility notifications and cancellation ordering"
    )]
    fn run_committed_dialog_key(dialog: Dialog, key: egui::Key, same_pass: bool) {
        let mut env = crate::app::setup_app_for_test();
        let target = env.tmp.path().join("committed-folder");
        std::fs::create_dir_all(&target).unwrap();
        let committed = match dialog {
            Dialog::Tags => {
                env.settings.tags.clear();
                env.open_tag_editor();
                env.tag_editor_draft
                    .push(crate::settings::TagDef::new(String::new()));
                "committed-tag".to_owned()
            }
            Dialog::OpenFolder => {
                env.open_folder_dialog.open();
                env.open_folder_input.clear();
                target.to_string_lossy().to_string()
            }
            Dialog::Password => {
                let pdf = env.tmp.path().join("password.pdf");
                std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
                env.pdf_password_request = Some(crate::app::PdfPasswordRequest::legacy(pdf));
                env.pdf_password_input.clear();
                "committed-password".to_owned()
            }
        };
        let app = Rc::new(RefCell::new(env));
        let render = Rc::clone(&app);
        let opened = Rc::new(RefCell::new(None));
        let opened_render = Rc::clone(&opened);
        let fonts = Cell::new(false);
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1000.0, 600.0))
            .build_ui(move |root_ui| {
                let ctx = &root_ui.ctx().clone();
                crate::ime_focus::install_ime_input_policy(ctx);
                if !fonts.replace(true) {
                    crate::ui_fonts::configure_fonts(ctx);
                    ctx.request_repaint();
                    return;
                }
                let mut app = render.borrow_mut();
                app.update_ime_state(ctx);
                match dialog {
                    Dialog::Tags => app.show_tag_editor_dialog(ctx),
                    Dialog::OpenFolder => {
                        if let Some(path) = app.show_open_folder_dialog_window(ctx) {
                            *opened_render.borrow_mut() = Some(path);
                        }
                    }
                    Dialog::Password => app.show_pdf_password_dialog_window(ctx),
                }
            });
        harness.run();
        harness
            .get_by_role(match dialog {
                Dialog::Password => egui::accesskit::Role::PasswordInput,
                _ => egui::accesskit::Role::TextInput,
            })
            .click();
        harness.run();
        assert!(harness.ctx.memory(|memory| memory.focused().is_some()));
        harness.input_mut().events = vec![
            egui::Event::Ime(egui::ImeEvent::Enabled),
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "preedit".into(),
                active_range_chars: None,
            }),
        ];
        harness.step();
        assert!(app.borrow().ime_input_active(&harness.ctx));
        assert!(!app.borrow().dialog_enter_pressed(&harness.ctx));
        assert!(!app.borrow().dialog_escape_pressed(&harness.ctx));
        let mut events = vec![
            egui::Event::Ime(egui::ImeEvent::Commit(committed.clone())),
            egui::Event::Ime(egui::ImeEvent::Disabled),
        ];
        if !same_pass {
            harness.input_mut().events = std::mem::take(&mut events);
            harness.step();
        }
        events.push(egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        // Feed Commit + Disabled + the ordinary key to one actual handler pass.
        harness.input_mut().events = events;
        harness.step();
        assert!(!app.borrow().ime_input_active(&harness.ctx));
        let app = app.borrow();
        match dialog {
            Dialog::Tags => {
                assert!(
                    !app.show_tag_editor,
                    "{dialog:?}, {key:?}, same_pass={same_pass}"
                );
                if key == egui::Key::Enter {
                    assert_eq!(app.settings.tags.len(), 1);
                    assert_eq!(app.settings.tags[0].name, committed);
                } else {
                    assert!(app.settings.tags.is_empty());
                    assert!(app.tag_editor_draft.is_empty());
                }
                assert!(
                    app.tag_maintenance_rx.is_none(),
                    "new tags need no retag worker"
                );
            }
            Dialog::OpenFolder => {
                assert!(
                    !app.open_folder_dialog.is_open(),
                    "{dialog:?}, {key:?}, same_pass={same_pass}"
                );
                assert_eq!(
                    *opened.borrow(),
                    (key == egui::Key::Enter).then_some(target)
                );
                assert!(app.open_folder_input.is_empty());
                assert!(app.open_folder_error.is_none());
            }
            Dialog::Password => {
                assert!(
                    app.pdf_password_dialog_path().is_none(),
                    "{dialog:?}, {key:?}, same_pass={same_pass}"
                );
                if key == egui::Key::Enter {
                    assert_eq!(
                        app.pdf_current_password.as_deref(),
                        Some(committed.as_str())
                    );
                } else {
                    assert!(app.pdf_current_password.is_none());
                }
                assert!(app.pdf_password_input.is_empty());
                assert!(app.pdf_password_error.is_none());
            }
        }
    }

    #[test]
    fn tag_editor_ime_commit_immediate_enter_applies_same_and_next_pass() {
        for same_pass in [true, false] {
            run_committed_dialog_key(Dialog::Tags, egui::Key::Enter, same_pass);
        }
    }

    #[test]
    fn tag_editor_ime_commit_immediate_escape_cancels_same_and_next_pass() {
        for same_pass in [true, false] {
            run_committed_dialog_key(Dialog::Tags, egui::Key::Escape, same_pass);
        }
    }

    #[test]
    fn open_folder_ime_commit_immediate_enter_opens_same_and_next_pass() {
        for same_pass in [true, false] {
            run_committed_dialog_key(Dialog::OpenFolder, egui::Key::Enter, same_pass);
        }
    }

    #[test]
    fn open_folder_ime_commit_immediate_escape_cancels_same_and_next_pass() {
        for same_pass in [true, false] {
            run_committed_dialog_key(Dialog::OpenFolder, egui::Key::Escape, same_pass);
        }
    }

    #[test]
    fn pdf_password_ime_commit_immediate_enter_retries_same_and_next_pass() {
        for same_pass in [true, false] {
            run_committed_dialog_key(Dialog::Password, egui::Key::Enter, same_pass);
        }
    }

    #[test]
    fn pdf_password_ime_commit_immediate_escape_cancels_same_and_next_pass() {
        for same_pass in [true, false] {
            run_committed_dialog_key(Dialog::Password, egui::Key::Escape, same_pass);
        }
    }
}

#[cfg(test)]
mod select_all_on_open_tests {
    use super::*;
    use egui::text::{CCursor, CCursorRange};

    type Harness = egui_kittest::Harness<'static, crate::app::AppTestEnvForTest>;
    const INITIAL: &str = "C:\\日本語\\フォルダ";

    fn harness(text: &str) -> Harness {
        harness_with_other_field(text, false)
    }

    fn harness_with_other_field(text: &str, other_field: bool) -> Harness {
        let mut app = crate::app::setup_app_for_test();
        app.open_folder_input = text.to_owned();
        app.open_folder_dialog.open();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .with_size(egui::vec2(1000.0, 760.0))
            .build_ui_state(
                move |ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.update_ime_state(ui.ctx());
                    if other_field {
                        let label = ui.label("Other field");
                        crate::ime_focus::add_singleline(
                            ui,
                            &mut app.fav_add_name_input,
                            None,
                            |edit| edit.id(egui::Id::unique("section1037_other_field")),
                        )
                        .labelled_by(label.id);
                    }
                    let _ = app.show_open_folder_dialog_window(ui.ctx());
                },
                app,
            );
        harness.run();
        harness
    }

    fn field_id(harness: &Harness) -> egui::Id {
        harness
            .ctx
            .memory(|memory| memory.focused())
            .expect("dialog field has focus")
    }

    fn range(harness: &Harness, id: egui::Id) -> std::ops::Range<usize> {
        let range = egui::TextEdit::load_state(&harness.ctx, id)
            .unwrap()
            .cursor
            .char_range()
            .unwrap()
            .as_sorted_char_range();
        range.start.0..range.end.0
    }

    fn put_caret(harness: &Harness, id: egui::Id, index: usize) {
        let mut state = egui::TextEdit::load_state(&harness.ctx, id).unwrap();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(index))));
        state.store(&harness.ctx, id);
    }

    fn caret_position(h: &Harness, id: egui::Id, index: usize) -> egui::Pos2 {
        // Use the actual painted galley, including TextEdit's inset.
        let text = h
            .output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == INITIAL => Some(text),
                _ => None,
            })
            .expect("dialog text is painted");
        let caret = text.galley.pos_from_cursor(CCursor::new(index));
        let pos = text.pos + caret.center().to_vec2();
        assert!(h.ctx.read_response(id).unwrap().rect.contains(pos));
        pos
    }

    fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn run_pointer_activation(drag: bool) {
        let mut h = harness_with_other_field(INITIAL, true);
        let id = field_id(&h);
        h.state_mut().open_folder_dialog.close();
        crate::ime_focus::request_singleline_focus_id(
            &h.ctx,
            egui::Id::unique("section1037_other_field"),
        );
        h.run();
        h.state_mut().open_folder_dialog.open();
        h.run();
        assert_eq!(
            h.state().open_folder_dialog,
            crate::ime_focus::TextInputDialogState::AwaitingFocus,
        );
        assert_eq!(field_id(&h), egui::Id::unique("section1037_other_field"));

        let start = caret_position(&h, id, 3);
        let end = caret_position(&h, id, if drag { 5 } else { 3 });
        h.input_mut().events = vec![egui::Event::PointerMoved(start), pointer(start, true)];
        h.step();
        // Assert before release: TextEdit moves the caret on the press itself.
        assert!(h.ctx.input(|input| input.pointer.primary_down()));
        assert_eq!(field_id(&h), id);
        assert_eq!(range(&h, id), 3..3);
        assert_eq!(
            h.state().open_folder_dialog,
            crate::ime_focus::TextInputDialogState::Open
        );
        if drag {
            h.input_mut().events = vec![egui::Event::PointerMoved(end)];
            h.step();
            assert_eq!(range(&h, id), 3..5);
        }
        h.input_mut().events = vec![pointer(end, false)];
        h.step();
        assert_eq!(range(&h, id), 3..if drag { 5 } else { 3 });
        h.input_mut().events = vec![egui::Event::Text("X".to_owned())];
        h.step();
        h.run();
        let expected: String = INITIAL
            .chars()
            .take(3)
            .chain("X".chars())
            .chain(INITIAL.chars().skip(if drag { 5 } else { 3 }))
            .collect();
        assert_eq!(h.state().open_folder_input, expected);
        assert_eq!(range(&h, id), 4..4);
    }

    #[test]
    fn open_folder_section1037_pointer_click_immediate_arrow_keeps_focus_after_pass() {
        let mut h = harness_with_other_field(INITIAL, true);
        let id = field_id(&h);
        h.state_mut().open_folder_dialog.close();
        let other_id = egui::Id::unique("section1037_other_field");
        crate::ime_focus::request_singleline_focus_id(&h.ctx, other_id);
        h.run();
        h.state_mut().open_folder_dialog.open();
        h.run();
        assert_eq!(field_id(&h), other_id);
        assert_eq!(
            h.state().open_folder_dialog,
            crate::ime_focus::TextInputDialogState::AwaitingFocus
        );

        let pos = caret_position(&h, id, 3);
        // Both edges belong to one input frame; a separate release frame would
        // give TextEdit another pass to install its arrow filter and hide the bug.
        h.input_mut().events = vec![
            egui::Event::PointerMoved(pos),
            pointer(pos, true),
            pointer(pos, false),
        ];
        h.step();
        assert_eq!(field_id(&h), id);
        assert_eq!(range(&h, id), 3..3);
        assert_eq!(
            h.state().open_folder_dialog,
            crate::ime_focus::TextInputDialogState::Open
        );

        // No idle/run/release frame between the click and this arrow.
        h.input_mut().events = vec![egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: Some(egui::Key::ArrowDown),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        h.step();
        // Inspect Memory after ctx.run_ui has finished, including end-pass.
        assert_eq!(field_id(&h), id);
        let end = INITIAL.chars().count(); // egui moves Down to the single row's end.
        assert_eq!(range(&h, id), end..end);
        assert_eq!(h.state().open_folder_input, INITIAL);

        h.input_mut().events = vec![egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: Some(egui::Key::ArrowDown),
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        h.step();
        assert_eq!(field_id(&h), id);
        assert_eq!(range(&h, id), end..end);
    }

    #[test]
    fn open_folder_section1037_other_field_pointer_press_preserves_caret_and_inserts() {
        run_pointer_activation(false);
    }

    #[test]
    fn open_folder_section1037_other_field_pointer_drag_preserves_selection() {
        run_pointer_activation(true);
    }

    #[test]
    fn open_folder_section1037_reopen_selects_all_retained_cursor_in_chars() {
        use egui_kittest::kittest::Queryable;
        // Exercise external close, Escape, cancel and the titlebar close button.
        for close in 0..4 {
            let mut h = harness(INITIAL);
            let id = field_id(&h);
            put_caret(&h, id, 3);
            match close {
                0 => h.state_mut().open_folder_dialog.close(),
                1 => {
                    h.input_mut().events = vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: Some(egui::Key::Escape),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }]
                }
                2 => h.get_by_label("キャンセル").click(),
                _ => h.get_by_label("Close window").click(),
            }
            h.run();
            assert!(!h.state().open_folder_dialog.is_open());
            // Closing the Window does not remove TextEditState from egui.
            assert_eq!(range(&h, id), 3..3);
            h.state_mut().open_folder_input = INITIAL.to_owned();
            h.state_mut().open_folder_dialog.open();
            h.run();
            assert_eq!(field_id(&h), id);
            assert_ne!(INITIAL.len(), INITIAL.chars().count());
            assert_eq!(range(&h, id), 0..INITIAL.chars().count());
        }
    }

    #[test]
    fn open_folder_section1037_typing_replaces_selected_default() {
        let mut h = harness(INITIAL);
        h.input_mut().events = vec![egui::Event::Text("置換".to_owned())];
        h.step();
        assert_eq!(h.state().open_folder_input, "置換");
    }

    #[test]
    fn open_folder_section1037_later_frames_preserve_moved_caret() {
        let mut h = harness(INITIAL);
        let id = field_id(&h);
        put_caret(&h, id, 3);
        h.step();
        assert_eq!(range(&h, id), 3..3);
        h.input_mut().events = vec![egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: Some(egui::Key::ArrowLeft),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        h.step();
        h.run();
        assert_eq!(field_id(&h), id);
        assert_eq!(range(&h, id), 2..2);
    }

    #[test]
    fn open_folder_section1037_empty_default_has_zero_caret() {
        let h = harness("");
        assert_eq!(range(&h, field_id(&h)), 0..0);
    }

    #[test]
    fn open_folder_section1037_composition_preserves_range_without_late_selection() {
        let mut h = harness(INITIAL);
        let id = field_id(&h);
        put_caret(&h, id, 3);
        h.state_mut().open_folder_dialog.open();
        h.input_mut().events = vec![egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "仮".to_owned(),
            active_range_chars: None,
        })];
        h.step();
        assert!(h.state().ime_input_active(&h.ctx));
        assert_eq!(range(&h, id), 3..4);
        assert_eq!(
            h.state().open_folder_dialog,
            crate::ime_focus::TextInputDialogState::Open
        );
        h.input_mut().events = vec![egui::Event::Ime(egui::ImeEvent::Commit("確定".to_owned()))];
        h.step();
        h.run();
        assert_eq!(range(&h, id), 5..5);
        let expected: String = INITIAL
            .chars()
            .take(3)
            .chain("確定".chars())
            .chain(INITIAL.chars().skip(3))
            .collect();
        assert_eq!(h.state().open_folder_input, expected);
    }
}
