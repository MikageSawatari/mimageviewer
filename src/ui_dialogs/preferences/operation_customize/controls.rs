use super::super::*;
use crate::context_menu_model::{
    ContextMenuItemId, ContextMenuLayoutSettings, ContextMenuParentId, ContextMenuPreviewItemState,
    ContextMenuPreviewScenario, ContextMenuSeparatorBefore, context_menu_layout_preview,
};
#[cfg(test)]
use crate::keymap::compact_operation_label_with_suffixes;
use crate::keymap::{
    BindingConflict, BindingConflictKind, Chord, KeyAction, KeyContext, KeyName, KeyTrigger,
    Keymap, MenuCommandId, MenuCommandOrderSettings, MenuLayoutSettings, ModKind,
    ReservedBindingKind, TopMenuId, compact_key_action_label, compact_operation_label,
    menu_command_can_be_hidden, menu_command_spec, menu_commands_for_parent,
    parse_chord_for_action, pin_settings_always_on_top_command,
};
use crate::ring_shortcut::ring_bindings_for_key_action;
use crate::ring_shortcut::{
    MouseGestureDirection, RightDragContext, RightDragMode, RingActionId, RingDirection,
    RingShortcutContext, RingShortcutSettings, ViewerShortRightClickAction,
    format_mouse_gesture_pattern, mouse_gesture_direction_from_delta,
};
use crate::settings::{
    self, AiFeatureMode, AppIconColor, ArchiveFileHandling, CachePolicy, FullscreenFitMode,
    FullscreenHorizontalCursorDirection, FullscreenJumpMode, FullscreenNScrollOrder,
    FullscreenPageStartPosition, FullscreenSeekDirection, FullscreenUpDownKeyAction,
    FullscreenWheelAction, FullscreenWheelZoomStep, GridItemDisplayKind, Parallelism,
    ReadingDirection, ReadingFlow, SortOrder, SpreadMode, StartupFolderMode, StartupWindowState,
    TextContrast, UI_FONT_VERTICAL_ADJUST_MAX, UI_FONT_VERTICAL_ADJUST_MIN, UiFontSelection,
    UiTheme,
};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashSet};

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
    ui.small("右ドラッグの用途を文脈ごとに選びます。画像と動画では、移動しない短い右クリックの動作も個別に選べます。");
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
                ui.label(context.label());
                right_drag_mode_combo(ui, settings, context);
                match context {
                    RightDragContext::ImageFullscreen | RightDragContext::VideoFullscreen => {
                        viewer_short_right_click_combo(ui, settings, context);
                    }
                    RightDragContext::Grid => {
                        ui.label("右クリックメニュー (固定)");
                    }
                    RightDragContext::EditMode => {
                        ui.label("編集操作を優先 (固定)");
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
    ui.small("グリッドの空き位置から右ドラッグを始めた場合は、現在の選択を維持します。");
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

pub(crate) fn draw_video_normal_wheel_action_settings(
    ui: &mut egui::Ui,
    settings: &mut crate::settings::Settings,
) {
    let label = ui.label(egui::RichText::new("動画・音声の通常ホイール").strong());
    let wheel_action = &mut settings.ring_shortcuts.video_normal_wheel_action;
    egui::ComboBox::from_id_salt("video_normal_wheel_action")
        .width(260.0)
        .selected_text(wheel_action.label())
        .show_ui(ui, |ui| {
            for candidate in crate::ring_shortcut::VideoNormalWheelActionId::available() {
                ui.selectable_value(wheel_action, *candidate, candidate.label());
            }
        })
        .response
        .labelled_by(label.id);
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
    ui.small("端パネル、シークストリップ、360度表示、拡大表示、タイル表示が使うホイールはこの割り当ての対象外です。");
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
    ui.small("画像の閲覧中のマウスの左クリックに適用します。動画・編集中・360 度表示のクリックと、タッチのタップは変わりません。拡大・移動・回転した表示では、ダブルクリックでまず表示を戻します。動画のクリックは 環境設定 → 動画 で変えられます。");
    draw_video_normal_wheel_action_settings(ui, &mut state.settings);
}

pub(crate) fn command_filter_controls(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    assignment_filter_hover: Option<&str>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label("検索:");
        ui.label("操作");
        let search =
            crate::ime_focus::add_singleline(ui, &mut state.command_filter, None, |edit| {
                edit.desired_width(220.0).hint_text("操作名 / 説明 / 場所")
            });
        crate::ui_helpers::set_accessibility_label_with(&search, || "操作を検索".into());
        ui.label("キー");
        ui.add(
            egui::TextEdit::singleline(&mut state.command_key_filter)
                .desired_width(140.0)
                .hint_text("例: F11 / Numpad9"),
        );
        if ui.button("クリア").clicked() {
            state.command_filter.clear();
            state.command_key_filter.clear();
        }
        if let Some(hover) = assignment_filter_hover {
            let mut assigned = state.command_assignment_filter == CommandAssignmentFilter::Assigned;
            if ui
                .checkbox(&mut assigned, "割り当てのある操作だけ")
                .on_hover_text(hover)
                .changed()
            {
                state.command_assignment_filter = if assigned {
                    CommandAssignmentFilter::Assigned
                } else {
                    CommandAssignmentFilter::All
                };
            }
        }
    });
}

/// A dialog owns these derived rows. Compare borrowed inputs before cloning a
/// new snapshot so pointer movement does not copy settings or rebuild labels.
#[cfg(test)]
pub(crate) struct CommandRowsCache {
    pub(crate) input: CommandRowsInput,
    pub(crate) rows: Arc<Vec<OperationOverviewRow>>,
    pub(crate) width: Option<CommandAssignmentWidth>,
}

#[cfg(test)]
pub(crate) struct CommandRowsInput {
    pub(crate) keymap: Arc<CommandKeymapCache>,
    pub(crate) raw_source: crate::keymap::KeymapSettings,
    pub(crate) ring: RingShortcutSettings,
    pub(crate) gamepad_enabled: bool,
    pub(crate) context: Option<KeyContext>,
    pub(crate) filter: String,
    pub(crate) key_filter: String,
    pub(crate) assignment_filter: CommandAssignmentFilter,
}

#[cfg(test)]
impl CommandRowsInput {
    pub(crate) fn matches(
        &self,
        state: &PreferencesState,
        keymap: &Arc<CommandKeymapCache>,
    ) -> bool {
        Arc::ptr_eq(&self.keymap, keymap)
            && self.raw_source == state.settings.keymap
            && self.ring == state.settings.ring_shortcuts
            && self.gamepad_enabled == state.settings.gamepad_enabled
            && self.context == state.operation_keyboard_context
            && self.filter == state.command_filter
            && self.key_filter == state.command_key_filter
            && self.assignment_filter == state.command_assignment_filter
    }

