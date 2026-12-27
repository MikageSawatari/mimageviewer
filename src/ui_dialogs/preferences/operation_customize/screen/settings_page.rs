use super::*;
pub(crate) struct ResetDraft {
    pub after: Box<Settings>,
    pub rows: Vec<(String, String)>,
    pub changed: bool,
    pub keys_only: bool,
}
pub(super) fn reset(s: &Settings, keys_only: bool) -> ResetDraft {
    let mut after = s.clone();
    if keys_only {
        after.keymap.overrides.clear();
    } else {
        OperationCustomizeBundle::defaults()
            .with_preferences_owned_settings(s)
            .apply_to(&mut after);
    }
    let mut rows = vec![("操作".into(), "今 → 既定".into())];
    let defaults = Keymap::for_assignment_preview(&after.keymap);
    let current = Keymap::for_assignment_preview(&s.keymap);
    for entry in &s.keymap.overrides {
        let action = KeyAction::parse_ini_name(&entry.action);
        let readable = action.is_some_and(|action| {
            entry
                .chords
                .iter()
                .all(|text| crate::keymap::parse_chord_for_action(action, text).is_ok())
        });
        if let Some(action) = action {
            if readable && current.effective_chords(action) == defaults.effective_chords(action) {
                // No effective change: retain the inert saved spelling as well.
                after.keymap.overrides.push(entry.clone());
                continue;
            }
        }
        let label = action
            .map(controls::contextual_key_action_label)
            .unwrap_or_else(|| entry.action.clone());
        let new = action
            .map(|a| {
                defaults
                    .effective_chords(a)
                    .iter()
                    .map(|c| c.display_name())
                    .collect::<Vec<_>>()
                    .join("、")
            })
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "なし".into());
        let before = if entry.chords.is_empty()
            || (readable && action.is_some_and(|a| current.effective_chords(a).is_empty()))
        {
            "なし".into()
        } else {
            entry.chords.join("、")
        };
        rows.push((label, format!("{before} → {new}")));
    }
    // Migration metadata is reset with the bundle, but is not a visible key.
    let key_changes = rows.len() - 1;
    if !keys_only {
        let mut patterns = change::gesture_patterns(&s.ring_shortcuts, OPEN)
            .into_iter()
            .chain(change::gesture_patterns(&after.ring_shortcuts, OPEN))
            .collect::<Vec<_>>();
        patterns.sort_by(|a, b| compare_mouse_gesture_patterns(a, b));
        patterns.dedup();
        let inputs: Vec<_> = [
            MouseButtonSlot::Back,
            MouseButtonSlot::Forward,
            MouseButtonSlot::Middle,
        ]
        .into_iter()
        .map(change::Input::Button)
        .chain(
            RingDirection::all()
                .iter()
                .copied()
                .map(change::Input::Ring),
        )
        .chain(patterns.into_iter().map(change::Input::Gesture))
        .collect();
        let mut assignments = 0;
        for input in inputs {
            for d in Screen::all()
                .map(change::Destination::Screen)
                .chain(std::iter::once(change::Destination::EditCommon))
            {
                if change::saved_value(&s.ring_shortcuts, d, &input)
                    != change::saved_value(&after.ring_shortcuts, d, &input)
                {
                    assignments += 1;
                }
            }
        }
        let mut before = serde_json::to_value(OperationCustomizeBundle::from_settings(s))
            .expect("serializable bundle");
        let mut next = serde_json::to_value(OperationCustomizeBundle::from_settings(&after))
            .expect("serializable bundle");
        for v in [&mut before, &mut next] {
            if let Some(obj) = v.as_object_mut() {
                for field in [
                    "exported_at",
                    "keymap",
                    "menu_layout",
                    "context_menu_layout",
                ] {
                    obj.remove(field);
                }
                if let Some(r) = obj
                    .get_mut("ring_shortcuts")
                    .and_then(|v| v.as_object_mut())
                {
                    r.retain(|k, _| {
                        !(k.starts_with("mouse_buttons")
                            || k.starts_with("mouse_gestures_")
                            || ["grid", "image", "video", "screens"].contains(&k.as_str()))
                    });
                }
            }
        }
        rows = vec![
            ("戻す種類".into(), "変更する数".into()),
            ("キー".into(), key_changes.to_string()),
            ("入力の割り当て".into(), assignments.to_string()),
            ("動きの設定".into(), count(&before, &next).to_string()),
        ];
    }
    let changed = if keys_only {
        s.keymap != after.keymap
    } else {
        !same(s, &after)
    };
    ResetDraft {
        after: Box::new(after),
        rows,
        changed,
        keys_only,
    }
}
fn same(a: &Settings, b: &Settings) -> bool {
    a.keymap == b.keymap
        && change::assignments_equal(&a.ring_shortcuts, &b.ring_shortcuts)
        && a.gamepad_enabled == b.gamepad_enabled
        && a.fullscreen_primary_click == b.fullscreen_primary_click
}
fn count(a: &serde_json::Value, b: &serde_json::Value) -> usize {
    if a == b {
        return 0;
    }
    if let (Some(a), Some(b)) = (a.as_object(), b.as_object()) {
        let mut keys = a.keys().chain(b.keys()).collect::<Vec<_>>();
        keys.sort();
        keys.dedup();
        keys.into_iter()
            .map(|k| {
                count(
                    a.get(k).unwrap_or(&serde_json::Value::Null),
                    b.get(k).unwrap_or(&serde_json::Value::Null),
                )
            })
            .sum()
    } else {
        1
    }
}
pub(super) fn commit(s: &mut Settings, state: &mut State, d: &ResetDraft) {
    *s = (*d.after).clone();
    state.changed();
}
#[derive(PartialEq)]
struct Behavior {
    modes: Vec<RightDragMode>,
    short: [ViewerShortRightClickAction; 2],
    flags: [bool; 5],
    left: crate::settings::FullscreenPrimaryClickMode,
    video: VideoNormalWheelSettings,
    seekbar: (bool, u32),
}
fn behavior(s: &Settings) -> Behavior {
    let r = &s.ring_shortcuts;
    Behavior {
        modes: RightDragContext::all()
            .iter()
            .map(|&c| r.right_drag_mode(c))
            .collect(),
        short: [
            r.short_right_click_image.clone(),
            r.short_right_click_video.clone(),
        ],
        flags: [
            r.select_grid_item_on_right_drag_start,
            r.mouse_ring_help_visible,
            r.mouse_gesture_help_visible,
            r.mouse_gesture_result_toast_visible,
            s.gamepad_enabled,
        ],
        left: s.fullscreen_primary_click,
        video: r.video_normal_wheel_settings(),
        seekbar: r.seekbar_wheel_settings(),
    }
}
pub(super) fn draw(ui: &mut egui::Ui, s: &mut Settings, state: &mut State) -> bool {
    let height = ui.available_height();
    let mut share = false;
    scroll(ui, "operation_settings", height, |ui| {
        ui.set_max_width(900.0);
        let before = behavior(s);
        ui.add_space(8.0);
        ui.heading("右ドラッグと右クリック");
        let mut modes = RightDragContext::all()
            .iter()
            .map(|&c| (c, s.ring_shortcuts.right_drag_mode(c)))
            .collect::<Vec<_>>();
        input_windows::right_drag_table(ui, &mut modes, Some(&mut s.ring_shortcuts));
        for (c, m) in modes {
            s.ring_shortcuts.set_right_drag_mode(c, m);
        }
        let enabled =
            s.ring_shortcuts.right_drag_mode(RightDragContext::Grid) != RightDragMode::Disabled;
        ui.add_enabled(
            enabled,
            egui::Checkbox::new(
                &mut s.ring_shortcuts.select_grid_item_on_right_drag_start,
                "一覧: リングやジェスチャの操作を、右ドラッグを始めた所のファイルに行う",
            ),
        )
        .on_disabled_hover_text(GRID_DISABLED);
        grid_help(ui, enabled);
        section(ui, "右ドラッグ中と実行後の案内");
        ui.checkbox(
            &mut s.ring_shortcuts.mouse_ring_help_visible,
            "右ドラッグのリングショートカットガイドを表示する",
        );
        ui.checkbox(
            &mut s.ring_shortcuts.mouse_gesture_help_visible,
            "マウスジェスチャの登録一覧 / 入力中表示を表示する",
        );
        ui.checkbox(
            &mut s.ring_shortcuts.mouse_gesture_result_toast_visible,
            "マウスジェスチャ実行後の通知を表示する",
        );
        ui.weak("案内を消しても割り当てた操作は実行されます。");
        section(ui, "画像を見ている時の左クリック");
        mouse(ui, s);
        section(ui, "動画・音声のホイール");
        video_wheel(ui, s);
        section(ui, "ゲームパッド");
        ui.checkbox(&mut s.gamepad_enabled, "ゲームパッドの操作を受け付ける");
        ui.weak("無効の間は、つないでいてもゲームパッドの操作を受け付けません。割り当ては「入力から決める」で変えます。");
        if !s.gamepad_enabled {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "今は無効です。つないでいても操作を受け付けません。",
            );
        }
        if before != behavior(s) {
            state.changed();
        }
        section(ui, "既定に戻す");
        let labels = ["すべてのキーを戻す…", "操作の設定をすべて戻す…"];
        let button_width = labels
            .iter()
            .map(|text| button_size(ui, text).x)
            .fold(0.0, f32::max);
        for (keys, label, help) in [
            (true, labels[0], "操作ごとのキーを、すべて既定にします"),
            (
                false,
                labels[1],
                "キー・入力の割り当て・動きの設定を、すべて既定にします",
            ),
        ] {
            cache(s, state);
            let plan = state.cache.as_ref().unwrap().resets[usize::from(!keys)].clone();
            let enabled = plan.changed;
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new(label).min_size(egui::vec2(button_width, 0.0)),
                    )
                    .on_disabled_hover_text("既定のままです")
                    .clicked()
                {
                    state.small = SmallWindow::Confirm(Confirm::Reset(plan));
                }
                wrapped_label(
                    ui,
                    ui.available_width().floor(),
                    egui::RichText::new(if enabled {
                        help
                    } else {
                        "既定のままです"
                    })
                    .weak(),
                );
            });
        }
        section(ui, "共有ファイル");
        let dirty = state.dirty(s);
        if ui
            .add_enabled(!dirty, egui::Button::new("共有ファイルの読み書き・比較…"))
            .on_disabled_hover_text("変更を保存するか捨ててから開いてください")
            .clicked()
        {
            share = true;
        }
        if dirty {
            ui.weak("変更を保存するか捨ててから開いてください");
        }
    });
    share
}
fn mouse(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.radio_value(
        &mut settings.fullscreen_primary_click,
        crate::settings::FullscreenPrimaryClickMode::PageTurn,
        "クリックでページを送る (既定)",
    );
    ui.radio_value(
        &mut settings.fullscreen_primary_click,
        crate::settings::FullscreenPrimaryClickMode::DoubleClickClose,
        "クリックでは送らず、ダブルクリックで閉じる",
    );
    ui.weak("画像の閲覧中のマウスの左クリックに適用します。動画・音楽・編集中・360 度表示のクリックと、タッチのタップは変わりません。拡大・移動・回転した表示では、ダブルクリックでまず表示を戻します。動画・音楽のクリックは 環境設定 → 動画 で変えられます。");
}

