use super::*;
use crate::keymap::{Chord, KeyName, Keymap};
use crate::ring_shortcut::{MouseGestureBinding, MouseGestureDirection as D, RingShortcutSettings};
use snapshots::ALL_SCREENS;
fn state() -> PreferencesState {
    super::super::tests::preferences_state_for_test(&Settings::default())
}

#[test]
fn gesture_heading_confirmation_and_reset_identify_input_kind() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = Input::Gesture(vec![D::Left, D::Down]);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1600.0))
        .build_ui_state(
            |ui, s| {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 1200.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| draw(ui, s, true),
                );
                footer(ui, s);
            },
            s,
        );
    h.run();
    h.get_by_label("ジェスチャ ←↓");
    h.get_by_label("ジェスチャ ←↓ を全部の画面で既定に戻す");
    let s = h.state_mut();
    s.operation_view.pending = Some(model::Proposal::new(
        &s.settings.ring_shortcuts,
        s.operation_view.input.clone(),
        RingActionId::MinimizeWindow,
        model::PRIMARY,
        ALL_SCREENS,
        true,
    ));
    h.run();
    h.get_by_label("ジェスチャ ←↓をまとめて設定しますか");
}

#[test]
fn grouped_candidates_use_common_value_and_assign_image_candidate_to_all_screens() {
    use egui_kittest::kittest::{NodeT, Queryable};
    for case in 0..3 {
        let mut s = state();
        s.operation_tab = OperationCustomizeTab::Input;
        s.assignment_screens = ALL_SCREENS;
        s.operation_view.input = Input::Ring(RingDirection::Up);
        s.operation_view.candidate_search = "最小化".into();
        for &screen in model::PRIMARY {
            let action = if case == 2 {
                RingActionId::None
            } else if case == 0 && screen == Screen::Grid {
                RingActionId::None
            } else if case == 0 && screen == Screen::Video {
                RingActionId::QuitApplication
            } else {
                RingActionId::MinimizeWindow
            };
            model::write(
                &mut s.settings.ring_shortcuts,
                screen,
                &Input::Ring(RingDirection::Up),
                Some(action),
            );
        }
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1400.0, 1800.0))
            .build_ui_state(|ui, s| by_input::draw(ui, s, true), s);
        h.run();
        let selected = h
            .query_all_by_label_contains("まとめて割り当てる:")
            .filter(|n| n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True))
            .count();
        assert_eq!(selected, if case == 0 { 0 } else { 1 });
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 1800.0),
                )),
                ..Default::default()
            },
            |ui| by_input::draw(ui, h.state_mut(), true),
        );
        let marked: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    t.galley
                        .text()
                        .starts_with("今の設定:")
                        .then(|| t.galley.text().to_owned())
                } else {
                    None
                }
            })
            .collect();
        match case {
            0 => assert!(marked.is_empty()),
            1 => assert_eq!(
                marked,
                vec![format!(
                    "今の設定: {}",
                    RingActionId::MinimizeWindow
                        .label_for_context(RingShortcutContext::ImageFullscreen)
                )]
            ),
            _ => assert_eq!(marked, vec!["今の設定: なし"]),
        }
        out.drop_without_applying_deltas();
        if case == 0 {
            let label = RingActionId::MinimizeWindow
                .label_for_context(RingShortcutContext::ImageFullscreen);
            h.get_by_label(&format!("まとめて割り当てる: {label}"))
                .click();
            h.run();
            assert!(h.state().operation_view.pending.is_some());
            h.get_by_label("変更する").click();
            h.run();
            for &screen in model::PRIMARY {
                assert_eq!(
                    model::resolved(
                        &h.state().settings.ring_shortcuts,
                        screen,
                        &Input::Ring(RingDirection::Up),
                        ALL_SCREENS
                    )
                    .action,
                    RingActionId::MinimizeWindow
                );
            }
        }
    }
}

#[test]
fn confirmation_does_not_move_dialog_footer_in_either_tab() {
    use egui_kittest::kittest::Queryable;
    for tab in [
        OperationCustomizeTab::Commands,
        OperationCustomizeTab::Input,
    ] {
        for (size, scale) in [
            (egui::vec2(1093.0, 614.0), 1.0),
            (egui::vec2(960.0, 540.0), 2.0),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = true;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .with_pixels_per_point(scale)
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run();
            {
                let s = h.state_mut().operation_customize_state.as_mut().unwrap();
                s.operation_tab = tab;
                pending_back_assignment(s);
                s.operation_view.pending = None;
            }
            h.run();
            let before = [
                h.get_by_label("  OK  ").rect(),
                h.get_by_label("キャンセル").rect(),
            ];
            pending_back_assignment(h.state_mut().operation_customize_state.as_mut().unwrap());
            h.run();
            assert_eq!(
                before,
                [
                    h.get_by_label("  OK  ").rect(),
                    h.get_by_label("キャンセル").rect()
                ]
            );
            h.get_by_label("やめる").click();
            h.run();
            assert_eq!(
                before,
                [
                    h.get_by_label("  OK  ").rect(),
                    h.get_by_label("キャンセル").rect()
                ]
            );
        }
    }
}