    pub(crate) fn new(state: &PreferencesState, keymap: &Arc<CommandKeymapCache>) -> Self {
        Self {
            keymap: Arc::clone(keymap),
            raw_source: state.settings.keymap.clone(),
            ring: state.settings.ring_shortcuts.clone(),
            gamepad_enabled: state.settings.gamepad_enabled,
            context: state.operation_keyboard_context,
            filter: state.command_filter.clone(),
            key_filter: state.command_key_filter.clone(),
            assignment_filter: state.command_assignment_filter,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
#[cfg(test)]
pub(crate) struct CommandWidthInput {
    pub(crate) pixels_per_point: f32,
    pub(crate) default_font: egui::FontId,
    pub(crate) monospace_font: egui::FontId,
    pub(crate) override_text_style: Option<egui::TextStyle>,
    pub(crate) text_styles: std::collections::BTreeMap<egui::TextStyle, egui::FontId>,
    pub(crate) definitions: egui::FontDefinitions,
    pub(crate) options: egui::epaint::text::TextOptions,
    pub(crate) item_spacing_x: f32,
    pub(crate) extra_text_line_spacing: f32,
    pub(crate) valign: egui::Align,
}

#[cfg(test)]
impl CommandWidthInput {
    pub(crate) fn fonts(ui: &egui::Ui) -> (egui::FontId, egui::FontId) {
        let style = ui.style();
        let default = egui::FontSelection::Default.resolve(style);
        // RichText::monospace sets TextStyle, not FontFamily. Its explicit
        // style precedes override_text_style, but override_font_id wins both.
        let monospace = style
            .override_font_id
            .clone()
            .unwrap_or_else(|| egui::TextStyle::Monospace.resolve(style));
        (default, monospace)
    }

    pub(crate) fn matches(&self, ui: &egui::Ui) -> bool {
        let (default_font, monospace_font) = Self::fonts(ui);
        self.pixels_per_point == ui.ctx().pixels_per_point()
            && self.default_font == default_font
            && self.monospace_font == monospace_font
            && self.override_text_style == ui.style().override_text_style
            && self.text_styles == ui.style().text_styles
            && self.item_spacing_x == ui.spacing().item_spacing.x
            && self.extra_text_line_spacing == ui.spacing().extra_text_line_spacing
            && self.valign == ui.text_valign()
            && ui.fonts(|fonts| {
                self.definitions == *fonts.definitions() && self.options == *fonts.options()
            })
    }

    pub(crate) fn new(ui: &egui::Ui) -> Self {
        let (default_font, monospace_font) = Self::fonts(ui);
        let (definitions, options) =
            ui.fonts(|fonts| (fonts.definitions().clone(), *fonts.options()));
        Self {
            pixels_per_point: ui.ctx().pixels_per_point(),
            default_font,
            monospace_font,
            override_text_style: ui.style().override_text_style.clone(),
            text_styles: ui.style().text_styles.clone(),
            definitions,
            options,
            item_spacing_x: ui.spacing().item_spacing.x,
            extra_text_line_spacing: ui.spacing().extra_text_line_spacing,
            valign: ui.text_valign(),
        }
    }
}

#[cfg(test)]
pub(crate) struct CommandAssignmentWidth {
    pub(crate) input: CommandWidthInput,
    pub(crate) value: f32,
}

#[cfg(test)]
pub(crate) fn cached_command_rows(
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
    overview: bool,
) -> Arc<Vec<OperationOverviewRow>> {
    let cached = if overview {
        &state.command_overview_cache
    } else {
        &state.command_list_cache
    };
    if let Some(cache) = cached
        && cache.input.matches(state, keymap)
    {
        return Arc::clone(&cache.rows);
    }
    #[cfg(test)]
    COMMAND_ROW_BUILDS.with(|count| count.set(count.get() + 1));
    // Keep the frame's effective keymap/conflicts snapshot, but read the raw
    // status from live settings, preserving the existing mid-frame reset behavior.
    let overridden = raw_overridden_actions(&state.settings.keymap);
    let conflicted = conflicted_actions(&keymap.conflicts);
    let rows = Arc::new(if overview {
        command_overview_rows_with_overrides(state, &keymap.keymap, &conflicted, &overridden)
    } else {
        command_list_rows(state, &keymap.keymap, &conflicted, &overridden)
    });
    let cache = CommandRowsCache {
        input: CommandRowsInput::new(state, keymap),
        rows: Arc::clone(&rows),
        width: None,
    };
    *if overview {
        &mut state.command_overview_cache
    } else {
        &mut state.command_list_cache
    } = Some(cache);
    rows
}

#[cfg(test)]
pub(crate) fn cached_command_width(
    ui: &egui::Ui,
    state: &mut PreferencesState,
    overview: bool,
) -> f32 {
    let cache = (if overview {
        &mut state.command_overview_cache
    } else {
        &mut state.command_list_cache
    })
    .as_mut()
    .expect("rows prepared before width");
    if let Some(width) = &cache.width
        && width.input.matches(ui)
    {
        return width.value;
    }
    #[cfg(test)]
    COMMAND_WIDTH_BUILDS.with(|count| count.set(count.get() + 1));
    let value = cache
        .rows
        .iter()
        .map(|row| {
            if overview {
                assignment_summary_width(ui, &row.assignments)
            } else {
                assignment_values_width(ui, &row.assignments[0].1)
            }
        })
        .fold(0.0_f32, f32::max);
    cache.width = Some(CommandAssignmentWidth {
        input: CommandWidthInput::new(ui),
        value,
    });
    value
}

#[cfg(test)]
pub(crate) fn page_command_overview(ui: &mut egui::Ui, state: &mut PreferencesState) {
    super::by_operation::draw(ui, state, false);
    let keymap = state.command_keymap();
    let _ = cached_command_rows(state, &keymap, true);
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum OperationOverviewTarget {
    Key(KeyAction),
    Ring {
        context: RingShortcutContext,
        action: RingActionId,
    },
}

#[derive(Clone, Debug, PartialEq)]
#[cfg(test)]
pub(crate) struct OperationOverviewRow {
    pub(crate) label: String,
    pub(crate) context: String,
    pub(crate) assignments: Vec<(&'static str, Vec<String>)>,
    pub(crate) status: String,
    pub(crate) conflicted: bool,
    pub(crate) hover: &'static str,
    pub(crate) target: OperationOverviewTarget,
}

#[cfg(test)]
pub(crate) fn assignments_have_values(groups: &[(&str, Vec<String>)]) -> bool {
    groups.iter().any(|(_, values)| !values.is_empty())
}

#[cfg(test)]
pub(crate) fn command_row_matches_assignment_filter(
    row: &OperationOverviewRow,
    filter: CommandAssignmentFilter,
) -> bool {
    match filter {
        CommandAssignmentFilter::All => true,
        CommandAssignmentFilter::Assigned => assignments_have_values(&row.assignments),
    }
}

#[cfg(test)]
pub(crate) fn command_overview_rows(
    state: &PreferencesState,
    keymap: &Keymap,
    conflicted: &HashSet<KeyAction>,
) -> Vec<OperationOverviewRow> {
    // Reference status path used before caching; keep parity coverage against
    // override_chord_labels rather than deriving its answer from the new set.
    let overridden = KeyAction::all()
        .iter()
        .copied()
        .filter(|action| {
            state
                .settings
                .keymap
                .override_chord_labels(*action)
                .is_some()
        })
        .collect();
    command_overview_rows_with_overrides(state, keymap, conflicted, &overridden)
}

#[cfg(test)]
pub(crate) fn command_overview_rows_with_overrides(
    state: &PreferencesState,
    keymap: &Keymap,
    conflicted: &HashSet<KeyAction>,
    overridden_actions: &HashSet<KeyAction>,
) -> Vec<OperationOverviewRow> {
    let mut rows = Vec::new();
    for &action in KeyAction::all()
        .iter()
        .filter(|action| action.is_user_facing())
    {
        let ring_bindings = ring_bindings_for_key_action(action);
        let matches_key_context = operation_keyboard_context_filter_matches(
            state.operation_keyboard_context,
            action.context(),
        );
        let matches_ring_context = ring_bindings.iter().any(|(context, _)| {
            ring_context_matches_key_context(*context, state.operation_keyboard_context)
        });
        if !matches_key_context && !matches_ring_context {
            continue;
        }
        let overridden = overridden_actions.contains(&action);
        let key_labels = keymap.chord_labels(action);
        if !command_action_matches_filter(action, state.command_filter.trim())
            || !command_key_labels_match_filter(&key_labels, state.command_key_filter.trim())
        {
            continue;
        }
        let is_conflicted = conflicted.contains(&action);
        let mut status = Vec::new();
        if overridden {
            status.push("上書き");
        }
        if is_conflicted {
            status.push("競合");
        }
        let mut assignments = vec![("キー", key_labels)];
        if !ring_bindings.is_empty() {
            let multi_context = ring_bindings.len() > 1;
            let mut ring = Vec::new();
            let mut mouse = Vec::new();
            let mut pad = Vec::new();
            for (context, ring_action) in ring_bindings {
                let ring_for_context =
                    ring_assignment_labels(&state.settings.ring_shortcuts, context, &ring_action);
                ring.extend(contextual_assignment_labels(
                    ring_for_context,
                    context,
                    multi_context,
                ));
                mouse.extend(contextual_assignment_labels(
                    mouse_assignment_labels(&state.settings.ring_shortcuts, context, &ring_action),
                    context,
                    multi_context,
                ));
                let pad_for_context = gamepad_ring_assignment_labels(
                    &state.settings.ring_shortcuts,
                    state.settings.gamepad_enabled,
                    context,
                    &ring_action,
                );
                pad.extend(contextual_assignment_labels(
                    pad_for_context,
                    context,
                    multi_context,
                ));
            }
            if !ring.is_empty() || !mouse.is_empty() || !pad.is_empty() {
                assignments.extend([("リング", ring), ("マウス", mouse), ("パッド", pad)]);
                status.push("設定あり");
            }
        }
        rows.push(OperationOverviewRow {
            label: compact_key_action_label(action),
            context: key_action_context_label(action).to_owned(),
            assignments,
            status: status.join(" / "),
            conflicted: is_conflicted,
            hover: key_action_detail_label(action),
            target: OperationOverviewTarget::Key(action),
        });
    }

    for &context in RingShortcutContext::all() {
        if !ring_context_matches_key_context(context, state.operation_keyboard_context) {
            continue;
        }
        for action in RingActionId::available_for_context(context)
            .into_iter()
            .filter(|action| *action != RingActionId::None)
        {
            if ring_action_has_key_action(context, &action) {
                continue;
            }
            if !state.command_key_filter.trim().is_empty() {
                continue;
            }
            let label = compact_operation_label(action.label_for_context(context));
            let hover = ring_action_detail_label(&action, context);
            if !operation_text_matches_filter(
                &label,
                &hover,
                context.label(),
                state.command_filter.trim(),
            ) {
                continue;
            }
            let ring = ring_assignment_labels(&state.settings.ring_shortcuts, context, &action);
            let mouse = mouse_assignment_labels(&state.settings.ring_shortcuts, context, &action);
            let pad = gamepad_ring_assignment_labels(
                &state.settings.ring_shortcuts,
                state.settings.gamepad_enabled,
                context,
                &action,
            );
            let has_assignment = !ring.is_empty() || !mouse.is_empty() || !pad.is_empty();
            rows.push(OperationOverviewRow {
                label,
                context: context.label().to_owned(),
                assignments: vec![("リング", ring), ("マウス", mouse), ("パッド", pad)],
                status: if has_assignment {
                    "設定あり".to_owned()
                } else {
                    "未設定".to_owned()
                },
                conflicted: false,
                hover,
                target: OperationOverviewTarget::Ring { context, action },
            });
        }
    }

    rows.retain(|row| command_row_matches_assignment_filter(row, state.command_assignment_filter));
    rows.sort_by(|a, b| {
        a.context
            .cmp(&b.context)
            .then_with(|| natural_operation_label_cmp(&a.label, &b.label))
            .then_with(|| a.hover.cmp(&b.hover))
    });
    rows
}

pub(crate) fn ring_context_matches_key_context(
    context: RingShortcutContext,
    filter: Option<crate::keymap::KeyContext>,
) -> bool {
    let Some(filter) = filter else {
        return true;
    };
    match (context, filter) {
        (RingShortcutContext::Grid, crate::keymap::KeyContext::Grid) => true,
        (RingShortcutContext::ImageFullscreen, crate::keymap::KeyContext::FsImage) => true,
        (RingShortcutContext::VideoFullscreen, crate::keymap::KeyContext::FsVideo) => true,
        _ => false,
    }
}

pub(crate) fn natural_operation_label_cmp(a: &str, b: &str) -> Ordering {
    crate::ui_helpers::natural_sort_key(a)
        .cmp(&crate::ui_helpers::natural_sort_key(b))
        .then_with(|| a.cmp(b))
}

pub(crate) fn key_action_context_label(action: KeyAction) -> &'static str {
    action.context().description()
}

/// Use the actual context, including individual edit modes, when no place column is present.
pub(crate) fn contextual_key_action_label(action: KeyAction) -> String {
    format!(
        "{} ({})",
        compact_key_action_label(action),
        key_action_context_label(action)
    )
}

pub(crate) fn chord_assignment_candidate_label(
    action: KeyAction,
    context_filter: Option<KeyContext>,
) -> String {
    // The edit-mode filter groups several contexts, just like "all" does.
    if context_filter.is_none_or(|context| {
        operation_keyboard_context_filter_for_context(context) == Some(KeyContext::Erase)
    }) {
        contextual_key_action_label(action)
    } else {
        compact_key_action_label(action)
    }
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

pub(crate) fn ring_binding_for_key_action(
    action: KeyAction,
) -> Option<(RingShortcutContext, RingActionId)> {
    ring_bindings_for_key_action(action).into_iter().next()
}

pub(crate) fn ring_action_has_key_action(
    context: RingShortcutContext,
    action: &RingActionId,
) -> bool {
    KeyAction::all()
        .iter()
        .copied()
        .filter(|action| action.is_user_facing())
        .flat_map(ring_bindings_for_key_action)
        .any(|(binding_context, binding_action)| {
            binding_context == context && binding_action == *action
        })
}

pub(crate) fn contextual_assignment_labels(
    labels: Vec<String>,
    context: RingShortcutContext,
    include_context: bool,
) -> Vec<String> {
    if include_context {
        labels
            .into_iter()
            .map(|label| format!("{}: {label}", context.label()))
            .collect()
    } else {
        labels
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

#[cfg(test)]
pub(crate) fn page_command_settings(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    _blocked: bool,
) {
    super::by_operation::draw(ui, state, false);
    let keymap = state.command_keymap();
    keyboard_chord_picker(ui, state, &keymap);
}

pub(crate) fn draw_mouse_gesture_recorder_dialog(
    ctx: &egui::Context,
    state: &mut PreferencesState,
) {
    let Some(mut recorder) = state.operation_mouse_gesture_recorder.clone() else {
        return;
    };

    let mut open = true;
    let mut add_pattern = false;
    let mut close_requested = false;
    let title = if recorder.replace_index.is_some() {
        format!("マウスジェスチャ再記録: {}", recorder.destination_label())
    } else {
        format!("マウスジェスチャ追加: {}", recorder.destination_label())
    };
    egui::Window::new(title).drag_area(egui::WindowDrag::Anywhere)
        .open(&mut open)
        .resizable(true)
        .movable(false)
        .collapsible(false)
        .default_size([460.0, 360.0])
        .min_width(420.0)
        .show(ctx, |ui| {
            ui.small("下の枠内で右ボタンを押しながらマウスを動かして、ジェスチャを記録します。上下左右の最大 4 stroke まで登録できます。");
            ui.add_space(8.0);

            let desired = egui::vec2(ui.available_width().max(320.0), 190.0);
            let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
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
            if let Some(error) = &recorder.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some(conflict) = mouse_gesture_duplicate_label(
                &state.settings.ring_shortcuts,
                recorder.context(),
                &recorder.pattern,
            )
            {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("同じジェスチャが既にあります: {conflict}"),
                );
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
        if let operation_customize::GestureDestination::Assign(targets) = &recorder.destination {
            operation_customize::propose(
                state,
                operation_customize::model::Input::Gesture(recorder.pattern.clone()),
                recorder.action.clone(),
                targets,
                false,
            );
        } else if let operation_customize::GestureDestination::Screen(screen) =
            recorder.destination.clone()
        {
            let fields = state
                .settings
                .ring_shortcuts
                .screens
                .entry(screen.name().into())
                .or_default();
            let binding = crate::ring_shortcut::MouseGestureBinding::new(
                recorder.pattern.clone(),
                crate::assigned_route::canonical(
                    recorder.action.clone(),
                    screen,
                    crate::assigned_route::AssignmentInput::Gesture,
                ),
            );
            if let Some(slot) = recorder
                .replace_index
                .and_then(|i| fields.gestures.get_mut(i))
            {
                *slot = binding;
            } else {
                fields.gestures.push(binding);
            }
        } else {
            let profile = state
                .settings
                .ring_shortcuts
                .mouse_gesture_profile_mut(recorder.context());
            let binding = crate::ring_shortcut::MouseGestureBinding::new(
                recorder.pattern.clone(),
                recorder.action.clone(),
            );
            let idx = if let Some(idx) = recorder.replace_index {
                if let Some(slot) = profile.bindings.get_mut(idx) {
                    *slot = binding;
                    idx
                } else {
                    profile.bindings.push(binding);
                    profile.bindings.len() - 1
                }
            } else {
                profile.bindings.push(binding);
                profile.bindings.len() - 1
            };
            state.operation_mouse_gesture_inputs.insert(
                (recorder.context(), idx),
                format_mouse_gesture_pattern(&recorder.pattern),
            );
        }
        state.operation_view.input = if matches!(
            recorder.destination,
            operation_customize::GestureDestination::Legacy(RightDragContext::EditMode)
        ) {
            operation_customize::model::Input::EditCommon
        } else {
            operation_customize::model::Input::Gesture(recorder.pattern.clone())
        };
        state.operation_mouse_gesture_recorder = None;
    } else if open && !close_requested {
        state.operation_mouse_gesture_recorder = Some(recorder);
    } else {
        state.operation_mouse_gesture_recorder = None;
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
            recorder.error = Some("最大 4 stroke までです。".to_owned());
        } else {
            recorder.pattern.push(direction);
            recorder.error = None;
        }
    }
    recorder.points.push(pos);
}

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
            binding
                .action
                .label_for_context(context.gesture_action_context())
                .to_owned()
        })
}

pub(crate) fn operation_assignment_tab_enabled(
    target: &OperationAssignmentTarget,
    tab: OperationAssignmentTab,
) -> bool {
    match target {
        OperationAssignmentTarget::Key(action) => match tab {
            OperationAssignmentTab::Keyboard => true,
            OperationAssignmentTab::MouseButtons => ring_binding_for_key_action(*action)
                .is_some_and(|(context, action)| {
                    action.is_available_for_mouse_button_assignment(context)
                }),
            OperationAssignmentTab::RingPad | OperationAssignmentTab::MouseGesture => {
                ring_binding_for_key_action(*action).is_some()
            }
        },
        OperationAssignmentTarget::Chord(_) => tab == OperationAssignmentTab::Keyboard,
        OperationAssignmentTarget::Ring { context, action } => match tab {
            OperationAssignmentTab::Keyboard => false,
            OperationAssignmentTab::MouseButtons => {
                action.is_available_for_mouse_button_assignment(*context)
            }
            OperationAssignmentTab::RingPad | OperationAssignmentTab::MouseGesture => true,
        },
        OperationAssignmentTarget::RingSlot { .. } => tab != OperationAssignmentTab::Keyboard,
        OperationAssignmentTarget::MouseButton { .. } => {
            tab == OperationAssignmentTab::MouseButtons
        }
        OperationAssignmentTarget::MouseGesture { .. } => {
            tab == OperationAssignmentTab::MouseGesture
        }
    }
}

pub(crate) fn draw_command_context_assignment(
    ui: &mut egui::Ui,
    action: KeyAction,
) -> egui::InnerResponse<egui::Response> {
    crate::ui_helpers::indented_wrapped(ui, 12.0, |ui| {
        ui.label(format!(
            "{}: {}",
            key_action_context_label(action),
            compact_key_action_label(action)
        ))
        .on_hover_text(action.description())
    })
}

#[cfg(test)]
pub(crate) fn command_editor_source_chord_section(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Keymap,
    chord: Chord,
) {
    state.operation_view.candidate_search = state.command_filter.clone();
    for action in actions_for_chord(keymap, chord, state.operation_assignment_keyboard_context) {
        draw_command_context_assignment(ui, action);
    }
    if let Some(action) = super::candidates::draw_keys(ui, state) {
        assign_chord_to_action_editor(state, keymap, action, chord);
    }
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

pub(crate) fn assign_chord_to_action_editor(
    state: &mut PreferencesState,
    keymap: &Keymap,
    action: KeyAction,
    chord: Chord,
) {
    open_command_editor_dialog(state, action, Some(chord));
    ensure_command_editor_loaded(state, keymap, action);
    let label = chord.display_name();
    if let Some(slot) = state
        .command_chord_inputs
        .iter()
        .position(|input| command_input_matches_chord(action, input, chord))
    {
        state.command_edit_notice = Some(format!(
            "{label} はすでにキー {} に入っています。必要なら「キーの変更を適用」で下書きに反映します。",
            slot + 1
        ));
        state.command_edit_error = None;
        return;
    }
    let Some(slot) = state
        .command_chord_inputs
        .iter()
        .position(|input| input.trim().is_empty())
    else {
        state.command_edit_notice = Some(format!(
            "空きキー欄がありません。置き換えたい行の「このキーに置換」を押すと {label} に差し替えます。"
        ));
        state.command_edit_error = None;
        return;
    };
    state.command_chord_inputs[slot] = label;
    state.command_edit_notice = Some(format!(
        "キー {} に {} を入れました。「キーの変更を適用」で下書きに反映します。",
        slot + 1,
        state.command_chord_inputs[slot]
    ));
    state.command_edit_error = None;
}

pub(crate) fn operation_assignment_editor_context(
    target: &OperationAssignmentTarget,
) -> Option<RingShortcutContext> {
    match target {
        OperationAssignmentTarget::Ring { context, .. }
        | OperationAssignmentTarget::RingSlot { context, .. } => Some(*context),
        OperationAssignmentTarget::MouseButton { context, .. } => Some(*context),
        OperationAssignmentTarget::MouseGesture { context, .. } => {
            Some(context.gesture_action_context())
        }
        OperationAssignmentTarget::Key(_) | OperationAssignmentTarget::Chord(_) => None,
    }
}

pub(crate) fn open_operation_assignment_editor(
    state: &mut PreferencesState,
    target: OperationAssignmentTarget,
    tab: OperationAssignmentTab,
) {
    // 一覧 filter は利用者の選択として保持する。編集側はセッション固有の値を持ち、
    // Key target では対象 action から導出するため、編集を開いても一覧 filter は変えない。
    state.operation_assignment_keyboard_context = match &target {
        OperationAssignmentTarget::Key(action) => Some(action.context()),
        OperationAssignmentTarget::Chord(_) => state.operation_keyboard_context,
        _ => None,
    };
    if let OperationAssignmentTarget::Chord(chord) = &target {
        state.command_editor_source_chord = Some(*chord);
    }
    state.operation_assignment_editor = Some(OperationAssignmentEditor { target, tab });
}

pub(crate) fn close_assignment_editors(state: &mut PreferencesState) {
    state.operation_assignment_editor = None;
    state.operation_assignment_keyboard_context = None;
    state.command_editor_source_chord = None;
    state.command_capture_slot = None;
    state.command_edit_notice = None;
}

pub(crate) fn keyboard_chord_picker(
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
            ui.small(
                "ホバーで割り当て状況を表示。クリックすると選択中コマンドの空きキー欄へ入ります。",
            );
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

pub(crate) fn draw_keyboard_picker_rows(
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
    pub(crate) keymap: Arc<CommandKeymapCache>,
    pub(crate) context: Option<KeyContext>,
    pub(crate) modifiers: [bool; 3],
    pub(crate) text: std::collections::HashMap<Chord, egui::WidgetText>,
}

pub(crate) fn cached_keyboard_chord_tooltip(
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
    chord: Chord,
) -> egui::WidgetText {
    let modifiers = [
        state.operation_keyboard_ctrl,
        state.operation_keyboard_shift,
        state.operation_keyboard_alt,
    ];
    let context = state.operation_keyboard_context;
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
    pub(crate) static COMMAND_ROW_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static COMMAND_WIDTH_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static COMMAND_ROW_TOOLTIP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn keyboard_chord_tooltip(
    keymap: &Keymap,
    chord: Chord,
    context_filter: Option<crate::keymap::KeyContext>,
) -> String {
    #[cfg(test)]
    KEYBOARD_TOOLTIP_BUILDS.with(|count| count.set(count.get() + 1));
    #[cfg(test)]
    let _phase_timer = hover_measurement::timer("key_tooltip_text");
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

/// Standalone phase timings deliberately kept out of production draw paths.
/// These call the same functions once per frame, but are not additive timings
/// of the complete dialog (they use a separate, warmed egui context/layout).
#[cfg(test)]
pub(crate) mod hover_measurement {
    use super::*;
    use serde_json::json;
    use std::time::Instant;

    thread_local! {
        static PHASES: std::cell::RefCell<Option<std::collections::BTreeMap<&'static str, f64>>> = const { std::cell::RefCell::new(None) };
    }

    pub(crate) struct Timer(&'static str, Option<Instant>);
    pub(crate) fn timer(name: &'static str) -> Timer {
        Timer(
            name,
            PHASES.with(|p| p.borrow().is_some()).then(Instant::now),
        )
    }
    impl Drop for Timer {
        fn drop(&mut self) {
            if let Some(start) = self.1 {
                PHASES.with(|p| {
                    if let Some(phases) = p.borrow_mut().as_mut() {
                        *phases.entry(self.0).or_default() +=
                            start.elapsed().as_secs_f64() * 1000.0;
                    }
                });
            }
        }
    }

    pub(crate) fn phase_breakdown(
        state: &mut PreferencesState,
        warmup: usize,
        measured: usize,
        commands: bool,
        accesskit: bool,
    ) -> serde_json::Value {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        if accesskit {
            ctx.enable_accesskit();
        }
        let mut samples = Vec::new();
        for frame in 0..warmup + measured {
            PHASES.with(|p| *p.borrow_mut() = Some(Default::default()));
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 640.0),
                    )),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let _page_timer = timer("page_total");
                            if commands {
                                page_command_overview(ui, state);
                            } else {
                                let start = timer("keyboard_keymap_cache");
                                let cache = state.command_keymap();
                                drop(start);
                                let start = timer("keyboard_picker");
                                keyboard_chord_picker(ui, state, &cache);
                                drop(start);
                                command_list(ui, state, &cache);
                            }
                        });
                    });
                },
            );
            let phases = PHASES.with(|p| p.borrow_mut().take().unwrap());
            if frame >= warmup {
                assert_eq!(output.platform_output.num_completed_passes, 1);
                samples.push(phases);
            }
            output.drop_without_applying_deltas();
        }
        let mut phases = serde_json::Map::new();
        for name in [
            "page_total",
            "overview_keymap_conflicts",
            "overview_rows",
            "overview_width",
            "overview_grid",
            "keyboard_keymap_cache",
            "keyboard_picker",
            "list_rows",
            "list_width",
            "list_grid",
            "key_tooltip_text",
        ] {
            if samples.iter().any(|s| s.contains_key(name)) {
                phases.insert(
                    name.into(),
                    super::super::hover_perf::summary(
                        samples.iter().map(|s| s.get(name).copied().unwrap_or(0.0)),
                    ),
                );
            }
        }
        json!({"case": format!("{}_phases_{}_ak{}", if commands {"C"} else {"K"}, if state.settings.keymap.overrides.is_empty() {"default"} else {"20_overrides"}, accesskit),
            "kind": "standalone_instrumented_production_page_not_additive_to_dialog", "phase_ms": phases, "measured_frames": measured,
            "note": "Rows/width include cache lookups; Grid includes row layout and tooltip registration. page_total is the same Context's page interval, added after the before measurement only for after residual shares. key_tooltip_text is nested within keyboard_picker. Missing means no construction in steady frames."})
    }

