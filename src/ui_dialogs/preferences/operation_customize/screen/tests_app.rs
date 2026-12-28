//! App ownership, commit boundary and public settings round trips.
use super::*;
use crate::app::AppTestEnvForTest;
use crate::ui_dialogs::preferences::{PreferencesPage, PreferencesState};
use egui::accesskit::Role;
type AppHarness = egui_kittest::Harness<'static, AppTestEnvForTest>;

fn app_harness(scene: &str) -> AppHarness {
    let fixture = snapshots::OperationScreenSnapshot::new(scene);
    let mut app = crate::app::setup_app_for_test();
    *app.settings = fixture.settings;
    app.settings.book_root = Some(crate::data_dir::get().join("books"));
    let mut draft = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    draft.operation_screen = fixture.state;
    app.operation_customize_state = Some(Box::new(draft));
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .build_ui_state(
            |ui, app: &mut AppTestEnvForTest| {
                app.update_ime_state(ui.ctx());
                app.show_operation_customize_dialog(ui.ctx());
                // Keep the production foreground order, including the transfer modal.
                if app.show_settings_restore {
                    app.show_settings_restore_dialog(ui.ctx());
                }
            },
            app,
        );
    h.run_steps(12);
    h
}
fn draft(h: &AppHarness) -> &PreferencesState {
    h.state().operation_customize_state.as_ref().unwrap()
}
fn draft_mut(h: &mut AppHarness) -> &mut PreferencesState {
    h.state_mut().operation_customize_state.as_mut().unwrap()
}
fn event(h: &mut AppHarness, e: egui::Event) {
    h.event(e);
    h.run_steps(1);
}
fn click(h: &mut AppHarness, name: &str) {
    h.get_by_label(name).scroll_to_me();
    h.run_steps(30);
    for _ in 0..30 {
        let node = h
            .query_by_label(name)
            .unwrap_or_else(|| panic!("missing control: {name}"));
        if h.ctx.content_rect().contains_rect(node.rect()) {
            break;
        }
        node.scroll_to_me();
        h.run_steps(4);
    }
    h.run_steps(12);
    let pos = h.get_by_label(name).rect().center();
    event(h, egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        event(
            h,
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        );
    }
    h.run_steps(3);
}
fn key(h: &mut AppHarness, k: egui::Key, modifiers: egui::Modifiers) {
    for pressed in [true, false] {
        event(
            h,
            egui::Event::Key {
                key: k,
                physical_key: Some(k),
                pressed,
                repeat: false,
                modifiers,
            },
        );
    }
}
fn saved(h: &AppHarness) -> Settings {
    crate::settings_db::SettingsDb::open(h.state().tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap()
}
fn commit(h: &mut AppHarness) {
    click(h, "保存して閉じる");
    assert!(!h.state().show_operation_customize);
    assert!(h.state().operation_customize_state.is_none());
}
fn bundle(s: &Settings) -> OperationCustomizeBundle {
    OperationCustomizeBundle::from_settings(s)
}
fn set_settings(h: &mut AppHarness, settings: Settings) {
    *h.state_mut().settings = settings.clone();
    let d = draft_mut(h);
    d.settings = settings;
    d.operation_screen = State::new(&d.settings);
}

#[test]
fn operation_screen_app_legacy_ids_and_unreadable_keys_survive_save_and_unrelated_edit() {
    for edit in [false, true] {
        let mut h = app_harness("empty");
        let mut original = h.state().settings.as_ref().clone();
        original.ring_shortcuts.mouse_buttons_image.back = RingActionId::ImageHome;
        original.ring_shortcuts.image.slots[0] = RingActionId::ToggleDetachedViewer;
        original.ring_shortcuts.mouse_gestures_image.bindings = vec![
            MouseGestureBinding::new(
                vec![MouseGestureDirection::Left, MouseGestureDirection::Up],
                RingActionId::ImageEnd,
            ),
            MouseGestureBinding::new(
                vec![MouseGestureDirection::Right, MouseGestureDirection::Down],
                RingActionId::ImageToggleMetadata,
            ),
        ];
        original
            .keymap
            .overrides
            .retain(|o| o.action != KeyAction::GridCopyPath.ini_name());
        original
            .keymap
            .overrides
            .push(crate::keymap::KeyBindingOverride {
                action: KeyAction::GridCopyPath.ini_name().into(),
                chords: vec!["not-a-key".into()],
            });
        set_settings(&mut h, original.clone());
        if edit {
            let d = draft_mut(&mut h);
            d.operation_screen.selected = Some(Target::Key(KeyAction::GridMinimizeWindow));
            let mut add = super::super::add(
                &d.settings,
                &d.operation_screen,
                &Target::Key(KeyAction::GridMinimizeWindow),
                route::AssignmentInput::Gesture,
            );
            let p = vec![
                MouseGestureDirection::Down,
                MouseGestureDirection::Right,
                MouseGestureDirection::Up,
            ];
            add.selected = Some(change::Input::Gesture(p.clone()));
            d.operation_screen.small = SmallWindow::GestureDraw(GestureDraw {
                purpose: GestureUse::Assign,
                add,
                pattern: p,
                points: vec![],
                replace: false,
            });
            h.run_steps(3);
            click(&mut h, "追加");
        }
        commit(&mut h);
        let after = saved(&h);
        assert_eq!(after.keymap, original.keymap);
        assert_eq!(
            after.ring_shortcuts.mouse_buttons_image,
            original.ring_shortcuts.mouse_buttons_image
        );
        assert_eq!(after.ring_shortcuts.image, original.ring_shortcuts.image);
        assert_eq!(
            after.ring_shortcuts.mouse_gestures_image,
            original.ring_shortcuts.mouse_gestures_image
        );
    }
}

#[test]
fn operation_screen_app_assignments_save_reload_and_resolve() {
    for kind in 0..4 {
        let mut h = app_harness(match kind {
            0 => "key_before",
            1 => "button",
            2 => "draw_after",
            _ => "direction",
        });
        let original = draft(&h).settings.clone();
        let mut input = None;
        match kind {
            0 => click(
                &mut h,
                &Chord::key(crate::keymap::KeyName::F24).display_name(),
            ),
            1 => {
                click(
                    &mut h,
                    &format!("追加する入力: {}", MouseButtonSlot::Back.label()),
                );
                input = Some(model::Input::Button(MouseButtonSlot::Back));
            }
            2 => {
                if let SmallWindow::GestureDraw(g) = &draft(&h).operation_screen.small {
                    input = Some(model::Input::Gesture(g.pattern.clone()));
                }
            }
            _ => {
                click(
                    &mut h,
                    &format!("追加する入力: {}", RingDirection::Up.label()),
                );
                input = Some(model::Input::Ring(RingDirection::Up));
            }
        }
        click(&mut h, "追加");
        assert!(matches!(
            draft(&h).operation_screen.small,
            SmallWindow::None
        ));
        let expected = draft(&h).settings.clone();
        commit(&mut h);
        let db = saved(&h);
        assert_eq!(db.keymap, expected.keymap);
        assert_eq!(db.ring_shortcuts, expected.ring_shortcuts);
        if let Some(input) = input {
            let resolved = model::resolved(&db.ring_shortcuts, Screen::Grid, &input, OPEN);
            assert_eq!(resolved.action, RingActionId::MinimizeWindow);
            assert!(
                route::assigned_route(&resolved.action, Screen::Grid, input.kind(), OPEN)
                    .execution
                    .is_ok()
            );
            assert_eq!(db.keymap, original.keymap);
        } else {
            assert!(
                Keymap::for_assignment_preview(&db.keymap)
                    .effective_chords(KeyAction::GridMinimizeWindow)
                    .contains(&Chord::key(crate::keymap::KeyName::F24))
            );
            assert_eq!(db.ring_shortcuts, original.ring_shortcuts);
        }
    }
}

#[test]
fn operation_screen_app_external_bundle_save_and_close_keep_untouched_groups() {
    for local in [false, true] {
        for save in [false, true] {
            let mut h = app_harness("empty");
            if local {
                let enabled = h.state().settings.gamepad_enabled;
                draft_mut(&mut h).settings.gamepad_enabled = !enabled;
            }
            let mut imported = bundle(&h.state().settings);
            imported.ring_shortcuts.mouse_gesture_help_visible =
                !imported.ring_shortcuts.mouse_gesture_help_visible;
            h.state_mut()
                .apply_operation_customize_bundle(imported.clone());
            let mut expected = imported.clone();
            if local {
                expected.gamepad_enabled = draft(&h).settings.gamepad_enabled;
            }
            h.run_steps(3);
            if save {
                commit(&mut h);
            } else {
                click(&mut h, "変更を捨てて閉じる");
                if local {
                    click(&mut h, "捨てて閉じる");
                }
                assert!(!h.state().show_operation_customize);
                expected = imported;
            }
            assert!(bundle(&h.state().settings).settings_eq(&expected));
            if save {
                assert!(bundle(&saved(&h)).settings_eq(&expected));
            }
        }
    }
}

#[test]
fn operation_screen_app_share_closes_parent_and_its_draft() {
    let mut h = app_harness("settings_dark");
    draft_mut(&mut h).operation_screen.small = SmallWindow::None;
    draft_mut(&mut h).operation_screen.tab = Tab::Settings;
    h.run_steps(3);
    click(&mut h, "共有ファイルの読み書き・比較…");
    assert!(!h.state().show_operation_customize);
    assert!(h.state().operation_customize_state.is_none());
    assert!(h.state().show_settings_restore);
    assert!(h.query_by_label("保存して閉じる").is_none());
}

#[test]
#[expect(
    deprecated,
    reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
)]
fn operation_screen_app_ime_parent_and_small_window_keep_their_owner() {
    for child in [false, true] {
        let mut h = app_harness(if child { "key_unused" } else { "detail" });
        let before = bundle(&draft(&h).settings);
        event(&mut h, egui::Event::Ime(egui::ImeEvent::Enabled));
        event(
            &mut h,
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "へんかん".into(),
                active_range_chars: None,
            }),
        );
        assert!(h.state().ime_input_active(&h.ctx));
        for k in [egui::Key::Enter, egui::Key::Escape] {
            key(&mut h, k, egui::Modifiers::NONE);
            assert!(h.state().show_operation_customize);
            assert_eq!(
                matches!(draft(&h).operation_screen.small, SmallWindow::KeyPick(_)),
                child
            );
            assert!(bundle(&draft(&h).settings).settings_eq(&before));
        }
    }
}

