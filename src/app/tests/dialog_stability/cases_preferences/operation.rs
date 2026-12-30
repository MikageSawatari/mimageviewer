//! The nine small windows, through App's production dialog entry.
use super::*;
use crate::keymap::{Chord, KeyName};
use crate::ring_shortcut::{MouseButtonSlot, MouseGestureDirection, RingDirection};
use crate::ui_dialogs::preferences::operation_customize::{change, controls, screen};

fn seed(app: &mut App, scene: &str) {
    let fixture = screen::snapshots::OperationScreenSnapshot::new(scene);
    // Only the operation groups: whole default settings would also raise the
    // first-setup window over the scene.
    crate::operation_customize_share::OperationCustomizeBundle::from_settings(&fixture.settings)
        .apply_to(&mut app.settings);
    let mut draft = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    draft.operation_screen = fixture.state;
    if let screen::SmallWindow::ActionPick(d) = &mut draft.operation_screen.small {
        d.search = "コピー".into();
    }
    app.operation_customize_state = Some(Box::new(draft));
    app.show_operation_customize = true;
}
fn key(app: &mut App, _: &egui::Context) {
    seed(app, "key_overlap");
    if let screen::SmallWindow::KeyPick(k) = &mut app
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_screen
        .small
    {
        k.select(String::new());
    }
}
fn button(app: &mut App, _: &egui::Context) {
    seed(app, "button");
}
fn direction(app: &mut App, _: &egui::Context) {
    seed(app, "direction");
}
fn gesture(app: &mut App, _: &egui::Context) {
    seed(app, "draw_before");
}
fn action(app: &mut App, _: &egui::Context) {
    seed(app, "input_pick_single");
}
fn right_drag(app: &mut App, _: &egui::Context) {
    seed(app, "input_right_drag");
}
fn remove(app: &mut App, _: &egui::Context) {
    seed(app, "remove");
}
fn reset(app: &mut App, _: &egui::Context) {
    seed(app, "input_reset");
}
fn discard(app: &mut App, _: &egui::Context) {
    seed(app, "discard");
}
fn small(app: &App) -> &screen::SmallWindow {
    &app.operation_customize_state
        .as_ref()
        .unwrap()
        .operation_screen
        .small
}
fn input_at(a: &screen::InputAdd, stage: usize) -> change::Input {
    if a.kind == crate::assigned_route::AssignmentInput::Ring {
        change::Input::Ring([RingDirection::Up, RingDirection::Down][stage])
    } else {
        change::Input::Button([MouseButtonSlot::Back, MouseButtonSlot::Middle][stage])
    }
}
const KEYS: [KeyName; 2] = [KeyName::F14, KeyName::F24];
const SEARCHES: [&str; 2] = ["フォルダ", "存在しない操作"];
const MODES: [crate::ring_shortcut::RightDragMode; 2] = [
    crate::ring_shortcut::RightDragMode::MouseGesture,
    crate::ring_shortcut::RightDragMode::Disabled,
];
fn pattern(stage: usize) -> Vec<MouseGestureDirection> {
    use MouseGestureDirection as D;
    [vec![D::Left, D::Up, D::Right], vec![D::Up]][stage].clone()
}
fn update(app: &mut App, stage: usize) {
    let small = &mut app
        .operation_customize_state
        .as_mut()
        .unwrap()
        .operation_screen
        .small;
    match small {
        screen::SmallWindow::KeyPick(k) => k.select(Chord::key(KEYS[stage]).display_name()),
        screen::SmallWindow::InputAdd(a) => a.selected = Some(input_at(a, stage)),
        screen::SmallWindow::GestureDraw(g) => {
            g.pattern = pattern(stage);
            g.add.selected = Some(change::Input::Gesture(g.pattern.clone()));
        }
        screen::SmallWindow::ActionPick(d) => d.search = SEARCHES[stage].into(),
        screen::SmallWindow::RightDrag(values) => values[0].1 = MODES[stage].clone(),
        _ => unreachable!("only editable windows have phases"),
    }
}
fn reached(app: &App, stage: usize) -> bool {
    match small(app) {
        screen::SmallWindow::KeyPick(k) => k.display() == Chord::key(KEYS[stage]).display_name(),
        screen::SmallWindow::InputAdd(a) => a.selected.as_ref() == Some(&input_at(a, stage)),
        screen::SmallWindow::GestureDraw(g) => g.pattern == pattern(stage),
        screen::SmallWindow::ActionPick(d) => d.search == SEARCHES[stage],
        screen::SmallWindow::RightDrag(values) => values[0].1 == MODES[stage],
        _ => false,
    }
}
fn phases(decision: &'static str) -> Vec<Phase> {
    let phase = |name,
                 apply: fn(&mut App, &egui::Context),
                 condition: fn(&App, &probe::Snapshot) -> bool| Phase {
        allow_width: None,
        name,
        marker: "やめる",
        apply,
        anchors: vec![
            Anchor::Footer(Role::Button, decision),
            Anchor::Footer(Role::Button, "やめる"),
        ],
        exercise_choices: false,
        idle_frames: 8,
        expect_disabled: None,
        input: None,
        expect_visible: None,
        scroll_before: None,
        reveal: vec![(Role::Button, "やめる")],
        condition: Some(condition),
    };
    vec![
        phase("first", |app, _| update(app, 0), |app, _| reached(app, 0)),
        phase("second", |app, _| update(app, 1), |app, _| reached(app, 1)),
    ]
}
pub(super) fn cases() -> Vec<Case> {
    let specs: [(&str, &str, fn(&mut App, &egui::Context)); 9] = [
        ("operation_screen_key", "追加", key),
        ("operation_screen_button", "追加", button),
        ("operation_screen_direction", "追加", direction),
        ("operation_screen_gesture", "追加", gesture),
        ("operation_screen_action", "変更", action),
        ("operation_screen_right_drag", "変更", right_drag),
        ("operation_screen_remove", "外す", remove),
        ("operation_screen_reset", "戻す", reset),
        ("operation_screen_discard", "捨てて閉じる", discard),
    ];
    specs.into_iter().map(|(name, decision, open)| {
        let mut case = make(name, "operation_customize",
            || egui::Id::unique("operation_screen_small"), "やめる", open);
        case.choices = vec![
            Choice::skip(Role::Button, decision, "Commit is covered by tests_app; keep this geometry fixture open"),
            Choice::skip(Role::Button, "やめる", "Cancellation is covered by tests_app; keep this geometry fixture open"),
        ];
        if name == "operation_screen_key" {
            case.choices.push(Choice::click(Role::Button, "Ctrl"));
            case.choices.push(Choice::click(Role::Button, "Shift"));
            case.choices.push(Choice::click(Role::Button, "Alt"));
            case.choices.push(Choice::skip(Role::Button, "文字で入力", "Text and capture ownership have frame-by-frame App tests"));
            case.choices.push(Choice::skip(Role::Button, "押して選ぶ", "Text and capture ownership have frame-by-frame App tests"));
            case.choices.push(Choice::skip(Role::CheckBox, "重なるほかの操作から外す", "Conflict appearance is exercised by the selected phase"));
            let rows = controls::keyboard_picker_main_rows().into_iter()
                .chain(controls::keyboard_picker_navigation_rows())
                .chain(controls::keyboard_picker_numpad_rows());
            let mut names = std::collections::HashSet::new();
            for row in rows { for cell in row {
                let label = match cell {
                    controls::KeyboardPickerCell::Key(k, _) => k.display_name(),
                    controls::KeyboardPickerCell::Disabled(label) => *label,
                    controls::KeyboardPickerCell::KeyIndent => continue,
                };
                if names.insert(label) { case.choices.push(Choice::skip(Role::Button, label,
                    "The diagram's fixed cells are measured on hover; selected/error phases cover the result")); }
            }}
        }
        if name == "operation_screen_button" || name == "operation_screen_direction" {
            for label in ["一覧", "画像", "画像 (ページ一覧も同じ)", "動画・音声", "ページ一覧", "ページ一覧だけ別に決める", "ページ一覧 (戻る・進むは画像と連動しません)", "ページ一覧 (別に決めてあります)"] {
                case.choices.push(Choice::skip(Role::CheckBox, label, "Selected input phases preserve the screen draft"));
            }
            let labels: Vec<_> = if name.ends_with("button") {
                [MouseButtonSlot::Back,MouseButtonSlot::Forward,MouseButtonSlot::Middle].iter().map(|b|b.label()).collect()
            } else { RingDirection::all().iter().map(|d| d.label()).collect() };
            case.choices.extend(labels.into_iter().map(|l| Choice::click(Role::Button, leak(format!("追加する入力: {l}")))));
        }
        if name == "operation_screen_gesture" {
            for label in ["一覧", "画像", "画像 (ページ一覧も同じ)", "動画・音声", "ページ一覧", "ページ一覧だけ別に決める"] {
                case.choices.push(Choice::skip(Role::CheckBox, label, "Gesture phases preserve selected destinations"));
            }
            case.choices.push(Choice::skip(Role::CheckBox, "今の操作と入れ替える", "The duplicate phase reveals this explicit consent"));
        }
        if name == "operation_screen_action" {
            case.choices.push(Choice::skip(Role::TextInput, "操作を検索", "Search phases exercise empty, matching and missing queries"));
            case.choices.push(Choice::skip(Role::ComboBox, "分類で絞り込む", "Category filtering has screen tests; the search phases retain this popup owner"));
            case.choices.push(Choice::skip(Role::CheckBox, "選べない操作と理由", "The rejected phase reveals unavailable rows"));
            for prefix in ["操作の候補: ", "今の設定: "] { case.row_families.push(RowFamily {
                may_be_absent: prefix == "今の設定: ", role: Role::Button, prefix,
                reason: "Virtual candidate rows share the same geometry; search phases exercise their census",
            }); }
            for label in ["なし", "画像と同じ", "編集画面で共通と同じ"] {
                case.choices.push(Choice::skip(Role::Button,label,"Special candidate uses the same row geometry"));
            }
        }
        if name == "operation_screen_right_drag" {
            for mode in ["未使用", "ジェスチャ", "リング"] {
                case.choices.push(Choice::click_witness(Role::Button, leak(format!("{mode}にする")),leak(format!("一覧 / 右ドラッグ: {mode}"))));
                for context in ["一覧", "画像・ページ一覧", "動画・音声", "編集画面"] {
                    let label=leak(format!("{context} / 右ドラッグ: {mode}"));
                    case.choices.push(if context=="編集画面" && mode=="リング" {Choice::skip(Role::Button,label,"Editing does not support rings")} else {Choice::click(Role::Button,label)});
                }
            }
        }
        // The three confirmations have fixed contents, so they have no phase.
        if !["remove", "reset", "discard"].iter().any(|n| name.ends_with(n)) {
            case.phases = phases(decision);
        }
        case
    }).collect()
}

