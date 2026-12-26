//! 操作カスタマイズ設定の共有形式と差分計算。
//!
//! ファイル I/O や App 状態に依存せず、JSON 文字列と `Settings` の間の変換、
//! 取り込み値の正規化、実効キー割り当ての差分だけを扱う。

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::context_menu_model::{
    ContextMenuItemId, ContextMenuLayoutSettings, ContextMenuOrderSettings, ContextMenuParentId,
    ContextMenuSeparatorBefore, ContextMenuSeparatorSettings,
};
use crate::keymap::{
    KeyAction, Keymap, KeymapSettings, MenuCommandId, MenuCommandOrderSettings, MenuLayoutSettings,
    TopMenuId, menu_command_can_be_hidden, menu_command_spec,
};
use crate::ring_shortcut::RingShortcutSettings;
use crate::settings::{FullscreenPrimaryClickMode, Settings};

pub const OPERATION_CUSTOMIZE_FORMAT: &str = "mimageviewer.operation-customize";
pub const OPERATION_CUSTOMIZE_FORMAT_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationCustomizeBundle {
    pub format: String,
    pub format_version: u32,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub keymap: KeymapSettings,
    #[serde(default)]
    pub ring_shortcuts: RingShortcutSettings,
    #[serde(default)]
    pub menu_layout: MenuLayoutSettings,
    #[serde(default)]
    pub context_menu_layout: ContextMenuLayoutSettings,
    /// ゲームパッドからの操作を受け付けるか。
    ///
    /// **既定を `true` にする関数を明示する。**`#[serde(default)]` だと bool の
    /// 既定は `false` なので、この項目を知らない頃に書き出した bundle を取り込むと、
    /// 利用者が触ってもいないのにゲームパッドが無効になる。
    #[serde(default = "default_gamepad_enabled")]
    pub gamepad_enabled: bool,
    #[serde(default)]
    pub fullscreen_primary_click: FullscreenPrimaryClickMode,
}

fn default_gamepad_enabled() -> bool {
    true
}

impl OperationCustomizeBundle {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            format: OPERATION_CUSTOMIZE_FORMAT.to_string(),
            format_version: OPERATION_CUSTOMIZE_FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            exported_at: utc_now_iso8601(),
            label: None,
            keymap: settings.keymap.clone(),
            ring_shortcuts: settings.ring_shortcuts.clone(),
            menu_layout: settings.menu_layout.clone(),
            context_menu_layout: settings.context_menu_layout.clone(),
            gamepad_enabled: settings.gamepad_enabled,
            fullscreen_primary_click: settings.fullscreen_primary_click,
        }
    }

    pub fn defaults() -> Self {
        Self {
            format: OPERATION_CUSTOMIZE_FORMAT.to_string(),
            format_version: OPERATION_CUSTOMIZE_FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            exported_at: utc_now_iso8601(),
            label: Some("??".to_string()),
            keymap: KeymapSettings::default(),
            ring_shortcuts: RingShortcutSettings::clean_install_defaults(),
            menu_layout: MenuLayoutSettings::default(),
            context_menu_layout: ContextMenuLayoutSettings::default(),
            gamepad_enabled: default_gamepad_enabled(),
            fullscreen_primary_click: FullscreenPrimaryClickMode::default(),
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        let label = label.into().trim().to_string();
        self.label = (!label.is_empty()).then_some(label);
        self
    }

    pub fn apply_to(&self, settings: &mut Settings) {
        settings.keymap = self.keymap.clone();
        settings.ring_shortcuts = self.ring_shortcuts.clone();
        settings.menu_layout = self.menu_layout.clone();
        settings.context_menu_layout = self.context_menu_layout.clone();
        settings.gamepad_enabled = self.gamepad_enabled;
        settings.fullscreen_primary_click = self.fullscreen_primary_click;
    }

    /// Classify every bundle field at the boundary between the two dialogs.
    /// No `..`: adding a field must also decide which dialog owns it.
    pub(crate) fn with_preferences_owned_settings(mut self, preferences: &Settings) -> Self {
        let Self {
            // Export metadata does not participate in dialog commits.
            format: _,
            format_version: _,
            app_version: _,
            exported_at: _,
            label: _,
            // Operation Customize owns these: Preferences inherits live values.
            // On an Operation Customize commit, the caller resolves each group
            // against its initial/live values (imports/reset can replace live).
            // Ring's shared normal-wheel triple is resolved independently.
            keymap: _,
            ring_shortcuts: _,
            gamepad_enabled: _,
            // Shared with Preferences imports / AI: the caller resolves
            // initial/edited/live before committing either dialog's draft.
            fullscreen_primary_click: _,
            // Preferences owns these even when Operation Customize commits.
            menu_layout,
            context_menu_layout,
        } = &mut self;
        menu_layout.clone_from(&preferences.menu_layout);
        context_menu_layout.clone_from(&preferences.context_menu_layout);
        self
    }

    /// Compare settings, excluding export metadata, seen hints and normalization-only changes.
    #[cfg(test)]
    pub(crate) fn settings_eq(&self, other: &Self) -> bool {
        let mut left = self.clone();
        let mut right = other.clone();
        left.format.clone_from(&right.format);
        left.format_version = right.format_version;
        left.app_version.clone_from(&right.app_version);
        left.exported_at.clone_from(&right.exported_at);
        left.label.clone_from(&right.label);
        left.ring_shortcuts.sanitize();
        right.ring_shortcuts.sanitize();
        left.ring_shortcuts = ring_settings_for_comparison(&left.ring_shortcuts);
        right.ring_shortcuts = ring_settings_for_comparison(&right.ring_shortcuts);
        left == right
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedImport {
    pub bundle: OperationCustomizeBundle,
    pub warnings: Vec<String>,
    pub ignored_items: usize,
}

#[derive(Debug)]
pub enum ImportError {
    Json(serde_json::Error),
    WrongFormat(String),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(error) => write!(f, "JSON を読み取れませんでした: {error}"),
            Self::WrongFormat(format) => {
                write!(f, "操作カスタマイズ用のファイルではありません: {format}")
            }
        }
    }
}

impl std::error::Error for ImportError {}

impl From<serde_json::Error> for ImportError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

pub fn to_json(bundle: &OperationCustomizeBundle) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(bundle).map(|mut json| {
        json.push('\n');
        json
    })
}