#[test]
fn operation_screen_app_transfer_three_phases_preserve_capture_and_resume_after_close() {
    use crate::ui_dialogs::preferences::{PreferencesTransferAction, PreferencesTransferState};
    for phase in 0..3 {
        let mut h = app_harness("key_before");
        let (tx, rx) = std::sync::mpsc::channel();
        h.state_mut().show_settings_restore = true;
        h.state_mut().settings_restore_state.preferences_transfer = Some(Box::new(match phase {
            0 => PreferencesTransferState::Explanation {
                action: PreferencesTransferAction::Import,
                feedback: None,
            },
            1 => PreferencesTransferState::Exported {
                item_count: 42,
                issues: vec![],
            },
            _ => PreferencesTransferState::Importing(rx),
        }));
        h.run_steps(5);
        let before = bundle(&draft(&h).settings);
        for k in [egui::Key::F24, egui::Key::Enter, egui::Key::Escape] {
            // Enter on the explanation opens the native file picker, which would
            // put a real window on the desktop and wait for a person.
            if phase == 0 && k == egui::Key::Enter {
                continue;
            }
            key(&mut h, k, egui::Modifiers::NONE);
            assert!(
                matches!(draft(&h).operation_screen.small, SmallWindow::KeyPick(_)),
                "phase={phase}"
            );
            if let SmallWindow::KeyPick(k) = &draft(&h).operation_screen.small {
                assert!(k.display().is_empty());
            }
            assert!(bundle(&draft(&h).settings).settings_eq(&before));
            // A foreground Esc may close the transfer. Restore its owner for the next event.
            h.state_mut().show_settings_restore = true;
        }
        event(&mut h, egui::Event::Text("a".into()));
        if let SmallWindow::KeyPick(k) = &draft(&h).operation_screen.small {
            assert!(k.display().is_empty());
        }
        h.state_mut().settings_restore_state.preferences_transfer = None;
        h.state_mut().show_settings_restore = false;
        h.run_steps(2);
        key(&mut h, egui::Key::F24, egui::Modifiers::NONE);
        if let SmallWindow::KeyPick(k) = &draft(&h).operation_screen.small {
            assert_eq!(
                k.display(),
                Chord::key(crate::keymap::KeyName::F24).display_name()
            );
        } else {
            panic!("capture lost its owner");
        }
        drop(tx);
    }
}

