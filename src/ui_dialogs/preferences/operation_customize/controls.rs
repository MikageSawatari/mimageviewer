use super::super::*;
use super::{access, align_wrapping_content, point_width, row_owner};
use crate::keymap::{
    BindingConflict, BindingConflictKind, Chord, KeyAction, KeyContext, KeyName, KeyTrigger,
    Keymap, ModKind, parse_chord_for_action,
};
#[cfg(test)]
use crate::ring_shortcut::MouseGestureDirection;
use crate::ring_shortcut::{
    RightDragContext, RightDragMode, RingActionId, RingShortcutContext, RingShortcutSettings,
    ViewerShortRightClickAction, format_mouse_gesture_pattern, mouse_gesture_direction_from_delta,
};
use std::collections::HashSet;

pub(crate) fn page_operation_behavior(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let settings = &mut state.settings.ring_shortcuts;

    ui.small("右ドラッグ操作中に表示するガイドと、マウスジェスチャ実行後の通知を切り替えます。オフにしても、割り当てたリングショートカットやマウスジェスチャ自体は実行されます。");
    ui.add_space(8.0);
    ui.checkbox(
        &mut settings.mouse_ring_help_visible,
        "右ドラッグのリングショートカットガイドを表示する",
    );
    ui.checkbox(
        &mut settings.mouse_gesture_help_visible,
        "マウスジェスチャの登録一覧 / 入力中表示を表示する",
    );
    ui.checkbox(
        &mut settings.mouse_gesture_result_toast_visible,
        "マウスジェスチャ実行後の通知を表示する",
    );
}

pub(crate) fn page_right_drag_modes(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let settings = &mut state.settings.ring_shortcuts;

    ui.label(egui::RichText::new("マウス右ドラッグ").strong());
    ui.small("右ドラッグの用途を画面ごとに選びます。画像と動画では、移動しない短い右クリックの動作も個別に選べます。");
    egui::Grid::new("right_drag_mode_grid")
        .num_columns(3)
        .spacing([10.0, 6.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label(egui::RichText::new("対象").strong());
            ui.label(egui::RichText::new("右ドラッグ").strong());
            ui.label(egui::RichText::new("右クリック短押し").strong());
            ui.end_row();
            for &context in RightDragContext::all() {
                ui.label(super::drag_context_label(context));
                right_drag_mode_combo(ui, settings, context);
                match context {
                    RightDragContext::ImageFullscreen | RightDragContext::VideoFullscreen => {
                        viewer_short_right_click_combo(ui, settings, context);
                    }
                    RightDragContext::Grid => {
                        ui.label("右クリックメニュー (固定)");
                    }
                    RightDragContext::EditMode => {
                        ui.label(if settings.edit_secondary_click_allowed() {
                            "編集の操作に使う (多角形の確定など)"
                        } else {
                            "消しゴム・隠蔽加工では使わない (多角形は始点のクリックか Enter で確定)"
                        });
                    }
                }
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    let grid_right_drag_enabled = matches!(
        settings.right_drag_mode(RightDragContext::Grid),
        RightDragMode::RingShortcut | RightDragMode::MouseGesture
    );
    ui.add_enabled_ui(grid_right_drag_enabled, |ui| {
        ui.checkbox(
            &mut settings.select_grid_item_on_right_drag_start,
            "ファイル上で右ドラッグを始めたとき、そのファイルを選択",
        );
    });
    ui.small("一覧の空き位置から右ドラッグを始めた場合は、現在の選択を維持します。");
    ui.small("画像または動画で「何もしない」と右ドラッグの「未使用」を組み合わせると、短い右クリックには反応しません。長押しメニューは維持されます。");
}

/// 設定タブの「ゲームパッド」。**割り当てではなく、デバイスを読むかどうか**を持つ。
/// 割り当ての編集はトップレベルの「ゲームパッド」タブ
pub(crate) fn page_gamepad_device(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.small("ゲームパッドからの操作を受け付けるかどうかを切り替えます。割り当ては「入力から決める」で編集できます。");
    ui.add_space(8.0);
    ui.checkbox(
        &mut state.settings.gamepad_enabled,
        "ゲームパッドの操作を受け付ける",
    );
    ui.add_space(4.0);
    if state.settings.gamepad_enabled {
        ui.small("オフにすると、接続されていてもボタン・スティックの操作を一切受け付けません。誤って触れてしまう場合に使ってください。");
        ui.small("マウスジェスチャとリングショートカットのマウス操作は、この設定の対象外です。");
    } else {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "現在ゲームパッドは無効です。接続していても操作を受け付けません。",
        );
    }
}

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

pub(crate) fn page_mouse_buttons(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.label(egui::RichText::new("閲覧中の左クリック").strong());
    ui.radio_value(
        &mut state.settings.fullscreen_primary_click,
        crate::settings::FullscreenPrimaryClickMode::PageTurn,
        "クリックでページを送る (既定)",
    );
    ui.radio_value(
        &mut state.settings.fullscreen_primary_click,
        crate::settings::FullscreenPrimaryClickMode::DoubleClickClose,
        "クリックでは送らず、ダブルクリックで閉じる",
    );
    ui.small("画像の閲覧中のマウスの左クリックに適用します。動画・音楽・編集中・360 度表示のクリックと、タッチのタップは変わりません。拡大・移動・回転した表示では、ダブルクリックでまず表示を戻します。動画・音楽のクリックは 環境設定 → 動画 で変えられます。");
    draw_video_normal_wheel_action_settings(ui, &mut state.settings);
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum OperationOverviewTarget {
    Key(KeyAction),
    Ring {
        context: RingShortcutContext,
        action: RingActionId,
    },
}

pub(crate) fn assignments_have_values(groups: &[(&str, Vec<String>)]) -> bool {
    groups.iter().any(|(_, values)| !values.is_empty())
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

pub(crate) fn assignment_text_width(ui: &egui::Ui, text: impl Into<egui::WidgetText>) -> f32 {
    text.into()
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
        .size()
        .x
}

pub(crate) fn assignment_values_width(ui: &egui::Ui, values: &[String]) -> f32 {
    values
        .iter()
        .map(|value| assignment_text_width(ui, egui::RichText::new(value).monospace()))
        .fold(0.0_f32, f32::max)
}

pub(crate) fn assignment_summary_width(ui: &egui::Ui, groups: &[(&str, Vec<String>)]) -> f32 {
    groups
        .iter()
        .filter(|(_, values)| !values.is_empty())
        .map(|(label, values)| {
            assignment_text_width(ui, format!("{label}:"))
                + ui.spacing().item_spacing.x
                + assignment_values_width(ui, values)
        })
        .fold(0.0_f32, f32::max)
}

pub(crate) fn assignment_summary(
    ui: &mut egui::Ui,
    groups: &[(&str, Vec<String>)],
    column_width: f32,
) {
    assignment_summary_with_measured_width(
        ui,
        groups,
        column_width.max(assignment_summary_width(ui, groups)),
    );
}

pub(crate) fn assignment_summary_with_measured_width(
    ui: &mut egui::Ui,
    groups: &[(&str, Vec<String>)],
    column_width: f32,
) {
    if !assignments_have_values(groups) {
        ui.label(egui::RichText::new("なし").weak());
        return;
    }

    ui.vertical(|ui| {
        ui.set_min_width(column_width);
        for (label, values) in groups {
            for value in values {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(format!("{label}:")).weak()).extend(),
                    );
                    ui.add(egui::Label::new(egui::RichText::new(value).monospace()).extend());
                });
            }
        }
    });
}

