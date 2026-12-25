//! Draft-only commands view and inline-editor transitions.
use super::*;
use crate::keymap::{Chord, KeyAction as Key, KeyName, OperationScreenId as Screen};
use crate::ring_shortcut::{MouseButtonSlot, RingActionId, RingDirection};
use crate::ui_dialogs::preferences::operation_customize::{self as oc, OperationEdit, model};
use oc::controls::OperationOverviewTarget as Target;

fn command(app: &mut App, key: Key) {
    let s = state(app);
    s.operation_view.selected = Some(Target::Key(key));
    s.operation_view.targets = vec![Screen::Grid];
    s.operation_view.reveal_selected = true;
}
fn selected(app: &mut App, _: &egui::Context) {
    open_snapshot(app, "opened");
    command(app, Key::GridCopyFiles);
}
fn row(key: Key) -> &'static str {
    Box::leak(
        format!(
            "操作を選ぶ: {} / {}",
            key.context().description(),
            crate::keymap::compact_key_action_label(key)
        )
        .into_boxed_str(),
    )
}
fn accepts(screen: Screen, input: crate::assigned_route::AssignmentInput) -> bool {
    let action =
        crate::assigned_route::canonical(RingActionId::Key(Key::GridCopyFiles), screen, input);
    let key = if let RingActionId::Key(key) = &action {
        Some(*key)
    } else {
        Key::all()
            .iter()
            .copied()
            .filter(|key| key.is_user_facing())
            .find(|&key| {
                crate::ring_shortcut::ring_bindings_for_key_action(key)
                    .iter()
                    .any(|(context, value)| {
                        crate::assigned_route::screen_for_context(*context) == screen
                            && *value == action
                    })
            })
            .or_else(|| crate::assigned_route::row_key(&action, screen))
    };
    key == Some(Key::GridCopyFiles)
        && crate::assigned_route::assigned_route(&action, screen, input, oc::snapshots::ALL_SCREENS)
            .selectable
            .is_ok()
}
fn controls(case: &mut Case) {
    case.row_families.push(RowFamily {
        may_be_absent: false,
        role: Role::Button,
        prefix: "操作を選ぶ: ",
        reason: "by_operation.rs:439-546 virtual command rows; explicit rows take precedence",
    });
    for name in ["画面で絞り込む", "分類で絞り込む", "入力の種類で絞り込む"]
    {
        case.choices.push(Choice::skip(
            Role::ComboBox,
            name,
            "Filters are exercised by operation_customize_browse",
        ));
    }
    case.choices.push(Choice::skip(
        Role::CheckBox,
        "割り当てのあるものだけ",
        "Keep transition rows in the same filter",
    ));
}
fn phase(
    name: &'static str,
    apply: fn(&mut App, &egui::Context),
    condition: fn(&App, &probe::Snapshot) -> bool,
) -> Phase {
    Phase {
        name,
        marker: "操作カスタマイズ",
        apply,
        anchors: anchors(&[
            (Role::Button, "キーを追加"),
            (Role::ComboBox, "画面で絞り込む"),
        ]),
        allow_width: None,
        exercise_choices: false,
        idle_frames: 0,
        expect_disabled: None,
        input: None,
        expect_visible: None,
        scroll_before: None,
        reveal: Vec::new(),
        condition: Some(condition),
    }
}
fn key_open(app: &mut App, _: &egui::Context) {
    oc::open_key_edit(state(app), Key::GridCopyFiles);
}
fn key_wait(app: &mut App, ctx: &egui::Context) {
    if let Some(id) = ctx.memory(|m| m.focused()) {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    state(app).key_edit_mut().capture = Some(0);
}
fn key_stop(_: &mut App, _: &egui::Context) {}
fn cancelled(app: &App, snap: &probe::Snapshot) -> bool {
    is_open(app, snap)
        && snap.marker("キー入力待ちをキャンセルしました。")
        && app
            .operation_customize_state
            .as_ref()
            .unwrap()
            .command_edit_notice
            .as_deref()
            == Some("キー入力待ちをキャンセルしました。")
}
fn rejected(app: &App, snap: &probe::Snapshot) -> bool {
    is_open(app, snap)
        && snap.marker("このキーは割り当て対象外です: Copy")
        && app
            .operation_customize_state
            .as_ref()
            .unwrap()
            .command_edit_error
            .as_deref()
            == Some("このキーは割り当て対象外です: Copy")
}
fn close(app: &mut App, _: &egui::Context) {
    oc::close_edit(state(app));
}
fn editor_part(snapshot: &probe::Snapshot, role: Role, text: &str) -> bool {
    // by_operation::draw clips the inline editor; built nodes prove arrival, not visibility.
    snapshot
        .widgets
        .iter()
        .chain(&snapshot.invisible)
        .any(|widget| widget.role == role && widget.text == text)
}
fn is_open(app: &App, snapshot: &probe::Snapshot) -> bool {
    matches!(&app.operation_customize_state.as_ref().unwrap().operation_edit, OperationEdit::Keys(k) if k.capture.is_none())
        && editor_part(snapshot, Role::Button, "キーの変更を適用")
}
fn is_wait(app: &App, snapshot: &probe::Snapshot) -> bool {
    matches!(&app.operation_customize_state.as_ref().unwrap().operation_edit, OperationEdit::Keys(k) if k.capture == Some(0))
        && snapshot.marker("キー入力待ち中です")
}
fn is_idle(app: &App, _: &probe::Snapshot) -> bool {
    matches!(
        app.operation_customize_state
            .as_ref()
            .unwrap()
            .operation_edit,
        OperationEdit::Idle
    )
}
fn remove(app: &mut App, _: &egui::Context) {
    model::write(
        &mut state(app).settings.ring_shortcuts,
        Screen::Grid,
        &model::Input::Button(MouseButtonSlot::Back),
        Some(RingActionId::None),
    );
}
fn many(app: &mut App, _: &egui::Context) {
    for b in [
        MouseButtonSlot::Back,
        MouseButtonSlot::Forward,
        MouseButtonSlot::Middle,
    ] {
        model::write(
            &mut state(app).settings.ring_shortcuts,
            Screen::Grid,
            &model::Input::Button(b),
            Some(RingActionId::CopyFiles),
        );
    }
    for d in RingDirection::all() {
        model::write(
            &mut state(app).settings.ring_shortcuts,
            Screen::Grid,
            &model::Input::Ring(*d),
            Some(RingActionId::CopyFiles),
        );
    }
}
fn removed(app: &App, _: &probe::Snapshot) -> bool {
    app.operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_buttons_grid
        .back
        == RingActionId::None
}
fn added(app: &App, _: &probe::Snapshot) -> bool {
    app.operation_customize_state
        .as_ref()
        .unwrap()
        .settings
        .ring_shortcuts
        .mouse_buttons_grid
        .back
        == RingActionId::CopyFiles
}
fn conflict_add(app: &mut App, _: &egui::Context) {
    // OperationCustomizeSnapshot::into_state uses these same draft F13 overrides.
    for key in [Key::GlobalOpenFolder, Key::GridCopyPath] {
        state(app)
            .settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::F13)]);
    }
}
fn conflict_remove(app: &mut App, _: &egui::Context) {
    for key in [Key::GlobalOpenFolder, Key::GridCopyPath] {
        state(app).settings.keymap.remove_override(key);
    }
}
fn draft_conflicts(app: &App) -> Vec<crate::keymap::BindingConflict> {
    // PreferencesState::command_keymap presents the draft conflicts through these two calls.
    let state = app.operation_customize_state.as_ref().unwrap();
    crate::keymap::Keymap::for_assignment_preview(&state.settings.keymap)
        .presented_binding_conflicts()
}
fn conflict_present(app: &App, snapshot: &probe::Snapshot) -> bool {
    !draft_conflicts(app).is_empty()
        && snapshot.marker("重なり: ")
        && snapshot.marker("相手を開く: ")
}
fn conflict_absent(app: &App, snapshot: &probe::Snapshot) -> bool {
    draft_conflicts(app).is_empty() && !snapshot.marker("重なり: ")
}
fn replace(app: &mut App, _: &egui::Context) {
    let s = state(app);
    s.operation_edit.set_proposal(Some(model::Proposal::new(
        &s.settings.ring_shortcuts,
        model::Input::Button(MouseButtonSlot::Back),
        RingActionId::CopyFiles,
        &[Screen::Grid],
        s.assignment_screens,
        false,
    )));
}
fn replacing(app: &App, snapshot: &probe::Snapshot) -> bool {
    app.operation_customize_state
        .as_ref()
        .unwrap()
        .operation_edit
        .proposal()
        .is_some()
        && snapshot.marker("の割り当てを入れ替えますか")
}
fn notice(app: &mut App, _: &egui::Context) {
    // controls.rs:1052-1060: release clears this input without closing the editor.
    let s = state(app);
    s.key_edit_mut().inputs[0].clear();
    if s.key_edit().capture == Some(0) {
        s.key_edit_mut().capture = None;
    }
    s.command_edit_error = None;
    s.command_edit_notice = Some("キー 1 の割り当てを解除しました。".into());
}
fn notice_clear(app: &mut App, ctx: &egui::Context) {
    // controls.rs:1042-1047: restarting capture clears the notification.
    key_wait(app, ctx);
    state(app).command_edit_error = None;
    state(app).command_edit_notice = None;
}
fn has_notice(app: &App, snapshot: &probe::Snapshot) -> bool {
    app.operation_customize_state
        .as_ref()
        .unwrap()
        .command_edit_notice
        .as_deref()
        == Some("キー 1 の割り当てを解除しました。")
        && app
            .operation_customize_state
            .as_ref()
            .unwrap()
            .key_edit()
            .inputs[0]
            .is_empty()
        && app
            .operation_customize_state
            .as_ref()
            .unwrap()
            .key_edit()
            .capture
            .is_none()
        && editor_part(snapshot, Role::Label, "キー 1 の割り当てを解除しました。")
}
fn lacks_notice(app: &App, snapshot: &probe::Snapshot) -> bool {
    app.operation_customize_state
        .as_ref()
        .unwrap()
        .command_edit_notice
        .is_none()
        && app
            .operation_customize_state
            .as_ref()
            .unwrap()
            .key_edit()
            .capture
            == Some(0)
        && !editor_part(snapshot, Role::Label, "キー 1 の割り当てを解除しました。")
}