fn video_wheel(ui: &mut egui::Ui, settings: &mut crate::settings::Settings) {
    let label = ui.label(egui::RichText::new("ふだんのホイール").strong());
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
        ui.weak("下へ回すと進み、上へ回すと戻ります。Shift や Ctrl を押したホイールは今までどおりです。");
    }
    ui.weak("端パネル、シークバー、シークストリップ、360度表示、拡大表示、タイル表示が使うホイールはこの割り当ての対象外です。");
    ui.add_space(8.0);
    let label = ui.label(egui::RichText::new("シークバーの上").strong());
    let reverse = &mut settings.ring_shortcuts.seekbar_wheel_reverse;
    let combo = egui::ComboBox::from_id_salt("seekbar_wheel_reverse")
        .selected_text(controls::SEEKBAR_WHEEL_DIRECTION_CHOICES[usize::from(!*reverse)].1)
        .show_ui(ui, |ui| {
            for (direction, label) in controls::SEEKBAR_WHEEL_DIRECTION_CHOICES {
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
    ui.weak("シークバーの上でホイールを回すと、マウスのカーソルが左右に動きます。クリックすると、その位置へ移ります。Shift を押すと 2 倍、Ctrl を押すと 1 ピクセルずつ動きます。");
    ui.weak("シークバーの上では、ホイールで前後のファイルへは移れません。");
}

const GRID_ENABLED: &str = "(オフのときは、選択中のファイルに行います)";
const GRID_DISABLED: &str = "一覧の右ドラッグが未使用の間は使えません";
fn grid_help(ui: &mut egui::Ui, enabled: bool) {
    let width = ui.available_width().floor();
    let height = [GRID_ENABLED, GRID_DISABLED]
        .iter()
        .map(|text| {
            egui::WidgetText::from(*text)
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Wrap),
                    width,
                    egui::TextStyle::Body,
                )
                .size()
                .y
                .ceil()
        })
        .fold(0.0, f32::max);
    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.weak(if enabled { GRID_ENABLED } else { GRID_DISABLED });
}
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);
    ui.heading(title);
}
pub(super) fn snapshot(scene: &str) -> snapshots::OperationScreenSnapshot {
    let mut settings = Settings::default();
    settings.gamepad_enabled = false;
    settings.keymap.set_override_chords(
        KeyAction::GridCopyPath,
        vec![Chord::key(crate::keymap::KeyName::F13)],
    );
    let mut state = State::new(&settings);
    state.tab = Tab::Settings;
    if scene.contains("reset_keys") {
        state.small =
            SmallWindow::Confirm(Confirm::Reset(std::sync::Arc::new(reset(&settings, true))));
    }
    if scene.contains("reset_all") {
        state.small =
            SmallWindow::Confirm(Confirm::Reset(std::sync::Arc::new(reset(&settings, false))));
    }
    snapshots::OperationScreenSnapshot { settings, state }
}