#[test]
fn operation_screen_app_symbol_twins_remove_and_add_only_the_chosen_chord() {
    let a = KeyAction::FsZoomIn;
    let texts = ["+", "Semicolon", "NumpadAdd"];
    let chords: Vec<_> = texts
        .iter()
        .map(|s| {
            crate::keymap::parse_chord_for_action(a, s)
                .unwrap()
                .unwrap()
        })
        .collect();
    let mut h = app_harness("empty");
    draft_mut(&mut h)
        .settings
        .keymap
        .set_override_chords(a, chords.clone());
    draft_mut(&mut h).operation_screen.selected = Some(Target::Key(a));
    draft_mut(&mut h).operation_screen.changed();
    h.run_steps(4);
    click(
        &mut h,
        &format!(
            "{}から{}を外す",
            row_owner::key_label(a),
            chords[1].display_name()
        ),
    );
    assert_eq!(
        Keymap::for_assignment_preview(&draft(&h).settings.keymap).effective_chords(a),
        vec![chords[0], chords[2]]
    );
    click(&mut h, "キーを追加…");
    click(&mut h, crate::keymap::KeyName::Semicolon.display_name());
    click(&mut h, "追加");
    commit(&mut h);
    assert_eq!(
        Keymap::for_assignment_preview(&saved(&h).keymap).effective_chords(a),
        vec![chords[0], chords[2], chords[1]]
    );
}

