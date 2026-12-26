use super::*;
use crate::keymap::{Chord, KeyName, Keymap};
use crate::ring_shortcut::format_mouse_gesture_pattern;
use crate::ring_shortcut::{MouseGestureBinding, MouseGestureDirection as D, RingShortcutSettings};
use egui_kittest::kittest::NodeT;
use snapshots::ALL_SCREENS;

// Disabled row buttons keep their positions. Keep the old uniqueness check
// for the enabled action when selecting among these now-visible buttons.
macro_rules! enabled_gesture_button {
    ($h:expr, $label:expr) => {{
        let mut buttons = $h
            .get_all_by_label($label)
            .filter(|n| !n.accesskit_node().is_disabled());
        let button = buttons.next().expect("one enabled gesture button");
        assert!(buttons.next().is_none(), "only one enabled gesture button");
        button
    }};
}

// Inspect the actual text shapes, rather than testing the column arithmetic.
pub(super) fn stage10_painted_texts(
    size: egui::Vec2,
    scale: f32,
    mut draw: impl FnMut(&mut egui::Ui),
) -> Vec<(String, egui::Rect)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((
                t.galley.text().into(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
            )),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    ctx.set_pixels_per_point(scale);
    let mut result = Vec::new();
    for frame in 0..8 {
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(frame as f64 / 60.0),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| draw(ui));
            },
        );
        result.clear();
        for shape in &output.shapes {
            collect(&shape.shape, &mut result);
        }
        output.drop_without_applying_deltas();
    }
    result
}

#[test]
fn stage10_operation_gesture_none_is_painted_once_only_when_both_sources_are_empty() {
    for scene in ["operation_video_dark", "many"] {
        let mut s = snapshots::OperationCustomizeSnapshot::new(scene).into_state();
        let texts = stage10_painted_texts(egui::vec2(900.0, 800.0), 1.0, |ui| {
            by_operation::draw(ui, &mut s)
        });
        let top = texts
            .iter()
            .filter(|(t, _)| t == "ジェスチャ")
            .min_by(|(_, a), (_, b)| a.left().total_cmp(&b.left()))
            .unwrap()
            .1
            .top();
        let bottom = texts
            .iter()
            .filter(|(t, r)| {
                r.top() > top
                    && (t == "右ドラッグの設定"
                        || t.starts_with("右ドラッグでは働きません")
                        || t == "右ドラッグで使えます"
                        || t == "右ドラッグで働かない画面があります"
                        || t.starts_with("リング ("))
            })
            .map(|(_, r)| r.top())
            .min_by(f32::total_cmp)
            .unwrap();
        let none: Vec<_> = texts
            .iter()
            .filter(|(t, r)| t == "なし" && r.top() >= top && r.top() < bottom)
            .collect();
        assert_eq!(
            none.len(),
            usize::from(scene == "operation_video_dark"),
            "{scene}"
        );
        // An empty second horizontal row must not survive below the value.
        assert!(
            bottom - top < 40.0,
            "{scene}: gesture row has a blank line: {}",
            bottom - top
        );
    }
}

#[test]
fn stage10_candidate_filters_precede_the_uninterrupted_none_and_action_rows() {
    use egui_kittest::kittest::Queryable;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(700.0, 600.0))
        .build_ui_state(
            |ui, s| {
                candidates::draw(
                    ui,
                    s,
                    Screen::Image,
                    &Input::Button(MouseButtonSlot::Back),
                    None,
                    None,
                );
            },
            state(),
        );
    h.run();
    let search = h.get_by_label("割り当て候補を検索").rect();
    let reason = h.get_by_label("選べない操作と理由").rect();
    let none_name = candidates::assignment_name(Screen::Image, false, "なし");
    let none = h.get_by_label(&none_name).rect();
    let first = h
        .query_all_by_label_contains("画像に割り当てる:")
        .filter(|n| n.accesskit_node().label().as_deref() != Some(none_name.as_str()))
        .map(|n| n.rect())
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap();
    assert!((search.center().y - reason.center().y).abs() < 1.0);
    assert!(reason.right() > search.right() && reason.bottom() < none.top());
    assert!(
        (first.top() - none.bottom() - h.ctx.global_style().spacing.item_spacing.y).abs() < 1.0,
        "{none:?} {first:?}"
    );
}

#[test]
fn stage10_key_assignment_text_columns_are_left_aligned_and_remove_is_small() {
    let mut s = state();
    let actions = [
        KeyAction::ScriptSlot1,
        KeyAction::GridScriptSlot1,
        KeyAction::GridCopyFiles,
    ];
    let chord = Chord::key(KeyName::F13);
    for a in actions {
        s.settings.keymap.set_override_chords(a, vec![chord]);
    }
    let texts = stage10_painted_texts(egui::vec2(650.0, 400.0), 1.0, |ui| {
        let cache = s.command_keymap();
        by_input::key_assignments(ui, &mut s, &cache.keymap, &cache.conflicts, chord);
    });
    let contexts: Vec<_> = texts
        .iter()
        .filter(|(t, _)| t == "全体共通" || t == "一覧")
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(contexts.len(), 3);
    assert!(
        contexts
            .iter()
            .all(|r| (r.left() - contexts[0].left()).abs() < 1.0)
    );
    let names: Vec<_> = texts
        .iter()
        .filter(|(t, _)| {
            actions
                .iter()
                .any(|&a| t == &crate::keymap::compact_key_action_label(a))
        })
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(names.len(), 3);
    assert!(
        names
            .iter()
            .all(|r| (r.left() - names[0].left()).abs() < 1.0)
    );
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(650.0, 400.0))
        .build_ui_state(
            |ui, s| {
                let cache = s.command_keymap();
                by_input::key_assignments(ui, s, &cache.keymap, &cache.conflicts, chord);
                let r = ui.small_button("×");
                access(&r, "比較用の小さい削除ボタン");
            },
            s,
        );
    h.run();
    use egui_kittest::kittest::Queryable;
    let reference = h.get_by_label("比較用の小さい削除ボタン").rect().size();
    let removes: Vec<_> = h
        .query_all_by_label_contains("のキーを外す:")
        .map(|n| n.rect())
        .collect();
    assert_eq!(removes.len(), 3);
    assert!(
        removes
            .iter()
            .all(|r| r.size() == reference && (r.left() - removes[0].left()).abs() < 1.0)
    );
}

#[test]
fn stage10_ring_overview_pairs_have_identical_painted_top_edges() {
    use egui_kittest::kittest::Queryable;
    let s = snapshots::OperationCustomizeSnapshot::new("ring").into_state();
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(900.0, 900.0))
        .build_ui_state(by_input::draw, s);
    h.run();
    for pair in RingDirection::all().chunks(2) {
        let rects: Vec<_> = pair
            .iter()
            .map(|d| {
                h.get_by_label(&format!(
                    "リング全体から選ぶ: 一覧・画像・動画 / {}",
                    d.label()
                ))
                .rect()
            })
            .collect();
        assert!((rects[0].top() - rects[1].top()).abs() < 0.5);
        assert!((rects[0].height() - rects[1].height()).abs() < 0.5);
    }
}

#[test]
fn menu_names_and_legacy_favorite_name_find_current_command_rows() {
    use egui_kittest::kittest::Queryable;
    for (action, alias, screen) in [
        (
            KeyAction::GridOpenFolderInExplorer,
            "フォルダを開く",
            Screen::Grid,
        ),
        (
            KeyAction::FsOpenFolderInExplorer,
            "フォルダを開く",
            Screen::Image,
        ),
        (
            KeyAction::GridCopyFileName,
            "ページ名をコピー",
            Screen::Grid,
        ),
        (KeyAction::FsCopyFileName, "ページ名をコピー", Screen::Image),
        (
            KeyAction::GridCopyPath,
            "代表画像のパスをコピー",
            Screen::Grid,
        ),
        (
            KeyAction::GridOpenFavoritePicker,
            "お気に入り巡回",
            Screen::Grid,
        ),
        (
            KeyAction::FsOpenFavoritePicker,
            "お気に入り巡回",
            Screen::Image,
        ),
    ] {
        for view in 0..3 {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            s.operation_view.filters.command_filter = alias.into();
            s.operation_view.filters.candidate_search = alias.into();
            s.operation_view.key_input = "F24".into();
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1400.0, 1000.0))
                .build_ui_state(
                    move |ui, s| match view {
                        0 => by_operation::draw(ui, s),
                        1 => {
                            let _ = candidates::draw_keys(ui, s);
                        }
                        _ => {
                            let _ = candidates::draw(
                                ui,
                                s,
                                screen,
                                &Input::Button(MouseButtonSlot::Back),
                                None,
                                None,
                            );
                        }
                    },
                    s,
                );
            h.run();
            let label = crate::keymap::compact_key_action_label(action);
            let name = match view {
                0 => format!("操作を選ぶ: {} / {}", action.context().description(), label),
                1 => format!("キーに追加: {} / {}", action.context().description(), label),
                _ => {
                    let a = route::canonical(
                        RingActionId::Key(action),
                        screen,
                        route::AssignmentInput::MouseButton,
                    );
                    candidates::assignment_name(
                        screen,
                        false,
                        row_owner::label(
                            &a,
                            route::screen_for_context(route::legacy_context(screen)),
                        ),
                    )
                }
            };
            assert!(
                h.query_all_by_label_contains(&name).next().is_some(),
                "{action:?}, view={view}"
            );
            if alias == "お気に入り巡回" {
                assert_eq!(label, "お気に入りを選ぶ");
                // The query remains in the text box; operation labels and
                // descriptions must not expose the legacy search alias.
                assert!(h.query_all_by_label_contains(alias).next().is_none());
            }
        }
    }
}

#[test]
fn d2_eight_new_actions_have_catalog_candidates_categories_and_one_owner() {
    use egui_kittest::kittest::Queryable;
    for (key, screen, category) in [
        (
            KeyAction::GridOpenFolderInExplorer,
            Screen::Grid,
            "ファイル",
        ),
        (KeyAction::GridJumpToFolder, Screen::Grid, "場所"),
        (KeyAction::GridJumpToBookFolder, Screen::Grid, "場所"),
        (KeyAction::GridCopyEditBundle, Screen::Grid, "編集"),
        (KeyAction::GridPasteEditBundle, Screen::Grid, "編集"),
        (KeyAction::FsOpenFolderInExplorer, Screen::Video, "ファイル"),
        (KeyAction::FsCopyEditBundle, Screen::Image, "編集"),
        (KeyAction::FsPasteEditBundle, Screen::Image, "編集"),
    ] {
        let mut s = state();
        s.assignment_screens = ALL_SCREENS;
        let input = Input::Button(MouseButtonSlot::Back);
        model::write(
            &mut s.settings.ring_shortcuts,
            screen,
            &input,
            Some(RingActionId::Key(key)),
        );
        let rows = build_current(&mut s);
        let owned: Vec<_> = rows
            .iter()
            .filter(|r| {
                r.mouse
                    .iter()
                    .any(|g| g.input == input && g.screens.contains(&screen))
            })
            .collect();
        assert_eq!(owned.len(), 1, "{key:?}");
        assert_eq!(owned[0].target, controls::OperationOverviewTarget::Key(key));
        assert_eq!(owned[0].category, category);
        let action = route::canonical(RingActionId::Key(key), screen, input.kind());
        assert_eq!(candidates::category(&action, screen), category);
        assert_eq!(row_owner::target(&action, screen), owned[0].target);
        s.operation_view.filters.candidate_search = key.description().into();
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1400.0, 1000.0))
            .build_ui_state(
                move |ui, s| {
                    let _ = candidates::draw(
                        ui,
                        s,
                        screen,
                        &Input::Button(MouseButtonSlot::Back),
                        None,
                        None,
                    );
                },
                s,
            );
        h.run();
        // The Explorer image alias has a shorter name; Video uses the new Key ID.
        let name = candidates::assignment_name(
            screen,
            false,
            row_owner::label(
                &action,
                route::screen_for_context(route::legacy_context(screen)),
            ),
        );
        assert_eq!(h.get_all_by_label(&name).count(), 1);
        h.get_by_label(&name);
    }
}

mod arrow_owner_1212_notice_tests {
    use super::*;

    #[test]
    fn arrow_owner_1212_editor_distinguishes_notice_from_conflict() {
        for (action, warning) in [
            (KeyAction::FsRotateCw, false),
            (KeyAction::GridSelectAll, true),
        ] {
            let mut s = state();
            for key in [KeyAction::FsRotateCw, KeyAction::GridSelectAll] {
                s.settings
                    .keymap
                    .set_override_chords(key, vec![Chord::key(KeyName::Right)]);
            }
            let cache = {
                s.refresh_operation_revision();
                s.command_keymap()
            };
            let (message, conflict) =
                controls::command_slot_message(&cache.conflicts, action, "Right").unwrap();
            assert_eq!(conflict, warning);
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let mut color = egui::Color32::TRANSPARENT;
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 1800.0),
                    )),
                    time: Some(0.0),
                    ..Default::default()
                },
                |ui| {
                    color = if warning {
                        ui.visuals().warn_fg_color
                    } else {
                        ui.visuals().text_color()
                    };
                    controls::command_editor_for_action(
                        ui,
                        &mut s,
                        &cache.keymap,
                        &cache.conflicts,
                        action,
                    );
                },
            );
            fn text_colors(shape: &egui::Shape, message: &str, result: &mut Vec<egui::Color32>) {
                match shape {
                    egui::Shape::Text(text) if text.galley.text() == message => {
                        result.extend(text.galley.job.sections.iter().map(|s| {
                            // A plain label stores its painted color as the fallback.
                            if s.format.color == egui::Color32::PLACEHOLDER {
                                text.fallback_color
                            } else {
                                s.format.color
                            }
                        }))
                    }
                    egui::Shape::Vec(shapes) => {
                        for shape in shapes {
                            text_colors(shape, message, result);
                        }
                    }
                    _ => {}
                }
            }
            let mut colors = Vec::new();
            for shape in &out.shapes {
                text_colors(&shape.shape, &message, &mut colors);
            }
            assert!(!colors.is_empty(), "actual inline editor omitted {message}");
            assert!(colors.iter().all(|c| *c == color));
            out.drop_without_applying_deltas();
        }
    }
}

fn state() -> PreferencesState {
    // Assignment fixtures need the real draft, not GPU/addon/device discovery.
    let mut state = PreferencesState::for_commit(
        &Settings::default(),
        #[cfg(windows)]
        &[],
    );
    state
        .operation_view
        .open_families
        .extend(0..crate::keymap::OPERATION_FAMILIES.len());
    state
}

#[test]
fn conflict_wording_and_details_use_screen_terms_without_duplicate_prefixes() {
    use crate::keymap::BindingConflictKind as K;
    for (kind, label) in [
        (K::Hard, "同じ画面で重なり"),
        (K::ActiveOverlap, "同時に使う画面で重なり"),
        (K::TriggerMismatch, "押し方が違う割り当てと重なり"),
        (K::Reserved, "固定のキーと重なり"),
    ] {
        assert_eq!(controls::binding_conflict_kind_label(kind), label);
        assert!(!controls::binding_conflict_kind_help(kind).contains("文脈"));
    }
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    for a in [KeyAction::GridCopyFiles, KeyAction::GridCopyPath] {
        s.settings
            .keymap
            .set_override_chords(a, vec![Chord::key(KeyName::F13)]);
    }
    let cache = {
        s.refresh_operation_revision();
        s.command_keymap()
    };
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(900.0, 300.0))
        .build_ui_state(
            |ui, s| {
                key_status::draw_notices(ui, s, &cache.conflicts, KeyAction::GridCopyFiles);
            },
            s,
        );
    h.run();
    h.get_by_label("F13: 同じ画面で重なり — パスをコピー (一覧)");
}

#[test]
fn keyboard_overlap_summary_keeps_five_operation_rows_and_fixed_peer_name() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    let actions = [
        KeyAction::GridCopyFiles,
        KeyAction::GridCopyPath,
        KeyAction::GridCopyFileName,
        KeyAction::GridCopyImage,
        KeyAction::GridCopyEditedImage,
    ];
    let chord = Chord::key(KeyName::F13);
    for a in actions {
        s.settings.keymap.set_override_chords(a, vec![chord]);
    }
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(650.0, 400.0))
        .build_ui_state(
            |ui, (s, chord): &mut (PreferencesState, Chord)| {
                let cache = {
                    s.refresh_operation_revision();
                    s.command_keymap()
                };
                by_input::key_assignments(ui, s, &cache.keymap, &cache.conflicts, *chord);
            },
            (s, chord),
        );
    h.run();
    h.get_by_label("このキーは 5 個の操作で重なっています");
    assert_eq!(h.query_all_by_label("同じ画面で重なり").count(), 5);
    assert_eq!(h.query_all_by_label_contains("のキーを外す").count(), 5);
    for (kind, remove) in h
        .query_all_by_label("同じ画面で重なり")
        .zip(h.query_all_by_label_contains("のキーを外す"))
    {
        assert!((kind.rect().center().y - remove.rect().center().y).abs() < 1.0);
    }
    for a in actions {
        h.get_by_label(&format!(
            "{} / {}のキーを外す: {}",
            a.context().description(),
            crate::keymap::compact_key_action_label(a),
            chord.display_name()
        ));
    }
    assert_eq!(h.query_all_by_label_contains("重なり:").count(), 0);
    h.get_by_label("一覧 / パスをコピーのキーを外す: F13")
        .click();
    h.run();
    assert!(
        !Keymap::from_settings(&h.state().0.settings.keymap)
            .effective_chords(KeyAction::GridCopyPath)
            .contains(&chord)
    );
    h.get_by_label("このキーは 4 個の操作で重なっています");
    let arrow = Chord::key(KeyName::Left);
    h.state_mut().1 = arrow;
    for a in actions {
        h.state_mut()
            .0
            .settings
            .keymap
            .set_override_chords(a, vec![arrow]);
    }
    h.state_mut()
        .0
        .settings
        .keymap
        .set_override_chords(KeyAction::EraseToolBrush, vec![arrow]);
    h.run();
    let fixed = crate::keymap::ReservedBindingKind::PlainArrowNavigation.label();
    h.get_by_label(&format!("固定のキーと重なり — {}", fixed));
    h.state_mut().0.settings.keymap.overrides.clear();
    h.state_mut().1 = chord;
    h.run();
    assert_eq!(h.query_all_by_label_contains("このキーは").count(), 0);
}

#[test]
fn editor_assignment_guidance_uses_body_font_and_weak_color() {
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let mut s = state();
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::GridCopyFiles,
    ));
    s.operation_view.targets = vec![Screen::Grid];
    let mut font = None;
    let mut weak = None;
    let out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1093.0, 614.0),
            )),
            ..Default::default()
        },
        |ui| {
            font = Some(egui::TextStyle::Body.resolve(ui.style()));
            weak = Some(ui.visuals().weak_text_color());
            by_operation::draw(ui, &mut s);
        },
    );
    let text = out
        .shapes
        .iter()
        .find_map(|s| {
            if let egui::Shape::Text(t) = &s.shape {
                (t.galley.text()
                    == "ほかの操作が入っている入力を選ぶと、何と入れ替わるかを先に示します。")
                    .then_some(t)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(
        &text.galley.job.sections[0].format.font_id,
        font.as_ref().unwrap()
    );
    assert_eq!(text.galley.job.sections[0].format.color, weak.unwrap());
    out.drop_without_applying_deltas();
}

macro_rules! actual_dialog {
    () => {{
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 850.0))
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run_steps(8);
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .operation_view
            .open_families
            .extend(0..crate::keymap::OPERATION_FAMILIES.len());
        h.run_steps(8);
        h
    }};
}

macro_rules! stage5_search {
    ($h:ident,$field:expr,$text:expr) => {{
        $h.get_by_label($field).scroll_to_me();
        $h.run();
        $h.get_by_label($field).click();
        $h.run();
        for pressed in [true, false] {
            $h.event(egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers {
                    ctrl: true,
                    command: true,
                    ..Default::default()
                },
            });
        }
        $h.event(egui::Event::Text(($text).to_string()));
        $h.run();
    }};
}
macro_rules! stage6_strokes {
    ($h:ident,$finish:expr) => {{
        let mut pos = $h.get_by_label("ジェスチャを描く領域").rect().center();
        $h.event(egui::Event::PointerMoved(pos));
        $h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        $h.run_steps(1);
        for delta in [
            egui::vec2(0.0, -40.0),
            egui::vec2(-40.0, 0.0),
            egui::vec2(0.0, 40.0),
            egui::vec2(40.0, 0.0),
            egui::vec2(0.0, -40.0),
        ] {
            pos += delta;
            $h.event(egui::Event::PointerMoved(pos));
            $h.run_steps(1);
        }
        $h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        $h.run();
        if $finish == "更新" {
            $h.get_by_label("更新後は先の行が使われるため働きません");
        }
        $h.get_by_label($finish).click();
        $h.run();
    }};
}
// Reveal controls by the actual wheel route through the nested horizontal
// diagram. No ScrollIntoView is used: the inner area consumes that action.
macro_rules! stage8_wheel_reveal {
    ($h:ident,$label:expr) => {{
        let mut reached = false;
        for _ in 0..32 {
            let viewport = $h
                .ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_viewport")))
                .unwrap();
            let target = $h.get_by_label($label).rect();
            if viewport.contains_rect(target) {
                reached = true;
                break;
            }
            let diagram = $h
                .ctx
                .data(|d| {
                    d.get_temp::<egui::Rect>(egui::Id::unique(
                        "operation_keyboard_diagram_viewport",
                    ))
                })
                .unwrap();
            let visible_diagram = viewport.intersect(diagram);
            let point = if visible_diagram.height() > 8.0 && visible_diagram.width() > 8.0 {
                visible_diagram.center()
            } else {
                viewport.center()
            };
            $h.hover_at(point);
            $h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(
                    0.0,
                    if target.center().y > viewport.center().y {
                        -80.0
                    } else {
                        80.0
                    },
                ),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Default::default(),
            });
            $h.run_steps(8);
            $h.run();
        }
        assert!(reached, "wheel could not reveal {} within 32 steps", $label);
    }};
}
macro_rules! stage5_record {
    ($h:ident,$open:expr) => {{
        $h.get_by_label($open).scroll_to_me();
        $h.run();
        $h.get_by_label($open).click();
        $h.run();
        stage6_strokes!($h, "追加");
    }};
}

#[test]
fn stage3_reason_menu_stays_before_the_virtual_candidates() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    h.get_by_label("入力から決める").click();
    h.run();
    let menu = h.get_by_label("選べない操作と理由");
    assert!(h.ctx.content_rect().contains_rect(menu.rect()));
    menu.click();
    h.run();
    assert!(h.query_all_by_label_contains("キーだけ").next().is_some());
}

#[test]
fn stage3_recording_duplicates_use_the_added_screen_profile() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let pattern = vec![
        D::Up,
        D::Left,
        D::Down,
        D::Right,
        D::Up,
        D::Left,
        D::Down,
        D::Right,
    ];
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.assignment_screens = ALL_SCREENS;
        s.operation_view.input_screen = Some(Screen::Crop);
        s.settings
            .ring_shortcuts
            .screens
            .entry(Screen::Crop.name().into())
            .or_default()
            .gestures
            .push(MouseGestureBinding::new(
                pattern.clone(),
                RingActionId::None,
            ));
        by_input::record(s, None);
        s.operation_edit.recorder_mut().unwrap().pattern = pattern;
    }
    h.run();
    h.get_by_label("同じジェスチャが既にあります: 切り取り: なし");
}

#[test]
fn stage3_actual_recorder_accepts_eight_motions_and_reports_the_ninth() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    h.get_by_label("入力から決める").click();
    h.run();
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_view
        .input_screen = Some(Screen::Image);
    h.get_by_label("ジェスチャを追加").click();
    h.run();
    let mut pos = h.get_by_label("ジェスチャを描く領域").rect().center();
    h.event(egui::Event::PointerMoved(pos));
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    for delta in [
        egui::vec2(0.0, -40.0),
        egui::vec2(-40.0, 0.0),
        egui::vec2(0.0, 40.0),
        egui::vec2(40.0, 0.0),
    ]
    .into_iter()
    .cycle()
    .take(8)
    {
        pos += delta;
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(1);
    }
    pos += egui::vec2(0.0, -40.0);
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    h.get_by_label("最大 8 動作までです");
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .recorder()
            .unwrap()
            .pattern
            .len(),
        8
    );
    h.get_by_label("追加").click();
    h.run();
    let draft = h.state().operation_customize_state.as_ref().unwrap();
    assert!(matches!(&draft.operation_view.input,Input::Gesture(p) if p.len()==8));
    assert!(
        !draft
            .settings
            .ring_shortcuts
            .mouse_gestures_image
            .bindings
            .iter()
            .any(|b| b.pattern.len() == 8)
    );
    let label = candidates::assignment_name(
        Screen::Image,
        false,
        row_owner::label(
            &RingActionId::CopyFiles,
            route::screen_for_context(RingShortcutContext::ImageFullscreen),
        ),
    );
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_view
        .filters
        .candidate_search = row_owner::label(
        &RingActionId::CopyFiles,
        route::screen_for_context(RingShortcutContext::ImageFullscreen),
    )
    .into();
    h.run();
    h.get_by_label(&label).click();
    h.run();
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .mouse_gestures_image
            .bindings
            .iter()
            .any(|b| b.pattern.len() == 8 && b.action == RingActionId::CopyFiles)
    );
}

#[test]
fn fixed_editor_keeps_a_nonnegative_viewport_with_no_assignment_screens() {
    let fixture = snapshots::OperationCustomizeSnapshot::new("closed");
    let mut app = crate::app::setup_app_for_test();
    app.show_operation_customize = true;
    app.operation_customize_state = Some(Box::new(fixture.into_state()));
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    h.run_steps(6);
    let (content, viewport) = h
        .ctx
        .data(|d| d.get_temp::<(f32, f32)>(egui::Id::unique("operation_editor_sample")))
        .unwrap();
    assert!(viewport >= 0.0);
    assert!(content <= viewport + 0.5, "{content} > {viewport}");
}

#[test]
fn stage3_all_scenes_keep_the_real_dialog_width_at_three_sizes() {
    stage3_width_matrix(egui::vec2(1400.0, 900.0), 1.0);
}
#[test]
fn stage3_width_small() {
    stage3_width_matrix(egui::vec2(1093.0, 614.0), 1.0);
}
#[test]
fn stage3_width_200_percent() {
    stage3_width_matrix(egui::vec2(960.0, 540.0), 2.0);
}
fn stage3_width_matrix(size: egui::Vec2, scale: f32) {
    use egui_kittest::kittest::Queryable;
    {
        for scene in [
            "unassigned",
            "closed",
            "many",
            "replace",
            "conflict",
            "behavior",
            "different",
            "back",
            "grouped",
            "ring",
            "gestures",
            "keys",
            "operation_video_dark",
            "input_back_screens_dark",
            "input_gestures_long_dark",
        ] {
            let fixture = snapshots::OperationCustomizeSnapshot::new(scene);
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = true;
            app.operation_customize_state = Some(Box::new(fixture.into_state()));
            let mut h = crate::test_ui::builder()
                .with_context_setup(move |ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    ctx.set_pixels_per_point(scale);
                })
                .with_size(size)
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run_steps(5);
            let rect = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                .unwrap();
            let budget = DIALOG_SIZE.x.min(h.ctx.content_rect().width() - 48.0);
            // Window outer frame includes its explicit egui window margins.
            assert!(
                rect.width() <= budget + 24.0,
                "{scene}: {} > {budget}",
                rect.width()
            );
            assert!(
                h.ctx
                    .content_rect()
                    .contains_rect(h.get_by_label("  OK  ").rect())
            );
        }
    }
}

#[test]
fn stage3_actual_ring_overview_switches_the_selected_direction() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        change_tab(s, OperationCustomizeTab::Input);
        s.operation_view.input = Input::Ring(RingDirection::Up);
        s.operation_view.input_screen = Some(Screen::Video);
    }
    h.run();
    let name = format!(
        "リング全体から選ぶ: {} / {}",
        Screen::Video.label(),
        RingDirection::Down.label()
    );
    h.get_by_label(&name).click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .input,
        Input::Ring(RingDirection::Down)
    );
}

#[test]
fn stage3_long_key_is_available_in_real_five_columns_and_editor() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    let key = "Ctrl+Shift+Alt+PageDown";
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_view.filters.command_filter =
            crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
        s.settings.keymap.set_override_chords(
            KeyAction::GridCopyFiles,
            vec![
                crate::keymap::parse_chord_for_action(KeyAction::GridCopyFiles, key)
                    .unwrap()
                    .unwrap(),
            ],
        );
    }
    h.run();
    let node = h
        .query_all_by_label_contains("操作を選ぶ: 一覧 /")
        .next()
        .unwrap();
    node.click();
    h.run();
    h.query_all_by_label_contains("操作を選ぶ: 一覧 /")
        .next()
        .unwrap()
        .hover();
    h.run_steps(40);
    let tooltip = h
        .query_all_by_label(key)
        .filter(|n| n.accesskit_node().children().next().is_some())
        .collect::<Vec<_>>();
    assert_eq!(
        tooltip.len(),
        1,
        "the hover tooltip must contain the complete long chord"
    );
    // Hover and editor are the complete-value paths when a chip is truncated.
    h.get_by_label("キーを追加").click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .key_edit()
            .inputs[0],
        key
    );
}

#[test]
fn stage2_f_screen_restore_keeps_other_screens_and_edit_common() {
    use egui_kittest::kittest::Queryable;
    for (input, _label) in [
        (Input::Button(MouseButtonSlot::Back), "戻るボタン"),
        (Input::Ring(RingDirection::Up), "リング ↑"),
        (Input::Gesture(vec![D::Up]), "ジェスチャ ↑"),
    ] {
        let mut h = actual_dialog!();
        let (grid, common) = {
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            change_tab(s, OperationCustomizeTab::Input);
            s.operation_view.input = input.clone();
            s.operation_view.input_screen = Some(Screen::Image);
            model::write(
                &mut s.settings.ring_shortcuts,
                Screen::Image,
                &input,
                Some(RingActionId::ImageCopyPath),
            );
            (
                s.settings.ring_shortcuts.mouse_buttons_grid.clone(),
                s.settings.ring_shortcuts.mouse_gestures_edit.clone(),
            )
        };
        h.run();
        let actual_label = if matches!(input, Input::Gesture(_)) {
            format!("ジェスチャ {}", input.label())
        } else {
            input.label()
        };
        let button = format!("画像の{actual_label}を既定に戻す");
        h.get_by_label(&button).scroll_to_me();
        h.run();
        h.get_by_label(&button).click();
        h.run();
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(s.settings.ring_shortcuts.mouse_buttons_grid, grid);
        assert_eq!(s.settings.ring_shortcuts.mouse_gestures_edit, common);
        let defaults = RingShortcutSettings::default();
        assert_eq!(
            model::resolved(
                &s.settings.ring_shortcuts,
                Screen::Image,
                &input,
                s.assignment_screens
            )
            .action,
            model::resolved(&defaults, Screen::Image, &input, s.assignment_screens).action
        );
    }
}

#[test]
fn stage2_g_share_requires_clean_draft_and_closes_parent() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    h.get_by_label("動きの設定").click();
    h.run();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.settings.gamepad_enabled = !s.settings.gamepad_enabled;
    }
    h.run();
    h.get_by_label("共有ファイルの読み書き・比較")
        .scroll_to_me();
    h.run();
    assert!(
        h.get_by_label("共有ファイルの読み書き・比較")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("変更を OK で確定するか、キャンセルしてから開いてください");
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.settings.gamepad_enabled = s.initial_gamepad_enabled;
    }
    h.run();
    h.get_by_label("共有ファイルの読み書き・比較").click();
    h.run();
    assert!(!h.state().show_operation_customize);
    assert!(h.state().operation_customize_state.is_none());
    assert!(h.state().show_settings_restore);
}

#[test]
fn stage2_h_empty_gestures_keep_screen_tools_and_common_entry() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        change_tab(s, OperationCustomizeTab::Input);
        s.assignment_screens = &[];
        for &c in RightDragContext::all() {
            s.settings
                .ring_shortcuts
                .mouse_gesture_profile_mut(c)
                .bindings
                .clear();
        }
    }
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .click();
    h.run();
    h.get_by_label("この画面のジェスチャを既定に戻す")
        .scroll_to_me();
    h.run();
    h.get_by_label("この画面のジェスチャを既定に戻す").click();
    h.run();
    assert!(
        !h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .mouse_gestures_image
            .bindings
            .is_empty()
    );
    h.get_by_label("入力を選ぶ: 編集画面で共通のジェスチャ")
        .click();
    h.run();
    h.get_by_label("描いて追加").click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .recorder()
            .unwrap()
            .context(),
        Some(RightDragContext::EditMode)
    );
}

#[test]
fn stage2_h_key_candidate_filter_and_clear_use_actual_controls() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        change_tab(s, OperationCustomizeTab::Input);
        s.operation_view.input = Input::Keyboard;
        s.operation_view.key_input = "F24".into();
        s.operation_view.filters.candidate_key_search = "NoSuchKey".into();
    }
    h.run();
    assert!(
        h.query_all_by_label_contains("キーに追加:")
            .next()
            .is_none()
    );
    h.get_by_label("候補を今のキーで検索");
    h.get_by_label("候補の検索をクリア").click();
    h.run();
    assert!(
        h.query_all_by_label_contains("キーに追加:")
            .next()
            .is_some()
    );
}

#[test]
fn stage2_i_unavailable_saved_assignment_can_be_removed() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.settings.ring_shortcuts.mouse_buttons_video.back = RingActionId::CopyFiles;
        let t = row_owner::target(&RingActionId::CopyFiles, Screen::Video);
        s.operation_view.selected = Some(t.clone());
        s.operation_view.filters.filter_screen = Some(Screen::Video);
        by_operation::select_targets(s, &t);
    }
    h.run();
    let name = "戻るボタンの割り当てを外す: 動画・音声";
    h.get_by_label(name).scroll_to_me();
    h.run();
    h.get_by_label(name).click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .mouse_buttons_video
            .back,
        RingActionId::None
    );
}

#[test]
fn stage2_j_screen_script_links_to_the_common_owner() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_view.filters.command_filter =
            crate::keymap::compact_key_action_label(KeyAction::GridScriptSlot1);
        s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
            KeyAction::GridScriptSlot1,
        ));
    }
    h.run();
    h.get_by_label("キーを追加").click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .key_action(),
        Some(KeyAction::GridScriptSlot1)
    );
    let name = format!(
        "全体共通の『{}』を開く",
        crate::keymap::compact_key_action_label(KeyAction::ScriptSlot1)
    );
    h.get_all_by_label(&name).next().unwrap().scroll_to_me();
    h.run();
    h.get_all_by_label(&name).next().unwrap().click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .selected,
        Some(controls::OperationOverviewTarget::Key(
            KeyAction::ScriptSlot1
        ))
    );
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .key_action(),
        Some(KeyAction::ScriptSlot1)
    );
}

#[test]
fn stage2_k_gesture_identity_survives_reorder_and_count_changes() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        change_tab(s, OperationCustomizeTab::Input);
        s.operation_view.input = Input::EditCommonProfiles;
        s.settings.ring_shortcuts.mouse_gestures_edit.bindings = vec![
            MouseGestureBinding::new(vec![D::Up], RingActionId::CopyFiles),
            MouseGestureBinding::new(vec![D::Down], RingActionId::ImageCopyPath),
        ];
    }
    h.run();
    let before = {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_gestures("legacy:EditMode".into(), |r| {
            r.mouse_gestures_edit.bindings.clone()
        })
        .1
    };
    h.get_all_by_label("下へ").next().unwrap().click();
    h.run();
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    let after = s
        .operation_gestures("legacy:EditMode".into(), |r| {
            r.mouse_gestures_edit.bindings.clone()
        })
        .1;
    assert_eq!(before[0], after[1]);
    assert_eq!(before[1], after[0]);
}

#[test]
fn stage2_l_unchanged_actual_frames_rebuild_nothing() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
            KeyAction::GridCopyFiles,
        ));
    }
    h.run();
    h.get_by_label("キーを追加").click();
    h.run_steps(3);
    let before = h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .operation_view
        .cache
        .rebuilds;
    h.run_steps(4);
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .cache
            .rebuilds,
        before
    );
    h.get_by_label("入力から決める").click();
    h.run_steps(3);
    let before = h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .operation_view
        .cache
        .rebuilds;
    h.run_steps(4);
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .cache
            .rebuilds,
        before
    );
}

#[test]
fn stage9_idle_dialog_requests_no_repaint_at_normal_and_smallest_sizes() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1400.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(546.5, 307.0), 2.0),
    ] {
        // Every painted scene, then the editor whose height changes with its content.
        for (scene, open_keys) in [
            ("unassigned", false),
            ("closed", false),
            ("many", false),
            ("many", true),
            ("replace", false),
            ("conflict", false),
            ("operation_video_dark", false),
            ("input_back_screens_dark", false),
            ("input_gestures_long_dark", false),
            ("behavior", false),
            ("back", false),
            ("different", false),
            ("grouped", false),
            ("ring", false),
            ("gestures", false),
            ("keys", false),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = true;
            app.operation_customize_state = Some(Box::new(
                snapshots::OperationCustomizeSnapshot::new(scene).into_state(),
            ));
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .with_pixels_per_point(scale)
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run();
            if open_keys {
                open_selected_key_edit(h.state_mut().operation_customize_state.as_mut().unwrap());
                h.run();
            }
            for frame in 0..4 {
                h.run_steps(1);
                assert!(
                    !h.ctx.has_requested_repaint(),
                    "{scene} (keys open: {open_keys}) at {size:?} x{scale} still repaints on idle frame {frame}: {:?}",
                    h.ctx.repaint_causes()
                );
            }
            h.get_by_label("  OK  ");
        }
    }
}

#[test]
fn stage2_i_screen_and_input_filters_use_the_same_assignment() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let name = crate::keymap::compact_key_action_label(KeyAction::ScriptSlot1);
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.settings.ring_shortcuts.mouse_buttons_image.back = RingActionId::ScriptSlot1;
        s.settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::None;
        s.operation_view.filters.filter_screen = Some(Screen::Grid);
        s.operation_view.filters.input_filter = 2;
        s.operation_view.filters.command_filter = name.clone();
    }
    h.run();
    assert!(
        h.query_all_by_label_contains(&format!("操作を選ぶ: 全体共通 / {name}"))
            .next()
            .is_none()
    );
    h.get_by_label("クリア").click();
    h.run();
    assert!(
        h.query_all_by_label_contains("操作を選ぶ:")
            .next()
            .is_some()
    );
}

#[test]
fn stage2_m_add_shape_menu_keeps_recording_first_and_reachable() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        let t = controls::OperationOverviewTarget::Key(KeyAction::FsCopyFiles);
        s.operation_view.selected = Some(t.clone());
        by_operation::select_targets(s, &t);
    }
    h.run();
    h.get_by_label("形を追加").scroll_to_me();
    h.run();
    h.get_by_label("形を追加").click();
    h.run();
    let button = h.get_by_label("描いて追加…");
    assert!(h.ctx.content_rect().contains_rect(button.rect()));
    button.click();
    h.run();
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .recorder()
            .is_some()
    );
}

#[test]
fn stage1_actual_key_editor_close_apply_and_restore_end_the_owner() {
    use egui_kittest::kittest::Queryable;
    for finish in [
        "変更せずに閉じる",
        "キーの変更を適用",
        "この操作のキーを既定に戻す",
    ] {
        let mut h = actual_dialog!();
        let action = KeyAction::GridCopyFiles;
        {
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            s.settings.keymap.set_override_chords(
                action,
                vec![crate::keymap::Chord::key(crate::keymap::KeyName::F13)],
            );
            s.operation_view.filters.command_filter =
                crate::keymap::compact_key_action_label(action);
        }
        h.run();
        h.get_by_label(&format!(
            "操作を選ぶ: 一覧 / {}",
            crate::keymap::compact_key_action_label(action)
        ))
        .click();
        h.run();
        h.get_by_label("キーを追加").click();
        h.run();
        let before = h
            .state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .keymap
            .clone();
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .key_edit_mut()
            .inputs = ["F24".into(), "".into(), "".into()];
        h.get_by_label(finish).scroll_to_me();
        h.run();
        h.get_by_label(finish).click();
        h.run();
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert!(matches!(s.operation_edit, OperationEdit::Idle), "{finish}");
        if finish == "変更せずに閉じる" {
            assert_eq!(s.settings.keymap, before);
        }
        if finish == "キーの変更を適用" {
            assert_eq!(
                crate::keymap::Keymap::from_settings(&s.settings.keymap).chord_labels(action),
                vec!["F24"]
            );
        }
        if finish == "この操作のキーを既定に戻す" {
            assert!(s.settings.keymap.override_chord_labels(action).is_none());
        }
    }
}

#[test]
fn stage1_actual_input_replacement_capture_keeps_the_slot_and_stops_on_text_focus() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let action = KeyAction::GridCopyFiles;
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        change_tab(s, OperationCustomizeTab::Input);
        s.operation_view.input = Input::Keyboard;
        s.operation_view.key_input = "F24".into();
        s.operation_view.filters.candidate_search = crate::keymap::compact_key_action_label(action);
        s.settings.keymap.set_override_chords(
            action,
            [
                crate::keymap::KeyName::F13,
                crate::keymap::KeyName::F14,
                crate::keymap::KeyName::F15,
            ]
            .into_iter()
            .map(crate::keymap::Chord::key)
            .collect(),
        );
    }
    h.run();
    h.get_by_label(&format!(
        "キーに追加: 一覧 / {} / 置き換えが必要",
        crate::keymap::compact_key_action_label(action)
    ))
    .click();
    h.run();
    h.get_all_by_label("押して入力")
        .nth(1)
        .unwrap()
        .scroll_to_me();
    h.run();
    h.get_all_by_label("押して入力").nth(1).unwrap().click();
    h.run();
    h.event(egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.key_edit().inputs, ["F13", "A", "F15"]);
    assert_eq!(s.operation_view.key_input, "F24");
    h.get_all_by_label("押して入力").nth(1).unwrap().click();
    h.run();
    h.get_by_label("キーに追加する操作を検索").scroll_to_me();
    h.run();
    h.get_by_label("キーに追加する操作を検索").click();
    h.run();
    assert!(
        !h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .capturing()
    );
}

#[test]
fn stage1_actual_registered_gesture_candidates_do_not_use_grouped_permission() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    let pattern = vec![MouseGestureDirection::Up];
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.settings.ring_shortcuts.mouse_gestures_image.bindings = vec![MouseGestureBinding::new(
            pattern.clone(),
            RingActionId::CopyFiles,
        )];
    }
    h.get_by_label("入力から決める").click();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .scroll_to_me();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .click();
    h.run();
    h.get_by_label("操作を選ぶ").scroll_to_me();
    h.run();
    enabled_gesture_button!(h, "操作を選ぶ").click();
    h.run();
    stage5_search!(h, "割り当て候補を検索", "ミュート");
    let action = RingActionId::Key(KeyAction::VideoMute);
    let name = candidates::assignment_name(
        Screen::Image,
        false,
        row_owner::label(
            &action,
            route::screen_for_context(RingShortcutContext::ImageFullscreen),
        ),
    );
    assert_eq!(h.get_all_by_label(&name).count(), 1);
    assert!(
        h.query_by_label(&candidates::assignment_name(
            Screen::Image,
            false,
            "ミュート"
        ))
        .is_none()
    );
    assert!(h.get_by_label(&name).accesskit_node().is_disabled());
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    // Exercise the same boundary again even if a stale candidate was retained.
    model::write_candidate(
        &mut s.settings.ring_shortcuts,
        model::CandidateTarget::Screen(Screen::Image),
        &Input::Gesture(pattern),
        Some(action),
        s.assignment_screens,
    );
    assert_eq!(
        s.settings.ring_shortcuts.mouse_gestures_image.bindings[0].action,
        RingActionId::CopyFiles
    );
}

#[test]
fn stage1_actual_gesture_cross_removes_one_row_after_showing_its_successor() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let pattern = vec![MouseGestureDirection::Up];
    let successor = MouseGestureBinding::new(pattern.clone(), RingActionId::ImageCopyPath);
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_view.filters.command_filter =
            crate::keymap::compact_key_action_label(KeyAction::FsCopyFiles);
        s.settings.ring_shortcuts.mouse_gestures_image.bindings = vec![
            MouseGestureBinding::new(pattern.clone(), RingActionId::CopyFiles),
            successor.clone(),
        ];
        s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
            KeyAction::FsCopyFiles,
        ));
        s.operation_view.targets = vec![Screen::Image];
    }
    h.run();
    let name = format!(
        "画像のジェスチャ1を外す: {}",
        format_mouse_gesture_pattern(&pattern)
    );
    h.get_by_label(&name).scroll_to_me();
    h.run();
    h.get_by_label(&name).click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .mouse_gestures_image
            .bindings
            .len(),
        2
    );
    h.get_by_label(&format!(
        "この形では次から〈{}〉が働きます",
        row_owner::label(
            &RingActionId::ImageCopyPath,
            route::screen_for_context(RingShortcutContext::ImageFullscreen)
        )
    ));
    h.get_by_label("入れ替える").click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .mouse_gestures_image
            .bindings,
        vec![successor]
    );
}

#[test]
fn stage1_actual_restore_key_refuses_a_fourth_binding_and_names_the_action() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let action = KeyAction::GridCopyFiles;
    let before = {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        change_tab(s, OperationCustomizeTab::Input);
        s.operation_view.input = Input::Keyboard;
        s.operation_view.key_input = "Ctrl+C".into();
        s.settings.keymap.set_override_chords(
            action,
            [
                crate::keymap::KeyName::F13,
                crate::keymap::KeyName::F14,
                crate::keymap::KeyName::F15,
            ]
            .into_iter()
            .map(crate::keymap::Chord::key)
            .collect(),
        );
        s.settings.keymap.override_chord_labels(action).unwrap()
    };
    h.run();
    h.get_by_label("このキーをすべての画面で既定に戻す").click();
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(
        s.settings.keymap.override_chord_labels(action),
        Some(before)
    );
    assert!(
        s.command_edit_error
            .as_ref()
            .unwrap()
            .contains(&crate::keymap::compact_key_action_label(action))
    );
}

#[test]
fn stage1_actual_modifier_hold_has_no_diagram_addition() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_view.filters.command_filter =
            crate::keymap::compact_key_action_label(KeyAction::FsLoupeHold);
        s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
            KeyAction::FsLoupeHold,
        ));
    }
    h.run();
    h.get_by_label("キーを追加").click();
    h.run();
    h.get_by_label("長押しに使う修飾キー:");
    assert!(h.query_by_label("選んだキーを追加").is_none());
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    let before = s.settings.keymap.clone();
    assert!(
        model::write_keys(
            &mut s.settings.keymap,
            KeyAction::FsLoupeHold,
            vec![crate::keymap::Chord::key(crate::keymap::KeyName::A)]
        )
        .is_err()
    );
    assert_eq!(s.settings.keymap, before);
}

#[test]
fn section1202_actual_gesture_recorder_reopens_above_parent_and_receives_close() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    h.get_by_label("入力から決める").click();
    h.run();
    let parent = egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("operation_customize_dialog_v2"),
    );
    let child = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("operation_gesture_recorder"),
    );
    for _ in 0..2 {
        let before = h
            .state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .input
            .clone();
        let pos = h.get_by_label("ジェスチャを追加").rect().center();
        h.event(egui::Event::PointerMoved(pos));
        h.input_mut()
            .events
            .extend([true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }));
        h.run_steps(1);
        let layers: Vec<_> = h.ctx.memory(|m| m.layer_ids().collect());
        assert!(
            layers.iter().position(|l| *l == child).unwrap()
                > layers.iter().position(|l| *l == parent).unwrap()
        );
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .input,
            before
        );
        h.run_steps(3);
        // Parent input stays disabled while the resizable child owns the session.
        assert!(h.get_by_label("動きの設定").accesskit_node().is_disabled());
        h.get_all_by_label("Close window")
            .find(|node| {
                let id = unsafe {
                    egui::Id::from_high_entropy_bits(
                        (u128::from(node.accesskit_node().id()) >> 64) as u64,
                    )
                };
                h.ctx.read_response(id).is_some_and(|r| r.layer_id == child)
            })
            .unwrap()
            .click();
        h.run_steps(3);
        assert!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_edit
                .recorder()
                .is_none()
        );
        h.ctx.move_to_top(parent);
        h.run_steps(1);
    }
}

#[test]
fn current_rows_keep_lazy_tooltips_and_accessible_full_descriptions() {
    use egui_kittest::kittest::{NodeT, Queryable};
    controls::COMMAND_ROW_TOOLTIP_BUILDS.with(|c| c.set(0));
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let mut s = state();
    ctx.run_ui(Default::default(), |ui| by_operation::draw(ui, &mut s))
        .drop_without_applying_deltas();
    assert_eq!(controls::COMMAND_ROW_TOOLTIP_BUILDS.with(|c| c.get()), 0);
    let mut h = actual_dialog!();
    let mut count = 0;
    for node in h.query_all_by_label_contains("操作を選ぶ:") {
        let label = node.accesskit_node().label().unwrap();
        let action = KeyAction::all()
            .iter()
            .copied()
            .find(|a| {
                label
                    == format!(
                        "操作を選ぶ: {} / {}",
                        a.context().description(),
                        crate::keymap::compact_key_action_label(*a)
                    )
            })
            .unwrap();
        let description = node.accesskit_node().description().unwrap();
        assert!(description.contains(controls::key_action_detail_label(action)));
        let s = h.state().operation_customize_state.as_ref().unwrap();
        let map = Keymap::from_settings(&s.settings.keymap);
        let keys = map.chord_labels(action).join(" / ");
        if !keys.is_empty() {
            assert!(description.contains(&format!("キー: {keys}")));
        }
        assert!(!description.contains("マウス:  /"));
        assert!(!description.ends_with("マウス: "));
        assert!(!description.ends_with("ジェスチャ: "));
        assert!(!description.ends_with("リング: "));
        count += 1;
    }
    assert!(count > 0);
    assert!(controls::COMMAND_ROW_TOOLTIP_BUILDS.with(|c| c.get()) > 0);
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_view.filters.command_filter =
            crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
        s.settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::CopyFiles;
        s.settings.ring_shortcuts.mouse_gestures_grid.bindings = vec![MouseGestureBinding::new(
            vec![D::Up],
            RingActionId::CopyFiles,
        )];
        s.settings.ring_shortcuts.grid.slots[0] = RingActionId::CopyFiles;
    }
    h.run();
    let row = format!(
        "操作を選ぶ: 一覧 / {}",
        crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles)
    );
    let node = h.get_by_label(&row);
    let description = node.accesskit_node().description().unwrap();
    assert!(description.contains(controls::key_action_detail_label(KeyAction::GridCopyFiles)));
    for name in ["キー: ", "マウス: ", "ジェスチャ: ", "リング: "] {
        assert!(description.contains(name), "{description}");
    }
}

#[test]
fn current_key_chips_keep_all_five_long_chords_on_one_line() {
    let values: Vec<String> = [
        "Ctrl+Alt+NumpadSubtract",
        "Ctrl+Alt+-",
        "Ctrl+Shift+PageUp",
        "Alt+Home",
        "Ctrl+Shift+F24",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1093.0, 300.0),
            )),
            ..Default::default()
        },
        |ui| {
            table_row(
                ui,
                "long_chords",
                "long_chords",
                false,
                false,
                &[Cell::new("", 1.0).kind(CellKind::WarningKeys(&values, &[]))],
            );
        },
    );
    let mut y = None;
    for value in values {
        let t = out
            .shapes
            .iter()
            .find_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    (t.galley.text() == value).then_some(t)
                } else {
                    None
                }
            })
            .unwrap();
        assert!(!t.galley.elided);
        assert_eq!(t.galley.rows.len(), 1);
        let font = t.galley.job.sections[0].format.font_id.clone();
        let color = t.galley.job.sections[0].format.color;
        let expected = ctx.fonts_mut(|f| f.layout_no_wrap(value, font, color).size());
        assert_eq!(t.galley.size(), expected);
        if let Some(y) = y {
            assert_eq!(t.pos.y, y);
        } else {
            y = Some(t.pos.y);
        }
    }
    out.drop_without_applying_deltas();
}

#[test]
fn conflict_chip_text_and_frame_use_theme_warning_without_losing_selection_text() {
    for theme in [
        crate::os_theme::ResolvedTheme::Light,
        crate::os_theme::ResolvedTheme::Dark,
    ] {
        for selected in [false, true] {
            let ctx = egui::Context::default();
            crate::os_theme::apply_resolved(&ctx, theme);
            let keys = vec!["F13".to_owned()];
            let mut warn = egui::Color32::TRANSPARENT;
            let mut text = warn;
            let out = ctx.run_ui(Default::default(), |ui| {
                warn = ui.visuals().warn_fg_color;
                text = if selected {
                    ui.visuals().selection.stroke.color
                } else {
                    warn
                };
                table_row(
                    ui,
                    "warning",
                    "warning",
                    selected,
                    false,
                    &[Cell::new("", 1.0).kind(CellKind::WarningKeys(&keys, &keys))],
                );
            });
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.stroke.color==warn && r.stroke.width>0.0)));
            let t = out
                .shapes
                .iter()
                .find_map(|s| {
                    if let egui::Shape::Text(t) = &s.shape {
                        (t.galley.text() == "F13").then_some(t)
                    } else {
                        None
                    }
                })
                .unwrap();
            assert_eq!(t.galley.job.sections[0].format.color, text);
            out.drop_without_applying_deltas();
        }
    }
}

#[test]
fn real_dialog_conflict_banner_filter_and_peer_navigation() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    assert_eq!(
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .command_keymap()
            .conflicts
            .len(),
        0
    );
    assert_eq!(h.query_all_by_label_contains("キーの重なりが").count(), 0);
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        for action in [KeyAction::GridCopyFiles, KeyAction::GridCopyPath] {
            s.settings
                .keymap
                .set_override_chords(action, vec![Chord::key(KeyName::F13)]);
        }
        s.operation_view.filters.command_filter = "見つからない検索".into();
        s.operation_view.filters.command_key_filter = "F24".into();
        s.operation_view.filters.category = "補正".into();
    }
    h.run();
    h.get_by_label("重なりだけ表示");
    h.get_by_label("重なりだけ表示").click();
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.operation_view.filters.input_filter, 5);
    assert!(s.operation_view.filters.command_filter.is_empty());
    assert!(s.operation_view.filters.command_key_filter.is_empty());
    assert!(s.operation_view.filters.category.is_empty());
    assert!(s.operation_view.filters.filter_screen.is_none());
    let name = format!(
        "操作を選ぶ: 一覧 / {}",
        crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles)
    );
    h.get_by_label_contains(&name).click();
    h.run();
    h.get_by_label("画面で絞り込む").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "一覧")
        .click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .filters
            .filter_screen,
        Some(Screen::Grid)
    );
    let peer = format!(
        "相手を開く: {}",
        controls::contextual_key_action_label(KeyAction::GridCopyPath)
    );
    h.get_by_label(&peer).scroll_to_me();
    h.run();
    h.get_by_label(&peer).click();
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(
        s.operation_view.selected,
        Some(controls::OperationOverviewTarget::Key(
            KeyAction::GridCopyPath
        ))
    );
    assert_eq!(s.operation_view.filters.input_filter, 0);
    assert_eq!(s.operation_edit.key_action(), Some(KeyAction::GridCopyPath));
    let prefix = format!(
        "操作を選ぶ: 一覧 / {}",
        crate::keymap::compact_key_action_label(KeyAction::GridCopyPath)
    );
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label_contains(&prefix).rect())
    );
}

#[test]
fn real_dialog_raw_overrides_filter_and_default_button() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.settings.keymap.overrides = vec![
            crate::keymap::KeyBindingOverride {
                action: KeyAction::GridCopyFiles.ini_name().into(),
                chords: vec![],
            },
            crate::keymap::KeyBindingOverride {
                action: KeyAction::GridCopyPath.ini_name().into(),
                chords: vec!["invalid chord".into()],
            },
        ];
    }
    h.run();
    h.get_by_label("入力の種類で絞り込む").click();
    h.run();
    h.get_by_label("キーを変更済み").click();
    h.run();
    assert_eq!(
        controls::raw_overridden_actions(
            &h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .keymap
        )
        .len(),
        2
    );
    for action in [KeyAction::GridCopyFiles, KeyAction::GridCopyPath] {
        let prefix = format!(
            "操作を選ぶ: 一覧 / {}",
            crate::keymap::compact_key_action_label(action)
        );
        h.get_by_label_contains(&prefix).click();
        h.run();
        h.get_by_label_contains(&prefix).hover();
        h.run_steps(4);
        h.get_by_label("キーを既定から変更しています");
        assert!(
            !h.get_by_label("この操作のキーを既定に戻す")
                .accesskit_node()
                .is_disabled()
        );
        h.get_by_label("この操作のキーを既定に戻す").click();
        h.run();
        assert!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .keymap
                .override_chord_labels(action)
                .is_none()
        );
        assert!(
            h.get_by_label("この操作のキーを既定に戻す")
                .accesskit_node()
                .is_disabled()
        );
    }
}

#[test]
fn real_dialog_key_candidates_report_assigned_replace_and_free() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let chord = Chord::key(KeyName::F13);
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_tab = OperationCustomizeTab::Input;
        s.operation_view.input = Input::Keyboard;
        s.operation_view.key_input = chord.display_name();
        s.operation_view.filters.candidate_context = Some(crate::keymap::KeyContext::Grid);
        s.operation_view.filters.command_assignment_filter = CommandAssignmentFilter::Assigned;
        s.operation_view.filters.command_filter = "候補に影響しない検索".into();
        s.operation_view.filters.command_key_filter = "F24".into();
        s.settings.keymap.set_override_chords(
            KeyAction::GridCopyFiles,
            vec![chord, Chord::key(KeyName::F14), Chord::key(KeyName::F15)],
        );
        s.settings.keymap.set_override_chords(
            KeyAction::GridCopyPath,
            vec![
                Chord::key(KeyName::F14),
                Chord::key(KeyName::F15),
                Chord::key(KeyName::F16),
            ],
        );
        s.settings
            .keymap
            .set_override_chords(KeyAction::GridToggleStackMode, vec![]);
    }
    for (action, status) in [
        (KeyAction::GridCopyFiles, Some("割り当て済み")),
        (KeyAction::GridCopyPath, Some("置き換えが必要")),
        (KeyAction::GridToggleStackMode, None),
    ] {
        {
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            s.operation_view.filters.candidate_search =
                crate::keymap::compact_key_action_label(action);
            close_edit(s);
        }
        h.run();
        let label = format!(
            "キーに追加: 一覧 / {}{}",
            crate::keymap::compact_key_action_label(action),
            status.map(|s| format!(" / {s}")).unwrap_or_default()
        );
        h.get_by_label(&label).scroll_to_me();
        h.run();
        let before = h
            .state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .keymap
            .clone();
        h.get_by_label(&label).click();
        h.run();
        let s = h.state().operation_customize_state.as_ref().unwrap();
        match status {
            Some("割り当て済み") => assert_eq!(s.settings.keymap, before),
            Some(_) => {
                assert_eq!(s.settings.keymap, before);
                assert_eq!(s.operation_edit.key_action(), Some(action));
                assert_eq!(s.key_edit().inputs, ["F14", "F15", "F16"]);
            }
            None => assert!(
                crate::keymap::Keymap::from_settings(&s.settings.keymap)
                    .effective_chords(action)
                    .contains(&chord)
            ),
        }
    }
}

#[test]
fn current_script_slots_select_exact_context_through_real_candidates() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    for slot in 1..=20 {
        let actions: Vec<_> = [
            "ScriptSlot",
            "GridScriptSlot",
            "FsImageScriptSlot",
            "FsVideoScriptSlot",
        ]
        .iter()
        .map(|prefix| KeyAction::parse_ini_name(&format!("{prefix}{slot}")).unwrap())
        .collect();
        for &action in &actions {
            {
                let s = h.state_mut().operation_customize_state.as_mut().unwrap();
                s.operation_tab = OperationCustomizeTab::Input;
                s.operation_view.input = Input::Keyboard;
                s.operation_view.key_input = "F13".into();
                s.operation_view.filters.candidate_context = None;
                s.operation_view.filters.candidate_search =
                    crate::keymap::compact_key_action_label(action);
                s.settings
                    .keymap
                    .overrides
                    .retain(|o| !o.action.contains("ScriptSlot"));
                for &a in &actions {
                    s.settings.keymap.set_override_chords(a, vec![]);
                }
            }
            h.run();
            let name = format!(
                "キーに追加: {} / {}",
                action.context().description(),
                crate::keymap::compact_key_action_label(action)
            );
            h.get_by_label("キーに追加する操作を検索").scroll_to_me();
            h.run();
            let rect = h.get_by_label("キーに追加する操作を検索").rect();
            h.hover_at(egui::pos2(rect.center().x, rect.bottom() + 24.0));
            for _ in 0..20 {
                if h.query_by_label(&name).is_some() {
                    break;
                }
                h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -180.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Default::default(),
                });
                // Wheel input delays tooltips until the pointer is still.
                // Eight simulated frames cover that finite wait; run's budget stays four.
                h.run_steps(8);
                h.run();
            }
            h.get_by_label(&name).scroll_to_me();
            h.run();
            h.get_by_label(&name).click();
            h.run();
            let map = crate::keymap::Keymap::from_settings(
                &h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .keymap,
            );
            for &a in &actions {
                assert_eq!(
                    map.effective_chords(a).contains(&Chord::key(KeyName::F13)),
                    a == action,
                    "slot={slot}: {a:?}, selected={action:?}"
                );
            }
            let tooltip = controls::keyboard_chord_tooltip(&map, Chord::key(KeyName::F13), None);
            assert!(tooltip.contains(&format!(
                "{} / {}",
                action.context().description(),
                action.description()
            )));
        }
    }
}

#[test]
fn current_page_overview_row_keeps_toggle_name_description_and_search_aliases() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    for query in ["ページ一覧の表示切替", "表示切替", "元のページ表示"] {
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .operation_view
            .filters
            .command_filter = query.into();
        h.run();
        let name = format!(
            "操作を選ぶ: {} / ページ一覧の表示切替",
            KeyAction::FsPageOverviewToggle.context().description()
        );
        h.get_by_label(&name).click();
        h.run();
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .selected,
            Some(controls::OperationOverviewTarget::Key(
                KeyAction::FsPageOverviewToggle
            ))
        );
    }
    assert_eq!(
        controls::key_action_detail_label(KeyAction::FsPageOverviewToggle),
        controls::ring_action_detail_label(
            &RingActionId::ImagePageOverview,
            RingShortcutContext::ImageFullscreen
        )
    );
    assert!(
        controls::key_action_detail_label(KeyAction::FsPageOverviewToggle)
            .contains("もう一度実行すると一覧を閉じ")
    );
}

#[test]
fn real_dialog_assigned_checkbox_and_key_search_are_read_only() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.assignment_screens = ALL_SCREENS;
        let patterns = by_input::patterns(s);
        for screen in model::screens(ALL_SCREENS) {
            for input in [
                Input::Button(MouseButtonSlot::Back),
                Input::Button(MouseButtonSlot::Forward),
                Input::Button(MouseButtonSlot::Middle),
            ]
            .into_iter()
            .chain(RingDirection::all().iter().copied().map(Input::Ring))
            .chain(patterns.iter().cloned().map(Input::Gesture))
            {
                model::write(
                    &mut s.settings.ring_shortcuts,
                    screen,
                    &input,
                    Some(RingActionId::None),
                );
            }
        }
        s.settings
            .keymap
            .set_override_chords(KeyAction::GridCopyFiles, vec![]);
        s.settings
            .keymap
            .set_override_chords(KeyAction::GridCopyPath, vec![Chord::key(KeyName::F13)]);
        s.operation_view.filters.filter_screen = Some(Screen::Grid);
        s.operation_view.filters.command_filter =
            crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
    }
    h.run();
    let before = serde_json::to_value(
        &h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings,
    )
    .unwrap();
    let prefix = format!(
        "操作を選ぶ: 一覧 / {}",
        crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles)
    );
    h.get_by_label(&prefix);
    h.get_by_label("割り当てのあるものだけ").click();
    h.run();
    assert!(h.query_by_label(&prefix).is_none());
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_view.filters.command_filter =
            crate::keymap::compact_key_action_label(KeyAction::GridCopyPath);
        s.operation_view.filters.command_key_filter = "F13".into();
    }
    h.run();
    let prefix = format!(
        "操作を選ぶ: 一覧 / {}",
        crate::keymap::compact_key_action_label(KeyAction::GridCopyPath)
    );
    h.get_by_label(&prefix);
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_view
        .filters
        .command_key_filter = "F24".into();
    h.run();
    assert!(h.query_by_label(&prefix).is_none());
    assert_eq!(
        serde_json::to_value(
            &h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
        )
        .unwrap(),
        before
    );
}

#[test]
fn current_input_sources_remain_visible_when_ring_pad_or_gesture_mode_is_disabled() {
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let inputs = [
        Input::Button(MouseButtonSlot::Back),
        Input::Ring(RingDirection::Up),
        Input::Gesture(vec![D::Left, D::Down]),
    ];
    for input in &inputs {
        model::write(
            &mut s.settings.ring_shortcuts,
            Screen::Grid,
            input,
            Some(RingActionId::CopyFiles),
        );
    }
    for gamepad in [false, true] {
        for mode in [
            crate::ring_shortcut::RightDragMode::Disabled,
            crate::ring_shortcut::RightDragMode::RingShortcut,
            crate::ring_shortcut::RightDragMode::MouseGesture,
        ] {
            s.settings.gamepad_enabled = gamepad;
            s.settings
                .ring_shortcuts
                .set_right_drag_mode(RightDragContext::Grid, mode);
            let rows = build_current(&mut s);
            let row = rows
                .iter()
                .find(|r| {
                    r.target == controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles)
                })
                .unwrap();
            for (input, groups) in inputs.iter().zip([&row.mouse, &row.ring, &row.gestures]) {
                assert!(
                    groups
                        .iter()
                        .any(|g| &g.input == input && g.screens.contains(&Screen::Grid))
                );
            }
        }
    }
}

#[test]
fn current_catalog_projects_every_native_key_binding_and_all_input_sources() {
    let started = std::time::Instant::now();
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let initial = build_current(&mut s);
    let mut cases = Vec::new();
    for &action in KeyAction::all().iter().filter(|a| a.is_user_facing()) {
        assert!(
            initial
                .iter()
                .any(|r| r.target == controls::OperationOverviewTarget::Key(action)),
            "{action:?}"
        );
        for (context, native) in crate::ring_shortcut::ring_bindings_for_key_action(action) {
            // The held key cannot be assigned; the toggle owns the shared command.
            let target = if action == KeyAction::FsZoomMode && native == RingActionId::ImageZoomMode
            {
                controls::OperationOverviewTarget::Key(KeyAction::FsZoomModeToggle)
            } else {
                controls::OperationOverviewTarget::Key(action)
            };
            cases.push((target, route::screen_for_context(context), native));
        }
    }
    for &context in RingShortcutContext::all() {
        let screen = route::screen_for_context(context);
        for action in RingActionId::available_for_context(context)
            .into_iter()
            .filter(|a| *a != RingActionId::None && row_owner::key(a, screen).is_none())
        {
            cases.push((
                controls::OperationOverviewTarget::Ring {
                    context,
                    action: action.clone(),
                },
                screen,
                action,
            ));
        }
    }
    // Share a build across every non-overlapping physical slot. Aliases with
    // the same assignment share the slot too, but each logical row is checked.
    type Case = (
        controls::OperationOverviewTarget,
        Screen,
        Input,
        RingActionId,
    );
    let mut batches: Vec<Vec<Case>> = Vec::new();
    for (target, screen, action) in cases {
        for input in [
            Input::Button(MouseButtonSlot::Back),
            Input::Ring(RingDirection::Up),
            Input::Gesture(vec![D::Left, D::Down]),
        ] {
            let action = route::canonical(action.clone(), screen, input.kind());
            if route::assigned_route(&action, screen, input.kind(), ALL_SCREENS)
                .selectable
                .is_err()
            {
                continue;
            }
            let index = batches
                .iter()
                .position(|batch| {
                    batch
                        .iter()
                        .all(|(_, s, i, a)| *s != screen || *i != input || *a == action)
                })
                .unwrap_or(batches.len());
            if index == batches.len() {
                batches.push(Vec::new());
            }
            batches[index].push((target.clone(), screen, input, action));
        }
    }
    let build_count = batches.len();
    let mut slowest = std::time::Duration::ZERO;
    for batch in batches {
        s.settings.ring_shortcuts = RingShortcutSettings::default();
        for (_, screen, input, action) in &batch {
            model::write(
                &mut s.settings.ring_shortcuts,
                *screen,
                input,
                Some(action.clone()),
            );
        }
        let before = s.settings.ring_shortcuts.clone();
        let build_started = std::time::Instant::now();
        let rows = build_current(&mut s);
        slowest = slowest.max(build_started.elapsed());
        for (target, screen, input, _) in batch {
            let row = rows.iter().find(|r| r.target == target).unwrap();
            let groups = match input {
                Input::Button(_) => &row.mouse,
                Input::Ring(_) => &row.ring,
                _ => &row.gestures,
            };
            assert!(
                groups
                    .iter()
                    .any(|g| g.input == input && g.screens.contains(&screen)),
                "{target:?} {screen:?} {input:?}"
            );
        }
        let zoom = rows
            .iter()
            .find(|r| r.target == controls::OperationOverviewTarget::Key(KeyAction::FsZoomMode))
            .unwrap();
        assert!(zoom.mouse.is_empty() && zoom.ring.is_empty() && zoom.gestures.is_empty());
        assert_eq!(s.settings.ring_shortcuts, before);
    }
    eprintln!(
        "catalog: {build_count} builds, max={slowest:?}, total={:?}",
        started.elapsed()
    );
}

#[test]
fn current_native_alias_contracts_keep_contexts_and_shared_descriptions() {
    use crate::ring_shortcut::ring_bindings_for_key_action as bindings;
    use RingShortcutContext::{Grid, ImageFullscreen as Image, VideoFullscreen as Video};
    for (key, context, ring) in [
        (
            KeyAction::GridPhysicalParentFolder,
            Grid,
            RingActionId::GridPhysicalParentFolder,
        ),
        (
            KeyAction::FsPageOverviewToggle,
            Image,
            RingActionId::ImagePageOverview,
        ),
        (
            KeyAction::GridOrganizeFiles,
            Grid,
            RingActionId::GridOrganizeFiles,
        ),
        (
            KeyAction::FsFitModeCycle,
            Image,
            RingActionId::ImageFitModeCycle,
        ),
        (
            KeyAction::GridOpenPreferences,
            Grid,
            RingActionId::OpenPreferences,
        ),
        (
            KeyAction::GridOpenOperationCustomize,
            Grid,
            RingActionId::OpenOperationCustomize,
        ),
        (
            KeyAction::VideoSeekBackSmall,
            Video,
            RingActionId::VideoSeekBackSmall,
        ),
        (
            KeyAction::VideoSeekForwardSmall,
            Video,
            RingActionId::VideoSeekForwardSmall,
        ),
        (
            KeyAction::VideoSeekBackMedium,
            Video,
            RingActionId::VideoSeekBackMedium,
        ),
        (
            KeyAction::VideoSeekForwardMedium,
            Video,
            RingActionId::VideoSeekForwardMedium,
        ),
        (
            KeyAction::VideoSeekBackLarge,
            Video,
            RingActionId::VideoSeekBackLarge,
        ),
        (
            KeyAction::VideoSeekForwardLarge,
            Video,
            RingActionId::VideoSeekForwardLarge,
        ),
        (
            KeyAction::FsSpreadStepPrev,
            Image,
            RingActionId::ImageSpreadStepPrev,
        ),
        (
            KeyAction::FsSpreadStepNext,
            Image,
            RingActionId::ImageSpreadStepNext,
        ),
    ] {
        assert_eq!(bindings(key), vec![(context, ring.clone())]);
        for input in route::AssignmentInput::all() {
            assert!(
                route::assigned_route(
                    &ring,
                    route::screen_for_context(context),
                    input,
                    ALL_SCREENS
                )
                .selectable
                .is_ok()
            );
        }
    }
    for key in [KeyAction::FsZoomIn, KeyAction::FsZoomOut] {
        assert!(bindings(key).is_empty());
    }
    for (grid, image, ring) in [
        (
            KeyAction::GridCopyFiles,
            KeyAction::FsCopyFiles,
            RingActionId::CopyFiles,
        ),
        (
            KeyAction::GridCopyPath,
            KeyAction::FsCopyPath,
            RingActionId::ImageCopyPath,
        ),
        (
            KeyAction::GridCopyFileName,
            KeyAction::FsCopyFileName,
            RingActionId::ImageCopyFileName,
        ),
        (
            KeyAction::GridCopyImage,
            KeyAction::FsCopyImage,
            RingActionId::ImageCopyToClipboard,
        ),
        (
            KeyAction::GridCopyEditedImage,
            KeyAction::FsCopyEditedImage,
            RingActionId::CopyEditedImage,
        ),
    ] {
        for (key, context) in [(grid, Grid), (image, Image)] {
            assert_eq!(bindings(key), vec![(context, ring.clone())]);
            for input in route::AssignmentInput::all() {
                assert!(
                    route::assigned_route(
                        &ring,
                        route::screen_for_context(context),
                        input,
                        ALL_SCREENS
                    )
                    .selectable
                    .is_ok()
                );
            }
        }
    }
    let mut s = state();
    for (script, count) in [(true, 20), (false, 44)] {
        let rings: Vec<_> = RingActionId::available_for_context(Grid)
            .into_iter()
            .filter(|r| {
                if script {
                    r.script_slot_key_action().is_some()
                } else {
                    r.saved_group_key_action().is_some()
                }
            })
            .collect();
        assert_eq!(rings.len(), count);
        for ring in rings {
            let key = if script {
                ring.script_slot_key_action()
            } else {
                ring.saved_group_key_action()
            }
            .unwrap();
            let actual = bindings(key);
            assert_eq!(actual.len(), 3);
            if script {
                assert_eq!(
                    crate::keymap::compact_key_action_label(key),
                    key.description()
                );
            }
            for &context in RingShortcutContext::all() {
                assert!(actual.contains(&(context, ring.clone())));
                assert_eq!(
                    controls::ring_action_detail_label(&ring, context),
                    controls::key_action_detail_label(key)
                );
                if !script {
                    assert_eq!(ring.label_for_context(context), key.description());
                }
            }
        }
    }
    for &context in RingShortcutContext::all() {
        s.settings.ring_shortcuts.profile_mut(context).slots[0] = RingActionId::ScriptSlot1;
        s.settings.ring_shortcuts.profile_mut(context).slots[1] = RingActionId::OpenCollection1;
    }
    let rows = build_current(&mut s);
    for (key, ring) in [
        (KeyAction::ScriptSlot1, RingActionId::ScriptSlot1),
        (
            KeyAction::GridOpenCollection1,
            RingActionId::OpenCollection1,
        ),
    ] {
        let row = rows
            .iter()
            .find(|r| r.target == controls::OperationOverviewTarget::Key(key))
            .unwrap();
        assert_eq!(row.ring.iter().flat_map(|g| &g.screens).count(), 3);
        assert!(!rows.iter().any(|r| matches!(&r.target, controls::OperationOverviewTarget::Ring { action, .. } if *action == ring)));
    }
}

#[test]
fn current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshot() {
    use std::sync::Arc;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let a = build_current(&mut s);
    assert!(Arc::ptr_eq(&a, &build_current(&mut s)));
    let order: Vec<_> = a
        .iter()
        .filter_map(|r| {
            if let controls::OperationOverviewTarget::Key(k) = r.target {
                Some(k)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        order,
        KeyAction::all()
            .iter()
            .copied()
            .filter(|a| a.is_user_facing())
            .collect::<Vec<_>>()
    );
    s.settings
        .keymap
        .set_override_chords(KeyAction::GridCopyFiles, vec![Chord::key(KeyName::F24)]);
    let b = build_current(&mut s);
    assert!(!Arc::ptr_eq(&a, &b));
    assert_eq!(
        b.iter()
            .find(|r| r.target == controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles))
            .unwrap()
            .keys,
        vec!["F24"]
    );
    assert_ne!(
        a.iter()
            .find(|r| r.target == controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles))
            .unwrap()
            .keys,
        vec!["F24"]
    );
    for context in RightDragContext::all() {
        s.settings
            .ring_shortcuts
            .set_right_drag_mode(*context, crate::ring_shortcut::RightDragMode::MouseGesture);
    }
    model::write(
        &mut s.settings.ring_shortcuts,
        Screen::Grid,
        &Input::Button(MouseButtonSlot::Back),
        Some(RingActionId::MinimizeWindow),
    );
    let c = build_current(&mut s);
    assert!(!Arc::ptr_eq(&b, &c));
    s.settings.gamepad_enabled = !s.settings.gamepad_enabled;
    let d = build_current(&mut s);
    assert!(Arc::ptr_eq(&c, &d));
    s.operation_view.filters.command_filter = "コピー".into();
    s.operation_view.filters.command_key_filter = "F24".into();
    s.operation_view.filters.filter_screen = Some(Screen::Grid);
    s.operation_view.filters.command_assignment_filter = CommandAssignmentFilter::Assigned;
    assert!(Arc::ptr_eq(&d, &build_current(&mut s)));
    s.settings.keymap.overrides.clear();
    let reset = build_current(&mut s);
    assert!(!Arc::ptr_eq(&d, &reset));
    let target = controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
    assert_eq!(
        b.iter().find(|r| r.target == target).unwrap().keys,
        vec!["F24"]
    );
    assert_eq!(
        reset.iter().find(|r| r.target == target).unwrap().keys,
        Keymap::default().chord_labels(KeyAction::GridCopyFiles)
    );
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
                let reset = footer(ui, s);
                apply_footer_intent(s, reset);
            },
            s,
        );
    h.run();
    h.get_by_label("ジェスチャ ←↓");
    h.get_by_label("ジェスチャ ←↓ を全部の画面で既定に戻す");
    let s = h.state_mut();
    s.operation_edit.set_proposal(Some(model::Proposal::new(
        &s.settings.ring_shortcuts,
        s.operation_view.input.clone(),
        RingActionId::MinimizeWindow,
        model::PRIMARY,
        ALL_SCREENS,
        true,
    )));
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
        s.operation_view.filters.candidate_search = "最小化".into();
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
            .build_ui_state(|ui, s| by_input::draw(ui, s), s);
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
            |ui| by_input::draw(ui, h.state_mut()),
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
                    row_owner::label(
                        &RingActionId::MinimizeWindow,
                        route::screen_for_context(RingShortcutContext::ImageFullscreen)
                    )
                )]
            ),
            _ => assert_eq!(marked, vec!["今の設定: なし"]),
        }
        out.drop_without_applying_deltas();
        if case == 0 {
            let label = row_owner::label(
                &RingActionId::MinimizeWindow,
                route::screen_for_context(RingShortcutContext::ImageFullscreen),
            );
            h.get_by_label(&format!("まとめて割り当てる: {label}"))
                .click();
            h.run();
            assert!(h.state().operation_edit.proposal().is_some());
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
                s.operation_edit.set_proposal(None);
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
    let p = s.operation_edit.proposal_mut().unwrap();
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
        |ui| {
            confirmation(ui, &mut s);
        },
    );
    let labels: Vec<_> = s
        .operation_edit
        .proposal()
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
    s.operation_view.filters.command_filter =
        crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
    s.operation_edit.set_proposal(Some(model::Proposal::new(
        &s.settings.ring_shortcuts,
        Input::Button(MouseButtonSlot::Back),
        RingActionId::CopyFiles,
        &[Screen::Grid],
        ALL_SCREENS,
        false,
    )));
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
        assert!(s.operation_edit.proposal().is_none());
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
        assert!(s.operation_edit.proposal().is_none());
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
                    .operation_edit
                    .proposal()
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
                    .operation_edit
                    .proposal()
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
                    .operation_edit = OperationEdit::InputCapture
            }
            "gesture" => by_input::record(
                h.state_mut().operation_customize_state.as_mut().unwrap(),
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
                .operation_edit
                .proposal()
                .is_some()
                == (owner == "restore")
        );
        assert_eq!(serde_json::to_value(&h.state().settings).unwrap(), live);
    }
}

#[test]
fn different_screen_values_have_independent_cross_buttons() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::ScriptSlot1,
    ));
    s.operation_view.targets = vec![Screen::Grid, Screen::Image];
    s.settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::ScriptSlot1;
    s.settings.ring_shortcuts.mouse_buttons_image.back = RingActionId::None;
    s.settings.ring_shortcuts.mouse_buttons_image.middle = RingActionId::ScriptSlot1;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, s| by_operation::draw(ui, s), s);
    h.run();
    h.get_by_label("戻るボタンの割り当てを外す: 一覧");
    h.get_by_label("ホイールクリックの割り当てを外す: 画像");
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
        RingActionId::ScriptSlot1
    );
}

#[test]
fn held_operation_keeps_all_input_rows_with_reasons() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::FsZoomMode,
    ));
    s.operation_view.filters.filter_screen = Some(Screen::Image);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, s| by_operation::draw(ui, s), s);
    h.run();
    let reason = route::Unavailable::Hold.message();
    assert_eq!(h.get_all_by_label(&reason).count(), 3);
    assert!(h.query_by_label("ボタンを追加").is_none());
    assert!(h.query_by_label("方向を追加").is_none());
    assert!(h.query_by_label("形を追加").is_none());
}

#[test]
fn tab_buttons_keep_each_view_destination_and_cancel_transient_inputs() {
    use egui_kittest::kittest::{NodeT, Queryable};
    for owner in 0..3 {
        let mut h = actual_dialog!();
        {
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            s.operation_view.filters.filter_screen = Some(Screen::Grid);
            s.operation_view.input_screen = Some(Screen::Video);
            s.operation_view.filters.command_key_filter = "一覧の検索".into();
            s.operation_view.key_input = "入力側のキー".into();
            match owner {
                0 => s.operation_edit = OperationEdit::InputCapture,
                1 => pending_back_assignment(s),
                _ => by_input::record(s, None),
            };
        }
        h.run();
        if owner == 2 {
            assert!(
                h.get_by_label("入力から決める")
                    .accesskit_node()
                    .is_disabled()
            );
            h.get_by_label("閉じる").click();
            h.run();
        }
        h.get_by_label("入力から決める").click();
        h.run();
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(s.operation_view.filters.filter_screen, Some(Screen::Grid));
        assert_eq!(s.operation_view.input_screen, Some(Screen::Video));
        assert_eq!(s.operation_view.filters.command_key_filter, "一覧の検索");
        assert_eq!(s.operation_view.key_input, "入力側のキー");
        assert!(matches!(s.operation_edit, OperationEdit::Idle));
        h.get_by_label("操作から探す").click();
        h.run();
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .filters
                .filter_screen,
            Some(Screen::Grid)
        );
    }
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
        .build_ui_state(|ui, s| by_input::draw(ui, s), s);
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
                    |ui| by_input::draw(ui, s),
                );
                let reset = footer(ui, s);
                apply_footer_intent(s, reset);
            },
            s,
        );
    h.run();
    h.get_by_label("このキーをすべての画面で既定に戻す").click();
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
    s.operation_view.filters.command_filter =
        crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, s| by_operation::draw(ui, s), s);
    h.run();
    let label = format!(
        "一覧のジェスチャ1を外す: {}",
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
fn comboboxes_have_role_specific_spoken_names_without_visible_labels() {
    use egui_kittest::kittest::Queryable;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 1600.0))
        .build_ui_state(
            |ui, (s, mode)| match mode {
                0 => by_operation::draw(ui, s),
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
        (1, &["分類で絞り込む", "キーを割り当てる画面"][..]),
        (2, &["分類で絞り込む"][..]),
        (
            3,
            &["動画・音声の通常ホイール", "シークバーの上のホイール"][..],
        ),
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
    let mut state = state();
    state.assignment_screens = &[];
    let before = serde_json::to_value(&state.settings).unwrap();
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
fn unedited_ok_keeps_saved_operation_values_with_closed_and_released_screens() {
    for screens in [&[][..], route::NEW_ASSIGNMENT_SCREENS] {
        unedited_ok_keeps_saved_operation_values(screens);
    }
}
fn unedited_ok_keeps_saved_operation_values(screens: &'static [Screen]) {
    let mut app = crate::app::setup_app_for_test();
    app.settings.ring_shortcuts=serde_json::from_str(r#"{"mouse_buttons_grid":{"back":"copy_files","forward":"none","middle":"none"},"mouse_gestures_image":{"bindings":[{"pattern":["up","right"],"action":"copy_files"}]}}"#).unwrap();
    app.settings.ring_shortcuts.sanitize_with_screens(screens);
    let before =
        crate::operation_customize_share::OperationCustomizeBundle::from_settings(&app.settings);
    let mut draft = super::super::tests::preferences_state_for_test(&app.settings);
    draft.assignment_screens = screens;
    app.apply_operation_customize_state(Box::new(draft));
    assert_eq!(before.ring_shortcuts, app.settings.ring_shortcuts);
    assert_eq!(before.keymap, app.settings.keymap);
    let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
    let persisted = db.load_into_settings().unwrap();
    assert_eq!(before.ring_shortcuts, persisted.ring_shortcuts);
    assert_eq!(before.keymap, persisted.keymap);
}
#[test]
fn behavior_and_edit_common_controls_remain_reachable_from_real_renderers() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_tab = OperationCustomizeTab::Settings;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1600.0))
        .build_ui_state(
            |ui, s| {
                let blocked = s.operation_edit.recorder().is_some();
                ui.add_enabled_ui(!blocked, |ui| draw(ui, s, true));
                controls::draw_mouse_gesture_recorder_dialog(ui.ctx(), s);
            },
            s,
        );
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
        s.operation_view.input = Input::EditCommonProfiles;
        s.settings.ring_shortcuts.mouse_gestures_edit.bindings = vec![
            MouseGestureBinding::new(p.clone(), RingActionId::CopyFiles),
            MouseGestureBinding::new(p.clone(), RingActionId::None),
        ];
    }
    h.run();
    h.get_by_label("先の行が使われるため働きません");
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
    {
        use egui_kittest::kittest::NodeT;
        assert_eq!(h.get_all_by_label("描き直し").count(), 2);
        assert!(
            h.get_all_by_label("描き直し")
                .all(|n| n.accesskit_node().is_disabled())
        );
    }
    enabled_gesture_button!(h, "上へ").click();
    h.run();
    enabled_gesture_button!(h, "描き直し").click();
    h.run();
    let recorder = h.state().operation_edit.recorder().unwrap();
    assert_eq!(recorder.context(), Some(RightDragContext::EditMode));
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
        2
    );
    h.get_by_label("閉じる").click();
    h.run();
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
    assert!(s.operation_edit.proposal().is_some());
    assert_eq!(serde_json::to_value(&s.settings).unwrap(), before);
    s.operation_edit.set_proposal(None);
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
    s.operation_edit
        .take_proposal()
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
        row_owner::label(
            &RingActionId::Key(KeyAction::GridCopyFiles),
            route::screen_for_context(RingShortcutContext::ImageFullscreen)
        )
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
            .operation_edit
            .proposal()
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
        s.operation_view.filters.category = "本とコレクション".into();
        s.operation_view.filters.filter_screen = Some(Screen::LocalAdjust);
        s.operation_view.filters.input_filter = 3;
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
                Cell::new("", 0.3).kind(CellKind::WarningKeys(&keys, &[])),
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
        s.operation_edit.set_proposal(Some(model::Proposal::new(
            &s.settings.ring_shortcuts,
            Input::Button(MouseButtonSlot::Middle),
            RingActionId::CopyFiles,
            model::PRIMARY,
            ALL_SCREENS,
            true,
        )));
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
            .operation_edit
            .proposal()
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
            .operation_edit
            .proposal()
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
                    .vertical_scroll_offset(if state.0 {
                        (row_step(ui) * 100.0 - ui.spacing().item_spacing.y - 180.0).max(0.0)
                    } else {
                        0.0
                    })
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
        ui.spacing_mut().scroll = operation_scroll_style();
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
    operation_customize::open_selected_key_edit(&mut s);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, s| draw(ui, s, true), s);
    h.run();
    h.state_mut().key_edit_mut().capture = Some(0);
    h.get_by_label("キーを追加").click();
    h.run();
    assert!(!h.state().operation_edit.capturing());
    h.get_by_label("キーを追加").click();
    h.run();
    h.state_mut().key_edit_mut().capture = Some(1);
    let current = format!(
        "操作を選ぶ: 一覧 / {}",
        crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles)
    );
    let viewport = h
        .ctx
        .data(|d| {
            d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::unique("operation_scroll_geometry"))
        })
        .unwrap()
        .0;
    h.query_all_by_label_contains("操作を選ぶ: ")
        .find(|n| {
            use egui_kittest::kittest::NodeT;
            viewport.contains_rect(n.rect())
                && n.accesskit_node().label().as_deref() != Some(current.as_str())
        })
        .expect("another visible operation")
        .click();
    h.run();
    assert!(!h.state().operation_edit.capturing());
    change_tab(h.state_mut(), OperationCustomizeTab::Input);
    h.run();
    h.state_mut().operation_edit = OperationEdit::InputCapture;
    h.get_by_label("入力を選ぶ: 進むボタン").click();
    h.run();
    assert!(!h.state().operation_edit.capturing());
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
                row_owner::label(&change.before, route::screen_for_context(context)),
                row_owner::label(&change.after, route::screen_for_context(context))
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
fn clear_empties_only_the_search_texts() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.filters.command_filter = "コピー".into();
    s.operation_view.filters.command_key_filter = "Ctrl".into();
    s.operation_view.filters.filter_screen = Some(Screen::Grid);
    s.operation_view.filters.category = "ファイル".into();
    s.operation_view.filters.input_filter = 2;
    s.operation_view.filters.command_assignment_filter = CommandAssignmentFilter::Assigned;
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
    assert!(h.state().operation_view.filters.command_filter.is_empty());
    assert!(
        h.state()
            .operation_view
            .filters
            .command_key_filter
            .is_empty()
    );
    assert_eq!(
        h.state().operation_view.filters.filter_screen,
        Some(Screen::Grid)
    );
    assert_eq!(h.state().operation_view.filters.category, "ファイル");
    assert_eq!(h.state().operation_view.filters.input_filter, 2);
    assert!(
        h.state().operation_view.filters.command_assignment_filter
            == CommandAssignmentFilter::Assigned
    );
}

#[test]
fn drawing_each_tab_preserves_settings_and_cancel_closes_without_discard() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    for legacy_ring_enabled in [false, true] {
        let mut settings = Settings::default();
        if legacy_ring_enabled {
            // Exercise legacy inheritance as well as the unconfigured defaults.
            let ring = &mut settings.ring_shortcuts;
            ring.mouse_flick_enabled = true;
            ring.right_drag_grid = None;
            ring.right_drag_image = None;
            ring.right_drag_video = None;
            ring.right_drag_edit = None;
        }
        for tab in [
            OperationCustomizeTab::Commands,
            OperationCustomizeTab::Input,
            OperationCustomizeTab::Settings,
        ] {
            *h.state_mut().settings = settings.clone();
            h.state_mut().operation_customize_state = Some(Box::new(PreferencesState::for_commit(
                &settings,
                #[cfg(windows)]
                &[],
            )));
            h.state_mut().show_operation_customize = true;
            let before = serde_json::to_value(&settings).unwrap();
            h.run();
            h.get_by_label(tab.label()).click();
            h.run();
            let s = h.state().operation_customize_state.as_ref().unwrap();
            assert_eq!(s.operation_tab, tab);
            assert_eq!(
                serde_json::to_value(&s.settings).unwrap(),
                before,
                "{tab:?}"
            );
            assert_eq!(serde_json::to_value(&h.state().settings).unwrap(), before);
            h.get_by_label("キャンセル").click();
            h.run();
            assert!(!h.state().show_operation_customize, "{tab:?}");
            assert!(!h.state().show_operation_customize_discard_confirm);
            assert!(h.state().operation_customize_state.is_none());
            assert_eq!(serde_json::to_value(&h.state().settings).unwrap(), before);
        }
    }
}

#[test]
fn revealing_last_operation_settles_and_keeps_the_last_row_visible() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let name = {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        let rows = build_current(s);
        let row = rows.last().unwrap();
        let context = match &row.target {
            controls::OperationOverviewTarget::Key(k) => k.context().description(),
            controls::OperationOverviewTarget::Ring { .. } => row.place.as_str(),
        };
        let name = format!("操作を選ぶ: {} / {}", context, row.label);
        by_operation::select_targets(s, &row.target);
        s.operation_view.selected = Some(row.target.clone());
        s.operation_view.reveal_selected = true;
        name
    };
    // run() fails if the offset keeps requesting immediate repaints.
    h.run();
    assert!(
        !h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .reveal_selected
    );
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label(&name).rect())
    );
    let (offset, content, viewport) = h
        .ctx
        .data(|d| d.get_temp::<(f32, f32, f32)>(egui::Id::unique("operation_scroll_sample")))
        .unwrap();
    assert!(offset >= 0.0 && offset <= (content - viewport).max(0.0));
    for transition in [0, 1, 2] {
        {
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            match transition {
                0 => s.operation_view.selected = None,
                1 => {
                    let rows = build_current(s);
                    s.operation_view.selected = Some(rows.last().unwrap().target.clone());
                    s.operation_view.reveal_selected = true;
                }
                _ => s.operation_view.filters.command_filter = "コピー".into(),
            }
        }
        h.run(); // The unchanged four-step budget must cover every transition.
        let (offset, content, viewport) = h
            .ctx
            .data(|d| d.get_temp::<(f32, f32, f32)>(egui::Id::unique("operation_scroll_sample")))
            .unwrap();
        assert!(
            offset >= 0.0 && offset <= (content - viewport).max(0.0),
            "transition={transition}: {offset}, {content}, {viewport}"
        );
    }
}

#[test]
fn a_filter_which_hides_the_chosen_operation_closes_its_editor() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    macro_rules! view {
        () => {{
            let s = h.state().operation_customize_state.as_ref().unwrap();
            let rect = h
                .ctx
                .data(|d| {
                    d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::unique(
                        "operation_scroll_geometry",
                    ))
                })
                .unwrap()
                .0;
            (s.operation_view.selected.clone(), rect.width())
        }};
    }
    let (selected, full_width) = view!();
    assert_eq!(selected, None, "nothing is chosen when the dialog opens");
    let target = controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        by_operation::select_targets(s, &target);
        s.operation_view.selected = Some(target.clone());
    }
    h.run();
    let name = crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
    stage5_search!(h, "操作を検索", &name);
    let (selected, few_width) = view!();
    assert_eq!(selected, Some(target), "a visible row stays chosen");
    // Few rows need no bar; the columns must not move when it goes away.
    let (_, content, viewport) = h
        .ctx
        .data(|d| d.get_temp::<(f32, f32, f32)>(egui::Id::unique("operation_scroll_sample")))
        .unwrap();
    assert!(content <= viewport + 0.5, "{content} {viewport}");
    assert!(
        (few_width - full_width).abs() < 0.5,
        "{few_width} {full_width}"
    );
    stage5_search!(h, "操作を検索", "スクリプト");
    assert_eq!(view!().0, None, "a hidden row is no longer being edited");
}

#[test]
fn hidden_selection_consumes_reveal_and_leaves_the_list_scrollable() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        let target = controls::OperationOverviewTarget::Key(KeyAction::GlobalOpenFolder);
        by_operation::select_targets(s, &target);
        s.operation_view.selected = Some(target);
        s.operation_view.filters.command_filter = "スクリプト".into();
        s.operation_view.reveal_selected = true;
    }
    h.run_steps(1);
    assert!(
        !h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .reveal_selected
    );
    h.run();
    assert!(
        h.query_by_label(&format!(
            "操作を選ぶ: {} / {}",
            KeyAction::GlobalOpenFolder.context().description(),
            crate::keymap::compact_key_action_label(KeyAction::GlobalOpenFolder)
        ))
        .is_none()
    );
    let first = h.query_all_by_label_contains("操作を選ぶ:").next().unwrap();
    let first_label = first.accesskit_node().label().unwrap().to_owned();
    let point = first.rect().center();
    h.hover_at(point);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -180.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Default::default(),
    });
    // Wheel input delays tooltips until the pointer is still. This is a
    // finite eight-frame wait, not an increase to run's four-frame budget.
    h.run_steps(8);
    h.run();
    let after = h.query_all_by_label_contains("操作を選ぶ:").next().unwrap();
    assert_ne!(after.accesskit_node().label().unwrap(), first_label);
    assert!(
        !h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .reveal_selected
    );
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .selected,
        Some(controls::OperationOverviewTarget::Key(
            KeyAction::GlobalOpenFolder
        ))
    );
}

#[test]
fn zoom_candidates_keep_all_six_actual_contexts_and_tooltips() {
    use egui_kittest::kittest::Queryable;
    let actions = [
        KeyAction::FsScrubZoomHold,
        KeyAction::EraseScrubZoomHold,
        KeyAction::ConcealScrubZoomHold,
        KeyAction::CropScrubZoomHold,
        KeyAction::TextScrubZoomHold,
        KeyAction::LaScrubZoomHold,
    ];
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 850.0))
        .build_ui_state(
            |ui, s| {
                candidates::draw_keys(ui, s);
            },
            state(),
        );
    for action in actions {
        let s = h.state_mut();
        s.operation_view.filters.candidate_context = Some(action.context());
        s.operation_view.filters.candidate_search = crate::keymap::compact_key_action_label(action);
        s.operation_view.key_input.clear();
        h.run();
        h.get_by_label(&format!(
            "キーに追加: {} / {}",
            action.context().description(),
            crate::keymap::compact_key_action_label(action)
        ));
        let map = Keymap::from_settings(&h.state().settings.keymap);
        let tooltip = controls::keyboard_chord_tooltip(&map, Chord::ctrl(KeyName::Space), None);
        assert!(tooltip.contains(action.context().description()));
        assert!(
            build_current(h.state_mut())
                .iter()
                .any(|r| r.target == controls::OperationOverviewTarget::Key(action))
        );
    }
}

#[test]
fn current_filters_combine_each_context_name_with_case_insensitive_key_text() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    let mut actions = Vec::new();
    for &a in KeyAction::all()
        .iter()
        .filter(|a| a.is_user_facing() && a.trigger() == crate::keymap::KeyTrigger::Press)
    {
        if !actions
            .iter()
            .any(|b: &KeyAction| b.context() == a.context())
        {
            actions.push(a);
        }
    }
    for &a in &actions {
        s.settings.keymap.set_override_chords(
            a,
            vec![Chord::key(KeyName::F11), Chord::key(KeyName::Numpad9)],
        );
    }
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 850.0))
        .build_ui_state(|ui, s| by_operation::draw(ui, s), s);
    for action in actions {
        for text in ["f11", "numpad9", "F12"] {
            let s = h.state_mut();
            s.operation_view.filters.command_filter = action.context().description().into();
            s.operation_view.filters.command_key_filter = text.into();
            s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(action));
            s.operation_view.reveal_selected = true;
            h.run();
            let prefix = format!(
                "操作を選ぶ: {} / {}",
                action.context().description(),
                crate::keymap::compact_key_action_label(action)
            );
            assert_eq!(
                h.query_all_by_label_contains(&prefix).next().is_some(),
                text != "F12"
            );
        }
    }
}

fn persisted_catalog_contract(kind: route::AssignmentInput) {
    for screen in Screen::all() {
        let mut declared = RingActionId::available_for_context(route::legacy_context(screen));
        declared.extend(
            KeyAction::all()
                .iter()
                .copied()
                .filter(|k| k.is_user_facing())
                .map(RingActionId::Key),
        );
        let mut expected = Vec::new();
        for a in declared {
            let a = route::canonical(a, screen, kind);
            if a != RingActionId::None
                && route::assigned_route(&a, screen, kind, ALL_SCREENS)
                    .selectable
                    .is_ok()
                && !expected.contains(&a)
            {
                expected.push(a);
            }
        }
        let actual: Vec<_> = candidates::inventory(screen, kind, ALL_SCREENS)
            .into_iter()
            .filter(|(a, r)| *a != RingActionId::None && r.is_ok())
            .map(|(a, _)| a)
            .collect();
        assert_eq!(actual.len(), expected.len());
        assert!(expected.iter().all(|a| actual.contains(a)));
        let capacity = match kind {
            route::AssignmentInput::MouseButton => 3,
            route::AssignmentInput::Ring => 8,
            route::AssignmentInput::Gesture => expected.len().max(1),
        };
        for batch in expected.chunks(capacity) {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            let mut cases = Vec::new();
            for (i, action) in batch.iter().enumerate() {
                let input = match kind {
                    route::AssignmentInput::MouseButton => Input::Button(
                        [
                            MouseButtonSlot::Back,
                            MouseButtonSlot::Forward,
                            MouseButtonSlot::Middle,
                        ][i],
                    ),
                    route::AssignmentInput::Ring => Input::Ring(RingDirection::all()[i]),
                    route::AssignmentInput::Gesture => {
                        let mut n = i;
                        let mut pattern = vec![D::all()[n % 4]];
                        n /= 4;
                        for _ in 1..8 {
                            let previous = pattern.last().unwrap();
                            let choices: Vec<_> =
                                D::all().iter().copied().filter(|d| d != previous).collect();
                            pattern.push(choices[n % 3]);
                            n /= 3;
                        }
                        Input::Gesture(pattern)
                    }
                };
                model::write(
                    &mut s.settings.ring_shortcuts,
                    screen,
                    &input,
                    Some(action.clone()),
                );
                cases.push((input, action.clone()));
            }
            let json = serde_json::to_string(&s.settings.ring_shortcuts).unwrap();
            s.settings.ring_shortcuts = serde_json::from_str(&json).unwrap();
            s.settings.ring_shortcuts.sanitize_with_screens(ALL_SCREENS);
            let rows = build_current(&mut s);
            for (input, action) in cases {
                let found: Vec<_> = rows
                    .iter()
                    .filter(|r| {
                        let groups = match kind {
                            route::AssignmentInput::MouseButton => &r.mouse,
                            route::AssignmentInput::Ring => &r.ring,
                            route::AssignmentInput::Gesture => &r.gestures,
                        };
                        groups
                            .iter()
                            .any(|g| g.input == input && g.screens.contains(&screen))
                    })
                    .collect();
                assert_eq!(found.len(), 1, "{screen:?}: {action:?}");
                let expected_owner = independent_owner(&action, screen);
                assert_eq!(found[0].target, expected_owner, "{screen:?} {action:?}");
                assert!(row_owner::accepts(
                    &found[0].target,
                    screen,
                    kind,
                    ALL_SCREENS
                ));

                let target = match &found[0].target {
                    controls::OperationOverviewTarget::Key(k) => RingActionId::Key(*k),
                    controls::OperationOverviewTarget::Ring { action, .. } => action.clone(),
                };
                assert!(
                    model::equivalent(&action, screen, &target, screen, kind),
                    "{action:?} != {target:?}"
                );
                assert_eq!(
                    model::resolved(&s.settings.ring_shortcuts, screen, &input, ALL_SCREENS).action,
                    action
                );
            }
        }
    }
}
#[test]
fn every_selectable_screen_action_has_exactly_one_catalog_row() {
    persisted_catalog_contract(route::AssignmentInput::Gesture);
}
#[test]
fn persisted_buttons_have_one_independently_declared_owner() {
    persisted_catalog_contract(route::AssignmentInput::MouseButton);
}
#[test]
fn persisted_ring_has_one_independently_declared_owner() {
    persisted_catalog_contract(route::AssignmentInput::Ring);
}

#[test]
fn shared_collection_and_copy_assignments_have_only_their_semantic_owner() {
    let mut s = state();
    let input = Input::Button(MouseButtonSlot::Back);
    for screen in model::PRIMARY {
        model::write(
            &mut s.settings.ring_shortcuts,
            *screen,
            &input,
            Some(RingActionId::OpenCollection1),
        );
    }
    let rows = build_current(&mut s);
    let owners: Vec<_> = rows
        .iter()
        .filter(|r| r.mouse.iter().any(|g| g.input == input))
        .collect();
    assert_eq!(owners.len(), 1);
    assert_eq!(
        owners[0].target,
        controls::OperationOverviewTarget::Key(KeyAction::GridOpenCollection1)
    );
    assert_eq!(owners[0].mouse[0].screens, model::PRIMARY);
    for screen in model::PRIMARY {
        model::write(
            &mut s.settings.ring_shortcuts,
            *screen,
            &input,
            Some(RingActionId::CopyFiles),
        );
    }
    let rows = build_current(&mut s);
    for screen in model::PRIMARY {
        let owners: Vec<_> = rows
            .iter()
            .filter(|r| {
                r.mouse
                    .iter()
                    .any(|g| g.input == input && g.screens.contains(screen))
            })
            .collect();
        assert_eq!(owners.len(), 1, "{screen:?}");
        assert_eq!(
            owners[0].target,
            match screen {
                Screen::Grid => controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles),
                Screen::Image => controls::OperationOverviewTarget::Key(KeyAction::FsCopyFiles),
                _ => controls::OperationOverviewTarget::Ring {
                    context: RingShortcutContext::VideoFullscreen,
                    action: RingActionId::CopyFiles
                },
            }
        );
    }
}

#[test]
fn operation_scrollbar_drag_keeps_its_position_on_following_frames() {
    let mut h = actual_dialog!();
    let (rect, _) = h
        .ctx
        .data(|d| {
            d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::unique("operation_scroll_geometry"))
        })
        .unwrap();
    let pos = egui::pos2(rect.right() + 13.0, rect.top() + 4.0);
    h.event(egui::Event::PointerMoved(pos));
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    });
    h.run_steps(1);
    let pos = egui::pos2(pos.x, rect.center().y);
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    h.hover_at(egui::Pos2::ZERO);
    h.run();
    let before = h
        .ctx
        .data(|d| d.get_temp::<(f32, f32, f32)>(egui::Id::unique("operation_scroll_sample")))
        .unwrap()
        .0;
    assert!(before > 0.0);
    h.run_steps(2);
    let after = h
        .ctx
        .data(|d| d.get_temp::<(f32, f32, f32)>(egui::Id::unique("operation_scroll_sample")))
        .unwrap()
        .0;
    assert_eq!(after, before);
    let (_, id) = h
        .ctx
        .data(|d| {
            d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::unique("operation_scroll_geometry"))
        })
        .unwrap();
    assert_eq!(
        egui::scroll_area::State::load(&h.ctx, id)
            .unwrap()
            .unclamped_offset()
            .y,
        after
    );
}

#[test]
fn hover808_page_render_refreshes_cache_on_next_frame() {
    use std::sync::Arc;
    let ctx = egui::Context::default();
    let mut draft = state();
    draft.operation_view.filters.command_filter =
        crate::keymap::compact_key_action_label(KeyAction::GridCopyFiles);
    fn frame(ctx: &egui::Context, draft: &mut PreferencesState, time: f64) {
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 1200.0),
                )),
                time: Some(time),
                ..Default::default()
            },
            |ui| by_operation::draw(ui, draft),
        );
        let cache = draft
            .command_keymap_cache
            .as_ref()
            .expect("page must use its draft cache");
        assert_eq!(cache.source, draft.settings.keymap);
        let fresh = crate::keymap::Keymap::from_settings(&draft.settings.keymap);
        assert_eq!(
            cache.keymap.chord_labels(KeyAction::GridCopyFiles),
            fresh.chord_labels(KeyAction::GridCopyFiles)
        );
        assert_eq!(cache.conflicts, fresh.presented_binding_conflicts());
        fn has_monospace_chord(shape: &egui::epaint::Shape, value: &str) -> bool {
            match shape {
                egui::epaint::Shape::Text(text) => {
                    text.galley.text() == value
                        && text.galley.job.sections.iter().any(|section| {
                            section.format.font_id.family == egui::FontFamily::Monospace
                        })
                }
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().any(|shape| has_monospace_chord(shape, value))
                }
                _ => false,
            }
        }
        for value in fresh.chord_labels(KeyAction::GridCopyFiles) {
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|shape| has_monospace_chord(&shape.shape, &value)),
                "row did not display current chord {value}"
            );
        }
        output.drop_without_applying_deltas();
    }
    frame(&ctx, &mut draft, 0.0);
    let initial = Arc::clone(draft.command_keymap_cache.as_ref().unwrap());
    frame(&ctx, &mut draft, 1.0);
    assert!(Arc::ptr_eq(
        &initial,
        draft.command_keymap_cache.as_ref().unwrap()
    ));
    open_key_edit(&mut draft, KeyAction::GridCopyFiles);
    draft.key_edit_mut().inputs = ["F24".into(), "".into(), "".into()];
    controls::apply_command_editor(&mut draft, KeyAction::GridCopyFiles);
    frame(&ctx, &mut draft, 2.0);
    let assigned = Arc::clone(draft.command_keymap_cache.as_ref().unwrap());
    assert!(!Arc::ptr_eq(&initial, &assigned));
    draft.settings.keymap.overrides.clear();
    frame(&ctx, &mut draft, 3.0);
    let reset = Arc::clone(draft.command_keymap_cache.as_ref().unwrap());
    assert!(!Arc::ptr_eq(&assigned, &reset));
    draft
        .settings
        .keymap
        .overrides
        .push(crate::keymap::KeyBindingOverride {
            action: "GridCopyFiles".into(),
            chords: vec!["Esc".into()],
        });
    frame(&ctx, &mut draft, 4.0);
    assert!(!Arc::ptr_eq(
        &reset,
        draft.command_keymap_cache.as_ref().unwrap()
    ));
    assert!(
        !draft
            .command_keymap_cache
            .as_ref()
            .unwrap()
            .conflicts
            .is_empty()
    );
}

fn build_current(state: &mut PreferencesState) -> std::sync::Arc<Vec<by_operation::Row>> {
    state.refresh_operation_revision();
    by_operation::build(state)
}

fn independent_owner(action: &RingActionId, screen: Screen) -> controls::OperationOverviewTarget {
    use controls::OperationOverviewTarget as Target;
    if let RingActionId::Key(key) = action {
        return Target::Key(*key);
    }
    if let Some(key) = action
        .script_slot_key_action()
        .or_else(|| action.saved_group_key_action())
    {
        return Target::Key(key);
    }
    let release = KeyAction::all().iter().copied().find(|k| {
        !(*k == KeyAction::FsZoomMode && *action == RingActionId::ImageZoomMode)
            && crate::ring_shortcut::ring_bindings_for_key_action(*k)
                .iter()
                .any(|(c, a)| route::screen_for_context(*c) == screen && a == action)
    });
    release
        .or_else(|| route::row_key(action, screen))
        .map(Target::Key)
        .unwrap_or_else(|| Target::Ring {
            context: route::legacy_context(screen),
            action: action.clone(),
        })
}

#[test]
fn stage7_added_screen_none_hides_the_shape_it_inherits() {
    for screen in [Screen::PageOverview, Screen::Crop] {
        let mut s = state();
        let rings = &mut s.settings.ring_shortcuts;
        let binding = MouseGestureBinding::new(vec![D::Up], RingActionId::ImageSlideshow);
        rings.mouse_gestures_image.bindings = vec![binding.clone()];
        rings.mouse_gestures_edit.bindings = vec![binding];
        let none = Some(RingActionId::None);
        for (shape, hides) in [(D::Up, true), (D::Left, false)] {
            let input = Input::Gesture(vec![shape]);
            let target = model::CandidateTarget::Screen(screen);
            assert_eq!(model::accepts_none(rings, target, &input), hides);
            model::write_candidate(rings, target, &input, none.clone(), &[screen]);
        }
        let rows = model::gesture_rows(rings, screen);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].pattern, vec![D::Up]);
        let resolved = route::resolve(
            rings,
            screen,
            route::AssignmentSlot::Gesture(&[D::Up]),
            &[screen],
        );
        assert_eq!(resolved.action, RingActionId::None);
        assert_eq!(resolved.source, route::AssignmentSource::Screen);
        assert_eq!(rings.mouse_gestures_image.bindings.len(), 1);
        assert_eq!(rings.mouse_gestures_edit.bindings.len(), 1);
        // Returning to the inherited shape removes the explicit row again.
        model::write(rings, screen, &Input::Gesture(vec![D::Up]), None);
        assert!(model::gesture_rows(rings, screen).is_empty());
    }
}
#[test]
fn stage4_none_keeps_the_first_duplicate_and_never_appends_an_empty_binding() {
    for screen in [Screen::Grid, Screen::Image, Screen::Video, Screen::Crop] {
        let mut s = state();
        s.settings.ring_shortcuts.mouse_gestures_edit.bindings = vec![];
        let input = Input::Gesture(vec![D::Up]);
        *model::gesture_rows_mut(&mut s.settings.ring_shortcuts, screen) = vec![
            MouseGestureBinding::new(vec![D::Up], RingActionId::ImageSlideshow),
            MouseGestureBinding::new(vec![D::Up], RingActionId::QuitApplication),
        ];
        model::write(
            &mut s.settings.ring_shortcuts,
            screen,
            &input,
            Some(RingActionId::None),
        );
        let rows = model::gesture_rows(&s.settings.ring_shortcuts, screen);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].action, RingActionId::None);
        assert_eq!(rows[1].action, RingActionId::QuitApplication);
        model::write(
            &mut s.settings.ring_shortcuts,
            screen,
            &Input::Gesture(vec![D::Left]),
            Some(RingActionId::None),
        );
        assert_eq!(
            model::gesture_rows(&s.settings.ring_shortcuts, screen).len(),
            2
        );
    }
}
#[test]
fn stage4_diagram_append_uses_the_buffer_and_preserves_invalid_text() {
    let mut s = state();
    open_key_edit(&mut s, KeyAction::GridCopyFiles);
    s.key_edit_mut().inputs = ["F14".into(), "".into(), "".into()];
    edit::append_diagram_chord(&mut s, KeyAction::GridCopyFiles, Chord::key(KeyName::F15));
    assert_eq!(
        Keymap::from_settings(&s.settings.keymap).chord_labels(KeyAction::GridCopyFiles),
        vec!["F14", "F15"]
    );
    open_key_edit(&mut s, KeyAction::GridCopyFiles);
    s.key_edit_mut().inputs[0] = "not a chord".into();
    let before = s.settings.keymap.clone();
    edit::append_diagram_chord(&mut s, KeyAction::GridCopyFiles, Chord::key(KeyName::F16));
    assert_eq!(s.settings.keymap, before);
    assert_eq!(s.key_edit().inputs[0], "not a chord");
    assert!(s.command_edit_error.is_some());
}

#[test]
fn stage4_grouped_none_preview_matches_the_preserved_first_rows() {
    let mut s = state();
    let input = Input::Gesture(vec![D::Up]);
    for &screen in model::PRIMARY {
        *model::gesture_rows_mut(&mut s.settings.ring_shortcuts, screen) = vec![
            MouseGestureBinding::new(vec![D::Up], RingActionId::CopyFiles),
            MouseGestureBinding::new(vec![D::Up], RingActionId::QuitApplication),
        ];
    }
    let proposal = model::Proposal::new(
        &s.settings.ring_shortcuts,
        input.clone(),
        RingActionId::None,
        model::PRIMARY,
        s.assignment_screens,
        true,
    );
    assert!(proposal.needs_confirmation());
    assert_eq!(proposal.changes.len(), 3);
    assert!(
        proposal
            .changes
            .iter()
            .all(|c| c.after == RingActionId::None)
    );
    proposal.apply_to_draft(&mut s);
    for &screen in model::PRIMARY {
        let rows = model::gesture_rows(&s.settings.ring_shortcuts, screen);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].action, RingActionId::None);
        assert_eq!(
            model::resolved(
                &s.settings.ring_shortcuts,
                screen,
                &input,
                s.assignment_screens
            )
            .action,
            RingActionId::None
        );
    }
    let untouched = model::Proposal::new(
        &s.settings.ring_shortcuts,
        Input::Gesture(vec![D::Left]),
        RingActionId::None,
        model::PRIMARY,
        s.assignment_screens,
        true,
    );
    assert!(untouched.changes.is_empty());
    assert_eq!(untouched.unchanged.len(), 3);
}
#[test]
fn stage4_identical_duplicate_removal_keeps_the_survivors_identity() {
    let mut s = state();
    s.settings.ring_shortcuts.mouse_gestures_edit.bindings =
        vec![MouseGestureBinding::new(vec![D::Up], RingActionId::None); 2];
    let (_, ids) = s.operation_gestures("legacy:EditMode".into(), |r| {
        r.mouse_gestures_edit.bindings.clone()
    });
    let survivor = ids[1];
    s.settings
        .ring_shortcuts
        .mouse_gestures_edit
        .bindings
        .remove(0);
    s.operation_view
        .cache
        .mutate_rows("legacy:EditMode", cache::RowMutation::Remove(0));
    s.refresh_operation_revision();
    let (_, ids) = s.operation_gestures("legacy:EditMode".into(), |r| {
        r.mouse_gestures_edit.bindings.clone()
    });
    assert_eq!(ids[0], survivor);
}
#[test]
fn stage4_retained_non_candidates_survive_unrelated_edit_ok_and_reload() {
    let mut actions = Vec::new();
    for &context in RingShortcutContext::all() {
        actions.extend(RingActionId::available_for_context(context));
    }
    actions.extend(KeyAction::all().iter().copied().map(RingActionId::Key));
    let mut checked = 0;
    let mut retained_non_candidates = 0;
    for &screen in model::PRIMARY {
        for input in [
            Input::Button(MouseButtonSlot::Back),
            Input::Ring(RingDirection::Up),
            Input::Gesture(vec![D::Up, D::Right]),
        ] {
            // The list depends only on the screen and the input.
            let inventory =
                candidates::inventory(screen, input.kind(), route::NEW_ASSIGNMENT_SCREENS);
            for action in &actions {
                let mut ring = RingShortcutSettings::default();
                model::write(&mut ring, screen, &input, Some(action.clone()));
                ring.sanitize();
                let retained =
                    model::resolved(&ring, screen, &input, route::NEW_ASSIGNMENT_SCREENS).action;
                if retained == RingActionId::None {
                    continue;
                }
                checked += 1;
                if inventory.iter().any(|(a, r)| *a == retained && r.is_ok()) {
                    continue;
                }
                retained_non_candidates += 1;
                let mut app = crate::app::setup_app_for_test();
                app.settings.ring_shortcuts = ring;
                let before = model::resolved(
                    &app.settings.ring_shortcuts,
                    screen,
                    &input,
                    route::NEW_ASSIGNMENT_SCREENS,
                )
                .action;
                let mut draft = super::super::tests::preferences_state_for_test(&app.settings);
                draft.settings.gamepad_enabled = !draft.settings.gamepad_enabled;
                app.apply_operation_customize_state(Box::new(draft));
                let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
                let loaded = db.load_into_settings().unwrap();
                assert_eq!(
                    model::resolved(
                        &loaded.ring_shortcuts,
                        screen,
                        &input,
                        route::NEW_ASSIGNMENT_SCREENS
                    )
                    .action,
                    before
                );
            }
        }
    }
    assert!(
        checked > 0,
        "the full retained-action domain must be exercised"
    );
    assert_eq!(
        retained_non_candidates, 0,
        "shipped primary-screen normalization and selectable candidates must agree"
    );
}

#[test]
fn stage5_management_selection_search_and_grouped_switch_use_only_the_selected_shape() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_image
        .bindings = vec![MouseGestureBinding::new(
        vec![D::Up],
        RingActionId::ImageSlideshow,
    )];
    h.get_by_label("入力から決める").click();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .scroll_to_me();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .click();
    h.run();
    enabled_gesture_button!(h, "操作を選ぶ").click();
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.operation_view.input, Input::Gesture(vec![D::Up]));
    assert_eq!(s.operation_view.input_screen, Some(Screen::Image));
    // Candidate search is visible without expanding shape management.
    stage5_search!(
        h,
        "割り当て候補を検索",
        row_owner::label(
            &RingActionId::CopyFiles,
            route::screen_for_context(RingShortcutContext::ImageFullscreen)
        )
    );
    let name = candidates::assignment_name(
        Screen::Image,
        false,
        row_owner::label(
            &RingActionId::CopyFiles,
            route::screen_for_context(RingShortcutContext::ImageFullscreen),
        ),
    );
    h.get_by_label(&name).click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .mouse_gestures_image
            .bindings[0]
            .action,
        RingActionId::CopyFiles
    );
    h.get_by_label("同じ形に同じ操作を入れる").scroll_to_me();
    h.run();
    h.get_by_label("同じ形に同じ操作を入れる").click();
    h.run();
    let name = candidates::assignment_name(
        Screen::Image,
        true,
        row_owner::label(
            &RingActionId::CopyFiles,
            route::screen_for_context(RingShortcutContext::ImageFullscreen),
        ),
    );
    h.get_by_label(&name).scroll_to_me();
    h.run();
    h.get_by_label(&name).click();
    h.run();
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .proposal()
            .unwrap()
            .grouped
    );
}

#[test]
fn stage4_actual_candidate_search_applies_valid_buffer_and_keeps_invalid_buffer() {
    for invalid in [false, true] {
        use egui_kittest::kittest::Queryable;
        let mut h = actual_dialog!();
        let action = KeyAction::GridCopyFiles;
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .settings
            .keymap
            .set_override_chords(
                action,
                [KeyName::F13, KeyName::F14, KeyName::F15]
                    .into_iter()
                    .map(Chord::key)
                    .collect(),
            );
        h.get_by_label("入力から決める").click();
        h.run();
        h.get_by_label("入力を選ぶ: キーボード").scroll_to_me();
        h.run();
        h.get_by_label("入力を選ぶ: キーボード").click();
        h.run();
        h.get_by_label("キーボードの図から選ぶ").click();
        h.run();
        h.get_by_label("ホバーで割り当て状況を表示。クリックしたキーの割り当てを表示します。");
        stage5_search!(h, "操作を決めるキーの組み合わせ", "F24");
        stage5_search!(
            h,
            "キーに追加する操作を検索",
            crate::keymap::compact_key_action_label(action)
        );
        h.get_by_label(&format!(
            "キーに追加: 一覧 / {} / 置き換えが必要",
            crate::keymap::compact_key_action_label(action)
        ))
        .click();
        h.run();
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_edit
                .key_action(),
            Some(action)
        );
        h.get_by_label(
            "ホバーで割り当て状況を表示。選んだキーを編集中の欄への追加・置換に使います。",
        );
        let before = h
            .state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .keymap
            .clone();
        h.get_all_by_label("このキーに置換")
            .next()
            .unwrap()
            .scroll_to_me();
        h.run();
        h.get_all_by_label("このキーに置換").next().unwrap().click();
        h.run();
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .key_edit()
                .inputs[0],
            "F24"
        );
        h.get_by_label("キーボードの図から選ぶ").scroll_to_me();
        h.run();
        h.get_by_label("キーボードの図から選ぶ").click();
        h.run();
        if invalid {
            h.state_mut()
                .operation_customize_state
                .as_mut()
                .unwrap()
                .key_edit_mut()
                .inputs[0] = "not-a-key".into();
        }
        stage5_search!(h, "キーに追加する操作を検索", "別の検索");
        let s = h.state().operation_customize_state.as_ref().unwrap();
        if invalid {
            assert!(s.operation_edit.key_open());
            assert_eq!(s.settings.keymap, before);
            assert!(
                s.command_edit_error
                    .as_ref()
                    .unwrap()
                    .starts_with("キー 1「")
            );
            assert_ne!(s.operation_view.filters.candidate_search, "別の検索");
        } else {
            assert!(!s.operation_edit.key_open());
            assert_eq!(
                Keymap::from_settings(&s.settings.keymap).chord_labels(action),
                vec!["F24", "F14", "F15"]
            );
        }
    }
}

#[test]
fn stage5_recording_selects_an_unregistered_input_and_leaving_discards_it() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    h.get_by_label("入力から決める").click();
    h.run();
    let before = h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .clone();
    stage5_record!(h, "ジェスチャを追加");
    let pattern = crate::ring_shortcut::parse_mouse_gesture_pattern("ULDRU").unwrap();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.operation_view.input, Input::Gesture(pattern));
    assert_eq!(s.operation_view.input_screen, None);
    assert_eq!(s.settings.ring_shortcuts, before);
    h.get_by_label("入力を選ぶ: ↑←↓→↑ (操作を選んでください)");
    h.get_by_label("入力を選ぶ: 進むボタン").scroll_to_me();
    h.run();
    h.get_by_label("入力を選ぶ: 進むボタン").click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .input,
        Input::Button(MouseButtonSlot::Forward)
    );
    assert!(
        h.query_by_label("入力を選ぶ: ↑←↓→↑ (操作を選んでください)")
            .is_none()
    );
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts,
        before
    );
}

#[test]
fn stage4_many_key_losses_keep_the_small_dialog_footer_visible() {
    use egui_kittest::kittest::Queryable;
    let mut app = crate::app::setup_app_for_test();
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    h.run();
    let actions: Vec<_> = KeyAction::all()
        .iter()
        .copied()
        .filter(|a| a.is_user_facing() && a.trigger() == crate::keymap::KeyTrigger::Press)
        .take(48)
        .collect();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        change_tab(s, OperationCustomizeTab::Input);
        s.operation_view.input = Input::Keyboard;
        s.operation_view.key_input = "F24".into();
        for &a in &actions {
            s.settings
                .keymap
                .set_override_chords(a, vec![Chord::key(KeyName::F24)]);
        }
    }
    h.run();
    h.get_by_label("このキーをすべての画面で既定に戻す").click();
    h.run_steps(3);
    let s = h.state().operation_customize_state.as_ref().unwrap();
    let map = Keymap::from_settings(&s.settings.keymap);
    for &a in &actions {
        assert!(map.effective_chords(a).is_empty());
    }
    let count = s
        .command_edit_error
        .as_ref()
        .unwrap()
        .lines()
        .filter(|s| s.ends_with("はキーが無くなります"))
        .count();
    assert!(count >= actions.len());
    let notice_text = format!("{} 件の操作のキーが無くなります", count);
    let notice = h.get_by_label(&notice_text);
    assert!(notice.rect().height() < 40.0);
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label("  OK  ").rect())
    );
}

#[test]
fn stage4_key_candidate_search_includes_the_individual_edit_mode_and_details() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    h.get_by_label("入力から決める").click();
    h.run();
    h.get_by_label("入力を選ぶ: キーボード").scroll_to_me();
    h.run();
    h.get_by_label("入力を選ぶ: キーボード").click();
    h.run();
    stage5_search!(h, "操作を決めるキーの組み合わせ", "F24");
    stage5_search!(h, "キーに追加する操作を検索", " 消しゴムモード ");
    assert!(
        h.query_all_by_label_contains("キーに追加: 消しゴムモード /")
            .next()
            .is_some()
    );
    stage5_search!(h, "キーに追加する操作を検索", "元のページ表示に戻ります");
    h.get_by_label(&format!(
        "キーに追加: {} / {}",
        KeyAction::FsPageOverviewToggle.context().description(),
        crate::keymap::compact_key_action_label(KeyAction::FsPageOverviewToggle)
    ));
}

#[test]
fn stage4_multi_destination_duplicate_notice_names_every_matching_screen() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        for screen in [Screen::Grid, Screen::Video] {
            *model::gesture_rows_mut(&mut s.settings.ring_shortcuts, screen) =
                vec![MouseGestureBinding::new(vec![D::Up], RingActionId::None)];
        }
        by_input::record(s, None);
        let recorder = s.operation_edit.recorder_mut().unwrap();
        recorder.pattern = vec![D::Up];
        recorder.destination = GestureDestination::Assign {
            targets: vec![Screen::Grid, Screen::Video],
            action: RingActionId::CopyFiles,
        };
    }
    h.run();
    h.get_by_label("同じジェスチャが既にあります: 一覧: なし / 動画・音声: なし");
}

#[test]
fn stage4_actual_recorder_blocks_parent_delete_and_keeps_duplicate_identity() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    let survivor = {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        change_tab(s, OperationCustomizeTab::Input);
        s.operation_view.input = Input::EditCommonProfiles;
        s.settings.ring_shortcuts.mouse_gestures_edit.bindings =
            vec![MouseGestureBinding::new(vec![D::Up], RingActionId::CopyFiles); 2];
        s.operation_gestures("legacy:EditMode".into(), |r| {
            r.mouse_gestures_edit.bindings.clone()
        })
        .1[1]
    };
    h.run();
    h.get_all_by_label("描き直し").next().unwrap().click();
    h.run();
    let name = "編集画面のジェスチャ1を削除: ↑";
    let disabled = h.get_by_label(name);
    assert!(disabled.accesskit_node().is_disabled());
    let pos = disabled.rect().center();
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .mouse_gestures_edit
            .bindings
            .len(),
        2
    );
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .recorder()
            .is_some()
    );
    h.get_by_label("閉じる").click();
    h.run();
    h.get_by_label(name).click();
    h.run();
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    assert_eq!(
        s.settings.ring_shortcuts.mouse_gestures_edit.bindings.len(),
        1
    );
    assert_eq!(
        s.operation_gestures("legacy:EditMode".into(), |r| r
            .mouse_gestures_edit
            .bindings
            .clone())
            .1[0],
        survivor
    );
}

#[test]
fn stage5_shadowed_gesture_has_only_move_and_delete_until_it_is_first() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let first = MouseGestureBinding::new(vec![D::Up], RingActionId::CopyFiles);
    let second = MouseGestureBinding::new(vec![D::Up], RingActionId::ImageCopyPath);
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_image
        .bindings = vec![first.clone(), second.clone()];
    h.get_by_label("入力から決める").click();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .scroll_to_me();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .click();
    h.run();
    h.get_by_label("先の行が使われるため働きません");
    assert_eq!(h.get_all_by_label("操作を選ぶ").count(), 2);
    assert_eq!(
        h.get_all_by_label("操作を選ぶ")
            .filter(|n| !n.accesskit_node().is_disabled())
            .count(),
        1
    );
    assert_eq!(h.get_all_by_label("描き直し").count(), 2);
    assert_eq!(
        h.get_all_by_label("描き直し")
            .filter(|n| !n.accesskit_node().is_disabled())
            .count(),
        1
    );
    enabled_gesture_button!(h, "上へ").click();
    h.run();
    enabled_gesture_button!(h, "操作を選ぶ").click();
    h.run();
    stage5_search!(
        h,
        "割り当て候補を検索",
        row_owner::label(
            &RingActionId::ImageSlideshow,
            route::screen_for_context(RingShortcutContext::ImageFullscreen)
        )
    );
    h.get_by_label(&candidates::assignment_name(
        Screen::Image,
        false,
        row_owner::label(
            &RingActionId::ImageSlideshow,
            route::screen_for_context(RingShortcutContext::ImageFullscreen),
        ),
    ))
    .click();
    h.run();
    let rows = &h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_image
        .bindings;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0],
        MouseGestureBinding::new(vec![D::Up], RingActionId::ImageSlideshow)
    );
    assert_eq!(rows[1], first);
}

#[test]
fn stage5_edit_common_management_search_and_candidate_keep_the_same_shape() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let second = MouseGestureBinding::new(vec![D::Up], RingActionId::ImageCopyPath);
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_edit
        .bindings = vec![
        MouseGestureBinding::new(vec![D::Up], RingActionId::CopyFiles),
        second.clone(),
    ];
    h.get_by_label("入力から決める").click();
    h.run();
    h.get_by_label("入力を選ぶ: 編集画面で共通のジェスチャ")
        .scroll_to_me();
    h.run();
    h.get_by_label("入力を選ぶ: 編集画面で共通のジェスチャ")
        .click();
    h.run();
    h.get_by_label("先の行が使われるため働きません");
    assert_eq!(h.get_all_by_label("操作を選ぶ").count(), 2);
    assert_eq!(
        h.get_all_by_label("操作を選ぶ")
            .filter(|n| !n.accesskit_node().is_disabled())
            .count(),
        1
    );
    enabled_gesture_button!(h, "操作を選ぶ").click();
    h.run();
    stage5_search!(
        h,
        "割り当て候補を検索",
        row_owner::label(
            &RingActionId::ImageCopyPath,
            route::screen_for_context(RingShortcutContext::ImageFullscreen)
        )
    );
    h.get_by_label(&format!(
        "編集画面で共通に割り当てる: {}",
        row_owner::label(
            &RingActionId::ImageCopyPath,
            route::screen_for_context(RingShortcutContext::ImageFullscreen)
        )
    ))
    .click();
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.operation_view.input, Input::EditCommon(vec![D::Up]));
    assert_eq!(
        s.settings.ring_shortcuts.mouse_gestures_edit.bindings,
        vec![second.clone(), second]
    );
    h.get_by_label("編集画面で共通: ↑");
}

#[test]
fn stage5_recording_search_and_candidate_register_only_on_the_ordinary_write_path() {
    use egui_kittest::kittest::Queryable;
    for common in [false, true] {
        let mut h = actual_dialog!();
        h.get_by_label("入力から決める").click();
        h.run();
        if common {
            h.get_by_label("入力を選ぶ: 編集画面で共通のジェスチャ")
                .scroll_to_me();
            h.run();
            h.get_by_label("入力を選ぶ: 編集画面で共通のジェスチャ")
                .click();
            h.run();
        }
        if !common {
            h.state_mut()
                .operation_customize_state
                .as_mut()
                .unwrap()
                .operation_view
                .input_screen = Some(Screen::Image);
            h.run_steps(8);
        }
        let before = h
            .state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .clone();
        if common {
            stage5_record!(h, "描いて追加");
        } else {
            stage5_record!(h, "ジェスチャを追加");
        }
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .ring_shortcuts,
            before
        );
        stage5_search!(
            h,
            "割り当て候補を検索",
            row_owner::label(
                &RingActionId::CopyFiles,
                route::screen_for_context(RingShortcutContext::ImageFullscreen)
            )
        );
        let name = if common {
            format!(
                "編集画面で共通に割り当てる: {}",
                row_owner::label(
                    &RingActionId::CopyFiles,
                    route::screen_for_context(RingShortcutContext::ImageFullscreen)
                )
            )
        } else {
            candidates::assignment_name(
                Screen::Image,
                false,
                row_owner::label(
                    &RingActionId::CopyFiles,
                    route::screen_for_context(RingShortcutContext::ImageFullscreen),
                ),
            )
        };
        h.get_by_label(&name).click();
        h.run();
        let s = h.state().operation_customize_state.as_ref().unwrap();
        let pattern = crate::ring_shortcut::parse_mouse_gesture_pattern("ULDRU").unwrap();
        let mut expected = before;
        if common {
            expected
                .mouse_gestures_edit
                .bindings
                .push(MouseGestureBinding::new(
                    pattern.clone(),
                    RingActionId::CopyFiles,
                ));
            assert_eq!(s.operation_view.input, Input::EditCommon(pattern));
        } else {
            expected
                .mouse_gestures_image
                .bindings
                .push(MouseGestureBinding::new(
                    pattern.clone(),
                    RingActionId::CopyFiles,
                ));
            assert_eq!(s.operation_view.input, Input::Gesture(pattern));
        }
        assert_eq!(s.settings.ring_shortcuts, expected);
    }
}

#[test]
fn stage5_recording_reset_uses_the_drawn_shape_and_keeps_the_original_button() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_buttons_image
        .back = RingActionId::ImageSlideshow;
    h.get_by_label("入力から決める").click();
    h.run();
    let before = h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .clone();
    stage5_record!(h, "ジェスチャを追加");
    assert!(
        h.query_by_label("戻るボタンを全部の画面で既定に戻す")
            .is_none()
    );
    h.get_by_label("ジェスチャ ↑←↓→↑ を全部の画面で既定に戻す")
        .click();
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.settings.ring_shortcuts, before);
    assert_eq!(
        s.operation_view.input,
        Input::Gesture(crate::ring_shortcut::parse_mouse_gesture_pattern("ULDRU").unwrap())
    );
}

#[test]
fn stage5_recording_an_existing_shape_selects_it_without_adding_a_duplicate() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let pattern = crate::ring_shortcut::parse_mouse_gesture_pattern("ULDRU").unwrap();
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_image
        .bindings = vec![MouseGestureBinding::new(
        pattern.clone(),
        RingActionId::CopyFiles,
    )];
    h.get_by_label("入力から決める").click();
    h.run();
    let before = h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .clone();
    stage5_record!(h, "ジェスチャを追加");
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.settings.ring_shortcuts, before);
    assert_eq!(s.operation_view.input, Input::Gesture(pattern));
    assert_eq!(s.operation_view.input_screen, None);
    h.get_by_label("入力を選ぶ: ↑←↓→↑");
    assert!(
        h.query_by_label("入力を選ぶ: ↑←↓→↑ (操作を選んでください)")
            .is_none()
    );
}

#[test]
fn stage5_none_gesture_redraw_is_disabled_with_its_reason() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_image
        .bindings = vec![MouseGestureBinding::new(vec![D::Up], RingActionId::None)];
    h.get_by_label("入力から決める").click();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .scroll_to_me();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .click();
    h.run();
    let redraw = h.get_by_label("描き直し");
    assert!(redraw.accesskit_node().is_disabled());
    let pos = redraw.rect().center();
    h.hover_at(pos);
    h.run_steps(8);
    h.get_by_label("操作が「なし」の行は描き直せません。操作を選んでください");
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .recorder()
            .is_none()
    );
}

#[test]
fn stage5_diagram_validation_preserves_the_buffer_before_rejecting_a_modified_hold_key() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let action = KeyAction::FsZoomMode;
    let name = format!(
        "操作を選ぶ: {} / {}",
        action.context().description(),
        crate::keymap::compact_key_action_label(action)
    );
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_view
        .filters
        .command_filter = crate::keymap::compact_key_action_label(action);
    h.run();
    h.get_by_label(&name).click();
    h.run();
    h.get_by_label("キーを追加").click();
    h.run();
    let (inputs, before) = {
        let s = h.state().operation_customize_state.as_ref().unwrap();
        (s.key_edit().inputs.clone(), s.settings.keymap.clone())
    };
    stage8_wheel_reveal!(h, "Ctrl");
    // The wheel must move the editor even while it is over the sideways-scrolling diagram.
    let before_wheel = h.get_by_label("Ctrl").rect().top();
    let moved = [-80.0, 80.0].into_iter().any(|delta| {
        let diagram = h
            .ctx
            .data(|d| {
                d.get_temp::<egui::Rect>(egui::Id::unique("operation_keyboard_diagram_viewport"))
            })
            .unwrap();
        let viewport = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_viewport")))
            .unwrap();
        h.hover_at(viewport.intersect(diagram).center());
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, delta),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Default::default(),
        });
        h.run_steps(8);
        h.run();
        (h.get_by_label("Ctrl").rect().top() - before_wheel).abs() > 1.0
    });
    assert!(moved, "the diagram swallowed the vertical wheel");
    stage8_wheel_reveal!(h, "Ctrl");
    h.get_by_label("Ctrl").click();
    h.run();
    stage8_wheel_reveal!(h, "F15");
    h.get_by_label("F15").click();
    h.run();
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .key_edit()
            .source,
        Some(Chord::ctrl(KeyName::F15))
    );
    stage8_wheel_reveal!(h, "選んだキーを追加");
    h.get_by_label("選んだキーを追加").click();
    h.run();
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.settings.keymap, before);
    assert_eq!(s.key_edit().inputs, inputs);
    assert!(s.command_edit_error.is_some());
}

#[test]
fn stage5_shape_reset_preserves_the_other_three_registration_ids() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    h.get_by_label("入力から決める").click();
    h.run();
    let old = {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.settings.ring_shortcuts.mouse_gestures_image.bindings =
            [D::Up, D::Right, D::Down, D::Left]
                .iter()
                .map(|d| MouseGestureBinding::new(vec![*d], RingActionId::CopyFiles))
                .collect();
        s.refresh_operation_revision();
        s.operation_gestures("legacy:ImageFullscreen".into(), |r| {
            r.mouse_gestures_image.bindings.clone()
        })
        .1
    };
    h.run();
    h.get_by_label("入力を選ぶ: ↑").click();
    h.run();
    h.get_by_label("ジェスチャ ↑ を全部の画面で既定に戻す")
        .click();
    h.run();
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    let (rows, ids) = s.operation_gestures("legacy:ImageFullscreen".into(), |r| {
        r.mouse_gestures_image.bindings.clone()
    });
    for (direction, id) in [(D::Right, old[1]), (D::Down, old[2]), (D::Left, old[3])] {
        let index = rows
            .iter()
            .position(|r| r.pattern == vec![direction])
            .unwrap();
        assert_eq!(ids[index], id);
    }
}

#[test]
fn stage6_operation_recording_single_screen_confirms_cancels_and_keeps_other_screens() {
    stage6_operation_recording(false);
}
#[test]
fn stage6_operation_recording_multiple_screens_keep_the_decided_action_and_targets() {
    stage6_operation_recording(true);
}
fn stage6_operation_recording(multiple: bool) {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let action = if multiple {
        KeyAction::ScriptSlot1
    } else {
        KeyAction::FsCopyFiles
    };
    let assigned = if multiple {
        RingActionId::ScriptSlot1
    } else {
        RingActionId::CopyFiles
    };
    let pattern = crate::ring_shortcut::parse_mouse_gesture_pattern("ULDRU").unwrap();
    {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_view.filters.command_filter = crate::keymap::compact_key_action_label(action);
        for screen in [Screen::Grid, Screen::Image] {
            *model::gesture_rows_mut(&mut s.settings.ring_shortcuts, screen) =
                vec![MouseGestureBinding::new(
                    pattern.clone(),
                    RingActionId::ImageCopyPath,
                )];
        }
    }
    h.run();
    h.get_by_label(&format!(
        "操作を選ぶ: {} / {}",
        action.context().description(),
        crate::keymap::compact_key_action_label(action)
    ))
    .click();
    h.run();
    h.get_by_label("形を追加").scroll_to_me();
    h.run_steps(8);
    h.get_by_label("形を追加").click();
    h.run_steps(8);
    for screen in [Screen::Grid, Screen::Video] {
        let wanted = multiple && screen == Screen::Grid;
        let present = h
            .state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .targets
            .contains(&screen);
        if present != wanted {
            h.get_by_role_and_label(
                egui::accesskit::Role::CheckBox,
                &format!("追加先: {}", screen.label()),
            )
            .click();
            h.run();
        }
    }
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .targets
            .contains(&Screen::Image)
    );
    h.get_by_label("操作を検索").click();
    h.run_steps(8);
    let before = h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .clone();
    for accept in [false, true] {
        h.get_by_label("形を追加").scroll_to_me();
        h.run();
        h.get_by_label("形を追加").click();
        h.run();
        stage5_record!(h, "描いて追加…");
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(s.operation_tab, OperationCustomizeTab::Commands);
        assert_eq!(s.settings.ring_shortcuts, before);
        let p = s.operation_edit.proposal().unwrap();
        assert!(!p.grouped);
        let mut screens = p
            .changes
            .iter()
            .map(|c| {
                assert_eq!(c.after, assigned);
                c.screen
            })
            .collect::<Vec<_>>();
        screens.sort_by_key(|s| s.name());
        let mut expected = if multiple {
            vec![Screen::Grid, Screen::Image]
        } else {
            vec![Screen::Image]
        };
        expected.sort_by_key(|s| s.name());
        assert_eq!(screens, expected);
        h.get_by_label(if accept {
            "入れ替える"
        } else {
            "やめる"
        })
        .click();
        h.run();
        let mut expected = before.clone();
        if accept {
            expected.mouse_gestures_image.bindings[0].action = assigned.clone();
            if multiple {
                expected.mouse_gestures_grid.bindings[0].action = assigned.clone();
            }
        }
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .ring_shortcuts,
            expected
        );
    }
}

#[test]
fn stage5_disabled_candidate_reason_appears_on_hover() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_image
        .bindings = vec![MouseGestureBinding::new(
        vec![D::Up],
        RingActionId::CopyFiles,
    )];
    h.get_by_label("入力から決める").click();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .scroll_to_me();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .click();
    h.run();
    h.get_all_by_label("操作を選ぶ").next().unwrap().click();
    h.run();
    stage5_search!(h, "割り当て候補を検索", "ミュート");
    let action = RingActionId::Key(KeyAction::VideoMute);
    let name = candidates::assignment_name(
        Screen::Image,
        false,
        row_owner::label(
            &action,
            route::screen_for_context(RingShortcutContext::ImageFullscreen),
        ),
    );
    assert_eq!(h.get_all_by_label(&name).count(), 1);
    assert!(
        h.query_by_label(&candidates::assignment_name(
            Screen::Image,
            false,
            "ミュート"
        ))
        .is_none()
    );
    let row = h.get_by_label(&name);
    assert!(row.accesskit_node().is_disabled());
    let pos = row.rect().center();
    h.hover_at(pos);
    h.run_steps(8);
    let tooltip = format!(
        "{} / {}\n{}",
        row_owner::label(
            &action,
            route::screen_for_context(RingShortcutContext::ImageFullscreen)
        ),
        route::assigned_route(&action, Screen::Image, route::AssignmentInput::Gesture, &[])
            .selectable
            .unwrap_err()
            .message(),
        controls::ring_action_detail_label(&action, RingShortcutContext::ImageFullscreen)
    );
    h.get_by_label(&tooltip);
}

#[test]
fn stage6_redraw_keeps_its_action_even_when_the_new_shape_is_shadowed() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let p = crate::ring_shortcut::parse_mouse_gesture_pattern("ULDRU").unwrap();
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_image
        .bindings = vec![
        MouseGestureBinding::new(p.clone(), RingActionId::CopyFiles),
        MouseGestureBinding::new(vec![D::Right], RingActionId::ImageRotateRight),
    ];
    h.get_by_label("入力から決める").click();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .scroll_to_me();
    h.run();
    h.get_by_label("入力を選ぶ: ジェスチャを画面ごとに見る")
        .click();
    h.run();
    h.get_all_by_label("描き直し").nth(1).unwrap().click();
    h.run();
    stage6_strokes!(h, "更新");
    let rows = &h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_image
        .bindings;
    assert_eq!(
        rows,
        &vec![
            MouseGestureBinding::new(p.clone(), RingActionId::CopyFiles),
            MouseGestureBinding::new(p, RingActionId::ImageRotateRight)
        ]
    );
    h.get_by_label("形の描き直し・順番・削除").scroll_to_me();
    h.run();
    h.get_by_label("形の描き直し・順番・削除").click();
    h.run();
    h.get_by_label("先の行が使われるため働きません");
}

#[test]
fn stage6_candidate_change_keeps_both_duplicate_registration_ids() {
    use egui_kittest::kittest::Queryable;
    for common in [false, true] {
        let mut h = actual_dialog!();
        let key = if common {
            "legacy:EditMode"
        } else {
            "legacy:ImageFullscreen"
        };
        let old = {
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            let rows = if common {
                &mut s.settings.ring_shortcuts.mouse_gestures_edit.bindings
            } else {
                &mut s.settings.ring_shortcuts.mouse_gestures_image.bindings
            };
            *rows = vec![
                MouseGestureBinding::new(vec![D::Up], RingActionId::CopyFiles),
                MouseGestureBinding::new(vec![D::Up], RingActionId::ImageCopyPath),
            ];
            s.refresh_operation_revision();
            s.operation_gestures(key.into(), |r| {
                if common {
                    r.mouse_gestures_edit.bindings.clone()
                } else {
                    r.mouse_gestures_image.bindings.clone()
                }
            })
            .1
        };
        h.get_by_label("入力から決める").click();
        h.run();
        let manager = if common {
            "入力を選ぶ: 編集画面で共通のジェスチャ"
        } else {
            "入力を選ぶ: ジェスチャを画面ごとに見る"
        };
        h.get_by_label(manager).scroll_to_me();
        h.run();
        h.get_by_label(manager).click();
        h.run();
        enabled_gesture_button!(h, "操作を選ぶ").click();
        h.run();
        let label = row_owner::label(
            &RingActionId::ImageCopyPath,
            route::screen_for_context(RingShortcutContext::ImageFullscreen),
        );
        stage5_search!(h, "割り当て候補を検索", label);
        let name = if common {
            format!("編集画面で共通に割り当てる: {label}")
        } else {
            candidates::assignment_name(Screen::Image, false, label)
        };
        h.get_by_label(&name).click();
        h.run();
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        let (rows, ids) = s.operation_gestures(key.into(), |r| {
            if common {
                r.mouse_gestures_edit.bindings.clone()
            } else {
                r.mouse_gestures_image.bindings.clone()
            }
        });
        assert_eq!(rows[0].action, RingActionId::ImageCopyPath);
        assert_eq!(ids.as_ref(), old.as_ref());
    }
}

#[test]
fn stage6_unregistered_shape_disables_none_but_inherited_buttons_keep_it() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = actual_dialog!();
    h.get_by_label("入力から決める").click();
    h.run();
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_view
        .input_screen = Some(Screen::Image);
    stage5_record!(h, "ジェスチャを追加");
    let name = candidates::assignment_name(Screen::Image, false, "なし");
    let row = h.get_by_label(&name);
    assert!(row.accesskit_node().is_disabled());
    let pos = row.rect().center();
    h.hover_at(pos);
    h.run_steps(8);
    h.get_by_label("登録した行がない形には「なし」を設定できません。操作を選んで登録してください");
    for (input, screen) in [
        (Input::Button(MouseButtonSlot::Back), Screen::Crop),
        (Input::Ring(RingDirection::Up), Screen::PageOverview),
    ] {
        {
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            s.assignment_screens = ALL_SCREENS;
            s.operation_view.input = input.clone();
            s.operation_view.input_screen = None;
            s.operation_view.expanded_screens = true;
        }
        h.run();
        let name = format!("{}の{}の設定", screen.label(), input.label());
        if h.query_by_label(&name).is_none() {
            h.get_by_label_contains("ページ一覧・編集画面の設定")
                .click();
            h.run();
        }
        h.get_by_label(&name).scroll_to_me();
        h.run();
        h.get_by_label(&name).click();
        h.run();
        let name = candidates::assignment_name(screen, false, "なし");
        assert!(!h.get_by_label(&name).accesskit_node().is_disabled());
        h.get_by_label(&name).scroll_to_me();
        h.run();
        h.get_by_label(&name).click();
        h.run();
        let s = h.state().operation_customize_state.as_ref().unwrap();
        let fields = s
            .settings
            .ring_shortcuts
            .screens
            .get(screen.name())
            .unwrap();
        match &input {
            Input::Button(_) => assert_eq!(fields.back, Some(RingActionId::None)),
            Input::Ring(d) => assert_eq!(
                fields.ring.get(route::direction_name(*d)),
                Some(&RingActionId::None)
            ),
            _ => unreachable!(),
        }
    }
}

#[test]
fn fixed_editor_keeps_pressed_controls_list_and_footer_in_place() {
    use egui_kittest::kittest::Queryable;
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(1600.0, 900.0)] {
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run();
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        let target = controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
        s.operation_view.selected = Some(target.clone());
        by_operation::select_targets(s, &target);
        h.run();
        let sample = |ctx: &egui::Context| {
            ctx.data(|d| {
                (
                    d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_frame"))
                        .unwrap(),
                    d.get_temp::<(f32, f32, f32)>(egui::Id::unique("operation_height_budget"))
                        .unwrap(),
                    d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::unique(
                        "operation_scroll_geometry",
                    ))
                    .unwrap()
                    .0,
                )
            })
        };
        let normal = sample(&h.ctx);
        let button = h.get_by_label("キーを追加").rect();
        let ok = h.get_by_label("  OK  ").rect();
        h.get_by_label("キーを追加").click();
        h.run();
        let before = sample(&h.ctx);
        if size.y > 614.0 {
            assert!(before.0.height() > normal.0.height());
        } else {
            assert!(before.0.height() >= normal.0.height());
        }
        assert_eq!(before.0.bottom(), normal.0.bottom());
        let spacing = h
            .ctx
            .data(|d| d.get_temp::<f32>(egui::Id::unique("operation_height_spacing")))
            .unwrap();
        let minimum_rows = 5.0;
        if size.y > 614.0 {
            assert!(before.2.height() >= minimum_rows * (ROW_HEIGHT + spacing) - spacing);
        }
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label("  OK  ").rect())
        );

        assert_eq!(
            h.get_by_label("キーを追加").rect(),
            button.translate(egui::vec2(0.0, before.0.top() - normal.0.top()))
        );
        assert_eq!(h.get_by_label("  OK  ").rect(), ok);
        assert!(before.1.2 >= 0.0);
        assert!(before.1.1 <= before.1.0);
        let available = before.1.0;
        let spacing = h
            .ctx
            .data(|d| d.get_temp::<f32>(egui::Id::unique("operation_height_spacing")))
            .unwrap();
        let five_rows = 5.0 * (ROW_HEIGHT + spacing) - spacing;
        let gap = spacing.min((available - five_rows.min(available)).max(0.0));
        let expected = (available - five_rows.min(available) - gap).max(available * 0.65);
        assert_eq!(before.1.1, expected);
        assert!(before.1.2 >= 0.0);
        // Additional bindings and notices grow only the editor's scroll content.
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.settings.keymap.set_override_chords(
            KeyAction::GridCopyFiles,
            vec![
                Chord::key(KeyName::F13),
                Chord::key(KeyName::F14),
                Chord::key(KeyName::F15),
            ],
        );
        open_key_edit(
            h.state_mut().operation_customize_state.as_mut().unwrap(),
            KeyAction::GridCopyFiles,
        );
        h.run_steps(8);
        assert_eq!(sample(&h.ctx), before);
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_edit.set_proposal(Some(model::Proposal::new(
            &s.settings.ring_shortcuts,
            Input::Button(MouseButtonSlot::Back),
            RingActionId::MinimizeWindow,
            &[Screen::Grid],
            ALL_SCREENS,
            false,
        )));
        h.run();
        assert_eq!(sample(&h.ctx), normal);
        let cancel = h.get_by_label("やめる").rect();
        h.get_by_label("入れ替える");
        assert!(h.ctx.content_rect().contains_rect(cancel));
        h.get_by_label("やめる").click();
        h.run();
        assert_eq!(sample(&h.ctx).0.top(), normal.0.top());
    }
}

#[test]
fn stable_gamepad_preview_wraps_without_widening_its_window() {
    use egui_kittest::kittest::Queryable;
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(1600.0, 900.0)] {
        for width in [300.0, 600.0, 900.0] {
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui(move |ui| {
                    egui::Window::new("パッド配置")
                        .fixed_pos(egui::pos2(10.0, 10.0))
                        .default_width(width)
                        .show(ui.ctx(), |ui| {
                            egui::ScrollArea::vertical()
                                .max_height((size.y - 80.0).max(0.0))
                                .show(ui, |ui| {
                                    ui.collapsing("パッドの案内", |ui| {
                                        controls::gamepad_layout_preview(
                                            ui,
                                            RingShortcutContext::Grid,
                                        );
                                    });
                                });
                        });
                });
            h.run();
            let before = h.get_by_label("パッドの案内").rect();
            h.get_by_label("パッドの案内").click();
            h.run();
            assert_eq!(h.get_by_label("パッドの案内").rect(), before);
            let texts = [
                format!(
                    "LT\n{}",
                    controls::gamepad_left_trigger_label(RingShortcutContext::Grid)
                ),
                "LB\n前フォルダ".into(),
                "Select\n".to_owned() + controls::gamepad_select_label(RingShortcutContext::Grid),
                "Start\nお気に入りを選ぶ".into(),
                format!(
                    "RT\n{}",
                    controls::gamepad_right_trigger_label(RingShortcutContext::Grid)
                ),
                "RB\n次フォルダ".into(),
                "X\nピッカー".into(),
                "B\n戻る".into(),
                "A\n決定 / 開く".into(),
                format!(
                    "Y\n{}",
                    controls::gamepad_y_label(RingShortcutContext::Grid)
                ),
                "右スティック\nズーム".into(),
            ];
            // Every button, including the last group, must remain inside the original width.
            for text in texts {
                let rect = h.get_by_label(&text).rect();
                assert!(
                    rect.right() <= before.left() + width + 20.0,
                    "{width}: {rect:?}"
                );
            }
            h.get_by_label("パッドの案内").click();
            h.run();
            assert_eq!(h.get_by_label("パッドの案内").rect(), before);
        }
    }
}

#[test]
fn candidate_order_freezes_the_initial_current_until_the_destination_changes() {
    use egui_kittest::kittest::Queryable;
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(1600.0, 900.0)] {
        for initial in [RingActionId::None, RingActionId::MinimizeWindow] {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            s.operation_view.input_screen = Some(Screen::Grid);
            s.operation_view.filters.candidate_search = "ウィンドウ".into();
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    |ui, data: &mut (PreferencesState, RingActionId)| {
                        let input = data.0.operation_view.input.clone();
                        let target = input.candidate_target(data.0.operation_view.input_screen);
                        if let Some(Some(value)) =
                            candidates::draw(ui, &mut data.0, target, &input, Some(&data.1), None)
                        {
                            data.1 = value;
                            data.0.settings.ring_shortcuts.mouse_buttons_grid.back = data.1.clone();
                            data.0.refresh_operation_revision();
                        }
                    },
                    (s, initial.clone()),
                );
            h.run();
            let min_name = candidates::assignment_name(Screen::Grid, false, "ウィンドウ最小化");
            let max_name = candidates::assignment_name(
                Screen::Grid,
                false,
                row_owner::key_label(KeyAction::GridToggleMaximize),
            );
            let min_rect = h.get_by_label(&min_name).rect();
            let max_rect = h.get_by_label(&max_name).rect();
            assert_eq!(
                min_rect.top() < max_rect.top(),
                initial != RingActionId::None
            );
            let (chosen, name) = if initial == RingActionId::None {
                (RingActionId::MinimizeWindow, &min_name)
            } else {
                (RingActionId::ToggleMaximize, &max_name)
            };
            h.get_by_label(name).click();
            h.run();
            assert_eq!(h.state().1, chosen);
            assert_eq!(h.get_by_label(&min_name).rect(), min_rect);
            assert_eq!(h.get_by_label(&max_name).rect(), max_rect);
            assert_eq!(
                h.get_by_label(name).accesskit_node().toggled(),
                Some(egui::accesskit::Toggled::True)
            );
            let texts = stage10_painted_texts(size, 1.0, |ui| {
                let data = h.state_mut();
                let input = data.0.operation_view.input.clone();
                let _ =
                    candidates::draw(ui, &mut data.0, Screen::Grid, &input, Some(&data.1), None);
            });
            assert!(texts.iter().any(|(t, _)| t
                == &format!(
                    "今の設定: {}",
                    row_owner::label(
                        &chosen,
                        route::screen_for_context(RingShortcutContext::Grid)
                    )
                )));
            // Search and category change visibility, never the remembered first action.
            h.state_mut().0.operation_view.filters.candidate_search = "最小化".into();
            h.run();
            h.state_mut().0.operation_view.filters.candidate_search = "ウィンドウ".into();
            h.run();
            h.state_mut().0.operation_view.filters.candidate_category = "ファイル".into();
            h.run();
            assert!(h.query_by_label(&min_name).is_none());
            h.state_mut()
                .0
                .operation_view
                .filters
                .candidate_category
                .clear();
            h.run();
            assert_eq!(h.get_by_label(&min_name).rect(), min_rect);
            assert_eq!(h.get_by_label(&max_name).rect(), max_rect);
            // Reselecting the same destination does not capture the new value.
            h.state_mut().0.operation_view.input_screen = Some(Screen::Grid);
            h.run();
            assert_eq!(h.get_by_label(&min_name).rect(), min_rect);
            // Visiting another destination and returning captures the new current value.
            h.state_mut().0.operation_view.input_screen = Some(Screen::Image);
            h.run();
            h.state_mut().0.operation_view.input_screen = Some(Screen::Grid);
            h.run();
            assert_eq!(
                h.get_by_label(&min_name).rect().top() < h.get_by_label(&max_name).rect().top(),
                chosen == RingActionId::MinimizeWindow
            );
            // Reopening the window starts with a new View, independently of settings caches.
            let data = h.state_mut();
            data.0.operation_view = Default::default();
            data.0.operation_view.input_screen = Some(Screen::Grid);
            data.0.operation_view.filters.candidate_search = "ウィンドウ".into();
            h.run();
            assert_eq!(
                h.get_by_label(&min_name).rect().top() < h.get_by_label(&max_name).rect().top(),
                chosen == RingActionId::MinimizeWindow
            );
        }
    }
}

#[test]
fn stable_screen_restore_reserves_the_disabled_row() {
    use egui_kittest::kittest::Queryable;
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(1600.0, 900.0)] {
        let mut s = state();
        s.operation_view.input = Input::Ring(RingDirection::Up);
        s.operation_view.input_screen = Some(Screen::Grid);
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .build_ui_state(by_input::draw, s);
        h.run();
        let name = format!(
            "一覧の{}を既定に戻す",
            Input::Ring(RingDirection::Up).label()
        );
        let before = h.get_by_label(&name).rect();
        h.get_by_label(&name).click();
        h.run();
        assert_eq!(h.get_by_label(&name).rect(), before);
        h.state_mut().operation_view.input_screen = None;
        h.run();
        let disabled = h.get_by_label("画面を選ぶと既定に戻せます");
        assert_eq!(disabled.rect().min, before.min);
        assert_eq!(disabled.rect().height(), before.height());
        assert!(disabled.accesskit_node().is_disabled());
        h.state_mut().operation_view.input_screen = Some(Screen::Crop);
        h.run();
        let disabled = h.get_by_label("編集画面ではリングを使いません");
        assert_eq!(disabled.rect().min, before.min);
        assert_eq!(disabled.rect().height(), before.height());
        assert!(disabled.accesskit_node().is_disabled());
    }
}

#[test]
fn stable_conflict_filter_keeps_its_rect_and_its_neighbours() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(1600.0, 900.0), 1.0),
        (egui::vec2(1093.0 / 1.5, 614.0 / 1.5), 1.5),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .with_pixels_per_point(scale)
            .build_ui_state(by_operation::draw, state());
        h.run();
        let before = h.get_by_label("重なりだけ表示").rect();
        let neighbour = h.get_by_label("入力の種類で絞り込む").rect();
        assert!(
            h.get_by_label("重なりだけ表示")
                .accesskit_node()
                .is_disabled()
        );
        for count in [2, 12] {
            let s = h.state_mut();
            for &a in KeyAction::all()
                .iter()
                .filter(|a| a.is_user_facing() && a.context() == crate::keymap::KeyContext::Grid)
                .take(count)
            {
                s.settings
                    .keymap
                    .set_override_chords(a, vec![Chord::key(KeyName::F13)]);
            }
            h.run();
            assert_eq!(h.get_by_label("重なりだけ表示").rect(), before);
            assert_eq!(h.get_by_label("入力の種類で絞り込む").rect(), neighbour);
        }
        h.get_by_label("重なりだけ表示").click();
        h.run();
        assert_eq!(h.get_by_label("重なりだけ表示").rect(), before);
        assert_eq!(h.state().operation_view.filters.input_filter, 5);
    }
}

#[test]
fn stable_recorder_notices_keep_the_reset_button_and_window_in_place() {
    use egui_kittest::kittest::Queryable;
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(1600.0, 900.0)] {
        let mut s = state();
        s.operation_view.input_screen = Some(Screen::Image);
        s.settings.ring_shortcuts.mouse_gestures_image.bindings = vec![
            MouseGestureBinding::new(vec![D::Up], RingActionId::None),
            MouseGestureBinding::new(vec![D::Down], RingActionId::None),
        ];
        by_input::record(&mut s, Some(1));
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .build_ui_state(
                |ui, s| controls::draw_mouse_gesture_recorder_dialog(ui.ctx(), s),
                s,
            );
        h.run();
        let before = h.get_by_label("やり直し").rect();
        let canvas = h.get_by_label("ジェスチャを描く領域").rect();
        let recorder = h.state_mut().operation_edit.recorder_mut().unwrap();
        recorder.pattern = vec![D::Up];
        recorder.error = Some("長いエラーの全文を読み上げとホバーで確認します。".repeat(12));
        h.run();
        assert_eq!(h.get_by_label("やり直し").rect(), before);
        assert_eq!(h.get_by_label("ジェスチャを描く領域").rect(), canvas);
        h.get_by_label("やり直し").click();
        h.run();
        assert_eq!(h.get_by_label("やり直し").rect(), before);
        assert_eq!(h.get_by_label("ジェスチャを描く領域").rect(), canvas);
    }
}

fn operation_list_editor_layout(ctx: &egui::Context) -> (egui::Rect, egui::Rect, f32, egui::Rect) {
    let (list, editor, offset) = ctx.data(|d| {
        (
            d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::unique("operation_scroll_geometry"))
                .unwrap()
                .0,
            d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_frame"))
                .unwrap(),
            d.get_temp::<(f32, f32, f32)>(egui::Id::unique("operation_scroll_sample"))
                .unwrap()
                .0,
        )
    });
    (
        list,
        editor,
        offset,
        ctx.memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
            .unwrap(),
    )
}

#[test]
fn reserved_editor_keeps_clicked_top_middle_bottom_and_partial_rows_in_place() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1600.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        for position in 0..4 {
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = true;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .with_pixels_per_point(scale)
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run();
            h.get_by_label("操作を選ぶと、ここで割り当てを変えられます。表の薄い割り当ては、今の右ドラッグなどの設定では働きません");
            if position == 3 {
                // Some heights end exactly between rows, so scroll until a row is cut.
                let list = operation_list_editor_layout(&h.ctx).0;
                let cut = h.query_all_by_label_contains("操作を選ぶ:").any(|n| {
                    n.rect().bottom() > list.bottom() && n.rect().top() < list.bottom() - 1.0
                });
                if !cut {
                    h.event(egui::Event::PointerMoved(list.center()));
                    h.event(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -12.0),
                        source: egui::MouseWheelSource::Wheel,
                        phase: egui::TouchPhase::Move,
                        modifiers: Default::default(),
                    });
                    // The row under the pointer opens its hint, which takes a few more frames.
                    h.run_steps(8);
                }
            }
            let before = operation_list_editor_layout(&h.ctx);
            let ok = h.get_by_label("  OK  ").rect();
            let cancel = h.get_by_label("キャンセル").rect();
            let mut rows: Vec<_> = h
                .query_all_by_label_contains("操作を選ぶ:")
                .filter(|n| n.rect().intersect(before.0).height() > 1.0)
                .map(|n| (n.accesskit_node().label().unwrap().to_owned(), n.rect()))
                .collect();
            rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
            let chosen = match position {
                0 => &rows[0],
                1 => &rows[rows.len() / 2],
                2 => rows
                    .iter()
                    .rev()
                    .find(|(_, r)| before.0.contains_rect(*r))
                    .unwrap(),
                _ => rows
                    .iter()
                    .find(|(_, r)| r.bottom() > before.0.bottom())
                    .expect("partially visible bottom row"),
            };
            let (name, rect) = chosen.clone();
            let pos = rect.intersect(before.0).center();
            h.event(egui::Event::PointerMoved(pos));
            h.input_mut()
                .events
                .extend([true, false].map(|pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }));
            h.run_steps(1);
            for settled in [false, true] {
                if settled {
                    h.run();
                }
                assert_eq!(operation_list_editor_layout(&h.ctx), before);
                assert_eq!(h.get_by_label(&name).rect(), rect);
                assert_eq!(h.get_by_label("  OK  ").rect(), ok);
                assert_eq!(h.get_by_label("キャンセル").rect(), cancel);
                assert!(
                    h.query_by_label("操作を選ぶと、ここで割り当てを変えられます。表の薄い割り当ては、今の右ドラッグなどの設定では働きません")
                        .is_none()
                );
                let s = h.state().operation_customize_state.as_ref().unwrap();
                assert!(s.operation_view.selected.is_some());
                assert!(!s.operation_view.reveal_selected);
                assert!(
                    h.ctx
                        .data(|d| d.get_temp::<EditorOrderGeometry>(egui::Id::unique(
                            "operation_editor_order"
                        )))
                        .is_some()
                );
            }
            stage5_search!(h, "操作を検索", "no operation matches this phrase");
            assert!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .operation_view
                    .selected
                    .is_none()
            );
            assert_eq!(h.query_all_by_label_contains("操作を選ぶ:").count(), 0);
            h.get_by_label("操作を選ぶと、ここで割り当てを変えられます。表の薄い割り当ては、今の右ドラッグなどの設定では働きません");
            let empty = operation_list_editor_layout(&h.ctx);
            assert_eq!(empty.0, before.0);
            assert_eq!(empty.1, before.1);
            h.get_by_label("クリア").click();
            h.run();
            let cleared = operation_list_editor_layout(&h.ctx);
            assert_eq!(cleared.0, before.0);
            assert_eq!(cleared.1, before.1);
            h.get_by_label("操作を選ぶと、ここで割り当てを変えられます。表の薄い割り当ては、今の右ドラッグなどの設定では働きません");
            assert!(
                h.query_all_by_label_contains("操作を選ぶ:")
                    .next()
                    .is_some()
            );
        }
    }
}

#[test]
fn conflict_peer_navigation_still_reveals_a_row_outside_the_reserved_list() {
    use egui_kittest::kittest::Queryable;
    let mut h = actual_dialog!();
    let source = KeyAction::GridCopyFiles;
    let peer = KeyAction::GridScriptSlot10;
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    for key in [source, peer] {
        s.settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::F13)]);
    }
    let target = controls::OperationOverviewTarget::Key(source);
    s.operation_view.selected = Some(target.clone());
    by_operation::select_targets(s, &target);
    s.operation_view.reveal_selected = true;
    h.run();
    let before = operation_list_editor_layout(&h.ctx);
    let ok = h.get_by_label("  OK  ").rect();
    let peer_prefix = format!(
        "操作を選ぶ: {} / {}",
        peer.context().description(),
        row_owner::key_label(peer)
    );
    assert!(
        h.query_all_by_label_contains(&peer_prefix)
            .all(|n| !before.0.intersects(n.rect()))
    );
    let button = format!(
        "相手を開く: {}",
        controls::contextual_key_action_label(peer)
    );
    h.get_by_label(&button).scroll_to_me();
    h.run();
    h.get_by_label(&button).click();
    h.run();
    let after = operation_list_editor_layout(&h.ctx);
    assert_ne!(after.2, before.2);
    assert_eq!(after.0.top(), before.0.top());
    assert_eq!(after.3, before.3);
    assert_eq!(h.get_by_label("  OK  ").rect(), ok);
    assert!(after.1.height() > before.1.height());
    let row = h
        .query_all_by_label_contains(&peer_prefix)
        .find(|n| after.0.contains_rect(n.rect()))
        .expect("peer must be visible");
    assert!(after.0.contains_rect(row.rect()));
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .selected,
        Some(controls::OperationOverviewTarget::Key(peer))
    );
}

#[test]
fn candidate_order_survives_confirmation_accept_and_cancel_for_screen_and_group() {
    use egui_kittest::kittest::Queryable;
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(1600.0, 900.0)] {
        for grouped in [false, true] {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            let input = Input::Ring(RingDirection::Up);
            s.operation_view.input = input.clone();
            s.operation_view.filters.candidate_search = "ウィンドウ".into();
            for &screen in model::PRIMARY {
                model::write(
                    &mut s.settings.ring_shortcuts,
                    screen,
                    &input,
                    Some(RingActionId::MinimizeWindow),
                );
            }
            let target = if grouped {
                model::CandidateTarget::Grouped
            } else {
                Screen::Grid.into()
            };
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    move |ui, s: &mut PreferencesState| {
                        s.refresh_operation_revision();
                        if s.operation_edit.proposal().is_some() {
                            confirmation(ui, s);
                            return;
                        }
                        let input = s.operation_view.input.clone();
                        let current = if grouped {
                            model::common(&s.settings.ring_shortcuts, &input, s.assignment_screens)
                        } else {
                            Some(
                                model::resolved(
                                    &s.settings.ring_shortcuts,
                                    Screen::Grid,
                                    &input,
                                    s.assignment_screens,
                                )
                                .action,
                            )
                        };
                        if let Some(Some(action)) =
                            candidates::draw(ui, s, target, &input, current.as_ref(), None)
                        {
                            let targets = if grouped {
                                model::PRIMARY
                            } else {
                                &[Screen::Grid]
                            };
                            propose(s, input, action, targets, grouped);
                        }
                    },
                    s,
                );
            h.run();
            let rows = candidates::build_rows(target, route::AssignmentInput::Ring, ALL_SCREENS);
            let name = |action: &RingActionId| {
                let row = rows.iter().find(|r| r.matches(Some(action))).unwrap();
                candidates::assignment_name(target.screen(), grouped, &row.accessible)
            };
            let min = name(&RingActionId::MinimizeWindow);
            let max = name(&RingActionId::ToggleMaximize);
            let min_rect = h.get_by_label(&min).rect();
            let max_rect = h.get_by_label(&max).rect();
            assert!(min_rect.top() < max_rect.top());
            h.get_by_label(&max).click();
            h.run();
            h.get_by_label("やめる").click();
            h.run();
            assert_eq!(h.get_by_label(&max).rect(), max_rect);
            assert_eq!(h.get_by_label(&min).rect(), min_rect);
            h.get_by_label(&max).click();
            h.run();
            h.get_by_label(if grouped {
                "変更する"
            } else {
                "入れ替える"
            })
            .click();
            h.run();
            assert_eq!(h.get_by_label(&max).rect(), max_rect);
            assert_eq!(h.get_by_label(&min).rect(), min_rect);
            assert_eq!(
                h.get_by_label(&max).accesskit_node().toggled(),
                Some(if grouped {
                    egui::accesskit::Toggled::False
                } else {
                    egui::accesskit::Toggled::True
                })
            );
        }
    }
}

#[test]
fn operation_reset_confirmation_is_modal_visible_and_cancels_without_writing() {
    use egui_kittest::kittest::Queryable;
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(1600.0, 900.0)] {
        for finish in ["やめる", "Esc", "既定に戻す"] {
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = true;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run();
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            s.operation_tab = OperationCustomizeTab::Settings;
            s.settings.gamepad_enabled = false;
            s.settings
                .keymap
                .set_override_chords(KeyAction::GridCopyFiles, vec![Chord::key(KeyName::F13)]);
            let before = crate::operation_customize_share::OperationCustomizeBundle::from_settings(
                &s.settings,
            );
            let mut before = serde_json::to_value(before).unwrap();
            before.as_object_mut().unwrap().remove("exported_at");
            h.run();
            h.get_by_label("操作の設定をすべて既定に戻す")
                .scroll_to_me();
            h.run();
            h.get_by_label("操作の設定をすべて既定に戻す").click();
            h.run();
            assert!(h.state().operation_customize_reset_confirm_visible());
            assert_eq!(
                h.state().modal_dialog_block_reason(),
                Some("operation_customize_reset_confirm")
            );
            assert!(h.get_by_label("  OK  ").accesskit_node().is_disabled());
            for label in [
                "操作の設定をすべて既定に戻しますか。",
                "既定に戻す",
                "やめる",
            ] {
                assert!(
                    h.ctx
                        .content_rect()
                        .contains_rect(h.get_by_label(label).rect())
                );
            }
            if finish == "Esc" {
                h.key_press(egui::Key::Escape);
            } else {
                h.get_by_label(finish).click();
            }
            h.run();
            assert!(!h.state().operation_customize_reset_confirm_visible());
            assert!(h.state().show_operation_customize);
            let s = h.state().operation_customize_state.as_ref().unwrap();
            if finish == "既定に戻す" {
                assert!(s.settings.keymap.overrides.is_empty());
                assert!(s.settings.gamepad_enabled);
            } else {
                let mut after = serde_json::to_value(
                    crate::operation_customize_share::OperationCustomizeBundle::from_settings(
                        &s.settings,
                    ),
                )
                .unwrap();
                after.as_object_mut().unwrap().remove("exported_at");
                assert_eq!(after, before);
            }
        }
    }
}

#[test]
fn inline_key_fields_and_pinned_actions_are_visible_without_scrolling() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.5),
        (egui::vec2(1600.0, 900.0), 1.0),
    ] {
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .with_pixels_per_point(scale)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run();
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        let target = controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
        s.operation_view.selected = Some(target.clone());
        by_operation::select_targets(s, &target);
        h.run();
        let frame = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_frame")))
            .unwrap();
        let add = h.get_by_label("キーを追加").rect();
        h.get_by_label("キーを追加").click();
        h.run();
        let normal = frame;
        let frame = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_frame")))
            .unwrap();
        if size.y > 614.0 {
            assert!(frame.height() > normal.height());
        } else {
            assert!(frame.height() >= normal.height());
        }
        assert_eq!(frame.bottom(), normal.bottom());
        let spacing = h
            .ctx
            .data(|d| d.get_temp::<f32>(egui::Id::unique("operation_height_spacing")))
            .unwrap();
        let minimum_rows = 5.0;
        if size.y > 614.0 {
            assert!(
                operation_list_editor_layout(&h.ctx).0.height()
                    >= minimum_rows * (ROW_HEIGHT + spacing) - spacing
            );
        }
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label("  OK  ").rect())
        );

        assert_eq!(
            h.get_by_label("キーを追加").rect(),
            add.translate(egui::vec2(0.0, frame.top() - normal.top()))
        );
        let viewport = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_viewport")))
            .unwrap();
        assert!(viewport.contains_rect(h.get_by_label("キー 1").rect()));
        let apply = h.get_by_label("キーの変更を適用").rect();
        assert!(frame.contains_rect(apply));
        h.get_by_label("Ctrl").scroll_to_me();
        h.run();
        assert_eq!(h.get_by_label("キーの変更を適用").rect(), apply);
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        let mut p = model::Proposal::new(
            &s.settings.ring_shortcuts,
            Input::Button(MouseButtonSlot::Back),
            RingActionId::MinimizeWindow,
            model::PRIMARY,
            ALL_SCREENS,
            false,
        );
        p.changes = (0..20).flat_map(|_| p.changes.clone()).collect();
        s.operation_edit.set_proposal(Some(p));
        h.run();
        for label in ["入れ替える", "やめる"] {
            assert!(normal.contains_rect(h.get_by_label(label).rect()));
        }
    }
}

#[test]
fn input_changes_clear_candidate_filters_but_screen_changes_and_reselection_keep_them() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.input = Input::Ring(RingDirection::Up);
    s.operation_view.filters.candidate_search = "no match".into();
    s.operation_view.filters.candidate_key_search = "F24".into();
    s.operation_view.filters.candidate_category = "表示".into();
    s.operation_view.filters.candidate_context = Some(crate::keymap::KeyContext::Grid);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(by_input::draw, s);
    h.run();
    h.get_by_label(&format!(
        "リングの方向を選ぶ: 一覧・画像・動画 / {}",
        RingDirection::Up.label()
    ))
    .click();
    h.run();
    assert_eq!(
        h.state().operation_view.filters.candidate_search,
        "no match"
    );
    edit::switch_candidate_target(
        h.state_mut(),
        Input::Ring(RingDirection::Up),
        Some(Screen::Image),
    );
    h.run();
    assert_eq!(h.state().operation_view.filters.candidate_category, "表示");
    h.get_by_label(&format!(
        "リングの方向を選ぶ: 画像 / {}",
        RingDirection::Down.label()
    ))
    .click();
    h.run();
    let f = &h.state().operation_view.filters;
    assert!(
        f.candidate_search.is_empty()
            && f.candidate_key_search.is_empty()
            && f.candidate_category.is_empty()
    );
    assert_eq!(f.candidate_context, Some(crate::keymap::KeyContext::Grid));
}

#[test]
fn grouped_duplicate_candidates_include_their_owner_place_in_accessible_names() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    s.operation_view.filters.candidate_search = "編集内容をコピー".into();
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(
            |ui, s| {
                let _ = candidates::draw(
                    ui,
                    s,
                    model::CandidateTarget::Grouped,
                    &Input::Button(MouseButtonSlot::Back),
                    None,
                    None,
                );
            },
            s,
        );
    h.run();
    h.get_by_label("まとめて割り当てる: 編集内容をコピー / 一覧");
    h.get_by_label("まとめて割り当てる: 編集内容をコピー / 画像");
}

#[test]
fn unified_candidate_label_is_found_by_both_current_and_legacy_names() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    s.operation_view.filters.candidate_search = "スライドショー".into();
    let name = row_owner::label(&RingActionId::ImageSlideshow, Screen::Image);
    assert_eq!(
        name,
        crate::keymap::compact_key_action_label(KeyAction::FsSlideshow)
    );
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(
            |ui, s| {
                let _ = candidates::draw(
                    ui,
                    s,
                    Screen::Image,
                    &Input::Button(MouseButtonSlot::Back),
                    None,
                    None,
                );
            },
            s,
        );
    h.run();
    h.get_by_label(&candidates::assignment_name(Screen::Image, false, &name));
    h.state_mut().operation_view.filters.candidate_search = name.clone();
    h.run();
    h.get_by_label(&candidates::assignment_name(Screen::Image, false, &name));
}

#[test]
fn selectable_candidate_accessible_names_are_unique_on_every_screen_and_input() {
    let mut collisions = Vec::new();
    let targets: Vec<_> = Screen::all()
        .map(model::CandidateTarget::Screen)
        .chain([
            model::CandidateTarget::Grouped,
            model::CandidateTarget::EditCommon,
        ])
        .collect();
    for target in targets {
        for input in route::AssignmentInput::all() {
            if target == model::CandidateTarget::EditCommon
                && input != route::AssignmentInput::Gesture
            {
                continue;
            }
            let physical = match input {
                route::AssignmentInput::MouseButton => Input::Button(MouseButtonSlot::Back),
                route::AssignmentInput::Ring => Input::Ring(RingDirection::Up),
                route::AssignmentInput::Gesture => Input::Gesture(vec![D::Up]),
            };
            let rows = candidates::build_rows(target, input, ALL_SCREENS);
            for (i, row) in rows.iter().enumerate() {
                let selectable =
                    row.result.is_ok() && target.allows(&row.action, &physical, ALL_SCREENS);
                for other in rows.iter().skip(i + 1) {
                    let other_selectable = other.result.is_ok()
                        && target.allows(&other.action, &physical, ALL_SCREENS);
                    if (selectable || other_selectable) && row.accessible == other.accessible {
                        collisions.push(format!(
                            "{target:?}/{input:?}: {} ({selectable}) / {} ({other_selectable}) => {}",
                            row.action.as_str(), other.action.as_str(), row.accessible
                        ));
                    }
                }
            }
        }
    }
    assert!(
        collisions.is_empty(),
        "duplicate candidate names:\n{}",
        collisions.join("\n")
    );
}

#[test]
fn crop_screen_and_edit_right_click_explanations_match_the_selected_mode() {
    use egui_kittest::kittest::Queryable;
    assert_eq!(Screen::Crop.label(), "切り取り");
    assert_eq!(Screen::Crop.name(), "crop");
    for mode in [
        crate::ring_shortcut::RightDragMode::Disabled,
        crate::ring_shortcut::RightDragMode::MouseGesture,
    ] {
        let mut s = state();
        s.settings
            .ring_shortcuts
            .set_right_drag_mode(RightDragContext::EditMode, mode);
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1600.0, 900.0))
            .build_ui_state(controls::page_right_drag_modes, s);
        h.run();
        let allowed = h
            .state()
            .settings
            .ring_shortcuts
            .edit_secondary_click_allowed();
        h.get_by_label(if allowed {
            "編集の操作に使う (多角形の確定など)"
        } else {
            "消しゴム・隠蔽加工では使わない (多角形は始点のクリックか Enter で確定)"
        });
        let texts = stage10_painted_texts(egui::vec2(1600.0, 900.0), 1.0, |ui| {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            s.operation_view.filters.filter_screen = Some(Screen::Crop);
            by_operation::filters(ui, &mut s);
        });
        // Screen names in the selector are the screen table's labels (the menu opens separately).
        assert!(texts.iter().any(|(t, _)| t == "画面: 切り取り"));
    }
}

#[test]
fn favorite_native_row_reports_only_edit_screens_instead_of_image() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let target = controls::OperationOverviewTarget::Ring {
        context: RingShortcutContext::ImageFullscreen,
        action: RingActionId::CycleFavorite,
    };
    let screens = model::display_screens(&s);
    let accepted: Vec<_> = screens
        .iter()
        .copied()
        .filter(|&screen| {
            route::AssignmentInput::all()
                .iter()
                .any(|&i| row_owner::accepts(&target, screen, i, ALL_SCREENS))
        })
        .collect();
    assert_eq!(
        accepted,
        Screen::all().filter(|s| s.is_edit()).collect::<Vec<_>>()
    );
    assert!(!accepted.contains(&Screen::Image));
    assert!(!accepted.contains(&Screen::PageOverview));
    assert!(
        Screen::all()
            .filter(|s| s.is_edit())
            .all(|s| accepted.contains(&s))
    );
    s.operation_view.filters.command_filter = "お気に入りを選ぶ".into();
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(by_operation::draw, s);
    h.run();
    h.get_by_label("操作を選ぶ: 編集画面 / お気に入りを選ぶ")
        .click();
    h.run();
    h.get_by_label("編集画面");
    for screen in [Screen::Image, Screen::PageOverview, Screen::Crop] {
        h.state_mut().operation_view.filters.filter_screen = Some(screen);
        h.run();
        assert_eq!(
            h.query_by_label("操作を選ぶ: 編集画面 / お気に入りを選ぶ")
                .is_some(),
            screen.is_edit()
        );
    }
}

#[test]
fn selecting_another_keyboard_input_clears_only_candidate_search_filters() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.input = Input::Keyboard;
    s.operation_view.key_input = "F13".into();
    s.operation_view.filters.candidate_search = "missing".into();
    s.operation_view.filters.candidate_key_search = "F23".into();
    s.operation_view.filters.candidate_category = "表示".into();
    s.operation_view.filters.candidate_context = Some(crate::keymap::KeyContext::Grid);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(by_input::draw, s);
    h.run();
    stage5_search!(h, "操作を決めるキーの組み合わせ", "F24");
    let f = &h.state().operation_view.filters;
    assert!(
        f.candidate_search.is_empty()
            && f.candidate_key_search.is_empty()
            && f.candidate_category.is_empty()
    );
    assert_eq!(f.candidate_context, Some(crate::keymap::KeyContext::Grid));
}

#[test]
fn unsupported_saved_native_row_keeps_its_legacy_place_label() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    s.settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::ImageSlideshow;
    s.operation_view.filters.command_filter = "スライドショー".into();
    let target = controls::OperationOverviewTarget::Ring {
        context: RingShortcutContext::Grid,
        action: RingActionId::ImageSlideshow,
    };
    assert_eq!(
        row_owner::place(&target, &[], ALL_SCREENS),
        RingShortcutContext::Grid.label()
    );
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(by_operation::draw, s);
    h.run();
    h.get_by_label("操作を選ぶ: 一覧 / スライドショーの再生または停止");
}

#[test]
fn select_all_is_found_by_description_and_compact_name_in_both_assignment_tabs() {
    use egui_kittest::kittest::Queryable;
    for query in ["チェック可能", "全チェック"] {
        for candidate_view in [false, true] {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            s.operation_view.filters.filter_screen = Some(Screen::Grid);
            s.operation_view.filters.command_filter = query.into();
            s.operation_view.filters.candidate_search = query.into();
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1600.0, 900.0))
                .build_ui_state(
                    move |ui, s| {
                        if candidate_view {
                            let _ = candidates::draw(
                                ui,
                                s,
                                Screen::Grid,
                                &Input::Button(MouseButtonSlot::Back),
                                None,
                                None,
                            );
                        } else {
                            by_operation::draw(ui, s);
                        }
                    },
                    s,
                );
            h.run();
            let name = if candidate_view {
                candidates::assignment_name(Screen::Grid, false, "表示中を全チェック")
            } else {
                "操作を選ぶ: 一覧 / 表示中を全チェック".into()
            };
            h.get_by_label(&name);
        }
    }
}

#[test]
fn grouped_alias_candidates_share_one_row_current_marker_and_canonical_writes() {
    use egui_kittest::kittest::Queryable;
    let target = model::CandidateTarget::Grouped;
    let input = Input::Ring(RingDirection::Up);
    for (narrow, broad) in [
        (
            RingActionId::ImageHome,
            RingActionId::Key(KeyAction::FsJumpFirst),
        ),
        (
            RingActionId::ImageEnd,
            RingActionId::Key(KeyAction::FsJumpLast),
        ),
        (
            RingActionId::ToggleDetachedViewer,
            RingActionId::Key(KeyAction::ToggleDetachedViewerMode),
        ),
        (
            RingActionId::ImageToggleMetadata,
            RingActionId::Key(KeyAction::FsToggleMetadata),
        ),
    ] {
        let rows = candidates::build_rows(target, input.kind(), ALL_SCREENS);
        let matching: Vec<_> = rows
            .iter()
            .filter(|r| r.result.is_ok() && (r.matches(Some(&narrow)) || r.matches(Some(&broad))))
            .collect();
        assert_eq!(matching.len(), 1, "{narrow:?}/{broad:?}");
        let kept = matching[0].action.clone();
        assert!(matching[0].matches(Some(&narrow)) && matching[0].matches(Some(&broad)));
        let name = candidates::assignment_name(target.screen(), true, &matching[0].accessible);
        for current in [narrow.clone(), broad.clone()] {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            for &screen in model::PRIMARY {
                s.settings
                    .ring_shortcuts
                    .profile_mut(route::legacy_context(screen))
                    .slots[RingDirection::Up.slot_index()] = current.clone();
            }
            assert_eq!(
                model::common(&s.settings.ring_shortcuts, &input, ALL_SCREENS),
                Some(current.clone())
            );
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1600.0, 900.0))
                .build_ui_state(
                    |ui, data: &mut (PreferencesState, RingActionId)| {
                        if data.0.operation_edit.proposal().is_some() {
                            confirmation(ui, &mut data.0);
                            return;
                        }
                        let input = Input::Ring(RingDirection::Up);
                        let current =
                            model::common(&data.0.settings.ring_shortcuts, &input, ALL_SCREENS);
                        if let Some(Some(action)) = candidates::draw(
                            ui,
                            &mut data.0,
                            model::CandidateTarget::Grouped,
                            &input,
                            current.as_ref(),
                            None,
                        ) {
                            propose(&mut data.0, input, action, model::PRIMARY, true);
                        }
                    },
                    (s, current),
                );
            h.run();
            assert_eq!(
                h.get_by_label(&name).accesskit_node().toggled(),
                Some(egui::accesskit::Toggled::True)
            );
            let first = h
                .query_all_by_label_contains("まとめて割り当てる:")
                .filter(|n| {
                    n.accesskit_node().label().as_deref() != Some("まとめて割り当てる: なし")
                })
                .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
                .unwrap();
            assert_eq!(
                first.accesskit_node().label().as_deref(),
                Some(name.as_str())
            );
            h.get_by_label(&name).click();
            h.run();
            h.get_by_label("変更する").click();
            h.run();
            for &screen in model::PRIMARY {
                if model::CandidateTarget::Screen(screen).allows(&kept, &input, ALL_SCREENS) {
                    let expected = route::canonical(kept.clone(), screen, input.kind());
                    assert_eq!(
                        model::resolved(
                            &h.state().0.settings.ring_shortcuts,
                            screen,
                            &input,
                            ALL_SCREENS
                        )
                        .action,
                        expected
                    );
                }
            }
        }
    }
    let rows = candidates::build_rows(target, input.kind(), ALL_SCREENS);
    let rotation: Vec<_> = rows
        .iter()
        .filter(|r| {
            r.result.is_ok()
                && [
                    KeyAction::GridRotateCw,
                    KeyAction::FsRotateCw,
                    KeyAction::VideoRotateCw,
                ]
                .iter()
                .any(|&key| row_owner::key(&r.action, Screen::Image) == Some(key))
        })
        .collect();
    assert_eq!(rotation.len(), 3);
}

#[test]
fn legacy_v660_and_shared_alias_assignments_survive_unedited_ok_and_keep_resolved_routes() {
    use crate::operation_customize_share as share;
    use egui_kittest::kittest::Queryable;
    fn assignments(r: &RingShortcutSettings) -> serde_json::Value {
        let value = serde_json::to_value(r).unwrap();
        serde_json::json!({
            "image": value["image"],
            "mouse_buttons_image": value["mouse_buttons_image"],
            "mouse_gestures_image": value["mouse_gestures_image"],
        })
    }
    fn routes(
        r: &RingShortcutSettings,
        inputs: &[Input],
    ) -> Vec<(RingActionId, Result<route::Route, route::Unavailable>)> {
        Screen::all()
            .flat_map(|screen| {
                inputs.iter().map(move |input| {
                    let resolved = route::resolve(r, screen, input.slot(), ALL_SCREENS);
                    let assigned = if resolved.source == route::AssignmentSource::Screen {
                        route::assigned_route(&resolved.action, screen, input.kind(), ALL_SCREENS)
                    } else {
                        route::inherited_route(&resolved.action, screen, input.kind(), ALL_SCREENS)
                    };
                    (resolved.action, assigned.execution)
                })
            })
            .collect()
    }
    for old in [
        RingActionId::ImageHome,
        RingActionId::ImageEnd,
        RingActionId::ToggleDetachedViewer,
        RingActionId::ImageToggleMetadata,
    ] {
        for shared in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            // Shipped v6.6.0 fields and old IDs, without added-screen assignments.
            let mut json = serde_json::to_value(RingShortcutSettings::default()).unwrap();
            json["image"]["slots"][RingDirection::Up.slot_index()] =
                serde_json::json!(old.as_str());
            json["mouse_buttons_image"]["back"] = serde_json::json!(old.as_str());
            json["mouse_gestures_image"]["bindings"] = serde_json::json!([
                {"pattern": ["up"], "action": old.as_str()}
            ]);
            app.settings.ring_shortcuts = serde_json::from_value(json).unwrap();
            let original = assignments(&app.settings.ring_shortcuts);
            let inputs = [
                Input::Button(MouseButtonSlot::Back),
                Input::Ring(RingDirection::Up),
                Input::Gesture(vec![D::Up]),
            ];
            let expected_routes = routes(&app.settings.ring_shortcuts, &inputs);
            if shared {
                let mut bundle = share::OperationCustomizeBundle::from_settings(&app.settings);
                bundle.app_version = "6.6.0".into();
                let parsed = share::parse_json(&share::to_json(&bundle).unwrap()).unwrap();
                parsed.bundle.apply_to(&mut app.settings);
                assert_eq!(
                    assignments(&app.settings.ring_shortcuts),
                    original,
                    "shared {old:?}"
                );
                assert_eq!(
                    routes(&app.settings.ring_shortcuts, &inputs),
                    expected_routes
                );
            }
            app.show_operation_customize = true;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1600.0, 900.0))
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run();
            for input in &inputs {
                let s = h.state_mut().operation_customize_state.as_mut().unwrap();
                change_tab(s, OperationCustomizeTab::Input);
                edit::switch_candidate_target(s, input.clone(), Some(Screen::Image));
                h.run();
                let rows = candidates::build_rows(Screen::Image.into(), input.kind(), ALL_SCREENS);
                let row = rows.iter().find(|r| r.matches(Some(&old))).unwrap();
                let name = candidates::assignment_name(Screen::Image, false, &row.accessible);
                assert_eq!(
                    h.get_by_label(&name).accesskit_node().toggled(),
                    Some(egui::accesskit::Toggled::True)
                );
                let draft = &h
                    .state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ring_shortcuts;
                assert_eq!(assignments(draft), original);
                assert_eq!(routes(draft, &inputs), expected_routes);
                assert_eq!(
                    model::description(draft, Screen::Image, input, ALL_SCREENS),
                    row_owner::label(&old, Screen::Image)
                );
                assert!(model::common(draft, input, ALL_SCREENS).is_none());
                let s = h.state_mut().operation_customize_state.as_mut().unwrap();
                edit::switch_candidate_target(s, input.clone(), None);
                h.run();
                assert_eq!(
                    h.query_all_by_label_contains("まとめて割り当てる:")
                        .filter(|n| n.accesskit_node().toggled()
                            == Some(egui::accesskit::Toggled::True))
                        .count(),
                    0
                );
            }
            h.get_by_label("  OK  ").click();
            h.run();
            assert!(!h.state().show_operation_customize);
            assert_eq!(
                assignments(&h.state().settings.ring_shortcuts),
                original,
                "OK {old:?}/{shared}"
            );
            assert_eq!(
                routes(&h.state().settings.ring_shortcuts, &inputs),
                expected_routes
            );
            let db = crate::settings_db::SettingsDb::open(h.state().tmp.path()).unwrap();
            let persisted = db.load_into_settings().unwrap();
            assert_eq!(
                assignments(&persisted.ring_shortcuts),
                original,
                "saved {old:?}/{shared}"
            );
            assert_eq!(routes(&persisted.ring_shortcuts, &inputs), expected_routes);
        }
    }
}

#[test]
fn capture_and_remove_buttons_and_pinned_actions_stay_fixed_through_wait_cancel_notice_and_error() {
    use egui_kittest::kittest::Queryable;
    for size in [egui::vec2(1600.0, 900.0), egui::vec2(1093.0, 614.0)] {
        for scale in [1.0, 1.5, 2.0] {
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = true;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .with_pixels_per_point(scale)
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run();
            let action = KeyAction::GridCopyFiles;
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            let target = controls::OperationOverviewTarget::Key(action);
            s.operation_view.selected = Some(target.clone());
            by_operation::select_targets(s, &target);
            h.run();
            h.get_by_label("キーを追加").click();
            h.run();
            let capture = h.get_all_by_label("押して入力").next().unwrap().rect();
            let remove_name = format!("{}のキー1を外す", row_owner::key_label(action));
            let remove = h.get_by_label(&remove_name).rect();
            let labels = ["キーの変更を適用", "既定に戻す", "変更せずに閉じる"];
            let pinned = labels.map(|label| h.get_by_label(label).rect());
            h.get_all_by_label("押して入力").next().unwrap().click();
            h.run();
            assert_eq!(h.get_by_label("入力待ち...").rect(), capture);
            assert_eq!(h.get_by_label(&remove_name).rect(), remove);
            h.key_press(egui::Key::Escape);
            h.run();
            assert_eq!(
                h.get_all_by_label("押して入力").next().unwrap().rect(),
                capture
            );
            assert_eq!(h.get_by_label(&remove_name).rect(), remove);
            for (label, rect) in labels.iter().zip(pinned) {
                assert_eq!(h.get_by_label(label).rect(), rect);
            }
            h.get_by_label(&remove_name).click();
            h.run();
            assert!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .command_edit_notice
                    .is_some()
            );
            for (label, rect) in labels.iter().zip(pinned) {
                assert_eq!(h.get_by_label(label).rect(), rect);
            }
            h.state_mut()
                .operation_customize_state
                .as_mut()
                .unwrap()
                .command_edit_error = Some("キーの指定が正しくありません。".into());
            h.run();
            for (label, rect) in labels.iter().zip(pinned) {
                assert_eq!(h.get_by_label(label).rect(), rect);
            }
            assert_eq!(
                h.get_all_by_label("押して入力").next().unwrap().rect(),
                capture
            );
            assert_eq!(h.get_by_label(&remove_name).rect(), remove);
        }
    }
}

#[test]
fn removing_a_key_without_a_prior_capture_moves_nothing() {
    use egui_kittest::kittest::Queryable;
    for size in [egui::vec2(1600.0, 900.0), egui::vec2(1093.0, 614.0)] {
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run();
        let action = KeyAction::GridCopyFiles;
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        let target = controls::OperationOverviewTarget::Key(action);
        s.operation_view.selected = Some(target.clone());
        by_operation::select_targets(s, &target);
        h.run();
        h.get_by_label("キーを追加").click();
        h.run();
        let remove = format!("{}のキー1を外す", row_owner::key_label(action));
        let names = [
            remove.as_str(),
            "キーの変更を適用",
            "既定に戻す",
            "変更せずに閉じる",
            "  OK  ",
            "キャンセル",
        ];
        let before = names.map(|name| h.get_by_label(name).rect());
        h.get_by_label(&remove).click();
        h.run();
        h.run();
        assert!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .command_edit_notice
                .is_some()
        );
        for (name, rect) in names.iter().zip(before) {
            assert_eq!(h.get_by_label(name).rect(), rect, "{size:?}: {name}");
        }
    }
}

#[test]
fn history_names_match_across_primary_grouped_and_left_summary_and_keep_legacy_search() {
    use egui_kittest::kittest::Queryable;
    for (action, expected, legacy) in [
        (
            RingActionId::GridHistoryBack,
            "フォルダ履歴を戻る",
            "フォルダ履歴 戻る",
        ),
        (
            RingActionId::GridHistoryForward,
            "フォルダ履歴を進む",
            "フォルダ履歴 進む",
        ),
    ] {
        for target in [
            Screen::Grid.into(),
            Screen::Image.into(),
            Screen::Video.into(),
            model::CandidateTarget::Grouped,
        ] {
            assert_eq!(row_owner::label(&action, target.screen()), expected);
            let input = Input::Button(MouseButtonSlot::Back);
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            s.operation_view.input = input.clone();
            for &screen in model::PRIMARY {
                model::write(
                    &mut s.settings.ring_shortcuts,
                    screen,
                    &input,
                    Some(action.clone()),
                );
            }
            assert_eq!(by_input::summary(&mut s, &input), expected);
            s.operation_view.filters.candidate_search = legacy.into();
            let rows = candidates::build_rows(target, input.kind(), ALL_SCREENS);
            let row = rows.iter().find(|r| r.matches(Some(&action))).unwrap();
            let accessible = candidates::assignment_name(
                target.screen(),
                target == model::CandidateTarget::Grouped,
                &row.accessible,
            );
            let current = action.clone();
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1600.0, 900.0))
                .build_ui_state(
                    move |ui, s| {
                        let _ = candidates::draw(ui, s, target, &input, Some(&current), None);
                    },
                    s,
                );
            h.run();
            h.get_by_label(&accessible);
            h.state_mut().operation_view.filters.candidate_search = expected.into();
            h.run();
            h.get_by_label(&accessible);
        }
        let input = Input::Button(MouseButtonSlot::Back);
        let mut s = state();
        s.assignment_screens = ALL_SCREENS;
        s.operation_view.input = input.clone();
        for &screen in model::PRIMARY {
            model::write(
                &mut s.settings.ring_shortcuts,
                screen,
                &input,
                Some(action.clone()),
            );
        }
        let texts = stage10_painted_texts(egui::vec2(1600.0, 900.0), 1.0, |ui| {
            by_input::draw(ui, &mut s)
        });
        assert!(
            texts
                .iter()
                .any(|(text, rect)| text == expected && rect.right() < 600.0),
            "left summary: {expected}"
        );
    }
}

type EditorOrderGeometry = (f32, f32, f32, Option<egui::Rect>, f32);
fn editor_order_geometry(ctx: &egui::Context) -> EditorOrderGeometry {
    ctx.data(|d| d.get_temp::<EditorOrderGeometry>(egui::Id::unique("operation_editor_order")))
        .unwrap()
}

#[test]
fn command_editor_screen_choices_follow_keys_and_notices_and_keep_key_assignments() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(1920.0, 1080.0), 2.0),
    ] {
        for (target, peer, expected_count) in [
            (
                controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles),
                Some(KeyAction::GridCopyPath),
                1,
            ),
            (
                controls::OperationOverviewTarget::Key(KeyAction::FsOpenFolderInExplorer),
                Some(KeyAction::FsMinimizeWindow),
                2,
            ),
            (
                controls::OperationOverviewTarget::Ring {
                    context: RingShortcutContext::ImageFullscreen,
                    action: RingActionId::CycleFavorite,
                },
                None,
                6,
            ),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = true;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .with_pixels_per_point(scale)
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run();
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            s.assignment_screens = if peer.is_some() {
                model::PRIMARY
            } else {
                ALL_SCREENS
            };
            s.operation_view.selected = Some(target.clone());
            if let controls::OperationOverviewTarget::Key(k) = target {
                s.settings
                    .keymap
                    .set_override_chords(k, vec![Chord::key(KeyName::F24)]);
                s.settings
                    .keymap
                    .set_override_chords(peer.unwrap(), vec![Chord::key(KeyName::F24)]);
            }
            by_operation::select_targets(s, &target);
            s.operation_view.reveal_selected = true;
            h.run();
            let (key, nt, nb, screen, mouse) = editor_order_geometry(&h.ctx);
            assert!(screen.is_none());
            assert!(key < nt && nt <= nb && nb <= mouse);
            if peer.is_some() {
                assert!(nb > nt);
            } else {
                assert_eq!(nt, nb);
            }
            let menu = if peer.is_none() {
                "形を追加"
            } else {
                "ボタンを追加"
            };
            let keys = h
                .state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .keymap
                .clone();
            h.get_by_label(menu).scroll_to_me();
            h.run_steps(8);
            h.get_by_label(menu).click();
            h.run_steps(8);
            let choices: Vec<_> = h
                .query_all_by_label_contains("追加先: ")
                .map(|n| (n.accesskit_node().label().unwrap().to_owned(), n.rect()))
                .collect();
            if expected_count == 1 {
                assert!(choices.is_empty());
                h.get_by_label("一覧で使います");
            } else {
                assert_eq!(choices.len(), expected_count);
                let (name, rect) = &choices[0];
                h.get_by_label(name).click();
                h.run_steps(8);
                assert_eq!(h.get_by_label(name).rect(), *rect);
            }
            assert_eq!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .keymap,
                keys
            );
            assert_eq!(editor_order_geometry(&h.ctx).3, None);
        }
    }
}

#[test]
fn command_editor_warning_moves_only_following_screen_and_mouse_rows() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(1920.0, 1080.0), 2.0),
    ] {
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .with_pixels_per_point(scale)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run();
        let target = controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.settings
            .keymap
            .set_override_chords(KeyAction::GridCopyFiles, vec![Chord::key(KeyName::F24)]);
        s.settings
            .keymap
            .set_override_chords(KeyAction::GridCopyPath, vec![Chord::key(KeyName::F23)]);
        s.operation_view.selected = Some(target.clone());
        by_operation::select_targets(s, &target);
        s.operation_view.reveal_selected = true;
        h.run();
        let base = editor_order_geometry(&h.ctx);
        let frame = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_frame")))
            .unwrap();
        let window = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
            .unwrap();
        let title = row_owner::key_label(KeyAction::GridCopyFiles);
        let heading = h
            .get_all_by_label(&title)
            .find(|n| frame.contains(n.rect().center()))
            .unwrap()
            .rect();
        let row_name = format!(
            "操作を選ぶ: {} / {}",
            KeyAction::GridCopyFiles.context().description(),
            title
        );
        let row = h.get_by_label(&row_name).rect();
        let ok = h.get_by_label("  OK  ").rect();
        let cancel = h.get_by_label("キャンセル").rect();
        for enabled in [true, false] {
            h.state_mut()
                .operation_customize_state
                .as_mut()
                .unwrap()
                .settings
                .keymap
                .set_override_chords(
                    KeyAction::GridCopyPath,
                    vec![Chord::key(if enabled {
                        KeyName::F24
                    } else {
                        KeyName::F23
                    })],
                );
            h.run();
            let now = editor_order_geometry(&h.ctx);
            let delta = (now.2 - now.1) - (base.2 - base.1);
            assert_eq!(now.0, base.0);
            assert_eq!(now.1, base.1);
            assert_eq!(now.3, None);
            assert_eq!(base.3, None);
            assert_eq!(now.4 - base.4, delta);
            if enabled {
                assert!(delta > 0.0);
            } else {
                assert_eq!(delta, 0.0);
            }
            assert_eq!(
                h.ctx
                    .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_frame")))
                    .unwrap()
                    .top(),
                frame.top()
            );
            assert_eq!(
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                    .unwrap(),
                window
            );
            assert_eq!(
                h.get_all_by_label(&title)
                    .find(|n| frame.contains(n.rect().center()))
                    .unwrap()
                    .rect(),
                heading
            );
            // The conflict suffix is appended to the row name while the warning is shown.
            assert_eq!(h.get_by_label_contains(&row_name).rect(), row);
            assert_eq!(h.get_by_label("  OK  ").rect(), ok);
            assert_eq!(h.get_by_label("キャンセル").rect(), cancel);
        }
    }
}

#[test]
fn screen_choices_are_hidden_for_script_rows_that_delegate_mouse_assignments() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    let target = controls::OperationOverviewTarget::Key(KeyAction::GridScriptSlot1);
    assert!(row_owner::shared_script(&target).is_some());
    s.operation_view.selected = Some(target.clone());
    by_operation::select_targets(&mut s, &target);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(by_operation::draw, s);
    h.run();
    assert!(
        h.query_by_label("マウス・ジェスチャ・リングを割り当てる画面:")
            .is_none()
    );
    assert!(
        h.query_all_by_label_contains("全体共通の『")
            .next()
            .is_some()
    );
}

#[test]
fn taller_operation_dialog_has_bounded_initial_height_and_stable_tabs_and_row_budgets() {
    use egui_kittest::kittest::Queryable;
    for (size, scale, expected_rows) in [
        (egui::vec2(1600.0, 900.0), 1.0, 9),
        (egui::vec2(1400.0, 900.0), 1.0, 9),
        (egui::vec2(1920.0, 1200.0), 1.0, 9),
        (egui::vec2(1093.0, 614.0), 1.0, 3),
        (egui::vec2(960.0, 540.0), 2.0, 2),
    ] {
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .with_pixels_per_point(scale)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run_steps(1);
        let first = operation_list_editor_layout(&h.ctx);
        assert_eq!(first.3.height(), 860.0_f32.min(size.y - 64.0));
        h.run();
        assert_eq!(operation_list_editor_layout(&h.ctx), first);
        let spacing = h
            .ctx
            .data(|d| d.get_temp::<f32>(egui::Id::unique("operation_height_spacing")))
            .unwrap();
        let rows = ((first.0.height() + spacing) / (ROW_HEIGHT + spacing)).floor() as usize;
        if size.y > 614.0 {
            assert!(rows >= 10, "{size:?}/{scale}: {rows}");
        } else {
            assert_eq!(rows, expected_rows, "{size:?}/{scale}");
        }
        if size.y <= 614.0 {
            let (available, reserve, list) = h
                .ctx
                .data(|d| {
                    d.get_temp::<(f32, f32, f32)>(egui::Id::unique("operation_height_budget"))
                })
                .unwrap();
            let minimum = (5.0 * (ROW_HEIGHT + spacing) - spacing).min(available);
            let gap = spacing.min((available - minimum).max(0.0));
            let previous = 420.0_f32.min((available - minimum - gap).max(available * 0.65));
            assert_eq!(reserve, previous);
            assert_eq!(list, (available - previous - gap).max(0.0));
        }
        let ok = h.get_by_label("  OK  ").rect();
        let cancel = h.get_by_label("キャンセル").rect();
        for label in ["入力から決める", "動きの設定", "操作から探す"] {
            h.get_by_label(label).click();
            h.run_steps(1);
            assert_eq!(
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                    .unwrap(),
                first.3
            );
            assert_eq!(h.get_by_label("  OK  ").rect(), ok);
            assert_eq!(h.get_by_label("キャンセル").rect(), cancel);
            h.run();
            assert_eq!(
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                    .unwrap(),
                first.3
            );
            assert_eq!(h.get_by_label("  OK  ").rect(), ok);
            assert!(h.ctx.content_rect().contains_rect(ok));
        }
    }
}

#[test]
fn default_selected_editor_fits_one_conflict_without_inner_scrolling() {
    use egui_kittest::kittest::Queryable;
    let mut app = crate::app::setup_app_for_test();
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    h.run();
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    for key in [KeyAction::GridCopyFiles, KeyAction::GridCopyPath] {
        s.settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::F24)]);
    }
    let target = controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
    s.operation_view.selected = Some(target.clone());
    by_operation::select_targets(s, &target);
    h.run();
    let (content, viewport) = h
        .ctx
        .data(|d| d.get_temp::<(f32, f32)>(egui::Id::unique("operation_editor_sample")))
        .unwrap();
    assert!(
        content <= viewport,
        "content {content}, viewport {viewport}"
    );
    let frame = operation_list_editor_layout(&h.ctx).1;
    assert_eq!(frame.height(), by_operation::EDITOR_HEIGHT);
    for label in [
        "キー",
        "マウスのボタン",
        "ジェスチャ",
        "リング (右ドラッグとパッド X+方向で共通)",
        "ほかの操作が入っている入力を選ぶと、何と入れ替わるかを先に示します。",
    ] {
        assert!(
            h.query_all_by_label(label)
                .any(|n| frame.contains_rect(n.rect())),
            "{label}"
        );
    }
}

#[test]
fn resizing_operation_dialog_gives_all_extra_height_to_list_and_keeps_footer_visible() {
    use egui_kittest::kittest::Queryable;
    let mut app = crate::app::setup_app_for_test();
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1920.0, 1200.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    h.run();
    let before = operation_list_editor_layout(&h.ctx);
    for delta in [100.0, -400.0] {
        let window = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
            .unwrap();
        let start = egui::pos2(window.center().x, window.bottom() - 1.0);
        let end = start + egui::vec2(0.0, delta);
        h.event(egui::Event::PointerMoved(start));
        h.run_steps(1);
        h.event(egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        });
        h.run_steps(1);
        h.event(egui::Event::PointerMoved(end));
        h.run_steps(1);
        h.event(egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        });
        h.run();
        let after = operation_list_editor_layout(&h.ctx);
        if delta > 0.0 {
            assert!(after.3.height() > before.3.height() + 50.0);
            assert_eq!(after.1.height(), before.1.height());
            assert_eq!(
                after.0.height() - before.0.height(),
                after.3.height() - before.3.height()
            );
        } else {
            assert!(after.3.height() < window.height());
        }
        for label in ["  OK  ", "キャンセル"] {
            assert!(after.3.contains_rect(h.get_by_label(label).rect()));
            assert!(
                h.ctx
                    .content_rect()
                    .contains_rect(h.get_by_label(label).rect())
            );
        }
    }
}

#[test]
fn selecting_each_editor_kind_keeps_the_exact_initial_window_rect_at_fractional_scales() {
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.25),
        (egui::vec2(1093.0, 614.0), 1.5),
        (egui::vec2(1600.0, 900.0), 1.0),
        (egui::vec2(1600.0, 900.0), 1.25),
        (egui::vec2(1600.0, 900.0), 1.75),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        for kind in 0..4 {
            let mut app = crate::app::setup_app_for_test();
            if kind == 3 {
                let r = &mut app.settings.ring_shortcuts;
                r.mouse_buttons_grid.back = RingActionId::CopyFiles;
                r.mouse_buttons_grid.forward = RingActionId::CopyFiles;
                r.mouse_buttons_grid.middle = RingActionId::CopyFiles;
                r.grid.slots = vec![RingActionId::CopyFiles; RingDirection::all().len()];
                r.mouse_gestures_grid.bindings = [D::Up, D::Right, D::Down, D::Left]
                    .into_iter()
                    .map(|d| MouseGestureBinding::new(vec![d], RingActionId::CopyFiles))
                    .collect();
            }
            app.show_operation_customize = true;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .with_pixels_per_point(scale)
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run_steps(8);
            let before = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                .unwrap();
            let target = match kind {
                1 => controls::OperationOverviewTarget::Ring {
                    context: RingShortcutContext::ImageFullscreen,
                    action: RingActionId::CycleFavorite,
                },
                2 => controls::OperationOverviewTarget::Key(KeyAction::GridScriptSlot1),
                _ => controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles),
            };
            let s = h.state_mut().operation_customize_state.as_mut().unwrap();
            s.operation_view.selected = Some(target.clone());
            by_operation::select_targets(s, &target);
            for frame in 0..8 {
                h.run_steps(1);
                assert_eq!(
                    h.ctx
                        .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                        .unwrap(),
                    before,
                    "{size:?}/{scale}/{kind}/{frame}"
                );
            }
        }
    }
}

#[test]
fn switching_tabs_keeps_the_exact_window_rect_at_fractional_scales() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1280.0, 720.0), 1.25),
        (egui::vec2(1093.0, 614.0), 1.5),
        (egui::vec2(1600.0, 900.0), 1.25),
        (egui::vec2(1600.0, 900.0), 1.75),
    ] {
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .with_pixels_per_point(scale)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run_steps(8);
        let window = |ctx: &egui::Context| {
            ctx.memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                .unwrap()
        };
        let before = window(&h.ctx);
        for _ in 0..2 {
            for label in ["入力から決める", "動きの設定", "操作から探す"] {
                h.get_by_label(label).click();
                for frame in 0..6 {
                    h.run_steps(1);
                    assert_eq!(window(&h.ctx), before, "{size:?}/{scale}/{label}/{frame}");
                }
            }
        }
    }
}

#[test]
fn default_targets_remove_exactly_the_two_non_usual_primary_screen_pairs() {
    use controls::OperationOverviewTarget as Target;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let rows = by_operation::build(&mut s);
    let mut removed = Vec::new();
    for row in rows.iter() {
        let target = &row.target;
        let available: Vec<_> = model::display_screens(&s)
            .into_iter()
            .filter(|&screen| {
                route::AssignmentInput::all().into_iter().any(|input| {
                    row_owner::accepts(target, screen, input, ALL_SCREENS)
                        || row_owner::stored(&s, target, screen, input)
                })
            })
            .collect();
        let primary: Vec<_> = available
            .iter()
            .copied()
            .filter(|s| model::PRIMARY.contains(s))
            .collect();
        let before = if primary.is_empty() {
            available
        } else {
            primary
        };
        let a = match target {
            Target::Key(k) => RingActionId::Key(*k),
            Target::Ring { action, .. } => action.clone(),
        };
        let mut expected: Vec<_> = before
            .iter()
            .copied()
            .filter(|&screen| {
                if !model::PRIMARY.contains(&screen) {
                    return true;
                }
                let conditions: Vec<_> = route::AssignmentInput::all()
                    .into_iter()
                    .filter(|&i| row_owner::accepts(target, screen, i, ALL_SCREENS))
                    .map(|i| {
                        route::assigned_route(
                            &route::canonical(a.clone(), screen, i),
                            screen,
                            i,
                            ALL_SCREENS,
                        )
                        .execution
                    })
                    .collect();
                conditions.is_empty()
                    || !conditions.iter().all(|r| {
                        r.as_ref().is_ok_and(|r| {
                            matches!(
                                r.condition,
                                route::Condition::Animation | route::Condition::MusicOnly
                            )
                        })
                    })
            })
            .collect();
        if expected.is_empty() {
            expected = before.clone();
        }
        by_operation::select_targets(&mut s, target);
        assert_eq!(s.operation_view.targets, expected, "{target:?}");
        for screen in before {
            if !expected.contains(&screen) {
                removed.push((target.clone(), screen));
            }
        }
    }
    removed.sort_by_key(|p| format!("{p:?}"));
    let mut expected = vec![
        (Target::Key(KeyAction::VideoPlayPause), Screen::Image),
        (Target::Key(KeyAction::UndoLastAction), Screen::Video),
    ];
    expected.sort_by_key(|p| format!("{p:?}"));
    assert_eq!(removed, expected);
    s.operation_view.filters.filter_screen = Some(Screen::Image);
    by_operation::select_targets(&mut s, &Target::Key(KeyAction::VideoPlayPause));
    assert_eq!(s.operation_view.targets, vec![Screen::Image]);
}

#[test]
fn condition_usual_content_classification_lists_every_condition() {
    use route::Condition::*;
    for (condition, expected) in [
        (Always, true),
        (Animation, false),
        (VideoOnly, true),
        (VideoFile, true),
        (MusicOnly, false),
    ] {
        assert_eq!(condition.works_for_usual_content(), expected);
    }
}

#[test]
fn adding_video_play_pause_uses_video_by_default_and_shows_animation_when_image_is_checked() {
    use egui_kittest::kittest::Queryable;
    for manual_image in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        app.settings.ring_shortcuts.mouse_buttons_image.back = RingActionId::ImageHome;
        app.settings.ring_shortcuts.mouse_buttons_video.back = RingActionId::VideoMute;
        let before = app.settings.ring_shortcuts.clone();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1600.0, 1100.0))
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run_steps(8);
        let key = KeyAction::VideoPlayPause;
        let action = RingActionId::Key(key);
        let name = row_owner::key_label(key);
        h.get_by_label("操作を検索").click();
        h.run_steps(2);
        h.get_by_label("操作を検索").type_text(&name);
        h.run_steps(8);
        let prefix = format!("操作を選ぶ: {} / {}", key.context().description(), name);
        h.get_by_label_contains(&prefix).click();
        h.run_steps(8);
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .targets,
            vec![Screen::Video]
        );
        h.get_by_label("ボタンを追加").scroll_to_me();
        h.run_steps(8);
        h.get_by_label("ボタンを追加").click();
        h.run_steps(8);
        if manual_image {
            h.get_by_label("追加先: 画像").click();
            h.run_steps(8);
        }
        let target_label = row_owner::label(&action, Screen::Video);
        h.get_by_label(&format!("戻るボタンに{}を追加", target_label))
            .click();
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        let p = s
            .operation_edit
            .proposal()
            .expect("existing assignments must require confirmation");
        assert_eq!(
            p.changes.iter().any(|c| c.screen == Screen::Image),
            manual_image
        );
        assert!(p.changes.iter().any(|c| c.screen == Screen::Video));
        assert_eq!(s.settings.ring_shortcuts, before);
        if manual_image {
            let expected = format!(
                "画像: {} → {} ({})",
                row_owner::label(&before.mouse_buttons_image.back, Screen::Image),
                row_owner::label(&action, Screen::Image),
                route::Condition::Animation.message()
            );
            let row = h.get_by_label(&expected);
            assert!(
                row.accesskit_node()
                    .description()
                    .as_deref()
                    .unwrap()
                    .contains("アニメーション画像のとき")
            );
        } else {
            assert!(h.query_all_by_label_contains("画像: ").next().is_none());
        }
        h.get_by_label("入れ替える").click();
        h.run_steps(8);
        let result = &h
            .state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts;
        assert_eq!(
            result.mouse_buttons_video.back,
            route::canonical(
                action.clone(),
                Screen::Video,
                route::AssignmentInput::MouseButton
            )
        );
        assert_eq!(
            result.mouse_buttons_image.back,
            if manual_image {
                route::canonical(
                    action.clone(),
                    Screen::Image,
                    route::AssignmentInput::MouseButton,
                )
            } else {
                before.mouse_buttons_image.back.clone()
            }
        );
        assert_eq!(
            h.state().settings.ring_shortcuts,
            before,
            "only the dialog draft changes"
        );
    }
}

/// The key field edits a copy and writes it back when the response reports a change.
/// Every edit must reach the draft in the same frame, exactly like a directly bound field.
#[test]
fn typing_operation_key_field_copy_matches_a_directly_bound_field() {
    use egui_kittest::kittest::Queryable;
    const FIELD: &str = "操作を決めるキーの組み合わせ";
    fn key(key: egui::Key) -> Vec<egui::Event> {
        [true, false]
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .to_vec()
    }
    fn text(value: &str) -> Vec<egui::Event> {
        vec![egui::Event::Text(value.to_owned())]
    }
    fn preedit(value: &str) -> Vec<egui::Event> {
        vec![egui::Event::Ime(egui::ImeEvent::Preedit {
            text: value.to_owned(),
            active_range_chars: None,
        })]
    }
    let mut app = crate::app::setup_app_for_test();
    app.show_operation_customize = true;
    let mut dialog = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    dialog.run_steps(4);
    let s = dialog
        .state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap();
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = Input::Keyboard;
    dialog.run_steps(4);
    let mut direct = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, value: &mut String| {
                let response =
                    crate::ime_focus::add_singleline(ui, value, None, |e| e.desired_width(180.0));
                access(&response, FIELD);
            },
            String::new(),
        );
    direct.run_steps(4);
    dialog.get_by_label(FIELD).click();
    direct.get_by_label(FIELD).click();
    dialog.run_steps(3);
    direct.run_steps(3);
    let mut seen = Vec::new();
    for (step, events) in [
        ("character 1", text("F")),
        ("character 2", text("2")),
        ("character 3", text("4")),
        ("move left", key(egui::Key::ArrowLeft)),
        ("insert", text("1")),
        ("backspace", key(egui::Key::Backspace)),
        ("move to the end", key(egui::Key::End)),
        ("composition 1", preedit("k")),
        ("composition 2", preedit("か")),
        ("composition 3", preedit("かな")),
        (
            "commit",
            vec![egui::Event::Ime(egui::ImeEvent::Commit("かな".into()))],
        ),
        ("composition to cancel", preedit("ん")),
        ("cancelled composition", preedit("")),
        ("backspace after the commit", key(egui::Key::Backspace)),
        ("Enter", key(egui::Key::Enter)),
    ] {
        for event in events {
            dialog.event(event.clone());
            direct.event(event);
        }
        for frame in 0..3 {
            dialog.run_steps(1);
            direct.run_steps(1);
            let draft = &dialog
                .state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .key_input;
            assert_eq!(draft, direct.state(), "{step}/{frame}");
            assert_eq!(
                dialog.get_by_label(FIELD).is_focused(),
                direct.get_by_label(FIELD).is_focused(),
                "{step}/{frame}"
            );
        }
        assert!(dialog.state().show_operation_customize, "{step}");
        seen.push(direct.state().clone());
    }
    for expected in [
        "F",
        "F2",
        "F24",
        "F214",
        "F24k",
        "F24か",
        "F24かな",
        "F24かなん",
    ] {
        assert!(seen.iter().any(|v| v == expected), "{expected}: {seen:?}");
    }
    let last = direct.state().clone();
    dialog.get_by_label(FIELD).click();
    dialog.run_steps(3);
    dialog.event(egui::Event::Text("x".into()));
    dialog.run_steps(2);
    for event in key(egui::Key::Escape) {
        dialog.event(event);
    }
    dialog.run_steps(3);
    let app = dialog.state();
    assert!(app.show_operation_customize);
    let draft = &app
        .operation_customize_state
        .as_ref()
        .unwrap()
        .operation_view
        .key_input;
    assert_eq!(draft.chars().count(), last.chars().count() + 1);
    assert!(
        draft.contains('x'),
        "Escape must keep the typed text: {draft}"
    );
}

macro_rules! open_action_add_menu {
    ($h:ident,$screen:expr,$key:expr,$menu:expr) => {{
        $h.run_steps(8);
        $h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .operation_view
            .filters
            .filter_screen = Some($screen);
        let name = row_owner::key_label($key);
        $h.get_by_label("操作を検索").click();
        $h.run_steps(2);
        $h.get_by_label("操作を検索").type_text(&name);
        $h.run_steps(8);
        let prefix = format!("操作を選ぶ: {} / {}", $key.context().description(), name);
        $h.get_by_label_contains(&prefix).click();
        $h.run_steps(8);
        $h.get_by_label($menu).scroll_to_me();
        $h.run_steps(8);
        $h.get_by_label($menu).click();
        $h.run_steps(8);
    }};
}
fn assignment_menu_rect(ctx: &egui::Context, row: egui::Rect) -> egui::Rect {
    ctx.memory(|m| {
        m.layer_ids()
            .filter(|l| l.order == egui::Order::Foreground)
            .filter_map(|l| m.area_rect(l.id))
            .filter(|r| r.contains(row.center()))
            .min_by(|a, b| a.width().total_cmp(&b.width()))
    })
    .expect("the add menu must be open")
}

#[test]
fn add_menu_clicking_current_text_and_input_name_assigns_all_seven_screen_input_combinations() {
    use egui_kittest::kittest::Queryable;
    for (screen, key, input, menu) in [
        (
            Screen::Erase,
            KeyAction::EraseUndo,
            Input::Gesture(vec![D::Right]),
            "形を追加",
        ),
        (
            Screen::LocalAdjust,
            KeyAction::UndoLastAction,
            Input::Gesture(vec![D::Right]),
            "形を追加",
        ),
        (
            Screen::Erase,
            KeyAction::EraseUndo,
            Input::Button(MouseButtonSlot::Back),
            "ボタンを追加",
        ),
        (
            Screen::Grid,
            KeyAction::GridCopyFiles,
            Input::Gesture(vec![D::Right]),
            "形を追加",
        ),
        (
            Screen::Image,
            KeyAction::FsCopyFiles,
            Input::Button(MouseButtonSlot::Back),
            "ボタンを追加",
        ),
        (
            Screen::Video,
            KeyAction::VideoPlayPause,
            Input::Gesture(vec![D::Right]),
            "形を追加",
        ),
        (
            Screen::Grid,
            KeyAction::GridCopyFiles,
            Input::Ring(RingDirection::Up),
            "方向を追加",
        ),
    ] {
        for (right, size, scale) in [
            (false, egui::vec2(1093.0, 614.0), 1.0),
            (true, egui::vec2(960.0, 540.0), 2.0),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.ring_shortcuts.mouse_gestures_edit.bindings =
                vec![MouseGestureBinding::new(vec![D::Right], RingActionId::None)];
            model::write(
                &mut app.settings.ring_shortcuts,
                screen,
                &input,
                Some(RingActionId::None),
            );
            app.show_operation_customize = true;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .with_pixels_per_point(scale)
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            open_action_add_menu!(h, screen, key, menu);
            let action = RingActionId::Key(key);
            let name = format!(
                "{}に{}を追加",
                input.label(),
                row_owner::label(&action, screen)
            );
            h.get_by_label(&name).scroll_to_me();
            h.run_steps(8);
            let row = h.get_by_label(&name).rect();
            let popup = assignment_menu_rect(&h.ctx, row);
            assert!(
                h.ctx.content_rect().contains_rect(popup),
                "{screen:?}/{scale}: {popup:?}"
            );
            assert!(
                h.ctx.content_rect().contains_rect(row),
                "candidate must be visible: {screen:?}"
            );
            assert!(
                popup.contains_rect(row),
                "menu candidate is clipped: {screen:?}/{menu}/{right} {row:?} {popup:?}"
            );
            assert!(!h.get_by_label(&name).accesskit_node().is_disabled());
            let pos = egui::pos2(
                if right {
                    row.right() - 48.0
                } else {
                    row.left() + 8.0
                },
                row.center().y,
            );
            h.event(egui::Event::PointerMoved(pos));
            h.input_mut()
                .events
                .extend([true, false].map(|pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }));
            h.run_steps(8);
            let s = h.state().operation_customize_state.as_ref().unwrap();
            assert!(
                s.operation_edit.proposal().is_none(),
                "empty input must apply in one click"
            );
            assert_eq!(
                model::resolved(
                    &s.settings.ring_shortcuts,
                    screen,
                    &input,
                    s.assignment_screens
                )
                .action,
                route::canonical(action, screen, input.kind()),
                "{screen:?}/{menu}/{right}"
            );
        }
    }
}

#[test]
fn add_menu_current_text_requests_confirmation_or_reports_already_assigned_without_writing() {
    use egui_kittest::kittest::Queryable;
    for same in [false, true] {
        let key = KeyAction::GridCopyFiles;
        let input = Input::Gesture(vec![D::Right]);
        let mut app = crate::app::setup_app_for_test();
        let before_action = RingActionId::Key(if same { key } else { KeyAction::GridCopyPath });
        model::write(
            &mut app.settings.ring_shortcuts,
            Screen::Grid,
            &input,
            Some(before_action),
        );
        let before = app.settings.ring_shortcuts.clone();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        open_action_add_menu!(h, Screen::Grid, key, "形を追加");
        let name = format!("{}に{}を追加", input.label(), row_owner::key_label(key));
        let row = h.get_by_label(&name);
        assert_eq!(row.accesskit_node().is_disabled(), same);
        let rect = row.rect();
        let popup = assignment_menu_rect(&h.ctx, rect);
        if same {
            assert!(
                row.accesskit_node()
                    .description()
                    .unwrap()
                    .contains("割り当て済み")
            );
            fn has_reason(shape: &egui::Shape) -> bool {
                match shape {
                    egui::Shape::Text(t) => t.galley.text().contains("割り当て済み"),
                    egui::Shape::Vec(v) => v.iter().any(has_reason),
                    _ => false,
                }
            }
            let ctx = h.ctx.clone();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(ctx.content_rect()),
                    ..Default::default()
                },
                |ui| h.state_mut().show_operation_customize_dialog(ui.ctx()),
            );
            assert!(
                output.shapes.iter().any(|s| has_reason(&s.shape)),
                "the disabled reason must be painted"
            );
            output.textures_delta.clear();
        }
        let pos = egui::pos2(popup.right() - 48.0, rect.center().y);
        h.event(egui::Event::PointerMoved(pos));
        h.input_mut()
            .events
            .extend([true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }));
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(s.settings.ring_shortcuts, before);
        if same {
            assert!(s.operation_edit.proposal().is_none());
        } else {
            assert!(s.operation_edit.proposal().is_some());
            h.get_by_label("入れ替える");
        }
    }
}

fn animated_tab(index: usize) -> OperationCustomizeTab {
    match index % 3 {
        0 => OperationCustomizeTab::Commands,
        1 => OperationCustomizeTab::Input,
        _ => OperationCustomizeTab::Settings,
    }
}

#[test]
fn animated_operation_tabs_keep_the_exact_window_rect_with_uneven_frame_times() {
    for scale in [1.0, 1.1, 1.3, 1.7, 2.0] {
        // Every tab is also the first one drawn, so an opening bar is covered.
        for (start, theme) in [
            (0, crate::os_theme::ResolvedTheme::Light),
            (1, crate::os_theme::ResolvedTheme::Dark),
            (2, crate::os_theme::ResolvedTheme::Light),
        ] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::os_theme::apply_resolved(&ctx, theme);
            assert_eq!(
                ctx.global_style().animation_time,
                egui::Style::default().animation_time
            );
            assert!(ctx.global_style().animation_time > 0.0);
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = true;
            let mut opened = state();
            change_tab(&mut opened, animated_tab(start));
            app.operation_customize_state = Some(Box::new(opened));
            let size = egui::vec2(1920.0 / scale, 1129.0 / scale);
            let mut time = 0.0;
            let mut first = None;
            let mut first_visits = [None; 3];
            const VISIT: usize = 12;
            const TABS_END: usize = VISIT * 3 * 10;
            for frame in 0..TABS_END + 144 {
                // Then keep the operation list open while a search that matches
                // nothing removes its bar and clearing the search restores it.
                let searching = frame >= TABS_END;
                let tab = if searching {
                    OperationCustomizeTab::Commands
                } else {
                    animated_tab(start + frame / VISIT)
                };
                let s = app.operation_customize_state.as_mut().unwrap();
                change_tab(s, tab);
                s.operation_view.filters.command_filter = if searching && (frame / VISIT) % 2 == 0 {
                    "該当しない検索語".into()
                } else {
                    String::new()
                };
                let dt = [3.0, 7.0, 11.0, 16.0, 23.0, 41.0][frame % 6] / 1000.0;
                time += dt;
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(time),
                    predicted_dt: dt as f32,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let mut out = ctx.run_ui(input, |ui| app.show_operation_customize_dialog(ui.ctx()));
                out.textures_delta.clear();
                assert_eq!(ctx.pixels_per_point(), scale);
                let rect = ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                    .unwrap();
                let first: egui::Rect = *first.get_or_insert(rect);
                let at = format!("{scale}/{theme:?}/{tab:?}/{frame}: {rect:?} from {first:?}");
                assert_eq!(rect.min, first.min, "{at}");
                assert_eq!(rect.max.x, first.max.x, "{at}");
                // Heights still pass through egui's 1/32 point grid, so the bottom edge
                // may differ by one step between tabs, but never by a drawn pixel.
                assert!((rect.max.y - first.max.y).abs() <= 0.1, "{at}");
                assert_eq!(
                    (rect.max.y * scale).round(),
                    (first.max.y * scale).round(),
                    "{at}"
                );
                // Ten round trips must not add up either.
                if !searching && frame % VISIT == VISIT - 1 {
                    let visit = &mut first_visits[(start + frame / VISIT) % 3];
                    assert_eq!(rect, *visit.get_or_insert(rect), "{at}");
                }
            }
        }
    }
}

#[test]
fn behavior_content_keeps_the_same_width_with_and_without_a_vertical_bar() {
    let mut widths = Vec::new();
    let mut scrolling = Vec::new();
    for height in [400.0, 3000.0] {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Light);
        let mut s = state();
        let mut width = 0.0;
        let mut scrolls = false;
        for frame in 0..12 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 3400.0),
                    )),
                    time: Some(frame as f64 * 0.023),
                    ..Default::default()
                },
                |ui| {
                    egui::Window::new("operation behavior width test")
                        .default_size(egui::vec2(900.0, height))
                        .resizable(false)
                        .show(ui.ctx(), |ui| {
                            ui.spacing_mut().scroll = operation_scroll_style();
                            let content_width = scroll_content_width(ui);
                            let output = egui::ScrollArea::vertical()
                                .max_height(ui.available_height())
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_max_width(content_width);
                                    align_wrapping_content(ui);
                                    width = ui.available_width();
                                    behavior::draw(ui, &mut s);
                                });
                            scrolls = output.content_size.y > output.inner_rect.height();
                        });
                },
            );
            out.textures_delta.clear();
        }
        widths.push(width);
        scrolling.push(scrolls);
    }
    assert_eq!(scrolling, vec![true, false]);
    assert_eq!(widths[0], widths[1]);
}

#[test]
fn operation_scroll_style_has_fixed_solid_sized_floating_bars() {
    let old = pref_panel_scroll_style();
    let new = operation_scroll_style();
    assert!(new.floating);
    assert_eq!(new.allocated_width(), old.allocated_width());
    assert_eq!(new.floating_width, old.bar_width);
    assert_eq!(new.bar_width, old.bar_width);
    assert_eq!(new.bar_inner_margin, old.bar_inner_margin);
    assert_eq!(new.bar_outer_margin, old.bar_outer_margin);
    for opacity in [
        new.dormant_handle_opacity,
        new.active_handle_opacity,
        new.interact_handle_opacity,
        new.dormant_background_opacity,
        new.active_background_opacity,
        new.interact_background_opacity,
    ] {
        assert_eq!(opacity, 1.0);
    }
}

#[test]
fn input_right_pane_stays_within_its_frame_at_the_wide_layout_boundary() {
    for width in [720.0, 721.0, 740.0] {
        for input in [
            Input::Button(MouseButtonSlot::Back),
            Input::Ring(RingDirection::Up),
            Input::Gesture(vec![D::Down]),
            Input::Gestures,
            Input::EditCommonProfiles,
            Input::Fixed,
            Input::Keyboard,
        ] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Light);
            let mut s = state();
            s.operation_view.input = input.clone();
            s.operation_view.expanded_gestures = true;
            s.operation_view.keyboard_diagram_open = true;
            s.operation_view.key_input = "Ctrl+C".into();
            for frame in 0..12 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1000.0, 1400.0),
                        )),
                        time: Some(frame as f64 * 0.023),
                        ..Default::default()
                    },
                    |ui| {
                        ui.spacing_mut().scroll = operation_scroll_style();
                        let bounds = egui::Rect::from_min_size(
                            egui::pos2(10.0, 10.0),
                            egui::vec2(width, 1200.0),
                        );
                        let mut body = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(bounds)
                                .layout(egui::Layout::top_down(egui::Align::Min)),
                        );
                        by_input::draw(&mut body, &mut s);
                        // Frame::group and the vertical ScrollArea propagate any
                        // overflowing child layout into this used rectangle.
                        // The keyboard diagram retains its own horizontal scroll.
                        assert!(
                            body.min_rect().right() <= bounds.right(),
                            "{width}/{input:?}/{frame}: {:?}",
                            body.min_rect()
                        );
                    },
                );
                out.textures_delta.clear();
            }
        }
    }
}

#[test]
fn default_input_selector_rows_are_not_elided_in_the_real_dialog() {
    fn texts(shape: &egui::Shape, result: &mut Vec<egui::epaint::TextShape>) {
        match shape {
            egui::Shape::Text(t) => result.push(t.clone()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, result)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Light);
    let mut app = crate::app::setup_app_for_test();
    app.show_operation_customize = true;
    let mut drawn = Vec::new();
    for frame in 0..12 {
        if let Some(s) = app.operation_customize_state.as_mut() {
            change_tab(s, OperationCustomizeTab::Input);
        }
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 900.0),
                )),
                time: Some(frame as f64 * 0.023),
                ..Default::default()
            },
            |ui| app.show_operation_customize_dialog(ui.ctx()),
        );
        drawn.clear();
        for shape in &out.shapes {
            texts(&shape.shape, &mut drawn);
        }
        out.textures_delta.clear();
    }
    let s = app.operation_customize_state.as_mut().unwrap();
    let inputs: Vec<_> = [
        Input::Button(MouseButtonSlot::Back),
        Input::Button(MouseButtonSlot::Forward),
        Input::Button(MouseButtonSlot::Middle),
    ]
    .into_iter()
    .chain(by_input::patterns(s).into_iter().map(Input::Gesture))
    .chain([
        Input::Gestures,
        Input::EditCommonProfiles,
        Input::Fixed,
        Input::Keyboard,
    ])
    .collect();
    let left = drawn
        .iter()
        .find(|t| t.galley.text() == "マウスのボタン")
        .unwrap()
        .pos
        .x;
    for input in inputs {
        let label = input.label();
        let name = drawn
            .iter()
            .find(|t| t.galley.text() == label && (t.pos.x - left).abs() < 8.0)
            .unwrap_or_else(|| panic!("missing input name: {label}"));
        assert!(!name.galley.elided, "input name: {label}");
        let summary = by_input::summary(s, &input);
        if summary.is_empty() {
            continue;
        }
        let value = drawn
            .iter()
            .find(|t| {
                t.galley.text() == summary
                    && (t.pos.y - name.pos.y).abs() < 1.0
                    && t.pos.x > name.pos.x
            })
            .unwrap_or_else(|| panic!("missing current value: {label} / {summary}"));
        assert!(!value.galley.elided, "{label}: {summary}");
    }
    assert_eq!(
        by_input::summary(s, &Input::Gesture(vec![D::Down])),
        "代表サムネイルに固定または解除"
    );
}

#[test]
fn add_menus_use_fixed_content_width_and_stay_stable_for_twelve_frames() {
    use egui_kittest::kittest::Queryable;
    let key = KeyAction::GridCopyFiles;
    for long_list in [false, true] {
        for menu in ["形を追加", "ボタンを追加", "方向を追加"] {
            let mut s = snapshots::OperationCustomizeSnapshot::new("many").into_state();
            if long_list {
                // Distinct short patterns make the gesture list scroll without
                // using long labels to force a wide popup.
                let directions = [D::Up, D::Right, D::Down, D::Left];
                for n in 0..32 {
                    let pattern = vec![
                        directions[n / 16],
                        directions[(n / 4) % 4],
                        directions[n % 4],
                    ];
                    s.settings
                        .ring_shortcuts
                        .mouse_gestures_grid
                        .bindings
                        .push(MouseGestureBinding::new(pattern, RingActionId::None));
                }
            }
            let inputs: Vec<_> = match menu {
                "形を追加" => by_input::patterns(&s)
                    .into_iter()
                    .map(Input::Gesture)
                    .collect(),
                "ボタンを追加" => [
                    MouseButtonSlot::Back,
                    MouseButtonSlot::Forward,
                    MouseButtonSlot::Middle,
                ]
                .into_iter()
                .map(Input::Button)
                .collect(),
                _ => RingDirection::all()
                    .iter()
                    .copied()
                    .map(Input::Ring)
                    .collect(),
            };
            let target = controls::OperationOverviewTarget::Key(key);
            s.operation_view.selected = Some(target.clone());
            by_operation::select_targets(&mut s, &target);
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = true;
            app.operation_customize_state = Some(Box::new(s));
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1920.0, 1129.0))
                .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
            h.run_steps(8);
            h.get_by_label(menu).scroll_to_me();
            h.run_steps(8);
            let anchor = h.get_by_label(menu).rect();
            h.get_by_label(menu).click();
            // The opening frame measures the Area at natural size.
            h.run_steps(1);
            let mut first = None;
            for frame in 0..12 {
                h.run_steps(1);
                let rows: Vec<_> = inputs
                    .iter()
                    .map(|input| {
                        let name =
                            format!("{}に{}を追加", input.label(), row_owner::key_label(key));
                        let node = h.get_by_label(&name);
                        (
                            input.label(),
                            node.accesskit_node().description().unwrap().to_owned(),
                            node.rect(),
                        )
                    })
                    .collect();
                let popup = assignment_menu_rect(&h.ctx, rows[0].2);
                assert_eq!(
                    popup,
                    *first.get_or_insert(popup),
                    "{menu}/{long_list}/{frame}"
                );
                assert!(
                    (popup.left() - anchor.left()).abs() <= 1.0,
                    "{menu}: {popup:?} vs {anchor:?}"
                );
                let mut style = (*h.ctx.global_style()).clone();
                egui::containers::menu::menu_style(&mut style);
                let font = egui::TextStyle::Button.resolve(&style);
                let mut longest = if menu == "形を追加" {
                    "描いて追加…".to_owned()
                } else {
                    String::new()
                };
                let mut text_width = 0.0_f32;
                for text in rows
                    .iter()
                    .map(|(label, detail, _)| format!("{label} {detail}"))
                    .chain(std::iter::once(longest.clone()))
                {
                    let width = h.ctx.fonts_mut(|fonts| {
                        fonts
                            .layout_no_wrap(text.clone(), font.clone(), style.visuals.text_color())
                            .size()
                            .x
                    });
                    if width > text_width {
                        text_width = width;
                        longest = text;
                    }
                }
                let _ = (text_width, longest);
                let expected = 420.0
                    + egui::Frame::popup(&style).total_margin().sum().x
                    + operation_scroll_style().allocated_width();
                assert!(
                    (popup.width() - expected).abs() <= 1.0,
                    "{menu}: {popup:?}, expected={expected}"
                );
                for (_, _, rect) in &rows {
                    assert_eq!(rect.width(), rows[0].2.width(), "{menu}: row widths differ");
                    assert!(
                        rect.right() <= popup.right(),
                        "{menu}: {rect:?} outside {popup:?}"
                    );
                }
                if menu == "形を追加" {
                    let draw = h.get_by_label("描いて追加…").rect();
                    assert_eq!(draw.width(), rows[0].2.width());
                    assert_eq!(draw.left(), rows[0].2.left());
                    if long_list {
                        assert!(
                            rows.last().unwrap().2.bottom() > popup.bottom(),
                            "fixture must scroll"
                        );
                        // The scrolling fixture checks stable width and position too.
                    }
                }
            }
        }
    }
}

#[test]
fn replacement_confirmation_uses_inline_conditions_without_nested_parentheses() {
    use egui_kittest::kittest::Queryable;
    fn texts(shape: &egui::Shape, result: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => result.push(t.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, result)),
            _ => {}
        }
    }
    for (key, condition) in [
        (KeyAction::VideoTileMode, route::Condition::VideoOnly),
        (KeyAction::UndoLastAction, route::Condition::MusicOnly),
    ] {
        let mut app = crate::app::setup_app_for_test();
        app.settings.ring_shortcuts.mouse_buttons_video.back = RingActionId::VideoMute;
        let before = app.settings.ring_shortcuts.clone();
        app.show_operation_customize = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1600.0, 1100.0))
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        open_action_add_menu!(h, Screen::Video, key, "ボタンを追加");
        let action = RingActionId::Key(key);
        let name = row_owner::label(&action, Screen::Video);
        h.get_by_label(&format!("戻るボタンに{}を追加", name))
            .click();
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        let proposal = s
            .operation_edit
            .proposal()
            .expect("replacement confirmation");
        let change = proposal
            .changes
            .iter()
            .find(|c| c.screen == Screen::Video)
            .unwrap();
        assert_eq!(
            route::assigned_route(
                &change.after,
                change.screen,
                proposal.input.kind(),
                &proposal.opened
            )
            .execution
            .unwrap()
            .condition,
            condition
        );
        assert_eq!(
            s.settings.ring_shortcuts, before,
            "confirmation must not write yet"
        );
        let after = format!(
            "{} ({})",
            row_owner::label(&change.after, change.screen),
            condition.inline_message()
        );
        let row_name = format!(
            "{}: {} → {}",
            change.screen.label(),
            row_owner::label(&change.before, change.screen),
            after
        );
        let row = h.get_by_label(&row_name);
        assert!(row.accesskit_node().description().unwrap().contains(&after));
        h.get_by_label("入れ替える");
        h.get_by_label("やめる");
        let ctx = h.ctx.clone();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(ctx.content_rect()),
                ..Default::default()
            },
            |ui| h.state_mut().show_operation_customize_dialog(ui.ctx()),
        );
        let mut drawn = Vec::new();
        for shape in &out.shapes {
            texts(&shape.shape, &mut drawn);
        }
        out.textures_delta.clear();
        assert!(
            drawn.iter().any(|text| text == &after),
            "missing after cell: {after}"
        );
        for text in drawn {
            assert!(!text.contains("(動画のとき ("), "{text}");
            assert!(!text.contains("(音楽のとき ("), "{text}");
        }
    }
}

macro_rules! ux_target_open {
    ($h:ident,$menu:expr) => {{
        $h.get_by_label($menu).scroll_to_me();
        $h.run_steps(8);
        $h.get_by_label($menu).click();
        $h.run_steps(8);
    }};
}
macro_rules! ux_dialog {
    ($s:expr, $size:expr) => {{
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        app.operation_customize_state = Some(Box::new($s));
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size($size)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run_steps(8);
        h
    }};
}

#[test]
fn ux_right_drag_all_screens_and_modes_change_only_the_matching_draft_and_keep_geometry() {
    use crate::ring_shortcut::RightDragMode as M;
    use egui_kittest::kittest::Queryable;
    for screen in Screen::all() {
        let expected_context = if screen.is_edit() {
            RightDragContext::EditMode
        } else {
            match screen {
                Screen::Grid => RightDragContext::Grid,
                Screen::Video => RightDragContext::VideoFullscreen,
                _ => RightDragContext::ImageFullscreen,
            }
        };
        assert_eq!(right_drag_context(screen), expected_context);
        for mode in [M::Disabled, M::RingShortcut, M::MouseGesture] {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            s.operation_tab = OperationCustomizeTab::Input;
            s.operation_view.input = Input::Gesture(vec![D::Down]);
            s.operation_view.input_screen = Some(screen);
            s.settings
                .ring_shortcuts
                .set_right_drag_mode(expected_context, mode.clone());
            let before = s.settings.ring_shortcuts.clone();
            let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
            let name = if screen.is_edit() {
                "編集画面"
            } else if matches!(screen, Screen::Image | Screen::PageOverview) {
                "画像・ページ一覧"
            } else {
                expected_context.label()
            };
            let button = match mode {
                M::Disabled => format!("{name} / 右ドラッグ: ジェスチャ"),
                M::RingShortcut => format!("{name} / 右ドラッグ: ジェスチャ"),
                _ => format!("{name} / 右ドラッグ: ジェスチャ"),
            };
            h.get_by_label(&button).scroll_to_me();
            h.run_steps(8);
            let window = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                .unwrap();
            let lower = h.get_by_label("割り当て候補を検索").rect();
            let rect = h.get_by_label(&button).rect();
            assert_eq!(
                h.get_by_label(&button).accesskit_node().toggled(),
                Some(if mode == M::MouseGesture {
                    egui::accesskit::Toggled::True
                } else {
                    egui::accesskit::Toggled::False
                })
            );
            assert_eq!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ring_shortcuts,
                before,
                "drawing must not enable gestures"
            );
            if mode != M::MouseGesture {
                h.get_by_label(&button).click();
                h.run_steps(8);
                let mut expected = before.clone();
                expected.set_right_drag_mode(expected_context, M::MouseGesture);
                assert_eq!(
                    h.state()
                        .operation_customize_state
                        .as_ref()
                        .unwrap()
                        .settings
                        .ring_shortcuts,
                    expected
                );
                assert_eq!(
                    h.get_by_label(&format!("{name} / 右ドラッグ: ジェスチャ"))
                        .rect(),
                    rect
                );
                assert_eq!(h.get_by_label("割り当て候補を検索").rect(), lower);
                assert_eq!(
                    h.ctx
                        .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                        .unwrap(),
                    window
                );
            }
            let live = h.state().settings.ring_shortcuts.clone();
            h.get_by_label("キャンセル").click();
            h.run_steps(8);
            if let Some(discard) = h.query_by_label("破棄して閉じる") {
                discard.click();
            }
            h.run_steps(8);
            assert_eq!(h.state().settings.ring_shortcuts, live);
        }
    }
}

#[test]
fn ux_right_drag_status_exists_in_management_common_and_operation_entries_without_clearing_keys() {
    use crate::ring_shortcut::RightDragMode as M;
    use egui_kittest::kittest::Queryable;
    for entry in 0..4 {
        let mut s = state();
        s.assignment_screens = ALL_SCREENS;
        let (context, name) = if entry == 0 {
            (RightDragContext::Grid, "一覧")
        } else if entry < 3 {
            (RightDragContext::EditMode, "編集画面")
        } else {
            (RightDragContext::Grid, "一覧")
        };
        s.settings
            .ring_shortcuts
            .set_right_drag_mode(context, M::RingShortcut);
        if entry == 3 {
            let target = controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
            s.operation_view.selected = Some(target.clone());
            s.operation_view.targets = vec![Screen::Grid];
            open_key_edit(&mut s, KeyAction::GridCopyFiles);
            s.key_edit_mut().inputs[0] = "Ctrl+F24".into();
            s.command_edit_error = Some("編集中の誤り".into());
            s.command_edit_notice = Some("編集中の通知".into());
        } else {
            s.operation_tab = OperationCustomizeTab::Input;
            s.operation_view.input = match entry {
                0 => Input::Gestures,
                1 => Input::EditCommonProfiles,
                _ => Input::EditCommon(vec![D::Right]),
            };
            s.operation_view.input_screen = Some(Screen::Grid);
        }
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        if entry == 3 {
            ux_target_open!(h, "形を追加");
        }
        let label = format!("{name} / 右ドラッグ: ジェスチャ");
        h.get_by_label(&label).scroll_to_me();
        h.run_steps(8);
        h.get_by_label(&label).click();
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(
            s.settings.ring_shortcuts.right_drag_mode(context),
            M::MouseGesture
        );
        if entry == 3 {
            assert!(s.operation_edit.key_open());
            assert_eq!(s.command_edit_error.as_deref(), Some("編集中の誤り"));
            assert_eq!(s.command_edit_notice.as_deref(), Some("編集中の通知"));
        }
    }
}

#[test]
fn ux_screen_input_restore_preserves_every_other_input_and_screen() {
    use egui_kittest::kittest::Queryable;
    for screen in Screen::all() {
        for input in [
            Input::Button(MouseButtonSlot::Back),
            Input::Ring(RingDirection::Up),
            Input::Gesture(vec![D::Up, D::Down, D::Right]),
        ] {
            if screen.is_edit() && matches!(input, Input::Ring(_)) {
                continue;
            }
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            s.operation_tab = OperationCustomizeTab::Input;
            s.operation_view.input = input.clone();
            s.operation_view.input_screen = Some(screen);
            model::write(
                &mut s.settings.ring_shortcuts,
                screen,
                &input,
                Some(RingActionId::CopyFiles),
            );
            // A screen-wide reset must not pass as a reset of this one input.
            let other_input = match &input {
                Input::Button(_) => Input::Button(MouseButtonSlot::Forward),
                Input::Ring(_) => Input::Ring(RingDirection::Down),
                Input::Gesture(_) => Input::Gesture(vec![D::Up, D::Down, D::Left]),
                _ => unreachable!(),
            };
            model::write(
                &mut s.settings.ring_shortcuts,
                screen,
                &other_input,
                Some(RingActionId::CopyFiles),
            );
            let other_before = model::resolved(
                &s.settings.ring_shortcuts,
                screen,
                &other_input,
                ALL_SCREENS,
            );
            let mut screen_reset = s.settings.ring_shortcuts.clone();
            model::reset_screen(&mut screen_reset, screen, input.kind());
            assert_ne!(
                model::resolved(&screen_reset, screen, &other_input, ALL_SCREENS).action,
                other_before.action,
                "{screen:?} / {other_input:?}: detect a screen-wide reset"
            );
            let mut expected = s.settings.ring_shortcuts.clone();
            if let Input::Gesture(pattern) = &input {
                if screen.is_added() {
                    if let Some(fields) = expected.screens.get_mut(screen.name()) {
                        fields.gestures.retain(|b| b.pattern != *pattern);
                    }
                    expected.screens.retain(|_, f| !f.is_empty());
                } else {
                    expected
                        .mouse_gesture_profile_mut(right_drag_context(screen))
                        .bindings
                        .retain(|b| b.pattern != *pattern);
                }
            } else if screen.is_added() {
                model::write(&mut expected, screen, &input, None);
            } else {
                let original = model::resolved(
                    &RingShortcutSettings::default(),
                    screen,
                    &input,
                    ALL_SCREENS,
                )
                .action;
                model::write(&mut expected, screen, &input, Some(original));
            }
            let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
            let input_name = if matches!(input, Input::Gesture(_)) {
                format!("ジェスチャ {}", input.label())
            } else {
                input.label()
            };
            let label = format!(
                "{}の{}を{}",
                screen.label(),
                input_name,
                if screen.is_added() {
                    "元の動作に戻す"
                } else {
                    "既定に戻す"
                }
            );
            h.get_by_label(&label).click();
            h.run_steps(8);
            assert_eq!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ring_shortcuts,
                expected
            );
            assert_eq!(
                model::resolved(
                    &h.state()
                        .operation_customize_state
                        .as_ref()
                        .unwrap()
                        .settings
                        .ring_shortcuts,
                    screen,
                    &other_input,
                    ALL_SCREENS,
                )
                .action,
                other_before.action,
                "{screen:?} / {other_input:?} must survive"
            );
            if let Input::Gesture(pattern) = &input {
                assert!(
                    !model::gesture_rows(&expected, screen)
                        .iter()
                        .any(|b| b.pattern == *pattern)
                );
            }
        }
    }
}

#[test]
fn ux_bulk_restore_buttons_keep_the_existing_screen_reset_results() {
    use egui_kittest::kittest::{NodeT, Queryable};
    for screen in Screen::all() {
        for (label, kind) in [
            ("マウスのボタン 3 つを", route::AssignmentInput::MouseButton),
            ("リング 8 方向を", route::AssignmentInput::Ring),
            ("ジェスチャを全部", route::AssignmentInput::Gesture),
        ] {
            let mut s = snapshots::OperationCustomizeSnapshot::new("many").into_state();
            s.operation_tab = OperationCustomizeTab::Settings;
            for input in [
                Input::Button(MouseButtonSlot::Back),
                Input::Ring(RingDirection::Up),
                Input::Gesture(vec![D::Down]),
            ] {
                model::write(
                    &mut s.settings.ring_shortcuts,
                    screen,
                    &input,
                    Some(RingActionId::CopyFiles),
                );
            }
            let mut expected = s.settings.ring_shortcuts.clone();
            model::reset_screen(&mut expected, screen, kind);
            let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
            h.get_by_label("初期値へ戻す画面").scroll_to_me();
            h.run_steps(8);
            if screen != Screen::Grid {
                h.get_by_label("初期値へ戻す画面").click();
                h.run_steps(8);
                // The popup scrolls, so the later screens start below its lower edge.
                h.query_all_by_label(screen.label())
                    .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
                    .expect("screen option")
                    .scroll_to_me();
                h.run_steps(8);
                let option = h
                    .query_all_by_label(screen.label())
                    .find(|n| {
                        n.accesskit_node().role() == egui::accesskit::Role::Button
                            && h.ctx
                                .layer_id_at(n.rect().center())
                                .is_some_and(|l| l.order == egui::Order::Foreground)
                    })
                    .expect("screen option in the open reset popup");
                option.click();
                h.run_steps(8);
            }
            let label = format!(
                "{}{}",
                label,
                if screen.is_added() {
                    "元の動作に戻す"
                } else {
                    "既定に戻す"
                }
            );
            if screen.is_edit() && kind == route::AssignmentInput::Ring {
                assert!(h.get_by_label(&label).accesskit_node().is_disabled());
                continue;
            }
            h.get_by_label(&label).scroll_to_me();
            h.run_steps(8);
            h.get_by_label(&label).click();
            h.run_steps(8);
            assert_eq!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ring_shortcuts,
                expected
            );
        }
    }
}

#[test]
fn ux_confirmation_buttons_follow_the_table_and_remain_visible_in_both_tabs() {
    use egui_kittest::kittest::Queryable;
    for tab in [
        OperationCustomizeTab::Commands,
        OperationCustomizeTab::Input,
    ] {
        for long in [false, true] {
            let mut s = snapshots::OperationCustomizeSnapshot::new(if long {
                "ux_long_confirmation"
            } else {
                "replace"
            })
            .into_state();
            s.operation_tab = tab;
            let change = &s.operation_edit.proposal().unwrap().changes[0];
            let row = format!(
                "{}: {} → {}",
                change.screen.label(),
                row_owner::label(&change.before, change.screen),
                row_owner::label(&change.after, change.screen)
            );
            let p = s.operation_edit.proposal().unwrap();
            let last = if let Some((screen, reason)) = p.unchanged.last() {
                let before = model::resolved(
                    &s.settings.ring_shortcuts,
                    *screen,
                    &p.input,
                    s.assignment_screens,
                )
                .action;
                format!(
                    "{}: {} / 変わりません ({})",
                    screen.label(),
                    row_owner::label(&before, *screen),
                    reason.short()
                )
            } else {
                row.clone()
            };
            let note = (!p.inherited.is_empty()).then(|| {
                format!(
                    "画像を引き継いでいる画面 (そこも変わります): {}",
                    p.inherited
                        .iter()
                        .map(|s| s.label())
                        .collect::<Vec<_>>()
                        .join("、")
                )
            });
            let mut h = ux_dialog!(s, egui::vec2(1093.0, 614.0));
            let accept = h.get_by_label("入れ替える").rect();
            let cancel = h.get_by_label("やめる").rect();
            assert!(h.ctx.content_rect().contains_rect(accept));
            assert!(h.ctx.content_rect().contains_rect(cancel));
            assert!(accept.left() > h.get_by_label("キャンセル").rect().right());
            if !long {
                let table_bottom = h.get_by_label(&last).rect().bottom();
                let bottom = note
                    .as_ref()
                    .map(|text| h.get_by_label(text).rect().bottom())
                    .unwrap_or(table_bottom);
                assert!(bottom >= table_bottom);
                assert!(
                    accept.top() >= bottom && accept.top() - bottom < 20.0,
                    "{tab:?}/{long}: table_bottom={table_bottom}, note_bottom={bottom}, accept_top={}, gap={}",
                    accept.top(),
                    accept.top() - bottom
                );
            }
            h.get_by_label("やめる").click();
            h.run_steps(8);
            assert!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .operation_edit
                    .proposal()
                    .is_none()
            );
        }
    }
}

#[test]
fn ux_grouped_ring_names_values_and_accessibility_use_the_grouped_target() {
    use egui_kittest::kittest::Queryable;
    let s = snapshots::OperationCustomizeSnapshot::new("ring").into_state();
    let h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    h.get_by_label("一覧・画像・動画のリング (8方向)");
    for &d in RingDirection::all() {
        let name = format!("リング全体から選ぶ: 一覧・画像・動画 / {}", d.label());
        let row = h.get_by_label(&name);
        assert!(row.rect().is_positive());
        h.get_by_label(&format!(
            "リングの方向を選ぶ: 一覧・画像・動画 / {}",
            d.label()
        ));
    }
    assert!(h.query_by_label("画像のリング (8方向)").is_none());
}

#[test]
fn ux_registering_an_assignment_does_not_enable_right_drag() {
    use crate::ring_shortcut::RightDragMode;
    use egui_kittest::kittest::Queryable;
    let mut app = crate::app::setup_app_for_test();
    app.settings
        .ring_shortcuts
        .set_right_drag_mode(RightDragContext::EditMode, RightDragMode::Disabled);
    app.settings.ring_shortcuts.mouse_gestures_edit.bindings =
        vec![MouseGestureBinding::new(vec![D::Right], RingActionId::None)];
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    open_action_add_menu!(h, Screen::Erase, KeyAction::EraseUndo, "形を追加");
    let label = format!(
        "{}に{}を追加",
        Input::Gesture(vec![D::Right]).label(),
        row_owner::key_label(KeyAction::EraseUndo)
    );
    h.get_by_label(&label).click();
    h.run_steps(8);
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert!(!matches!(
        model::resolved(
            &s.settings.ring_shortcuts,
            Screen::Erase,
            &Input::Gesture(vec![D::Right]),
            s.assignment_screens
        )
        .action,
        RingActionId::None
    ));
    assert_eq!(
        s.settings
            .ring_shortcuts
            .right_drag_mode(RightDragContext::EditMode),
        RightDragMode::Disabled
    );
}

#[test]
fn ux_ring_status_switches_only_its_selected_context_and_keeps_the_next_row_fixed() {
    use crate::ring_shortcut::RightDragMode as M;
    use egui_kittest::kittest::Queryable;
    for &screen in model::PRIMARY {
        for mode in [M::Disabled, M::MouseGesture, M::RingShortcut] {
            let mut s = state();
            s.operation_tab = OperationCustomizeTab::Input;
            s.operation_view.input = Input::Ring(RingDirection::Up);
            s.operation_view.input_screen = Some(screen);
            let context = right_drag_context(screen);
            s.settings
                .ring_shortcuts
                .set_right_drag_mode(context, mode.clone());
            let mut expected = s.settings.ring_shortcuts.clone();
            let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
            let name = if context == RightDragContext::ImageFullscreen
                && h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .assignment_screens
                    .contains(&Screen::PageOverview)
            {
                "画像・ページ一覧"
            } else {
                context.label()
            };
            let label = match mode {
                M::Disabled => format!("{name} / 右ドラッグ: リング"),
                M::MouseGesture => format!("{name} / 右ドラッグ: リング"),
                _ => format!("{name} / 右ドラッグ: リング"),
            };
            h.get_by_label(&label).scroll_to_me();
            h.run_steps(8);
            let rect = h.get_by_label(&label).rect();
            let next = h.get_by_label("割り当て候補を検索").rect();
            if mode != M::RingShortcut {
                h.get_by_label(&label).click();
                h.run_steps(8);
                expected.set_right_drag_mode(context, M::RingShortcut);
            }
            assert_eq!(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ring_shortcuts,
                expected
            );
            assert_eq!(
                h.get_by_label(&format!("{name} / 右ドラッグ: リング"))
                    .rect(),
                rect
            );
            assert_eq!(h.get_by_label("割り当て候補を検索").rect(), next);
        }
    }
}

#[test]
fn ux_keyboard_filter_and_restore_use_screen_wording_in_the_real_dialog() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = Input::Keyboard;
    s.operation_view.key_input = "Ctrl+F24".into();
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    h.get_by_label("キーを割り当てる画面").scroll_to_me();
    h.run_steps(8);
    h.get_by_label("キーを割り当てる画面");
    h.get_by_label("このキーをすべての画面で既定に戻す");
    assert!(h.query_by_label("キーを割り当てる場所").is_none());
}

#[test]
fn ux_mixed_right_drag_status_reports_partial_availability_and_switches_independently() {
    use crate::ring_shortcut::RightDragMode as M;
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = Input::Gesture(vec![D::Down]);
    s.operation_view.input_screen = None;
    s.settings
        .ring_shortcuts
        .set_right_drag_mode(RightDragContext::Grid, M::MouseGesture);
    s.settings
        .ring_shortcuts
        .set_right_drag_mode(RightDragContext::ImageFullscreen, M::Disabled);
    s.settings
        .ring_shortcuts
        .set_right_drag_mode(RightDragContext::VideoFullscreen, M::RingShortcut);
    let mut expected = s.settings.ring_shortcuts.clone();
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    let warning = "右ドラッグで働かない画面があります。下で「ジェスチャ」を選ぶと使えます。切り替えた画面では、右ドラッグのリングは働かなくなります";
    h.get_by_label(warning);
    let used = "一覧 / 右ドラッグ: ジェスチャ";
    assert_eq!(
        h.get_by_label(used).accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    h.get_by_label(used).click();
    h.run_steps(8);
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts,
        expected
    );
    let video = format!(
        "{} / 右ドラッグ: ジェスチャ",
        RightDragContext::VideoFullscreen.label()
    );
    for (label, context) in [
        (
            "画像・ページ一覧 / 右ドラッグ: ジェスチャ",
            RightDragContext::ImageFullscreen,
        ),
        (video.as_str(), RightDragContext::VideoFullscreen),
    ] {
        h.get_by_label(label).scroll_to_me();
        h.run_steps(8);
        let lower = h.get_by_label("割り当て候補を検索").rect();
        h.get_by_label(label).click();
        h.run_steps(8);
        expected.set_right_drag_mode(context, M::MouseGesture);
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .ring_shortcuts,
            expected
        );
        assert_eq!(h.get_by_label("割り当て候補を検索").rect(), lower);
        if context == RightDragContext::ImageFullscreen {
            h.get_by_label(warning);
        }
    }
    h.get_by_label("右ドラッグで使えます");
}

#[test]
fn ux_compact_right_drag_setting_and_status_share_the_assignment_value_row() {
    use crate::ring_shortcut::RightDragMode as M;
    use egui_kittest::kittest::Queryable;
    for mode in [M::Disabled, M::RingShortcut, M::MouseGesture] {
        let mut s = state();
        let target = controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
        s.operation_view.selected = Some(target);
        s.operation_view.targets = vec![Screen::Grid];
        model::write(
            &mut s.settings.ring_shortcuts,
            Screen::Grid,
            &Input::Gesture(vec![D::Right]),
            Some(RingActionId::Key(KeyAction::GridCopyFiles)),
        );
        s.settings
            .ring_shortcuts
            .set_right_drag_mode(RightDragContext::Grid, mode.clone());
        let mut h = ux_dialog!(s, egui::vec2(1920.0, 1200.0));
        let button = match mode {
            M::Disabled => "一覧 / 右ドラッグ: ジェスチャ",
            M::RingShortcut => "一覧 / 右ドラッグ: ジェスチャ",
            _ => "一覧 / 右ドラッグ: ジェスチャ",
        };
        h.get_by_label(button).scroll_to_me();
        h.run_steps(8);
        let rect = h.get_by_label(button).rect();
        let heading = h.get_by_label("右ドラッグの設定").rect();
        assert!((heading.center().y - rect.center().y).abs() <= 1.0);
        if mode == M::MouseGesture {
            assert!(h.query_by_label("(働きません)").is_none());
        } else {
            let status = h.get_by_label("(働きません)").rect();
            assert!(
                (status.center().y - rect.center().y).abs() <= 1.0 && status.left() > rect.right()
            );
        }
    }
}

macro_rules! ux_target_dialog {
    ($key:expr, $size:expr) => {{
        let mut s = state();
        s.assignment_screens = ALL_SCREENS;
        let target = controls::OperationOverviewTarget::Key($key);
        s.operation_view.selected = Some(target.clone());
        by_operation::select_targets(&mut s, &target);
        ux_dialog!(s, $size)
    }};
}

#[test]
fn ux_target_checks_leave_existing_assignments_and_editor_fixed() {
    use egui_kittest::kittest::Queryable;
    let mut h = ux_target_dialog!(KeyAction::FsOpenFolderInExplorer, egui::vec2(1600.0, 900.0));
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    for screen in [Screen::Image, Screen::Video] {
        model::write(
            &mut s.settings.ring_shortcuts,
            screen,
            &Input::Button(MouseButtonSlot::Back),
            Some(RingActionId::Key(KeyAction::FsOpenFolderInExplorer)),
        );
    }
    h.run_steps(8);
    let row = h.get_by_label("戻るボタンの割り当てを外す: 画像").rect();
    let before = h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .clone();
    ux_target_open!(h, "ボタンを追加");
    h.get_by_label("追加先: 画像").click();
    h.run_steps(8);
    assert_eq!(
        h.get_by_label("戻るボタンの割り当てを外す: 画像").rect(),
        row
    );
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts,
        before
    );
}
#[test]
fn ux_target_edit_only_saved_assignments_are_visible_without_selected_targets() {
    use egui_kittest::kittest::Queryable;
    let mut h = ux_target_dialog!(KeyAction::EraseUndo, egui::vec2(1600.0, 900.0));
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    model::write(
        &mut s.settings.ring_shortcuts,
        Screen::Erase,
        &Input::Button(MouseButtonSlot::Back),
        Some(RingActionId::Key(KeyAction::EraseUndo)),
    );
    s.operation_view.targets.clear();
    h.run_steps(8);
    h.get_by_label("戻るボタンの割り当てを外す: 消しゴム");
}
#[test]
fn ux_target_empty_selection_disables_candidates_and_recording() {
    use egui_kittest::kittest::Queryable;
    let mut h = ux_target_dialog!(KeyAction::FsOpenFolderInExplorer, egui::vec2(1600.0, 900.0));
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_view
        .targets
        .clear();
    ux_target_open!(h, "形を追加");
    h.get_by_label("使う画面を選んでください");
    assert!(h.get_by_label("描いて追加…").accesskit_node().is_disabled());
    for node in h.query_all_by_label_contains("を追加") {
        if node.accesskit_node().description().is_some() {
            assert!(node.accesskit_node().is_disabled());
        }
    }
}
#[test]
fn ux_target_single_eligible_screen_is_always_the_destination() {
    use egui_kittest::kittest::Queryable;
    let mut h = ux_target_dialog!(KeyAction::EraseUndo, egui::vec2(1600.0, 900.0));
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_view
        .targets
        .clear();
    ux_target_open!(h, "ボタンを追加");
    h.get_by_label("消しゴムで使います");
    assert!(h.query_all_by_label_contains("追加先: ").next().is_none());
}
#[test]
fn ux_target_unavailable_kind_reason_is_not_a_wrong_screen_message() {
    use egui_kittest::kittest::Queryable;
    let h = ux_target_dialog!(KeyAction::EraseUndo, egui::vec2(1600.0, 900.0));
    h.get_by_label("リングでは使えない操作です");
    assert!(h.query_by_label("方向を追加").is_none());
}
#[test]
fn ux_target_assignment_writes_only_the_checked_screens() {
    use egui_kittest::kittest::Queryable;
    let mut h = ux_target_dialog!(KeyAction::FsOpenFolderInExplorer, egui::vec2(1600.0, 900.0));
    let input = Input::Button(MouseButtonSlot::Back);
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    for screen in [Screen::Image, Screen::Video] {
        model::write(
            &mut s.settings.ring_shortcuts,
            screen,
            &input,
            Some(RingActionId::None),
        );
    }
    let mut expected = s.settings.ring_shortcuts.clone();
    s.operation_view.targets = vec![Screen::Video];
    model::write(
        &mut expected,
        Screen::Video,
        &input,
        Some(RingActionId::Key(KeyAction::FsOpenFolderInExplorer)),
    );
    ux_target_open!(h, "ボタンを追加");
    let label = format!(
        "戻るボタンに{}を追加",
        row_owner::key_label(KeyAction::FsOpenFolderInExplorer)
    );
    h.get_by_label(&label).click();
    h.run_steps(8);
    if let Some(confirm) = h.query_by_label("入れ替える") {
        confirm.click();
        h.run_steps(8);
    }
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts,
        expected
    );
}
#[test]
fn ux_target_check_keeps_menu_open_and_candidate_and_window_rects_fixed() {
    use egui_kittest::kittest::Queryable;
    let mut h = ux_target_dialog!(KeyAction::FsOpenFolderInExplorer, egui::vec2(1600.0, 900.0));
    open_key_edit(
        h.state_mut().operation_customize_state.as_mut().unwrap(),
        KeyAction::FsOpenFolderInExplorer,
    );
    h.run_steps(8);
    ux_target_open!(h, "ボタンを追加");
    let label = format!(
        "戻るボタンに{}を追加",
        row_owner::key_label(KeyAction::FsOpenFolderInExplorer)
    );
    let row = h.get_by_label(&label).rect();
    let popup = assignment_menu_rect(&h.ctx, row);
    for _ in 0..2 {
        h.get_by_label("追加先: 画像").click();
        h.run_steps(8);
        assert_eq!(h.get_by_label(&label).rect(), row);
        assert_eq!(assignment_menu_rect(&h.ctx, row), popup);
        assert!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_edit
                .key_open()
        );
    }
}
#[test]
fn ux_target_selecting_a_different_operation_resets_menu_choices() {
    use egui_kittest::kittest::Queryable;
    let mut h = ux_target_dialog!(KeyAction::FsOpenFolderInExplorer, egui::vec2(1600.0, 900.0));
    ux_target_open!(h, "ボタンを追加");
    h.get_by_label("追加先: 画像").click();
    h.run_steps(8);
    h.event(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    });
    h.run_steps(8);
    let next = format!(
        "操作を選ぶ: {} / {}",
        KeyAction::FsMinimizeWindow.context().description(),
        row_owner::key_label(KeyAction::FsMinimizeWindow)
    );
    h.get_by_label("操作を検索").click();
    h.run_steps(8);
    h.get_by_label("操作を検索")
        .type_text(&row_owner::key_label(KeyAction::FsMinimizeWindow));
    h.run_steps(8);
    h.get_by_label(&next).scroll_to_me();
    h.run_steps(8);
    h.get_by_label(&next).click();
    h.run_steps(8);
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .targets
            .contains(&Screen::Image)
    );
}
#[test]
fn ux_target_small_menus_reach_both_screen_choices_and_last_candidate() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut s = state();
        s.assignment_screens = ALL_SCREENS;
        let key = KeyAction::FsOpenFolderInExplorer;
        s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(key));
        s.operation_view.targets = vec![Screen::Image, Screen::Video];
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        app.operation_customize_state = Some(Box::new(s));
        let mut h = crate::test_ui::builder()
            .with_size(size)
            .with_pixels_per_point(scale)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run_steps(8);
        ux_target_open!(h, "方向を追加");
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label("追加先: 画像").rect())
        );
        let label = format!(
            "{}に{}を追加",
            Input::Ring(*RingDirection::all().last().unwrap()).label(),
            row_owner::key_label(key)
        );
        h.get_by_label(&label).scroll_to_me();
        h.run_steps(8);
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label(&label).rect())
        );
        h.get_by_label("追加先: 画像").scroll_to_me();
        h.run_steps(8);
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label("追加先: 画像").rect())
        );
    }
}

macro_rules! ux_height_strokes {
    ($h:ident,$finish:expr) => {{
        let mut pos = $h.get_by_label("ジェスチャを描く領域").rect().center();
        $h.event(egui::Event::PointerMoved(pos));
        $h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        $h.run_steps(1);
        for delta in [
            egui::vec2(0.0, -40.0),
            egui::vec2(-40.0, 0.0),
            egui::vec2(0.0, 40.0),
            egui::vec2(40.0, 0.0),
            egui::vec2(0.0, -40.0),
        ] {
            pos += delta;
            $h.event(egui::Event::PointerMoved(pos));
            $h.run_steps(1);
        }
        $h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        $h.run_steps(8);
        if $finish == "更新" {
            $h.get_by_label("更新後は先の行が使われるため働きません");
        }
        $h.get_by_label($finish).click();
        $h.run_steps(1);
    }};
}

#[test]
fn ux_family_table_covers_every_numbered_sequence_and_candidate_owner() {
    use std::collections::{BTreeMap, HashSet};
    let mut groups = BTreeMap::<String, Vec<KeyAction>>::new();
    for &key in KeyAction::all() {
        let name = key.ini_name();
        let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
        if prefix != name {
            groups.entry(prefix.into()).or_default().push(key);
        }
    }
    let mut all = HashSet::new();
    for (id, family) in crate::keymap::OPERATION_FAMILIES.iter().enumerate() {
        let first = family.actions[0];
        for (index, &key) in family.actions.iter().enumerate() {
            assert!(all.insert(key));
            assert_eq!(crate::keymap::operation_family(key), Some(id));
            assert_eq!(key.context(), first.context());
            assert_eq!(key.assignment_category(), first.assignment_category());
            let name = key.ini_name();
            let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
            assert_eq!(name[prefix.len()..].parse::<usize>().unwrap(), index + 1);
        }
    }
    assert_eq!(crate::keymap::OPERATION_FAMILIES.len(), 14);
    assert_eq!(all.len(), 230);
    for keys in groups.values().filter(|keys| keys.len() >= 10) {
        for key in keys {
            assert!(all.contains(key), "{key:?}");
        }
    }
    for screen in Screen::all() {
        for input in route::AssignmentInput::all() {
            for row in candidates::build_rows(screen.into(), input, ALL_SCREENS) {
                if let Some(key) = row_owner::key(&row.action, screen) {
                    let name = key.ini_name();
                    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
                    if groups.get(prefix).is_some_and(|keys| keys.len() >= 10) {
                        assert!(all.contains(&key));
                    }
                }
            }
        }
    }
}

#[test]
fn ux_family_arrangement_preserves_members_and_other_rows() {
    let rows = [
        KeyAction::GlobalOpenFolder,
        KeyAction::ScriptSlot1,
        KeyAction::ScriptSlot2,
        KeyAction::GridCopyFiles,
    ];
    let mut open = std::collections::BTreeSet::new();
    let closed = families::arrange(&rows, |a| Some(*a), &open);
    assert_eq!(
        closed,
        vec![
            families::Entry::Action(0),
            families::Entry::Family {
                id: 0,
                members: vec![1, 2]
            },
            families::Entry::Action(3)
        ]
    );
    open.insert(0);
    let expanded = families::arrange(&rows, |a| Some(*a), &open);
    assert_eq!(expanded.len(), 5);
    assert_eq!(expanded[0], closed[0]);
    assert_eq!(expanded[4], closed[2]);
}

#[test]
fn ux_family_actual_dialog_expands_collapses_keeps_selection_and_draft_and_resets_on_reopen() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.open_families.clear();
    s.operation_view.filters.category = KeyAction::ScriptSlot1.assignment_category().into();
    let before = s.settings.keymap.clone();
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    let family = &crate::keymap::OPERATION_FAMILIES[0];
    let place = family.actions[0].context().description();
    let open = format!("{}{}を開く", family.title, place);
    let close = format!("{}{}を閉じる", family.title, place);
    h.get_by_label(&open).click();
    h.run_steps(8);
    let label = format!(
        "操作を選ぶ: {} / {}",
        place,
        row_owner::key_label(KeyAction::ScriptSlot1)
    );
    h.get_by_label(&label).click();
    h.run_steps(8);
    h.get_by_label(&close).click();
    h.run_steps(8);
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .selected,
        Some(controls::OperationOverviewTarget::Key(
            KeyAction::ScriptSlot1
        ))
    );
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .keymap,
        before
    );
    h.get_by_label("キャンセル").click();
    h.run_steps(8);
    h.state_mut().show_operation_customize = true;
    h.run_steps(8);
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .open_families
            .is_empty()
    );
}

#[test]
fn ux_family_filters_unfold_and_peer_reveal_opens_before_scrolling() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.open_families.clear();
    s.operation_view.filters.category = KeyAction::ScriptSlot1.assignment_category().into();
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    h.get_by_label("操作を検索").click();
    h.run_steps(8);
    h.get_by_label("操作を検索")
        .type_text(&row_owner::key_label(KeyAction::ScriptSlot2));
    h.run_steps(8);
    assert!(
        h.query_all_by_label_contains("スクリプト操作 1〜20")
            .next()
            .is_none()
    );
    let target = KeyAction::ScriptSlot2;
    key_status::open_peer(
        h.state_mut().operation_customize_state.as_mut().unwrap(),
        target,
    );
    h.run_steps(8);
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .open_families
            .contains(&0)
    );
    for filter in [0, 1, 5, 6] {
        let s = h.state_mut().operation_customize_state.as_mut().unwrap();
        s.operation_view.filters.command_filter.clear();
        s.operation_view.filters.input_filter = filter;
        h.run_steps(8);
        if filter != 0 {
            assert!(
                h.query_all_by_label_contains("スクリプト操作 1〜20")
                    .next()
                    .is_none()
            );
        }
    }
}

#[test]
fn ux_family_both_candidate_views_expand_and_allow_numbered_operations() {
    use egui_kittest::kittest::Queryable;
    for keyboard in [false, true] {
        let mut s = state();
        s.operation_view.open_families.clear();
        s.operation_tab = OperationCustomizeTab::Input;
        s.operation_view.input = if keyboard {
            Input::Keyboard
        } else {
            Input::Button(MouseButtonSlot::Back)
        };
        s.operation_view.input_screen = Some(Screen::Grid);
        s.operation_view.key_input = "Ctrl+F24".into();
        s.operation_view.filters.candidate_category =
            KeyAction::ScriptSlot1.assignment_category().into();
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        let family = &crate::keymap::OPERATION_FAMILIES[0];
        let label = format!(
            "{}{}を開く",
            family.title,
            family.actions[0].context().description()
        );
        h.get_by_label(&label).scroll_to_me();
        h.run_steps(8);
        h.get_by_label(&label).click();
        h.run_steps(8);
        let prefix = if keyboard {
            "キーに追加:"
        } else {
            "一覧に割り当てる:"
        };
        let row = h
            .query_all_by_label_contains(prefix)
            .find(|n| {
                let label = n.accesskit_node().label().unwrap();
                label.contains("スクリプト操作 1 /") || label.ends_with("スクリプト操作 1")
            })
            .expect("expanded first operation");
        row.click();
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        if keyboard {
            assert!(
                s.settings
                    .keymap
                    .override_chord_labels(KeyAction::ScriptSlot1)
                    .is_some()
            );
        } else {
            assert_eq!(
                model::resolved(
                    &s.settings.ring_shortcuts,
                    Screen::Grid,
                    &Input::Button(MouseButtonSlot::Back),
                    s.assignment_screens
                )
                .action,
                route::canonical(
                    RingActionId::Key(KeyAction::ScriptSlot1),
                    Screen::Grid,
                    route::AssignmentInput::MouseButton
                )
            );
        }
    }
}

#[test]
fn ux_height_normal_and_key_editor_preserve_screen_specific_row_budgets() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1600.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut s = state();
        s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
            KeyAction::GridCopyFiles,
        ));
        s.operation_view.targets = vec![Screen::Grid];
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        app.operation_customize_state = Some(Box::new(s));
        let mut h = crate::test_ui::builder()
            .with_size(size)
            .with_pixels_per_point(scale)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run_steps(8);
        let before = operation_list_editor_layout(&h.ctx);
        let add = h.get_by_label("キーを追加").rect();
        let ok = h.get_by_label("  OK  ").rect();
        assert!(before.1.height() <= by_operation::EDITOR_HEIGHT);
        h.get_by_label("キーを追加").click();
        h.run_steps(8);
        let editing = operation_list_editor_layout(&h.ctx);
        if size.y > 614.0 {
            assert!(editing.1.height() > before.1.height());
        } else {
            assert!(editing.1.height() >= before.1.height());
        }
        assert_eq!(editing.3, before.3);
        let spacing = h
            .ctx
            .data(|d| d.get_temp::<f32>(egui::Id::unique("operation_height_spacing")))
            .unwrap();
        let minimum_rows = 5.0;
        if size.y > 614.0 {
            assert!(editing.0.height() >= minimum_rows * (ROW_HEIGHT + spacing) - spacing);
        }
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label("  OK  ").rect())
        );

        assert_eq!(h.get_by_label("  OK  ").rect(), ok);
        assert!(
            editing
                .1
                .contains_rect(h.get_by_label("キーの変更を適用").rect())
        );
        assert!(editing.1.contains_rect(h.get_by_label("キー 1").rect()));
        h.get_by_label("変更せずに閉じる").click();
        h.run_steps(8);
        assert_eq!(operation_list_editor_layout(&h.ctx).1, before.1);
        assert_eq!(h.get_by_label("キーを追加").rect(), add);
    }
}

#[test]
fn ux_height_recorded_gesture_shows_disabled_drag_guidance_in_the_first_return_frame() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input_screen = Some(Screen::Image);
    s.settings.ring_shortcuts.set_right_drag_mode(
        RightDragContext::ImageFullscreen,
        crate::ring_shortcut::RightDragMode::Disabled,
    );
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    h.get_by_label("ジェスチャを追加").scroll_to_me();
    h.run_steps(8);
    h.get_by_label("ジェスチャを追加").click();
    h.run_steps(8);
    ux_height_strokes!(h, "追加");
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .recorder()
            .is_none()
    );
    let window = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
        .unwrap();
    let button = h
        .get_by_label("画像・ページ一覧 / 右ドラッグ: ジェスチャ")
        .rect();
    assert!(window.contains_rect(button));
    let warning = h
        .get_by_label("右ドラッグでは働きません。下で「ジェスチャ」を選ぶと使えます")
        .rect();
    assert!(window.contains_rect(warning));
    assert!(warning.bottom() <= button.top());
    assert!(button.bottom() < h.get_by_label("割り当て候補を検索").rect().top());
}

#[test]
fn ux_family_summary_counts_conflicts_and_four_filters_use_real_controls() {
    use egui_kittest::kittest::Queryable;
    for filter in 0..4 {
        let mut s = state();
        s.operation_view.open_families.clear();
        s.operation_view.filters.category = KeyAction::ScriptSlot1.assignment_category().into();
        for key in [KeyAction::ScriptSlot1, KeyAction::ScriptSlot2] {
            s.settings
                .keymap
                .set_override_chords(key, vec![Chord::key(KeyName::F24)]);
        }
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        let family = &crate::keymap::OPERATION_FAMILIES[0];
        let title = format!(
            "{}{}を開く",
            family.title,
            family.actions[0].context().description()
        );
        let description = h
            .get_by_label(&title)
            .accesskit_node()
            .description()
            .unwrap()
            .to_owned();
        assert!(description.contains("2 件"));
        assert!(description.contains("重なり"));
        match filter {
            0 => {
                h.get_by_label("操作を検索").click();
                h.run_steps(8);
                h.get_by_label("操作を検索").type_text("スクリプト操作 1");
            }
            1 => {
                h.get_by_label("キーで絞り込む").click();
                h.run_steps(8);
                h.get_by_label("キーで絞り込む").type_text("F24");
            }
            2 => {
                h.get_by_label("割り当てのあるものだけ").click();
            }
            _ => {
                h.get_by_label("入力の種類で絞り込む").click();
                h.run_steps(8);
                h.get_by_label("キーあり").click();
            }
        }
        h.run_steps(8);
        assert!(h.query_by_label(&title).is_none());
        assert!(
            h.query_all_by_label_contains("操作を選ぶ:")
                .next()
                .is_some()
        );
    }
}

fn ux_keyedit_draft() -> PreferencesState {
    let mut s = state();
    let action = KeyAction::GridCopyFiles;
    for key in [action, KeyAction::GridCopyPath] {
        s.settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::F13)]);
    }
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(action));
    s.operation_view.targets = vec![Screen::Grid];
    s.operation_view.filters.command_filter = "コピー".into();
    model::write(
        &mut s.settings.ring_shortcuts,
        Screen::Grid,
        &Input::Button(MouseButtonSlot::Back),
        Some(RingActionId::None),
    );
    open_key_edit(&mut s, action);
    s
}

#[test]
fn ux_keyedit_pending_chord_survives_the_displayed_cross_in_both_tabs() {
    use egui_kittest::kittest::Queryable;
    let action = KeyAction::GridCopyFiles;
    for input_tab in [false, true] {
        let mut s = ux_keyedit_draft();
        if input_tab {
            s.operation_tab = OperationCustomizeTab::Input;
            s.operation_view.input = Input::Keyboard;
            s.operation_view.key_input = "F13".into();
        }
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .key_edit_mut()
            .inputs[1] = "F24".into();
        h.run_steps(8);
        let label = format!(
            "{}{}のキーを外す: F13",
            if input_tab { "一覧 / " } else { "" },
            row_owner::key_label(action)
        );
        h.get_by_label(&label).scroll_to_me();
        h.run_steps(8);
        h.get_by_label(&label).click();
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(
            Keymap::from_settings(&s.settings.keymap).effective_chords(action),
            vec![Chord::key(KeyName::F24)],
            "input tab: {input_tab}"
        );
        assert_eq!(
            Keymap::from_settings(&s.settings.keymap).effective_chords(KeyAction::GridCopyPath),
            vec![Chord::key(KeyName::F13)]
        );
        assert!(!s.operation_edit.key_open());
    }
}

#[test]
fn ux_keyedit_candidate_append_preserves_the_just_finished_chords() {
    use egui_kittest::kittest::Queryable;
    let action = KeyAction::GridCopyFiles;
    let mut s = ux_keyedit_draft();
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = Input::Keyboard;
    s.operation_view.key_input = "F14".into();
    s.operation_view.filters.candidate_search = row_owner::key_label(action);
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .key_edit_mut()
        .inputs[1] = "F24".into();
    h.run_steps(8);
    let label = format!("キーに追加: 一覧 / {}", row_owner::key_label(action));
    h.get_by_label(&label).scroll_to_me();
    h.run_steps(8);
    h.get_by_label(&label).click();
    h.run_steps(8);
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(
        Keymap::from_settings(&s.settings.keymap).effective_chords(action),
        vec![
            Chord::key(KeyName::F13),
            Chord::key(KeyName::F24),
            Chord::key(KeyName::F14)
        ]
    );
    assert!(!s.operation_edit.key_open());
}

#[test]
fn ux_keyedit_opening_another_editor_preserves_the_finished_keys_and_initializes_its_fields() {
    use egui_kittest::kittest::Queryable;
    let own = KeyAction::GridCopyFiles;
    let peer = KeyAction::GridCopyPath;
    for via_peer in [false, true] {
        let mut h = ux_dialog!(ux_keyedit_draft(), egui::vec2(1600.0, 900.0));
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .key_edit_mut()
            .inputs[1] = "F24".into();
        h.run_steps(8);
        if via_peer {
            // This opens the other editor in the same render as finish.
            let label = format!(
                "相手を開く: {}",
                controls::contextual_key_action_label(peer)
            );
            h.get_by_label(&label).scroll_to_me();
            h.run_steps(8);
            h.get_by_label(&label).click();
            h.run_steps(8);
        } else {
            let prefix = format!("操作を選ぶ: 一覧 / {}", row_owner::key_label(peer));
            // Reveal the virtual row by scrolling; do not finish through a filter change.
            for _ in 0..40 {
                if h.query_all_by_label_contains(&prefix).next().is_some() {
                    break;
                }
                let viewport = operation_list_editor_layout(&h.ctx).0;
                h.hover_at(viewport.center());
                h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -80.0),
                    modifiers: Default::default(),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                });
                h.run_steps(8);
            }
            let label = h
                .query_all_by_label_contains(&prefix)
                .next()
                .expect("the peer operation row must be reachable")
                .accesskit_node()
                .label()
                .unwrap();
            h.get_by_label(&label).scroll_to_me();
            h.run_steps(8);
            h.get_by_label(&label).click();
            h.run_steps(8);
            h.get_by_label("キーを追加").click();
            h.run_steps(8);
        }
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(s.operation_edit.key_action(), Some(peer));
        assert_eq!(
            s.key_edit().inputs,
            ["F13".to_owned(), String::new(), String::new()]
        );
        assert_eq!(
            Keymap::from_settings(&s.settings.keymap).effective_chords(own),
            vec![Chord::key(KeyName::F13), Chord::key(KeyName::F24)]
        );
        assert_eq!(s.key_edit().original, s.settings.keymap);
    }
}

#[test]
fn keyedit_reopening_reads_the_revision_written_during_the_same_render() {
    let own = KeyAction::GridCopyFiles;
    for next in [own, KeyAction::GridCopyPath] {
        let mut s = ux_keyedit_draft();
        let old = s.command_keymap();
        s.operation_view.cache.in_operation_render = true;
        s.key_edit_mut().inputs[1] = "F24".into();
        open_key_edit(&mut s, next);
        let current = s.command_keymap();
        assert_ne!(current.revision, old.revision);
        assert_eq!(current.source, s.settings.keymap);
        assert_eq!(
            current.keymap.effective_chords(own),
            vec![Chord::key(KeyName::F13), Chord::key(KeyName::F24)]
        );
        assert_eq!(s.key_edit().inputs[0], "F13");
        assert_eq!(s.key_edit().inputs[1], if next == own { "F24" } else { "" });
        assert_eq!(s.key_edit().original, s.settings.keymap);
        // The old snapshot remains immutable for the already drawn F13 cross.
        assert_eq!(
            old.keymap.effective_chords(own),
            vec![Chord::key(KeyName::F13)]
        );
        s.operation_view.cache.in_operation_render = false;
    }
}

#[test]
fn ux_keyedit_all_eight_leave_routes_apply_valid_inputs_and_stop_at_the_invalid_field() {
    use egui_kittest::kittest::{NodeT, Queryable};
    for invalid in [false, true] {
        for route in 0..8 {
            let mut h = ux_dialog!(ux_keyedit_draft(), egui::vec2(1600.0, 900.0));
            let before = h
                .state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .keymap
                .clone();
            h.state_mut()
                .operation_customize_state
                .as_mut()
                .unwrap()
                .key_edit_mut()
                .inputs[1] = if invalid { "not-a-key" } else { "Ctrl+F24" }.into();
            h.run_steps(8);
            let label = match route {
                0 => "  OK  ".into(),
                1 => format!(
                    "操作を選ぶ: 一覧 / {}",
                    row_owner::key_label(KeyAction::GridCopyPath)
                ),
                2 => "入力から決める".into(),
                3 => "操作を検索".into(),
                4 => "キーを追加".into(),
                5 => format!(
                    "相手を開く: {}",
                    controls::contextual_key_action_label(KeyAction::GridCopyPath)
                ),
                6 => format!(
                    "{}のキーを外す: F13",
                    row_owner::key_label(KeyAction::GridCopyFiles)
                ),
                _ => "ボタンを追加".into(),
            };
            if route == 1 {
                let viewport = operation_list_editor_layout(&h.ctx).0;
                h.hover_at(viewport.center());
                h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 10000.0),
                    modifiers: Default::default(),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                });
                h.run_steps(8);
                for _ in 0..40 {
                    if h.query_all_by_label_contains(&label).next().is_some() {
                        break;
                    }
                    let rect = operation_list_editor_layout(&h.ctx).0;
                    h.hover_at(rect.center());
                    h.event(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -80.0),
                        modifiers: Default::default(),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                    });
                    h.run_steps(8);
                }
            }
            // A row's name continues with its assignments, so match its start.
            let label = if route == 1 {
                h.query_all_by_label_contains(&label)
                    .next()
                    .unwrap_or_else(|| panic!("no row for {label}"))
                    .accesskit_node()
                    .label()
                    .unwrap()
            } else {
                label
            };
            h.get_by_label(&label).scroll_to_me();
            h.run_steps(8);
            if route == 3 {
                h.get_by_label(&label).focus();
                h.run_steps(8);
                h.get_by_label(&label).type_text("見つからない検索語");
            } else {
                h.get_by_label(&label).click();
            }
            h.run_steps(8);
            if route == 7 {
                let candidate = format!(
                    "戻るボタンに{}を追加",
                    row_owner::key_label(KeyAction::GridCopyFiles)
                );
                h.get_by_label(&candidate).click();
                h.run_steps(8);
            }
            if invalid {
                assert!(h.state().show_operation_customize, "route {route}");
                let s = h.state().operation_customize_state.as_ref().unwrap();
                assert_eq!(s.settings.keymap, before, "route {route}");
                assert_eq!(
                    s.operation_edit.key_action(),
                    Some(KeyAction::GridCopyFiles)
                );
                assert!(
                    s.command_edit_error
                        .as_ref()
                        .unwrap()
                        .starts_with("キー 2「not-a-key」:")
                );
                assert!(
                    h.query_all_by_label("キー 2").any(|n| n.is_focused()),
                    "route {route}: focus the erroneous field"
                );
                assert_eq!(s.operation_view.filters.command_filter, "コピー");
            } else {
                let settings = if let Some(s) = h.state().operation_customize_state.as_ref() {
                    &s.settings
                } else {
                    &h.state().settings
                };
                let keys = Keymap::from_settings(&settings.keymap)
                    .effective_chords(KeyAction::GridCopyFiles);
                assert!(
                    keys.contains(
                        &crate::keymap::parse_chord_for_action(
                            KeyAction::GridCopyFiles,
                            "Ctrl+F24"
                        )
                        .unwrap()
                        .unwrap()
                    ),
                    "route {route}"
                );
                assert_eq!(
                    keys.contains(&Chord::key(KeyName::F13)),
                    route != 6,
                    "route {route}"
                );
            }
        }
    }
}

#[test]
fn ux_keyedit_cancel_and_window_close_confirm_while_parent_escape_preserves_the_draft() {
    use egui_kittest::kittest::Queryable;
    for exit in ["キャンセル", "Close window", "Esc"] {
        let mut s = state();
        s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
            KeyAction::GridCopyFiles,
        ));
        s.operation_view.targets = vec![Screen::Grid];
        open_key_edit(&mut s, KeyAction::GridCopyFiles);
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        assert!(
            !h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .draft_changed()
        );
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .key_edit_mut()
            .inputs[1] = "F24".into();
        h.run_steps(8);
        assert!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .draft_changed()
        );
        let live = h.state().settings.keymap.clone();
        let draft = h.state().operation_customize_state.as_ref().unwrap();
        let draft_keymap = draft.settings.keymap.clone();
        let inputs = draft.key_edit().inputs.clone();
        if exit == "Esc" {
            h.key_press(egui::Key::Escape);
        } else {
            h.get_by_label(exit).click();
        }
        h.run_steps(8);
        assert_eq!(h.state().settings.keymap, live);
        if exit == "Esc" {
            assert!(!h.state().show_operation_customize_discard_confirm);
            assert!(h.state().show_operation_customize);
            let s = h.state().operation_customize_state.as_ref().unwrap();
            assert_eq!(
                s.operation_edit.key_action(),
                Some(KeyAction::GridCopyFiles)
            );
            assert_eq!(s.settings.keymap, draft_keymap);
            assert_eq!(s.key_edit().inputs, inputs);
            assert!(s.draft_changed());
            assert!(h.query_by_label("キー 2").is_some());
        } else {
            assert!(h.state().show_operation_customize_discard_confirm, "{exit}");
            h.get_by_label("編集に戻る").click();
            h.run_steps(8);
        }
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .key_edit()
                .inputs[1],
            "F24"
        );
        h.get_by_label("変更せずに閉じる").click();
        h.run_steps(8);
        assert!(
            !h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .draft_changed()
        );
        h.get_by_label("動きの設定").click();
        h.run_steps(8);
        assert!(
            !h.get_by_label("共有ファイルの読み書き・比較")
                .accesskit_node()
                .is_disabled()
        );
    }
}

#[test]
fn ux_keyedit_unchanged_inputs_do_not_add_overrides_and_reset_ignores_the_buffer() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::GridCopyFiles,
    ));
    s.operation_view.targets = vec![Screen::Grid];
    open_key_edit(&mut s, KeyAction::GridCopyFiles);
    let original = s.settings.keymap.clone();
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    h.get_by_label("キーを追加").click();
    h.run_steps(8);
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .keymap,
        original
    );
    h.get_by_label("キーを追加").click();
    h.run_steps(8);
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .key_edit_mut()
        .inputs[1] = "not-a-key".into();
    h.get_by_label("既定に戻す").click();
    h.run_steps(8);
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .keymap,
        original
    );
    assert!(
        !h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit
            .key_open()
    );
}

#[test]
fn ux_record_titles_and_new_shape_selection_preserve_the_destination() {
    use egui_kittest::kittest::Queryable;
    for (input, screen, title) in [
        (Input::Gesture(vec![D::Up]), Some(Screen::Image), "画像"),
        (Input::Gesture(vec![D::Up]), None, "一覧・画像・動画"),
        (Input::EditCommonProfiles, None, "編集画面で共通"),
    ] {
        let mut s = state();
        s.operation_tab = OperationCustomizeTab::Input;
        s.operation_view.input = input;
        s.operation_view.input_screen = screen;
        let before = s.settings.ring_shortcuts.clone();
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        let add = if title == "編集画面で共通" {
            "描いて追加"
        } else {
            "ジェスチャを追加"
        };
        ux_target_open!(h, add);
        assert!(
            h.query_by_label(&format!("ジェスチャを描く: {title}"))
                .is_some()
        );
        ux_height_strokes!(h, "追加");
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(s.settings.ring_shortcuts, before);
        assert_eq!(s.operation_view.input_screen, screen);
        assert_eq!(
            matches!(s.operation_view.input, Input::EditCommon(_)),
            title == "編集画面で共通"
        );
        assert!(
            h.query_by_label(&format!(
                "入力を選ぶ: {} (操作を選んでください)",
                s.operation_view.input.label()
            ))
            .is_some()
        );
    }
}

#[test]
fn ux_record_assign_title_lists_all_checked_screens_and_redraw_names_its_screen() {
    use egui_kittest::kittest::Queryable;
    let mut h = ux_target_dialog!(KeyAction::FsOpenFolderInExplorer, egui::vec2(1600.0, 900.0));
    ux_target_open!(h, "形を追加");
    h.get_by_label("描いて追加…").click();
    h.run_steps(8);
    let s = h.state().operation_customize_state.as_ref().unwrap();
    let recorder = s.operation_edit.recorder().unwrap();
    let GestureDestination::Assign { targets, .. } = &recorder.destination else {
        panic!("assignment recorder");
    };
    assert_eq!(
        recorder.destination_label(),
        targets
            .iter()
            .map(|s| s.label())
            .collect::<Vec<_>>()
            .join("・")
    );
    assert!(
        h.query_by_label(&format!(
            "ジェスチャを描く: {}",
            recorder.destination_label()
        ))
        .is_some()
    );
    h.get_by_label("閉じる").click();
    h.run_steps(8);
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    s.operation_view.input_screen = Some(Screen::Image);
    by_input::record(s, Some(0));
    h.run_steps(8);
    assert!(h.query_by_label("ジェスチャを描き直す: 画像").is_some());
}

#[test]
fn ux_record_duplicate_notice_names_only_the_destination_screens() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input_screen = Some(Screen::Video);
    let pattern = vec![D::Up, D::Down, D::Left, D::Right];
    s.settings.ring_shortcuts.mouse_gestures_image.bindings = vec![MouseGestureBinding::new(
        pattern.clone(),
        RingActionId::CopyFiles,
    )];
    s.settings
        .ring_shortcuts
        .mouse_gestures_video
        .bindings
        .clear();
    by_input::record(&mut s, None);
    s.operation_edit.recorder_mut().unwrap().pattern = pattern.clone();
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    assert!(
        h.query_all_by_label_contains("同じジェスチャが既にあります")
            .next()
            .is_none()
    );
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    s.settings
        .ring_shortcuts
        .mouse_gestures_video
        .bindings
        .push(MouseGestureBinding::new(pattern, RingActionId::CopyFiles));
    h.run_steps(8);
    let notice = h
        .query_all_by_label_contains("同じジェスチャが既にあります")
        .next()
        .expect("duplicate warning");
    let label = notice.accesskit_node().label().unwrap();
    assert!(label.contains("動画・音声"), "{label}");
    assert!(!label.contains("画像:"), "{label}");
}

#[test]
fn ux_peer_removes_only_the_exact_peer_chord_and_preserves_the_current_buffer() {
    use egui_kittest::kittest::Queryable;
    for (last, pending) in [
        (false, "F24"),
        (true, "F24"),
        (false, "Ctrl+F24"),
        (true, "Ctrl+F24"),
    ] {
        let mut s = ux_keyedit_draft();
        if !last {
            s.settings.keymap.set_override_chords(
                KeyAction::GridCopyPath,
                vec![Chord::key(KeyName::F13), Chord::key(KeyName::F14)],
            );
        }
        // The fixture changed another operation before drawing, not the open editor.
        s.key_edit_mut().original = s.settings.keymap.clone();
        s.key_edit_mut().inputs[1] = pending.into();
        let own =
            Keymap::from_settings(&s.settings.keymap).effective_chords(KeyAction::GridCopyFiles);
        let inputs = s.key_edit().inputs.clone();
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        let label = format!(
            "相手から外す: {} / F13",
            controls::contextual_key_action_label(KeyAction::GridCopyPath)
        );
        h.get_by_label(&label).scroll_to_me();
        h.run_steps(8);
        h.get_by_label(&label).click();
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(s.key_edit().inputs, inputs);
        assert_eq!(
            Keymap::from_settings(&s.settings.keymap).effective_chords(KeyAction::GridCopyFiles),
            own
        );
        assert_eq!(
            Keymap::from_settings(&s.settings.keymap).effective_chords(KeyAction::GridCopyPath),
            if last {
                vec![]
            } else {
                vec![Chord::key(KeyName::F14)]
            }
        );
        let notice = s.operation_view.peer_notice.as_ref().unwrap();
        assert!(notice.contains("F13"));
        assert_eq!(notice.contains("残りのキーはありません"), last);
        assert!(h.query_by_label(notice).is_some());
        assert!(h.query_by_label(&label).is_none());
        h.run_steps(12);
        assert!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .peer_notice
                .is_some()
        );
        h.get_by_label("キーの変更を適用").click();
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        assert_eq!(
            Keymap::from_settings(&s.settings.keymap).effective_chords(KeyAction::GridCopyFiles),
            vec![
                Chord::key(KeyName::F13),
                crate::keymap::parse_chord_for_action(KeyAction::GridCopyFiles, pending)
                    .unwrap()
                    .unwrap()
            ]
        );
        assert_eq!(
            Keymap::from_settings(&s.settings.keymap).effective_chords(KeyAction::GridCopyPath),
            if last {
                vec![]
            } else {
                vec![Chord::key(KeyName::F14)]
            }
        );
    }
}

#[test]
fn ux_peer_reserved_and_nonowning_partial_overlap_do_not_offer_removal() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    let action = KeyAction::GridCopyFiles;
    s.settings
        .keymap
        .set_override_chords(action, vec![Chord::key(KeyName::Esc)]);
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(action));
    s.operation_view.targets = vec![Screen::Grid];
    let h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    assert!(
        h.query_all_by_label_contains("相手から外す:")
            .next()
            .is_none()
    );
    let mut s = ux_keyedit_draft();
    let before = s.settings.keymap.clone();
    assert!(!key_status::remove_peer_key(
        &mut s,
        KeyAction::GridCopyPath,
        Chord::key(KeyName::F24)
    ));
    assert_eq!(s.settings.keymap, before);
}

#[test]
fn ux_family_selecting_inside_an_open_candidate_family_keeps_the_row_position() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = Input::Button(MouseButtonSlot::Back);
    s.operation_view.input_screen = Some(Screen::Grid);
    s.operation_view.filters.candidate_category =
        KeyAction::ScriptSlot1.assignment_category().into();
    model::write(
        &mut s.settings.ring_shortcuts,
        Screen::Grid,
        &Input::Button(MouseButtonSlot::Back),
        Some(RingActionId::None),
    );
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    let rows = candidates::build_rows(
        model::CandidateTarget::Screen(Screen::Grid),
        route::AssignmentInput::MouseButton,
        ALL_SCREENS,
    );
    let accessible = &rows
        .iter()
        .find(|r| row_owner::key(&r.action, Screen::Grid) == Some(KeyAction::ScriptSlot2))
        .unwrap()
        .accessible;
    let label = format!("一覧に割り当てる: {accessible}");
    h.get_by_label(&label).scroll_to_me();
    h.run_steps(8);
    let rect = h.get_by_label(&label).rect();
    h.get_by_label(&label).click();
    h.run_steps(8);
    assert_eq!(h.get_by_label(&label).rect(), rect);
    assert!(
        h.get_by_label(&label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    );
    let family = &crate::keymap::OPERATION_FAMILIES[0];
    let place = family.actions[0].context().description();
    assert_ne!(
        h.get_by_label(&format!("{}{}を閉じる", family.title, place))
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    h.get_by_label(&format!("{}{}を閉じる", family.title, place))
        .click();
    h.run_steps(8);
    assert!(
        h.get_by_label(&format!("{}{}を開く", family.title, place))
            .accesskit_node()
            .toggled()
            == Some(egui::accesskit::Toggled::True)
    );
}

#[test]
fn ux_family_four_script_candidate_headers_show_distinct_owner_places() {
    use egui_kittest::kittest::Queryable;
    for (keyboard, screen) in [
        (false, Screen::Grid),
        (false, Screen::Image),
        (false, Screen::Video),
        (true, Screen::Grid),
    ] {
        let mut s = state();
        s.assignment_screens = ALL_SCREENS;
        s.operation_view.open_families.clear();
        s.operation_tab = OperationCustomizeTab::Input;
        s.operation_view.input = if keyboard {
            Input::Keyboard
        } else {
            Input::Button(MouseButtonSlot::Back)
        };
        s.operation_view.input_screen = Some(screen);
        s.operation_view.key_input = "Ctrl+F24".into();
        s.operation_view.filters.candidate_category =
            KeyAction::ScriptSlot1.assignment_category().into();
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        let rows = candidates::build_rows(
            model::CandidateTarget::Screen(screen),
            route::AssignmentInput::MouseButton,
            ALL_SCREENS,
        );
        for family in crate::keymap::OPERATION_FAMILIES.iter().filter(|f| {
            f.title == "スクリプト操作 1〜20"
                && (keyboard
                    || rows.iter().any(|r| {
                        r.result.is_ok()
                            && model::CandidateTarget::Screen(screen).allows(
                                &r.action,
                                &Input::Button(MouseButtonSlot::Back),
                                ALL_SCREENS,
                            )
                            && row_owner::key(&r.action, screen)
                                .is_some_and(|key| f.actions.contains(&key))
                    }))
        }) {
            let place = family.actions[0].context().description();
            let label = format!("{}{}を開く", family.title, place);
            h.get_by_label(&label).scroll_to_me();
            h.run_steps(8);
            assert!(
                h.get_by_label(&label)
                    .accesskit_node()
                    .label()
                    .unwrap()
                    .contains(place)
            );
            // The title cell paints its place suffix too, not only its accessible name.
            let rect = h.get_by_label(&label).rect();
            assert!(h.ctx.content_rect().intersects(rect));
            let ctx = h.ctx.clone();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1600.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ui| h.state_mut().show_operation_customize_dialog(ui.ctx()),
            );
            fn has_suffix(shape: &egui::Shape, rect: egui::Rect, place: &str) -> bool {
                match shape {
                    egui::Shape::Text(t) => rect.contains(t.pos) && t.galley.text().contains(place),
                    egui::Shape::Vec(shapes) => shapes.iter().any(|s| has_suffix(s, rect, place)),
                    _ => false,
                }
            }
            let painted = output
                .shapes
                .iter()
                .any(|s| has_suffix(&s.shape, rect, place));
            output.textures_delta.clear();
            assert!(painted, "visible place suffix: {label}");
        }
    }
}

#[test]
fn ux_keyedit_valid_tab_change_disables_share_until_the_draft_is_discarded() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
        KeyAction::GridCopyFiles,
    ));
    s.operation_view.targets = vec![Screen::Grid];
    open_key_edit(&mut s, KeyAction::GridCopyFiles);
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .key_edit_mut()
        .inputs[1] = "F24".into();
    h.get_by_label("動きの設定").click();
    h.run_steps(8);
    h.get_by_label("共有ファイルの読み書き・比較")
        .scroll_to_me();
    h.run_steps(8);
    assert!(
        h.get_by_label("共有ファイルの読み書き・比較")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .draft_changed()
    );
    h.get_by_label("キャンセル").click();
    h.run_steps(8);
    assert!(h.state().show_operation_customize_discard_confirm);
}

#[test]
fn ux_keyedit_input_target_and_keyboard_capture_changes_share_finish_validation() {
    use egui_kittest::kittest::Queryable;
    for invalid in [false, true] {
        for target_change in [false, true] {
            let mut s = ux_keyedit_draft();
            s.operation_tab = OperationCustomizeTab::Input;
            s.operation_view.input = Input::Keyboard;
            s.operation_view.key_input = "F13".into();
            let before = s.settings.keymap.clone();
            let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
            h.state_mut()
                .operation_customize_state
                .as_mut()
                .unwrap()
                .key_edit_mut()
                .inputs[1] = if invalid { "not-a-key" } else { "F24" }.into();
            let label = if target_change {
                "入力を選ぶ: 戻るボタン"
            } else {
                "押して選ぶ"
            };
            h.get_by_label(label).scroll_to_me();
            h.run_steps(8);
            h.get_by_label(label).click();
            h.run_steps(8);
            let s = h.state().operation_customize_state.as_ref().unwrap();
            if invalid {
                assert_eq!(s.settings.keymap, before);
                assert_eq!(s.operation_view.input, Input::Keyboard);
                assert_eq!(
                    s.operation_edit.key_action(),
                    Some(KeyAction::GridCopyFiles)
                );
                assert!(
                    s.command_edit_error
                        .as_ref()
                        .unwrap()
                        .starts_with("キー 2「")
                );
                assert!(h.query_all_by_label("キー 2").any(|n| n.is_focused()));
            } else {
                assert!(
                    Keymap::from_settings(&s.settings.keymap)
                        .effective_chords(KeyAction::GridCopyFiles)
                        .contains(&Chord::key(KeyName::F24))
                );
                if target_change {
                    assert_eq!(s.operation_view.input, Input::Button(MouseButtonSlot::Back));
                } else {
                    assert!(matches!(s.operation_edit, OperationEdit::InputCapture));
                }
            }
        }
    }
}

#[test]
fn ux_right_drag_grouped_buttons_wrap_and_reserved_messages_keep_the_parent_fixed() {
    use crate::ring_shortcut::RightDragMode;
    use egui_kittest::kittest::Queryable;
    for gesture in [false, true] {
        for size in [egui::vec2(1600.0, 900.0), egui::vec2(1093.0, 614.0)] {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            s.operation_tab = OperationCustomizeTab::Input;
            s.operation_view.input = if gesture {
                Input::Gesture(vec![D::Down])
            } else {
                Input::Ring(RingDirection::Up)
            };
            s.operation_view.input_screen = None;
            for &c in RightDragContext::all() {
                s.settings
                    .ring_shortcuts
                    .set_right_drag_mode(c, RightDragMode::Disabled);
            }
            let mut h = ux_dialog!(s, size);
            let purpose = if gesture {
                "ジェスチャ"
            } else {
                "リング"
            };
            let before = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                .unwrap();
            assert_eq!(before.width(), 900.0);
            let label = format!("一覧 / 右ドラッグ: {purpose}");
            h.get_by_label(&label).scroll_to_me();
            h.run_steps(8);
            let rect = h.get_by_label(&label).rect();
            let below = h.get_by_label("割り当て候補を検索").rect();
            h.get_by_label(&label).click();
            h.run_steps(8);
            assert_eq!(
                h.get_by_label(&format!("一覧 / 右ドラッグ: {purpose}"))
                    .rect(),
                rect
            );
            assert_eq!(h.get_by_label("割り当て候補を検索").rect(), below);
            assert_eq!(
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                    .unwrap(),
                before
            );
        }
    }
}

#[derive(Default)]
struct UxPaintDump {
    texts: Vec<(String, egui::Rect)>,
    frames: Vec<(egui::Rect, egui::Color32, f32)>,
    lines: Vec<egui::Rect>,
}
fn ux_paint_dump(ctx: &egui::Context, app: &mut crate::app::App, size: egui::Vec2) -> UxPaintDump {
    fn collect(shape: &egui::Shape, d: &mut UxPaintDump) {
        match shape {
            egui::Shape::Text(t) => d.texts.push((
                t.galley.text().to_owned(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
            )),
            egui::Shape::Rect(r) => d.frames.push((r.rect, r.fill, r.stroke.width)),
            egui::Shape::LineSegment { points, .. } => {
                d.lines.push(egui::Rect::from_two_pos(points[0], points[1]))
            }
            egui::Shape::Vec(shapes) => {
                for s in shapes {
                    collect(s, d);
                }
            }
            _ => {}
        }
    }
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ui| app.show_operation_customize_dialog(ui.ctx()),
    );
    let mut d = UxPaintDump::default();
    for shape in &output.shapes {
        collect(&shape.shape, &mut d);
    }
    output.textures_delta.clear();
    d
}
#[test]
fn ux_right_drag_rows_reserve_the_painted_button_height_and_normal_spacing() {
    use egui_kittest::kittest::Queryable;
    for gesture in [false, true] {
        let mut s = state();
        s.assignment_screens = ALL_SCREENS;
        s.operation_tab = OperationCustomizeTab::Input;
        s.operation_view.input = if gesture {
            Input::Gesture(vec![D::Down])
        } else {
            Input::Ring(RingDirection::Up)
        };
        for &c in RightDragContext::all() {
            s.settings
                .ring_shortcuts
                .set_right_drag_mode(c, crate::ring_shortcut::RightDragMode::Disabled);
        }
        let size = egui::vec2(1600.0, 900.0);
        let mut h = ux_dialog!(s, size);
        let purpose = if gesture {
            "ジェスチャ"
        } else {
            "リング"
        };
        let labels = [
            format!("一覧 / 右ドラッグ: {purpose}"),
            format!("画像・ページ一覧 / 右ドラッグ: {purpose}"),
            format!("動画・音声 / 右ドラッグ: {purpose}"),
        ];
        h.get_by_label(&labels[2]).scroll_to_me();
        h.run_steps(8);
        let rects: Vec<_> = labels.iter().map(|t| h.get_by_label(t).rect()).collect();
        let (spacing, row_height) = h
            .ctx
            .data(|d| {
                d.get_temp::<(egui::Vec2, f32)>(egui::Id::unique("operation_right_drag_metrics"))
            })
            .unwrap();
        assert!(rects.iter().all(|r| r.height() >= row_height));
        assert!(rects.windows(2).any(|r| r[1].top() > r[0].top()));
        for pair in rects.windows(2) {
            if pair[1].top() > pair[0].top() {
                assert!(pair[1].top() - pair[0].bottom() >= spacing.y);
            } else {
                assert!(pair[1].left() - pair[0].right() >= spacing.x);
            }
        }
        let ctx = h.ctx.clone();
        let dump = ux_paint_dump(&ctx, h.state_mut(), size);
        let prefix = dump
            .texts
            .iter()
            .find(|(t, r)| {
                t == "一覧" && r.center().y >= rects[0].top() && r.center().y <= rects[0].bottom()
            })
            .unwrap()
            .1;
        let text = dump
            .texts
            .iter()
            .find(|(t, r)| {
                t == purpose && r.center().y >= rects[0].top() && r.center().y <= rects[0].bottom()
            })
            .unwrap()
            .1;
        assert!((prefix.center().y - text.center().y).abs() <= 1.0);
        assert!((prefix.center().y - rects[0].center().y).abs() <= 1.0);
        let bottom = rects.iter().map(|r| r.bottom()).fold(0.0_f32, f32::max);
        let separator = dump
            .lines
            .iter()
            .filter(|r| r.width() > rects[0].width() && r.top() > bottom)
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("separator below right-drag actions");
        assert!(separator.top() - bottom >= spacing.y);
    }
}
#[test]
fn ux_target_menu_actions_keep_normal_frames_and_screen_choices_are_left_aligned() {
    use egui_kittest::kittest::Queryable;
    let size = egui::vec2(1600.0, 900.0);
    let mut h = ux_target_dialog!(KeyAction::FsOpenFolderInExplorer, size);
    for &c in RightDragContext::all() {
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .settings
            .ring_shortcuts
            .set_right_drag_mode(c, crate::ring_shortcut::RightDragMode::RingShortcut);
    }
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_steps(8);
    let reference_rect = h.get_by_label("キーを追加").rect();
    let ctx = h.ctx.clone();
    let reference = ux_paint_dump(&ctx, h.state_mut(), size);
    let normal = reference
        .frames
        .iter()
        .find(|(r, fill, _)| {
            // Buttons in this theme are drawn by their fill; they have no stroke.
            fill.a() > 0
                && r.center().distance(reference_rect.center()) <= 1.0
                && (r.width() - reference_rect.width()).abs() <= 2.0
        })
        .copied()
        .expect("normal button reference");
    ux_target_open!(h, "形を追加");
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_steps(8);
    let first = h
        .query_all_by_label_contains("追加先: ")
        .min_by(|a, b| {
            a.rect()
                .top()
                .total_cmp(&b.rect().top())
                .then(a.rect().left().total_cmp(&b.rect().left()))
        })
        .unwrap()
        .rect();
    let ctx = h.ctx.clone();
    let dump = ux_paint_dump(&ctx, h.state_mut(), size);
    let heading = dump.texts.iter().find(|(t, _)| t == "使う画面:").unwrap().1;
    let action = "画像・ページ一覧 / 右ドラッグ: ジェスチャ";
    let left = h.get_by_label("描いて追加…").rect().left();
    assert!((heading.left() - left).abs() <= 1.0);
    let selected: Vec<_> = h
        .query_all_by_label_contains("追加先: ")
        .filter(|n| n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True))
        .map(|n| n.accesskit_node().label().unwrap().to_owned())
        .collect();
    for name in &selected {
        h.get_by_label(name).click();
        h.run_steps(8);
    }
    assert!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .targets
            .is_empty()
    );
    let after = h
        .query_all_by_label_contains("追加先: ")
        .min_by(|a, b| {
            a.rect()
                .top()
                .total_cmp(&b.rect().top())
                .then(a.rect().left().total_cmp(&b.rect().left()))
        })
        .unwrap()
        .rect();
    assert_eq!(first, after);
    let ctx = h.ctx.clone();
    let empty_dump = ux_paint_dump(&ctx, h.state_mut(), size);
    let empty_heading = empty_dump
        .texts
        .iter()
        .find(|(t, _)| t == "使う画面を選んでください")
        .unwrap()
        .1;
    assert!((empty_heading.left() - heading.left()).abs() <= 1.0);
    for name in &selected {
        h.get_by_label(name).click();
        h.run_steps(8);
    }
    for label in [action, "描いて追加…"] {
        h.get_by_label(label).scroll_to_me();
        h.run_steps(8);
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_steps(8);
        let rect = h.get_by_label(label).rect();
        let ctx = h.ctx.clone();
        let dump = ux_paint_dump(&ctx, h.state_mut(), size);
        assert!(
            dump.frames.iter().any(
                |(r, fill, stroke)| r.center().distance(rect.center()) <= 1.0
                    && (r.width() - rect.width()).abs() <= 2.0
                    && *stroke == normal.2
                    && *fill == normal.1
            ),
            "normal frame and fill: {label}"
        );
    }
    let candidate = h
        .query_all_by_label_contains("を追加")
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|s| s.ends_with("を追加"))
        })
        .unwrap()
        .accesskit_node()
        .label()
        .unwrap()
        .to_owned();
    h.get_by_label(&candidate).scroll_to_me();
    h.run_steps(8);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_steps(8);
    let rect = h.get_by_label(&candidate).rect();
    let ctx = h.ctx.clone();
    let dump = ux_paint_dump(&ctx, h.state_mut(), size);
    assert!(
        !dump
            .frames
            .iter()
            .any(|(r, _, stroke)| r.center().distance(rect.center()) <= 1.0
                && (r.width() - rect.width()).abs() <= 2.0
                && *stroke > 0.0),
        "candidate rows keep the menu style"
    );
}
#[test]
fn ux_keyedit_parse_and_validation_errors_are_japanese_in_both_places() {
    use egui_kittest::kittest::Queryable;
    for raw in [
        "unknown key name 'x'",
        "'x' uses a right-side modifier with another key",
        "'x' has more than one modifier key",
        "'x' has more than one normal key",
        "'x' combines '+' with another key",
        "Press actions require a normal key",
        "KeyHold actions require a normal key",
        "ModifierHold actions accept exactly one modifier key",
        "KeyHold actions accept one normal key without modifiers",
        "empty key chord",
        "future diagnostic",
    ] {
        let message = controls::key_input_error_message(raw);
        assert!(message.chars().any(|c| !c.is_ascii()), "{raw}: {message}");
        assert!(!message.contains(raw));
    }
    assert_eq!(
        controls::key_input_error_message("future diagnostic"),
        "使えない書き方です"
    );
    for (action, input, expected) in [
        (
            KeyAction::GridCopyFiles,
            "not-a-key",
            "使えないキーの名前です",
        ),
        (
            KeyAction::GridCopyFiles,
            "RightCtrl+A",
            "右側の修飾キーは、ほかのキーと組み合わせられません",
        ),
        (
            KeyAction::GridCopyFiles,
            "Ctrl+Alt",
            "修飾キーだけを複数組み合わせることはできません",
        ),
        (
            KeyAction::GridCopyFiles,
            "A+B",
            "通常のキーは1つだけ指定してください",
        ),
        (
            KeyAction::GridCopyFiles,
            "A++",
            "プラスのキーは、ほかの通常のキーと組み合わせられません",
        ),
        (
            KeyAction::GridCopyFiles,
            "Ctrl",
            "修飾キーだけでは、この操作に使えません",
        ),
        (
            KeyAction::FsZoomMode,
            "Ctrl+A",
            "この操作には修飾キーなしの通常のキーを1つ指定してください",
        ),
    ] {
        let original = crate::keymap::parse_chord_for_action(action, input).unwrap_err();
        assert_eq!(controls::key_input_error_message(&original), expected);
        let mut s = state();
        s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(action));
        open_key_edit(&mut s, action);
        s.key_edit_mut().inputs = [String::new(), input.into(), String::new()];
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        h.get_by_label("キーの変更を適用").click();
        h.run_steps(8);
        assert!(h.query_by_label(expected).is_some(), "inline: {input}");
        let full = format!("キー 2「{input}」: {expected}");
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .command_edit_error
                .as_deref(),
            Some(full.as_str())
        );
        assert!(h.query_by_label(&full).is_some(), "footer: {input}");
    }
}

#[test]
fn ux_operation_status_scene_shows_both_gesture_and_ring_states() {
    use egui_kittest::kittest::Queryable;
    let s = snapshots::OperationCustomizeSnapshot::new("ux_operation_status").into_state();
    let mut h = ux_dialog!(s, egui::vec2(1400.0, 900.0));
    h.query_all_by_label("一覧 / 右ドラッグ: リング")
        .next()
        .unwrap()
        .scroll_to_me();
    h.run_steps(8);
    let viewport = h
        .ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("operation_editor_viewport")))
        .unwrap();
    let headings: Vec<_> = h.query_all_by_label("右ドラッグの設定").collect();
    assert_eq!(headings.len(), 2);
    assert!(headings.iter().all(|n| viewport.contains_rect(n.rect())));
    assert!(viewport.contains_rect(h.get_by_label("(働きません)").rect()));
    for (label, selected) in [
        ("一覧 / 右ドラッグ: ジェスチャ", false),
        ("一覧 / 右ドラッグ: リング", true),
    ] {
        let nodes: Vec<_> = h.query_all_by_label(label).collect();
        assert_eq!(nodes.len(), 2);
        assert!(nodes.iter().all(|n| n.accesskit_node().toggled()
            == Some(if selected {
                egui::accesskit::Toggled::True
            } else {
                egui::accesskit::Toggled::False
            })));
    }
    h.query_all_by_label("一覧 / 右ドラッグ: ジェスチャ")
        .next()
        .unwrap()
        .click();
    h.run_steps(8);
    for (label, selected) in [
        ("一覧 / 右ドラッグ: ジェスチャ", true),
        ("一覧 / 右ドラッグ: リング", false),
    ] {
        let nodes: Vec<_> = h.query_all_by_label(label).collect();
        assert_eq!(nodes.len(), 2);
        assert!(nodes.iter().all(|n| n.accesskit_node().toggled()
            == Some(if selected {
                egui::accesskit::Toggled::True
            } else {
                egui::accesskit::Toggled::False
            })));
    }
}

#[test]
fn ux_registered_shape_selector_keeps_its_name_and_height_across_screens() {
    use egui_kittest::kittest::Queryable;
    let pattern = vec![D::Up, D::Down, D::Right];
    let input = Input::Gesture(pattern.clone());
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = input.clone();
    s.operation_view.input_screen = Some(Screen::Grid);
    model::write(
        &mut s.settings.ring_shortcuts,
        Screen::Grid,
        &input,
        Some(RingActionId::CopyFiles),
    );
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    let label = format!("入力を選ぶ: {}", input.label());
    let height = h.get_by_label(&label).rect().height();
    for screen in [Screen::Video, Screen::PageOverview] {
        let screen_label = format!("{}の{}の設定", screen.label(), input.label());
        if h.query_by_label(&screen_label).is_none() {
            // The rows of the added screens start inside a closed section.
            h.get_by_label_contains("ページ一覧・編集画面の設定")
                .click();
            h.run_steps(20);
        }
        h.get_by_label(&screen_label).scroll_to_me();
        h.run_steps(8);
        h.get_by_label(&screen_label).click();
        h.run_steps(8);
        assert_eq!(h.get_by_label(&label).rect().height(), height);
        assert!(
            h.query_by_label(&format!("{label} (操作を選んでください)"))
                .is_none()
        );
        h.get_by_label(&label).click();
        h.run_steps(8);
        assert_eq!(h.get_by_label(&label).rect().height(), height);
    }
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    s.operation_view.input = Input::Gesture(vec![D::Down, D::Up, D::Down, D::Up]);
    let extra = format!(
        "入力を選ぶ: {} (操作を選んでください)",
        s.operation_view.input.label()
    );
    h.run_steps(8);
    assert!(h.query_by_label(&extra).is_some());
}

#[test]
fn ux_footer_key_restore_finishes_valid_fields_and_stops_on_invalid_fields() {
    use egui_kittest::kittest::Queryable;
    for invalid in [false, true] {
        let mut s = ux_keyedit_draft();
        s.operation_tab = OperationCustomizeTab::Input;
        s.operation_view.input = Input::Keyboard;
        s.operation_view.key_input = "F13".into();
        let before = s.settings.keymap.clone();
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .key_edit_mut()
            .inputs[1] = if invalid { "not-a-key" } else { "F24" }.into();
        h.run_steps(8);
        h.get_by_label("このキーをすべての画面で既定に戻す").click();
        h.run_steps(8);
        let s = h.state().operation_customize_state.as_ref().unwrap();
        if invalid {
            assert_eq!(s.settings.keymap, before);
            assert_eq!(
                s.operation_edit.key_action(),
                Some(KeyAction::GridCopyFiles)
            );
            assert!(
                s.command_edit_error
                    .as_ref()
                    .unwrap()
                    .starts_with("キー 2「not-a-key」:")
            );
            assert!(h.query_all_by_label("キー 2").any(|n| n.is_focused()));
        } else {
            let keys = Keymap::from_settings(&s.settings.keymap)
                .effective_chords(KeyAction::GridCopyFiles);
            assert!(keys.contains(&Chord::key(KeyName::F24)));
            assert!(!keys.contains(&Chord::key(KeyName::F13)));
        }
    }
}

#[test]
fn ux_unavailable_inherited_assignments_do_not_offer_crosses_or_drag_status() {
    use egui_kittest::kittest::Queryable;
    for direct in [false, true] {
        let action = RingActionId::ImageSlideshow;
        let target = row_owner::target(&action, Screen::Image);
        let input = Input::Button(MouseButtonSlot::Back);
        let mut s = state();
        s.assignment_screens = ALL_SCREENS;
        s.operation_view.selected = Some(target.clone());
        by_operation::select_targets(&mut s, &target);
        model::write(
            &mut s.settings.ring_shortcuts,
            Screen::Image,
            &input,
            Some(action.clone()),
        );
        s.settings.ring_shortcuts.mouse_gestures_edit.bindings =
            vec![MouseGestureBinding::new(vec![D::Up], action.clone())];
        if direct {
            // The dialog stores the key form for the added screens.
            let controls::OperationOverviewTarget::Key(key) = target else {
                panic!("slideshow has a key action");
            };
            model::write(
                &mut s.settings.ring_shortcuts,
                Screen::PageOverview,
                &input,
                Some(RingActionId::Key(key)),
            );
        }
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        let label = "戻るボタンの割り当てを外す: ページ一覧";
        assert_eq!(h.query_by_label(label).is_some(), direct);
        assert!(
            h.query_by_label("この画面では使わない: 戻るボタンの割り当てを外す: ページ一覧")
                .is_none()
        );
        assert!(h.query_all_by_label_contains("編集画面: ").next().is_none());
        if direct {
            h.get_by_label(label).scroll_to_me();
            h.run_steps(8);
            h.get_by_label(label).click();
            h.run_steps(8);
            assert!(h.query_by_label(label).is_none());
        }
    }
}

#[test]
fn ux_family_selection_is_only_on_closed_headers_and_search_removes_indentation() {
    use egui_kittest::kittest::Queryable;
    let key = KeyAction::ScriptSlot1;
    let family = crate::keymap::operation_family(key).unwrap();
    let title = crate::keymap::OPERATION_FAMILIES[family].title;
    let place = key.context().description();
    let mut s = state();
    s.operation_view.open_families.clear();
    s.operation_view.filters.category = key.assignment_category().into();
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(key));
    by_operation::select_targets(&mut s, &controls::OperationOverviewTarget::Key(key));
    let size = egui::vec2(1600.0, 900.0);
    let mut h = ux_dialog!(s, size);
    let closed = format!("{title}{place}を開く");
    let opened = format!("{title}{place}を閉じる");
    h.get_by_label(&closed).scroll_to_me();
    h.run_steps(8);
    assert_eq!(
        h.get_by_label(&closed).accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    h.get_by_label(&closed).click();
    h.run_steps(8);
    assert_ne!(
        h.get_by_label(&opened).accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    let prefix = format!("操作を選ぶ: {place} / {}", row_owner::key_label(key));
    let row = h
        .query_all_by_label_contains(&prefix)
        .next()
        .unwrap()
        .rect();
    let ctx = h.ctx.clone();
    let paint = ux_paint_dump(&ctx, h.state_mut(), size);
    let name = row_owner::key_label(key);
    let inset = paint
        .texts
        .iter()
        .find(|(t, r)| t == &name && row.intersects(*r))
        .unwrap()
        .1
        .left()
        - row.left();
    h.get_by_label("操作を検索").click();
    h.get_by_label("操作を検索").type_text(&name);
    h.run_steps(8);
    assert!(h.query_by_label(&opened).is_none());
    let node = h.query_all_by_label_contains(&prefix).next().unwrap();
    assert_eq!(
        node.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    let row = node.rect();
    let paint = ux_paint_dump(&ctx, h.state_mut(), size);
    let searched = paint
        .texts
        .iter()
        .find(|(t, r)| t == &name && row.intersects(*r))
        .unwrap()
        .1
        .left()
        - row.left();
    assert_eq!(inset - searched, 16.0);
}

#[test]
fn ux_saved_invalid_key_stays_open_with_a_focused_reason_after_diagram_add() {
    use egui_kittest::kittest::Queryable;
    let action = KeyAction::GridCopyFiles;
    let mut s = state();
    s.settings
        .keymap
        .overrides
        .push(crate::keymap::KeyBindingOverride {
            action: action.ini_name().into(),
            chords: vec!["not-a-key".into()],
        });
    s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(action));
    by_operation::select_targets(&mut s, &controls::OperationOverviewTarget::Key(action));
    open_key_edit(&mut s, action);
    let before = s.settings.keymap.clone();
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .key_edit_mut()
        .source = Some(Chord::key(KeyName::F24));
    h.run_steps(8);
    h.get_by_label("選んだキーを追加").scroll_to_me();
    h.run_steps(8);
    h.get_by_label("選んだキーを追加").click();
    h.run_steps(8);
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(s.settings.keymap, before);
    assert_eq!(s.operation_edit.key_action(), Some(action));
    assert_eq!(s.key_edit().inputs[0], "not-a-key");
    assert!(
        s.command_edit_error
            .as_ref()
            .unwrap()
            .starts_with("キー 1「not-a-key」:")
    );
    assert!(h.query_all_by_label("キー 1").any(|n| n.is_focused()));
}

#[test]
fn ux_partial_overlap_notice_does_not_offer_removal_of_an_unowned_chord() {
    use egui_kittest::kittest::Queryable;
    let own = KeyAction::GridCopyFiles;
    let peer = KeyAction::GridCopyPath;
    let mut s = ux_keyedit_draft();
    close_edit(&mut s);
    s.settings
        .keymap
        .set_override_chords(own, vec![Chord::key(KeyName::F24)]);
    s.refresh_operation_revision();
    // A presentation notice may refer to only part of a peer binding. Preserve
    // that notice, but never offer to remove a chord the peer does not own.
    let conflict = crate::keymap::BindingConflict {
        kind: crate::keymap::BindingConflictKind::TriggerMismatch,
        chord: Chord::key(KeyName::F24),
        action: own,
        other_action: Some(peer),
        scope: own.context(),
        other_scope: peer.context(),
        trigger: own.trigger(),
        other_trigger: peer.trigger(),
        reserved_kind: None,
    };
    s.command_keymap_cache = Some(std::sync::Arc::new(super::super::CommandKeymapCache {
        overlap_messages: std::collections::HashMap::from([(
            (own, Chord::key(KeyName::F24)),
            key_status::OVERLAP_MESSAGE.to_owned(),
        )]),
        revision: s.operation_revision(),
        source: s.settings.keymap.clone(),
        keymap: Keymap::for_assignment_preview(&s.settings.keymap),
        conflicts: vec![conflict],
    }));
    let before = s.settings.keymap.clone();
    let h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    assert!(
        h.query_all_by_label_contains(&format!(
            "相手を開く: {}",
            controls::contextual_key_action_label(peer)
        ))
        .next()
        .is_some()
    );
    assert!(
        h.query_all_by_label_contains("相手から外す:")
            .next()
            .is_none()
    );
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .keymap,
        before
    );
}

#[test]
fn ux_right_drag_three_choices_round_trip_without_moving_the_window_or_candidates() {
    use crate::ring_shortcut::RightDragMode as M;
    use egui_kittest::kittest::Queryable;
    // A background editor may expose the same label as the popup.
    macro_rules! choice {
        ($h:expr,$label:expr,$in_menu:expr) => {{
            $h.query_all_by_label($label)
                .find(|node| {
                    let mut ancestor = Some(node.clone());
                    let mut in_menu = false;
                    while let Some(current) = ancestor {
                        if current.accesskit_node().role() == egui::accesskit::Role::Menu {
                            in_menu = true;
                            break;
                        }
                        ancestor = current.parent();
                    }
                    in_menu == $in_menu
                })
                .expect("the right-drag choice must be in the requested surface")
        }};
    }
    for (scene, menu) in [
        ("ux_right_drag_choice", None),
        ("ux_ring_pad", None),
        ("ux_operation_status", None),
        ("target_menu", Some("形を追加")),
        ("target_menu", Some("方向を追加")),
    ] {
        for size in [egui::vec2(1600.0, 900.0), egui::vec2(1093.0, 614.0)] {
            let s = snapshots::OperationCustomizeSnapshot::new(scene).into_state();
            let mut h = ux_dialog!(s, size);
            if let Some(menu) = menu {
                ux_target_open!(h, menu);
            }
            let popup = menu.map(|_| {
                egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT)
                    .expect("the add menu must be open")
            });
            let name = if scene == "ux_operation_status" {
                "一覧"
            } else {
                "画像・ページ一覧"
            };
            for (mode, text) in [
                (M::Disabled, "未使用"),
                (M::MouseGesture, "ジェスチャ"),
                (M::RingShortcut, "リング"),
                (M::Disabled, "未使用"),
            ] {
                let label = format!("{name} / 右ドラッグ: {text}");
                choice!(h, &label, menu.is_some()).scroll_to_me();
                h.run_steps(8);
                let rect = choice!(h, &label, menu.is_some()).rect();
                let window = h
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                    .unwrap();
                let before = h
                    .state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ring_shortcuts
                    .clone();
                choice!(h, &label, menu.is_some()).click();
                h.run_steps(8);
                if let Some(id) = popup {
                    assert!(egui::Popup::is_id_open(&h.ctx, id));
                }
                let s = h.state().operation_customize_state.as_ref().unwrap();
                let mut expected = before.clone();
                expected.set_right_drag_mode(
                    if name == "一覧" {
                        RightDragContext::Grid
                    } else {
                        RightDragContext::ImageFullscreen
                    },
                    mode.clone(),
                );
                for &context in RightDragContext::all() {
                    assert_eq!(
                        s.settings.ring_shortcuts.right_drag_mode(context),
                        expected.right_drag_mode(context)
                    );
                }
                let mut unrelated = s.settings.ring_shortcuts.clone();
                unrelated.right_drag_grid = before.right_drag_grid.clone();
                unrelated.right_drag_image = before.right_drag_image.clone();
                unrelated.right_drag_video = before.right_drag_video.clone();
                unrelated.right_drag_edit = before.right_drag_edit.clone();
                assert_eq!(unrelated, before);
                assert_eq!(choice!(h, &label, menu.is_some()).rect(), rect);
                assert_eq!(
                    choice!(h, &label, menu.is_some())
                        .accesskit_node()
                        .toggled(),
                    Some(egui::accesskit::Toggled::True)
                );
                assert_eq!(
                    h.ctx
                        .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                        .unwrap(),
                    window
                );
                let before = s.settings.ring_shortcuts.clone();
                choice!(h, &label, menu.is_some()).click();
                h.run_steps(8);
                if let Some(id) = popup {
                    assert!(egui::Popup::is_id_open(&h.ctx, id));
                }
                assert_eq!(
                    h.state()
                        .operation_customize_state
                        .as_ref()
                        .unwrap()
                        .settings
                        .ring_shortcuts,
                    before
                );
            }
        }
    }
}
#[test]
fn ux_assignment_availability_covers_every_screen_mode_and_pad_state() {
    use crate::ring_shortcut::RightDragMode as M;
    let mut s = state();
    for screen in Screen::all() {
        for mode in [M::Disabled, M::MouseGesture, M::RingShortcut] {
            s.settings
                .ring_shortcuts
                .set_right_drag_mode(right_drag_context(screen), mode.clone());
            for pad in [false, true] {
                s.settings.gamepad_enabled = pad;
                assert_eq!(
                    right_drag::input_works(&s.settings, screen, route::AssignmentInput::Gesture),
                    mode == M::MouseGesture
                );
                assert_eq!(
                    right_drag::input_works(&s.settings, screen, route::AssignmentInput::Ring),
                    !screen.is_edit() && (mode == M::RingShortcut || pad)
                );
            }
        }
    }
}
#[test]
fn ux_script_overlap_uses_dispatch_order_and_refuses_a_third_operation_or_fixed_key() {
    let own = KeyAction::GridScriptSlot1;
    let peer = KeyAction::ScriptSlot1;
    let mut s = state();
    for key in [own, peer] {
        s.settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::F13)]);
    }
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    let conflicts = map.presented_binding_conflicts();
    let winner = crate::app::operation_script_runtime::script_slot_actions(own.context())
        .find(|k| [own, peer].contains(k))
        .unwrap();
    assert_eq!(
        key_status::overlap_message(&map, &conflicts, own, Chord::key(KeyName::F13)),
        Some(format!(
            "一覧では『{}』が優先されます",
            controls::contextual_key_action_label(winner)
        ))
    );
    s.settings
        .keymap
        .set_override_chords(KeyAction::GridCopyFiles, vec![Chord::key(KeyName::F13)]);
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    assert_eq!(
        key_status::overlap_message(
            &map,
            &map.presented_binding_conflicts(),
            own,
            Chord::key(KeyName::F13)
        )
        .as_deref(),
        Some(key_status::OVERLAP_MESSAGE)
    );
    for key in [own, peer] {
        s.settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::Esc)]);
    }
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    assert_eq!(
        key_status::overlap_message(
            &map,
            &map.presented_binding_conflicts(),
            own,
            Chord::key(KeyName::Esc)
        )
        .as_deref(),
        Some(key_status::OVERLAP_MESSAGE)
    );
}
#[test]
fn ux_removing_the_last_peer_key_names_the_operation_in_the_notice() {
    let mut s = ux_keyedit_draft();
    let peer = KeyAction::GridCopyPath;
    assert!(key_status::remove_peer_key(
        &mut s,
        peer,
        Chord::key(KeyName::F13)
    ));
    assert_eq!(
        s.operation_view.peer_notice,
        Some(format!(
            "『{}』から F13 を外しました。残りのキーはありません",
            controls::contextual_key_action_label(peer)
        ))
    );
}

#[test]
fn ux_right_drag_edit_ring_is_disabled_and_current_choice_does_not_write() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = Input::EditCommonProfiles;
    let mut h = ux_dialog!(s, egui::vec2(1093.0, 614.0));
    let label = "編集画面 / 右ドラッグ: リング";
    assert!(h.get_by_label(label).accesskit_node().is_disabled());
    let before = h
        .state()
        .operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .clone();
    h.get_by_label(label).click();
    h.run_steps(8);
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts,
        before
    );
}
#[test]
fn ux_script_overlap_checks_default_third_bindings_too() {
    let mut s = state();
    let third = KeyAction::GridCopyFiles;
    let chord = Keymap::from_settings(&s.settings.keymap).effective_chords(third)[0];
    for key in [KeyAction::GridScriptSlot1, KeyAction::ScriptSlot1] {
        s.settings.keymap.set_override_chords(key, vec![chord]);
    }
    assert!(s.settings.keymap.override_chord_labels(third).is_none());
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    assert_eq!(
        key_status::overlap_message(
            &map,
            &map.presented_binding_conflicts(),
            KeyAction::GridScriptSlot1,
            chord
        )
        .as_deref(),
        Some(key_status::OVERLAP_MESSAGE)
    );
}
#[test]
fn ux_inactive_table_updates_without_rebuilding_cached_rows() {
    use egui_kittest::kittest::Queryable;
    let s = snapshots::OperationCustomizeSnapshot::new("ux_inactive_table").into_state();
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    let prefix = format!(
        "操作を選ぶ: 全体共通 / {}",
        row_owner::key_label(KeyAction::ScriptSlot2)
    );
    assert!(h.query_all_by_label_contains(&prefix).any(|n| {
        n.accesskit_node()
            .description()
            .is_some_and(|s| s.contains("働きません"))
    }));
    let s = h.state_mut().operation_customize_state.as_mut().unwrap();
    s.settings.ring_shortcuts.set_right_drag_mode(
        RightDragContext::ImageFullscreen,
        crate::ring_shortcut::RightDragMode::MouseGesture,
    );
    h.run_steps(8);
    // Mode changes are read while painting, independent of the assignment row cache.
    let s = h.state().operation_customize_state.as_ref().unwrap();
    assert!(right_drag::input_works(
        &s.settings,
        Screen::Image,
        route::AssignmentInput::Gesture
    ));
    assert!(!h.query_all_by_label_contains(&prefix).any(|n| {
        n.accesskit_node()
            .description()
            .is_some_and(|s| s.contains("右ドラッグが「未使用」"))
    }));
}

#[test]
fn ux_mixed_active_cells_keep_two_colors_and_truncate_inside_the_cell_on_selected_rows() {
    for selected in [false, true] {
        let mut s = snapshots::OperationCustomizeSnapshot::new("ux_inactive_table").into_state();
        if selected {
            s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(
                KeyAction::ScriptSlot3,
            ));
        }
        if !selected {
            s.operation_view.selected = None;
        }
        let size = egui::vec2(1093.0, 614.0);
        let mut h = ux_dialog!(s, size);
        let ctx = h.ctx.clone();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| h.state_mut().show_operation_customize_dialog(ui.ctx()),
        );
        fn mixed(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::Text(t)
                    if t.galley.text().contains("一覧")
                        && t.galley.text().contains("画像")
                        && t.galley.job.sections.len() > 1 =>
                {
                    let colors: std::collections::HashSet<_> = t
                        .galley
                        .job
                        .sections
                        .iter()
                        .map(|s| s.format.color)
                        .collect();
                    colors.len() > 1 && t.galley.size().x <= t.galley.job.wrap.max_width
                }
                egui::Shape::Vec(shapes) => shapes.iter().any(mixed),
                _ => false,
            }
        }
        let painted = output.shapes.iter().any(|s| mixed(&s.shape));
        output.textures_delta.clear();
        assert!(painted, "selected: {selected}");
    }
}
#[test]
fn ux_script_overlap_message_is_shown_once_in_each_assignment_view() {
    use egui_kittest::kittest::Queryable;
    for input in [false, true] {
        let mut s = snapshots::OperationCustomizeSnapshot::new("ux_script_overlap").into_state();
        if input {
            s.operation_tab = OperationCustomizeTab::Input;
            s.operation_view.input = Input::Keyboard;
            s.operation_view.key_input = "F13".into();
        }
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        let message = format!(
            "一覧では『{}』が優先されます",
            controls::contextual_key_action_label(KeyAction::GridScriptSlot1)
        );
        assert_eq!(h.query_all_by_label(&message).count(), 1);
        if !input {
            h.get_by_label("キーを追加").click();
            h.run_steps(8);
            assert_eq!(h.query_all_by_label(&message).count(), 1);
        }
    }
}

#[test]
fn ux_empty_assignment_segment_cell_paints_the_existing_dash() {
    let text = stage10_painted_texts(egui::vec2(400.0, 200.0), 1.0, |ui| {
        table_row(
            ui,
            "empty-segments",
            "empty",
            false,
            false,
            &[Cell::new("", 1.0).kind(CellKind::Segments(&[]))],
        );
    });
    assert_eq!(text.iter().filter(|(t, _)| t == "-").count(), 1);
}
#[test]
fn ux_global_script_pair_uses_contextual_names_without_a_leading_screen() {
    let mut s = state();
    let own = KeyAction::ScriptSlot1;
    for key in [own, KeyAction::ScriptSlot2] {
        s.settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::F13)]);
    }
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    assert_eq!(
        key_status::overlap_message(
            &map,
            &map.presented_binding_conflicts(),
            own,
            Chord::key(KeyName::F13)
        ),
        Some(format!(
            "『{}』が優先されます",
            controls::contextual_key_action_label(own)
        ))
    );
}
#[test]
fn ux_overlap_explanation_follows_the_last_peer_row() {
    use egui_kittest::kittest::Queryable;
    let s = snapshots::OperationCustomizeSnapshot::new("ux_script_overlap").into_state();
    let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
    let message = format!(
        "一覧では『{}』が優先されます",
        controls::contextual_key_action_label(KeyAction::GridScriptSlot1)
    );
    let bottom = h
        .query_all_by_label_contains("相手を開く:")
        .map(|n| n.rect().bottom())
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(bottom.is_finite());
    assert!(h.get_by_label(&message).rect().top() >= bottom);
    h.get_by_label("キーを追加").click();
    h.run_steps(8);
    let peer = controls::contextual_key_action_label(KeyAction::ScriptSlot1);
    assert!(h.get_by_label(&message).rect().top() >= h.get_by_label(&peer).rect().bottom());
}

#[test]
fn ux_input_overlap_message_only_describes_the_visible_chord() {
    use egui_kittest::kittest::Queryable;
    for key in [KeyName::F13, KeyName::F14] {
        let mut s = state();
        s.operation_tab = OperationCustomizeTab::Input;
        s.operation_view.input = Input::Keyboard;
        s.operation_view.key_input = Chord::key(key).display_name();
        s.settings.keymap.set_override_chords(
            KeyAction::ScriptSlot1,
            vec![Chord::key(KeyName::F13), Chord::key(KeyName::F14)],
        );
        s.settings
            .keymap
            .set_override_chords(KeyAction::GridScriptSlot2, vec![Chord::key(KeyName::F13)]);
        let h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        let message = format!(
            "一覧では『{}』が優先されます",
            controls::contextual_key_action_label(KeyAction::GridScriptSlot2)
        );
        assert_eq!(h.query_by_label(&message).is_some(), key == KeyName::F13);
        assert!(h.query_by_label(key_status::OVERLAP_MESSAGE).is_none());
    }
}
#[test]
fn ux_preview_overlap_text_follows_the_draft_and_invalid_input_uses_saved_fallback() {
    use egui_kittest::kittest::Queryable;
    for initial in [KeyName::F13, KeyName::F15] {
        let own = KeyAction::ScriptSlot1;
        let mut s = state();
        for (action, key) in [
            (own, initial),
            (KeyAction::GridScriptSlot1, KeyName::F13),
            (KeyAction::GridScriptSlot2, KeyName::F14),
        ] {
            s.settings
                .keymap
                .set_override_chords(action, vec![Chord::key(key)]);
        }
        s.operation_view.selected = Some(controls::OperationOverviewTarget::Key(own));
        by_operation::select_targets(&mut s, &controls::OperationOverviewTarget::Key(own));
        open_key_edit(&mut s, own);
        let saved = s.settings.keymap.clone();
        let mut h = ux_dialog!(s, egui::vec2(1600.0, 900.0));
        let old = format!(
            "一覧では『{}』が優先されます",
            controls::contextual_key_action_label(KeyAction::GridScriptSlot1)
        );
        let new = format!(
            "一覧では『{}』が優先されます",
            controls::contextual_key_action_label(KeyAction::GridScriptSlot2)
        );
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .key_edit_mut()
            .inputs[0] = "F14".into();
        h.run_steps(8);
        assert_eq!(h.query_all_by_label(&new).count(), 1);
        assert!(h.query_by_label(&old).is_none());
        h.state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .key_edit_mut()
            .inputs[0] = "not-a-key".into();
        h.run_steps(8);
        assert_eq!(h.query_by_label(&old).is_some(), initial == KeyName::F13);
        assert!(h.query_by_label(&new).is_none());
        assert_eq!(
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .keymap,
            saved
        );
    }
}
#[test]
fn ux_compact_drag_columns_align_with_assignments_and_stay_fixed_for_three_contexts() {
    use egui_kittest::kittest::Queryable;
    for (size, scale) in [
        (egui::vec2(1600.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(1920.0, 1080.0), 2.0),
    ] {
        let mut s = snapshots::OperationCustomizeSnapshot::new("ux_inactive_table").into_state();
        model::write(
            &mut s.settings.ring_shortcuts,
            Screen::Video,
            &Input::Gesture(vec![D::Left]),
            Some(RingActionId::ScriptSlot3),
        );
        let mut app = crate::app::setup_app_for_test();
        app.show_operation_customize = true;
        app.operation_customize_state = Some(Box::new(s));
        let mut h = crate::test_ui::builder()
            .with_size(size)
            .with_pixels_per_point(scale)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
        h.run_steps(8);
        let labels = [
            "一覧 / 右ドラッグ: ジェスチャ",
            "画像・ページ一覧 / 右ドラッグ: ジェスチャ",
            "動画・音声 / 右ドラッグ: ジェスチャ",
        ];
        let rects: Vec<_> = labels.iter().map(|n| h.get_by_label(n).rect()).collect();
        assert!(rects.iter().all(|r| r.left() == rects[0].left()));
        let heading = h.get_by_label("右ドラッグの設定").rect();
        let gesture = h
            .query_all_by_label("ジェスチャ")
            .map(|n| n.rect())
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .unwrap();
        assert_eq!(heading.left(), gesture.left());
        let names = ["一覧", "画像・ページ一覧", "動画・音声"];
        let name_rects: Vec<_> = names
            .iter()
            .zip(&rects)
            .map(|(name, button)| {
                h.query_all_by_label(name)
                    .map(|n| n.rect())
                    .find(|r| (r.center().y - button.center().y).abs() <= 1.0)
                    .unwrap()
            })
            .collect();
        assert!(name_rects.iter().all(|r| r.left() == name_rects[0].left()));
        let none = h
            .query_all_by_label("なし")
            .map(|n| n.rect())
            .find(|r| r.top() < heading.top() && r.left() > heading.left())
            .unwrap();
        assert_eq!(none.left(), name_rects[0].left());
        let window = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
            .unwrap();
        let ok = h.get_by_label("  OK  ").rect();
        let cancel = h.get_by_label("キャンセル").rect();
        assert!(
            h.ctx.content_rect().contains_rect(ok) && h.ctx.content_rect().contains_rect(cancel)
        );
        h.get_by_label("一覧 / 右ドラッグ: 未使用").click();
        h.run_steps(8);
        assert_eq!(h.get_by_label("右ドラッグの設定").rect(), heading);
        for (label, rect) in labels.iter().zip(rects) {
            assert_eq!(h.get_by_label(label).rect(), rect);
        }
        assert_eq!(h.get_by_label("  OK  ").rect(), ok);
        assert_eq!(h.get_by_label("キャンセル").rect(), cancel);
        assert_eq!(
            h.ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_customize_dialog_v2")))
                .unwrap(),
            window
        );
    }
}

#[test]
fn ux_peer_notice_names_the_source_and_lists_remaining_keys_in_order() {
    use egui_kittest::kittest::Queryable;
    let peer = KeyAction::GridCopyPath;
    let mut s = ux_keyedit_draft();
    let first = crate::keymap::parse_chord_for_action(peer, "Ctrl+C")
        .unwrap()
        .unwrap();
    let second = crate::keymap::parse_chord_for_action(peer, "Ctrl+Shift+F14")
        .unwrap()
        .unwrap();
    s.settings
        .keymap
        .set_override_chords(peer, vec![Chord::key(KeyName::F13), first, second]);
    s.key_edit_mut().original = s.settings.keymap.clone();
    let mut h = ux_dialog!(s, egui::vec2(1093.0, 614.0));
    let label = format!(
        "相手から外す: {} / F13",
        controls::contextual_key_action_label(peer)
    );
    h.get_by_label(&label).scroll_to_me();
    h.run_steps(8);
    h.get_by_label(&label).click();
    h.run_steps(8);
    let message = format!(
        "『{}』から F13 を外しました。残りのキー: {}、{}",
        controls::contextual_key_action_label(peer),
        first.display_name(),
        second.display_name()
    );
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .peer_notice
            .as_deref(),
        Some(message.as_str())
    );
    assert!(h.query_by_label(&message).is_some());
}
#[test]
fn ux_edit_ring_never_shows_the_gamepad_disabled_guidance() {
    use egui_kittest::kittest::Queryable;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    s.operation_tab = OperationCustomizeTab::Input;
    s.operation_view.input = Input::Ring(RingDirection::Up);
    s.operation_view.input_screen = Some(Screen::Erase);
    s.settings.gamepad_enabled = false;
    assert_eq!(
        right_drag::input_reason(&s.settings, Screen::Erase, route::AssignmentInput::Ring)
            .as_deref(),
        Some("編集画面ではリングを使いません")
    );
    let h = ux_dialog!(s, egui::vec2(1093.0, 614.0));
    assert!(
        h.query_by_label("ゲームパッドは無効です。動きの設定で有効にできます。")
            .is_none()
    );
}

#[test]
fn redesign_1319_real_dialog_save_and_one_other_shape_preserve_released_first_matches() {
    use egui_kittest::kittest::Queryable;
    let original = crate::ring_shortcut::redesign_1319_tests::legacy_fixture();
    let mut app = crate::app::setup_app_for_test();
    app.settings.ring_shortcuts = original.clone();
    crate::settings::apply_load_time_migrations(&mut app.settings);
    let normalized = app.settings.ring_shortcuts.clone();
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    h.run_steps(8);
    h.get_by_label("  OK  ").click();
    h.run_steps(8);
    assert!(!h.state().show_operation_customize);
    assert_eq!(h.state().settings.ring_shortcuts, normalized);
    crate::ring_shortcut::redesign_1319_tests::assert_legacy_boundary(
        &original,
        &h.state().settings.ring_shortcuts,
    );
    h.state_mut().show_operation_customize = true;
    h.run_steps(8);
    let changed = vec![D::Right, D::Down];
    model::write(
        &mut h
            .state_mut()
            .operation_customize_state
            .as_mut()
            .unwrap()
            .settings
            .ring_shortcuts,
        Screen::Grid,
        &Input::Gesture(changed.clone()),
        Some(RingActionId::MinimizeWindow),
    );
    h.run_steps(8);
    h.get_by_label("  OK  ").click();
    h.run_steps(8);
    let after = &h.state().settings.ring_shortcuts;
    let mut expected = normalized.clone();
    expected.mouse_gestures_grid.bindings[0].action = RingActionId::MinimizeWindow;
    assert_eq!(after, &expected);
    for screen in Screen::all() {
        for p in [
            vec![D::Right],
            vec![D::Down],
            vec![D::Left],
            vec![D::Up, D::Right],
            vec![D::Down, D::Left],
            vec![D::Up, D::Left],
        ] {
            assert_eq!(
                route::resolve(
                    after,
                    screen,
                    route::AssignmentSlot::Gesture(&p),
                    ALL_SCREENS
                ),
                route::resolve(
                    &normalized,
                    screen,
                    route::AssignmentSlot::Gesture(&p),
                    ALL_SCREENS
                )
            );
        }
    }
    let db = crate::settings_db::SettingsDb::open(h.state().tmp.path()).unwrap();
    assert_eq!(db.load_into_settings().unwrap().ring_shortcuts, expected);
    drop(db);
    h.state_mut().show_operation_customize = true;
    h.run_steps(8);
    let dirty = vec![
        MouseGestureBinding::new(vec![D::Right, D::Down], RingActionId::CopyFiles),
        MouseGestureBinding::new(vec![D::Right, D::Down], RingActionId::MinimizeWindow),
        MouseGestureBinding::new(vec![D::Down], RingActionId::None),
    ];
    h.state_mut()
        .operation_customize_state
        .as_mut()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_gestures_grid
        .bindings = dirty.clone();
    h.run_steps(8);
    assert_eq!(
        h.state()
            .operation_customize_state
            .as_ref()
            .unwrap()
            .settings
            .ring_shortcuts
            .mouse_gestures_grid
            .bindings,
        dirty
    );
    h.get_by_label("  OK  ").click();
    h.run_steps(8);
    let mut expected = expected;
    expected.mouse_gestures_grid.bindings = vec![dirty[0].clone()];
    assert_eq!(h.state().settings.ring_shortcuts, expected);
    let db = crate::settings_db::SettingsDb::open(h.state().tmp.path()).unwrap();
    assert_eq!(db.load_into_settings().unwrap().ring_shortcuts, expected);
}
