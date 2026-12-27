use super::super::*;
use super::{point_width, row_owner};
#[cfg(test)]
use crate::keymap::ModKind;
use crate::keymap::{
    BindingConflict, BindingConflictKind, Chord, KeyAction, KeyName, Keymap, parse_chord_for_action,
};
use crate::ring_shortcut::{
    RightDragContext, RingActionId, RingShortcutContext, RingShortcutSettings,
    ViewerShortRightClickAction,
};

pub(crate) const SEEKBAR_WHEEL_DIRECTION_CHOICES: [(bool, &str); 2] =
    [(false, "上へ回すと右"), (true, "上へ回すと左")];

pub(crate) fn draw_video_normal_wheel_action_settings(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    let label = ui.label(egui::RichText::new("動画・音声の通常ホイール").strong());
    let wheel_action = &mut settings.ring_shortcuts.video_normal_wheel_action;
    let combo = egui::ComboBox::from_id_salt("video_normal_wheel_action")
        .width(260.0)
        .selected_text(wheel_action.label())
        .show_ui(ui, |ui| {
            for candidate in crate::ring_shortcut::VideoNormalWheelActionId::available() {
                ui.selectable_value(wheel_action, *candidate, candidate.label());
            }
        })
        .response
        .labelled_by(label.id);
    crate::ui_helpers::set_accessibility_label_with(&combo, || {
        "動画・音声の通常ホイール".to_owned()
    });
    if *wheel_action == crate::ring_shortcut::VideoNormalWheelActionId::Seek {
        for (label, seconds) in [
            (
                "ホイール:",
                &mut settings.ring_shortcuts.video_normal_wheel_seek_secs,
            ),
            (
                "Alt+ホイール:",
                &mut settings.ring_shortcuts.video_normal_wheel_alt_seek_secs,
            ),
        ] {
            ui.horizontal(|ui| {
                let label = ui.label(label);
                ui.add(
                    egui::DragValue::new(seconds)
                        .range(
                            crate::settings::VIDEO_SEEK_SECONDS_MIN
                                ..=crate::settings::VIDEO_SEEK_SECONDS_MAX,
                        )
                        .clamp_existing_to_range(false)
                        .suffix(" 秒"),
                )
                .labelled_by(label.id);
            });
        }
        ui.small("下へ回すと進み、上へ回すと戻ります。Shift や Ctrl を押したホイールは今までどおりです。");
    }
    ui.small("端パネル、シークバー、シークストリップ、360度表示、拡大表示、タイル表示が使うホイールはこの割り当ての対象外です。");
    ui.add_space(8.0);
    let label = ui.label(egui::RichText::new("シークバーの上のホイール").strong());
    let reverse = &mut settings.ring_shortcuts.seekbar_wheel_reverse;
    let combo = egui::ComboBox::from_id_salt("seekbar_wheel_reverse")
        .selected_text(SEEKBAR_WHEEL_DIRECTION_CHOICES[usize::from(*reverse)].1)
        .show_ui(ui, |ui| {
            for (direction, label) in SEEKBAR_WHEEL_DIRECTION_CHOICES {
                ui.selectable_value(reverse, direction, label);
            }
        })
        .response
        .labelled_by(label.id);
    crate::ui_helpers::set_accessibility_label_with(&combo, || {
        "シークバーの上のホイール".to_owned()
    });
    ui.horizontal(|ui| {
        let label = ui.label("1 回で動く幅:");
        ui.add(
            egui::DragValue::new(&mut settings.ring_shortcuts.seekbar_wheel_pixels)
                .range(
                    crate::ring_shortcut::SEEKBAR_WHEEL_MIN_PIXELS
                        ..=crate::ring_shortcut::SEEKBAR_WHEEL_MAX_PIXELS,
                )
                .clamp_existing_to_range(false)
                .suffix(" ピクセル"),
        )
        .labelled_by(label.id);
    });
    ui.small("シークバーの上でホイールを回すと、マウスのカーソルが左右に動きます。クリックすると、その位置へ移ります。Shift を押すと 2 倍、Ctrl を押すと 1 ピクセルずつ動きます。");
    ui.small("シークバーの上では、ホイールで前後のファイルへは移れません。");
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum OperationOverviewTarget {
    Key(KeyAction),
    Ring {
        context: RingShortcutContext,
        action: RingActionId,
    },
}

pub(crate) fn key_action_context_label(action: KeyAction) -> &'static str {
    action.context().description()
}