#[cfg(windows)]
#[test]
fn operation_screen_app_japanese_vk_bb_round_trips_every_modifier_combination() {
    for mask in 0..8 {
        let mut h = app_harness("key_before");
        let edge = crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 1,
            source_viewport: egui::ViewportId::ROOT,
            virtual_key: 0xBB,
            scan_code: 0x27,
            extended: false,
            pressed: true,
            repeat: false,
            ctrl: mask & 1 != 0,
            shift: mask & 2 != 0,
            alt: mask & 4 != 0,
        };
        crate::key_input::set_test_frame_for_viewport(h.ctx.viewport_id(), vec![edge]);
        h.run_steps(1);
        let displayed = match &draft(&h).operation_screen.small {
            SmallWindow::KeyPick(k) => k.display().to_owned(),
            _ => panic!("key window closed"),
        };
        let expected = Chord::new(
            edge.ctrl,
            edge.shift,
            edge.alt,
            crate::keymap::KeyName::Semicolon,
        );
        assert_eq!(displayed, expected.display_name());
        crate::key_input::clear_test_frame();
        click(&mut h, "追加");
        commit(&mut h);
        assert!(
            Keymap::for_assignment_preview(&saved(&h).keymap)
                .effective_chords(KeyAction::GridMinimizeWindow)
                .contains(&expected)
        );
    }
}