#[test]
fn all_unchanged_reasons_fit_confirmation_column_at_default_width() {
    use route::Unavailable::*;
    let reasons = [
        Hold,
        WrongScreen(Screen::Video),
        EditingSafety,
        Editing,
        PageOverview,
        KeyOnly,
        Unconnected,
        Unknown,
        EditRing,
        EditCommon,
        NotForEditing,
    ];
    let mut s = state();
    pending_back_assignment(&mut s);
    let p = s.operation_view.pending.as_mut().unwrap();
    p.changes.clear();
    p.unchanged = std::iter::once((Screen::Grid, model::UnchangedReason::Same))
        .chain(
            reasons
                .into_iter()
                .map(|r| (Screen::Grid, model::UnchangedReason::Unavailable(r))),
        )
        .collect();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(584.0, 1200.0),
            )),
            ..Default::default()
        },
        |ui| confirmation(ui, &mut s),
    );
    let labels: Vec<_> = s
        .operation_view
        .pending
        .as_ref()
        .unwrap()
        .unchanged
        .iter()
        .map(|(_, r)| format!("変わりません ({})", r.short()))
        .collect();
    for label in labels {
        let t = output
            .shapes
            .iter()
            .find_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    (t.galley.text() == label).then_some(t)
                } else {
                    None
                }
            })
            .unwrap();
        assert!(!t.galley.elided, "{label}");
    }
    output.drop_without_applying_deltas();
}

fn pending_back_assignment(s: &mut PreferencesState) {
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::GridCopyFiles,
    ));
    s.operation_view.targets = vec![Screen::Grid];
    s.command_filter = crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
    s.operation_view.pending = Some(model::Proposal::new(
        &s.settings.ring_shortcuts,
        Input::Button(MouseButtonSlot::Back),
        RingActionId::CopyFiles,
        &[Screen::Grid],
        ALL_SCREENS,
        false,
    ));
}

#[test]
fn escape_cancels_only_pending_assignment_and_is_inert_without_one() {
    use egui_kittest::kittest::{NodeT, Queryable};
    for tab in [
        OperationCustomizeTab::Commands,
        OperationCustomizeTab::Input,
    ] {
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run();
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .operation_tab = tab;
        let live = serde_json::to_value(&h.state().settings).unwrap();
        let draft = serde_json::to_value(
            &h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings,
        )
        .unwrap();
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(h.state().show_operation_customize);
        assert!(!h.state().show_operation_customize_discard_confirm);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert!(s.operation_view.pending.is_none());
        assert_eq!(s.operation_tab, tab);
        assert_eq!(serde_json::to_value(&s.settings).unwrap(), draft);
        pending_back_assignment(h.state_mut().operation_customize_state.as_mut().unwrap());
        h.run();
        assert!(h.get_by_label("  OK  ").accesskit_node().is_disabled());
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(h.state().show_operation_customize);
        assert!(!h.state().show_operation_customize_discard_confirm);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert!(s.operation_view.pending.is_none());
        assert_eq!(serde_json::to_value(&s.settings).unwrap(), draft);
        assert_eq!(serde_json::to_value(&h.state().settings).unwrap(), live);
        assert!(!h.get_by_label("  OK  ").accesskit_node().is_disabled());
    }
}

#[test]
fn cancel_pending_assignment_closes_clean_draft_and_preserves_dirty_draft_until_discard() {
    use egui_kittest::kittest::Queryable;
    for dirty in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run();
        let live = serde_json::to_value(&h.state().settings).unwrap();
        {
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            pending_back_assignment(s);
            if dirty {
                s.settings.gamepad_enabled = !s.settings.gamepad_enabled;
            }
        }
        h.run();
        h.get_by_label("キャンセル").click();
        h.run();
        assert_eq!(h.state().show_operation_customize, dirty);
        assert_eq!(h.state().show_operation_customize_discard_confirm, dirty);
        assert_eq!(serde_json::to_value(&h.state().settings).unwrap(), live);
        if dirty {
            assert!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .operation_view
                    .pending
                    .is_some()
            );
            h.key_press(egui::Key::Escape);
            h.run();
            assert!(h.state().show_operation_customize);
            assert!(!h.state().show_operation_customize_discard_confirm);
            assert!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .operation_view
                    .pending
                    .is_some()
            );
            assert_eq!(serde_json::to_value(&h.state().settings).unwrap(), live);
        } else {
            assert!(h.state().operation_customize_state.is_none());
        }
    }
}

#[test]
fn escape_does_not_cancel_pending_assignment_behind_restore_or_capture() {
    for owner in ["restore", "capture", "gesture"] {
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |ui, app| {
                    app.show_operation_customize_dialog(ui.ctx());
                    app.show_settings_restore_dialog(ui.ctx());
                },
                app,
            );
        h.run();
        pending_back_assignment(h.state_mut().operation_customize_state.as_mut().unwrap());
        match owner {
            "restore" => h.state_mut().open_settings_restore_dialog(),
            "capture" => {
                h.state_mut()
                    .operation_customize_state
                    .as_mut()
                    .unwrap()
                    .command_capture_slot = Some(0)
            }
            "gesture" => by_input::record(
                h.state_mut().operation_customize_state.as_mut().unwrap(),
                RingActionId::CopyFiles,
                None,
            ),
            _ => unreachable!(),
        }
        h.run();
        let live = serde_json::to_value(&h.state().settings).unwrap();
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(h.state().show_operation_customize);
        assert!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .pending
                .is_some()
        );
        assert_eq!(serde_json::to_value(&h.state().settings).unwrap(), live);
    }
}

#[test]
fn different_screen_values_have_independent_cross_buttons() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::GridCopyFiles,
    ));
    s.operation_view.targets = vec![Screen::Grid, Screen::Image];
    s.settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::CopyFiles;
    s.settings.ring_shortcuts.mouse_buttons_image.back = RingActionId::None;
    s.settings.ring_shortcuts.mouse_buttons_image.middle = RingActionId::CopyFiles;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, s| by_operation::draw(ui, s, true), s);
    h.run();
    h.get_by_label("戻るボタン (一覧)");
    h.get_by_label("ホイールクリック (画像)");
    let remove = "ホイールクリックの割り当てを外す: 画像";
    h.get_by_label(remove).scroll_to_me();
    h.run();
    h.get_by_label(remove).click();
    h.run();
    assert_eq!(
        h.state().settings.ring_shortcuts.mouse_buttons_image.middle,
        RingActionId::None
    );
    assert_eq!(
        h.state().settings.ring_shortcuts.mouse_buttons_grid.back,
        RingActionId::CopyFiles
    );
}