/// Use the actual context, including individual edit modes, when no place column is present.
pub(crate) fn contextual_key_action_label(action: KeyAction) -> String {
    format!(
        "{} ({})",
        row_owner::key_label(action),
        key_action_context_label(action)
    )
}

pub(crate) fn key_action_detail_label(action: KeyAction) -> &'static str {
    match action {
        KeyAction::FsPageOverviewToggle => {
            "ページ一覧の表示切替。もう一度実行すると一覧を閉じ、元のページ表示に戻ります。"
        }
        _ => action.description(),
    }
}

pub(crate) fn ring_action_detail_label(
    action: &RingActionId,
    context: RingShortcutContext,
) -> &'static str {
    if let Some(key_action) = action
        .script_slot_key_action()
        .or_else(|| action.saved_group_key_action())
    {
        return key_action_detail_label(key_action);
    }
    match action {
        RingActionId::ImagePageOverview => key_action_detail_label(KeyAction::FsPageOverviewToggle),
        RingActionId::GridSelectAll => "表示中のチェック可能な項目をすべてチェックする",
        RingActionId::ImageSpreadShiftLeft => {
            "見開きを画面左方向へ1ページずらす。右→左の見開きでは前/次の意味を反転します"
        }
        RingActionId::ImageSpreadShiftRight => {
            "見開きを画面右方向へ1ページずらす。右→左の見開きでは前/次の意味を反転します"
        }
        RingActionId::ImageSpreadShiftPrev => {
            "見開きを前のページ方向へ1ページずらす。右→左の見開きでも前/次の意味を反転しません"
        }
        RingActionId::ImageSpreadShiftNext => {
            "見開きを次のページ方向へ1ページずらす。右→左の見開きでも前/次の意味を反転しません"
        }
        RingActionId::ImageZoomMode => {
            "全画面ズームモードを切り替えます。Zキー長押し時の照準表示はスキップし、現在のカーソル位置でズーム状態へ入ります"
        }
        RingActionId::MinimizeWindow => "現在操作中のウィンドウを最小化する",
        RingActionId::CloseMainWindow => {
            "メインウィンドウの［×］と同じ動作。タスクトレイ常駐が有効ならトレイへ格納します"
        }
        RingActionId::QuitApplication => {
            "タスクトレイ常駐設定にかかわらず、保存処理を行ってアプリを終了します"
        }
        RingActionId::GridScrollTop => "選択とチェックを変えず、一覧だけを先頭までスクロールします",
        RingActionId::GridScrollBottom => {
            "選択とチェックを変えず、一覧だけを末尾までスクロールします"
        }
        RingActionId::GridMoveFirst => "Homeキーと同じく、選択を一覧の先頭項目へ移動して表示します",
        RingActionId::GridMoveLast => "Endキーと同じく、選択を一覧の末尾項目へ移動して表示します",
        _ => action.label_for_context(context),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum KeyboardPickerCell {
    Key(KeyName, Option<&'static str>),
    Disabled(&'static str),
    /// Assignable key rows use this when the key occupying the same leading column is omitted.
    /// The renderer moves the row by half a key.
    KeyIndent,
}

pub(crate) fn keyboard_picker_main_rows() -> [&'static [KeyboardPickerCell]; 6] {
    use KeyboardPickerCell::{Key, KeyIndent};
    const EXTENDED_FUNCTION: &[KeyboardPickerCell] = &[
        Key(KeyName::F13, None),
        Key(KeyName::F14, None),
        Key(KeyName::F15, None),
        Key(KeyName::F16, None),
        Key(KeyName::F17, None),
        Key(KeyName::F18, None),
        Key(KeyName::F19, None),
        Key(KeyName::F20, None),
        Key(KeyName::F21, None),
        Key(KeyName::F22, None),
        Key(KeyName::F23, None),
        Key(KeyName::F24, None),
    ];
    const FUNCTION: &[KeyboardPickerCell] = &[
        Key(KeyName::F1, None),
        Key(KeyName::F2, None),
        Key(KeyName::F3, None),
        Key(KeyName::F4, None),
        Key(KeyName::F5, None),
        Key(KeyName::F6, None),
        Key(KeyName::F7, None),
        Key(KeyName::F8, None),
        Key(KeyName::F9, None),
        Key(KeyName::F10, None),
        Key(KeyName::F11, None),
        Key(KeyName::F12, None),
    ];
    const NUMBER: &[KeyboardPickerCell] = &[
        Key(KeyName::Esc, None),
        Key(KeyName::Num1, None),
        Key(KeyName::Num2, None),
        Key(KeyName::Num3, None),
        Key(KeyName::Num4, None),
        Key(KeyName::Num5, None),
        Key(KeyName::Num6, None),
        Key(KeyName::Num7, None),
        Key(KeyName::Num8, None),
        Key(KeyName::Num9, None),
        Key(KeyName::Num0, None),
        Key(KeyName::Minus, None),
        Key(KeyName::JisCaret, Some("^")),
        Key(KeyName::IntlYen, Some("￥")),
        Key(KeyName::Backspace, None),
    ];
    const QWERTY: &[KeyboardPickerCell] = &[
        Key(KeyName::Tab, None),
        Key(KeyName::Q, None),
        Key(KeyName::W, None),
        Key(KeyName::E, None),
        Key(KeyName::R, None),
        Key(KeyName::T, None),
        Key(KeyName::Y, None),
        Key(KeyName::U, None),
        Key(KeyName::I, None),
        Key(KeyName::O, None),
        Key(KeyName::P, None),
        Key(KeyName::JisAt, Some("@")),
        Key(KeyName::OpenBracket, None),
    ];
    // The rows below stand in for CapsLock and Shift, which are not assignable and so are not
    // drawn. Align them with Q by substituting the width of the real Tab cell. `add_space` does
    // not add item spacing; the following key supplies the same spacing as Q after the real Tab.
    const HOME: &[KeyboardPickerCell] = &[
        KeyIndent,
        Key(KeyName::A, None),
        Key(KeyName::S, None),
        Key(KeyName::D, None),
        Key(KeyName::F, None),
        Key(KeyName::G, None),
        Key(KeyName::H, None),
        Key(KeyName::J, None),
        Key(KeyName::K, None),
        Key(KeyName::L, None),
        Key(KeyName::Semicolon, None),
        Key(KeyName::Colon, None),
        Key(KeyName::CloseBracket, None),
        Key(KeyName::Enter, None),
    ];
    const BOTTOM: &[KeyboardPickerCell] = &[
        KeyIndent,
        Key(KeyName::Z, None),
        Key(KeyName::X, None),
        Key(KeyName::C, None),
        Key(KeyName::V, None),
        Key(KeyName::B, None),
        Key(KeyName::N, None),
        Key(KeyName::M, None),
        Key(KeyName::Comma, None),
        Key(KeyName::Period, None),
        Key(KeyName::Slash, None),
        Key(KeyName::IntlRo, Some("＼")),
        Key(KeyName::Space, None),
    ];
    [EXTENDED_FUNCTION, FUNCTION, NUMBER, QWERTY, HOME, BOTTOM]
}

pub(crate) fn keyboard_picker_navigation_rows() -> [&'static [KeyboardPickerCell]; 2] {
    use KeyboardPickerCell::{Disabled, Key};
    const NAV_TOP: &[KeyboardPickerCell] = &[
        Disabled("Insert"),
        Key(KeyName::Home, None),
        Key(KeyName::PageUp, None),
        Key(KeyName::Up, None),
    ];
    const NAV_BOTTOM: &[KeyboardPickerCell] = &[
        Key(KeyName::Delete, None),
        Key(KeyName::End, None),
        Key(KeyName::PageDown, None),
        Key(KeyName::Left, None),
        Key(KeyName::Down, None),
        Key(KeyName::Right, None),
    ];
    [NAV_TOP, NAV_BOTTOM]
}

pub(crate) fn keyboard_picker_numpad_rows() -> [&'static [KeyboardPickerCell]; 5] {
    use KeyboardPickerCell::{Disabled, Key};
    const NUMPAD_TOP: &[KeyboardPickerCell] = &[
        Disabled("NumLock"),
        Key(KeyName::NumpadDivide, Some("Num/")),
        Key(KeyName::NumpadMultiply, Some("Num*")),
        Key(KeyName::NumpadSubtract, Some("Num-")),
    ];
    const NUMPAD_789: &[KeyboardPickerCell] = &[
        Key(KeyName::Numpad7, Some("Num7")),
        Key(KeyName::Numpad8, Some("Num8")),
        Key(KeyName::Numpad9, Some("Num9")),
        Key(KeyName::NumpadAdd, Some("Num+")),
    ];
    const NUMPAD_456: &[KeyboardPickerCell] = &[
        Key(KeyName::Numpad4, Some("Num4")),
        Key(KeyName::Numpad5, Some("Num5")),
        Key(KeyName::Numpad6, Some("Num6")),
        Key(KeyName::NumpadEnter, Some("Enter")),
    ];
    const NUMPAD_123: &[KeyboardPickerCell] = &[
        Key(KeyName::Numpad1, Some("Num1")),
        Key(KeyName::Numpad2, Some("Num2")),
        Key(KeyName::Numpad3, Some("Num3")),
    ];
    const NUMPAD_0: &[KeyboardPickerCell] = &[
        Key(KeyName::Numpad0, Some("Num0")),
        Key(KeyName::NumpadDecimal, Some("Num.")),
    ];
    [NUMPAD_TOP, NUMPAD_789, NUMPAD_456, NUMPAD_123, NUMPAD_0]
}

pub(crate) fn actions_for_chord(
    keymap: &Keymap,
    chord: Chord,
    context_filter: Option<crate::keymap::KeyContext>,
) -> Vec<KeyAction> {
    KeyAction::all()
        .iter()
        .copied()
        .filter(|action| action.is_user_facing())
        .filter(|action| {
            keyboard_context_matches(context_filter, action.context())
                && keymap.effective_chords(*action).contains(&chord)
        })
        .collect()
}

pub(crate) fn right_drag_context_for_ring_context(
    context: RingShortcutContext,
) -> RightDragContext {
    match context {
        RingShortcutContext::Grid => RightDragContext::Grid,
        RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
        RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
    }
}

pub(crate) fn command_slot_message(
    conflicts: &[BindingConflict],
    action: KeyAction,
    input: &str,
) -> Option<(String, bool)> {
    let chord = parse_chord_for_action(action, input.trim())
        .ok()
        .flatten()?;
    let mut peers = Vec::new();
    for conflict in conflicts
        .iter()
        .filter(|conflict| conflict.chord == chord)
        .filter(|conflict| conflict.action == action || conflict.other_action == Some(action))
    {
        let peer = if conflict.action == action {
            conflict
                .other_action
                .map(contextual_key_action_label)
                .or_else(|| conflict.reserved_kind.map(|kind| kind.label().to_string()))
        } else {
            Some(contextual_key_action_label(conflict.action))
        };
        if let Some(peer) = peer
            && !peers.contains(&peer)
        {
            peers.push(peer);
        }
    }
    if peers.is_empty() {
        (Keymap::plain_arrow_notice(action, chord)
            == crate::keymap::PlainArrowNotice::ReplacesNavigation)
            .then(|| ("矢印の移動の代わりに働きます".to_owned(), false))
    } else {
        Some((format!("「{}」と競合", peers.join("、")), true))
    }
}

#[cfg(test)]
#[cfg(test)]
pub(crate) fn command_slot_conflict_label(
    conflicts: &[BindingConflict],
    action: KeyAction,
    input: &str,
) -> Option<String> {
    command_slot_message(conflicts, action, input).map(|(label, _)| label)
}

#[cfg(test)]
pub(crate) fn modifier_hold_editor_choice(inputs: &[String; 3]) -> Option<ModKind> {
    let mut labels = inputs.iter().map(|s| s.trim()).filter(|s| !s.is_empty());
    let first = labels.next()?;
    if labels.next().is_some() || first.eq_ignore_ascii_case("none") {
        return None;
    }
    ModKind::parse(first)
}

/// Keep the parser's original diagnostics for ini/AI/log consumers.
pub(super) fn key_input_error_message(error: &str) -> &'static str {
    if error.starts_with("unknown key name ") {
        "使えないキーの名前です"
    } else if error.contains("uses a right-side modifier with another key") {
        "右側の修飾キーは、ほかのキーと組み合わせられません"
    } else if error.contains("has more than one modifier key") {
        "修飾キーだけを複数組み合わせることはできません"
    } else if error.contains("has more than one normal key") {
        "通常のキーは1つだけ指定してください"
    } else if error.contains("combines '+' with another key") {
        "プラスのキーは、ほかの通常のキーと組み合わせられません"
    } else if error == "Press actions require a normal key"
        || error == "KeyHold actions require a normal key"
    {
        "修飾キーだけでは、この操作に使えません"
    } else if error == "ModifierHold actions accept exactly one modifier key" {
        "この操作には修飾キーを1つだけ指定してください"
    } else if error == "KeyHold actions accept one normal key without modifiers" {
        "この操作には修飾キーなしの通常のキーを1つ指定してください"
    } else if error == "empty key chord" {
        "キーを指定してください"
    } else {
        "使えない書き方です"
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CommandChordCapture {
    Captured(String),
    Cancelled,
    Rejected(String),
}

pub(crate) fn poll_command_chord_capture(
    ctx: &egui::Context,
    action: KeyAction,
    keyboard_capture_blocked: bool,
) -> Option<CommandChordCapture> {
    if keyboard_capture_blocked {
        return None;
    }
    #[cfg(windows)]
    if crate::key_input::is_frame_active(ctx.viewport_id()) {
        let mut result = None;
        crate::key_input::consume_key_down(ctx.viewport_id(), false, |edge| {
            if is_win32_modifier_key(edge.virtual_key) {
                return false;
            }
            let Some(name) = KeyName::from_win32(edge.virtual_key, edge.scan_code, edge.extended)
            else {
                result = Some(CommandChordCapture::Rejected(format!(
                    "このキーは割り当て対象外です: VK=0x{:02X}, scan=0x{:02X}",
                    edge.virtual_key, edge.scan_code
                )));
                return true;
            };
            if name == KeyName::Esc {
                result = Some(CommandChordCapture::Cancelled);
                return true;
            }
            let chord = Chord::new(edge.ctrl, edge.shift, edge.alt, name);
            let label = chord.display_name();
            result = Some(match parse_chord_for_action(action, &label) {
                Ok(_) => CommandChordCapture::Captured(label),
                Err(error) => CommandChordCapture::Rejected(key_input_error_message(&error).into()),
            });
            true
        });
        return result;
    }
    ctx.input_mut(|i| {
        let mut result = None;
        i.events.retain(|event| {
            if result.is_some() {
                return true;
            }
            let egui::Event::Key {
                key,
                pressed,
                repeat,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if !*pressed || *repeat {
                return true;
            }
            if *key == egui::Key::Escape {
                result = Some(CommandChordCapture::Cancelled);
                return false;
            }
            let Some(name) = KeyName::from_egui(*key) else {
                result = Some(CommandChordCapture::Rejected(format!(
                    "このキーは割り当て対象外です: {key:?}"
                )));
                return false;
            };
            let chord = Chord::new(modifiers.ctrl, modifiers.shift, modifiers.alt, name);
            let label = chord.display_name();
            result = Some(match parse_chord_for_action(action, &label) {
                Ok(_) => CommandChordCapture::Captured(label),
                Err(error) => CommandChordCapture::Rejected(key_input_error_message(&error).into()),
            });
            false
        });
        result
    })
}

#[cfg(windows)]
pub(crate) fn is_win32_modifier_key(virtual_key: u32) -> bool {
    matches!(virtual_key, 0x10 | 0x11 | 0x12 | 0xA0..=0xA5)
}

pub(crate) fn binding_conflict_kind_label(kind: BindingConflictKind) -> &'static str {
    match kind {
        BindingConflictKind::Hard => "同じ画面で重なり",
        BindingConflictKind::ActiveOverlap => "同時に使う画面で重なり",
        BindingConflictKind::TriggerMismatch => "押し方が違う割り当てと重なり",
        BindingConflictKind::Reserved => "固定のキーと重なり",
    }
}

pub(crate) fn binding_conflict_kind_help(kind: BindingConflictKind) -> &'static str {
    match kind {
        BindingConflictKind::Hard => super::key_status::OVERLAP_MESSAGE,
        BindingConflictKind::ActiveOverlap => {
            "別の画面の操作ですが、同じ画面で同時に有効になる可能性があります。必要に応じて片方を別キーに変更してください。"
        }
        BindingConflictKind::TriggerMismatch => {
            "同じキーが、押下・長押し・修飾キー長押しなど別の種類の入力に割り当てられています。意図しない反応になる場合があります。"
        }
        BindingConflictKind::Reserved => super::key_status::RESERVED_OVERLAP_MESSAGE,
    }
}

pub(crate) fn viewer_short_right_click_combo(
    ui: &mut egui::Ui,
    settings: &mut RingShortcutSettings,
    context: RightDragContext,
) {
    let Some(mut action) = settings.viewer_short_right_click_action(context) else {
        return;
    };
    let displayed_action = action.clone();
    let response = egui::ComboBox::from_id_salt(("viewer_short_right_click", context))
        .width(230.0)
        .selected_text(action.label())
        .show_ui(ui, |ui| {
            for candidate in [
                ViewerShortRightClickAction::CloseFullscreen,
                ViewerShortRightClickAction::None,
                ViewerShortRightClickAction::ContextMenu,
            ] {
                let label = candidate.label();
                ui.selectable_value(&mut action, candidate, label);
            }
        })
        .response;
    crate::ui_helpers::set_accessibility_label_with(&response, || {
        format!("{} / 右クリック短押し", super::drag_context_label(context))
    });
    if action != displayed_action {
        settings.set_viewer_short_right_click_action(context, action);
    }
}

pub(crate) fn gamepad_layout_contents(ui: &mut egui::Ui, context: RingShortcutContext) {
    let width = ui.available_width();
    let gap = ui.spacing().item_spacing.x;
    let columns = (((width + gap) / (268.0 + gap)).floor() as usize).clamp(1, 3);
    let cell_width = point_width((width - gap * (columns - 1) as f32) / columns as f32, false);
    for first in (0..3).step_by(columns) {
        ui.horizontal_top(|ui| {
            for index in first..(first + columns).min(3) {
                ui.allocate_ui_with_layout(
                    egui::vec2(cell_width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(cell_width);
                        match index {
                            0 => gamepad_preview_navigation(ui, context),
                            1 => gamepad_preview_picker(ui, context),
                            2 => gamepad_preview_actions(ui, context),
                            _ => unreachable!(),
                        }
                    },
                );
            }
        });
    }
}

fn gamepad_preview_navigation(ui: &mut egui::Ui, context: RingShortcutContext) {
    gamepad_fixed_button_label(
        ui,
        "LT",
        gamepad_left_trigger_label(context),
        gamepad_trigger_tooltip(context, false),
    );
    gamepad_fixed_button_label(ui, "LB", "前フォルダ", "前のフォルダへ移動します。");
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new("方向 / 左スティック")
            .strong()
            .size(11.0),
    );
    gamepad_dpad_preview(ui, context);
}

fn gamepad_preview_picker(ui: &mut egui::Ui, context: RingShortcutContext) {
    ui.horizontal(|ui| {
        gamepad_fixed_button_label(
            ui,
            "Select",
            gamepad_select_label(context),
            gamepad_select_tooltip(context),
        );
        gamepad_fixed_button_label(
            ui,
            "Start",
            super::row_owner::label(
                &RingActionId::CycleFavorite,
                crate::assigned_route::screen_for_context(context),
            )
            .as_str(),
            "お気に入りの移動パネルを開きます。",
        );
    });
    ui.add_space(8.0);
    ui.add_sized(
                    [204.0_f32.min(ui.available_width()), 88.0],
                    egui::Label::new(
                        egui::RichText::new("X 単体\nピッカーパネル\n\nX+方向は「入力から決める」のリングで設定")
                            .size(11.0),
                    )
                    .wrap()
                    .selectable(false),
                )
                .on_hover_text("X を方向入力なしで離すとピッカーパネルを開きます。X+方向リングは下の 8 方向スロットで編集します。");
}

fn gamepad_preview_actions(ui: &mut egui::Ui, context: RingShortcutContext) {
    gamepad_fixed_button_label(
        ui,
        "RT",
        gamepad_right_trigger_label(context),
        gamepad_trigger_tooltip(context, true),
    );
    gamepad_fixed_button_label(ui, "RB", "次フォルダ", "次のフォルダへ移動します。");
    ui.add_space(4.0);
    egui::Grid::new(("gamepad_face_buttons", context))
                    .num_columns(3)
                    .spacing([4.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("");
                        gamepad_fixed_button_label(
                            ui,
                            "Y",
                            gamepad_y_label(context),
                            gamepad_y_tooltip(context),
                        );
                        ui.end_row();
                        gamepad_fixed_button_label(
                            ui,
                            "X",
                            "ピッカー",
                            "X 単体でピッカーパネルを開きます。X を押しながら方向入力すると、下の X+方向リングを実行します。",
                        );
                        gamepad_fixed_button_label(
                            ui,
                            "B",
                            gamepad_b_label(context),
                            gamepad_b_tooltip(context),
                        );
                        gamepad_fixed_button_label(
                            ui,
                            "A",
                            gamepad_a_label(context),
                            gamepad_a_tooltip(context),
                        );
                        ui.end_row();
                    });
    ui.add_space(4.0);
    gamepad_button_label(
        ui,
        "右スティック",
        "ズーム",
        gamepad_right_stick_tooltip(context),
    );
}

pub(crate) fn gamepad_fixed_button_label(
    ui: &mut egui::Ui,
    button: &str,
    default_label: &str,
    tooltip: &str,
) {
    let hover = format!("{tooltip}\n\n既定: {default_label}");
    gamepad_button_label(ui, button, default_label, &hover);
}

pub(crate) fn gamepad_button_label(ui: &mut egui::Ui, button: &str, label: &str, tooltip: &str) {
    let text = format!("{button}\n{label}");
    ui.add_sized(
        [
            point_width(
                ((ui.max_rect().width() - 8.0) / 3.0).clamp(1.0, 84.0),
                false,
            ),
            40.0,
        ],
        egui::Label::new(egui::RichText::new(text).size(11.0))
            .wrap()
            .selectable(false),
    )
    .on_hover_text(tooltip);
}

pub(crate) fn gamepad_dpad_preview(ui: &mut egui::Ui, context: RingShortcutContext) {
    egui::Grid::new(("gamepad_dpad_preview", context))
        .num_columns(3)
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            ui.label("");
            gamepad_button_label(ui, "↑", "上", gamepad_direction_tooltip(context, "上"));
            ui.end_row();
            gamepad_button_label(ui, "←", "左", gamepad_direction_tooltip(context, "左"));
            ui.label(egui::RichText::new("移動").size(11.0).weak());
            gamepad_button_label(ui, "→", "右", gamepad_direction_tooltip(context, "右"));
            ui.end_row();
            ui.label("");
            gamepad_button_label(ui, "↓", "下", gamepad_direction_tooltip(context, "下"));
            ui.end_row();
        });
}