pub fn parse_json(json: &str) -> Result<ParsedImport, ImportError> {
    parse_json_with_screens(json, crate::assigned_route::NEW_ASSIGNMENT_SCREENS)
}
pub fn parse_json_with_screens(
    json: &str,
    opened: &[crate::keymap::OperationScreenId],
) -> Result<ParsedImport, ImportError> {
    let mut bundle: OperationCustomizeBundle = serde_json::from_str(json)?;
    if bundle.format != OPERATION_CUSTOMIZE_FORMAT {
        return Err(ImportError::WrongFormat(bundle.format));
    }

    let mut warnings = Vec::new();
    let mut ignored_items = 0;
    if bundle.format_version != OPERATION_CUSTOMIZE_FORMAT_VERSION {
        warnings.push(format!(
            "ファイル形式の版が異なります (ファイル: {}, 対応: {})。読み取れる項目だけ取り込みます。",
            bundle.format_version, OPERATION_CUSTOMIZE_FORMAT_VERSION
        ));
    }
    if !bundle.app_version.is_empty() && bundle.app_version != env!("CARGO_PKG_VERSION") {
        warnings.push(format!(
            "別のアプリ版で作成されたファイルです ({} -> {})。",
            bundle.app_version,
            env!("CARGO_PKG_VERSION")
        ));
    }

    let parsed_keymap = Keymap::from_settings(&bundle.keymap);
    warnings.extend(parsed_keymap.warnings().iter().cloned());
    let original_override_count = bundle.keymap.overrides.len();
    let canonical_keymap = KeymapSettings::from_keymap(&parsed_keymap);
    let mut ordered_overrides = Vec::with_capacity(canonical_keymap.overrides.len());
    for (index, input) in bundle.keymap.overrides.iter().enumerate() {
        let Some(action) = KeyAction::parse_ini_name(&input.action) else {
            continue;
        };
        let is_last_for_action = !bundle.keymap.overrides[index + 1..]
            .iter()
            .any(|later| KeyAction::parse_ini_name(&later.action) == Some(action));
        if !is_last_for_action {
            continue;
        }
        if let Some(canonical) = canonical_keymap
            .overrides
            .iter()
            .find(|candidate| candidate.action == action.ini_name())
        {
            ordered_overrides.push(canonical.clone());
        }
    }
    ignored_items += original_override_count.saturating_sub(ordered_overrides.len());
    bundle.keymap.overrides = ordered_overrides;

    let mut original_ring = bundle.ring_shortcuts.clone();
    // Migration discards shadowed/empty rows, rather than replacing them with
    // standard actions. Unknown/unsupported actions still count as before.
    for &context in crate::ring_shortcut::RightDragContext::all() {
        let unset = match context {
            crate::ring_shortcut::RightDragContext::Grid => original_ring.right_drag_grid.is_none(),
            crate::ring_shortcut::RightDragContext::ImageFullscreen => {
                original_ring.right_drag_image.is_none()
            }
            crate::ring_shortcut::RightDragContext::VideoFullscreen => {
                original_ring.right_drag_video.is_none()
            }
            crate::ring_shortcut::RightDragContext::EditMode => {
                original_ring.right_drag_edit.is_none()
            }
        };
        if unset {
            original_ring.set_right_drag_mode(context, original_ring.right_drag_mode(context));
        }
    }
    crate::assigned_route::canonicalize_assignments(&mut original_ring, opened);
    bundle.ring_shortcuts.sanitize_with_screens(opened);
    let changed = gesture_replacement_count(&original_ring, &bundle.ring_shortcuts)
        + nongesture_change_count(&original_ring, &bundle.ring_shortcuts);
    if changed != 0 {
        ignored_items += changed;
        warnings.push(format!(
            "対応していないリング/マウス設定を {changed} 件、標準値へ置き換えました。"
        ));
    }

    let (menu_layout, menu_warnings, ignored_menu_items) =
        sanitize_menu_layout(&bundle.menu_layout);
    bundle.menu_layout = menu_layout;
    warnings.extend(menu_warnings);
    ignored_items += ignored_menu_items;

    let (context_menu_layout, context_menu_warnings, ignored_context_menu_items) =
        sanitize_context_menu_layout(&bundle.context_menu_layout);
    bundle.context_menu_layout = context_menu_layout;
    warnings.extend(context_menu_warnings);
    ignored_items += ignored_context_menu_items;

    Ok(ParsedImport {
        bundle,
        warnings,
        ignored_items,
    })
}

fn sanitize_menu_layout(input: &MenuLayoutSettings) -> (MenuLayoutSettings, Vec<String>, usize) {
    let mut warnings = Vec::new();
    let mut ignored = 0;

    let mut seen_top = HashSet::new();
    let top_menu_order = input
        .top_menu_order
        .iter()
        .filter_map(|name| match TopMenuId::parse_stable_name(name) {
            Some(id) if seen_top.insert(id) => Some(id.stable_name().to_string()),
            Some(_) => {
                ignored += 1;
                warnings.push(format!("重複したメニュー項目 '{name}' を無視しました。"));
                None
            }
            None => {
                ignored += 1;
                warnings.push(format!("未知のメニュー '{name}' を無視しました。"));
                None
            }
        })
        .collect();

    let mut seen_parents = HashSet::new();
    let mut command_order = Vec::new();
    for group in &input.command_order {
        let Some(parent) = TopMenuId::parse_stable_name(&group.parent) else {
            ignored += 1;
            warnings.push(format!(
                "未知のメニュー '{}' を無視しました。",
                group.parent
            ));
            continue;
        };
        if !seen_parents.insert(parent) {
            ignored += 1;
            warnings.push(format!(
                "重複したメニュー順序 '{}' を無視しました。",
                group.parent
            ));
            continue;
        }
        let mut seen_commands = HashSet::new();
        let commands = group
            .commands
            .iter()
            .filter_map(|name| {
                let Some(id) = MenuCommandId::parse_stable_name(name) else {
                    ignored += 1;
                    warnings.push(format!("未知のメニュー操作 '{name}' を無視しました。"));
                    return None;
                };
                if menu_command_spec(id).is_none_or(|spec| spec.parent != parent) {
                    ignored += 1;
                    warnings.push(format!(
                        "別のメニューに属する操作 '{name}' を無視しました。"
                    ));
                    return None;
                }
                if !seen_commands.insert(id) {
                    ignored += 1;
                    warnings.push(format!("重複したメニュー項目 '{name}' を無視しました。"));
                    return None;
                }
                Some(id.stable_name().to_string())
            })
            .collect();
        command_order.push(MenuCommandOrderSettings {
            parent: parent.stable_name().to_string(),
            commands,
        });
    }

    let mut seen_hidden = HashSet::new();
    let hidden_commands = input
        .hidden_commands
        .iter()
        .filter_map(|name| {
            let Some(id) = MenuCommandId::parse_stable_name(name) else {
                ignored += 1;
                warnings.push(format!("未知の非表示操作 '{name}' を無視しました。"));
                return None;
            };
            if !menu_command_can_be_hidden(id) {
                ignored += 1;
                warnings.push(format!("非表示にできない操作 '{name}' を無視しました。"));
                return None;
            }
            if !seen_hidden.insert(id) {
                ignored += 1;
                warnings.push(format!("重複した非表示操作 '{name}' を無視しました。"));
                return None;
            }
            Some(id.stable_name().to_string())
        })
        .collect();

    (
        MenuLayoutSettings {
            top_menu_order,
            command_order,
            hidden_commands,
        },
        warnings,
        ignored,
    )
}

