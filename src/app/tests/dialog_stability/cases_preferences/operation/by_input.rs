//! Input-owned assignment panes; every mutation stays in the settings draft.
use super::*;
use crate::keymap::OperationScreenId as Screen;
use crate::ring_shortcut::{
    MouseButtonSlot as Button, MouseGestureDirection as D, RingActionId, RingDirection,
    RingShortcutContext,
};
use crate::ui_dialogs::preferences::operation_customize::{
    self as op, OperationEdit,
    model::{self, Input},
};

fn text(value: impl Into<String>) -> &'static str {
    Box::leak(value.into().into_boxed_str())
}
fn family(case: &mut Case, prefix: &'static str) {
    case.row_families.push(RowFamily { role: Role::Button, prefix,
        reason: "by_input.rs:320/candidates.rs:598: repeated draft rows; explicit representatives take precedence" });
}
fn set_choice(case: &mut Case, choice: Choice) {
    if let Some(old) = case
        .choices
        .iter_mut()
        .find(|old| old.name() == choice.name())
    {
        *old = choice;
    } else {
        case.choices.push(choice);
    }
}
fn pane(name: &'static str, scene: &'static str) -> Case {
    let mut case = base(name, OperationCustomizeTab::Input);
    case.open = match scene {
        "different" => |app, _| open_snapshot(app, "different"),
        "ring" => |app, _| open_snapshot(app, "ring"),
        "gestures" => |app, _| open_snapshot(app, "gestures"),
        "long" => |app, _| open_snapshot(app, "input_gestures_long_dark"),
        "repeat" => |app, _| open_snapshot(app, "input_gestures_repeated_dark"),
        "keys" => |app, _| open_snapshot(app, "keys"),
        _ => |app, _| open_snapshot(app, "back"),
    };
    case.ordered_choices = true;
    // preferences.rs:4946-4964: both raw point screens retain the 900pt window.
    // by_input.rs:85 only uses compact_input_picker below 720pt inner width.
    case.choices.push(Choice::not_shown(
        Role::ComboBox,
        "入力を選ぶ",
        "Both 1600 and 1093 point screens leave a 900pt dialog and over 720pt inner width",
    ));
    for label in ["ジェスチャを追加", "描いて追加", "この画面に描いて追加"] {
        case.choices.push(Choice::skip(
            Role::Button,
            label,
            "Opens the separate recorder; its cases exercise that child",
        ));
    }
    for label in [
        "この画面のジェスチャを既定に戻す",
        "この画面のジェスチャを元の動作に戻す",
        "編集画面で共通のジェスチャを既定に戻す",
        "候補の検索をクリア",
        "押して選ぶ",
        "変更する",
        "入れ替える",
        "やめる",
    ] {
        case.choices.push(Choice::skip(
            Role::Button,
            label,
            "Keep the measured pane or confirmation state; transitions use explicit phases",
        ));
    }
    family(&mut case, "入力を選ぶ: ");
    family(&mut case, "リングの方向を選ぶ: ");
    // by_input.rs:455: only changes which draft target the candidate pane edits.
    for label in ["一覧・画像・動画にまとめて設定", "同じ形に同じ操作を入れる"]
    {
        case.choices.push(Choice::skip(
            Role::Button,
            label,
            "Target switching is exercised by input_screens",
        ));
    }
    // by_input.rs:480/507: counters vary with input; only the chosen pane's two
    // initial headers are activated, other values are declared as sibling states.
    for count in 0..=3 {
        case.choices.push(Choice::skip(
            Role::DisclosureTriangle,
            text(format!("画面ごとの設定 ({count} 画面に設定あり)")),
            "Other input state; representative disclosure is activated in input_button",
        ));
    }
    for count in 0..=op::snapshots::ALL_SCREENS.len() {
        case.choices.push(Choice::skip(
            Role::DisclosureTriangle,
            text(format!(
                "ページ一覧・編集画面の設定 ({count} 画面に設定あり)"
            )),
            "Other input state; representative disclosure is activated in input_button",
        ));
    }
    for screen in model::screens(op::snapshots::ALL_SCREENS) {
        for input in [
            Input::Button(Button::Back),
            Input::Button(Button::Forward),
            Input::Button(Button::Middle),
            Input::Ring(RingDirection::Up),
            Input::Gesture(vec![D::Left, D::Down]),
        ] {
            case.choices.push(Choice::skip(
                Role::Button,
                text(format!("{}の{}の設定", screen.label(), input.label())),
                "Screen representatives are activated by input_screens",
            ));
        }
    }
    case
}
fn candidates(case: &mut Case, prefix: &'static str) {
    family(case, prefix);
    // candidates.rs:51-74: category changes a draft filter only.
    case.choices
        .push(Choice::combo("分類で絞り込む", &["ファイル", "移動"]));
    for item in ["ファイル", "移動"] {
        case.combo_displays.push((
            "ComboBox:分類で絞り込む#0",
            item,
            ComboExpected::Value(text(format!("分類: {item}"))),
        ));
    }
}
fn phase(
    name: &'static str,
    apply: fn(&mut App, &egui::Context),
    condition: fn(&App, &probe::Snapshot) -> bool,
    extra: &[(Role, &'static str)],
) -> Phase {
    Phase {
        name,
        marker: "入力から決める",
        apply,
        condition: Some(condition),
        anchors: anchors(extra),
        exercise_choices: false,
        idle_frames: 0,
        expect_disabled: None,
        input: None,
        expect_visible: None,
        scroll_before: None,
        reveal: Vec::new(),
    }
}
fn selected(app: &App, snapshot: &probe::Snapshot) -> bool {
    app.operation_customize_state
        .as_ref()
        .is_some_and(|s| s.operation_edit.proposal().is_some())
        && snapshot.marker("をまとめて設定しますか")
}
fn unselected(app: &App, snapshot: &probe::Snapshot) -> bool {
    app.operation_customize_state
        .as_ref()
        .is_some_and(|s| s.operation_edit.proposal().is_none())
        && !snapshot.marker("をまとめて設定しますか")
}

fn candidate_name(key: crate::keymap::KeyAction) -> &'static str {
    text(format!(
        "{}に割り当てる: {}",
        Screen::Image.label(),
        crate::keymap::compact_key_action_label(key)
    ))
}
fn candidate_order_exercise(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    let prefix = format!("{}に割り当てる: ", Screen::Image.label());
    let order = |snapshot: &probe::Snapshot| {
        let mut rows: Vec<_> = snapshot
            .widgets
            .iter()
            .filter(|w| w.role == Role::Button && w.text.starts_with(&prefix))
            .collect();
        rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        rows.into_iter().map(|w| w.text.clone()).collect::<Vec<_>>()
    };
    let initial = order(&h.snapshot);
    if initial.len() < 2 {
        h.issue(case, report, "order", "fewer than two visible candidates");
    }
    let mut last = String::new();
    for key in [
        crate::keymap::KeyAction::FsCopyFiles,
        crate::keymap::KeyAction::FsCopyPath,
    ] {
        let name = candidate_name(key);
        let Some(row) = anchor_widget(&h.snapshot, Role::Button, name).cloned() else {
            h.issue(
                case,
                report,
                "order",
                &format!("candidate not visible: {name}"),
            );
            continue;
        };
        let choice = case.choices.iter().find(|c| row.matches(c)).unwrap();
        h.click_choice(case, report, &row, choice, &mut Vec::new());
        if order(&h.snapshot) != initial {
            h.issue(
                case,
                report,
                "order",
                "candidate order changed after assignment",
            );
        }
        if !h
            .snapshot
            .widgets
            .iter()
            .any(|w| w.text == name && w.selected)
            || h.snapshot
                .widgets
                .iter()
                .filter(|w| w.role == Role::Button && w.text.starts_with(&prefix) && w.selected)
                .count()
                != 1
        {
            h.issue(
                case,
                report,
                "order",
                "current assignment marker did not move exclusively",
            );
        }
        last = name.into();
    }
    // by_input::screen_rows switches the real destination; candidate order is recomputed once.
    for screen in [Screen::Grid, Screen::Image] {
        let name = format!("{}の戻るボタンの設定", screen.label());
        let Some(row) = anchor_widget(&h.snapshot, Role::Button, &name).cloned() else {
            h.issue(
                case,
                report,
                "order",
                &format!("screen row not visible: {name}"),
            );
            return;
        };
        h.click(case, report, &row, &row);
        if h.env
            .operation_customize_state
            .as_ref()
            .unwrap()
            .operation_view
            .input_screen
            != Some(screen)
        {
            h.issue(case, report, "order", "destination did not change");
        }
    }
    if order(&h.snapshot).first() != Some(&last) {
        h.issue(
            case,
            report,
            "order",
            "current candidate not first after destination round trip",
        );
    }
}
pub(super) fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    let mut button = pane("operation_customize_input_button", "back");
    candidates(&mut button, "まとめて割り当てる: ");
    let initial = op::snapshots::OperationCustomizeSnapshot::new("back").into_state();
    let input = Input::Button(Button::Back);
    let primary = model::PRIMARY
        .iter()
        .filter(|&&screen| {
            model::resolved(
                &initial.settings.ring_shortcuts,
                screen,
                &input,
                initial.assignment_screens,
            )
            .action
                != RingActionId::None
        })
        .count();
    let extras = model::screens(initial.assignment_screens)
        .iter()
        .filter(|screen| {
            screen.is_added()
                && model::resolved(
                    &initial.settings.ring_shortcuts,
                    **screen,
                    &input,
                    initial.assignment_screens,
                )
                .source
                    == crate::assigned_route::AssignmentSource::Screen
        })
        .count();
    // by_input.rs:480/507: expand/collapse only; profile data is unchanged.
    for label in [
        format!("画面ごとの設定 ({primary} 画面に設定あり)"),
        format!("ページ一覧・編集画面の設定 ({extras} 画面に設定あり)"),
    ] {
        set_choice(
            &mut button,
            Choice::click(Role::DisclosureTriangle, text(label)),
        );
    }
    out.push(button);

    let mut screens = pane("operation_customize_input_screens", "different");
    screens.open = |app, _| {
        open_snapshot(app, "different");
        let s = state(app);
        s.operation_view.expanded_screens = false;
        // by_input.rs:239-242: the first screen click must insert screen_restore.
        s.operation_view.input_screen = None;
    };
    // by_input.rs:666-684: selection changes input_screen; it inserts a restore button above.
    for screen in [Screen::Grid, Screen::Image, Screen::Video] {
        set_choice(
            &mut screens,
            Choice::click(
                Role::Button,
                text(format!("{}の戻るボタンの設定", screen.label())),
            ),
        );
        family(
            &mut screens,
            text(format!("{}に割り当てる: ", screen.label())),
        );
    }
    set_choice(
        &mut screens,
        Choice::click(Role::Button, "一覧・画像・動画にまとめて設定"),
    );
    candidates(&mut screens, "まとめて割り当てる: ");
    // Return to grouped only after every explicit per-screen row was pressed.
    let grouped = screens
        .choices
        .iter()
        .position(|choice| choice.text == "一覧・画像・動画にまとめて設定")
        .unwrap();
    let grouped = screens.choices.remove(grouped);
    screens.choices.push(grouped);
    out.push(screens);

    let mut choose = pane("operation_customize_input_choose", "different");
    choose.open = |app, _| {
        open_snapshot(app, "different");
        let s = state(app);
        s.operation_view.expanded_screens = false;
        s.operation_view.filters.candidate_search = "コピー".into();
    };
    candidates(
        &mut choose,
        text(format!("{}に割り当てる: ", Screen::Image.label())),
    );
    // row_owner::label -> key_label uses this same public label function for these key owners.
    for key in [
        crate::keymap::KeyAction::FsCopyFiles,
        crate::keymap::KeyAction::FsCopyPath,
    ] {
        choose
            .choices
            .push(Choice::click(Role::Button, candidate_name(key)));
    }
    choose.exercise = Some(candidate_order_exercise);
    // Keep representatives visible rather than filtering their category first.
    choose
        .choices
        .retain(|choice| choice.role != Role::ComboBox || choice.text != "分類で絞り込む");
    choose.combo_displays.clear();
    choose.choices.push(Choice::skip(
        Role::ComboBox,
        "分類で絞り込む",
        "Keep both file candidates visible; filter is exercised by input_button",
    ));
    out.push(choose);

    let mut switch = pane("operation_customize_input_switch", "back");
    switch.position_budget = Some((1, 3));
    switch.open = |app, _| {
        open_snapshot(app, "back");
        state(app)
            .settings
            .ring_shortcuts
            .mouse_gestures_image
            .bindings
            .push(crate::ring_shortcut::MouseGestureBinding::new(
                vec![D::Left, D::Down],
                RingActionId::CopyFiles,
            ));
    };
    family(&mut switch, "まとめて割り当てる: ");
    family(&mut switch, "リング全体から選ぶ: ");
    // by_input.rs:304-333 changes the active input only; no command is executed.
    for input in [
        Input::Button(Button::Forward),
        Input::Ring(RingDirection::Up),
        Input::Gesture(vec![D::Left, D::Down]),
        Input::Gestures,
        Input::EditCommonProfiles,
        Input::Fixed,
        Input::Keyboard,
    ] {
        let name = match input {
            Input::Ring(direction) => format!("リングの方向を選ぶ: {}", direction.label()),
            _ => format!("入力を選ぶ: {}", input.label()),
        };
        switch.choices.push(Choice::click(Role::Button, text(name)));
    }
    switch.choices.push(Choice::skip(
        Role::ComboBox,
        "分類で絞り込む",
        "Input transitions, filter exercised separately",
    ));
    switch.choices.push(Choice::skip(
        Role::ComboBox,
        "ジェスチャを管理する画面",
        "Profile selector is exercised by input_gestures",
    ));
    switch.choices.push(Choice::skip(
        Role::DisclosureTriangle,
        "キーボードの図から選ぶ",
        "Keyboard diagram is exercised by input_keyboard",
    ));
    // by_input.rs:588: only expands the gesture editor; input_gesture exercises it.
    switch.choices.push(Choice::skip(
        Role::DisclosureTriangle,
        "形の描き直し・順番・削除",
        "input_gesture exercises the gesture editor; retain the input switching sequence",
    ));
    // by_input.rs:382-383: these expand fixed-button descriptions only.
    for context in RingShortcutContext::all() {
        switch.choices.push(Choice::skip(
            Role::DisclosureTriangle,
            context.label(),
            "input_gamepad exercises the fixed-button descriptions",
        ));
    }
    switch.phases.push(phase(
        "retain footer after input switching",
        |app, _| {
            state(app).operation_view.input = Input::Button(Button::Back);
        },
        |app, _| {
            app.operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .input
                == Input::Button(Button::Back)
        },
        &[],
    ));
    out.push(switch);

    let mut ring = pane("operation_customize_input_ring", "ring");
    candidates(&mut ring, "まとめて割り当てる: ");
    family(&mut ring, "リング全体から選ぶ: ");
    // by_input.rs:1264-1266: changes only the draft input direction, preserving grouped mode.
    ring.choices.push(Choice::click(
        Role::Button,
        text(format!(
            "リング全体から選ぶ: {} / {}",
            Screen::Image.label(),
            RingDirection::Right.label()
        )),
    ));
    // by_input.rs:655-679: the right direction differs per screen, so its three rows open here.
    for screen in [Screen::Grid, Screen::Image, Screen::Video] {
        ring.choices.push(Choice::skip(
            Role::Button,
            text(format!(
                "{}の{}の設定",
                screen.label(),
                Input::Ring(RingDirection::Right).label()
            )),
            "input_screens exercises the per-screen rows; keep the ring overview in place",
        ));
    }
    out.push(ring);
    let mut gesture = pane("operation_customize_input_gesture", "gestures");
    candidates(
        &mut gesture,
        text(format!("{}に割り当てる: ", Screen::Image.label())),
    );
    // by_input.rs:588: opens only the existing profile editor in this pane.
    gesture.choices.push(Choice::click(
        Role::DisclosureTriangle,
        "形の描き直し・順番・削除",
    ));
    out.push(gesture);
    for (name, scene) in [
        ("operation_customize_input_gestures", "long"),
        ("operation_customize_input_gestures_repeated", "repeat"),
    ] {
        let mut case = pane(name, scene);
        // by_input.rs:393-402: immutable screen enum selects a draft profile.
        case.choices.push(Choice::combo(
            "ジェスチャを管理する画面",
            Box::leak(Box::new([Screen::Image.label(), Screen::Video.label()])),
        ));
        out.push(case);
    }
    let mut common = pane("operation_customize_input_edit_common", "back");
    common.open = |app, _| {
        open_snapshot(app, "back");
        let s = state(app);
        s.settings.ring_shortcuts.mouse_gestures_edit.bindings =
            vec![crate::ring_shortcut::MouseGestureBinding::new(
                vec![D::Left, D::Down],
                RingActionId::CopyFiles,
            )];
        s.operation_view.input = Input::EditCommonProfiles;
    };
    common.phases.push(phase(
        "common shape candidate",
        |app, _| {
            state(app).operation_view.input = Input::EditCommon(vec![D::Left, D::Down]);
        },
        |app, _| {
            matches!(
                app.operation_customize_state
                    .as_ref()
                    .unwrap()
                    .operation_view
                    .input,
                Input::EditCommon(_)
            )
        },
        &[],
    ));
    // by_input.rs:372/model.rs:238-250: the right-pane heading stays visible on both screens.
    common.phases.last_mut().unwrap().anchors.push(Anchor::Row(
        Role::Label,
        text(Input::EditCommonProfiles.title()),
        text(Input::EditCommon(vec![D::Left, D::Down]).title()),
    ));
    candidates(&mut common, "編集画面で共通に割り当てる: ");
    // No candidates exist until the phase chooses a shape; exercise there.
    common.phases.last_mut().unwrap().exercise_choices = true;
    common
        .choices
        .iter_mut()
        .filter(|choice| choice.text == "分類で絞り込む")
        .for_each(|choice| {
            choice.action = ChoiceAction::Skip(
                "Category appears in the shape phase; other input cases exercise the filter",
            )
        });
    common.combo_displays.clear();
    out.push(common);

    let mut gamepad = pane("operation_customize_input_gamepad", "back");
    gamepad.open = |app, _| {
        open_snapshot(app, "back");
        state(app).operation_view.input = Input::Fixed;
    };
    // by_input.rs:382-383 expands only the read-only fixed-button description.
    for context in RingShortcutContext::all() {
        gamepad
            .choices
            .push(Choice::click(Role::DisclosureTriangle, context.label()));
    }
    out.push(gamepad);

    let mut keyboard = pane("operation_customize_input_keyboard", "back");
    keyboard.position_budget = Some((1, 3));
    keyboard.open = |app, _| {
        open_snapshot(app, "back");
        state(app).operation_view.input = Input::Keyboard;
    };
    keyboard.choices.push(Choice::click(
        Role::DisclosureTriangle,
        "キーボードの図から選ぶ",
    ));
    for key in ["Ctrl", "Shift", "Alt"] {
        keyboard.choices.push(Choice::click(Role::CheckBox, key));
    }
    keyboard.phases.push(phase(
        "start keyboard capture",
        |app, _| {
            state(app).operation_edit = OperationEdit::InputCapture;
        },
        |app, _| {
            app.operation_customize_state
                .as_ref()
                .unwrap()
                .operation_edit
                .capturing()
        },
        &[(Role::Button, "押して選ぶ")],
    ));
    keyboard.phases.push(phase(
        "select captured key",
        |app, _| {
            let s = state(app);
            s.operation_edit = OperationEdit::Idle;
            s.operation_view.key_input = "F13".into();
        },
        |app, _| {
            app.operation_customize_state
                .as_ref()
                .unwrap()
                .operation_view
                .key_input
                == "F13"
        },
        &[(Role::Button, "押して選ぶ")],
    ));
    family(&mut keyboard, "キーに追加: ");
    keyboard.choices.push(Choice::skip(
        Role::ComboBox,
        "分類で絞り込む",
        "Key candidates appear after the phase; categories are exercised in the entered-key case",
    ));
    keyboard.choices.push(Choice::skip(
        Role::ComboBox,
        "キーを割り当てる場所",
        "Key contexts are exercised in the entered-key case",
    ));
    out.push(keyboard);
    let mut keys = pane("operation_customize_input_keyboard_candidates", "keys");
    family(&mut keys, "キーに追加: ");
    keys.choices.push(Choice::skip(
        Role::DisclosureTriangle,
        "キーボードの図から選ぶ",
        "Diagram is exercised in input_keyboard",
    ));
    for (name, samples, prefix) in [
        ("分類で絞り込む", &["ファイル", "移動"][..], "分類: "),
        (
            "キーを割り当てる場所",
            &["一覧", "動画・音声"][..],
            "場所: ",
        ),
    ] {
        keys.choices.push(Choice::combo(name, samples));
        for item in samples {
            keys.combo_displays.push((
                text(format!("ComboBox:{name}#0")),
                item,
                ComboExpected::Value(text(format!("{prefix}{item}"))),
            ));
        }
    }
    out.push(keys);

    let mut group = pane("operation_customize_input_group_confirm", "back");
    group.position_budget = Some((1, 3));
    group.open = |app, _| {
        open_snapshot(app, "back");
        state(app).operation_view.input = Input::Button(Button::Middle);
    };
    family(&mut group, "まとめて割り当てる: ");
    // mod.rs:161/189 emits one proposal row per primary screen.
    for screen in model::PRIMARY {
        family(&mut group, text(format!("{}:", screen.label())));
    }
    group.choices.push(Choice::skip(
        Role::ComboBox,
        "分類で絞り込む",
        "Keep the same pane baseline through confirmation",
    ));
    group.phases.push(phase(
        "group proposal",
        |app, _| {
            let s = state(app);
            s.operation_edit.set_proposal(Some(model::Proposal::new(
                &s.settings.ring_shortcuts,
                Input::Button(Button::Middle),
                RingActionId::CopyFiles,
                model::PRIMARY,
                s.assignment_screens,
                true,
            )));
        },
        selected,
        &[(Role::Button, "入力を選ぶ: ホイールクリック")],
    ));
    group.phases.push(phase(
        "cancel group proposal",
        |app, _| op::close_edit(state(app)),
        unselected,
        &[(Role::Button, "入力を選ぶ: ホイールクリック")],
    ));
    out.push(group);
    out
}