pub(crate) fn draw_mouse_gesture_recorder_dialog(
    ctx: &egui::Context,
    state: &mut PreferencesState,
) {
    let Some(mut recorder) = state.operation_edit.recorder().cloned() else {
        return;
    };

    let mut open = true;
    let mut add_pattern = false;
    let mut close_requested = false;
    let title = if recorder.replace_index.is_some() {
        format!("ジェスチャを描き直す: {}", recorder.destination_label())
    } else {
        format!("ジェスチャを描く: {}", recorder.destination_label())
    };
    let modal = crate::ui_dialogs::modal_backdrop::ModalWindow::new(egui::Id::unique(
        "operation_gesture_recorder",
    ));
    modal.show_backdrop(ctx, egui::Id::unique("operation_gesture_recorder_backdrop"));
    modal.window(title).drag_area(egui::WindowDrag::Anywhere)
        .open(&mut open)
        .resizable(true)
        .movable(false)
        .collapsible(false)
        .default_size([460.0, 360.0])
        .min_width(420.0)
        .show(ctx, |ui| {
            ui.small(format!("下の枠内で右ボタンを押しながらマウスを動かして記録します。最大 {} 動作まで登録できます。",crate::ring_shortcut::MOUSE_GESTURE_MAX_STROKES));
            ui.add_space(8.0);

            let desired = egui::vec2(ui.available_width().max(320.0), 190.0);
            let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
            operation_customize::access(&response,"ジェスチャを描く領域");
            ui.painter()
                .rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
            ui.painter().rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "右ドラッグで記録",
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().weak_text_color(),
            );

            let secondary_down =
                ui.input(|i| i.pointer.button_down(egui::PointerButton::Secondary));
            let pointer_pos = ui.input(|i| i.pointer.interact_pos());
            if secondary_down
                && response.hovered()
                && !recorder.recording
                && let Some(pos) = pointer_pos
            {
                recorder.recording = true;
                recorder.pattern.clear();
                recorder.points.clear();
                recorder.points.push(pos);
                recorder.error = None;
            }
            if recorder.recording {
                if secondary_down {
                    if let Some(pos) = pointer_pos {
                        update_mouse_gesture_recording(&mut recorder, pos);
                    }
                    ctx.request_repaint();
                } else {
                    recorder.recording = false;
                    if recorder.pattern.is_empty() {
                        recorder.error = Some("ジェスチャが短すぎます。もう一度右ドラッグしてください。".to_owned());
                    }
                }
            }

            if recorder.points.len() >= 2 {
                for pair in recorder.points.windows(2) {
                    ui.painter().line_segment(
                        [pair[0], pair[1]],
                        egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                    );
                }
            }

            ui.add_space(8.0);
            let pattern_label = if recorder.pattern.is_empty() {
                "未記録".to_owned()
            } else {
                format_mouse_gesture_pattern(&recorder.pattern)
            };
            ui.horizontal(|ui| {
                ui.label("記録:");
                ui.monospace(pattern_label);
            });
            let duplicate = recording_duplicate_label(&state.settings.ring_shortcuts, &recorder)
                .map(|s| format!("同じジェスチャが既にあります: {s}"));
            let error = [recorder.error.as_deref(), duplicate.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" / ");
            let shadowed = recording_will_be_shadowed(&state.settings.ring_shortcuts, &recorder);
            let line_height=ui.text_style_height(&egui::TextStyle::Body).ceil();
            for (message, color) in [
                ((!error.is_empty()).then_some(error.as_str()), ui.visuals().error_fg_color),
                (shadowed.then_some("更新後は先の行が使われるため働きません"), ui.visuals().warn_fg_color),
            ] {
                let (rect,_) = ui.allocate_exact_size(egui::vec2(ui.available_width(),line_height),egui::Sense::hover());
                if let Some(text)=message.filter(|text|!text.is_empty()) {
                    {
                        let mut child=ui.new_child(egui::UiBuilder::new().max_rect(rect));
                        let ui=&mut child;
                        ui.set_min_size(rect.size());
                        let r=ui.add(egui::Label::new(egui::RichText::new(text).color(color)).truncate());
                        access(&r,text);r.on_hover_text(text);
                    }
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let action_label = if recorder.replace_index.is_some() {
                    "更新"
                } else {
                    "追加"
                };
                if ui
                    .add_enabled(!recorder.pattern.is_empty(), egui::Button::new(action_label))
                    .clicked()
                {
                    add_pattern = true;
                }
                if ui.button("やり直し").clicked() {
                    recorder.pattern.clear();
                    recorder.points.clear();
                    recorder.recording = false;
                    recorder.error = None;
                }
                if ui.button("閉じる").clicked() {
                    close_requested = true;
                }
            });
        });

    if add_pattern && !recorder.pattern.is_empty() {
        finish_recording(state, recorder);
        ctx.request_discard("gesture recording destination changed");
    } else if open && !close_requested {
        state.operation_edit.set_recorder(Some(recorder));
    } else {
        if state.operation_edit.proposal().is_none() {
            operation_customize::close_edit(state);
        }
    }
}