#[test]
fn held_operation_keeps_all_input_rows_with_reasons() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::FsZoomMode,
    ));
    s.operation_view.filter_screen = Some(Screen::Image);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, s| by_operation::draw(ui, s, true), s);
    h.run();
    let reason = route::Unavailable::Hold.message();
    assert_eq!(h.get_all_by_label(&reason).count(), 3);
    assert!(h.query_by_label("ボタンを追加").is_none());
    assert!(h.query_by_label("方向を追加").is_none());
    assert!(h.query_by_label("形を追加").is_none());
}

#[test]
fn tab_buttons_keep_each_view_destination_and_cancel_transient_inputs() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.filter_screen = Some(Screen::Grid);
    s.operation_view.input_screen = Some(Screen::Video);
    s.command_key_filter = "一覧の検索".into();
    s.operation_view.key_input = "入力側のキー".into();
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(|ui, s| tabs(ui, s), s);
    h.run();
    {
        let s = h.state_mut();
        s.command_capture_slot = Some(0);
        by_input::record(s, RingActionId::CopyFiles, None);
        s.operation_mouse_gesture_recorder
            .as_mut()
            .unwrap()
            .recording = true;
        propose(
            s,
            Input::Button(MouseButtonSlot::Back),
            RingActionId::CopyFiles,
            &[Screen::Grid],
            false,
        );
    }
    h.get_by_label("入力から決める").click();
    h.run();
    let s = h.state();
    assert_eq!(s.operation_view.filter_screen, Some(Screen::Grid));
    assert_eq!(s.operation_view.input_screen, Some(Screen::Video));
    assert_eq!(s.command_key_filter, "一覧の検索");
    assert_eq!(s.operation_view.key_input, "入力側のキー");
    assert!(s.command_capture_slot.is_none());
    assert!(s.operation_mouse_gesture_recorder.is_none());
    assert!(s.operation_view.pending.is_none());
    h.get_by_label("操作から探す").click();
    h.run();
    assert_eq!(h.state().operation_view.filter_screen, Some(Screen::Grid));
}

#[test]
fn grouped_row_is_a_full_width_selected_hit_target() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input_screen = Some(Screen::Image);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, s| by_input::draw(ui, s, true), s);
    h.run();
    h.get_by_label("一覧・画像・動画にまとめて設定").click();
    h.run();
    assert_eq!(h.state().operation_view.input_screen, None);
    let ctx = egui::Context::default();
    let mut rect = egui::Rect::NOTHING;
    let color = ctx.global_style().visuals.selection.bg_fill;
    let output = ctx.run_ui(Default::default(), |ui| {
        rect = table_row(
            ui,
            "selected_group",
            "まとめる行",
            true,
            false,
            &[Cell::new("まとめる行", 0.5), Cell::new("今の値", 0.5)],
        )
        .rect;
    });
    assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::epaint::Shape::Rect(r) if r.fill==color && r.rect.contains_rect(rect))),"selection covers the entire row");
    output.drop_without_applying_deltas();
}

#[test]
fn reset_key_button_removes_default_equivalent_records() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    let a = KeyAction::GridCopyFiles;
    let defaults = Keymap::from_settings(&Default::default());
    let chords = defaults.effective_chords(a);
    let chord = chords[0];
    s.settings.keymap.set_override_chords(a, chords);
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = Input::Keyboard;
    s.operation_view.key_input = chord.display_name();
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(
            |ui, s| {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 800.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| by_input::draw(ui, s, true),
                );
                footer(ui, s);
            },
            s,
        );
    h.run();
    h.get_by_label("このキーをすべての場所で既定に戻す").click();
    h.run();
    assert!(h.state().settings.keymap.override_chord_labels(a).is_none());
}

#[test]
fn gesture_cross_deletes_legacy_row_but_keeps_inherited_none() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    let p = vec![D::Left, D::Down];
    s.settings.ring_shortcuts.mouse_gestures_grid.bindings =
        vec![MouseGestureBinding::new(p.clone(), RingActionId::CopyFiles)];
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::GridCopyFiles,
    ));
    s.operation_view.targets = vec![Screen::Grid];
    s.command_filter = crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, s| by_operation::draw(ui, s, true), s);
    h.run();
    let label = format!(
        "{}の割り当てを外す: 一覧",
        crate::ring_shortcut::format_mouse_gesture_pattern(&p)
    );
    h.get_by_label(&label).scroll_to_me();
    h.run();
    h.get_by_label(&label).click();
    h.run();
    assert!(
        h.state()
            .settings
            .ring_shortcuts
            .mouse_gestures_grid
            .bindings
            .is_empty()
    );
    let mut settings = RingShortcutSettings::default();
    model::remove(&mut settings, Screen::Erase, &Input::Gesture(p.clone()));
    assert_eq!(
        settings.screens[Screen::Erase.name()].gestures[0].action,
        RingActionId::None
    );
}

#[test]
fn bulk_reset_requires_confirmation_and_cancel_does_not_edit() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.settings.gamepad_enabled = false;
    let before = serde_json::to_value(&s.settings).unwrap();
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1600.0))
        .build_ui_state(|ui, s| behavior::draw(ui, s), s);
    h.run();
    h.get_by_label("操作の設定をすべて既定に戻す").click();
    h.run();
    assert_eq!(serde_json::to_value(&h.state().settings).unwrap(), before);
    h.get_by_label("やめる").click();
    h.run();
    assert_eq!(serde_json::to_value(&h.state().settings).unwrap(), before);
    h.get_by_label("操作の設定をすべて既定に戻す").click();
    h.run();
    h.get_by_label("既定に戻す").click();
    h.run();
    assert!(h.state().settings.gamepad_enabled);
}