#[test]
fn operation_screen_app_all_key_diagnostics_are_japanese() {
    let press = KeyAction::GridMinimizeWindow;
    let modifier = *KeyAction::all()
        .iter()
        .find(|a| a.binding_policy() == crate::keymap::BindingPolicy::SingleModifier)
        .unwrap();
    let held = *KeyAction::all()
        .iter()
        .find(|a| a.binding_policy() == crate::keymap::BindingPolicy::SinglePlainKey)
        .unwrap();
    let cases = [
        (press, "not-a-key", "使えないキーの名前です"),
        (press, "Ctrl+Shift", "修飾キー"),
        (press, "A+B", "通常のキー"),
        (press, "RightCtrl+A", "右側の修飾キー"),
        (modifier, "A", "修飾キーを1つ"),
        (held, "Ctrl+A", "修飾キーなし"),
    ];
    for (action, text, reason) in cases {
        let mut h = app_harness("key_before");
        assert!(
            crate::keymap::parse_chord_for_action(action, text).is_err(),
            "diagnostic fixture {text}"
        );
        let mut pick = KeyPick::new(action);
        pick.mode = EntryMode::Text;
        pick.select(text.into());
        draft_mut(&mut h).operation_screen.small = SmallWindow::KeyPick(pick);
        h.run_steps(3);
        let shown: Vec<_> = h
            .query_all_by_role(Role::Label)
            .filter_map(|n| n.accesskit_node().value())
            .collect();
        assert!(
            shown.iter().any(|s| s.contains(reason)),
            "{text}: {shown:?}"
        );
        assert!(
            !shown
                .iter()
                .any(|s| s.contains("unknown key") || s.contains("key chord"))
        );
        assert!(h.get_by_label("追加").accesskit_node().is_disabled());
    }
}

#[test]
fn operation_screen_app_filters_match_names_descriptions_places_aliases_and_lowercase_keys() {
    let a = KeyAction::GridCopyPath;
    // An action whose name on the ring appears in none of its own texts.
    let (aliased, alias) = KeyAction::all()
        .iter()
        .filter(|k| k.is_user_facing() && route::action_screens(**k).contains(&Screen::Grid))
        .find_map(|&k| {
            crate::ring_shortcut::ring_bindings_for_key_action(k)
                .into_iter()
                .map(|(context, ring)| ring.label_for_context(context))
                .find(|label| {
                    ![
                        row_owner::key_label(k),
                        k.description().into(),
                        k.menu_search_alias().into(),
                    ]
                    .iter()
                    .any(|text: &String| text.contains(*label))
                })
                .map(|label| (k, label))
        })
        .expect("some ring name differs from the key name");
    let queries = [
        (a, row_owner::key_label(a), ""),
        (a, a.description().into(), ""),
        (a, a.menu_search_alias().into(), ""),
        (a, String::new(), "f13"),
        (aliased, alias.into(), ""),
    ];
    for (action, text, key_text) in queries {
        let mut h = app_harness("detail");
        h.get_by_label("操作の名前で検索").focus();
        h.run_steps(1);
        event(&mut h, egui::Event::Text(text.clone()));
        if !key_text.is_empty() {
            h.get_by_label("キーで絞り込む").focus();
            h.run_steps(1);
            event(&mut h, egui::Event::Text(key_text.into()));
        }
        click(&mut h, "画面");
        let pos = h
            .get_by_role_and_label(Role::Button, "一覧")
            .rect()
            .center();
        event(&mut h, egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            event(
                &mut h,
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            );
        }
        let label = format!("操作を選ぶ: 一覧 / {}", row_owner::key_label(action));
        assert!(
            h.query_by_label(&label).is_some(),
            "query={text}/{key_text}"
        );
        assert_eq!(
            draft(&h).operation_screen.filters.screen,
            Some(Screen::Grid)
        );
        assert_eq!(draft(&h).operation_screen.filters.name, text);
        assert_eq!(draft(&h).operation_screen.filters.key, key_text);
    }
}

