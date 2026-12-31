//! Portable, validated preferences. This module never serializes Settings as a whole.
//! Call the file and JSON functions on a worker; applying a parsed result only edits a draft.
use crate::settings::*;
use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use std::{
    collections::HashSet,
    fmt,
    fs::File,
    io::{Read, Write},
    path::Path,
};

const FORMAT: &str = "mimageviewer.preferences";
pub const MAX_PREFERENCES_BYTES: usize = 1024 * 1024;
const INVALID_ITEM: &str = "型、選択肢、範囲、または必須項目が正しくありません";

// Null means "use the reading step" only for this explicitly named item.
// Do not infer null acceptance from an item's Rust type.
fn accepts_null(key: &str) -> bool {
    key == "fullscreen_n_scroll_wrap_step_percent"
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferIssue {
    pub field: String,
    pub reason: String,
}
#[derive(Clone, Debug)]
pub struct ExportedPreferences {
    pub json: String,
    pub issues: Vec<TransferIssue>,
    pub item_count: usize,
}
/// An inexpensive owned capture of permitted values, suitable for sending to a worker.
#[derive(Clone, Debug)]
pub struct ExportSnapshot {
    values: Vec<Accepted>,
    consistent_still: bool,
}
#[derive(Clone, Debug)]
pub struct ParsedPreferences {
    accepted: Vec<Accepted>,
    pub issues: Vec<TransferIssue>,
    pub unknown_count: usize,
}
#[derive(Clone, Debug)]
pub struct ImportReport {
    pub accepted_count: usize,
    pub changed_fields: Vec<String>,
    pub issues: Vec<TransferIssue>,
    pub unknown_count: usize,
}

fn issue(label: &str) -> TransferIssue {
    TransferIssue {
        field: label.into(),
        reason: INVALID_ITEM.into(),
    }
}

// Check the JSON number before f32 rounding can move a value just outside the UI
// limits onto an endpoint. Display gives f32 constants their intended decimal limits.
fn raw_range(raw: &Value, min: impl fmt::Display, max: impl fmt::Display) -> bool {
    raw.as_f64().is_some_and(|value| {
        let min: f64 = min.to_string().parse().expect("numeric minimum");
        let max: f64 = max.to_string().parse().expect("numeric maximum");
        value.is_finite() && (min..=max).contains(&value)
    })
}

fn valid_upscale_select_slots(
    slots: &crate::ai::upscale_slots::UpscaleSelectSlots,
    _: &Value,
) -> bool {
    use crate::ai::upscale_slots::UpscaleSelectRule;
    // Unknown IDs survive transfers; rules cannot recurse into auto or slots.
    let valid_model = |model: &Option<String>| {
        model
            .as_deref()
            .is_none_or(|id| !id.is_empty() && id != "auto" && !id.starts_with("select:"))
    };
    slots.iter().flatten().all(|slot| match &slot.rule {
        UpscaleSelectRule::Size {
            at_least, below, ..
        } => valid_model(at_least) && valid_model(below),
        UpscaleSelectRule::ImageType {
            photo,
            illustration,
            comic,
            three_d,
        } => [photo, illustration, comic, three_d]
            .into_iter()
            .all(valid_model),
    })
}

fn valid_extensions(values: &Vec<String>, _: &Value) -> bool {
    let expected = default_image_ext_priority();
    let unique: HashSet<_> = values.iter().collect();
    values.len() == expected.len()
        && unique.len() == expected.len()
        && expected.iter().all(|value| unique.contains(value))
}

// Compare only recognized object children, but require every child represented by the
// current type. This bypasses serde(default), unknown-enum and normalization fallbacks.
fn canonical_shape(raw: &Value, canonical: &Value) -> bool {
    match (raw, canonical) {
        (Value::Object(raw), Value::Object(canonical)) => canonical
            .iter()
            .all(|(key, value)| raw.get(key).is_some_and(|raw| canonical_shape(raw, value))),
        (Value::Array(raw), Value::Array(canonical)) => {
            raw.len() == canonical.len()
                && raw
                    .iter()
                    .zip(canonical)
                    .all(|(raw, value)| canonical_shape(raw, value))
        }
        (Value::Number(_), Value::Number(_)) => true,
        _ => raw == canonical,
    }
}

fn validated<T: DeserializeOwned + Serialize>(
    raw: &Value,
    check: impl FnOnce(&T, &Value) -> bool,
) -> Option<T> {
    let value: T = serde_json::from_value(raw.clone()).ok()?;
    let canonical = serde_json::to_value(&value).ok()?;
    (canonical_shape(raw, &canonical) && check(&value, raw)).then_some(value)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum StillLock {
    None,
    BarOnly,
    BarAndStrip,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StillChrome {
    lock: StillLock,
    visible: bool,
}
fn valid_still(value: &StillChrome, _: &Value) -> bool {
    !matches!(value.lock, StillLock::BarAndStrip) || value.visible
}
fn still_chrome(settings: &Settings) -> StillChrome {
    StillChrome {
        lock: match settings.still_bottom_lock() {
            BottomBarLock::None => StillLock::None,
            BottomBarLock::BarOnly => StillLock::BarOnly,
            BottomBarLock::BarAndStrip => StillLock::BarAndStrip,
        },
        visible: settings.still_seek_strip_visible,
    }
}
fn set_still_chrome(settings: &mut Settings, value: &StillChrome) {
    settings.set_still_bottom_lock(match value.lock {
        StillLock::None => BottomBarLock::None,
        StillLock::BarOnly => BottomBarLock::BarOnly,
        StillLock::BarAndStrip => BottomBarLock::BarAndStrip,
    });
    settings.set_still_seek_strip_visible(value.visible);
}

macro_rules! transfer_get {
    ($s:expr, $f:ident, vst3_paths) => {
        stage1_vst3_paths($s)
    };
    ($s:expr, $f:ident, video_lock) => {
        stage1_video_lock($s)
    };
    ($s:expr, $f:ident, plain) => {
        $s.$f.clone()
    };
    ($s:expr, $f:ident, specified_scale) => {
        $s.common_fullscreen_specified_scale()
    };
    ($s:expr, $f:ident, archive) => {
        $s.archive_file_handling_resolved()
    };
}
macro_rules! transfer_set {
    ($s:expr, $f:ident, $v:expr, fit_mode) => {
        $s.$f = *$v;
        $s.margin_fit_enabled = matches!(*$v, FullscreenFitMode::MarginFit);
    };
    ($s:expr, $f:ident, $v:expr, vst3_paths) => {
        stage1_set_vst3_paths($s, $v)
    };
    ($s:expr, $f:ident, $v:expr, video_lock) => {
        stage1_set_video_lock($s, $v)
    };
    ($s:expr, $f:ident, $v:expr, specified_scale) => {
        $s.set_common_fullscreen_specified_scale(*$v)
    };
    ($s:expr, $f:ident, $v:expr, plain) => {
        $s.$f = $v.clone()
    };
    ($s:expr, $f:ident, $v:expr, archive) => {
        $s.set_archive_file_handling(*$v)
    };
    ($s:expr, $f:ident, $v:expr, video_loop) => {
        $s.$f = *$v;
        $s.video_loop = *$v != VideoLoopMode::Off;
    };
}
#[cfg(test)]
macro_rules! assert_excluded_field {
    ($before:expr, $after:expr, favorite_view_overlay) => {
        assert_eq!($before.favorite_view_overlay, $after.favorite_view_overlay);
    };
    ($before:expr, $after:expr, archive_convert_without_dialog) => {};
    ($before:expr, $after:expr, video_loop) => {};
    ($before:expr, $after:expr, margin_fit_enabled) => {
        // This excluded compatibility carrier follows an imported fit mode.
        if $before.margin_fit_enabled != $after.margin_fit_enabled {
            assert_eq!(
                $after.margin_fit_enabled,
                matches!($after.fullscreen_fit_mode, FullscreenFitMode::MarginFit)
            );
        }
    };
    ($before:expr, $after:expr, $field:ident) => {
        assert_eq!(
            serde_json::to_value(&$before.$field).unwrap(),
            serde_json::to_value(&$after.$field).unwrap(),
            "{}",
            stringify!($field)
        );
    };
}
pub(crate) mod stage1;
pub(crate) use stage1::*;

macro_rules! preferences_policy {
    // Keep the existing export entries unchanged. Marked exports share their
    // validator with import and Stage1, and also register a preferences anchor.
    (export { $($exports:tt)* }
     prefs_export { $( $field:ident : $ty:ty => @prefs($label:literal, $anchor:literal, $check:expr, $get:ident, $set:ident); )* }
     $($policy:tt)*) => {
        preferences_policy! {
            @normalized export {
                $($exports)*
                $( $field: $ty => ($label, $check, $get, $set); )*
            }
            anchors { $( ($field, $anchor), )* }
            $($policy)*
        }
    };
    (@normalized export { $( $field:ident : $ty:ty => ($label:literal, $check:expr, $get:ident, $set:ident); )* }
     anchors { $( ($marked_field:ident, $export_anchor:literal), )* }
     group { $($group_field:ident),+ }
     exclude { $( $excluded:ident => $( @prefs($plabel:literal, $anchor:literal, $pcheck:expr, $pget:ident, $pset:ident) )? $reason:literal; )* }) => {
        pub(crate) fn capture_stage1(settings: &Settings, favorite_overlay: bool, favorite_specified_scale: bool) -> Vec<Stage1Row> {
            let mut rows = Vec::new();
            $( rows.push(stage1_row(stringify!($field), $label, &transfer_get!(settings, $field, $get), $check)); )*
            rows.push(stage1_row("still_bottom_chrome", "静止画の下部バーとサムネイル列", &still_chrome(settings), valid_still));
            $( $( rows.push(stage1_row(stringify!($excluded), $plabel, &transfer_get!(settings, $excluded, $pget), $pcheck)); )? )*
            for row in &mut rows {
                row.overridden_by_favorite = match row.key.as_str() {
                    "grid_display_order" | "default_spread_mode" | "default_reading_flow" => favorite_overlay,
                    "fullscreen_specified_scale" => favorite_overlay && favorite_specified_scale,
                    _ => false,
                };
            }
            rows
        }
        pub(crate) fn stage1_changes(before: &Settings, after: &Settings, keys: &[String]) -> Vec<Stage1Change> {
            let before_rows = capture_stage1(before, false, false);
            let after_rows = capture_stage1(after, false, false);
            keys.iter().filter_map(|key| {
                let old = before_rows.iter().find(|r| &r.key == key)?;
                let new = after_rows.iter().find(|r| &r.key == key)?;
                let lines = match key.as_str() {
                    $( stringify!($field) => stage1_lines(&transfer_get!(before, $field, $get), &transfer_get!(after, $field, $get)), )*
                    "still_bottom_chrome" => stage1_lines(&still_chrome(before), &still_chrome(after)),
                    $( $( stringify!($excluded) => stage1_lines(&transfer_get!(before, $excluded, $pget), &transfer_get!(after, $excluded, $pget)), )? )*
                    _ => Vec::new(),
                };
                Some(Stage1Change {key:key.clone(),label:old.label.clone(),before:old.value.clone(),after:new.value.clone(),lines})
            }).collect()
        }
        #[cfg(test)]
        pub(crate) const STAGE1_MARKED_ANCHORS: &[(&str, &str)] = &[
            $( (stringify!($marked_field), $export_anchor), )*
            $( $( (stringify!($excluded), $anchor), )? )*
        ];
        #[allow(unreachable_patterns)]
        pub(crate) fn stage1_validate(settings: &Settings, changes: &Map<String, Value>) -> Result<Settings, String> {
            if !(1..=32).contains(&changes.len()) { return Err("設定は 1〜32 項目を指定してください".into()); }
            let prepared_changes = stage1_prepare_changes(settings, changes)?;
            let changes = &prepared_changes;
            let mut candidate = settings.clone();
            let export_changes = changes.iter().filter(|(key, _)| match key.as_str() {
                $( stringify!($field) => true, )*
                "still_bottom_chrome" => true,
                _ => false,
            }).map(|(key, value)| (key.clone(), value.clone())).collect::<Map<String, Value>>();
            let parsed = parse_items(&export_changes);
            if !parsed.issues.is_empty() || parsed.unknown_count != 0 {
                return Err(format!("{}: {INVALID_ITEM}", export_changes.keys().cloned().collect::<Vec<_>>().join("、")));
            }
            parsed.apply_to(&mut candidate);
            for (key, raw) in changes {
                match key.as_str() {
                    $( stringify!($field) => {}, )*
                    "still_bottom_chrome" => {},
                    $( $( stringify!($excluded) => {
                        let current = transfer_get!(settings, $excluded, $pget);
                        let value = stage1_decode(&current, raw, $pcheck).ok_or_else(|| format!("{key}: {INVALID_ITEM}"))?;
                        transfer_set!(&mut candidate, $excluded, &value, $pset);
                    }, )? )*
                    $( stringify!($excluded) => return Err(stage1_key_error(key, $reason)), )*
                    _ => return Err(stage1_key_error(key, "不明な設定")),
                }
            }
            stage1_absolute_paths(&candidate, changes)?;
            let before_normalization = capture_stage1(&candidate, false, false);
            let mut normalized_candidate = candidate.clone();
            apply_load_time_migrations(&mut normalized_candidate);
            let after_normalization = capture_stage1(&normalized_candidate, false, false);
            for key in changes.keys() {
                let before = before_normalization.iter().find(|r| &r.key == key).unwrap();
                let after = after_normalization.iter().find(|r| &r.key == key).unwrap();
                if before.value != after.value { return Err(format!("{key}: 読み込み時に正規化される値は指定できません")); }
            }
            Ok(candidate)
        }
        // No `..`: adding even a serde(skip) or crate-private field requires a policy decision.
        fn exhaustive_policy(settings: &Settings) {
            let Settings { $( $field: _, )* $( $group_field: _, )+ $( $excluded: _, )* } = settings;
        }
        #[allow(non_camel_case_types)]
        #[derive(Clone, Debug)]
        enum Accepted { $( $field($ty), )* StillChrome(StillChrome) }
        pub fn capture_export(settings: &Settings) -> ExportSnapshot {
            exhaustive_policy(settings);
            ExportSnapshot {
                values: vec![$( Accepted::$field(transfer_get!(settings, $field, $get)), )* Accepted::StillChrome(still_chrome(settings))],
                consistent_still: !settings.still_seek_strip_locked || settings.fullscreen_seek_bar_locked,
            }
        }
        fn project(snapshot: ExportSnapshot) -> (Map<String, Value>, Vec<TransferIssue>) {
            let mut map = Map::new(); let mut issues = Vec::new();
            for accepted in snapshot.values { match accepted {
                $( Accepted::$field(value) => match serde_json::to_value(&value) {
                    Ok(raw) if (!raw.is_null() || accepts_null(stringify!($field))) && validated::<$ty>(&raw, $check).is_some() => { map.insert(stringify!($field).into(), raw); },
                    _ => issues.push(issue($label)),
                }, )*
                Accepted::StillChrome(value) => {
            // Reject an inconsistent draft rather than silently normalizing it in export.
            if valid_still(&value, &Value::Null) && snapshot.consistent_still {
                map.insert("still_bottom_chrome".into(), serde_json::to_value(value).expect("finite chrome"));
            } else { issues.push(issue("静止画の下部バーとサムネイル列")); }
                },
            }}
            (map, issues)
        }
        fn parse_items(items: &Map<String, Value>) -> ParsedPreferences {
            let mut result = ParsedPreferences { accepted: Vec::new(), issues: Vec::new(), unknown_count: 0 };
            let mut items = items.clone();
            if let Some(raw) = items.get_mut("ref_board_hotkeys") {
                *raw = crate::ref_board::hotkey_preferences::RefBoardHotkeys::normalize_legacy(raw.take());
            }
            if canonicalize_container_icon_kinds(&mut items).is_err() {
                result.issues.push(issue("種類のアイコンで表示する項目"));
            }
            if crate::same_name_folder_book::canonicalize(&mut items).is_err() {
                items.remove(crate::same_name_folder_book::KEY);
                items.remove(crate::same_name_folder_book::LEGACY_KEY);
                result.issues.push(issue("同名のフォルダと本"));
            }
            for (key, raw) in &items { match key.as_str() {
                $( stringify!($field) => match (!raw.is_null() || accepts_null(key)).then(|| validated::<$ty>(raw, $check)).flatten() {
                    Some(value) => result.accepted.push(Accepted::$field(value)),
                    None => result.issues.push(issue($label)),
                }, )*
                "still_bottom_chrome" => match validated::<StillChrome>(raw, valid_still) {
                    Some(value) => result.accepted.push(Accepted::StillChrome(value)),
                    None => result.issues.push(issue("静止画の下部バーとサムネイル列")),
                },
                _ => result.unknown_count += 1,
            }}
            result
        }
        impl ParsedPreferences {
            pub fn apply_to(&self, settings: &mut Settings) -> ImportReport {
                let mut changed_fields = Vec::new();
                for accepted in &self.accepted { match accepted {
                    $( Accepted::$field(value) => {
                        if transfer_get!(settings, $field, $get) != *value { changed_fields.push($label.into()); }
                        transfer_set!(settings, $field, value, $set);
                    }, )*
                    Accepted::StillChrome(value) => {
                        if still_chrome(settings) != *value || (!settings.fullscreen_seek_bar_locked && settings.still_seek_strip_locked) { changed_fields.push("静止画の下部バーとサムネイル列".into()); }
                        set_still_chrome(settings, value);
                    },
                }}
                ImportReport { accepted_count: self.accepted.len(), changed_fields, issues: self.issues.clone(), unknown_count: self.unknown_count }
            }
        }
        #[cfg(test)]
        fn classifications() -> Vec<(&'static str, Option<&'static str>)> {
            vec![$( (stringify!($field), None), )* $( (stringify!($group_field), None), )+ $( (stringify!($excluded), Some($reason)), )*]
        }
        #[cfg(test)]
        fn wire_keys() -> Vec<&'static str> { vec![$( stringify!($field), )* "still_bottom_chrome"] }
        #[cfg(test)]
        pub(crate) fn assert_excluded_unchanged(before: &Settings, after: &Settings) {
            $( assert_excluded_field!(before, after, $excluded); )*
        }
    }
}

preferences_policy! {
    export {
        ui_theme: UiTheme => ("テーマ", |v, _raw| matches!(v, UiTheme::System | UiTheme::Light | UiTheme::Dark), plain, plain);
        app_icon_color: AppIconColor => ("アプリのアイコンの色", |_, _raw| true, plain, plain);
        notification_duration: NotificationDuration => ("通知の表示時間", |v, _raw| !matches!(v, NotificationDuration::Unknown), plain, plain);
        preferences_restore_position: bool => ("環境設定の前回位置を復元", |_, _| true, plain, plain);
        text_contrast: TextContrast => ("文字コントラスト", |v, _raw| matches!(v, TextContrast::Standard | TextContrast::Strong), plain, plain);
        raw_brightness: crate::raw::RawBrightness => ("RAW の明るさ", |v, _raw| matches!(v, crate::raw::RawBrightness::MatchPreview | crate::raw::RawBrightness::None), plain, plain);
        ai_feature_mode: AiFeatureMode => ("AI利用範囲", |_, _| true, plain, plain);
        upscale_select_slots: crate::ai::upscale_slots::UpscaleSelectSlots => ("アップスケールの選択の型", valid_upscale_select_slots, plain, plain);
        detached_viewer_open_images_in_window: bool => ("複数ウィンドウモード", |_, _| true, plain, plain);
        auto_fullscreen_zip_pdf: bool => ("本を閲覧表示で開く", |_, _| true, plain, plain);
        auto_fullscreen_image_folders: bool => ("画像フォルダを閲覧表示で開く", |_, _| true, plain, plain);
        fullfeature_media_window: bool => ("動画・音声は別ウィンドウで再生", |_, _| true, plain, plain);
        restore_last_cursor: bool => ("前回のカーソルを復元", |_, _| true, plain, plain);
        restore_folder_cursor_on_revisit: bool => ("フォルダ再訪時のカーソルを復元", |_, _| true, plain, plain);
        startup_window_state: StartupWindowState => ("起動時のウィンドウ状態", |_, _| true, plain, plain);
        grid_click_selection_mode: GridClickSelectionMode => ("サムネイルのクリック選択", |v, _raw| !matches!(v, GridClickSelectionMode::Unknown), plain, plain);
        grid_open_selected_item_on_click: bool => ("選択中の項目をクリックで開く", |_, _| true, plain, plain);
        grid_background_double_click_parent: bool => ("サムネイルの余白ダブルクリック", |_, _| true, plain, plain);
        grid_cursor_wrap: bool => ("サムネイルのカーソル折り返し", |_, _| true, plain, plain);
        remember_favorite_view_state: bool => ("お気に入りごとの表示設定", |_, _| true, plain, plain);
        details_name_colors: crate::details_name_colors::DetailsNameColors => ("詳細一覧の名前色", |v, _raw| v.valid_standard_custom(), plain, plain);
        folder_cell_background: crate::folder_cell_background::FolderCellBackground => ("サムネイルのフォルダ背景", |_v, _raw| true, plain, plain);
        grid_display_order: GridDisplayOrder => ("カテゴリの表示順", |v, _raw| v == &v.normalized(), plain, plain);
        video_thumbnail_indicator: VideoThumbnailIndicator => ("動画サムネイルの表示", |v, _raw| !matches!(v, VideoThumbnailIndicator::Unknown), plain, plain);
        audio_thumbnail_indicator: AudioThumbnailIndicator => ("音声サムネイルの表示", |v, _raw| !matches!(v, AudioThumbnailIndicator::Unknown), plain, plain);
        thumb_show_media_duration: bool => ("サムネイルの再生時間表示", |_, _| true, plain, plain);
        thumb_show_page_count: bool => ("サムネイルのページ数表示", |_, _| true, plain, plain);
        thumb_show_resume_meter: bool => ("サムネイルの読書・再生位置表示", |_, _| true, plain, plain);
        thumb_name_font_scale_percent: u32 => ("サムネイル一覧の名前の文字サイズ", |v, _raw| (THUMB_NAME_FONT_SCALE_PERCENT_MIN..=THUMB_NAME_FONT_SCALE_PERCENT_MAX).contains(v), plain, plain);
        thumb_name_max_lines: u32 => ("サムネイル一覧の名前の最大行数", |v, _raw| (THUMB_NAME_MAX_LINES_MIN..=THUMB_NAME_MAX_LINES_MAX).contains(v), plain, plain);
        thumb_show_type_icon: bool => ("サムネイルに種類アイコンを表示する", |_, _raw| true, plain, plain);
        thumb_container_icon_kinds: crate::grid_item::ContainerIconKinds => ("種類のアイコンで表示する項目", |_, _raw| true, plain, plain);
        thumb_name_prioritize_width: bool => ("ファイル名の表示幅を優先する", |_, _raw| true, plain, plain);
        thumb_show_image_names: bool => ("画像のファイル名を表示する", |_, _raw| true, plain, plain);
        selection_info_display_mode: SelectionInfoDisplayMode => ("選択項目の情報表示", |v, _raw| !matches!(v, SelectionInfoDisplayMode::Unknown), plain, plain);
        thumb_tooltip_show_filename: bool => ("サムネイルツールチップ：ファイル名", |_, _| true, plain, plain);
        thumb_tooltip_show_image_dimensions: bool => ("サムネイルツールチップ：画像サイズ", |_, _| true, plain, plain);
        thumb_tooltip_show_video_duration: bool => ("サムネイルツールチップ：動画の再生時間", |_, _| true, plain, plain);
        thumb_tooltip_show_kind: bool => ("サムネイルツールチップ：種類", |_, _| true, plain, plain);
        thumb_tooltip_show_page_count: bool => ("サムネイルツールチップ：ページ数", |_, _| true, plain, plain);
        thumb_tooltip_show_file_size: bool => ("サムネイルツールチップ：ファイルサイズ", |_, _| true, plain, plain);
        thumb_tooltip_show_modified: bool => ("サムネイルツールチップ：更新日時", |_, _| true, plain, plain);
        thumb_tooltip_show_created: bool => ("サムネイルツールチップ：作成日時", |_, _| true, plain, plain);
        thumb_tooltip_show_video_dimensions: bool => ("サムネイルツールチップ：動画サイズ", |_, _| true, plain, plain);
        thumb_tooltip_show_video_codec: bool => ("サムネイルツールチップ：動画コーデック", |_, _| true, plain, plain);
        thumb_tooltip_show_location: bool => ("サムネイルツールチップ：場所", |_, _| true, plain, plain);
        thumb_tooltip_show_full_location: bool => ("サムネイルツールチップ：完全な場所", |_, _| true, plain, plain);
        thumb_tooltip_show_reading_history_last_read: bool => ("サムネイルツールチップ：最終閲覧日時", |_, _| true, plain, plain);
        thumb_tooltip_show_reading_history_progress: bool => ("サムネイルツールチップ：閲覧進捗", |_, _| true, plain, plain);
        show_windows_context_menu_inline: bool => ("Windowsのコンテキストメニュー", |_, _| true, plain, plain);
        skip_recycle_bin_delete_confirmation: bool => ("ごみ箱への削除確認を省略", |_, _| true, plain, plain);
        rating_sort_unrated_position: crate::rating_sort::RatingSortUnratedPosition => ("未評価項目の位置", |_, _| true, plain, plain);
        slideshow_interval_secs: f32 => ("スライドショーの間隔", |v, _raw| (0.5..=30.0).contains(v) && raw_range(_raw, 0.5, 30.0), plain, plain);
        slideshow_order: SlideshowOrder => ("スライドショーの順番", |_, _| true, plain, plain);
        flipbook_fps: u32 => ("パラパラ再生の速さ", |v, _raw| crate::flipbook::model::normalize_flipbook_fps(*v) == *v, plain, plain);
        flipbook_mode: crate::flipbook::model::FlipbookMode => ("パラパラ再生のモード", |_, _raw| true, plain, plain);
        flipbook_order: crate::flipbook::model::FlipbookOrder => ("パラパラ再生の順", |_, _raw| true, plain, plain);
        slideshow_continuous_wait_secs: f32 => ("連結スライドショーの待機時間", |v, _raw| (0.1..=30.0).contains(v) && raw_range(_raw, 0.1, 30.0), plain, plain);
        slideshow_continuous_scroll_secs: f32 => ("連結スライドショーの移動時間", |v, _raw| (0.0..=5.0).contains(v) && raw_range(_raw, 0.0, 5.0), plain, plain);
        slideshow_continuous_scroll_percent: u32 => ("連結スライドショーの移動量", |v, _raw| (1..=100).contains(v), plain, plain);
        slideshow_end_action: SlideshowEndAction => ("スライドショーの終端動作", |_, _| true, plain, plain);
        capture_format: crate::capture::CaptureFormat => ("キャプチャの画像形式", |_, _| true, plain, plain);
        bake_stage_book: crate::bake_stage::BakeStage => ("本への焼き込み", |_, _| true, plain, plain);
        bake_stage_export: crate::bake_stage::BakeStage => ("書き出しの焼き込み", |_, _| true, plain, plain);
        bake_stage_export_batch: crate::bake_stage::BakeStage => ("一括書き出しの焼き込み", |_, _| true, plain, plain);
        bake_stage_external_tool: crate::bake_stage::BakeStage => ("外部ツールへの焼き込み", |_, _| true, plain, plain);
        bake_stage_clipboard: crate::bake_stage::BakeStage => ("クリップボードへの焼き込み", |_, _| true, plain, plain);
        archive_file_handling: ArchiveFileHandling => ("アーカイブファイルの扱い", |v, _raw| matches!(v, ArchiveFileHandling::Ask | ArchiveFileHandling::Convert | ArchiveFileHandling::Ignore), archive, archive);
        epub_file_handling: EpubFileHandling => ("EPUBファイルの扱い", |_, _| true, plain, plain);
        show_hidden_files: bool => ("隠しファイルを表示", |_, _| true, plain, plain);
        file_type_visibility: crate::file_type_visibility::FileTypeVisibility => ("表示するファイル種類", |_, _| true, plain, plain);
        folder_thumb_sort: SortOrder => ("フォルダ代表画像の選定順", |v, _raw| matches!(v, SortOrder::FileName | SortOrder::Numeric | SortOrder::DateAsc | SortOrder::DateDesc), plain, plain);
        folder_thumb_layout: FolderThumbLayout => ("フォルダサムネイルの表示枚数", |_, _| true, plain, plain);
        folder_thumb_depth: u32 => ("フォルダ代表画像の探索深さ", |v, _raw| (0..=10).contains(v), plain, plain);
        thumb_cover_auto_crop: bool => ("つながった表紙の自動切り出し", |_, _| true, plain, plain);
        thumb_cover_auto_crop_binding: ReadingDirection => ("表紙の自動切り出しの綴じ方向", |_, _| true, plain, plain);
        thumb_cover_auto_crop_folders: bool => ("画像フォルダの本も自動切り出しの対象にする", |_, _| true, plain, plain);
        folder_skip_limit: usize => ("画像なしフォルダを飛ばす上限", |v, _raw| (1..=30).contains(v), plain, plain);
        edit_restore_prompt_enabled: bool => ("編集の復元確認", |_, _| true, plain, plain);
        sidecar_backup_enabled: bool => ("編集データのサイドカーバックアップ", |_, _| true, plain, plain);
        tag_sidecar_backup_enabled: bool => ("タグのサイドカーバックアップ", |_, _| true, plain, plain);
        same_name_folder_book: crate::same_name_folder_book::SameNameFolderBookPolicy => ("同名のフォルダと本", |_, _| true, plain, plain);
        skip_archive_if_zip_exists: bool => ("同名ZIPがあるアーカイブを省略", |_, _| true, plain, plain);
        skip_epub_if_pdf_exists: bool => ("同名PDFがあるEPUBを省略", |_, _| true, plain, plain);
        skip_image_if_video_exists: bool => ("同名の動画・音声がある画像を省略", |_, _| true, plain, plain);
        skip_duplicate_images: bool => ("同名の重複画像を省略", |_, _| true, plain, plain);
        image_ext_priority: Vec<String> => ("画像拡張子の優先順", valid_extensions, plain, plain);
        minimize_to_tray_on_close: bool => ("閉じるときトレイに常駐", |_, _| true, plain, plain);
        clipboard_capture_image_enabled: bool => ("コピーした画像を自動保存", |_, _| true, plain, plain);
        clipboard_capture_html_enabled: bool => ("コピーしたページの画像を選んで保存", |_, _| true, plain, plain);
        clipboard_capture_min_short_side_px: u32 => ("クリップボード取り込みの最小サイズ (短辺 px)", |v, _| *v <= CLIPBOARD_CAPTURE_MIN_SHORT_SIDE_MAX_PX, plain, plain);
        pause_indexer_while_minimized: bool => ("最小化中は索引を停止", |_, _| true, plain, plain);
        idle_prepare_wait_for_gpu: bool => ("ほかのアプリが GPU を使っている間は待つ", |_, _| true, plain, plain);
        idle_prepare_enabled: bool => ("空き時間に用意する", |_, _| true, plain, plain);
        idle_prepare_quiet_minutes: u32 => ("空き時間の用意までの無操作時間", |v, _| crate::settings::IDLE_PREPARE_QUIET_MINUTES.contains(v), plain, plain);
        idle_prepare_while_minimized: bool => ("常駐中も用意する", |_, _| true, plain, plain);
        idle_prepare_on_battery: bool => ("バッテリーでも用意する", |_, _| true, plain, plain);
        idle_prepare_min_free_gb: u32 => ("空き時間の用意に必要な空き容量", |v, _| crate::settings::IDLE_PREPARE_MIN_FREE_GB.contains(v), plain, plain);
        write_rating_to_xmp: bool => ("評価をXMPに保存", |_, _| true, plain, plain);
        reading_history_enabled: bool => ("閲覧履歴を記録", |_, _| true, plain, plain);
        save_search_input_history: bool => ("検索欄の入力履歴を保存する", |_, _| true, plain, plain);
        default_spread_mode: SpreadMode => ("標準の見開き設定", |v, _| SpreadMode::all().contains(v), plain, plain);
        apply_default_spread_to_plain_folders: bool => ("通常フォルダにも既定のページ構成を使う", |_, _| true, plain, plain);
        follow_document_reading_direction: bool => ("文書の綴じ方向に従う", |_, _| true, plain, plain);
        remember_spread_shift_per_book: bool => ("見開きの調整を本ごとに記憶する", |_, _| true, plain, plain);
        page_turn_animation_enabled: bool => ("ページめくりアニメーション", |_, _| true, plain, plain);
        page_turn_animation_duration_ms: u32 => ("ページめくりアニメーションの時間", |v, _| (100..=600).contains(v), plain, plain);
        page_turn_animation_style: PageTurnAnimationStyle => ("ページめくりアニメーションの動き", |_, _| true, plain, plain);
        fullscreen_primary_click: FullscreenPrimaryClickMode => ("閲覧中の左クリック", |_, _| true, plain, plain);
        default_reading_flow: ReadingFlow => ("標準の読書フロー", |_, _| true, plain, plain);
        default_reading_direction: ReadingDirection => ("標準の読み方向", |_, _| true, plain, plain);
        final_cover_spread_enabled: bool => ("裏表紙の見開き", |_, _| true, plain, plain);
        auto_view_trim_default_enabled: bool => ("自動余白カットを標準で有効にする", |_, _| true, plain, plain);
        singleton_spread_first_enabled: bool => ("最初のページを単独表示", |_, _| true, plain, plain);
        singleton_spread_last_enabled: bool => ("最後のページを単独表示", |_, _| true, plain, plain);
        page_after_cover_alone_enabled: bool => ("表紙の次を単独表示", |_, _| true, plain, plain);
        last_page_alone_enabled: bool => ("最終ページを単独表示", |_, _| true, plain, plain);
        spread_page_gap_px: u32 => ("見開きページ間隔", |v, _raw| (0..=200).contains(v), plain, plain);
        continuous_reading_gap_px: u32 => ("連結読書のページ間隔", |v, _raw| (0..=200).contains(v), plain, plain);
        fullscreen_image_margin_color: [u8; 3] => ("画像の余白色", |_, _| true, plain, plain);
        fullscreen_video_margin_color: [u8; 3] => ("動画の余白色", |_, _| true, plain, plain);
        fullscreen_fit_mode: FullscreenFitMode => ("閲覧表示のフィット方法", |v, _raw| FullscreenFitMode::all().contains(v), plain, fit_mode);
        fullscreen_page_start_position: FullscreenPageStartPosition => ("ページ切替後の表示位置", |v, _raw| FullscreenPageStartPosition::all().contains(v), plain, plain);
        fullscreen_specified_scale: FullscreenSpecifiedScale => ("指定サイズの幅・高さ", |v, _| v.is_valid(), specified_scale, specified_scale);
        fullscreen_specified_scale_max_tenths: u32 => ("指定サイズの最大倍率", |v, raw| raw.as_u64().is_some() && (FULLSCREEN_SPECIFIED_SCALE_MAX_MIN_TENTHS..=FULLSCREEN_SPECIFIED_SCALE_MAX_MAX_TENTHS).contains(v), plain, plain);
        fullscreen_fit_cycle_excluded: Vec<String> => ("フィット循環に含めるモード", |v, _| FullscreenFitMode::all().iter().any(|mode| mode.cycle_enabled(v)), plain, plain);
        fullscreen_fit_no_upscale: bool => ("フィットで拡大しない", |_, _| true, plain, plain);
        fullscreen_fit_no_downscale: bool => ("フィットで縮小しない", |_, _| true, plain, plain);
        fullscreen_side_panel_mode: FsSidePanelMode => ("閲覧表示の左右パネル", |v, _raw| FsSidePanelMode::all().contains(v), plain, plain);
        top_bar_name_display: TopBarNameDisplay => ("上部バーの名前表示", |v, _raw| TopBarNameDisplay::all().contains(v), plain, plain);
        fullscreen_chrome_suppression: FullscreenChromeSuppression => ("全画面中の固定表示の一時抑制", |_, _| true, plain, plain);
        fullscreen_boundary_notice_visible: bool => ("閲覧表示の境界通知", |_, _| true, plain, plain);
        fullscreen_processing_status_visible: bool => ("閲覧表示の処理状況", |_, _| true, plain, plain);
        fullscreen_prefetch_status_visible: bool => ("閲覧表示の先読み状況", |_, _| true, plain, plain);
        panorama_projection: crate::panorama::PanoProjection => ("パノラマの投影方式", |v, _raw| crate::panorama::PanoProjection::all().contains(v), plain, plain);
        fullscreen_top_bar_locked: bool => ("静止画の上部バー固定", |_, _| true, plain, plain);
        fullscreen_fixed_bar_gap_px: u32 => ("固定バーと画像の間隔", |v, _raw| (0..=FULLSCREEN_FIXED_BAR_GAP_MAX_PX).contains(v), plain, plain);
        fullscreen_seek_direction: FullscreenSeekDirection => ("静止画のシーク方向", |v, _raw| !matches!(v, FullscreenSeekDirection::Unknown), plain, plain);
        fullscreen_progress_style: FullscreenProgressStyle => ("進み具合の表示", |v, _raw| FullscreenProgressStyle::all().contains(v), plain, plain);
        fullscreen_seek_page_label_position: FullscreenSeekPageLabelPosition => ("シークバー横のページ数の位置", |v, _raw| FullscreenSeekPageLabelPosition::all().contains(v), plain, plain);
        fullscreen_horizontal_cursor_direction: FullscreenHorizontalCursorDirection => ("閲覧表示の横カーソル方向", |v, _raw| !matches!(v, FullscreenHorizontalCursorDirection::Unknown), plain, plain);
        fullscreen_up_down_key_action: FullscreenUpDownKeyAction => ("閲覧表示の上下キー操作", |v, _raw| FullscreenUpDownKeyAction::all().contains(v), plain, plain);
        fullscreen_wheel_action: FullscreenWheelAction => ("閲覧表示の通常ホイール操作", |v, _raw| FullscreenWheelAction::all().contains(v), plain, plain);
        fullscreen_wheel_zoom_step: FullscreenWheelZoomStep => ("ホイールでの拡大・縮小の刻み", |v, _raw| FullscreenWheelZoomStep::all().contains(v), plain, plain);
        plane_view_lens: crate::plane_view::PlaneLensKind => ("魚眼のレンズ", |v, _raw| crate::plane_view::PlaneLensKind::ALL.contains(v), plain, plain);
        fullscreen_n_scroll_order: FullscreenNScrollOrder => ("ページ内スクロールの読み順", |v, _raw| FullscreenNScrollOrder::all().contains(v), plain, plain);
        fullscreen_n_scroll_step_percent: u32 => ("N 字 / Z 字の移動量", |v, _raw| (10..=100).contains(v), plain, plain);
        fullscreen_n_scroll_wrap_step_percent: Option<u32> => ("N 字 / Z 字の列・段替えの移動量", |v, _raw| v.is_none_or(|v| (10..=100).contains(&v)), plain, plain);
        fullscreen_smooth_page_scroll: bool => ("ページ内のスクロールを滑らかに動かす", |_, _| true, plain, plain);
        fullscreen_bound_drag_pan: bool => ("閲覧時のドラッグ移動を画像の端までに制限する", |_, _| true, plain, plain);
        fullscreen_page_number_overlay: bool => ("ページ番号を重ねて表示", |_, _| true, plain, plain);
        fullscreen_keep_on_app_switch: bool => ("アプリ切替時に閲覧表示を維持", |_, _| true, plain, plain);
        fullscreen_cursor_hide_delay_secs: f32 => ("閲覧表示のカーソルを隠す時間", |v, _raw| (FULLSCREEN_CURSOR_HIDE_DELAY_MIN_SECS..=FULLSCREEN_CURSOR_HIDE_DELAY_MAX_SECS).contains(v) && raw_range(_raw, FULLSCREEN_CURSOR_HIDE_DELAY_MIN_SECS, FULLSCREEN_CURSOR_HIDE_DELAY_MAX_SECS), plain, plain);
        fullscreen_jump_mode: FullscreenJumpMode => ("ページジャンプの方式", |_, _| true, plain, plain);
        fullscreen_jump_percent: u32 => ("ページジャンプの割合", |v, _raw| (FULLSCREEN_JUMP_PERCENT_MIN..=FULLSCREEN_JUMP_PERCENT_MAX).contains(v), plain, plain);
        fullscreen_fixed_jump_count: usize => ("ページジャンプの枚数", |v, _raw| (FULLSCREEN_FIXED_JUMP_MIN..=FULLSCREEN_FIXED_JUMP_MAX).contains(v), plain, plain);
        continuous_reading_wheel_scroll_percent: u32 => ("連結読書のホイール移動量", |v, _raw| (1..=100).contains(v), plain, plain);
        continuous_reading_key_scroll_percent: u32 => ("連結読書のキー移動量", |v, _raw| (1..=100).contains(v), plain, plain);
        continuous_reading_gamepad_scroll_percent_per_sec: u32 => ("連結読書のゲームパッド移動量", |v, _raw| (10..=300).contains(v), plain, plain);
        still_seek_strip_height: StillSeekStripHeight => ("静止画サムネイル列の高さ", |_, _| true, plain, plain);
        still_seek_strip_height_values: StillSeekStripHeightValues => ("静止画サムネイル列の段階別高さ", |v, _raw| [v.smallest, v.small, v.medium, v.large, v.maximum].iter().all(|n| (STILL_SEEK_STRIP_HEIGHT_MIN_POINTS..=STILL_SEEK_STRIP_HEIGHT_MAX_POINTS).contains(n)), plain, plain);
        still_seek_preview_size: StillSeekPreviewSize => ("静止画シークプレビューの大きさ", |_, _| true, plain, plain);
        still_seek_preview_size_values: StillSeekPreviewSizeValues => ("静止画シークプレビューの段階別高さ", |v, _raw| [v.smallest, v.small, v.medium, v.large, v.maximum].iter().all(|n| (STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS..=STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS).contains(n)), plain, plain);
        still_seek_hover_preview_mode: StillSeekHoverPreviewMode => ("静止画シークのホバープレビュー", |_, _| true, plain, plain);
        still_seek_bar_with_strip: StillSeekBarWithStrip => ("静止画サムネイル列とシークバー", |_, _| true, plain, plain);
        video_volume: f64 => ("動画の音量", |v, _raw| (0.0..=VIDEO_VOLUME_MAX).contains(v) && raw_range(_raw, 0.0, VIDEO_VOLUME_MAX), plain, plain);
        video_seek_small_secs: u32 => ("動画の小シーク量", |v, _raw| (VIDEO_SEEK_SECONDS_MIN..=VIDEO_SEEK_SECONDS_MAX).contains(v), plain, plain);
        video_seek_medium_secs: u32 => ("動画の中シーク量", |v, _raw| (VIDEO_SEEK_SECONDS_MIN..=VIDEO_SEEK_SECONDS_MAX).contains(v), plain, plain);
        video_seek_large_secs: u32 => ("動画の大シーク量", |v, _raw| (VIDEO_SEEK_SECONDS_MIN..=VIDEO_SEEK_SECONDS_MAX).contains(v), plain, plain);
        video_seek_thumbnail_tolerance_secs: f64 => ("動画シーク画像の許容時間差", |v, _raw| (VIDEO_SEEK_THUMBNAIL_TOLERANCE_MIN_SECS..=VIDEO_SEEK_THUMBNAIL_TOLERANCE_MAX_SECS).contains(v) && raw_range(_raw, VIDEO_SEEK_THUMBNAIL_TOLERANCE_MIN_SECS, VIDEO_SEEK_THUMBNAIL_TOLERANCE_MAX_SECS), plain, plain);
        video_seek_strip_min_interval_secs: f64 => ("動画サムネイル列の最小間隔", |v, _raw| (VIDEO_SEEK_STRIP_MIN_INTERVAL_MIN_SECS..=VIDEO_SEEK_STRIP_MIN_INTERVAL_MAX_SECS).contains(v) && raw_range(_raw, VIDEO_SEEK_STRIP_MIN_INTERVAL_MIN_SECS, VIDEO_SEEK_STRIP_MIN_INTERVAL_MAX_SECS), plain, plain);
        video_seek_strip_waveform_span_secs: f64 => ("動画波形列の表示時間", |v, _raw| (VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MIN_SECS..=VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MAX_SECS).contains(v) && raw_range(_raw, VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MIN_SECS, VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MAX_SECS), plain, plain);
        video_seek_strip_height: crate::video::seek_strip_layout::SeekStripHeight => ("動画サムネイル列の高さ", |_, _| true, plain, plain);
        video_seek_preview_size: VideoSeekPreviewSize => ("動画シークプレビューの大きさ", |_, _| true, plain, plain);
        video_seek_preview_size_values: VideoSeekPreviewSizeValues => ("動画シークプレビューの段階別幅", |v, _raw| [v.smallest, v.small, v.medium, v.large, v.maximum].iter().all(|n| (VIDEO_SEEK_PREVIEW_WIDTH_MIN_POINTS..=VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS).contains(n)), plain, plain);
        video_seek_strip_height_values: crate::video::seek_strip_layout::SeekStripHeightValues => ("動画サムネイル列の段階別高さ", |v, _raw| [v.smallest, v.small, v.medium, v.large, v.maximum].iter().all(|n| (crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MIN_POINTS..=crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS).contains(n)), plain, plain);
        video_seek_strip_cycle: crate::video::seek_strip_layout::SeekStripCycleSet => ("動画シーク列の巡回候補", |v, _raw| v.thumbnails_window || v.thumbnails_whole || v.waveform_window || v.waveform_whole, plain, plain);
        video_top_bar_locked: bool => ("動画の上部バー固定", |_, _| true, plain, plain);
        video_seek_hover_preview_mode: VideoSeekHoverPreviewMode => ("動画シークのホバープレビュー", |_, _| true, plain, plain);
        video_seek_bar_with_strip: VideoSeekBarWithStrip => ("動画サムネイル列とシークバー", |_, _| true, plain, plain);
        video_loop_mode: VideoLoopMode => ("動画のループ再生", |_, _| true, plain, video_loop);
        video_start_muted: bool => ("動画をミュートで開始", |_, _| true, plain, plain);
        video_thumb_use_sidecar_image: bool => ("動画・音声サムネイルに同名画像を使用", |_, _| true, plain, plain);
        video_grid_open_starts_from_beginning: bool => ("一覧から開く動画の位置復元", |_, _| true, plain, plain);
        video_nav_resume: ResumeMode => ("移動時の動画の位置復元", |_, _| true, plain, plain);
        book_open_resume: ResumeMode => ("本を開くときの位置復元", |_, _| true, plain, plain);
        book_nav_resume: ResumeMode => ("移動時の本の位置復元", |_, _| true, plain, plain);
        music_open_resume: ResumeMode => ("音声を開くときの位置復元", |_, _| true, plain, plain);
        music_nav_resume: ResumeMode => ("移動時の音声の位置復元", |_, _| true, plain, plain);
        ref_board_hotkeys: crate::ref_board::hotkey_preferences::RefBoardHotkeys => ("付箋ボードのホットキー", |v, _| v.is_valid(), plain, plain);
        ref_board_history_enabled: bool => ("付箋画像の履歴を保存する", |_, _| true, plain, plain);
        ref_board_border_enabled: bool => ("付箋に枠を表示する", |_, _| true, plain, plain);
    }
    prefs_export {
        fullscreen_manual_nav_wrap: bool => @prefs("閲覧表示の手動前後移動ループ", "spread/manual-nav-wrap", |_, _| true, plain, plain);
        fullscreen_manual_nav_advance_folder: bool => @prefs("閲覧表示の末尾から次のフォルダ・本へ進む", "spread/manual-nav-wrap", |_, _| true, plain, plain);
        fullscreen_manual_nav_advance_backward: bool => @prefs("閲覧表示の先頭から前のフォルダ・本へ移る", "spread/manual-nav-wrap", |_, _| true, plain, plain);
        thumb_video_hover_preview: bool => @prefs("動画サムネイルの音声なし再生", "thumbnail/video-hover-preview", |_, _| true, plain, plain);
        music_bass_analysis: MusicBassAnalysis => @prefs("音楽のベースと調の解析", "parallelism/music_bass", |_, _| true, plain, plain);
        video_speed_cycle: Vec<f64> => @prefs("速度の順送り", "video/speed-cycle", |v: &Vec<f64>, _| *v == crate::settings::sanitized_video_speed_cycle(v), plain, plain);
        fullscreen_page_jump_small_pages: u32 => @prefs("複数ページ移動の数 (小)", "spread/page-jump-steps", |v, _raw| (FULLSCREEN_PAGE_JUMP_MIN..=FULLSCREEN_PAGE_JUMP_MAX).contains(v), plain, plain);
        fullscreen_page_jump_medium_pages: u32 => @prefs("複数ページ移動の数 (中)", "spread/page-jump-steps", |v, _raw| (FULLSCREEN_PAGE_JUMP_MIN..=FULLSCREEN_PAGE_JUMP_MAX).contains(v), plain, plain);
        fullscreen_page_jump_large_pages: u32 => @prefs("複数ページ移動の数 (大)", "spread/page-jump-steps", |v, _raw| (FULLSCREEN_PAGE_JUMP_MIN..=FULLSCREEN_PAGE_JUMP_MAX).contains(v), plain, plain);
        video_frame_jump_small_frames: u32 => @prefs("複数フレーム移動の数 (小)", "video/frame-jump-steps", |v, _raw| (VIDEO_FRAME_JUMP_MIN..=VIDEO_FRAME_JUMP_MAX).contains(v), plain, plain);
        video_frame_jump_medium_frames: u32 => @prefs("複数フレーム移動の数 (中)", "video/frame-jump-steps", |v, _raw| (VIDEO_FRAME_JUMP_MIN..=VIDEO_FRAME_JUMP_MAX).contains(v), plain, plain);
        video_frame_jump_large_frames: u32 => @prefs("複数フレーム移動の数 (大)", "video/frame-jump-steps", |v, _raw| (VIDEO_FRAME_JUMP_MIN..=VIDEO_FRAME_JUMP_MAX).contains(v), plain, plain);
        video_time_show_millis: bool => @prefs("再生時間を小数点以下 3 桁まで表示する", "video/time-millis", |_, _| true, plain, plain);
        video_click_toggles_playback: bool => @prefs("動画・音楽の画面のクリックで再生 / 一時停止する", "video/click-play-pause", |_, _| true, plain, plain);
        auto_tag_threshold_general: f32 => @prefs("一般のしきい値", "ai-tagging/threshold-general", |v, raw| (AUTO_TAG_THRESHOLD_MIN..=AUTO_TAG_THRESHOLD_MAX).contains(v) && raw_range(raw, AUTO_TAG_THRESHOLD_MIN, AUTO_TAG_THRESHOLD_MAX), plain, plain);
        auto_tag_threshold_character: f32 => @prefs("キャラクターのしきい値", "ai-tagging/threshold-character", |v, raw| (AUTO_TAG_THRESHOLD_MIN..=AUTO_TAG_THRESHOLD_MAX).contains(v) && raw_range(raw, AUTO_TAG_THRESHOLD_MIN, AUTO_TAG_THRESHOLD_MAX), plain, plain);
        auto_tag_threshold_copyright: f32 => @prefs("作品名のしきい値", "ai-tagging/threshold-copyright", |v, raw| (AUTO_TAG_THRESHOLD_MIN..=AUTO_TAG_THRESHOLD_MAX).contains(v) && raw_range(raw, AUTO_TAG_THRESHOLD_MIN, AUTO_TAG_THRESHOLD_MAX), plain, plain);
        auto_tag_cap_general: usize => @prefs("一般の上限", "ai-tagging/cap-general", |_, _| true, plain, plain);
        auto_tag_cap_character: usize => @prefs("キャラクターの上限", "ai-tagging/cap-character", |_, _| true, plain, plain);
        auto_tag_cap_copyright: usize => @prefs("作品名の上限", "ai-tagging/cap-copyright", |_, _| true, plain, plain);
        auto_tag_name_mode: AutoTagNameMode => @prefs("名前の表示", "ai-tagging/name-mode", |_, _| true, plain, plain);
    }
    group { fullscreen_seek_bar_locked, still_seek_strip_locked, still_seek_strip_visible }
    exclude {
        active_quick_folder_slot => "利用中の A/B ワークスペース。登録先・履歴と一組の利用状態";
        raw_develop_parallelism => @prefs("並列処理のスレッド数", "raw-develop/settings", |v, _| (1..=RAW_PARALLELISM_MAX).contains(v), plain, plain) "CPU/メモリ/速度に依存する RAW 現像 worker 数の tuning";
        show_facet_sort => "環境設定外のツールバーで管理するソート区画の表示状態";
        show_grid_edge_buttons => "環境設定外で管理するツールバーの表示状態";
        toolbar_folder_section_migrated => "ツールバー配置の一度だけの内部移行記録";
        effetune_pre_limiter_enabled => @prefs("mIV Sound に渡す前に 0dB を超える音を抑える", "video/effetune-input-limit", |_, _| true, plain, plain) "移行先の EffeTune/VST 導入状態と音声処理構成に依存する微調整";
        effetune_auto_open_on_video => @prefs("起動後の最初の動画再生で音響調整の窓を自動で開く", "video/effetune-auto-open", |_, _| true, plain, plain) "移行先の EffeTune 導入状態とウィンドウ運用に依存する表示方針";
        effetune_keep_visible_when_minimized => @prefs("メインウィンドウを最小化しても音響調整の窓を表示したままにする", "video/effetune-minimized", |_, _| true, plain, plain) "移行先の EffeTune/VST 導入状態とウィンドウ運用に依存する表示方針";
        effetune_show_in_taskbar => @prefs("音響調整の窓をタスクバーに表示する", "video/effetune-taskbar", |_, _| true, plain, plain) "移行先の EffeTune 導入状態とウィンドウ運用に依存する表示方針";
        grid_cols => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        grid_view_mode => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_sort_key => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_page_count_sort_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_place_sort_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_sort_ascending => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_size_display_mode => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_timestamp_show_seconds => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_row_style => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_column_order => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_column_widths => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_rated_at_width => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_applied_at_width => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_page_count_column_index_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_page_count_column_width_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_place_column_index_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_place_column_width_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_place_column_index_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_place_column_width_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_preview => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_rating => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_rated_at => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_applied_at => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_tags => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_kind => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_page_count => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_place => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_size => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_modified => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_created => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_state => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_image_dimensions => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_video_duration => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_video_dimensions => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_show_video_codec => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_name_width_auto => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_name_width => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_mode => @prefs("詳細表示時の下部情報バー:", "thumbnail/details-selection-bar", |_, _| true, plain, plain) "利用者の列構成へ影響するため対象外";
        details_selection_bar_column_order => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_column_widths => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_rated_at_width => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_applied_at_width => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_preview => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_rating => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_rated_at => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_applied_at => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_tags => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_kind => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_page_count => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_place => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_size => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_modified => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_created => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_state => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_image_dimensions => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_video_duration => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_video_dimensions => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_show_video_codec => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_name_width_auto => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        details_selection_bar_name_width => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        facet_filter => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        thumb_aspect => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        thumb_aspect_auto => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        favorites => "利用データ・登録先・履歴・検索対象";
        file_organize_destinations => @prefs("ファイル整理先", "folder/organize-destinations", |v, _| validate_file_organize_destinations(v).is_ok(), plain, plain) "起動・保存・整理先の PC 固有パス";
        favorite_view_overlay => "runtime overlay / PC のウィンドウ配置";
        smart_folders => "利用データ・登録先・履歴・検索対象";
        last_folder => "利用データ・登録先・履歴・検索対象";
        startup_list_restore => "利用データ・登録先・履歴・検索対象";
        startup_folder_mode => @prefs("起動時に開く場所", "startup/mode", |_, _| true, plain, plain) "起動・保存・整理先の PC 固有パス";
        startup_folder_path => @prefs("起動時の指定フォルダ", "startup/specific-folder", |_, _| true, plain, plain) "起動・保存・整理先の PC 固有パス";
        last_cursor_name => "利用データ・登録先・履歴・検索対象";
        last_cursor_rows_above => "利用データ・登録先・履歴・検索対象";
        recent_folders => "利用データ・登録先・履歴・検索対象";
        quick_folder_recent_folders => "利用データ・登録先・履歴・検索対象";
        search_input_history => "利用データ・登録先・履歴・検索対象";
        quick_folder_slots => "利用データ・登録先・履歴・検索対象";
        quick_folder_drive_current_dirs => "利用データ・登録先・履歴・検索対象";
        window_pos => "runtime overlay / PC のウィンドウ配置";
        window_size => "runtime overlay / PC のウィンドウ配置";
        window_maximized => "runtime overlay / PC のウィンドウ配置";
        always_on_top => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        parallelism => @prefs("並列処理のスレッド数", "parallelism/mode", |v, _| matches!(v, Parallelism::Auto) || matches!(v, Parallelism::Manual(n) if (1..=PARALLELISM_MAX).contains(n)), plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        pdf_worker_count => @prefs("PDF の同時処理数", "parallelism/pdf", |v, _| (PDF_WORKER_COUNT_MIN..=PDF_WORKER_COUNT_MAX).contains(v), plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        prefetch_back => @prefs("画像の後方先読み枚数", "prefetch/full-image", |v, _| *v <= PREFETCH_MAX, plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        prefetch_forward => @prefs("画像の前方先読み枚数", "prefetch/full-image", |v, _| *v <= PREFETCH_MAX, plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        sort_order => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        listing_shuffle_seed => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        rating_view_sort => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        tag_view_sort => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        facet_tag_sort => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        subfolder_expansion_order => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        subfolder_expansion_max_depth => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        subfolder_expansion_filter_kinds => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        subfolder_expansion_filter_date_preset => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        subfolder_expansion_filter_size_preset => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        stack_separator => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        stack_script_enabled => @prefs("分類ルールをスクリプト (カスタム) で行う", "folder/stack-script", |_, _| true, plain, plain) "移行先のローカルスクリプト実行方針を保持";
        operation_script_enabled => "環境設定だけが確定するローカルスクリプトの実行許可。転送やAIによる設定変更では変更しない";
        operation_script_notice_confirmed => "環境設定のOKで確定する第三者スクリプトの端末内の確認記録。別端末へ転送しない";
        thumb_px => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        text_preview_scale => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        text_smart_snap_enabled => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        thumb_quality => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        cache_policy => @prefs("モード", "cache/mode", |_, _| true, plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        cache_book_cover_only => @prefs("本 (ZIP・PDF など) は表紙のサムネイルだけ保存する", "cache/book-cover-only", |_, _| true, plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        cache_threshold_ms => @prefs("時間しきい値 (decode + display の合計がこれ以上ならキャッシュ):", "cache/auto-time", |v, _| (CACHE_THRESHOLD_MIN_MS..=CACHE_THRESHOLD_MAX_MS).contains(v), plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        cache_size_threshold_bytes => @prefs("サイズしきい値 (このサイズ以上は無条件キャッシュ):", "cache/auto-size", |v, _| (CACHE_THRESHOLD_MIN_BYTES..=CACHE_THRESHOLD_MAX_BYTES).contains(v), plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        cache_videos_always => "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        cache_webp_always => @prefs("既存 .webp は常にキャッシュ (処理が重いため推奨)", "cache/auto-kinds", |_, _| true, plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        cache_pdf_always => @prefs("PDF は常にキャッシュ", "cache/auto-kinds", |_, _| true, plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        cache_zip_always => @prefs("ZIP は常にキャッシュ", "cache/auto-kinds", |_, _| true, plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        edit_preview_cache_enabled => @prefs("編集結果をサムネイル一覧に保持する", "cache/edit-preview", |_, _| true, plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        edit_preview_cache_max_bytes => @prefs("編集プレビューキャッシュの容量上限", "cache/edit-preview", |v, _| (EDIT_CACHE_MIN_BYTES..=EDIT_CACHE_MAX_BYTES).contains(v), plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        archive_cache_max_bytes => @prefs("容量上限を有効にする", "cache/archive-limit", |v, _| *v == 0 || (ARCHIVE_CACHE_MIN_BYTES..=ARCHIVE_CACHE_MAX_BYTES).contains(v), plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        stem_cache_max_bytes => @prefs("分けた音の容量上限", "cache/stem-limit", |v, _| *v == 0 || (ARCHIVE_CACHE_MIN_BYTES..=ARCHIVE_CACHE_MAX_BYTES).contains(v), plain, plain) "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        archive_convert_without_dialog => "現行 enum の互換 mirror";
        batch_cache_zip_contents => "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        search_index_checks => "利用データ・登録先・履歴・検索対象";
        indexer_speed_profile => @prefs("速度プロファイル", "indexer/speed", |_, _| true, plain, plain) "同上";
        batch_cache_pdf_contents => "キャッシュ容量・速度・保持方式は移行先のディスク/性能調整として一組で除外";
        thumb_prev_pages => @prefs("サムネイルの後方先読みページ数", "prefetch/thumbnail", |v, _| *v <= THUMB_PREFETCH_MAX, plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        thumb_next_pages => @prefs("サムネイルの前方先読みページ数", "prefetch/thumbnail", |v, _| *v <= THUMB_PREFETCH_MAX, plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        gpu_memory_percent => @prefs("GPU メモリの上限 (%)", "gpu-memory/limit", |v, _| *v <= GPU_MEMORY_PERCENT_MAX, plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        ai_upscale_resident_limit => @prefs("AI の拡大モデルを読み込んだままにする数", "gpu-memory/ai-upscale-resident-limit", |v, _| (1..=5).contains(v), plain, plain) "AI モデルのメモリ保持数";
        thumb_idle_upgrade => @prefs("アイドル時にキャッシュ由来のサムネイルを高画質化する", "thumbnail/idle-upgrade", |_, _| true, plain, plain) "同上";
        tags => "利用データ・登録先・履歴・検索対象";
        show_toolbar_drives => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_favorites => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_smart_folders => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_tags => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        folder_tree_pane_visible => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        folder_tree_sort_order => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        folder_tree_pane_width_ratio => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_search_container => "環境設定外のツールバー検索欄";
        show_toolbar_search_local => "環境設定外のツールバー検索欄";
        show_toolbar_search_metadata => "環境設定外のツールバー検索欄";
        show_toolbar_search_everything => "環境設定外のツールバー検索欄";
        show_toolbar_folder => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_folder_tree_button => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_effetune => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_bookshelf => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_collections => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_address_bar_history_nav => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_address_bar_quick_folders => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_parent_button => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_physical_parent_button => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_prev_folder => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_next_folder => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_vst3 => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_rating => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_facet_filter => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_address_bar_favorite_button => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_address_bar_history_menu => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_address_bar_folder_pin => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_address_bar_stack_toggle => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_address_bar_omitted_entries => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_drive_list => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_reading_history => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_rating => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_bookshelf => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_file_organize_destinations => @prefs("場所にファイル整理先を表示する", "folder/organize-destinations", |_, _| true, plain, plain) "場所▼の表示状態。他の show_location_* と同じく転送対象外";
        show_location_desktop => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_pictures => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_downloads => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_videos => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_music => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_location_drive_roots => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        use_native_shell_context_menu => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        ring_shortcuts => "既存の操作カスタマイズ共有が正本";
        rating_filter => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        content_category_filter => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        exif_hidden_tags => @prefs("メタデータパネルで非表示にする EXIF タグを選択します。", "exif/hidden-tags", |v, _| unique_strings(v), plain, plain) "保持数の prune、EXIF 任意文字列、動画下部固定の scope 外状態変更、デインターレースの性能 tuning";
        capture_output_dir => @prefs("キャプチャの保存先", "capture/folder", |_, _| true, plain, plain) "起動・保存・整理先の PC 固有パス";
        book_root => @prefs("本棚フォルダ", "book/root", |_, _| true, plain, plain) "起動・保存・整理先の PC 固有パス";
        clipboard_capture_output_dir => @prefs("クリップボード取り込みの保存先", "clipboard-capture/folder", |_, _| true, plain, plain) "起動・保存・整理先の PC 固有パス";
        ref_board_history_dir => @prefs("付箋画像の履歴の保存先", "ref-board/history-folder", |_, _| true, plain, plain) "起動・保存・整理先の PC 固有パス";
        browser_view_output_dir => "起動・保存・整理先の PC 固有パス";
        browser_integration_enabled => "ブラウザ連携の登録は PC ごとの状態で、移行先を維持";
        active_book_name => "利用データ・登録先・履歴・検索対象";
        pinned_books => "同上";
        mask_detect => "環境設定外で管理するマスクツールの検出設定";
        conceal_type => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_mosaic_tile_mode => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_mosaic_boundary => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_fill_opacity_percent => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_fill_edge => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_blur_radius_px => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_blur_mode => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_blur_feather => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_brush_radius => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_line_width => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        conceal_presets => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        export_embed_metadata => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        export_last_directory => "起動・保存・整理先の PC 固有パス";
        export_fallback_format => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        export_default_scale => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        export_batch_selection => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        export_batch_directory => "起動・保存・整理先の PC 固有パス";
        export_batch_template => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        export_batch_format => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        combine_options => "環境設定外で管理する結合の前回値 (PC 固有パスを含む)";
        combine_presets => "環境設定外で管理する結合のプリセット (PC 固有パスを含む)";
        export_batch_options => "環境設定外で管理する一括書き出しの前回値 (PC 固有パスを含む)";
        flipbook_export_options => "環境設定外で管理するパラパラ再生の書き出しの前回値 (PC 固有パスを含む)";
        export_batch_presets => "環境設定外で管理する一括書き出しのプリセット (保存先・ロゴの PC 固有パスを含む)";
        export_batch_scale => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        sns_split_target => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        sns_split_count => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        sns_split_seam_permille => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        sns_split_frame_ratio => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        downscale_smoothing_percent => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        cvd_sim_kind => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        cvd_sim_severity_percent => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        anime_upscale_source_limit => @prefs("元画像範囲の長辺", "spread/anime-limit", |_, _| true, plain, plain) "同上";
        fullscreen_left_panel_tab => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        adjustment_settings_tab => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        creative_luts => "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        fullscreen_navigator_visible => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        fullscreen_navigator_corner => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        fullscreen_navigator_size => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        depth_parallax => "環境設定外の 3D 写真パネルで管理する動き・奥行き";
        touch_still_chrome_learned => "初回/学習/通知/保存版の内部記録";
        touch_video_chrome_learned => "初回/学習/通知/保存版の内部記録";
        gamepad_enabled => "既存の操作カスタマイズ共有が正本";
        margin_fit_enabled => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        ui_scale_factor => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        music_timeline_row_secs => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        music_note_color_scheme => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        ui_font => "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        first_setup_completed => "初回/学習/通知/保存版の内部記録";
        toolbar_cols_items => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_cols_20_options_migrated => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_cols_details_visible => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_aspect_items => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_aspect_auto_visible => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_cols_display => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_aspect_display => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_sort_display => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_favorites_display => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_smart_folders_display => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_tags_display => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_bookshelf_display => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_collections_display => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_collection_target_id => "同上";
        pinned_collections => "同上";
        toolbar_favorites_collapsed => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_smart_folders_collapsed => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_tags_collapsed => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_bookshelf_collapsed => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_collections_collapsed => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_sort_items => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_sort_size_options_migrated => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_sort_name_numeric_desc_options_migrated => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_sort_rating_options_migrated => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_sort_duration_options_migrated => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_sort_page_count_options_migrated => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_sort_shuffle_option_migrated => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_facet_duration_options_migrated => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_facet_page_count_options_migrated => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_facet_filter_items => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_facet_name_filter_index_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        facet_name_filter_width => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_section_order => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_cols => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_aspect => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        show_toolbar_sort => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_section_new_row => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        toolbar_section_drag_enabled => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        menu_layout => @prefs("メニューの並びと表示", "menu/layout", valid_menu_layout, plain, plain) "既存の操作カスタマイズ共有が正本";
        context_menu_layout => @prefs("右クリックメニューの並びと表示", "context-menu/layout", valid_context_menu_layout, plain, plain) "既存の操作カスタマイズ共有が正本";
        keymap => "既存の操作カスタマイズ共有が正本";
        recent_open_with_apps => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        custom_open_with_apps => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        external_tools => @prefs("登録した外部ツール", "external-tools/list", |_, _| true, plain, plain) "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        ai_upscale_enabled => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        ai_upscale_model_override => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        ai_upscale_prefetch_back => @prefs("AI の後方先読み枚数", "prefetch/ai", |v, _| *v <= AI_PREFETCH_MAX, plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        ai_upscale_prefetch_forward => @prefs("AI の前方先読み枚数", "prefetch/ai", |v, _| *v <= AI_PREFETCH_MAX, plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        retained_final_ai_cache_max_entries => @prefs("AI 結果の最大保持枚数", "prefetch/retained-ai-count", |v, _| (RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_MIN..=RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_MAX).contains(v), plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        retained_final_ai_cache_max_mib => @prefs("AI 結果の最大保持メモリ (MB)", "prefetch/retained-ai-memory", |v, _| (RETAINED_FINAL_AI_CACHE_MAX_MIB_MIN..=RETAINED_FINAL_AI_CACHE_MAX_MIB_MAX).contains(v), plain, plain) "CPU/GPU/メモリ/ドライバ/速度の tuning";
        ai_upscale_skip_px => "CPU/GPU/メモリ/ドライバ/速度の tuning";
        ai_denoise_skip_px => "同上";
        ai_upscale_size_limit => @prefs("AI アップスケールの入力サイズ上限", "prefetch/ai-size-limit", valid_ai_limit, plain, plain) "同上";
        ai_denoise_size_limit => @prefs("AI ノイズ除去の入力サイズ上限", "prefetch/ai-size-limit", valid_ai_limit, plain, plain) "同上";
        manga_upscale_size_limit => @prefs("白黒漫画モデルの入力サイズ上限", "prefetch/ai-size-limit", valid_manga_ai_limit, plain, plain) "同上";
        ai_backend => @prefs("AI 推論バックエンド", "ai-backend/backend", valid_ai_backend, plain, plain) "同上";
        erase_inpaint_mono_tolerance => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        global_preset => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        preset_slots => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        post_filter_global_preset_stash => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        post_filter_preset_slot_stashes => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        colorize_preset_slots => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        metadata_export_recursive => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        susie_enabled => @prefs("Susie 画像プラグインを有効にする", "susie/enabled", |_, _| true, plain, plain) "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        susie_allow_parallel => @prefs("プラグインを並列実行する (推奨: ON)", "susie/parallel", |_, _| true, plain, plain) "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        skip_offline_change_scan => @prefs("起動時のオフライン変更走査を省略する", "indexer/offline-change-scan", |_, _| true, plain, plain) "同上";
        update_check_enabled => @prefs("新バージョンを自動的に確認する", "update/automatic", |_, _| true, plain, plain) "接続/送出・ローカル出力方針、自動通信の opt-in は移行先を維持";
        update_check_dismissed_version => "初回/学習/通知/保存版の内部記録";
        network_data_dir_notice_dismissed_for => "初回/学習/通知/保存版の内部記録";
        perf_log_enabled => @prefs("性能ログを記録する (次回起動から有効)", "developer/performance-log", |_, _| true, plain, plain) "初回/学習/通知/保存版の内部記録";
        remote_service_enabled => "接続/送出・ローカル出力方針、自動通信の opt-in は移行先を維持";
        agent_level => "AI 連携の許可は移行先を維持";
        agent_show_thumbnails => "AI 連携の縮小画像送出の許可は移行先を維持";
        agent_show_gps => "AI 連携の撮影位置送出の許可は移行先を維持";
        agent_show_sidecars => "AI 連携の横のファイル送出の許可は移行先を維持";
        agent_show_ai_captions => "AI 連携の AI 説明文の許可は移行先を維持";
        agent_show_auto_tags => "AI 連携の AI が付けたタグの許可は移行先を維持";
        agent_show_transcripts => "AI 連携の文字起こしの許可は移行先を維持";
        agent_show_current_view => "AI 連携の現在地の許可は移行先を維持";
        agent_allow_settings => "AI 連携の設定の許可は移行先を維持";
        remote_video_streaming_enabled => @prefs("リモート端末への動画配信を有効にする", "video/remote-streaming", |_, _| true, plain, plain) "接続/送出・ローカル出力方針、自動通信の opt-in は移行先を維持";
        remote_video_encoder => "接続/送出・ローカル出力方針、自動通信の opt-in は移行先を維持";
        remote_video_quality_default => "接続/送出・ローカル出力方針、自動通信の opt-in は移行先を維持";
        remote_video_segment_window => "接続/送出・ローカル出力方針、自動通信の opt-in は移行先を維持";
        remote_video_mute_local_output => "接続/送出・ローカル出力方針、自動通信の opt-in は移行先を維持";
        remote_video_hide_local_output => "接続/送出・ローカル出力方針、自動通信の opt-in は移行先を維持";
        video_playback_speed => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_seek_strip_state => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_seek_strip_last_choice => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_seek_strip_span => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_seek_bar_locked => @prefs("動画の下部バーとシークストリップの固定", "video/bar-visibility", |_, _| true, video_lock, video_lock) "保持数の prune、EXIF 任意文字列、動画下部固定の scope 外状態変更、デインターレースの性能 tuning";
        video_seek_strip_locked => "保持数の prune、EXIF 任意文字列、動画下部固定の scope 外状態変更、デインターレースの性能 tuning";
        audio_output_mode => "PC 固有の音声出力方式";
        audio_output_device_id => "PC 固有の音声出力機器";
        audio_output_device_label => "PC 固有の音声出力機器の表示名";
        audio_output_sample_rate => "PC 固有の音声出力レート";
        video_autoplay => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_autoplay_mode => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_loop => "現行 enum の互換 mirror";
        video_continuous_mode => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_muted => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_adjustments => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_scale_filter => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_downscale_smoothing_percent => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_anime4k_budget => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_anime4k_measurement => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_preset_slots => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_resume_positions => "同上";
        video_watched_to_end => "同上";
        video_audio_track_choices => "同上";
        reading_history_limit => @prefs("保持件数:", "resume/history-limit", |v, _| (1..=crate::reading_history_db::READING_HISTORY_LIMIT_MAX).contains(v), plain, plain) "保持数の prune、EXIF 任意文字列、動画下部固定の scope 外状態変更、デインターレースの性能 tuning";
        video_hw_decode => @prefs("ハードウェアデコードを有効にする", "video/hardware-decode", |_, _| true, plain, plain) "同上";
        video_deinterlace => @prefs("デインターレース", "video/deinterlace", |_, _| true, plain, plain) "保持数の prune、EXIF 任意文字列、動画下部固定の scope 外状態変更、デインターレースの性能 tuning";
        video_tile_columns => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        video_in_window_mode => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        detached_viewer_enabled => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        detached_viewer_window_placement => "runtime overlay / PC のウィンドウ配置";
        detached_viewer_window_physical_placement => "runtime overlay / PC のウィンドウ配置";
        vst3_enabled => @prefs("VST3 プラグイン処理を有効にする", "vst3/enabled", |_, _| true, plain, plain) "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        vst3_plugins => @prefs("VST3 プラグインチェーン", "vst3/enabled", valid_vst3_paths, vst3_paths, vst3_paths) "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        vst3_plugin_path => "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        vst3_plugin_state => "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        vst3_gui_visible => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        effetune_gui_pos => "runtime overlay / PC のウィンドウ配置";
        effetune_gui_size => "runtime overlay / PC のウィンドウ配置";
        vst3_video_compact => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        vst3_panel_pos => "runtime overlay / PC のウィンドウ配置";
        vst3_chain_slots => "フォント / ツール / LUT / Susie / VST の実ファイル・導入状態・任意 state に依存";
        audio_normalize_enabled => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        audio_normalize_boost_level => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        audio_stem_enabled => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        audio_stem_mode => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        audio_stem_vocal_levels => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        audio_stem_four_levels => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        audio_normalize_target_lufs_milli => "環境設定外で管理する表示/ツールバー/補正/編集/再生状態、またはその互換 carrier";
        last_seen_version => "初回/学習/通知/保存版の内部記録";
        ref_board_hotkey_hint_shown => "付箋ボードの初回案内の内部記録";
        whats_new_acknowledged_version => "初回/学習/通知/保存版の内部記録";
    }
}

/// Serialize only validated transfer fields; excluded values are never inspected.
pub fn export_preferences(settings: &Settings) -> Result<ExportedPreferences, String> {
    capture_export(settings).export()
}

impl ExportSnapshot {
    pub fn export(self) -> Result<ExportedPreferences, String> {
        let (preferences, issues) = project(self);
        let item_count = preferences.len();
        let document = serde_json::json!({ "format": FORMAT, "format_version": 1, "app_version": env!("CARGO_PKG_VERSION"), "preferences": preferences });
        let mut json = serde_json::to_string_pretty(&document)
            .map_err(|_| "設定ファイルを作成できませんでした".to_string())?;
        json.push('\n');
        Ok(ExportedPreferences {
            json,
            issues,
            item_count,
        })
    }
}

// A recursive Value visitor keeps serde_json's normal depth limit and rejects duplicate
// keys even in ignored/unknown objects. Errors deliberately omit untrusted input text.
struct UniqueValue(Value);
impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UniqueVisitor;
        impl<'de> Visitor<'de> for UniqueVisitor {
            type Value = UniqueValue;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("JSON value without duplicate keys")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| UniqueValue(Value::Number(n)))
                    .ok_or_else(|| E::custom("nonfinite"))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueValue(Value::Null))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                self.visit_unit()
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(UniqueValue(value)) = seq.next_element()? {
                    values.push(value);
                }
                Ok(UniqueValue(Value::Array(values)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Value, A::Error> {
                let mut values = Map::new();
                while let Some(key) = object.next_key::<String>()? {
                    if values.contains_key(&key) {
                        return Err(serde::de::Error::custom("duplicate key"));
                    }
                    let UniqueValue(value) = object.next_value()?;
                    values.insert(key, value);
                }
                Ok(UniqueValue(Value::Object(values)))
            }
        }
        deserializer.deserialize_any(UniqueVisitor)
    }
}

pub fn parse_preferences(json: &str) -> Result<ParsedPreferences, String> {
    if json.len() > MAX_PREFERENCES_BYTES {
        return Err("設定ファイルは 1 MiB 以下にしてください".into());
    }
    let UniqueValue(document) = serde_json::from_str(json.strip_prefix('\u{feff}').unwrap_or(json))
        .map_err(|_| {
            "設定ファイルの JSON が正しくありません（重複キーや深さ超過を含みます）".to_string()
        })?;
    let object = document
        .as_object()
        .ok_or("設定ファイルの形式が正しくありません")?;
    if object.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err("環境設定の持ち運びファイルではありません".into());
    }
    if object.get("format_version").and_then(Value::as_u64) != Some(1) {
        return Err("対応していない設定ファイル形式の版です".into());
    }
    let preferences = object
        .get("preferences")
        .and_then(Value::as_object)
        .ok_or("設定項目の形式が正しくありません")?;
    // Only files use the legacy shared-color interpretation. Current field edits
    // (Stage1/AI) share validation, but must keep image and video independent.
    let mut preferences = preferences.clone();
    canonicalize_video_margin_color(&mut preferences);
    Ok(parse_items(&preferences))
}

pub fn read_preferences(path: &Path) -> Result<ParsedPreferences, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| {
            file.take((MAX_PREFERENCES_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| "設定ファイルを読み込めませんでした".to_string())?;
    if bytes.len() > MAX_PREFERENCES_BYTES {
        return Err("設定ファイルは 1 MiB 以下にしてください".into());
    }
    let json = std::str::from_utf8(&bytes)
        .map_err(|_| "設定ファイルは UTF-8 にしてください".to_string())?;
    parse_preferences(json)
}

pub fn write_preferences(path: &Path, json: &str) -> Result<(), String> {
    // tempfile owns cleanup, including failed publication. It is always a sibling;
    // the existing destination is never opened with truncate.
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::Builder::new()
        .prefix(".mivprefs-")
        .tempfile_in(parent)
        .map_err(|_| "設定ファイルの一時ファイルを作成できませんでした".to_string())?;
    temp.write_all(json.as_bytes())
        .and_then(|_| temp.flush())
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|_| "設定ファイルを書き込めませんでした".to_string())?;
    let (file, temp_path) = temp.into_parts();
    drop(file);
    crate::archive_converter::replace_file_atomic(&temp_path, path, false)
        .map_err(|_| "設定ファイルを保存できませんでした".to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn music_bass_threads_1162_transfer_roundtrip_missing_and_invalid() {
        let mut destination = Settings::default();
        assert_eq!(destination.music_bass_analysis, MusicBassAnalysis::Light);
        for mode in MusicBassAnalysis::all() {
            let source = Settings {
                music_bass_analysis: *mode,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty());
            let raw: Value = serde_json::from_str(&exported.json).unwrap();
            assert_eq!(
                raw["preferences"]["music_bass_analysis"],
                serde_json::to_value(mode).unwrap()
            );
            destination.music_bass_analysis = if *mode == MusicBassAnalysis::Off {
                MusicBassAnalysis::Fast
            } else {
                MusicBassAnalysis::Off
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.music_bass_analysis, *mode);
            let report = parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 0);
            assert_eq!(destination.music_bass_analysis, *mode);
            for invalid in [
                json!("light"),
                json!("Future"),
                json!(1),
                json!(false),
                Value::Null,
            ] {
                let report = parse_preferences(&document(json!({"music_bass_analysis":invalid})))
                    .unwrap()
                    .apply_to(&mut destination);
                assert_eq!(report.accepted_count, 0);
                assert_eq!(report.unknown_count, 0);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.music_bass_analysis, *mode);
            }
        }
    }

    #[test]
    fn upscale_select_slots_transfer_preserves_both_rules_unknown_targets_and_empty_slots() {
        use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
        let mut source = Settings::default();
        source.upscale_select_slots[0] = Some(UpscaleSelectSlot {
            name: "写真".into(),
            rule: UpscaleSelectRule::Size {
                metric: SelectionSizeMetric::LongEdge,
                threshold: 2048,
                at_least: Some("future-model".into()),
                below: None,
            },
        });
        source.upscale_select_slots[4] = Some(UpscaleSelectSlot {
            name: "種類".into(),
            rule: UpscaleSelectRule::ImageType {
                photo: Some("user:00112233445566778899aabbccddeeff".into()),
                illustration: Some("realesrgan_anime".into()),
                comic: None,
                three_d: None,
            },
        });
        let exported = export_preferences(&source).unwrap();
        assert!(exported.issues.is_empty());
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert_eq!(
            destination.upscale_select_slots,
            source.upscale_select_slots
        );
        let raw = serde_json::to_value(&source.upscale_select_slots).unwrap();
        let row = capture_stage1(&source, false, false)
            .into_iter()
            .find(|row| row.key == "upscale_select_slots")
            .unwrap();
        assert_eq!(row.value, raw);
        // Import only changes the opening-time draft; source remains untouched.
        let empty = document(json!({"upscale_select_slots": [null, null, null, null, null]}));
        parse_preferences(&empty)
            .unwrap()
            .apply_to(&mut destination);
        assert!(destination.upscale_select_slots.iter().all(Option::is_none));
        assert!(source.upscale_select_slots[0].is_some());
        for invalid in [
            json!([null]),
            json!([{"name":"bad","rule":{"kind":"size","metric":"long_edge","threshold":4,"at_least":"auto","below":null}},null,null,null,null]),
            json!([{"name":"bad","rule":{"kind":"image_type","photo":"select:2","illustration":null,"comic":null,"three_d":null}},null,null,null,null]),
        ] {
            let report = parse_preferences(&document(json!({"upscale_select_slots": invalid})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 0);
            assert_eq!(report.issues.len(), 1);
            assert!(destination.upscale_select_slots.iter().all(Option::is_none));
        }
    }

    #[test]
    fn ref_board_hotkeys_transfer_normalizes_legacy_without_relaxing_new_entries() {
        let legacy = json!({"menu":"Ctrl+Shift+Alt+Z", "toggle_display":"none", "toggle_mode":"F13", "next_board":"F14", "previous_board":"none"});
        let expected: crate::ref_board::hotkey_preferences::RefBoardHotkeys =
            serde_json::from_value(legacy.clone()).unwrap();
        let mut destination = Settings::default();
        let report = parse_preferences(&document(json!({"ref_board_hotkeys":legacy})))
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        assert_eq!(report.accepted_count, 1);
        assert_eq!(destination.ref_board_hotkeys, expected);
        assert!(destination.ref_board_hotkeys.menu.enabled);
        assert!(!destination.ref_board_hotkeys.toggle_display.enabled);
        assert_eq!(
            destination
                .ref_board_hotkeys
                .toggle_display
                .effective()
                .to_string(),
            "Ctrl+Shift+Alt+X"
        );
        assert!(!destination.ref_board_hotkeys.capture_region.enabled);
        let canonical = serde_json::to_value(expected).unwrap();
        for malformed in [
            {
                let mut raw = canonical.clone();
                raw.as_object_mut().unwrap().remove("capture_region");
                raw
            },
            {
                let mut raw = canonical.clone();
                raw["menu"] = json!({"key":"F13"});
                raw
            },
            {
                let mut raw = canonical.clone();
                raw["menu"] = json!({"enabled":true});
                raw
            },
            {
                let mut raw = canonical.clone();
                raw["menu"]["enabled"] = json!("true");
                raw
            },
            {
                let mut raw = canonical.clone();
                raw["menu"]["key"] = json!("F12");
                raw
            },
            json!({"menu":"F12", "toggle_display":"none", "toggle_mode":"none", "next_board":"none", "previous_board":"none"}),
        ] {
            let before = destination.ref_board_hotkeys.clone();
            let report = parse_preferences(&document(json!({"ref_board_hotkeys": malformed})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 0);
            assert_eq!(report.issues.len(), 1);
            assert_eq!(destination.ref_board_hotkeys, before);
        }
    }

    #[test]
    fn ref_board_hotkeys_transfer_roundtrip_and_rejects_invalid_values() {
        let mut source = Settings::default();
        source
            .ref_board_hotkeys
            .menu
            .set("Alt+F13".parse().unwrap());
        source
            .ref_board_hotkeys
            .toggle_display
            .set("Ctrl+D9".parse().unwrap());
        source
            .ref_board_hotkeys
            .toggle_mode
            .set("Shift+M".parse().unwrap());
        source
            .ref_board_hotkeys
            .next_board
            .set("F1".parse().unwrap());
        source
            .ref_board_hotkeys
            .previous_board
            .set("Ctrl+F24".parse().unwrap());
        let exported = export_preferences(&source).unwrap();
        assert!(exported.issues.is_empty());
        let wire: Value = serde_json::from_str(&exported.json).unwrap();
        assert_eq!(
            wire["preferences"]["ref_board_hotkeys"],
            serde_json::to_value(&source.ref_board_hotkeys).unwrap()
        );
        assert!(
            classifications()
                .iter()
                .any(|(key, reason)| *key == "ref_board_hotkeys" && reason.is_none())
        );
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert_eq!(destination.ref_board_hotkeys, source.ref_board_hotkeys);
        for invalid in [
            json!("A"),
            json!("D0"),
            json!("F12"),
            json!("Ctrl+F12"),
            json!("Ctrl+Unknown"),
            json!(null),
            json!(42),
        ] {
            for operation in [
                "menu",
                "toggle_display",
                "toggle_mode",
                "next_board",
                "previous_board",
            ] {
                let mut hotkeys = serde_json::to_value(&source.ref_board_hotkeys).unwrap();
                hotkeys[operation]["key"] = invalid.clone();
                let before = destination.ref_board_hotkeys.clone();
                let report = parse_preferences(&document(json!({"ref_board_hotkeys": hotkeys})))
                    .unwrap()
                    .apply_to(&mut destination);
                assert_eq!(report.accepted_count, 0);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(report.unknown_count, 0);
                assert_eq!(destination.ref_board_hotkeys, before);
                let mut invalid_source = source.clone();
                invalid_source.ref_board_hotkeys = serde_json::from_value(hotkeys).unwrap();
                let rejected_export = export_preferences(&invalid_source).unwrap();
                assert_eq!(rejected_export.issues.len(), 1);
                let rejected: Value = serde_json::from_str(&rejected_export.json).unwrap();
                assert!(rejected["preferences"].get("ref_board_hotkeys").is_none());
            }
        }
    }

    #[test]
    fn idle_prepare_preferences_roundtrip_and_invalid_choices() {
        let mut source = Settings::default();
        source.idle_prepare_enabled = false;
        source.idle_prepare_wait_for_gpu = false;
        source.idle_prepare_quiet_minutes = 10;
        source.idle_prepare_while_minimized = false;
        source.idle_prepare_on_battery = true;
        source.idle_prepare_min_free_gb = 50;
        let exported = export_preferences(&source).unwrap();
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert!(!destination.idle_prepare_enabled);
        assert!(!destination.idle_prepare_wait_for_gpu);
        assert_eq!(destination.idle_prepare_quiet_minutes, 10);
        assert!(!destination.idle_prepare_while_minimized);
        assert!(destination.idle_prepare_on_battery);
        assert_eq!(destination.idle_prepare_min_free_gb, 50);
        let report = parse_preferences(&document(
            json!({"idle_prepare_quiet_minutes": 4, "idle_prepare_min_free_gb": 21}),
        ))
        .unwrap()
        .apply_to(&mut destination);
        assert_eq!(report.issues.len(), 2);
        assert_eq!(destination.idle_prepare_quiet_minutes, 10);
        assert_eq!(destination.idle_prepare_min_free_gb, 50);
    }

    #[test]
    fn video_margin_transfer_legacy_new_precedence_missing_invalid_and_export() {
        for (items, image, video, issues) in [
            (json!({}), [1, 2, 3], [4, 5, 6], 0),
            (
                json!({"fullscreen_image_margin_color": [17, 34, 51]}),
                [17, 34, 51],
                [17, 34, 51],
                0,
            ),
            (
                json!({"fullscreen_image_margin_color": [17, 34, 51], "fullscreen_video_margin_color": [90, 80, 70]}),
                [17, 34, 51],
                [90, 80, 70],
                0,
            ),
            (
                json!({"fullscreen_video_margin_color": [90, 80, 70]}),
                [1, 2, 3],
                [90, 80, 70],
                0,
            ),
            (
                json!({"fullscreen_image_margin_color": [17, 34, 51], "fullscreen_video_margin_color": null}),
                [17, 34, 51],
                [4, 5, 6],
                1,
            ),
        ] {
            let mut destination = Settings {
                fullscreen_image_margin_color: [1, 2, 3],
                fullscreen_video_margin_color: [4, 5, 6],
                ..Settings::default()
            };
            let report = parse_preferences(&document(items))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.issues.len(), issues);
            assert_eq!(report.unknown_count, 0);
            assert_eq!(destination.fullscreen_image_margin_color, image);
            assert_eq!(destination.fullscreen_video_margin_color, video);
            let (map, export_issues) = project(capture_export(&destination));
            assert!(export_issues.is_empty());
            assert_eq!(map["fullscreen_image_margin_color"], json!(image));
            assert_eq!(map["fullscreen_video_margin_color"], json!(video));
        }
    }

    #[test]
    fn progress_style_transfer_roundtrip_missing_and_unknown_preserve_destination() {
        for &style in FullscreenProgressStyle::all() {
            let source = Settings {
                fullscreen_progress_style: style,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let mut destination = Settings::default();
            assert!(
                parse_preferences(&exported.json)
                    .unwrap()
                    .apply_to(&mut destination)
                    .issues
                    .is_empty()
            );
            assert_eq!(destination.fullscreen_progress_style, style);
            for items in [
                json!({}),
                json!({"fullscreen_progress_style":"FutureStyle"}),
            ] {
                parse_preferences(&document(items))
                    .unwrap()
                    .apply_to(&mut destination);
                assert_eq!(destination.fullscreen_progress_style, style);
            }
        }
    }

    #[test]
    fn seek_page_label_position_transfer_roundtrip_missing_and_invalid() {
        for &position in FullscreenSeekPageLabelPosition::all() {
            let source = Settings {
                fullscreen_seek_page_label_position: position,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let mut destination = Settings::default();
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.fullscreen_seek_page_label_position, position);
            for items in [
                json!({}),
                json!({"fullscreen_seek_page_label_position": "FuturePosition"}),
            ] {
                parse_preferences(&document(items))
                    .unwrap()
                    .apply_to(&mut destination);
                assert_eq!(destination.fullscreen_seek_page_label_position, position);
            }
        }
    }

    #[test]
    fn container_icon_kinds_legacy_transfer_partial_and_new_precedence() {
        use crate::grid_item::ContainerIconKinds as Kinds;
        let partial = Kinds {
            folder: true,
            archive: false,
            pdf_epub: true,
        };
        for (items, expected, accepted, issues) in [
            (
                json!({"thumb_container_type_icon_only": true}),
                Kinds::ALL,
                1,
                0,
            ),
            (
                json!({"thumb_container_type_icon_only": false}),
                Kinds::NONE,
                1,
                0,
            ),
            (json!({}), partial, 0, 0),
            (
                json!({"thumb_container_type_icon_only": "bad"}),
                partial,
                0,
                1,
            ),
            (
                json!({"thumb_container_icon_kinds": partial, "thumb_container_type_icon_only": true}),
                partial,
                1,
                0,
            ),
            (
                json!({"thumb_container_icon_kinds": partial, "thumb_container_type_icon_only": "bad"}),
                partial,
                1,
                0,
            ),
            (
                json!({"thumb_container_icon_kinds": "bad", "thumb_container_type_icon_only": true}),
                partial,
                0,
                1,
            ),
        ] {
            let mut destination = Settings {
                thumb_container_icon_kinds: partial,
                ..Settings::default()
            };
            let report = parse_preferences(&document(items))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, accepted);
            assert_eq!(report.unknown_count, 0);
            assert_eq!(report.issues.len(), issues);
            if issues != 0 {
                assert_eq!(report.issues[0], issue("種類のアイコンで表示する項目"));
            }
            assert_eq!(destination.thumb_container_icon_kinds, expected);
            let (map, _) = project(capture_export(&destination));
            assert_eq!(
                map["thumb_container_icon_kinds"],
                serde_json::to_value(expected).unwrap()
            );
            assert!(!map.contains_key("thumb_container_type_icon_only"));
        }
    }

    #[test]
    fn same_name_folder_book_legacy_transfer_partial_and_new_precedence() {
        use crate::same_name_folder_book::{KEY, LEGACY_KEY, SameNameFolderBookPolicy as Policy};
        for (old, expected) in [(true, Policy::PreferBook), (false, Policy::ShowBoth)] {
            let parsed = parse_items(serde_json::json!({LEGACY_KEY: old}).as_object().unwrap());
            let mut destination = Settings::default();
            destination.same_name_folder_book = Policy::PreferFolder;
            let report = parsed.apply_to(&mut destination);
            assert_eq!(report.accepted_count, 1);
            assert_eq!(report.unknown_count, 0);
            assert!(report.issues.is_empty());
            assert_eq!(destination.same_name_folder_book, expected);
        }
        let mut destination = Settings::default();
        destination.same_name_folder_book = Policy::PreferFolder;
        parse_items(&serde_json::Map::new()).apply_to(&mut destination);
        assert_eq!(destination.same_name_folder_book, Policy::PreferFolder);
        let parsed = parse_items(
            serde_json::json!({KEY:"show_both",LEGACY_KEY:true})
                .as_object()
                .unwrap(),
        );
        assert_eq!(parsed.apply_to(&mut destination).accepted_count, 1);
        assert_eq!(destination.same_name_folder_book, Policy::ShowBoth);
        let parsed = parse_items(
            serde_json::json!({KEY:"future",LEGACY_KEY:true,"slideshow_interval_secs":9.0})
                .as_object()
                .unwrap(),
        );
        let report = parsed.apply_to(&mut destination);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(destination.same_name_folder_book, Policy::ShowBoth);
        assert_eq!(destination.slideshow_interval_secs, 9.0);
        let (map, _) = project(capture_export(&destination));
        assert_eq!(map[KEY], "show_both");
        assert!(!map.contains_key(LEGACY_KEY));
    }

    use super::*;
    use serde_json::json;

    // Preserve this first-version fixture when adding v1 keys in future releases.
    const INITIAL_V1: &str = r#"{"format":"mimageviewer.preferences","format_version":1,"app_version":"4.3.0","preferences":{"ui_theme":"Dark","show_hidden_files":true,"video_seek_small_secs":3,"still_bottom_chrome":{"lock":"BarOnly","visible":true}}}"#;

    fn document(items: Value) -> String {
        json!({"format": FORMAT, "format_version": 1, "preferences": items}).to_string()
    }

    #[test]
    fn page_jump_1312_transfer_and_range_rejection() {
        let source = Settings {
            fullscreen_page_jump_small_pages: 7,
            fullscreen_page_jump_medium_pages: 23,
            fullscreen_page_jump_large_pages: 111,
            ..Settings::default()
        };
        let exported = export_preferences(&source).unwrap();
        let mut dest = Settings::default();
        assert!(
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut dest)
                .issues
                .is_empty()
        );
        assert_eq!(
            (
                dest.fullscreen_page_jump_small_pages,
                dest.fullscreen_page_jump_medium_pages,
                dest.fullscreen_page_jump_large_pages
            ),
            (7, 23, 111)
        );
        for key in [
            "fullscreen_page_jump_small_pages",
            "fullscreen_page_jump_medium_pages",
            "fullscreen_page_jump_large_pages",
        ] {
            let rows = capture_stage1(&dest, false, false);
            assert!(rows.iter().any(|r| r.key == key));
            assert!(STAGE1_MARKED_ANCHORS.contains(&(key, "spread/page-jump-steps")));
            for value in [0, 10000] {
                let changes = json!({key: value});
                assert!(stage1_validate(&dest, changes.as_object().unwrap()).is_err());
                let report = parse_preferences(&document(json!({key: value})))
                    .unwrap()
                    .apply_to(&mut dest);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(
                    (
                        dest.fullscreen_page_jump_small_pages,
                        dest.fullscreen_page_jump_medium_pages,
                        dest.fullscreen_page_jump_large_pages
                    ),
                    (7, 23, 111)
                );
            }
        }
    }

    #[test]
    fn frame_jump_1354_transfer_and_range_rejection() {
        let source = Settings {
            video_frame_jump_small_frames: 7,
            video_frame_jump_medium_frames: 23,
            video_frame_jump_large_frames: 111,
            ..Settings::default()
        };
        let exported = export_preferences(&source).unwrap();
        let mut dest = Settings::default();
        assert!(
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut dest)
                .issues
                .is_empty()
        );
        assert_eq!(
            (
                dest.video_frame_jump_small_frames,
                dest.video_frame_jump_medium_frames,
                dest.video_frame_jump_large_frames
            ),
            (7, 23, 111)
        );
        for key in [
            "video_frame_jump_small_frames",
            "video_frame_jump_medium_frames",
            "video_frame_jump_large_frames",
        ] {
            let rows = capture_stage1(&dest, false, false);
            assert!(rows.iter().any(|r| r.key == key));
            assert!(STAGE1_MARKED_ANCHORS.contains(&(key, "video/frame-jump-steps")));
            for value in [0, 301] {
                let changes = json!({key: value});
                assert!(stage1_validate(&dest, changes.as_object().unwrap()).is_err());
                let report = parse_preferences(&document(json!({key: value})))
                    .unwrap()
                    .apply_to(&mut dest);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(
                    (
                        dest.video_frame_jump_small_frames,
                        dest.video_frame_jump_medium_frames,
                        dest.video_frame_jump_large_frames
                    ),
                    (7, 23, 111)
                );
            }
        }
    }

    #[test]
    fn time_millis_1354_transfer_reset_mcp_and_override() {
        let source = Settings {
            video_time_show_millis: true,
            ..Settings::default()
        };
        let exported = export_preferences(&source).unwrap();
        let raw: Value = serde_json::from_str(&exported.json).unwrap();
        assert_eq!(raw["preferences"]["video_time_show_millis"], true);
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert!(destination.video_time_show_millis);

        let defaults = export_preferences(&Settings::default()).unwrap();
        parse_preferences(&defaults.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(
            !destination.video_time_show_millis,
            "reset via default preferences"
        );
        for enabled in [false, true] {
            let mut overridden = Settings::default();
            crate::settings_override::apply(
                &mut overridden,
                &std::ffi::OsString::from(json!({"video_time_show_millis": enabled}).to_string()),
                true,
            )
            .unwrap();
            assert_eq!(overridden.video_time_show_millis, enabled);
            destination.video_time_show_millis = enabled;
            parse_preferences(INITIAL_V1)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.video_time_show_millis, enabled);
            let values = json!({"video_time_show_millis": !enabled});
            let candidate = stage1_validate(&destination, values.as_object().unwrap()).unwrap();
            assert_eq!(candidate.video_time_show_millis, !enabled);
            let row = capture_stage1(&candidate, false, false)
                .into_iter()
                .find(|row| row.key == "video_time_show_millis")
                .unwrap();
            assert_eq!(row.value, json!(!enabled));
        }
    }

    #[test]
    fn music_click_1211_transfer_roundtrip_missing_and_stage1() {
        let source = Settings {
            video_click_toggles_playback: false,
            ..Settings::default()
        };
        let exported = export_preferences(&source).unwrap();
        let raw: Value = serde_json::from_str(&exported.json).unwrap();
        assert_eq!(raw["preferences"]["video_click_toggles_playback"], false);
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert!(!destination.video_click_toggles_playback);

        for enabled in [false, true] {
            destination.video_click_toggles_playback = enabled;
            parse_preferences(INITIAL_V1)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.video_click_toggles_playback, enabled);
            let values = json!({"video_click_toggles_playback": !enabled});
            let candidate = stage1_validate(&destination, values.as_object().unwrap()).unwrap();
            assert_eq!(candidate.video_click_toggles_playback, !enabled);
            let row = capture_stage1(&candidate, false, false)
                .into_iter()
                .find(|row| row.key == "video_click_toggles_playback")
                .unwrap();
            assert_eq!(row.value, json!(!enabled));
            assert_eq!(row.label, "動画・音楽の画面のクリックで再生 / 一時停止する");
        }
    }

    #[test]
    fn board_border_exports_imports_and_is_validated_for_mcp() {
        let source = Settings {
            ref_board_border_enabled: false,
            ..Default::default()
        };
        let exported = export_preferences(&source).unwrap();
        let mut destination = Settings::default();
        assert!(
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination)
                .issues
                .is_empty()
        );
        assert!(!destination.ref_board_border_enabled);
        let values = json!({"ref_board_border_enabled": true});
        assert!(
            stage1_validate(&destination, values.as_object().unwrap())
                .unwrap()
                .ref_board_border_enabled
        );
        let rows = capture_stage1(&source, false, false);
        assert!(rows.iter().any(|row| row.key == "ref_board_border_enabled"));
        for invalid in [json!("false"), json!(1), Value::Null] {
            let values = json!({"ref_board_border_enabled":invalid});
            let report = parse_preferences(&document(values.clone()))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 0);
            assert!(stage1_validate(&destination, values.as_object().unwrap()).is_err());
        }
    }

    #[test]
    fn app_icon_color_transfer_roundtrip_missing_invalid_and_stage1_choices() {
        for color in AppIconColor::ALL {
            let source = Settings {
                app_icon_color: color,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty(), "{:?}", exported.issues);
            let raw: Value = serde_json::from_str(&exported.json).unwrap();
            assert_eq!(raw["preferences"]["app_icon_color"], color.key());
            let mut destination = Settings {
                app_icon_color: different_enum(&color, &AppIconColor::ALL),
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert!(
                report
                    .changed_fields
                    .iter()
                    .any(|label| label == "アプリのアイコンの色")
            );
            assert_eq!(destination.app_icon_color, color);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.app_icon_color, color);
            for invalid in [
                json!("future_color"),
                json!("Pink"),
                json!(true),
                Value::Null,
            ] {
                let changes = json!({"app_icon_color": invalid});
                let report = parse_preferences(&document(changes.clone()))
                    .unwrap()
                    .apply_to(&mut destination);
                assert_eq!(report.accepted_count, 0);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.app_icon_color, color);
                assert!(stage1_validate(&destination, changes.as_object().unwrap()).is_err());
            }
        }

        let settings = Settings::default();
        let rows = capture_stage1(&settings, false, false);
        let row = rows.iter().find(|row| row.key == "app_icon_color").unwrap();
        let choices = row
            .choices
            .as_ref()
            .expect("application icon color choices");
        assert_eq!(choices.len(), AppIconColor::ALL.len());
        for (choice, color) in choices.iter().zip(AppIconColor::ALL) {
            assert_eq!(choice.value, color.key());
            assert_eq!(choice.label, color.display_name());
            let changes = json!({"app_icon_color": choice.value});
            let changed = stage1_validate(&settings, changes.as_object().unwrap()).unwrap();
            assert_eq!(changed.app_icon_color, color);
        }
    }

    fn auto_tag_values(settings: &Settings) -> Value {
        json!({
            "auto_tag_threshold_general": settings.auto_tag_threshold_general,
            "auto_tag_threshold_character": settings.auto_tag_threshold_character,
            "auto_tag_threshold_copyright": settings.auto_tag_threshold_copyright,
            "auto_tag_cap_general": settings.auto_tag_cap_general,
            "auto_tag_cap_character": settings.auto_tag_cap_character,
            "auto_tag_cap_copyright": settings.auto_tag_cap_copyright,
            "auto_tag_name_mode": settings.auto_tag_name_mode,
        })
    }

    #[test]
    fn auto_tag_preferences_transfer_roundtrips_all_seven_fields_and_name_modes() {
        for mode in [
            AutoTagNameMode::Japanese,
            AutoTagNameMode::English,
            AutoTagNameMode::Both,
        ] {
            let source = Settings {
                auto_tag_threshold_general: 0.2,
                auto_tag_threshold_character: 0.95,
                auto_tag_threshold_copyright: 0.6,
                auto_tag_cap_general: 40,
                auto_tag_cap_character: 4,
                auto_tag_cap_copyright: 0,
                auto_tag_name_mode: mode,
                ..Settings::default()
            };
            let expected = auto_tag_values(&source);
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty(), "{:?}", exported.issues);
            let raw: Value = serde_json::from_str(&exported.json).unwrap();
            let entries = classifications();
            let rows = capture_stage1(&source, false, false);
            for key in expected.as_object().unwrap().keys() {
                assert!(
                    entries
                        .iter()
                        .any(|(field, why)| *field == key.as_str() && why.is_none()),
                    "{key}"
                );
                assert_eq!(raw["preferences"][key], expected[key], "{key}");
                assert!(wire_keys().contains(&key.as_str()), "{key}");
                assert!(rows.iter().any(|row| &row.key == key), "{key}");
                assert!(
                    STAGE1_MARKED_ANCHORS
                        .iter()
                        .any(|(field, anchor)| *field == key.as_str()
                            && anchor.starts_with("ai-tagging/")),
                    "{key}"
                );
            }
            let mut destination = Settings::default();
            let report = parse_preferences(&document(expected.clone()))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 7);
            assert_eq!(report.unknown_count, 0);
            assert!(report.issues.is_empty());
            assert_eq!(auto_tag_values(&destination), expected);
            let candidate =
                stage1_validate(&Settings::default(), expected.as_object().unwrap()).unwrap();
            assert_eq!(auto_tag_values(&candidate), expected);
            let mut roundtrip = Settings::default();
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut roundtrip);
            assert_eq!(auto_tag_values(&roundtrip), expected);
        }
    }

    #[test]
    fn auto_tag_preferences_transfer_rejects_malformed_values_without_changing_destination() {
        let invalid = json!({
            "auto_tag_threshold_general": -1,
            "auto_tag_threshold_character": 2,
            "auto_tag_threshold_copyright": null,
            "auto_tag_cap_general": -1,
            "auto_tag_cap_character": "invalid",
            "auto_tag_cap_copyright": false,
            "auto_tag_name_mode": "Future",
        });
        let mut destination = Settings::default();
        let before = auto_tag_values(&destination);
        let report = parse_preferences(&document(invalid.clone()))
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(report.accepted_count, 0);
        assert_eq!(report.unknown_count, 0);
        assert_eq!(report.issues.len(), 7);
        assert_eq!(auto_tag_values(&destination), before);
        for (key, value) in invalid.as_object().unwrap() {
            let changes = Map::from_iter([(key.clone(), value.clone())]);
            assert!(stage1_validate(&destination, &changes).is_err(), "{key}");
        }
        // A future enum or a malformed value must not clobber a recognized item.
        for value in [
            json!("Future"),
            json!(null),
            json!(42),
            json!({}),
            json!([]),
        ] {
            let changes = json!({"auto_tag_name_mode": value, "ui_theme": "Dark"});
            let report = parse_preferences(&document(changes))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 1);
            assert_eq!(report.issues.len(), 1);
            assert_eq!(destination.ui_theme, UiTheme::Dark);
            assert_eq!(auto_tag_values(&destination), before);
        }
    }

    #[test]
    fn auto_tag_preferences_transfer_validates_thresholds_before_f32_rounding() {
        for key in [
            "auto_tag_threshold_general",
            "auto_tag_threshold_character",
            "auto_tag_threshold_copyright",
        ] {
            for (value, valid) in [
                (0.2, true),
                (0.95, true),
                (0.199999999, false),
                (0.950000001, false),
                (0.0, false),
                (1.0, false),
            ] {
                let changes = Map::from_iter([(key.into(), json!(value))]);
                assert_eq!(
                    parse_items(&changes).issues.is_empty(),
                    valid,
                    "{key}: {value}"
                );
                assert_eq!(
                    stage1_validate(&Settings::default(), &changes).is_ok(),
                    valid,
                    "{key}: {value}"
                );
            }
        }
        let source = Settings {
            auto_tag_threshold_general: f32::NAN,
            auto_tag_threshold_character: -1.0,
            auto_tag_threshold_copyright: 2.0,
            ..Settings::default()
        };
        let exported = export_preferences(&source).unwrap();
        assert_eq!(exported.issues.len(), 3);
        let raw: Value = serde_json::from_str(&exported.json).unwrap();
        for key in [
            "auto_tag_threshold_general",
            "auto_tag_threshold_character",
            "auto_tag_threshold_copyright",
        ] {
            assert!(raw["preferences"].get(key).is_none(), "{key}");
        }
    }

    #[test]
    fn auto_tag_preferences_transfer_caps_accept_zero_and_usize_max_but_reject_fractions() {
        for key in [
            "auto_tag_cap_general",
            "auto_tag_cap_character",
            "auto_tag_cap_copyright",
        ] {
            for value in [json!(0), json!(usize::MAX)] {
                let changes = Map::from_iter([(key.into(), value)]);
                assert!(parse_items(&changes).issues.is_empty(), "{key}");
                assert!(
                    stage1_validate(&Settings::default(), &changes).is_ok(),
                    "{key}"
                );
            }
            for value in [json!(-1), json!(0.5), json!(null)] {
                let changes = Map::from_iter([(key.into(), value)]);
                assert_eq!(parse_items(&changes).issues.len(), 1, "{key}");
                assert!(
                    stage1_validate(&Settings::default(), &changes).is_err(),
                    "{key}"
                );
            }
        }
    }

    fn different_enum<T: Clone + Serialize>(current: &T, choices: &[T]) -> T {
        choices
            .iter()
            .find(|value| {
                serde_json::to_value(value).unwrap() != serde_json::to_value(current).unwrap()
            })
            .expect("multiple current UI choices")
            .clone()
    }
    fn nondefault_source() -> Settings {
        let mut settings = Settings::default();
        settings.fullscreen_progress_style = FullscreenProgressStyle::Subtle;
        settings
            .ref_board_hotkeys
            .menu
            .set(crate::ref_board::hotkey::Hotkey::None);
        settings.auto_tag_threshold_general = 0.6;
        settings.auto_tag_threshold_character = 0.7;
        settings.auto_tag_threshold_copyright = 0.8;
        settings.auto_tag_cap_general = 12;
        settings.auto_tag_cap_character = 4;
        settings.auto_tag_cap_copyright = 0;
        settings.auto_tag_name_mode = AutoTagNameMode::English;
        settings.apply_default_spread_to_plain_folders = true;
        settings
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Raw);
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        settings.details_name_colors.enabled = false;
        settings.folder_cell_background = crate::folder_cell_background::FolderCellBackground {
            enabled: true,
            light: [255, 255, 230],
            dark: [30, 35, 20],
        };
        settings.details_name_colors.colors[0] =
            crate::details_name_colors::DetailsNameColor::Custom {
                light: [80, 60, 0],
                dark: [214, 186, 102],
            };
        settings.fullscreen_specified_scale = FullscreenSpecifiedScale {
            width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(725)),
            height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(900)),
        };
        settings.fullscreen_specified_scale_max_tenths = 125;
        settings.raw_brightness = crate::raw::RawBrightness::None;
        settings.ui_theme = different_enum(
            &settings.ui_theme,
            &[UiTheme::System, UiTheme::Light, UiTheme::Dark],
        );
        settings.text_contrast = different_enum(
            &settings.text_contrast,
            &[TextContrast::Standard, TextContrast::Strong],
        );
        settings.app_icon_color = different_enum(&settings.app_icon_color, &AppIconColor::ALL);
        settings.ai_feature_mode = different_enum(
            &settings.ai_feature_mode,
            &[
                AiFeatureMode::Disabled,
                AiFeatureMode::Light,
                AiFeatureMode::HighQuality,
            ],
        );
        settings.detached_viewer_open_images_in_window =
            !settings.detached_viewer_open_images_in_window;
        settings.auto_fullscreen_zip_pdf = !settings.auto_fullscreen_zip_pdf;
        settings.auto_fullscreen_image_folders = !settings.auto_fullscreen_image_folders;
        settings.fullfeature_media_window = !settings.fullfeature_media_window;
        settings.restore_last_cursor = !settings.restore_last_cursor;
        settings.restore_folder_cursor_on_revisit = !settings.restore_folder_cursor_on_revisit;
        settings.preferences_restore_position = !settings.preferences_restore_position;
        settings.notification_duration = NotificationDuration::Long;
        settings.startup_window_state = different_enum(
            &settings.startup_window_state,
            &[
                StartupWindowState::RememberLast,
                StartupWindowState::Normal,
                StartupWindowState::Maximized,
            ],
        );
        settings.grid_click_selection_mode = different_enum(
            &settings.grid_click_selection_mode,
            &[
                GridClickSelectionMode::Check,
                GridClickSelectionMode::Explorer,
            ],
        );
        settings.grid_background_double_click_parent = true;
        settings.grid_open_selected_item_on_click = !settings.grid_open_selected_item_on_click;
        settings.grid_cursor_wrap = !settings.grid_cursor_wrap;
        settings.remember_favorite_view_state = !settings.remember_favorite_view_state;
        settings.grid_display_order = GridDisplayOrder::from_rows([
            vec![],
            vec![],
            vec![GridItemDisplayKind::VideoAudio, GridItemDisplayKind::Image],
            vec![GridItemDisplayKind::Archive, GridItemDisplayKind::Folder],
        ]);
        settings.video_thumbnail_indicator = different_enum(
            &settings.video_thumbnail_indicator,
            &[
                VideoThumbnailIndicator::PlayIcon,
                VideoThumbnailIndicator::BottomLeftBadge,
                VideoThumbnailIndicator::Hidden,
            ],
        );
        settings.thumb_video_hover_preview = !settings.thumb_video_hover_preview;
        settings.audio_thumbnail_indicator = different_enum(
            &settings.audio_thumbnail_indicator,
            &[
                AudioThumbnailIndicator::MusicNoteIcon,
                AudioThumbnailIndicator::BottomLeftBadge,
                AudioThumbnailIndicator::Hidden,
            ],
        );
        settings.thumb_show_media_duration = !settings.thumb_show_media_duration;
        settings.thumb_show_page_count = !settings.thumb_show_page_count;
        settings.thumb_show_resume_meter = !settings.thumb_show_resume_meter;
        settings.thumb_name_prioritize_width = !settings.thumb_name_prioritize_width;
        settings.thumb_show_image_names = !settings.thumb_show_image_names;
        settings.thumb_name_font_scale_percent = if settings.thumb_name_font_scale_percent == 200 {
            100
        } else {
            200
        };
        settings.thumb_name_max_lines = if settings.thumb_name_max_lines == 4 {
            1
        } else {
            4
        };
        settings.selection_info_display_mode = different_enum(
            &settings.selection_info_display_mode,
            &[
                SelectionInfoDisplayMode::Tooltip,
                SelectionInfoDisplayMode::BottomBar,
                SelectionInfoDisplayMode::Both,
                SelectionInfoDisplayMode::Hidden,
            ],
        );
        settings.thumb_tooltip_show_filename = !settings.thumb_tooltip_show_filename;
        settings.thumb_tooltip_show_image_dimensions =
            !settings.thumb_tooltip_show_image_dimensions;
        settings.thumb_tooltip_show_video_duration = !settings.thumb_tooltip_show_video_duration;
        settings.thumb_tooltip_show_kind = !settings.thumb_tooltip_show_kind;
        settings.thumb_tooltip_show_page_count = !settings.thumb_tooltip_show_page_count;
        settings.thumb_tooltip_show_file_size = !settings.thumb_tooltip_show_file_size;
        settings.thumb_tooltip_show_modified = !settings.thumb_tooltip_show_modified;
        settings.thumb_tooltip_show_created = !settings.thumb_tooltip_show_created;
        settings.thumb_tooltip_show_video_dimensions =
            !settings.thumb_tooltip_show_video_dimensions;
        settings.thumb_tooltip_show_video_codec = !settings.thumb_tooltip_show_video_codec;
        settings.thumb_tooltip_show_location = !settings.thumb_tooltip_show_location;
        settings.thumb_tooltip_show_full_location = !settings.thumb_tooltip_show_full_location;
        settings.thumb_tooltip_show_reading_history_last_read =
            !settings.thumb_tooltip_show_reading_history_last_read;
        settings.thumb_tooltip_show_reading_history_progress =
            !settings.thumb_tooltip_show_reading_history_progress;
        settings.show_windows_context_menu_inline = !settings.show_windows_context_menu_inline;
        settings.skip_recycle_bin_delete_confirmation =
            !settings.skip_recycle_bin_delete_confirmation;
        settings.rating_sort_unrated_position = different_enum(
            &settings.rating_sort_unrated_position,
            &[
                crate::rating_sort::RatingSortUnratedPosition::BetweenThreeAndTwo,
                crate::rating_sort::RatingSortUnratedPosition::BelowAll,
            ],
        );
        settings.slideshow_interval_secs = if settings.slideshow_interval_secs == 30.0 {
            0.5
        } else {
            30.0
        };
        settings.flipbook_fps = 24;
        settings.flipbook_mode = crate::flipbook::model::FlipbookMode::PingPong;
        settings.flipbook_order = crate::flipbook::model::FlipbookOrder::Shuffle;
        settings.slideshow_continuous_wait_secs = if settings.slideshow_continuous_wait_secs == 30.0
        {
            0.1
        } else {
            30.0
        };
        settings.slideshow_continuous_scroll_secs =
            if settings.slideshow_continuous_scroll_secs == 5.0 {
                0.0
            } else {
                5.0
            };
        settings.slideshow_continuous_scroll_percent =
            if settings.slideshow_continuous_scroll_percent == 100 {
                1
            } else {
                100
            };
        settings.slideshow_order = different_enum(
            &settings.slideshow_order,
            &[SlideshowOrder::List, SlideshowOrder::Random],
        );
        settings.slideshow_end_action = different_enum(
            &settings.slideshow_end_action,
            &[
                SlideshowEndAction::LoopFolder,
                SlideshowEndAction::NextFolder,
                SlideshowEndAction::Stop,
            ],
        );
        settings.capture_format = different_enum(
            &settings.capture_format,
            &[
                crate::capture::CaptureFormat::Png,
                crate::capture::CaptureFormat::Jpeg95,
                crate::capture::CaptureFormat::Jpeg85,
                crate::capture::CaptureFormat::Jpeg75,
            ],
        );
        settings.bake_stage_book = different_enum(
            &settings.bake_stage_book,
            &[
                crate::bake_stage::BakeStage::Edits,
                crate::bake_stage::BakeStage::Ai,
                crate::bake_stage::BakeStage::DisplayAdjust,
            ],
        );
        settings.bake_stage_export = different_enum(
            &settings.bake_stage_export,
            &[
                crate::bake_stage::BakeStage::Edits,
                crate::bake_stage::BakeStage::Ai,
                crate::bake_stage::BakeStage::DisplayAdjust,
            ],
        );
        settings.bake_stage_export_batch = different_enum(
            &settings.bake_stage_export_batch,
            &[
                crate::bake_stage::BakeStage::Edits,
                crate::bake_stage::BakeStage::Ai,
                crate::bake_stage::BakeStage::DisplayAdjust,
            ],
        );
        settings.bake_stage_external_tool = different_enum(
            &settings.bake_stage_external_tool,
            &[
                crate::bake_stage::BakeStage::Edits,
                crate::bake_stage::BakeStage::Ai,
                crate::bake_stage::BakeStage::DisplayAdjust,
            ],
        );
        settings.clipboard_capture_min_short_side_px = 240;
        settings.bake_stage_clipboard = different_enum(
            &settings.bake_stage_clipboard,
            &[
                crate::bake_stage::BakeStage::Edits,
                crate::bake_stage::BakeStage::Ai,
                crate::bake_stage::BakeStage::DisplayAdjust,
            ],
        );
        settings.archive_file_handling = different_enum(
            &settings.archive_file_handling,
            &[
                ArchiveFileHandling::Ask,
                ArchiveFileHandling::Convert,
                ArchiveFileHandling::Ignore,
            ],
        );
        settings.epub_file_handling = different_enum(
            &settings.epub_file_handling,
            &[
                EpubFileHandling::Ask,
                EpubFileHandling::Convert,
                EpubFileHandling::Ignore,
            ],
        );
        settings.show_hidden_files = !settings.show_hidden_files;
        settings.folder_thumb_sort = different_enum(
            &settings.folder_thumb_sort,
            &[
                SortOrder::FileName,
                SortOrder::Numeric,
                SortOrder::DateAsc,
                SortOrder::DateDesc,
            ],
        );
        settings.folder_thumb_depth = if settings.folder_thumb_depth == 10 {
            0
        } else {
            10
        };
        settings.folder_thumb_layout =
            different_enum(&settings.folder_thumb_layout, FolderThumbLayout::all());
        settings.folder_skip_limit = if settings.folder_skip_limit == 30 {
            1
        } else {
            30
        };
        settings.thumb_cover_auto_crop = !settings.thumb_cover_auto_crop;
        settings.thumb_cover_auto_crop_folders = !settings.thumb_cover_auto_crop_folders;
        settings.thumb_cover_auto_crop_binding = different_enum(
            &settings.thumb_cover_auto_crop_binding,
            &[ReadingDirection::Rtl, ReadingDirection::Ltr],
        );
        settings.edit_restore_prompt_enabled = !settings.edit_restore_prompt_enabled;
        settings.sidecar_backup_enabled = !settings.sidecar_backup_enabled;
        settings.tag_sidecar_backup_enabled = !settings.tag_sidecar_backup_enabled;
        settings.same_name_folder_book =
            crate::same_name_folder_book::SameNameFolderBookPolicy::PreferFolder;
        settings.skip_archive_if_zip_exists = !settings.skip_archive_if_zip_exists;
        settings.skip_epub_if_pdf_exists = !settings.skip_epub_if_pdf_exists;
        settings.skip_image_if_video_exists = !settings.skip_image_if_video_exists;
        settings.skip_duplicate_images = !settings.skip_duplicate_images;
        settings.image_ext_priority.reverse();
        settings.minimize_to_tray_on_close = !settings.minimize_to_tray_on_close;
        settings.pause_indexer_while_minimized = !settings.pause_indexer_while_minimized;
        settings.write_rating_to_xmp = !settings.write_rating_to_xmp;
        settings.reading_history_enabled = !settings.reading_history_enabled;
        settings.save_search_input_history = !settings.save_search_input_history;
        settings.default_spread_mode = different_enum(
            &settings.default_spread_mode,
            &[
                SpreadMode::Single,
                SpreadMode::Ltr,
                SpreadMode::LtrCover,
                SpreadMode::Rtl,
                SpreadMode::RtlCover,
                SpreadMode::SplitLtr,
                SpreadMode::SplitRtl,
            ],
        );
        settings.follow_document_reading_direction = !settings.follow_document_reading_direction;
        settings.remember_spread_shift_per_book = !settings.remember_spread_shift_per_book;
        settings.page_turn_animation_enabled = true;
        settings.page_turn_animation_duration_ms = 600;
        settings.page_turn_animation_style = PageTurnAnimationStyle::Slide;
        settings.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
        settings.default_reading_flow = different_enum(
            &settings.default_reading_flow,
            &[
                ReadingFlow::Paged,
                ReadingFlow::Vertical,
                ReadingFlow::Horizontal,
            ],
        );
        settings.default_reading_direction = different_enum(
            &settings.default_reading_direction,
            &[ReadingDirection::Ltr, ReadingDirection::Rtl],
        );
        settings.final_cover_spread_enabled = !settings.final_cover_spread_enabled;
        settings.auto_view_trim_default_enabled = !settings.auto_view_trim_default_enabled;
        settings.singleton_spread_first_enabled = !settings.singleton_spread_first_enabled;
        settings.singleton_spread_last_enabled = !settings.singleton_spread_last_enabled;
        settings.page_after_cover_alone_enabled = !settings.page_after_cover_alone_enabled;
        settings.last_page_alone_enabled = !settings.last_page_alone_enabled;
        settings.spread_page_gap_px = if settings.spread_page_gap_px == 200 {
            0
        } else {
            200
        };
        settings.continuous_reading_gap_px = if settings.continuous_reading_gap_px == 200 {
            0
        } else {
            200
        };
        settings.fullscreen_image_margin_color = [23, 49, 91];
        settings.fullscreen_video_margin_color = [91, 49, 23];
        settings.fullscreen_seek_page_label_position = FullscreenSeekPageLabelPosition::Right;
        settings.fullscreen_fit_mode = different_enum(
            &settings.fullscreen_fit_mode,
            &[
                FullscreenFitMode::Page,
                FullscreenFitMode::Width,
                FullscreenFitMode::Height,
                FullscreenFitMode::Original,
            ],
        );
        settings.fullscreen_fit_cycle_excluded = vec!["Width".into(), "FutureScale".into()];
        settings.fullscreen_page_start_position = different_enum(
            &settings.fullscreen_page_start_position,
            FullscreenPageStartPosition::all(),
        );
        settings.fullscreen_fit_no_upscale = !settings.fullscreen_fit_no_upscale;
        settings.fullscreen_fit_no_downscale = !settings.fullscreen_fit_no_downscale;
        settings.fullscreen_side_panel_mode = different_enum(
            &settings.fullscreen_side_panel_mode,
            &[FsSidePanelMode::Hover, FsSidePanelMode::ClickToShow],
        );
        settings.top_bar_name_display =
            different_enum(&settings.top_bar_name_display, TopBarNameDisplay::all());
        settings.fullscreen_boundary_notice_visible = !settings.fullscreen_boundary_notice_visible;
        settings.fullscreen_manual_nav_wrap = !settings.fullscreen_manual_nav_wrap;
        settings.fullscreen_manual_nav_advance_folder =
            !settings.fullscreen_manual_nav_advance_folder;
        settings.fullscreen_manual_nav_advance_backward =
            !settings.fullscreen_manual_nav_advance_backward;
        settings.fullscreen_processing_status_visible =
            !settings.fullscreen_processing_status_visible;
        settings.fullscreen_prefetch_status_visible = !settings.fullscreen_prefetch_status_visible;
        settings.panorama_projection = different_enum(
            &settings.panorama_projection,
            &[
                crate::panorama::PanoProjection::Perspective,
                crate::panorama::PanoProjection::Stereographic,
                crate::panorama::PanoProjection::Equidistant,
                crate::panorama::PanoProjection::EquisolidAngle,
            ],
        );
        settings.fullscreen_top_bar_locked = !settings.fullscreen_top_bar_locked;
        settings.fullscreen_chrome_suppression = FullscreenChromeSuppression {
            top: true,
            bottom: true,
            info: true,
            navigator: true,
        };
        settings.fullscreen_fixed_bar_gap_px =
            if settings.fullscreen_fixed_bar_gap_px == FULLSCREEN_FIXED_BAR_GAP_MAX_PX {
                0
            } else {
                FULLSCREEN_FIXED_BAR_GAP_MAX_PX
            };
        settings.fullscreen_seek_direction = different_enum(
            &settings.fullscreen_seek_direction,
            &[
                FullscreenSeekDirection::FollowReading,
                FullscreenSeekDirection::LeftToRight,
            ],
        );
        settings.fullscreen_horizontal_cursor_direction = different_enum(
            &settings.fullscreen_horizontal_cursor_direction,
            &[
                FullscreenHorizontalCursorDirection::FollowPage,
                FullscreenHorizontalCursorDirection::FollowSeekBar,
            ],
        );
        settings.fullscreen_up_down_key_action = different_enum(
            &settings.fullscreen_up_down_key_action,
            FullscreenUpDownKeyAction::all(),
        );
        settings.fullscreen_wheel_action = different_enum(
            &settings.fullscreen_wheel_action,
            FullscreenWheelAction::all(),
        );
        settings.fullscreen_wheel_zoom_step = different_enum(
            &settings.fullscreen_wheel_zoom_step,
            FullscreenWheelZoomStep::all(),
        );
        settings.plane_view_lens = different_enum(
            &settings.plane_view_lens,
            &crate::plane_view::PlaneLensKind::ALL,
        );
        settings.fullscreen_n_scroll_order = different_enum(
            &settings.fullscreen_n_scroll_order,
            FullscreenNScrollOrder::all(),
        );
        settings.fullscreen_n_scroll_step_percent =
            if settings.fullscreen_n_scroll_step_percent == 100 {
                10
            } else {
                100
            };
        settings.fullscreen_n_scroll_wrap_step_percent =
            if settings.fullscreen_n_scroll_wrap_step_percent == Some(100) {
                Some(10)
            } else {
                Some(100)
            };
        settings.fullscreen_smooth_page_scroll = !settings.fullscreen_smooth_page_scroll;
        settings.fullscreen_bound_drag_pan = !settings.fullscreen_bound_drag_pan;
        settings.fullscreen_page_number_overlay = !settings.fullscreen_page_number_overlay;
        settings.fullscreen_keep_on_app_switch = !settings.fullscreen_keep_on_app_switch;
        settings.fullscreen_cursor_hide_delay_secs = if settings.fullscreen_cursor_hide_delay_secs
            == FULLSCREEN_CURSOR_HIDE_DELAY_MAX_SECS
        {
            FULLSCREEN_CURSOR_HIDE_DELAY_MIN_SECS
        } else {
            FULLSCREEN_CURSOR_HIDE_DELAY_MAX_SECS
        };
        settings.fullscreen_jump_mode = different_enum(
            &settings.fullscreen_jump_mode,
            &[FullscreenJumpMode::Percent, FullscreenJumpMode::FixedPages],
        );
        settings.fullscreen_jump_percent =
            if settings.fullscreen_jump_percent == FULLSCREEN_JUMP_PERCENT_MAX {
                FULLSCREEN_JUMP_PERCENT_MIN
            } else {
                FULLSCREEN_JUMP_PERCENT_MAX
            };
        settings.fullscreen_fixed_jump_count =
            if settings.fullscreen_fixed_jump_count == FULLSCREEN_FIXED_JUMP_MAX {
                FULLSCREEN_FIXED_JUMP_MIN
            } else {
                FULLSCREEN_FIXED_JUMP_MAX
            };
        settings.continuous_reading_wheel_scroll_percent =
            if settings.continuous_reading_wheel_scroll_percent == 100 {
                1
            } else {
                100
            };
        settings.continuous_reading_key_scroll_percent =
            if settings.continuous_reading_key_scroll_percent == 100 {
                1
            } else {
                100
            };
        settings.continuous_reading_gamepad_scroll_percent_per_sec =
            if settings.continuous_reading_gamepad_scroll_percent_per_sec == 300 {
                10
            } else {
                300
            };
        settings.still_seek_strip_height = different_enum(
            &settings.still_seek_strip_height,
            &[
                StillSeekStripHeight::Maximum,
                StillSeekStripHeight::Large,
                StillSeekStripHeight::Medium,
                StillSeekStripHeight::Small,
                StillSeekStripHeight::Smallest,
            ],
        );
        settings.still_seek_strip_height_values.smallest =
            if settings.still_seek_strip_height_values.smallest
                == STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
            {
                STILL_SEEK_STRIP_HEIGHT_MIN_POINTS
            } else {
                STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
            };
        settings.still_seek_strip_height_values.small = if settings
            .still_seek_strip_height_values
            .small
            == STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
        {
            STILL_SEEK_STRIP_HEIGHT_MIN_POINTS
        } else {
            STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
        };
        settings.still_seek_strip_height_values.medium =
            if settings.still_seek_strip_height_values.medium == STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
            {
                STILL_SEEK_STRIP_HEIGHT_MIN_POINTS
            } else {
                STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
            };
        settings.still_seek_strip_height_values.large = if settings
            .still_seek_strip_height_values
            .large
            == STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
        {
            STILL_SEEK_STRIP_HEIGHT_MIN_POINTS
        } else {
            STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
        };
        settings.still_seek_strip_height_values.maximum = if settings
            .still_seek_strip_height_values
            .maximum
            == STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
        {
            STILL_SEEK_STRIP_HEIGHT_MIN_POINTS
        } else {
            STILL_SEEK_STRIP_HEIGHT_MAX_POINTS
        };
        settings.still_seek_preview_size = different_enum(
            &settings.still_seek_preview_size,
            &[
                StillSeekPreviewSize::Maximum,
                StillSeekPreviewSize::Large,
                StillSeekPreviewSize::Medium,
                StillSeekPreviewSize::Small,
                StillSeekPreviewSize::Smallest,
            ],
        );
        settings.still_seek_preview_size_values.smallest =
            if settings.still_seek_preview_size_values.smallest
                == STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
            {
                STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS
            } else {
                STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
            };
        settings.still_seek_preview_size_values.small = if settings
            .still_seek_preview_size_values
            .small
            == STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
        {
            STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS
        } else {
            STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
        };
        settings.still_seek_preview_size_values.medium =
            if settings.still_seek_preview_size_values.medium
                == STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
            {
                STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS
            } else {
                STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
            };
        settings.still_seek_preview_size_values.large = if settings
            .still_seek_preview_size_values
            .large
            == STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
        {
            STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS
        } else {
            STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
        };
        settings.still_seek_preview_size_values.maximum =
            if settings.still_seek_preview_size_values.maximum
                == STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
            {
                STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS
            } else {
                STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS
            };
        settings.still_seek_hover_preview_mode = different_enum(
            &settings.still_seek_hover_preview_mode,
            &[
                StillSeekHoverPreviewMode::Always,
                StillSeekHoverPreviewMode::HideWithThumbnailStrip,
                StillSeekHoverPreviewMode::Never,
            ],
        );
        settings.still_seek_bar_with_strip = different_enum(
            &settings.still_seek_bar_with_strip,
            &[StillSeekBarWithStrip::Show, StillSeekBarWithStrip::Hide],
        );
        settings.video_click_toggles_playback = false;
        settings.video_time_show_millis = !settings.video_time_show_millis;
        settings.fullscreen_page_jump_small_pages =
            if settings.fullscreen_page_jump_small_pages == 9999 {
                1
            } else {
                9999
            };
        settings.fullscreen_page_jump_medium_pages =
            if settings.fullscreen_page_jump_medium_pages == 9999 {
                1
            } else {
                9999
            };
        settings.fullscreen_page_jump_large_pages =
            if settings.fullscreen_page_jump_large_pages == 9999 {
                1
            } else {
                9999
            };
        settings.video_frame_jump_small_frames = if settings.video_frame_jump_small_frames == 300 {
            1
        } else {
            300
        };
        settings.video_frame_jump_medium_frames = if settings.video_frame_jump_medium_frames == 300
        {
            1
        } else {
            300
        };
        settings.video_frame_jump_large_frames = if settings.video_frame_jump_large_frames == 300 {
            1
        } else {
            300
        };

        settings.video_volume = if settings.video_volume == VIDEO_VOLUME_MAX {
            0.0
        } else {
            VIDEO_VOLUME_MAX
        };
        settings.video_seek_small_secs = if settings.video_seek_small_secs == VIDEO_SEEK_SECONDS_MAX
        {
            VIDEO_SEEK_SECONDS_MIN
        } else {
            VIDEO_SEEK_SECONDS_MAX
        };
        settings.video_seek_medium_secs =
            if settings.video_seek_medium_secs == VIDEO_SEEK_SECONDS_MAX {
                VIDEO_SEEK_SECONDS_MIN
            } else {
                VIDEO_SEEK_SECONDS_MAX
            };
        settings.video_seek_large_secs = if settings.video_seek_large_secs == VIDEO_SEEK_SECONDS_MAX
        {
            VIDEO_SEEK_SECONDS_MIN
        } else {
            VIDEO_SEEK_SECONDS_MAX
        };
        settings.video_seek_thumbnail_tolerance_secs = if settings
            .video_seek_thumbnail_tolerance_secs
            == VIDEO_SEEK_THUMBNAIL_TOLERANCE_MAX_SECS
        {
            VIDEO_SEEK_THUMBNAIL_TOLERANCE_MIN_SECS
        } else {
            VIDEO_SEEK_THUMBNAIL_TOLERANCE_MAX_SECS
        };
        settings.video_seek_strip_min_interval_secs = if settings.video_seek_strip_min_interval_secs
            == VIDEO_SEEK_STRIP_MIN_INTERVAL_MAX_SECS
        {
            VIDEO_SEEK_STRIP_MIN_INTERVAL_MIN_SECS
        } else {
            VIDEO_SEEK_STRIP_MIN_INTERVAL_MAX_SECS
        };
        settings.video_seek_strip_waveform_span_secs = if settings
            .video_seek_strip_waveform_span_secs
            == VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MAX_SECS
        {
            VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MIN_SECS
        } else {
            VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MAX_SECS
        };
        settings.video_seek_strip_height = different_enum(
            &settings.video_seek_strip_height,
            &[
                crate::video::seek_strip_layout::SeekStripHeight::Maximum,
                crate::video::seek_strip_layout::SeekStripHeight::Large,
                crate::video::seek_strip_layout::SeekStripHeight::Medium,
                crate::video::seek_strip_layout::SeekStripHeight::Small,
                crate::video::seek_strip_layout::SeekStripHeight::Smallest,
            ],
        );
        settings.video_seek_preview_size = different_enum(
            &settings.video_seek_preview_size,
            &[
                VideoSeekPreviewSize::Maximum,
                VideoSeekPreviewSize::Large,
                VideoSeekPreviewSize::Medium,
                VideoSeekPreviewSize::Small,
                VideoSeekPreviewSize::Smallest,
            ],
        );
        settings.video_seek_preview_size_values.smallest =
            if settings.video_seek_preview_size_values.smallest
                == VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
            {
                VIDEO_SEEK_PREVIEW_WIDTH_MIN_POINTS
            } else {
                VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
            };
        settings.video_seek_preview_size_values.small =
            if settings.video_seek_preview_size_values.small == VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
            {
                VIDEO_SEEK_PREVIEW_WIDTH_MIN_POINTS
            } else {
                VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
            };
        settings.video_seek_preview_size_values.medium = if settings
            .video_seek_preview_size_values
            .medium
            == VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
        {
            VIDEO_SEEK_PREVIEW_WIDTH_MIN_POINTS
        } else {
            VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
        };
        settings.video_seek_preview_size_values.large =
            if settings.video_seek_preview_size_values.large == VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
            {
                VIDEO_SEEK_PREVIEW_WIDTH_MIN_POINTS
            } else {
                VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
            };
        settings.video_seek_preview_size_values.maximum =
            if settings.video_seek_preview_size_values.maximum
                == VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
            {
                VIDEO_SEEK_PREVIEW_WIDTH_MIN_POINTS
            } else {
                VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS
            };
        settings.video_seek_strip_height_values.smallest =
            if settings.video_seek_strip_height_values.smallest
                == crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MIN_POINTS
            } else {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            };
        settings.video_seek_strip_height_values.small =
            if settings.video_seek_strip_height_values.small
                == crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MIN_POINTS
            } else {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            };
        settings.video_seek_strip_height_values.medium =
            if settings.video_seek_strip_height_values.medium
                == crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MIN_POINTS
            } else {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            };
        settings.video_seek_strip_height_values.large =
            if settings.video_seek_strip_height_values.large
                == crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MIN_POINTS
            } else {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            };
        settings.video_seek_strip_height_values.maximum =
            if settings.video_seek_strip_height_values.maximum
                == crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MIN_POINTS
            } else {
                crate::video::seek_strip_layout::VIDEO_SEEK_STRIP_HEIGHT_MAX_POINTS
            };
        settings.video_seek_strip_cycle.thumbnails_window =
            !settings.video_seek_strip_cycle.thumbnails_window;
        settings.video_seek_strip_cycle.thumbnails_whole =
            !settings.video_seek_strip_cycle.thumbnails_whole;
        settings.video_seek_strip_cycle.waveform_window =
            !settings.video_seek_strip_cycle.waveform_window;
        settings.video_seek_strip_cycle.waveform_whole =
            !settings.video_seek_strip_cycle.waveform_whole;
        // UI requires at least one candidate; flipping the all-enabled default
        // must produce a valid, different value rather than an empty set.
        settings.video_seek_strip_cycle = settings.video_seek_strip_cycle.normalized();
        settings.video_top_bar_locked = !settings.video_top_bar_locked;
        settings.video_seek_hover_preview_mode = different_enum(
            &settings.video_seek_hover_preview_mode,
            &[
                VideoSeekHoverPreviewMode::Always,
                VideoSeekHoverPreviewMode::HideWithThumbnailStrip,
                VideoSeekHoverPreviewMode::Never,
            ],
        );
        settings.video_seek_bar_with_strip = different_enum(
            &settings.video_seek_bar_with_strip,
            &[VideoSeekBarWithStrip::Show, VideoSeekBarWithStrip::Hide],
        );
        settings.video_loop_mode = different_enum(
            &settings.video_loop_mode,
            &[
                VideoLoopMode::Off,
                VideoLoopMode::Full,
                VideoLoopMode::Chapter,
                VideoLoopMode::Bookmark,
            ],
        );
        settings.video_start_muted = !settings.video_start_muted;
        settings.video_thumb_use_sidecar_image = !settings.video_thumb_use_sidecar_image;
        settings.video_grid_open_starts_from_beginning =
            !settings.video_grid_open_starts_from_beginning;
        settings.video_nav_resume = different_enum(
            &settings.video_nav_resume,
            &[ResumeMode::Resume, ResumeMode::FromStart],
        );
        settings.book_open_resume = different_enum(
            &settings.book_open_resume,
            &[ResumeMode::Resume, ResumeMode::FromStart],
        );
        settings.book_nav_resume = different_enum(
            &settings.book_nav_resume,
            &[ResumeMode::Resume, ResumeMode::FromStart],
        );
        settings.music_open_resume = different_enum(
            &settings.music_open_resume,
            &[ResumeMode::Resume, ResumeMode::FromStart],
        );
        settings.music_nav_resume = different_enum(
            &settings.music_nav_resume,
            &[ResumeMode::Resume, ResumeMode::FromStart],
        );
        settings.music_bass_analysis = MusicBassAnalysis::Fast;
        settings.set_still_bottom_lock(BottomBarLock::BarAndStrip);
        settings.set_still_seek_strip_visible(true);
        settings
    }

    #[test]
    fn fit_cycle_subset_transfer_preserves_unknown_ids_and_rejects_empty_cycle() {
        let mut settings = Settings::default();
        let document = |ids: serde_json::Value| {
            serde_json::json!({
                "format": "mimageviewer.preferences", "format_version": 1,
                "preferences": {"fullscreen_fit_cycle_excluded": ids}
            })
            .to_string()
        };
        let parsed =
            parse_preferences(&document(serde_json::json!(["Width", "FutureScale"]))).unwrap();
        assert!(parsed.apply_to(&mut settings).issues.is_empty());
        assert_eq!(
            settings.fullscreen_fit_cycle_excluded,
            vec!["Width", "FutureScale"]
        );
        let exported = export_preferences(&settings).unwrap();
        assert!(exported.issues.is_empty());
        let mut copy = Settings::default();
        parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut copy);
        assert_eq!(
            copy.fullscreen_fit_cycle_excluded,
            settings.fullscreen_fit_cycle_excluded
        );
        let legacy =
            parse_preferences(&document(json!(["Page", "Width", "Height", "Original"]))).unwrap();
        assert!(legacy.apply_to(&mut settings).issues.is_empty());
        assert!(
            FullscreenFitMode::SpecifiedScale
                .cycle_enabled(&settings.fullscreen_fit_cycle_excluded)
        );
        let before = settings.fullscreen_fit_cycle_excluded.clone();
        let parsed = parse_preferences(&document(serde_json::json!([
            "Page",
            "Width",
            "Height",
            "Original",
            "SpecifiedScale"
        ])))
        .unwrap();
        assert_eq!(parsed.apply_to(&mut settings).issues.len(), 1);
        assert_eq!(settings.fullscreen_fit_cycle_excluded, before);
    }

    #[test]
    fn specified_scale_transfer_validates_complete_values_and_preserves_common_owner() {
        let mut settings = Settings::default();
        let common = FullscreenSpecifiedScale {
            width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(125)),
            height: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(800)),
        };
        settings.fullscreen_specified_scale = common;
        settings.fullscreen_specified_scale_max_tenths = 125;
        let explicit_disabled = FullscreenSpecifiedScale {
            width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(750)),
            height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(725)),
        };
        let mut favorite = FavoriteViewState::from_settings(&settings);
        favorite.fullscreen_specified_scale = Some(explicit_disabled);
        let id = uuid::Uuid::new_v4();
        settings.apply_favorite_view_overlay(id, &favorite);
        let exported = export_preferences(&settings).unwrap();
        let wire: Value = serde_json::from_str(&exported.json).unwrap();
        assert_eq!(
            wire["preferences"]["fullscreen_specified_scale"],
            serde_json::to_value(common).unwrap()
        );
        assert_eq!(
            wire["preferences"]["fullscreen_specified_scale_max_tenths"],
            125
        );
        assert!(!exported.json.contains(&id.to_string()));
        let mut destination = Settings::default();
        parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(destination.fullscreen_specified_scale, common);
        assert_eq!(destination.fullscreen_specified_scale_max_tenths, 125);
        parse_preferences(&document(json!({})))
            .unwrap()
            .apply_to(&mut settings);
        assert_eq!(settings.common_fullscreen_specified_scale(), common);
        let replacement = FullscreenSpecifiedScale {
            width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(32768)),
            height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(10000)),
        };
        let parsed = parse_preferences(&document(json!({
            "fullscreen_specified_scale": replacement,
            "fullscreen_specified_scale_max_tenths": 200
        })))
        .unwrap();
        assert!(parsed.apply_to(&mut settings).issues.is_empty());
        assert_eq!(settings.fullscreen_specified_scale, explicit_disabled);
        assert_eq!(settings.common_fullscreen_specified_scale(), replacement);
        assert_eq!(settings.fullscreen_specified_scale_max_tenths, 200);
        assert_eq!(settings.active_favorite_view_id(), Some(id));
        for invalid_axis in [
            json!({"enabled":false,"value":{"PercentTenths":0}}),
            json!({"enabled":false,"value":{"PercentTenths":10001}}),
            json!({"enabled":false,"value":{"LogicalPixels":0}}),
            json!({"enabled":false,"value":{"LogicalPixels":32769}}),
            json!({"enabled":false,"value":{"LogicalPixels":1.5}}),
            json!({"enabled":false,"value":{"FutureUnit":80}}),
            json!({"enabled":false}),
            json!({"value":{"PercentTenths":800}}),
            json!({"enabled":null,"value":{"PercentTenths":800}}),
            Value::Null,
        ] {
            let invalid = json!({"width":invalid_axis,"height":replacement.height});
            let parsed =
                parse_preferences(&document(json!({"fullscreen_specified_scale":invalid})))
                    .unwrap();
            assert_eq!(parsed.issues.len(), 1, "{invalid}");
            parsed.apply_to(&mut settings);
            assert_eq!(settings.common_fullscreen_specified_scale(), replacement);
        }
        let missing = parse_preferences(&document(json!({
            "fullscreen_specified_scale":{"width":replacement.width}
        })))
        .unwrap();
        assert_eq!(missing.issues.len(), 1);
        // Unknown children remain forward-compatible, while recognized axes must be complete.
        let mut extended = serde_json::to_value(explicit_disabled).unwrap();
        extended
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), json!(true));
        let parsed =
            parse_preferences(&document(json!({"fullscreen_specified_scale":extended}))).unwrap();
        assert!(parsed.apply_to(&mut destination).issues.is_empty());
        assert_eq!(destination.fullscreen_specified_scale, explicit_disabled);
        let reparsed = parse_preferences(&export_preferences(&destination).unwrap().json).unwrap();
        let mut roundtrip = Settings::default();
        assert!(reparsed.apply_to(&mut roundtrip).issues.is_empty());
        assert_eq!(roundtrip.fullscreen_specified_scale, explicit_disabled);
    }

    #[test]
    fn specified_scale_max_transfer_requires_integer_in_range() {
        let mut settings = Settings::default();
        for value in [10, 50, 200] {
            let parsed = parse_preferences(&document(json!({
                "fullscreen_specified_scale_max_tenths":value
            })))
            .unwrap();
            assert!(parsed.apply_to(&mut settings).issues.is_empty());
            assert_eq!(settings.fullscreen_specified_scale_max_tenths, value);
        }
        for invalid in [
            json!(9),
            json!(201),
            json!(-1),
            json!(10.0),
            json!(50.5),
            json!("50"),
            json!(null),
        ] {
            let parsed = parse_preferences(&document(json!({
                "fullscreen_specified_scale_max_tenths":invalid
            })))
            .unwrap();
            assert_eq!(parsed.issues.len(), 1, "{invalid}");
            parsed.apply_to(&mut settings);
            assert_eq!(settings.fullscreen_specified_scale_max_tenths, 200);
        }
    }

    #[test]
    fn grid_background_double_click_transfer_preserves_boolean_and_rejects_wrong_type() {
        let mut settings = Settings::default();
        let parsed = parse_preferences(&document(
            json!({"grid_background_double_click_parent": true}),
        ))
        .unwrap();
        assert!(parsed.apply_to(&mut settings).issues.is_empty());
        assert_eq!(settings.grid_background_double_click_parent, true);
        let exported = export_preferences(&settings).unwrap();
        let mut restored = Settings::default();
        assert!(
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut restored)
                .issues
                .is_empty()
        );
        assert_eq!(restored.grid_background_double_click_parent, true);
        let parsed = parse_preferences(&document(
            json!({"grid_background_double_click_parent": "invalid_boolean"}),
        ))
        .unwrap();
        assert_eq!(parsed.apply_to(&mut settings).issues.len(), 1);
        assert_eq!(settings.grid_background_double_click_parent, true);
    }

    #[test]
    fn details_name_colors_transfer_preserves_disabled_custom_and_rejects_invalid() {
        use crate::details_name_colors::DetailsNameColor;
        let mut source = Settings::default();
        source.details_name_colors.enabled = false;
        source.details_name_colors.colors[2] = DetailsNameColor::Custom {
            light: [55, 80, 15],
            dark: [180, 220, 140],
        };
        let exported = export_preferences(&source).unwrap();
        assert!(exported.issues.is_empty());
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert_eq!(source.details_name_colors, destination.details_name_colors);
        let before = destination.details_name_colors.clone();
        for invalid in [
            json!({"enabled": true, "colors": [{"mode": "custom", "light": [255,255,255], "dark": [0,0,0]}, {"mode":"default"},{"mode":"default"},{"mode":"default"},{"mode":"default"},{"mode":"default"}]}),
            json!({"enabled": true, "colors": [{"mode":"default"}]}),
            json!({"enabled": true}),
            json!({"enabled": true, "colors": [{"mode":"future"},{"mode":"default"},{"mode":"default"},{"mode":"default"},{"mode":"default"},{"mode":"default"}]}),
        ] {
            let parsed =
                parse_preferences(&document(json!({"details_name_colors": invalid}))).unwrap();
            assert_eq!(parsed.issues.len(), 1);
            parsed.apply_to(&mut destination);
            assert_eq!(destination.details_name_colors, before);
        }
        let parsed = parse_preferences(INITIAL_V1).unwrap();
        parsed.apply_to(&mut destination);
        assert_eq!(destination.details_name_colors, before);
    }

    #[test]
    fn folder_cell_background_transfer_low_contrast_roundtrip_and_shape_rejection() {
        use crate::folder_cell_background::FolderCellBackground;
        for enabled in [false, true] {
            let mut source = Settings::default();
            source.folder_cell_background = FolderCellBackground {
                enabled,
                light: [255, 230, 140],
                dark: [220, 220, 220],
            };
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty());
            let mut destination = Settings::default();
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(
                destination.folder_cell_background,
                source.folder_cell_background
            );
            for invalid in [
                json!({"enabled": enabled, "light": [256,244,204], "dark": [58,52,32]}),
                json!({"enabled": "yes"}),
            ] {
                let parsed =
                    parse_preferences(&document(json!({"folder_cell_background": invalid})))
                        .unwrap();
                assert_eq!(parsed.issues.len(), 1);
                parsed.apply_to(&mut destination);
                assert_eq!(
                    destination.folder_cell_background,
                    source.folder_cell_background
                );
            }
        }
    }

    #[test]
    fn spread_shift_memory_transfer_preserves_policy_and_rejects_wrong_type() {
        let mut settings = Settings::default();
        let parsed =
            parse_preferences(&document(json!({"remember_spread_shift_per_book": false}))).unwrap();
        assert!(parsed.apply_to(&mut settings).issues.is_empty());
        assert!(!settings.remember_spread_shift_per_book);
        let exported = export_preferences(&settings).unwrap();
        let mut restored = Settings::default();
        assert!(
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut restored)
                .issues
                .is_empty()
        );
        assert!(!restored.remember_spread_shift_per_book);
        let missing = parse_preferences(&document(json!({}))).unwrap();
        missing.apply_to(&mut settings);
        assert!(!settings.remember_spread_shift_per_book);
        let invalid = parse_preferences(&document(
            json!({"remember_spread_shift_per_book": "invalid_boolean"}),
        ))
        .unwrap();
        assert_eq!(invalid.apply_to(&mut settings).issues.len(), 1);
        assert!(!settings.remember_spread_shift_per_book);
        let value: Value = serde_json::from_str(&exported.json).unwrap();
        assert_eq!(
            value["preferences"]["remember_spread_shift_per_book"],
            false
        );
        assert!(value["preferences"].get("spread_shift_anchor").is_none());
        assert!(value["preferences"].get("spread_shifts").is_none());
    }

    #[test]
    fn auto_view_trim_default_transfer_roundtrip_missing_and_invalid_values() {
        for enabled in [true, false] {
            let source = Settings {
                auto_view_trim_default_enabled: enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let mut destination = Settings {
                auto_view_trim_default_enabled: !enabled,
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.auto_view_trim_default_enabled, enabled);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.auto_view_trim_default_enabled, enabled);
            for invalid in [json!("true"), json!(1), Value::Null] {
                let report = parse_preferences(&document(
                    json!({"auto_view_trim_default_enabled": invalid}),
                ))
                .unwrap()
                .apply_to(&mut destination);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.auto_view_trim_default_enabled, enabled);
            }
        }
    }

    #[test]
    fn folder_thumb_layout_transfer_roundtrip_missing_invalid() {
        for &layout in FolderThumbLayout::all() {
            let source = Settings {
                folder_thumb_layout: layout,
                ..Settings::default()
            };
            let mut destination = Settings {
                folder_thumb_layout: different_enum(&layout, FolderThumbLayout::all()),
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.folder_thumb_layout, layout);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.folder_thumb_layout, layout);
            for invalid in [json!("grid4"), json!(true), json!(4), Value::Null] {
                let report = parse_preferences(&document(json!({"folder_thumb_layout": invalid})))
                    .unwrap()
                    .apply_to(&mut destination);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.folder_thumb_layout, layout);
            }
        }
    }

    #[test]
    fn thumb_cover_auto_crop_binding_transfer_roundtrip_missing_invalid() {
        for binding in [ReadingDirection::Rtl, ReadingDirection::Ltr] {
            let source = Settings {
                thumb_cover_auto_crop_binding: binding,
                ..Settings::default()
            };
            let mut destination = Settings {
                thumb_cover_auto_crop_binding: if binding == ReadingDirection::Rtl {
                    ReadingDirection::Ltr
                } else {
                    ReadingDirection::Rtl
                },
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_cover_auto_crop_binding, binding);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_cover_auto_crop_binding, binding);
            for invalid in [json!("right"), json!(true), json!(1), Value::Null] {
                let report =
                    parse_preferences(&document(json!({"thumb_cover_auto_crop_binding": invalid})))
                        .unwrap()
                        .apply_to(&mut destination);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.thumb_cover_auto_crop_binding, binding);
            }
        }
    }

    #[test]
    fn thumb_cover_auto_crop_folders_transfer_roundtrip_missing_invalid() {
        for enabled in [false, true] {
            let source = Settings {
                thumb_cover_auto_crop_folders: enabled,
                ..Settings::default()
            };
            let mut destination = Settings {
                thumb_cover_auto_crop_folders: !enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_cover_auto_crop_folders, enabled);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_cover_auto_crop_folders, enabled);
            for invalid in [json!("true"), json!(1), Value::Null] {
                let report =
                    parse_preferences(&document(json!({"thumb_cover_auto_crop_folders": invalid})))
                        .unwrap()
                        .apply_to(&mut destination);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.thumb_cover_auto_crop_folders, enabled);
            }
        }
    }

    #[test]
    fn thumb_show_type_icon_transfer_roundtrip_missing_invalid() {
        for enabled in [false, true] {
            let source = Settings {
                thumb_show_type_icon: enabled,
                ..Settings::default()
            };
            let mut destination = Settings {
                thumb_show_type_icon: !enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_show_type_icon, enabled);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_show_type_icon, enabled);
            for invalid in [json!("true"), json!(1), Value::Null] {
                let report = parse_preferences(&document(json!({"thumb_show_type_icon":invalid})))
                    .unwrap()
                    .apply_to(&mut destination);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.thumb_show_type_icon, enabled);
            }
        }
    }

    #[test]
    fn thumb_show_page_count_transfer_roundtrip_missing_invalid() {
        for enabled in [false, true] {
            let source = Settings {
                thumb_show_page_count: enabled,
                ..Settings::default()
            };
            let mut destination = Settings {
                thumb_show_page_count: !enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_show_page_count, enabled);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_show_page_count, enabled);
            for invalid in [json!("true"), json!(1), Value::Null] {
                let report = parse_preferences(&document(json!({"thumb_show_page_count":invalid})))
                    .unwrap()
                    .apply_to(&mut destination);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.thumb_show_page_count, enabled);
            }
        }
    }

    #[test]
    fn page_start_position_transfer_roundtrip_missing_and_invalid_preserve_value() {
        for &position in FullscreenPageStartPosition::all() {
            let source = Settings {
                fullscreen_page_start_position: position,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let mut destination = Settings {
                fullscreen_page_start_position: different_enum(
                    &position,
                    FullscreenPageStartPosition::all(),
                ),
                ..Settings::default()
            };
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.fullscreen_page_start_position, position);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.fullscreen_page_start_position, position);
            for invalid in [json!("FuturePosition"), json!("Unknown"), json!(true)] {
                let report = parse_preferences(&document(
                    json!({"fullscreen_page_start_position": invalid}),
                ))
                .unwrap()
                .apply_to(&mut destination);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.fullscreen_page_start_position, position);
            }
        }
    }

    #[test]
    fn thumb_container_icon_kinds_transfer_roundtrip_missing_invalid() {
        for mask in 0..8 {
            let selected = crate::grid_item::ContainerIconKinds {
                folder: mask & 1 != 0,
                archive: mask & 2 != 0,
                pdf_epub: mask & 4 != 0,
            };
            let source = Settings {
                thumb_container_icon_kinds: selected,
                ..Settings::default()
            };
            let mut destination = Settings {
                thumb_container_icon_kinds: crate::grid_item::ContainerIconKinds {
                    folder: !selected.folder,
                    archive: !selected.archive,
                    pdf_epub: !selected.pdf_epub,
                },
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert!(
                report
                    .changed_fields
                    .iter()
                    .any(|label| { label == "種類のアイコンで表示する項目" })
            );
            assert_eq!(destination.thumb_container_icon_kinds, selected);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_container_icon_kinds, selected);
            for invalid in [
                json!("true"),
                json!(1),
                Value::Null,
                json!({}),
                json!({"folder": true, "archive": false}),
                json!({"folder": true, "archive": false, "pdf_epub": 1}),
            ] {
                let report =
                    parse_preferences(&document(json!({"thumb_container_icon_kinds": invalid})))
                        .unwrap()
                        .apply_to(&mut destination);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.thumb_container_icon_kinds, selected);
            }
        }
    }

    #[test]
    fn fullscreen_in_page_scroll_transfer_roundtrip_missing_and_invalid_preserve_values() {
        let mut source = Settings::default();
        source.fullscreen_up_down_key_action = FullscreenUpDownKeyAction::InPageScroll;
        source.fullscreen_wheel_action = FullscreenWheelAction::InPageScroll;
        source.fullscreen_n_scroll_order = FullscreenNScrollOrder::HorizontalFirst;
        let exported = export_preferences(&source).unwrap();
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert_eq!(
            destination.fullscreen_up_down_key_action,
            source.fullscreen_up_down_key_action
        );
        assert_eq!(
            destination.fullscreen_wheel_action,
            source.fullscreen_wheel_action
        );
        assert_eq!(
            destination.fullscreen_n_scroll_order,
            source.fullscreen_n_scroll_order
        );
        parse_preferences(&document(json!({})))
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(
            destination.fullscreen_up_down_key_action,
            source.fullscreen_up_down_key_action
        );
        assert_eq!(
            destination.fullscreen_wheel_action,
            source.fullscreen_wheel_action
        );
        assert_eq!(
            destination.fullscreen_n_scroll_order,
            source.fullscreen_n_scroll_order
        );
        for field in [
            "fullscreen_up_down_key_action",
            "fullscreen_wheel_action",
            "fullscreen_n_scroll_order",
        ] {
            for invalid in [
                json!("FutureAction"),
                json!("Unknown"),
                json!(true),
                json!(1),
                Value::Null,
            ] {
                let mut values = Map::new();
                values.insert(field.into(), invalid);
                let report = parse_preferences(&document(Value::Object(values)))
                    .unwrap()
                    .apply_to(&mut destination);
                assert_eq!(report.accepted_count, 0, "{field}");
                assert_eq!(report.issues.len(), 1, "{field}");
                assert_eq!(
                    destination.fullscreen_up_down_key_action,
                    source.fullscreen_up_down_key_action
                );
                assert_eq!(
                    destination.fullscreen_wheel_action,
                    source.fullscreen_wheel_action
                );
                assert_eq!(
                    destination.fullscreen_n_scroll_order,
                    source.fullscreen_n_scroll_order
                );
            }
        }
    }

    #[test]
    fn section1856_wheel_zoom_step_transfer_roundtrip_missing_and_invalid_preserve_values() {
        for &step in FullscreenWheelZoomStep::all() {
            let source = Settings {
                fullscreen_wheel_zoom_step: step,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty());
            let mut destination = Settings {
                fullscreen_wheel_zoom_step: different_enum(&step, FullscreenWheelZoomStep::all()),
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert!(
                report
                    .changed_fields
                    .iter()
                    .any(|label| label == "ホイールでの拡大・縮小の刻み")
            );
            assert_eq!(destination.fullscreen_wheel_zoom_step, step);
            let report = parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 0);
            assert_eq!(destination.fullscreen_wheel_zoom_step, step);
            // Transfer follows the existing enum policy: invalid imports leave the destination intact.
            for invalid in [
                json!("FutureStep"),
                json!("Unknown"),
                json!(true),
                json!(50),
                Value::Null,
            ] {
                let report = parse_preferences(&document(json!({
                    "fullscreen_wheel_zoom_step": invalid
                })))
                .unwrap()
                .apply_to(&mut destination);
                assert_eq!(report.accepted_count, 0);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.fullscreen_wheel_zoom_step, step);
            }
        }
    }

    #[test]
    fn plane_view_lens_transfer_roundtrip_missing_and_invalid_preserve_values() {
        for &lens in &crate::plane_view::PlaneLensKind::ALL {
            let source = Settings {
                plane_view_lens: lens,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty());
            let mut destination = Settings {
                plane_view_lens: different_enum(&lens, &crate::plane_view::PlaneLensKind::ALL),
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert!(
                report
                    .changed_fields
                    .iter()
                    .any(|label| label == "魚眼のレンズ")
            );
            assert_eq!(destination.plane_view_lens, lens);
            let report = parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 0);
            assert_eq!(destination.plane_view_lens, lens);
            // Transfer follows the existing enum policy: invalid imports leave the destination intact.
            for invalid in [
                json!("FutureLens"),
                json!("Unknown"),
                json!(true),
                json!(50),
                Value::Null,
            ] {
                let report = parse_preferences(&document(json!({
                    "plane_view_lens": invalid
                })))
                .unwrap()
                .apply_to(&mut destination);
                assert_eq!(report.accepted_count, 0);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.plane_view_lens, lens);
            }
        }
    }

    #[test]
    fn fullscreen_bound_drag_pan_transfer_roundtrip_missing_and_invalid_preserve_values() {
        for enabled in [false, true] {
            let source = Settings {
                fullscreen_bound_drag_pan: enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let mut destination = Settings {
                fullscreen_bound_drag_pan: !enabled,
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.fullscreen_bound_drag_pan, enabled);
            parse_preferences(&document(json!({})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.fullscreen_bound_drag_pan, enabled);
            for invalid in [json!("true"), json!(1), Value::Null] {
                let report = parse_preferences(&document(json!({
                    "fullscreen_bound_drag_pan": invalid
                })))
                .unwrap()
                .apply_to(&mut destination);
                assert_eq!(report.accepted_count, 0);
                assert_eq!(report.issues.len(), 1);
                assert_eq!(destination.fullscreen_bound_drag_pan, enabled);
            }
        }
    }

    #[test]
    fn stem_1406_part_settings_excluded_and_defaulted() {
        let keys = [
            "audio_stem_enabled",
            "audio_stem_mode",
            "audio_stem_vocal_levels",
            "audio_stem_four_levels",
        ];
        let settings = Settings {
            audio_stem_enabled: true,
            audio_stem_mode: 1,
            audio_stem_vocal_levels: [0, 75],
            audio_stem_four_levels: [5, 20, 40, 100],
            ..Default::default()
        };
        let mut value = serde_json::to_value(settings).unwrap();
        for key in keys {
            assert!(
                classifications()
                    .iter()
                    .any(|(name, reason)| *name == key && reason.is_some())
            );
            assert!(!wire_keys().contains(&key));
            value.as_object_mut().unwrap().remove(key);
        }
        let old = serde_json::from_value::<Settings>(value).unwrap();
        assert!(!old.audio_stem_enabled);
        assert_eq!(old.audio_stem_mode, 0);
        assert_eq!(old.audio_stem_vocal_levels, [100; 2]);
        assert_eq!(old.audio_stem_four_levels, [100; 4]);
    }

    #[test]
    fn norm_popup_1377_setting_is_excluded_and_defaults_for_older_data() {
        let key = "audio_normalize_boost_level";
        assert!(
            classifications()
                .iter()
                .any(|(name, reason)| *name == key && reason.is_some())
        );
        assert!(!wire_keys().contains(&key));
        let source = Settings {
            audio_normalize_boost_level: 70,
            ..Settings::default()
        };
        let mut value = serde_json::to_value(source).unwrap();
        assert_eq!(
            serde_json::from_value::<Settings>(value.clone())
                .unwrap()
                .audio_normalize_boost_level,
            70
        );
        value.as_object_mut().unwrap().remove(key);
        assert_eq!(
            serde_json::from_value::<Settings>(value)
                .unwrap()
                .audio_normalize_boost_level,
            0
        );
    }

    #[test]
    fn all_settings_fields_are_classified() {
        let entries = classifications();
        for key in [
            "audio_output_mode",
            "audio_output_device_id",
            "audio_output_device_label",
            "audio_output_sample_rate",
        ] {
            assert!(
                entries
                    .iter()
                    .any(|(name, reason)| *name == key && reason.is_some())
            );
            assert!(!wire_keys().contains(&key));
        }
        assert_eq!(entries.len(), 594); // §1.1406 adds stem_cache_max_bytes and four part volume settings. §1.1377 adds the normalization boost level. §1.1268 adds six idle_prepare settings. Includes video_speed_cycle (§1.1141), thumb_video_hover_preview (§1.1079), fullscreen_manual_nav_advance_backward (§1.1069) and music_bass_analysis (§1.1162). Also the listing shuffle seed and migration marker (§1.1314), and three frame jump settings (§1.1354).
        assert_eq!(
            entries
                .iter()
                .filter(|(_, reason)| reason.is_none())
                .count(),
            216 // §1.1268 adds six idle_prepare settings. §1.1312 adds three page jump settings; §1.1354 adds three frame jump settings. Includes video_time_show_millis (§1.1354).
        );
        assert_eq!(
            entries
                .iter()
                .filter(|(_, reason)| reason.is_some())
                .count(),
            378 // §1.1406 adds stem_cache_max_bytes and four part volume settings. §1.1377 adds the normalization boost level. Includes the listing shuffle seed and migration marker (§1.1314), and the music timeline row length (§1.1297).
        );
        let unique: HashSet<_> = entries.iter().map(|(key, _)| key).collect();
        assert_eq!(unique.len(), entries.len());
        assert!(
            entries
                .iter()
                .any(|(key, reason)| *key == "ref_board_hotkey_hint_shown" && reason.is_some())
        );
        assert!(!wire_keys().contains(&"ref_board_hotkey_hint_shown"));
        assert!(
            entries
                .iter()
                .any(|(key, reason)| *key == "thumb_name_prioritize_width" && reason.is_none())
        );
        assert!(
            entries
                .iter()
                .any(|(key, reason)| *key == "thumb_show_image_names" && reason.is_none())
        );
        for key in [
            "show_toolbar_search_container",
            "show_toolbar_search_local",
            "show_toolbar_search_metadata",
            "show_toolbar_search_everything",
            "show_toolbar_physical_parent_button",
            "show_grid_edge_buttons",
            "toolbar_sort_page_count_options_migrated",
            "toolbar_sort_shuffle_option_migrated",
            "listing_shuffle_seed",
        ] {
            assert!(
                entries
                    .iter()
                    .any(|(field, reason)| *field == key && reason.is_some()),
                "toolbar state must remain classified outside Preferences: {key}"
            );
        }
        assert!(
            entries
                .iter()
                .all(|(_, reason)| reason.is_none_or(|reason| !reason.is_empty()))
        );
        let wire = wire_keys();
        assert!(
            entries
                .iter()
                .any(|(field, reason)| *field == "slideshow_order" && reason.is_none())
        );
        assert!(wire.contains(&"slideshow_order"));
        assert!(
            entries
                .iter()
                .any(|(field, reason)| *field == "folder_thumb_layout" && reason.is_none())
        );
        assert!(wire.contains(&"folder_thumb_layout"));
        assert!(
            entries
                .iter()
                .any(|(field, reason)| *field == "export_batch_options" && reason.is_some())
        );
        assert!(!wire.contains(&"export_batch_options"));
        assert!(
            entries
                .iter()
                .any(|(field, reason)| *field == "export_batch_presets" && reason.is_some())
        );
        assert!(!wire.contains(&"export_batch_presets"));
        for key in [
            "agent_show_sidecars",
            "agent_show_auto_tags",
            "agent_show_current_view",
            "agent_allow_settings",
            "operation_script_enabled",
            "operation_script_notice_confirmed",
        ] {
            assert!(
                entries
                    .iter()
                    .any(|(field, reason)| *field == key && reason.is_some()),
                "AI permissions must remain excluded: {key}"
            );
            assert!(
                !wire.contains(&key),
                "AI permissions must not become writable: {key}"
            );
        }
        // Three still-chrome fields are grouped into one wire key.
        assert_eq!(wire.len(), 214); // §1.1268 adds six idle_prepare settings. §1.1354: 207 - 3 + 1, including video_speed_cycle (§1.1141), thumb_video_hover_preview (§1.1079), fullscreen_manual_nav_advance_backward (§1.1069) and music_bass_analysis (§1.1162).
        assert!(wire.contains(&"video_speed_cycle"));
        assert_eq!(wire.iter().collect::<HashSet<_>>().len(), wire.len());
        let exported = export_preferences(&Settings::default()).unwrap();
        assert!(exported.issues.is_empty(), "{:?}", exported.issues);
        assert_eq!(exported.item_count, wire.len());
        let value: Value = serde_json::from_str(&exported.json).unwrap();
        assert_eq!(
            value["preferences"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<HashSet<_>>(),
            wire.into_iter().collect()
        );
    }

    #[test]
    fn category_and_tag_filters_are_excluded_and_keep_destination() {
        let entries = classifications();
        let wire = wire_keys();
        for field in ["rating_filter", "content_category_filter", "facet_filter"] {
            assert!(
                entries
                    .iter()
                    .any(|(key, reason)| *key == field && reason.is_some())
            );
            assert!(!wire.contains(&field));
        }

        let mut destination = Settings {
            rating_filter: [false, true, false, true, false, true],
            content_category_filter: [true, false, true, false, true],
            ..Settings::default()
        };
        destination.facet_filter.tags.insert("手のタグ".into());
        destination
            .facet_filter
            .auto_tags
            .insert("long_hair".into());
        let before = destination.clone();
        let exported: Value =
            serde_json::from_str(&export_preferences(&destination).unwrap().json).unwrap();
        for field in ["rating_filter", "content_category_filter", "facet_filter"] {
            assert!(exported["preferences"].get(field).is_none());
        }
        parse_preferences(&document(json!({
            "rating_filter": [true, false, true, false, true, false],
            "content_category_filter": [false, true, false, true, false],
            "facet_filter": {"tags": ["incoming"], "auto_tags": ["blue_eyes"]}
        })))
        .unwrap()
        .apply_to(&mut destination);
        assert_eq!(destination.rating_filter, before.rating_filter);
        assert_eq!(
            destination.content_category_filter,
            before.content_category_filter
        );
        assert_eq!(destination.facet_filter, before.facet_filter);
        assert_excluded_unchanged(&before, &destination);
    }

    #[test]
    fn cvd_sim_settings_are_excluded_from_preferences_transfer() {
        let entries = classifications();
        let wire = wire_keys();
        for field in ["cvd_sim_kind", "cvd_sim_severity_percent"] {
            assert!(
                entries
                    .iter()
                    .any(|(name, reason)| *name == field && reason.is_some())
            );
            assert!(!wire.contains(&field));
        }
        let mut destination = Settings::default();
        destination.cvd_sim_kind = crate::cvd_sim::CvdSimKind::Tritan;
        destination.cvd_sim_severity_percent = 30;
        let value: Value =
            serde_json::from_str(&export_preferences(&destination).unwrap().json).unwrap();
        assert!(value["preferences"].get("cvd_sim_kind").is_none());
        assert!(
            value["preferences"]
                .get("cvd_sim_severity_percent")
                .is_none()
        );
        let report = parse_preferences(&document(json!({
            "cvd_sim_kind": "Protan", "cvd_sim_severity_percent": 90
        })))
        .unwrap()
        .apply_to(&mut destination);
        assert_eq!(report.accepted_count, 0);
        assert_eq!(report.unknown_count, 2);
        assert_eq!(destination.cvd_sim_kind, crate::cvd_sim::CvdSimKind::Tritan);
        assert_eq!(destination.cvd_sim_severity_percent, 30);
    }

    #[test]
    fn mask_detect_tool_settings_are_excluded_from_preferences_transfer() {
        let entries = classifications();
        let wire = wire_keys();
        for field in ["mask_detect", "conceal_type", "conceal_presets"] {
            assert!(
                entries
                    .iter()
                    .any(|(name, reason)| *name == field && reason.is_some())
            );
            assert!(!wire.contains(&field));
        }
        let mut source = Settings::default();
        source.mask_detect.ellipse = false;
        source.mask_detect.margin_percent = 30.0;
        source.mask_detect.threshold = 0.75;
        let exported = export_preferences(&source).unwrap();
        assert!(exported.issues.is_empty());
        let value: Value = serde_json::from_str(&exported.json).unwrap();
        assert!(
            !value["preferences"]
                .as_object()
                .unwrap()
                .contains_key("mask_detect")
        );

        let mut destination = Settings::default();
        destination.mask_detect.margin_percent = 42.0;
        destination.mask_detect.threshold = 0.5;
        let before = serde_json::to_value(&destination.mask_detect).unwrap();
        let report = parse_preferences(&document(json!({
            "mask_detect": serde_json::to_value(&source.mask_detect).unwrap()
        })))
        .unwrap()
        .apply_to(&mut destination);
        assert_eq!(report.accepted_count, 0);
        assert_eq!(report.unknown_count, 1);
        assert_eq!(
            serde_json::to_value(&destination.mask_detect).unwrap(),
            before
        );
    }

    #[test]
    fn flipbook_stage1_enum_candidates_validate_and_report_readable_changes() {
        use crate::flipbook::model::{FlipbookMode, FlipbookOrder};
        let before = Settings::default();
        let rows = capture_stage1(&before, false, false);
        for (key, expected, before_label) in [
            (
                "flipbook_mode",
                FlipbookMode::ALL.map(|value| (json!(value), value.label())),
                before.flipbook_mode.label(),
            ),
            (
                "flipbook_order",
                FlipbookOrder::ALL.map(|value| (json!(value), value.label())),
                before.flipbook_order.label(),
            ),
        ] {
            let row = rows.iter().find(|row| row.key == key).unwrap();
            let choices = row.choices.as_ref().expect("flipbook enum choices");
            assert_eq!(choices.len(), expected.len());
            for (choice, (value, label)) in choices.iter().zip(expected) {
                assert_eq!(choice.value, value);
                assert_eq!(choice.label, label);
                let changes = json!({key: value});
                let after = stage1_validate(&before, changes.as_object().unwrap()).unwrap();
                assert_eq!(serde_json::to_value(&after).unwrap()[key], choice.value);
                let report = stage1_changes(&before, &after, &[key.to_owned()]);
                assert_eq!(report.len(), 1);
                assert_eq!(
                    report[0].lines,
                    vec![(String::new(), before_label.to_owned(), label.to_owned())]
                );
            }
        }
    }

    #[test]
    fn flipbook_display_preferences_transfer_and_preferences_commit() {
        use crate::flipbook::model::{FlipbookMode, FlipbookOrder};
        let keys = ["flipbook_fps", "flipbook_mode", "flipbook_order"];
        for key in keys {
            assert!(classifications().contains(&(key, None)));
            assert!(wire_keys().contains(&key));
        }
        let source = Settings {
            flipbook_fps: 24,
            flipbook_mode: FlipbookMode::Once,
            flipbook_order: FlipbookOrder::Reverse,
            ..Default::default()
        };
        let exported = export_preferences(&source).unwrap();
        let mut draft = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut draft);
        assert!(report.issues.is_empty());
        let mut live = Settings::default();
        crate::ui_dialogs::preferences::prepare_preferences_settings_for_commit(
            &mut draft, &mut live,
        );
        assert_eq!(draft.flipbook_fps, 24);
        assert_eq!(draft.flipbook_mode, FlipbookMode::Once);
        assert_eq!(draft.flipbook_order, FlipbookOrder::Reverse);
        let report = parse_preferences(&document(json!({})))
            .unwrap()
            .apply_to(&mut draft);
        assert_eq!(report.accepted_count, 0);
        assert_eq!(draft.flipbook_fps, 24);
        assert_eq!(draft.flipbook_mode, FlipbookMode::Once);
        assert_eq!(draft.flipbook_order, FlipbookOrder::Reverse);
        for (key, value) in [
            ("flipbook_fps", json!(0)),
            ("flipbook_fps", json!(7)),
            ("flipbook_fps", json!(61)),
            ("flipbook_mode", json!("FutureMode")),
            ("flipbook_order", json!("FutureOrder")),
        ] {
            let report = parse_preferences(&document(json!({key:value})))
                .unwrap()
                .apply_to(&mut draft);
            assert_eq!(report.issues.len(), 1, "{key}");
            assert_eq!(draft.flipbook_fps, 24);
            assert_eq!(draft.flipbook_mode, FlipbookMode::Once);
            assert_eq!(draft.flipbook_order, FlipbookOrder::Reverse);
        }
    }

    #[test]
    fn book_page_origins_are_not_settings_transfer_fields() {
        let settings = Settings::default();
        let exported = export_preferences(&settings).unwrap();
        assert!(exported.issues.is_empty());
        let mut document: Value = serde_json::from_str(&exported.json).unwrap();
        for key in [
            "book_page_origins",
            "book_page_origin",
            "book_page_origin.db",
        ] {
            assert!(!wire_keys().contains(&key));
            assert!(!exported.json.contains(key));
            document["preferences"][key] = json!({
                "page_key": "c:/books/private/0001.png",
                "container": "c:/PRIVATE-ORIGIN-1345.zip",
                "kind": "archive_entry",
                "page": "PRIVATE-ENTRY-1345.png"
            });
        }
        let parsed = parse_preferences(&document.to_string()).unwrap();
        assert_eq!(parsed.unknown_count, 3);
        let mut destination = Settings::default();
        let report = parsed.apply_to(&mut destination);
        assert_eq!(report.unknown_count, 3);
        assert!(report.issues.is_empty());
        assert_excluded_unchanged(&settings, &destination);
        let repeated = export_preferences(&destination).unwrap();
        assert_eq!(repeated.json, exported.json);
        assert!(!repeated.json.contains("PRIVATE-ORIGIN-1345"));
        assert!(!repeated.json.contains("PRIVATE-ENTRY-1345"));
    }

    #[test]
    fn image_combine_paths_and_presets_are_excluded_from_transfer() {
        let entries = classifications();
        let wire = wire_keys();
        for field in ["combine_options", "combine_presets"] {
            assert!(
                entries
                    .iter()
                    .any(|(name, reason)| *name == field && reason.is_some())
            );
            assert!(!wire.contains(&field));
        }
        let mut live = Settings::default();
        live.combine_options = Some(crate::image_combine::CombineOptions {
            margin: 20,
            background_color: [12, 34, 56],
            transparent_background: true,
            ..Default::default()
        });
        live.combine_presets
            .push(crate::image_combine::CombinePreset {
                name: "sample".into(),
                options: Default::default(),
            });
        let mut draft = Settings::default();
        draft.overwrite_non_preferences_from(&mut live);
        let options = draft.combine_options.unwrap();
        assert_eq!(options.margin, 20);
        assert_eq!(options.background_color, [12, 34, 56]);
        assert!(options.transparent_background);
        assert_eq!(draft.combine_presets[0].name, "sample");
    }

    #[test]
    fn top_bar_name_display_transfer_and_stage1_choices_validate_all_modes() {
        for &mode in TopBarNameDisplay::all() {
            let source = Settings {
                top_bar_name_display: mode,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let mut destination = Settings {
                top_bar_name_display: TopBarNameDisplay::FileNameInWindow,
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.top_bar_name_display, mode);
            let changes = json!({"top_bar_name_display": mode});
            let candidate = stage1_validate(&source, changes.as_object().unwrap());
            assert!(candidate.is_ok());
        }
        let source = Settings {
            top_bar_name_display: TopBarNameDisplay::FileNameOnly,
            ..Settings::default()
        };
        let row = capture_stage1(&source, false, false)
            .into_iter()
            .find(|row| row.key == "top_bar_name_display")
            .unwrap();
        let choices = row.choices.unwrap();
        assert_eq!(choices.len(), 3);
        for (choice, &mode) in choices.iter().zip(TopBarNameDisplay::all()) {
            assert_eq!(choice.value, serde_json::to_value(mode).unwrap());
            assert_eq!(choice.label, mode.label());
        }
        for invalid in [json!("Unknown"), json!("FutureMode"), Value::Null, json!(1)] {
            let changes = json!({"top_bar_name_display": invalid});
            assert!(stage1_validate(&source, changes.as_object().unwrap()).is_err());
            let mut destination = source.clone();
            let report = parse_preferences(&document(changes))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 0);
            assert_eq!(
                destination.top_bar_name_display,
                TopBarNameDisplay::FileNameOnly
            );
        }
        let mut destination = source.clone();
        parse_preferences(&document(json!({})))
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(
            destination.top_bar_name_display,
            source.top_bar_name_display
        );
    }

    #[test]
    fn thumb_name_settings_transfer_roundtrip_missing_and_invalid_values() {
        let source = Settings {
            thumb_name_font_scale_percent: 175,
            thumb_name_max_lines: 4,
            thumb_name_prioritize_width: true,
            thumb_show_image_names: true,
            ..Settings::default()
        };
        let exported = export_preferences(&source).unwrap();
        let mut destination = Settings::default();
        destination.thumb_show_image_names = false;
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert_eq!(destination.thumb_name_font_scale_percent, 175);
        assert_eq!(destination.thumb_name_max_lines, 4);
        assert!(destination.thumb_name_prioritize_width);
        assert!(destination.thumb_show_image_names);
        assert!(
            report
                .changed_fields
                .iter()
                .any(|field| field == "ファイル名の表示幅を優先する")
        );
        assert!(
            report
                .changed_fields
                .iter()
                .any(|field| field == "サムネイル一覧の名前の文字サイズ")
        );
        assert!(
            report
                .changed_fields
                .iter()
                .any(|field| field == "サムネイル一覧の名前の最大行数")
        );
        assert!(
            report
                .changed_fields
                .iter()
                .any(|field| field == "画像のファイル名を表示する")
        );
        parse_preferences(INITIAL_V1)
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(destination.thumb_name_font_scale_percent, 175);
        assert_eq!(destination.thumb_name_max_lines, 4);
        assert!(destination.thumb_name_prioritize_width);
        assert!(destination.thumb_show_image_names);

        for (field, invalid) in [
            ("thumb_name_font_scale_percent", json!(99)),
            ("thumb_name_font_scale_percent", json!(201)),
            ("thumb_name_font_scale_percent", json!(-1)),
            ("thumb_name_font_scale_percent", json!(150.5)),
            ("thumb_name_max_lines", json!(0)),
            ("thumb_name_max_lines", json!(5)),
            ("thumb_name_max_lines", json!("2")),
            ("thumb_name_max_lines", Value::Null),
            ("thumb_name_prioritize_width", json!("true")),
            ("thumb_name_prioritize_width", json!(1)),
            ("thumb_name_prioritize_width", Value::Null),
            ("thumb_show_image_names", json!("true")),
            ("thumb_show_image_names", json!(1)),
            ("thumb_show_image_names", Value::Null),
        ] {
            let report = parse_preferences(&document(json!({field: invalid})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.issues.len(), 1, "{field}");
            assert_eq!(destination.thumb_name_font_scale_percent, 175);
            assert_eq!(destination.thumb_name_max_lines, 4);
            assert!(destination.thumb_name_prioritize_width);
            assert!(destination.thumb_show_image_names);
        }
        parse_preferences(&document(json!({
            "thumb_name_prioritize_width": false,
            "thumb_show_image_names": false
        })))
        .unwrap()
        .apply_to(&mut destination);
        assert!(!destination.thumb_name_prioritize_width);
        assert!(!destination.thumb_show_image_names);
        let rows = capture_stage1(&Settings::default(), false, false);
        let row = rows
            .iter()
            .find(|row| row.key == "thumb_show_image_names")
            .unwrap();
        assert_eq!(row.value, json!(true));
        for enabled in [true, false] {
            let changes = json!({"thumb_show_image_names": enabled});
            let candidate = stage1_validate(&source, changes.as_object().unwrap()).unwrap();
            assert_eq!(candidate.thumb_show_image_names, enabled);
        }
        for invalid in [json!("true"), json!(1), Value::Null] {
            let changes = json!({"thumb_show_image_names": invalid});
            assert!(stage1_validate(&source, changes.as_object().unwrap()).is_err());
        }
    }

    #[test]
    fn fullscreen_primary_click_transfer_roundtrip_missing_and_invalid_values() {
        let source = Settings {
            fullscreen_primary_click: FullscreenPrimaryClickMode::DoubleClickClose,
            ..Settings::default()
        };
        let exported = export_preferences(&source).unwrap();
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert_eq!(
            destination.fullscreen_primary_click,
            FullscreenPrimaryClickMode::DoubleClickClose
        );
        parse_preferences(INITIAL_V1)
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(
            destination.fullscreen_primary_click,
            FullscreenPrimaryClickMode::DoubleClickClose
        );
        for invalid in [
            json!("future_mode"),
            json!("DoubleClickClose"),
            json!(true),
            json!(0),
            Value::Null,
        ] {
            let report = parse_preferences(&document(json!({"fullscreen_primary_click": invalid})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.issues.len(), 1);
            assert!(report.changed_fields.is_empty());
            assert_eq!(
                destination.fullscreen_primary_click,
                FullscreenPrimaryClickMode::DoubleClickClose
            );
        }
        for (wire, expected) in [
            ("page_turn", FullscreenPrimaryClickMode::PageTurn),
            (
                "double_click_close",
                FullscreenPrimaryClickMode::DoubleClickClose,
            ),
        ] {
            let report = parse_preferences(&document(json!({"fullscreen_primary_click": wire})))
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.fullscreen_primary_click, expected);
        }
    }

    #[test]
    fn page_turn_animation_transfer_roundtrip_missing_and_invalid_values() {
        let source = Settings {
            page_turn_animation_enabled: true,
            page_turn_animation_duration_ms: 350,
            page_turn_animation_style: PageTurnAnimationStyle::Slide,
            ..Settings::default()
        };
        let exported = export_preferences(&source).unwrap();
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert!(destination.page_turn_animation_enabled);
        assert_eq!(destination.page_turn_animation_duration_ms, 350);
        assert_eq!(
            destination.page_turn_animation_style,
            PageTurnAnimationStyle::Slide
        );
        parse_preferences(INITIAL_V1)
            .unwrap()
            .apply_to(&mut destination);
        assert!(destination.page_turn_animation_enabled);
        assert_eq!(destination.page_turn_animation_duration_ms, 350);
        assert_eq!(
            destination.page_turn_animation_style,
            PageTurnAnimationStyle::Slide
        );

        for invalid in [
            json!("future_style"),
            json!("Slide"),
            json!(true),
            json!(0),
            Value::Null,
        ] {
            let report =
                parse_preferences(&document(json!({"page_turn_animation_style": invalid})))
                    .unwrap()
                    .apply_to(&mut destination);
            assert_eq!(report.issues.len(), 1);
            assert!(report.changed_fields.is_empty());
            assert_eq!(
                destination.page_turn_animation_style,
                PageTurnAnimationStyle::Slide
            );
        }
        for (wire, expected) in [
            ("curl", PageTurnAnimationStyle::Curl),
            ("slide", PageTurnAnimationStyle::Slide),
        ] {
            let report = parse_preferences(&document(json!({"page_turn_animation_style": wire})))
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.page_turn_animation_style, expected);
        }

        for duration in [
            json!(99),
            json!(601),
            json!(-1),
            json!(200.5),
            json!("200"),
            Value::Null,
        ] {
            let report = parse_preferences(&document(
                json!({"page_turn_animation_duration_ms": duration}),
            ))
            .unwrap()
            .apply_to(&mut destination);
            assert_eq!(report.issues.len(), 1);
            assert_eq!(destination.page_turn_animation_duration_ms, 350);
        }
        let report = parse_preferences(&document(json!({"page_turn_animation_enabled": "true"})))
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(report.issues.len(), 1);
        assert!(destination.page_turn_animation_enabled);
        for duration in [100, 600] {
            let report = parse_preferences(&document(
                json!({"page_turn_animation_duration_ms": duration}),
            ))
            .unwrap()
            .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.page_turn_animation_duration_ms, duration);
        }
    }

    #[test]
    fn clipboard_bake_stage_transfer_roundtrips_and_preserves_on_missing_or_invalid() {
        use crate::bake_stage::BakeStage;

        for stage in BakeStage::ALL {
            let source = Settings {
                bake_stage_clipboard: stage,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let mut destination = Settings::default();
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.bake_stage_clipboard, stage);
            parse_preferences(INITIAL_V1)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.bake_stage_clipboard, stage);
            let report = parse_preferences(&document(json!({"bake_stage_clipboard": "Unknown"})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.issues.len(), 1);
            assert_eq!(destination.bake_stage_clipboard, stage);
        }
    }

    #[test]
    fn removed_single_page_turn_spine_transfer_is_ignored_and_not_exported() {
        let mut destination = Settings {
            page_turn_animation_enabled: true,
            page_turn_animation_duration_ms: 350,
            ..Settings::default()
        };
        for legacy_value in [
            json!("OwnPage"),
            json!("Moving"),
            json!("FutureMode"),
            json!(true),
            Value::Null,
        ] {
            let report =
                parse_preferences(&document(json!({"page_turn_single_spine": legacy_value})))
                    .unwrap()
                    .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(report.unknown_count, 1);
            assert_eq!(report.accepted_count, 0);
            assert!(report.changed_fields.is_empty());
            assert!(destination.page_turn_animation_enabled);
            assert_eq!(destination.page_turn_animation_duration_ms, 350);
        }
        assert!(
            !export_preferences(&destination)
                .unwrap()
                .json
                .contains("page_turn_single_spine")
        );
    }

    #[test]
    fn preferences_restore_position_transfer_roundtrip_and_missing_preserves_value() {
        for enabled in [false, true] {
            let mut source = Settings::default();
            source.preferences_restore_position = enabled;
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty());
            let mut destination = Settings::default();
            destination.preferences_restore_position = !enabled;
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.preferences_restore_position, enabled);
            parse_preferences(INITIAL_V1)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.preferences_restore_position, enabled);
            let parsed =
                parse_preferences(&document(json!({"preferences_restore_position": "false"})))
                    .unwrap();
            assert_eq!(parsed.issues.len(), 1);
            parsed.apply_to(&mut destination);
            assert_eq!(destination.preferences_restore_position, enabled);
        }
    }

    #[test]
    fn section1795_folder_revisit_default_and_transfer_classification() {
        assert!(
            serde_json::from_str::<Settings>("{}")
                .unwrap()
                .restore_folder_cursor_on_revisit
        );
        for enabled in [false, true] {
            let source = Settings {
                restore_folder_cursor_on_revisit: enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let json: Value = serde_json::from_str(&exported.json).unwrap();
            assert_eq!(
                json["preferences"]["restore_folder_cursor_on_revisit"],
                json!(enabled)
            );
            let mut destination = Settings {
                restore_folder_cursor_on_revisit: !enabled,
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.restore_folder_cursor_on_revisit, enabled);
            parse_preferences(INITIAL_V1)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.restore_folder_cursor_on_revisit, enabled);
            let parsed = parse_preferences(&document(
                json!({"restore_folder_cursor_on_revisit": "false"}),
            ))
            .unwrap();
            assert_eq!(parsed.issues.len(), 1);
            parsed.apply_to(&mut destination);
            assert_eq!(destination.restore_folder_cursor_on_revisit, enabled);
        }
    }

    #[test]
    fn fullscreen_manual_nav_wrap_transfer_roundtrip_missing_and_invalid_values() {
        for enabled in [false, true] {
            let source = Settings {
                fullscreen_manual_nav_wrap: enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty());
            let mut destination = Settings {
                fullscreen_manual_nav_wrap: !enabled,
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.fullscreen_manual_nav_wrap, enabled);
            parse_preferences(INITIAL_V1)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.fullscreen_manual_nav_wrap, enabled);
            for invalid in [json!("true"), json!(1), Value::Null] {
                let parsed =
                    parse_preferences(&document(json!({"fullscreen_manual_nav_wrap": invalid})))
                        .unwrap();
                assert_eq!(parsed.issues.len(), 1);
                parsed.apply_to(&mut destination);
                assert_eq!(destination.fullscreen_manual_nav_wrap, enabled);
            }
        }
    }

    #[test]
    fn boundary_advance_1023_transfer_roundtrip_missing_invalid_and_stage1() {
        for enabled in [false, true] {
            let source = Settings {
                fullscreen_manual_nav_advance_folder: enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty());
            let mut destination = Settings {
                fullscreen_manual_nav_advance_folder: !enabled,
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.fullscreen_manual_nav_advance_folder, enabled);
            parse_preferences(INITIAL_V1)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.fullscreen_manual_nav_advance_folder, enabled);
            let changes = json!({"fullscreen_manual_nav_advance_folder": !enabled});
            let candidate = stage1_validate(&destination, changes.as_object().unwrap()).unwrap();
            assert_eq!(candidate.fullscreen_manual_nav_advance_folder, !enabled);
            let row = capture_stage1(&source, false, false)
                .into_iter()
                .find(|row| row.key == "fullscreen_manual_nav_advance_folder")
                .unwrap();
            assert_eq!(row.value, json!(enabled));
            for invalid in [json!("true"), json!(1), Value::Null] {
                let changes = json!({"fullscreen_manual_nav_advance_folder": invalid});
                let parsed = parse_preferences(&document(changes.clone())).unwrap();
                assert_eq!(parsed.issues.len(), 1);
                parsed.apply_to(&mut destination);
                assert_eq!(destination.fullscreen_manual_nav_advance_folder, enabled);
                assert!(stage1_validate(&destination, changes.as_object().unwrap()).is_err());
            }
        }
    }

    #[test]
    fn boundary_advance_1023_import_legacy_wrap_preserves_advance_priority() {
        let mut destination = Settings {
            fullscreen_manual_nav_advance_folder: true,
            ..Settings::default()
        };
        let report = parse_preferences(&document(json!({"fullscreen_manual_nav_wrap": true})))
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert!(destination.fullscreen_manual_nav_wrap);
        assert!(destination.fullscreen_manual_nav_advance_folder);
        assert_eq!(
            destination.fullscreen_manual_nav_end_action(),
            crate::settings::FsManualNavEndAction::AdvanceFolder
        );
    }

    #[test]
    fn slideshow_order_transfer_roundtrip_legacy_invalid_and_mcp_choices() {
        for order in [SlideshowOrder::List, SlideshowOrder::Random] {
            let source = Settings {
                slideshow_order: order,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let mut destination = Settings::default();
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.slideshow_order, order);
            parse_preferences(INITIAL_V1)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.slideshow_order, order);
            let changes = json!({"slideshow_order": order});
            let candidate = stage1_validate(&destination, changes.as_object().unwrap()).unwrap();
            assert_eq!(candidate.slideshow_order, order);
            let row = capture_stage1(&source, false, false)
                .into_iter()
                .find(|row| row.key == "slideshow_order")
                .unwrap();
            assert_eq!(row.value, json!(order));
            assert_eq!(row.choices.as_ref().unwrap().len(), 2);
            for invalid in [json!("Future"), json!(1), Value::Null] {
                let changes = json!({"slideshow_order": invalid});
                let parsed = parse_preferences(&document(changes.clone())).unwrap();
                assert_eq!(parsed.issues.len(), 1);
                parsed.apply_to(&mut destination);
                assert_eq!(destination.slideshow_order, order);
                assert!(stage1_validate(&destination, changes.as_object().unwrap()).is_err());
            }
        }
    }

    #[test]
    fn section1069_backward_transfer_roundtrip_missing_invalid_and_stage1() {
        for enabled in [false, true] {
            let source = Settings {
                fullscreen_manual_nav_advance_backward: enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            assert!(exported.issues.is_empty());
            let mut destination = Settings {
                fullscreen_manual_nav_advance_backward: !enabled,
                ..Settings::default()
            };
            let report = parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.fullscreen_manual_nav_advance_backward, enabled);
            parse_preferences(INITIAL_V1)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.fullscreen_manual_nav_advance_backward, enabled);
            let changes = json!({"fullscreen_manual_nav_advance_backward": !enabled});
            let candidate = stage1_validate(&destination, changes.as_object().unwrap()).unwrap();
            assert_eq!(candidate.fullscreen_manual_nav_advance_backward, !enabled);
            let row = capture_stage1(&source, false, false)
                .into_iter()
                .find(|row| row.key == "fullscreen_manual_nav_advance_backward")
                .unwrap();
            assert_eq!(row.value, json!(enabled));
            for invalid in [json!("true"), json!(1), Value::Null] {
                let changes = json!({"fullscreen_manual_nav_advance_backward": invalid});
                let parsed = parse_preferences(&document(changes.clone())).unwrap();
                assert_eq!(parsed.issues.len(), 1);
                parsed.apply_to(&mut destination);
                assert_eq!(destination.fullscreen_manual_nav_advance_backward, enabled);
                assert!(stage1_validate(&destination, changes.as_object().unwrap()).is_err());
            }
        }
    }

    #[test]
    fn section1069_partial_import_preserves_backward_and_enables_both_ways() {
        let mut destination = Settings {
            fullscreen_manual_nav_advance_backward: true,
            ..Settings::default()
        };
        let report = parse_preferences(&document(
            json!({"fullscreen_manual_nav_advance_folder": true}),
        ))
        .unwrap()
        .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert!(destination.fullscreen_manual_nav_advance_backward);
        assert_eq!(
            destination.fullscreen_manual_nav_end_action(),
            crate::settings::FsManualNavEndAction::AdvanceBothWays
        );
    }

    #[test]
    fn file_type_visibility_import_requires_canonical_values_and_preserves_invalid_input() {
        // Settings and the preferences input normalize extensions. Transfer input retains
        // its existing stricter contract: imports accept the canonical exported shape.
        let normalized: crate::file_type_visibility::FileTypeVisibility =
            serde_json::from_value(json!({
                "excluded_categories": ["raw"], "excluded_extensions": [".PNG", "png"]
            }))
            .unwrap();
        assert_eq!(
            normalized
                .excluded_extensions
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec!["png"]
        );
        let parsed =
            parse_preferences(&document(json!({ "file_type_visibility": normalized }))).unwrap();
        let mut destination = Settings::default();
        let report = parsed.apply_to(&mut destination);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        assert!(
            destination
                .file_type_visibility
                .excluded_categories
                .contains(&crate::file_type_visibility::FileTypeCategory::Raw)
        );
        assert_eq!(
            destination
                .file_type_visibility
                .excluded_extensions
                .iter()
                .collect::<Vec<_>>(),
            vec![&"png".to_string()]
        );
        let before = destination.file_type_visibility.clone();
        for invalid in [
            json!({"excluded_categories":["future"], "excluded_extensions":[]}),
            json!({"excluded_categories":[], "excluded_extensions":["../png"]}),
            json!({"excluded_categories":["raw"], "excluded_extensions":[".PNG", "png"]}),
            json!({"excluded_categories":["raw"], "excluded_extensions":["png", "png"]}),
            json!({"excluded_categories":["raw"]}),
        ] {
            let parsed =
                parse_preferences(&document(json!({"file_type_visibility": invalid}))).unwrap();
            assert!(!parsed.apply_to(&mut destination).issues.is_empty());
            assert_eq!(destination.file_type_visibility, before);
        }
        let exported = export_preferences(&destination).unwrap();
        let mut other = Settings::default();
        parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut other);
        assert_eq!(other.file_type_visibility, before);
    }

    #[test]
    fn all_allowed_values_roundtrip_and_all_excluded_fields_preserve() {
        let source = nondefault_source();
        let exported = export_preferences(&source).unwrap();
        assert!(exported.issues.is_empty(), "{:?}", exported.issues);
        let mut destination = private_destination();
        assert_ne!(
            source.music_note_color_scheme,
            destination.music_note_color_scheme
        );
        let exported_document: Value = serde_json::from_str(&exported.json).unwrap();
        assert!(
            exported_document["preferences"]
                .get("music_note_color_scheme")
                .is_none()
        );
        assert!(
            exported_document["preferences"]
                .get("music_timeline_row_secs")
                .is_none()
        );
        // The overlay's common projection is transferable. Align it before this
        // generic exclusion check, whose full runtime-owner equality stays strict.
        // The focused specified-scale test covers importing a changed common value.
        destination
            .set_common_fullscreen_specified_scale(source.common_fullscreen_specified_scale());
        let before = destination.clone();
        let parsed = parse_preferences(&exported.json).unwrap();
        let report = parsed.apply_to(&mut destination);
        assert_eq!(report.accepted_count, wire_keys().len());
        assert!(report.issues.is_empty());
        assert_excluded_unchanged(&before, &destination);
        assert_eq!(
            destination.common_fullscreen_specified_scale(),
            source.common_fullscreen_specified_scale()
        );
        assert_eq!(
            destination.fullscreen_specified_scale,
            before.fullscreen_specified_scale
        );
        assert_eq!(
            destination.fullscreen_specified_scale_max_tenths,
            source.fullscreen_specified_scale_max_tenths
        );
        assert_eq!(
            export_preferences(&destination).unwrap().json,
            exported.json
        );
        assert_eq!(
            destination.archive_convert_without_dialog,
            source.archive_file_handling == ArchiveFileHandling::Convert
        );
        assert_eq!(
            destination.video_loop,
            source.video_loop_mode != VideoLoopMode::Off
        );
        assert_eq!(parsed.apply_to(&mut destination).changed_fields.len(), 0);
        assert!(
            report
                .changed_fields
                .iter()
                .all(|label| label.chars().any(|c| !c.is_ascii()))
        );
    }

    #[test]
    fn section1793_toolbar_drives_remains_local_toolbar_state() {
        assert!(
            classifications()
                .iter()
                .any(|(key, reason)| *key == "show_toolbar_drives" && reason.is_some())
        );
        for enabled in [false, true] {
            let source = Settings {
                show_toolbar_drives: enabled,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let value: Value = serde_json::from_str(&exported.json).unwrap();
            assert!(value["preferences"].get("show_toolbar_drives").is_none());
            let mut destination = Settings {
                show_toolbar_drives: !enabled,
                ..Settings::default()
            };
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.show_toolbar_drives, !enabled);
            parse_preferences(&document(json!({"show_toolbar_drives": enabled})))
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.show_toolbar_drives, !enabled);
        }
    }

    #[test]
    fn stem_1406_cache_limit_stage1_and_transfer_exclusion() {
        let key = "stem_cache_max_bytes";
        let settings = Settings::default();
        assert_eq!(settings.stem_cache_max_bytes, 5_000_000_000);
        let reason = classifications()
            .into_iter()
            .find(|(name, _)| *name == key)
            .unwrap()
            .1;
        let archive_reason = classifications()
            .into_iter()
            .find(|(name, _)| *name == "archive_cache_max_bytes")
            .unwrap()
            .1;
        assert!(reason.is_some());
        assert_eq!(reason, archive_reason);
        for (bytes, valid) in [
            (0u64, true),
            (999_999, false),
            (1_000_000, true),
            (1_000_000_000_000, true),
            (1_000_000_000_001, false),
        ] {
            let changes = serde_json::Map::from_iter([(key.into(), json!(bytes as u64))]);
            let result = stage1_validate(&settings, &changes);
            assert_eq!(result.is_ok(), valid);
            if let Ok(candidate) = result {
                assert_eq!(candidate.stem_cache_max_bytes, bytes as u64);
            }
        }
        let exported = export_preferences(&settings).unwrap();
        let value: Value = serde_json::from_str(&exported.json).unwrap();
        assert!(value["preferences"].get(key).is_none());
        let mut destination = Settings {
            stem_cache_max_bytes: 0,
            ..Settings::default()
        };
        parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(destination.stem_cache_max_bytes, 0);
    }

    #[test]
    fn cache_book_cover_only_is_local_cache_policy() {
        let source = Settings {
            cache_book_cover_only: true,
            ..Settings::default()
        };
        assert!(
            classifications()
                .iter()
                .any(|(key, reason)| { *key == "cache_book_cover_only" && reason.is_some() })
        );
        let exported = export_preferences(&source).unwrap();
        let value: Value = serde_json::from_str(&exported.json).unwrap();
        assert!(value["preferences"].get("cache_book_cover_only").is_none());
        let mut destination = Settings::default();
        parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(!destination.cache_book_cover_only);
        destination.cache_book_cover_only = true;
        parse_preferences(&document(json!({})))
            .unwrap()
            .apply_to(&mut destination);
        assert!(destination.cache_book_cover_only);
    }

    #[test]
    fn page_facet_1036_marker_and_filter_remain_local_settings() {
        let key = "toolbar_facet_page_count_options_migrated";
        assert!(
            classifications()
                .iter()
                .any(|(candidate, reason)| *candidate == key && reason.is_some())
        );
        assert!(!wire_keys().contains(&key));
        let mut destination = Settings {
            toolbar_facet_page_count_options_migrated: false,
            facet_filter: crate::settings::FacetFilter {
                page_count_preset: Some(crate::settings::FacetPageCountPreset::Over200),
                ..Default::default()
            },
            ..Default::default()
        };
        let exported = export_preferences(&destination).unwrap();
        let value: Value = serde_json::from_str(&exported.json).unwrap();
        assert!(value["preferences"].get(key).is_none());
        assert!(value["preferences"].get("facet_filter").is_none());
        let before = destination.clone();
        parse_preferences(&document(json!({
            "toolbar_facet_page_count_options_migrated": true,
            "facet_filter": { "page_count_preset": "Upto10" }
        })))
        .unwrap()
        .apply_to(&mut destination);
        assert_excluded_unchanged(&before, &destination);
    }

    #[test]
    fn facet_tag_sort_remains_local_view_setting() {
        let mut destination = Settings {
            facet_tag_sort: crate::settings::FacetTagSort::Count,
            ..Settings::default()
        };
        assert!(
            classifications()
                .iter()
                .any(|(key, reason)| { *key == "facet_tag_sort" && reason.is_some() })
        );
        assert!(!wire_keys().contains(&"facet_tag_sort"));
        let exported = export_preferences(&destination).unwrap();
        let value: Value = serde_json::from_str(&exported.json).unwrap();
        assert!(value["preferences"].get("facet_tag_sort").is_none());

        let before = destination.clone();
        parse_preferences(&document(json!({"facet_tag_sort": "Name"})))
            .unwrap()
            .apply_to(&mut destination);
        assert_excluded_unchanged(&before, &destination);
        assert_eq!(
            destination.facet_tag_sort,
            crate::settings::FacetTagSort::Count
        );
    }

    #[test]
    fn tag_sort_and_applied_at_columns_remain_local_view_settings() {
        let mut destination = Settings {
            tag_view_sort: crate::tag_view::TagViewSort::AppliedAtAsc,
            details_show_applied_at: false,
            details_applied_at_width: Some(177.0),
            details_selection_bar_show_applied_at: false,
            details_selection_bar_applied_at_width: Some(233.0),
            ..Settings::default()
        };
        let exported = export_preferences(&destination).unwrap();
        let preferences: Value = serde_json::from_str(&exported.json).unwrap();
        for key in [
            "tag_view_sort",
            "details_show_applied_at",
            "details_applied_at_width",
            "details_selection_bar_show_applied_at",
            "details_selection_bar_applied_at_width",
        ] {
            assert!(preferences["preferences"].get(key).is_none(), "{key}");
        }
        let before = destination.clone();
        parse_preferences(&document(json!({
            "tag_view_sort": "PathOrder",
            "details_show_applied_at": true,
            "details_applied_at_width": 300.0,
            "details_selection_bar_show_applied_at": true,
            "details_selection_bar_applied_at_width": 400.0
        })))
        .unwrap()
        .apply_to(&mut destination);
        assert_excluded_unchanged(&before, &destination);
    }

    fn private_destination() -> Settings {
        let sentinel = r"C:\Users\private-alice\SECRET_PIN_184729";
        let mut settings = Settings::default();
        settings.music_timeline_row_secs = 120;
        settings.music_note_color_scheme = crate::music_note_color::MusicNoteColorScheme::Chromatic;
        settings.last_folder = Some(sentinel.into());
        settings.startup_list_restore = Some(crate::settings::StartupListRestore::V1 {
            target: crate::settings::StartupListTarget::PhysicalList {
                logical_path: sentinel.into(),
                zip_prefix: Some("private-inner-book/".into()),
            },
            cursor: Some(crate::settings::ListCursorHint {
                name: "private-book-and-tag-name".into(),
                rows_above: Some(3),
            }),
        });
        settings.startup_folder_path = Some(sentinel.into());
        settings.capture_output_dir = Some(sentinel.into());
        settings.last_cursor_name = Some("private-book-and-tag-name".into());
        settings.recent_folders = vec![sentinel.into(), r"\\private-server\personal".into()];
        settings.quick_folder_slots = [Some(sentinel.into()), None];
        settings.quick_folder_drive_current_dirs[0].insert("Z:".into(), sentinel.into());
        settings.active_book_name = "private-collection".into();
        settings.exif_hidden_tags = vec!["https://secret.example/personal".into()];
        settings.vst3_plugin_path = Some(sentinel.into());
        settings.vst3_plugin_state = Some("SECRET_PIN_184729".into());
        settings.vst3_plugins = vec![Vst3PluginEntry {
            path: sentinel.into(),
            bypass: false,
            state: Some("SECRET_PIN_184729".into()),
            user_hidden: true,
            gui_pos: None,
            gui_size: None,
        }];
        settings.video_resume_positions.insert(
            sentinel.into(),
            crate::settings::VideoResumePosition::Media(88.5),
        );
        settings.video_watched_to_end.insert(sentinel.into());
        settings.reading_history_limit = 17;
        settings.remote_service_enabled = true;
        settings.remote_video_streaming_enabled = true;
        settings.details_selection_bar_mode = DetailsSelectionBarMode::Dedicated;
        settings.stack_script_enabled = true;
        settings.ui_font.selection = UiFontSelection::Face {
            display_name: "private-font".into(),
            path: sentinel.into(),
            face_index: 3,
            post_script_name: "private-font".into(),
        };
        settings.file_organize_destinations = vec![FileOrganizeDestination {
            name: "private-target".into(),
            path: sentinel.into(),
        }];
        settings.favorites = vec![FavoriteEntry {
            cover_auto_crop: Default::default(),
            id: uuid::Uuid::new_v4(),
            name: "private-favorite".into(),
            path: sentinel.into(),
            auto_index_structure: true,
            auto_index_metadata: true,
            auto_index_thumbs: true,
            idle_prepare_auto_tags: false,
            idle_prepare_captions: true,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
            auto_index_similar: true,
        }];
        settings.tags = vec![TagDef::new("private-tag".into())];
        settings.smart_folders = vec![SmartFolderDefinition::new("private-smart-folder")];
        settings.pinned_books = vec!["private-book".into()];
        settings.creative_luts = vec![crate::creative_lut::CreativeLutEntry {
            id: uuid::Uuid::new_v4(),
            name: "private-lut".into(),
            path: sentinel.into(),
            builtin: None,
        }];
        settings.favorite_view_overlay = Some(FavoriteViewOverlay {
            favorite_id: uuid::Uuid::new_v4(),
            common: FavoriteViewState::from_settings(&settings),
        });
        settings
    }

    #[test]
    fn excluded_private_values_never_reach_export_or_diagnostics() {
        let mut settings = private_destination();
        for kind in crate::ui_pinned_search::PinnedSearchKind::ALL {
            settings
                .search_input_history
                .record(kind, "miv-history-sentinel-756");
        }
        settings
            .image_ext_priority
            .push(r"C:\Users\private-alice\SECRET_PIN_184729".into());
        let exported = export_preferences(&settings).unwrap();
        let diagnostic = format!("{:?}", exported.issues);
        for needle in [
            "private-alice",
            "SECRET_PIN",
            "private-book",
            "private-server",
            "private-collection",
            "private-tag",
            "private-favorite",
            "private-lut",
            "private-smart-folder",
            "secret.example",
            "miv-history-sentinel-756",
        ] {
            assert!(!exported.json.contains(needle));
            assert!(!diagnostic.contains(needle));
        }
        assert_eq!(exported.issues.len(), 1);
        let value: Value = serde_json::from_str(&exported.json).unwrap();
        assert!(value["preferences"].get("image_ext_priority").is_none());
        let mut destination = settings.clone();
        parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert_excluded_unchanged(&settings, &destination);
    }

    #[test]
    fn thumb_video_hover_preview_transfer_preserves_enabled_and_disabled() {
        for enabled in [false, true] {
            let mut source = Settings::default();
            source.thumb_video_hover_preview = enabled;
            let exported = export_preferences(&source).unwrap();
            let document: Value = serde_json::from_str(&exported.json).unwrap();
            assert_eq!(
                document["preferences"]["thumb_video_hover_preview"],
                enabled
            );
            let mut destination = Settings::default();
            destination.thumb_video_hover_preview = !enabled;
            parse_preferences(&exported.json)
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(destination.thumb_video_hover_preview, enabled);
        }
    }

    #[test]
    fn snapshot_owns_only_captured_values_and_keeps_draft_unchanged() {
        let mut settings = private_destination();
        settings.ui_theme = UiTheme::Dark;
        let snapshot = capture_export(&settings);
        settings.ui_theme = UiTheme::Light;
        let result = snapshot.export().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result.json).unwrap()["preferences"]["ui_theme"],
            "Dark"
        );
        assert_eq!(settings.ui_theme, UiTheme::Light);
    }

    #[test]
    fn section1855_grid_edge_buttons_are_excluded_from_transfer() {
        for visible in [false, true] {
            let mut source = Settings::default();
            source.show_grid_edge_buttons = visible;
            let exported = export_preferences(&source).unwrap();
            let mut document: Value = serde_json::from_str(&exported.json).unwrap();
            assert!(
                document["preferences"]
                    .get("show_grid_edge_buttons")
                    .is_none()
            );
            // An injected key must also leave the destination's local toolbar state alone.
            document["preferences"]["show_grid_edge_buttons"] = serde_json::json!(visible);
            let mut destination = Settings::default();
            destination.show_grid_edge_buttons = !visible;
            let parsed = parse_preferences(&document.to_string()).unwrap();
            parsed.apply_to(&mut destination);
            assert_eq!(destination.show_grid_edge_buttons, !visible);
        }
    }

    #[test]
    fn master_preferences_merge_transfers_raw_policy_and_preserves_local_state() {
        let mut source = Settings::default();
        source.raw_brightness = crate::raw::RawBrightness::None;
        source.raw_develop_parallelism = 10;
        source.active_quick_folder_slot = None;
        source.show_facet_sort = true;
        source.toolbar_folder_section_migrated = false;
        source.effetune_pre_limiter_enabled = false;
        source.effetune_auto_open_on_video = true;
        source.effetune_keep_visible_when_minimized = true;
        source.effetune_show_in_taskbar = false;
        source.window_pos = Some([100.0, 200.0]);
        source.toolbar_section_order.reverse();
        let exported = export_preferences(&source).unwrap();
        let mut document: Value = serde_json::from_str(&exported.json).unwrap();
        assert_eq!(document["preferences"]["raw_brightness"], "None");
        let excluded = [
            ("raw_develop_parallelism", serde_json::json!(10)),
            ("active_quick_folder_slot", Value::Null),
            ("show_facet_sort", serde_json::json!(true)),
            ("toolbar_folder_section_migrated", serde_json::json!(false)),
            ("effetune_pre_limiter_enabled", serde_json::json!(false)),
            ("effetune_auto_open_on_video", serde_json::json!(true)),
            (
                "effetune_keep_visible_when_minimized",
                serde_json::json!(true),
            ),
            ("effetune_show_in_taskbar", serde_json::json!(false)),
            ("window_pos", serde_json::json!([100.0, 200.0])),
            (
                "toolbar_section_order",
                serde_json::to_value(&source.toolbar_section_order).unwrap(),
            ),
            ("toolbar_section_new_row", serde_json::json!([])),
            ("show_toolbar_folder", serde_json::json!(false)),
            ("show_address_bar_history_nav", serde_json::json!(false)),
        ];
        for (key, value) in excluded {
            assert!(document["preferences"].get(key).is_none(), "{key}");
            document["preferences"][key] = value;
        }
        let mut destination = Settings::default();
        let before = destination.clone();
        let parsed = parse_preferences(&document.to_string()).unwrap();
        let report = parsed.apply_to(&mut destination);
        assert_eq!(report.unknown_count, 13);
        assert_eq!(destination.raw_brightness, crate::raw::RawBrightness::None);
        assert_excluded_unchanged(&before, &destination);

        document["preferences"]["raw_brightness"] = serde_json::json!("FutureBrightness");
        let parsed = parse_preferences(&document.to_string()).unwrap();
        let report = parsed.apply_to(&mut destination);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(destination.raw_brightness, crate::raw::RawBrightness::None);
        assert_excluded_unchanged(&before, &destination);
    }

    #[test]
    fn detached_placement_transfer_excludes_both_formats_and_keeps_destination() {
        use crate::detached_window_geometry::{PhysicalRect, PhysicalWindowPlacement};
        use crate::settings::DetachedViewerWindowPlacement;

        let source = Settings {
            detached_viewer_window_placement: Some(DetachedViewerWindowPlacement {
                x: 4000.0,
                y: 100.0,
                w: 960.0,
                h: 720.0,
                maximized: false,
            }),
            detached_viewer_window_physical_placement: Some(PhysicalWindowPlacement {
                outer: PhysicalRect {
                    left: 6000,
                    top: 150,
                    right: 7440,
                    bottom: 1230,
                },
                maximized: true,
            }),
            ..Settings::default()
        };
        let exported = export_preferences(&source).unwrap();
        let mut document: Value = serde_json::from_str(&exported.json).unwrap();
        for key in [
            "detached_viewer_window_placement",
            "detached_viewer_window_physical_placement",
        ] {
            assert!(document["preferences"].get(key).is_none(), "{key}");
            document["preferences"][key] = serde_json::to_value(&source).unwrap()[key].clone();
        }
        let mut destination = Settings {
            detached_viewer_window_physical_placement: Some(PhysicalWindowPlacement {
                outer: PhysicalRect {
                    left: -1920,
                    top: 0,
                    right: -960,
                    bottom: 720,
                },
                maximized: false,
            }),
            ..Settings::default()
        };
        let before = destination.clone();
        let report = parse_preferences(&document.to_string())
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(report.unknown_count, 2);
        assert_eq!(
            destination.detached_viewer_window_placement,
            before.detached_viewer_window_placement
        );
        assert_eq!(
            destination.detached_viewer_window_physical_placement,
            before.detached_viewer_window_physical_placement
        );
        assert_excluded_unchanged(&before, &destination);
    }

    #[test]
    fn depth_parallax_transfer_excludes_panel_settings_and_preserves_destination() {
        let mut source = Settings::default();
        source.depth_parallax.motion = crate::depth_parallax::MotionKind::Circle;
        source.depth_parallax.strength = 0.04;
        source.depth_parallax.panel_hidden = true;
        source.depth_parallax.panel_collapsed = true;
        let exported = export_preferences(&source).unwrap();
        let mut document: Value = serde_json::from_str(&exported.json).unwrap();
        assert!(document["preferences"].get("depth_parallax").is_none());
        // Even a forged full object is outside the preferences-transfer boundary.
        document["preferences"]["depth_parallax"] =
            serde_json::to_value(&source.depth_parallax).unwrap();
        let mut destination = Settings::default();
        destination.depth_parallax.motion = crate::depth_parallax::MotionKind::Vertical;
        destination.depth_parallax.focus = 0.75;
        let before = destination.depth_parallax.clone();
        let report = parse_preferences(&document.to_string())
            .unwrap()
            .apply_to(&mut destination);
        assert_eq!(report.unknown_count, 1);
        assert_eq!(destination.depth_parallax, before);
    }

    #[test]
    fn effetune_taskbar_transfer_excludes_and_preserves_destination_in_both_flavors() {
        for destination_value in [false, true] {
            let source = Settings {
                effetune_show_in_taskbar: !destination_value,
                ..Settings::default()
            };
            let exported = export_preferences(&source).unwrap();
            let mut document: Value = serde_json::from_str(&exported.json).unwrap();
            assert!(
                document["preferences"]
                    .get("effetune_show_in_taskbar")
                    .is_none()
            );
            // An externally supplied excluded key must not change the destination either.
            document["preferences"]["effetune_show_in_taskbar"] =
                serde_json::json!(!destination_value);
            let mut destination = Settings {
                effetune_show_in_taskbar: destination_value,
                ..Settings::default()
            };
            let report = parse_preferences(&document.to_string())
                .unwrap()
                .apply_to(&mut destination);
            assert_eq!(report.unknown_count, 1);
            assert_eq!(destination.effetune_show_in_taskbar, destination_value);
        }
    }

    #[test]
    fn automatic_network_enablement_is_explicitly_excluded_from_export_and_import() {
        // Independent of classifications()/wire_keys() and the policy-generated assertions.
        let mut source = Settings::default();
        source.remote_service_enabled = true;
        source.remote_video_streaming_enabled = true;
        source.update_check_enabled = true;
        source.agent_level = crate::settings::AgentLevel::ReadOnly;
        source.agent_show_thumbnails = true;
        source.agent_show_gps = true;
        source.agent_show_sidecars = true;
        source.agent_show_ai_captions = true;
        source.agent_show_auto_tags = true;
        source.agent_show_transcripts = true;
        source.agent_show_current_view = true;
        source.agent_allow_settings = true;
        let exported = export_preferences(&source).unwrap();
        let document: Value = serde_json::from_str(&exported.json).unwrap();
        let preferences = document["preferences"].as_object().unwrap();
        assert!(!preferences.contains_key("remote_service_enabled"));
        assert!(!preferences.contains_key("remote_video_streaming_enabled"));
        assert!(!preferences.contains_key("update_check_enabled"));
        assert!(!preferences.contains_key("agent_level"));
        assert!(!preferences.contains_key("agent_show_thumbnails"));
        assert!(!preferences.contains_key("agent_show_gps"));
        assert!(!preferences.contains_key("agent_show_sidecars"));
        assert!(!preferences.contains_key("agent_show_ai_captions"));
        assert!(!preferences.contains_key("agent_show_auto_tags"));
        assert!(!preferences.contains_key("agent_show_transcripts"));
        assert!(!preferences.contains_key("agent_show_current_view"));
        assert!(!preferences.contains_key("agent_allow_settings"));

        let mut destination = Settings::default();
        destination.remote_service_enabled = false;
        destination.remote_video_streaming_enabled = false;
        destination.update_check_enabled = false;
        let parsed = parse_preferences(
            r#"{"format":"mimageviewer.preferences","format_version":1,"preferences":{"remote_service_enabled":true,"remote_video_streaming_enabled":true,"update_check_enabled":true,"agent_level":"read_and_open","agent_show_thumbnails":true,"agent_show_gps":true,"agent_show_sidecars":true,"agent_show_ai_captions":true,"agent_show_auto_tags":true,"agent_show_transcripts":true,"agent_show_current_view":true,"agent_allow_settings":true}}"#,
        )
        .unwrap();
        parsed.apply_to(&mut destination);
        assert!(!destination.remote_service_enabled);
        assert!(!destination.remote_video_streaming_enabled);
        assert!(!destination.update_check_enabled);
        assert_eq!(
            destination.agent_level,
            crate::settings::AgentLevel::Disabled
        );
        assert!(!destination.agent_show_thumbnails);
        assert!(!destination.agent_show_gps);
        assert!(!destination.agent_show_sidecars);
        assert!(!destination.agent_show_ai_captions);
        assert!(!destination.agent_show_auto_tags);
        assert!(!destination.agent_show_transcripts);
        assert!(!destination.agent_show_current_view && !destination.agent_allow_settings);
        destination.agent_level = crate::settings::AgentLevel::ReadAndOpen;
        destination.agent_show_thumbnails = true;
        destination.agent_show_gps = true;
        destination.agent_show_sidecars = true;
        destination.agent_show_ai_captions = true;
        destination.agent_show_auto_tags = true;
        destination.agent_show_transcripts = true;
        destination.agent_show_current_view = true;
        destination.agent_allow_settings = true;
        let parsed = parse_preferences(
            r#"{"format":"mimageviewer.preferences","format_version":1,"preferences":{"agent_level":"disabled","agent_show_thumbnails":false,"agent_show_gps":false,"agent_show_sidecars":false,"agent_show_ai_captions":false,"agent_show_auto_tags":false,"agent_show_transcripts":false,"agent_show_current_view":false,"agent_allow_settings":false}}"#,
        ).unwrap();
        parsed.apply_to(&mut destination);
        assert_eq!(
            destination.agent_level,
            crate::settings::AgentLevel::ReadAndOpen
        );
        assert!(destination.agent_show_thumbnails);
        assert!(destination.agent_show_gps);
        assert!(destination.agent_show_sidecars);
        assert!(destination.agent_show_ai_captions);
        assert!(destination.agent_show_auto_tags);
        assert!(destination.agent_show_transcripts);
        assert!(destination.agent_show_current_view && destination.agent_allow_settings);
    }

    #[test]
    fn initial_v1_missing_and_unknown_keys_keep_destination() {
        let mut destination = private_destination();
        destination.slideshow_interval_secs = 11.0;
        let parsed = parse_preferences(INITIAL_V1).unwrap();
        let report = parsed.apply_to(&mut destination);
        assert_eq!(report.accepted_count, 4);
        assert_eq!(destination.ui_theme, UiTheme::Dark);
        assert!(destination.show_hidden_files);
        assert_eq!(destination.video_seek_small_secs, 3);
        assert_eq!(destination.slideshow_interval_secs, 11.0);
        let parsed = parse_preferences(&document(json!({"future_key":"SECRET_PIN", "details_selection_bar_mode":"SameAsDetails", "stack_script_enabled":false, "fullscreen_seek_bar_locked":false, "still_seek_strip_locked":true, "still_seek_strip_visible":false}))).unwrap();
        assert_eq!(parsed.unknown_count, 6);
        let before = destination.clone();
        assert_eq!(parsed.apply_to(&mut destination).accepted_count, 0);
        assert_excluded_unchanged(&before, &destination);
        assert_eq!(destination.still_bottom_lock(), before.still_bottom_lock());
        assert_eq!(
            destination.still_seek_strip_visible,
            before.still_seek_strip_visible
        );
    }

    #[test]
    fn bad_items_skip_without_echo_or_default_substitution() {
        let cases = [
            ("ui_theme", json!("Standard")),
            ("ui_theme", json!("SECRET_PIN")),
            ("text_contrast", json!("unknown")),
            ("audio_thumbnail_indicator", json!("FutureIndicator")),
            ("audio_thumbnail_indicator", json!("Unknown")),
            ("fullscreen_side_panel_mode", json!("Unknown")),
            ("top_bar_name_display", json!("Unknown")),
            ("top_bar_name_display", json!("FutureMode")),
            ("panorama_projection", json!("unknown")),
            ("fullscreen_fit_mode", json!("MarginFit")),
            ("fullscreen_page_start_position", json!("FuturePosition")),
            ("fullscreen_page_start_position", json!("Unknown")),
            ("default_spread_mode", json!("Vertical")),
            ("folder_thumb_sort", json!("SizeAsc")),
            ("show_hidden_files", json!(1)),
            ("show_hidden_files", Value::Null),
            ("folder_thumb_depth", json!(-1)),
            ("folder_thumb_depth", json!(1.0)),
            ("video_seek_small_secs", json!(u64::MAX)),
            ("slideshow_interval_secs", json!("2.0")),
            ("fullscreen_image_margin_color", json!([0, 0, 0, 0])),
            ("fullscreen_image_margin_color", json!([0, 0, 256])),
            ("fullscreen_video_margin_color", json!([0, 0])),
            ("fullscreen_video_margin_color", json!([0, 0, 0, 0])),
            ("fullscreen_video_margin_color", json!([0, 0, 256])),
            ("fullscreen_video_margin_color", json!([-1, 0, 0])),
            ("fullscreen_video_margin_color", json!([0, 0, 1.5])),
            (
                "fullscreen_seek_page_label_position",
                json!("FuturePosition"),
            ),
            ("archive_file_handling", json!("Legacy")),
            (
                "image_ext_priority",
                json!(["jpg", "https://secret.example/SECRET_PIN"]),
            ),
        ];
        for (key, invalid) in cases {
            let mut items = Map::new();
            items.insert(key.into(), invalid);
            items.insert("restore_last_cursor".into(), json!(false));
            let mut settings = private_destination();
            let before = export_preferences(&settings).unwrap().json;
            let parsed = parse_preferences(&document(Value::Object(items))).unwrap();
            assert_eq!(parsed.issues.len(), 1, "{key}");
            let report = parsed.apply_to(&mut settings);
            assert_eq!(report.accepted_count, 1, "{key}");
            assert!(!settings.restore_last_cursor);
            settings.restore_last_cursor = true;
            assert_eq!(before, export_preferences(&settings).unwrap().json, "{key}");
            assert!(!format!("{:?}", parsed.issues).contains("SECRET_PIN"));
        }
    }

    #[test]
    fn strict_composites_do_not_fill_missing_or_repair_invalid_children() {
        let valid =
            serde_json::from_str::<Value>(&export_preferences(&Settings::default()).unwrap().json)
                .unwrap()["preferences"]
                .clone();
        for key in [
            "still_seek_strip_height_values",
            "still_seek_preview_size_values",
            "video_seek_preview_size_values",
            "video_seek_strip_height_values",
            "video_seek_strip_cycle",
            "still_bottom_chrome",
        ] {
            let mut incomplete = valid[key].clone();
            let first = incomplete
                .as_object()
                .unwrap()
                .keys()
                .next()
                .unwrap()
                .clone();
            incomplete.as_object_mut().unwrap().remove(&first);
            let parsed = parse_preferences(&document(json!({key: incomplete}))).unwrap();
            assert_eq!(parsed.accepted.len(), 0, "{key}");
            assert_eq!(parsed.issues.len(), 1, "{key}");
            let mut extended = valid[key].clone();
            extended
                .as_object_mut()
                .unwrap()
                .insert("future_child".into(), json!("SECRET_PIN"));
            assert_eq!(
                parse_preferences(&document(json!({key: extended})))
                    .unwrap()
                    .accepted
                    .len(),
                1,
                "{key}"
            );
        }
        for grid in [
            json!([]),
            json!([["folder"], ["archive"], ["image"]]),
            json!([
                ["folder", "folder", "archive"],
                ["image", "video_audio"],
                [],
                []
            ]),
            json!([["folder", "archive"], ["image", "unknown"], [], []]),
        ] {
            assert_eq!(
                parse_preferences(&document(json!({"grid_display_order":grid})))
                    .unwrap()
                    .issues
                    .len(),
                1
            );
        }
        assert_eq!(parse_preferences(&document(json!({"video_seek_strip_cycle":{"thumbnails_window":false,"thumbnails_whole":false,"waveform_window":false,"waveform_whole":false}}))).unwrap().issues.len(), 1);
        for key in [
            "still_seek_strip_height_values",
            "still_seek_preview_size_values",
            "video_seek_preview_size_values",
            "video_seek_strip_height_values",
        ] {
            let mut value = valid[key].clone();
            value["smallest"] = json!(0);
            assert_eq!(
                parse_preferences(&document(json!({key:value})))
                    .unwrap()
                    .issues
                    .len(),
                1
            );
        }
    }

    #[test]
    fn n_scroll_wrap_transfer_distinguishes_null_from_missing() {
        let mut destination = Settings {
            fullscreen_n_scroll_wrap_step_percent: Some(85),
            ..Settings::default()
        };
        let report = parse_preferences(&document(json!({})))
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert_eq!(destination.fullscreen_n_scroll_wrap_step_percent, Some(85));
        let report = parse_preferences(&document(
            json!({"fullscreen_n_scroll_wrap_step_percent": null}),
        ))
        .unwrap()
        .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert_eq!(report.accepted_count, 1);
        assert_eq!(destination.fullscreen_n_scroll_wrap_step_percent, None);
    }

    #[test]
    fn n_scroll_wrap_transfer_roundtrips_endpoints_and_none() {
        for wrap in [None, Some(10), Some(100)] {
            let source = Settings {
                fullscreen_n_scroll_wrap_step_percent: wrap,
                ..Settings::default()
            };
            let export = export_preferences(&source).unwrap();
            assert!(export.issues.is_empty());
            let raw: Value = serde_json::from_str(&export.json).unwrap();
            assert_eq!(
                raw["preferences"]["fullscreen_n_scroll_wrap_step_percent"],
                json!(wrap)
            );
            let mut destination = Settings {
                fullscreen_n_scroll_wrap_step_percent: Some(85),
                ..Settings::default()
            };
            let report = parse_preferences(&export.json)
                .unwrap()
                .apply_to(&mut destination);
            assert!(report.issues.is_empty());
            assert_eq!(destination.fullscreen_n_scroll_wrap_step_percent, wrap);
        }
    }

    #[test]
    fn n_scroll_wrap_transfer_rejects_invalid_values_without_changing_current_value() {
        for invalid in [json!(9), json!(101), json!(50.5), json!("85")] {
            let mut destination = Settings {
                fullscreen_n_scroll_wrap_step_percent: Some(85),
                ..Settings::default()
            };
            let report = parse_preferences(&document(
                json!({"fullscreen_n_scroll_wrap_step_percent": invalid}),
            ))
            .unwrap()
            .apply_to(&mut destination);
            assert_eq!(report.accepted_count, 0);
            assert_eq!(report.issues.len(), 1);
            assert_eq!(destination.fullscreen_n_scroll_wrap_step_percent, Some(85));
        }
    }

    #[test]
    fn null_is_rejected_for_every_logical_item() {
        for key in wire_keys() {
            let parsed = parse_preferences(&document(json!({key: null}))).unwrap();
            if key == "fullscreen_n_scroll_wrap_step_percent" {
                assert_eq!(parsed.accepted.len(), 1, "{key}");
                assert!(parsed.issues.is_empty(), "{key}");
                continue;
            }
            assert_eq!(parsed.accepted.len(), 0, "{key}");
            assert_eq!(parsed.issues.len(), 1, "{key}");
        }
    }

    #[test]
    fn numeric_limits_accept_endpoints_and_skip_values_outside() {
        let ranges: Vec<(&str, f64, f64)> = vec![
            (
                "slideshow_interval_secs",
                (0.5).to_string().parse().unwrap(),
                (30.0).to_string().parse().unwrap(),
            ),
            (
                "slideshow_continuous_wait_secs",
                (0.1).to_string().parse().unwrap(),
                (30.0).to_string().parse().unwrap(),
            ),
            (
                "slideshow_continuous_scroll_secs",
                (0.0).to_string().parse().unwrap(),
                (5.0).to_string().parse().unwrap(),
            ),
            (
                "slideshow_continuous_scroll_percent",
                (1).to_string().parse().unwrap(),
                (100).to_string().parse().unwrap(),
            ),
            (
                "folder_thumb_depth",
                (0).to_string().parse().unwrap(),
                (10).to_string().parse().unwrap(),
            ),
            (
                "clipboard_capture_min_short_side_px",
                0.0,
                f64::from(CLIPBOARD_CAPTURE_MIN_SHORT_SIDE_MAX_PX),
            ),
            (
                "folder_skip_limit",
                (1).to_string().parse().unwrap(),
                (30).to_string().parse().unwrap(),
            ),
            (
                "spread_page_gap_px",
                (0).to_string().parse().unwrap(),
                (200).to_string().parse().unwrap(),
            ),
            (
                "continuous_reading_gap_px",
                (0).to_string().parse().unwrap(),
                (200).to_string().parse().unwrap(),
            ),
            (
                "fullscreen_fixed_bar_gap_px",
                (0).to_string().parse().unwrap(),
                (FULLSCREEN_FIXED_BAR_GAP_MAX_PX)
                    .to_string()
                    .parse()
                    .unwrap(),
            ),
            (
                "fullscreen_cursor_hide_delay_secs",
                (FULLSCREEN_CURSOR_HIDE_DELAY_MIN_SECS)
                    .to_string()
                    .parse()
                    .unwrap(),
                (FULLSCREEN_CURSOR_HIDE_DELAY_MAX_SECS)
                    .to_string()
                    .parse()
                    .unwrap(),
            ),
            (
                "fullscreen_jump_percent",
                (FULLSCREEN_JUMP_PERCENT_MIN).to_string().parse().unwrap(),
                (FULLSCREEN_JUMP_PERCENT_MAX).to_string().parse().unwrap(),
            ),
            (
                "fullscreen_fixed_jump_count",
                (FULLSCREEN_FIXED_JUMP_MIN).to_string().parse().unwrap(),
                (FULLSCREEN_FIXED_JUMP_MAX).to_string().parse().unwrap(),
            ),
            (
                "fullscreen_n_scroll_step_percent",
                (10).to_string().parse().unwrap(),
                (100).to_string().parse().unwrap(),
            ),
            ("fullscreen_n_scroll_wrap_step_percent", 10.0, 100.0),
            (
                "continuous_reading_wheel_scroll_percent",
                (1).to_string().parse().unwrap(),
                (100).to_string().parse().unwrap(),
            ),
            (
                "continuous_reading_key_scroll_percent",
                (1).to_string().parse().unwrap(),
                (100).to_string().parse().unwrap(),
            ),
            (
                "continuous_reading_gamepad_scroll_percent_per_sec",
                (10).to_string().parse().unwrap(),
                (300).to_string().parse().unwrap(),
            ),
            (
                "video_volume",
                (0.0).to_string().parse().unwrap(),
                (VIDEO_VOLUME_MAX).to_string().parse().unwrap(),
            ),
            ("fullscreen_page_jump_small_pages", 1.0, 9999.0),
            ("fullscreen_page_jump_medium_pages", 1.0, 9999.0),
            ("fullscreen_page_jump_large_pages", 1.0, 9999.0),
            ("video_frame_jump_small_frames", 1.0, 300.0),
            ("video_frame_jump_medium_frames", 1.0, 300.0),
            ("video_frame_jump_large_frames", 1.0, 300.0),
            (
                "video_seek_small_secs",
                (VIDEO_SEEK_SECONDS_MIN).to_string().parse().unwrap(),
                (VIDEO_SEEK_SECONDS_MAX).to_string().parse().unwrap(),
            ),
            (
                "video_seek_medium_secs",
                (VIDEO_SEEK_SECONDS_MIN).to_string().parse().unwrap(),
                (VIDEO_SEEK_SECONDS_MAX).to_string().parse().unwrap(),
            ),
            (
                "video_seek_large_secs",
                (VIDEO_SEEK_SECONDS_MIN).to_string().parse().unwrap(),
                (VIDEO_SEEK_SECONDS_MAX).to_string().parse().unwrap(),
            ),
            (
                "video_seek_thumbnail_tolerance_secs",
                (VIDEO_SEEK_THUMBNAIL_TOLERANCE_MIN_SECS)
                    .to_string()
                    .parse()
                    .unwrap(),
                (VIDEO_SEEK_THUMBNAIL_TOLERANCE_MAX_SECS)
                    .to_string()
                    .parse()
                    .unwrap(),
            ),
            (
                "video_seek_strip_min_interval_secs",
                (VIDEO_SEEK_STRIP_MIN_INTERVAL_MIN_SECS)
                    .to_string()
                    .parse()
                    .unwrap(),
                (VIDEO_SEEK_STRIP_MIN_INTERVAL_MAX_SECS)
                    .to_string()
                    .parse()
                    .unwrap(),
            ),
            (
                "video_seek_strip_waveform_span_secs",
                (VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MIN_SECS)
                    .to_string()
                    .parse()
                    .unwrap(),
                (VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MAX_SECS)
                    .to_string()
                    .parse()
                    .unwrap(),
            ),
        ];
        for (key, min, max) in ranges {
            let integer = matches!(
                key,
                "slideshow_continuous_scroll_percent"
                    | "clipboard_capture_min_short_side_px"
                    | "folder_thumb_depth"
                    | "folder_skip_limit"
                    | "spread_page_gap_px"
                    | "continuous_reading_gap_px"
                    | "fullscreen_fixed_bar_gap_px"
                    | "fullscreen_jump_percent"
                    | "fullscreen_fixed_jump_count"
                    | "fullscreen_n_scroll_step_percent"
                    | "fullscreen_n_scroll_wrap_step_percent"
                    | "continuous_reading_wheel_scroll_percent"
                    | "continuous_reading_key_scroll_percent"
                    | "continuous_reading_gamepad_scroll_percent_per_sec"
                    | "fullscreen_page_jump_small_pages"
                    | "fullscreen_page_jump_medium_pages"
                    | "fullscreen_page_jump_large_pages"
                    | "video_frame_jump_small_frames"
                    | "video_frame_jump_medium_frames"
                    | "video_frame_jump_large_frames"
                    | "video_seek_small_secs"
                    | "video_seek_medium_secs"
                    | "video_seek_large_secs"
            );
            for endpoint in [min, max] {
                let value = if integer {
                    json!(endpoint as u64)
                } else {
                    json!(endpoint)
                };
                let parsed = parse_preferences(&document(json!({key:value}))).unwrap();
                assert_eq!(parsed.accepted.len(), 1, "endpoint {key}: {endpoint}");
            }
            let step = if integer { 1.0 } else { 0.00001 };
            for outside in [min - step, max + step] {
                let value = if integer {
                    json!(outside as i64)
                } else {
                    json!(outside)
                };
                let parsed = parse_preferences(&document(json!({key:value}))).unwrap();
                assert_eq!(parsed.accepted.len(), 0, "outside {key}: {outside}");
                assert_eq!(parsed.issues.len(), 1, "{key}");
            }
        }
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut settings = Settings::default();
            settings.video_volume = value;
            assert_eq!(export_preferences(&settings).unwrap().issues.len(), 1);
        }
    }

    #[test]
    fn still_bottom_chrome_all_reachable_states_and_invalid_preservation() {
        for lock in ["None", "BarOnly", "BarAndStrip"] {
            for visible in [false, true] {
                let mut settings = private_destination();
                settings.set_still_bottom_lock(BottomBarLock::BarAndStrip);
                settings.set_still_seek_strip_visible(true);
                let parsed = parse_preferences(&document(
                    json!({"still_bottom_chrome":{"lock":lock,"visible":visible}}),
                ))
                .unwrap();
                let report = parsed.apply_to(&mut settings);
                if lock == "BarAndStrip" && !visible {
                    assert_eq!(report.accepted_count, 0);
                    assert_eq!(settings.still_bottom_lock(), BottomBarLock::BarAndStrip);
                    assert!(settings.still_seek_strip_visible);
                } else {
                    assert_eq!(report.accepted_count, 1);
                    assert_eq!(settings.still_seek_strip_visible, visible);
                    assert_eq!(format!("{:?}", settings.still_bottom_lock()), lock);
                    let exported = export_preferences(&settings).unwrap();
                    assert!(exported.issues.is_empty());
                }
            }
        }
        let mut invalid = Settings::default();
        invalid.fullscreen_seek_bar_locked = false;
        invalid.still_seek_strip_locked = true;
        assert_eq!(export_preferences(&invalid).unwrap().issues.len(), 1);
    }

    #[test]
    fn archive_resolution_and_loop_mirrors_are_explicit() {
        for (legacy, expected) in [(false, "Ask"), (true, "Convert")] {
            let mut settings = Settings::default();
            settings.archive_file_handling = ArchiveFileHandling::Legacy;
            settings.archive_convert_without_dialog = legacy;
            let result = export_preferences(&settings).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&result.json).unwrap()["preferences"]["archive_file_handling"],
                expected
            );
        }
        let mut settings = Settings::default();
        parse_preferences(&document(
            json!({"archive_file_handling":"Convert","video_loop_mode":"Chapter"}),
        ))
        .unwrap()
        .apply_to(&mut settings);
        assert!(settings.archive_convert_without_dialog);
        assert!(settings.video_loop);
        parse_preferences(&document(
            json!({"archive_file_handling":"Ignore","video_loop_mode":"Off"}),
        ))
        .unwrap()
        .apply_to(&mut settings);
        assert!(!settings.archive_convert_without_dialog);
        assert!(!settings.video_loop);
    }

    #[test]
    fn invalid_whole_documents_versions_duplicate_keys_and_depth_reject() {
        for input in [
            "",
            "{",
            "[]",
            "null",
            r#"{"format":"other","format_version":1,"preferences":{}}"#,
            r#"{"format":"mimageviewer.preferences","preferences":{}}"#,
            r#"{"format":"mimageviewer.preferences","format_version":1,"preferences":[],"format_version":1}"#,
            r#"{"format":"mimageviewer.preferences","format_version":1,"preferences":{"unknown":{"a":1,"a":2}}}"#,
        ] {
            assert!(parse_preferences(input).is_err(), "{input}");
        }
        for version in [
            json!(0),
            json!(2),
            json!(-1),
            json!(1.0),
            json!("1"),
            Value::Null,
            json!(u64::MAX),
        ] {
            assert!(
                parse_preferences(
                    &json!({"format":FORMAT,"format_version":version,"preferences":{}}).to_string()
                )
                .is_err()
            );
        }
        let deep = format!("{}0{}", "[".repeat(160), "]".repeat(160));
        assert!(parse_preferences(&deep).is_err());
        assert!(parse_preferences(&" ".repeat(MAX_PREFERENCES_BYTES + 1)).is_err());
        assert!(parse_preferences(&format!("\u{feff}{INITIAL_V1}")).is_ok());
    }

    #[test]
    fn atomic_files_roundtrip_replace_and_fail_without_damage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        let first = export_preferences(&Settings::default()).unwrap();
        write_preferences(&path, &first.json).unwrap();
        let second = export_preferences(&nondefault_source()).unwrap();
        write_preferences(&path, &second.json).unwrap();
        let mut settings = Settings::default();
        read_preferences(&path).unwrap().apply_to(&mut settings);
        assert_eq!(export_preferences(&settings).unwrap().json, second.json);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let locked = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&path)
                .unwrap();
            assert!(write_preferences(&path, &first.json).is_err());
            drop(locked);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), second.json);
        }
        let folder = dir.path().join("existing-directory");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("sentinel"), "unchanged").unwrap();
        assert!(write_preferences(&folder, &first.json).is_err());
        assert_eq!(
            std::fs::read_to_string(folder.join("sentinel")).unwrap(),
            "unchanged"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        assert!(
            write_preferences(
                &dir.path().join("missing-parent/preferences.json"),
                &first.json
            )
            .is_err()
        );
    }

    #[test]
    fn bounded_file_read_rejects_size_and_invalid_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("input.json");
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(read_preferences(&path).is_err());
        std::fs::write(&path, vec![b' '; MAX_PREFERENCES_BYTES + 1]).unwrap();
        assert!(read_preferences(&path).is_err());
        std::fs::write(&path, format!("\u{feff}{INITIAL_V1}")).unwrap();
        assert!(read_preferences(&path).is_ok());
        assert!(read_preferences(&dir.path().join("absent.json")).is_err());
    }
}

#[cfg(test)]
mod playback_speed_cycle_tests {
    use super::*;

    #[test]
    fn playback_speed_cycle_preferences_roundtrip() {
        let source = Settings {
            video_speed_cycle: vec![0.5, 1.25, 3.0],
            ..Default::default()
        };
        let exported = export_preferences(&source).unwrap();
        assert!(exported.issues.is_empty());
        let mut destination = Settings::default();
        let report = parse_preferences(&exported.json)
            .unwrap()
            .apply_to(&mut destination);
        assert!(report.issues.is_empty());
        assert_eq!(destination.video_speed_cycle, source.video_speed_cycle);
    }
}