    pub(crate) fn breakdown(
        state: &mut PreferencesState,
        warmup: usize,
        measured: usize,
    ) -> serde_json::Value {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut timings: Vec<[f64; 3]> = Vec::new();
        for frame in 0..warmup + measured {
            let mut times = [0.0; 3];
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 640.0),
                    )),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let start = Instant::now();
                            let cache = state.command_keymap();
                            times[0] = start.elapsed().as_secs_f64() * 1000.0;
                            let start = Instant::now();
                            keyboard_chord_picker(ui, state, &cache);
                            times[1] = start.elapsed().as_secs_f64() * 1000.0;
                            let start = Instant::now();
                            command_list(ui, state, &cache);
                            times[2] = start.elapsed().as_secs_f64() * 1000.0;
                        });
                    });
                },
            );
            if frame >= warmup {
                assert_eq!(output.platform_output.num_completed_passes, 1);
                timings.push(times);
            }
            output.drop_without_applying_deltas();
        }
        let mut phases = serde_json::Map::new();
        for (index, name) in [
            "keymap_and_conflicts_cache",
            "keyboard_chord_picker",
            "command_list",
        ]
        .iter()
        .enumerate()
        {
            phases.insert(
                (*name).into(),
                super::super::hover_perf::summary(timings.iter().map(|t| t[index])),
            );
        }
        let key_count = keyboard_picker_main_rows()
            .into_iter()
            .chain(keyboard_picker_navigation_rows())
            .chain(keyboard_picker_numpad_rows())
            .flat_map(|row| row.iter())
            .filter(|cell| matches!(cell, KeyboardPickerCell::Key(..)))
            .count();
        let filtered_actions = KeyAction::all()
            .iter()
            .filter(|a| {
                a.is_user_facing()
                    && operation_keyboard_context_filter_matches(
                        state.operation_keyboard_context,
                        a.context(),
                    )
            })
            .count();
        assert!(state.command_filter.is_empty() && state.command_key_filter.is_empty());
        json!({"case": if state.settings.keymap.overrides.is_empty() {"K_breakdown_default"} else {"K_breakdown_20_overrides"},
            "kind": "standalone_same_functions_not_additive_to_dialog", "measured_frames": measured,
            "count_note": "steady unchanged settings and warmed rows/width caches, AccessKit off, no hovered key in this standalone layout; calls, not heap allocations; first construction is outside measured frames",
            "phase_ms": phases, "effective_chords_calls_per_page_frame_calculated": {
                "assignable_keys": key_count,
                "filtered_user_facing_actions": filtered_actions,
                "from_settings_conflict_scan": 0,
                "second_conflict_scan": 0,
                "keyboard_tooltip_eager_scans": 0,
                "command_list_chord_labels": 0, "total": 0}})
    }
}