#[test]
fn comboboxes_have_role_specific_spoken_names_without_visible_labels() {
    use egui_kittest::kittest::Queryable;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 1600.0))
        .build_ui_state(
            |ui, (s, mode)| match mode {
                0 => by_operation::draw(ui, s, true),
                1 => {
                    let _ = candidates::draw_keys(ui, s);
                }
                2 => {
                    let _ = candidates::draw(
                        ui,
                        s,
                        Screen::Image,
                        &Input::Button(MouseButtonSlot::Back),
                        None,
                        None,
                    );
                }
                _ => behavior::draw(ui, s),
            },
            (state(), 0usize),
        );
    for (mode, names) in [
        (
            0,
            &["画面で絞り込む", "分類で絞り込む", "入力の種類で絞り込む"][..],
        ),
        (1, &["分類で絞り込む", "キーを割り当てる場所"][..]),
        (2, &["分類で絞り込む"][..]),
        (3, &["動画・音声の通常ホイール"][..]),
    ] {
        h.state_mut().1 = mode;
        h.run();
        for name in names {
            h.get_by_role_and_label(egui::accesskit::Role::ComboBox, name);
        }
    }
}

#[test]
fn closed_screens_preserve_legacy_candidates_and_draft() {
    let state = state();
    let before = serde_json::to_value(&state.settings).unwrap();
    assert!(state.assignment_screens.is_empty());
    assert_eq!(model::screens(&[]), model::PRIMARY);
    for &c in RingShortcutContext::all() {
        let s = route::screen_for_context(c);
        for input in route::AssignmentInput::all() {
            let actual: Vec<_> = candidates::inventory(s, input, &[])
                .into_iter()
                .filter(|(_, r)| r.is_ok())
                .map(|(a, _)| a)
                .collect();
            let expected = match input {
                route::AssignmentInput::Ring => RingActionId::available_for_context(c),
                route::AssignmentInput::MouseButton => {
                    RingActionId::available_for_mouse_button_context(c)
                }
                route::AssignmentInput::Gesture => RingActionId::available_for_right_drag_context(
                    controls::right_drag_context_for_ring_context(c),
                ),
            };
            assert_eq!(actual.len(), expected.len());
            for a in expected {
                assert!(actual.contains(&a), "missing {a:?}");
            }
        }
    }
    assert_eq!(serde_json::to_value(&state.settings).unwrap(), before);
}
#[test]
fn unedited_ok_with_closed_screens_keeps_saved_operation_values() {
    let mut app = crate::app::setup_app_for_test();
    app.settings.ring_shortcuts.sanitize();
    let before =
        crate::operation_customize_share::OperationCustomizeBundle::from_settings(&app.settings);
    let draft = super::super::tests::preferences_state_for_test(&app.settings);
    assert!(draft.assignment_screens.is_empty());
    app.apply_operation_customize_state(Box::new(draft));
    assert!(before.settings_eq(
        &crate::operation_customize_share::OperationCustomizeBundle::from_settings(&app.settings)
    ));
    let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
    assert!(before.settings_eq(
        &crate::operation_customize_share::OperationCustomizeBundle::from_settings(
            &db.load_into_settings().unwrap()
        )
    ));
}
#[test]
fn behavior_and_edit_common_controls_remain_reachable_from_real_renderers() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_tab = OperationCustomizeTab::Settings;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1600.0))
        .build_ui_state(|ui, s| draw(ui, s, true), s);
    h.run();
    for name in [
        "右ドラッグのリングショートカットガイドを表示する",
        "マウスジェスチャの登録一覧 / 入力中表示を表示する",
        "マウスジェスチャ実行後の通知を表示する",
        "ファイル上で右ドラッグを始めたとき、そのファイルを選択",
        "クリックでページを送る (既定)",
        "クリックでは送らず、ダブルクリックで閉じる",
        "ゲームパッドの操作を受け付ける",
        "共有ファイルの読み書き・比較",
        "すべてのキーを既定に戻す",
        "操作の設定をすべて既定に戻す",
    ] {
        h.get_by_label(name);
    }
    let p = vec![D::Left, D::Down];
    {
        let s = h.state_mut();
        s.operation_tab = OperationCustomizeTab::Input;
        s.operation_view.input = Input::EditCommon;
        s.settings.ring_shortcuts.mouse_gestures_edit.bindings = vec![
            MouseGestureBinding::new(p.clone(), RingActionId::CopyFiles),
            MouseGestureBinding::new(p.clone(), RingActionId::None),
        ];
    }
    h.run();
    h.get_by_label("重複: 先頭の設定が働きます");
    h.get_all_by_label("下へ").next().unwrap().click();
    h.run();
    assert_eq!(
        h.state()
            .settings
            .ring_shortcuts
            .mouse_gestures_edit
            .bindings[0]
            .action,
        RingActionId::None
    );
    h.get_all_by_label("描き直し").next().unwrap().click();
    h.run();
    let recorder = h.state().operation_mouse_gesture_recorder.as_ref().unwrap();
    assert_eq!(recorder.context(), RightDragContext::EditMode);
    assert_eq!(recorder.replace_index, Some(0));
    let name = format!(
        "{}のジェスチャ1を削除: {}",
        "編集画面",
        crate::ring_shortcut::format_mouse_gesture_pattern(&p)
    );
    h.get_by_label(&name).click();
    h.run();
    assert_eq!(
        h.state()
            .settings
            .ring_shortcuts
            .mouse_gestures_edit
            .bindings
            .len(),
        1
    );
}
#[test]
fn proposal_does_not_edit_until_accepted_and_cancel_preserves_every_field() {
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let before = serde_json::to_value(&s.settings).unwrap();
    propose(
        &mut s,
        Input::Button(MouseButtonSlot::Back),
        RingActionId::CopyFiles,
        &[Screen::Grid],
        false,
    );
    assert!(s.operation_view.pending.is_some());
    assert_eq!(serde_json::to_value(&s.settings).unwrap(), before);
    s.operation_view.pending = None;
    assert_eq!(serde_json::to_value(&s.settings).unwrap(), before);
    propose(
        &mut s,
        Input::Button(MouseButtonSlot::Back),
        RingActionId::CopyFiles,
        &[Screen::Grid],
        false,
    );
    let image = s.settings.ring_shortcuts.mouse_buttons_image.clone();
    let video = s.settings.ring_shortcuts.mouse_buttons_video.clone();
    s.operation_view
        .pending
        .take()
        .unwrap()
        .apply(&mut s.settings.ring_shortcuts);
    assert_eq!(
        s.settings.ring_shortcuts.mouse_buttons_grid.back,
        RingActionId::CopyFiles
    );
    assert_eq!(s.settings.ring_shortcuts.mouse_buttons_image, image);
    assert_eq!(s.settings.ring_shortcuts.mouse_buttons_video, video);
}
#[test]
fn grouped_admission_preserves_unusable_screens_and_predicts_image_inheritance() {
    let mut settings = RingShortcutSettings::default();
    let input = Input::Button(MouseButtonSlot::Middle);
    let proposal = model::Proposal::new(
        &settings,
        input.clone(),
        RingActionId::ImageSlideshow,
        model::PRIMARY,
        ALL_SCREENS,
        true,
    );
    assert!(!proposal.unchanged.is_empty());
    assert!(proposal.inherited.contains(&Screen::PageOverview));
    let untouched: Vec<_> = proposal
        .unchanged
        .iter()
        .map(|(s, _)| (*s, model::resolved(&settings, *s, &input, ALL_SCREENS)))
        .collect();
    proposal.apply(&mut settings);
    for (s, before) in untouched {
        assert_eq!(model::resolved(&settings, s, &input, ALL_SCREENS), before);
    }
}
#[test]
fn common_values_use_canonical_meanings_and_detect_differences() {
    let mut settings = RingShortcutSettings::default();
    let input = Input::Button(MouseButtonSlot::Back);
    for &s in model::PRIMARY {
        model::write(&mut settings, s, &input, Some(RingActionId::CopyFiles));
    }
    assert_eq!(
        model::common(&settings, &input, ALL_SCREENS),
        Some(RingActionId::CopyFiles)
    );
    model::write(
        &mut settings,
        Screen::Video,
        &input,
        Some(RingActionId::None),
    );
    assert!(model::common(&settings, &input, ALL_SCREENS).is_none());
}
#[test]
fn inheritance_explicit_none_and_own_value_round_trip_through_settings_db() {
    let mut settings = Settings::default();
    let input = Input::Button(MouseButtonSlot::Middle);
    model::write(
        &mut settings.ring_shortcuts,
        Screen::Erase,
        &input,
        Some(RingActionId::None),
    );
    model::write(
        &mut settings.ring_shortcuts,
        Screen::Crop,
        &input,
        Some(RingActionId::CopyFiles),
    );
    let descriptions: Vec<_> = [Screen::PageOverview, Screen::Erase, Screen::Crop]
        .iter()
        .map(|&s| model::description(&settings.ring_shortcuts, s, &input, ALL_SCREENS))
        .collect();
    assert!(descriptions[0].starts_with("画像と同じ"));
    assert!(descriptions[1].contains("この画面では使わない"));
    assert!(descriptions[2].contains("この画面の設定"));
    let temp = tempfile::tempdir().unwrap();
    let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
    db.save_full(&settings).unwrap();
    drop(db);
    let db = crate::settings_db::SettingsDb::open(temp.path()).unwrap();
    let loaded = db.load_into_settings().unwrap();
    for (i, s) in [Screen::PageOverview, Screen::Erase, Screen::Crop]
        .iter()
        .enumerate()
    {
        assert_eq!(
            model::description(&loaded.ring_shortcuts, *s, &input, ALL_SCREENS),
            descriptions[i]
        );
    }
}
#[test]
fn all_actions_have_known_categories_and_hidden_reasons_stay_hidden() {
    for &k in KeyAction::all() {
        assert!(candidates::CATEGORIES.contains(&k.assignment_category()));
    }
    for s in Screen::all() {
        for kind in route::AssignmentInput::all() {
            for (a, result) in candidates::inventory(s, kind, ALL_SCREENS) {
                assert!(candidates::CATEGORIES.contains(&candidates::category(&a, s)));
                assert!(!matches!(
                    result,
                    Err(route::Unavailable::Unconnected | route::Unavailable::Unknown)
                ));
            }
        }
    }
}
#[test]
fn every_action_on_a_conflicting_key_and_each_script_scope_remains_independent() {
    let mut s = state();
    let chord = Chord::key(KeyName::F13);
    let actions = [
        KeyAction::ScriptSlot1,
        KeyAction::GridScriptSlot1,
        KeyAction::FsImageScriptSlot1,
        KeyAction::FsVideoScriptSlot1,
    ];
    for a in actions {
        s.settings.keymap.set_override_chords(a, vec![chord]);
    }
    let keymap = Keymap::from_settings(&s.settings.keymap);
    for a in actions {
        assert!(controls::actions_for_chord(&keymap, chord, None).contains(&a));
    }
    s.settings.keymap.disable_action(KeyAction::GridScriptSlot1);
    let keymap = Keymap::from_settings(&s.settings.keymap);
    assert!(
        !controls::actions_for_chord(&keymap, chord, None).contains(&KeyAction::GridScriptSlot1)
    );
    for a in [
        KeyAction::ScriptSlot1,
        KeyAction::FsImageScriptSlot1,
        KeyAction::FsVideoScriptSlot1,
    ] {
        assert!(controls::actions_for_chord(&keymap, chord, None).contains(&a));
    }
}
#[test]
fn all_twenty_script_slots_in_four_scopes_are_individually_editable() {
    let mut s = state();
    let chord = Chord::key(KeyName::F13);
    let mut actions = Vec::new();
    for slot in 1..=20 {
        for prefix in [
            "ScriptSlot",
            "GridScriptSlot",
            "FsImageScriptSlot",
            "FsVideoScriptSlot",
        ] {
            let a = KeyAction::parse_ini_name(&format!("{prefix}{slot}")).unwrap();
            s.settings.keymap.set_override_chords(a, vec![chord]);
            actions.push(a);
        }
    }
    for &target in &actions {
        let mut changed = s.settings.keymap.clone();
        changed.disable_action(target);
        let map = Keymap::from_settings(&changed);
        for &a in &actions {
            assert_eq!(
                map.effective_chords(a).contains(&chord),
                a != target,
                "{a:?} after changing {target:?}"
            );
        }
    }
}
#[test]
fn gesture_duplicate_first_match_and_scoped_reset_preserve_other_inputs() {
    let mut settings = RingShortcutSettings::default();
    let p = vec![D::Left, D::Down];
    settings.mouse_gestures_edit.bindings = vec![
        MouseGestureBinding::new(p.clone(), RingActionId::CopyFiles),
        MouseGestureBinding::new(p.clone(), RingActionId::None),
    ];
    assert!(
        controls::mouse_gesture_duplicate_label(&settings, RightDragContext::EditMode, &p)
            .is_some()
    );
    assert_eq!(
        settings.mouse_gestures_edit.action_for_pattern(&p),
        RingActionId::CopyFiles
    );
    settings.mouse_gestures_edit.bindings.swap(0, 1);
    assert_eq!(
        settings.mouse_gestures_edit.action_for_pattern(&p),
        RingActionId::None
    );
    let edit = settings.mouse_gestures_edit.clone();
    let ring = settings.image.clone();
    model::write(
        &mut settings,
        Screen::Erase,
        &Input::Button(MouseButtonSlot::Back),
        Some(RingActionId::None),
    );
    model::reset_input(
        &mut settings,
        &Input::Button(MouseButtonSlot::Back),
        ALL_SCREENS,
    );
    assert_eq!(settings.mouse_gestures_edit, edit);
    assert_eq!(settings.image, ring);
    assert!(!settings.screens.contains_key(Screen::Erase.name()));
}
#[test]
fn clicking_search_add_replace_ok_reloads_db_and_cancel_prompts() {
    use egui_kittest::kittest::NodeT;
    use egui_kittest::kittest::Queryable;
    let mut app = crate::app::setup_app_for_test();
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    h.run();
    let name = crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
    h.get_by_label("操作を検索").click();
    h.run();
    h.get_by_label("操作を検索").type_text(&name);
    h.run();
    h.get_by_label(&format!("操作を選ぶ: 一覧 / {name}"))
        .click();
    h.run();
    let add = format!(
        "戻るボタンに{}を追加",
        RingActionId::Key(KeyAction::GridCopyFiles)
            .label_for_context(RingShortcutContext::ImageFullscreen)
    );
    h.get_by_label("ボタンを追加").scroll_to_me();
    h.run();
    h.get_by_label("ボタンを追加").click();
    h.run();
    h.get_by_label(&add).click();
    h.run();
    assert_ne!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .mouse_buttons_grid
            .back,
        RingActionId::CopyFiles
    );
    assert!(h.get_by_label("  OK  ").accesskit_node().is_disabled());
    h.get_by_label("  OK  ").click();
    h.run();
    assert!(h.state().show_operation_customize);
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .pending
            .is_some()
    );
    h.get_by_label("入れ替える").click();
    h.run();
    h.get_by_label("  OK  ").click();
    h.run();
    let db = crate::settings_db::SettingsDb::open(h.state().tmp.path()).unwrap();
    assert_eq!(
        db.load_into_settings()
            .unwrap()
            .ring_shortcuts
            .mouse_buttons_grid
            .back,
        RingActionId::CopyFiles
    );
    drop(db);
    h.state_mut().show_operation_customize = true;
    h.run();
    h.get_by_label("動きの設定").click();
    h.run();
    h.get_by_label("クリックでは送らず、ダブルクリックで閉じる")
        .scroll_to_me();
    h.run();
    h.get_by_label("クリックでは送らず、ダブルクリックで閉じる")
        .click();
    h.run();
    h.get_by_label("キャンセル").click();
    h.run();
    assert!(h.state().show_operation_customize_discard_confirm);
}