#[test]
fn dialog_stability_operation_screen_key() {
    super::super::run("operation_screen_key");
}

#[test]
fn dialog_stability_operation_screen_button() {
    super::super::run("operation_screen_button");
}

#[test]
fn dialog_stability_operation_screen_direction() {
    super::super::run("operation_screen_direction");
}

#[test]
fn dialog_stability_operation_screen_gesture() {
    super::super::run("operation_screen_gesture");
}

#[test]
fn dialog_stability_operation_screen_action() {
    super::super::run("operation_screen_action");
}

#[test]
fn dialog_stability_operation_screen_right_drag() {
    super::super::run("operation_screen_right_drag");
}

#[test]
fn dialog_stability_operation_screen_remove() {
    super::super::run("operation_screen_remove");
}

#[test]
fn dialog_stability_operation_screen_reset() {
    super::super::run("operation_screen_reset");
}

#[test]
fn dialog_stability_operation_screen_discard() {
    super::super::run("operation_screen_discard");
}

#[test]
fn dialog_stability_operation_screen_small_window_inventory_is_exact() {
    let cases = cases();
    assert_eq!(
        cases
            .iter()
            .map(|c| c.name)
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "operation_screen_key",
            "operation_screen_button",
            "operation_screen_direction",
            "operation_screen_gesture",
            "operation_screen_action",
            "operation_screen_right_drag",
            "operation_screen_remove",
            "operation_screen_reset",
            "operation_screen_discard"
        ]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
    );
    for case in cases {
        assert_eq!((case.area)(), egui::Id::unique("operation_screen_small"));
        let fixed = ["remove", "reset", "discard"]
            .iter()
            .any(|n| case.name.ends_with(n));
        assert_eq!(case.phases.len(), if fixed { 0 } else { 2 });
        assert!(
            case.phases
                .iter()
                .all(|p| p.allow_width.is_none() && p.anchors.len() == 2)
        );
        let screens = super::super::execution::run_screens(case.origin).unwrap();
        assert_eq!(
            screens
                .iter()
                .map(|(_, s)| (s.size, s.scale))
                .collect::<Vec<_>>(),
            vec![
                ([1600.0, 900.0], 1.0),
                ([1093.0, 614.0], 1.0),
                ([960.0, 540.0], 2.0)
            ]
        );
    }
}