pub(crate) fn assign_keyboard_picker_chord(
    state: &mut PreferencesState,
    keymap: &Keymap,
    chord: Chord,
) {
    let matches = actions_for_chord(keymap, chord, state.operation_keyboard_context);
    state.command_editor_source_chord = Some(chord);
    state.command_selected = None;
    state.command_edit_loaded_for = None;
    state.command_capture_slot = None;
    state.command_edit_error = None;
    state.command_edit_notice = None;
    open_operation_assignment_editor(
        state,
        OperationAssignmentTarget::Chord(chord),
        OperationAssignmentTab::Keyboard,
    );
    state.command_edit_error = if matches.is_empty() {
        Some("このキーに割り当てるコマンドを下の一覧から選んでください。".to_string())
    } else {
        None
    };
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

pub(crate) fn open_command_editor_dialog(
    state: &mut PreferencesState,
    action: KeyAction,
    source_chord: Option<Chord>,
) {
    state.command_editor_source_chord = source_chord;
    open_operation_assignment_editor(
        state,
        OperationAssignmentTarget::Key(action),
        OperationAssignmentTab::Keyboard,
    );
}

pub(crate) fn push_unique_label(labels: &mut Vec<String>, label: String) {
    if !labels.contains(&label) {
        labels.push(label);
    }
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

pub(crate) fn ring_assignment_labels(
    settings: &RingShortcutSettings,
    context: RingShortcutContext,
    action: &RingActionId,
) -> Vec<String> {
    let right_drag_context = right_drag_context_for_ring_context(context);
    if settings.right_drag_mode(right_drag_context) != RightDragMode::RingShortcut {
        return Vec::new();
    }
    settings
        .profile(context)
        .slots
        .iter()
        .enumerate()
        .filter_map(|(idx, slot)| {
            (slot == action).then(|| {
                RingDirection::all()
                    .get(idx)
                    .map(|direction| format!("右ドラッグ {}", direction.label()))
            })?
        })
        .collect()
}

pub(crate) fn gamepad_ring_assignment_labels(
    settings: &RingShortcutSettings,
    gamepad_enabled: bool,
    context: RingShortcutContext,
    action: &RingActionId,
) -> Vec<String> {
    if !gamepad_enabled {
        return Vec::new();
    }
    settings
        .profile(context)
        .slots
        .iter()
        .enumerate()
        .filter_map(|(idx, slot)| {
            (slot == action).then(|| {
                RingDirection::all()
                    .get(idx)
                    .map(|direction| format!("X+{}", direction.label()))
            })?
        })
        .collect()
}

pub(crate) fn mouse_assignment_labels(
    settings: &RingShortcutSettings,
    context: RingShortcutContext,
    action: &RingActionId,
) -> Vec<String> {
    let mut labels = Vec::new();
    let buttons = settings.mouse_button_profile(context);
    if action.is_available_for_mouse_button_assignment(context) {
        if buttons.back == *action {
            push_unique_label(&mut labels, "戻るボタン".to_string());
        }
        if buttons.forward == *action {
            push_unique_label(&mut labels, "進むボタン".to_string());
        }
        if buttons.middle == *action {
            push_unique_label(&mut labels, "ホイールクリック".to_string());
        }
    }

    for &right_drag_context in RightDragContext::all() {
        if right_drag_context.gesture_action_context() != context
            || settings.right_drag_mode(right_drag_context) != RightDragMode::MouseGesture
        {
            continue;
        }
        let profile = settings.mouse_gesture_profile(right_drag_context);
        for binding in &profile.bindings {
            if binding.action == *action {
                push_unique_label(
                    &mut labels,
                    format!(
                        "{} {}",
                        right_drag_context.label(),
                        format_mouse_gesture_pattern(&binding.pattern)
                    ),
                );
            }
        }
    }
    labels
}

pub(crate) fn effective_mouse_button_action(
    action: &RingActionId,
    context: RingShortcutContext,
) -> RingActionId {
    if action.is_available_for_mouse_button_assignment(context) {
        action.clone()
    } else {
        RingActionId::None
    }
}

pub(crate) fn command_conflict_summary(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    conflicts: &[BindingConflict],
) {
    if conflicts.is_empty() {
        ui.label(
            egui::RichText::new("競合している割り当てはありません。")
                .size(11.0)
                .weak(),
        );
        return;
    }

    ui.group(|ui| {
        ui.label(
            egui::RichText::new(format!("競合している割り当て: {} 件", conflicts.len()))
                .strong()
                .color(ui.visuals().warn_fg_color),
        );
        ui.small("上から処理される側が優先される場合があります。必要に応じて片方を別キーに変更するか、割り当てを解除してください。");

        egui::Grid::new("command_conflicts")
            .num_columns(4)
            .spacing([8.0, 3.0])
            .striped(true)
            .show(ui, |ui| {
                ui.strong("キー");
                ui.strong("種類");
                ui.strong("操作");
                ui.strong("相手");
                ui.end_row();

                for conflict in conflicts {
                    ui.monospace(conflict.chord.display_name());
                    ui.label(binding_conflict_kind_label(conflict.kind))
                        .on_hover_text(binding_conflict_kind_help(conflict.kind));
                    if ui
                        .button(contextual_key_action_label(conflict.action))
                        .on_hover_text(conflict.action.description())
                        .clicked()
                    {
                        open_command_editor_dialog(state, conflict.action, Some(conflict.chord));
                    }
                    if let Some(other) = conflict.other_action {
                        if ui
                            .button(contextual_key_action_label(other))
                            .on_hover_text(other.description())
                            .clicked()
                        {
                            open_command_editor_dialog(state, other, Some(conflict.chord));
                        }
                    } else {
                        ui.label(
                            conflict
                                .reserved_kind
                                .map_or("固定キー", ReservedBindingKind::label),
                        );
                    }
                    ui.end_row();
                }
            });
    });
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

#[cfg(test)]
pub(crate) fn command_list(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Arc<CommandKeymapCache>,
) {
    super::by_operation::draw(ui, state, false);
    let _ = cached_command_rows(state, keymap, false);
}

#[cfg(test)]
pub(crate) fn command_list_rows(
    state: &PreferencesState,
    keymap: &Keymap,
    conflicted: &HashSet<KeyAction>,
    overridden: &HashSet<KeyAction>,
) -> Vec<OperationOverviewRow> {
    KeyAction::all()
        .iter()
        .copied()
        .filter(|action| {
            action.is_user_facing()
                && operation_keyboard_context_filter_matches(
                    state.operation_keyboard_context,
                    action.context(),
                )
                && command_action_matches_filter(*action, state.command_filter.trim())
        })
        .map(|action| (action, keymap.chord_labels(action)))
        .filter(|(_, labels)| {
            command_key_labels_match_filter(labels, state.command_key_filter.trim())
        })
        .map(|(action, labels)| {
            let mut status = Vec::new();
            if overridden.contains(&action) {
                status.push("上書き");
            }
            let is_conflicted = conflicted.contains(&action);
            if is_conflicted {
                status.push("競合");
            }
            OperationOverviewRow {
                label: compact_key_action_label(action),
                context: key_action_context_label(action).to_owned(),
                assignments: vec![("キー", labels)],
                status: status.join(" / "),
                conflicted: is_conflicted,
                hover: action.description(),
                target: OperationOverviewTarget::Key(action),
            }
        })
        .filter(|row| command_row_matches_assignment_filter(row, state.command_assignment_filter))
        .collect()
}

pub(crate) fn command_editor_for_action(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &Keymap,
    conflicts: &[BindingConflict],
    keyboard_capture_blocked: bool,
    action: KeyAction,
) {
    ui.label(egui::RichText::new("割り当て編集").strong());
    ensure_command_editor_loaded(state, keymap, action);
    if let Some(slot) = state.command_capture_slot
        && let Some(result) = poll_command_chord_capture(ui.ctx(), action, keyboard_capture_blocked)
    {
        match result {
            Ok(label) if slot < state.command_chord_inputs.len() => {
                state.command_chord_inputs[slot] = label;
                state.command_edit_error = None;
                state.command_edit_notice = Some(format!(
                    "キー {} に {} を入力しました。「キーの変更を適用」で下書きに反映します。",
                    slot + 1,
                    state.command_chord_inputs[slot]
                ));
            }
            Ok(_) => {}
            Err(message) => {
                state.command_edit_error = Some(message);
                state.command_edit_notice = None;
            }
        }
        state.command_capture_slot = None;
    }

    let title = compact_key_action_label(action);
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
    if let Some(source_chord) = state.command_editor_source_chord {
        ui.small(format!(
            "選択中のキー: {}。空欄に追加するか、任意の行をこのキーに置換できます。",
            source_chord.display_name()
        ));
    }

    ui.add_space(8.0);
    let modifier_hold = action.trigger() == KeyTrigger::ModifierHold;
    if modifier_hold {
        modifier_hold_command_editor(ui, state);
    } else {
        let preview_conflicts = preview_command_editor_conflicts(state, action, conflicts);
        for idx in 0..state.command_chord_inputs.len() {
            ui.horizontal(|ui| {
                let key_label = ui.add_sized(
                    [48.0, ui.spacing().interact_size.y],
                    egui::Label::new(format!("キー {}", idx + 1)),
                );
                {
                    let input = &mut state.command_chord_inputs[idx];
                    ui.add_sized(
                        [command_chord_input_width(), ui.spacing().interact_size.y],
                        egui::TextEdit::singleline(input).hint_text(if idx == 0 {
                            "例: Ctrl+F / F13 / none"
                        } else {
                            ""
                        }),
                    )
                    .labelled_by(key_label.id);
                }
                let capture_active = state.command_capture_slot == Some(idx);
                let capture_label = if capture_active {
                    "入力待ち..."
                } else {
                    "押して入力"
                };
                if ui
                    .add(egui::Button::new(capture_label).small())
                    .on_hover_text("次に押したキーをこの欄へ入れます。Esc でキャンセルします")
                    .clicked()
                {
                    state.command_capture_slot = Some(idx);
                    state.command_edit_error = None;
                    state.command_edit_notice = None;
                }
                let remove=ui
                    .add(egui::Button::new("解除").small())
                    .on_hover_text("この行のキー割り当てだけを解除します");
                crate::ui_helpers::set_accessibility_label_with(&remove,||format!("{}のキー{}を外す",compact_key_action_label(action),idx+1));
                if remove.clicked() {
                    state.command_chord_inputs[idx].clear();
                    if state.command_capture_slot == Some(idx) {
                        state.command_capture_slot = None;
                    }
                    state.command_edit_error = None;
                    state.command_edit_notice =
                        Some(format!("キー {} の割り当てを解除しました。", idx + 1));
                }
                if let Some(source_chord) = state.command_editor_source_chord {
                    let source_label = source_chord.display_name();
                    let already_this_row = command_input_matches_chord(
                        action,
                        state.command_chord_inputs[idx].as_str(),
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
                        state.command_chord_inputs[idx] = source_label;
                        state.command_capture_slot = None;
                        state.command_edit_error = None;
                        state.command_edit_notice = Some(format!(
                            "キー {} を {} に置き換えました。「キーの変更を適用」で下書きに反映します。",
                            idx + 1,
                            state.command_chord_inputs[idx]
                        ));
                    }
                }
            });
            if let Some(label) = command_slot_conflict_label(
                &preview_conflicts,
                action,
                state.command_chord_inputs[idx].as_str(),
            ) {
                ui.horizontal(|ui| {
                    ui.add_space(56.0);
                    ui.colored_label(egui::Color32::from_rgb(220, 150, 80), label)
                        .on_hover_text("このキーを同時に使う可能性がある操作があります。必要に応じて片方を変更するか解除してください。");
                });
            }
        }
        ui.small("空欄または none の行は保存時に割り当てから外れます。すべて空欄にすると、この操作のキー割り当ては解除されます。");
    }

    if let Some(error) = &state.command_edit_error {
        ui.colored_label(egui::Color32::from_rgb(220, 90, 80), error);
    }
    if let Some(notice) = &state.command_edit_notice {
        ui.colored_label(egui::Color32::from_rgb(80, 130, 180), notice);
    }

    ui.horizontal(|ui| {
        if ui.button("キーの変更を適用").clicked() {
            apply_command_editor(state, action);
            if state.command_edit_error.is_none() {
                close_assignment_editors(state);
            }
        }
        if ui.button("既定に戻す").clicked() {
            state.settings.keymap.remove_override(action);
            state.command_edit_loaded_for = None;
            state.command_capture_slot = None;
            state.command_edit_error = None;
            close_assignment_editors(state);
        }
        if ui.button("閉じる").clicked() {
            close_assignment_editors(state);
        }
    });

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
                ui.monospace(conflict.chord.display_name());
                ui.label(binding_conflict_kind_label(conflict.kind))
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
        }
    }
}

pub(crate) fn command_chord_input_width() -> f32 {
    300.0
}

pub(crate) fn chord_assignment_candidate_status(
    keymap: &Keymap,
    action: KeyAction,
    chord: Chord,
) -> String {
    if keymap.effective_chords(action).contains(&chord) {
        return "割り当て済み".to_string();
    }
    let labels = keymap.chord_labels(action);
    if labels.len() >= 3 {
        "置換が必要".to_string()
    } else {
        "空きあり".to_string()
    }
}

pub(crate) fn command_input_matches_chord(action: KeyAction, input: &str, chord: Chord) -> bool {
    parse_chord_for_action(action, input.trim())
        .ok()
        .flatten()
        .is_some_and(|parsed| parsed == chord)
}

pub(crate) fn preview_command_editor_conflicts(
    state: &PreferencesState,
    action: KeyAction,
    fallback: &[BindingConflict],
) -> Vec<BindingConflict> {
    let Ok(chords) = parse_command_chord_inputs_for_editor(action, &state.command_chord_inputs)
    else {
        return fallback.to_vec();
    };
    let mut settings = state.settings.keymap.clone();
    if chords.is_empty() {
        settings.disable_action(action);
    } else {
        settings.set_override_chords(action, chords);
    }
    Keymap::from_settings(&settings).binding_conflicts()
}

pub(crate) fn command_slot_conflict_label(
    conflicts: &[BindingConflict],
    action: KeyAction,
    input: &str,
) -> Option<String> {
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
        None
    } else {
        Some(format!("「{}」と競合", peers.join("、")))
    }
}

