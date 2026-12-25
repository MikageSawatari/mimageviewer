//! Behavior drafts and the independent gesture recorder window.
use super::*;
use crate::ring_shortcut::{
    MouseGestureBinding, MouseGestureDirection as D, RightDragContext, RightDragMode, RingActionId,
    ViewerShortRightClickAction,
};
use crate::ui_dialogs::preferences::OperationMouseGestureRecorder;
use crate::ui_dialogs::preferences::operation_customize::GestureDestination;
use egui::accesskit::Role;

fn choices(group: usize) -> Vec<Choice> {
    let mut out = vec![Choice::combo(
        "初期値へ戻す画面",
        &["画像", "切り取り", "一覧"],
    )];
    // controls.rs:19-29/70/84/151-160 only edit the uncommitted settings.
    for (role, text) in [
        (
            Role::CheckBox,
            "右ドラッグのリングショートカットガイドを表示する",
        ),
        (
            Role::CheckBox,
            "マウスジェスチャの登録一覧 / 入力中表示を表示する",
        ),
        (Role::CheckBox, "マウスジェスチャ実行後の通知を表示する"),
        (
            Role::CheckBox,
            "ファイル上で右ドラッグを始めたとき、そのファイルを選択",
        ),
        (Role::CheckBox, "ゲームパッドの操作を受け付ける"),
        (Role::RadioButton, "クリックでページを送る (既定)"),
        (
            Role::RadioButton,
            "クリックでは送らず、ダブルクリックで閉じる",
        ),
    ] {
        out.push(if group == 0 {
            Choice::click(role, text)
        } else {
            Choice::skip(role, text, "Exercised by operation_customize_settings")
        });
    }
    // controls.rs:106-116: wheel alternatives change only the draft enum.
    out.push(if group == 0 {
        Choice::combo(
            "動画・音声の通常ホイール",
            Box::leak(
                crate::ring_shortcut::VideoNormalWheelActionId::available()
                    .iter()
                    .map(|value| value.label())
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            ),
        )
    } else {
        Choice::skip(
            Role::ComboBox,
            "動画・音声の通常ホイール",
            "Exercised by operation_customize_settings",
        )
    });
    out.push(if group == 0 {
        Choice::combo(
            "シークバーの上のホイール",
            Box::leak(
                crate::ui_dialogs::preferences::operation_customize::controls::SEEKBAR_WHEEL_DIRECTION_CHOICES
                    .iter()
                    .map(|(_, label)| *label)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            ),
        )
    } else {
        Choice::skip(
            Role::ComboBox,
            "シークバーの上のホイール",
            "Exercised by operation_customize_settings",
        )
    });
    // controls.rs:1491-1568: mappings are draft enums, never native input.
    for &context in RightDragContext::all() {
        let label = if context == RightDragContext::EditMode {
            "編集画面"
        } else {
            context.label()
        };
        let mut values = vec![
            RightDragMode::Disabled.label(),
            RightDragMode::MouseGesture.label(),
        ];
        if context != RightDragContext::EditMode {
            values.push(RightDragMode::RingShortcut.label());
        }
        let name = leak(format!("{label} / 右ドラッグ"));
        out.push(if group == 1 {
            Choice::combo(name, Box::leak(values.into_boxed_slice()))
        } else {
            Choice::skip(
                Role::ComboBox,
                name,
                "Exercised by operation_customize_settings_right_drag",
            )
        });
        if matches!(
            context,
            RightDragContext::ImageFullscreen | RightDragContext::VideoFullscreen
        ) {
            let name = leak(format!("{label} / 右クリック短押し"));
            out.push(if group == 1 {
                Choice::combo(
                    name,
                    Box::leak(
                        vec![
                            ViewerShortRightClickAction::CloseFullscreen.label(),
                            ViewerShortRightClickAction::None.label(),
                            ViewerShortRightClickAction::ContextMenu.label(),
                        ]
                        .into_boxed_slice(),
                    ),
                )
            } else {
                Choice::skip(
                    Role::ComboBox,
                    name,
                    "Exercised by operation_customize_settings_right_drag",
                )
            });
        }
    }
    for (text, reason) in [
        (
            "共有ファイルの読み書き・比較",
            "Closes this window and opens the separate share window; never invoke",
        ),
        (
            "すべてのキーを既定に戻す",
            "Changes the whole draft without selection state; not a toggle",
        ),
        (
            "操作の設定をすべて既定に戻す",
            "Confirmation is exercised by operation_customize_settings_reset phases",
        ),
        (
            "既定に戻す",
            "Would apply the complete defaults bundle; reset phase checks the confirmation only",
        ),
        (
            "やめる",
            "Confirmation cancellation is represented by the reset phase",
        ),
    ] {
        out.push(Choice::skip(Role::Button, text, reason));
    }
    out
}