#[test]
fn filter_combo_galleys_are_complete_and_controls_are_centered() {
    use egui_kittest::kittest::Queryable;
    fn texts<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::epaint::TextShape>) {
        match shape {
            egui::Shape::Text(t) => out.push(t),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    texts(shape, out);
                }
            }
            _ => {}
        }
    }
    for width in [900.0_f32, 1093.0, 960.0] {
        let mut s = state();
        s.assignment_screens = ALL_SCREENS;
        s.operation_view.category = "本とコレクション".into();
        s.operation_view.filter_screen = Some(Screen::LocalAdjust);
        s.operation_view.input_filter = 3;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width.min(900.0) - 14.0, 300.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input.clone(), |ui| by_operation::filters(ui, &mut s))
            .drop_without_applying_deltas();
        let output = ctx.run_ui(input, |ui| by_operation::filters(ui, &mut s));
        let mut drawn = Vec::new();
        for shape in &output.shapes {
            texts(&shape.shape, &mut drawn);
        }
        for label in [
            "操作の名前で検索",
            "キーで絞り込む",
            "分類: 本とコレクション",
            "画面: 補正レイヤー",
            "入力: ジェスチャあり",
        ] {
            let t = drawn
                .iter()
                .find(|t| t.galley.text() == label)
                .unwrap_or_else(|| panic!("{width}: {label}"));
            let font = egui::TextStyle::Button.resolve(&ctx.global_style());
            let expected = ctx.fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(label.into(), font, t.fallback_color)
                    .size()
                    .x
            });
            assert!(!t.galley.elided, "{width}: {label}");
            assert!(t.galley.size().x + 0.1 >= expected, "{width}: {label}");
        }
        output.drop_without_applying_deltas();
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(width.min(900.0) - 14.0, 200.0))
            .build_ui_state(by_operation::filters, s);
        h.run();
        let labels = [
            "操作を検索",
            "キーで絞り込む",
            "画面で絞り込む",
            "分類で絞り込む",
            "入力の種類で絞り込む",
            "割り当てのあるものだけ",
            "クリア",
        ];
        for row in [&[labels[0], labels[1], labels[6]][..], &labels[2..6]] {
            let center = h.get_by_label(row[0]).rect().center().y;
            for label in row {
                let rect = h.get_by_label(label).rect();
                assert!(
                    (rect.center().y - center).abs() <= 0.5,
                    "{width}: {label}: {rect:?}, center={center}"
                );
                assert!(h.ctx.content_rect().contains_rect(rect), "{width}: {label}");
            }
        }
        assert!(h.get_by_label(labels[0]).rect().bottom() < h.get_by_label(labels[2]).rect().top());
    }
}