pub(crate) fn modifier_hold_command_editor(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.label("長押しに使う修飾キー:");
    ui.horizontal_wrapped(|ui| {
        for &kind in ModKind::all() {
            let label = kind.display_name();
            let selected = modifier_hold_editor_choice(&state.command_chord_inputs) == Some(kind);
            if ui.selectable_label(selected, label).clicked() {
                set_single_command_chord_input(state, kind.settings_name());
            }
        }
        let disabled = modifier_hold_editor_choice(&state.command_chord_inputs).is_none();
        if ui.selectable_label(disabled, "割り当て解除").clicked() {
            state.command_chord_inputs = std::array::from_fn(|_| String::new());
            state.command_capture_slot = None;
            state.command_edit_error = None;
        }
    });
    ui.small("左右不問または右側限定の修飾キー、もしくは割り当て解除を選んでから「適用して閉じる」を押します。");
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
    state.command_chord_inputs = std::array::from_fn(|idx| {
        if idx == 0 {
            label.to_string()
        } else {
            String::new()
        }
    });
    state.command_capture_slot = None;
    state.command_edit_error = None;
}

pub(crate) fn assignment_values(ui: &mut egui::Ui, values: &[String], column_width: f32) {
    assignment_values_with_measured_width(
        ui,
        values,
        column_width.max(assignment_values_width(ui, values)),
    );
}