pub(crate) fn gamepad_direction_tooltip(
    context: RingShortcutContext,
    direction: &str,
) -> &'static str {
    match context {
        RingShortcutContext::Grid => {
            "一覧ではカーソルを移動します。X を押しながら入力すると X+方向リングになります。"
        }
        RingShortcutContext::ImageFullscreen => {
            "画像では前後移動や連続読書スクロールに使います。X を押しながら入力すると X+方向リングになります。"
        }
        RingShortcutContext::VideoFullscreen => match direction {
            "左" | "右" => {
                "動画・音声ではシークに使います。X を押しながら入力すると X+方向リングになります。"
            }
            _ => {
                "動画・音声では前後ファイル移動に使います。X を押しながら入力すると X+方向リングになります。"
            }
        },
    }
}

pub(crate) fn gamepad_left_trigger_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "スクロール",
        RingShortcutContext::ImageFullscreen => "ズームアウト",
        RingShortcutContext::VideoFullscreen => "左シーク",
    }
}

pub(crate) fn gamepad_right_trigger_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "スクロール",
        RingShortcutContext::ImageFullscreen => "ズームイン",
        RingShortcutContext::VideoFullscreen => "右シーク",
    }
}

pub(crate) fn gamepad_trigger_tooltip(context: RingShortcutContext, right: bool) -> &'static str {
    match context {
        RingShortcutContext::Grid => "一覧ではスクロールに使います。",
        RingShortcutContext::ImageFullscreen => "画像ではズームに使います。",
        RingShortcutContext::VideoFullscreen if right => "動画・音声では右方向シークに使います。",
        RingShortcutContext::VideoFullscreen => "動画・音声では左方向シークに使います。",
    }
}