#[test]
fn selected_cells_use_selection_foreground_for_suffixes_and_key_frames() {
    let ctx = egui::Context::default();
    let keys = vec!["Space".to_owned(), "Enter".to_owned()];
    let mut expected = egui::Color32::TRANSPARENT;
    let output = ctx.run_ui(Default::default(), |ui| {
        expected = ui.visuals().selection.stroke.color;
        table_row(
            ui,
            "selected",
            "selected",
            true,
            false,
            &[
                Cell::new("name", 0.5).suffix(Some("suffix")),
                Cell::new("weak", 0.2).kind(CellKind::RightWeak),
                Cell::new("", 0.3).kind(CellKind::Keys(&keys)),
            ],
        );
    });
    let mut text_count = 0;
    let mut frames = 0;
    for shape in &output.shapes {
        match &shape.shape {
            egui::Shape::Text(t) => {
                assert_eq!(t.galley.job.sections[0].format.color, expected);
                text_count += 1;
            }
            egui::Shape::Rect(r) if r.stroke.width > 0.0 => {
                assert_eq!(r.stroke.color, expected);
                frames += 1;
            }
            _ => {}
        }
    }
    assert_eq!(text_count, 5);
    assert_eq!(frames, 2);
    output.drop_without_applying_deltas();
}