pub(crate) fn update_mouse_gesture_recording(
    recorder: &mut OperationMouseGestureRecorder,
    pos: egui::Pos2,
) {
    let Some(&last) = recorder.points.last() else {
        recorder.points.push(pos);
        return;
    };
    let delta = pos - last;
    let Some(direction) = mouse_gesture_direction_from_delta(delta) else {
        return;
    };
    if recorder.pattern.last().copied() != Some(direction) {
        if recorder.pattern.len() >= crate::ring_shortcut::MOUSE_GESTURE_MAX_STROKES {
            recorder.error = Some(format!(
                "最大 {} 動作までです",
                crate::ring_shortcut::MOUSE_GESTURE_MAX_STROKES
            ));
        } else {
            recorder.pattern.push(direction);
            recorder.error = None;
        }
    }
    recorder.points.push(pos);
}

#[cfg(test)]
pub(crate) fn mouse_gesture_duplicate_label(
    settings: &RingShortcutSettings,
    context: RightDragContext,
    pattern: &[MouseGestureDirection],
) -> Option<String> {
    if pattern.is_empty() {
        return None;
    }
    let profile = settings.mouse_gesture_profile(context);
    profile
        .bindings
        .iter()
        .find(|binding| binding.pattern == pattern)
        .map(|binding| {
            super::row_owner::label(
                &binding.action,
                crate::assigned_route::screen_for_context(context.gesture_action_context()),
            )
        })
}

pub(crate) fn key_assignment_context_filters() -> [Option<KeyContext>; 9] {
    [
        None,
        Some(KeyContext::Global),
        Some(KeyContext::Grid),
        Some(KeyContext::FsCommon),
        Some(KeyContext::FsPageOverview),
        Some(KeyContext::Rating),
        Some(KeyContext::FsImage),
        Some(KeyContext::FsVideo),
        Some(KeyContext::Erase),
    ]
}

pub(crate) fn close_assignment_editors(state: &mut PreferencesState) {
    operation_customize::close_edit(state);
}

pub(in crate::ui_dialogs::preferences) fn keyboard_chord_picker(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
) {
    ui.group(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("キーボード図").strong());
            ui.checkbox(&mut state.operation_keyboard_ctrl, "Ctrl");
            ui.checkbox(&mut state.operation_keyboard_shift, "Shift");
            ui.checkbox(&mut state.operation_keyboard_alt, "Alt");
            ui.small(if state.operation_edit.key_open() {
                "ホバーで割り当て状況を表示。選んだキーを編集中の欄への追加・置換に使います。"
            } else {
                "ホバーで割り当て状況を表示。クリックしたキーの割り当てを表示します。"
            });
        });
        ui.add_space(6.0);

        ui.vertical(|ui| {
            ui.small("メインキー");
            let rows = keyboard_picker_main_rows();
            draw_keyboard_picker_rows(ui, state, keymap, &rows);

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);

            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.small("ナビゲーション");
                    let rows = keyboard_picker_navigation_rows();
                    draw_keyboard_picker_rows(ui, state, keymap, &rows);
                });
                ui.add_space(18.0);
                ui.vertical(|ui| {
                    ui.small("テンキー");
                    let rows = keyboard_picker_numpad_rows();
                    draw_keyboard_picker_rows(ui, state, keymap, &rows);
                });
            });
        });
    });
}