/// The command list already measured every row to obtain the shared column width.
pub(crate) fn assignment_values_with_measured_width(
    ui: &mut egui::Ui,
    values: &[String],
    column_width: f32,
) {
    if values.is_empty() {
        ui.label(egui::RichText::new("未設定").weak());
    } else {
        ui.vertical(|ui| {
            // A chord is one unit; only separate bindings start a new line.
            // Reserve its measured font width before Grid lays out later columns.
            ui.set_min_width(column_width);
            for value in values {
                ui.add(egui::Label::new(egui::RichText::new(value).monospace()).extend());
            }
        });
    }
}

pub(crate) fn select_command_action(state: &mut PreferencesState, action: KeyAction) {
    state.command_selected = Some(action);
    state.command_edit_loaded_for = None;
    state.command_capture_slot = None;
    state.command_edit_error = None;
    state.command_edit_notice = None;
}

pub(crate) fn ensure_command_editor_loaded(
    state: &mut PreferencesState,
    keymap: &Keymap,
    action: KeyAction,
) {
    if state.command_edit_loaded_for == Some(action) {
        return;
    }
    let labels = state
        .settings
        .keymap
        .override_chord_labels(action)
        .unwrap_or_else(|| keymap.chord_labels(action));
    state.command_chord_inputs =
        std::array::from_fn(|idx| labels.get(idx).cloned().unwrap_or_default());
    state.command_edit_loaded_for = Some(action);
    state.command_capture_slot = None;
    state.command_edit_error = None;
    state.command_edit_notice = None;
}