#[test]
fn operation_screen_app_wheel_widgets_save_reload_and_drive_seek_pixels() {
    let mut h = app_harness("empty");
    click(&mut h, "動きの設定");
    h.get_by_label("シークバーの上のホイール").scroll_to_me();
    h.run_steps(40);
    click(&mut h, "シークバーの上のホイール");
    click(&mut h, "上へ回すと右");
    h.get_by_label("1 回で動く幅:").focus();
    h.run_steps(1);
    key(&mut h, egui::Key::A, egui::Modifiers::CTRL);
    event(&mut h, egui::Event::Text("17".into()));
    key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
    commit(&mut h);
    let db = saved(&h);
    assert_eq!(db.ring_shortcuts.seekbar_wheel_settings(), (false, 17));
    for (shift, ctrl, expected) in [(false, false, 17), (true, false, 34), (true, true, 1)] {
        assert_eq!(
            crate::seekbar_wheel::seek_pixels(
                &mut crate::seekbar_wheel::WheelRemainder::default(),
                120.0,
                db.ring_shortcuts.seekbar_wheel_reverse,
                db.ring_shortcuts.seekbar_wheel_pixels,
                shift,
                ctrl
            ),
            expected
        );
    }
}

#[test]
fn operation_screen_app_idle_tabs_and_small_windows_do_not_request_continuous_repaint() {
    for scene in [
        "empty",
        "input_mouse",
        "settings_dark",
        "key_before",
        "button",
        "direction",
        "draw_before",
        "input_pick_single",
        "input_right_drag",
        "remove",
        "input_reset",
        "discard",
    ] {
        let mut h = app_harness(scene);
        h.ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        h.run_steps(90);
        for _ in 0..3 {
            h.run_steps(1);
            assert!(!h.ctx.has_requested_repaint(), "{scene}");
        }
    }
}

#[test]
#[expect(
    deprecated,
    reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
)]
fn operation_screen_app_text_entry_matches_a_direct_field_each_frame() {
    let mut h = app_harness("key_before");
    click(&mut h, "文字で入力");
    h.get_by_label("追加するキー").focus();
    h.run_steps(1);
    let mut direct = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .build_ui_state(
            |ui, text: &mut String| {
                let r =
                    crate::ime_focus::add_singleline(ui, text, None, |e| e.desired_width(300.0));
                ui.ctx()
                    .accesskit_node_builder(r.id, |n| n.set_label("比較用の入力欄"));
                r.request_focus();
            },
            String::new(),
        );
    direct.run_steps(3);
    let k = |key, modifiers| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    };
    let sequence = vec![
        egui::Event::Text("Ctrl+F24".into()),
        k(egui::Key::ArrowLeft, egui::Modifiers::NONE),
        k(egui::Key::Backspace, egui::Modifiers::NONE),
        egui::Event::Text("1".into()),
        k(egui::Key::Home, egui::Modifiers::NONE),
        egui::Event::Text("x".into()),
        k(egui::Key::Home, egui::Modifiers::NONE),
        k(egui::Key::Delete, egui::Modifiers::NONE),
        egui::Event::Ime(egui::ImeEvent::Enabled),
        egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "へんかん".into(),
            active_range_chars: None,
        }),
        egui::Event::Ime(egui::ImeEvent::Commit("変換".into())),
        egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "取消".into(),
            active_range_chars: None,
        }),
        egui::Event::Ime(egui::ImeEvent::Disabled),
    ];
    for e in sequence {
        let release = match &e {
            egui::Event::Key { key, modifiers, .. } => Some(egui::Event::Key {
                key: *key,
                physical_key: Some(*key),
                pressed: false,
                repeat: false,
                modifiers: *modifiers,
            }),
            _ => None,
        };
        event(&mut h, e.clone());
        direct.event(e);
        direct.run_steps(1);
        let text = match &draft(&h).operation_screen.small {
            SmallWindow::KeyPick(k) => k.key_text(),
            _ => panic!("text entry lost its owner"),
        };
        assert_eq!(text, direct.state());
        let cursor = |ctx: &egui::Context| {
            ctx.memory(|m| m.focused()).and_then(|id| {
                egui::TextEdit::load_state(ctx, id).and_then(|s| s.cursor.char_range())
            })
        };
        assert_eq!(cursor(&h.ctx), cursor(&direct.ctx));
        if let Some(e) = release {
            event(&mut h, e.clone());
            direct.event(e);
            direct.run_steps(1);
        }
    }
}