pub(crate) fn gamepad_select_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "場所パネル",
        RingShortcutContext::ImageFullscreen => "見開き切替",
        RingShortcutContext::VideoFullscreen => "マーカー移動",
    }
}

pub(crate) fn gamepad_select_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "場所移動パネルを開きます。",
        RingShortcutContext::ImageFullscreen => "見開き表示を切り替えます。",
        RingShortcutContext::VideoFullscreen => "ブックマーク / チャプターの移動パネルを開きます。",
    }
}

pub(crate) fn gamepad_y_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "フォルダツリー",
        RingShortcutContext::ImageFullscreen => "補助操作",
        RingShortcutContext::VideoFullscreen => "タイルモード",
    }
}

pub(crate) fn gamepad_y_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => {
            "フォルダツリーを表示 / 非表示にします。Y+方向でツリー操作もできます。"
        }
        RingShortcutContext::ImageFullscreen => {
            "Y+上下で先頭 / 末尾へ移動、Y+左右で見開きの左右位置を調整します。"
        }
        RingShortcutContext::VideoFullscreen => {
            "動画ではタイルモードを切り替えます。Y+左右で前後マーカー移動、Y+上下で通常の上下操作を行います。"
        }
    }
}

pub(crate) fn gamepad_a_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "決定 / 開く",
        RingShortcutContext::ImageFullscreen => "次の画像",
        RingShortcutContext::VideoFullscreen => "再生 / 一時停止",
    }
}