fn settings_case(name: &'static str, group: usize) -> Case {
    let mut case = base(name, OperationCustomizeTab::Settings);
    if group == 0 {
        case.open = |app, _| {
            init(app, OperationCustomizeTab::Settings);
            // controls.rs:64-74 enables this checkbox only for an active Grid right drag.
            state(app)
                .settings
                .ring_shortcuts
                .set_right_drag_mode(RightDragContext::Grid, RightDragMode::RingShortcut);
        };
    }
    case.row_families.clear();
    case.choices.extend(choices(group));
    case.ordered_choices = true;
    case
}
fn phase(
    name: &'static str,
    marker: &'static str,
    apply: fn(&mut App, &egui::Context),
    controls: &[(Role, &'static str)],
) -> Phase {
    Phase {
        name,
        marker,
        apply,
        anchors: anchors(controls),
        allow_width: None,
        exercise_choices: false,
        idle_frames: 0,
        expect_disabled: None,
        input: None,
        expect_visible: None,
        scroll_before: None,
        reveal: Vec::new(),
        condition: None,
    }
}

fn recorder_open(app: &mut App, rerecord: bool) {
    let mut draft = PreferencesState::for_dialog_stability(&app.settings, PreferencesPage::General);
    // controls.rs:1853-1895 compares patterns in the destination's local draft.
    draft.settings.ring_shortcuts.mouse_gestures_grid.bindings = vec![
        MouseGestureBinding::new(vec![D::Up], RingActionId::CopyFiles),
        MouseGestureBinding::new(vec![D::Right], RingActionId::CopyFiles),
    ];
    draft
        .operation_edit
        .set_recorder(Some(OperationMouseGestureRecorder {
            destination: GestureDestination::Legacy(RightDragContext::Grid),
            replace_index: rerecord.then_some(1),
            pattern: vec![D::Left],
            points: vec![egui::pos2(30.0, 10.0), egui::pos2(10.0, 10.0)],
            recording: false,
            error: None,
        }));
    app.operation_customize_state = Some(Box::new(draft));
    app.show_operation_customize = true;
}
fn recorder_case(name: &'static str, rerecord: bool) -> Case {
    let mut case = make(
        name,
        "operation_customize",
        || egui::Id::unique("operation_gesture_recorder"),
        "記録:",
        if rerecord {
            |app, _| recorder_open(app, true)
        } else {
            |app, _| recorder_open(app, false)
        },
    );
    case.ready = |app| {
        app.operation_customize_state
            .as_ref()
            .is_some_and(|draft| draft.operation_edit.recorder().is_some())
    };
    case.position_budget = Some((3, 3));
    // controls.rs:426-445: accepting closes the recorder; reroll removes its pattern.
    for text in ["追加", "更新", "やり直し", "閉じる"] {
        case.choices.push(Choice::skip(Role::Button, text,
            "Recorder changes are phase-driven; accepting or closing would remove the measured window"));
    }
    if rerecord {
        let mut duplicate = phase(
            "record duplicate shape",
            "同じジェスチャが既にあります",
            |app, _| {
                let recorder = state(app).operation_edit.recorder_mut().unwrap();
                recorder.pattern = vec![D::Up];
                recorder.points = vec![egui::pos2(10.0, 30.0), egui::pos2(10.0, 10.0)];
            },
            &[],
        );
        // This child has no OK/Cancel controls; its own action row is the footer.
        duplicate.anchors = vec![
            Anchor::Widget(Role::Button, "更新"),
            Anchor::Widget(Role::Button, "やり直し"),
            Anchor::Widget(Role::Button, "閉じる"),
            Anchor::Widget(Role::Label, "記録:"),
        ];
        let mut distinct = duplicate.clone();
        distinct.name = "restore distinct shape";
        distinct.marker = "記録:";
        distinct.apply = |app, _| {
            let recorder = state(app).operation_edit.recorder_mut().unwrap();
            recorder.pattern = vec![D::Left];
            recorder.points = vec![egui::pos2(30.0, 10.0), egui::pos2(10.0, 10.0)];
        };
        distinct.condition = Some(|app, snap| {
            state_ref(app)
                .operation_edit
                .recorder()
                .is_some_and(|r| r.pattern == vec![D::Left])
                && !snap.marker("同じジェスチャが既にあります")
        });
        case.phases = vec![duplicate, distinct];
    }
    case
}
fn state_ref(app: &App) -> &PreferencesState {
    app.operation_customize_state.as_deref().unwrap()
}

fn reset_case() -> Case {
    let mut case = make(
        "operation_customize_settings_reset",
        "operation_customize_reset_confirm",
        || egui::Id::unique("operation_customize_reset_confirm"),
        "操作の設定をすべて既定に戻しますか。",
        |app, _| {
            init(app, OperationCustomizeTab::Settings);
            state(app).operation_view.reset_confirm = true;
        },
    );
    // preferences::draw_operation_customize_reset_confirm applies the defaults only on acceptance.
    case.choices = vec![
        Choice::skip(
            Role::Button,
            "既定に戻す",
            "Applies the complete defaults bundle; never accept",
        ),
        Choice::skip(
            Role::Button,
            "やめる",
            "The transition exercise cancels with real pointer input",
        ),
    ];
    case.watch_parent = true;
    case.exercise = Some(reset_transitions);
    case
}
fn reset_transitions(h: &mut Harness, case: &Case, report: &mut probe::Report) {
    let Some(cancel) = anchor_widget(&h.snapshot, Role::Button, "やめる").cloned() else {
        h.issue(case, report, "4", "missing reset cancellation");
        return;
    };
    let pos = cancel.interact.center();
    h.set_operation("cancel defaults confirmation".into());
    h.tick(case, vec![egui::Event::PointerMoved(pos)], report);
    h.tick(case, vec![pointer(pos, true)], report);
    h.tick(case, vec![pointer(pos, false)], report);
    if h.env.operation_customize_reset_confirm_visible() {
        h.issue(case, report, "4", "reset confirmation did not close");
    }
    let mut parent = settings_case(case.name, usize::MAX);
    parent.watch_parent = true;
    h.tick(&parent, Vec::new(), report);
    for _ in 0..12 {
        h.tick(&parent, Vec::new(), report);
    }

    if h.env.operation_customize_reset_confirm_visible() || !h.snapshot.marker("操作カスタマイズ")
    {
        h.issue(
            case,
            report,
            "4",
            "cancel did not leave the visible parent without the confirmation",
        );
    }
    h.reveal_part(
        &parent,
        report,
        Role::Button,
        "操作の設定をすべて既定に戻す",
    );
    let Some(open) =
        anchor_widget(&h.snapshot, Role::Button, "操作の設定をすべて既定に戻す").cloned()
    else {
        h.issue(case, report, "4", "missing reset opener");
        return;
    };
    h.click(&parent, report, &open, &open);
    h.tick(case, Vec::new(), report);
    if !h.env.operation_customize_reset_confirm_visible() || !h.snapshot.marker(case.marker) {
        h.issue(case, report, "4", "reset confirmation did not reopen");
    }
    let baseline = h.snapshot.clone();
    for _ in 0..12 {
        h.stable_tick(case, report, &baseline, "4", Vec::new());
        if !h.env.operation_customize_reset_confirm_visible() || !h.snapshot.marker(case.marker) {
            h.issue(case, report, "4", "reopened confirmation disappeared");
        }
    }
}
pub(super) fn cases() -> Vec<Case> {
    let settings = settings_case("operation_customize_settings", 0);
    let right_drag = settings_case("operation_customize_settings_right_drag", 1);
    let reset = reset_case();
    let mut blocked = settings_case("operation_customize_settings_share_blocked", usize::MAX);
    // cache.rs:102-107 compares draft values; no external share operation is invoked.
    let mut dirty = phase(
        "dirty draft blocks sharing",
        "変更を OK で確定するか、キャンセルしてから開いてください",
        |app, _| {
            let original = app.settings.ring_shortcuts.mouse_ring_help_visible;
            state(app).settings.ring_shortcuts.mouse_ring_help_visible = !original;
        },
        &[(Role::Button, "共有ファイルの読み書き・比較")],
    );
    dirty.expect_disabled = Some("共有ファイルの読み書き・比較");
    dirty.condition = Some(|app, snap| {
        state_ref(app).draft_changed()
            && snap
                .widgets
                .iter()
                .any(|w| w.text == "共有ファイルの読み書き・比較" && !w.enabled)
    });
    let mut clean = phase(
        "restore original draft",
        "共有ファイル",
        |app, _| {
            let original = app.settings.ring_shortcuts.mouse_ring_help_visible;
            state(app).settings.ring_shortcuts.mouse_ring_help_visible = original;
        },
        &[(Role::Button, "共有ファイルの読み書き・比較")],
    );
    clean.condition = Some(|app, snap| {
        !state_ref(app).draft_changed()
            && snap
                .widgets
                .iter()
                .any(|w| w.text == "共有ファイルの読み書き・比較" && w.enabled)
    });
    blocked.phases = vec![dirty, clean];
    vec![
        settings,
        right_drag,
        reset,
        blocked,
        recorder_case("operation_customize_recorder_recorded", false),
        recorder_case("operation_customize_recorder_rerecord", true),
    ]
}

macro_rules! tests { ($($name:ident => $case:literal),* $(,)?) => { $(#[test] fn $name() { super::super::super::run($case); })* }; }
tests! {
    dialog_stability_operation_customize_settings => "operation_customize_settings",
    dialog_stability_operation_customize_settings_right_drag => "operation_customize_settings_right_drag",
    dialog_stability_operation_customize_settings_reset => "operation_customize_settings_reset",
    dialog_stability_operation_customize_settings_share_blocked => "operation_customize_settings_share_blocked",
    dialog_stability_operation_customize_recorder_recorded => "operation_customize_recorder_recorded",
    dialog_stability_operation_customize_recorder_rerecord => "operation_customize_recorder_rerecord",
}