#[test]
fn assignment_names_and_inline_conditions_are_literal_and_screen_scoped() {
    assert_eq!(
        candidates::assignment_name(Screen::Image, false, "なし"),
        "画像に割り当てる: なし"
    );
    assert_eq!(
        candidates::assignment_name(Screen::Video, true, "本棚に追加"),
        "まとめて割り当てる: 本棚に追加"
    );
    assert_eq!(
        route::Condition::VideoOnly.inline_message(),
        "動画のとき。音楽では使えません"
    );
    assert_eq!(KeyAction::GlobalOpenFolder.assignment_category(), "場所");
    assert!(candidates::CATEGORIES.contains(&"ウィンドウ"));
    assert_eq!(
        KeyAction::ToggleDetachedViewerMode.assignment_category(),
        "ウィンドウ"
    );
    assert_eq!(drag_context_label(RightDragContext::EditMode), "編集画面");
    assert_eq!(RightDragContext::EditMode.label(), "編集モード");
}

#[test]
fn pending_input_assignment_disables_ok_without_discarding_draft() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut app = crate::app::setup_app_for_test();
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    h.run();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_tab = OperationCustomizeTab::Input;
        s.operation_view.pending = Some(model::Proposal::new(
            &s.settings.ring_shortcuts,
            Input::Button(MouseButtonSlot::Middle),
            RingActionId::CopyFiles,
            model::PRIMARY,
            ALL_SCREENS,
            true,
        ));
    }
    let before = h.state().settings.ring_shortcuts.clone();
    h.run();
    assert!(h.get_by_label("  OK  ").accesskit_node().is_disabled());
    h.get_by_label("  OK  ").click();
    h.run();
    assert!(h.state().show_operation_customize);
    assert_eq!(h.state().settings.ring_shortcuts, before);
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .pending
            .is_some()
    );
    h.get_by_label("やめる").click();
    h.run();
    assert!(!h.get_by_label("  OK  ").accesskit_node().is_disabled());
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .pending
            .is_none()
    );
}