#[cfg(windows)]
#[test]
fn operation_screen_app_cover_blocks_real_grid_pointer_wheel_and_navigation() {
    // Use the same App fixture as every commit test, but run the entire eframe
    // path here so the assertions include real grid handlers and the modal table.
    let mut h = app_harness("empty");
    let app = &mut h.state_mut().app;
    // Startup would replace the listing below with the drive list.
    app.initialized = true;
    // Until the startup index worker reports back, every key and pointer event is
    // discarded on purpose. Without this the arrow key below raced that worker,
    // and the covered half could pass only because the input never arrived.
    app.indexer_init = crate::app::IndexerInit::Unavailable;
    app.settings.first_setup_completed = true;
    app.items = (0..60)
        .map(|i| {
            crate::grid_item::GridItem::Image(std::path::PathBuf::from(format!(
                "C:/miv-test/not-read-{i}.jpg"
            )))
        })
        .collect();
    app.thumbnails = (0..60)
        .map(|_| crate::grid_item::ThumbnailState::Pending)
        .collect();
    app.selected = Some(2);
    // Items were assigned directly, so build the display order the grid keys walk.
    app.rebuild_visible_indices();
    assert_eq!(app.selected, Some(2));
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    crate::ime_focus::install_ime_input_policy(&ctx);
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
    let mut time = 0.0;
    fn frame(
        backend: &mut eframe::HeadlessEpiIntegration,
        app: &mut crate::app::App,
        time: &mut f64,
        event: Option<egui::Event>,
    ) {
        *time += 1.0 / 60.0;
        let mut out = backend.update(
            app,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                time: Some(*time),
                events: event.into_iter().collect(),
                ..Default::default()
            },
        );
        out.textures_delta.clear();
    }
    for _ in 0..12 {
        frame(&mut backend, app, &mut time, None);
    }
    let before = (app.selected, app.items.clone(), app.grid_scroll.offset());
    assert_eq!(before.1.len(), 60);
    assert_eq!(app.current_grid_order().len(), 60);
    assert!(!app.indexer_init.overlay_active());
    let pos = egui::pos2(440.0, 400.0);
    frame(
        &mut backend,
        app,
        &mut time,
        Some(egui::Event::PointerMoved(pos)),
    );
    for pressed in [true, false] {
        frame(
            &mut backend,
            app,
            &mut time,
            Some(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }),
        );
    }
    frame(
        &mut backend,
        app,
        &mut time,
        Some(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        }),
    );
    for key in [
        egui::Key::ArrowDown,
        egui::Key::ArrowRight,
        egui::Key::Enter,
        egui::Key::Delete,
    ] {
        for pressed in [true, false] {
            frame(
                &mut backend,
                app,
                &mut time,
                Some(egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }),
            );
        }
    }
    for _ in 0..12 {
        frame(&mut backend, app, &mut time, None);
    }
    assert_eq!(app.selected, before.0);
    assert_eq!(app.items, before.1);
    assert_eq!(app.grid_scroll.offset(), before.2);
    assert_eq!(app.current_grid_order().len(), 60);
    assert!(app.show_operation_customize);
    // A positive control proves these keys can move this same grid once uncovered.
    app.show_operation_customize = false;
    app.operation_customize_state = None;
    for _ in 0..3 {
        frame(&mut backend, app, &mut time, None);
    }
    for pressed in [true, false] {
        frame(
            &mut backend,
            app,
            &mut time,
            Some(egui::Event::Key {
                key: egui::Key::ArrowDown,
                physical_key: Some(egui::Key::ArrowDown),
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }),
        );
    }
    assert_ne!(app.selected, before.0);
}