fn sanitize_context_menu_layout(
    input: &ContextMenuLayoutSettings,
) -> (ContextMenuLayoutSettings, Vec<String>, usize) {
    let mut warnings = Vec::new();
    let mut ignored = 0;
    let mut seen_parents = HashSet::new();
    let mut order = Vec::new();
    for group in &input.order {
        let Some(parent) = ContextMenuParentId::parse_stable_name(&group.parent) else {
            ignored += 1;
            warnings.push(format!(
                "未知の右クリックメニュー階層 '{}' を無視しました。",
                group.parent
            ));
            continue;
        };
        if !seen_parents.insert(parent) {
            ignored += 1;
            warnings.push(format!(
                "重複した右クリックメニュー順序 '{}' を無視しました。",
                group.parent
            ));
            continue;
        }
        let mut seen_items = HashSet::new();
        let items = group
            .items
            .iter()
            .filter_map(|name| {
                let Some(item) = ContextMenuItemId::parse_stable_name(name) else {
                    ignored += 1;
                    warnings.push(format!(
                        "未知の右クリックメニュー項目 '{name}' を無視しました。"
                    ));
                    return None;
                };
                if item.parent() != parent {
                    ignored += 1;
                    warnings.push(format!(
                        "別の階層に属する右クリックメニュー項目 '{name}' を無視しました。"
                    ));
                    return None;
                }
                if !seen_items.insert(item) {
                    ignored += 1;
                    warnings.push(format!(
                        "重複した右クリックメニュー項目 '{name}' を無視しました。"
                    ));
                    return None;
                }
                Some(item.stable_name().to_string())
            })
            .collect();
        order.push(ContextMenuOrderSettings {
            parent: parent.stable_name().to_string(),
            items,
        });
    }

    let mut seen_hidden = HashSet::new();
    let hidden_items = input
        .hidden_items
        .iter()
        .filter_map(|name| {
            let Some(item) = ContextMenuItemId::parse_stable_name(name) else {
                ignored += 1;
                warnings.push(format!(
                    "未知の非表示右クリックメニュー項目 '{name}' を無視しました。"
                ));
                return None;
            };
            if !seen_hidden.insert(item) {
                ignored += 1;
                warnings.push(format!(
                    "重複した非表示右クリックメニュー項目 '{name}' を無視しました。"
                ));
                return None;
            }
            Some(item.stable_name().to_string())
        })
        .collect();

    let mut seen_separators = HashSet::new();
    let separators = input
        .separators
        .iter()
        .filter_map(|entry| {
            let Some(item) = ContextMenuItemId::parse_stable_name(&entry.item) else {
                ignored += 1;
                warnings.push(format!(
                    "未知の区切り線右クリックメニュー項目 '{}' を無視しました。",
                    entry.item
                ));
                return None;
            };
            if !seen_separators.insert(item) {
                ignored += 1;
                warnings.push(format!(
                    "重複した区切り線右クリックメニュー項目 '{}' を無視しました。",
                    entry.item
                ));
                return None;
            }
            (entry.before != ContextMenuSeparatorBefore::Inherit).then(|| {
                ContextMenuSeparatorSettings {
                    item: item.stable_name().to_string(),
                    before: entry.before,
                }
            })
        })
        .collect();

    (
        ContextMenuLayoutSettings {
            order,
            hidden_items,
            separators,
        },
        warnings,
        ignored,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyDiffKind {
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyDiff {
    pub action: KeyAction,
    pub kind: KeyDiffKind,
    pub before: Vec<String>,
    pub after: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationDiff {
    pub key_changes: Vec<KeyDiff>,
    pub ring_change_count: usize,
    pub menu_change_count: usize,
    pub fullscreen_primary_click_change:
        Option<(FullscreenPrimaryClickMode, FullscreenPrimaryClickMode)>,
    pub gamepad_enabled_change: Option<(bool, bool)>,
}

impl OperationDiff {
    pub fn is_empty(&self) -> bool {
        self.key_changes.is_empty()
            && self.ring_change_count == 0
            && self.menu_change_count == 0
            && self.fullscreen_primary_click_change.is_none()
            && self.gamepad_enabled_change.is_none()
    }
}

pub fn diff(a: &OperationCustomizeBundle, b: &OperationCustomizeBundle) -> OperationDiff {
    let a_keymap = Keymap::from_settings(&a.keymap);
    let b_keymap = Keymap::from_settings(&b.keymap);
    let key_changes = KeyAction::all()
        .iter()
        .copied()
        .filter_map(|action| {
            let before_chords = a_keymap.effective_chords(action);
            let after_chords = b_keymap.effective_chords(action);
            if before_chords == after_chords {
                return None;
            }
            let kind = match (before_chords.is_empty(), after_chords.is_empty()) {
                (true, false) => KeyDiffKind::Added,
                (false, true) => KeyDiffKind::Removed,
                _ => KeyDiffKind::Changed,
            };
            Some(KeyDiff {
                action,
                kind,
                before: before_chords
                    .into_iter()
                    .map(|chord| chord.display_name())
                    .collect(),
                after: after_chords
                    .into_iter()
                    .map(|chord| chord.display_name())
                    .collect(),
            })
        })
        .collect();
    OperationDiff {
        key_changes,
        ring_change_count: structured_change_count(
            &ring_settings_for_comparison(&a.ring_shortcuts),
            &ring_settings_for_comparison(&b.ring_shortcuts),
        ),
        menu_change_count: structured_change_count(&a.menu_layout, &b.menu_layout)
            + structured_change_count(&a.context_menu_layout, &b.context_menu_layout),
        fullscreen_primary_click_change: (a.fullscreen_primary_click != b.fullscreen_primary_click)
            .then_some((a.fullscreen_primary_click, b.fullscreen_primary_click)),
        gamepad_enabled_change: (a.gamepad_enabled != b.gamepad_enabled)
            .then_some((a.gamepad_enabled, b.gamepad_enabled)),
    }
}

fn ring_settings_for_comparison(settings: &RingShortcutSettings) -> RingShortcutSettings {
    let mut settings = settings.clone();
    // Viewing a hint does not change an assignment. Keep the stored value for
    // export/import/reset, and ignore it only in customization comparisons.
    // mouse_nav_prompt_done still affects navigation setup and must be compared.
    settings.x_picker_hint_shown = false;
    settings
}

fn gesture_replacement_count(before: &RingShortcutSettings, after: &RingShortcutSettings) -> usize {
    use crate::ring_shortcut::*;
    fn rows(
        before: &[MouseGestureBinding],
        after: &[MouseGestureBinding],
        inheriting: bool,
    ) -> usize {
        let mut seen = HashSet::new();
        before
            .iter()
            .map(|row| {
                let Some(pattern) = normalize_mouse_gesture_pattern(row.pattern.clone()) else {
                    return 1;
                };
                if !seen.insert(pattern.clone())
                    || (!inheriting && row.action == RingActionId::None)
                {
                    return 0;
                }
                usize::from(
                    after
                        .iter()
                        .find(|r| r.pattern == pattern)
                        .map(|r| &r.action)
                        != Some(&row.action),
                )
            })
            .sum()
    }
    let base: usize = RightDragContext::all()
        .iter()
        .map(|&c| {
            rows(
                &before.mouse_gesture_profile(c).bindings,
                &after.mouse_gesture_profile(c).bindings,
                false,
            )
        })
        .sum();
    base + before
        .screens
        .iter()
        .map(|(name, b)| {
            rows(
                &b.gestures,
                after
                    .screens
                    .get(name)
                    .map_or(&[], |a| a.gestures.as_slice()),
                true,
            )
        })
        .sum::<usize>()
}
fn nongesture_change_count(before: &RingShortcutSettings, after: &RingShortcutSettings) -> usize {
    fn strip(settings: &RingShortcutSettings) -> serde_json::Value {
        let mut value = serde_json::to_value(settings).expect("serializable settings");
        let object = value.as_object_mut().unwrap();
        for name in [
            "mouse_gestures_grid",
            "mouse_gestures_image",
            "mouse_gestures_video",
            "mouse_gestures_edit",
        ] {
            object.remove(name);
        }
        if let Some(screens) = object.get_mut("screens").and_then(|v| v.as_object_mut()) {
            screens.retain(|_, v| {
                let fields = v.as_object_mut().unwrap();
                fields.remove("gestures");
                !fields.is_empty()
            });
            if screens.is_empty() {
                object.remove("screens");
            }
        }
        value
    }
    value_change_count(&strip(before), &strip(after))
}

fn structured_change_count<T: Serialize>(a: &T, b: &T) -> usize {
    let Ok(a) = serde_json::to_value(a) else {
        return 0;
    };
    let Ok(b) = serde_json::to_value(b) else {
        return 0;
    };
    value_change_count(&a, &b)
}

fn value_change_count(a: &serde_json::Value, b: &serde_json::Value) -> usize {
    if a == b {
        return 0;
    }
    match (a, b) {
        (serde_json::Value::Object(a), serde_json::Value::Object(b)) => {
            let keys: HashSet<_> = a.keys().chain(b.keys()).collect();
            keys.into_iter()
                .map(|key| match (a.get(key), b.get(key)) {
                    (Some(a), Some(b)) => value_change_count(a, b),
                    _ => 1,
                })
                .sum()
        }
        (serde_json::Value::Array(a), serde_json::Value::Array(b)) => {
            let shared = a.len().min(b.len());
            (0..shared)
                .map(|index| value_change_count(&a[index], &b[index]))
                .sum::<usize>()
                + a.len().abs_diff(b.len())
        }
        _ => 1,
    }
}

fn utc_now_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let (year, month, day, hour, minute, second) = unix_to_ymdhms(secs);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn unix_to_ymdhms(mut secs: u64) -> (u32, u32, u32, u32, u32, u32) {
    let second = (secs % 60) as u32;
    secs /= 60;
    let minute = (secs % 60) as u32;
    secs /= 60;
    let hour = (secs % 24) as u32;
    let mut days = secs / 24;
    let mut year = 1970;
    loop {
        let days_in_year = if is_leap_year(year) { 366 } else { 365 };
        if days < days_in_year {
            break;
        }
        days -= days_in_year;
        year += 1;
    }
    let month_days = [
        31,
        if is_leap_year(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1;
    let mut day = days as u32 + 1;
    for days_in_month in month_days {
        if day <= days_in_month {
            break;
        }
        day -= days_in_month;
        month += 1;
    }
    (year, month, day, hour, minute, second)
}

fn is_leap_year(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// この項目を知らない頃の bundle を取り込んでも、ゲームパッドを勝手に切らない。
    ///
    /// `#[serde(default)]` のままだと bool の既定は false なので、古い共有ファイルを
    /// 読み込んだだけで無効になる。利用者が触っていない設定を、取り込みが変えてはいけない。
    #[test]
    fn an_older_bundle_does_not_turn_the_gamepad_off() {
        let older = r#"{
            "format": "mimageviewer.operation-customize",
            "format_version": 1,
            "app_version": "3.4.0",
            "exported_at": "2026-09-01T00:00:00Z"
        }"#;
        let bundle: OperationCustomizeBundle = serde_json::from_str(older).unwrap();
        assert!(
            bundle.gamepad_enabled,
            "項目を持たない bundle は「有効のまま」と読む"
        );
        assert_eq!(
            bundle.context_menu_layout,
            ContextMenuLayoutSettings::default(),
            "旧 bundle に無い右クリック設定は置換契約どおり標準値として読む"
        );

        let mut settings = Settings::default();
        settings.gamepad_enabled = true;
        settings
            .context_menu_layout
            .set_visible(ContextMenuItemId::CopyPath, false);
        bundle.apply_to(&mut settings);
        assert!(settings.gamepad_enabled, "取り込みで無効へ倒れない");
        assert_eq!(
            settings.context_menu_layout,
            ContextMenuLayoutSettings::default()
        );
    }

    #[test]
    fn saved_group_ring_actions_survive_shared_import_sanitize_in_all_contexts() {
        use crate::ring_shortcut::{
            MouseGestureBinding, MouseGestureDirection, RightDragContext, RingShortcutContext,
        };
        let actions: Vec<_> = RingActionId::available_for_context(RingShortcutContext::Grid)
            .into_iter()
            .filter(|action| action.saved_group_key_action().is_some())
            .collect();
        assert_eq!(actions.len(), 44);
        for action in actions {
            let mut bundle = OperationCustomizeBundle::defaults();
            for &context in RingShortcutContext::all() {
                bundle
                    .ring_shortcuts
                    .profile_mut(context)
                    .slots
                    .fill(action.clone());
            }
            for &context in RightDragContext::all() {
                bundle
                    .ring_shortcuts
                    .mouse_gesture_profile_mut(context)
                    .bindings = vec![MouseGestureBinding {
                    pattern: vec![MouseGestureDirection::Up],
                    action: action.clone(),
                }];
            }
            let mouse = bundle
                .ring_shortcuts
                .mouse_button_profile_mut(RingShortcutContext::Grid);
            mouse.back = action.clone();
            mouse.forward = action.clone();
            mouse.middle = action.clone();
            let imported = parse_json(&to_json(&bundle).unwrap()).unwrap();
            assert_eq!(imported.ignored_items, 0, "{action:?}");
            assert_eq!(
                imported.bundle.ring_shortcuts, bundle.ring_shortcuts,
                "{action:?}"
            );
            let mut settings = Settings::default();
            imported.bundle.apply_to(&mut settings);
            assert_eq!(settings.ring_shortcuts, bundle.ring_shortcuts);
        }
    }

    /// 有効/無効は共有 bundle を往復しても保たれる。
    #[test]
    fn the_gamepad_switch_survives_a_bundle_round_trip() {
        let mut settings = Settings::default();
        settings.gamepad_enabled = false;
        let bundle = OperationCustomizeBundle::from_settings(&settings);
        assert!(!bundle.gamepad_enabled);

        let text = serde_json::to_string(&bundle).unwrap();
        let restored: OperationCustomizeBundle = serde_json::from_str(&text).unwrap();
        let mut applied = Settings::default();
        restored.apply_to(&mut applied);
        assert!(!applied.gamepad_enabled);
    }

    #[test]
    fn seekbar_wheel_bundle_round_trip_and_old_bundle_defaults() {
        let mut settings = Settings::default();
        settings
            .ring_shortcuts
            .set_seekbar_wheel_settings((true, 37));
        let bundle = OperationCustomizeBundle::from_settings(&settings);
        let wire = to_json(&bundle).unwrap();
        let imported = parse_json(&wire).unwrap();
        assert_eq!(imported.ignored_items, 0);
        let mut applied = Settings::default();
        imported.bundle.apply_to(&mut applied);
        assert_eq!(applied.ring_shortcuts.seekbar_wheel_settings(), (true, 37));
        let mut old: serde_json::Value = serde_json::from_str(&wire).unwrap();
        let ring = old["ring_shortcuts"].as_object_mut().unwrap();
        ring.remove("seekbar_wheel_reverse");
        ring.remove("seekbar_wheel_pixels");
        let old = parse_json(&serde_json::to_string(&old).unwrap()).unwrap();
        assert_eq!(old.ignored_items, 0);
        assert_eq!(
            old.bundle.ring_shortcuts.seekbar_wheel_settings(),
            (false, 5)
        );
        // Imported out-of-range widths remain lossless; input consumers clamp
        // their effective width, rather than mutating unrelated settings.
        for width in [0, u32::MAX] {
            settings
                .ring_shortcuts
                .set_seekbar_wheel_settings((true, width));
            let bundle = OperationCustomizeBundle::from_settings(&settings);
            let imported = parse_json(&to_json(&bundle).unwrap()).unwrap();
            assert_eq!(
                imported.bundle.ring_shortcuts.seekbar_wheel_settings(),
                (true, width)
            );
        }
    }

    #[test]
    fn video_normal_wheel_seek_settings_survive_bundle_export_import() {
        use crate::ring_shortcut::{VideoNormalWheelActionId, VideoNormalWheelSettings};

        let wheel = VideoNormalWheelSettings {
            action: VideoNormalWheelActionId::Seek,
            seek_secs: 7,
            alt_seek_secs: 43,
        };
        let mut settings = Settings::default();
        settings
            .ring_shortcuts
            .set_video_normal_wheel_settings(wheel);
        let bundle = OperationCustomizeBundle::from_settings(&settings);
        let imported = parse_json(&to_json(&bundle).unwrap()).unwrap();
        assert_eq!(imported.ignored_items, 0);
        assert_eq!(
            imported.bundle.ring_shortcuts.video_normal_wheel_settings(),
            wheel
        );
        let mut applied = Settings::default();
        imported.bundle.apply_to(&mut applied);
        assert_eq!(applied.ring_shortcuts.video_normal_wheel_settings(), wheel);
    }

    #[test]
    fn video_normal_wheel_old_bundle_keeps_action_and_defaults_both_seek_amounts() {
        use crate::ring_shortcut::{
            VIDEO_NORMAL_WHEEL_ALT_SEEK_DEFAULT_SECS, VIDEO_NORMAL_WHEEL_SEEK_DEFAULT_SECS,
            VideoNormalWheelActionId, VideoNormalWheelSettings,
        };

        for action in [
            VideoNormalWheelActionId::NavigateItems,
            VideoNormalWheelActionId::AdjustVolume,
        ] {
            let mut json = serde_json::to_value(OperationCustomizeBundle::defaults()).unwrap();
            let ring = json["ring_shortcuts"].as_object_mut().unwrap();
            ring.insert(
                "video_normal_wheel_action".into(),
                serde_json::json!(action),
            );
            ring.remove("video_normal_wheel_seek_secs");
            ring.remove("video_normal_wheel_alt_seek_secs");
            let imported = parse_json(&serde_json::to_string(&json).unwrap()).unwrap();
            assert_eq!(imported.ignored_items, 0);
            assert_eq!(
                imported.bundle.ring_shortcuts.video_normal_wheel_settings(),
                VideoNormalWheelSettings {
                    action,
                    seek_secs: VIDEO_NORMAL_WHEEL_SEEK_DEFAULT_SECS,
                    alt_seek_secs: VIDEO_NORMAL_WHEEL_ALT_SEEK_DEFAULT_SECS,
                }
            );
        }
    }

    #[test]
    fn primary_click_mode_survives_a_bundle_round_trip() {
        let mut settings = Settings::default();
        settings.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
        let bundle = OperationCustomizeBundle::from_settings(&settings);
        let json = to_json(&bundle).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["fullscreen_primary_click"],
            "double_click_close"
        );
        let imported = parse_json(&json).unwrap();
        assert_eq!(imported.bundle, bundle);
        let mut applied = Settings::default();
        imported.bundle.apply_to(&mut applied);
        assert_eq!(
            applied.fullscreen_primary_click,
            settings.fullscreen_primary_click
        );
    }

    #[test]
    fn an_older_bundle_resets_primary_click_mode_to_page_turn() {
        let mut json = serde_json::to_value(OperationCustomizeBundle::defaults()).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("fullscreen_primary_click");
        let imported = parse_json(&serde_json::to_string(&json).unwrap()).unwrap();
        let mut settings = Settings::default();
        settings.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
        imported.bundle.apply_to(&mut settings);
        assert_eq!(
            settings.fullscreen_primary_click,
            FullscreenPrimaryClickMode::PageTurn
        );
        assert_eq!(
            imported.bundle.format_version,
            OPERATION_CUSTOMIZE_FORMAT_VERSION
        );
    }

    #[test]
    fn unknown_primary_click_mode_is_an_import_error() {
        let mut json = serde_json::to_value(OperationCustomizeBundle::defaults()).unwrap();
        json["fullscreen_primary_click"] = serde_json::json!("future_click_mode");
        let error = parse_json(&serde_json::to_string(&json).unwrap()).unwrap_err();
        assert!(matches!(&error, ImportError::Json(_)));
        let message = error.to_string();
        assert!(message.contains("JSON を読み取れませんでした"));
        assert!(message.contains("future_click_mode"));
    }

    #[test]
    fn legacy_bundle_mouse_navigation_defaults_and_explicit_assignments_are_preserved() {
        let mut wire = serde_json::to_value(OperationCustomizeBundle::defaults()).unwrap();
        wire.as_object_mut().unwrap().remove("ring_shortcuts");
        let missing = parse_json(&serde_json::to_string(&wire).unwrap()).unwrap();
        assert_eq!(
            missing.bundle.ring_shortcuts,
            RingShortcutSettings::default()
        );
        assert!(!missing.bundle.ring_shortcuts.mouse_nav_prompt_done);
        let standard = OperationCustomizeBundle::defaults();
        assert!(standard.ring_shortcuts.mouse_nav_prompt_done);
        let missing_changes = diff(&standard, &missing.bundle);
        assert_eq!(missing_changes.ring_change_count, 1);
        assert!(missing_changes.key_changes.is_empty());
        assert_eq!(missing_changes.menu_change_count, 0);
        assert_eq!(missing_changes.gamepad_enabled_change, None);
        assert_eq!(missing_changes.fullscreen_primary_click_change, None);
        // The legacy acknowledgement is the only ring difference. Metadata
        // and normalization must not hide it from either comparison API.
        assert!(!standard.settings_eq(&missing.bundle));
        let mut acknowledged = missing.bundle.clone();
        acknowledged.ring_shortcuts.mouse_nav_prompt_done = true;
        assert!(diff(&standard, &acknowledged).is_empty());
        assert!(standard.settings_eq(&acknowledged));

        let mut customized = OperationCustomizeBundle::defaults();
        customized.ring_shortcuts.mouse_nav_prompt_done = false;
        customized.ring_shortcuts.mouse_buttons_grid.back = RingActionId::GridParentFolder;
        customized.ring_shortcuts.mouse_buttons_image.forward = RingActionId::ImageHome;
        customized.ring_shortcuts.mouse_buttons_video.middle = RingActionId::VideoMute;
        let parsed = parse_json(&serde_json::to_string(&customized).unwrap()).unwrap();
        assert_eq!(parsed.bundle.ring_shortcuts, customized.ring_shortcuts);
        let mut settings = Settings::default();
        parsed.bundle.apply_to(&mut settings);
        assert_eq!(settings.ring_shortcuts, customized.ring_shortcuts);
        let changes = diff(&OperationCustomizeBundle::defaults(), &parsed.bundle);
        assert!(changes.ring_change_count > 0);
        assert!(
            !parsed
                .bundle
                .settings_eq(&OperationCustomizeBundle::defaults())
        );
    }

    #[test]
    fn bundle_settings_eq_ignores_metadata_and_ring_normalization() {
        let original = OperationCustomizeBundle::defaults();
        let mut other = original.clone();
        other.format = "other".into();
        other.format_version += 1;
        other.app_version = "future".into();
        other.exported_at = "other time".into();
        other.label = Some("other label".into());
        other.ring_shortcuts.gamepad_ring_enabled = false;
        assert_ne!(original, other);
        assert!(original.settings_eq(&other));
        assert!(other.settings_eq(&original));
    }

    #[test]
    fn bundle_settings_eq_compares_every_customization_group() {
        let original = OperationCustomizeBundle::defaults();
        let mut changed = original.clone();
        changed.keymap.overrides = vec![binding("GridPin", &["Q"])];
        assert!(!original.settings_eq(&changed));
        changed = original.clone();
        changed.ring_shortcuts.mouse_ring_help_visible =
            !changed.ring_shortcuts.mouse_ring_help_visible;
        assert!(!original.settings_eq(&changed));
        changed = original.clone();
        changed
            .menu_layout
            .hidden_commands
            .push("SettingsOperationCustomize".into());
        assert!(!original.settings_eq(&changed));
        changed = original.clone();
        changed
            .context_menu_layout
            .set_visible(ContextMenuItemId::CopyPath, false);
        assert!(!original.settings_eq(&changed));
        changed = original.clone();
        changed.gamepad_enabled = false;
        assert!(!original.settings_eq(&changed));
        changed = original.clone();
        changed.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
        assert!(!original.settings_eq(&changed));
    }

    #[test]
    fn operation_comparisons_ignore_seen_hint_but_track_assignments_and_navigation_setup() {
        for hint_shown in [false, true] {
            let mut original = OperationCustomizeBundle::defaults();
            original.ring_shortcuts.x_picker_hint_shown = hint_shown;
            let mut changed = original.clone();
            changed.ring_shortcuts.x_picker_hint_shown = !hint_shown;
            assert_ne!(original, changed);
            assert_eq!(diff(&original, &changed).ring_change_count, 0);
            assert!(diff(&original, &changed).is_empty());
            assert!(original.settings_eq(&changed));
            assert!(changed.settings_eq(&original));

            changed.ring_shortcuts.mouse_buttons_grid.back = RingActionId::GridParentFolder;
            assert_eq!(diff(&original, &changed).ring_change_count, 1);
            assert!(!original.settings_eq(&changed));

            changed = original.clone();
            changed.ring_shortcuts.x_picker_hint_shown = !hint_shown;
            changed.ring_shortcuts.mouse_nav_prompt_done =
                !original.ring_shortcuts.mouse_nav_prompt_done;
            assert_eq!(diff(&original, &changed).ring_change_count, 1);
            assert!(!original.settings_eq(&changed));
        }
    }

    #[test]
    fn seen_hint_is_preserved_by_export_import_and_reset() {
        for hint_shown in [false, true] {
            let mut settings = Settings::default();
            settings.ring_shortcuts.x_picker_hint_shown = hint_shown;
            let exported = OperationCustomizeBundle::from_settings(&settings);
            assert_eq!(exported.ring_shortcuts.x_picker_hint_shown, hint_shown);
            let json = to_json(&exported).unwrap();
            let wire: serde_json::Value = serde_json::from_str(&json).unwrap();
            assert_eq!(wire["ring_shortcuts"]["x_picker_hint_shown"], hint_shown);
            let imported = parse_json(&json).unwrap().bundle;
            assert_eq!(imported.ring_shortcuts.x_picker_hint_shown, hint_shown);
            settings.ring_shortcuts.x_picker_hint_shown = !hint_shown;
            imported.apply_to(&mut settings);
            assert_eq!(settings.ring_shortcuts.x_picker_hint_shown, hint_shown);

            OperationCustomizeBundle::defaults().apply_to(&mut settings);
            assert!(!settings.ring_shortcuts.x_picker_hint_shown);
        }
    }
    use crate::keymap::{KeyBindingOverride, MenuCommandId};
    use crate::ring_shortcut::{RingActionId, ViewerShortRightClickAction};

    fn binding(action: &str, chords: &[&str]) -> KeyBindingOverride {
        KeyBindingOverride {
            action: action.to_string(),
            chords: chords.iter().map(|chord| (*chord).to_string()).collect(),
        }
    }

    #[test]
    fn tools_menu_v411_shared_import_migrates_before_sanitizing_and_roundtrips_new_settings() {
        let mut wire = serde_json::to_value(OperationCustomizeBundle::defaults()).unwrap();
        wire["app_version"] = serde_json::json!("4.11.0");
        wire["menu_layout"] =
            serde_json::from_str(crate::keymap::V411_MENU_LAYOUT_FIXTURE).unwrap();
        wire["keymap"]["overrides"] = serde_json::json!([{"action": "GridPin", "chords": ["F13"]}]);
        let imported = parse_json(&serde_json::to_string(&wire).unwrap()).unwrap();
        let mut expected: MenuLayoutSettings =
            serde_json::from_str(crate::keymap::V411_MENU_LAYOUT_FIXTURE).unwrap();
        // Existing import policy protects the Preferences entry from being hidden.
        expected
            .hidden_commands
            .retain(|name| name != "SettingsPreferences");
        assert_eq!(imported.bundle.menu_layout, expected);
        assert_eq!(
            imported.bundle.keymap.overrides[0],
            binding("GridPin", &["F13"])
        );
        let mut applied = Settings::default();
        imported.bundle.apply_to(&mut applied);
        assert_eq!(applied.menu_layout, expected);
        let mut customized = imported.bundle;
        customized.menu_layout.top_menu_order =
            vec!["Tools".into(), "Settings".into(), "Help".into()];
        customized
            .menu_layout
            .hidden_commands
            .push("VideoRegisterUpscale".into());
        customized
            .menu_layout
            .command_order
            .push(MenuCommandOrderSettings {
                parent: "Tools".into(),
                commands: vec!["ToolsShowCaptionProgress".into(), "ConvertToZip".into()],
            });
        assert_eq!(
            parse_json(&to_json(&customized).unwrap())
                .unwrap()
                .bundle
                .menu_layout,
            customized.menu_layout
        );
    }

    #[test]
    fn bundle_json_roundtrip_preserves_all_customization_groups_and_ignores_future_fields() {
        let mut settings = Settings::default();
        settings.keymap.legacy_ini_migration_done = true;
        settings.keymap.overrides = vec![
            binding("FsSlideshow", &["W"]),
            binding("GridPin", &["Ctrl+P"]),
        ];
        settings.menu_layout.hidden_commands = vec![
            MenuCommandId::SettingsOperationCustomize
                .stable_name()
                .to_string(),
        ];
        settings
            .context_menu_layout
            .set_visible(ContextMenuItemId::CopyPath, false);
        let mut context_order = settings
            .context_menu_layout
            .resolved_order(ContextMenuParentId::Root);
        context_order.swap(0, 1);
        settings
            .context_menu_layout
            .set_order(ContextMenuParentId::Root, &context_order);
        settings.context_menu_layout.set_separator_before(
            ContextMenuItemId::CopyFiles,
            ContextMenuSeparatorBefore::Present,
        );
        settings.ring_shortcuts.grid.slots[0] = RingActionId::CloseMainWindow;
        settings.ring_shortcuts.grid.slots[1] = RingActionId::GridScrollBottom;
        settings.ring_shortcuts.mouse_buttons_grid.middle = RingActionId::QuitApplication;
        settings.ring_shortcuts.short_right_click_image = ViewerShortRightClickAction::None;
        settings.ring_shortcuts.short_right_click_video = ViewerShortRightClickAction::ContextMenu;
        settings.ring_shortcuts.select_grid_item_on_right_drag_start = true;
        let original = OperationCustomizeBundle::from_settings(&settings).with_label("共有用");
        let mut json: serde_json::Value =
            serde_json::from_str(&to_json(&original).unwrap()).unwrap();
        json["future_field"] = serde_json::json!({"anything": true});
        let parsed = parse_json(&serde_json::to_string(&json).unwrap()).unwrap();

        assert_eq!(parsed.bundle, original);
        assert_eq!(
            parsed.bundle.ring_shortcuts.grid.slots[0],
            RingActionId::CloseMainWindow
        );
        assert_eq!(
            parsed.bundle.ring_shortcuts.grid.slots[1],
            RingActionId::GridScrollBottom
        );
        assert_eq!(
            parsed.bundle.ring_shortcuts.mouse_buttons_grid.middle,
            RingActionId::QuitApplication
        );
        assert_eq!(
            parsed.bundle.ring_shortcuts.short_right_click_image,
            ViewerShortRightClickAction::None
        );
        assert_eq!(
            parsed.bundle.ring_shortcuts.short_right_click_video,
            ViewerShortRightClickAction::ContextMenu
        );
        assert!(
            parsed
                .bundle
                .ring_shortcuts
                .select_grid_item_on_right_drag_start
        );
        assert_eq!(parsed.ignored_items, 0);
    }

    #[test]
    fn import_warns_and_skips_unknown_actions_and_invalid_chords() {
        let mut bundle = OperationCustomizeBundle::defaults();
        bundle.keymap.overrides = vec![
            binding("GridPin", &["Ctrl+P"]),
            binding("FutureAction", &["F24"]),
            binding("FsSlideshow", &["DefinitelyNotAKey"]),
        ];
        let parsed = parse_json(&to_json(&bundle).unwrap()).unwrap();
        assert_eq!(parsed.bundle.keymap.overrides.len(), 1);
        assert_eq!(parsed.bundle.keymap.overrides[0].action, "GridPin");
        assert_eq!(parsed.ignored_items, 2);
        assert!(
            parsed
                .warnings
                .iter()
                .any(|warning| warning.contains("FutureAction"))
        );
        assert!(
            parsed
                .warnings
                .iter()
                .any(|warning| warning.contains("DefinitelyNotAKey"))
        );
    }

    #[test]
    fn import_sanitizes_unknown_duplicate_and_wrong_parent_context_menu_ids() {
        let mut bundle = OperationCustomizeBundle::defaults();
        bundle.context_menu_layout = ContextMenuLayoutSettings {
            order: vec![
                ContextMenuOrderSettings {
                    parent: "Root".to_string(),
                    items: vec![
                        "CopyFiles".to_string(),
                        "FutureItem".to_string(),
                        "CopyFiles".to_string(),
                        "OpenWithAssociations".to_string(),
                        "OpenExternalToolSettings".to_string(),
                    ],
                },
                ContextMenuOrderSettings {
                    parent: "Root".to_string(),
                    items: vec!["CutFiles".to_string()],
                },
                ContextMenuOrderSettings {
                    parent: "FutureParent".to_string(),
                    items: Vec::new(),
                },
            ],
            hidden_items: vec![
                "CopyPath".to_string(),
                "CopyPath".to_string(),
                "FutureHidden".to_string(),
            ],
            separators: vec![
                ContextMenuSeparatorSettings {
                    item: "Rename".to_string(),
                    before: ContextMenuSeparatorBefore::Present,
                },
                ContextMenuSeparatorSettings {
                    item: "Rename".to_string(),
                    before: ContextMenuSeparatorBefore::Absent,
                },
                ContextMenuSeparatorSettings {
                    item: "FutureSeparator".to_string(),
                    before: ContextMenuSeparatorBefore::Present,
                },
                ContextMenuSeparatorSettings {
                    item: "CopyFiles".to_string(),
                    before: ContextMenuSeparatorBefore::Inherit,
                },
            ],
        };

        let parsed = parse_json(&to_json(&bundle).unwrap()).unwrap();
        assert_eq!(
            parsed.bundle.context_menu_layout,
            ContextMenuLayoutSettings {
                order: vec![ContextMenuOrderSettings {
                    parent: "Root".to_string(),
                    items: vec!["CopyFiles".to_string()],
                }],
                hidden_items: vec!["CopyPath".to_string()],
                separators: vec![ContextMenuSeparatorSettings {
                    item: "Rename".to_string(),
                    before: ContextMenuSeparatorBefore::Present,
                }],
            }
        );
        assert_eq!(parsed.ignored_items, 10);
        assert!(
            parsed
                .warnings
                .iter()
                .any(|warning| warning.contains("FutureItem"))
        );
        assert!(
            parsed
                .warnings
                .iter()
                .any(|warning| warning.contains("FutureSeparator"))
        );
        assert!(
            parsed
                .warnings
                .iter()
                .any(|warning| warning.contains("重複した区切り線"))
        );
        assert!(
            parsed
                .warnings
                .iter()
                .any(|warning| warning.contains("OpenWithAssociations")),
            "fixed dynamic slots are not importable as configurable item ids"
        );
    }

    #[test]
    fn effective_chord_diff_classifies_added_removed_changed_and_order_changes() {
        let defaults = OperationCustomizeBundle::defaults();
        let mut current = defaults.clone();
        current.keymap.overrides = vec![
            binding("GridToggleStackMode", &["Q"]),
            binding("FsSlideshow", &[]),
            binding("GridPin", &["Ctrl+P"]),
            binding("FsToggleMetadata", &["Tab", "I"]),
        ];
        let result = diff(&defaults, &current);
        for (action, kind) in [
            (KeyAction::GridToggleStackMode, KeyDiffKind::Added),
            (KeyAction::FsSlideshow, KeyDiffKind::Removed),
            (KeyAction::GridPin, KeyDiffKind::Changed),
        ] {
            assert_eq!(
                result
                    .key_changes
                    .iter()
                    .find(|change| change.action == action)
                    .unwrap()
                    .kind,
                kind
            );
        }
        assert!(
            result
                .key_changes
                .iter()
                .any(|change| change.action == KeyAction::FsToggleMetadata),
            "multiple chord order is significant"
        );
    }

    #[test]
    fn primary_click_only_diff_tracks_both_directions() {
        use FullscreenPrimaryClickMode::{DoubleClickClose, PageTurn};

        for (before, after) in [(PageTurn, DoubleClickClose), (DoubleClickClose, PageTurn)] {
            let mut current = OperationCustomizeBundle::defaults();
            current.fullscreen_primary_click = before;
            let mut imported = current.clone();
            imported.fullscreen_primary_click = after;
            let changes = diff(&current, &imported);
            assert!(!changes.is_empty());
            assert_eq!(
                changes.fullscreen_primary_click_change,
                Some((before, after))
            );
            assert_eq!(changes.gamepad_enabled_change, None);
            assert!(changes.key_changes.is_empty());
            assert_eq!(changes.ring_change_count, 0);
            assert_eq!(changes.menu_change_count, 0);
        }
    }

    #[test]
    fn gamepad_only_diff_tracks_both_directions() {
        for (before, after) in [(true, false), (false, true)] {
            let mut current = OperationCustomizeBundle::defaults();
            current.gamepad_enabled = before;
            let mut imported = current.clone();
            imported.gamepad_enabled = after;
            let changes = diff(&current, &imported);
            assert!(!changes.is_empty());
            assert_eq!(changes.gamepad_enabled_change, Some((before, after)));
            assert_eq!(changes.fullscreen_primary_click_change, None);
            assert!(changes.key_changes.is_empty());
            assert_eq!(changes.ring_change_count, 0);
            assert_eq!(changes.menu_change_count, 0);
        }
    }

    #[test]
    fn older_bundle_primary_click_reset_is_a_diff() {
        let imported =
            parse_json(r#"{"format":"mimageviewer.operation-customize","format_version":1}"#)
                .unwrap();
        // Compare with the same legacy ring baseline to isolate the click
        // reset. Missing ring acknowledgement versus the new-install standard
        // is a separate difference covered by the legacy bundle test.
        let mut current = imported.bundle.clone();
        current.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
        let changes = diff(&current, &imported.bundle);
        assert!(!changes.is_empty());
        assert_eq!(
            changes.fullscreen_primary_click_change,
            Some((
                FullscreenPrimaryClickMode::DoubleClickClose,
                FullscreenPrimaryClickMode::PageTurn
            ))
        );
        assert_eq!(changes.gamepad_enabled_change, None);
        assert!(changes.key_changes.is_empty());
        assert_eq!(changes.ring_change_count, 0);
        assert_eq!(changes.menu_change_count, 0);
    }

    #[test]
    fn operation_diff_covers_every_applied_bundle_setting() {
        let original = OperationCustomizeBundle::defaults();
        let serialized = serde_json::to_value(&original).unwrap();
        let metadata = [
            "format",
            "format_version",
            "app_version",
            "exported_at",
            "label",
        ];
        let mut before = Settings::default();
        original.apply_to(&mut before);
        let before = serde_json::to_value(before).unwrap();

        // Discover the groups from the wire schema so an added setting needs a fixture.
        // Every group still needs a customization change visible in diff. The
        // non-assignment x_picker_hint_shown exception is covered separately by
        // operation_comparisons_ignore_seen_hint_but_track_assignments_and_navigation_setup
        // and seen_hint_is_preserved_by_export_import_and_reset.
        for field in serialized.as_object().unwrap().keys() {
            if metadata.contains(&field.as_str()) {
                continue;
            }
            let mut changed = original.clone();
            match field.as_str() {
                "keymap" => changed.keymap.overrides = vec![binding("GridPin", &["Q"])],
                "ring_shortcuts" => changed.ring_shortcuts.mouse_ring_help_visible = false,
                "menu_layout" => changed
                    .menu_layout
                    .hidden_commands
                    .push("SettingsOperationCustomize".into()),
                "context_menu_layout" => changed
                    .context_menu_layout
                    .set_visible(ContextMenuItemId::CopyPath, false),
                "gamepad_enabled" => changed.gamepad_enabled = false,
                "fullscreen_primary_click" => {
                    changed.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose
                }
                _ => panic!("add an apply/diff fixture for bundle setting {field}"),
            }
            let mut applied = Settings::default();
            changed.apply_to(&mut applied);
            let applied = serde_json::to_value(applied).unwrap();
            let changed_fields: Vec<_> = applied
                .as_object()
                .unwrap()
                .keys()
                .filter(|key| applied[*key] != before[*key])
                .collect();
            assert_eq!(
                changed_fields,
                vec![field],
                "apply_to must change exactly {field}"
            );
            assert_eq!(
                applied[field],
                serde_json::to_value(&changed).unwrap()[field]
            );
            assert!(
                !diff(&original, &changed).is_empty(),
                "diff must include {field}"
            );
            assert!(
                !diff(&changed, &original).is_empty(),
                "reverse diff must include {field}"
            );
        }
    }

    #[test]
    fn operation_diff_ignores_export_metadata_when_settings_are_identical() {
        let original = OperationCustomizeBundle::defaults();
        let mut other = original.clone();
        other.format = "other".into();
        other.format_version += 1;
        other.app_version = "future".into();
        other.exported_at = "other time".into();
        other.label = Some("other label".into());
        assert!(diff(&original, &original).is_empty());
        assert!(diff(&original, &other).is_empty());
    }

    #[test]
    fn apply_replaces_only_operation_customization_fields() {
        let mut settings = Settings::default();
        settings.add_favorite("keep".to_string(), std::path::PathBuf::from(r"C:\keep"));
        settings.keymap.overrides = vec![binding("GridPin", &["Q"])];
        let mut imported = OperationCustomizeBundle::defaults();
        imported.keymap.overrides = vec![binding("FsSlideshow", &["W"])];
        imported
            .context_menu_layout
            .set_visible(ContextMenuItemId::Rename, false);
        imported.apply_to(&mut settings);
        assert_eq!(settings.keymap.overrides, imported.keymap.overrides);
        assert_eq!(settings.context_menu_layout, imported.context_menu_layout);
        assert_eq!(settings.favorites.len(), 1);
    }

    #[test]
    fn applying_defaults_resets_all_operation_customization_fields() {
        let mut settings = Settings::default();
        settings.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
        settings.keymap.overrides = vec![binding("GridPin", &["Q"])];
        settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::GridParentFolder;
        settings.ring_shortcuts.mouse_buttons_image.forward = RingActionId::ImageHome;
        settings.ring_shortcuts.mouse_buttons_video.middle = RingActionId::VideoMute;
        settings.ring_shortcuts.mouse_nav_prompt_done = false;
        settings.ring_shortcuts.mouse_ring_help_visible =
            !RingShortcutSettings::default().mouse_ring_help_visible;
        settings.menu_layout.hidden_commands = vec![
            MenuCommandId::SettingsOperationCustomize
                .stable_name()
                .to_string(),
        ];
        settings
            .context_menu_layout
            .set_visible(ContextMenuItemId::CopyPath, false);

        OperationCustomizeBundle::defaults().apply_to(&mut settings);

        assert_eq!(settings.keymap, KeymapSettings::default());
        assert_eq!(
            settings.fullscreen_primary_click,
            FullscreenPrimaryClickMode::PageTurn
        );
        assert_eq!(
            settings.ring_shortcuts,
            RingShortcutSettings::clean_install_defaults()
        );
        assert!(settings.ring_shortcuts.mouse_nav_prompt_done);
        for &context in crate::ring_shortcut::RingShortcutContext::all() {
            let buttons = settings.ring_shortcuts.mouse_button_profile(context);
            assert_eq!(buttons.back, RingActionId::GridHistoryBack);
            assert_eq!(buttons.forward, RingActionId::GridHistoryForward);
            assert_eq!(buttons.middle, RingActionId::None);
        }
        assert!(
            diff(
                &OperationCustomizeBundle::defaults(),
                &OperationCustomizeBundle::from_settings(&settings)
            )
            .is_empty()
        );
        assert_eq!(settings.menu_layout, MenuLayoutSettings::default());
        assert_eq!(
            settings.context_menu_layout,
            ContextMenuLayoutSettings::default()
        );
    }
}

#[cfg(test)]
mod redesign_1319_tests {
    use super::*;

    #[test]
    fn redesign_1319_shared_file_discards_shadowed_and_empty_rows_without_replacement_warnings() {
        let mut bundle = OperationCustomizeBundle::defaults();
        bundle.ring_shortcuts = crate::ring_shortcut::redesign_1319_tests::legacy_fixture();
        let imported = parse_json(&to_json(&bundle).unwrap()).unwrap();
        crate::ring_shortcut::redesign_1319_tests::assert_legacy_boundary(
            &bundle.ring_shortcuts,
            &imported.bundle.ring_shortcuts,
        );
        // A pure migration contains no unknown/unsupported actions: only hidden
        // second rows and explicit None may disappear without replacement warnings.
        for &context in crate::ring_shortcut::RightDragContext::all() {
            bundle
                .ring_shortcuts
                .mouse_gesture_profile_mut(context)
                .bindings = vec![
                crate::ring_shortcut::MouseGestureBinding::new(
                    vec![crate::ring_shortcut::MouseGestureDirection::Up],
                    crate::ring_shortcut::RingActionId::None,
                ),
                crate::ring_shortcut::MouseGestureBinding::new(
                    vec![crate::ring_shortcut::MouseGestureDirection::Up],
                    crate::ring_shortcut::RingActionId::CopyFiles,
                ),
            ];
        }
        let imported = parse_json(&to_json(&bundle).unwrap()).unwrap();
        assert_eq!(imported.ignored_items, 0);
        assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
        for &context in crate::ring_shortcut::RightDragContext::all() {
            assert!(
                imported
                    .bundle
                    .ring_shortcuts
                    .mouse_gesture_profile(context)
                    .bindings
                    .is_empty()
            );
        }
        bundle.ring_shortcuts.mouse_gestures_image.bindings[0].action =
            crate::ring_shortcut::RingActionId::Unknown("future_action".into());
        let imported = parse_json(&to_json(&bundle).unwrap()).unwrap();
        assert_eq!(imported.ignored_items, 1);
        assert!(
            imported
                .warnings
                .iter()
                .any(|w| w.contains("標準値へ置き換えました"))
        );
    }
}