#[test]
fn painted_row_stride_last_row_and_header_alignment() {
    use egui_kittest::kittest::Queryable;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(700.0, 300.0))
        .build_ui_state(
            |ui, state: &mut (bool, Vec<egui::Rect>, Option<usize>, f32)| {
                state.1.clear();
                state.3 = row_step(ui);
                egui::ScrollArea::vertical()
                    .max_height(180.0)
                    .vertical_scroll_offset(if state.0 { 100000.0 } else { 0.0 })
                    .show_rows(ui, ROW_HEIGHT, 100, |ui, range| {
                        for i in range {
                            let response = table_row(
                                ui,
                                i,
                                &format!("row {i}"),
                                false,
                                i % 2 == 1,
                                &[Cell::new("first", 0.4), Cell::new("second", 0.6)],
                            );
                            state.1.push(response.rect);
                            if response.clicked() {
                                state.2 = Some(i);
                            }
                        }
                    });
            },
            (false, Vec::new(), None, 0.0),
        );
    h.run();
    assert!(h.state().1.len() > 1);
    for pair in h.state().1.windows(2) {
        assert!((pair[1].top() - pair[0].top() - h.state().3).abs() < 0.1);
    }
    h.state_mut().0 = true;
    h.run();
    h.get_by_label("row 99").click();
    h.run();
    assert_eq!(h.state().2, Some(99));
    let ctx = egui::Context::default();
    let output = ctx.run_ui(Default::default(), |ui| {
        ui.spacing_mut().scroll = pref_panel_scroll_style();
        let width = ui.available_width() - ui.spacing().scroll.allocated_width();
        ui.allocate_ui_with_layout(
            egui::vec2(width, ROW_HEIGHT),
            egui::Layout::top_down(egui::Align::Min),
            |ui| table_header(ui, &[("header-left", 0.4), ("header-right", 0.6)]),
        );
        egui::ScrollArea::vertical()
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .max_height(100.0)
            .show_rows(ui, ROW_HEIGHT, 100, |ui, range| {
                for i in range {
                    table_row(
                        ui,
                        i,
                        "aligned",
                        false,
                        false,
                        &[Cell::new("body-left", 0.4), Cell::new("body-right", 0.6)],
                    );
                }
            });
    });
    let x = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|s| {
                if let egui::epaint::Shape::Text(t) = &s.shape {
                    (t.galley.text() == label).then_some(t.pos.x)
                } else {
                    None
                }
            })
            .unwrap()
    };
    assert_eq!(x("header-left"), x("body-left"));
    assert_eq!(x("header-right"), x("body-right"));
    output.drop_without_applying_deltas();
}

#[test]
fn closing_key_editor_changing_operation_and_input_cancel_capture() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::GridCopyFiles,
    ));
    s.operation_view.targets = vec![Screen::Grid];
    s.operation_view.key_editor_open = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, s| draw(ui, s, true), s);
    h.run();
    h.state_mut().command_capture_slot = Some(0);
    h.get_by_label("キーを追加").click();
    h.run();
    assert!(h.state().command_capture_slot.is_none());
    h.state_mut().command_capture_slot = Some(1);
    let name = crate::keymap::compact_key_action_label(KeyAction::GlobalOpenFolder);
    h.get_by_label(&format!("操作を選ぶ: 全体共通 / {name}"))
        .click();
    h.run();
    assert!(h.state().command_capture_slot.is_none());
    change_tab(h.state_mut(), OperationCustomizeTab::Input);
    h.run();
    h.state_mut().command_capture_slot = Some(2);
    h.get_by_label("入力を選ぶ: 進むボタン").click();
    h.run();
    assert!(h.state().command_capture_slot.is_none());
}

#[test]
fn confirmation_heading_change_and_actions_are_visible_at_both_sizes() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        for (scene, grouped) in [("replace", false), ("grouped", true)] {
            let input = Input::Button(if grouped {
                MouseButtonSlot::Middle
            } else {
                MouseButtonSlot::Back
            });
            let proposal = model::Proposal::new(
                &RingShortcutSettings::default(),
                input.clone(),
                RingActionId::CopyFiles,
                if grouped {
                    model::PRIMARY
                } else {
                    &[Screen::Grid]
                },
                ALL_SCREENS,
                grouped,
            );
            let change = proposal.changes.first().unwrap();
            let context = route::legacy_context(change.screen);
            let row = format!(
                "{}: {} → {}",
                change.screen.label(),
                change.before.label_for_context(context),
                change.after.label_for_context(context)
            );
            let heading = format!(
                "{}{}",
                input.label(),
                if grouped {
                    "をまとめて設定しますか"
                } else {
                    "の割り当てを入れ替えますか"
                }
            );
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .with_pixels_per_point(scale)
                .build_ui_state(
                    |ui, fixture: &mut snapshots::OperationCustomizeSnapshot| {
                        fixture.draw(ui.ctx())
                    },
                    snapshots::OperationCustomizeSnapshot::new(scene),
                );
            h.run();
            let action = if grouped {
                "変更する"
            } else {
                "入れ替える"
            };
            let viewport = h.ctx.content_rect();
            for label in [
                heading.as_str(),
                row.as_str(),
                action,
                "やめる",
                "  OK  ",
                "キャンセル",
            ] {
                assert!(
                    viewport.contains_rect(h.get_by_label(label).rect()),
                    "{scene}: {size:?}, {scale}, {label}"
                );
            }
            assert!(h.get_by_label(action).rect().top() >= h.get_by_label(&row).rect().bottom());
        }
    }
}

#[test]
fn clear_restores_every_operation_filter() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.command_filter = "コピー".into();
    s.command_key_filter = "Ctrl".into();
    s.operation_view.filter_screen = Some(Screen::Grid);
    s.operation_view.category = "ファイル".into();
    s.operation_view.input_filter = 2;
    s.command_assignment_filter = CommandAssignmentFilter::Assigned;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(900.0, 200.0))
        .build_ui_state(by_operation::filters, s);
    h.run();
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label("クリア").rect())
    );
    h.get_by_label("クリア").click();
    h.run();
    assert!(h.state().command_filter.is_empty());
    assert!(h.state().command_key_filter.is_empty());
    assert!(h.state().operation_view.filter_screen.is_none());
    assert!(h.state().operation_view.category.is_empty());
    assert_eq!(h.state().operation_view.input_filter, 0);
    assert!(h.state().command_assignment_filter == CommandAssignmentFilter::All);
}