pub(crate) fn apply_command_editor(state: &mut PreferencesState, action: KeyAction) {
    let deduped = match parse_command_chord_inputs_for_editor(action, &state.command_chord_inputs) {
        Ok(chords) => chords,
        Err(message) => {
            state.command_edit_error = Some(message);
            return;
        }
    };
    if deduped.is_empty() {
        state.settings.keymap.disable_action(action);
    } else {
        state.settings.keymap.set_override_chords(action, deduped);
    }
    state.command_edit_loaded_for = None;
    state.command_capture_slot = None;
    state.command_edit_error = None;
    state.command_edit_notice = Some("キー割り当てを保存しました。".to_string());
}

pub(crate) fn parse_command_chord_inputs_for_editor(
    action: KeyAction,
    inputs: &[String; 3],
) -> Result<Vec<Chord>, String> {
    let mut deduped = Vec::new();
    for input in inputs
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
    {
        match parse_chord_for_action(action, &input) {
            Ok(Some(chord)) => {
                if !deduped.contains(&chord) {
                    deduped.push(chord);
                }
            }
            Ok(None) => {}
            Err(err) => {
                return Err(format!("{input}: {err}"));
            }
        }
    }
    Ok(deduped.into_iter().take(3).collect())
}

pub(crate) fn poll_command_chord_capture(
    ctx: &egui::Context,
    action: KeyAction,
    keyboard_capture_blocked: bool,
) -> Option<Result<String, String>> {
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
                result = Some(Err(format!(
                    "このキーは割り当て対象外です: VK=0x{:02X}, scan=0x{:02X}",
                    edge.virtual_key, edge.scan_code
                )));
                return true;
            };
            if name == KeyName::Esc {
                result = Some(Err("キー入力待ちをキャンセルしました。".to_string()));
                return true;
            }
            let chord = Chord::new(edge.ctrl, edge.shift, edge.alt, name);
            let label = chord.display_name();
            result = Some(parse_chord_for_action(action, &label).map(|_| label));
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
                result = Some(Err("キー入力待ちをキャンセルしました。".to_string()));
                return false;
            }
            let Some(name) = KeyName::from_egui(*key) else {
                result = Some(Err(format!("このキーは割り当て対象外です: {key:?}")));
                return false;
            };
            let chord = Chord::new(modifiers.ctrl, modifiers.shift, modifiers.alt, name);
            let label = chord.display_name();
            result = Some(parse_chord_for_action(action, &label).map(|_| label));
            false
        });
        result
    })
}