pub(in crate::ui_dialogs::preferences) fn draw_keyboard_picker_rows(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
    rows: &[&'static [KeyboardPickerCell]],
) {
    for row in rows {
        ui.horizontal(|ui| {
            for &cell in *row {
                match cell {
                    KeyboardPickerCell::Key(key, label) => {
                        let chord = Chord::new(
                            state.operation_keyboard_ctrl,
                            state.operation_keyboard_shift,
                            state.operation_keyboard_alt,
                            key,
                        );
                        let label = label.unwrap_or_else(|| key.display_name());
                        let width = keyboard_picker_cell_width(label, key);
                        let response =
                            ui.add_sized([width, 24.0], egui::Button::new(label).small());
                        let clicked = response.clicked();
                        keyboard_picker_tooltip(response, || {
                            cached_keyboard_chord_tooltip(state, keymap, chord)
                        });
                        if clicked {
                            assign_keyboard_picker_chord(state, &keymap.keymap, chord);
                        }
                    }
                    KeyboardPickerCell::Disabled(label) => {
                        let width = keyboard_picker_label_width(label);
                        ui.add_enabled_ui(false, |ui| {
                            ui.add_sized([width, 24.0], egui::Button::new(label).small())
                        })
                        .inner
                        .on_hover_text("現在は割り当て対象外です。");
                    }
                    KeyboardPickerCell::KeyIndent(label) => {
                        // The substituted key's width plus the gap that would follow it. add_space
                        // only advances the cursor, and the key after it is treated as the row's
                        // first item, so it gets no leading item_spacing - which left A short of
                        // Q by exactly one gap when this was the width alone.
                        ui.add_space(
                            keyboard_picker_label_width(label) + ui.spacing().item_spacing.x,
                        );
                    }
                    KeyboardPickerCell::Spacer(width) => {
                        ui.add_space(width);
                    }
                }
            }
        });
    }
}

#[derive(Clone, Copy)]
pub(crate) enum KeyboardPickerCell {
    Key(KeyName, Option<&'static str>),
    Disabled(&'static str),
    /// Assignable key rows use this when the key occupying the same leading column is omitted.
    /// The renderer derives the indent from the same label-width table as a real key, so changing
    /// standard key widths cannot leave the rows out of alignment.
    KeyIndent(&'static str),
    Spacer(f32),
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
        KeyIndent("Tab"),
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
        KeyIndent("Tab"),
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
    use KeyboardPickerCell::{Disabled, Key, Spacer};
    const NAV_TOP: &[KeyboardPickerCell] = &[
        Disabled("Insert"),
        Key(KeyName::Home, None),
        Key(KeyName::PageUp, None),
        Spacer(48.0),
        Spacer(48.0),
        Key(KeyName::Up, None),
    ];
    const NAV_BOTTOM: &[KeyboardPickerCell] = &[
        Key(KeyName::Delete, None),
        Key(KeyName::End, None),
        Key(KeyName::PageDown, None),
        Spacer(48.0),
        Key(KeyName::Left, None),
        Key(KeyName::Down, None),
        Key(KeyName::Right, None),
    ];
    [NAV_TOP, NAV_BOTTOM]
}

pub(crate) fn keyboard_picker_numpad_rows() -> [&'static [KeyboardPickerCell]; 5] {
    use KeyboardPickerCell::{Disabled, Key, Spacer};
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
        Spacer(62.0),
    ];
    const NUMPAD_0: &[KeyboardPickerCell] = &[
        Key(KeyName::Numpad0, Some("Num0")),
        Key(KeyName::NumpadDecimal, Some("Num.")),
        Spacer(44.0),
        Spacer(62.0),
    ];
    [NUMPAD_TOP, NUMPAD_789, NUMPAD_456, NUMPAD_123, NUMPAD_0]
}

pub(crate) fn keyboard_picker_cell_width(label: &str, key: KeyName) -> f32 {
    match key {
        KeyName::Backspace => 76.0,
        KeyName::Enter => 68.0,
        KeyName::NumpadEnter => 62.0,
        KeyName::Space => 132.0,
        KeyName::PageUp | KeyName::PageDown => 62.0,
        _ => keyboard_picker_label_width(label),
    }
}

pub(crate) fn keyboard_picker_label_width(label: &str) -> f32 {
    match label {
        "Insert" | "Delete" | "PageUp" | "PageDown" | "NumLock" => 62.0,
        _ => 44.0,
    }
}

pub(crate) fn keyboard_picker_tooltip<T: Into<egui::WidgetText>>(
    response: egui::Response,
    text: impl FnOnce() -> T,
) -> egui::Response {
    // on_hover_text also supplies AccessKit descriptions, even before hover.
    if response.ctx.has_accesskit_node(response.id) {
        response.on_hover_text(text())
    } else {
        response.on_hover_ui(|ui| {
            // Match egui::Response::on_hover_text's width and Label exactly.
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.add(egui::Label::new(text()));
        })
    }
}

pub(crate) fn command_row_tooltip(response: egui::Response, text: &'static str) -> egui::Response {
    keyboard_picker_tooltip(response, || {
        #[cfg(test)]
        COMMAND_ROW_TOOLTIP_BUILDS.with(|count| count.set(count.get() + 1));
        text
    })
}

pub(crate) struct KeyboardTooltipCache {
    pub(in crate::ui_dialogs::preferences) keymap: Arc<CommandKeymapCache>,
    pub(crate) context: Option<KeyContext>,
    pub(crate) modifiers: [bool; 3],
    pub(crate) text: std::collections::HashMap<Chord, egui::WidgetText>,
}

pub(in crate::ui_dialogs::preferences) fn cached_keyboard_chord_tooltip(
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
    chord: Chord,
) -> egui::WidgetText {
    let modifiers = [
        state.operation_keyboard_ctrl,
        state.operation_keyboard_shift,
        state.operation_keyboard_alt,
    ];
    let context = state.operation_assignment_keyboard_context;
    if state.keyboard_tooltip_cache.as_ref().is_none_or(|cache| {
        !Arc::ptr_eq(&cache.keymap, keymap)
            || cache.context != context
            || cache.modifiers != modifiers
    }) {
        state.keyboard_tooltip_cache = Some(KeyboardTooltipCache {
            keymap: Arc::clone(keymap),
            context,
            modifiers,
            text: Default::default(),
        });
    }
    state
        .keyboard_tooltip_cache
        .as_mut()
        .unwrap()
        .text
        .entry(chord)
        .or_insert_with(|| {
            // Arc-backed RichText lets AccessKit and hover share the same text.
            // Match WidgetText::Text's default Label format, including its deferred
            // placeholder color rather than capturing a local style color here.
            egui::RichText::new(keyboard_chord_tooltip(&keymap.keymap, chord, context))
                .color(egui::Color32::PLACEHOLDER)
                .into()
        })
        .clone()
}

#[cfg(test)]
thread_local! {
    pub(crate) static KEYBOARD_TOOLTIP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static COMMAND_ROW_TOOLTIP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn keyboard_chord_tooltip(
    keymap: &Keymap,
    chord: Chord,
    context_filter: Option<crate::keymap::KeyContext>,
) -> String {
    #[cfg(test)]
    KEYBOARD_TOOLTIP_BUILDS.with(|count| count.set(count.get() + 1));
    let mut lines = vec![chord.display_name()];
    let mut matches = Vec::new();
    for &action in KeyAction::all()
        .iter()
        .filter(|action| action.is_user_facing())
    {
        if !operation_keyboard_context_filter_matches(context_filter, action.context()) {
            continue;
        }
        if keymap.effective_chords(action).contains(&chord) {
            matches.push(format!(
                "{} / {}",
                key_action_context_label(action),
                action.description()
            ));
        }
    }
    if matches.is_empty() {
        lines.push("割り当てなし".to_string());
    } else {
        lines.extend(matches);
    }
    lines.join("\n")
}

pub(crate) fn assign_keyboard_picker_chord(
    state: &mut PreferencesState,
    keymap: &Keymap,
    chord: Chord,
) {
    let _ = keymap;
    if state.operation_edit.key_open() {
        state.key_edit_mut().source = Some(chord);
        state.key_edit_mut().capture = None;
    } else {
        operation_customize::close_edit(state);
        operation_customize::edit::set_candidate_key(state, chord.display_name());
    }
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
            operation_keyboard_context_filter_matches(context_filter, action.context())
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

pub(crate) fn raw_overridden_actions(
    settings: &crate::keymap::KeymapSettings,
) -> HashSet<KeyAction> {
    // Match override_chord_labels(...).is_some(), including invalid/empty chords
    // and aliases/duplicates, rather than the parsed effective Keymap overrides.
    settings
        .overrides
        .iter()
        .filter_map(|binding| KeyAction::parse_ini_name(&binding.action))
        .collect()
}

pub(crate) fn command_editor_for_action(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Keymap,
    conflicts: &[BindingConflict],
    action: KeyAction,
) {
    ui.label(egui::RichText::new("割り当て編集").strong());
    ensure_command_editor_loaded(state, keymap, action);
    let title = row_owner::key_label(action);
    ui.label(egui::RichText::new(&title).strong());
    if title != action.description() {
        ui.label(action.description());
    }
    ui.small(format!(
        "{} / {}",
        key_action_context_label(action),
        key_trigger_label(action.trigger())
    ));

    let effective_labels = keymap.chord_labels(action);
    ui.small("現在有効なキー:");
    assignment_summary(ui, &[("キー", effective_labels)], 0.0);

    let assignment_state = match state.settings.keymap.override_chord_labels(action) {
        Some(labels) if labels.is_empty() => "状態: キー割り当て解除を保存済み",
        Some(_) => "状態: 上書き設定を使用中",
        None => "状態: 既定キーを使用中",
    };
    ui.small(assignment_state);
    if let Some(source_chord) = state.key_edit().source {
        ui.small(format!(
            "選択中のキー: {}。空欄に追加するか、任意の行をこのキーに置換できます。",
            source_chord.display_name()
        ));
    }

    ui.add_space(8.0);
    command_editor_fields(ui, state, keymap, conflicts, action);
    command_editor_buttons(ui, state, action);
    if state.operation_edit.key_action() == Some(action) {
        command_editor_conflicts(ui, state, conflicts, action);
    }
}

pub(crate) fn command_editor_fields(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Keymap,
    conflicts: &[BindingConflict],
    action: KeyAction,
) {
    ensure_command_editor_loaded(state, keymap, action);
    if state.operation_edit.key_action() != Some(action) {
        return;
    }
    let focus = state.key_edit_mut().error_focus.take();
    let modifier_hold = action.trigger() == KeyTrigger::ModifierHold;
    if modifier_hold {
        modifier_hold_command_editor(ui, state);
    } else {
        let preview_conflicts = preview_command_editor_conflicts(state, action, conflicts);
        let mut messages = Vec::new();
        for idx in 0..state.key_edit().inputs.len() {
            ui.horizontal(|ui| {
                let key_label = ui.add_sized(
                    [48.0, ui.spacing().interact_size.y],
                    egui::Label::new(format!("キー {}", idx + 1)),
                );
                {
                    let field_id = ui.make_persistent_id(("command_chord", action.ini_name(), idx));
                    let input = &mut state.key_edit_mut().inputs[idx];
                    let response = crate::ime_focus::add_singleline(ui, input, None, |edit| edit.id(field_id).desired_width(command_chord_input_width()).hint_text(if idx == 0 {
                            "例: Ctrl+F / F13 / none"
                        } else {
                            ""
                        }))
                    .labelled_by(key_label.id);
                    if response.changed() { state.operation_view.peer_notice = None; }
                    if focus == Some(idx) {
                        crate::ime_focus::request_singleline_focus(&response);
                        response.scroll_to_me(Some(egui::Align::Center));
                    }
                    if response.has_focus() { state.key_edit_mut().capture = None; }
                }
                let capture_active = state.key_edit().capture == Some(idx);
                let capture_label = if capture_active {
                    "入力待ち..."
                } else {
                    "押して入力"
                };
                // Both states use the same font and horizontal padding as a small button.
                let padding: egui::Margin = ui.spacing().button_padding.into();
                let capture_width = ["押して入力", "入力待ち..."]
                    .into_iter()
                    .map(|text| {
                        egui::WidgetText::from(text)
                            .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
                            .size().x
                    })
                    .fold(0.0_f32, f32::max)
                    + if ui.visuals().button_frame { padding.sum().x } else { 0.0 };
                if ui
                    .add(egui::Button::new(capture_label).small().min_size(egui::vec2(capture_width, 0.0)))
                    .on_hover_text("次に押したキーをこの欄へ入れます。Esc でキャンセルします")
                    .clicked()
                {
                    if let Some(id)=ui.ctx().memory(|m| m.focused()) { ui.ctx().memory_mut(|m| m.surrender_focus(id)); }
                    state.key_edit_mut().capture = Some(idx);
                    state.command_edit_error = None;
                    state.command_edit_notice = None;
                }
                let remove=ui
                    .add(egui::Button::new("解除").small())
                    .on_hover_text("この行のキー割り当てだけを解除します");
                crate::ui_helpers::set_accessibility_label_with(&remove,||format!("{}のキー{}を外す",row_owner::key_label(action),idx+1));
                if remove.clicked() {
                    state.operation_view.peer_notice = None;
                    state.key_edit_mut().inputs[idx].clear();
                    if state.key_edit().capture == Some(idx) {
                        state.key_edit_mut().capture = None;
                    }
                    state.command_edit_error = None;
                    state.command_edit_notice =
                        Some(format!("キー {} の割り当てを解除しました。", idx + 1));
                }
                if let Some(source_chord) = state.key_edit().source {
                    let source_label = source_chord.display_name();
                    let already_this_row = command_input_matches_chord(
                        action,
                        state.key_edit().inputs[idx].as_str(),
                        source_chord,
                    );
                    if already_this_row {
                        ui.label(egui::RichText::new("選択中").weak());
                    } else if ui
                        .add(egui::Button::new("このキーに置換").small())
                        .on_hover_text(format!(
                            "キー {} を {} に置き換えます",
                            idx + 1,
                            source_label
                        ))
                        .clicked()
                    {
                        state.operation_view.peer_notice = None;
                        state.key_edit_mut().inputs[idx] = source_label;
                        state.key_edit_mut().capture = None;
                        state.command_edit_error = None;
                        state.command_edit_notice = Some(format!(
                            "キー {} を {} に置き換えました。「キーの変更を適用」で下書きに反映します。",
                            idx + 1,
                            state.key_edit().inputs[idx]
                        ));
                    }
                }
                if let Err(reason)=parse_chord_for_action(action,state.key_edit().inputs[idx].trim()) {
                    let message=key_input_error_message(&reason).to_owned();
                    ui.add(egui::Label::new(egui::RichText::new(&message).color(ui.visuals().error_fg_color)).truncate()).on_hover_text(message);
                }
            });
            if let Some((label, conflict)) = command_slot_message(
                &preview_conflicts,
                action,
                state.key_edit().inputs[idx].as_str(),
            ) {
                messages.push((label, conflict));
            }
        }
        for (label, conflict) in messages {
            ui.horizontal(|ui| {
                    ui.add_space(56.0);
                    if conflict {
                    ui.colored_label(ui.visuals().warn_fg_color, label)
                        .on_hover_text("このキーを同時に使う可能性がある操作があります。必要に応じて片方を変更するか解除してください。");
                    } else { ui.label(label); }
                });
        }
        ui.small("空欄または none の行は保存時に割り当てから外れます。すべて空欄にすると、この操作のキー割り当ては解除されます。");
    }
}

pub(crate) fn command_editor_buttons(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    action: KeyAction,
) {
    ui.horizontal(|ui| {
        if ui.button("キーの変更を適用").clicked() {
            apply_command_editor(state, action);
            if state.command_edit_error.is_none() {
                close_assignment_editors(state);
            }
        }
        if ui.button("既定に戻す").clicked() {
            let defaults = Keymap::from_settings(&Default::default()).effective_chords(action);
            if let Err(error) =
                super::model::write_keys(&mut state.settings.keymap, action, defaults)
            {
                state.command_edit_error = Some(error);
                return;
            }
            state.settings.keymap.remove_override(action);
            operation_customize::close_edit(state);
            state.command_edit_error = None;
            close_assignment_editors(state);
        }
        if ui.button("変更せずに閉じる").clicked() {
            close_assignment_editors(state);
        }
        if let Some((message, color)) = state
            .command_edit_error
            .as_deref()
            .map(|s| (s, ui.visuals().error_fg_color))
            .or_else(|| {
                state
                    .command_edit_notice
                    .as_deref()
                    .map(|s| (s, ui.visuals().text_color()))
            })
        {
            let r = ui.add(egui::Label::new(egui::RichText::new(message).color(color)).truncate());
            access(&r, message);
            r.on_hover_text(message);
        }
    });
}

pub(crate) fn command_editor_conflicts(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    conflicts: &[BindingConflict],
    action: KeyAction,
) {
    if state.operation_edit.key_action() != Some(action) {
        return;
    }
    let preview = preview_command_editor_conflicts(state, action, conflicts);
    let conflicts = preview.as_slice();
    let related: Vec<BindingConflict> = conflicts
        .iter()
        .copied()
        .filter(|conflict| conflict.action == action || conflict.other_action == Some(action))
        .collect();
    if !related.is_empty() {
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("このコマンドの競合")
                .strong()
                .color(ui.visuals().warn_fg_color),
        );
        for conflict in related {
            ui.horizontal(|ui| {
                ui.monospace(format!("{}:", conflict.chord.display_name()));
                ui.label(format!("{} —", binding_conflict_kind_label(conflict.kind)))
                    .on_hover_text(binding_conflict_kind_help(conflict.kind));
                let other = if conflict.action == action {
                    conflict.other_action
                } else {
                    Some(conflict.action)
                };
                if let Some(other) = other {
                    if ui
                        .button(contextual_key_action_label(other))
                        .on_hover_text(other.description())
                        .clicked()
                    {
                        select_command_action(state, other);
                    }
                } else if let Some(kind) = conflict.reserved_kind {
                    ui.label(kind.label());
                }
            });
            if state.operation_edit.key_action() != Some(action) {
                return;
            }
        }
    }
    if let Some(preview) = &state.operation_view.cache.preview {
        if let Some(message) =
            super::key_status::action_overlap_message(&preview.messages, &preview.keymap, action)
        {
            ui.label(message);
        }
    }
}

pub(crate) fn command_chord_input_width() -> f32 {
    300.0
}

pub(crate) fn command_input_matches_chord(action: KeyAction, input: &str, chord: Chord) -> bool {
    parse_chord_for_action(action, input.trim())
        .ok()
        .flatten()
        .is_some_and(|parsed| parsed == chord)
}

pub(crate) fn preview_command_editor_conflicts(
    state: &mut PreferencesState,
    action: KeyAction,
    fallback: &[BindingConflict],
) -> Arc<Vec<BindingConflict>> {
    let revision = state.operation_revision();
    let inputs = state.key_edit().inputs.clone();
    if let Some(p) = &state.operation_view.cache.preview {
        if p.revision == revision && p.action == action && p.inputs == inputs {
            return Arc::clone(&p.conflicts);
        }
    }
    state.operation_view.cache.rebuilds[3] += 1;
    let (keymap, conflicts, messages) = match parse_command_chord_inputs_for_editor(action, &inputs)
    {
        Ok(chords) => {
            let mut settings = state.settings.keymap.clone();
            if chords.is_empty() {
                settings.disable_action(action);
            } else {
                settings.set_override_chords(action, chords);
            }
            let keymap = Keymap::for_assignment_preview(&settings);
            let conflicts = keymap.presented_binding_conflicts();
            let messages = super::overlap_messages(&keymap, &conflicts);
            (keymap, Arc::new(conflicts), messages)
        }
        Err(_) => {
            let saved = state.command_keymap();
            (
                saved.keymap.clone(),
                Arc::new(fallback.to_vec()),
                saved.overlap_messages.clone(),
            )
        }
    };
    let result = Arc::clone(&conflicts);
    state.operation_view.cache.preview = Some(Arc::new(super::cache::KeyPreview {
        revision,
        action,
        inputs,
        keymap,
        conflicts,
        messages,
    }));
    result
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
pub(crate) fn command_slot_conflict_label(
    conflicts: &[BindingConflict],
    action: KeyAction,
    input: &str,
) -> Option<String> {
    command_slot_message(conflicts, action, input).map(|(label, _)| label)
}

pub(crate) fn modifier_hold_command_editor(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.label("長押しに使う修飾キー:");
    ui.horizontal_wrapped(|ui| {
        for &kind in ModKind::all() {
            let label = kind.display_name();
            let selected = modifier_hold_editor_choice(&state.key_edit().inputs) == Some(kind);
            if ui.selectable_label(selected, label).clicked() {
                set_single_command_chord_input(state, kind.settings_name());
            }
        }
        let disabled = modifier_hold_editor_choice(&state.key_edit().inputs).is_none();
        if ui.selectable_label(disabled, "割り当て解除").clicked() {
            state.operation_view.peer_notice = None;
            state.key_edit_mut().inputs = std::array::from_fn(|_| String::new());
            state.key_edit_mut().capture = None;
            state.command_edit_error = None;
        }
    });
    ui.small("左右不問または右側限定の修飾キー、もしくは割り当て解除を選んでから「キーの変更を適用」を押します。");
}

pub(crate) fn modifier_hold_editor_choice(inputs: &[String; 3]) -> Option<ModKind> {
    let mut labels = inputs.iter().map(|s| s.trim()).filter(|s| !s.is_empty());
    let first = labels.next()?;
    if labels.next().is_some() || first.eq_ignore_ascii_case("none") {
        return None;
    }
    ModKind::parse(first)
}

pub(crate) fn set_single_command_chord_input(state: &mut PreferencesState, label: &str) {
    state.key_edit_mut().inputs = std::array::from_fn(|idx| {
        if idx == 0 {
            label.to_string()
        } else {
            String::new()
        }
    });
    state.key_edit_mut().capture = None;
    state.operation_view.peer_notice = None;
    state.command_edit_error = None;
}

pub(crate) fn select_command_action(state: &mut PreferencesState, action: KeyAction) {
    if !operation_customize::finish_key_edit(state) {
        return;
    }
    if state.operation_tab == OperationCustomizeTab::Commands {
        let target = OperationOverviewTarget::Key(action);
        super::by_operation::select_targets(state, &target);
        state.operation_view.selected = Some(target);
    }
    operation_customize::open_key_edit(state, action);
}

pub(crate) fn ensure_command_editor_loaded(
    state: &mut PreferencesState,
    keymap: &Keymap,
    action: KeyAction,
) {
    let labels = state
        .settings
        .keymap
        .override_chord_labels(action)
        .unwrap_or_else(|| keymap.chord_labels(action));
    let original: [String; 3] = std::array::from_fn(|i| labels.get(i).cloned().unwrap_or_default());
    if state.operation_edit.key_action() != Some(action)
        || state.key_edit().original_inputs != original
    {
        operation_customize::open_key_edit(state, action);
        if state.operation_edit.key_action() != Some(action) {
            return;
        }
        state.key_edit_mut().inputs = original.clone();
        state.key_edit_mut().original_inputs = original;
    }
}

pub(crate) fn apply_command_editor(state: &mut PreferencesState, _action: KeyAction) {
    operation_customize::finish_key_edit(state);
}

pub(crate) fn parse_command_chord_inputs_for_editor(
    action: KeyAction,
    inputs: &[String; 3],
) -> Result<Vec<Chord>, String> {
    parse_command_chord_inputs_indexed(action, inputs)
        .map_err(|(slot, error)| format!("{}: {error}", inputs[slot].trim()))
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

pub(super) fn parse_command_chord_inputs_indexed(
    action: KeyAction,
    inputs: &[String; 3],
) -> Result<Vec<Chord>, (usize, String)> {
    let mut deduped = Vec::new();
    for (slot, input) in inputs.iter().enumerate() {
        let input = input.trim();
        match parse_chord_for_action(action, input) {
            Ok(Some(chord)) => {
                if !deduped.contains(&chord) {
                    deduped.push(chord);
                }
            }
            Ok(None) => {}
            Err(error) => return Err((slot, key_input_error_message(&error).to_owned())),
        }
    }
    Ok(deduped.into_iter().take(3).collect())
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

pub(crate) fn key_trigger_label(trigger: KeyTrigger) -> &'static str {
    match trigger {
        KeyTrigger::Press => "押下",
        KeyTrigger::ModifierHold => "修飾キー長押し",
        KeyTrigger::KeyHold => "キー長押し",
    }
}

pub(crate) fn right_drag_mode_combo(
    ui: &mut egui::Ui,
    settings: &mut RingShortcutSettings,
    context: RightDragContext,
) {
    let mut mode = settings.right_drag_mode(context);
    if context.ring_context().is_none() && mode == RightDragMode::RingShortcut {
        mode = RightDragMode::Disabled;
    }
    let displayed_mode = mode.clone();
    let response = egui::ComboBox::from_id_salt(("right_drag_mode", context))
        .width(220.0)
        .selected_text(mode.label())
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut mode,
                RightDragMode::Disabled,
                RightDragMode::Disabled.label(),
            );
            if context.ring_context().is_some() {
                ui.selectable_value(
                    &mut mode,
                    RightDragMode::RingShortcut,
                    RightDragMode::RingShortcut.label(),
                );
            } else {
                ui.add_enabled(false, egui::Label::new(RightDragMode::RingShortcut.label()))
                    .on_hover_text(
                        "編集画面のリング割り当ては未対応です。ジェスチャを使ってください。",
                    );
            }
            ui.selectable_value(
                &mut mode,
                RightDragMode::MouseGesture,
                RightDragMode::MouseGesture.label(),
            );
        })
        .response;
    crate::ui_helpers::set_accessibility_label_with(&response, || {
        format!("{} / 右ドラッグ", super::drag_context_label(context))
    });
    if mode != displayed_mode {
        settings.set_right_drag_mode(context, mode);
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

pub(crate) fn gamepad_layout_preview(ui: &mut egui::Ui, context: RingShortcutContext) {
    ui.group(|ui| {
        align_wrapping_content(ui);
        ui.label(egui::RichText::new("ゲームパッド固定ボタン").strong());
        ui.small("固定ボタンは既定動作で使い、下の X+方向リングだけ編集できます。");
        ui.add_space(4.0);
        gamepad_layout_contents(ui, context);
    });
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

fn recording_duplicate_label(
    settings: &RingShortcutSettings,
    recorder: &OperationMouseGestureRecorder,
) -> Option<String> {
    use operation_customize::GestureDestination;
    let destinations: Vec<_> = match &recorder.destination {
        GestureDestination::Assign { targets, .. } => targets.clone(),
        GestureDestination::Screen(s) => vec![*s],
        GestureDestination::Grouped => super::model::PRIMARY.to_vec(),
        GestureDestination::Legacy(context) => {
            let screen =
                crate::assigned_route::screen_for_context(context.gesture_action_context());
            return settings
                .mouse_gesture_profile(*context)
                .bindings
                .iter()
                .enumerate()
                .find(|(i, b)| Some(*i) != recorder.replace_index && b.pattern == recorder.pattern)
                .map(|(_, b)| {
                    format!(
                        "{}: {}",
                        recorder.destination_label(),
                        super::row_owner::label(&b.action, screen)
                    )
                });
        }
    };
    let duplicates: Vec<_> = destinations
        .into_iter()
        .filter_map(|screen| {
            operation_customize::model::gesture_rows(settings, screen)
                .iter()
                .enumerate()
                .find(|(i, b)| Some(*i) != recorder.replace_index && b.pattern == recorder.pattern)
                .map(|(_, b)| {
                    format!(
                        "{}: {}",
                        screen.label(),
                        super::row_owner::label(&b.action, screen)
                    )
                })
        })
        .collect();
    (!duplicates.is_empty()).then(|| duplicates.join(" / "))
}

pub(crate) fn finish_recording(
    state: &mut PreferencesState,
    recorder: OperationMouseGestureRecorder,
) {
    use operation_customize::{GestureDestination, model::Input};
    if let GestureDestination::Assign { targets, action } = &recorder.destination {
        operation_customize::propose(
            state,
            Input::Gesture(recorder.pattern.clone()),
            action.clone(),
            targets,
            false,
        );
        return;
    }
    let selection = match &recorder.destination {
        GestureDestination::Legacy(RightDragContext::EditMode) => {
            (Input::EditCommon(recorder.pattern.clone()), None)
        }
        GestureDestination::Legacy(context) => (
            Input::Gesture(recorder.pattern.clone()),
            Some(crate::assigned_route::screen_for_context(
                context.gesture_action_context(),
            )),
        ),
        GestureDestination::Screen(screen) => {
            (Input::Gesture(recorder.pattern.clone()), Some(*screen))
        }
        GestureDestination::Grouped | GestureDestination::Assign { .. } => {
            (Input::Gesture(recorder.pattern.clone()), None)
        }
    };
    if let Some(index) = recorder.replace_index {
        let (rows, key) = match &recorder.destination {
            GestureDestination::Legacy(context) => (
                &mut state
                    .settings
                    .ring_shortcuts
                    .mouse_gesture_profile_mut(*context)
                    .bindings,
                format!("legacy:{context:?}"),
            ),
            GestureDestination::Screen(screen) => {
                let Some(fields) = state.settings.ring_shortcuts.screens.get_mut(screen.name())
                else {
                    operation_customize::close_edit(state);
                    return;
                };
                (&mut fields.gestures, screen.name().to_owned())
            }
            GestureDestination::Grouped | GestureDestination::Assign { .. } => {
                operation_customize::close_edit(state);
                return;
            }
        };
        let Some(row) = rows.get(index) else {
            operation_customize::close_edit(state);
            return;
        };
        if row.action == RingActionId::None {
            operation_customize::close_edit(state);
            return;
        }
        rows[index].pattern = recorder.pattern.clone();
        let binding = rows[index].clone();
        state.operation_view.cache.mutate_rows(
            &key,
            operation_customize::cache::RowMutation::Replace(index, binding),
        );
    }
    // New shapes exist only in input selection until an ordinary candidate is chosen.
    operation_customize::change_tab(state, OperationCustomizeTab::Input);
    operation_customize::edit::switch_candidate_target(state, selection.0, selection.1);
}

pub(crate) fn command_matches_query(action: KeyAction, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    [
        row_owner::key_label(action),
        action.description().into(),
        action.menu_search_alias().into(),
        key_action_detail_label(action).into(),
        key_action_context_label(action).into(),
        operation_keyboard_context_filter_label(Some(action.context())).into(),
    ]
    .iter()
    .any(|s| s.to_lowercase().contains(&query))
        || crate::ring_shortcut::ring_bindings_for_key_action(action)
            .iter()
            .any(|(context, ring)| {
                ring.label_for_context(*context)
                    .to_lowercase()
                    .contains(&query)
            })
}

fn recording_will_be_shadowed(
    settings: &RingShortcutSettings,
    recorder: &OperationMouseGestureRecorder,
) -> bool {
    let Some(index) = recorder.replace_index else {
        return false;
    };
    let rows = match &recorder.destination {
        operation_customize::GestureDestination::Legacy(c) => {
            settings.mouse_gesture_profile(*c).bindings.as_slice()
        }
        operation_customize::GestureDestination::Screen(s) => {
            operation_customize::model::gesture_rows(settings, *s)
        }
        operation_customize::GestureDestination::Grouped
        | operation_customize::GestureDestination::Assign { .. } => return false,
    };
    rows.iter()
        .take(index)
        .any(|b| b.pattern == recorder.pattern)
}