pub(super) fn cases() -> Vec<Case> {
    let mut browse = base(
        "operation_customize_browse",
        OperationCustomizeTab::Commands,
    );
    controls(&mut browse);
    browse
        .choices
        .retain(|choice| !matches!(choice.role, Role::ComboBox | Role::CheckBox));
    // by_operation.rs:715-775 / candidates.rs:51: pure view filters.
    browse.choices.extend([
        Choice::combo("画面で絞り込む", &["一覧", "すべて"]),
        Choice::combo("分類で絞り込む", &["表示", "すべて"]),
        Choice::combo("入力の種類で絞り込む", &["キーあり", "すべて"]),
        Choice::click(Role::CheckBox, "割り当てのあるものだけ"),
    ]);
    for (name, item, value) in [
        ("ComboBox:画面で絞り込む#0", "一覧", "画面: 一覧"),
        ("ComboBox:画面で絞り込む#0", "すべて", "画面: すべて"),
        ("ComboBox:分類で絞り込む#0", "表示", "分類: 表示"),
        ("ComboBox:分類で絞り込む#0", "すべて", "分類: すべて"),
        (
            "ComboBox:入力の種類で絞り込む#0",
            "キーあり",
            "入力: キーあり",
        ),
        ("ComboBox:入力の種類で絞り込む#0", "すべて", "入力: すべて"),
    ] {
        browse
            .combo_displays
            .push((name, item, ComboExpected::Value(value)));
    }
    let mut select_rows = base(
        "operation_customize_select_rows",
        OperationCustomizeTab::Commands,
    );
    controls(&mut select_rows);
    select_rows.open = |app, _| {
        // snapshots.rs:74-91 supplies dense CopyFiles assignments without applying them.
        open_snapshot(app, "many");
        let s = state(app);
        s.operation_view.selected = None;
        s.operation_view.targets.clear();
        // snapshots.rs:243-246 narrows "many"; keep its assignments, not its filters.
        s.operation_view.filters = Default::default();
    };
    // by_operation.rs:88-165 appends native Ring rows after all Key rows.
    // These initial-viewport picks do not guarantee a mixed Key/Ring sample.
    select_rows.exercise = Some(super::checks::selection_lifecycle);
    select_rows.expect_visible = Some("操作を選ぶと、ここで割り当てを変えられます");
    select_rows.visible_rows = Some((Role::Button, "操作を選ぶ: "));
    let mut chosen = base(
        "operation_customize_selected",
        OperationCustomizeTab::Commands,
    );
    controls(&mut chosen);
    chosen.position_budget = Some((1, 3));
    chosen.open = selected;
    let mut native = base(
        "operation_customize_selected_ring",
        OperationCustomizeTab::Commands,
    );
    controls(&mut native);
    native.position_budget = Some((1, 3));
    native.open = |app, _| {
        // row_owner.rs:20-24 keeps this toggle distinct from the held FsZoomMode key.
        open_snapshot(app, "opened");
        let s = state(app);
        s.operation_view.selected = Some(Target::Ring {
            context: crate::ring_shortcut::RingShortcutContext::ImageFullscreen,
            action: RingActionId::ImageZoomMode,
        });
        s.operation_view.targets = vec![Screen::Image];
        s.operation_view.reveal_selected = true;
    };
    chosen.open = native.open;
    let mut menu = base(
        "operation_customize_target_menu",
        OperationCustomizeTab::Commands,
    );
    controls(&mut menu);
    menu.open = |app, _| {
        open_snapshot(app, "opened");
        command(app, Key::FsOpenFolderInExplorer);
        state(app).operation_view.targets = vec![Screen::Image, Screen::Video];
    };
    menu.row_families.retain(|r| r.prefix != "追加先: ");
    menu.row_families.push(RowFamily {
        may_be_absent: false,
        role: Role::CheckBox,
        prefix: "追加先: ",
        reason: "The open target menu is exercised by target_menu_selection",
    });
    menu.exercise = Some(super::checks::target_menu_selection);
    let mut family = base(
        "operation_customize_family_toggle",
        OperationCustomizeTab::Commands,
    );
    controls(&mut family);

    family
        .row_families
        .iter_mut()
        .filter(|r| {
            crate::keymap::OPERATION_FAMILIES
                .iter()
                .any(|f| f.title == r.prefix)
        })
        .for_each(|r| r.may_be_absent = false);
    family.exercise = Some(super::checks::family_toggle);
    family.open = |app, _| {
        open_snapshot(app, "opened");
        state(app).operation_view.filters.category = Key::ScriptSlot1.assignment_category().into();
    };
    for f in crate::keymap::OPERATION_FAMILIES {
        let open: &'static str = Box::leak(
            format!("{}{}を開く", f.title, f.actions[0].context().description()).into_boxed_str(),
        );
        let close: &'static str = Box::leak(
            format!(
                "{}{}を閉じる",
                f.title,
                f.actions[0].context().description()
            )
            .into_boxed_str(),
        );
        family
            .choices
            .push(Choice::click_witness(Role::Button, open, close));
        family
            .choices
            .push(Choice::click_witness(Role::Button, close, open));
    }
    let mut keys = base(
        "operation_customize_key_edit",
        OperationCustomizeTab::Commands,
    );
    controls(&mut keys);
    keys.open = selected;
    keys.position_budget = Some((1, 3));
    for modifier in ["Ctrl", "Shift", "Alt"] {
        // controls::keyboard_chord_picker keeps modifiers fixed in this key-capture scene.
        keys.choices.push(Choice::skip(
            Role::CheckBox,
            modifier,
            "Keyboard diagram modifier activation belongs to input_keyboard",
        ));
    }
    keys.phases = vec![
        phase("open keys", key_open, is_open),
        phase("capture first field", key_wait, is_wait),
        phase("stop capture with Escape", key_stop, cancelled),
        phase("capture for rejected key", key_wait, is_wait),
        phase("reject unsupported key", key_stop, rejected),
        phase("close keys", close, is_idle),
    ];
    keys.phases[2].input = Some(egui::Key::Escape);
    keys.phases[4].input = Some(egui::Key::Copy);
    for p in &mut keys.phases {
        p.reveal = vec![(
            Role::Button,
            if p.name == "close keys" {
                "キーを追加"
            } else {
                "キーの変更を適用"
            },
        )];
    }
    let mut assignment = base(
        "operation_customize_assignments_change",
        OperationCustomizeTab::Commands,
    );
    controls(&mut assignment);
    assignment.open = |app, _| open_snapshot(app, "many");
    assignment.phases = vec![
        phase("remove assignment", remove, removed),
        phase("add wrapping assignments", many, added),
    ];
    let mut conflict = base(
        "operation_customize_conflict",
        OperationCustomizeTab::Commands,
    );
    controls(&mut conflict);
    conflict
        .row_families
        .iter_mut()
        .filter(|r| r.prefix == "相手から外す: ")
        .for_each(|r| r.may_be_absent = false);
    conflict.position_budget = Some((1, 3));
    conflict.open = |app, _| {
        open_snapshot(app, "opened");
        command(app, Key::GlobalOpenFolder);
    };
    conflict.phases = vec![
        phase("add conflict", conflict_add, conflict_present),
        phase("remove conflict", conflict_remove, conflict_absent),
    ];
    for p in &mut conflict.phases {
        // by_operation::draw / table_header paint the header without AccessKit nodes.
        p.anchors = anchors(&[
            (Role::ComboBox, "画面で絞り込む"),
            (Role::ComboBox, "分類で絞り込む"),
            (Role::ComboBox, "入力の種類で絞り込む"),
            (Role::TextInput, "操作を検索"),
            (Role::TextInput, "キーで絞り込む"),
        ]);
    }
    let mut only = base(
        "operation_customize_conflict_only",
        OperationCustomizeTab::Commands,
    );
    controls(&mut only);
    only.open = |app, _| open_snapshot(app, "conflict");
    let mut confirm = base(
        "operation_customize_replace_confirm",
        OperationCustomizeTab::Commands,
    );
    controls(&mut confirm);
    confirm.position_budget = Some((1, 3));
    confirm.open = selected;
    // mod.rs:167-197 renders the proposal's read-only Grid row as a table button.
    confirm.row_families.push(RowFamily {
        may_be_absent: false,
        role: Role::Button,
        prefix: "一覧:",
        reason: "Inline replacement proposal row; never applies the proposal",
    });
    confirm.phases = vec![
        phase("open replacement", replace, replacing),
        phase("cancel replacement", close, is_idle),
    ];
    for p in &mut confirm.phases {
        p.anchors = anchors(&[
            (Role::ComboBox, "画面で絞り込む"),
            (Role::Button, row(Key::GridCopyFiles)),
        ]);
    }
    let mut key_notice = base(
        "operation_customize_key_notice",
        OperationCustomizeTab::Commands,
    );
    controls(&mut key_notice);
    key_notice.position_budget = Some((1, 3));
    key_notice.open = |app, ctx| {
        selected(app, ctx);
        // by_operation.rs:1283-1286 / controls.rs:1115-1117 render notices only in key edit.
        key_open(app, ctx);
        state(app).key_edit_mut().capture = None;
    };
    for modifier in ["Ctrl", "Shift", "Alt"] {
        key_notice.choices.push(Choice::skip(
            Role::CheckBox,
            modifier,
            "Keyboard diagram modifier activation belongs to input_keyboard",
        ));
    }
    key_notice.phases = vec![
        phase("show key notice", notice, has_notice),
        phase("clear key notice", notice_clear, lacks_notice),
    ];
    let release: &'static str = Box::leak(
        format!(
            "{}のキー1を外す",
            crate::keymap::compact_key_action_label(Key::GridCopyFiles)
        )
        .into_boxed_str(),
    );
    // controls.rs:1050-1060: release is a non-selection button, so model it as a phase.
    for p in &mut key_notice.phases {
        p.scroll_before = Some((Role::Button, "キーの変更を適用"));
        p.anchors = anchors(&[(Role::Button, release), (Role::Button, "キーの変更を適用")]);
        p.reveal = vec![(Role::Button, "キーの変更を適用")];
    }
    key_notice.phases[0]
        .reveal
        .insert(0, (Role::Label, "キー 1 の割り当てを解除しました。"));
    vec![
        browse,
        select_rows,
        chosen,
        native,
        menu,
        family,
        keys,
        assignment,
        conflict,
        only,
        confirm,
        key_notice,
    ]
}