#[cfg(windows)]
pub(crate) fn is_win32_modifier_key(virtual_key: u32) -> bool {
    matches!(virtual_key, 0x10 | 0x11 | 0x12 | 0xA0..=0xA5)
}

pub(crate) fn command_action_matches_filter(action: KeyAction, filter: &str) -> bool {
    operation_text_matches_filter(
        &compact_key_action_label(action),
        key_action_detail_label(action),
        key_action_context_label(action),
        filter,
    ) || operation_text_matches_filter(
        "",
        "",
        operation_keyboard_context_filter_label(operation_keyboard_context_filter_for_context(
            action.context(),
        )),
        filter,
    )
}

pub(crate) fn operation_text_matches_filter(
    label: &str,
    description: &str,
    context: &str,
    filter: &str,
) -> bool {
    let filter = filter.trim().to_ascii_lowercase();
    if filter.is_empty() {
        return true;
    }
    label.to_ascii_lowercase().contains(&filter)
        || description.to_ascii_lowercase().contains(&filter)
        || context.to_ascii_lowercase().contains(&filter)
}

pub(crate) fn command_key_labels_match_filter(labels: &[String], filter: &str) -> bool {
    let filter = filter.trim().to_ascii_lowercase();
    if filter.is_empty() {
        return true;
    }
    labels
        .iter()
        .any(|label| label.to_ascii_lowercase().contains(&filter))
}

pub(crate) fn conflicted_actions(conflicts: &[BindingConflict]) -> HashSet<KeyAction> {
    let mut actions = HashSet::new();
    for conflict in conflicts {
        actions.insert(conflict.action);
        if let Some(other) = conflict.other_action {
            actions.insert(other);
        }
    }
    actions
}

pub(crate) fn binding_conflict_kind_label(kind: BindingConflictKind) -> &'static str {
    match kind {
        BindingConflictKind::Hard => "同じ文脈",
        BindingConflictKind::ActiveOverlap => "同時有効",
        BindingConflictKind::TriggerMismatch => "種類違い",
        BindingConflictKind::Reserved => "固定キー",
    }
}

pub(crate) fn binding_conflict_kind_help(kind: BindingConflictKind) -> &'static str {
    match kind {
        BindingConflictKind::Hard => {
            "同じ文脈の操作に同じキーが割り当てられています。同時には使い分けできないため、処理順で先に判定された操作が優先されます。"
        }
        BindingConflictKind::ActiveOverlap => {
            "別の文脈の操作ですが、同じ画面で同時に有効になる可能性があります。必要に応じて片方を別キーに変更してください。"
        }
        BindingConflictKind::TriggerMismatch => {
            "同じキーが、押下・長押し・修飾キー長押しなど別の種類の入力に割り当てられています。意図しない反応になる場合があります。"
        }
        BindingConflictKind::Reserved => {
            "解除できない固定操作と同じキーへの割り当てです。競合をなくすには、割り当てた側を変更または解除してください。競合したまま使う場合、どちらが動くかは処理順で決まり、画面によって異なります。"
        }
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
                        "編集モードのリング割り当ては未対応です。ジェスチャを使ってください。",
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
        format!("{} / 右ドラッグ", context.label())
    });
    settings.set_right_drag_mode(context, mode);
}

pub(crate) fn viewer_short_right_click_combo(
    ui: &mut egui::Ui,
    settings: &mut RingShortcutSettings,
    context: RightDragContext,
) {
    let Some(mut action) = settings.viewer_short_right_click_action(context) else {
        return;
    };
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
        format!("{} / 右クリック短押し", context.label())
    });
    settings.set_viewer_short_right_click_action(context, action);
}

pub(crate) fn gamepad_layout_preview(ui: &mut egui::Ui, context: RingShortcutContext) {
    ui.group(|ui| {
        ui.label(egui::RichText::new("ゲームパッド固定ボタン").strong());
        ui.small("固定ボタンは既定動作で使い、下の X+方向リングだけ編集できます。");
        ui.add_space(4.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                gamepad_fixed_button_label(
                    ui,
                    "LT",
                    gamepad_left_trigger_label(context),
                    gamepad_trigger_tooltip(context, false),
                );
                gamepad_fixed_button_label(
                    ui,
                    "LB",
                    "前フォルダ",
                    "前のフォルダへ移動します。",
                );
                ui.add_space(4.0);
                ui.label(egui::RichText::new("方向 / 左スティック").strong().size(11.0));
                gamepad_dpad_preview(ui, context);
            });

            ui.add_space(16.0);
            ui.vertical(|ui| {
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
                        "お気に入り",
                        "お気に入りの移動パネルを開きます。",
                    );
                });
                ui.add_space(8.0);
                ui.add_sized(
                    [204.0, 88.0],
                    egui::Label::new(
                        egui::RichText::new("X 単体\nピッカーパネル\n\nX+方向は下のリング設定")
                            .size(11.0),
                    )
                    .wrap()
                    .selectable(false),
                )
                .on_hover_text("X を方向入力なしで離すとピッカーパネルを開きます。X+方向リングは下の 8 方向スロットで編集します。");
            });

            ui.add_space(16.0);
            ui.vertical(|ui| {
                gamepad_fixed_button_label(
                    ui,
                    "RT",
                    gamepad_right_trigger_label(context),
                    gamepad_trigger_tooltip(context, true),
                );
                gamepad_fixed_button_label(
                    ui,
                    "RB",
                    "次フォルダ",
                    "次のフォルダへ移動します。",
                );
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
            });
        });
    });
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
        [84.0, 40.0],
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

pub(crate) fn direction_short_label(direction: RingDirection) -> &'static str {
    match direction {
        RingDirection::Up => "↑",
        RingDirection::UpRight => "↗",
        RingDirection::Right => "→",
        RingDirection::DownRight => "↘",
        RingDirection::Down => "↓",
        RingDirection::DownLeft => "↙",
        RingDirection::Left => "←",
        RingDirection::UpLeft => "↖",
    }
}

pub(crate) fn gamepad_direction_tooltip(
    context: RingShortcutContext,
    direction: &str,
) -> &'static str {
    match context {
        RingShortcutContext::Grid => {
            "サムネイル一覧ではカーソルを移動します。X を押しながら入力すると X+方向リングになります。"
        }
        RingShortcutContext::ImageFullscreen => {
            "画像フルスクリーンでは前後移動や連続読書スクロールに使います。X を押しながら入力すると X+方向リングになります。"
        }
        RingShortcutContext::VideoFullscreen => match direction {
            "左" | "右" => {
                "動画フルスクリーンではシークに使います。X を押しながら入力すると X+方向リングになります。"
            }
            _ => {
                "動画フルスクリーンでは前後ファイル移動に使います。X を押しながら入力すると X+方向リングになります。"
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
        RingShortcutContext::Grid => "サムネイル一覧ではスクロールに使います。",
        RingShortcutContext::ImageFullscreen => "画像フルスクリーンではズームに使います。",
        RingShortcutContext::VideoFullscreen if right => {
            "動画フルスクリーンでは右方向シークに使います。"
        }
        RingShortcutContext::VideoFullscreen => "動画フルスクリーンでは左方向シークに使います。",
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
        RingShortcutContext::Grid => "サムネイル一覧では未使用です。",
        RingShortcutContext::ImageFullscreen => "画像フルスクリーンではズームに使います。",
        RingShortcutContext::VideoFullscreen => "動画フルスクリーンでは未使用です。",
    }
}