pub(crate) fn gamepad_a_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "選択中の項目を開きます。",
        RingShortcutContext::ImageFullscreen => "次の画像へ移動します。",
        RingShortcutContext::VideoFullscreen => {
            "再生 / 一時停止または決定操作として Enter 相当を送ります。"
        }
    }
}

pub(crate) fn gamepad_b_label(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "戻る",
        RingShortcutContext::ImageFullscreen => "閉じる",
        RingShortcutContext::VideoFullscreen => "閉じる",
    }
}

pub(crate) fn gamepad_b_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "親フォルダへ戻ります。",
        RingShortcutContext::ImageFullscreen => "フルスクリーンを閉じます。",
        RingShortcutContext::VideoFullscreen => "動画フルスクリーンを閉じます。",
    }
}

pub(crate) fn gamepad_right_stick_tooltip(context: RingShortcutContext) -> &'static str {
    match context {
        RingShortcutContext::Grid => "一覧では未使用です。",
        RingShortcutContext::ImageFullscreen => "画像ではズームに使います。",
        RingShortcutContext::VideoFullscreen => "動画・音声では未使用です。",
    }
}

/// Shared searchable vocabulary; candidate rows store this once when built.
pub(crate) fn command_search_text(action: KeyAction) -> String {
    let mut terms = vec![
        row_owner::key_label(action),
        action.description().into(),
        action.menu_search_alias().into(),
        key_action_detail_label(action).into(),
        key_action_context_label(action).into(),
        keyboard_context_label(Some(action.context())).into(),
    ];
    terms.extend(
        crate::ring_shortcut::ring_bindings_for_key_action(action)
            .iter()
            .map(|(context, ring)| ring.label_for_context(*context).to_owned()),
    );
    terms.join("\n").to_lowercase()
}
pub(crate) fn command_query(query: &str) -> String {
    query.trim().to_lowercase()
}
pub(crate) fn search_matches(text: &str, normalized_query: &str) -> bool {
    text.contains(normalized_query)
}
pub(crate) fn command_matches_query(action: KeyAction, query: &str) -> bool {
    search_matches(&command_search_text(action), &command_query(query))
}

pub(super) fn keyboard_context_label(context: Option<crate::keymap::KeyContext>) -> &'static str {
    use crate::keymap::KeyContext;
    match context {
        None => "すべて",
        Some(KeyContext::Erase)
        | Some(KeyContext::Conceal)
        | Some(KeyContext::Crop)
        | Some(KeyContext::SnsSplit)
        | Some(KeyContext::Text)
        | Some(KeyContext::LocalAdjust) => "編集モード",
        Some(context) => context.description(),
    }
}

pub(super) fn keyboard_context_matches(
    filter: Option<crate::keymap::KeyContext>,
    context: crate::keymap::KeyContext,
) -> bool {
    use crate::keymap::KeyContext;
    let Some(filter) = filter else {
        return true;
    };
    if matches!(
        filter,
        KeyContext::Erase
            | KeyContext::Conceal
            | KeyContext::Crop
            | KeyContext::SnsSplit
            | KeyContext::Text
            | KeyContext::LocalAdjust
    ) {
        return matches!(
            context,
            KeyContext::Erase
                | KeyContext::Conceal
                | KeyContext::Crop
                | KeyContext::SnsSplit
                | KeyContext::Text
                | KeyContext::LocalAdjust
        );
    }
    context == filter
}
