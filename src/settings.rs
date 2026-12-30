pub use crate::app_icon::AppIconColor;

/// Adopted default (section 1.677, 2026-11-01).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MaskDetectSettings {
    pub face_selected: bool,
    pub ellipse: bool,
    pub margin_percent: f32,
    pub contour_margin_percent: f32,
    pub threshold: f32,
    pub detectors: BTreeMap<String, ExternalDetectorSettings>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ExternalDetectorSettings {
    pub selected: bool,
    /// None means every class, including classes first seen after a reload.
    pub classes: Option<Vec<String>>,
    pub(crate) shape: Option<crate::ai::detector_catalog::DetectorShape>,
    pub threshold: Option<f32>,
}
impl Default for MaskDetectSettings {
    fn default() -> Self {
        Self {
            face_selected: true,
            ellipse: true,
            margin_percent: 15.0,
            contour_margin_percent: 0.6,
            threshold: 0.6,
            detectors: BTreeMap::new(),
        }
    }
}

pub const DEFAULT_THUMB_SHOW_TYPE_ICON: bool = true;
fn default_thumb_show_type_icon() -> bool {
    DEFAULT_THUMB_SHOW_TYPE_ICON
}

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use uuid::Uuid;

use crate::version_highlights::UpgradeOrigin;

pub use mimageviewer_agent_ipc::{AgentLevel, PermissionSnapshot};

pub const MAX_FAVORITES: usize = 100;

/// Display language of the independent AI tag layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AutoTagNameMode {
    Japanese,
    English,
    /// Japanese label with the English model term available in the tooltip.
    #[default]
    Both,
}

pub const AUTO_TAG_THRESHOLD_MIN: f32 = 0.2;
pub const AUTO_TAG_THRESHOLD_MAX: f32 = 0.95;
pub const AUTO_TAG_THRESHOLD_DEFAULT: f32 = 0.35;

pub fn normalize_auto_tag_threshold(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(AUTO_TAG_THRESHOLD_MIN, AUTO_TAG_THRESHOLD_MAX)
    } else {
        AUTO_TAG_THRESHOLD_DEFAULT
    }
}

fn default_auto_tag_threshold() -> f32 {
    AUTO_TAG_THRESHOLD_DEFAULT
}

fn deserialize_auto_tag_threshold<'de, D>(deserializer: D) -> Result<f32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = <f32 as serde::Deserialize>::deserialize(deserializer)?;
    Ok(normalize_auto_tag_threshold(value))
}

fn default_auto_tag_cap_general() -> usize {
    20
}

fn default_auto_tag_cap_character() -> usize {
    3
}

fn default_auto_tag_cap_copyright() -> usize {
    2
}

/// PC 内だけに保存する、検索欄の種類ごとの最近の入力。
#[derive(Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SearchInputHistory {
    container: Vec<String>,
    local: Vec<String>,
    metadata: Vec<String>,
    everything: Vec<String>,
}

impl SearchInputHistory {
    pub fn entries(&self, kind: crate::ui_pinned_search::PinnedSearchKind) -> &[String] {
        use crate::ui_pinned_search::PinnedSearchKind::*;
        match kind {
            Container => &self.container,
            Local => &self.local,
            Metadata => &self.metadata,
            Everything => &self.everything,
        }
    }

    fn entries_mut(&mut self, kind: crate::ui_pinned_search::PinnedSearchKind) -> &mut Vec<String> {
        use crate::ui_pinned_search::PinnedSearchKind::*;
        match kind {
            Container => &mut self.container,
            Local => &mut self.local,
            Metadata => &mut self.metadata,
            Everything => &mut self.everything,
        }
    }

    pub fn record(&mut self, kind: crate::ui_pinned_search::PinnedSearchKind, text: &str) {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 1_000 {
            return;
        }
        let entries = self.entries_mut(kind);
        entries.retain(|entry| entry != text);
        entries.insert(0, text.to_owned());
        entries.truncate(20);
    }

    pub fn remove(&mut self, kind: crate::ui_pinned_search::PinnedSearchKind, text: &str) -> bool {
        let entries = self.entries_mut(kind);
        let previous_len = entries.len();
        entries.retain(|entry| entry != text);
        entries.len() != previous_len
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn len(&self) -> usize {
        self.container.len() + self.local.len() + self.metadata.len() + self.everything.len()
    }
}

// Diagnostics may print Settings; never include the query text in Debug output.
impl std::fmt::Debug for SearchInputHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchInputHistory")
            .field("entry_count", &self.len())
            .finish()
    }
}

impl<'de> serde::Deserialize<'de> for SearchInputHistory {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use crate::ui_pinned_search::PinnedSearchKind;
        let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
        let mut history = Self::default();
        for (key, kind) in [
            ("container", PinnedSearchKind::Container),
            ("local", PinnedSearchKind::Local),
            ("metadata", PinnedSearchKind::Metadata),
            ("everything", PinnedSearchKind::Everything),
        ] {
            if let Some(entries) = value.get(key).and_then(serde_json::Value::as_array) {
                // Stored order is newest first. Keep the first occurrence after trimming.
                for value in entries {
                    let Some(text) = value.as_str().map(str::trim) else {
                        continue;
                    };
                    if text.is_empty() || text.chars().count() > 1_000 {
                        continue;
                    }
                    let normalized = history.entries_mut(kind);
                    if normalized.len() < 20 && !normalized.iter().any(|entry| entry == text) {
                        normalized.push(text.to_owned());
                    }
                }
            }
        }
        Ok(history)
    }
}

/// お気に入りとは独立した、登録順で表示するファイル整理先。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileOrganizeDestination {
    pub name: String,
    pub path: PathBuf,
}

impl FileOrganizeDestination {
    pub fn from_path(path: PathBuf) -> Self {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.display().to_string());
        Self { name, path }
    }

    /// 入力の構文だけを検証する。不在・未接続のフォルダも登録を維持する。
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.name.trim().is_empty() {
            return Err("表示名を入力してください。");
        }
        let path = self.path.as_os_str();
        if path.is_empty() {
            return Err("フォルダのパスを入力してください。");
        }
        #[cfg(windows)]
        let contains_nul = {
            use std::os::windows::ffi::OsStrExt;
            path.encode_wide().any(|unit| unit == 0)
        };
        #[cfg(not(windows))]
        let contains_nul = path.to_string_lossy().contains('\0');
        if contains_nul {
            return Err("パスに NUL 文字は使用できません。");
        }
        if !self.path.is_absolute() {
            return Err("フォルダの絶対パスを入力してください。");
        }
        Ok(())
    }
}

pub fn validate_file_organize_destinations(
    destinations: &[FileOrganizeDestination],
) -> Result<(), String> {
    for (index, destination) in destinations.iter().enumerate() {
        if let Err(error) = destination.validate() {
            return Err(format!("ファイル整理先 {}: {error}", index + 1));
        }
    }
    Ok(())
}

pub const UI_SCALE_FACTOR_MIN: f32 = 0.5;
pub const UI_SCALE_FACTOR_MAX: f32 = 2.0;
pub const UI_SCALE_FACTOR_STEP: f32 = 0.1;
pub const UI_SCALE_FACTOR_STEP_COUNT: usize = 16;

pub const THUMB_NAME_FONT_SCALE_PERCENT_MIN: u32 = 100;
pub const THUMB_NAME_FONT_SCALE_PERCENT_MAX: u32 = 200;
pub const THUMB_NAME_FONT_SCALE_PERCENT_OPTIONS: [u32; 5] = [100, 125, 150, 175, 200];
pub const THUMB_NAME_MAX_LINES_MIN: u32 = 1;
pub const THUMB_NAME_MAX_LINES_MAX: u32 = 4;

fn default_thumb_name_font_scale_percent() -> u32 {
    THUMB_NAME_FONT_SCALE_PERCENT_MIN
}

fn default_thumb_name_max_lines() -> u32 {
    THUMB_NAME_MAX_LINES_MIN
}

fn deserialize_thumb_name_font_scale_percent<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = <u32 as serde::Deserialize>::deserialize(deserializer)?;
    Ok(value.clamp(
        THUMB_NAME_FONT_SCALE_PERCENT_MIN,
        THUMB_NAME_FONT_SCALE_PERCENT_MAX,
    ))
}

fn deserialize_thumb_name_max_lines<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = <u32 as serde::Deserialize>::deserialize(deserializer)?;
    Ok(value.clamp(THUMB_NAME_MAX_LINES_MIN, THUMB_NAME_MAX_LINES_MAX))
}

pub const PDF_WORKER_COUNT_MIN: u32 = 3;
pub const PDF_WORKER_COUNT_MAX: u32 = 10;
pub const PDF_WORKER_COUNT_DEFAULT: u32 = 5;

pub fn viewer_window_level(always_on_top: bool) -> egui::WindowLevel {
    if always_on_top {
        egui::WindowLevel::AlwaysOnTop
    } else {
        egui::WindowLevel::Normal
    }
}

fn default_ui_scale_factor() -> f32 {
    1.0
}

fn default_pdf_worker_count() -> u32 {
    PDF_WORKER_COUNT_DEFAULT
}

/// 保存値を PDF の同時処理数として正式に対応する範囲へ補正する。
///
/// 設定 DB の直接編集や破損で範囲外の値が入っても、プロセス数の決定境界では必ず
/// この純関数を通し、PDF worker pool へ不正な値を渡さない。
pub fn clamp_pdf_worker_count(value: u32) -> usize {
    value.clamp(PDF_WORKER_COUNT_MIN, PDF_WORKER_COUNT_MAX) as usize
}

/// UI 表示倍率を設定 UI と同じ 50%..=200% / 10% 刻みに正規化する。
/// 非有限値は既定の 100% に戻す。
pub fn normalize_ui_scale_factor(value: f32) -> f32 {
    if !value.is_finite() {
        return default_ui_scale_factor();
    }
    let clamped = value.clamp(UI_SCALE_FACTOR_MIN, UI_SCALE_FACTOR_MAX);
    let step = ((clamped - UI_SCALE_FACTOR_MIN) / UI_SCALE_FACTOR_STEP).round();
    UI_SCALE_FACTOR_MIN + step * UI_SCALE_FACTOR_STEP
}

/// メイン egui Context に正規化済みの UI 表示倍率を適用し、実際の値を返す。
pub fn apply_ui_scale_factor(ctx: &egui::Context, value: f32) -> f32 {
    let normalized = normalize_ui_scale_factor(value);
    ctx.set_zoom_factor(normalized);
    normalized
}

/// OS DPI only の論理 window geometry を、egui viewport API に渡す points へ変換する。
///
/// eframe は viewport の size / position に main Context の `zoom_factor` を掛けてから
/// winit へ渡すため、物理 window geometry を UI 表示倍率から独立させる箇所では、ここで
/// 追加倍率だけを相殺する。native DPI は winit 側の logical -> physical 変換に残す。
pub fn window_geometry_to_viewport_points(value: f32, ui_scale: f32) -> f32 {
    value / normalize_ui_scale_factor(ui_scale)
}

/// egui が報告した viewport points を、UI 表示倍率に依存しない OS DPI only の論理
/// window geometry へ戻す。
pub fn viewport_points_to_window_geometry(value: f32, ui_scale: f32) -> f32 {
    value * normalize_ui_scale_factor(ui_scale)
}

/// main Context の実効 ppp (`native_ppp * ui_scale`) から OS native ppp を取り出す。
pub fn native_pixels_per_point_from_effective(effective_ppp: f32, ui_scale: f32) -> f32 {
    let effective_ppp = if effective_ppp.is_finite() && effective_ppp > 0.0 {
        effective_ppp
    } else {
        1.0
    };
    effective_ppp / normalize_ui_scale_factor(ui_scale)
}

pub fn ui_scale_factor_steps() -> impl ExactSizeIterator<Item = f32> {
    (0..UI_SCALE_FACTOR_STEP_COUNT)
        .map(|step| UI_SCALE_FACTOR_MIN + step as f32 * UI_SCALE_FACTOR_STEP)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FavoriteAddError {
    Duplicate,
    LimitReached { max: usize },
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct DetachedViewerWindowPlacement {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub maximized: bool,
}

impl DetachedViewerWindowPlacement {
    pub fn is_sane(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.w.is_finite()
            && self.h.is_finite()
            && self.w >= 320.0
            && self.h >= 240.0
            && self.w <= 16_384.0
            && self.h <= 16_384.0
    }
}

// -----------------------------------------------------------------------
// FavoriteEntry
// -----------------------------------------------------------------------

/// お気に入りの配下で表紙の自動切り出しを使うか。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FavoriteCoverAutoCropPreference {
    #[default]
    FollowGlobal,
    On,
    Off,
}

impl FavoriteCoverAutoCropPreference {
    pub(crate) const fn all() -> &'static [Self] {
        &[Self::FollowGlobal, Self::On, Self::Off]
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::FollowGlobal => "全体設定に従う",
            Self::On => "切り出す",
            Self::Off => "切り出さない",
        }
    }
}

/// お気に入りフォルダの 1 エントリ。
///
/// `name` はユーザが任意に付けられる表示名 (ツールバーのボタンラベル等で使用)。
/// 既定ではフォルダ名 (`path.file_name()`) が入る。
///
/// `id` は Tantivy / fts_meta.db の `favorite_id` として使われる安定 UUID。
/// お気に入りを表示名 rename しても保持される。root path を変更すると index は
/// 再スキャンされる (docs/archive/search-metadata/search-expansion-design.md §5.5)。
///
/// `auto_index_*` はお気に入り単位の自動インデックス管理フラグ (v0.8.0 新設)。
/// 既存お気に入りは全て false 初期値で読み込まれ、後段の UI で個別 ON にする。
///
/// JSON 上の互換性:
/// - 旧 (v0.7 以前): 文字列 (パス) または `{"name", "path"}` の 2 フィールドオブジェクト
/// - 新 (v0.8): 上記 + `id`, `auto_index_*` (欠落時はデフォルト値)
#[derive(Clone, Debug)]
pub struct FavoriteEntry {
    /// 安定 UUID。Tantivy / fts_meta.db の favorite_id。
    /// 既存エントリ or 旧形式は読込時に `Uuid::new_v4()` で発行される。
    pub id: Uuid,
    pub name: String,
    pub path: PathBuf,
    /// Ctrl+S (フォルダ/ZIP/PDF/動画名) の自動インデックス対象にするか。
    pub auto_index_structure: bool,
    /// Ctrl+F/G (全文メタデータ) の自動インデックス対象にするか。
    pub auto_index_metadata: bool,
    /// サムネイル事前キャッシュを自動生成するか。
    pub auto_index_thumbs: bool,
    /// 空き時間に AI タグを作るか。
    pub idle_prepare_auto_tags: bool,
    /// 空き時間に AI 説明文を作るか。
    pub idle_prepare_captions: bool,
    /// 空き時間に用意する画像の更新日時の範囲 (種類共通)。
    pub idle_prepare_range: IdlePrepareRange,
    /// 現在の画像の別バージョンを探す索引の対象にするか。
    pub auto_index_similar: bool,
    /// 表紙の自動切り出し。全体設定に従う場合は親のお気に入りの指定も引き継ぐ。
    pub cover_auto_crop: FavoriteCoverAutoCropPreference,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdlePrepareRange {
    #[default]
    All,
    Year,
    Days90,
    Days30,
    Days7,
}

impl IdlePrepareRange {
    pub fn days(self) -> i64 {
        match self {
            Self::All => 0,
            Self::Year => 365,
            Self::Days90 => 90,
            Self::Days30 => 30,
            Self::Days7 => 7,
        }
    }

    pub fn from_days(days: i64) -> Self {
        match days {
            0 => Self::All,
            365 => Self::Year,
            90 => Self::Days90,
            30 => Self::Days30,
            // An unknown explicit value must not broaden the amount of work.
            _ => Self::Days7,
        }
    }
}

impl serde::Serialize for IdlePrepareRange {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i64(self.days())
    }
}

impl<'de> serde::Deserialize<'de> for IdlePrepareRange {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Days {
            Signed(i64),
            Unsigned(u64),
        }
        Ok(
            match <Days as serde::Deserialize>::deserialize(deserializer)? {
                Days::Signed(days) => Self::from_days(days),
                Days::Unsigned(days) => i64::try_from(days).map_or(Self::Days7, Self::from_days),
            },
        )
    }
}

pub(crate) const IDLE_PREPARE_QUIET_MINUTES: [u32; 4] = [1, 3, 10, 30];
pub(crate) const IDLE_PREPARE_MIN_FREE_GB: [u32; 5] = [5, 10, 20, 50, 100];

fn default_idle_prepare_quiet_minutes() -> u32 {
    3
}

fn default_idle_prepare_min_free_gb() -> u32 {
    20
}

// -----------------------------------------------------------------------
// SmartFolderDefinition (v2.6.0)
// -----------------------------------------------------------------------

/// スマートフォルダの 1 ルール内で使う条件。
/// 空の集合 / 空文字は「制限なし」。AI モデル / 生成ツール / 画像色 / 場所は、
/// ファイル内容の走査または現在 snapshot 固有の情報を必要とするため保存しない。
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct SmartFolderFilter {
    #[serde(default)]
    pub name_contains: String,
    #[serde(default)]
    pub kinds: std::collections::BTreeSet<FacetItemKind>,
    /// 先頭の `.` を除いた小文字拡張子。空なら全拡張子。
    #[serde(default)]
    pub extensions: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub date_preset: Option<FacetDatePreset>,
    #[serde(default)]
    pub size_preset: Option<FacetSizePreset>,
    /// Range を知らない旧版向けの保存用キャリア。実行時の正は size_preset。
    #[serde(default)]
    pub size_extended_stash: Option<FacetSizePreset>,
    /// 0=未評価、1..=5=星。全 false は sanitize で「全て」に補正する。
    #[serde(default = "default_smart_folder_ratings")]
    pub ratings: [bool; 6],
    #[serde(default)]
    pub tags: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub tag_mode: FacetTagMode,
    #[serde(default)]
    pub include_untagged: bool,
    #[serde(default)]
    pub edits: std::collections::BTreeSet<FacetEditFlag>,
    #[serde(default)]
    pub edit_include_descendants: bool,
    /// v2.6.0 が知らないブックマーク状態候補の保存用キャリア。
    #[serde(default)]
    pub bookmarked_stash: bool,
    #[serde(default)]
    pub unbookmarked_stash: bool,
}

fn default_smart_folder_ratings() -> [bool; 6] {
    [true; 6]
}

impl Default for SmartFolderFilter {
    fn default() -> Self {
        Self {
            name_contains: String::new(),
            kinds: std::collections::BTreeSet::new(),
            extensions: std::collections::BTreeSet::new(),
            date_preset: None,
            size_preset: None,
            size_extended_stash: None,
            ratings: default_smart_folder_ratings(),
            tags: std::collections::BTreeSet::new(),
            tag_mode: FacetTagMode::default(),
            include_untagged: false,
            edits: std::collections::BTreeSet::new(),
            edit_include_descendants: false,
            bookmarked_stash: false,
            unbookmarked_stash: false,
        }
    }
}

impl SmartFolderFilter {
    pub fn stash_extended_size_for_persist(&mut self) {
        if matches!(self.size_preset, Some(FacetSizePreset::Range { .. })) {
            self.size_extended_stash = self.size_preset.take();
        } else {
            self.size_extended_stash = None;
        }
    }

    pub fn restore_extended_size_after_load(&mut self) {
        if let Some(preset) = self.size_extended_stash.take() {
            self.size_preset = Some(preset);
        }
    }

    pub fn stash_bookmark_states_for_persist(&mut self) {
        self.bookmarked_stash = self.edits.remove(&FacetEditFlag::Bookmarked);
        self.unbookmarked_stash = self.edits.remove(&FacetEditFlag::Unbookmarked);
    }

    pub fn restore_bookmark_states_after_load(&mut self) {
        if std::mem::take(&mut self.bookmarked_stash) {
            self.edits.insert(FacetEditFlag::Bookmarked);
        }
        if std::mem::take(&mut self.unbookmarked_stash) {
            self.edits.insert(FacetEditFlag::Unbookmarked);
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct SmartFolderRule {
    #[serde(default = "Uuid::nil")]
    pub id: Uuid,
    #[serde(default)]
    pub source: PathBuf,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub include_descendants: bool,
    #[serde(default)]
    pub filter: SmartFolderFilter,
}

impl SmartFolderRule {
    pub fn new(source: PathBuf, include_descendants: bool, filter: SmartFolderFilter) -> Self {
        Self {
            id: Uuid::new_v4(),
            source,
            enabled: true,
            include_descendants,
            filter,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct SmartFolderDefinition {
    #[serde(default = "Uuid::nil")]
    pub id: Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub rules: Vec<SmartFolderRule>,
    #[serde(default)]
    pub grouping: SubfolderExpansionOrder,
}

impl SmartFolderDefinition {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            rules: Vec::new(),
            grouping: SubfolderExpansionOrder::default(),
        }
    }
}

impl<'de> serde::Deserialize<'de> for FavoriteEntry {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        // 旧: 文字列 or パス (例: "C:\\foo")
        // 新 v0.7 系: {"name", "path"} の 2 フィールド
        // 新 v0.8 系: + id, auto_index_* (欠落時デフォルト値)
        //
        // id 欠落時は Uuid::nil() をプレースホルダとして deserialize し、
        // 後段 (Settings::load の sanitize) で nil を検出したら新規 UUID を発行する。
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Legacy(PathBuf),
            Full {
                #[serde(default)]
                id: Option<Uuid>,
                name: String,
                path: PathBuf,
                #[serde(default)]
                auto_index_structure: bool,
                #[serde(default)]
                auto_index_metadata: bool,
                #[serde(default)]
                auto_index_thumbs: bool,
                #[serde(default)]
                idle_prepare_auto_tags: bool,
                #[serde(default)]
                idle_prepare_captions: bool,
                #[serde(default)]
                idle_prepare_range: IdlePrepareRange,
                #[serde(default)]
                auto_index_similar: bool,
                #[serde(default)]
                cover_auto_crop: FavoriteCoverAutoCropPreference,
            },
        }

        match Raw::deserialize(deserializer)? {
            Raw::Legacy(p) => {
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                Ok(FavoriteEntry {
                    id: Uuid::nil(), // 後段の sanitize で UUID v4 を発行
                    name,
                    path: p,
                    auto_index_structure: false,
                    auto_index_metadata: false,
                    auto_index_thumbs: false,
                    idle_prepare_auto_tags: false,
                    idle_prepare_captions: false,
                    idle_prepare_range: IdlePrepareRange::All,
                    auto_index_similar: false,
                    cover_auto_crop: FavoriteCoverAutoCropPreference::default(),
                })
            }
            Raw::Full {
                id,
                name,
                path,
                auto_index_structure,
                auto_index_metadata,
                auto_index_thumbs,
                idle_prepare_auto_tags,
                idle_prepare_captions,
                idle_prepare_range,
                auto_index_similar,
                cover_auto_crop,
            } => Ok(FavoriteEntry {
                id: id.unwrap_or_else(Uuid::nil),
                name,
                path,
                auto_index_structure,
                auto_index_metadata,
                auto_index_thumbs,
                idle_prepare_auto_tags,
                idle_prepare_captions,
                idle_prepare_range,
                auto_index_similar,
                cover_auto_crop,
            }),
        }
    }
}

impl serde::Serialize for FavoriteEntry {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("FavoriteEntry", 11)?;
        s.serialize_field("id", &self.id)?;
        s.serialize_field("name", &self.name)?;
        s.serialize_field("path", &self.path)?;
        s.serialize_field("auto_index_structure", &self.auto_index_structure)?;
        s.serialize_field("auto_index_metadata", &self.auto_index_metadata)?;
        s.serialize_field("auto_index_thumbs", &self.auto_index_thumbs)?;
        s.serialize_field("idle_prepare_auto_tags", &self.idle_prepare_auto_tags)?;
        s.serialize_field("idle_prepare_captions", &self.idle_prepare_captions)?;
        s.serialize_field("idle_prepare_range", &self.idle_prepare_range)?;
        s.serialize_field("auto_index_similar", &self.auto_index_similar)?;
        s.serialize_field("cover_auto_crop", &self.cover_auto_crop)?;
        s.end()
    }
}

impl FavoriteEntry {
    /// 新しいお気に入りエントリを作る (UUID は自動発行、フラグは全 false)。
    pub fn new(name: String, path: PathBuf) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            path,
            auto_index_structure: false,
            auto_index_metadata: false,
            auto_index_thumbs: false,
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: IdlePrepareRange::All,
            auto_index_similar: false,
            cover_auto_crop: FavoriteCoverAutoCropPreference::default(),
        }
    }
}

// -----------------------------------------------------------------------
// TagDef (docs/archive/search-metadata/tag-feature.md)
// -----------------------------------------------------------------------

/// ユーザ定義のタグ 1 エントリ。
///
/// `name` は `#` を除いた表示名 (例: "原神")。mIV タグの正本は tags.db で、
/// 画面表示時だけ `#` が付く。
///
/// `id` は順序変更・改名時の安定識別子。ツールバー/メニューのキー、
/// 将来の統計情報等で使用。
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TagDef {
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    #[serde(default)]
    pub tag_key: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub show_shortcut: bool,
}

impl TagDef {
    pub fn new(name: String) -> Self {
        let name = crate::tags_db::normalize_tag_display_name(&name);
        Self {
            id: Uuid::new_v4(),
            tag_key: crate::tags_db::normalize_tag_key(&name),
            name,
            show_shortcut: true,
        }
    }

    /// `#name` 形式 (検索・保存時の形式)。
    pub fn with_hash(&self) -> String {
        format!("#{}", self.name)
    }
}

// -----------------------------------------------------------------------
// サムネイルアスペクト比
// -----------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum ThumbAspect {
    Landscape16x9,
    Landscape3x2,
    Landscape4x3,
    #[default]
    Square,
    Portrait3x4,
    Portrait2x3,
    Portrait9x16,
}

impl ThumbAspect {
    /// セル幅に対するセル高さの比率
    pub fn height_ratio(self) -> f32 {
        match self {
            Self::Landscape16x9 => 9.0 / 16.0,
            Self::Landscape3x2 => 2.0 / 3.0,
            Self::Landscape4x3 => 3.0 / 4.0,
            Self::Square => 1.0,
            Self::Portrait3x4 => 4.0 / 3.0,
            Self::Portrait2x3 => 3.0 / 2.0,
            Self::Portrait9x16 => 16.0 / 9.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Landscape16x9 => "16:9",
            Self::Landscape3x2 => "3:2",
            Self::Landscape4x3 => "4:3",
            Self::Square => "1:1",
            Self::Portrait3x4 => "3:4",
            Self::Portrait2x3 => "2:3",
            Self::Portrait9x16 => "9:16",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Landscape16x9,
            Self::Landscape3x2,
            Self::Landscape4x3,
            Self::Square,
            Self::Portrait3x4,
            Self::Portrait2x3,
            Self::Portrait9x16,
        ]
    }
}

// -----------------------------------------------------------------------
// グリッド表示モード
// -----------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridViewMode {
    #[default]
    Thumbnail,
    Details,
}

impl GridViewMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Thumbnail => "サムネ",
            Self::Details => "詳細",
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Thumbnail, Self::Details]
    }
}

// -----------------------------------------------------------------------
// 一覧のクリック選択方式
// -----------------------------------------------------------------------

/// サムネイル表示と詳細表示に共通のマウスクリック選択方式。
///
/// `Unknown` は将来版の値を旧版で読み込んだときの受け皿。設定の sanitize 時に
/// 既存動作の `Check` へ正規化する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridClickSelectionMode {
    Check,
    #[default]
    Explorer,
    #[serde(other)]
    Unknown,
}

impl GridClickSelectionMode {
    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::Check => "チェック方式",
            Self::Explorer => "エクスプローラー方式",
            Self::Unknown => unreachable!("normalized grid click selection mode"),
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Check, Self::Explorer]
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::Check,
            mode => mode,
        }
    }
}

// -----------------------------------------------------------------------
// 動画サムネイルの目印
// -----------------------------------------------------------------------

/// サムネイル一覧で動画を示す目印の表示方法。
///
/// `Unknown` は将来版の値を旧版で読み込んだときの受け皿。設定の sanitize 時に、
/// 既存動作の中央再生アイコンへ正規化する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VideoThumbnailIndicator {
    #[default]
    PlayIcon,
    BottomLeftBadge,
    Hidden,
    #[serde(other)]
    Unknown,
}

impl VideoThumbnailIndicator {
    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::PlayIcon => "再生アイコン",
            Self::BottomLeftBadge => "左下バッジ",
            Self::Hidden => "なし",
            Self::Unknown => unreachable!("normalized video thumbnail indicator"),
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::PlayIcon, Self::BottomLeftBadge, Self::Hidden]
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::PlayIcon,
            indicator => indicator,
        }
    }
}

// 音声の画像がある場合だけ重ねる目印。無画像 fallback は設定に関係なく残す。
/// サムネイル一覧で音声を示す目印の表示方法。
///
/// `Unknown` は将来版の値を旧版で読み込んだときの受け皿。設定の sanitize 時に、
/// 既存動作の音楽アイコンへ正規化する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AudioThumbnailIndicator {
    #[default]
    MusicNoteIcon,
    BottomLeftBadge,
    Hidden,
    #[serde(other)]
    Unknown,
}

impl AudioThumbnailIndicator {
    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::MusicNoteIcon => "音楽アイコン",
            Self::BottomLeftBadge => "左下バッジ",
            Self::Hidden => "なし",
            Self::Unknown => unreachable!("normalized audio thumbnail indicator"),
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::MusicNoteIcon, Self::BottomLeftBadge, Self::Hidden]
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::MusicNoteIcon,
            indicator => indicator,
        }
    }
}

// -----------------------------------------------------------------------
// 選択情報の表示方法
// -----------------------------------------------------------------------

/// 一覧で選択中のアイテム情報を表示する場所。
///
/// `Unknown` は将来版の値を旧版で読み込んだときの受け皿。設定の sanitize 時に
/// 既存動作の `Tooltip` へ正規化する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SelectionInfoDisplayMode {
    #[default]
    Tooltip,
    BottomBar,
    Both,
    Hidden,
    #[serde(other)]
    Unknown,
}

impl SelectionInfoDisplayMode {
    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::Tooltip => "ツールチップ",
            Self::BottomBar => "下部情報バー",
            Self::Both => "両方",
            Self::Hidden => "非表示",
            Self::Unknown => unreachable!("normalized selection-info mode"),
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Tooltip, Self::BottomBar, Self::Both, Self::Hidden]
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::Tooltip,
            mode => mode,
        }
    }

    pub fn shows_tooltip(self) -> bool {
        matches!(self.normalized(), Self::Tooltip | Self::Both)
    }

    pub fn shows_bottom_bar(self) -> bool {
        matches!(self.normalized(), Self::BottomBar | Self::Both)
    }
}

// -----------------------------------------------------------------------
// 詳細表示時の下部情報バー
// -----------------------------------------------------------------------

/// 詳細表示中の下部情報バーが参照する列設定。
///
/// `Unknown` は将来版の値を旧版で読み込んだときの受け皿。設定の sanitize 時に
/// 既存動作の `SameAsDetails` へ正規化する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DetailsSelectionBarMode {
    #[default]
    SameAsDetails,
    Dedicated,
    Hidden,
    #[serde(other)]
    Unknown,
}

impl DetailsSelectionBarMode {
    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::SameAsDetails => "一覧と同じ設定",
            Self::Dedicated => "専用の設定",
            Self::Hidden => "表示しない",
            Self::Unknown => unreachable!("normalized details selection-bar mode"),
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::SameAsDetails, Self::Dedicated, Self::Hidden]
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::SameAsDetails,
            mode => mode,
        }
    }
}

// -----------------------------------------------------------------------
// フルスクリーン左右パネルの表示方法
// -----------------------------------------------------------------------

/// One target set; the empty set is OFF, without a second enable flag.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(default)]
pub struct FullscreenChromeSuppression {
    pub top: bool,
    pub bottom: bool,
    pub info: bool,
    pub navigator: bool,
}

/// フルスクリーン左右パネルを呼び出す方法。
///
/// Unknown は将来版の値を旧版で読み込んだときの受け皿。sanitize 時に
/// 既存動作の Hover へ正規化する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FsSidePanelMode {
    #[default]
    Hover,
    ClickToShow,
    #[serde(other)]
    Unknown,
}

/// 手動の前後移動が現在の一覧の先頭 / 末尾に達したときの動作。
/// 保存済みの互換 bool は、この実効値を通して読む。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FsManualNavEndAction {
    #[default]
    Stop,
    Wrap,
    AdvanceFolder,
    AdvanceBothWays,
}

impl FsManualNavEndAction {
    pub fn moves_folder_at(self, at_end: bool) -> bool {
        self == Self::AdvanceBothWays || (self == Self::AdvanceFolder && at_end)
    }

    pub fn moves_folder(self) -> bool {
        matches!(self, Self::AdvanceFolder | Self::AdvanceBothWays)
    }
}

/// 画像・本の上部バーに表示する名前。未知の値は既存のフルパス表示へ戻す。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TopBarNameDisplay {
    #[default]
    FullPath,
    FileNameOnly,
    FileNameInWindow,
    #[serde(other)]
    Unknown,
}

impl TopBarNameDisplay {
    pub fn shows_full_path(self, f11_fullscreen: bool) -> bool {
        match self {
            Self::FullPath | Self::Unknown => true,
            Self::FileNameOnly => false,
            Self::FileNameInWindow => f11_fullscreen,
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::FullPath,
            value => value,
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::FullPath, Self::FileNameOnly, Self::FileNameInWindow]
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::FullPath => "フルパス",
            Self::FileNameOnly => "ファイル名のみ",
            Self::FileNameInWindow => "ウィンドウ表示ではファイル名のみ",
            Self::Unknown => unreachable!(),
        }
    }
}

impl FsSidePanelMode {
    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::Hover => "通常ホバー",
            Self::ClickToShow => "クリック表示",
            Self::Unknown => unreachable!(),
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Hover, Self::ClickToShow]
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::Hover,
            mode => mode,
        }
    }

    pub fn toggled(self) -> Self {
        match self.normalized() {
            Self::Hover => Self::ClickToShow,
            Self::ClickToShow => Self::Hover,
            Self::Unknown => unreachable!(),
        }
    }
}

// -----------------------------------------------------------------------
// Fullscreen navigator placement
// -----------------------------------------------------------------------

/// Corner used by the fullscreen overview navigator.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum FullscreenNavigatorCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
    #[serde(other)]
    Unknown,
}

impl FullscreenNavigatorCorner {
    pub const ALL: &'static [Self] = &[
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::BottomRight,
            corner => corner,
        }
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::TopLeft => "左上",
            Self::TopRight => "右上",
            Self::BottomLeft => "左下",
            Self::BottomRight => "右下",
            Self::Unknown => unreachable!(),
        }
    }
}

// -----------------------------------------------------------------------
// Fullscreen overflow panel items
// -----------------------------------------------------------------------

/// 静止画フルスクリーンの「その他の機能」パネルに並べる項目。
///
/// 利用者判断 (2026-08-13、実機確認後): 上バーのほかのメニューにカスタマイズがなく、
/// このパネルだけ表示項目を変更できるのは不自然で過剰なため、並びは固定する。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FullscreenOverflowItemId {
    PageOverview,
    SpreadAdjustment,
    NavigatorToggle,
    NavigatorPosition,
    PageReadingOrder,
    PageTurnAnimationToggle,
    SlideshowSettings,
    ImageAnalysis,
    PixelGrid,
    LoupeLock,
    DisplayMirror,
    DetachedViewer,
}

impl FullscreenOverflowItemId {
    pub fn fixed_order() -> &'static [Self] {
        &[
            Self::PageOverview,
            Self::SpreadAdjustment,
            Self::NavigatorToggle,
            Self::NavigatorPosition,
            Self::PageReadingOrder,
            Self::PageTurnAnimationToggle,
            Self::SlideshowSettings,
            Self::ImageAnalysis,
            Self::PixelGrid,
            Self::LoupeLock,
            Self::DisplayMirror,
            Self::DetachedViewer,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PageOverview => crate::keymap::KeyAction::FsPageOverviewToggle.description(),
            Self::SpreadAdjustment => "見開きの調整",
            Self::NavigatorToggle => "ナビゲータ",
            Self::NavigatorPosition => "ナビゲータ位置",
            Self::PageReadingOrder => "ページ内の読み順",
            Self::PageTurnAnimationToggle => "ページめくりアニメーション",
            Self::SlideshowSettings => "スライドショー",
            Self::ImageAnalysis => "分析ツール",
            Self::PixelGrid => "ピクセルグリッド",
            Self::LoupeLock => "ルーペ固定",
            Self::DisplayMirror => "左右反転",
            Self::DetachedViewer => "別ウィンドウ表示",
        }
    }
}

// -----------------------------------------------------------------------
// 詳細表示ソート
// -----------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DetailsSortKey {
    #[default]
    Toolbar,
    Name,
    Rating,
    RatedAt,
    AppliedAt,
    Tags,
    Kind,
    PageCount,
    Place,
    Size,
    Modified,
    Created,
    State,
    ImageDimensions,
    VideoDuration,
    VideoDimensions,
    VideoCodec,
}

impl DetailsSortKey {
    pub fn label(self) -> &'static str {
        match self {
            Self::Toolbar => "ツールバー順",
            Self::Name => "名前",
            Self::Rating => "★",
            Self::RatedAt => "★設定時刻",
            Self::AppliedAt => "タグ付与時刻",
            Self::Tags => "タグ",
            Self::Kind => "種類",
            Self::PageCount => "ページ数",
            Self::Place => "場所",
            Self::Size => "サイズ",
            Self::Modified => "更新日時",
            Self::Created => "作成日時",
            Self::State => "状態",
            Self::ImageDimensions => "画像解像度",
            Self::VideoDuration => "長さ",
            Self::VideoDimensions => "動画解像度",
            Self::VideoCodec => "コーデック",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DetailsSizeDisplayMode {
    #[default]
    Optimal,
    FixedBytes,
    FixedKb,
    FixedMb,
}

impl DetailsSizeDisplayMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Optimal => "最適",
            Self::FixedBytes => "固定: バイト",
            Self::FixedKb => "固定: KB",
            Self::FixedMb => "固定: MB",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Optimal,
            Self::FixedBytes,
            Self::FixedKb,
            Self::FixedMb,
        ]
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DetailsRowStyle {
    #[default]
    Separator,
    Stripe,
    SeparatorAndStripe,
    Plain,
}

impl DetailsRowStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Separator => "線のみ",
            Self::Stripe => "交互背景色",
            Self::SeparatorAndStripe => "線と交互背景色",
            Self::Plain => "なし",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Separator,
            Self::Stripe,
            Self::SeparatorAndStripe,
            Self::Plain,
        ]
    }

    pub fn show_separator(self) -> bool {
        matches!(self, Self::Separator | Self::SeparatorAndStripe)
    }

    pub fn show_alternating_background(self) -> bool {
        matches!(self, Self::Stripe | Self::SeparatorAndStripe)
    }
}

#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
pub enum DetailsColumnId {
    Preview,
    Name,
    Rating,
    RatedAt,
    AppliedAt,
    Tags,
    Kind,
    PageCount,
    Place,
    Size,
    Modified,
    Created,
    State,
    ImageDimensions,
    VideoDuration,
    VideoDimensions,
    VideoCodec,
}

impl DetailsColumnId {
    pub fn default_order() -> &'static [Self] {
        &[
            Self::Preview,
            Self::Name,
            Self::Rating,
            Self::RatedAt,
            Self::AppliedAt,
            Self::Tags,
            Self::Kind,
            Self::PageCount,
            Self::Place,
            Self::Size,
            Self::Modified,
            Self::Created,
            Self::State,
            Self::ImageDimensions,
            Self::VideoDuration,
            Self::VideoDimensions,
            Self::VideoCodec,
        ]
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct DetailsColumnWidth {
    pub column: DetailsColumnId,
    pub width: f32,
}

// -----------------------------------------------------------------------
// スマートフィルタ (軽量 facet)
// -----------------------------------------------------------------------

#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
pub enum FacetItemKind {
    Folder,
    Image,
    Video,
    Audio,
    Zip,
    Pdf,
    Archive,
    ZipImage,
    PdfPage,
    SearchContainer,
    /// 将来バージョンが書いた未知の variant の受け皿 (ダウングレード耐性、
    /// `ToolbarFacetFilterItem::Unknown` と同じ方針)。実アイテムがこの kind に
    /// なることはなく、絞り込み集合に残っていても何にもマッチしない。
    /// なお v2.2.0 の同 enum にはこの受け皿が無いため、`Audio` を kinds に書いたまま
    /// v2.2.0 へ戻すと設定 DB が Corrupted 扱いになる (bak 世代へ巻き戻り)。この非互換は
    /// 保存時に `Audio` を `FacetFilter::kind_audio_stash` (v2.2.0 が無視する未知フィールド)
    /// へ退避することで回避している (`stash_kind_audio_for_persist` 参照、Sol 角度②レビュー)。
    /// 新しい kind variant を追加するときも同じ退避が必要になる点に注意。
    #[serde(other)]
    Unknown,
}

impl FacetItemKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "フォルダ",
            Self::Image => "画像",
            Self::Video => "動画",
            Self::Audio => "音声",
            Self::Zip => "ZIP",
            Self::Pdf => "PDF",
            Self::Archive => "変換アーカイブ",
            Self::ZipImage => "ZIP内画像",
            Self::PdfPage => "PDFページ",
            Self::SearchContainer => "検索コンテナ",
            Self::Unknown => "不明",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FacetTagMode {
    #[default]
    Any,
    All,
}

impl FacetTagMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "OR",
            Self::All => "AND",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FacetTagSort {
    #[default]
    Name,
    Count,
}

impl FacetTagSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "名前順",
            Self::Count => "数の多い順",
        }
    }
}

/// Which endpoint is being edited. Bounds constrain only that endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FacetRangeSide {
    Lower,
    Upper,
}

fn facet_edit_range<T: Ord + Copy>(
    absolute_min: T,
    absolute_max: T,
    sibling: Option<T>,
    side: FacetRangeSide,
) -> Option<std::ops::RangeInclusive<T>> {
    let (min, max) = match side {
        FacetRangeSide::Lower => (
            absolute_min,
            sibling.map_or(absolute_max, |v| v.min(absolute_max)),
        ),
        FacetRangeSide::Upper => (
            sibling.map_or(absolute_min, |v| v.max(absolute_min)),
            absolute_max,
        ),
    };
    (min <= max).then_some(min..=max)
}

pub(crate) fn facet_date_edit_range(
    sibling: Option<FacetCalendarDate>,
    side: FacetRangeSide,
) -> Option<std::ops::RangeInclusive<FacetCalendarDate>> {
    facet_edit_range(
        FacetCalendarDate::new(1970, 1, 1),
        FacetCalendarDate::new(9999, 12, 31),
        sibling,
        side,
    )
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum FacetDateComponent {
    Year,
    Month,
    Day,
}

/// Change only the requested component (apart from month-length sanitation).
/// Sanitized dates are monotonic in each component, so two binary searches
/// find the nonempty component interval without scanning thousands of years.
pub(crate) fn facet_date_component_edit(
    current: FacetCalendarDate,
    component: FacetDateComponent,
    requested: i32,
    sibling: Option<FacetCalendarDate>,
    side: FacetRangeSide,
) -> Option<FacetCalendarDate> {
    let range = facet_date_edit_range(sibling, side)?;
    let (min, max) = match component {
        FacetDateComponent::Year => (1970, 9999),
        FacetDateComponent::Month => (1, 12),
        FacetDateComponent::Day => (1, 31),
    };
    let candidate = |value: i32| {
        let mut date = current;
        match component {
            FacetDateComponent::Year => date.year = value,
            FacetDateComponent::Month => date.month = value as u8,
            FacetDateComponent::Day => date.day = value as u8,
        }
        date.sanitize();
        date
    };
    let first_true = |predicate: &dyn Fn(i32) -> bool| {
        let (mut low, mut high) = (min, max + 1);
        while low < high {
            let middle = low + (high - low) / 2;
            if predicate(middle) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    };
    let first = first_true(&|value| candidate(value) >= *range.start());
    let after_last = first_true(&|value| candidate(value) > *range.end());
    (first < after_last).then(|| candidate(requested.clamp(first, after_last - 1)))
}

/// Duration keeps zero as an actual bound.
pub(crate) fn facet_integer_edit_range(
    sibling: Option<u32>,
    side: FacetRangeSide,
) -> std::ops::RangeInclusive<u32> {
    facet_edit_range(0, u32::MAX, sibling, side).expect("u32 endpoint has a representable range")
}

pub(crate) fn facet_page_count_edit_range(
    sibling: Option<u32>,
    side: FacetRangeSide,
) -> std::ops::RangeInclusive<u32> {
    facet_integer_edit_range(sibling.filter(|value| *value > 0), side)
}

pub(crate) fn facet_size_edit_range(
    unit: FacetSizeUnit,
    sibling_bytes: Option<u64>,
    side: FacetRangeSide,
) -> Option<std::ops::RangeInclusive<u32>> {
    let scale = unit.bytes_per_unit();
    let sibling = sibling_bytes.map(|bytes| match side {
        FacetRangeSide::Lower => bytes / scale,
        FacetRangeSide::Upper => bytes.div_ceil(scale),
    });
    let range = facet_edit_range(0_u64, u64::from(u32::MAX), sibling, side)?;
    Some(*range.start() as u32..=*range.end() as u32)
}

#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord,
)]
pub struct FacetCalendarDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl FacetCalendarDate {
    pub fn new(year: i32, month: u8, day: u8) -> Self {
        let mut value = Self { year, month, day };
        value.sanitize();
        value
    }

    pub fn label(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub fn sanitize(&mut self) {
        self.year = self.year.clamp(1970, 9999);
        self.month = self.month.clamp(1, 12);
        self.day = self.day.clamp(1, days_in_month(self.year, self.month));
    }

    fn ordinal(self) -> i64 {
        // Howard Hinnant の days_from_civil。日付同士の比較だけに使うため epoch は任意。
        // 同じアルゴリズムの写しは crates/remote-web/src/connection_url.rs の
        // days_from_civil にもある (crate 境界のため現時点では共有しない)。
        let mut year = self.year as i64;
        let month = self.month as i64;
        let day = self.day as i64;
        year -= i64::from(month <= 2);
        let era = if year >= 0 { year } else { year - 399 } / 400;
        let yoe = year - era * 400;
        let mp = month + if month > 2 { -3 } else { 9 };
        let doy = (153 * mp + 2) / 5 + day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe
    }

    pub fn today_local() -> Self {
        local_calendar_date_from_unix(unix_now_secs())
    }
}

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn unix_now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

#[cfg(windows)]
fn local_calendar_date_from_unix(secs: i64) -> FacetCalendarDate {
    const WINDOWS_TICKS_PER_SEC: i128 = 10_000_000;
    const UNIX_TO_WINDOWS_SECS: i128 = 11_644_473_600;
    let ticks = (secs as i128 + UNIX_TO_WINDOWS_SECS) * WINDOWS_TICKS_PER_SEC;
    if ticks <= 0 || ticks > u64::MAX as i128 {
        return FacetCalendarDate::new(1970, 1, 1);
    }
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    use windows::Win32::System::Time::FileTimeToSystemTime;
    let ticks = ticks as u64;
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local_filetime = FILETIME::default();
    let mut system_time = SYSTEMTIME::default();
    if unsafe { FileTimeToLocalFileTime(&filetime, &mut local_filetime) }.is_ok()
        && unsafe { FileTimeToSystemTime(&local_filetime, &mut system_time) }.is_ok()
    {
        FacetCalendarDate::new(
            system_time.wYear as i32,
            system_time.wMonth as u8,
            system_time.wDay as u8,
        )
    } else {
        FacetCalendarDate::new(1970, 1, 1)
    }
}

#[cfg(not(windows))]
fn local_calendar_date_from_unix(secs: i64) -> FacetCalendarDate {
    // 非 Windows のテスト / 補助ビルドでは UTC 日付を使う。
    let z = secs.div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    FacetCalendarDate::new(year as i32, month as u8, day as u8)
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacetDatePreset {
    Today,
    Last3Days,
    Last7Days,
    Last14Days,
    Last30Days,
    Last90Days,
    Last365Days,
    CustomDays(u16),
    Range {
        start: Option<FacetCalendarDate>,
        end: Option<FacetCalendarDate>,
    },
}

impl FacetDatePreset {
    pub fn label(self) -> String {
        match self.sanitized() {
            Self::Today => "今日".to_string(),
            Self::Last3Days => "3日以内".to_string(),
            Self::Last7Days => "7日以内".to_string(),
            Self::Last14Days => "14日以内".to_string(),
            Self::Last30Days => "30日以内".to_string(),
            Self::Last90Days => "90日以内".to_string(),
            Self::Last365Days => "1年以内".to_string(),
            Self::CustomDays(days) => format!("{}日以内", days.max(1)),
            Self::Range { start, end } => match (start, end) {
                (Some(start), Some(end)) => format!("{}〜{}", start.label(), end.label()),
                (Some(start), None) => format!("{}以降", start.label()),
                (None, Some(end)) => format!("{}以前", end.label()),
                (None, None) => "期間指定".to_string(),
            },
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Today,
            Self::Last3Days,
            Self::Last7Days,
            Self::Last14Days,
            Self::Last30Days,
            Self::Last90Days,
            Self::Last365Days,
        ]
    }

    pub fn sanitized(self) -> Self {
        match self {
            Self::CustomDays(days) => Self::CustomDays(days.clamp(1, 36_500)),
            Self::Range { mut start, mut end } => {
                if let Some(value) = start.as_mut() {
                    value.sanitize();
                }
                if let Some(value) = end.as_mut() {
                    value.sanitize();
                }
                if start.zip(end).is_some_and(|(start, end)| start > end) {
                    std::mem::swap(&mut start, &mut end);
                }
                Self::Range { start, end }
            }
            preset => preset,
        }
    }

    fn days(self) -> Option<i64> {
        match self {
            Self::Today => Some(1),
            Self::Last3Days => Some(3),
            Self::Last7Days => Some(7),
            Self::Last14Days => Some(14),
            Self::Last30Days => Some(30),
            Self::Last90Days => Some(90),
            Self::Last365Days => Some(365),
            Self::CustomDays(days) => Some(days.max(1) as i64),
            Self::Range { .. } => None,
        }
    }

    pub fn matches_mtime(self, mtime: i64, now: i64) -> bool {
        let preset = self.sanitized();
        if mtime <= 0 {
            return false;
        }
        let modified = local_calendar_date_from_unix(mtime).ordinal();
        if let Some(days) = preset.days() {
            let today = local_calendar_date_from_unix(now).ordinal();
            return modified >= today.saturating_sub(days.saturating_sub(1));
        }
        match preset {
            Self::Range { start, end } => {
                start.is_none_or(|start| modified >= start.ordinal())
                    && end.is_none_or(|end| modified <= end.ordinal())
            }
            _ => true,
        }
    }
}

#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
pub enum FacetSizeUnit {
    KB,
    MB,
    GB,
}

impl FacetSizeUnit {
    pub const ALL: [Self; 3] = [Self::KB, Self::MB, Self::GB];

    pub fn label(self) -> &'static str {
        match self {
            Self::KB => "KB",
            Self::MB => "MB",
            Self::GB => "GB",
        }
    }

    fn bytes_per_unit(self) -> u64 {
        match self {
            Self::KB => 1024,
            Self::MB => 1024 * 1024,
            Self::GB => 1024 * 1024 * 1024,
        }
    }
}

#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
pub struct FacetSizeValue {
    pub value: u32,
    pub unit: FacetSizeUnit,
}

impl FacetSizeValue {
    pub const fn new(value: u32, unit: FacetSizeUnit) -> Self {
        Self { value, unit }
    }

    pub fn label(self) -> String {
        format!("{}{}", self.value, self.unit.label())
    }

    pub fn bytes(self) -> u64 {
        u64::from(self.value) * self.unit.bytes_per_unit()
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacetSizePreset {
    Under1MiB,
    MiB1To10,
    MiB10To100,
    Over100MiB,
    Range {
        min: Option<FacetSizeValue>,
        max: Option<FacetSizeValue>,
    },
}

impl FacetSizePreset {
    pub fn label(self) -> String {
        match self.sanitized() {
            Self::Under1MiB => "1MB未満".to_string(),
            Self::MiB1To10 => "1〜10MB".to_string(),
            Self::MiB10To100 => "10〜100MB".to_string(),
            Self::Over100MiB => "100MB以上".to_string(),
            Self::Range {
                min: Some(min),
                max: Some(max),
            } => format!("{}〜{}未満", min.label(), max.label()),
            Self::Range {
                min: Some(min),
                max: None,
            } => format!("{}以上", min.label()),
            Self::Range {
                min: None,
                max: Some(max),
            } => format!("{}未満", max.label()),
            Self::Range {
                min: None,
                max: None,
            } => "範囲指定".to_string(),
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Under1MiB,
            Self::MiB1To10,
            Self::MiB10To100,
            Self::Over100MiB,
        ]
    }

    /// 実際に何かを絞り込む条件になっているか。
    ///
    /// `範囲指定` を選んだ直後は下限・上限ともチェックが外れており、この状態は
    /// 「サイズで絞っていない」のと同じ。`is_some()` だけで有効判定すると、
    /// 何も絞っていないのにフィルタが効いているように見える。
    pub fn is_effective(self) -> bool {
        !matches!(
            self,
            Self::Range {
                min: None,
                max: None
            }
        )
    }

    pub fn range_bytes(self) -> (u64, Option<u64>) {
        const MIB: u64 = 1024 * 1024;
        match self.sanitized() {
            Self::Under1MiB => (0, Some(MIB)),
            Self::MiB1To10 => (MIB, Some(10 * MIB)),
            Self::MiB10To100 => (10 * MIB, Some(100 * MIB)),
            Self::Over100MiB => (100 * MIB, None),
            Self::Range { min, max } => (
                min.map_or(0, FacetSizeValue::bytes),
                max.map(FacetSizeValue::bytes),
            ),
        }
    }

    pub fn sanitized(self) -> Self {
        match self {
            Self::Range { mut min, mut max } => {
                // 日付範囲と同じく、逆順は入力値と単位を保ったまま最小・最大を交換する。
                // 判定側は常に下限を含み、上限を含まない [min, max) として扱う。
                if min
                    .zip(max)
                    .is_some_and(|(min, max)| min.bytes() > max.bytes())
                {
                    std::mem::swap(&mut min, &mut max);
                }
                Self::Range { min, max }
            }
            preset => preset,
        }
    }
}

/// 下限を含み、上限を含まない動画・音声の長さ条件。範囲の入力単位は分。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacetDurationPreset {
    Under1Minute,
    Minutes1To10,
    Minutes10To60,
    Over60Minutes,
    Range { min: Option<u32>, max: Option<u32> },
}

impl FacetDurationPreset {
    pub fn all() -> &'static [Self] {
        &[
            Self::Under1Minute,
            Self::Minutes1To10,
            Self::Minutes10To60,
            Self::Over60Minutes,
        ]
    }

    pub fn label(self) -> String {
        match self.sanitized() {
            Self::Under1Minute => "〜1分".to_string(),
            Self::Minutes1To10 => "1〜10分".to_string(),
            Self::Minutes10To60 => "10〜60分".to_string(),
            Self::Over60Minutes => "60分以上".to_string(),
            Self::Range {
                min: Some(min),
                max: Some(max),
            } => format!("{min}〜{max}分未満"),
            Self::Range {
                min: Some(min),
                max: None,
            } => format!("{min}分以上"),
            Self::Range {
                min: None,
                max: Some(max),
            } => format!("{max}分未満"),
            Self::Range {
                min: None,
                max: None,
            } => "範囲指定".to_string(),
        }
    }

    pub fn is_effective(self) -> bool {
        !matches!(
            self,
            Self::Range {
                min: None,
                max: None
            }
        )
    }

    pub fn range_seconds(self) -> (u64, Option<u64>) {
        match self.sanitized() {
            Self::Under1Minute => (0, Some(60)),
            Self::Minutes1To10 => (60, Some(600)),
            Self::Minutes10To60 => (600, Some(3600)),
            Self::Over60Minutes => (3600, None),
            Self::Range { min, max } => (
                min.map_or(0, |minutes| u64::from(minutes) * 60),
                max.map(|minutes| u64::from(minutes) * 60),
            ),
        }
    }

    /// 判定は表示用の秒のまま行い、並べ替え用ミリ秒への丸めを持ち込まない。
    pub fn matches_seconds(self, seconds: f64) -> bool {
        let (min, max) = self.range_seconds();
        seconds.is_finite() && seconds >= min as f64 && max.is_none_or(|max| seconds < max as f64)
    }

    pub fn sanitized(self) -> Self {
        match self {
            Self::Range { mut min, mut max } => {
                if min.zip(max).is_some_and(|(min, max)| min > max) {
                    std::mem::swap(&mut min, &mut max);
                }
                Self::Range { min, max }
            }
            preset => preset,
        }
    }
}

/// 本と画像フォルダのページ数条件。下限・上限ともに含む。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacetPageCountPreset {
    Upto10,
    Pages11To20,
    Pages21To50,
    Pages51To100,
    Pages101To200,
    Over200,
    Range { min: Option<u32>, max: Option<u32> },
}

impl FacetPageCountPreset {
    pub fn all() -> &'static [Self] {
        &[
            Self::Upto10,
            Self::Pages11To20,
            Self::Pages21To50,
            Self::Pages51To100,
            Self::Pages101To200,
            Self::Over200,
        ]
    }

    pub fn label(self) -> String {
        let preset = self.sanitized();
        let (min, max) = preset.range_pages();
        match preset {
            Self::Upto10 => format!("〜{}ページ", max.unwrap()),
            Self::Range {
                min: None,
                max: None,
            } => "範囲指定".to_string(),
            Self::Range {
                min: None,
                max: Some(max),
            } => format!("{max}ページ以下"),
            _ => match max {
                Some(max) => format!("{min}〜{max}ページ"),
                None => format!("{min}ページ以上"),
            },
        }
    }

    pub fn is_effective(self) -> bool {
        !matches!(
            self.sanitized(),
            Self::Range {
                min: None,
                max: None
            }
        )
    }

    pub fn range_pages(self) -> (u32, Option<u32>) {
        match self.sanitized() {
            Self::Upto10 => (1, Some(10)),
            Self::Pages11To20 => (11, Some(20)),
            Self::Pages21To50 => (21, Some(50)),
            Self::Pages51To100 => (51, Some(100)),
            Self::Pages101To200 => (101, Some(200)),
            Self::Over200 => (201, None),
            Self::Range { min, max } => (min.unwrap_or(1), max),
        }
    }

    pub fn matches_pages(self, pages: u32) -> bool {
        let (min, max) = self.range_pages();
        pages > 0 && pages >= min && max.is_none_or(|max| pages <= max)
    }

    pub fn sanitized(self) -> Self {
        match self {
            Self::Range { min, max } => {
                let mut min = min.filter(|value| *value > 0);
                let mut max = max.filter(|value| *value > 0);
                if min.zip(max).is_some_and(|(min, max)| min > max) {
                    std::mem::swap(&mut min, &mut max);
                }
                Self::Range { min, max }
            }
            preset => preset,
        }
    }
}

#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
pub enum FacetEditFlag {
    Adjustment,
    /// 旧開発版の「AI補正あり」。読み込み互換のため残すが、UI には出さない。
    AiAdjustment,
    LocalAdjustment,
    Mask,
    Conceal,
    Annotation,
    Rotation,
    Tagged,
    Untagged,
    Rated,
    Unrated,
    Bookmarked,
    Unbookmarked,
}

impl FacetEditFlag {
    pub fn label(self) -> &'static str {
        match self {
            Self::Adjustment => "補",
            Self::AiAdjustment => "AI",
            Self::LocalAdjustment => "レ",
            Self::Mask => "消",
            Self::Conceal => "隠",
            Self::Annotation => "文",
            Self::Rotation => "回",
            Self::Tagged => "タグあり",
            Self::Untagged => "タグなし",
            Self::Rated => "★あり",
            Self::Unrated => "★なし",
            Self::Bookmarked => "ブックマークあり",
            Self::Unbookmarked => "ブックマークなし",
        }
    }

    pub fn menu_label(self) -> &'static str {
        match self {
            Self::Adjustment => "補（補正）",
            Self::AiAdjustment => "AI補正あり",
            Self::LocalAdjustment => "レ（補正レイヤー）",
            Self::Mask => "消（消しゴムマスク）",
            Self::Conceal => "隠（隠蔽加工）",
            Self::Annotation => "文（テキスト注釈）",
            Self::Rotation => "回（回転）",
            Self::Tagged => "タグあり",
            Self::Untagged => "タグなし",
            Self::Rated => "★あり",
            Self::Unrated => "★なし",
            Self::Bookmarked => "ブックマークあり",
            Self::Unbookmarked => "ブックマークなし",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Adjustment,
            Self::LocalAdjustment,
            Self::Mask,
            Self::Conceal,
            Self::Annotation,
            Self::Rotation,
            Self::Tagged,
            Self::Untagged,
            Self::Rated,
            Self::Unrated,
            Self::Bookmarked,
            Self::Unbookmarked,
        ]
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct FacetFilter {
    /// 開いている一覧にだけ紐づく一時的なファイル名絞り込み。次回起動時に
    /// 「なぜか一覧が空」の状態を作らないよう、設定には永続化しない。
    #[serde(skip_serializing, skip_deserializing)]
    pub name_query: String,
    #[serde(default)]
    pub kinds: std::collections::BTreeSet<FacetItemKind>,
    #[serde(default)]
    pub exts: std::collections::BTreeSet<String>,
    #[serde(default, skip_serializing, skip_deserializing)]
    pub place_keys: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub ai_models: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub ai_tools: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub tags: std::collections::BTreeSet<String>,
    /// AI のタグでの絞り込み。表示名ではなくモデルの英語の語を保存する。
    #[serde(default)]
    pub auto_tags: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub tag_mode: FacetTagMode,
    #[serde(default)]
    pub include_untagged: bool,
    #[serde(default)]
    pub date_preset: Option<FacetDatePreset>,
    /// v2.5.0 が知らない日付候補の保存用キャリア。旧版が読む `date_preset` には
    /// Last7Days / Last30Days / Last365Days だけを書き、追加候補は旧版が無視するこの
    /// フィールドへ退避する。実行時の正は常に `date_preset`。
    #[serde(default)]
    pub date_extended_stash: Option<FacetDatePreset>,
    #[serde(default)]
    pub size_preset: Option<FacetSizePreset>,
    /// 旧版が知らないサイズの範囲指定を退避する保存用キャリア。旧版が読む
    /// size_preset には従来の 4 variant だけを書き、実行時の正は常に size_preset。
    #[serde(default)]
    pub size_extended_stash: Option<FacetSizePreset>,
    #[serde(default)]
    pub duration_preset: Option<FacetDurationPreset>,
    #[serde(default)]
    pub page_count_preset: Option<FacetPageCountPreset>,
    #[serde(default)]
    pub edits: std::collections::BTreeSet<FacetEditFlag>,
    #[serde(default, alias = "ai_adjustment_include_descendants")]
    pub edit_include_descendants: bool,
    /// `kinds` の `Audio` メンバーシップの保存用キャリア (v2.2.0 ダウングレード互換)。
    /// v2.2.0 の `FacetItemKind` には `Audio` も `#[serde(other)]` 受け皿も無く、kinds に
    /// `"Audio"` を書いた settings.db を v2.2.0 が読むと deserialize 失敗 → Corrupted 隔離
    /// (bak 世代へ巻き戻り) になる。そこで保存時は `stash_kind_audio_for_persist` で kinds
    /// から Audio を外してこの bool へ退避し、読み込み後に `restore_kind_audio_after_load`
    /// (`Settings::sanitize` 経由) で kinds へ戻す。v2.2.0 は未知フィールドを無視するので、
    /// この形ならダウングレードしても設定 DB は壊れない。実行時の正は常に `kinds` 側で、
    /// この bool は永続化の瞬間にだけ意味を持つ。
    #[serde(default)]
    pub kind_audio_stash: bool,
    /// v2.6.0 の `FacetEditFlag` に無いブックマーク条件を未知フィールドへ退避する。
    #[serde(default)]
    pub bookmarked_stash: bool,
    #[serde(default)]
    pub unbookmarked_stash: bool,
}

impl FacetFilter {
    /// 永続化直前に呼ぶ: `kinds` から `Audio` を外して `kind_audio_stash` へ退避する。
    /// live な Settings には適用せず、保存用クローンに対して使う (`SettingsDb::save_full`)。
    /// 理由は `kind_audio_stash` フィールドのコメント参照 (v2.2.0 ダウングレード互換)。
    pub fn stash_kind_audio_for_persist(&mut self) {
        self.kind_audio_stash = self.kinds.remove(&FacetItemKind::Audio);
    }

    /// 読み込み直後に呼ぶ (`Settings::sanitize`): 退避キャリアから `Audio` を `kinds` へ
    /// 戻し、実行時状態を「正は kinds」の形に正規化する。
    pub fn restore_kind_audio_after_load(&mut self) {
        if std::mem::take(&mut self.kind_audio_stash) {
            self.kinds.insert(FacetItemKind::Audio);
        }
    }

    /// v2.5.0 が deserialize できる既存候補以外を、未知フィールド側へ退避して保存する。
    pub fn stash_extended_date_for_persist(&mut self) {
        if self.date_preset.is_some_and(|preset| {
            !matches!(
                preset,
                FacetDatePreset::Last7Days
                    | FacetDatePreset::Last30Days
                    | FacetDatePreset::Last365Days
            )
        }) {
            self.date_extended_stash = self.date_preset.take();
        } else {
            self.date_extended_stash = None;
        }
    }

    pub fn restore_extended_date_after_load(&mut self) {
        if let Some(preset) = self.date_extended_stash.take() {
            self.date_preset = Some(preset);
        }
    }

    /// Range を知らない旧版が設定全体を破損扱いしないよう、未知フィールドへ退避する。
    /// live な Settings には適用せず、保存用クローンに対してだけ使う。
    pub fn stash_extended_size_for_persist(&mut self) {
        if matches!(self.size_preset, Some(FacetSizePreset::Range { .. })) {
            self.size_extended_stash = self.size_preset.take();
        } else {
            self.size_extended_stash = None;
        }
    }

    pub fn restore_extended_size_after_load(&mut self) {
        if let Some(preset) = self.size_extended_stash.take() {
            self.size_preset = Some(preset);
        }
    }

    pub fn stash_bookmark_states_for_persist(&mut self) {
        self.bookmarked_stash = self.edits.remove(&FacetEditFlag::Bookmarked);
        self.unbookmarked_stash = self.edits.remove(&FacetEditFlag::Unbookmarked);
    }

    pub fn restore_bookmark_states_after_load(&mut self) {
        if std::mem::take(&mut self.bookmarked_stash) {
            self.edits.insert(FacetEditFlag::Bookmarked);
        }
        if std::mem::take(&mut self.unbookmarked_stash) {
            self.edits.insert(FacetEditFlag::Unbookmarked);
        }
    }

    pub fn is_active(&self) -> bool {
        !self.name_query.is_empty()
            || !self.kinds.is_empty()
            || !self.exts.is_empty()
            || !self.place_keys.is_empty()
            || !self.ai_models.is_empty()
            || !self.ai_tools.is_empty()
            || !self.tags.is_empty()
            || !self.auto_tags.is_empty()
            || self.include_untagged
            || self.date_preset.is_some()
            || self.size_preset.is_some_and(FacetSizePreset::is_effective)
            || self
                .duration_preset
                .is_some_and(FacetDurationPreset::is_effective)
            || self
                .page_count_preset
                .is_some_and(FacetPageCountPreset::is_effective)
            || !self.edits.is_empty()
    }

    pub fn uses_tag_state(&self) -> bool {
        !self.tags.is_empty()
            || self.include_untagged
            || self.edits.contains(&FacetEditFlag::Tagged)
            || self.edits.contains(&FacetEditFlag::Untagged)
    }

    pub fn uses_bookmark_state(&self) -> bool {
        self.edits.contains(&FacetEditFlag::Bookmarked)
            || self.edits.contains(&FacetEditFlag::Unbookmarked)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn has_rollup_edit_filter(&self) -> bool {
        self.edits.iter().any(|flag| flag.rolls_up_to_containers())
    }
}

impl FacetEditFlag {
    pub fn rolls_up_to_containers(self) -> bool {
        matches!(
            self,
            Self::Adjustment
                | Self::AiAdjustment
                | Self::LocalAdjustment
                | Self::Mask
                | Self::Conceal
                | Self::Annotation
                | Self::Rotation
        )
    }
}

// -----------------------------------------------------------------------
// ツールバーセクションの表示形式
// -----------------------------------------------------------------------

/// ツールバーの各セクションの表示形式。
///
/// `Buttons` (展開): 横並びの `selectable_label` 群。すべての選択肢が常時見える。
/// `Collapsible` (折りたたみ): 展開と同じ横並びだが ▶/▽ で畳める
/// (お気に入り/タグ/本棚/コレクション)。
/// `Dropdown` (プルダウン): `ComboBox` + アクションボタン。選択肢を一覧してスペース節約。
/// `Unknown`: 将来バージョンの未知の値を旧バイナリが読んだ場合の安全弁 (= 展開扱い)。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum ToolbarSectionDisplay {
    #[default]
    Buttons,
    Collapsible,
    Dropdown,
    /// 未知の variant (ダウングレード耐性)。描画では展開 (Buttons) 扱いにする。
    #[serde(other)]
    Unknown,
}

impl ToolbarSectionDisplay {
    /// 列 / 比率 / ソート用 (展開 / プルダウンの 2 択。`Collapsible` は付けない)。
    pub fn all() -> &'static [Self] {
        &[Self::Buttons, Self::Dropdown]
    }
    /// お気に入り / タグ用 (展開 / 折りたたみ / プルダウンの 3 択)。
    pub fn all_with_collapsible() -> &'static [Self] {
        &[Self::Buttons, Self::Collapsible, Self::Dropdown]
    }
    /// 本棚用 (展開 / 折りたたみの 2 択)。本棚はコンボ(全本)が常時あり、ピンは常にボタンで
    /// 出すので、プルダウンは設けない (展開と区別が付かないため)。
    pub fn all_collapsible_only() -> &'static [Self] {
        &[Self::Buttons, Self::Collapsible]
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Buttons | Self::Unknown => "展開",
            Self::Collapsible => "折りたたみ",
            Self::Dropdown => "プルダウン",
        }
    }
}

// -----------------------------------------------------------------------
// ToolbarSectionId (v2.0.0)
// -----------------------------------------------------------------------

/// ツールバーのセクション識別子。
///
/// セクション描画をハードコード順から `toolbar_section_order` によるデータ駆動ループへ
/// 移すための列挙 (v2.0.0 Phase 1)。並べ替え (ドラッグ) と表示/非表示カスタマイズの土台。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolbarSectionId {
    FolderTree,
    EffeTune,
    Bookshelf,
    Collections,
    Cols,
    Aspect,
    Sort,
    Rating,
    Drives,
    Favorites,
    SmartFolders,
    Tags,
    Folder,
    SearchContainer,
    SearchLocal,
    SearchMetadata,
    SearchEverything,
    /// 未知のセクション (将来バージョンが書いた変種を旧バイナリが読んだ場合)。
    /// `#[serde(other)]` でデシリアライズをエラーにせずここへ落とし、
    /// `ordered_with_fallback` が描画前に除外する (ダウングレード時の settings 全損を防ぐ)。
    #[serde(other)]
    Unknown,
}

impl ToolbarSectionId {
    /// 配布形態で提供されるセクション。実行時のファイル欠落では表示を隠さない。
    pub fn available_in_build(self) -> bool {
        match self {
            Self::Unknown => false,
            _ => true,
        }
    }

    /// 保存順は保持したまま、現在の配布形態の描画対象だけを取り出す。
    /// 非対応セクションの改行・セパレータ・ドラッグ領域も生成しない。
    pub fn render_order(saved: &[Self]) -> Vec<Self> {
        Self::ordered_with_fallback(saved)
            .into_iter()
            .filter(|id| id.available_in_build())
            .collect()
    }

    /// 既定の並び順 (= v1.x までのハードコード順)。これを崩すと既存ユーザーの
    /// 見た目が変わるので、`toolbar_section_order` 未設定時は必ずこの順を使う。
    pub fn default_order() -> &'static [Self] {
        &[
            Self::FolderTree,
            Self::EffeTune,
            Self::Bookshelf,
            Self::Collections,
            Self::Cols,
            Self::Aspect,
            Self::Sort,
            Self::Rating,
            Self::Drives,
            Self::Favorites,
            Self::SmartFolders,
            Self::Tags,
            Self::Folder,
            Self::SearchContainer,
            Self::SearchLocal,
            Self::SearchMetadata,
            Self::SearchEverything,
        ]
    }

    /// 保存済み順序に、未登録のセクションを補完して返す。
    ///
    /// 詳細列の `details_ordered_columns` と同じ「保存順に無い新項目は末尾追加」方式。
    /// 空 Vec は既定順そのまま。重複は最初の 1 つだけ採用 (破損データ耐性)。
    /// Drives だけは末尾ではなく Favorites の直前へ追加する (保存順に Favorites が無ければ、
    /// 既定順で補った Favorites の直前)。その他の新セクションは従来どおり末尾追加する。
    pub fn ordered_with_fallback(saved: &[Self]) -> Vec<Self> {
        if saved.is_empty() {
            return Self::default_order().to_vec();
        }
        let mut out: Vec<Self> = Vec::with_capacity(Self::default_order().len());
        for &id in saved {
            // 未知セクションは描画対象にしない (forward-compat: 将来変種を読み飛ばす)。
            if id == Self::Unknown {
                continue;
            }
            if !out.contains(&id) {
                out.push(id);
            }
        }
        let missing_drives = !out.contains(&Self::Drives);
        for &id in Self::default_order() {
            if id == Self::Drives {
                continue;
            }
            if !out.contains(&id) {
                out.push(id);
            }
        }
        if missing_drives {
            // 補完後は Favorites が必ずある (既定順に含まれる)。保存順に Favorites が無い
            // 壊れた / 部分的な保存順でも、補った Favorites の直前に置き、既定順の補完と揃える。
            let favorites = out
                .iter()
                .position(|id| *id == Self::Favorites)
                .unwrap_or(out.len());
            out.insert(favorites, Self::Drives);
        }
        out
    }
}

// -----------------------------------------------------------------------
// ToolbarFacetFilterItem (スマートフィルタバーに出すボタン)
// -----------------------------------------------------------------------

/// ツールバー下のスマートフィルタバーに表示するボタン。
///
/// `toolbar_facet_filter_items` は空 Vec を「ボタンを全部隠す」として扱うため、
/// ここでは `ToolbarSectionId::ordered_with_fallback` のような空時 fallback は行わない。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolbarFacetFilterItem {
    Kind,
    Ext,
    Place,
    AiModel,
    AiTool,
    Rating,
    /// 任意表示。保存済みの区分絞り込みがある間は UI で強制表示する。
    ContentCategory,
    Tags,
    Date,
    Size,
    Duration,
    PageCount,
    Edit,
    Color,
    NameFilter,
    /// 全体の永続種類設定を開く任意登録ボタン。
    FileTypeVisibility,
    /// 未知のボタン (将来バージョンが書いた変種を旧バイナリが読んだ場合)。
    #[serde(other)]
    Unknown,
}

impl ToolbarFacetFilterItem {
    pub fn all() -> &'static [Self] {
        &[
            Self::Kind,
            Self::Ext,
            Self::Place,
            Self::AiModel,
            Self::AiTool,
            Self::Rating,
            Self::ContentCategory,
            Self::Tags,
            Self::Date,
            Self::Size,
            Self::Duration,
            Self::PageCount,
            Self::Edit,
            Self::Color,
            Self::NameFilter,
            Self::FileTypeVisibility,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Kind => "種類",
            Self::Ext => "拡張子",
            Self::Place => "場所",
            Self::AiModel => "AIモデル",
            Self::AiTool => "生成ツール",
            Self::Rating => "★",
            Self::ContentCategory => "内容の区分",
            Self::Tags => "タグ",
            Self::Date => "日付",
            Self::Size => "サイズ",
            Self::Duration => "長さ",
            Self::PageCount => "ページ数",
            Self::Edit => "状態",
            Self::Color => "画像色",
            Self::NameFilter => "ファイル名",
            Self::FileTypeVisibility => "表示するファイル種類",
            Self::Unknown => "不明",
        }
    }

    pub fn visible_order(saved: &[Self]) -> Vec<Self> {
        let mut out = Vec::with_capacity(saved.len());
        for &item in saved {
            if item == Self::Unknown || !Self::all().contains(&item) {
                continue;
            }
            if !out.contains(&item) {
                out.push(item);
            }
        }
        out
    }

    pub fn sort_like_default(items: &mut [Self]) {
        items.sort_by_key(|item| {
            Self::all()
                .iter()
                .position(|candidate| candidate == item)
                .unwrap_or(usize::MAX)
        });
    }
}

pub const FACET_NAME_FILTER_WIDTH_SMALL: f32 = 90.0;
pub const FACET_NAME_FILTER_WIDTH_MEDIUM: f32 = 140.0;
pub const FACET_NAME_FILTER_WIDTH_LARGE: f32 = 200.0;
/// The stash field predates neither the item nor an explicit visibility bit. Reserve the maximum
/// index to distinguish “hidden by the user” from a legacy settings file where the field is absent.
const TOOLBAR_NAME_FILTER_HIDDEN_STASH: usize = usize::MAX;

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FacetNameFilterWidth {
    Small,
    #[default]
    Medium,
    Large,
    #[serde(other)]
    Unknown,
}

impl FacetNameFilterWidth {
    pub fn all() -> &'static [Self] {
        &[Self::Small, Self::Medium, Self::Large]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "小",
            Self::Medium => "中",
            Self::Large => "大",
            Self::Unknown => "中",
        }
    }

    pub fn width(self) -> f32 {
        match self.normalized() {
            Self::Small => FACET_NAME_FILTER_WIDTH_SMALL,
            Self::Medium => FACET_NAME_FILTER_WIDTH_MEDIUM,
            Self::Large => FACET_NAME_FILTER_WIDTH_LARGE,
            Self::Unknown => unreachable!("normalized facet name filter width"),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::Medium,
            value => value,
        }
    }
}

// -----------------------------------------------------------------------
// FolderThumbLayout
// -----------------------------------------------------------------------

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum FolderThumbLayout {
    #[default]
    Single,
    Grid4,
}

impl FolderThumbLayout {
    pub fn label(self) -> &'static str {
        match self {
            Self::Single => "1 枚",
            Self::Grid4 => "最大 4 枚",
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Single, Self::Grid4]
    }
}

// -----------------------------------------------------------------------
// SortOrder
// -----------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortOrder {
    #[default]
    FileName, // ファイル名順（辞書順）
    FileNameDesc,  // ファイル名順（降順）
    Numeric,       // 番号順（自然順: 1, 2, 9, 10, 11）
    NumericDesc,   // 番号順（自然順、降順）
    DateAsc,       // 日付順（昇順）
    DateDesc,      // 日付順（降順）
    SizeAsc,       // サイズ順（昇順、不明は末尾）
    SizeDesc,      // サイズ順（降順、不明は末尾）
    DurationAsc,   // 動画・音声の長さ順（昇順、不明は末尾）
    DurationDesc,  // 動画・音声の長さ順（降順、不明は末尾）
    PageCountAsc,  // 本のページ数順（昇順、不明は末尾）
    PageCountDesc, // 本のページ数順（降順、不明は末尾）
    RatingAsc,     // 評価順（低い順）
    RatingDesc,    // 評価順（高い順）
}

/// worker で後から取得する一覧の並べ替えキー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LazyMetric {
    Duration,
    PageCount,
}

/// 一覧の snapshot に採用した本のページ数。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ListingPageCount {
    Known(u32),
    Unavailable,
    #[default]
    Missing,
}

/// 一覧の snapshot に採用した動画・音声の長さ。表示値自体は丸めない。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ListingDuration {
    Known(u64),
    Unavailable,
    #[default]
    Missing,
}

impl ListingDuration {
    pub(crate) fn from_seconds(seconds: Option<f64>) -> Self {
        match seconds {
            Some(seconds) if seconds.is_finite() && seconds >= 0.0 => {
                Self::Known((seconds * 1000.0).round() as u64)
            }
            _ => Self::Unavailable,
        }
    }
}

/// 一覧の並び替えだけが使うmetadata snapshot。
///
/// 表示・cache鮮度用の `(mtime, file_size)` は歴史的に0を取得失敗にも使うため、
/// size availabilityをそこから推測しない。producerがmetadata成功時だけSomeを入れる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ListingSortMetadata {
    pub(crate) mtime: i64,
    pub(crate) file_size: Option<i64>,
    pub(crate) duration: ListingDuration,
    pub(crate) page_count: ListingPageCount,
}

impl ListingSortMetadata {
    pub(crate) const fn new(mtime: i64, file_size: Option<i64>) -> Self {
        Self {
            mtime,
            file_size,
            duration: ListingDuration::Missing,
            page_count: ListingPageCount::Missing,
        }
    }
}

impl SortOrder {
    pub fn label(self) -> &'static str {
        match self {
            Self::FileName => "名前（昇順）",
            Self::FileNameDesc => "名前（降順）",
            Self::Numeric => "番号（昇順）",
            Self::NumericDesc => "番号（降順）",
            Self::DateAsc => "日付（古い順）",
            Self::DateDesc => "日付（新しい順）",
            Self::SizeAsc => "サイズ順（小さい順）",
            Self::SizeDesc => "サイズ順（大きい順）",
            Self::DurationAsc => "長さ（短い順）",
            Self::DurationDesc => "長さ（長い順）",
            Self::PageCountAsc => "ページ数（少ない順）",
            Self::PageCountDesc => "ページ数（多い順）",
            Self::RatingAsc => "評価（低い順）",
            Self::RatingDesc => "評価（高い順）",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::FileName => "名前↑",
            Self::FileNameDesc => "名前↓",
            Self::Numeric => "番号↑",
            Self::NumericDesc => "番号↓",
            Self::DateAsc => "日付↑",
            Self::DateDesc => "日付↓",
            Self::SizeAsc => "サイズ↑",
            Self::SizeDesc => "サイズ↓",
            Self::DurationAsc => "長さ↑",
            Self::DurationDesc => "長さ↓",
            Self::PageCountAsc => "ページ↑",
            Self::PageCountDesc => "ページ↓",
            Self::RatingAsc => "評価↑",
            Self::RatingDesc => "評価↓",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::FileName => "Windows に近い名前の昇順で並び替えます",
            Self::FileNameDesc => "Windows に近い名前の降順で並び替えます",
            Self::Numeric => "記号・空白などの区切りを無視して連番を昇順で比較し、並び替えます",
            Self::NumericDesc => "記号・空白などの区切りを無視して連番を降順で比較し、並び替えます",
            Self::DateAsc => "更新日時が古いものから並び替えます",
            Self::DateDesc => "更新日時が新しいものから並び替えます",
            Self::SizeAsc => "ファイルサイズが小さいものから並び替えます（不明は末尾）",
            Self::SizeDesc => "ファイルサイズが大きいものから並び替えます（不明は末尾）",
            Self::DurationAsc => {
                "動画・音声の長さが短い順。長さが分からないものは末尾。読み込み後に更新すると並べ直します"
            }
            Self::DurationDesc => {
                "動画・音声の長さが長い順。長さが分からないものは末尾。読み込み後に更新すると並べ直します"
            }
            Self::PageCountAsc => {
                "本のページ数が少ない順。ページ数が分からないものは末尾。読み込み後に更新すると並べ直します"
            }
            Self::PageCountDesc => {
                "本のページ数が多い順。ページ数が分からないものは末尾。読み込み後に更新すると並べ直します"
            }
            Self::RatingAsc => {
                "評価の低い順。未評価は既定で★2と★3の間、設定で★1より下にもできます。評価を変えても、更新するまで並びは変わりません"
            }
            Self::RatingDesc => {
                "評価の高い順。未評価は既定で★3と★2の間、設定で★1より下にもできます。評価を変えても、更新するまで並びは変わりません"
            }
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::FileName,
            Self::FileNameDesc,
            Self::Numeric,
            Self::NumericDesc,
            Self::DateAsc,
            Self::DateDesc,
            Self::SizeAsc,
            Self::SizeDesc,
            Self::DurationAsc,
            Self::DurationDesc,
            Self::PageCountAsc,
            Self::PageCountDesc,
            Self::RatingAsc,
            Self::RatingDesc,
        ]
    }

    pub fn collection_options() -> &'static [Self] {
        &[
            Self::FileName,
            Self::FileNameDesc,
            Self::Numeric,
            Self::NumericDesc,
            Self::DateAsc,
            Self::DateDesc,
            Self::SizeAsc,
            Self::SizeDesc,
        ]
    }

    pub const fn is_rating(self) -> bool {
        matches!(self, Self::RatingAsc | Self::RatingDesc)
    }

    pub const fn is_duration(self) -> bool {
        matches!(self, Self::DurationAsc | Self::DurationDesc)
    }

    pub(crate) const fn lazy_metric(self) -> Option<LazyMetric> {
        match self {
            Self::DurationAsc | Self::DurationDesc => Some(LazyMetric::Duration),
            Self::PageCountAsc | Self::PageCountDesc => Some(LazyMetric::PageCount),
            _ => None,
        }
    }

    /// フォルダ代表サムネイルの探索に使える既存4候補。
    /// 一覧のサイズ順を代表画像選択へ波及させない。
    pub fn folder_thumb_options() -> &'static [Self] {
        &[Self::FileName, Self::Numeric, Self::DateAsc, Self::DateDesc]
    }

    pub(crate) fn sanitized_for_folder_thumb(self) -> Self {
        if Self::folder_thumb_options().contains(&self) {
            self
        } else {
            Self::FileName
        }
    }

    pub(crate) const fn is_size(self) -> bool {
        matches!(self, Self::SizeAsc | Self::SizeDesc)
    }

    /// 2 つのメディア項目をこのソート順で比較する。
    /// `name_a`/`name_b` はファイル名（拡張子付き）、`mtime_a`/`mtime_b` は更新日時。
    ///
    /// 本番の一覧ソートでは、ファイル名ごとに 1 回だけ `SortNameKey` を作って
    /// [`Self::compare_name_keys`] を使う。この関数は既存テスト・小規模呼び出し向けの
    /// 互換 wrapper。
    ///
    /// 日付ソートで mtime が等しい場合、および番号順で natural key が等しい場合は
    /// ファイル名昇順で tiebreak する。
    /// - `mtime_secs` は秒精度なので、同一秒に作成・更新されたファイル群が
    ///   `read_dir` 順 (FS 依存で不安定) に並ぶのを防ぐ。
    /// - 番号順の natural key は記号・空白を除去するため `foo-bar1` / `foobar1` /
    ///   `foo bar1` のように記号差だけが違うファイルが同値になる。tiebreak が無いと
    ///   このグループ内で `read_dir` 列挙順がそのまま残り、表示が不安定になる。
    pub fn compare<K: Ord>(
        self,
        name_a: &str,
        mtime_a: i64,
        name_b: &str,
        mtime_b: i64,
        _natural_key: impl Fn(&str) -> K,
    ) -> std::cmp::Ordering {
        let key_a = self.name_key(name_a);
        let key_b = self.name_key(name_b);
        self.compare_name_keys(&key_a, mtime_a, &key_b, mtime_b)
    }

    pub fn name_key(self, name: &str) -> crate::filename_sort::SortNameKey {
        match self {
            Self::Numeric | Self::NumericDesc => {
                crate::filename_sort::SortNameKey::with_natural(name)
            }
            _ => crate::filename_sort::SortNameKey::file_name(name),
        }
    }

    /// 事前に作った名前ソートキーで比較する。
    ///
    /// フォルダロードや詳細表示では各ファイル名につき 1 回だけ `SortNameKey` を作り、
    /// ソート中はこの関数でキー同士を比較する。
    pub fn compare_name_keys(
        self,
        name_a: &crate::filename_sort::SortNameKey,
        mtime_a: i64,
        name_b: &crate::filename_sort::SortNameKey,
        mtime_b: i64,
    ) -> std::cmp::Ordering {
        match self {
            Self::FileName => name_a.compare_file_name(name_b),
            Self::FileNameDesc => name_b.compare_file_name(name_a),
            Self::Numeric => name_a.compare_natural(name_b),
            Self::NumericDesc => name_b
                .compare_natural_primary(name_a)
                .then_with(|| name_a.compare_file_name(name_b)),
            Self::DateAsc => mtime_a
                .cmp(&mtime_b)
                .then_with(|| name_a.compare_file_name(name_b)),
            Self::DateDesc => mtime_b
                .cmp(&mtime_a)
                .then_with(|| name_a.compare_file_name(name_b)),
            Self::SizeAsc | Self::SizeDesc => {
                debug_assert!(
                    false,
                    "size list sort requires compare_listing_keys and typed availability"
                );
                name_a.compare_file_name(name_b)
            }
            Self::RatingAsc | Self::RatingDesc => {
                debug_assert!(false, "rating list sort requires complete rating facts");
                name_a.compare_file_name(name_b)
            }
            Self::DurationAsc | Self::DurationDesc | Self::PageCountAsc | Self::PageCountDesc => {
                debug_assert!(false, "lazy metric list sort requires compare_listing_keys");
                name_a.compare_file_name(name_b)
            }
        }
    }

    /// 事前に作った名前keyとtyped metadataで一覧項目を比較する。
    pub(crate) fn compare_listing_keys(
        self,
        name_a: &crate::filename_sort::SortNameKey,
        meta_a: ListingSortMetadata,
        name_b: &crate::filename_sort::SortNameKey,
        meta_b: ListingSortMetadata,
    ) -> std::cmp::Ordering {
        use std::cmp::Ordering;

        let name_tie = || name_a.compare_file_name(name_b);
        match self {
            Self::FileName => name_tie(),
            Self::FileNameDesc => name_b.compare_file_name(name_a),
            Self::Numeric => name_a.compare_natural(name_b).then_with(name_tie),
            Self::NumericDesc => name_b.compare_natural_primary(name_a).then_with(name_tie),
            Self::DateAsc => meta_a.mtime.cmp(&meta_b.mtime).then_with(name_tie),
            Self::DateDesc => meta_b.mtime.cmp(&meta_a.mtime).then_with(name_tie),
            Self::SizeAsc | Self::SizeDesc => {
                let size_order = match (meta_a.file_size, meta_b.file_size) {
                    (Some(a), Some(b)) if self == Self::SizeAsc => a.cmp(&b),
                    (Some(a), Some(b)) => b.cmp(&a),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                };
                size_order.then_with(name_tie)
            }
            Self::DurationAsc | Self::DurationDesc => {
                let duration_order = match (meta_a.duration, meta_b.duration) {
                    (ListingDuration::Known(a), ListingDuration::Known(b))
                        if self == Self::DurationAsc =>
                    {
                        a.cmp(&b)
                    }
                    (ListingDuration::Known(a), ListingDuration::Known(b)) => b.cmp(&a),
                    (ListingDuration::Known(_), _) => Ordering::Less,
                    (_, ListingDuration::Known(_)) => Ordering::Greater,
                    _ => Ordering::Equal,
                };
                duration_order.then_with(name_tie)
            }
            Self::PageCountAsc | Self::PageCountDesc => {
                let page_count_order = match (meta_a.page_count, meta_b.page_count) {
                    (ListingPageCount::Known(a), ListingPageCount::Known(b))
                        if self == Self::PageCountAsc =>
                    {
                        a.cmp(&b)
                    }
                    (ListingPageCount::Known(a), ListingPageCount::Known(b)) => b.cmp(&a),
                    (ListingPageCount::Known(_), _) => Ordering::Less,
                    (_, ListingPageCount::Known(_)) => Ordering::Greater,
                    _ => Ordering::Equal,
                };
                page_count_order.then_with(name_tie)
            }
            Self::RatingAsc | Self::RatingDesc => {
                debug_assert!(false, "rating list sort requires complete rating facts");
                name_tie()
            }
        }
    }
}

// -----------------------------------------------------------------------
// FolderTreeSortOrder
// -----------------------------------------------------------------------

/// 左フォルダツリーと Ctrl+上下のフォルダ巡回だけに使う並び順。
///
/// 一覧の [`SortOrder`] から独立させ、一覧用の表示状態やお気に入り別表示状態を
/// 切り替えてもフォルダツリーの順序が変わらないようにする。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum FolderTreeSortOrder {
    #[default]
    NameAsc,
    NameDesc,
    NumericAsc,
    NumericDesc,
    DateAsc,
    DateDesc,
}

impl FolderTreeSortOrder {
    pub const ALL: [Self; 6] = [
        Self::NameAsc,
        Self::NameDesc,
        Self::NumericAsc,
        Self::NumericDesc,
        Self::DateAsc,
        Self::DateDesc,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NameAsc => "名前（昇順）",
            Self::NameDesc => "名前（降順）",
            Self::NumericAsc => "番号（昇順）",
            Self::NumericDesc => "番号（降順）",
            Self::DateAsc => "日付（古い順）",
            Self::DateDesc => "日付（新しい順）",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::NameAsc => "名前↑",
            Self::NameDesc => "名前↓",
            Self::NumericAsc => "番号↑",
            Self::NumericDesc => "番号↓",
            Self::DateAsc => "日付↑",
            Self::DateDesc => "日付↓",
        }
    }

    pub fn uses_mtime(self) -> bool {
        matches!(self, Self::DateAsc | Self::DateDesc)
    }

    pub fn name_key(self, name: &str) -> crate::filename_sort::SortNameKey {
        match self {
            Self::NumericAsc | Self::NumericDesc => {
                crate::filename_sort::SortNameKey::with_natural(name)
            }
            _ => crate::filename_sort::SortNameKey::file_name(name),
        }
    }

    pub fn compare_name_keys(
        self,
        name_a: &crate::filename_sort::SortNameKey,
        mtime_a: i64,
        name_b: &crate::filename_sort::SortNameKey,
        mtime_b: i64,
    ) -> std::cmp::Ordering {
        match self {
            Self::NameAsc => name_a.compare_file_name(name_b),
            Self::NameDesc => name_b.compare_file_name(name_a),
            Self::NumericAsc => name_a.compare_natural(name_b),
            Self::NumericDesc => name_b.compare_natural(name_a),
            Self::DateAsc => mtime_a
                .cmp(&mtime_b)
                .then_with(|| name_a.compare_file_name(name_b)),
            Self::DateDesc => mtime_b
                .cmp(&mtime_a)
                .then_with(|| name_a.compare_file_name(name_b)),
        }
    }
}

// -----------------------------------------------------------------------
// SubfolderExpansionOrder
// -----------------------------------------------------------------------

/// サブフォルダ展開ビュー内の並び単位。
///
/// `Flat` は従来どおり全フォルダの同名ファイルを横断して並べる。
/// `FolderGrouped` は相対フォルダ順を優先し、各フォルダの中だけ `SortOrder` を適用する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubfolderExpansionOrder {
    #[default]
    Flat,
    FolderGrouped,
}

impl SubfolderExpansionOrder {
    pub fn all() -> &'static [Self] {
        &[Self::Flat, Self::FolderGrouped]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Flat => "全体で並べる",
            Self::FolderGrouped => "フォルダごとに並べる",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Flat => "すべてのサブフォルダを横断して並べます",
            Self::FolderGrouped => "フォルダ順を優先し、各フォルダ内を現在の並び順で並べます",
        }
    }
}

// -----------------------------------------------------------------------
// GridDisplayOrder
// -----------------------------------------------------------------------

/// グリッド表示順を構成する 4 カテゴリ。
///
/// 同じ表示行に割り当てられたカテゴリは、共通の [`SortOrder`] で混在ソートされる。
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum GridItemDisplayKind {
    Folder,
    Archive,
    Image,
    VideoAudio,
}

impl GridItemDisplayKind {
    pub const ALL: [Self; 4] = [Self::Folder, Self::Archive, Self::Image, Self::VideoAudio];

    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "実フォルダ",
            Self::Archive => "アーカイブ類",
            Self::Image => "画像",
            Self::VideoAudio => "動画・音声",
        }
    }

    fn from_persisted_name(value: &str) -> Option<Self> {
        match value {
            "folder" => Some(Self::Folder),
            "archive" => Some(Self::Archive),
            "image" => Some(Self::Image),
            "video_audio" => Some(Self::VideoAudio),
            _ => None,
        }
    }

    fn default_row(self) -> usize {
        match self {
            Self::Folder | Self::Archive => 0,
            Self::Image | Self::VideoAudio => 1,
        }
    }
}

/// 4 カテゴリを 4 つの表示行へ割り当てる設定。
///
/// 空行は保持する。各カテゴリは正規化後に必ずちょうど 1 行へ所属する。
#[derive(serde::Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(transparent)]
pub struct GridDisplayOrder([Vec<GridItemDisplayKind>; 4]);

impl GridDisplayOrder {
    pub fn from_rows(rows: [Vec<GridItemDisplayKind>; 4]) -> Self {
        Self(rows)
    }

    pub fn rows(&self) -> &[Vec<GridItemDisplayKind>; 4] {
        &self.0
    }

    pub fn row_for(&self, kind: GridItemDisplayKind) -> usize {
        self.0
            .iter()
            .position(|row| row.contains(&kind))
            .unwrap_or_else(|| kind.default_row())
    }

    pub fn assign(&mut self, kind: GridItemDisplayKind, row: usize) {
        let row = row.min(self.0.len() - 1);
        for current in &mut self.0 {
            current.retain(|candidate| *candidate != kind);
        }
        self.0[row].push(kind);
    }

    /// 重複を先勝ちで除去し、未所属カテゴリを既定行へ補完する。
    pub fn normalize(&mut self) {
        let mut normalized: [Vec<GridItemDisplayKind>; 4] = std::array::from_fn(|_| Vec::new());
        let mut seen = std::collections::HashSet::new();
        for (row_idx, row) in self.0.iter().enumerate() {
            for &kind in row {
                if seen.insert(kind) {
                    normalized[row_idx].push(kind);
                }
            }
        }
        for kind in GridItemDisplayKind::ALL {
            if seen.insert(kind) {
                normalized[kind.default_row()].push(kind);
            }
        }
        self.0 = normalized;
    }

    pub fn normalized(&self) -> Self {
        let mut value = self.clone();
        value.normalize();
        value
    }
}

impl Default for GridDisplayOrder {
    fn default() -> Self {
        Self([
            vec![GridItemDisplayKind::Folder, GridItemDisplayKind::Archive],
            vec![GridItemDisplayKind::Image, GridItemDisplayKind::VideoAudio],
            Vec::new(),
            Vec::new(),
        ])
    }
}

impl<'de> serde::Deserialize<'de> for GridDisplayOrder {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
        let Some(rows) = value.as_array() else {
            return Ok(Self::default());
        };
        if rows.len() != 4 || rows.iter().any(|row| !row.is_array()) {
            return Ok(Self::default());
        }

        let mut parsed: [Vec<GridItemDisplayKind>; 4] = std::array::from_fn(|_| Vec::new());
        for (row_idx, row) in rows.iter().enumerate() {
            for raw in row.as_array().expect("row shape checked above") {
                if let Some(kind) = raw
                    .as_str()
                    .and_then(GridItemDisplayKind::from_persisted_name)
                {
                    parsed[row_idx].push(kind);
                }
            }
        }
        let mut order = Self(parsed);
        order.normalize();
        Ok(order)
    }
}

// -----------------------------------------------------------------------
// CachePolicy
// -----------------------------------------------------------------------

/// サムネイルキャッシュの生成ポリシー（段階 C）。
///
/// - `Off`: 新規キャッシュを生成しない（既存キャッシュは引き続き読み込む）
/// - `Auto`: 実測時間としきい値/サイズによる自動判定（推奨デフォルト）
/// - `Always`: 現状互換の全件生成
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum CachePolicy {
    Off,
    #[default]
    Auto,
    Always,
}

impl CachePolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off（生成しない）",
            Self::Auto => "Auto（自動判定・推奨）",
            Self::Always => "Always（常に生成）",
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Off, Self::Auto, Self::Always]
    }
}

// -----------------------------------------------------------------------
// ArchiveFileHandling
// -----------------------------------------------------------------------

/// RAR / 7z / LZH など、ZIP 変換キャッシュを作って閲覧するアーカイブの扱い。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveFileHandling {
    /// 旧 `archive_convert_without_dialog` だけが存在する設定からの読み込み直後。
    /// UI や実行時判定には出さず、load-time migration で Ask / Convert に寄せる。
    Legacy,
    /// 開く前に確認ダイアログを表示する。
    Ask,
    /// 確認ダイアログを省略して変換を開始する。
    Convert,
    /// 一覧・フォルダ移動・ZIP 内の入れ子提案で変換対象アーカイブを扱わない。
    Ignore,
}

impl Default for ArchiveFileHandling {
    fn default() -> Self {
        Self::Legacy
    }
}

impl ArchiveFileHandling {
    pub fn from_legacy_without_dialog(without_dialog: bool) -> Self {
        if without_dialog {
            Self::Convert
        } else {
            Self::Ask
        }
    }

    pub fn resolved(self, legacy_without_dialog: bool) -> Self {
        match self {
            Self::Legacy => Self::from_legacy_without_dialog(legacy_without_dialog),
            other => other,
        }
    }

    pub fn all_user_visible() -> &'static [Self] {
        &[Self::Ask, Self::Convert, Self::Ignore]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Legacy | Self::Ask => "確認してからキャッシュを作成する",
            Self::Convert => "確認せずキャッシュを作成する",
            Self::Ignore => "無視する",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Legacy | Self::Ask => {
                "未変換の RAR / 7z / LZH を開くときに確認ダイアログを表示します。"
            }
            Self::Convert => {
                "確認画面だけを省略して変換します。進捗、パスワード入力、エラーは表示します。"
            }
            Self::Ignore => {
                "RAR / 7z / LZH を一覧やフォルダ移動の対象にせず、変換キャッシュも開きません。"
            }
        }
    }
}

/// EPUB から PDF への変換を開始する際の扱い。書庫の旧設定移行とは独立する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum EpubFileHandling {
    Ask,
    Convert,
    Ignore,
}

impl Default for EpubFileHandling {
    fn default() -> Self {
        Self::Ask
    }
}

impl EpubFileHandling {
    pub fn all() -> &'static [Self] {
        &[Self::Ask, Self::Convert, Self::Ignore]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "確認してから変換する",
            Self::Convert => "確認せず変換する",
            Self::Ignore => "無視する",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Ask => "未変換の EPUB を開くときに確認画面を表示します。",
            Self::Convert => "確認画面を省略して PDF に変換します。進捗とエラーは表示します。",
            Self::Ignore => "EPUB を一覧やフォルダ移動の対象にせず、変換済みの本も開きません。",
        }
    }
}

// -----------------------------------------------------------------------
// インデクサ速度プロファイル (v0.8.0, docs/archive/search-metadata/search-expansion-design.md §7.5)
// -----------------------------------------------------------------------

/// バックグラウンドインデクサの速度プロファイル。
/// I/O 同時実行数 (GlobalIoSemaphore の permits) を決定する。
///
/// - `Low`: HDD / NAS / バッテリー向け。1 permit で UI 操作を最優先 (**デフォルト**, 2026-04 変更)
/// - `Medium`: HDD + SSD 混成。2 permits
/// - `High`: NVMe SSD。4 permits で初回インデックスを高速化
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IndexerSpeedProfile {
    #[default]
    Low,
    Medium,
    High,
}

impl IndexerSpeedProfile {
    /// `GlobalIoSemaphore` の permit 数。
    pub fn io_permits(self) -> usize {
        match self {
            Self::Low => 1,
            Self::Medium => 2,
            Self::High => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low (1 permit, UI 優先, 既定)",
            Self::Medium => "Medium (2 permits)",
            Self::High => "High (4 permits, NVMe 向け)",
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Low, Self::Medium, Self::High]
    }
}

// -----------------------------------------------------------------------
// Parallelism
// -----------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "mode", content = "value")]
pub enum Parallelism {
    Auto,
    Manual(usize),
}

impl Default for Parallelism {
    fn default() -> Self {
        Self::Auto
    }
}

impl Parallelism {
    /// 実際に使うスレッド数を返す
    pub fn thread_count(&self) -> usize {
        match self {
            Self::Auto => {
                let cores = std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(2);
                (cores / 2).max(1)
            }
            Self::Manual(n) => (*n).max(1),
        }
    }
}

/// CPU workers for the music view's full-song bass and key analysis (§1.1162).
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MusicBassAnalysis {
    #[default]
    Light,
    Fast,
    Off,
}

impl MusicBassAnalysis {
    pub fn worker_count(self) -> usize {
        match self {
            Self::Light => 1,
            Self::Fast => std::thread::available_parallelism()
                .map(|count| count.get())
                .unwrap_or(1)
                .min(4),
            Self::Off => 0,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Fast => "fast",
            Self::Off => "off",
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Light, Self::Fast, Self::Off]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "少なめ (1 スレッド、既定)",
            Self::Fast => "多め (最大 4 スレッド)",
            Self::Off => "解析しない",
        }
    }
}

// -----------------------------------------------------------------------
// UiTheme (UI 背景色テーマ)
// -----------------------------------------------------------------------

/// UI 背景色テーマ (v0.7.0)。
///
/// - `System` (デフォルト): Windows の「アプリ用の色」に追従。レジストリから検出し、
///   起動時に Light または Dark を適用する。取得失敗時は Light にフォールバック。
/// - `Light`: メインウィンドウ・サムネイルは白基調、フルスクリーンは黒地
///   (フルスクリーン枠は `ui_fullscreen.rs` で `Color32::BLACK` にハードコード済み)
/// - `Dark`: メインウィンドウ・サムネイルとも暗色基調、フルスクリーンは黒地
///
/// `Standard` は v0.7.0 開発初期の互換のために残置されているが、視覚的には `Light` と同じ。
/// 新規 UI は `System` / `Light` / `Dark` の 3 択をユーザーに提示する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum UiTheme {
    #[default]
    System,
    /// 互換目的。視覚的には `Light` と等価。
    Standard,
    Light,
    Dark,
}

impl UiTheme {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "システムに合わせる",
            Self::Standard => "標準",
            Self::Light => "ライト",
            Self::Dark => "ダーク",
        }
    }
}

/// UI 全体の文字コントラスト。
///
/// 任意色の指定ではなく、ライト / ダーク / フルスクリーンそれぞれに用意した
/// セマンティック配色を 2 段階で切り替える。`Strong` でも通常文字と補助文字の
/// 階層は維持し、補助文字を通常文字と同色にはしない。
#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum TextContrast {
    #[default]
    Standard,
    Strong,
    /// A value written by a future version. Normalize to Standard during settings load so
    /// downgrading never turns the whole settings record into a corrupt record.
    #[serde(other)]
    Unknown,
}

impl TextContrast {
    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::Standard => "標準",
            Self::Strong => "強め",
            Self::Unknown => unreachable!("normalized text contrast"),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::Standard,
            value => value,
        }
    }
}

/// 通常の一時通知の表示時間。旧設定の項目欠落は Standard に移行する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum NotificationDuration {
    Short,
    #[default]
    Standard,
    Long,
    #[serde(other)]
    Unknown,
}

impl NotificationDuration {
    pub fn label(self) -> &'static str {
        match self {
            Self::Short => "短い",
            Self::Long => "長い",
            Self::Standard | Self::Unknown => "標準",
        }
    }
}

// -----------------------------------------------------------------------
// UiFontSettings (v2.7.0 UI フォント)
// -----------------------------------------------------------------------

pub const UI_FONT_VERTICAL_ADJUST_MIN: f32 = -4.0;
pub const UI_FONT_VERTICAL_ADJUST_MAX: f32 = 4.0;

/// UI フォントの選択元。
///
/// 任意フォントは TTC/OTC 内の face を一意に復元できるよう、ファイルパスだけでなく
/// face index も保存する。`display_name` / `post_script_name` は設定画面と、ファイルが
/// 一時的に見つからない場合の説明用であり、実際のロードは `path + face_index` が正本。
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiFontSelection {
    /// 従来どおり Yu Gothic Medium → Meiryo → MS Gothic の順で使う。
    #[default]
    Default,
    Face {
        display_name: String,
        path: PathBuf,
        face_index: u32,
        #[serde(default)]
        post_script_name: String,
    },
    /// 将来版が書いた未知 variant は既定フォントへ安全に戻す。
    #[serde(other)]
    Unknown,
}

impl UiFontSelection {
    pub fn display_name(&self) -> &str {
        match self {
            Self::Default | Self::Unknown => "既定 (Yu Gothic Medium)",
            Self::Face { display_name, .. } => display_name,
        }
    }

    pub fn normalized(&self) -> Self {
        match self {
            Self::Face {
                display_name,
                path,
                face_index,
                post_script_name,
            } if !display_name.trim().is_empty()
                && !path.as_os_str().is_empty()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "ttf" | "otf" | "ttc" | "otc"
                        )
                    }) =>
            {
                Self::Face {
                    display_name: display_name.trim().to_string(),
                    path: path.clone(),
                    face_index: *face_index,
                    post_script_name: post_script_name.trim().to_string(),
                }
            }
            _ => Self::Default,
        }
    }

    /// 表示名などの説明用メタデータを除き、実際に読み込む font face が同じかを返す。
    ///
    /// `display_name` はカタログのラベル改善で変わり得るため、保存済み設定の有効性判定に
    /// `PartialEq` を使うと、同じ `path + face_index` なのに既定へ戻してしまう。
    pub fn same_source_face(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Default, Self::Default) => true,
            (
                Self::Face {
                    path: left_path,
                    face_index: left_index,
                    ..
                },
                Self::Face {
                    path: right_path,
                    face_index: right_index,
                    ..
                },
            ) => {
                let same_path = if cfg!(windows) {
                    left_path
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&right_path.to_string_lossy())
                } else {
                    left_path == right_path
                };
                same_path && left_index == right_index
            }
            _ => false,
        }
    }
}

/// UI フォントと、ツールバー等の中央揃え widget に対するユーザー微調整。
///
/// 自動補正値はフォントの実メトリクスから `ui_fonts` が導出する。この値はその結果へ
/// 加える logical point 数で、UI倍率に従って物理ピクセルへ拡大される。
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct UiFontSettings {
    #[serde(default)]
    pub selection: UiFontSelection,
    #[serde(default)]
    pub vertical_adjust: f32,
}

impl Default for UiFontSettings {
    fn default() -> Self {
        Self {
            selection: UiFontSelection::Default,
            vertical_adjust: 0.0,
        }
    }
}

impl UiFontSettings {
    pub fn sanitize(&mut self) {
        self.selection = self.selection.normalized();
        self.vertical_adjust = if self.vertical_adjust.is_finite() {
            self.vertical_adjust
                .clamp(UI_FONT_VERTICAL_ADJUST_MIN, UI_FONT_VERTICAL_ADJUST_MAX)
        } else {
            0.0
        };
    }
}

// -----------------------------------------------------------------------
// AiFeatureMode (AI 利用範囲)
// -----------------------------------------------------------------------

/// アプリ全体の AI 機能利用範囲。
///
/// ページ個別 / お気に入り標準 / グローバルプリセットに保存された AI 設定は保持したまま、
/// 実行時に使うモデル範囲を制限する。低負荷モードへ切り替えてもユーザーのページ設定を
/// 破棄せず、あとで高画質へ戻したときに復元できるようにする。
#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum AiFeatureMode {
    /// AI アップスケール・ノイズ除去・白黒漫画モデル・AI 着色を実行しない。
    Disabled,
    /// 高速汎用 + 漫画トーン保持のみ。ノイズ除去は実行しない。
    #[default]
    Light,
    /// すべてのアップスケールモデルとノイズ除去を許可する。
    HighQuality,
}

impl AiFeatureMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Disabled => "なし",
            Self::Light => "軽量",
            Self::HighQuality => "高画質",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Disabled => {
                "低スペック向け。AI の拡大・ノイズ除去・着色と白黒漫画モデルを使いません。"
            }
            Self::Light => "軽め。高速汎用・漫画トーン保持モデルと AI 着色 (V6) を使えます。",
            Self::HighQuality => {
                "GPU負荷高め。全アップスケールモデルとノイズ除去、白黒漫画モデルと AI 着色 (Sana / V6) を使えます。"
            }
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Disabled, Self::Light, Self::HighQuality]
    }

    pub fn allows_upscale_model(self, kind: crate::ai::ModelKind) -> bool {
        crate::ai::model_catalog::builtin(kind).is_some_and(|entry| entry.allows_upscale(self))
    }

    pub fn allows_denoise(self) -> bool {
        matches!(self, Self::HighQuality)
    }

    pub fn auto_upscale_model(
        self,
        category: crate::ai::ImageCategory,
    ) -> Option<crate::ai::ModelKind> {
        crate::ai::model_catalog::auto_model(self, category)
    }
}

/// Saved playback position, retaining its time basis until metadata is available.
/// Old JSON settings used a bare number, which always represented raw PTS seconds.
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum VideoResumePosition {
    LegacyRaw(f64),
    Media(f64),
}

impl VideoResumePosition {
    /// Stored value for existing list previews; restoration must resolve the basis first.
    pub fn stored_secs(&self) -> &f64 {
        match self {
            Self::LegacyRaw(secs) | Self::Media(secs) => secs,
        }
    }
}

impl<'de> serde::Deserialize<'de> for VideoResumePosition {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Tagged {
            LegacyRaw(f64),
            Media(f64),
        }
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Compatible {
            Legacy(f64),
            Tagged(Tagged),
        }
        Ok(match Compatible::deserialize(deserializer)? {
            Compatible::Legacy(secs) | Compatible::Tagged(Tagged::LegacyRaw(secs)) => {
                Self::LegacyRaw(secs)
            }
            Compatible::Tagged(Tagged::Media(secs)) => Self::Media(secs),
        })
    }
}

/// - `RtlCover`: 見開き 右→左（表紙あり）— [0] [1,2] [3,4] ...
/// 動画 / ZIP・PDF 本を開く・移動したときに、前回位置 (続き) から始めるか先頭からか。
/// 「エントリ方法 (一覧から開く / Ctrl+↑↓ 移動) × メディア (動画 / 本)」の各セルに使う共通 enum。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResumeMode {
    /// 前回の位置 (動画=再生秒 / 本=最後に読んだページ) から。保存が無ければ先頭にフォールバック。
    #[default]
    Resume,
    /// 常に先頭 (動画=0 秒 / 本=1 ページ目) から。
    FromStart,
}

impl ResumeMode {
    /// 続きから復元するか (= Resume)。
    pub fn resumes(self) -> bool {
        matches!(self, Self::Resume)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Resume => "続きから",
            Self::FromStart => "最初から",
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Resume, Self::FromStart]
    }
}

/// `book_nav_resume` の serde 既定 (= 従来の「フォルダ先頭着地」)。
fn default_resume_from_start() -> ResumeMode {
    ResumeMode::FromStart
}

fn default_reading_history_limit() -> usize {
    crate::reading_history_db::READING_HISTORY_LIMIT_DEFAULT
}

// -----------------------------------------------------------------------
// SpreadMode (フルスクリーンページ構成)
// -----------------------------------------------------------------------

/// 画像閲覧中のマウス左クリックの固定入力モード。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum FullscreenPrimaryClickMode {
    #[default]
    PageTurn,
    DoubleClickClose,
}

/// ページ送りで使う演出。所有・時間・取消の経路は両方で共有する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PageTurnAnimationStyle {
    #[default]
    Curl,
    Slide,
}

/// フルスクリーンのページ構成。
///
/// - `Single`: 通常の1ページ表示
/// - `Ltr`: 見開き 左→右（表紙なし）— [0,1] [2,3] ...
/// - `LtrCover`: 見開き 左→右（表紙あり）— [0] [1,2] [3,4] ...
/// - `Rtl`: 見開き 右→左（表紙なし）— [0,1] [2,3] ...
/// - `RtlCover`: 見開き 右→左（表紙あり）— [0] [2,1] [4,3] ...
/// - `Vertical`: 旧DB互換用。新規 UI では `ReadingFlow::Vertical` を使う。
/// - `SplitLtr` / `SplitRtl`: 横長ページ 1 枚を左右へ分けて 2 回の表示ステップとして読む。
///   見開きと**排他**にしてある。独立した bool にすると「見開き かつ 分割」のような
///   組み合わせ状態が増え、どちらが有効かを各所で判定し直すことになる。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum SpreadMode {
    #[default]
    Single,
    Ltr,
    LtrCover,
    Rtl,
    RtlCover,
    Vertical,
    SplitLtr,
    SplitRtl,
}

impl SpreadMode {
    /// 見開き構成か
    pub fn is_spread(self) -> bool {
        matches!(
            self,
            Self::Ltr | Self::LtrCover | Self::Rtl | Self::RtlCover
        )
    }

    /// 旧DB互換の縦読みモードか。新規表示切替では `ReadingFlow::Vertical` を使う。
    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Vertical)
    }

    /// 右→左（RTL）モードか。
    ///
    /// 見開きのペア並び順の判定に使う。**分割モードは含めない** — 分割の左右順は
    /// `crate::page_split::SplitDirection` が持ち、見開きのペア順とは別の概念である。
    pub fn is_rtl(self) -> bool {
        matches!(self, Self::Rtl | Self::RtlCover)
    }

    /// このモード自身が読み方向を決めるなら、その方向。決めないなら `None`。
    ///
    /// **読み方向を mode から導く場所を、ここ以外に作らないこと。**`is_rtl()` は
    /// 「見開きのペアをどちら向きに並べるか」という別の問いに答える述語で、分割を
    /// 除外しているのは上記のとおり意図的である。読み方向をそれで代用していた経路
    /// (Remote の container / ui) は `SplitRtl` を取りこぼし、右→左に切ったページを
    /// 端末が左→右として操作する組み合わせを作れていた。**この match に `_` を置か
    /// ない** — 変種を足したらここが壊れて気付けることが、この関数の存在理由。
    pub fn canonical_reading_direction(self) -> Option<ReadingDirection> {
        match self {
            Self::Ltr | Self::LtrCover | Self::SplitLtr => Some(ReadingDirection::Ltr),
            Self::Rtl | Self::RtlCover | Self::SplitRtl => Some(ReadingDirection::Rtl),
            Self::Single | Self::Vertical => None,
        }
    }

    /// 横長ページを左右へ分割して読むモードか。
    pub fn is_split(self) -> bool {
        matches!(self, Self::SplitLtr | Self::SplitRtl)
    }

    /// 表紙（1ページ目単独表示）ありか
    pub fn has_cover(self) -> bool {
        matches!(self, Self::LtrCover | Self::RtlCover)
    }

    /// 整数値 (0-5) から生成
    pub fn from_int(v: i32) -> Self {
        match v {
            1 => Self::Ltr,
            2 => Self::LtrCover,
            3 => Self::Rtl,
            4 => Self::RtlCover,
            5 => Self::Vertical,
            6 => Self::SplitLtr,
            7 => Self::SplitRtl,
            _ => Self::Single,
        }
    }

    /// 見開きモードの巡回トグルで次のモードを返す。キーボードのショートカット 1〜5 と
    /// 同じ並び (Single → Ltr → LtrCover → Rtl → RtlCover → Single …) を巡回する。
    /// 巡回外のモード (旧 `Vertical` 等) からは先頭 (`Single`) へ。
    /// ゲームパッド Select の見開き切替に使う。
    pub fn next_in_spread_cycle(self) -> Self {
        const CYCLE: [SpreadMode; 5] = [
            SpreadMode::Single,
            SpreadMode::Ltr,
            SpreadMode::LtrCover,
            SpreadMode::Rtl,
            SpreadMode::RtlCover,
        ];
        match CYCLE.iter().position(|&m| m == self) {
            Some(i) => CYCLE[(i + 1) % CYCLE.len()],
            None => CYCLE[0],
        }
    }

    /// 整数値を返す
    pub fn to_int(self) -> i32 {
        match self {
            Self::Single => 0,
            Self::Ltr => 1,
            Self::LtrCover => 2,
            Self::Rtl => 3,
            Self::RtlCover => 4,
            Self::Vertical => 5,
            Self::SplitLtr => 6,
            Self::SplitRtl => 7,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Single => "1ページ表示",
            Self::Ltr => "見開き 左→右",
            Self::LtrCover => "見開き 左→右（表紙あり）",
            Self::Rtl => "見開き 右→左",
            Self::RtlCover => "見開き 右→左（表紙あり）",
            Self::Vertical => "縦読み（旧）",
            Self::SplitLtr => "横長分割 左→右",
            Self::SplitRtl => "横長分割 右→左",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Single,
            Self::Ltr,
            Self::LtrCover,
            Self::Rtl,
            Self::RtlCover,
            Self::SplitLtr,
            Self::SplitRtl,
        ]
    }

    /// このモードが持つ読み順。持たないモード (`Single` / 旧 `Vertical`) は `None`。
    ///
    /// [`Self::with_reading_direction`] の逆向き。**両方向をここに並べて置く。**片方だけに
    /// variant を足すと、選んだモードと送り方向がずれる (2026-08-26: 横長分割を選んでも
    /// 綴じ方向が付いてこず、左右の順序と分割の順序が食い違った)。網羅 match なので、
    /// モードを足せばコンパイラが両方を要求する。
    pub fn reading_direction(self) -> Option<ReadingDirection> {
        match self {
            Self::Ltr | Self::LtrCover | Self::SplitLtr => Some(ReadingDirection::Ltr),
            Self::Rtl | Self::RtlCover | Self::SplitRtl => Some(ReadingDirection::Rtl),
            Self::Single | Self::Vertical => None,
        }
    }

    /// 見開きの表紙有無を保ったまま横方向だけを差し替える。
    ///
    /// Single / 旧 Vertical は見開き構成ではないため、そのまま返す。
    pub fn with_reading_direction(self, direction: ReadingDirection) -> Self {
        match (self, direction) {
            (Self::Ltr | Self::Rtl, ReadingDirection::Ltr) => Self::Ltr,
            (Self::Ltr | Self::Rtl, ReadingDirection::Rtl) => Self::Rtl,
            (Self::LtrCover | Self::RtlCover, ReadingDirection::Ltr) => Self::LtrCover,
            (Self::LtrCover | Self::RtlCover, ReadingDirection::Rtl) => Self::RtlCover,
            // 分割も読み順を持つので、読み方向の切替に追随させる。
            (Self::SplitLtr | Self::SplitRtl, ReadingDirection::Ltr) => Self::SplitLtr,
            (Self::SplitLtr | Self::SplitRtl, ReadingDirection::Rtl) => Self::SplitRtl,
            (mode, _) => mode,
        }
    }
}

// -----------------------------------------------------------------------
/// Whether the final-cover supplement follows the environment default or is
/// overridden for the current book container.
///
/// This is kept separate from [`SpreadMode`]: changing the supplement must not
/// materialize or otherwise change a book's inherited spread/flow/direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FinalCoverSpreadPreference {
    #[default]
    FollowGlobal,
    On,
    Off,
}

impl FinalCoverSpreadPreference {
    pub(crate) const fn all() -> &'static [Self] {
        &[Self::FollowGlobal, Self::On, Self::Off]
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::FollowGlobal => "全体設定に従う",
            Self::On => "オン",
            Self::Off => "オフ",
        }
    }

    pub(crate) fn effective(self, global_enabled: bool) -> bool {
        match self {
            Self::FollowGlobal => global_enabled,
            Self::On => true,
            Self::Off => false,
        }
    }

    pub(crate) fn to_int(self) -> i32 {
        match self {
            Self::FollowGlobal => 0,
            Self::On => 1,
            Self::Off => 2,
        }
    }

    pub(crate) fn from_int(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::FollowGlobal),
            1 => Some(Self::On),
            2 => Some(Self::Off),
            _ => None,
        }
    }
}

/// Whether an endpoint singleton in spread mode follows the global placement
/// setting or is overridden for the current book container.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SingletonSpreadPlacementPreference {
    #[default]
    FollowGlobal,
    Place,
    Center,
}

impl SingletonSpreadPlacementPreference {
    pub(crate) const fn all() -> &'static [Self] {
        &[Self::FollowGlobal, Self::Place, Self::Center]
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::FollowGlobal => "全体設定に従う",
            Self::Place => "配置する",
            Self::Center => "中央表示",
        }
    }

    pub(crate) const fn effective(self, global_enabled: bool) -> bool {
        match self {
            Self::FollowGlobal => global_enabled,
            Self::Place => true,
            Self::Center => false,
        }
    }

    pub(crate) const fn to_int(self) -> i32 {
        match self {
            Self::FollowGlobal => 0,
            Self::Place => 1,
            Self::Center => 2,
        }
    }

    pub(crate) const fn from_int(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::FollowGlobal),
            1 => Some(Self::Place),
            2 => Some(Self::Center),
            _ => None,
        }
    }
}

/// Independent global choices for singleton pages at the two book endpoints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SingletonSpreadEndpointSettings {
    pub first: bool,
    pub last: bool,
}

impl From<bool> for SingletonSpreadEndpointSettings {
    fn from(enabled: bool) -> Self {
        Self {
            first: enabled,
            last: enabled,
        }
    }
}

/// A book may follow or override either endpoint independently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SingletonSpreadEndpointPreferences {
    pub first: SingletonSpreadPlacementPreference,
    pub last: SingletonSpreadPlacementPreference,
}

impl From<SingletonSpreadPlacementPreference> for SingletonSpreadEndpointPreferences {
    fn from(preference: SingletonSpreadPlacementPreference) -> Self {
        Self {
            first: preference,
            last: preference,
        }
    }
}

impl PartialEq<SingletonSpreadPlacementPreference> for SingletonSpreadEndpointPreferences {
    fn eq(&self, other: &SingletonSpreadPlacementPreference) -> bool {
        self.first == *other && self.last == *other
    }
}

impl SingletonSpreadEndpointPreferences {
    pub(crate) const fn effective(
        self,
        global: SingletonSpreadEndpointSettings,
    ) -> SingletonSpreadEndpointSettings {
        SingletonSpreadEndpointSettings {
            first: self.first.effective(global.first),
            last: self.last.effective(global.last),
        }
    }
}

/// Whether a near-end real page is displayed alone in cover-on spread mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PageAlonePreference {
    #[default]
    FollowGlobal,
    On,
    Off,
}

impl PageAlonePreference {
    pub(crate) const fn all() -> &'static [Self] {
        &[Self::FollowGlobal, Self::On, Self::Off]
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::FollowGlobal => "全体設定に従う",
            Self::On => "オン",
            Self::Off => "オフ",
        }
    }

    pub(crate) const fn effective(self, global_enabled: bool) -> bool {
        match self {
            Self::FollowGlobal => global_enabled,
            Self::On => true,
            Self::Off => false,
        }
    }

    pub(crate) const fn to_int(self) -> i32 {
        match self {
            Self::FollowGlobal => 0,
            Self::On => 1,
            Self::Off => 2,
        }
    }

    pub(crate) const fn from_int(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::FollowGlobal),
            1 => Some(Self::On),
            2 => Some(Self::Off),
            _ => None,
        }
    }

    pub(crate) const fn toggled(self, global_enabled: bool) -> Self {
        if self.effective(global_enabled) {
            Self::Off
        } else {
            Self::On
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PageAloneSettings {
    pub after_cover: bool,
    pub last: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PageAlonePreferences {
    pub after_cover: PageAlonePreference,
    pub last: PageAlonePreference,
}

impl PageAlonePreferences {
    pub(crate) const fn effective(self, global: PageAloneSettings) -> PageAloneSettings {
        PageAloneSettings {
            after_cover: self.after_cover.effective(global.after_cover),
            last: self.last.effective(global.last),
        }
    }
}

// ReadingFlow (フルスクリーン連結方式)
// -----------------------------------------------------------------------

/// フルスクリーンの連結方式。
///
/// `SpreadMode` が「1ページ / 見開き」を決め、こちらは表示ユニットを
/// 連結せずページ単位で見るか、縦・横に連続配置するかを決める。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ReadingFlow {
    #[default]
    Paged,
    Vertical,
    Horizontal,
}

impl ReadingFlow {
    pub fn is_paged(self) -> bool {
        matches!(self, Self::Paged)
    }

    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Vertical)
    }

    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::Horizontal)
    }

    pub fn from_int(v: i32) -> Self {
        match v {
            1 => Self::Vertical,
            2 => Self::Horizontal,
            _ => Self::Paged,
        }
    }

    pub fn to_int(self) -> i32 {
        match self {
            Self::Paged => 0,
            Self::Vertical => 1,
            Self::Horizontal => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Paged => "ページ単位",
            Self::Vertical => "縦連結",
            Self::Horizontal => "横連結",
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Paged, Self::Vertical, Self::Horizontal]
    }

    pub fn next(self) -> Self {
        match self {
            Self::Paged => Self::Vertical,
            Self::Vertical => Self::Horizontal,
            Self::Horizontal => Self::Paged,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ReadingDirection {
    #[default]
    Ltr,
    Rtl,
}

fn default_thumb_cover_auto_crop_binding() -> ReadingDirection {
    ReadingDirection::Rtl
}

impl ReadingDirection {
    pub fn from_int(v: i32) -> Self {
        match v {
            1 => Self::Rtl,
            _ => Self::Ltr,
        }
    }

    pub fn to_int(self) -> i32 {
        match self {
            Self::Ltr => 0,
            Self::Rtl => 1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ltr => "左→右",
            Self::Rtl => "右→左",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Ltr => Self::Rtl,
            Self::Rtl => Self::Ltr,
        }
    }
}

/// ページ切替後に、はみ出す表示単位をどこから表示するか。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenPageStartPosition {
    #[default]
    Center,
    ReadingStart,
    #[serde(other)]
    Unknown,
}

impl FullscreenPageStartPosition {
    pub fn all() -> &'static [Self] {
        &[Self::Center, Self::ReadingStart]
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::Center => "中央",
            Self::ReadingStart => "読み始め",
            Self::Unknown => unreachable!(),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::Center,
            value => value,
        }
    }
}

/// 静止画フルスクリーンのページシークバーで、左端から右端へページ番号をどう並べるか。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenSeekDirection {
    /// 横の読み方向が右→左なら、シークバーも右端を先頭ページにする。
    #[default]
    FollowReading,
    /// 読み方向にかかわらず、左端を先頭ページにする。
    LeftToRight,
    #[serde(other)]
    Unknown,
}

impl FullscreenSeekDirection {
    pub fn all() -> &'static [Self] {
        &[Self::FollowReading, Self::LeftToRight]
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::FollowReading => "読み方向に合わせる",
            Self::LeftToRight => "常に左→右",
            Self::Unknown => unreachable!(),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::FollowReading,
            value => value,
        }
    }

    pub fn is_rtl(self, reading_direction: ReadingDirection) -> bool {
        self.normalized() == Self::FollowReading && reading_direction == ReadingDirection::Rtl
    }
}

/// 全画面の進み具合の表示。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenProgressStyle {
    #[default]
    Standard,
    Subtle,
    #[serde(other)]
    Unknown,
}
impl FullscreenProgressStyle {
    pub fn all() -> &'static [Self] {
        &[Self::Standard, Self::Subtle]
    }
    pub fn normalized(self) -> Self {
        if self == Self::Unknown {
            Self::Standard
        } else {
            self
        }
    }
    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::Subtle => "控えめ",
            _ => "標準",
        }
    }
}

/// ページシークバー横のページ数を置く側。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenSeekPageLabelPosition {
    #[default]
    FollowBar,
    Right,
    Left,
    #[serde(other)]
    Unknown,
}

impl FullscreenSeekPageLabelPosition {
    pub fn all() -> &'static [Self] {
        &[Self::FollowBar, Self::Right, Self::Left]
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::FollowBar => "シークバーの方向に合わせる",
            Self::Right => "右に固定",
            Self::Left => "左に固定",
            Self::Unknown => unreachable!(),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::FollowBar,
            value => value,
        }
    }
}

/// 静止画フルスクリーンの通常の左右カーソルキーで、左右のどちらを前方として扱うか。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenHorizontalCursorDirection {
    /// ページ表示の綴じ方向に合わせる（従来動作）。
    #[default]
    FollowPage,
    /// 下部ページシークバーの実効左右方向に合わせる。
    FollowSeekBar,
    #[serde(other)]
    Unknown,
}

impl FullscreenHorizontalCursorDirection {
    pub fn all() -> &'static [Self] {
        &[Self::FollowPage, Self::FollowSeekBar]
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::FollowPage => "ページ表示 / 読み方向に合わせる",
            Self::FollowSeekBar => "シークバー方向に合わせる",
            Self::Unknown => unreachable!(),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::FollowPage,
            value => value,
        }
    }

    pub fn is_rtl(self, page_rtl: bool, seek_bar_rtl: bool) -> bool {
        match self.normalized() {
            Self::FollowPage => page_rtl,
            Self::FollowSeekBar => seek_bar_rtl,
            Self::Unknown => unreachable!(),
        }
    }
}

/// 静止画のページ単位表示で修飾なし上下キーが行う操作。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenUpDownKeyAction {
    #[default]
    PageTurn,
    InPageScroll,
    #[serde(other)]
    Unknown,
}

impl FullscreenUpDownKeyAction {
    pub fn all() -> &'static [Self] {
        &[Self::PageTurn, Self::InPageScroll]
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::PageTurn => "ページ送り",
            Self::InPageScroll => "ページ内スクロール",
            Self::Unknown => unreachable!(),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::PageTurn,
            value => value,
        }
    }
}

/// 静止画のページ単位表示で通常ホイールが行う操作。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenWheelAction {
    #[default]
    PageTurn,
    InPageScroll,
    ScrollThenPageTurn,
    Zoom,
    #[serde(other)]
    Unknown,
}

impl FullscreenWheelAction {
    pub fn all() -> &'static [Self] {
        &[
            Self::PageTurn,
            Self::InPageScroll,
            Self::ScrollThenPageTurn,
            Self::Zoom,
        ]
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::PageTurn => "ページ送り",
            Self::InPageScroll => "ページ内スクロール",
            Self::ScrollThenPageTurn => "スクロール＋ページ送り",
            Self::Zoom => "ズーム",
            Self::Unknown => unreachable!(),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::PageTurn,
            value => value,
        }
    }
}

/// 静止画のホイールズームで用いる、1 段ごとの倍率の刻み。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenWheelZoomStep {
    #[default]
    Standard,
    Percent5,
    Percent10,
    Percent20,
    Percent30,
    Percent50,
    Percent100,
    #[serde(other)]
    Unknown,
}

impl FullscreenWheelZoomStep {
    pub fn all() -> &'static [Self] {
        &[
            Self::Standard,
            Self::Percent5,
            Self::Percent10,
            Self::Percent20,
            Self::Percent30,
            Self::Percent50,
            Self::Percent100,
        ]
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::Standard => "標準（約 14%）",
            Self::Percent5 => "5%",
            Self::Percent10 => "10%",
            Self::Percent20 => "20%",
            Self::Percent30 => "30%",
            Self::Percent50 => "50%",
            Self::Percent100 => "100%（2 倍）",
            Self::Unknown => unreachable!(),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::Standard,
            value => value,
        }
    }
}

/// ページ内を指定の順で読む操作の優先軸。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenNScrollOrder {
    #[default]
    VerticalFirst,
    HorizontalFirst,
    #[serde(other)]
    Unknown,
}

impl FullscreenNScrollOrder {
    pub fn all() -> &'static [Self] {
        &[Self::VerticalFirst, Self::HorizontalFirst]
    }

    pub fn label(self) -> &'static str {
        match self.normalized() {
            Self::VerticalFirst => "縦優先 (N 字)",
            Self::HorizontalFirst => "横優先 (Z 字)",
            Self::Unknown => unreachable!(),
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Unknown => Self::VerticalFirst,
            value => value,
        }
    }
}

// -----------------------------------------------------------------------
// FullscreenFitMode (フルスクリーン倍率/フィット基準)
// -----------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenFitMode {
    #[default]
    Page,
    MarginFit,
    Width,
    Height,
    Original,
    SpecifiedScale,
}

impl FullscreenFitMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Page => "ページ全体",
            Self::MarginFit => "ページ全体（余白カットフィット）",
            Self::Width => "横幅フィット",
            Self::Height => "縦幅フィット",
            Self::Original => "100%原寸",
            Self::SpecifiedScale => "指定サイズ",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Page,
            Self::Width,
            Self::Height,
            Self::Original,
            Self::SpecifiedScale,
        ]
    }

    pub fn default_for_flow(flow: ReadingFlow) -> Self {
        if flow.is_vertical() {
            Self::Width
        } else if flow.is_horizontal() {
            Self::Height
        } else {
            Self::Page
        }
    }

    pub fn effective_for_flow(self, _flow: ReadingFlow) -> Self {
        if matches!(self, Self::MarginFit) {
            Self::Page
        } else {
            self
        }
    }

    /// フロー上で選べるモード一覧 (ツールバーのメニュー・[0] 循環で共有)。
    /// 旧余白カットフィットは表示トリムへ移行したため、新規選択肢には含めない。
    pub fn selectable_for_flow(_flow: ReadingFlow) -> &'static [Self] {
        Self::all()
    }

    /// Stable IDs in the excluded set. Unknown IDs survive loading for forward compatibility.
    pub fn cycle_id(self) -> &'static str {
        match self {
            Self::Page => "Page",
            Self::MarginFit => "MarginFit",
            Self::Width => "Width",
            Self::Height => "Height",
            Self::Original => "Original",
            Self::SpecifiedScale => "SpecifiedScale",
        }
    }

    pub fn cycle_enabled(self, excluded: &[String]) -> bool {
        !excluded.iter().any(|id| id == self.cycle_id())
    }

    pub fn next_for_flow(self, flow: ReadingFlow, excluded: &[String]) -> Self {
        let modes: Vec<_> = Self::selectable_for_flow(flow)
            .iter()
            .copied()
            .filter(|mode| mode.cycle_enabled(excluded))
            .collect();
        // Loading repairs an empty set to the first selectable mode. Keep the pure
        // operation consistent even for an unsanitized caller's settings draft.
        let Some(&first) = modes.first() else {
            return Self::selectable_for_flow(flow)[0];
        };
        let current = self.effective_for_flow(flow);
        modes
            .iter()
            .position(|&mode| mode == current)
            .map_or(first, |pos| modes[(pos + 1) % modes.len()])
    }
}

/// Independent width/height constraints, retaining the value while disabled.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FullscreenSpecifiedScale {
    pub width: SpecifiedScaleAxisSetting,
    pub height: SpecifiedScaleAxisSetting,
}

impl Default for FullscreenSpecifiedScale {
    fn default() -> Self {
        Self {
            width: SpecifiedScaleAxisSetting::default(),
            height: SpecifiedScaleAxisSetting::default(),
        }
    }
}

impl FullscreenSpecifiedScale {
    pub fn is_valid(self) -> bool {
        self.width.value.is_valid() && self.height.value.is_valid()
    }

    pub fn sanitize(&mut self) {
        self.width.value = self.width.value.sanitized();
        self.height.value = self.height.value.sanitized();
    }
}

/// The checkbox controls application, while the value and its unit remain stored.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecifiedScaleAxisSetting {
    pub enabled: bool,
    pub value: SpecifiedScaleAxis,
}

impl SpecifiedScaleAxisSetting {
    pub const fn enabled(value: SpecifiedScaleAxis) -> Self {
        Self {
            enabled: true,
            value,
        }
    }

    pub const fn disabled(value: SpecifiedScaleAxis) -> Self {
        Self {
            enabled: false,
            value,
        }
    }

    pub fn active(self) -> Option<SpecifiedScaleAxis> {
        self.enabled.then_some(self.value)
    }
}

impl Default for SpecifiedScaleAxisSetting {
    fn default() -> Self {
        Self::enabled(SpecifiedScaleAxis::PercentTenths(800))
    }
}

/// Percentages use integer tenths; pixels are display lengths in logical points.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecifiedScaleAxis {
    PercentTenths(u32),
    LogicalPixels(u32),
}

impl SpecifiedScaleAxis {
    pub const PERCENT_TENTHS_MIN: u32 = 1;
    pub const PERCENT_TENTHS_MAX: u32 = 10_000;
    pub const LOGICAL_PIXELS_MIN: u32 = 1;
    pub const LOGICAL_PIXELS_MAX: u32 = 32_768;

    pub fn is_valid(self) -> bool {
        self == self.sanitized()
    }

    pub fn sanitized(self) -> Self {
        match self {
            Self::PercentTenths(value) => {
                Self::PercentTenths(value.clamp(Self::PERCENT_TENTHS_MIN, Self::PERCENT_TENTHS_MAX))
            }
            Self::LogicalPixels(value) => {
                Self::LogicalPixels(value.clamp(Self::LOGICAL_PIXELS_MIN, Self::LOGICAL_PIXELS_MAX))
            }
        }
    }

    /// Unit changes retain the displayed number, then round/clamp for the new unit.
    pub fn with_pixel_unit(self, pixels: bool) -> Self {
        let number = match self {
            Self::PercentTenths(value) => value as f64 / 10.0,
            Self::LogicalPixels(value) => value as f64,
        };
        if pixels {
            Self::LogicalPixels(number.round() as u32).sanitized()
        } else {
            Self::PercentTenths((number * 10.0).round() as u32).sanitized()
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenLeftPanelTab {
    #[default]
    Adjustment,
    ViewTrim,
    Bookmarks,
}

impl FullscreenLeftPanelTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Adjustment => "画像補正",
            Self::ViewTrim => "表示トリム",
            Self::Bookmarks => "ブックマーク",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AdjustmentSettingsTab {
    #[default]
    ColorTone,
    Ai,
    Colorize,
    PostFilter,
}

impl AdjustmentSettingsTab {
    pub const ALL: &'static [Self] = &[Self::ColorTone, Self::Ai, Self::Colorize, Self::PostFilter];

    pub fn label(self) -> &'static str {
        match self {
            Self::ColorTone => "色調",
            Self::Ai => "AI",
            Self::Colorize => "カラー化",
            Self::PostFilter => "フィルタ",
        }
    }
}

// -----------------------------------------------------------------------
// FullscreenJumpMode (Shift+左右の大きめページジャンプ量)
// -----------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FullscreenJumpMode {
    #[default]
    Percent,
    FixedPages,
}

impl FullscreenJumpMode {
    pub fn all() -> &'static [Self] {
        &[Self::Percent, Self::FixedPages]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Percent => "全体の割合",
            Self::FixedPages => "固定ページ数",
        }
    }
}

// -----------------------------------------------------------------------
// RecentApp (アプリケーションで開く 履歴)
// -----------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RecentApp {
    pub display_name: String,
    pub launch: crate::external_tool::ExternalToolLaunch,
}

/// リリース済み `custom_open_with_apps` の読み取り専用キャリア。
///
/// このリストは利用者が明示的に選んだ EXE だけなので、現在そのファイルが存在するかに
/// 関係なく `ExternalToolLaunch::Executable` へ移行する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LegacyOpenWithApp {
    pub display_name: String,
    pub exe_path: String,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum RecentAppSerde {
    Current(RecentApp),
    Legacy {
        display_name: String,
        exe_path: String,
    },
}

fn deserialize_recent_open_with_apps<'de, D>(deserializer: D) -> Result<Vec<RecentApp>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let stored = <Vec<RecentAppSerde> as serde::Deserialize>::deserialize(deserializer)?;
    Ok(stored
        .into_iter()
        .map(|app| match app {
            RecentAppSerde::Current(app) => app,
            RecentAppSerde::Legacy {
                display_name,
                exe_path,
            } => {
                let is_existing_file = Path::new(&exe_path).is_file();
                RecentApp {
                    display_name,
                    launch: crate::external_tool::classify_legacy_recent_launch(
                        &exe_path,
                        is_existing_file,
                    ),
                }
            }
        })
        .collect())
}

// -----------------------------------------------------------------------
// StartupFolderMode (起動時に開く場所)
// -----------------------------------------------------------------------

/// Persistent identity of an A/B quick-folder workspace.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickFolderSlotId {
    A,
    B,
}

/// Previous-startup state. Released `last_folder` remains a separate compatibility carrier.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "version", rename_all = "snake_case")]
pub enum StartupListRestore {
    V1 {
        target: StartupListTarget,
        cursor: Option<ListCursorHint>,
    },
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StartupListTarget {
    Unavailable,
    DriveList,
    PhysicalList {
        logical_path: PathBuf,
        /// Effective, tree-relative ZIP directory; never a filesystem path.
        zip_prefix: Option<String>,
    },
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ListCursorHint {
    pub name: String,
    pub rows_above: Option<u32>,
}

impl Default for StartupListRestore {
    fn default() -> Self {
        Self::V1 {
            target: StartupListTarget::Unavailable,
            cursor: None,
        }
    }
}

#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StartupFolderMode {
    /// 最後に明示した復元可能な一覧。
    #[default]
    Previous,
    /// Windows のデスクトップ。
    Desktop,
    /// ユーザー指定フォルダ。無効な場合は Desktop にフォールバック。
    Specific,
    /// 実フォルダではなく、接続済みドライブ一覧を表示する。
    Drives,
    /// 実フォルダではなく、最近手動で開いた本・動画・音声の一覧を表示する。
    ReadingHistory,
}

impl<'de> serde::Deserialize<'de> for StartupFolderMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = <String as serde::Deserialize>::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "previous" => Self::Previous,
            "desktop" => Self::Desktop,
            "specific" => Self::Specific,
            "drives" => Self::Drives,
            "reading_history" => Self::ReadingHistory,
            _ => Self::Previous,
        })
    }
}

impl StartupFolderMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Previous => "前回終了した場所",
            Self::Desktop => "デスクトップ",
            Self::Specific => "指定フォルダ",
            Self::Drives => "ドライブ一覧",
            Self::ReadingHistory => "閲覧履歴",
        }
    }
}

// -----------------------------------------------------------------------
// StartupWindowState (起動時のウィンドウ状態)
// -----------------------------------------------------------------------

/// 起動直後にメインウィンドウを通常表示にするか最大化するか。
///
/// この選択は「最大化するか」だけを決める。通常ウィンドウの位置・サイズは
/// どの値でも `window_pos` / `window_size` から復元する。最大化を解いたときに
/// 戻る先がその矩形なので、両者を 1 つの値に同居させてはいけない (§1.116 / §1.115)。
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StartupWindowState {
    /// 前回終了時が最大化だったなら最大化で起動する。Windows の一般的な挙動に合わせた既定。
    ///
    /// v3.2.0 から更新した利用者の設定にはこの field 自体が無く、最大化 flag も
    /// 未記録 (= false) なので、更新直後の初回起動は通常ウィンドウのまま。次に
    /// 最大化して終了したときから効き始める。
    #[default]
    RememberLast,
    /// 常に通常ウィンドウで起動する。v3.2.0 までの振る舞い。
    Normal,
    /// 常に最大化で起動する。
    Maximized,
}

impl<'de> serde::Deserialize<'de> for StartupWindowState {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = <String as serde::Deserialize>::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "normal" => Self::Normal,
            "maximized" => Self::Maximized,
            "remember_last" => Self::RememberLast,
            _ => Self::default(),
        })
    }
}

impl StartupWindowState {
    pub fn label(self) -> &'static str {
        match self {
            Self::RememberLast => "前回終了時の状態",
            Self::Normal => "通常ウィンドウ",
            Self::Maximized => "最大化",
        }
    }
}

/// 起動時に最大化するかを決める。`last_exit_maximized` は前回終了時の
/// 最大化 flag (`Settings::window_maximized`)。
pub fn resolve_startup_maximized(state: StartupWindowState, last_exit_maximized: bool) -> bool {
    match state {
        StartupWindowState::Normal => false,
        StartupWindowState::Maximized => true,
        StartupWindowState::RememberLast => last_exit_maximized,
    }
}

// -----------------------------------------------------------------------
// Settings
// -----------------------------------------------------------------------

pub const DOWNSCALE_SMOOTHING_PERCENT_MIN: u32 = 0;
pub const DOWNSCALE_SMOOTHING_PERCENT_MAX: u32 = 100;
pub const DOWNSCALE_SMOOTHING_PERCENT_STEP: u32 = 10;

pub fn sanitize_downscale_smoothing_percent(percent: u32) -> u32 {
    let clamped = percent.clamp(
        DOWNSCALE_SMOOTHING_PERCENT_MIN,
        DOWNSCALE_SMOOTHING_PERCENT_MAX,
    );
    ((clamped + DOWNSCALE_SMOOTHING_PERCENT_STEP / 2) / DOWNSCALE_SMOOTHING_PERCENT_STEP)
        * DOWNSCALE_SMOOTHING_PERCENT_STEP
}

pub fn downscale_smoothing_blur_factor(percent: u32) -> f32 {
    1.0 + sanitize_downscale_smoothing_percent(percent) as f32 * 0.003
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimeUpscaleSourceLimit {
    Px2048,
    #[default]
    Px4096,
    Unlimited,
}

impl AnimeUpscaleSourceLimit {
    pub const ALL: [Self; 3] = [Self::Px2048, Self::Px4096, Self::Unlimited];

    pub fn max_long_edge(self) -> Option<u32> {
        match self {
            Self::Px2048 => Some(2048),
            Self::Px4096 => Some(4096),
            Self::Unlimited => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Px2048 => "2048px",
            Self::Px4096 => "4096px",
            Self::Unlimited => "制限なし",
        }
    }
}

/// Final scaling owner for native video presentation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoScaleFilter {
    /// Keep the source-resolution swap chain and let DirectComposition scale it.
    OsDefault,
    /// Resolve source pixels to the physical display rectangle with Lanczos3.
    ///
    /// The default since the reducing case was measured on hardware: a 4K video
    /// in a smaller window moires under DirectComposition and does not here, at
    /// a cost that dropped no frames.
    #[default]
    Standard,
    /// NVIDIA Image Scaling while enlarging; Lanczos3 while reducing.
    Sharp,
    /// Nearest-neighbour while enlarging; Lanczos3 while reducing.
    Nearest,
    /// Anime4K CNN x2 while enlarging; Lanczos3 while reducing.
    Anime,
}

impl VideoScaleFilter {
    pub const ALL: [Self; 5] = [
        Self::OsDefault,
        Self::Standard,
        Self::Nearest,
        Self::Sharp,
        Self::Anime,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::OsDefault => "OS に任せる",
            Self::Standard => "標準（補間あり）",
            Self::Sharp => "シャープ拡大",
            Self::Nearest => "ニアレスト（補間なし）",
            Self::Anime => "アニメ塗り拡大",
        }
    }

    pub const fn perf_name(self) -> &'static str {
        match self {
            Self::OsDefault => "os_default",
            Self::Standard => "standard",
            Self::Sharp => "sharp",
            Self::Nearest => "nearest",
            Self::Anime => "anime",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::OsDefault => Self::Standard,
            Self::Standard => Self::Nearest,
            Self::Nearest => Self::Sharp,
            Self::Sharp => Self::Anime,
            Self::Anime => Self::OsDefault,
        }
    }
}

/// Carrier for post-filter variants that released builds cannot deserialize.
///
/// Settings persistence writes only old variants into `AdjustParams::post_filter` and records
/// newer choices here. Add one boolean per future variant so an older build can continue to
/// ignore this whole field without parsing another enum.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct PostFilterDowngradeStash {
    #[serde(default)]
    sharp_upscale: bool,
    #[serde(default)]
    anime_upscale: bool,
    #[serde(default)]
    pixel_art_upscale: bool,
}

impl PostFilterDowngradeStash {
    fn stash_for_persist(&mut self, params: &mut crate::adjustment::AdjustParams) {
        self.sharp_upscale = matches!(
            params.post_filter,
            crate::adjustment::PostFilter::UpscaleSharp
        );
        self.anime_upscale = matches!(
            params.post_filter,
            crate::adjustment::PostFilter::UpscaleAnime
        );
        self.pixel_art_upscale = matches!(
            params.post_filter,
            crate::adjustment::PostFilter::UpscalePixelArt
        );
        if self.sharp_upscale || self.anime_upscale || self.pixel_art_upscale {
            params.post_filter = crate::adjustment::PostFilter::None;
        }
    }

    fn restore_after_load(&mut self, params: &mut crate::adjustment::AdjustParams) {
        let anime_upscale = std::mem::take(&mut self.anime_upscale);
        let sharp_upscale = std::mem::take(&mut self.sharp_upscale);
        let pixel_art_upscale = std::mem::take(&mut self.pixel_art_upscale);
        if anime_upscale {
            params.post_filter = crate::adjustment::PostFilter::UpscaleAnime;
        } else if sharp_upscale {
            params.post_filter = crate::adjustment::PostFilter::UpscaleSharp;
        } else if pixel_art_upscale {
            params.post_filter = crate::adjustment::PostFilter::UpscalePixelArt;
        }
    }
}

/// お気に入り単位で記憶する表示状態。
///
/// ここに含める項目は利用者仕様で固定されている。詳細一覧の列構成やツールチップなど、
/// 全場所で共有する設定を追加してはならない。
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FavoriteViewState {
    pub grid_view_mode: GridViewMode,
    /// 画面上の列数。利用者から見た「サムネイルサイズ」はこれで決まる。
    /// デコード解像度 (`Settings::thumb_px`) は画質の設定なので、全場所で共通のまま。
    pub grid_cols: usize,
    pub thumb_aspect: ThumbAspect,
    pub thumb_aspect_auto: bool,
    pub grid_display_order: GridDisplayOrder,
    pub sort_order: SortOrder,
    pub default_spread_mode: SpreadMode,
    pub default_reading_flow: ReadingFlow,
    /// Missing legacy wire value inherits the current common setting. Explicit
    /// both-axis disabled is represented by Some(FullscreenSpecifiedScale { .. }).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen_specified_scale: Option<FullscreenSpecifiedScale>,
}

impl FavoriteViewState {
    pub(crate) fn from_settings(settings: &Settings) -> Self {
        Self {
            grid_view_mode: settings.grid_view_mode,
            grid_cols: settings.grid_cols,
            thumb_aspect: settings.thumb_aspect,
            thumb_aspect_auto: settings.thumb_aspect_auto,
            grid_display_order: settings.grid_display_order.clone(),
            sort_order: settings.sort_order,
            default_spread_mode: settings.default_spread_mode,
            default_reading_flow: settings.default_reading_flow,
            fullscreen_specified_scale: Some(settings.fullscreen_specified_scale),
        }
    }

    pub(crate) fn apply_to_settings(&self, settings: &mut Settings) {
        settings.grid_view_mode = self.grid_view_mode;
        settings.grid_cols = self.grid_cols;
        settings.thumb_aspect = self.thumb_aspect;
        settings.thumb_aspect_auto = self.thumb_aspect_auto;
        settings.grid_display_order = self.grid_display_order.clone();
        settings.sort_order = self.sort_order;
        settings.default_spread_mode = self.default_spread_mode;
        settings.default_reading_flow = self.default_reading_flow;
        settings.fullscreen_specified_scale = self
            .fullscreen_specified_scale
            .unwrap_or_else(|| settings.common_fullscreen_specified_scale());
        settings.fullscreen_specified_scale.sanitize();
    }
}

/// 現在 `Settings` の表示フィールドへ適用しているお気に入り overlay。
///
/// `common` が永続化すべき共通値の正本であり、`Settings::save_internal` は必ずこちらを
/// 書き出す。viewer context の切替時はいったん共通値へ戻してから次の overlay を適用する。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FavoriteViewOverlay {
    pub(crate) favorite_id: Uuid,
    pub(crate) common: FavoriteViewState,
}

/// Physical audio routing is local to this PC and is not transferred.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AudioOutputMode {
    #[default]
    Shared,
    WasapiExclusive,
    Asio,
}

#[cfg(test)]
mod audio_output_settings_tests {
    use super::{AudioOutputMode, Settings};

    #[test]
    fn old_settings_default_to_shared_windows_default_output() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.audio_output_mode, AudioOutputMode::Shared);
        assert!(settings.audio_output_device_id.is_none());
        assert!(settings.audio_output_device_label.is_empty());
        assert!(settings.audio_output_sample_rate.is_none());
    }

    #[test]
    fn audio_output_settings_roundtrip_including_unavailable_asio() {
        for mode in [
            AudioOutputMode::Shared,
            AudioOutputMode::WasapiExclusive,
            AudioOutputMode::Asio,
        ] {
            let settings = Settings {
                audio_output_mode: mode,
                audio_output_device_id: Some("endpoint-or-driver".to_owned()),
                audio_output_device_label: "output".to_owned(),
                audio_output_sample_rate: Some(96_000),
                ..Settings::default()
            };
            let loaded: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(loaded.audio_output_mode, mode);
            assert_eq!(
                loaded.audio_output_device_id,
                settings.audio_output_device_id
            );
            assert_eq!(
                loaded.audio_output_device_label,
                settings.audio_output_device_label
            );
            assert_eq!(loaded.audio_output_sample_rate, Some(96_000));
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(remote = "Settings")]
pub struct Settings {
    #[serde(default)]
    pub audio_output_mode: AudioOutputMode,
    #[serde(default)]
    pub audio_output_device_id: Option<String>,
    #[serde(default)]
    pub audio_output_device_label: String,
    #[serde(default)]
    pub audio_output_sample_rate: Option<u32>,
    /// OS-global board shortcuts are preferences, separate from the application keymap.
    #[serde(default)]
    pub(crate) ref_board_hotkeys: crate::ref_board::hotkey_preferences::RefBoardHotkeys,
    #[serde(default = "default_true")]
    pub(crate) ref_board_history_enabled: bool,
    #[serde(default = "default_true")]
    pub(crate) ref_board_border_enabled: bool,
    #[serde(default)]
    pub(crate) ref_board_history_dir: Option<PathBuf>,
    #[serde(default)]
    pub(crate) ref_board_hotkey_hint_shown: bool,
    #[serde(default = "default_grid_cols")]
    pub grid_cols: usize,
    #[serde(default)]
    pub grid_view_mode: GridViewMode,
    #[serde(default)]
    pub grid_click_selection_mode: GridClickSelectionMode,
    #[serde(default)]
    pub grid_open_selected_item_on_click: bool,
    #[serde(default)]
    pub grid_background_double_click_parent: bool,
    #[serde(default)]
    pub grid_cursor_wrap: bool,
    #[serde(default)]
    pub details_sort_key: DetailsSortKey,
    /// v2.5.0 が知らない `DetailsSortKey::PageCount` の保存用キャリア。
    /// 保存時だけ旧版が読める `Toolbar` へ退避し、読み込み後に戻す。
    #[serde(default)]
    pub(crate) details_page_count_sort_stash: bool,
    /// 旧版が知らない `DetailsSortKey::Place` の保存用キャリア。
    #[serde(default)]
    pub(crate) details_place_sort_stash: bool,
    #[serde(default = "default_details_sort_ascending")]
    pub details_sort_ascending: bool,
    #[serde(default)]
    pub details_size_display_mode: DetailsSizeDisplayMode,
    #[serde(default)]
    pub details_timestamp_show_seconds: bool,
    #[serde(default)]
    pub details_row_style: DetailsRowStyle,
    /// 詳細一覧の名前列だけに適用するカテゴリ色。既存設定の欠落は既定 ON。
    #[serde(default)]
    pub details_name_colors: crate::details_name_colors::DetailsNameColors,
    /// サムネイルのフォルダ背景。欠落時は既定 OFF、色は無効中も保持する。
    #[serde(default)]
    pub folder_cell_background: crate::folder_cell_background::FolderCellBackground,
    #[serde(default)]
    pub details_column_order: Vec<DetailsColumnId>,
    #[serde(default)]
    pub details_column_widths: Vec<DetailsColumnWidth>,
    /// v3.4.0 が知らない `DetailsColumnId::RatedAt` を既存の列幅配列へ保存しないための
    /// 専用キャリア。追加フィールドは旧版に無視されるので、列幅だけを安全に保持できる。
    #[serde(default)]
    pub details_rated_at_width: Option<f32>,
    #[serde(default)]
    pub details_applied_at_width: Option<f32>,
    /// v2.5.0 が知らないページ数列の位置・幅を、旧版が無視できる未知フィールドへ退避する。
    #[serde(default)]
    pub(crate) details_page_count_column_index_stash: Option<usize>,
    #[serde(default)]
    pub(crate) details_page_count_column_width_stash: Option<f32>,
    /// 旧版が知らない場所列の位置・幅を、旧版が無視する追加フィールドへ退避する。
    #[serde(default)]
    pub(crate) details_place_column_index_stash: Option<usize>,
    #[serde(default)]
    pub(crate) details_place_column_width_stash: Option<f32>,
    #[serde(default)]
    pub(crate) details_selection_bar_place_column_index_stash: Option<usize>,
    #[serde(default)]
    pub(crate) details_selection_bar_place_column_width_stash: Option<f32>,
    #[serde(default = "default_true")]
    pub details_show_preview: bool,
    #[serde(default = "default_true")]
    pub details_show_rating: bool,
    #[serde(default = "default_true")]
    pub details_show_rated_at: bool,
    #[serde(default = "default_true")]
    pub details_show_applied_at: bool,
    #[serde(default = "default_true")]
    pub details_show_tags: bool,
    #[serde(default = "default_true")]
    pub details_show_kind: bool,
    #[serde(default = "default_true")]
    pub details_show_page_count: bool,
    #[serde(default)]
    pub details_show_place: bool,
    #[serde(default = "default_true")]
    pub details_show_size: bool,
    #[serde(default = "default_true")]
    pub details_show_modified: bool,
    #[serde(default)]
    pub details_show_created: bool,
    #[serde(default = "default_true")]
    pub details_show_state: bool,
    #[serde(default)]
    pub details_show_image_dimensions: bool,
    #[serde(default)]
    pub details_show_video_duration: bool,
    #[serde(default)]
    pub details_show_video_dimensions: bool,
    #[serde(default)]
    pub details_show_video_codec: bool,
    /// 名前列の幅を自動調整する (= 残り幅を埋める)。`false` で `details_name_width`
    /// を固定幅として使い、横スクロールで全列を確認できる。既定 `true` (従来挙動)。
    #[serde(default = "default_true")]
    pub details_name_width_auto: bool,
    /// 固定幅モード時の名前列幅 (px)。`details_name_width_auto` が `false` のときだけ参照。
    #[serde(default = "default_details_name_width")]
    pub details_name_width: f32,
    /// 詳細表示中の下部情報バーが参照する列設定。
    #[serde(default)]
    pub details_selection_bar_mode: DetailsSelectionBarMode,
    /// 詳細表示中の下部情報バー専用の列順。空なら既定順。
    #[serde(default)]
    pub details_selection_bar_column_order: Vec<DetailsColumnId>,
    /// 詳細表示中の下部情報バー専用の列幅。
    #[serde(default)]
    pub details_selection_bar_column_widths: Vec<DetailsColumnWidth>,
    /// 下部情報バー側の ★設定時刻列幅も、v3.4.0 が読む既存配列から分離して保存する。
    #[serde(default)]
    pub details_selection_bar_rated_at_width: Option<f32>,
    #[serde(default)]
    pub details_selection_bar_applied_at_width: Option<f32>,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_preview: bool,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_rating: bool,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_rated_at: bool,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_applied_at: bool,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_tags: bool,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_kind: bool,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_page_count: bool,
    #[serde(default)]
    pub details_selection_bar_show_place: bool,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_size: bool,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_modified: bool,
    #[serde(default)]
    pub details_selection_bar_show_created: bool,
    #[serde(default = "default_true")]
    pub details_selection_bar_show_state: bool,
    #[serde(default)]
    pub details_selection_bar_show_image_dimensions: bool,
    #[serde(default)]
    pub details_selection_bar_show_video_duration: bool,
    #[serde(default)]
    pub details_selection_bar_show_video_dimensions: bool,
    #[serde(default)]
    pub details_selection_bar_show_video_codec: bool,
    /// 専用設定で名前列を残り幅へ自動調整するか。
    #[serde(default = "default_true")]
    pub details_selection_bar_name_width_auto: bool,
    /// 専用設定の固定幅モード時に使う名前列幅 (px)。
    #[serde(default = "default_details_name_width")]
    pub details_selection_bar_name_width: f32,
    #[serde(default)]
    pub facet_filter: FacetFilter,
    /// ユーザーが手動で選んだ比率。Auto モードでも **書き換えない**
    /// (= Manual に戻したときに直前の手動値が復活するよう保持)。
    /// Auto 未確定時の effective 値ではない (= `App::effective_thumb_aspect` 参照)。
    #[serde(default)]
    pub thumb_aspect: ThumbAspect,
    /// 比率の自動選択モード。`true` でフォルダ内容に合わせて自動切替。
    /// デフォルト `false` (既存ユーザー保護)。詳細: [docs/auto-thumb-aspect-plan.md](../../docs/auto-thumb-aspect-plan.md)
    #[serde(default)]
    pub thumb_aspect_auto: bool,
    #[serde(default)]
    pub favorites: Vec<FavoriteEntry>,
    /// 環境設定で編集する固定のコピー／移動先。Vec の順序が表示順。
    #[serde(default)]
    pub file_organize_destinations: Vec<FileOrganizeDestination>,
    /// お気に入り配下へ入ったとき、そのお気に入り専用の表示状態を適用・自動更新する。
    /// 既定 OFF。保存済みの専用状態は OFF にしても削除しない。
    #[serde(default)]
    pub remember_favorite_view_state: bool,
    /// 現在適用中のお気に入りと、永続化すべき共通表示状態。
    /// DB / JSON には出さず、実行時の overlay としてだけ保持する。
    #[serde(skip)]
    pub(crate) favorite_view_overlay: Option<FavoriteViewOverlay>,
    /// 任意の複数実フォルダを横断して本コンテナを表示する保存済みビュー。
    #[serde(default)]
    pub smart_folders: Vec<SmartFolderDefinition>,
    #[serde(default)]
    pub last_folder: Option<PathBuf>,
    /// Missing only for released settings awaiting their one-time legacy projection.
    #[serde(default)]
    pub startup_list_restore: Option<StartupListRestore>,
    #[serde(default)]
    pub startup_folder_mode: StartupFolderMode,
    #[serde(default)]
    pub startup_folder_path: Option<PathBuf>,
    /// 前回終了時に選んでいた項目を、同じ場所を開き直したときに選び直す。
    ///
    /// 既定 ON。フィールドの無い旧設定を読むと `default_true` が入るので、更新した
    /// 利用者も自動で ON になる。
    #[serde(default = "default_true")]
    pub restore_last_cursor: bool,
    /// 通常の実フォルダへ入るとき、同セッションの一覧位置を復元する。
    /// 起動時の明示カーソル、同じ一覧の再読み込み、本の読書位置とは独立。
    #[serde(default = "default_true")]
    pub restore_folder_cursor_on_revisit: bool,
    /// 前回終了時に選んでいた項目の**名前**。`last_folder` と対で意味を持つので、
    /// 保存も破棄も `last_folder` を書ける文脈かどうかで決める (`App::on_exit_inner`)。
    /// パスではなく名前なのは、既存の `select_after_load` と同じ照合規則に乗るため。
    #[serde(default)]
    pub last_cursor_name: Option<String>,
    /// そのカーソルが、画面の一番上の行から**何行下**にあったか。
    ///
    /// スクロール位置そのもの (pt) を保存しない。ウィンドウ幅や列数が変わると同じ pt が
    /// 別の行を指すので、**現在のレイアウトで計算し直せる形**で持つ。復元は
    /// `App::apply_scroll_to_selected` が現在の列数と行高から行う。
    #[serde(default)]
    pub last_cursor_rows_above: Option<u32>,
    /// 旧形式 (〜v1.5.0) のグローバルな最近開いたフォルダ一覧。v1.6.0 で A/B
    /// スロット別 (`quick_folder_recent_folders`) へ移行したが、初回移行のシード元 +
    /// 旧バージョンへのダウングレード互換のため残し、主スロット A の一覧を書き戻す。
    #[serde(default)]
    pub recent_folders: Vec<PathBuf>,
    /// A/B クイックフォルダごとの最近開いたフォルダ一覧 (v1.6.0+)。
    #[serde(default = "default_quick_folder_recent_folders")]
    pub quick_folder_recent_folders: [Vec<PathBuf>; 2],
    /// 検索欄ごとに実行済みの検索語を PC 内へ保存する。オフは履歴が空の状態。
    #[serde(default = "default_true")]
    pub save_search_input_history: bool,
    #[serde(default)]
    pub search_input_history: SearchInputHistory,
    #[serde(default = "default_quick_folder_slots")]
    pub quick_folder_slots: [Option<PathBuf>; 2],
    /// Accepted A/B workspace. Missing in older settings means A; explicit None
    /// keeps startup navigation outside both workspaces.
    #[serde(default = "default_active_quick_folder_slot")]
    pub active_quick_folder_slot: Option<QuickFolderSlotId>,
    /// A/B クイックフォルダごとに保持するドライブ別の最後の場所。
    /// キーは `"C:"` のような大文字ドライブ表記。
    #[serde(default = "default_quick_folder_drive_current_dirs")]
    pub quick_folder_drive_current_dirs: [BTreeMap<String, PathBuf>; 2],
    /// 通常ウィンドウの左上座標 (outer rect)。最大化中は更新しないので、
    /// 最大化を解いたときに戻る矩形として残る。
    #[serde(default)]
    pub window_pos: Option<[f32; 2]>,
    /// 通常ウィンドウのサイズ (inner rect)。`window_pos` と同じく最大化中は更新しない。
    #[serde(default)]
    pub window_size: Option<[f32; 2]>,
    /// 前回終了時 (トレイ退避を含む) に最大化していたか。`window_pos` /
    /// `window_size` とは**別に**持つ: 1 つの矩形へ最大化状態を畳み込むと、
    /// 復元先が最大化サイズで潰れて戻れなくなる (detached 側の §1.115 と同じ根)。
    #[serde(default)]
    pub window_maximized: bool,
    /// Keep the main and viewer host windows above other applications when requested.
    #[serde(default)]
    pub always_on_top: bool,
    /// 起動時にメインウィンドウを最大化するか。既定は従来どおり通常ウィンドウ。
    #[serde(default)]
    pub startup_window_state: StartupWindowState,
    #[serde(default)]
    pub parallelism: Parallelism,
    #[serde(default = "default_raw_develop_parallelism")]
    pub raw_develop_parallelism: u8,
    #[serde(default)]
    pub raw_brightness: crate::raw::RawBrightness,
    /// PDF worker pool のプロセス数。変更は次回起動時に反映される。
    #[serde(default = "default_pdf_worker_count")]
    pub pdf_worker_count: u32,
    /// フルサイズ表示時の後方先読み枚数（現在位置より前）
    #[serde(default = "default_prefetch_back")]
    pub prefetch_back: usize,
    /// フルサイズ表示時の前方先読み枚数（現在位置より後）
    #[serde(default = "default_prefetch_forward")]
    pub prefetch_forward: usize,
    /// Ctrl+↑↓ フォルダ移動時に画像なしフォルダをスキップする最大回数（1〜10）
    #[serde(default = "default_folder_skip_limit")]
    pub folder_skip_limit: usize,
    /// Hidden 属性のファイル / フォルダを一覧に表示する。Hidden + System は常に非表示。
    #[serde(default)]
    pub show_hidden_files: bool,
    /// サムネイルグリッドのソート順
    #[serde(default)]
    pub sort_order: SortOrder,
    /// ★1〜★5 のレーティング一覧で共通に使うソート順。
    #[serde(default)]
    pub rating_view_sort: crate::rating_view::RatingViewSort,
    /// タグ検索結果だけに適用する並び順。通常一覧とは独立して保存する。
    #[serde(default)]
    pub tag_view_sort: crate::tag_view::TagViewSort,
    /// 絞り込みバーのタグ候補の並び順。絞り込み条件とは独立して保存する。
    #[serde(default)]
    pub facet_tag_sort: FacetTagSort,
    #[serde(default)]
    pub rating_sort_unrated_position: crate::rating_sort::RatingSortUnratedPosition,
    /// サブフォルダ展開ビューでフォルダ境界を優先するか。
    #[serde(default)]
    pub subfolder_expansion_order: SubfolderExpansionOrder,
    /// サブ展開の走査起点から何階層下まで読むか。0 は起点だけ、40 は UI 上の
    /// 「無制限」かつ reparse point loop 対策を兼ねる従来の実効上限。
    #[serde(default = "default_subfolder_expansion_max_depth")]
    pub subfolder_expansion_max_depth: u32,
    /// サブ展開の走査時に収集する種類。空集合は全種類。
    #[serde(default)]
    pub subfolder_expansion_filter_kinds: std::collections::BTreeSet<FacetItemKind>,
    /// サブ展開の走査時にファイルへ適用する更新日条件。
    #[serde(default)]
    pub subfolder_expansion_filter_date_preset: Option<FacetDatePreset>,
    /// サブ展開の走査時にファイルへ適用するサイズ条件。
    #[serde(default)]
    pub subfolder_expansion_filter_size_preset: Option<FacetSizePreset>,
    /// 実フォルダ / アーカイブ類 / 画像 / 動画・音声を 4 行へ割り当てる表示順。
    /// 同じ行は `sort_order` で混在ソートし、空行は表示時に読み飛ばす。
    #[serde(default)]
    pub grid_display_order: GridDisplayOrder,
    /// 動画サムネイルを示す目印。既定は従来どおり中央の再生アイコン。
    #[serde(default)]
    pub video_thumbnail_indicator: VideoThumbnailIndicator,
    /// 一覧の動画セルにマウスを止めると、音声なしでプレビュー再生する。
    #[serde(default = "default_true")]
    pub thumb_video_hover_preview: bool,
    /// 音声の代表画像に重ねる目印。無画像時の音楽アイコンは常に表示する。
    #[serde(default)]
    pub audio_thumbnail_indicator: AudioThumbnailIndicator,
    /// ファイル名 prefix スタック (v2.0.0) のグループ化区切り文字。既定 '_'。
    /// 例: '_' のとき "12345678_p0.jpg" は prefix "12345678" でまとまる
    /// (docs/filename-stack-plan.md)。スタックモードの ON/OFF 自体は永続化しない。
    /// 通常のフォルダ間では維持し、再起動後は引き継がない。区切り文字はここに保存する。
    #[serde(default = "default_stack_separator")]
    pub stack_separator: char,
    /// ファイル名スタックのグループ分けをユーザー定義 Rhai スクリプトで行うか。
    /// false のとき `stack_separator` の組み込みルール。true のとき
    /// `<data_dir>/stack_rules.rhai` (無ければ内蔵既定) を使う
    /// (docs/filename-stack-scripting-plan.md)。
    #[serde(default)]
    pub stack_script_enabled: bool,
    /// 操作スクリプトを読み込むか。環境設定の下書きからOKで確定するローカル実行許可。
    #[serde(default)]
    pub operation_script_enabled: bool,
    /// 第三者のスクリプトについての初回説明を確認済みか。有効化と同じ下書きでOK時に確定。
    #[serde(default)]
    pub operation_script_notice_confirmed: bool,
    /// サムネイルキャッシュの長辺ピクセル数
    #[serde(default = "default_thumb_px")]
    pub thumb_px: u32,
    /// テキスト注釈 (Ctrl+T) 編集中のプレビュー解像度の分母 (1=原寸 / 2 / 4 / 8)。下げると
    /// 編集中の合成 + GPU upload コストが 1/N² になりドラッグがスムーズになる (R2 perf)。
    /// 表示プレビューだけ縮小し、保存/コピー/比較/書き出しはフル解像度のまま。
    #[serde(default = "default_text_preview_scale")]
    pub text_preview_scale: u32,
    /// テキスト注釈オブジェクト移動時に、他オブジェクトの端・中央・等間隔位置へ
    /// 吸着してスマートガイドを表示するか。既存動作を維持するため既定 ON。
    #[serde(default = "default_true")]
    pub text_smart_snap_enabled: bool,
    /// サムネイルキャッシュの WebP 品質 (1–100)
    #[serde(default = "default_thumb_quality")]
    pub thumb_quality: u8,
    /// サムネイルキャッシュ生成ポリシー（段階 C）
    #[serde(default)]
    pub cache_policy: CachePolicy,
    /// 本の中のページは寸法だけ記録し、表紙のサムネイルだけ保存する (RAW ページを除く)。
    #[serde(default)]
    pub cache_book_cover_only: bool,
    /// Auto モード: `decode + display` がこの値以上のファイルをキャッシュ対象にする（ms, 10-100）
    #[serde(default = "default_cache_threshold_ms")]
    pub cache_threshold_ms: u32,
    /// Auto モード: このサイズ以上のファイルは無条件でキャッシュ対象にする（bytes）
    #[serde(default = "default_cache_size_threshold_bytes")]
    pub cache_size_threshold_bytes: u64,
    /// Auto モード: 動画ファイルを無条件でキャッシュ対象にする
    #[serde(default = "default_true")]
    pub cache_videos_always: bool,
    /// Auto モード: 既存 .webp ファイルを無条件でキャッシュ対象にする（デコードが重いため）
    #[serde(default = "default_true")]
    pub cache_webp_always: bool,
    /// Auto モード: PDF ページを無条件でキャッシュ対象にする（PDFium レンダリングが重いため）
    #[serde(default = "default_true")]
    pub cache_pdf_always: bool,
    /// Auto モード: ZIP 内画像を無条件でキャッシュ対象にする（解凍+デコードの二重コスト）
    #[serde(default = "default_true")]
    pub cache_zip_always: bool,
    /// 非破壊編集結果をグリッド用プレビューとして永続キャッシュする。
    /// 元画像・編集 DB は変更せず、派生 WebP だけを保持する。
    #[serde(default = "default_true")]
    pub edit_preview_cache_enabled: bool,
    /// 編集プレビューキャッシュの容量上限 (bytes)。有効時は LRU で古い順に削除する。
    #[serde(default = "default_edit_preview_cache_max_bytes")]
    pub edit_preview_cache_max_bytes: u64,
    /// 変換済みアーカイブキャッシュ (RAR / 7z / LZH → ZIP) の容量上限。
    /// 既定は 20,000 MB。0 は無制限。
    #[serde(default = "default_archive_cache_max_bytes")]
    pub archive_cache_max_bytes: u64,
    /// RAR / 7z / LZH などの変換対象アーカイブをどう扱うか。
    #[serde(default)]
    pub archive_file_handling: ArchiveFileHandling,
    /// EPUB を PDF に変換して開くときの扱い。書庫の設定からは引き継がない。
    #[serde(default)]
    pub epub_file_handling: EpubFileHandling,
    /// 旧設定互換: RAR / 7z / LZH を開くとき、確認ダイアログを省略するか。
    /// 新規 UI / 実行時判定は `archive_file_handling` を source of truth とし、
    /// この bool は古い設定の読み込み互換と旧版へ戻した場合の近似互換のために同期する。
    #[serde(default)]
    pub archive_convert_without_dialog: bool,
    /// 一括キャッシュ作成: ZIP 内の全画像をキャッシュ対象にする
    #[serde(default)]
    pub batch_cache_zip_contents: bool,
    /// お気に入り > インデックス作成ダイアログで選択されたお気に入りフォルダ。
    /// チェック状態をセッションをまたいで保存する (正規化せず元のパスで記録)。
    #[serde(default)]
    pub search_index_checks: Vec<PathBuf>,
    /// v0.8.0: 自動インデクサの速度プロファイル (docs/archive/search-metadata/search-expansion-design.md §7.5)。
    /// I/O 同時実行数 (GlobalIoSemaphore permits) を決める。
    /// 変更は次回起動時に反映 (IndexerManager::new で読まれる)。
    #[serde(default)]
    pub indexer_speed_profile: IndexerSpeedProfile,
    /// 一括キャッシュ作成: PDF 内の全ページをキャッシュ対象にする
    #[serde(default)]
    pub batch_cache_pdf_contents: bool,
    /// 段階 B: サムネイル先読みの後方ページ数（現在位置より前に保持するページ数）
    #[serde(default = "default_thumb_prev_pages")]
    pub thumb_prev_pages: u32,
    /// 段階 B: サムネイル先読みの前方ページ数（現在位置より後に保持するページ数）
    #[serde(default = "default_thumb_next_pages")]
    pub thumb_next_pages: u32,
    /// mImageViewer 全体の GPU 使用量上限 (プライマリ GPU の総 VRAM に対する %)。
    /// 0 で無制限。
    ///
    /// 一覧とフルスクリーン表示へ現在のモードに応じて内部配分し、テクスチャ保持範囲の
    /// 安全ネットにする。永続キーはリリース済みの旧名を維持する。
    #[serde(
        rename = "thumb_vram_cap_percent",
        default = "default_gpu_memory_percent"
    )]
    pub gpu_memory_percent: u32,
    /// Ordinary upscale sessions kept after requests finish (1..=5).
    #[serde(
        default = "default_ai_upscale_resident_limit",
        deserialize_with = "deserialize_ai_upscale_resident_limit"
    )]
    pub ai_upscale_resident_limit: u32,
    /// Five named rules edited in Preferences and committed together on OK.
    #[serde(default)]
    pub upscale_select_slots: crate::ai::upscale_slots::UpscaleSelectSlots,
    /// 段階 E: アイドル時にキャッシュから復元されたサムネイルを
    /// 元画像から再デコードして高画質化する。
    ///
    /// `Off`: 何もしない (キャッシュ画質のまま)
    /// `On` : スクロール停止 + 他の要求が全て完了した後、visible 範囲から順次再デコード
    #[serde(default = "default_true")]
    pub thumb_idle_upgrade: bool,
    /// 一覧のファイル名・フォルダ名だけに適用する文字サイズの倍率 (%)。
    #[serde(
        default = "default_thumb_name_font_scale_percent",
        deserialize_with = "deserialize_thumb_name_font_scale_percent"
    )]
    pub thumb_name_font_scale_percent: u32,
    /// 一覧のファイル名・フォルダ名を折り返して表示する最大行数。
    #[serde(
        default = "default_thumb_name_max_lines",
        deserialize_with = "deserialize_thumb_name_max_lines"
    )]
    pub thumb_name_max_lines: u32,
    /// 形式表示を名前の直上に置き、ファイル名に全幅を使う。
    #[serde(default)]
    pub thumb_name_prioritize_width: bool,
    /// Show filenames below image thumbnails, including images inside archives.
    #[serde(default = "default_true")]
    pub thumb_show_image_names: bool,
    /// Keep a small typed mark after the representative thumbnail loads (§1.677).
    #[serde(default = "default_thumb_show_type_icon")]
    pub thumb_show_type_icon: bool,
    /// 一覧のコンテナを代表画像の代わりに種類アイコンで表示する。
    #[serde(default)]
    pub thumb_container_icon_kinds: crate::grid_item::ContainerIconKinds,
    /// 書庫・PDF のつながった表紙から表表紙を自動で切り出す。
    #[serde(default)]
    pub thumb_cover_auto_crop: bool,
    /// 自動切り出しで表表紙の側を決める綴じ方向（横連結とは独立）。
    #[serde(default = "default_thumb_cover_auto_crop_binding")]
    pub thumb_cover_auto_crop_binding: ReadingDirection,
    /// 直下の画像を表紙にする画像フォルダの本も自動切り出しの対象にする。
    #[serde(default)]
    pub thumb_cover_auto_crop_folders: bool,
    /// サムネイル右下に動画・音声の長さを表示する。
    #[serde(default = "default_true")]
    pub thumb_show_media_duration: bool,
    /// サムネイル右下に本のページ数を表示する。
    #[serde(default = "default_true")]
    pub thumb_show_page_count: bool,
    /// 本・動画・音声のサムネイル下端に、記録済みの読書・再生位置を表示する。
    #[serde(default = "default_true")]
    pub thumb_show_resume_meter: bool,
    /// 一覧の選択情報を表示する場所。
    #[serde(default)]
    pub selection_info_display_mode: SelectionInfoDisplayMode,
    /// 選択情報にファイル名を表示する。
    #[serde(default = "default_true")]
    pub thumb_tooltip_show_filename: bool,
    /// 選択情報に画像解像度を表示する。
    #[serde(default = "default_true")]
    pub thumb_tooltip_show_image_dimensions: bool,
    /// 選択情報に動画長さを表示する。
    #[serde(default = "default_true")]
    pub thumb_tooltip_show_video_duration: bool,
    /// 選択情報に種類を表示する。
    #[serde(default)]
    pub thumb_tooltip_show_kind: bool,
    /// 選択情報に本コンテナのページ数を表示する。
    #[serde(default = "default_true")]
    pub thumb_tooltip_show_page_count: bool,
    /// 選択情報にファイルサイズを表示する。
    #[serde(default)]
    pub thumb_tooltip_show_file_size: bool,
    /// 選択情報に更新日時を表示する。
    #[serde(default)]
    pub thumb_tooltip_show_modified: bool,
    /// 選択情報に作成日時を表示する。
    #[serde(default)]
    pub thumb_tooltip_show_created: bool,
    /// 選択情報に動画解像度を表示する。
    #[serde(default)]
    pub thumb_tooltip_show_video_dimensions: bool,
    /// 選択情報に動画コーデックを表示する。
    #[serde(default)]
    pub thumb_tooltip_show_video_codec: bool,
    /// 選択情報に親フォルダ / コンテナ名を短い名前で表示する。
    #[serde(default)]
    pub thumb_tooltip_show_location: bool,
    /// 選択情報に場所をフルパスで表示する。
    #[serde(default)]
    pub thumb_tooltip_show_full_location: bool,
    /// 選択情報に閲覧履歴の最終閲覧日時を表示する。
    #[serde(default = "default_true")]
    pub thumb_tooltip_show_reading_history_last_read: bool,
    /// 選択情報に閲覧履歴の閲覧位置を表示する。
    #[serde(default = "default_true")]
    pub thumb_tooltip_show_reading_history_progress: bool,

    // ── タグ機能 (docs/archive/search-metadata/tag-feature.md) ──────────────────────────
    /// ユーザ定義のタグ一覧 (メニュー / ツールバー に表示される順)。
    #[serde(default)]
    pub tags: Vec<TagDef>,

    // ── ツールバー表示設定 ──────────────────────────────────
    /// A/B のどちらかに最後の場所の記録があるドライブをツールバーに表示する。
    #[serde(default)]
    pub show_toolbar_drives: bool,
    /// ツールバーに「お気に入り」セクションを表示する
    #[serde(default = "default_true")]
    pub show_toolbar_favorites: bool,
    /// スマートフォルダセクションのユーザー表示設定。定義 0 件時は実効非表示。
    #[serde(default = "default_true")]
    pub show_toolbar_smart_folders: bool,
    /// ツールバーに「タグ」セクションを表示する
    #[serde(default = "default_true")]
    pub show_toolbar_tags: bool,
    /// 左側の実フォルダツリーペインを表示する
    #[serde(default)]
    pub folder_tree_pane_visible: bool,
    /// 左フォルダツリーと Ctrl+上下 / Ctrl+PageUp/PageDown の並び順。
    #[serde(default)]
    pub folder_tree_sort_order: FolderTreeSortOrder,
    /// フォルダツリー左右境界位置 (ウィンドウ幅に対する比率)。
    #[serde(default = "default_folder_tree_pane_width_ratio")]
    pub folder_tree_pane_width_ratio: f32,
    /// フォルダバー (フォルダ入力行) を表示する
    #[serde(default = "default_true")]
    pub show_toolbar_folder: bool,
    #[serde(default)]
    pub show_toolbar_search_container: bool,
    #[serde(default)]
    pub show_toolbar_search_local: bool,
    #[serde(default)]
    pub show_toolbar_search_metadata: bool,
    #[serde(default)]
    pub show_toolbar_search_everything: bool,
    /// ツールバーに「ツリー」ボタンを表示する
    #[serde(default = "default_true")]
    pub show_toolbar_folder_tree_button: bool,
    /// ツールバーに EffeTune ボタンを表示する。
    #[serde(default = "default_true")]
    pub show_toolbar_effetune: bool,
    /// ツールバーに「本棚」セクションを表示する。
    #[serde(default = "default_true")]
    pub show_toolbar_bookshelf: bool,
    /// ツールバーに「コレクション」管理セクションを表示する。
    #[serde(default = "default_true")]
    pub show_toolbar_collections: bool,
    /// フォルダバーに「履歴を戻る/進む」ボタンを表示する。
    #[serde(default = "default_true")]
    pub show_address_bar_history_nav: bool,
    /// フォルダバーに A/B クイックフォルダボタンを表示する。
    #[serde(default = "default_true")]
    pub show_address_bar_quick_folders: bool,
    /// フォルダバーに「親フォルダへ」ボタンを表示する
    #[serde(default = "default_true")]
    pub show_toolbar_parent_button: bool,
    /// フォルダバーに「実際の親フォルダへ移動」ボタンを表示する (既定 OFF)。
    #[serde(default)]
    pub show_toolbar_physical_parent_button: bool,
    /// フォルダバーに「ツリー順で前のフォルダへ」ボタンを表示する (Phase 5.8)。
    /// 既定 true、Ctrl+↑ と等価。
    #[serde(default = "default_true")]
    pub show_toolbar_prev_folder: bool,
    /// フォルダバーに「ツリー順で次のフォルダへ」ボタンを表示する (Phase 5.8)。
    /// 既定 true、Ctrl+↓ と等価。
    #[serde(default = "default_true")]
    pub show_toolbar_next_folder: bool,
    /// ツールバーに「VST3 プラグイン管理」ボタン (VST テキスト) を表示する (v0.9.0)。
    /// `vst3_enabled = true` のときだけ実際にツールバーに描画される (= 二重ガード)。
    /// 既定 true。
    #[serde(default = "default_true")]
    pub show_toolbar_vst3: bool,
    /// ツールバーに「レーティングフィルタ」セクション (☆|なし 1 2 3 4 5) を表示する
    #[serde(default = "default_true")]
    pub show_toolbar_rating: bool,
    /// ツールバー下のスマートフィルタバー (絞り込み) を表示する。
    #[serde(default = "default_true")]
    pub show_toolbar_facet_filter: bool,
    /// フォルダバーに「お気に入り追加 / 設定」(♡/♥) ボタンを表示する。
    #[serde(default = "default_true")]
    pub show_address_bar_favorite_button: bool,
    /// フォルダバーに「最近開いたフォルダ」履歴メニューを表示する。
    #[serde(default = "default_true")]
    pub show_address_bar_history_menu: bool,
    /// フォルダバーに「代表サムネ固定」(📌) ボタンを表示する。左クリックで
    /// 現在の選択アイテムをフォルダ / ZIP / PDF のサムネに固定 (= toggle)、
    /// 右クリックで固定解除。既定 false。
    #[serde(default)]
    pub show_address_bar_folder_pin: bool,
    /// フォルダバーに「スタック」表示トグルボタン (v2.0.0) を表示する。同じ接頭辞の
    /// 画像を 1 つに畳む集約表示の ON/OFF。既定 true。
    #[serde(default = "default_true")]
    pub show_address_bar_stack_toggle: bool,
    /// フォルダバーに「非表示 N 件」チップを表示する。一覧へ出していない項目があることを
    /// 常時知らせる。既定 true。
    #[serde(default = "default_true")]
    pub show_address_bar_omitted_entries: bool,
    /// フォルダバーの「場所▼」に仮想ドライブ一覧を表示する。
    #[serde(default = "default_true")]
    pub show_location_drive_list: bool,
    /// フォルダバーの「場所▼」に閲覧履歴を表示する。
    #[serde(default = "default_true")]
    pub show_location_reading_history: bool,
    /// フォルダバーの「場所▼」にレーティング一覧サブメニューを表示する。
    #[serde(default = "default_true")]
    pub show_location_rating: bool,
    /// フォルダバーの「場所▼」に本棚フォルダを表示する。
    #[serde(default = "default_true")]
    pub show_location_bookshelf: bool,
    /// フォルダバーの「場所▼」と Remote Home に整理先を表示する。
    #[serde(default = "default_true")]
    pub show_location_file_organize_destinations: bool,
    /// フォルダバーの「場所▼」にデスクトップを表示する。
    #[serde(default = "default_true")]
    pub show_location_desktop: bool,
    /// フォルダバーの「場所▼」にピクチャを表示する。
    #[serde(default = "default_true")]
    pub show_location_pictures: bool,
    /// フォルダバーの「場所▼」にダウンロードを表示する。
    #[serde(default = "default_true")]
    pub show_location_downloads: bool,
    /// フォルダバーの「場所▼」にビデオを表示する。
    #[serde(default = "default_true")]
    pub show_location_videos: bool,
    /// フォルダバーの「場所▼」にミュージックを表示する。
    #[serde(default = "default_true")]
    pub show_location_music: bool,
    /// フォルダバーの「場所▼」に利用可能な各ドライブ (`C:\` など) を表示する。
    #[serde(default = "default_true")]
    pub show_location_drive_roots: bool,

    // ── エクスプローラ連携 ────────────────────────────────────
    /// リリース済み設定との読み書き互換だけのために残す旧フィールド。
    /// 現在は値にかかわらず Windows Shell 項目を常に含め、この値は動作に影響しない。
    #[serde(default = "default_true")]
    pub use_native_shell_context_menu: bool,
    /// Windows Shell 項目を mIV 項目と同じ階層へ併記する。OFF では末尾の
    /// 「Windows のメニュー」サブメニューへまとめる。
    #[serde(default)]
    pub show_windows_context_menu_inline: bool,
    /// mIV の事前判定でごみ箱へ移せる対象は、実フォルダを含まなければ削除確認を省略する。
    /// 実フォルダを含む場合と完全削除候補は常に確認を残す。
    #[serde(default)]
    pub skip_recycle_bin_delete_confirmation: bool,

    /// マウス右フリック / ゲームパッド X リングの割り当て。
    /// 入力処理とは独立した設定本体。未知 id や context 不一致は load sanitize で無効化する。
    #[serde(default)]
    pub ring_shortcuts: crate::ring_shortcut::RingShortcutSettings,

    // ── レーティングフィルタ ───────────────────────────────────
    /// レーティングフィルタ (index 0 = 未評価, 1〜5 = ★の数)。
    /// 選択された星数のアイテムのみ表示。全て true = フィルタなし。
    #[serde(default = "default_rating_filter")]
    pub rating_filter: [bool; 6],

    /// 内容の区分 (未判定・全年齢・やや注意・成人向け寄り・成人向け)。
    /// 全て true なら区分では絞り込まない。
    #[serde(default = "default_content_category_filter")]
    pub content_category_filter: [bool; 5],

    // ── EXIF 表示フィルタ ──────────────────────────────────────
    /// 非表示にする EXIF タグ名のリスト
    #[serde(default = "default_exif_hidden_tags")]
    pub exif_hidden_tags: Vec<String>,

    // ── 同名ファイル処理 ──────────────────────────────────────────
    /// 一覧生成前に適用する全体の種類設定。空の除外集合は全表示。
    #[serde(default)]
    pub file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    /// 同名の実フォルダと本を、本優先・フォルダ優先・両方表示から選ぶ。
    #[serde(default)]
    pub same_name_folder_book: crate::same_name_folder_book::SameNameFolderBookPolicy,
    /// 同名の ZIP/CBZ がある場合、RAR/7z/LZH 側をスキップする
    #[serde(default = "default_true")]
    pub skip_archive_if_zip_exists: bool,
    #[serde(default = "default_true")]
    pub skip_epub_if_pdf_exists: bool,
    /// 同名の動画・音声と画像がある場合、画像を省略する。released field 名は互換性のため保持。
    #[serde(default = "default_true")]
    pub skip_image_if_video_exists: bool,
    /// 同名の画像が複数拡張子で存在する場合、優先度の低いものをスキップする
    #[serde(default = "default_true")]
    pub skip_duplicate_images: bool,
    /// 画像拡張子の優先度リスト（先頭が最優先）
    #[serde(default = "default_image_ext_priority")]
    pub image_ext_priority: Vec<String>,

    // ── スライドショー ──────────────────────────────────────────
    /// スライドショーの切り替え間隔（秒）
    #[serde(default = "default_slideshow_interval")]
    pub slideshow_interval_secs: f32,
    /// スライドショーで画像を表示する順番。本の中は常に一覧順。
    #[serde(default)]
    pub slideshow_order: SlideshowOrder,
    /// 連結読み中スライドショーのスクロール間隔（秒）。
    #[serde(default = "default_slideshow_continuous_wait_secs")]
    pub slideshow_continuous_wait_secs: f32,
    /// 連結読み中スライドショーの1回のスクロール時間（秒）。
    #[serde(default = "default_slideshow_continuous_scroll_secs")]
    pub slideshow_continuous_scroll_secs: f32,
    /// 連結読み中スライドショーの1回のスクロール量（画面幅/高さに対する %）。
    #[serde(default = "default_slideshow_continuous_scroll_percent")]
    pub slideshow_continuous_scroll_percent: u32,
    /// スライドショーがフォルダ末尾に到達したときの動作。
    /// 新規フィールド (serde default = LoopFolder = 旧来挙動) なので移行不要。
    #[serde(default)]
    pub slideshow_end_action: SlideshowEndAction,

    // パラパラ再生は未リリースの追加項目。旧設定は serde の既定値で補う。
    #[serde(default = "default_flipbook_fps")]
    pub flipbook_fps: u32,
    #[serde(default)]
    pub(crate) flipbook_mode: crate::flipbook::model::FlipbookMode,
    #[serde(default)]
    pub(crate) flipbook_order: crate::flipbook::model::FlipbookOrder,
    #[serde(default)]
    pub(crate) flipbook_export_options: Option<crate::flipbook::export_model::ExportOptions>,

    // ── クリップボード取り込み ──────────────────────────────────
    /// 起動中の画像コピーを自動保存する。既定 OFF。
    #[serde(default)]
    pub clipboard_capture_image_enabled: bool,
    /// HTML コピー内の画像を選んで保存する監視。S2 で UI に公開する。
    #[serde(default)]
    pub clipboard_capture_html_enabled: bool,
    /// HTML 選択ダイアログの短辺フィルター (px)。既定 100。
    #[serde(default = "default_clipboard_capture_min_short_side_px")]
    pub clipboard_capture_min_short_side_px: u32,
    /// None は capture::default_output_dir()/clipboard。保存まで作成しない。
    #[serde(default)]
    pub clipboard_capture_output_dir: Option<PathBuf>,

    #[serde(default)]
    pub browser_integration_enabled: bool,
    #[serde(default)]
    pub browser_view_output_dir: Option<PathBuf>,

    // ── キャプチャ保存 ──────────────────────────────────────────
    /// Ctrl+S キャプチャ保存先。None のときは OS の Pictures/mimageviewer を使う。
    #[serde(default)]
    pub capture_output_dir: Option<PathBuf>,
    /// Ctrl+S キャプチャ保存形式。
    #[serde(default)]
    pub capture_format: crate::capture::CaptureFormat,
    /// 出力ごとに「どこまで焼くか」。
    ///
    /// 同じ画像でも出力先によって欲しい段が違うので、**機能ごとに持つ**。既定が機能ごとに
    /// 違う以上、単一の設定では表せない。正本は
    /// [docs/bake-stage-unification-plan.md](../docs/bake-stage-unification-plan.md)。
    ///
    /// 既定は現行の挙動をそのまま:
    /// 製本と外部ツールは「編集まで」(後から加工する前提の出力)、
    /// <kbd>Ctrl+E</kbd> は 1 枚も一括も「表示用補正まで」(同じキーなので既定を揃える)。
    #[serde(default)]
    pub bake_stage_book: crate::bake_stage::BakeStage,
    #[serde(default = "default_bake_stage_export")]
    pub bake_stage_export: crate::bake_stage::BakeStage,
    #[serde(default = "default_bake_stage_export")]
    pub bake_stage_export_batch: crate::bake_stage::BakeStage,
    #[serde(default)]
    pub bake_stage_external_tool: crate::bake_stage::BakeStage,
    /// 編集を反映したクリップボード画像の段。単枚 Ctrl+E と同じ段を既定とする。
    #[serde(default = "default_bake_stage_clipboard")]
    pub bake_stage_clipboard: crate::bake_stage::BakeStage,
    /// 製本の本棚ルート。None のときは OS の Pictures/mimageviewer/books を使う。
    #[serde(default)]
    pub book_root: Option<PathBuf>,
    /// 製本でページ追加先にする本名。
    #[serde(default = "default_active_book_name")]
    pub active_book_name: String,
    /// ツールバーの本棚セクションにボタンとして固定表示する本名のリスト (表示順)。
    /// 本は本棚ルート直下のフォルダ名で識別する (UUID なし)。v2.0.0。
    #[serde(default)]
    pub pinned_books: Vec<String>,

    // ── 隠蔽加工 (Concealment) ─────────────────────────────────
    //
    // Phase 1 で導入。詳細仕様は docs/conceal-feature-plan.md §8.1。
    // 全フィールド `serde(default)` 付き ⇒ 既存の settings.db / settings.json を
    // 新コードで開いても安全 (= 欠落フィールドは型のデフォルト値で埋まる)。
    //
    /// 3 ツール共通の顔検出設定 (新規キー、移行不要)。
    /// Box は App 内の Settings を小さく保つため。保存するキー・値の形は変えない。
    #[serde(default)]
    pub mask_detect: Box<MaskDetectSettings>,
    /// 隠蔽加工の現在の処理タイプ。モード内 `T` キーで切替、終了後も維持。
    #[serde(default)]
    pub conceal_type: crate::conceal::ConcealType,
    /// モザイクタイルサイズの指定方式 (LongEdgeRatio / FixedPx)。
    #[serde(default)]
    pub conceal_mosaic_tile_mode: crate::conceal::TileSizeMode,
    /// モザイクタイルの境界処理 (Opaque / Translucent / MaskShape)。
    #[serde(default)]
    pub conceal_mosaic_boundary: crate::conceal::MosaicBoundary,
    /// 白塗り / 黒塗りの不透明度 (1..=100、1% 刻み)。
    #[serde(default = "crate::conceal::default_fill_opacity")]
    pub conceal_fill_opacity_percent: u8,
    /// 白塗り / 黒塗りの境界処理 (Sharp / Feathered)。
    #[serde(default)]
    pub conceal_fill_edge: crate::conceal::FillEdge,
    /// ぼかし半径 (px)。範囲 5..=100、1px 刻み。
    #[serde(default = "crate::conceal::default_blur_radius_px")]
    pub conceal_blur_radius_px: f32,
    /// ぼかしモード (AsMask / ExtendByRadius / InsideOnly)。
    #[serde(default)]
    pub conceal_blur_mode: crate::conceal::BlurMode,
    /// ぼかしの境界フェード ON/OFF (固定 8px 半径で内側へフェード)。
    #[serde(default)]
    pub conceal_blur_feather: bool,
    /// 隠蔽加工モードでのブラシ半径 (px)。初回エントリ時に画像長辺の 1/100 で初期化。
    #[serde(default)]
    pub conceal_brush_radius: f32,
    /// 隠蔽加工モードでの直線幅 (px)。初回エントリ時に画像長辺の 1/500 で初期化。
    #[serde(default)]
    pub conceal_line_width: f32,
    /// パラメータプリセット 4 スロット (`1`〜`4` キーで適用、`💾` ボタンで保存)。
    /// 各スロットは `Option<ConcealPreset>` で `None` = 空スロット。
    #[serde(default = "crate::conceal::default_conceal_presets")]
    pub conceal_presets: crate::conceal::ConcealPresetSlots,

    // ── エクスポート (Ctrl+E、Phase 6 で完成) ──────────────────
    //
    // Phase 1 ではフィールド定義 + Settings persistence までだけ用意する。
    // 実 UI と worker は Phase 6 で実装。
    //
    /// `Ctrl+E` でメタデータ (EXIF / XMP / tEXt / AI prompt) を保持して書き出すか。
    /// 既定 true。
    #[serde(default = "default_true")]
    pub export_embed_metadata: bool,
    /// ユーザーが「保存先」を元フォルダから別の場所に変更したときの記憶
    /// (= 「直前の上書き選択」の弱い記憶)。次回ダイアログの初期値で使う。
    #[serde(default)]
    pub export_last_directory: Option<PathBuf>,
    /// 元形式が書き出し非対応 (HEIC / AVIF / JXL / RAW / TIFF) のときに
    /// フォールバックする形式 (JPEG q=95 or PNG)。
    #[serde(default)]
    pub export_fallback_format: crate::conceal::ExportFallbackFormat,
    /// `Ctrl+E` ダイアログの前回出力サイズ。
    #[serde(default)]
    pub export_default_scale: crate::export_dialog::ExportScale,
    /// `Ctrl+E` ダイアログでチェックされていたバリエーション
    /// `[現在の設定, プリセット 1, 2, 3, 4]` の前回チェック状態。
    #[serde(default = "default_export_batch_selection")]
    pub export_batch_selection: [bool; 5],
    /// グリッド選択の一括エクスポートの保存先。単ページの `export_last_directory` とは
    /// 別に持つ (一括は「送信用」など決まったフォルダへ繰り返し出す使い方が主で、
    /// 単ページの直前保存先で上書きされると毎回選び直しになる)。
    #[serde(default)]
    pub export_batch_directory: Option<PathBuf>,
    /// 一括エクスポートのファイル名テンプレート (`<filename>` / `<dirname>` / `<num>`)。
    #[serde(default = "default_export_batch_template")]
    pub export_batch_template: String,
    /// 一括エクスポートの出力形式。
    #[serde(default)]
    pub export_batch_format: crate::capture::CaptureFormat,
    /// 一括エクスポートの出力サイズ。
    #[serde(default)]
    pub export_batch_scale: crate::export_dialog::ExportScale,
    /// 一括出力の前回値。旧4欄はこの値が無い設定の移行元だけに使う。
    #[serde(default)]
    pub export_batch_options: Option<crate::export_batch::BatchExportOptions>,
    /// 一括書き出しの保存形式プリセット (保存順、PC 固有パスを含む)。
    #[serde(default)]
    pub export_batch_presets: Vec<crate::export_batch::BatchExportPreset>,
    /// Unreleased combine values: names and per-image labels are not remembered.
    #[serde(default)]
    pub combine_options: Option<crate::image_combine::CombineOptions>,
    #[serde(default)]
    pub combine_presets: Vec<crate::image_combine::CombinePreset>,

    // ── SNS 分割 ──────────────────────────────────────────────
    /// 直前に選んだ投稿先 (`"x"` / `"instagram"`)。ページ固有の配置は保存しない。
    #[serde(default = "default_sns_split_target")]
    pub sns_split_target: Option<String>,
    /// 直前に選んだ分割枚数 (2..=20)。ページ固有の配置は保存しない。
    #[serde(default = "default_sns_split_count")]
    pub sns_split_count: u8,
    /// 直前に選んだ継ぎ目幅。枠幅に対する千分率 (0..=100)。
    #[serde(default = "default_sns_split_seam_permille")]
    pub sns_split_seam_permille: u16,
    /// 直前に選んだ枠比率 ("free" / "3:4" / "4:5" / "1:1")。
    #[serde(default = "default_sns_split_frame_ratio")]
    pub sns_split_frame_ratio: Option<String>,

    // ── フルスクリーン表示モード ────────────────────────────
    /// デフォルトのページ構成
    #[serde(default)]
    pub default_spread_mode: SpreadMode,
    /// 通常フォルダでも未保存のページ構成に既定を使う。連結方式・本扱いは変えない。
    #[serde(default)]
    pub apply_default_spread_to_plain_folders: bool,
    /// 本に保存した見開きモードがない場合、PDF / EPUB の右開き指定に従う。
    #[serde(default)]
    pub follow_document_reading_direction: bool,
    /// 本ごとの見開き1ページずらしを記憶する。OFFでも保存済み調整は保持する。
    #[serde(default = "default_true")]
    pub remember_spread_shift_per_book: bool,
    /// 単発のページ送りとスライドショーでページ送り演出を使う。
    #[serde(default)]
    pub page_turn_animation_enabled: bool,
    /// 動きを評価するための仮の演出時間 (ms)。100..=600 に制限する。
    #[serde(default = "default_page_turn_animation_duration_ms")]
    pub page_turn_animation_duration_ms: u32,
    /// ページ送り演出の種類。旧設定で欠けている場合は従来の紙めくり。
    #[serde(default)]
    pub page_turn_animation_style: PageTurnAnimationStyle,
    /// 画像閲覧中のマウス左クリック。旧設定では従来の即時ページ送り。
    #[serde(default)]
    pub fullscreen_primary_click: FullscreenPrimaryClickMode,
    /// デフォルトの連結方式
    #[serde(default)]
    pub default_reading_flow: ReadingFlow,
    /// デフォルトの横連結方向
    #[serde(default)]
    pub default_reading_direction: ReadingDirection,
    /// 表紙あり見開きで、末尾の単ページへ表紙を添える全体既定。各本の明示設定が優先する。
    #[serde(default = "default_true")]
    pub final_cover_spread_enabled: bool,
    /// 本別設定が「全体設定に従う」のとき、自動余白カットを有効にする。
    #[serde(default)]
    pub auto_view_trim_default_enabled: bool,
    /// 見開き先頭の単ページを本来の側へ置く全体既定。
    #[serde(default)]
    pub singleton_spread_first_enabled: bool,
    /// 見開き末尾の単ページを本来の側へ置く全体既定。
    #[serde(default)]
    pub singleton_spread_last_enabled: bool,
    /// In cover-on spread mode, show the real page after the cover alone.
    #[serde(default)]
    pub page_after_cover_alone_enabled: bool,
    /// In cover-on spread mode, show the final real page alone.
    #[serde(default)]
    pub last_page_alone_enabled: bool,
    /// 見開き内の左右ページ間隔 (画面 px)。0 でページを隙間なく接続する。
    #[serde(default = "default_spread_page_gap_px")]
    pub spread_page_gap_px: u32,
    /// 縦/横連結読みで、次のページまたは次の見開きユニットまで空ける間隔 (画面 px)。
    #[serde(default = "default_continuous_reading_gap_px")]
    pub continuous_reading_gap_px: u32,
    /// 静止画・本のフルスクリーンで、画像の外側に表示する RGB 色。
    #[serde(default = "default_fullscreen_image_margin_color")]
    pub fullscreen_image_margin_color: [u8; 3],
    /// 動画の映像外に表示する RGB 色。音声画面には適用しない。
    #[serde(default = "default_fullscreen_image_margin_color")]
    pub fullscreen_video_margin_color: [u8; 3],
    /// フルスクリーンの倍率/フィット基準。
    #[serde(default)]
    pub fullscreen_fit_mode: FullscreenFitMode,
    /// 単ページ・見開き・分割のページ切替直後の初期表示位置。
    #[serde(default)]
    pub fullscreen_page_start_position: FullscreenPageStartPosition,
    /// Per-axis display constraints, initially an enabled 80% by 80% frame.
    #[serde(default)]
    pub fullscreen_specified_scale: FullscreenSpecifiedScale,
    /// Common specified-size zoom cap in tenths (10..=200 means 1.0..=20.0x).
    #[serde(default = "default_fullscreen_specified_scale_max_tenths")]
    pub fullscreen_specified_scale_max_tenths: u32,
    /// Excluded stable fit-mode IDs; empty means all modes, including future additions.
    /// Unknown IDs are retained so an explicitly excluded future mode stays excluded.
    #[serde(default)]
    pub fullscreen_fit_cycle_excluded: Vec<String>,
    /// 自動フィット時に 100% を超える拡大をしない。
    #[serde(default)]
    pub fullscreen_fit_no_upscale: bool,
    /// 自動フィット時に 100% 未満へ縮小しない。
    #[serde(default)]
    pub fullscreen_fit_no_downscale: bool,
    /// 通常の縮小表示で使う Lanczos3 の支持幅調整 (0..=100、10刻み)。
    #[serde(default)]
    pub downscale_smoothing_percent: u32,
    /// Remembered display-only proofing choice; enable state is never saved.
    #[serde(default)]
    pub cvd_sim_kind: crate::cvd_sim::CvdSimKind,
    #[serde(default = "crate::cvd_sim::default_severity_percent")]
    pub cvd_sim_severity_percent: u8,
    /// Long-edge cap for the visible source region processed by illustration upscaling.
    #[serde(default)]
    pub anime_upscale_source_limit: AnimeUpscaleSourceLimit,
    /// フルスクリーン左ホバーパネルで最後に開いていたタブ。
    #[serde(default)]
    pub fullscreen_left_panel_tab: FullscreenLeftPanelTab,
    /// 画像補正タブの中央設定領域で最後に開いていたサブタブ。
    #[serde(default)]
    pub adjustment_settings_tab: AdjustmentSettingsTab,
    /// 静止画・動画の「フィルタ」から選択できる Creative 3D LUT。
    /// ファイル本体は設定 DB に埋め込まず、ユーザーが登録した `.cube` のパスを保持する。
    #[serde(default = "crate::creative_lut::builtin_creative_lut_entries")]
    pub creative_luts: Vec<crate::creative_lut::CreativeLutEntry>,
    /// フルスクリーン左右パネルを呼び出す方法。
    #[serde(default)]
    pub fullscreen_side_panel_mode: FsSidePanelMode,
    /// 画像・本の上部バーの名前表示。
    #[serde(default)]
    pub top_bar_name_display: TopBarNameDisplay,
    /// Targets whose fixed display becomes automatic only on the current F11 surface.
    #[serde(default)]
    pub fullscreen_chrome_suppression: FullscreenChromeSuppression,
    /// 手動の前後移動を現在の閲覧順の先頭 / 末尾で折り返す。
    #[serde(default)]
    pub fullscreen_manual_nav_wrap: bool,
    /// 手動の「次」が末尾に達したら Ctrl+↓ と同じ次のフォルダ・本へ進む。
    #[serde(default)]
    pub fullscreen_manual_nav_advance_folder: bool,
    /// 手動の「前」が先頭に達したら前のフォルダ・本の末尾へ戻る。
    #[serde(default)]
    pub fullscreen_manual_nav_advance_backward: bool,
    /// フルスクリーンで先頭 / 末尾に達したときの案内を表示する。
    #[serde(default = "default_true")]
    pub fullscreen_boundary_notice_visible: bool,
    /// 現在ページの読み込み・加工状況をフルスクリーンへ表示する。
    #[serde(default = "default_true")]
    pub fullscreen_processing_status_visible: bool,
    /// 前後ページの先読み状況をフルスクリーンへ表示する。
    #[serde(default = "default_true")]
    pub fullscreen_prefetch_status_visible: bool,
    /// Show the overview navigator while only part of a flat image is visible.
    #[serde(default)]
    pub fullscreen_navigator_visible: bool,
    /// Screen corner used by the fullscreen navigator.
    #[serde(default)]
    pub fullscreen_navigator_corner: FullscreenNavigatorCorner,
    /// 360 度ビューを開いたときの投影方式。閲覧中の切り替え
    /// (`KeyAction::FsPanoramaProjection` / 上バーのボタン) はこの既定値を書き換えず、
    /// そのセッションの `PanoramaState` だけを動かす。
    #[serde(default)]
    pub panorama_projection: crate::panorama::PanoProjection,
    /// 3D 写真の動き・奥行き。ON/OFF は viewer セッションだけが所有する。
    #[serde(default)]
    pub depth_parallax: crate::depth_parallax::DepthParallaxSettings,
    /// Length of one side of the navigator canvas in logical points.
    #[serde(default = "default_fullscreen_navigator_size")]
    pub fullscreen_navigator_size: f32,
    /// 静止画フルスクリーン下部のページシークバーを常時表示し、画像領域から除外する。
    #[serde(default)]
    pub fullscreen_seek_bar_locked: bool,
    /// 静止画のサムネイル列が表示中なら、その領域も画像から除外する。
    /// 下部バー固定との到達可能な組み合わせは `BottomBarLock` が所有する。
    #[serde(default)]
    pub still_seek_strip_locked: bool,
    /// 静止画ページシークバーに source page 単位のサムネイル列を表示する。
    #[serde(default = "default_still_seek_strip_visible")]
    pub still_seek_strip_visible: bool,
    /// 静止画ページシークストリップの高さプリセット。
    #[serde(default)]
    pub still_seek_strip_height: StillSeekStripHeight,
    /// 静止画シーク位置プレビューの大きさの段階。列の高さとは独立。
    #[serde(default)]
    pub still_seek_preview_size: StillSeekPreviewSize,
    /// 静止画シーク位置プレビューの段階別高さ。保存値は解決時だけ制限する。
    #[serde(default)]
    pub still_seek_preview_size_values: StillSeekPreviewSizeValues,
    /// 静止画ページシークストリップのプリセット別高さ。保存値はそのまま保持し、
    /// 実描画時だけ安全範囲へ制限する。
    #[serde(default)]
    pub still_seek_strip_height_values: StillSeekStripHeightValues,
    /// 静止画ページシークのマウスオーバープレビュー表示方針。
    #[serde(default = "default_still_seek_hover_preview_mode")]
    pub still_seek_hover_preview_mode: StillSeekHoverPreviewMode,
    /// 静止画サムネイル列表示中の通常ページシークバー表示方針。
    #[serde(default = "default_still_seek_bar_with_strip")]
    pub still_seek_bar_with_strip: StillSeekBarWithStrip,
    /// 静止画フルスクリーン上部 HUD を常時表示し、画像領域から除外する。
    #[serde(default)]
    pub fullscreen_top_bar_locked: bool,
    /// Whether touch has successfully revealed still-viewer chrome once.
    /// This is an internal first-run-help marker, not a user-facing setting.
    #[serde(default)]
    pub touch_still_chrome_learned: bool,
    /// Whether touch has successfully revealed native-video chrome once.
    /// This is independent from the still-viewer marker because the taught
    /// side-zone actions differ between the two surfaces.
    #[serde(default)]
    pub touch_video_chrome_learned: bool,
    /// 固定表示した上部 / 下部バーと画像領域の間隔 (画面 px)。
    ///
    /// 上下を共通にするのは、同じフルスクリーンクロームの余白を揃えつつ、用途の薄い
    /// 上下別 2 項目で環境設定を増やさないため。加法フィールドなので旧版向け carrier は不要。
    #[serde(default)]
    pub fullscreen_fixed_bar_gap_px: u32,
    /// 静止画フルスクリーン下部のページシークバーの左右方向。
    #[serde(default)]
    pub fullscreen_seek_direction: FullscreenSeekDirection,
    /// 全画面の進み具合の表示。
    #[serde(default)]
    pub fullscreen_progress_style: FullscreenProgressStyle,
    /// ページシークバー横のページ数の表示位置。
    #[serde(default)]
    pub fullscreen_seek_page_label_position: FullscreenSeekPageLabelPosition,
    /// 静止画フルスクリーンの通常の左右カーソルキーの方向。
    #[serde(default)]
    pub fullscreen_horizontal_cursor_direction: FullscreenHorizontalCursorDirection,
    /// ページ単位の静止画表示で修飾なし上下キーが行う操作。
    #[serde(default)]
    pub fullscreen_up_down_key_action: FullscreenUpDownKeyAction,
    /// ページ単位の静止画表示で通常ホイールが行う操作。
    #[serde(default)]
    pub fullscreen_wheel_action: FullscreenWheelAction,
    /// 静止画をホイールで拡大・縮小するときの倍率の刻み。
    #[serde(default)]
    pub fullscreen_wheel_zoom_step: FullscreenWheelZoomStep,
    #[serde(default)]
    pub plane_view_lens: crate::plane_view::PlaneLensKind,
    /// ページ内の次へ / 前へスクロールで用いる順序。
    #[serde(default)]
    pub fullscreen_n_scroll_order: FullscreenNScrollOrder,
    /// ページ内を N 字 / Z 字の順で読む操作 1 回の移動量 (表示領域比 %)。
    #[serde(default = "default_fullscreen_n_scroll_step_percent")]
    pub fullscreen_n_scroll_step_percent: u32,
    /// None uses the reading step for column/row changes as well.
    #[serde(default)]
    pub fullscreen_n_scroll_wrap_step_percent: Option<u32>,
    /// ページ内スクロールの論理位置は即時に更新し、見た目だけ滑らかに動かす。
    #[serde(default)]
    pub fullscreen_smooth_page_scroll: bool,
    /// Bound reading-canvas drags to the painted display unit.
    #[serde(default)]
    pub fullscreen_bound_drag_pan: bool,
    /// 静止画フルスクリーン右下に現在ページ / 総ページ数を常時表示する。
    #[serde(default = "default_true")]
    pub fullscreen_page_number_overlay: bool,
    /// 他アプリから mIV のメインウィンドウへ戻ったとき、フルスクリーン表示を
    /// 自動で閉じずにフルスクリーン側へフォーカスを戻す。
    #[serde(default)]
    pub fullscreen_keep_on_app_switch: bool,
    /// フルスクリーン表示中、マウス操作が止まってからカーソルを隠すまでの秒数。
    #[serde(default = "default_fullscreen_cursor_hide_delay_secs")]
    pub fullscreen_cursor_hide_delay_secs: f32,
    /// 画像フルスクリーンの大きめジャンプ (Shift+←/→) の量指定方式。
    #[serde(default)]
    pub fullscreen_jump_mode: FullscreenJumpMode,
    /// 画像フルスクリーンの割合ジャンプ (Shift+←/→) で移動するページ総数比率。
    #[serde(default = "default_fullscreen_jump_percent")]
    pub fullscreen_jump_percent: u32,
    /// 画像フルスクリーンの固定ページジャンプ (Shift+←/→) で移動する件数。
    /// `fullscreen_jump_mode == FixedPages` のときだけ使う。旧設定互換のため名前は維持する。
    #[serde(default = "default_fullscreen_fixed_jump_count")]
    pub fullscreen_fixed_jump_count: usize,
    /// 連結読みのホイール 1 ノッチあたりスクロール量 (画面サイズ比 %)。
    #[serde(default = "default_continuous_reading_wheel_scroll_percent")]
    pub continuous_reading_wheel_scroll_percent: u32,
    /// 連結読みの矢印キー / D-pad 1 回あたりスクロール量 (画面サイズ比 %)。
    #[serde(default = "default_continuous_reading_key_scroll_percent")]
    pub continuous_reading_key_scroll_percent: u32,
    /// 連結読みの左スティック最大入力時スクロール速度 (画面サイズ比 %/秒)。
    #[serde(default = "default_continuous_reading_gamepad_scroll_percent_per_sec")]
    pub continuous_reading_gamepad_scroll_percent_per_sec: u32,
    /// ゲームパッドからの操作を受け付けるか。false のときは**デバイスを読む
    /// スレッドごと止める** (`GamepadRuntime::drain`)。読み捨てるだけだと、
    /// スティックのずれで UI が起き続ける。
    ///
    /// 対象はゲームパッドだけで、マウスジェスチャ・リングフリックは含まない。
    #[serde(default = "default_gamepad_enabled")]
    pub gamepad_enabled: bool,

    /// ZIP/PDF/対応アーカイブを一覧や起動引数/SendTo から明示的に開いたとき、
    /// ページ一覧を経由せずページを即フルスクリーンで開く。ON のときフルスクリーン中の
    /// Esc/Enter/短い右クリックは親フォルダ (一覧) へ戻り、Backspace でコンテナの
    /// ページ一覧を表示する。
    /// 既定 OFF (従来どおりページ一覧を表示)。
    #[serde(default)]
    pub auto_fullscreen_zip_pdf: bool,
    /// `auto_fullscreen_zip_pdf` が ON のとき、表示上の項目が通常画像だけのフォルダも
    /// ページ一覧を経由せず先頭/続きページをフルスクリーンで開く。
    /// 既定 OFF (従来どおりフォルダ内ページ一覧を表示)。
    #[serde(default)]
    pub auto_fullscreen_image_folders: bool,

    /// 旧設定互換用。読み込み時に `fullscreen_fit_mode == MarginFit` へ寄せ、
    /// 本を開いたタイミングで表示トリム Auto + ページ全体フィットへ移行する。
    #[serde(default)]
    pub margin_fit_enabled: bool,

    // ── UI テーマ (v0.7.0) ──────────────────────────────────────
    /// 背景色テーマ (System / Light / Dark)。デフォルト `System` で Windows のアプリ用色に追従。
    #[serde(default)]
    pub ui_theme: UiTheme,

    /// 窓・タスクバー・通知領域のアイコンの色。次回起動から反映する。
    #[serde(default)]
    pub app_icon_color: AppIconColor,

    /// 環境設定を開き直したときに、プロセス内で覚えたページとスクロール位置を復元する。
    #[serde(default = "default_true")]
    pub preferences_restore_position: bool,

    /// AI アプリへ許可する MCP 連携の範囲。既定では無効。
    #[serde(default)]
    pub agent_level: AgentLevel,

    /// AI アプリへ縮小画像を送る許可。段階の許可とは別に既定 OFF。
    #[serde(default)]
    pub agent_show_thumbnails: bool,

    /// AI アプリへ撮影位置 (GPS) を送る許可。既定 OFF。
    #[serde(default)]
    pub agent_show_gps: bool,

    /// AI アプリへ画像の横の JSON・TXT の中身を渡す許可。撮影位置等を含み得る。既定 OFF。
    #[serde(default)]
    pub agent_show_sidecars: bool,

    /// AI アプリへ AI 説明文を渡し、説明文での検索を許可する。既定 OFF。
    #[serde(default)]
    pub agent_show_ai_captions: bool,
    /// Allow MCP readers to expose the separate automatic-tag layer.
    #[serde(default)]
    pub agent_show_auto_tags: bool,

    /// AI tag display settings. Generation stores scores above the fixed floor;
    /// thresholds and per-category caps apply only when reading the AI layer.
    #[serde(
        default = "default_auto_tag_threshold",
        deserialize_with = "deserialize_auto_tag_threshold"
    )]
    pub auto_tag_threshold_general: f32,
    #[serde(
        default = "default_auto_tag_threshold",
        deserialize_with = "deserialize_auto_tag_threshold"
    )]
    pub auto_tag_threshold_character: f32,
    #[serde(
        default = "default_auto_tag_threshold",
        deserialize_with = "deserialize_auto_tag_threshold"
    )]
    pub auto_tag_threshold_copyright: f32,
    #[serde(default = "default_auto_tag_cap_general")]
    pub auto_tag_cap_general: usize,
    #[serde(default = "default_auto_tag_cap_character")]
    pub auto_tag_cap_character: usize,
    #[serde(default = "default_auto_tag_cap_copyright")]
    pub auto_tag_cap_copyright: usize,
    #[serde(default)]
    pub auto_tag_name_mode: AutoTagNameMode,

    /// AI アプリへ動画・音声の文字起こしを渡す。既定 OFF。
    #[serde(default)]
    pub agent_show_transcripts: bool,

    /// AI アプリへ main context の現在地と閲覧対象を渡す。既定 OFF。
    #[serde(default)]
    pub agent_show_current_view: bool,

    /// AI アプリに設定の確認と変更を許可する。既定 OFF。
    #[serde(default)]
    pub agent_allow_settings: bool,

    /// ラベル、ボタン、メニュー、ダイアログ、フルスクリーン HUD の文字コントラスト。
    #[serde(default)]
    pub text_contrast: TextContrast,

    /// 一時通知の全体設定。警告・エラーは短い設定でも標準時間を確保する。
    #[serde(default)]
    pub notification_duration: NotificationDuration,

    /// OS DPI とは独立したアプリ内 UI 表示倍率 (50%..=200%、10% 刻み)。
    #[serde(default = "default_ui_scale_factor")]
    pub ui_scale_factor: f32,

    /// UI の主フォントと、メトリクス由来の自動縦位置へ加える微調整。
    #[serde(default)]
    pub ui_font: UiFontSettings,

    /// 初回セットアップダイアログを完了したか。
    #[serde(default)]
    pub first_setup_completed: bool,

    /// AI アップスケール / ノイズ除去の利用範囲。
    #[serde(default)]
    pub ai_feature_mode: AiFeatureMode,

    // ── ツールバー項目フィルタ（Vec が空 = セクション非表示）──
    /// ツールバーに表示する列数の選択肢
    #[serde(default = "default_toolbar_cols_items")]
    pub toolbar_cols_items: Vec<usize>,
    /// 旧既定の列数候補 1〜10 を一度だけ 1〜20 へ補完した marker。
    /// 旧保存では false、現行の新規設定では true。以後候補を外しても再追加しない。
    #[serde(default)]
    pub(crate) toolbar_cols_20_options_migrated: bool,
    /// ツールバーの列セクションに「詳細」切替を表示するか
    #[serde(default = "default_true")]
    pub toolbar_cols_details_visible: bool,
    /// ツールバーに表示するアスペクト比の選択肢
    #[serde(default = "default_toolbar_aspect_items")]
    pub toolbar_aspect_items: Vec<ThumbAspect>,
    /// ツールバーに「自動」項目を表示するか (デフォルト: true)。
    /// `toolbar_aspect_items` は 7 種のバケットを管理するが、「自動」は別フラグで
    /// 制御する (UI 上は同じセクションにチェックボックスとして並ぶ)。
    #[serde(default = "default_toolbar_aspect_auto_visible")]
    pub toolbar_aspect_auto_visible: bool,
    /// ツールバー「列」セクションの表示形式 (展開 / プルダウン)。
    #[serde(default)]
    pub toolbar_cols_display: ToolbarSectionDisplay,
    /// ツールバー「比率」セクションの表示形式 (展開 / プルダウン)。
    #[serde(default)]
    pub toolbar_aspect_display: ToolbarSectionDisplay,
    /// ツールバー「ソート」セクションの表示形式 (展開 / プルダウン)。
    #[serde(default)]
    pub toolbar_sort_display: ToolbarSectionDisplay,
    /// 動的項目セクションの表示形式 (展開 / 折りたたみ / プルダウン)。
    #[serde(default)]
    pub toolbar_favorites_display: ToolbarSectionDisplay,
    #[serde(default)]
    pub toolbar_smart_folders_display: ToolbarSectionDisplay,
    #[serde(default)]
    pub toolbar_tags_display: ToolbarSectionDisplay,
    #[serde(default)]
    pub toolbar_bookshelf_display: ToolbarSectionDisplay,
    #[serde(default = "default_toolbar_collections_display")]
    pub toolbar_collections_display: ToolbarSectionDisplay,
    /// コレクションツールバーの追加先。管理windowの選択や現在表示中のcollectionとは独立。
    /// catalog Ready時に存在確認し、削除済みなら先頭へ正規化する。
    #[serde(default)]
    pub toolbar_collection_target_id: Option<Uuid>,
    /// ツールバーへ固定表示するコレクション。名前変更に追従するため安定 UUID を保持する。
    /// authoritative な catalog Ready 時だけ重複・削除済み ID を整理する。
    #[serde(default)]
    pub pinned_collections: Vec<Uuid>,
    /// 折りたたみモード時の畳み状態 (true = 畳んで隠す)。v2.0.0。
    #[serde(default)]
    pub toolbar_favorites_collapsed: bool,
    #[serde(default)]
    pub toolbar_smart_folders_collapsed: bool,
    #[serde(default)]
    pub toolbar_tags_collapsed: bool,
    #[serde(default)]
    pub toolbar_bookshelf_collapsed: bool,
    #[serde(default)]
    pub toolbar_collections_collapsed: bool,
    /// ツールバーに表示するソート順の選択肢
    #[serde(default = "default_toolbar_sort_items")]
    pub toolbar_sort_items: Vec<SortOrder>,
    /// v3.10以後の一覧サイズ順候補を旧既定4項目へ一度だけ補完したmarker。
    ///
    /// `#[serde(default)] = false` で旧保存を識別する。現行版の新規値は最初からtrueで、
    /// 旧保存だけを初回loadでtrueへbootstrap保存する。以後利用者がサイズ2候補だけを
    /// 非表示にしたcanonical4を維持する。
    #[serde(default)]
    pub(crate) toolbar_sort_size_options_migrated: bool,
    /// 名前 / 番号の降順候補を旧既定6項目へ一度だけ補完したmarker。
    /// custom順、部分集合、空vectorは変更せず、補完後に候補を隠した状態も復活させない。
    #[serde(default)]
    pub(crate) toolbar_sort_name_numeric_desc_options_migrated: bool,
    /// 既定の8候補だけに評価順を一度追加する。利用者が変更した候補には触れない。
    #[serde(default)]
    pub(crate) toolbar_sort_rating_options_migrated: bool,
    /// 旧既定10候補だけに長さ順を一度追加する。変更済み候補は保持する。
    #[serde(default)]
    pub(crate) toolbar_sort_duration_options_migrated: bool,
    /// 旧既定12候補だけにページ数順を一度追加する。変更済み候補は保持する。
    #[serde(default)]
    pub(crate) toolbar_sort_page_count_options_migrated: bool,
    /// スマートフィルタバーに表示するボタン。
    /// 空 Vec は「ボタンを全部隠す」。アクティブ条件のチップと全解除は引き続き表示する。
    /// 内容の区分は絞り込み中だけ、この一覧に無くても表示する。
    #[serde(default = "default_toolbar_facet_filter_items")]
    pub toolbar_facet_filter_items: Vec<ToolbarFacetFilterItem>,
    /// 旧既定の絞り込みボタンだけに長さを一度追加する。
    #[serde(default)]
    pub(crate) toolbar_facet_duration_options_migrated: bool,
    /// 長さ入りの旧既定の絞り込みボタンだけにページ数を一度追加する。
    #[serde(default)]
    pub(crate) toolbar_facet_page_count_options_migrated: bool,
    /// `NameFilter` の位置を旧版が無視できる追加フィールドへ退避する保存用キャリア。
    /// `usize::MAX` は明示的な非表示、`None` はこの項目が無かった旧設定を表す。
    /// 実行時の正は `toolbar_facet_filter_items` 側で、保存用 clone だけがこの値を持つ。
    #[serde(default)]
    pub toolbar_facet_name_filter_index_stash: Option<usize>,
    /// 絞り込みバーのファイル名入力欄の幅。
    #[serde(default)]
    pub facet_name_filter_width: FacetNameFilterWidth,
    /// ツールバーのセクション並び順 (v2.0.0)。空 = 既定順。
    /// `ToolbarSectionId::ordered_with_fallback` で未登録セクションを補完する。
    #[serde(default)]
    pub toolbar_section_order: Vec<ToolbarSectionId>,
    /// ツールバーに「列」セクションを表示する (v2.0.0)。
    /// 旧来は `toolbar_cols_items` が空 (かつ詳細も非表示) = 非表示だったが、統一
    /// カスタマイズで明示的な表示フラグを持たせ、空き領域右クリックの表示チェック
    /// リストから切替える。最終的な表示可否は「このフラグ AND 項目が 1 つ以上ある」。
    #[serde(default = "default_true")]
    pub show_toolbar_cols: bool,
    /// ツールバーに「比率」セクションを表示する (v2.0.0)。
    #[serde(default = "default_true")]
    pub show_toolbar_aspect: bool,
    /// ツールバーに「ソート」セクションを表示する (v2.0.0)。
    #[serde(default = "default_true")]
    pub show_toolbar_sort: bool,
    /// Show an independent dropdown on the right of the facet bar. Old settings omit it.
    #[serde(default)]
    pub show_facet_sort: bool,
    /// Show first/last grid cursor buttons beside the visible sort controls.
    #[serde(default)]
    pub show_grid_edge_buttons: bool,
    /// 「行頭に表示」= そのセクションの前で改行するセクション集合 (v2.0.0)。
    /// 自動折返し (horizontal_wrapped) に加え、ユーザーが行区切りを固定できる。
    /// 集合に入っているセクションは、その手前で必ず新しい行を始める (先頭セクションは無視)。
    #[serde(default)]
    pub toolbar_section_new_row: Vec<ToolbarSectionId>,
    /// One-time upgrade of the released toolbar layout. Missing in old DB/JSON.
    #[serde(default)]
    pub(crate) toolbar_folder_section_migrated: bool,
    /// ツールバーセクションのドラッグ並べ替えを許可するか (v2.0.0、既定 false)。
    /// 既定 OFF にする理由: 常時ドラッグ可能にすると、通常操作中にラベル上で頻繁に
    /// マウスカーソルが「移動可能」形状へ変わって煩わしいため (実機フィードバック 2026-06-20)。
    /// ON のときだけ並べ替え + カーソル変更 + 挿入マーカーを有効化する。
    #[serde(default)]
    pub toolbar_section_drag_enabled: bool,

    // ── メニュー構成カスタマイズ ────────────────────────────────
    /// トップメニューと固定メニュー項目の表示順 / 表示 ON/OFF。
    /// 空設定は catalog 既定順として解決する。描画への反映は menu layout resolver 経由。
    #[serde(default)]
    pub menu_layout: crate::keymap::MenuLayoutSettings,
    /// Grid / fullscreen で共用する mIV 右クリック項目の表示順 / 表示 ON/OFF。
    /// Windows Shell 項目はこの設定に含めず、従来どおり末尾へ置く。
    #[serde(default)]
    pub context_menu_layout: crate::context_menu_model::ContextMenuLayoutSettings,

    // ── コマンド / キーボード割り当て ───────────────────────────
    /// GUI で編集するキー割り当ての正本。旧 `keymap.ini` は初回ロード時にここへ
    /// 取り込んでバックアップへ退避し、以後は通常読み込み対象にしない。
    #[serde(default)]
    pub keymap: crate::keymap::KeymapSettings,

    // ── フォルダサムネイル ──────────────────────────────────────
    /// フォルダの代表画像を選ぶ際のソート順（デフォルト: ファイル名順）
    #[serde(default = "default_folder_thumb_sort")]
    pub folder_thumb_sort: SortOrder,

    /// 自動選定したフォルダサムネイルの並べ方。固定した代表は常に 1 枚。
    #[serde(default)]
    pub folder_thumb_layout: FolderThumbLayout,

    /// フォルダの代表画像を探すときの最大探索階層数（デフォルト: 3）
    #[serde(default = "default_folder_thumb_depth")]
    pub folder_thumb_depth: u32,

    // ── アプリケーションで開く ──────────────────────────────────
    /// 未使用。リリース済みデータの読み取り互換キャリアとして残し、次の版で削除を検討する。
    #[serde(default, deserialize_with = "deserialize_recent_open_with_apps")]
    pub recent_open_with_apps: Vec<RecentApp>,
    /// ユーザーが手動で追加した legacy アプリケーション。
    /// `external_tools` への移行元として読むだけで、以後は書かない。次リリース後に削除予定。
    #[serde(default)]
    pub custom_open_with_apps: Vec<LegacyOpenWithApp>,
    /// 安定 ID 付きの外部ツール登録。表示順は Vec の順序。
    #[serde(default)]
    pub external_tools: Vec<crate::external_tool::ExternalTool>,

    // ── AI セッション設定 ────────────────────────────────────
    /// AI アップスケール: フルスクリーン表示時に有効にするか（デフォルト: false）
    #[serde(default)]
    pub ai_upscale_enabled: bool,

    /// AI アップスケール: モデルの手動オーバーライド (None = 自動判別)
    /// 値は ModelKind::as_str() の文字列（例: "realesrgan_x4plus"）
    #[serde(default)]
    pub ai_upscale_model_override: Option<String>,

    /// AI アップスケール / カラー化 final composite: 先読み枚数（後方）
    #[serde(default = "default_ai_upscale_prefetch_back")]
    pub ai_upscale_prefetch_back: usize,

    /// AI アップスケール / カラー化 final composite: 先読み枚数（前方）
    #[serde(default = "default_ai_upscale_prefetch_forward")]
    pub ai_upscale_prefetch_forward: usize,

    /// AI アップスケール / ノイズ除去: フルスクリーンを閉じた後も保持する結果の最大枚数。
    /// 0 または `retained_final_ai_cache_max_mib == 0` で保持を無効化する。
    #[serde(default = "default_retained_final_ai_cache_max_entries")]
    pub retained_final_ai_cache_max_entries: usize,

    /// AI アップスケール / ノイズ除去: フルスクリーンを閉じた後も保持する結果の上限 (MiB)。
    /// CPU 側 `ColorImage` の概算 RGBA8 バイト数で管理する。
    #[serde(default = "default_retained_final_ai_cache_max_mib")]
    pub retained_final_ai_cache_max_mib: u64,

    /// AI アップスケール: スキップしきい値（この値以上の画像はスキップ）
    ///
    /// 旧形式 (単一値)。読み書きは `ai_upscale_limit()` / `ai_upscale_size_limit` 経由に
    /// 移行済みで、このフィールドは `ai_upscale_size_limit` が無い旧設定の読み替え元と
    /// してのみ参照される (旧バージョンへの downgrade 互換のため当面残す)。
    #[serde(default = "default_ai_upscale_skip_px")]
    pub ai_upscale_skip_px: u32,

    /// AI ノイズ除去: スキップしきい値（この値以上の画像はスキップ）
    ///
    /// 旧形式 (単一値)。扱いは `ai_upscale_skip_px` と同じ。
    #[serde(default = "default_ai_denoise_skip_px")]
    pub ai_denoise_skip_px: u32,

    /// AI アップスケール: 処理対象サイズ上限 (長辺 x 短辺、どちらも未満なら処理)。
    /// `None` = 新フィールド未保存の旧設定。旧 `ai_upscale_skip_px` の値 `N` を
    /// `N x N` として読み替える (`ai_upscale_limit()` 参照)。
    #[serde(default)]
    pub ai_upscale_size_limit: Option<crate::ai::upscale::AiProcessSizeLimit>,

    /// AI ノイズ除去: 処理対象サイズ上限。`None` の扱いは `ai_upscale_size_limit` と同じ。
    #[serde(default)]
    pub ai_denoise_size_limit: Option<crate::ai::upscale::AiProcessSizeLimit>,

    /// 白黒漫画モデルの処理対象サイズ上限。通常のアップスケールの上限と
    /// 長辺・短辺それぞれの大きいほうを白黒漫画ページへ適用する。
    #[serde(default = "default_manga_upscale_size_limit")]
    pub manga_upscale_size_limit: crate::ai::upscale::AiProcessSizeLimit,

    /// AI バックエンド (Execution Provider グループ)
    /// None = DirectML (デフォルト)、"directml" / "tensorrt" / "cpu"
    /// 値は AiBackend::as_str() の文字列。バックエンド切り替えはアプリ再起動が必要。
    #[serde(default)]
    pub ai_backend: Option<String>,

    /// 消しゴム MI-GAN 補完を元画像の色調へ合わせる近モノクロ判定の許容値。
    #[serde(default = "default_erase_inpaint_mono_tolerance")]
    pub erase_inpaint_mono_tolerance: u8,

    // 注: ai_tensorrt_fp16 フィールドは廃止。FP16 はランタイム側で常時 ON
    // (画質劣化は知覚不能、1.5-2x 高速化のメリットが大きい)。古い settings.json に
    // 残っているフィールドは serde の default で無視される。

    // ── グローバルプリセット ──────────────────────────────────────
    /// グローバルプリセット (0キー)。全フォルダ共通の補正設定。
    #[serde(default)]
    pub global_preset: crate::adjustment::AdjustParams,

    // ── 保存スロット ──────────────────────────────────────────
    /// 保存スロット (10個)。名前付きで保存した補正設定。
    #[serde(default)]
    pub preset_slots: crate::adjustment::PresetSlots,
    /// New post-filter variants are removed from the two persisted preset paths and carried in
    /// this additive field so v2.11.0 can deserialize the rest of Settings during downgrade.
    #[serde(default)]
    pub(crate) post_filter_global_preset_stash: PostFilterDowngradeStash,
    #[serde(default)]
    pub(crate) post_filter_preset_slot_stashes: [PostFilterDowngradeStash; 10],
    /// カラー化専用保存スロット (4個)。他の画像補正値を変更せずに呼び出す。
    #[serde(default)]
    pub colorize_preset_slots: crate::colorize::ColorizePresetSlots,

    // ── フォルダ側サイドカー ───────────────────────────────────
    /// 物理フォルダを開いたとき、内容が同じ既存ファイルの編集内容を復元する候補を探す。
    /// OFF は検出だけを完全停止し、編集確定時の content identity 記録は止めない。
    #[serde(default = "default_true")]
    pub edit_restore_prompt_enabled: bool,

    /// 補正・消しゴムマスク設定をフォルダごとのサイドカーファイル
    /// (`mimageviewer.dat`、隠し+システム属性) にバックアップする。
    /// OFF 時は読み書き両方スキップ (既存の `.dat` は削除しない)。
    #[serde(default = "default_true")]
    pub sidecar_backup_enabled: bool,

    /// タグをフォルダ側 `mimageviewer.dat` にバックアップする。
    /// 既定 OFF。中央 `tags.db` が正本で、サイドカーは opt-in の復元補助。
    #[serde(default)]
    pub tag_sidecar_backup_enabled: bool,

    /// 明示メタ情報エクスポートでサブフォルダの中身も再帰走査する。
    /// ダイアログで最後に選んだ値を保持し、次回エクスポートの初期値に使う。
    #[serde(default = "default_true")]
    pub metadata_export_recursive: bool,

    // ── Susie プラグイン (v0.7.0) ──────────────────────────────
    /// Susie 画像プラグイン機能全体の ON/OFF (デフォルト: true、ワーカー exe が無い環境では自動的に無効化される)。
    #[serde(default = "default_true")]
    pub susie_enabled: bool,

    /// Susie プラグインを複数プロセスで並列実行する (デフォルト: true)。
    /// 古いプラグインで一時ファイル衝突・INI の race 書き込みが疑われる場合は false にして
    /// プール数を 1 に固定し、問題プラグインの切り分けを可能にする。
    #[serde(default = "default_true")]
    pub susie_allow_parallel: bool,

    // ── タスクトレイ常駐 (v0.9) ──────────────────────────────────
    /// 閉じるボタン [×] でウィンドウを閉じる代わりにタスクトレイに常駐する。
    /// notify-rs によるファイル監視を継続し、次回起動時の再スキャン負荷を回避する。
    /// OFF (既定) では従来どおり閉じるボタンでプロセス終了。
    #[serde(default)]
    pub minimize_to_tray_on_close: bool,

    /// 完全走査済みの索引は起動時に終了中の変更を確認しない。起動時だけ採用する。
    /// 終了中の変更は「今すぐ確認」で反映する。旧設定の欠落キーは false。
    #[serde(default)]
    pub skip_offline_change_scan: bool,

    #[serde(default = "default_true")]
    pub idle_prepare_enabled: bool,
    #[serde(default = "default_true")]
    pub idle_prepare_wait_for_gpu: bool,
    #[serde(default = "default_idle_prepare_quiet_minutes")]
    pub idle_prepare_quiet_minutes: u32,
    #[serde(default = "default_true")]
    pub idle_prepare_while_minimized: bool,
    #[serde(default)]
    pub idle_prepare_on_battery: bool,
    #[serde(default = "default_idle_prepare_min_free_gb")]
    pub idle_prepare_min_free_gb: u32,

    /// タスクトレイに常駐している間 (= ウィンドウ非表示中) にバックグラウンドインデクサ
    /// (初回スキャン + notify-rs 経由の ingest) を一時停止する。ウィンドウを開き直すと
    /// 自動的に再開し、溜まっていた notify-rs イベントを順次処理する。
    /// OFF (既定) でも、非表示中は `GlobalIoSemaphore` の並列度を自動で 1 に絞ることで
    /// 他アプリへの I/O 負荷を抑える。
    #[serde(default)]
    pub pause_indexer_while_minimized: bool,

    /// レーティング (★) を XMP `xmp:Rating` としてファイル本体にも書き込むか。
    /// ON (opt-in) にすると F1〜F6 でファイル移動後もレーティングが保持され、Lightroom /
    /// Windows エクスプローラーの「評価」カラムとも互換性がある。代わりにファイル本体が
    /// 書き換わる (更新日時が変わる)。対応形式は JPEG / PNG / WebP のみ。
    /// デフォルト OFF — 「通常は非破壊」というアプリの基本方針に沿わせる。
    #[serde(default)]
    pub write_rating_to_xmp: bool,

    // ── バージョン更新通知 ────────────────────────────────────────
    /// 起動時 + 定期的に GitHub Releases API を叩いて新バージョンを確認するか。
    /// 既定 ON (オフライン環境では silent fail するので副作用なし)。
    #[serde(default = "default_true")]
    pub update_check_enabled: bool,

    /// ユーザーが「このバージョンの通知は表示しない」を選んだ tag (例: "v0.8.2")。
    /// チェック結果がここと一致するなら通知バッジを出さない。
    /// 新バージョンが更にリリースされて tag が変われば再度通知する。
    #[serde(default)]
    pub update_check_dismissed_version: Option<String>,

    /// 起動時の保存先案内を今後表示しないと選んだ data_dir。
    /// 保存先が変われば別の場所として再び案内する。
    #[serde(default)]
    pub network_data_dir_notice_dismissed_for: Option<String>,

    // ── 開発者 / 診断 ─────────────────────────────────────────────
    /// 性能ログ (perf_events.jsonl、構造化イベントログ) を記録するか。
    /// 既定 OFF。フレーム単位のイベントを大量に吐くため常時 ON にはしない。
    /// 「動作が重い / カクつく」系の不具合をサポートに調べてもらうときだけ ON にする。
    /// 起動時に 1 度だけ読まれるので、変更は次回起動から有効。
    /// (`--perf-log` 引数は従来どおり起動直後から全イベントを記録する開発者向け経路。)
    #[serde(default)]
    pub perf_log_enabled: bool,

    // ── mIV Remote service ─────────────────────────────────────────
    /// 有効時は同じディレクトリの remote 接続用実行ファイルを開始する。
    /// ネットワーク待受を伴うため既定 OFF。設定確定時に即時反映する。
    #[serde(default)]
    pub remote_service_enabled: bool,

    // ── mIV Remote 動画ストリーミング ─────────────────────────────
    /// リモート動画・音声ストリーミング機能そのものを許可する。
    #[serde(default = "default_true")]
    pub remote_video_streaming_enabled: bool,
    /// H.264 encoder の選択。Auto のみ既定の fallback 階段を降りる。
    #[serde(default)]
    pub remote_video_encoder: RemoteVideoEncoder,
    /// 新しい streaming session が使う §6.4 の既定画質。
    #[serde(default)]
    pub remote_video_quality_default: RemoteVideoQuality,
    /// メモリ上に保持する 2 秒 media segment の本数。
    #[serde(default = "default_remote_video_segment_window")]
    pub remote_video_segment_window: usize,
    /// 旧ローカル音声ミュート設定。配信が時計なしトランスコードへ移り、headless player が
    /// 音声デバイスを持たなくなったので、ミュートすべきローカル出力そのものが無い。
    /// 隣の `remote_video_hide_local_output` と同じく、参照せず設定 DB の後方互換のためだけに
    /// 保持する (環境設定にも出さない)。
    #[serde(
        default = "default_true",
        deserialize_with = "deserialize_remote_video_output_bool"
    )]
    pub remote_video_mute_local_output: bool,
    /// 旧ローカル映像非表示設定。remote player の headless 化後は参照せず、設定 DB の
    /// 後方互換のためだけに保持する。
    #[serde(
        default = "default_true",
        deserialize_with = "deserialize_remote_video_output_bool"
    )]
    pub remote_video_hide_local_output: bool,

    // ── 動画インライン再生 ────────────────────────────────────────
    /// 動画再生時の既定音量 (線形ゲイン 0.0..+18dB 相当)。1.0 を超える値は
    /// 音声ポンプ側で pre-limiter boost として扱う。
    #[serde(default = "default_video_volume")]
    pub video_volume: f64,
    /// 動画再生速度。HUD の速度ボタンから変更され、動画切替 / アプリ再起動後も維持する。
    #[serde(default = "default_video_playback_speed")]
    pub video_playback_speed: f64,
    /// 順送りのキーで使う再生速度。既定は [1.0, 1.5, 2.0]。
    /// 読み込み時は選択肢以外を除き、重複のない昇順にする。2 個未満なら既定に戻す。
    #[serde(default = "default_video_speed_cycle")]
    pub video_speed_cycle: Vec<f64>,
    /// Relative seek distances selected by the Small / Medium / Large input
    /// actions. Stored values are retained verbatim for forward compatibility;
    /// every consumer resolves them through `video_seek_seconds`.
    #[serde(default = "default_video_seek_small_secs")]
    pub video_seek_small_secs: u32,
    #[serde(default = "default_video_seek_medium_secs")]
    pub video_seek_medium_secs: u32,
    #[serde(default = "default_video_seek_large_secs")]
    pub video_seek_large_secs: u32,
    /// シークバー上のプレビューで許容する表示位置との差 (秒)。
    #[serde(default = "default_video_seek_thumbnail_tolerance_secs")]
    pub video_seek_thumbnail_tolerance_secs: f64,
    /// シークストリップで採用する画像どうしの最小間隔 (秒)。
    #[serde(default = "default_video_seek_strip_min_interval_secs")]
    pub video_seek_strip_min_interval_secs: f64,
    /// 動画シークストリップの音声波形で、1 画面に表示する時間 (秒)。
    #[serde(default = "default_video_seek_strip_waveform_span_secs")]
    pub video_seek_strip_waveform_span_secs: f64,
    /// 動画シークストリップの表示状態。開閉と表示内容をこの 3 値だけで表す。
    #[serde(default)]
    pub video_seek_strip_state: VideoSeekStripState,
    /// `video_seek_strip_state=None` から上ドラッグで戻す、最後の表示内容。
    ///
    /// Increment 4 の `video_seek_strip_mode` は読み込み alias として引き継ぐ。これは表示中か
    /// どうかを表す state ではなく、明示的な復元先だけを所有する。
    #[serde(default, alias = "video_seek_strip_mode")]
    pub video_seek_strip_last_choice: VideoSeekStripMode,
    /// ストリップが動画のどこを写すか (周辺 / 全体)。表示内容と直交するので、
    /// 場面と波形を行き来しても選択を保つ。
    #[serde(default)]
    pub video_seek_strip_span: crate::video::seek_strip_layout::SeekStripSpan,
    /// ストリップの高さ (最大 / 大 / 中 / 小 / 最小)。
    #[serde(default)]
    pub video_seek_strip_height: crate::video::seek_strip_layout::SeekStripHeight,
    /// 動画シーク位置プレビューの大きさの段階。列の高さとは独立。
    #[serde(default)]
    pub video_seek_preview_size: VideoSeekPreviewSize,
    /// 動画シーク位置プレビューの段階別最大画像幅。保存値は解決時だけ制限する。
    #[serde(default)]
    pub video_seek_preview_size_values: VideoSeekPreviewSizeValues,
    /// 動画・音声シークストリップの段階別高さ。静止画の値とは独立して保存する。
    #[serde(default)]
    pub video_seek_strip_height_values: crate::video::seek_strip_layout::SeekStripHeightValues,
    /// `Shift+S` の巡回に含める表示。**機能自体の非表示ではない** — 外した表示も
    /// 右下のメニューからは選べる。全解除は `sanitize` が既定へ戻す。
    #[serde(default)]
    pub video_seek_strip_cycle: crate::video::seek_strip_layout::SeekStripCycleSet,
    /// native 動画プレゼンターの上部情報バーを常時表示し、映像領域から除外する。
    #[serde(default)]
    pub video_top_bar_locked: bool,
    /// native 動画プレゼンターの下部シークバーを常時表示し、映像領域から除外する。
    #[serde(default)]
    pub video_seek_bar_locked: bool,
    /// シークストリップが表示中なら、その領域も常時確保して映像から除外する。
    /// 下部バー固定との到達可能な組み合わせは `BottomBarLock` が所有する。
    #[serde(default)]
    pub video_seek_strip_locked: bool,
    /// 動画シークのマウスオーバープレビュー表示方針。
    #[serde(default = "default_video_seek_hover_preview_mode")]
    pub video_seek_hover_preview_mode: VideoSeekHoverPreviewMode,
    /// 動画サムネイルストリップ表示中の通常シークバー表示方針。
    #[serde(default = "default_video_seek_bar_with_strip")]
    pub video_seek_bar_with_strip: VideoSeekBarWithStrip,
    /// 旧自動再生設定 (bool)。現在の再生開始挙動では参照せず、設定ファイル互換のため保持する。
    #[serde(default)]
    pub video_autoplay: bool,
    /// 旧動画自動再生ポリシー。現在の UI/再生開始挙動では参照せず、読み込み時に互換正規化する。
    #[serde(default)]
    pub video_autoplay_mode: VideoAutoplayMode,
    /// 終端到達時に先頭から再生を繰り返すか (旧 v0.8.x 以前)。
    /// `video_loop_mode` がデフォルト値 (Off) のときだけ参照され、true なら Full に昇格する。
    /// 新ビルドでは `Settings::save()` の中で `mode != Off` から導出して書き戻すので、
    /// 個別 toggle 経路ではこのフィールドを意識する必要はない。
    #[serde(default)]
    pub video_loop: bool,
    /// 動画フルスクリーン時のループ再生モード (Off / 全体 / チャプター / ブックマーク)。
    /// Phase 0.10 で `video_loop: bool` から拡張。`Settings::sanitize()` の中で旧 bool から
    /// マイグレーションされる。
    #[serde(default)]
    pub video_loop_mode: VideoLoopMode,
    /// 動画フルスクリーン時の連続再生モード。既存ループ設定とは排他で、
    /// ON の間は実再生ループを無効化し、連続再生を優先する。
    #[serde(default)]
    pub video_continuous_mode: crate::video::VideoContinuousMode,
    /// 起動時にミュートで開始するか (オフィス環境などでの保険)。
    #[serde(default)]
    pub video_start_muted: bool,
    /// HUD のミュートボタン / M キーで最後に選んだ動画ミュート状態。
    /// `video_start_muted` は起動時だけ true 方向に効く安全スイッチで、こちらは
    /// 起動後の動画切替と次回起動へ引き継ぐ現在のミュート状態。
    #[serde(default)]
    pub video_muted: bool,
    /// 全動画に共通して適用する表示用の色調補正と Creative LUT。
    /// 入力色空間の変換ではなく、デコード後のプレビュー見た目だけを変更する。
    #[serde(default)]
    pub video_adjustments: crate::creative_lut::VideoAdjustments,
    /// native presenter の動画拡大・縮小方法。
    #[serde(default)]
    pub video_scale_filter: VideoScaleFilter,
    /// 動画縮小時の Lanczos3 のなめらかさ。静止画側とは独立した設定。
    #[serde(default)]
    pub video_downscale_smoothing_percent: u32,
    /// Anime4K の動画再生時間予算。静止画側の Anime4K 選択とは独立。
    #[serde(default)]
    pub video_anime4k_budget: crate::video::anime4k_policy::VideoAnime4kBudgetPreset,
    /// 最後に測定した native presenter GPU の結果。adapter/driver が違えば使わない。
    #[serde(default)]
    pub video_anime4k_measurement:
        Option<crate::video::anime4k_policy::VideoAnime4kMeasurementCache>,
    /// 全動画で共有する動画補正の保存スロット (10個)。
    #[serde(default)]
    pub video_preset_slots: crate::creative_lut::VideoPresetSlots,
    /// 動画ファイルごとの最終再生位置 (絶対パス → 秒)。
    /// `VideoPlayer::open` 時に自動 resume、5 秒ごと + drop 時に保存。
    /// 動画末尾近く (残り 5 秒以内) は 0 にリセットして "次回最初から" の挙動。
    #[serde(default)]
    pub video_resume_positions: std::collections::HashMap<String, VideoResumePosition>,
    /// 最後まで視聴した動画・音声の正規化済み絶対パス。再生位置の復元とは独立。
    #[serde(default)]
    pub video_watched_to_end: std::collections::HashSet<String>,
    /// 明示的に選んだ音声トラック。再生位置とは独立してファイルごとに保持する。
    #[serde(default)]
    pub video_audio_track_choices:
        std::collections::HashMap<String, crate::video::SavedAudioTrackChoice>,
    /// 一覧から明示的に動画を開いたとき、保存済み resume 位置を使わず先頭から開くか。
    /// (v0.9.0 リリース済みの bool。位置復元マトリクスの「動画 × 一覧から開く」セルの保存先を
    /// 兼ねる。互換のため enum 化せず bool のまま残す。アクセスは `Settings::video_open_resume`
    /// / `set_video_open_resume` 経由)。
    #[serde(default)]
    pub video_grid_open_starts_from_beginning: bool,
    /// 動画を Ctrl+↑↓ / ホイール / キーで移動したとき、続きから再生するか最初からか。
    /// (位置復元マトリクス「動画 × Ctrl+↑↓ 移動」。既定 = 続きから = 従来挙動)
    #[serde(default)]
    pub video_nav_resume: ResumeMode,
    /// ZIP/PDF を一覧や起動引数/SendTo から開いたとき、保存済み読書位置 (続き)
    /// から開くか先頭からか。
    /// (位置復元マトリクス「ZIP/PDF × 明示オープン」。既定 = 続きから = 従来挙動)
    #[serde(default)]
    pub book_open_resume: ResumeMode,
    /// ZIP/PDF を Ctrl+↑↓ フォルダナビで移動したとき、続きから開くか先頭からか。
    /// (位置復元マトリクス「ZIP/PDF × Ctrl+↑↓ 移動」。既定 = 先頭から = 従来「フォルダ先頭着地」)
    #[serde(default = "default_resume_from_start")]
    pub book_nav_resume: ResumeMode,
    /// 音声 (音楽ビュー) を一覧から明示的に開いたとき、続きから再生するか最初からか。
    /// (位置復元マトリクス「音声 × 一覧から開く」。既定 = 最初から = 従来「常に先頭再生」)
    #[serde(default = "default_resume_from_start")]
    pub music_open_resume: ResumeMode,
    /// 音声を ↓↑ / ホイール / Ctrl+↑↓ / キーで移動したとき、続きから再生するか最初からか。
    /// (位置復元マトリクス「音声 × 移動」。既定 = 最初から。誤って別曲へ行って戻っても頭から)
    #[serde(default = "default_resume_from_start")]
    pub music_nav_resume: ResumeMode,
    /// Pitch-class palette selected from the music HUD.
    #[serde(default)]
    pub music_note_color_scheme: crate::music_note_color::MusicNoteColorScheme,
    /// Full-song bass/key analysis policy, captured when the next song opens.
    #[serde(default)]
    pub music_bass_analysis: MusicBassAnalysis,
    /// ユーザーが開いた本 / 動画 / 音声を閲覧履歴に記録するか。
    #[serde(default = "default_true")]
    pub reading_history_enabled: bool,
    /// 閲覧履歴の保持件数。既定 1000、上限 1000。
    #[serde(default = "default_reading_history_limit")]
    pub reading_history_limit: usize,
    /// ハードウェアデコードを利用するか (Windows D3D11VA)。D3D11VA 非対応 codec は
    /// SW で再生し、D3D11VA 対応 codec の HW 初期化 / open 失敗はエラーとして扱う。
    /// HEVC / 4K 動画の CPU 負荷を大きく下げるため既定 ON。GPU ドライバの不具合等で
    /// HW 経路だけ問題が出る場合は環境設定から OFF に切り替えて回避できる。
    #[serde(default = "default_true")]
    pub video_hw_decode: bool,
    /// 動画の画面の左クリック (egui の動画ではタップも) で再生 / 一時停止するか。§1.1147
    #[serde(default = "default_true")]
    pub video_click_toggles_playback: bool,
    /// インターレース動画のデインターレース処理。
    /// Auto は FFmpeg frame の interlaced flag または stream field_order が
    /// interlaced を示す場合に bwdif を適用する。
    #[serde(default)]
    pub video_deinterlace: VideoDeinterlaceMode,
    /// 動画・音声の同 stem の sidecar 画像を代表サムネイルに使うか。
    /// 例: movie.mp4 + movie.jpg、song.mp3 + song.jpg を同じフォルダへ置く。
    /// released field 名と既定 true は維持する。既存 OFF は音声にも適用する。
    /// OFF の場合、動画は Windows Shell、MP3 は埋め込み画像へ進む。
    /// 動画のピン留めフレームは本設定とは独立で常に最優先。
    #[serde(default = "default_true")]
    pub video_thumb_use_sidecar_image: bool,
    /// 動画タイルモードの列数 (Phase 6.D)。タイル中 Ctrl+Wheel で
    /// 4/6/10/16/20/26/30 のいずれかに切替可能。値が範囲外なら 10 にクランプ。
    #[serde(default = "default_video_tile_columns")]
    pub video_tile_columns: usize,
    /// 動画フルスクリーンを「メインウィンドウ内ウィンドウ再生」(in-window) で
    /// 行うか。false = 従来のモニタ全面フルスクリーン。動画 HUD のウィンドウ /
    /// 全画面トグルボタンで切り替え、ここに永続化する。
    #[serde(default)]
    pub video_in_window_mode: bool,
    /// 画像・動画・音声ビューアをメイン一覧から分離した別ウィンドウで開くモード。
    /// Phase 1 では永続設定とキー操作だけを用意し、実際の detached host は後続で接続する。
    #[serde(default)]
    pub detached_viewer_enabled: bool,
    /// 画像/動画/音声を別ウィンドウで開く。画像系アイテム (通常画像 / ZIP 内画像 / PDF ページ)
    /// は開くたびに detached image window を残し、動画/音声は単一の detached media window を再利用する。
    #[serde(default)]
    pub detached_viewer_open_images_in_window: bool,
    /// フル機能モードのサブオプション「動画・音声は別ウィンドウで再生」(§1.7)。
    /// ON にすると、フル機能モードでも動画/音声だけは複数ウィンドウモードと同じ
    /// 独立メディアウィンドウ (live-park する単一窓) で再生する。
    /// 実効判定は `effective_media_in_media_window()` を使うこと
    /// (複数ウィンドウモードでは常にメディア窓なので、このフラグは見ない)。
    #[serde(default)]
    pub fullfeature_media_window: bool,
    /// 旧版の論理配置。物理配置への移行用に読み取り、以後は書き換えない。
    #[serde(default)]
    pub detached_viewer_window_placement: Option<DetachedViewerWindowPlacement>,
    /// 別ウィンドウビューアの通常時の物理外枠配置。旧値より優先して読み込む。
    #[serde(default)]
    pub detached_viewer_window_physical_placement:
        Option<crate::detached_window_geometry::PhysicalWindowPlacement>,

    // ── VST3 プラグイン処理 (v0.9.0+) ──
    //
    // 動画音声を VST3 プラグインで加工 (LUFS 測定 / EQ 等)。デフォルト OFF。
    // 詳細は docs/vst3-integration.md 参照。
    /// VST3 プラグイン処理を有効にするか。OFF (= デフォルト) なら bridge プロセスを
    /// 起動せず、音声経路もパススルー (オーバーヘッドゼロ)。
    #[serde(default)]
    pub vst3_enabled: bool,
    /// VST3 プラグインのチェーン (= 適用順序の配列)。配列の先頭から順番に音声を通す。
    /// 各エントリは個別に bypass トグル可能 (ロード状態は維持しつつスルー)。
    /// 起動時に自動ロードされる (= ユーザーが管理ウィンドウで都度設定し直す必要がない)。
    #[serde(default)]
    pub vst3_plugins: Vec<Vst3PluginEntry>,
    /// (deprecated) v0.9.0 開発初期版で使われていた単一プラグインパス。
    /// 読み込み時に `vst3_plugins` に migration するための互換フィールド。
    /// 一度 migrate されると settings.json への次回書き込みで消える。
    #[serde(default)]
    pub vst3_plugin_path: Option<String>,
    /// (deprecated) 同上。`Vst3PluginEntry::state` に migration する。
    #[serde(default)]
    pub vst3_plugin_state: Option<String>,
    /// プラグイン GUI の表示状態。V キー / 管理ウィンドウのトグル状態を永続化する。
    /// 全プラグイン共通の一斉トグル状態として扱う (個別表示の覚え書きはしない)。
    #[serde(default = "default_true")]
    pub vst3_gui_visible: bool,
    /// EffeTune へ渡す前に 0 dBFS 超のサンプルを抑える。設定の確定時に音声処理へ公開する。
    #[serde(default = "default_true")]
    pub effetune_pre_limiter_enabled: bool,
    /// 起動後の最初の適格なローカル動画再生で音響調整の窓を非アクティブ表示する。
    #[serde(default)]
    pub effetune_auto_open_on_video: bool,
    /// メイン最小化中も、表示していた音響調整の窓を残す。
    #[serde(default)]
    pub effetune_keep_visible_when_minimized: bool,
    /// 音響調整の窓を Windows のタスクバーに表示する。確定時に controller へ公開する。
    #[serde(default = "default_true")]
    pub effetune_show_in_taskbar: bool,
    /// EffeTune GUI の最後の位置と外枠サイズ。
    #[serde(default)]
    pub effetune_gui_pos: Option<(i32, i32)>,
    #[serde(default)]
    pub effetune_gui_size: Option<(u32, u32)>,
    /// 動画フルスクリーン再生中、動画を右上 1/4 に縮小表示する (= プラグイン作業領域確保用)。
    /// false (= 既定): 動画はフルスクリーン全体を使う。
    /// true: 動画を右上 1/4 (幅・高さ各 1/2 = 面積 1/4) に縮小、左下 3/4 はプラグイン GUI 用に空く。
    #[serde(default)]
    pub vst3_video_compact: bool,
    /// 動画再生中 VST3 パネルの左上位置 (viewport/native overlay 内の logical points)。
    /// 解像度・DPI・モニター構成変更で画面外になる場合は、表示時に画面内へ clamp する。
    #[serde(default)]
    pub vst3_panel_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub vst3_chain_slots: Vst3ChainPresetSlots,

    // ── 音量ノーマライズ (v0.10+) ──
    //
    // 動画ごとに -14 LUFS 相当に揃える音量自動調整。グローバル ON/OFF。
    // 測定値は別 DB (`audio_normalize.db`) にファイル単位でキャッシュ。
    /// グローバル ON/OFF。OFF (既定) なら gain は常に 1.0。
    #[serde(default)]
    pub audio_normalize_enabled: bool,
    /// ターゲット音量 (LUFS の千分の一単位、整数で持つ)。
    /// 既定 -14000 (= -14.000 LUFS、YouTube/Spotify 相当)。
    /// 直接編集される可能性を考慮し、使用時は `clamped_audio_normalize_target_lufs_milli()` で
    /// `-60_000..=0` にクランプする。
    #[serde(default = "default_audio_normalize_target_lufs_milli")]
    pub audio_normalize_target_lufs_milli: i32,

    // ── settings.json 内部メタ ──
    /// 直近にこの settings.json を書き込んだ mIV のバージョン。
    /// `Settings::load` でアプリの現バージョンと比較し、変わっていれば
    /// 旧版のスナップショットを `settings.json.preupgrade-v<old>` として
    /// 退避する (= バージョン跨ぎの安全網)。
    /// 新規 (= 過去に保存履歴なし) や旧コードで保存された JSON では None。
    #[serde(default)]
    pub last_seen_version: Option<String>,
    /// 最後に利用者が「重要な変更点」を閉じた版。起動しただけでは進めない。
    /// 欠落値は load 時に前回起動版へ初期化する。版記録のない保存済み設定は
    /// 書庫の告知直前の区切り、新規は現行版とし、保存を抑止した起動では初期化しない。
    #[serde(default)]
    pub whats_new_acknowledged_version: Option<String>,
}

/// VST3 プラグインチェーンの 1 エントリ。
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
pub struct Vst3PluginEntry {
    /// .vst3 ファイル / バンドルディレクトリへの絶対パス。
    pub path: String,
    /// true ならこのスロットを音声処理でスキップ (= ロード済みのままパススルー)。
    /// false なら通常通り `IAudioProcessor::process` を呼ぶ。
    #[serde(default)]
    pub bypass: bool,
    /// プラグイン側の現在状態 (= IComponent::getState chunk) を Base64 エンコードしたもの。
    /// 終了時に bridge から取得し、次回起動時に復元する (= EQ カーブ等が保持される)。
    ///
    /// **`Arc<str>` で持つ理由** (v3.3.1): 実測でこの chunk は 1 プラグインあたり
    /// 数 MB に達し、実機では `settings.db` 36.7MB の 98% を占めていた。`Settings` は
    /// 保存のたびに 2 回 clone されるため、`String` のままだと **書き直さないと
    /// 分かっている** 行のために毎回 20ms 超の deep copy を払っていた。共有不変参照に
    /// すると clone が参照カウントの加算だけになり、同時に `settings_db` 側の dirty
    /// 判定を `Arc::ptr_eq` の O(1) 比較にできる (`vst3_chain_unchanged`)。
    /// 中身を書き換えるのではなく、常に新しい `Arc` を差し替えること。
    #[serde(default)]
    pub state: Option<std::sync::Arc<str>>,
    /// ユーザーが個別に GUI × で閉じた状態を永続化する (= 2026-04 ユーザー要望)。
    /// true: 起動後の VST 一括表示 (= VST ボタン / `set_all_guis_visible(true)`) で
    /// このスロットの GUI は表示されない。`show_slot_gui` の明示呼び出し
    /// (= パネルの「GUI」ボタン) で false に戻る。
    /// false (= 既定): 通常通り表示候補に含まれる。
    #[serde(default)]
    pub user_hidden: bool,
    /// プラグイン GUI ウィンドウの **デスクトップ位置** (画面座標、左上点)。
    /// 終了時 / VST3 OFF / chain rebuild の直前に `GetWindowRect` で取得して保存。
    /// 次回起動時に CreateWindowExW のデフォルト位置の代わりに使う (= 2026-05 ユーザー要望
    /// 「ウィンドウ位置を復元してほしい」)。
    /// None: 過去保存なし (= 初回 / 復元情報を破棄したい時)、デフォルト中央配置を使う。
    #[serde(default)]
    pub gui_pos: Option<(i32, i32)>,
    /// プラグイン GUI ウィンドウの **外枠サイズ** (= title bar 込みの outer rect)。
    /// resizable プラグインがユーザーリサイズで広げた状態を覚える用。非 resizable
    /// プラグインの場合はプラグイン要求値が優先されるので保存しても基本使われない
    /// (記録は残しておくが復元時の参照は resizable プラグインのみに限定)。
    #[serde(default)]
    pub gui_size: Option<(u32, u32)>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Vst3ChainPresetSlot {
    pub name: String,
    #[serde(default)]
    pub plugins: Vec<Vst3PluginEntry>,
    #[serde(default = "default_true")]
    pub gui_visible: bool,
    #[serde(default)]
    pub video_compact: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
pub struct Vst3ChainPresetSlots {
    pub slots: [Option<Vst3ChainPresetSlot>; 10],
}

/// 動画音量の既定値。0dB (= boost なし)。
pub const VIDEO_VOLUME_DEFAULT: f64 = 1.0;
/// 動画音量フェーダーのミュート端。UI では -∞dB と表示し、内部ゲインは 0.0 にする。
pub const VIDEO_VOLUME_MUTE_DB: f64 = -80.0;
/// 動画音量の上限。+18dB は約 794% の手動 boost。
pub const VIDEO_VOLUME_MAX_DB: f64 = 18.0;
/// 動画音量の上限を線形ゲインで保持する。既存 settings.json 互換のため保存値は線形。
pub const VIDEO_VOLUME_MAX: f64 = 7.943_282_347_242_816;
/// HUD / 設定 UI の dB フェーダー目盛り。隣接目盛り間を線形補間する。
pub const VIDEO_VOLUME_FADER_DB_MARKS: [f64; 10] = [
    -80.0, -60.0, -40.0, -20.0, -10.0, -5.0, 0.0, 6.0, 12.0, 18.0,
];
/// キーボード音量変更は表示目盛り間をさらにこの数で分割する。
pub const VIDEO_VOLUME_KEY_STEPS_PER_FADER_MARK: usize = 4;

pub fn clamp_video_volume(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, VIDEO_VOLUME_MAX)
    } else {
        VIDEO_VOLUME_DEFAULT
    }
}

pub fn video_volume_db_to_linear(db: f64) -> f64 {
    if !db.is_finite() {
        return VIDEO_VOLUME_DEFAULT;
    }
    let db = db.clamp(VIDEO_VOLUME_MUTE_DB, VIDEO_VOLUME_MAX_DB);
    if db <= VIDEO_VOLUME_MUTE_DB {
        0.0
    } else {
        clamp_video_volume(10.0_f64.powf(db / 20.0))
    }
}

pub fn video_volume_linear_to_db(value: f64) -> f64 {
    let value = clamp_video_volume(value);
    if value <= 0.0 {
        VIDEO_VOLUME_MUTE_DB
    } else {
        (20.0 * value.log10()).clamp(VIDEO_VOLUME_MUTE_DB, VIDEO_VOLUME_MAX_DB)
    }
}

pub fn video_volume_db_to_fader_pos(db: f64) -> f64 {
    let db = if db.is_finite() {
        db.clamp(VIDEO_VOLUME_MUTE_DB, VIDEO_VOLUME_MAX_DB)
    } else {
        0.0
    };
    let marks = &VIDEO_VOLUME_FADER_DB_MARKS;
    if db <= marks[0] {
        return 0.0;
    }
    let last = marks.len() - 1;
    if db >= marks[last] {
        return 1.0;
    }
    for i in 0..last {
        let lo = marks[i];
        let hi = marks[i + 1];
        if db >= lo && db <= hi {
            let local = (db - lo) / (hi - lo);
            return (i as f64 + local) / last as f64;
        }
    }
    video_volume_db_to_fader_pos(0.0)
}

pub fn video_volume_fader_pos_to_db(pos: f64) -> f64 {
    let pos = if pos.is_finite() {
        pos.clamp(0.0, 1.0)
    } else {
        video_volume_db_to_fader_pos(0.0)
    };
    let marks = &VIDEO_VOLUME_FADER_DB_MARKS;
    let last = marks.len() - 1;
    if pos <= 0.0 {
        return marks[0];
    }
    if pos >= 1.0 {
        return marks[last];
    }
    let scaled = pos * last as f64;
    let i = scaled.floor() as usize;
    let local = scaled - i as f64;
    marks[i] + (marks[i + 1] - marks[i]) * local
}

pub fn video_volume_linear_to_fader_pos(value: f64) -> f64 {
    video_volume_db_to_fader_pos(video_volume_linear_to_db(value))
}

pub fn video_volume_fader_pos_to_linear(pos: f64) -> f64 {
    video_volume_db_to_linear(video_volume_fader_pos_to_db(pos))
}

pub fn step_video_volume_by_fader_key_step(value: f64, direction: i32) -> f64 {
    if direction == 0 {
        return clamp_video_volume(value);
    }
    let total_steps =
        (VIDEO_VOLUME_FADER_DB_MARKS.len() - 1) * VIDEO_VOLUME_KEY_STEPS_PER_FADER_MARK;
    let scaled = video_volume_linear_to_fader_pos(value) * total_steps as f64;
    let step = if direction > 0 {
        (scaled + 1.0e-9).floor() as i32 + 1
    } else {
        (scaled - 1.0e-9).ceil() as i32 - 1
    };
    let step = step.clamp(0, total_steps as i32) as usize;
    video_volume_fader_pos_to_linear(step as f64 / total_steps as f64)
}

pub fn format_video_volume_db(value: f64) -> String {
    let db = video_volume_linear_to_db(value);
    if db <= VIDEO_VOLUME_MUTE_DB + 0.05 {
        "-∞ dB".to_string()
    } else if db.abs() < 0.05 {
        "0 dB".to_string()
    } else {
        format!("{db:+.1} dB")
    }
}

pub fn clamp_fullscreen_cursor_hide_delay_secs(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(
            FULLSCREEN_CURSOR_HIDE_DELAY_MIN_SECS,
            FULLSCREEN_CURSOR_HIDE_DELAY_MAX_SECS,
        )
    } else {
        FULLSCREEN_CURSOR_HIDE_DELAY_DEFAULT_SECS
    }
}

/// 音量ノーマライズの target_lufs_milli 既定値 (= -14.000 LUFS、YouTube/Spotify 相当)。
fn default_audio_normalize_target_lufs_milli() -> i32 {
    -14_000
}

/// 音量ノーマライズの target_lufs_milli 範囲 (= -60 LUFS 〜 0 LUFS)。
/// 設定ファイル直接編集で異常値が入っても DB キーが無限に増える事故を防ぐためクランプする。
pub const AUDIO_NORMALIZE_TARGET_LUFS_MILLI_MIN: i32 = -60_000;
pub const AUDIO_NORMALIZE_TARGET_LUFS_MILLI_MAX: i32 = 0;

/// 動画タイルモード列数の候補 (Phase 6.D)。
/// 4 は縦長ディスプレイ向け (6 列でもタイルが小さいため)。
pub const VIDEO_TILE_COLUMN_CANDIDATES: &[usize] = &[4, 6, 10, 16, 20, 26, 30];

/// タイルサムネイルを新規抽出するときの固定幅 (px)。高さは動画のアスペクト比から導出。
/// 列数・モニター解像度・どのモニターで再生するかに依らず常にこの幅で抽出・保存するため、
/// キャッシュは「動画 × 絶対 PTS」で 1 行に集約され、列数を切り替えても解像感が混ざらない。
/// 640px の根拠: 6 列@4K (= 従来の常用抽出値) と一致するので既存キャッシュを無駄にせず、
/// 縦長モニターでの 4 列 (表示 ~540px) も縮小表示でシャープ。横長 4K での 4 列
/// (表示 ~960px) だけ ~1.5x の拡大描画になるが、スクラブ一覧用途として許容する。
pub const VIDEO_TILE_EXTRACT_WIDTH: u32 = 640;
/// ホイール動画ナビゲーション中に表示する resume プレビューの抽出幅。
/// タイル一覧より大きめにしつつ、4K/8K 原寸 RGBA を overlay にアップロードして
/// GPU/VRAM 圧迫を再発させない上限にする。
pub const VIDEO_RESUME_PREVIEW_EXTRACT_WIDTH: u32 = 1280;

fn default_video_tile_columns() -> usize {
    10
}

/// 旧動画自動再生ポリシー。設定ファイル互換用に残す。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VideoAutoplayMode {
    /// 一覧から明示的に開いたときだけ再生する。フルスクリーン中の移動では一時停止。
    #[default]
    Off,
    /// 旧設定互換。読み込み時に Off に正規化する。
    OnlyFromGrid,
    /// 常に自動再生 (= 旧 video_autoplay=true 相当)。
    Always,
}

/// mIV Remote の H.264 encoder 設定。
///
/// 永続表現を runtime の `EncoderPreference::Encoder(H264EncoderKind)` から分離し、
/// settings.db には常に `Auto` / `Nvenc` などの単純な variant 名を保存する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RemoteVideoEncoder {
    #[default]
    Auto,
    Nvenc,
    Qsv,
    Amf,
    MediaFoundation,
    OpenH264,
}

/// mIV Remote の既定画質。正本 §6.4 の 4 段階を永続化する設定側の型。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RemoteVideoQuality {
    Minimum,
    Low,
    #[default]
    Standard,
    High,
}

fn default_remote_video_segment_window() -> usize {
    30
}

impl VideoAutoplayMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "一覧から開いたときだけ再生する",
            Self::OnlyFromGrid => "一覧から開いたときだけ再生する",
            Self::Always => "常に自動再生する",
        }
    }
    pub fn all() -> &'static [Self] {
        &[Self::Off, Self::Always]
    }
}

/// スライドショーで画像を表示する順番。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SlideshowOrder {
    #[default]
    List,
    Random,
}

impl SlideshowOrder {
    pub fn label(self) -> &'static str {
        match self {
            Self::List => "一覧順",
            Self::Random => "ランダム",
        }
    }
}

/// スライドショーがフォルダ末尾に到達したときの動作。
///
/// `LoopFolder` (既定) はフォルダ内で先頭の静止画系へ折り返す (旧来挙動)。
/// `NextFolder` は手動 Ctrl+↓ と同じ skip-walk で次フォルダへ進む (ただし判定述語は
/// 静止画ありに限定し、動画のみ・画像なしフォルダは飛ばす。skip_limit 内に静止画
/// フォルダが無ければ停止)。`Stop` は末尾で停止する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SlideshowEndAction {
    #[default]
    LoopFolder,
    NextFolder,
    Stop,
}

impl SlideshowEndAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::LoopFolder => "フォルダ内でループ",
            Self::NextFolder => "次のフォルダへ進む",
            Self::Stop => "最後で停止",
        }
    }
}

/// 動画フルスクリーン時のループ再生モード。
///
/// Off → Full → Chapter → Bookmark → Off の 4 段階サイクル。
/// チャプター / ブックマークが空の動画では当該段階は cycle でスキップされ、
/// 既に当該モードのまま当該データ無しの動画に移動した場合は Full と等価に振る舞う
/// (= ボタンの見た目はユーザー意図のモードを維持しつつ、実効的な loop は全体ループ)。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VideoLoopMode {
    #[default]
    Off,
    Full,
    Chapter,
    Bookmark,
}

impl VideoLoopMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "ループしない",
            Self::Full => "全体ループ",
            Self::Chapter => "チャプターループ",
            Self::Bookmark => "ブックマークループ",
        }
    }
    pub fn all() -> &'static [Self] {
        &[Self::Off, Self::Full, Self::Chapter, Self::Bookmark]
    }
}

/// `current` の **次** の loop モードを返す。`has_ch` / `has_bm` が false の段階は
/// 飛ばす。Off → Full → Chapter → Bookmark → Off の循環順。
///
/// 「現在モードが無効」のケース (動画移動でモードを保持しているが新動画では当該
/// データが無い) は、循環順の **次** の有効モードを返す:
/// - `(Chapter, has_ch=false, has_bm=true)` → Bookmark
/// - `(Chapter, has_ch=false, has_bm=false)` → Off (Bookmark もスキップ)
/// - `(Bookmark, has_bm=false, ...)` → Off (Bookmark の次は Off で常に有効)
pub fn cycle_loop_mode(current: VideoLoopMode, has_ch: bool, has_bm: bool) -> VideoLoopMode {
    let order = [
        VideoLoopMode::Off,
        VideoLoopMode::Full,
        VideoLoopMode::Chapter,
        VideoLoopMode::Bookmark,
    ];
    let mut idx = order.iter().position(|m| *m == current).unwrap_or(0);
    for _ in 0..order.len() {
        idx = (idx + 1) % order.len();
        match order[idx] {
            VideoLoopMode::Chapter if !has_ch => continue,
            VideoLoopMode::Bookmark if !has_bm => continue,
            m => return m,
        }
    }
    VideoLoopMode::Off
}

/// 「ユーザーが選んでいる mode」と「現動画で実際に効く mode」を分離する。
/// チャプター/ブックマーク無しの動画では Chapter/Bookmark は Full に降格される。
/// HUD 表示には設定値 (= `mode`) を使い、再生挙動には effective を使う。
pub fn effective_loop_mode(mode: VideoLoopMode, has_ch: bool, has_bm: bool) -> VideoLoopMode {
    match mode {
        VideoLoopMode::Chapter if !has_ch => VideoLoopMode::Full,
        VideoLoopMode::Bookmark if !has_bm => VideoLoopMode::Full,
        other => other,
    }
}

/// `starts` (finite + nonneg + sort + dedup 前提) の中で、`t` 以下の最大値を返す。
/// ループ境界の「現在区間の開始秒」を求めるのに使う。
pub fn start_at(starts: &[f64], t: f64) -> Option<f64> {
    starts.iter().rev().copied().find(|s| *s <= t)
}

/// `starts` (finite + nonneg + sort + dedup 前提) の中で、`v` より大きい最小値を返す。
/// ループ境界の「次の境界 = 現在区間の end」を求めるのに使う。
pub fn first_boundary_after(starts: &[f64], v: f64) -> Option<f64> {
    starts.iter().copied().find(|s| *s > v)
}

/// 境界 tick の判定結果。`tick_native_video_loop_boundary` から呼ばれる純関数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BoundaryDecision {
    /// serial 変化 / 巻き戻り → seek を起こさず baseline (last_loop_pos と
    /// loop_target_secs) を更新するだけ。
    BaselineUpdate,
    /// 境界跨ぎ → `seek_to` (= prev_pos が属する区間の開始秒) へ seek。
    Loop { seek_to: f64 },
    /// 何もしない (= まだ境界手前)。
    Continue,
}

/// 境界 tick の判定純関数。`prev_pos` 側の区間で `prev_start` / `next_boundary`
/// を計算する前提 (= 跨いだ瞬間 cur が次区間に入っていても見逃さない)。
///
/// `tol` は境界手前の小マージン (フレーム間隔吸収用、20ms 程度)。`prev_pos < boundary`
/// は厳密判定 (左辺は tol 引かない) — `prev_pos=9.99`, `boundary=10.00` で `prev_pos < boundary - tol`
/// を採ると false になり境界跨ぎを見逃すため。
pub fn decide_boundary_action(
    prev_pos: f64,
    prev_serial: u64,
    cur: f64,
    serial: u64,
    prev_start: f64,
    next_boundary: Option<f64>,
    tol: f64,
) -> BoundaryDecision {
    if serial != prev_serial || cur < prev_pos {
        return BoundaryDecision::BaselineUpdate;
    }
    // 「前進していること」だけを微小 epsilon で確認する (Codex P1 第10ラウンド):
    // 旧 `cur >= prev_pos + tol * 0.5` (= tol/2 = 10ms) は厳しすぎて、低速再生 (0.5x)
    // や高頻度 tick で 1 tick 分の進行が 10ms 未満になると境界を見逃した。
    // FORWARD_PROGRESS_EPSILON 超の前進があれば通常再生・低速再生・stutter 後の進行の
    // いずれでも検出でき、pause/scrub の `cur == prev_pos` だけが除外される
    // (= 誤発火防止としては十分)。strict `>` 比較なので、ちょうど 1us の進行は
    // 不発になるが実用上問題ない (clock 解像度より十分粗い)。
    const FORWARD_PROGRESS_EPSILON: f64 = 1.0e-6;
    let boundary = next_boundary.unwrap_or(f64::INFINITY);
    if prev_pos < boundary && cur >= boundary - tol && cur > prev_pos + FORWARD_PROGRESS_EPSILON {
        return BoundaryDecision::Loop {
            seek_to: prev_start,
        };
    }
    BoundaryDecision::Continue
}

/// 動画再生時のデインターレース設定。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VideoDeinterlaceMode {
    /// デコードフレームまたはストリームが interlaced と示しているときだけ bwdif を適用する。
    #[default]
    Auto,
    /// 常に bwdif を適用する。メタデータが壊れている素材向け。
    On,
    /// デインターレースしない。
    Off,
}

impl VideoDeinterlaceMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自動",
            Self::On => "常に有効",
            Self::Off => "無効",
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Auto, Self::On, Self::Off]
    }

    pub fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub fn force_all_frames(self) -> bool {
        matches!(self, Self::On)
    }
}

fn default_video_volume() -> f64 {
    VIDEO_VOLUME_DEFAULT
}

fn default_video_speed_cycle() -> Vec<f64> {
    vec![1.0, 1.5, 2.0]
}

pub(crate) fn sanitized_video_speed_cycle(values: &[f64]) -> Vec<f64> {
    let mut values: Vec<f64> = values
        .iter()
        .copied()
        .filter(|v| crate::video::clock::PLAYBACK_SPEED_CHOICES.contains(v))
        .collect();
    values.sort_by(f64::total_cmp);
    values.dedup();
    if values.len() < 2 {
        default_video_speed_cycle()
    } else {
        values
    }
}

fn default_video_playback_speed() -> f64 {
    1.0
}

pub const VIDEO_SEEK_SECONDS_MIN: u32 = 1;
pub const VIDEO_SEEK_SECONDS_MAX: u32 = 600;
pub const VIDEO_SEEK_SMALL_DEFAULT_SECS: u32 = 1;
pub const VIDEO_SEEK_MEDIUM_DEFAULT_SECS: u32 = 5;
pub const VIDEO_SEEK_LARGE_DEFAULT_SECS: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoSeekStep {
    Small,
    Medium,
    Large,
}

fn default_video_seek_small_secs() -> u32 {
    VIDEO_SEEK_SMALL_DEFAULT_SECS
}

fn default_video_seek_medium_secs() -> u32 {
    VIDEO_SEEK_MEDIUM_DEFAULT_SECS
}

fn default_video_seek_large_secs() -> u32 {
    VIDEO_SEEK_LARGE_DEFAULT_SECS
}

pub const VIDEO_SEEK_THUMBNAIL_TOLERANCE_MIN_SECS: f64 = 0.0;
pub const VIDEO_SEEK_THUMBNAIL_TOLERANCE_MAX_SECS: f64 = 30.0;
pub const VIDEO_SEEK_THUMBNAIL_TOLERANCE_DEFAULT_SECS: f64 = 1.0;

pub const VIDEO_SEEK_STRIP_MIN_INTERVAL_MIN_SECS: f64 = 0.1;
pub const VIDEO_SEEK_STRIP_MIN_INTERVAL_MAX_SECS: f64 = 1800.0;
pub const VIDEO_SEEK_STRIP_MIN_INTERVAL_DEFAULT_SECS: f64 = 15.0;

pub const VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MIN_SECS: f64 = 5.0;
pub const VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MAX_SECS: f64 = 10_800.0;
pub const VIDEO_SEEK_STRIP_WAVEFORM_SPAN_DEFAULT_SECS: f64 = 180.0;

fn default_video_seek_thumbnail_tolerance_secs() -> f64 {
    VIDEO_SEEK_THUMBNAIL_TOLERANCE_DEFAULT_SECS
}

/// 下部バーと、その上に表示するストリップの固定状態。
///
/// 到達できるのはこの 3 つだけで、「バー非固定 + ストリップ固定」は表現できない。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BottomBarLock {
    #[default]
    None,
    BarOnly,
    BarAndStrip,
}

impl BottomBarLock {
    /// 永続化用の 2 つの bool から実行時の固定状態を復元する。
    ///
    /// `(false, true)` はストリップ固定の前提となるバー固定がない無効値なので、
    /// バーだけを勝手に有効化せず `None` へ正規化する。
    pub const fn from_settings(bar_locked: bool, strip_locked: bool) -> Self {
        match (bar_locked, strip_locked) {
            (true, true) => Self::BarAndStrip,
            (true, false) => Self::BarOnly,
            (false, _) => Self::None,
        }
    }

    /// 実行時の固定状態を永続化用の 2 つの bool へ戻す。
    pub const fn to_settings(self) -> (bool, bool) {
        match self {
            Self::None => (false, false),
            Self::BarOnly => (true, false),
            Self::BarAndStrip => (true, true),
        }
    }

    /// 下部バー固定を変更する。バー固定を外すとストリップ固定も同時に外れる。
    pub const fn with_bar(self, locked: bool) -> Self {
        if !locked {
            Self::None
        } else {
            match self {
                Self::None | Self::BarOnly => Self::BarOnly,
                Self::BarAndStrip => Self::BarAndStrip,
            }
        }
    }

    /// ストリップ固定を変更する。ストリップ固定を有効にするとバー固定も有効になる。
    pub const fn with_strip(self, locked: bool) -> Self {
        if locked {
            Self::BarAndStrip
        } else {
            match self {
                Self::BarAndStrip => Self::BarOnly,
                Self::None | Self::BarOnly => self,
            }
        }
    }

    pub const fn bar_locked(self) -> bool {
        matches!(self, Self::BarOnly | Self::BarAndStrip)
    }

    pub const fn strip_locked(self) -> bool {
        matches!(self, Self::BarAndStrip)
    }
}

/// 動画シークストリップの表示内容 (`None` から戻すための非 empty 選択)。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum VideoSeekStripMode {
    #[default]
    Thumbnails,
    Waveform,
}

impl VideoSeekStripMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Thumbnails => "場面",
            Self::Waveform => "波形",
        }
    }
}

/// 動画シークストリップの persisted source of truth。
///
/// 開閉 bool と表示 mode を別々に持たず、この 3 値だけを巡回・保存する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum VideoSeekStripState {
    #[default]
    None,
    Thumbnails,
    Waveform,
}

impl VideoSeekStripState {
    pub const fn cycle(self) -> Self {
        match self {
            Self::None => Self::Thumbnails,
            Self::Thumbnails => Self::Waveform,
            Self::Waveform => Self::None,
        }
    }

    pub const fn mode(self) -> Option<VideoSeekStripMode> {
        match self {
            Self::None => None,
            Self::Thumbnails => Some(VideoSeekStripMode::Thumbnails),
            Self::Waveform => Some(VideoSeekStripMode::Waveform),
        }
    }

    pub const fn from_mode(mode: VideoSeekStripMode) -> Self {
        match mode {
            VideoSeekStripMode::Thumbnails => Self::Thumbnails,
            VideoSeekStripMode::Waveform => Self::Waveform,
        }
    }

    pub const fn last_choice(self, previous: VideoSeekStripMode) -> VideoSeekStripMode {
        match self.mode() {
            Some(mode) => mode,
            None => previous,
        }
    }

    pub const fn restore(last_choice: VideoSeekStripMode) -> Self {
        Self::from_mode(last_choice)
    }

    pub const fn toggle(self, last_choice: VideoSeekStripMode) -> Self {
        match self {
            Self::None => Self::restore(last_choice),
            Self::Thumbnails | Self::Waveform => Self::None,
        }
    }
}

pub const STILL_SEEK_STRIP_HEIGHT_MIN_POINTS: u32 = 36;
pub const STILL_SEEK_STRIP_HEIGHT_MAX_POINTS: u32 = 320;
pub const STILL_SEEK_STRIP_HEIGHT_SMALLEST_DEFAULT_POINTS: u32 = 36;
pub const STILL_SEEK_STRIP_HEIGHT_SMALL_DEFAULT_POINTS: u32 = 48;
pub const STILL_SEEK_STRIP_HEIGHT_MEDIUM_DEFAULT_POINTS: u32 = 72;
pub const STILL_SEEK_STRIP_HEIGHT_LARGE_DEFAULT_POINTS: u32 = 104;
pub const STILL_SEEK_STRIP_HEIGHT_MAXIMUM_DEFAULT_POINTS: u32 = 144;

/// 静止画ページシークストリップ専用の高さプリセット。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StillSeekStripHeight {
    Maximum,
    #[default]
    Large,
    Medium,
    Small,
    Smallest,
}

pub const STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS: u32 = 45;
pub const STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS: u32 = 540;
pub const VIDEO_SEEK_PREVIEW_WIDTH_MIN_POINTS: u32 = 88;
pub const VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS: u32 = 1056;

/// 静止画シーク位置プレビューの高さプリセット。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StillSeekPreviewSize {
    Maximum,
    #[default]
    Large,
    Medium,
    Small,
    Smallest,
}

impl StillSeekPreviewSize {
    pub const ALL: [Self; 5] = [
        Self::Maximum,
        Self::Large,
        Self::Medium,
        Self::Small,
        Self::Smallest,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Maximum => "最大",
            Self::Large => "大",
            Self::Medium => "中",
            Self::Small => "小",
            Self::Smallest => "最小",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct StillSeekPreviewSizeValues {
    #[serde(default = "default_still_seek_preview_height_smallest")]
    pub smallest: u32,
    #[serde(default = "default_still_seek_preview_height_small")]
    pub small: u32,
    #[serde(default = "default_still_seek_preview_height_medium")]
    pub medium: u32,
    #[serde(default = "default_still_seek_preview_height_large")]
    pub large: u32,
    #[serde(default = "default_still_seek_preview_height_maximum")]
    pub maximum: u32,
}

const fn default_still_seek_preview_height_smallest() -> u32 {
    90
}
const fn default_still_seek_preview_height_small() -> u32 {
    117
}
const fn default_still_seek_preview_height_medium() -> u32 {
    144
}
const fn default_still_seek_preview_height_large() -> u32 {
    180
}
const fn default_still_seek_preview_height_maximum() -> u32 {
    360
}

impl Default for StillSeekPreviewSizeValues {
    fn default() -> Self {
        Self {
            smallest: 90,
            small: 117,
            medium: 144,
            large: 180,
            maximum: 360,
        }
    }
}

impl StillSeekPreviewSizeValues {
    pub fn points(self, preset: StillSeekPreviewSize) -> f32 {
        let stored = match preset {
            StillSeekPreviewSize::Maximum => self.maximum,
            StillSeekPreviewSize::Large => self.large,
            StillSeekPreviewSize::Medium => self.medium,
            StillSeekPreviewSize::Small => self.small,
            StillSeekPreviewSize::Smallest => self.smallest,
        };
        stored.clamp(
            STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS,
            STILL_SEEK_PREVIEW_HEIGHT_MAX_POINTS,
        ) as f32
    }
}

/// 動画シーク位置プレビューの最大画像幅プリセット。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum VideoSeekPreviewSize {
    Maximum,
    #[default]
    Large,
    Medium,
    Small,
    Smallest,
}

impl VideoSeekPreviewSize {
    pub const ALL: [Self; 5] = [
        Self::Maximum,
        Self::Large,
        Self::Medium,
        Self::Small,
        Self::Smallest,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Maximum => "最大",
            Self::Large => "大",
            Self::Medium => "中",
            Self::Small => "小",
            Self::Smallest => "最小",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSeekPreviewSizeValues {
    #[serde(default = "default_video_seek_preview_width_smallest")]
    pub smallest: u32,
    #[serde(default = "default_video_seek_preview_width_small")]
    pub small: u32,
    #[serde(default = "default_video_seek_preview_width_medium")]
    pub medium: u32,
    #[serde(default = "default_video_seek_preview_width_large")]
    pub large: u32,
    #[serde(default = "default_video_seek_preview_width_maximum")]
    pub maximum: u32,
}

const fn default_video_seek_preview_width_smallest() -> u32 {
    176
}
const fn default_video_seek_preview_width_small() -> u32 {
    229
}
const fn default_video_seek_preview_width_medium() -> u32 {
    282
}
const fn default_video_seek_preview_width_large() -> u32 {
    352
}
const fn default_video_seek_preview_width_maximum() -> u32 {
    704
}

impl Default for VideoSeekPreviewSizeValues {
    fn default() -> Self {
        Self {
            smallest: 176,
            small: 229,
            medium: 282,
            large: 352,
            maximum: 704,
        }
    }
}

impl VideoSeekPreviewSizeValues {
    pub fn points(self, preset: VideoSeekPreviewSize) -> f32 {
        let stored = match preset {
            VideoSeekPreviewSize::Maximum => self.maximum,
            VideoSeekPreviewSize::Large => self.large,
            VideoSeekPreviewSize::Medium => self.medium,
            VideoSeekPreviewSize::Small => self.small,
            VideoSeekPreviewSize::Smallest => self.smallest,
        };
        stored.clamp(
            VIDEO_SEEK_PREVIEW_WIDTH_MIN_POINTS,
            VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS,
        ) as f32
    }
}

impl StillSeekStripHeight {
    pub const ALL: [Self; 5] = [
        Self::Maximum,
        Self::Large,
        Self::Medium,
        Self::Small,
        Self::Smallest,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Maximum => "最大",
            Self::Large => "大",
            Self::Medium => "中",
            Self::Small => "小",
            Self::Smallest => "最小",
        }
    }
}

/// 静止画シークストリップのプリセット別高さ (100%表示時の logical point)。
///
/// 各値は独立して保存する。範囲外の保存値を起動時に書き換えず、[`Self::points`] で
/// 選択した値を解決するときだけ 36..=320 へ制限する。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct StillSeekStripHeightValues {
    #[serde(default = "default_still_seek_strip_height_smallest_points")]
    pub smallest: u32,
    #[serde(default = "default_still_seek_strip_height_small_points")]
    pub small: u32,
    #[serde(default = "default_still_seek_strip_height_medium_points")]
    pub medium: u32,
    #[serde(default = "default_still_seek_strip_height_large_points")]
    pub large: u32,
    #[serde(default = "default_still_seek_strip_height_maximum_points")]
    pub maximum: u32,
}

impl Default for StillSeekStripHeightValues {
    fn default() -> Self {
        Self {
            smallest: STILL_SEEK_STRIP_HEIGHT_SMALLEST_DEFAULT_POINTS,
            small: STILL_SEEK_STRIP_HEIGHT_SMALL_DEFAULT_POINTS,
            medium: STILL_SEEK_STRIP_HEIGHT_MEDIUM_DEFAULT_POINTS,
            large: STILL_SEEK_STRIP_HEIGHT_LARGE_DEFAULT_POINTS,
            maximum: STILL_SEEK_STRIP_HEIGHT_MAXIMUM_DEFAULT_POINTS,
        }
    }
}

impl StillSeekStripHeightValues {
    pub fn points(self, preset: StillSeekStripHeight) -> f32 {
        let stored = match preset {
            StillSeekStripHeight::Maximum => self.maximum,
            StillSeekStripHeight::Large => self.large,
            StillSeekStripHeight::Medium => self.medium,
            StillSeekStripHeight::Small => self.small,
            StillSeekStripHeight::Smallest => self.smallest,
        };
        stored.clamp(
            STILL_SEEK_STRIP_HEIGHT_MIN_POINTS,
            STILL_SEEK_STRIP_HEIGHT_MAX_POINTS,
        ) as f32
    }
}

fn default_still_seek_strip_height_smallest_points() -> u32 {
    STILL_SEEK_STRIP_HEIGHT_SMALLEST_DEFAULT_POINTS
}

fn default_still_seek_strip_height_small_points() -> u32 {
    STILL_SEEK_STRIP_HEIGHT_SMALL_DEFAULT_POINTS
}

fn default_still_seek_strip_height_medium_points() -> u32 {
    STILL_SEEK_STRIP_HEIGHT_MEDIUM_DEFAULT_POINTS
}

fn default_still_seek_strip_height_large_points() -> u32 {
    STILL_SEEK_STRIP_HEIGHT_LARGE_DEFAULT_POINTS
}

fn default_still_seek_strip_height_maximum_points() -> u32 {
    STILL_SEEK_STRIP_HEIGHT_MAXIMUM_DEFAULT_POINTS
}

/// 静止画シーク位置へ追従するサムネイルプレビューの表示方針。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StillSeekHoverPreviewMode {
    #[default]
    Always,
    HideWithThumbnailStrip,
    Never,
}

impl StillSeekHoverPreviewMode {
    pub const ALL: [Self; 3] = [Self::Always, Self::HideWithThumbnailStrip, Self::Never];

    pub const fn is_visible(self, thumbnail_strip_visible: bool) -> bool {
        match self {
            Self::Always => true,
            Self::HideWithThumbnailStrip => !thumbnail_strip_visible,
            Self::Never => false,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Always => "常に表示する",
            Self::HideWithThumbnailStrip => "サムネイルストリップ表示中は表示しない",
            Self::Never => "常に表示しない",
        }
    }
}

/// 静止画サムネイル列表示中の通常ページシークバー表示方針。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StillSeekBarWithStrip {
    #[default]
    Show,
    Hide,
}

impl StillSeekBarWithStrip {
    pub const ALL: [Self; 2] = [Self::Show, Self::Hide];

    pub const fn is_visible(self, thumbnail_strip_visible: bool) -> bool {
        !thumbnail_strip_visible || matches!(self, Self::Show)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Show => "表示する",
            Self::Hide => "表示しない",
        }
    }
}

/// 動画シーク位置へ追従するサムネイルプレビューの表示方針。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum VideoSeekHoverPreviewMode {
    #[default]
    Always,
    HideWithThumbnailStrip,
    Never,
}

impl VideoSeekHoverPreviewMode {
    pub const ALL: [Self; 3] = [Self::Always, Self::HideWithThumbnailStrip, Self::Never];

    pub const fn is_visible(self, thumbnail_strip_visible: bool) -> bool {
        match self {
            Self::Always => true,
            Self::HideWithThumbnailStrip => !thumbnail_strip_visible,
            Self::Never => false,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Always => "常に表示する",
            Self::HideWithThumbnailStrip => "サムネイルストリップ表示中は表示しない",
            Self::Never => "常に表示しない",
        }
    }
}

/// 動画シークストリップ表示中の通常シークバー表示方針。
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum VideoSeekBarWithStrip {
    #[default]
    Show,
    Hide,
}

impl VideoSeekBarWithStrip {
    pub const ALL: [Self; 2] = [Self::Show, Self::Hide];

    pub const fn is_visible(self, seek_strip_visible: bool) -> bool {
        !seek_strip_visible || matches!(self, Self::Show)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Show => "表示する",
            Self::Hide => "表示しない",
        }
    }
}

fn default_still_seek_strip_visible() -> bool {
    false
}

fn default_still_seek_hover_preview_mode() -> StillSeekHoverPreviewMode {
    StillSeekHoverPreviewMode::Always
}

fn default_still_seek_bar_with_strip() -> StillSeekBarWithStrip {
    StillSeekBarWithStrip::Show
}

fn default_video_seek_hover_preview_mode() -> VideoSeekHoverPreviewMode {
    VideoSeekHoverPreviewMode::Always
}

fn default_video_seek_bar_with_strip() -> VideoSeekBarWithStrip {
    VideoSeekBarWithStrip::Show
}

fn default_video_seek_strip_min_interval_secs() -> f64 {
    VIDEO_SEEK_STRIP_MIN_INTERVAL_DEFAULT_SECS
}

fn default_video_seek_strip_waveform_span_secs() -> f64 {
    VIDEO_SEEK_STRIP_WAVEFORM_SPAN_DEFAULT_SECS
}

/// グリッド列数の最小値
pub const MIN_GRID_COLS: usize = 1;
pub(crate) const DEFAULT_GRID_COLS: usize = 6;
/// グリッド列数の最大値
pub const MAX_GRID_COLS: usize = 20;
pub const FULLSCREEN_JUMP_PERCENT_MIN: u32 = 1;
pub const FULLSCREEN_JUMP_PERCENT_MAX: u32 = 100;
pub const FULLSCREEN_JUMP_PERCENT_DEFAULT: u32 = 10;
pub const FULLSCREEN_FIXED_BAR_GAP_MAX_PX: u32 = 100;
pub const FULLSCREEN_SPECIFIED_SCALE_MAX_DEFAULT_TENTHS: u32 = 50;
pub const FULLSCREEN_SPECIFIED_SCALE_MAX_MIN_TENTHS: u32 = 10;
pub const FULLSCREEN_SPECIFIED_SCALE_MAX_MAX_TENTHS: u32 = 200;
pub const FULLSCREEN_FIXED_JUMP_MIN: usize = 1;
pub const FULLSCREEN_FIXED_JUMP_MAX: usize = 100;
pub const FULLSCREEN_FIXED_JUMP_DEFAULT: usize = 10;
pub const FULLSCREEN_CURSOR_HIDE_DELAY_MIN_SECS: f32 = 0.1;
pub const FULLSCREEN_CURSOR_HIDE_DELAY_MAX_SECS: f32 = 5.0;
pub const FULLSCREEN_CURSOR_HIDE_DELAY_DEFAULT_SECS: f32 = 1.0;
pub const FULLSCREEN_NAVIGATOR_SIZE_MIN: f32 = 160.0;
pub const FULLSCREEN_NAVIGATOR_SIZE_MAX: f32 = 520.0;
pub const FULLSCREEN_NAVIGATOR_SIZE_DEFAULT: f32 = 260.0;
pub const FULLSCREEN_IMAGE_MARGIN_COLOR_DEFAULT: [u8; 3] = [0, 0, 0];
pub const RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_MIN: usize = 0;
pub const RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_MAX: usize = 20;
pub const RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_DEFAULT: usize = 10;
pub const RETAINED_FINAL_AI_CACHE_MAX_MIB_MIN: u64 = 0;
pub const RETAINED_FINAL_AI_CACHE_MAX_MIB_MAX: u64 = 8192;
pub const RETAINED_FINAL_AI_CACHE_MAX_MIB_DEFAULT: u64 = 512;
/// サブ展開の「無制限」が使う従来の実効上限。
pub const SUBFOLDER_EXPANSION_MAX_DEPTH_DEFAULT: u32 = 40;

fn default_grid_cols() -> usize {
    DEFAULT_GRID_COLS
}
pub(crate) const DEFAULT_ARCHIVE_CACHE_MAX_BYTES: u64 = 20_000 * 1_000_000;

fn default_archive_cache_max_bytes() -> u64 {
    DEFAULT_ARCHIVE_CACHE_MAX_BYTES
}
fn default_details_sort_ascending() -> bool {
    true
}
fn default_details_name_width() -> f32 {
    140.0
}
fn default_prefetch_back() -> usize {
    4
}
fn default_prefetch_forward() -> usize {
    12
}
fn default_folder_skip_limit() -> usize {
    5
}
fn default_subfolder_expansion_max_depth() -> u32 {
    SUBFOLDER_EXPANSION_MAX_DEPTH_DEFAULT
}
fn default_thumb_px() -> u32 {
    512
}

fn default_text_preview_scale() -> u32 {
    1
}
fn default_thumb_quality() -> u8 {
    75
}
fn default_cache_threshold_ms() -> u32 {
    25
}
fn default_cache_size_threshold_bytes() -> u64 {
    2_000_000
}
fn default_edit_preview_cache_max_bytes() -> u64 {
    crate::edit_preview_cache::DEFAULT_MAX_BYTES
}
fn default_true() -> bool {
    true
}
fn deserialize_remote_video_output_bool<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct RemoteVideoOutputBoolVisitor;

    impl<'de> serde::de::Visitor<'de> for RemoteVideoOutputBoolVisitor {
        type Value = bool;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a remote video output boolean")
        }

        fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
            Ok(value)
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Err(E::unknown_variant(value, &["true", "false"]))
        }
    }

    deserializer.deserialize_any(RemoteVideoOutputBoolVisitor)
}
fn default_stack_separator() -> char {
    '_'
}
/// <kbd>Ctrl+E</kbd> の既定。表示用補正まで焼く。
fn default_bake_stage_export() -> crate::bake_stage::BakeStage {
    crate::bake_stage::BakeStage::DisplayAdjust
}

fn default_bake_stage_clipboard() -> crate::bake_stage::BakeStage {
    crate::bake_stage::BakeStage::DisplayAdjust
}

fn default_active_book_name() -> String {
    crate::books::DEFAULT_BOOK_NAME.to_string()
}
fn default_quick_folder_slots() -> [Option<PathBuf>; 2] {
    [None, None]
}
fn default_active_quick_folder_slot() -> Option<QuickFolderSlotId> {
    Some(QuickFolderSlotId::A)
}
fn default_quick_folder_recent_folders() -> [Vec<PathBuf>; 2] {
    [Vec::new(), Vec::new()]
}
fn default_quick_folder_drive_current_dirs() -> [BTreeMap<String, PathBuf>; 2] {
    [BTreeMap::new(), BTreeMap::new()]
}
fn default_fullscreen_cursor_hide_delay_secs() -> f32 {
    FULLSCREEN_CURSOR_HIDE_DELAY_DEFAULT_SECS
}

fn default_fullscreen_navigator_size() -> f32 {
    FULLSCREEN_NAVIGATOR_SIZE_DEFAULT
}
fn default_fullscreen_specified_scale_max_tenths() -> u32 {
    FULLSCREEN_SPECIFIED_SCALE_MAX_DEFAULT_TENTHS
}
fn default_fullscreen_image_margin_color() -> [u8; 3] {
    FULLSCREEN_IMAGE_MARGIN_COLOR_DEFAULT
}
pub(crate) fn default_folder_tree_pane_width_ratio() -> f32 {
    0.22
}
fn default_thumb_prev_pages() -> u32 {
    2
}
fn default_thumb_next_pages() -> u32 {
    4
}
pub const AI_UPSCALE_RESIDENT_LIMIT_DEFAULT: u32 = 3;

fn default_ai_upscale_resident_limit() -> u32 {
    AI_UPSCALE_RESIDENT_LIMIT_DEFAULT
}

fn deserialize_ai_upscale_resident_limit<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    Ok(<i64 as serde::Deserialize>::deserialize(deserializer)?.clamp(1, 5) as u32)
}

fn default_gpu_memory_percent() -> u32 {
    50
}
fn default_folder_thumb_sort() -> SortOrder {
    SortOrder::FileName
}
fn default_folder_thumb_depth() -> u32 {
    3
}

const AI_PREFETCH_FORWARD_LEGACY_DEFAULT: usize = 2;

fn default_ai_upscale_prefetch_back() -> usize {
    2
}
fn default_ai_upscale_prefetch_forward() -> usize {
    3
}
fn default_retained_final_ai_cache_max_entries() -> usize {
    RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_DEFAULT
}
fn default_retained_final_ai_cache_max_mib() -> u64 {
    RETAINED_FINAL_AI_CACHE_MAX_MIB_DEFAULT
}
fn default_ai_upscale_skip_px() -> u32 {
    2048
}
fn default_ai_denoise_skip_px() -> u32 {
    2048
}
pub(crate) const fn default_manga_upscale_size_limit() -> crate::ai::upscale::AiProcessSizeLimit {
    crate::ai::upscale::AiProcessSizeLimit {
        long_edge_px: 4096,
        short_edge_px: 2048,
    }
}
pub(crate) const fn default_erase_inpaint_mono_tolerance() -> u8 {
    12
}
pub fn default_exif_hidden_tags() -> Vec<String> {
    [
        // バイナリ / 巨大データ
        "MakerNote",
        "UserComment",
        "PrintImageMatching",
        // 空になりがちなフィールド
        "ImageDescription",
        "Artist",
        "Copyright",
        // 内部フォーマット情報
        "ComponentsConfiguration",
        "FlashpixVersion",
        "ExifVersion",
        "InteroperabilityIndex",
        "InteroperabilityVersion",
        "FileSource",
        "SceneType",
        // サムネイル IFD 全体
        "Compression",
        "JPEGInterchangeFormat",
        "JPEGInterchangeFormatLength",
        // 解像度 (通常は関心なし)
        "XResolution",
        "YResolution",
        "ResolutionUnit",
        // その他の低価値タグ
        "YCbCrPositioning",
        "SensitivityType",
        "OffsetTime",
        "OffsetTimeOriginal",
        "OffsetTimeDigitized",
        "GPSVersionID",
        "CustomRendered",
        "DigitalZoomRatio",
        "GainControl",
        "Contrast",
        "Saturation",
        "Sharpness",
        "Temperature",
        "Pressure",
        "WaterDepth",
        "Acceleration",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}
pub fn default_image_ext_priority() -> Vec<String> {
    // ロスレス系 > ロッシー系 > RAW 系
    let mut priority = [
        "png", "bmp", "gif", "tiff", "tif", // ロスレス
        "webp", "jxl", "avif", "heic", "heif", // モダン (ロッシー/ロスレス混在)
        "jpg", "jpeg", // ロッシー
    ]
    .iter()
    .map(|s| s.to_string())
    .collect::<Vec<_>>();
    priority.extend(
        crate::raw_format::RAW_EXTENSIONS
            .iter()
            .map(|extension| (*extension).to_string()),
    );
    priority
}

/// Complete saved priorities without changing user entries, their casing or their order.
pub(crate) fn normalize_image_ext_priority(priority: &mut Vec<String>) -> bool {
    let previous_len = priority.len();
    for extension in default_image_ext_priority() {
        if !priority
            .iter()
            .any(|saved| saved.eq_ignore_ascii_case(&extension))
        {
            priority.push(extension);
        }
    }
    priority.len() != previous_len
}
fn default_raw_develop_parallelism() -> u8 {
    3
}
fn default_flipbook_fps() -> u32 {
    crate::flipbook::model::DEFAULT_FLIPBOOK_FPS
}

fn default_slideshow_interval() -> f32 {
    3.0
}

pub(crate) const CLIPBOARD_CAPTURE_MIN_SHORT_SIDE_MAX_PX: u32 = 32768;

fn default_clipboard_capture_min_short_side_px() -> u32 {
    100
}
fn default_slideshow_continuous_wait_secs() -> f32 {
    1.5
}
fn default_slideshow_continuous_scroll_secs() -> f32 {
    0.2
}
fn default_slideshow_continuous_scroll_percent() -> u32 {
    50
}
fn default_spread_page_gap_px() -> u32 {
    4
}

fn default_page_turn_animation_duration_ms() -> u32 {
    200
}
fn default_continuous_reading_gap_px() -> u32 {
    20
}
fn default_fullscreen_n_scroll_step_percent() -> u32 {
    85
}
fn default_continuous_reading_wheel_scroll_percent() -> u32 {
    20
}
fn default_continuous_reading_key_scroll_percent() -> u32 {
    16
}
fn default_gamepad_enabled() -> bool {
    true
}

fn default_continuous_reading_gamepad_scroll_percent_per_sec() -> u32 {
    130
}
fn default_fullscreen_jump_percent() -> u32 {
    FULLSCREEN_JUMP_PERCENT_DEFAULT
}
fn default_fullscreen_fixed_jump_count() -> usize {
    FULLSCREEN_FIXED_JUMP_DEFAULT
}
pub(crate) fn default_toolbar_cols_items() -> Vec<usize> {
    (MIN_GRID_COLS..=MAX_GRID_COLS).collect()
}
pub(crate) fn default_toolbar_aspect_items() -> Vec<ThumbAspect> {
    ThumbAspect::all().to_vec()
}
pub(crate) fn default_toolbar_aspect_auto_visible() -> bool {
    true
}
fn default_toolbar_collections_display() -> ToolbarSectionDisplay {
    ToolbarSectionDisplay::Buttons
}
// Historical default is fixed: only this exact 12-item list is eligible for migration.
const TOOLBAR_SORT_ITEMS_BEFORE_PAGE_COUNT: [SortOrder; 12] = [
    SortOrder::FileName,
    SortOrder::FileNameDesc,
    SortOrder::Numeric,
    SortOrder::NumericDesc,
    SortOrder::DateAsc,
    SortOrder::DateDesc,
    SortOrder::SizeAsc,
    SortOrder::SizeDesc,
    SortOrder::DurationAsc,
    SortOrder::DurationDesc,
    SortOrder::RatingAsc,
    SortOrder::RatingDesc,
];

pub(crate) fn default_toolbar_sort_items() -> Vec<SortOrder> {
    SortOrder::all().to_vec()
}
pub(crate) fn default_toolbar_facet_filter_items() -> Vec<ToolbarFacetFilterItem> {
    ToolbarFacetFilterItem::all()
        .iter()
        .copied()
        .filter(|item| {
            !matches!(
                item,
                ToolbarFacetFilterItem::FileTypeVisibility
                    | ToolbarFacetFilterItem::ContentCategory
            )
        })
        .collect()
}
pub fn default_rating_filter() -> [bool; 6] {
    [true; 6]
}

pub fn default_content_category_filter() -> [bool; 5] {
    [true; 5]
}

/// `Ctrl+E` ダイアログのバリエーションチェック初期値。
/// `[現在の設定, プリセット 1, 2, 3, 4]` → 現在の設定だけ ON。
/// 既定のテンプレート。単ページ `Ctrl+E` の既定ファイル名 (`<元の名前>_edited`) に揃える。
pub fn default_export_batch_template() -> String {
    "<filename>_edited".to_string()
}

pub fn default_export_batch_selection() -> [bool; 5] {
    [true, false, false, false, false]
}

fn default_sns_split_target() -> Option<String> {
    Some(crate::sns_split::SnsTarget::X.stable_key().to_owned())
}

fn default_sns_split_count() -> u8 {
    crate::sns_split::MIN_COUNT
}

fn default_sns_split_seam_permille() -> u16 {
    crate::sns_split::SnsTarget::X.default_seam_permille()
}

fn default_sns_split_frame_ratio() -> Option<String> {
    Some(
        crate::sns_split::SnsFrameRatio::Free
            .stable_key()
            .to_owned(),
    )
}

fn sanitize_details_column_order(order: &mut Vec<DetailsColumnId>) {
    if order.is_empty() {
        return;
    }

    let mut cleaned = Vec::with_capacity(DetailsColumnId::default_order().len());
    for &column in order.iter() {
        if DetailsColumnId::default_order().contains(&column) && !cleaned.contains(&column) {
            cleaned.push(column);
        }
    }
    for &column in DetailsColumnId::default_order() {
        if !cleaned.contains(&column) {
            if column == DetailsColumnId::Preview {
                cleaned.insert(0, column);
            } else {
                cleaned.push(column);
            }
        }
    }
    *order = cleaned;
}

fn sanitize_details_column_widths(widths: &mut Vec<DetailsColumnWidth>) {
    let mut by_column = std::collections::BTreeMap::new();
    for width in widths.drain(..) {
        if width.column == DetailsColumnId::Name || !width.width.is_finite() {
            continue;
        }
        by_column.insert(width.column, width.width.clamp(40.0, 800.0));
    }
    widths.extend(
        by_column
            .into_iter()
            .map(|(column, width)| DetailsColumnWidth { column, width }),
    );
}

fn sanitize_optional_details_column_width(width: &mut Option<f32>) {
    *width = width
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(40.0, 800.0));
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            audio_output_mode: AudioOutputMode::Shared,
            audio_output_device_id: None,
            audio_output_device_label: String::new(),
            audio_output_sample_rate: None,
            ref_board_hotkeys: Default::default(),
            ref_board_history_enabled: true,
            ref_board_border_enabled: true,
            ref_board_history_dir: None,
            ref_board_hotkey_hint_shown: false,
            grid_cols: default_grid_cols(),
            grid_view_mode: GridViewMode::default(),
            grid_click_selection_mode: GridClickSelectionMode::default(),
            grid_open_selected_item_on_click: false,
            grid_background_double_click_parent: false,
            grid_cursor_wrap: false,
            details_sort_key: DetailsSortKey::default(),
            details_page_count_sort_stash: false,
            details_place_sort_stash: false,
            details_sort_ascending: default_details_sort_ascending(),
            details_size_display_mode: DetailsSizeDisplayMode::default(),
            details_timestamp_show_seconds: false,
            details_row_style: DetailsRowStyle::default(),
            details_name_colors: crate::details_name_colors::DetailsNameColors::default(),
            folder_cell_background: crate::folder_cell_background::FolderCellBackground::default(),
            details_column_order: Vec::new(),
            details_column_widths: Vec::new(),
            details_rated_at_width: None,
            details_applied_at_width: None,
            details_page_count_column_index_stash: None,
            details_page_count_column_width_stash: None,
            details_place_column_index_stash: None,
            details_place_column_width_stash: None,
            details_selection_bar_place_column_index_stash: None,
            details_selection_bar_place_column_width_stash: None,
            details_name_width_auto: true,
            details_name_width: default_details_name_width(),
            details_show_preview: true,
            details_show_rating: true,
            details_show_rated_at: true,
            details_show_applied_at: true,
            details_show_tags: true,
            details_show_kind: true,
            details_show_page_count: true,
            details_show_place: false,
            details_show_size: true,
            details_show_modified: true,
            details_show_created: false,
            details_show_state: true,
            details_show_image_dimensions: false,
            details_show_video_duration: false,
            details_show_video_dimensions: false,
            details_show_video_codec: false,
            details_selection_bar_mode: DetailsSelectionBarMode::SameAsDetails,
            details_selection_bar_column_order: Vec::new(),
            details_selection_bar_column_widths: Vec::new(),
            details_selection_bar_rated_at_width: None,
            details_selection_bar_applied_at_width: None,
            details_selection_bar_show_preview: true,
            details_selection_bar_show_rating: true,
            details_selection_bar_show_rated_at: true,
            details_selection_bar_show_applied_at: true,
            details_selection_bar_show_tags: true,
            details_selection_bar_show_kind: true,
            details_selection_bar_show_page_count: true,
            details_selection_bar_show_place: false,
            details_selection_bar_show_size: true,
            details_selection_bar_show_modified: true,
            details_selection_bar_show_created: false,
            details_selection_bar_show_state: true,
            details_selection_bar_show_image_dimensions: false,
            details_selection_bar_show_video_duration: false,
            details_selection_bar_show_video_dimensions: false,
            details_selection_bar_show_video_codec: false,
            details_selection_bar_name_width_auto: true,
            details_selection_bar_name_width: default_details_name_width(),
            facet_filter: FacetFilter::default(),
            thumb_aspect: ThumbAspect::default(),
            thumb_aspect_auto: false,
            favorites: Vec::new(),
            file_organize_destinations: Vec::new(),
            remember_favorite_view_state: false,
            favorite_view_overlay: None,
            smart_folders: Vec::new(),
            last_folder: None,
            startup_list_restore: Some(StartupListRestore::default()),
            restore_last_cursor: true,
            restore_folder_cursor_on_revisit: true,
            last_cursor_name: None,
            last_cursor_rows_above: None,
            startup_folder_mode: StartupFolderMode::default(),
            startup_folder_path: None,
            recent_folders: Vec::new(),
            quick_folder_recent_folders: default_quick_folder_recent_folders(),
            save_search_input_history: true,
            search_input_history: SearchInputHistory::default(),
            quick_folder_slots: default_quick_folder_slots(),
            active_quick_folder_slot: default_active_quick_folder_slot(),
            quick_folder_drive_current_dirs: default_quick_folder_drive_current_dirs(),
            window_pos: None,
            window_size: None,
            window_maximized: false,
            always_on_top: false,
            startup_window_state: StartupWindowState::default(),
            parallelism: Parallelism::default(),
            raw_develop_parallelism: default_raw_develop_parallelism(),
            raw_brightness: crate::raw::RawBrightness::default(),
            pdf_worker_count: default_pdf_worker_count(),
            prefetch_back: default_prefetch_back(),
            prefetch_forward: default_prefetch_forward(),
            folder_skip_limit: default_folder_skip_limit(),
            show_hidden_files: false,
            sort_order: SortOrder::default(),
            rating_view_sort: crate::rating_view::RatingViewSort::default(),
            tag_view_sort: crate::tag_view::TagViewSort::default(),
            facet_tag_sort: FacetTagSort::default(),
            rating_sort_unrated_position: Default::default(),
            subfolder_expansion_order: SubfolderExpansionOrder::default(),
            subfolder_expansion_max_depth: default_subfolder_expansion_max_depth(),
            subfolder_expansion_filter_kinds: std::collections::BTreeSet::new(),
            subfolder_expansion_filter_date_preset: None,
            subfolder_expansion_filter_size_preset: None,
            grid_display_order: GridDisplayOrder::default(),
            video_thumbnail_indicator: VideoThumbnailIndicator::default(),
            thumb_video_hover_preview: true,
            audio_thumbnail_indicator: AudioThumbnailIndicator::default(),
            thumb_px: default_thumb_px(),
            text_preview_scale: default_text_preview_scale(),
            text_smart_snap_enabled: true,
            thumb_quality: default_thumb_quality(),
            cache_policy: CachePolicy::default(),
            cache_book_cover_only: false,
            cache_threshold_ms: default_cache_threshold_ms(),
            cache_size_threshold_bytes: default_cache_size_threshold_bytes(),
            cache_videos_always: true,
            cache_webp_always: true,
            cache_pdf_always: true,
            cache_zip_always: true,
            edit_preview_cache_enabled: true,
            edit_preview_cache_max_bytes: default_edit_preview_cache_max_bytes(),
            archive_cache_max_bytes: default_archive_cache_max_bytes(),
            archive_file_handling: ArchiveFileHandling::Convert,
            epub_file_handling: EpubFileHandling::Ask,
            archive_convert_without_dialog: true,
            batch_cache_zip_contents: false,
            batch_cache_pdf_contents: false,
            search_index_checks: Vec::new(),
            indexer_speed_profile: IndexerSpeedProfile::default(),
            thumb_prev_pages: default_thumb_prev_pages(),
            thumb_next_pages: default_thumb_next_pages(),
            gpu_memory_percent: default_gpu_memory_percent(),
            ai_upscale_resident_limit: default_ai_upscale_resident_limit(),
            upscale_select_slots: Default::default(),
            thumb_idle_upgrade: true,
            thumb_name_font_scale_percent: default_thumb_name_font_scale_percent(),
            thumb_name_max_lines: default_thumb_name_max_lines(),
            thumb_name_prioritize_width: false,
            thumb_show_image_names: true,
            thumb_show_type_icon: default_thumb_show_type_icon(),
            thumb_container_icon_kinds: crate::grid_item::ContainerIconKinds::NONE,
            thumb_cover_auto_crop: false,
            thumb_cover_auto_crop_binding: default_thumb_cover_auto_crop_binding(),
            thumb_cover_auto_crop_folders: false,
            selection_info_display_mode: SelectionInfoDisplayMode::Tooltip,
            thumb_show_media_duration: true,
            thumb_show_page_count: true,
            thumb_show_resume_meter: true,
            thumb_tooltip_show_filename: true,
            thumb_tooltip_show_image_dimensions: true,
            thumb_tooltip_show_video_duration: true,
            thumb_tooltip_show_kind: false,
            thumb_tooltip_show_page_count: true,
            thumb_tooltip_show_file_size: false,
            thumb_tooltip_show_modified: false,
            thumb_tooltip_show_created: false,
            thumb_tooltip_show_video_dimensions: false,
            thumb_tooltip_show_video_codec: false,
            thumb_tooltip_show_location: false,
            thumb_tooltip_show_full_location: false,
            thumb_tooltip_show_reading_history_last_read: true,
            thumb_tooltip_show_reading_history_progress: true,
            exif_hidden_tags: default_exif_hidden_tags(),
            same_name_folder_book: Default::default(),
            skip_archive_if_zip_exists: true,
            skip_epub_if_pdf_exists: true,
            skip_image_if_video_exists: true,
            skip_duplicate_images: true,
            file_type_visibility: crate::file_type_visibility::FileTypeVisibility::default(),
            image_ext_priority: default_image_ext_priority(),
            slideshow_interval_secs: default_slideshow_interval(),
            slideshow_order: SlideshowOrder::default(),
            flipbook_fps: default_flipbook_fps(),
            flipbook_mode: crate::flipbook::model::FlipbookMode::default(),
            flipbook_order: crate::flipbook::model::FlipbookOrder::default(),
            flipbook_export_options: None,
            slideshow_continuous_wait_secs: default_slideshow_continuous_wait_secs(),
            slideshow_continuous_scroll_secs: default_slideshow_continuous_scroll_secs(),
            slideshow_continuous_scroll_percent: default_slideshow_continuous_scroll_percent(),
            slideshow_end_action: SlideshowEndAction::default(),
            clipboard_capture_image_enabled: false,
            clipboard_capture_html_enabled: false,
            clipboard_capture_min_short_side_px: default_clipboard_capture_min_short_side_px(),
            clipboard_capture_output_dir: None,
            browser_integration_enabled: false,
            browser_view_output_dir: None,
            capture_output_dir: None,
            capture_format: crate::capture::CaptureFormat::default(),
            bake_stage_book: crate::bake_stage::BakeStage::default(),
            bake_stage_export: default_bake_stage_export(),
            bake_stage_export_batch: default_bake_stage_export(),
            bake_stage_external_tool: crate::bake_stage::BakeStage::default(),
            bake_stage_clipboard: default_bake_stage_clipboard(),
            book_root: None,
            active_book_name: default_active_book_name(),
            pinned_books: Vec::new(),
            default_spread_mode: SpreadMode::default(),
            apply_default_spread_to_plain_folders: false,
            follow_document_reading_direction: false,
            remember_spread_shift_per_book: true,
            page_turn_animation_enabled: false,
            page_turn_animation_duration_ms: default_page_turn_animation_duration_ms(),
            page_turn_animation_style: PageTurnAnimationStyle::default(),
            fullscreen_primary_click: FullscreenPrimaryClickMode::default(),
            default_reading_flow: ReadingFlow::default(),
            default_reading_direction: ReadingDirection::default(),
            final_cover_spread_enabled: true,
            auto_view_trim_default_enabled: false,
            singleton_spread_first_enabled: false,
            singleton_spread_last_enabled: false,
            page_after_cover_alone_enabled: false,
            last_page_alone_enabled: false,
            spread_page_gap_px: default_spread_page_gap_px(),
            continuous_reading_gap_px: default_continuous_reading_gap_px(),
            fullscreen_image_margin_color: FULLSCREEN_IMAGE_MARGIN_COLOR_DEFAULT,
            fullscreen_video_margin_color: FULLSCREEN_IMAGE_MARGIN_COLOR_DEFAULT,
            fullscreen_fit_mode: FullscreenFitMode::default(),
            fullscreen_page_start_position: FullscreenPageStartPosition::default(),
            fullscreen_specified_scale: FullscreenSpecifiedScale::default(),
            fullscreen_specified_scale_max_tenths: default_fullscreen_specified_scale_max_tenths(),
            fullscreen_fit_cycle_excluded: Vec::new(),
            fullscreen_fit_no_upscale: false,
            fullscreen_fit_no_downscale: false,
            downscale_smoothing_percent: DOWNSCALE_SMOOTHING_PERCENT_MIN,
            cvd_sim_kind: crate::cvd_sim::CvdSimKind::default(),
            cvd_sim_severity_percent: crate::cvd_sim::default_severity_percent(),
            anime_upscale_source_limit: AnimeUpscaleSourceLimit::default(),
            fullscreen_left_panel_tab: FullscreenLeftPanelTab::default(),
            adjustment_settings_tab: AdjustmentSettingsTab::default(),
            creative_luts: crate::creative_lut::builtin_creative_lut_entries(),
            fullscreen_side_panel_mode: FsSidePanelMode::default(),
            top_bar_name_display: TopBarNameDisplay::default(),
            fullscreen_chrome_suppression: FullscreenChromeSuppression::default(),
            fullscreen_manual_nav_wrap: false,
            fullscreen_manual_nav_advance_folder: false,
            fullscreen_manual_nav_advance_backward: false,
            fullscreen_boundary_notice_visible: true,
            fullscreen_processing_status_visible: true,
            fullscreen_prefetch_status_visible: true,
            fullscreen_navigator_visible: false,
            fullscreen_navigator_corner: FullscreenNavigatorCorner::default(),
            panorama_projection: crate::panorama::PanoProjection::default(),
            depth_parallax: crate::depth_parallax::DepthParallaxSettings::default(),
            fullscreen_navigator_size: FULLSCREEN_NAVIGATOR_SIZE_DEFAULT,
            fullscreen_seek_bar_locked: false,
            still_seek_strip_locked: false,
            still_seek_strip_visible: default_still_seek_strip_visible(),
            still_seek_strip_height: StillSeekStripHeight::default(),
            still_seek_preview_size: StillSeekPreviewSize::default(),
            still_seek_preview_size_values: StillSeekPreviewSizeValues::default(),
            still_seek_strip_height_values: StillSeekStripHeightValues::default(),
            still_seek_hover_preview_mode: default_still_seek_hover_preview_mode(),
            still_seek_bar_with_strip: default_still_seek_bar_with_strip(),
            fullscreen_top_bar_locked: false,
            touch_still_chrome_learned: false,
            touch_video_chrome_learned: false,
            fullscreen_fixed_bar_gap_px: 0,
            fullscreen_seek_direction: FullscreenSeekDirection::default(),
            fullscreen_progress_style: FullscreenProgressStyle::default(),
            fullscreen_seek_page_label_position: FullscreenSeekPageLabelPosition::default(),
            fullscreen_horizontal_cursor_direction: FullscreenHorizontalCursorDirection::default(),
            fullscreen_up_down_key_action: FullscreenUpDownKeyAction::default(),
            fullscreen_wheel_action: FullscreenWheelAction::default(),
            fullscreen_wheel_zoom_step: FullscreenWheelZoomStep::default(),
            plane_view_lens: crate::plane_view::PlaneLensKind::default(),
            fullscreen_n_scroll_order: FullscreenNScrollOrder::default(),
            fullscreen_n_scroll_step_percent: default_fullscreen_n_scroll_step_percent(),
            fullscreen_n_scroll_wrap_step_percent: None,
            fullscreen_smooth_page_scroll: false,
            fullscreen_bound_drag_pan: false,
            fullscreen_page_number_overlay: true,
            fullscreen_keep_on_app_switch: false,
            fullscreen_cursor_hide_delay_secs: FULLSCREEN_CURSOR_HIDE_DELAY_DEFAULT_SECS,
            fullscreen_jump_mode: FullscreenJumpMode::Percent,
            fullscreen_jump_percent: FULLSCREEN_JUMP_PERCENT_DEFAULT,
            fullscreen_fixed_jump_count: FULLSCREEN_FIXED_JUMP_DEFAULT,
            continuous_reading_wheel_scroll_percent:
                default_continuous_reading_wheel_scroll_percent(),
            continuous_reading_key_scroll_percent: default_continuous_reading_key_scroll_percent(),
            continuous_reading_gamepad_scroll_percent_per_sec:
                default_continuous_reading_gamepad_scroll_percent_per_sec(),
            gamepad_enabled: default_gamepad_enabled(),
            auto_fullscreen_zip_pdf: false,
            auto_fullscreen_image_folders: false,
            margin_fit_enabled: false,
            ui_theme: UiTheme::default(),
            app_icon_color: AppIconColor::default(),
            preferences_restore_position: true,
            agent_level: AgentLevel::default(),
            agent_show_thumbnails: false,
            agent_show_gps: false,
            agent_show_sidecars: false,
            agent_show_ai_captions: false,
            agent_show_auto_tags: false,
            auto_tag_threshold_general: default_auto_tag_threshold(),
            auto_tag_threshold_character: default_auto_tag_threshold(),
            auto_tag_threshold_copyright: default_auto_tag_threshold(),
            auto_tag_cap_general: default_auto_tag_cap_general(),
            auto_tag_cap_character: default_auto_tag_cap_character(),
            auto_tag_cap_copyright: default_auto_tag_cap_copyright(),
            auto_tag_name_mode: AutoTagNameMode::default(),
            agent_show_transcripts: false,
            agent_show_current_view: false,
            agent_allow_settings: false,
            text_contrast: TextContrast::default(),
            notification_duration: NotificationDuration::default(),
            ui_scale_factor: default_ui_scale_factor(),
            ui_font: UiFontSettings::default(),
            first_setup_completed: false,
            ai_feature_mode: AiFeatureMode::default(),
            tags: Vec::new(),
            show_toolbar_drives: false,
            show_toolbar_favorites: true,
            show_toolbar_smart_folders: true,
            show_toolbar_tags: true,
            folder_tree_pane_visible: false,
            folder_tree_sort_order: FolderTreeSortOrder::default(),
            folder_tree_pane_width_ratio: default_folder_tree_pane_width_ratio(),
            show_toolbar_folder: true,
            show_toolbar_search_container: false,
            show_toolbar_search_local: false,
            show_toolbar_search_metadata: false,
            show_toolbar_search_everything: false,
            show_toolbar_folder_tree_button: true,
            show_toolbar_effetune: true,
            show_toolbar_bookshelf: true,
            show_toolbar_collections: true,
            show_address_bar_history_nav: true,
            show_address_bar_quick_folders: true,
            show_toolbar_parent_button: true,
            show_toolbar_physical_parent_button: false,
            show_toolbar_prev_folder: true,
            show_toolbar_next_folder: true,
            show_toolbar_vst3: true,
            show_toolbar_rating: true,
            show_toolbar_facet_filter: true,
            show_address_bar_favorite_button: true,
            show_address_bar_history_menu: true,
            show_address_bar_folder_pin: false,
            show_address_bar_stack_toggle: true,
            show_address_bar_omitted_entries: true,
            show_location_drive_list: true,
            show_location_reading_history: true,
            show_location_rating: true,
            show_location_bookshelf: true,
            show_location_file_organize_destinations: true,
            show_location_desktop: true,
            show_location_pictures: true,
            show_location_downloads: true,
            show_location_videos: true,
            show_location_music: true,
            show_location_drive_roots: true,
            use_native_shell_context_menu: true,
            show_windows_context_menu_inline: false,
            skip_recycle_bin_delete_confirmation: false,
            ring_shortcuts: crate::ring_shortcut::RingShortcutSettings::default(),
            rating_filter: default_rating_filter(),
            content_category_filter: default_content_category_filter(),
            toolbar_cols_items: default_toolbar_cols_items(),
            toolbar_cols_20_options_migrated: true,
            toolbar_cols_details_visible: true,
            toolbar_aspect_items: default_toolbar_aspect_items(),
            toolbar_aspect_auto_visible: default_toolbar_aspect_auto_visible(),
            // 新規インストールの既定: 列 / 比率 / ソートはプルダウンにして既定ツールバーの
            // 幅を狭くする (v2.0.0)。**enum の既定 (ToolbarSectionDisplay::default() = Buttons)
            // は変えない** — settings_db は不足キーを `#[serde(default)]` = enum 既定で埋めるため、
            // それを変えると v1.9.0 から更新した既存ユーザーまで巻き込んでしまう。ここ
            // (Settings::default) は DB が無い新規インストールだけが通る経路なので、ここでだけ
            // Dropdown を指定すれば「既存ユーザーは展開のまま / 新規ユーザーはプルダウン」になる。
            toolbar_cols_display: ToolbarSectionDisplay::Dropdown,
            toolbar_aspect_display: ToolbarSectionDisplay::Dropdown,
            toolbar_sort_display: ToolbarSectionDisplay::Dropdown,
            toolbar_favorites_display: ToolbarSectionDisplay::default(),
            toolbar_smart_folders_display: ToolbarSectionDisplay::default(),
            toolbar_tags_display: ToolbarSectionDisplay::default(),
            toolbar_bookshelf_display: ToolbarSectionDisplay::default(),
            toolbar_collections_display: default_toolbar_collections_display(),
            toolbar_collection_target_id: None,
            pinned_collections: Vec::new(),
            toolbar_favorites_collapsed: false,
            toolbar_smart_folders_collapsed: false,
            toolbar_tags_collapsed: false,
            toolbar_bookshelf_collapsed: false,
            toolbar_collections_collapsed: false,
            toolbar_sort_items: default_toolbar_sort_items(),
            toolbar_sort_size_options_migrated: true,
            toolbar_sort_name_numeric_desc_options_migrated: true,
            toolbar_sort_rating_options_migrated: true,
            toolbar_sort_duration_options_migrated: true,
            toolbar_sort_page_count_options_migrated: true,
            toolbar_facet_filter_items: default_toolbar_facet_filter_items(),
            toolbar_facet_duration_options_migrated: true,
            toolbar_facet_page_count_options_migrated: true,
            toolbar_facet_name_filter_index_stash: None,
            facet_name_filter_width: FacetNameFilterWidth::default(),
            toolbar_section_order: Vec::new(),
            show_toolbar_cols: true,
            show_toolbar_aspect: true,
            show_toolbar_sort: false,
            show_facet_sort: true,
            show_grid_edge_buttons: false,
            toolbar_section_new_row: vec![ToolbarSectionId::Folder],
            toolbar_folder_section_migrated: true,
            toolbar_section_drag_enabled: false,
            menu_layout: crate::keymap::MenuLayoutSettings::default(),
            context_menu_layout: crate::context_menu_model::ContextMenuLayoutSettings::default(),
            keymap: crate::keymap::KeymapSettings::default(),
            stack_separator: default_stack_separator(),
            stack_script_enabled: false,
            operation_script_enabled: false,
            operation_script_notice_confirmed: false,
            folder_thumb_sort: default_folder_thumb_sort(),
            folder_thumb_layout: FolderThumbLayout::default(),
            folder_thumb_depth: default_folder_thumb_depth(),
            recent_open_with_apps: Vec::new(),
            custom_open_with_apps: Vec::new(),
            external_tools: Vec::new(),
            ai_upscale_enabled: false,
            ai_upscale_model_override: None,
            ai_upscale_prefetch_back: default_ai_upscale_prefetch_back(),
            ai_upscale_prefetch_forward: default_ai_upscale_prefetch_forward(),
            retained_final_ai_cache_max_entries: default_retained_final_ai_cache_max_entries(),
            retained_final_ai_cache_max_mib: default_retained_final_ai_cache_max_mib(),
            ai_upscale_skip_px: default_ai_upscale_skip_px(),
            ai_denoise_skip_px: default_ai_denoise_skip_px(),
            ai_upscale_size_limit: None,
            ai_denoise_size_limit: None,
            manga_upscale_size_limit: default_manga_upscale_size_limit(),
            ai_backend: None,
            erase_inpaint_mono_tolerance: default_erase_inpaint_mono_tolerance(),
            global_preset: crate::adjustment::AdjustParams::default(),
            preset_slots: crate::adjustment::PresetSlots::default(),
            post_filter_global_preset_stash: PostFilterDowngradeStash::default(),
            post_filter_preset_slot_stashes: [PostFilterDowngradeStash::default(); 10],
            colorize_preset_slots: crate::colorize::ColorizePresetSlots::default(),
            edit_restore_prompt_enabled: true,
            sidecar_backup_enabled: true,
            tag_sidecar_backup_enabled: false,
            metadata_export_recursive: true,
            susie_enabled: true,
            susie_allow_parallel: true,
            minimize_to_tray_on_close: false,
            skip_offline_change_scan: false,
            idle_prepare_enabled: true,
            idle_prepare_wait_for_gpu: true,
            idle_prepare_quiet_minutes: default_idle_prepare_quiet_minutes(),
            idle_prepare_while_minimized: true,
            idle_prepare_on_battery: false,
            idle_prepare_min_free_gb: default_idle_prepare_min_free_gb(),
            pause_indexer_while_minimized: false,
            write_rating_to_xmp: false,
            update_check_enabled: true,
            update_check_dismissed_version: None,
            network_data_dir_notice_dismissed_for: None,
            perf_log_enabled: false,
            remote_service_enabled: false,
            remote_video_streaming_enabled: true,
            remote_video_encoder: RemoteVideoEncoder::Auto,
            remote_video_quality_default: RemoteVideoQuality::Standard,
            remote_video_segment_window: default_remote_video_segment_window(),
            remote_video_mute_local_output: true,
            remote_video_hide_local_output: true,
            video_volume: default_video_volume(),
            video_playback_speed: default_video_playback_speed(),
            video_speed_cycle: default_video_speed_cycle(),
            video_seek_small_secs: default_video_seek_small_secs(),
            video_seek_medium_secs: default_video_seek_medium_secs(),
            video_seek_large_secs: default_video_seek_large_secs(),
            video_seek_thumbnail_tolerance_secs: default_video_seek_thumbnail_tolerance_secs(),
            video_seek_strip_min_interval_secs: default_video_seek_strip_min_interval_secs(),
            video_seek_strip_waveform_span_secs: default_video_seek_strip_waveform_span_secs(),
            video_seek_strip_state: VideoSeekStripState::default(),
            video_seek_strip_last_choice: VideoSeekStripMode::default(),
            video_seek_strip_span: crate::video::seek_strip_layout::SeekStripSpan::default(),
            video_seek_strip_height: crate::video::seek_strip_layout::SeekStripHeight::default(),
            video_seek_preview_size: VideoSeekPreviewSize::default(),
            video_seek_preview_size_values: VideoSeekPreviewSizeValues::default(),
            video_seek_strip_height_values:
                crate::video::seek_strip_layout::SeekStripHeightValues::default(),
            video_seek_strip_cycle: crate::video::seek_strip_layout::SeekStripCycleSet::default(),
            video_top_bar_locked: false,
            video_seek_bar_locked: false,
            video_seek_strip_locked: false,
            video_seek_hover_preview_mode: default_video_seek_hover_preview_mode(),
            video_seek_bar_with_strip: default_video_seek_bar_with_strip(),
            video_autoplay: false,
            video_autoplay_mode: VideoAutoplayMode::default(),
            video_loop: false,
            video_loop_mode: VideoLoopMode::default(),
            video_continuous_mode: crate::video::VideoContinuousMode::default(),
            video_start_muted: false,
            video_muted: false,
            video_adjustments: crate::creative_lut::VideoAdjustments::default(),
            video_scale_filter: VideoScaleFilter::default(),
            video_downscale_smoothing_percent: DOWNSCALE_SMOOTHING_PERCENT_MIN,
            video_anime4k_budget: crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default(),
            video_anime4k_measurement: None,
            video_preset_slots: crate::creative_lut::VideoPresetSlots::default(),
            video_resume_positions: std::collections::HashMap::new(),
            video_watched_to_end: std::collections::HashSet::new(),
            video_audio_track_choices: std::collections::HashMap::new(),
            video_grid_open_starts_from_beginning: false,
            video_nav_resume: ResumeMode::Resume,
            book_open_resume: ResumeMode::Resume,
            book_nav_resume: ResumeMode::FromStart,
            music_open_resume: ResumeMode::FromStart,
            music_nav_resume: ResumeMode::FromStart,
            music_note_color_scheme: Default::default(),
            music_bass_analysis: MusicBassAnalysis::default(),
            reading_history_enabled: true,
            reading_history_limit: default_reading_history_limit(),
            video_hw_decode: true,
            video_click_toggles_playback: true,
            video_deinterlace: VideoDeinterlaceMode::default(),
            video_thumb_use_sidecar_image: true,
            video_tile_columns: default_video_tile_columns(),
            video_in_window_mode: false,
            detached_viewer_enabled: false,
            detached_viewer_open_images_in_window: false,
            fullfeature_media_window: false,
            detached_viewer_window_placement: None,
            detached_viewer_window_physical_placement: None,
            vst3_enabled: false,
            vst3_plugins: Vec::new(),
            vst3_plugin_path: None,
            vst3_plugin_state: None,
            vst3_gui_visible: true,
            effetune_pre_limiter_enabled: true,
            effetune_auto_open_on_video: false,
            effetune_keep_visible_when_minimized: false,
            effetune_show_in_taskbar: true,
            effetune_gui_pos: None,
            effetune_gui_size: None,
            vst3_video_compact: false,
            vst3_panel_pos: None,
            vst3_chain_slots: Vst3ChainPresetSlots::default(),
            audio_normalize_enabled: false,
            audio_normalize_target_lufs_milli: default_audio_normalize_target_lufs_milli(),
            last_seen_version: None,
            whats_new_acknowledged_version: None,
            // ── 隠蔽加工 (Phase 1) ────────────────────────────
            mask_detect: Box::default(),
            conceal_type: crate::conceal::ConcealType::default(),
            conceal_mosaic_tile_mode: crate::conceal::TileSizeMode::default(),
            conceal_mosaic_boundary: crate::conceal::MosaicBoundary::default(),
            conceal_fill_opacity_percent: crate::conceal::default_fill_opacity(),
            conceal_fill_edge: crate::conceal::FillEdge::default(),
            conceal_blur_radius_px: crate::conceal::default_blur_radius_px(),
            conceal_blur_mode: crate::conceal::BlurMode::default(),
            conceal_blur_feather: false,
            conceal_brush_radius: 0.0, // enter_conceal_mode で初期化
            conceal_line_width: 0.0,   // enter_conceal_mode で初期化
            conceal_presets: crate::conceal::default_conceal_presets(),
            // ── エクスポート (Phase 1 部分、Phase 6 で UI 完成) ──
            export_embed_metadata: true,
            export_last_directory: None,
            export_fallback_format: crate::conceal::ExportFallbackFormat::default(),
            export_default_scale: crate::export_dialog::ExportScale::default(),
            export_batch_selection: default_export_batch_selection(),
            export_batch_directory: None,
            export_batch_template: default_export_batch_template(),
            export_batch_format: crate::capture::CaptureFormat::default(),
            export_batch_scale: crate::export_dialog::ExportScale::default(),
            export_batch_options: None,
            export_batch_presets: Vec::new(),
            combine_options: None,
            combine_presets: Vec::new(),
            sns_split_target: default_sns_split_target(),
            sns_split_count: default_sns_split_count(),
            sns_split_seam_permille: default_sns_split_seam_permille(),
            sns_split_frame_ratio: default_sns_split_frame_ratio(),
        }
    }
}

// -----------------------------------------------------------------------
// settings.json バックアップ / アトミック保存
// -----------------------------------------------------------------------
//
// 過去に新バイナリ初回起動時に settings.json が default で上書きされ、お気に入り
// やタグが消えるユーザー報告 (2026-05-09) があった。再発しても自動復旧できるよう、
// 以下の安全網を 1 セットで導入する:
//
//   #1 atomic save                  — 半端ファイル根絶
//   #2 世代バックアップ (10 世代)   — `settings.json.bak1..bak10`
//   #3 logger 出力                  — 失敗を `mimageviewer.log` に残す
//   #4 アップグレード前バックアップ — `settings.json.preupgrade-v<old>`
//   #5 quarantine                   — 壊れた main を `settings.json.broken-<TS>` に退避
//
// 詳細フロー:
//   load(): try main → fail なら quarantine → bak1..bak10 を新→古で順試行 →
//            復旧成功なら main に copy 戻し / 全滅なら Default。
//            その後バージョン跨ぎを検出したら preupgrade snapshot を作成。
//   save(): プロセス内最初の保存だけ rotate_backups で世代を 1 段ずらしてから
//            atomic write で main を書き換える。

// ----------------------------------------------------------------------------
// 旧 JSON ベース永続化のヘルパ群 (Phase 3 で SQLite に切替済み)。
//
// 以下の関数群は **Phase 3 では runtime 経路から呼ばれない** が、次の理由で
// 残置し `#[allow(dead_code)]` を付ける:
// 1. Phase 2 migration から `try_parse_settings_file` / `try_load_with_recovery`
//    に等価な経路 (`read_settings_json_for_migration`) を提供しており、設計参考用に
//    本物のロジックを近くに置いておきたい。
// 2. レガシー write_atomic / rotate_backups / quarantine_path は他クレートに公開
//    されない private 関数なので、`#[deprecated]` の警告ターゲットにできない。
// 3. 数バージョン後 (= Phase 6 / 7) で deletion を検討する (spec §9 Phase 6)。
//
// `Settings::load` / `Settings::save` の新実装は `settings_db::boot_settings_db`
// と `settings_db::with_db_result` を経由する。
// ----------------------------------------------------------------------------

const BACKUP_COUNT: usize = 10;

/// 現プロセス内で `Settings::save()` の世代ローテーションが既に実施されたかを記録する。
/// 起動 1 回につき最初の save() でのみ rotation を走らせ、以降の保存は
/// settings.json を上書きするだけ (= bak1 = "今セッションを開いた時点の状態" を維持)。
static BACKUP_DONE_THIS_SESSION: AtomicBool = AtomicBool::new(false);

/// 起動時に main がパースエラーではなく **I/O エラー** で読めなかった場合に立てる。
///
/// このセッションでは backup から in-memory 復旧して動作するが、`Settings::save()`
/// は **完全にスキップ** する。理由: save() は `rotate_backups` で `settings.json -> bak1`
/// に rename し、その後 `write_atomic` で新規 main を作る。main が
/// (権限拒否・ロック・ディレクトリと衝突等で) 一時的にアクセス不能なだけのとき、
/// この rename が成功してしまうと **真に保護したかった main** が bak1 に置き換わり
/// 失われる (Codex P2 2026-05-09 指摘)。
///
/// 抑止結果として、このセッションでユーザーが触った設定は永続化されない。
/// 次回起動で I/O 障害が解消していれば main をそのまま読めるし、解消していなくても
/// backup から再度 in-memory 復旧する。**意図したトレードオフ**: 「セッション中の
/// 入力消失」 vs 「本物の main 喪失」。後者の方が遥かに深刻なので前者を選ぶ。
static MAIN_UNREADABLE_THIS_SESSION: AtomicBool = AtomicBool::new(false);

pub(crate) fn session_save_suppressed() -> bool {
    MAIN_UNREADABLE_THIS_SESSION.load(Ordering::Relaxed) || crate::settings_db::save_suppressed()
}

/// `Settings::save()` が **実際に書き込みへ成功した回数**。
///
/// save は毎回 `Settings` 全体を書くので、**save が 1 回通れば、その瞬間の
/// `self.settings` はすべてディスクに載っている**。連続操作中に保存を先送りしたい
/// 呼び出し側は、値を変えた時点の世代を覚えておき、書くべきときに `save_generation()`
/// と比べれば「別経路の save が自分の分も書いたか」を判定できる。
/// **保存済みかどうかを別のフラグで二重に持たないため**の値で、抑止中
/// (`MAIN_UNREADABLE_THIS_SESSION` / `save_suppressed`) や失敗時は進めない。
///
/// 「変えた値がそのまま載った」とまでは言えない点に注意。環境設定ダイアログは開いた
/// 時点の snapshot を持ち、OK でそれを live へ戻してから保存するので、開いている間に
/// runtime 側で変えた値は上書きされ得る (`overwrite_non_preferences_from` が拾わない
/// 項目)。これは本仕組み以前からある挙動で、先送りの判定としては正しく働く
/// (上書き後の live 値こそが保存すべき値になるため)。
static SAVE_GENERATION: AtomicU64 = AtomicU64::new(0);

// Serializes the user-save backup claim together with the write. Browser saves
// only hold this during persistence, never during registration, picking or copy.
static SETTINGS_WRITE_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

static REF_BOARD_PREFERENCES_SAVE_REVISION: AtomicU64 = AtomicU64::new(0);

/// An accepted board-preferences commit, never an old copy of the whole Settings.
/// The UI captures metadata only. The worker uses the ordinary write gate and
/// backup policy. A later full save already contains the live commit (or its
/// replacement); a newer partial request supersedes an older queued request.
pub(crate) struct RefBoardPreferencesSaveJob {
    preferences: crate::ref_board::preferences::RefBoardPreferences,
    revision: u64,
    full_save_generation: u64,
    data_dir: PathBuf,
    family: crate::settings_db::SettingsFamilyEpoch,
}

impl RefBoardPreferencesSaveJob {
    #[cfg(test)]
    pub(crate) fn capture(
        hotkeys: crate::ref_board::hotkey_preferences::RefBoardHotkeys,
    ) -> Result<Self, crate::settings_db::SettingsDbError> {
        Self::capture_preferences(crate::ref_board::preferences::RefBoardPreferences {
            hotkeys,
            history_enabled: true,
            border_enabled: true,
            history_dir: None,
        })
    }
    pub(crate) fn capture_preferences(
        preferences: crate::ref_board::preferences::RefBoardPreferences,
    ) -> Result<Self, crate::settings_db::SettingsDbError> {
        Ok(Self {
            preferences,
            revision: REF_BOARD_PREFERENCES_SAVE_REVISION.fetch_add(1, Ordering::Relaxed) + 1,
            full_save_generation: save_generation(),
            data_dir: crate::data_dir::get(),
            family: crate::settings_db::SettingsFamilyEpoch::capture()?,
        })
    }

    /// Worker-only. false means superseded/invalidation, not a persistence error.
    pub(crate) fn run(self) -> Result<bool, String> {
        let _lease = match crate::settings_db::acquire_settings_family_read_lease() {
            Ok(lease) => lease,
            // Restore/reset owns the family now; this request is invalidated,
            // just like an epoch mismatch after admission, not a failed write.
            Err(crate::settings_db::SettingsDbError::SettingsFamilyQuiescing) => return Ok(false),
            Err(error) => return Err(error.to_string()),
        };
        let _write = SETTINGS_WRITE_GATE
            .lock()
            .map_err(|_| "設定の書き込みを開始できません。")?;
        if !self.family.is_current()
            || self.data_dir != crate::data_dir::get()
            || self.revision != REF_BOARD_PREFERENCES_SAVE_REVISION.load(Ordering::Relaxed)
            || self.full_save_generation != save_generation()
        {
            return Ok(false);
        }
        if MAIN_UNREADABLE_THIS_SESSION.load(Ordering::Relaxed)
            || crate::settings_db::save_suppressed()
        {
            return Err("設定の保存が抑止されています。".into());
        }
        let rotate = !BACKUP_DONE_THIS_SESSION.swap(true, Ordering::Relaxed);
        crate::settings_db::with_db_result(|db| {
            if rotate && let Err(error) = db.rotate_backups(&self.data_dir) {
                settings_diag_log(&format!(
                    "settings: rotate_backups failed (continuing with board hotkey save): {error}"
                ));
            }
            db.save_ref_board_preferences(&self.preferences)
        })
        .map_err(|e| e.to_string())?;
        // A partial write never certifies unrelated fields as fully saved.
        Ok(true)
    }
}

/// Worker-only partial save, after root has adopted the registration result.
/// Retains the ordinary first-user-save backup and save-suppression policy.
pub(crate) fn save_browser_integration_worker(
    enabled: bool,
    output: &Option<PathBuf>,
) -> Result<(), String> {
    let _write = SETTINGS_WRITE_GATE
        .lock()
        .map_err(|_| "設定の書き込みを開始できません。")?;
    if MAIN_UNREADABLE_THIS_SESSION.load(Ordering::Relaxed) || crate::settings_db::save_suppressed()
    {
        return Err("設定の保存が抑止されています。".into());
    }
    let data_dir = crate::data_dir::get();
    let rotate = !BACKUP_DONE_THIS_SESSION.swap(true, Ordering::Relaxed);
    crate::settings_db::with_db_result(|db| {
        if rotate && let Err(error) = db.rotate_backups(&data_dir) {
            settings_diag_log(&format!(
                "settings: rotate_backups failed (continuing with browser save): {error}"
            ));
        }
        db.save_browser_integration(enabled, output)
    })
    .map_err(|e| e.to_string())?;
    // SAVE_GENERATION certifies a *full* Settings save. A two-key write must not
    // make existing deferred writers mistake unrelated dirty fields for saved.
    Ok(())
}

/// Worker-only partial save for AI integration permissions.
/// Serializes with full `Settings::save` via `SETTINGS_WRITE_GATE`, retains the
/// ordinary first-user-save backup and save-suppression policy, and skips writing
/// if `should_skip()` reports that a newer change or shutdown superseded it.
pub(crate) fn save_agent_permission_worker(
    snapshot: PermissionSnapshot,
    should_skip: impl Fn() -> bool,
) -> Result<(), String> {
    let _write = SETTINGS_WRITE_GATE
        .lock()
        .map_err(|_| "設定の書き込みを開始できません。")?;
    if should_skip() {
        return Ok(());
    }
    if MAIN_UNREADABLE_THIS_SESSION.load(Ordering::Relaxed) || crate::settings_db::save_suppressed()
    {
        return Err("設定の保存が抑止されています。".into());
    }
    let data_dir = crate::data_dir::get();
    let rotate = !BACKUP_DONE_THIS_SESSION.swap(true, Ordering::Relaxed);
    crate::settings_db::with_db_result(|db| {
        if rotate && let Err(error) = db.rotate_backups(&data_dir) {
            settings_diag_log(&format!(
                "settings: rotate_backups failed (continuing with agent permission save): {error}"
            ));
        }
        db.save_agent_permission(snapshot)
    })
    .map_err(|e| e.to_string())?;
    // SAVE_GENERATION certifies a *full* Settings save. A partial agent permission
    // write must not make existing deferred writers mistake unrelated dirty fields
    // for saved.
    Ok(())
}

/// 直近までに成功した `Settings::save()` の世代。詳細は [`SAVE_GENERATION`]。
pub(crate) fn save_generation() -> u64 {
    SAVE_GENERATION.load(Ordering::Relaxed)
}

fn backup_path(main: &Path, n: usize) -> PathBuf {
    let mut name = main
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| std::ffi::OsString::from("settings.json"));
    name.push(format!(".bak{}", n));
    main.with_file_name(name)
}

#[allow(dead_code)] // Phase 3: 旧 JSON 経路の残置 (settings.rs 冒頭の解説参照)
fn quarantine_path(main: &Path) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut name = main
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| std::ffi::OsString::from("settings.json"));
    name.push(format!(".broken-{}", stamp));
    main.with_file_name(name)
}

#[allow(dead_code)] // Phase 3: 旧 JSON 経路の残置 (settings.rs 冒頭の解説参照)
fn preupgrade_path(main: &Path, prev_version: &str) -> PathBuf {
    let label = safe_version_label(prev_version);
    let mut name = main
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| std::ffi::OsString::from("settings.json"));
    name.push(format!(".preupgrade-v{}", label));
    main.with_file_name(name)
}

/// バージョン文字列をファイル名に埋めても安全な形にする。
/// `[A-Za-z0-9._-]` 以外は `_` に置換、空文字は "unknown"。
pub(crate) fn safe_version_label(v: &str) -> String {
    let cleaned: String = v
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

/// `try_parse_settings_file` の結果。
///
/// I/O エラー (`PermissionDenied`, ファイルロック中, デバイスエラー等) と
/// 内容のエラー (UTF-8 デコード失敗 / JSON パース失敗) を区別する。
/// 前者は **一時的かもしれない** ため main を quarantine してはならず、
/// 後者は本当に壊れているので退避して bak から復旧する (Codex P2 2026-05-09)。
enum LoadFileResult {
    Ok(Settings),
    NotFound,
    /// 読み取り I/O 失敗。ファイルは存在するが内容を取得できなかった
    /// (権限・ロック・デバイス障害等)。再試行で直る可能性があるので退避しない。
    IoError,
    /// 内容を bytes として取得できたが Settings として解釈できなかった
    /// (UTF-8 でない / JSON でない / スキーマ違反)。退避対象。
    ParseError,
}

#[cfg(test)]
impl std::fmt::Debug for LoadFileResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadFileResult::Ok(_) => write!(f, "Ok(_)"),
            LoadFileResult::NotFound => write!(f, "NotFound"),
            LoadFileResult::IoError => write!(f, "IoError"),
            LoadFileResult::ParseError => write!(f, "ParseError"),
        }
    }
}

/// 指定パスの JSON を `Settings` にパースする。詳細は `LoadFileResult` を参照。
///
/// `read_to_string` ではなく `std::fs::read` で bytes を読んでから UTF-8 変換することで、
/// I/O 段階のエラー (`InvalidData` 以外の OS エラー) と内容段階のエラー (UTF-8 / JSON) を
/// 切り分ける。前者は IoError、後者はどちらも ParseError。
/// `NotFound` のみは正常な「初回起動」相当なのでログを抑制する。
fn try_parse_settings_file(path: &Path) -> LoadFileResult {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return LoadFileResult::NotFound,
        Err(e) => {
            settings_diag_log(&format!("settings: read failed {}: {}", path.display(), e));
            return LoadFileResult::IoError;
        }
    };
    let text = match std::str::from_utf8(&bytes) {
        Ok(s) => s,
        Err(e) => {
            settings_diag_log(&format!(
                "settings: UTF-8 decode failed {}: {}",
                path.display(),
                e
            ));
            return LoadFileResult::ParseError;
        }
    };
    let parsed = serde_json::from_str::<serde_json::Value>(text).and_then(|mut value| {
        if let Some(map) = value.as_object_mut() {
            if let Some(legacy) = map
                .get("singleton_spread_placement_enabled")
                .and_then(serde_json::Value::as_bool)
            {
                map.entry("singleton_spread_first_enabled")
                    .or_insert(serde_json::Value::Bool(legacy));
                map.entry("singleton_spread_last_enabled")
                    .or_insert(serde_json::Value::Bool(legacy));
            }
        }
        serde_json::from_value::<Settings>(value)
    });
    match parsed {
        Ok(s) => LoadFileResult::Ok(s),
        Err(e) => {
            settings_diag_log(&format!(
                "settings: JSON parse failed {}: {}",
                path.display(),
                e
            ));
            LoadFileResult::ParseError
        }
    }
}

/// `try_load_with_recovery` の結果。
///
/// `main_unreadable` は **main が I/O エラーで読めなかった** ことを示す。
/// パース失敗 (`ParseError`) は main を quarantine してしまうので、その後はもう
/// "main が手付かずで残っているケース" ではない → false に集約する。
/// 一方 `IoError` は main をそのまま残しているので、後段の save() が rotate で
/// 触らないよう呼び出し元 (`Settings::load`) でフラグ伝搬する。
#[allow(dead_code)] // Phase 3: 旧 JSON load 経路用、残置
struct LoadOutcome {
    settings: Option<Settings>,
    main_unreadable: bool,
}

/// Phase 2 migration の `read_settings_json_for_migration` 戻り値
/// (Codex P1 v11 2026-05-14)。`Option<Settings>` ではなく明示的な enum で返すことで、
/// caller が「main が transient I/O で読めないだけ」と「main が parse fail で
/// bak から復旧した」を区別できるようにする。前者は **bak 採用せず即 abort** が
/// 正解 (= main の本物が次回読めるまで待つ)。
pub(crate) enum MigrationReadResult {
    /// main または bak からの読み込みに成功。
    Loaded(Settings),
    /// main が IoError で読めなかった。bak には絶対倒れず、上層は migration 自体を
    /// 諦めて save 抑止に倒す (= 次回ブートで main がまた読めればそこから migration する)。
    MainUnreadable,
    /// main も bak も全部 NotFound / ParseError。migration ソースが完全に無い。
    AllFailed,
}

/// Phase 2 (SQLite migration) から呼ぶ migration エントリ。
///
/// `main` (`settings.json`) と `main.bak1..bak10` を順に試行する。`try_load_with_recovery`
/// のラッパだが:
/// - 副作用 (broken-ts rename / main への copy 書き戻し) は **抑制する**。migration 経路は
///   読みっぱなしで OK。
/// - main の I/O エラーは bak フォールバック対象とせず、`MainUnreadable` で返す
///   (Codex P1 v11 2026-05-14)。main の transient I/O で誤って古い bak から migrate して
///   main を上書き quarantine する事故を防ぐ。
/// - main の `NotFound` も **ambiguous NotFound** (= read_dir で親 dir 列挙すると main が
///   見える) なら `MainUnreadable` で abort。同じ AV / cloud-sync 起因の transient で
///   bak に倒して main を消す事故を防ぐ (Codex P1 v12 2026-05-14)。
///   - read_dir で main が本当に見えない場合だけ「真の不在」と見なし、bak フォールバックを
///     許可する (= 旧マイグレーション残骸 / 手動削除等)。
/// - main の ParseError は bak フォールバックする (= 内容破損として正当)。
pub(crate) fn read_settings_json_for_migration(main: &Path) -> MigrationReadResult {
    match try_parse_settings_file(main) {
        LoadFileResult::Ok(s) => return MigrationReadResult::Loaded(s),
        LoadFileResult::IoError => {
            settings_diag_log(&format!(
                "settings: migration: main {} unreadable (I/O error); aborting migration",
                main.display()
            ));
            return MigrationReadResult::MainUnreadable;
        }
        LoadFileResult::NotFound => {
            // Codex P1 v12 (2026-05-14): read_dir で本当に存在しないか robust 確認。
            // 一度の `read` が `NotFound` を返してきても、read_dir で main が見えれば
            // transient と判定して `MainUnreadable` 扱いにする。
            if !path_really_absent_via_readdir(main) {
                settings_diag_log(&format!(
                    "settings: migration: main {} reports NotFound but read_dir sees it; \
                     treating as transient and aborting migration",
                    main.display()
                ));
                return MigrationReadResult::MainUnreadable;
            }
            settings_diag_log(&format!(
                "settings: migration: main {} confirmed absent via read_dir; bak fallback ok",
                main.display()
            ));
        }
        LoadFileResult::ParseError => {
            // 内容破損は bak フォールバックの正当な理由なのでそのまま進む。
        }
    }
    for n in 1..=BACKUP_COUNT {
        let bak = backup_path(main, n);
        if let LoadFileResult::Ok(s) = try_parse_settings_file(&bak) {
            settings_diag_log(&format!(
                "settings: migration: loaded {} for SQLite migration",
                bak.display()
            ));
            return MigrationReadResult::Loaded(s);
        }
    }
    MigrationReadResult::AllFailed
}

/// 指定パスの親 dir を `read_dir` で列挙して、対象 file が **本当に存在しない** ことを
/// 確認する (Codex P1 v12 2026-05-14)。`std::fs::metadata` / `std::fs::read` が
/// `NotFound` を返しても、read_dir で見えるなら transient NotFound と判定する。
///
/// 戻り値:
/// - true: 親 dir は読めて main が見当たらない → 真の不在
/// - false: read_dir が main を列挙する → transient (= path 自体は disk 上に存在する)
/// - false: read_dir 自体が失敗 → 判別不能 → 安全側に倒して transient 扱いとする
fn path_really_absent_via_readdir(path: &Path) -> bool {
    let parent = match path.parent() {
        Some(p) => p,
        None => return true, // 親 path 不明 (= root 等)。元の NotFound を信じる。
    };
    let file_name = match path.file_name() {
        Some(n) => n,
        None => return true,
    };
    match std::fs::read_dir(parent) {
        Ok(entries) => {
            for entry in entries.flatten() {
                if entry.file_name() == file_name {
                    return false; // 列挙できた → transient
                }
            }
            true // 列挙したが見えない → 本当に不在
        }
        Err(_) => false, // 親 dir 列挙も落ちる → 判別不能 → 安全側 (transient 扱い)
    }
}

/// migration 完了後にリネームすべき旧 JSON ファイル一覧を返す
/// (`main` + `main.bak1..bak10` のうち実在するもの)。
pub(crate) fn legacy_json_files_for_migration(main: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if main.exists() {
        out.push(main.to_path_buf());
    }
    for n in 1..=BACKUP_COUNT {
        let bak = backup_path(main, n);
        if bak.exists() {
            out.push(bak);
        }
    }
    out
}

/// `legacy_json_family_presence` を `Ambiguous` が出るうちは最大 N 回リトライする
/// (T06 v0.9.0 Codex P2 反映)。AV / cloud sync の一瞬の blip 対応。
pub(crate) fn legacy_json_family_presence_with_retry(
    data_dir: &Path,
) -> crate::settings_db::FamilyPresence {
    use crate::settings_db::FamilyPresence;
    const ATTEMPTS: u32 = 3;
    const BACKOFF_MS: u64 = 80;
    for attempt in 0..ATTEMPTS {
        let presence = legacy_json_family_presence(data_dir);
        if presence != FamilyPresence::Ambiguous {
            if attempt > 0 {
                crate::settings_db::log_diag(&format!(
                    "settings: legacy_json family presence stabilized to {presence:?} on attempt {}",
                    attempt + 1
                ));
            }
            return presence;
        }
        if attempt + 1 < ATTEMPTS {
            std::thread::sleep(std::time::Duration::from_millis(BACKOFF_MS));
        }
    }
    FamilyPresence::Ambiguous
}

/// 旧 `settings.json` 家族の存在を tri-state で判定する (T06 v0.9.0)。
/// `settings_db::FamilyPresence` と同じセマンティクス: per-file metadata の NotFound 以外
/// エラー or `read_dir` の non-NotFound 失敗を `Ambiguous` として上層に返し、decision tree
/// が「JSON 無し → clean install」に誤って倒れて旧データを破棄するのを防ぐ。
pub(crate) fn legacy_json_family_presence(data_dir: &Path) -> crate::settings_db::FamilyPresence {
    use crate::settings_db::FamilyPresence;
    let mut ambiguous = false;
    let main = data_dir.join("settings.json");
    let candidates =
        std::iter::once(main.clone()).chain((1..=BACKUP_COUNT).map(|n| backup_path(&main, n)));
    for p in candidates {
        match std::fs::metadata(&p) {
            Ok(_) => return FamilyPresence::Present,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => ambiguous = true,
        }
    }
    // 経路 2: read_dir 列挙 (flatten() を使わず entry error を Ambiguous に拾う)。
    match std::fs::read_dir(data_dir) {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(e) => {
                        if let Some(name) = e.file_name().to_str() {
                            if name == "settings.json" {
                                return FamilyPresence::Present;
                            }
                            if let Some(rest) = name.strip_prefix("settings.json.bak")
                                && rest.parse::<u32>().is_ok()
                                && rest == rest.trim_start_matches('0')
                                && let Ok(n) = rest.parse::<u32>()
                                && (1..=BACKUP_COUNT as u32).contains(&n)
                            {
                                return FamilyPresence::Present;
                            }
                        }
                    }
                    Err(_) => ambiguous = true,
                }
            }
            if ambiguous {
                FamilyPresence::Ambiguous
            } else {
                FamilyPresence::ConfirmedAbsent
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if ambiguous {
                FamilyPresence::Ambiguous
            } else {
                FamilyPresence::ConfirmedAbsent
            }
        }
        Err(_) => FamilyPresence::Ambiguous,
    }
}

// 旧 `legacy_settings_json_path()` は Codex P2 v8b-2 (2026-05-14) で削除。Phase 2 の
// migration / decision tree は data_dir 引数を唯一の真として `data_dir.join("settings.json")`
// を使うので、`data_dir::get()` 経由のパス計算は不要になった。

impl Settings {
    /// 取り込みでループと本の移動が有効になった場合は、本の移動を優先する。
    pub fn fullscreen_manual_nav_end_action(&self) -> FsManualNavEndAction {
        if self.fullscreen_manual_nav_advance_folder && self.fullscreen_manual_nav_advance_backward
        {
            FsManualNavEndAction::AdvanceBothWays
        } else if self.fullscreen_manual_nav_advance_folder {
            FsManualNavEndAction::AdvanceFolder
        } else if self.fullscreen_manual_nav_wrap {
            FsManualNavEndAction::Wrap
        } else {
            FsManualNavEndAction::Stop
        }
    }

    /// Resolve reading and column/row steps together, including unsanitized drafts.
    pub(crate) fn fullscreen_n_scroll_fractions(&self) -> (f32, f32) {
        let reading = self.fullscreen_n_scroll_step_percent.clamp(10, 100);
        let wrap = self
            .fullscreen_n_scroll_wrap_step_percent
            .unwrap_or(reading)
            .clamp(10, 100);
        (reading as f32 / 100.0, wrap as f32 / 100.0)
    }

    /// Released values do not say whether the book's list was ever shown. Preserve that first
    /// destination once; subsequent loads must never project the changing legacy carrier again.
    pub(crate) fn migrate_startup_list_restore(&mut self) -> bool {
        if self.startup_list_restore.is_some() {
            return false;
        }
        let target = match self.last_folder.as_ref() {
            None => StartupListTarget::Unavailable,
            Some(path) if path.as_os_str().is_empty() => StartupListTarget::DriveList,
            Some(path) => StartupListTarget::PhysicalList {
                logical_path: path.clone(),
                zip_prefix: None,
            },
        };
        let cursor = matches!(target, StartupListTarget::PhysicalList { .. })
            .then(|| self.last_cursor_name.as_ref())
            .flatten()
            .map(|name| ListCursorHint {
                name: name.clone(),
                rows_above: self.last_cursor_rows_above,
            });
        self.startup_list_restore = Some(StartupListRestore::V1 { target, cursor });
        true
    }
}

/// `Settings::load()` 経路で適用される **load-time migrations** を、外部呼び出し用に
/// 公開した版 (Codex P2 v8b-1 2026-05-14)。Phase 2 の JSON migration はこの関数を
/// 介して読み込んだ Settings を正規化してから SQLite に書き込む必要がある。
/// 正規化せずに DB へ書くと:
/// - favorites の id = nil (= 旧形式) が複数あると PRIMARY KEY 衝突で save_full が失敗
/// - vst3_plugin_path/state 旧形式が Vec に流れない
/// - video_loop=true の旧 bool が video_loop_mode に伝搬しない
///
/// `Settings::load()` の中身と同じ migrations を呼ぶ:
/// 0. `migrate_startup_list_restore` (released last_folder の一度だけの移行)
/// 1. `migrate_vst3_legacy`
/// 2. `migrate_legacy_video_loop`
/// 3. `migrate_legacy_archive_file_handling`
/// 4. ツールバーの列数・ソート候補・フォルダセクションの一度きりの補完
/// 5. `sanitize` (favorites の nil UUID 発行、video_volume クランプ等)
pub(crate) fn apply_load_time_migrations(settings: &mut Settings) {
    settings.migrate_startup_list_restore();
    settings.migrate_vst3_legacy();
    settings.migrate_legacy_video_loop();
    settings.migrate_legacy_archive_file_handling();
    settings.migrate_toolbar_cols_20_options();
    settings.migrate_toolbar_sort_size_options();
    settings.migrate_toolbar_sort_name_numeric_desc_options();
    settings.migrate_toolbar_sort_rating_options();
    settings.migrate_toolbar_sort_duration_options();
    settings.migrate_toolbar_sort_page_count_options();
    settings.migrate_toolbar_facet_duration_options();
    settings.migrate_toolbar_facet_page_count_options();
    settings.migrate_toolbar_folder_section();
    settings.sanitize();
}

/// メイン → bak1 → bak2 → … の順で復旧を試みる。
///
/// メインが **パース失敗** (= 内容が壊れている) のときだけ `.broken-<TS>` に rename 退避し、
/// I/O エラー (権限拒否・ロック・ディレクトリと衝突等) のときは退避しない
/// (Codex P2 2026-05-09)。I/O エラーは一時的な可能性があり、ここで rename して
/// しまうと正常なファイルを失う恐れがある。
/// 復旧できた場合は **退避が成功した時のみ** bak の内容を main に copy で書き戻し、
/// 次回 load から同じ復旧を繰り返さないようにする。全滅は `settings = None`。
#[allow(dead_code)] // Phase 3: 旧 JSON load 経路、残置
fn try_load_with_recovery(main: &Path) -> LoadOutcome {
    let main_result = try_parse_settings_file(main);
    if let LoadFileResult::Ok(s) = main_result {
        return LoadOutcome {
            settings: Some(s),
            main_unreadable: false,
        };
    }

    let main_was_io_error = matches!(main_result, LoadFileResult::IoError);
    let main_quarantined = matches!(main_result, LoadFileResult::ParseError);
    if main_quarantined {
        let q = quarantine_path(main);
        match std::fs::rename(main, &q) {
            Ok(_) => settings_diag_log(&format!(
                "settings: quarantined corrupt {} -> {}",
                main.display(),
                q.display()
            )),
            Err(e) => settings_diag_log(&format!(
                "settings: quarantine failed {} -> {}: {}",
                main.display(),
                q.display(),
                e
            )),
        }
    }

    for n in 1..=BACKUP_COUNT {
        let bak = backup_path(main, n);
        match try_parse_settings_file(&bak) {
            LoadFileResult::Ok(s) => {
                settings_diag_log(&format!("settings: recovered from {}", bak.display()));
                // 退避が走ったときのみ main に書き戻す。I/O エラーで main を残した
                // ケースは触らない (= ロックが解けたら元の main をまた読める)。
                if main_quarantined {
                    if let Err(e) = std::fs::copy(&bak, main) {
                        settings_diag_log(&format!(
                            "settings: failed to write recovered content back to {}: {}",
                            main.display(),
                            e
                        ));
                    }
                }
                return LoadOutcome {
                    settings: Some(s),
                    main_unreadable: main_was_io_error,
                };
            }
            // NotFound / IoError / ParseError はどれも次の bak を試すだけ。
            // bak ファイル自体は退避しない (= 壊れた bak はそのまま放置し、
            // ローテーションで自然に押し出されるのを待つ)。
            _ => continue,
        }
    }

    LoadOutcome {
        settings: None,
        main_unreadable: main_was_io_error,
    }
}

/// `Settings::load` 入口で main + bak1..bak10 の disk 上の状態を `settings.log` に
/// 1 ブロック append する。各ファイルの size / mtime / `read()` の即時試行結果を
/// 1 行ずつ書く。クラッシュ → 再起動で「全 NotFound 落ち」が再発したとき、
/// 「load 試行時に何が disk 上にあったか」を後から検証するための診断ログ。
///
/// 出力例:
/// ```text
/// [ts] settings: load disk snapshot:
/// [ts]   main settings.json: size=4166542 mtime=... read=Ok
/// [ts]   bak1: size=4166431 mtime=... read=Ok
/// [ts]   bak2: missing
/// ...
/// ```
#[allow(dead_code)] // Phase 3: 旧 JSON load 経路、残置
fn log_disk_snapshot(main: &Path) {
    settings_diag_log("settings: load disk snapshot:");
    log_one_file_snapshot("main settings.json", main);
    for n in 1..=BACKUP_COUNT {
        log_one_file_snapshot(&format!("bak{n}"), &backup_path(main, n));
    }
}

#[allow(dead_code)] // Phase 3: 旧 JSON load 経路、残置
fn log_one_file_snapshot(label: &str, path: &Path) {
    let meta = std::fs::metadata(path);
    let read_kind = match std::fs::File::open(path) {
        Ok(_) => "Ok".to_string(),
        Err(e) => format!("Err({:?})", e.kind()),
    };
    match meta {
        Ok(m) => {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(-1);
            settings_diag_log(&format!(
                "settings:   {label}: size={} mtime_unix={} read={read_kind}",
                m.len(),
                mtime
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            settings_diag_log(&format!("settings:   {label}: missing"));
        }
        Err(e) => {
            settings_diag_log(&format!(
                "settings:   {label}: metadata Err({:?}) read={read_kind}",
                e.kind()
            ));
        }
    }
}

/// `main` (settings.json) または `bak1..bak{BACKUP_COUNT}` のうち、いずれか 1 つでも
/// ディスク上に **ファイルとして実在** するかを返す。
///
/// `Settings::load` で「全 load 失敗 → built-in default」に落ちたとき、これが `true`
/// なら「真の初回起動ではない」と判断し、save 抑止フラグを立てて世代ローテで bak が
/// 空 default に押し出されるのを防ぐ。
///
/// `try_parse_settings_file` が `NotFound` を返したパスでも、ここで `metadata()` を呼べば
/// 別 API なので Windows のロック / share violation 由来の偽 NotFound と区別できる
/// (= `std::fs::read` が NotFound と言っても `std::fs::metadata` は別経路を辿る)。
#[allow(dead_code)] // Phase 3: 旧 JSON load 経路、残置
fn any_settings_file_exists(main: &Path) -> bool {
    if std::fs::metadata(main).is_ok() {
        return true;
    }
    for n in 1..=BACKUP_COUNT {
        if std::fs::metadata(backup_path(main, n)).is_ok() {
            return true;
        }
    }
    false
}

/// 世代バックアップを 1 段ずらす。`bak{N}` を捨て、`bakN-1 -> bakN` …
/// 最後に `settings.json -> bak1` で現状を退避する。本関数は **メインを書き込む前**
/// に呼ぶ前提 (= 実行後 main は存在しなくなるが、続く `write_atomic` が新ファイルを作る)。
#[allow(dead_code)] // Phase 3: 旧 JSON save 経路、残置 (SQLite 版は SettingsDb::rotate_backups)
fn rotate_backups(main: &Path) {
    // 一番古い世代を捨てる。
    let oldest = backup_path(main, BACKUP_COUNT);
    let _ = std::fs::remove_file(&oldest);

    // bak{n} -> bak{n+1} (高い番号から処理しないと衝突する)。
    for n in (1..BACKUP_COUNT).rev() {
        let from = backup_path(main, n);
        let to = backup_path(main, n + 1);
        if from.exists() {
            if let Err(e) = std::fs::rename(&from, &to) {
                settings_diag_log(&format!(
                    "settings: rotate {} -> {} failed: {}",
                    from.display(),
                    to.display(),
                    e
                ));
            }
        }
    }

    // 最後に main -> bak1。
    let bak1 = backup_path(main, 1);
    if main.exists() {
        if let Err(e) = std::fs::rename(main, &bak1) {
            settings_diag_log(&format!(
                "settings: rotate {} -> {} failed: {}",
                main.display(),
                bak1.display(),
                e
            ));
        }
    }
}

/// アトミック書き込み: `<path>.tmp` に書き込んでから rename で置き換える。
///
/// `std::fs::rename` は **Windows でも `MoveFileExW(MOVEFILE_REPLACE_EXISTING |
/// MOVEFILE_WRITE_THROUGH)` 経由で atomic な置換を行う** (Rust 1.70+ の仕様、
/// `library/std/src/sys/pal/windows/fs.rs` 参照)。POSIX の rename(2) も同様に
/// atomic。よって既存 dest を事前削除する必要はなく、削除すると逆に
/// rename 失敗時に main が消えてセッション中の変更が飛ぶ
/// (Codex P2 2026-05-09 指摘)。
///
/// rename 失敗時は新内容が `.tmp` に残っていても main の旧内容は無傷なので、
/// アプリは古い設定で動き続ける。`.tmp` は best-effort で掃除する。
#[allow(dead_code)] // Phase 3: 旧 JSON save 経路、残置 (SQLite 版は SettingsDb::save_full)
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = {
        let mut name = path
            .file_name()
            .map(|n| n.to_owned())
            .unwrap_or_else(|| std::ffi::OsString::from("settings.json"));
        name.push(".tmp");
        path.with_file_name(name)
    };
    std::fs::write(&tmp, bytes)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// settings 復旧経路向けの永続診断ログ。
///
/// `crate::logger::log` はデフォルトでは未初期化 (`logger::init()` が
/// `cfg!(debug_assertions) || --log` でしか呼ばれない、`src/main.rs` 参照) なので、
/// **release ビルドの通常起動では復旧ログが残らない** (Codex P2 2026-05-09 指摘)。
/// 設定リセット系のユーザー報告は再現が難しく、後追い解析するためにはイベントが
/// 確実にディスクに残っている必要がある。
///
/// そこで本関数は:
///   1. `crate::logger::log` にも投げる (initialized なら mimageviewer.log に残る)
///   2. **常に** `<data_dir>/logs/settings.log` に append する
///      (= release ビルドでも `--log` 不要で診断履歴が残る)
///
/// `panic.log` と同じ「常時 ON の診断ログ」枠の扱い。
fn settings_diag_log(msg: &str) {
    use std::io::Write;

    // dev / `--log` 起動時はメインの logger にも残しておく。
    crate::logger::log(msg);

    // <data_dir>/logs/settings.log は常に append する (init 不要の独立 sink)。
    let path = crate::data_dir::logs_dir().join("settings.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!("[{timestamp}] {msg}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(line.as_bytes()));
}

#[cfg(test)]
fn reset_backup_state_for_test() {
    BACKUP_DONE_THIS_SESSION.store(false, Ordering::Relaxed);
    MAIN_UNREADABLE_THIS_SESSION.store(false, Ordering::Relaxed);
    // Phase 3: settings_db 側の global state もリセットする (= 直列化された他テストの
    // 設定が漏れ込まない)。
    crate::settings_db::reset_global_for_test();
    crate::settings_db::set_save_suppressed(false);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsLoadMeta {
    pub boot_source: crate::settings_db::BootSource,
    pub previous_last_seen_version: Option<String>,
    pub db_loaded: bool,
}

impl Default for SettingsLoadMeta {
    fn default() -> Self {
        Self {
            boot_source: crate::settings_db::BootSource::CleanInstall,
            previous_last_seen_version: None,
            db_loaded: false,
        }
    }
}

#[derive(Clone)]
pub struct SettingsLoadResult {
    pub settings: Settings,
    pub meta: SettingsLoadMeta,
}

impl Settings {
    /// 走査後のお気に入り投影で長さ順になる可能性を保守的に判定する。
    /// 保存済みの専用状態は App 所有なので、呼び出し元からメモリ上の値だけを渡す。
    pub(crate) fn listing_may_sort_by_duration<'a>(
        &self,
        favorite_states: impl IntoIterator<Item = &'a FavoriteViewState>,
    ) -> bool {
        self.sort_order.is_duration()
            || self
                .favorite_view_overlay
                .as_ref()
                .is_some_and(|overlay| overlay.common.sort_order.is_duration())
            || favorite_states
                .into_iter()
                .any(|state| state.sort_order.is_duration())
    }

    /// 共通・live・保存済みのお気に入りのいずれかがページ数順なら facts を要求する。
    pub(crate) fn listing_may_sort_by_page_count<'a>(
        &self,
        favorite_states: impl IntoIterator<Item = &'a FavoriteViewState>,
    ) -> bool {
        let is_page_count = |order: SortOrder| order.lazy_metric() == Some(LazyMetric::PageCount);
        is_page_count(self.sort_order)
            || self
                .favorite_view_overlay
                .as_ref()
                .is_some_and(|overlay| is_page_count(overlay.common.sort_order))
            || favorite_states
                .into_iter()
                .any(|state| is_page_count(state.sort_order))
    }

    /// Resolve a configurable relative-seek step without rewriting a stored
    /// value merely because a newer build applies a narrower safe range.
    pub fn video_seek_seconds(&self, step: VideoSeekStep) -> f64 {
        let seconds = match step {
            VideoSeekStep::Small => self.video_seek_small_secs,
            VideoSeekStep::Medium => self.video_seek_medium_secs,
            VideoSeekStep::Large => self.video_seek_large_secs,
        };
        seconds.clamp(VIDEO_SEEK_SECONDS_MIN, VIDEO_SEEK_SECONDS_MAX) as f64
    }

    /// 現在の表示フィールドを共通値として退避し、お気に入り専用値を有効値へ載せる。
    pub(crate) fn apply_favorite_view_overlay(
        &mut self,
        favorite_id: Uuid,
        state: &FavoriteViewState,
    ) {
        self.clear_favorite_view_overlay();
        let common = FavoriteViewState::from_settings(self);
        state.apply_to_settings(self);
        self.favorite_view_overlay = Some(FavoriteViewOverlay {
            favorite_id,
            common,
        });
    }

    /// お気に入り専用値を外し、overlay が保持する共通値へ戻す。
    pub(crate) fn clear_favorite_view_overlay(&mut self) {
        let Some(overlay) = self.favorite_view_overlay.take() else {
            return;
        };
        overlay.common.apply_to_settings(self);
    }

    /// 環境設定ダイアログへ渡す snapshot を作る。
    ///
    /// 有効値へお気に入り専用の表示状態が載っていても、環境設定が表示・編集するのは
    /// 常に標準の値とする。対象項目は [`FavoriteViewState`] の変換だけから導く。
    pub(crate) fn preferences_snapshot(&self) -> Self {
        let mut snapshot = self.clone();
        snapshot.clear_favorite_view_overlay();
        snapshot
    }

    /// 環境設定で編集した表示状態を標準値へ route する。
    ///
    /// お気に入り専用値が有効な間は、その有効値を `Settings` のフィールドへ残したまま、
    /// ダイアログの値だけを標準値へ反映する。お気に入り外ではダイアログの値をそのまま
    /// 有効値 (= 標準値) にする。
    pub(crate) fn route_preferences_view_state(
        &mut self,
        standard: FavoriteViewState,
        active: FavoriteViewState,
    ) {
        let Some(overlay) = self.favorite_view_overlay.as_mut() else {
            standard.apply_to_settings(self);
            return;
        };
        overlay.common = standard;
        active.apply_to_settings(self);
    }

    pub(crate) fn common_fullscreen_specified_scale(&self) -> FullscreenSpecifiedScale {
        self.favorite_view_overlay
            .as_ref()
            .and_then(|overlay| overlay.common.fullscreen_specified_scale)
            .unwrap_or(self.fullscreen_specified_scale)
    }

    pub(crate) fn set_common_fullscreen_specified_scale(
        &mut self,
        value: FullscreenSpecifiedScale,
    ) {
        if let Some(overlay) = self.favorite_view_overlay.as_mut() {
            overlay.common.fullscreen_specified_scale = Some(value);
        } else {
            self.fullscreen_specified_scale = value;
        }
    }

    pub(crate) fn active_favorite_view_id(&self) -> Option<Uuid> {
        self.favorite_view_overlay
            .as_ref()
            .map(|overlay| overlay.favorite_id)
    }

    /// お気に入り配下の fullscreen 操作を、次に開く本へ継承する既定へ反映する。
    /// 共通表示中は従来どおり本単位の `spread.db` だけを更新する。
    pub(crate) fn update_active_favorite_spread_mode(&mut self, mode: SpreadMode) {
        if self.favorite_view_overlay.is_some() {
            self.default_spread_mode = mode;
        }
    }

    /// [`Self::update_active_favorite_spread_mode`] の連結方式版。
    pub(crate) fn update_active_favorite_reading_flow(&mut self, flow: ReadingFlow) {
        if self.favorite_view_overlay.is_some() {
            self.default_reading_flow = flow;
        }
    }

    /// 永続化用 bool から、到達可能な静止画下部固定状態だけを復元する。
    pub const fn still_bottom_lock(&self) -> BottomBarLock {
        BottomBarLock::from_settings(
            self.fullscreen_seek_bar_locked,
            self.still_seek_strip_locked,
        )
    }

    /// 静止画下部の固定状態を唯一の遷移 owner から永続化用 bool へ反映する。
    pub fn set_still_bottom_lock(&mut self, lock: BottomBarLock) {
        let (bar_locked, strip_locked) = lock.to_settings();
        self.fullscreen_seek_bar_locked = bar_locked;
        self.still_seek_strip_locked = strip_locked;
    }

    /// 静止画の下部バー固定を切り替える。OFF は列固定も同時に外す。
    pub fn set_still_seek_bar_locked(&mut self, locked: bool) {
        self.set_still_bottom_lock(self.still_bottom_lock().with_bar(locked));
    }

    /// 静止画のサムネイル列固定を切り替える。ON はバー固定と列表示も含意する。
    pub fn set_still_seek_strip_locked(&mut self, locked: bool) {
        let lock = self.still_bottom_lock().with_strip(locked);
        self.set_still_bottom_lock(lock);
        if lock.strip_locked() {
            self.still_seek_strip_visible = true;
        }
    }

    /// 静止画のサムネイル列を開閉する。閉じる操作は列固定も解除する。
    pub fn set_still_seek_strip_visible(&mut self, visible: bool) {
        if !visible {
            self.set_still_seek_strip_locked(false);
        }
        self.still_seek_strip_visible = visible;
    }

    /// 永続化用 bool から、到達可能な動画下部固定状態だけを復元する。
    pub const fn video_bottom_lock(&self) -> BottomBarLock {
        BottomBarLock::from_settings(self.video_seek_bar_locked, self.video_seek_strip_locked)
    }

    /// 動画下部の固定状態を唯一の遷移 owner から永続化用 bool へ反映する。
    pub fn set_video_bottom_lock(&mut self, lock: BottomBarLock) {
        let (bar_locked, strip_locked) = lock.to_settings();
        self.video_seek_bar_locked = bar_locked;
        self.video_seek_strip_locked = strip_locked;
    }

    /// ストリップ固定を切り替える唯一の入口。
    ///
    /// 固定は「常に見えている」という意味なので、ON はバー固定に加えて**表示状態も**含意する。
    /// 表示が「なし」のまま固定だけ立てると、利用者から見て何も起きない (実機報告 2026-08-25)。
    /// 復元先は `video_seek_strip_last_choice`。OFF は表示状態を変えない (固定を外しただけで
    /// 見えているストリップを畳まない)。
    pub fn set_video_seek_strip_locked(&mut self, locked: bool) {
        let lock = self.video_bottom_lock().with_strip(locked);
        self.set_video_bottom_lock(lock);
        if lock.strip_locked() && self.video_seek_strip_state == VideoSeekStripState::None {
            self.video_seek_strip_state =
                VideoSeekStripState::restore(self.video_seek_strip_last_choice);
        }
    }

    pub fn effective_auto_fullscreen_zip_pdf(&self) -> bool {
        self.detached_viewer_open_images_in_window || self.auto_fullscreen_zip_pdf
    }

    pub fn auto_fullscreen_image_folders_enabled(&self) -> bool {
        self.effective_auto_fullscreen_zip_pdf() && self.auto_fullscreen_image_folders
    }

    /// 動画/音声を独立メディアウィンドウで再生するか (§1.7 派生述語)。
    /// 複数ウィンドウモードでは常に true。フル機能モードではサブオプション
    /// 「動画・音声は別ウィンドウで再生」に従う。メディア挙動の分岐は
    /// このヘルパー経由に統一する (`detached_viewer_open_images_in_window`
    /// 直読みでメディア経路を分岐させない)。
    pub fn effective_media_in_media_window(&self) -> bool {
        self.detached_viewer_open_images_in_window || self.fullfeature_media_window
    }

    pub fn books_root_path(&self) -> PathBuf {
        crate::books::settings_books_root(self)
    }

    pub fn active_book_name_or_default(&self) -> String {
        let name = crate::books::normalize_book_name(&self.active_book_name);
        if name.is_empty() {
            default_active_book_name()
        } else {
            name
        }
    }

    pub fn archive_file_handling_resolved(&self) -> ArchiveFileHandling {
        self.archive_file_handling
            .resolved(self.archive_convert_without_dialog)
    }

    pub fn epub_convert_suppresses_confirm(&self) -> bool {
        self.epub_file_handling == EpubFileHandling::Convert
    }

    pub fn epub_file_handling_ignores_epub(&self) -> bool {
        self.epub_file_handling == EpubFileHandling::Ignore
    }

    pub fn epub_file_handling_ignores_path(&self, path: &std::path::Path) -> bool {
        self.epub_file_handling_ignores_epub()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
    }

    pub fn archive_convert_suppresses_confirm(&self) -> bool {
        self.archive_file_handling_resolved() == ArchiveFileHandling::Convert
    }

    pub fn archive_file_handling_ignores_convertible(&self) -> bool {
        self.archive_file_handling_resolved() == ArchiveFileHandling::Ignore
    }

    pub fn set_archive_file_handling(&mut self, handling: ArchiveFileHandling) {
        let handling = handling.resolved(self.archive_convert_without_dialog);
        self.archive_file_handling = handling;
        self.archive_convert_without_dialog = handling == ArchiveFileHandling::Convert;
    }

    /// 位置復元マトリクス「動画 × 一覧から開く」セル。保存先は互換維持のため既存 bool
    /// `video_grid_open_starts_from_beginning`。FromStart = 先頭から開く。
    /// Clear only saved media memory. Runtime playback continues to record normally.
    /// Persistence follows the caller's existing settings-save boundary.
    pub(crate) fn clear_video_media_memory(&mut self) -> (usize, usize, usize) {
        let counts = (
            self.video_resume_positions.len(),
            self.video_watched_to_end.len(),
            self.video_audio_track_choices.len(),
        );
        self.video_resume_positions.clear();
        self.video_watched_to_end.clear();
        self.video_audio_track_choices.clear();
        counts
    }

    pub fn video_open_resume(&self) -> ResumeMode {
        if self.video_grid_open_starts_from_beginning {
            ResumeMode::FromStart
        } else {
            ResumeMode::Resume
        }
    }

    /// 上記セルの設定。既存 bool に書き戻す (旧バージョンへ downgrade しても解釈できる)。
    pub fn set_video_open_resume(&mut self, mode: ResumeMode) {
        self.video_grid_open_starts_from_beginning = matches!(mode, ResumeMode::FromStart);
    }

    #[allow(dead_code)] // Phase 3: 旧 JSON 経路で使われていた settings.json パス
    fn settings_path() -> PathBuf {
        crate::data_dir::get().join("settings.json")
    }

    /// UUID でお気に入りを引く。UI ドロップダウン等で `Option<Uuid>` を表示するときに使う。
    pub fn favorite_by_id(&self, id: uuid::Uuid) -> Option<&FavoriteEntry> {
        self.favorites.iter().find(|f| f.id == id)
    }

    /// AI アップスケールの実効サイズ上限。新フィールドが無い旧設定では
    /// 旧単一しきい値 `N` を `N x N` として読み替える (挙動互換)。
    pub fn ai_upscale_limit(&self) -> crate::ai::upscale::AiProcessSizeLimit {
        self.ai_upscale_size_limit.unwrap_or_else(|| {
            crate::ai::upscale::AiProcessSizeLimit::square(self.ai_upscale_skip_px)
        })
    }

    /// AI ノイズ除去の実効サイズ上限。読み替え規則は `ai_upscale_limit()` と同じ。
    pub fn ai_denoise_limit(&self) -> crate::ai::upscale::AiProcessSizeLimit {
        self.ai_denoise_size_limit.unwrap_or_else(|| {
            crate::ai::upscale::AiProcessSizeLimit::square(self.ai_denoise_skip_px)
        })
    }

    /// 音量ノーマライズの target_lufs_milli を、設定ファイル直接編集による
    /// 異常値から守るため `[-60_000, 0]` の範囲にクランプして返す。
    pub fn clamped_audio_normalize_target_lufs_milli(&self) -> i32 {
        self.audio_normalize_target_lufs_milli.clamp(
            AUDIO_NORMALIZE_TARGET_LUFS_MILLI_MIN,
            AUDIO_NORMALIZE_TARGET_LUFS_MILLI_MAX,
        )
    }

    /// 設定をロードする (Phase 3: SQLite ベース)。
    ///
    /// spec §5 の決定木 (`boot_settings_db`) を経由する。旧 JSON 経路 (`settings.json` +
    /// `*.bak1..bak10`) は `boot_settings_db` の内部で migration として読まれるだけで、
    /// 通常ロードでは触らない (= migration 完了後は `.migrated-<ts>` にリネーム済み)。
    pub fn load() -> Self {
        Self::load_with_meta().settings
    }

    /// v2.9.0 の告知の版をまたぐ更新で、クリック選択方式を一度だけ Explorer へ切り替える。
    /// 判定は移行用の来歴と告知エントリ集合から導出し、独自の版比較を持たない。
    fn migrate_grid_click_selection_to_explorer(
        &mut self,
        origin: UpgradeOrigin<'_>,
        current_version: &str,
    ) -> bool {
        if !crate::version_highlights::grid_click_selection_explorer_upgrade_required(
            origin,
            current_version,
        ) {
            return false;
        }
        let changed = self.grid_click_selection_mode != GridClickSelectionMode::Explorer;
        self.grid_click_selection_mode = GridClickSelectionMode::Explorer;
        changed
    }

    /// v3.7.0 changes the paged final-pipeline prefetch default so the current
    /// spread partner and both pages of the next spread fit in the forward
    /// window. A stored `2` is ambiguous (old default or an explicit choice),
    /// so it is advanced once at the v3.7.0 boundary and remains selectable
    /// thereafter. The backward value is deliberately never migrated.
    fn migrate_ai_prefetch_forward_for_spreads(
        &mut self,
        origin: UpgradeOrigin<'_>,
        current_version: &str,
    ) -> bool {
        if self.ai_upscale_prefetch_forward != AI_PREFETCH_FORWARD_LEGACY_DEFAULT {
            return false;
        }

        if !crate::version_highlights::ai_prefetch_spread_default_upgrade_required(
            origin,
            current_version,
        ) {
            return false;
        }

        self.ai_upscale_prefetch_forward = default_ai_upscale_prefetch_forward();
        true
    }

    /// v6.3.0 の告知と同じ境界で、解決済みの Ask だけを一度 Convert へ移す。
    fn migrate_archive_auto_convert_default(
        &mut self,
        origin: UpgradeOrigin<'_>,
        current_version: &str,
    ) -> bool {
        if self.archive_file_handling_resolved() != ArchiveFileHandling::Ask
            || !crate::version_highlights::archive_auto_convert_default_upgrade_required(
                origin,
                current_version,
            )
        {
            return false;
        }
        self.set_archive_file_handling(ArchiveFileHandling::Convert);
        true
    }

    /// 保存済みの旧既定 1〜10 だけを一度 1〜20 へ補完する。
    /// 部分集合や並び替え済みの配列は利用者の選択として保持する。
    fn migrate_toolbar_cols_20_options(&mut self) -> bool {
        if self.toolbar_cols_20_options_migrated {
            return false;
        }
        const LEGACY_DEFAULT_COLS: [usize; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        if self.toolbar_cols_items == LEGACY_DEFAULT_COLS {
            self.toolbar_cols_items = (1..=20).collect();
        }
        self.toolbar_cols_20_options_migrated = true;
        true
    }

    /// 一覧サイズ順を追加する前の既定4候補を、保存世代ごとに一度だけ6候補へ補完する。
    /// markerを別に持つことで、移行後に利用者がサイズ2候補だけを非表示にした同じ4値を
    /// 次回loadで再び既定扱いしない。
    fn migrate_toolbar_sort_size_options(&mut self) -> bool {
        if self.toolbar_sort_size_options_migrated {
            return false;
        }
        const LEGACY_DEFAULT_SORT_ITEMS: [SortOrder; 4] = [
            SortOrder::FileName,
            SortOrder::Numeric,
            SortOrder::DateAsc,
            SortOrder::DateDesc,
        ];
        if self.toolbar_sort_items == LEGACY_DEFAULT_SORT_ITEMS {
            self.toolbar_sort_items = vec![
                SortOrder::FileName,
                SortOrder::Numeric,
                SortOrder::DateAsc,
                SortOrder::DateDesc,
                SortOrder::SizeAsc,
                SortOrder::SizeDesc,
            ];
        }
        self.toolbar_sort_size_options_migrated = true;
        true
    }

    /// 名前 / 番号の降順を追加する前の既定6候補だけを、保存世代ごとに一度だけ8候補へ補完する。
    fn migrate_toolbar_sort_name_numeric_desc_options(&mut self) -> bool {
        if self.toolbar_sort_name_numeric_desc_options_migrated {
            return false;
        }
        const LEGACY_DEFAULT_SORT_ITEMS: [SortOrder; 6] = [
            SortOrder::FileName,
            SortOrder::Numeric,
            SortOrder::DateAsc,
            SortOrder::DateDesc,
            SortOrder::SizeAsc,
            SortOrder::SizeDesc,
        ];
        if self.toolbar_sort_items == LEGACY_DEFAULT_SORT_ITEMS {
            self.toolbar_sort_items = SortOrder::collection_options().to_vec();
        }
        self.toolbar_sort_name_numeric_desc_options_migrated = true;
        true
    }

    fn migrate_toolbar_sort_rating_options(&mut self) -> bool {
        if self.toolbar_sort_rating_options_migrated {
            return false;
        }
        if self.toolbar_sort_items == SortOrder::collection_options() {
            self.toolbar_sort_items
                .extend([SortOrder::RatingAsc, SortOrder::RatingDesc]);
        }
        self.toolbar_sort_rating_options_migrated = true;
        true
    }

    fn migrate_toolbar_sort_duration_options(&mut self) -> bool {
        if self.toolbar_sort_duration_options_migrated {
            return false;
        }
        const LEGACY_DEFAULT: [SortOrder; 10] = [
            SortOrder::FileName,
            SortOrder::FileNameDesc,
            SortOrder::Numeric,
            SortOrder::NumericDesc,
            SortOrder::DateAsc,
            SortOrder::DateDesc,
            SortOrder::SizeAsc,
            SortOrder::SizeDesc,
            SortOrder::RatingAsc,
            SortOrder::RatingDesc,
        ];
        if self.toolbar_sort_items == LEGACY_DEFAULT {
            self.toolbar_sort_items = TOOLBAR_SORT_ITEMS_BEFORE_PAGE_COUNT.to_vec();
        }
        self.toolbar_sort_duration_options_migrated = true;
        true
    }

    fn migrate_toolbar_sort_page_count_options(&mut self) -> bool {
        if self.toolbar_sort_page_count_options_migrated {
            return false;
        }
        if self.toolbar_sort_items == TOOLBAR_SORT_ITEMS_BEFORE_PAGE_COUNT {
            self.toolbar_sort_items = default_toolbar_sort_items();
        }
        self.toolbar_sort_page_count_options_migrated = true;
        true
    }

    fn migrate_toolbar_facet_duration_options(&mut self) -> bool {
        if self.toolbar_facet_duration_options_migrated {
            return false;
        }
        const LEGACY_DEFAULT: [ToolbarFacetFilterItem; 12] = [
            ToolbarFacetFilterItem::Kind,
            ToolbarFacetFilterItem::Ext,
            ToolbarFacetFilterItem::Place,
            ToolbarFacetFilterItem::AiModel,
            ToolbarFacetFilterItem::AiTool,
            ToolbarFacetFilterItem::Rating,
            ToolbarFacetFilterItem::Tags,
            ToolbarFacetFilterItem::Date,
            ToolbarFacetFilterItem::Size,
            ToolbarFacetFilterItem::Edit,
            ToolbarFacetFilterItem::Color,
            ToolbarFacetFilterItem::NameFilter,
        ];
        // 保存用 stash を消費せず、sanitize 後と同じ候補で比較する。
        // ここで復元を実行すると、後続 sanitize が「非表示」をもう一度復元してしまう。
        let mut items = self.toolbar_facet_filter_items.clone();
        if !items.contains(&ToolbarFacetFilterItem::NameFilter) {
            match self.toolbar_facet_name_filter_index_stash {
                Some(TOOLBAR_NAME_FILTER_HIDDEN_STASH) => {}
                Some(index) => {
                    items.insert(index.min(items.len()), ToolbarFacetFilterItem::NameFilter)
                }
                None => items.push(ToolbarFacetFilterItem::NameFilter),
            }
        }
        if items == LEGACY_DEFAULT {
            self.toolbar_facet_filter_items = default_toolbar_facet_filter_items();
        }
        self.toolbar_facet_duration_options_migrated = true;
        true
    }

    fn migrate_toolbar_facet_page_count_options(&mut self) -> bool {
        if self.toolbar_facet_page_count_options_migrated {
            return false;
        }
        const LEGACY_DEFAULT: [ToolbarFacetFilterItem; 13] = [
            ToolbarFacetFilterItem::Kind,
            ToolbarFacetFilterItem::Ext,
            ToolbarFacetFilterItem::Place,
            ToolbarFacetFilterItem::AiModel,
            ToolbarFacetFilterItem::AiTool,
            ToolbarFacetFilterItem::Rating,
            ToolbarFacetFilterItem::Tags,
            ToolbarFacetFilterItem::Date,
            ToolbarFacetFilterItem::Size,
            ToolbarFacetFilterItem::Duration,
            ToolbarFacetFilterItem::Edit,
            ToolbarFacetFilterItem::Color,
            ToolbarFacetFilterItem::NameFilter,
        ];
        // 長さの移行と同様、stash は消費せず sanitize 後の候補を比較する。
        let mut items = self.toolbar_facet_filter_items.clone();
        if !items.contains(&ToolbarFacetFilterItem::NameFilter) {
            match self.toolbar_facet_name_filter_index_stash {
                Some(TOOLBAR_NAME_FILTER_HIDDEN_STASH) => {}
                Some(index) => {
                    items.insert(index.min(items.len()), ToolbarFacetFilterItem::NameFilter)
                }
                None => items.push(ToolbarFacetFilterItem::NameFilter),
            }
        }
        if items == LEGACY_DEFAULT {
            self.toolbar_facet_filter_items = default_toolbar_facet_filter_items();
        }
        self.toolbar_facet_page_count_options_migrated = true;
        true
    }

    fn migrate_toolbar_folder_section(&mut self) -> bool {
        if self.toolbar_folder_section_migrated {
            return false;
        }
        self.toolbar_section_order =
            ToolbarSectionId::ordered_with_fallback(&self.toolbar_section_order);
        if !self
            .toolbar_section_new_row
            .contains(&ToolbarSectionId::Folder)
        {
            self.toolbar_section_new_row.push(ToolbarSectionId::Folder);
        }
        self.toolbar_folder_section_migrated = true;
        true
    }

    /// `Settings::load()` と同じロードを行い、起動経路など load-time の判定材料も返す。
    ///
    /// 通常は `load()` を使う。main thread の起動処理だけが、リリース済み入力挙動の
    /// 変更確認など「clean install と upgrade を区別したい」用途でこのメタ情報を使う。
    pub fn load_with_meta() -> SettingsLoadResult {
        Self::load_with_meta_for_version(env!("CARGO_PKG_VERSION"))
    }

    /// 実行中の package version を明示してロードする内部実装。
    /// 公開入口は常に `CARGO_PKG_VERSION` を渡し、版境界をまたぐ永続化テストだけが
    /// 将来版を注入する。
    fn load_with_meta_for_version(current_version: &str) -> SettingsLoadResult {
        let data_dir = crate::data_dir::get();
        let outcome = crate::settings_db::boot_settings_db(&data_dir);
        let source = outcome.source;
        let db_loaded = outcome.db.is_some();
        if !db_loaded {
            // SettingsDb が使えない (全復旧経路 fail)。本セッションの save() は完全に
            // 抑止する (= 旧 MAIN_UNREADABLE_THIS_SESSION セマンティクスを継承)。
            // settings_db 側でも `SAVE_SUPPRESSED` が立っているので二重防御。
            MAIN_UNREADABLE_THIS_SESSION.store(true, Ordering::Relaxed);
            settings_diag_log(&format!(
                "settings: boot returned no DB handle ({source:?}); \
                 save() suppressed for this session"
            ));
        }
        let mut settings = outcome.settings;
        let previous_last_seen_version = settings.last_seen_version.clone();
        let upgrade_origin =
            UpgradeOrigin::from_boot_source(source, previous_last_seen_version.as_deref());

        // SQLite 化で「文字列のままディスク上にいる外部編集 settings.json」のパスは
        // 消えているが、scheme migration が将来追加される可能性は残るので、`Settings::load`
        // と同じ load-time migrations を **再度** 適用しておく (idempotent)。
        // - MigratedFromJson: Phase 2 で既に適用済み → no-op
        // - LoadedExistingDb / RestoredFromDbBackup: DB に既に正規化済みのデータがいるはず
        //   だが念のため
        // - CleanInstall: Default 値なので no-op
        let autoplay_mode_migrated =
            settings.video_autoplay_mode == VideoAutoplayMode::OnlyFromGrid;
        let video_volume_before_sanitize = settings.video_volume;
        let image_ext_priority_len_before_sanitize = settings.image_ext_priority.len();
        let video_playback_speed_before_sanitize = settings.video_playback_speed;
        let video_speed_cycle_before_sanitize = settings.video_speed_cycle.clone();
        let video_seek_thumbnail_tolerance_before_sanitize =
            settings.video_seek_thumbnail_tolerance_secs;
        let video_seek_strip_min_interval_before_sanitize =
            settings.video_seek_strip_min_interval_secs;
        let video_seek_strip_waveform_span_before_sanitize =
            settings.video_seek_strip_waveform_span_secs;
        let startup_list_restore_migrated = settings.migrate_startup_list_restore();
        let vst3_migrated = settings.migrate_vst3_legacy();
        let video_loop_migrated = settings.migrate_legacy_video_loop();
        let archive_file_handling_migrated = settings.migrate_legacy_archive_file_handling();
        let toolbar_cols_20_options_migrated = settings.migrate_toolbar_cols_20_options();
        let toolbar_sort_size_options_migrated = settings.migrate_toolbar_sort_size_options();
        let toolbar_sort_name_numeric_desc_options_migrated =
            settings.migrate_toolbar_sort_name_numeric_desc_options();
        let toolbar_sort_rating_options_migrated = settings.migrate_toolbar_sort_rating_options();
        let toolbar_sort_duration_options_migrated =
            settings.migrate_toolbar_sort_duration_options();
        let toolbar_sort_page_count_options_migrated =
            settings.migrate_toolbar_sort_page_count_options();
        let toolbar_facet_duration_options_migrated =
            settings.migrate_toolbar_facet_duration_options();
        let toolbar_facet_page_count_options_migrated =
            settings.migrate_toolbar_facet_page_count_options();
        let toolbar_folder_section_migrated = settings.migrate_toolbar_folder_section();
        settings.sanitize();
        let legacy_keymap_ini_path = data_dir.join("keymap.ini");
        let keymap_span =
            miv_startup::span(miv_startup::Lane::Core, miv_startup::Stage::SettingsKeymap)
                .watched_optional(miv_startup::watch_handle(
                    miv_startup::WatchSlot::CoreStartup,
                ));
        let legacy_keymap_import =
            if db_loaded && !MAIN_UNREADABLE_THIS_SESSION.load(Ordering::Relaxed) {
                settings
                    .keymap
                    .import_legacy_ini_if_needed(&legacy_keymap_ini_path)
            } else {
                crate::keymap::LegacyKeymapIniImport::default()
            };
        keymap_span.finish(
            if !db_loaded || MAIN_UNREADABLE_THIS_SESSION.load(Ordering::Relaxed) {
                miv_startup::Outcome::Skipped
            } else if legacy_keymap_import.warnings.is_empty() {
                miv_startup::Outcome::Ok
            } else {
                miv_startup::Outcome::Error
            },
        );
        if legacy_keymap_import.imported {
            settings_diag_log("settings: legacy keymap.ini imported into settings; backup pending");
        }
        for warning in &legacy_keymap_import.warnings {
            settings_diag_log(&format!("settings: legacy keymap.ini import: {warning}"));
        }
        let mouse_nav_upgrade_prompt_pending = matches!(
            source,
            crate::settings_db::BootSource::LoadedExistingDb
                | crate::settings_db::BootSource::MigratedFromJson
                | crate::settings_db::BootSource::RestoredFromDbBackup
                | crate::settings_db::BootSource::FailedFallbackDefault
        ) && !settings.ring_shortcuts.mouse_nav_prompt_done
            && matches!(
                settings.ring_shortcuts.mouse_back_forward_action,
                crate::ring_shortcut::MouseBackForwardActionId::None
            );
        if mouse_nav_upgrade_prompt_pending {
            settings.ring_shortcuts.set_mouse_buttons_from_legacy_pair(
                crate::ring_shortcut::MouseBackForwardActionId::TreeFolderPrevNext,
            );
        }
        let mouse_nav_clean_install_defaulted = source
            == crate::settings_db::BootSource::CleanInstall
            && !settings.ring_shortcuts.mouse_nav_prompt_done
            && matches!(
                settings.ring_shortcuts.mouse_back_forward_action,
                crate::ring_shortcut::MouseBackForwardActionId::None
            );
        if mouse_nav_clean_install_defaulted {
            settings.ring_shortcuts =
                crate::ring_shortcut::RingShortcutSettings::clean_install_defaults();
        }
        let video_volume_sanitized =
            (settings.video_volume - video_volume_before_sanitize).abs() > 1.0e-9;
        let video_playback_speed_sanitized =
            (settings.video_playback_speed - video_playback_speed_before_sanitize).abs() > 1.0e-9;
        let video_seek_thumbnail_tolerance_sanitized =
            settings.video_seek_thumbnail_tolerance_secs.to_bits()
                != video_seek_thumbnail_tolerance_before_sanitize.to_bits();
        let video_seek_strip_min_interval_sanitized =
            settings.video_seek_strip_min_interval_secs.to_bits()
                != video_seek_strip_min_interval_before_sanitize.to_bits();
        let video_seek_strip_waveform_span_sanitized =
            settings.video_seek_strip_waveform_span_secs.to_bits()
                != video_seek_strip_waveform_span_before_sanitize.to_bits();

        // バージョン跨ぎの安全網 (#4) を SQLite 版に置換:
        // - 旧版は `settings.json` を `settings.json.preupgrade-v<old>` に std::fs::copy
        // - 新版は `settings.db` を `settings.db.preupgrade-v<old>` に `VACUUM INTO` snapshot
        let grid_click_selection_mode_migrated =
            settings.migrate_grid_click_selection_to_explorer(upgrade_origin, current_version);
        let ai_prefetch_forward_migrated =
            settings.migrate_ai_prefetch_forward_for_spreads(upgrade_origin, current_version);
        let archive_auto_convert_default_migrated =
            settings.migrate_archive_auto_convert_default(upgrade_origin, current_version);
        let prev_version = settings.last_seen_version.clone();
        let version_marker_changed = prev_version.as_deref() != Some(current_version);
        let actual_version_change = prev_version
            .as_deref()
            .is_some_and(|previous| previous != current_version);
        if actual_version_change && db_loaded {
            let prev_label = prev_version.as_deref().expect("checked Some above");
            let pre_path = data_dir.join(format!(
                "settings.db.preupgrade-v{}",
                safe_version_label(prev_label)
            ));
            if !pre_path.exists() {
                // 既存ファイルがなければ snapshot を取る (= 同バージョンを複数回起動しても 1 回限り)。
                let result = crate::settings_db::with_db_result(|db| db.backup_to(&pre_path));
                match result {
                    Ok(()) => {
                        settings_diag_log(&format!(
                            "settings: pre-upgrade snapshot saved {} (prev v{})",
                            pre_path.display(),
                            prev_label
                        ));
                        // 版が変わるたびに 1 個増え、消える仕組みが無かった (§1.0c)。
                        // **新しいものが手に入ってから**古い世代を落とす。
                        crate::db_backup::prune_backup_groups(
                            &data_dir,
                            crate::db_backup::RETAINED_UNROTATED_BACKUPS,
                            &|msg| settings_diag_log(&format!("settings: {msg}")),
                            &|name| crate::db_backup::preupgrade_group_of("settings.db", name),
                        );
                    }
                    Err(e) => settings_diag_log(&format!(
                        "settings: pre-upgrade snapshot failed {}: {}",
                        pre_path.display(),
                        e
                    )),
                }
            }
        }
        let whats_new_acknowledgement_migrated = settings.whats_new_acknowledged_version.is_none();
        if whats_new_acknowledgement_migrated && db_loaded {
            settings.whats_new_acknowledged_version = Some(
                upgrade_origin
                    .notice_acknowledgement_baseline(current_version)
                    .to_owned(),
            );
        }
        if version_marker_changed && db_loaded {
            // Clean install has no previous version to snapshot. Record the current marker through
            // the bootstrap save so later launches can distinguish a real version transition.
            settings.last_seen_version = Some(current_version.to_string());
        }

        settings_diag_log(&format!(
            "settings: boot source = {source:?}, favorites={}, save_enabled={}",
            settings.favorites.len(),
            db_loaded && !MAIN_UNREADABLE_THIS_SESSION.load(Ordering::Relaxed)
        ));

        // 何かしら値が変わったなら書き戻して永続化する。db_loaded == false なら
        // save_internal が即 return するので無害。
        //
        // Codex P2 v13 (2026-05-14): この writeback は **bootstrap save** なので
        // `save_internal_no_rotation` を使う。spec §6.1 で rotation は「**user** save の
        // 最初の 1 回」と定義されており、`load()` 内の migration/version 書き戻しで
        // rotation を消費すると次の真の user save が in-place 書込みになってしまう。
        let bootstrap_save_needed = startup_list_restore_migrated
            || vst3_migrated
            || settings.image_ext_priority.len() != image_ext_priority_len_before_sanitize
            || autoplay_mode_migrated
            || video_loop_migrated
            || archive_file_handling_migrated
            || toolbar_cols_20_options_migrated
            || video_volume_sanitized
            || video_playback_speed_sanitized
            || settings.video_speed_cycle != video_speed_cycle_before_sanitize
            || video_seek_thumbnail_tolerance_sanitized
            || video_seek_strip_min_interval_sanitized
            || video_seek_strip_waveform_span_sanitized
            || mouse_nav_clean_install_defaulted
            || grid_click_selection_mode_migrated
            || ai_prefetch_forward_migrated
            || archive_auto_convert_default_migrated
            || toolbar_sort_size_options_migrated
            || toolbar_sort_name_numeric_desc_options_migrated
            || toolbar_sort_rating_options_migrated
            || toolbar_sort_duration_options_migrated
            || toolbar_sort_page_count_options_migrated
            || toolbar_facet_duration_options_migrated
            || toolbar_facet_page_count_options_migrated
            || toolbar_folder_section_migrated
            || legacy_keymap_import.changed
            || version_marker_changed
            || whats_new_acknowledgement_migrated;
        let bootstrap_saved = if bootstrap_save_needed {
            settings.save_internal_no_rotation()
        } else {
            false
        };
        if bootstrap_saved && legacy_keymap_import.imported {
            let keymap_span =
                miv_startup::span(miv_startup::Lane::Core, miv_startup::Stage::SettingsKeymap)
                    .watched_optional(miv_startup::watch_handle(
                        miv_startup::WatchSlot::CoreStartup,
                    ));
            let legacy_keymap_backup = settings
                .keymap
                .rename_imported_legacy_ini(&legacy_keymap_ini_path);
            keymap_span.finish(if legacy_keymap_backup.warnings.is_empty() {
                miv_startup::Outcome::Ok
            } else {
                miv_startup::Outcome::Error
            });
            if let Some(path) = legacy_keymap_backup.backup_path.as_ref() {
                settings_diag_log(&format!(
                    "settings: legacy keymap.ini backup saved {}",
                    path.display()
                ));
            }
            for warning in &legacy_keymap_backup.warnings {
                settings_diag_log(&format!("settings: legacy keymap.ini import: {warning}"));
            }
            if legacy_keymap_backup.changed {
                settings.save_internal_no_rotation();
            }
        }
        SettingsLoadResult {
            settings,
            meta: SettingsLoadMeta {
                boot_source: source,
                previous_last_seen_version,
                db_loaded,
            },
        }
    }

    /// 旧 `archive_convert_without_dialog` から新しい 3 択設定へ移行する。
    /// `ArchiveFileHandling::Legacy` は serde default 専用で、load 後は残さない。
    fn migrate_legacy_archive_file_handling(&mut self) -> bool {
        if self.archive_file_handling != ArchiveFileHandling::Legacy {
            let old_without_dialog = self.archive_convert_without_dialog;
            self.archive_convert_without_dialog =
                self.archive_file_handling == ArchiveFileHandling::Convert;
            return old_without_dialog != self.archive_convert_without_dialog;
        }
        let migrated =
            ArchiveFileHandling::from_legacy_without_dialog(self.archive_convert_without_dialog);
        self.archive_file_handling = migrated;
        self.archive_convert_without_dialog = migrated == ArchiveFileHandling::Convert;
        true
    }

    /// v0.9.0 開発初期版の単一 VST3 プラグイン形式 (`vst3_plugin_path` + `vst3_plugin_state`)
    /// から Vec 形式 (`vst3_plugins`) への migration。
    /// 一度実行されたら旧フィールドは None にクリアし、次回 save で settings.json から消える。
    /// 戻り値: migration が発生したか (= save が必要か)。
    /// 旧 v0.8.x 以前: `video_loop: bool` だけだった。新 enum `video_loop_mode` が
    /// Default (Off) のまま旧 bool が true なら Full に昇格する片方向 migration。
    /// **load() からだけ呼ぶ** (sanitize は冪等にするためこのロジックは sanitize に置かない)。
    fn migrate_legacy_video_loop(&mut self) -> bool {
        if self.video_loop_mode == VideoLoopMode::Off && self.video_loop {
            self.video_loop_mode = VideoLoopMode::Full;
            return true;
        }
        false
    }

    fn migrate_vst3_legacy(&mut self) -> bool {
        if self.vst3_plugin_path.is_none() {
            return false;
        }
        // 既に新形式に値があるなら旧形式のクリアだけ行う (= 新形式が source of truth)。
        if self.vst3_plugins.is_empty() {
            if let Some(path) = self.vst3_plugin_path.as_ref() {
                self.vst3_plugins.push(Vst3PluginEntry {
                    path: path.clone(),
                    bypass: false,
                    state: self.vst3_plugin_state.as_deref().map(std::sync::Arc::from),
                    user_hidden: false,
                    gui_pos: None,
                    gui_size: None,
                });
            }
        }
        self.vst3_plugin_path = None;
        self.vst3_plugin_state = None;
        true
    }

    /// Move post-filter variants unknown to v2.11.0 out of both Settings-owned preset paths.
    ///
    /// This runs only on the persistence clone. The live Settings keeps the selected variant.
    pub(crate) fn stash_post_filter_variants_for_persist(&mut self) {
        self.post_filter_global_preset_stash
            .stash_for_persist(&mut self.global_preset);
        for index in 0..self.preset_slots.slots.len() {
            let stash = &mut self.post_filter_preset_slot_stashes[index];
            if let Some(slot) = self.preset_slots.slots[index].as_mut() {
                stash.stash_for_persist(&mut slot.params);
            } else {
                *stash = PostFilterDowngradeStash::default();
            }
        }
    }

    /// `NameFilter` を知らない旧版が既存 enum 配列を安全に読める形へ退避する。
    /// live state ではなく、永続化用 clone にだけ適用する。
    pub(crate) fn stash_toolbar_name_filter_for_persist(&mut self) {
        self.toolbar_facet_name_filter_index_stash = Some(
            self.toolbar_facet_filter_items
                .iter()
                .position(|item| *item == ToolbarFacetFilterItem::NameFilter)
                .unwrap_or(TOOLBAR_NAME_FILTER_HIDDEN_STASH),
        );
        self.toolbar_facet_filter_items
            .retain(|item| *item != ToolbarFacetFilterItem::NameFilter);
    }

    fn restore_toolbar_name_filter_after_load(&mut self) {
        let stashed = self.toolbar_facet_name_filter_index_stash.take();
        if self
            .toolbar_facet_filter_items
            .contains(&ToolbarFacetFilterItem::NameFilter)
        {
            return;
        }
        match stashed {
            Some(TOOLBAR_NAME_FILTER_HIDDEN_STASH) => {}
            Some(index) => self.toolbar_facet_filter_items.insert(
                index.min(self.toolbar_facet_filter_items.len()),
                ToolbarFacetFilterItem::NameFilter,
            ),
            // Existing settings predate both NameFilter and its carrier. The input was previously
            // always visible, so preserve that behavior on the first load after upgrading.
            None => self
                .toolbar_facet_filter_items
                .push(ToolbarFacetFilterItem::NameFilter),
        }
    }

    fn restore_post_filter_variants_after_load(&mut self) {
        self.post_filter_global_preset_stash
            .restore_after_load(&mut self.global_preset);
        for index in 0..self.preset_slots.slots.len() {
            let stash = &mut self.post_filter_preset_slot_stashes[index];
            if let Some(slot) = self.preset_slots.slots[index].as_mut() {
                stash.restore_after_load(&mut slot.params);
            } else {
                *stash = PostFilterDowngradeStash::default();
            }
        }
    }

    /// ★設定時刻列を、この列を知らない v3.4.0 が deserialize できる形へ変換する。
    ///
    /// ソートはレーティング一覧内だけの状態なので `Toolbar` に戻し、列順は保存しない。
    /// 幅だけは旧版が無視できる専用フィールドへ移す。下部情報バーの既存配列にも
    /// 未知 variant を残せないため、同じ境界で除去する。
    pub(crate) fn stash_details_rated_at_for_persist(&mut self) {
        self.stash_details_applied_at_for_persist();
        if matches!(self.details_sort_key, DetailsSortKey::RatedAt) {
            self.details_sort_key = DetailsSortKey::Toolbar;
        }

        self.details_column_order
            .retain(|column| *column != DetailsColumnId::RatedAt);
        if let Some(width) = self
            .details_column_widths
            .iter()
            .find(|entry| entry.column == DetailsColumnId::RatedAt)
            .map(|entry| entry.width)
        {
            self.details_rated_at_width = Some(width);
        }
        self.details_column_widths
            .retain(|entry| entry.column != DetailsColumnId::RatedAt);

        self.details_selection_bar_column_order
            .retain(|column| *column != DetailsColumnId::RatedAt);
        if let Some(width) = self
            .details_selection_bar_column_widths
            .iter()
            .find(|entry| entry.column == DetailsColumnId::RatedAt)
            .map(|entry| entry.width)
        {
            self.details_selection_bar_rated_at_width = Some(width);
        }
        self.details_selection_bar_column_widths
            .retain(|entry| entry.column != DetailsColumnId::RatedAt);
    }

    /// タグ付与時刻列も旧版が読む列順・幅・ソートへ未知 variant を残さない。
    pub(crate) fn stash_details_applied_at_for_persist(&mut self) {
        if matches!(self.details_sort_key, DetailsSortKey::AppliedAt) {
            self.details_sort_key = DetailsSortKey::Toolbar;
        }

        self.details_column_order
            .retain(|column| *column != DetailsColumnId::AppliedAt);
        if let Some(width) = self
            .details_column_widths
            .iter()
            .find(|entry| entry.column == DetailsColumnId::AppliedAt)
            .map(|entry| entry.width)
        {
            self.details_applied_at_width = Some(width);
        }
        self.details_column_widths
            .retain(|entry| entry.column != DetailsColumnId::AppliedAt);

        self.details_selection_bar_column_order
            .retain(|column| *column != DetailsColumnId::AppliedAt);
        if let Some(width) = self
            .details_selection_bar_column_widths
            .iter()
            .find(|entry| entry.column == DetailsColumnId::AppliedAt)
            .map(|entry| entry.width)
        {
            self.details_selection_bar_applied_at_width = Some(width);
        }
        self.details_selection_bar_column_widths
            .retain(|entry| entry.column != DetailsColumnId::AppliedAt);
    }

    /// v2.6.0 で追加したページ数列を、v2.5.0 が deserialize できる形へ退避する。
    ///
    /// 旧版が読む既存フィールドには既知の variant だけを残し、ページ数列の状態は
    /// 旧版が無視する追加フィールドへ保存する。live state ではなく永続化用 clone にだけ
    /// 適用し、読み込み後は `restore_details_page_count_after_load` で元へ戻す。
    pub(crate) fn stash_details_page_count_for_persist(&mut self) {
        self.details_page_count_sort_stash =
            matches!(self.details_sort_key, DetailsSortKey::PageCount);
        if self.details_page_count_sort_stash {
            self.details_sort_key = DetailsSortKey::Toolbar;
        }

        self.details_page_count_column_index_stash = self
            .details_column_order
            .iter()
            .position(|column| *column == DetailsColumnId::PageCount);
        self.details_column_order
            .retain(|column| *column != DetailsColumnId::PageCount);

        self.details_page_count_column_width_stash = self
            .details_column_widths
            .iter()
            .find(|entry| entry.column == DetailsColumnId::PageCount)
            .map(|entry| entry.width);
        self.details_column_widths
            .retain(|entry| entry.column != DetailsColumnId::PageCount);
    }

    fn restore_details_page_count_after_load(&mut self) {
        if std::mem::take(&mut self.details_page_count_sort_stash) {
            self.details_sort_key = DetailsSortKey::PageCount;
        }

        if let Some(index) = self.details_page_count_column_index_stash.take()
            && !self
                .details_column_order
                .contains(&DetailsColumnId::PageCount)
        {
            self.details_column_order.insert(
                index.min(self.details_column_order.len()),
                DetailsColumnId::PageCount,
            );
        }

        if let Some(width) = self.details_page_count_column_width_stash.take()
            && !self
                .details_column_widths
                .iter()
                .any(|entry| entry.column == DetailsColumnId::PageCount)
        {
            self.details_column_widths.push(DetailsColumnWidth {
                column: DetailsColumnId::PageCount,
                width,
            });
        }
    }

    /// 場所列を、この列を知らない旧版が deserialize できる形へ退避する。
    ///
    /// `PageCount` と同じく、live state ではなく永続化用 clone にだけ適用する。
    /// 下部情報バー専用の列設定もリリース済みフィールドなので、そこに `Place` を
    /// 残すと旧版が未知 variant で設定全体を隔離するため、同じ carrier へ退避する。
    pub(crate) fn stash_details_place_for_persist(&mut self) {
        self.details_place_sort_stash = matches!(self.details_sort_key, DetailsSortKey::Place);
        if self.details_place_sort_stash {
            self.details_sort_key = DetailsSortKey::Toolbar;
        }

        self.details_place_column_index_stash = self
            .details_column_order
            .iter()
            .position(|column| *column == DetailsColumnId::Place);
        self.details_column_order
            .retain(|column| *column != DetailsColumnId::Place);

        self.details_place_column_width_stash = self
            .details_column_widths
            .iter()
            .find(|entry| entry.column == DetailsColumnId::Place)
            .map(|entry| entry.width);
        self.details_column_widths
            .retain(|entry| entry.column != DetailsColumnId::Place);

        self.details_selection_bar_place_column_index_stash = self
            .details_selection_bar_column_order
            .iter()
            .position(|column| *column == DetailsColumnId::Place);
        self.details_selection_bar_column_order
            .retain(|column| *column != DetailsColumnId::Place);

        self.details_selection_bar_place_column_width_stash = self
            .details_selection_bar_column_widths
            .iter()
            .find(|entry| entry.column == DetailsColumnId::Place)
            .map(|entry| entry.width);
        self.details_selection_bar_column_widths
            .retain(|entry| entry.column != DetailsColumnId::Place);
    }

    fn restore_details_place_after_load(&mut self) {
        if std::mem::take(&mut self.details_place_sort_stash) {
            self.details_sort_key = DetailsSortKey::Place;
        }

        if let Some(index) = self.details_place_column_index_stash.take()
            && !self.details_column_order.contains(&DetailsColumnId::Place)
        {
            self.details_column_order.insert(
                index.min(self.details_column_order.len()),
                DetailsColumnId::Place,
            );
        }

        if let Some(width) = self.details_place_column_width_stash.take()
            && !self
                .details_column_widths
                .iter()
                .any(|entry| entry.column == DetailsColumnId::Place)
        {
            self.details_column_widths.push(DetailsColumnWidth {
                column: DetailsColumnId::Place,
                width,
            });
        }

        if let Some(index) = self.details_selection_bar_place_column_index_stash.take()
            && !self
                .details_selection_bar_column_order
                .contains(&DetailsColumnId::Place)
        {
            self.details_selection_bar_column_order.insert(
                index.min(self.details_selection_bar_column_order.len()),
                DetailsColumnId::Place,
            );
        }

        if let Some(width) = self.details_selection_bar_place_column_width_stash.take()
            && !self
                .details_selection_bar_column_widths
                .iter()
                .any(|entry| entry.column == DetailsColumnId::Place)
        {
            self.details_selection_bar_column_widths
                .push(DetailsColumnWidth {
                    column: DetailsColumnId::Place,
                    width,
                });
        }
    }

    /// 詳細一覧の列設定一式を、詳細表示中の下部情報バー専用設定へ複製する。
    ///
    /// モードは変更しない。モード遷移を所有する呼び出し側が、専用設定へ切り替わる
    /// 境界でこのメソッドを呼ぶ。
    pub fn copy_details_columns_to_selection_bar(&mut self) {
        self.details_selection_bar_column_order = self.details_column_order.clone();
        self.details_selection_bar_column_widths = self.details_column_widths.clone();
        self.details_selection_bar_rated_at_width = self.details_rated_at_width;
        self.details_selection_bar_applied_at_width = self.details_applied_at_width;
        self.details_selection_bar_show_preview = self.details_show_preview;
        self.details_selection_bar_show_rating = self.details_show_rating;
        self.details_selection_bar_show_rated_at = self.details_show_rated_at;
        self.details_selection_bar_show_applied_at = self.details_show_applied_at;
        self.details_selection_bar_show_tags = self.details_show_tags;
        self.details_selection_bar_show_kind = self.details_show_kind;
        self.details_selection_bar_show_page_count = self.details_show_page_count;
        self.details_selection_bar_show_place = self.details_show_place;
        self.details_selection_bar_show_size = self.details_show_size;
        self.details_selection_bar_show_modified = self.details_show_modified;
        self.details_selection_bar_show_created = self.details_show_created;
        self.details_selection_bar_show_state = self.details_show_state;
        self.details_selection_bar_show_image_dimensions = self.details_show_image_dimensions;
        self.details_selection_bar_show_video_duration = self.details_show_video_duration;
        self.details_selection_bar_show_video_dimensions = self.details_show_video_dimensions;
        self.details_selection_bar_show_video_codec = self.details_show_video_codec;
        self.details_selection_bar_name_width_auto = self.details_name_width_auto;
        self.details_selection_bar_name_width = self.details_name_width;
    }

    pub fn set_fullscreen_fit_cycle_enabled(
        &mut self,
        mode: FullscreenFitMode,
        enabled: bool,
    ) -> bool {
        if !FullscreenFitMode::all().contains(&mode)
            || mode.cycle_enabled(&self.fullscreen_fit_cycle_excluded) == enabled
        {
            return false;
        }
        if enabled {
            self.fullscreen_fit_cycle_excluded
                .retain(|id| id != mode.cycle_id());
        } else {
            if FullscreenFitMode::all()
                .iter()
                .filter(|mode| mode.cycle_enabled(&self.fullscreen_fit_cycle_excluded))
                .count()
                <= 1
            {
                return false;
            }
            self.fullscreen_fit_cycle_excluded
                .push(mode.cycle_id().to_owned());
        }
        true
    }

    /// 読み込んだ設定値を安全範囲に補正する (JSON 手編集で範囲外の値が入った場合の防衛)。
    /// お気に入りの UUID マイグレーションもここで行う。
    pub(super) fn sanitize(&mut self) {
        if !IDLE_PREPARE_QUIET_MINUTES.contains(&self.idle_prepare_quiet_minutes) {
            self.idle_prepare_quiet_minutes = default_idle_prepare_quiet_minutes();
        }
        if !IDLE_PREPARE_MIN_FREE_GB.contains(&self.idle_prepare_min_free_gb) {
            self.idle_prepare_min_free_gb = default_idle_prepare_min_free_gb();
        }
        self.ai_upscale_resident_limit = self.ai_upscale_resident_limit.clamp(1, 5);
        self.auto_tag_threshold_general =
            normalize_auto_tag_threshold(self.auto_tag_threshold_general);
        self.auto_tag_threshold_character =
            normalize_auto_tag_threshold(self.auto_tag_threshold_character);
        self.auto_tag_threshold_copyright =
            normalize_auto_tag_threshold(self.auto_tag_threshold_copyright);
        if !self.save_search_input_history {
            self.search_input_history.clear();
        }
        if FullscreenFitMode::all()
            .iter()
            .all(|mode| !mode.cycle_enabled(&self.fullscreen_fit_cycle_excluded))
        {
            self.set_fullscreen_fit_cycle_enabled(FullscreenFitMode::all()[0], true);
        }
        normalize_image_ext_priority(&mut self.image_ext_priority);
        self.restore_post_filter_variants_after_load();
        self.restore_toolbar_name_filter_after_load();
        self.folder_thumb_sort = self.folder_thumb_sort.sanitized_for_folder_thumb();
        self.text_contrast = self.text_contrast.normalized();
        if self.notification_duration == NotificationDuration::Unknown {
            self.notification_duration = NotificationDuration::Standard;
        }
        self.ui_scale_factor = normalize_ui_scale_factor(self.ui_scale_factor);
        self.thumb_name_font_scale_percent = self.thumb_name_font_scale_percent.clamp(
            THUMB_NAME_FONT_SCALE_PERCENT_MIN,
            THUMB_NAME_FONT_SCALE_PERCENT_MAX,
        );
        self.thumb_name_max_lines = self
            .thumb_name_max_lines
            .clamp(THUMB_NAME_MAX_LINES_MIN, THUMB_NAME_MAX_LINES_MAX);
        self.ui_font.sanitize();
        self.pdf_worker_count = clamp_pdf_worker_count(self.pdf_worker_count) as u32;
        let sns_split_target = crate::sns_split::SnsTarget::from_stable_key(
            self.sns_split_target.as_deref().unwrap_or_default(),
        );
        self.sns_split_target = Some(sns_split_target.stable_key().to_owned());
        self.sns_split_count = self
            .sns_split_count
            .clamp(crate::sns_split::MIN_COUNT, crate::sns_split::MAX_COUNT);
        self.sns_split_seam_permille =
            crate::sns_split::clamped_seam_permille(self.sns_split_seam_permille);
        let sns_split_frame_ratio = crate::sns_split::SnsFrameRatio::from_stable_key(
            self.sns_split_frame_ratio.as_deref().unwrap_or_default(),
        );
        self.sns_split_frame_ratio = Some(sns_split_frame_ratio.stable_key().to_owned());
        self.grid_display_order.normalize();
        // Collection は本棚と同じく全件 ComboBox を常設し、固定分だけをボタン表示する。
        // 旧 compact Dropdown と将来値は読み込めるまま、Buttons 表示へ正規化する。
        if matches!(
            self.toolbar_collections_display,
            ToolbarSectionDisplay::Dropdown | ToolbarSectionDisplay::Unknown
        ) {
            self.toolbar_collections_display = ToolbarSectionDisplay::Buttons;
        }
        self.subfolder_expansion_filter_kinds.retain(|kind| {
            matches!(
                kind,
                FacetItemKind::Folder
                    | FacetItemKind::Image
                    | FacetItemKind::Video
                    | FacetItemKind::Zip
                    | FacetItemKind::Pdf
            )
        });
        self.subfolder_expansion_filter_date_preset = self
            .subfolder_expansion_filter_date_preset
            .map(FacetDatePreset::sanitized);
        // この設定キー自体が未リリースなので、旧版はフィールドごと無視する。
        // FacetFilter のようなダウングレード互換 stash は不要。
        self.subfolder_expansion_filter_size_preset = self
            .subfolder_expansion_filter_size_preset
            .map(FacetSizePreset::sanitized);
        // 環境設定 UI 側のレンジ (1..=30) と整合させる。
        // 下限 0 は navigate_folder_with_skip が first を評価せず Ctrl+↑↓ が
        // 事実上機能しなくなる。上限を超える値は ZIP 中身検査込みの DFS が
        // 長時間走り UI 非応答を招くので、両側クランプする。
        self.folder_skip_limit = self.folder_skip_limit.clamp(1, 30);
        self.erase_inpaint_mono_tolerance = self.erase_inpaint_mono_tolerance.clamp(0, 64);
        if self.video_autoplay_mode == VideoAutoplayMode::OnlyFromGrid {
            self.video_autoplay = false;
            self.video_autoplay_mode = VideoAutoplayMode::Off;
        }
        // 旧 bool `video_loop` ↔ 新 enum `video_loop_mode` の同期。
        // **bool → mode の片方向 migration は `migrate_legacy_video_loop` で load 時 1 回だけ**
        // 行う (sanitize は冪等にする必要があるため — Off にしたとき毎回 Full に戻されると
        // 「ユーザーが意図的に Off にした」と「旧 bool=true のまま新 enum=Off に書き戻し」が
        // 区別できない)。ここでは mode を source of truth として bool を導出する片方向のみ。
        self.video_loop = !matches!(self.video_loop_mode, VideoLoopMode::Off);
        self.video_volume = clamp_video_volume(self.video_volume);
        self.video_seek_thumbnail_tolerance_secs =
            if self.video_seek_thumbnail_tolerance_secs.is_finite() {
                self.video_seek_thumbnail_tolerance_secs.clamp(
                    VIDEO_SEEK_THUMBNAIL_TOLERANCE_MIN_SECS,
                    VIDEO_SEEK_THUMBNAIL_TOLERANCE_MAX_SECS,
                )
            } else {
                VIDEO_SEEK_THUMBNAIL_TOLERANCE_DEFAULT_SECS
            };
        self.video_seek_strip_min_interval_secs =
            if self.video_seek_strip_min_interval_secs.is_finite() {
                self.video_seek_strip_min_interval_secs.clamp(
                    VIDEO_SEEK_STRIP_MIN_INTERVAL_MIN_SECS,
                    VIDEO_SEEK_STRIP_MIN_INTERVAL_MAX_SECS,
                )
            } else {
                VIDEO_SEEK_STRIP_MIN_INTERVAL_DEFAULT_SECS
            };
        self.video_seek_strip_waveform_span_secs =
            if self.video_seek_strip_waveform_span_secs.is_finite() {
                self.video_seek_strip_waveform_span_secs.clamp(
                    VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MIN_SECS,
                    VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MAX_SECS,
                )
            } else {
                VIDEO_SEEK_STRIP_WAVEFORM_SPAN_DEFAULT_SECS
            };
        // 永続化は互換性のため 2 bool だが、実行時に無効な
        // 「バー非固定 + ストリップ固定」を持ち回らない。
        self.set_still_bottom_lock(self.still_bottom_lock());
        self.set_video_bottom_lock(self.video_bottom_lock());
        self.video_seek_strip_last_choice = self
            .video_seek_strip_state
            .last_choice(self.video_seek_strip_last_choice);
        // 巡回対象を全部外した設定は `Shift+S` を無反応にする。読み込み時に既定へ戻す。
        self.video_seek_strip_cycle = self.video_seek_strip_cycle.normalized();
        // 0 は SegmentRing が表現できず、極端な直接編集値はメモリを際限なく予約し得る。
        // 2 秒 x 300 本 (= 10 分) を設定値として許す上限にする。
        self.remote_video_segment_window = self.remote_video_segment_window.clamp(1, 300);
        self.video_playback_speed =
            crate::video::clock::clamp_playback_speed(self.video_playback_speed);
        self.video_speed_cycle = sanitized_video_speed_cycle(&self.video_speed_cycle);
        self.video_adjustments.sanitize();
        self.video_preset_slots.sanitize();
        let builtin_entries = crate::creative_lut::builtin_creative_lut_entries();
        let reserved_ids: std::collections::HashSet<_> =
            builtin_entries.iter().map(|entry| entry.id).collect();
        let mut lut_ids = reserved_ids.clone();
        let mut user_entries = Vec::new();
        for mut entry in self.creative_luts.drain(..) {
            if entry.is_builtin() {
                continue;
            }
            entry.repair_legacy_generated_name();
            entry.name = entry.name.trim().to_owned();
            if entry.name.is_empty() {
                entry.name = entry
                    .path
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .unwrap_or("LUT")
                    .to_owned();
            }
            if entry.path.as_os_str().is_empty() {
                continue;
            }
            if reserved_ids.contains(&entry.id) {
                entry.id = uuid::Uuid::new_v4();
            }
            if lut_ids.insert(entry.id) {
                user_entries.push(entry);
            }
        }
        self.creative_luts = builtin_entries;
        self.creative_luts.extend(user_entries);
        let registered_lut_ids: std::collections::HashSet<_> =
            self.creative_luts.iter().map(|entry| entry.id).collect();
        if self
            .video_adjustments
            .creative_lut
            .id
            .is_some_and(|id| !registered_lut_ids.contains(&id))
        {
            self.video_adjustments.creative_lut.id = None;
        }
        self.ring_shortcuts.sanitize();
        self.flipbook_fps = crate::flipbook::model::normalize_flipbook_fps(self.flipbook_fps);
        self.slideshow_interval_secs = if self.slideshow_interval_secs.is_finite() {
            self.slideshow_interval_secs.clamp(0.5, 30.0)
        } else {
            default_slideshow_interval()
        };
        self.slideshow_continuous_wait_secs = if self.slideshow_continuous_wait_secs.is_finite() {
            self.slideshow_continuous_wait_secs.clamp(0.1, 30.0)
        } else {
            default_slideshow_continuous_wait_secs()
        };
        self.slideshow_continuous_scroll_secs = if self.slideshow_continuous_scroll_secs.is_finite()
        {
            self.slideshow_continuous_scroll_secs.clamp(0.0, 5.0)
        } else {
            default_slideshow_continuous_scroll_secs()
        };
        self.slideshow_continuous_scroll_percent =
            self.slideshow_continuous_scroll_percent.clamp(1, 100);
        self.fullscreen_up_down_key_action = self.fullscreen_up_down_key_action.normalized();
        self.fullscreen_wheel_action = self.fullscreen_wheel_action.normalized();
        self.fullscreen_wheel_zoom_step = self.fullscreen_wheel_zoom_step.normalized();
        self.fullscreen_n_scroll_order = self.fullscreen_n_scroll_order.normalized();
        self.fullscreen_n_scroll_step_percent =
            self.fullscreen_n_scroll_step_percent.clamp(10, 100);
        self.fullscreen_n_scroll_wrap_step_percent = self
            .fullscreen_n_scroll_wrap_step_percent
            .map(|percent| percent.clamp(10, 100));
        self.fullscreen_specified_scale.sanitize();
        self.fullscreen_specified_scale_max_tenths =
            self.fullscreen_specified_scale_max_tenths.clamp(
                FULLSCREEN_SPECIFIED_SCALE_MAX_MIN_TENTHS,
                FULLSCREEN_SPECIFIED_SCALE_MAX_MAX_TENTHS,
            );
        self.spread_page_gap_px = self.spread_page_gap_px.min(200);
        self.page_turn_animation_duration_ms = self.page_turn_animation_duration_ms.clamp(100, 600);
        self.continuous_reading_gap_px = self.continuous_reading_gap_px.min(200);
        self.fullscreen_fixed_bar_gap_px = self
            .fullscreen_fixed_bar_gap_px
            .min(FULLSCREEN_FIXED_BAR_GAP_MAX_PX);
        self.continuous_reading_wheel_scroll_percent =
            self.continuous_reading_wheel_scroll_percent.clamp(1, 100);
        self.continuous_reading_key_scroll_percent =
            self.continuous_reading_key_scroll_percent.clamp(1, 100);
        self.continuous_reading_gamepad_scroll_percent_per_sec = self
            .continuous_reading_gamepad_scroll_percent_per_sec
            .clamp(10, 300);
        self.downscale_smoothing_percent =
            sanitize_downscale_smoothing_percent(self.downscale_smoothing_percent);
        self.cvd_sim_severity_percent =
            crate::cvd_sim::sanitize_severity_percent(self.cvd_sim_severity_percent);
        self.video_downscale_smoothing_percent =
            sanitize_downscale_smoothing_percent(self.video_downscale_smoothing_percent);
        self.fullscreen_jump_percent = self
            .fullscreen_jump_percent
            .clamp(FULLSCREEN_JUMP_PERCENT_MIN, FULLSCREEN_JUMP_PERCENT_MAX);
        self.fullscreen_fixed_jump_count = self
            .fullscreen_fixed_jump_count
            .clamp(FULLSCREEN_FIXED_JUMP_MIN, FULLSCREEN_FIXED_JUMP_MAX);
        self.reading_history_limit = self
            .reading_history_limit
            .clamp(1, crate::reading_history_db::READING_HISTORY_LIMIT_MAX);
        self.fullscreen_cursor_hide_delay_secs =
            clamp_fullscreen_cursor_hide_delay_secs(self.fullscreen_cursor_hide_delay_secs);
        self.fullscreen_navigator_corner = self.fullscreen_navigator_corner.normalized();
        self.panorama_projection = self.panorama_projection.normalized();
        self.depth_parallax.normalize();
        self.fullscreen_navigator_size = if self.fullscreen_navigator_size.is_finite() {
            self.fullscreen_navigator_size
                .clamp(FULLSCREEN_NAVIGATOR_SIZE_MIN, FULLSCREEN_NAVIGATOR_SIZE_MAX)
        } else {
            FULLSCREEN_NAVIGATOR_SIZE_DEFAULT
        };
        self.clipboard_capture_min_short_side_px = self
            .clipboard_capture_min_short_side_px
            .min(CLIPBOARD_CAPTURE_MIN_SHORT_SIDE_MAX_PX);
        self.retained_final_ai_cache_max_entries = self.retained_final_ai_cache_max_entries.clamp(
            RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_MIN,
            RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_MAX,
        );
        self.retained_final_ai_cache_max_mib = self.retained_final_ai_cache_max_mib.clamp(
            RETAINED_FINAL_AI_CACHE_MAX_MIB_MIN,
            RETAINED_FINAL_AI_CACHE_MAX_MIB_MAX,
        );
        if self.margin_fit_enabled && matches!(self.fullscreen_fit_mode, FullscreenFitMode::Page) {
            self.fullscreen_fit_mode = FullscreenFitMode::MarginFit;
        }
        self.margin_fit_enabled = matches!(self.fullscreen_fit_mode, FullscreenFitMode::MarginFit);

        // v0.8 マイグレーション: お気に入りの UUID が nil なら発行する。
        // 旧形式 / id フィールド欠落時は deserialize で Uuid::nil() が入っているので、
        // ここで検出して新規 UUID を割り当てる。設定は次回 save で JSON に書き戻される。
        //
        // 安全性の観点: nil UUID 同士が複数あっても個別に別の UUID が割り振られる
        // (タイミングが同時でも Uuid::new_v4 は衝突しない)。
        for fav in self.favorites.iter_mut() {
            if fav.id.is_nil() {
                fav.id = Uuid::new_v4();
            }
        }
        let mut definition_ids = std::collections::HashSet::new();
        for (index, definition) in self.smart_folders.iter_mut().enumerate() {
            if definition.id.is_nil() || !definition_ids.insert(definition.id) {
                definition.id = Uuid::new_v4();
                definition_ids.insert(definition.id);
            }
            definition.name = definition.name.trim().to_string();
            if definition.name.is_empty() {
                definition.name = format!("スマートフォルダ {}", index + 1);
            }

            let mut rule_ids = std::collections::HashSet::new();
            definition.rules.retain_mut(|rule| {
                if rule.source.as_os_str().is_empty() {
                    return false;
                }
                let path_key = crate::path_key::normalize_keep_drive(&rule.source);
                if path_key.is_empty() {
                    return false;
                }
                if rule.id.is_nil() || !rule_ids.insert(rule.id) {
                    rule.id = Uuid::new_v4();
                    rule_ids.insert(rule.id);
                }
                rule.filter.kinds.remove(&FacetItemKind::Unknown);
                rule.filter.name_contains = rule.filter.name_contains.trim().to_string();
                rule.filter.extensions = rule
                    .filter
                    .extensions
                    .iter()
                    .filter_map(|extension| {
                        let normalized = extension
                            .trim()
                            .trim_start_matches('.')
                            .to_ascii_lowercase();
                        (!normalized.is_empty()).then_some(normalized)
                    })
                    .collect();
                rule.filter.tags = rule
                    .filter
                    .tags
                    .iter()
                    .map(|tag| crate::tags_db::normalize_tag_key(tag))
                    .filter(|tag| !tag.is_empty())
                    .collect();
                if !rule.filter.ratings.iter().any(|enabled| *enabled) {
                    rule.filter.ratings = default_smart_folder_ratings();
                }
                if rule.filter.edits.remove(&FacetEditFlag::AiAdjustment) {
                    rule.filter.edits.insert(FacetEditFlag::Adjustment);
                }
                rule.filter.restore_extended_size_after_load();
                rule.filter.restore_bookmark_states_after_load();
                rule.filter.date_preset = rule.filter.date_preset.map(FacetDatePreset::sanitized);
                rule.filter.size_preset = rule.filter.size_preset.map(FacetSizePreset::sanitized);
                true
            });
        }
        self.restore_details_page_count_after_load();
        self.restore_details_place_after_load();
        sanitize_details_column_order(&mut self.details_column_order);
        sanitize_details_column_widths(&mut self.details_column_widths);
        sanitize_optional_details_column_width(&mut self.details_rated_at_width);
        sanitize_optional_details_column_width(&mut self.details_applied_at_width);
        sanitize_details_column_order(&mut self.details_selection_bar_column_order);
        sanitize_details_column_widths(&mut self.details_selection_bar_column_widths);
        sanitize_optional_details_column_width(&mut self.details_selection_bar_rated_at_width);
        sanitize_optional_details_column_width(&mut self.details_selection_bar_applied_at_width);
        self.toolbar_facet_filter_items =
            ToolbarFacetFilterItem::visible_order(&self.toolbar_facet_filter_items);
        self.facet_name_filter_width = self.facet_name_filter_width.normalized();
        self.grid_click_selection_mode = self.grid_click_selection_mode.normalized();
        self.video_thumbnail_indicator = self.video_thumbnail_indicator.normalized();
        self.audio_thumbnail_indicator = self.audio_thumbnail_indicator.normalized();
        // grid_open_selected_item_on_click / grid_background_double_click_parent /
        // grid_cursor_wrap は bool のため不正値を持たない。
        // 旧設定の欠落は serde default で false に補い、sanitize では読み込んだ ON/OFF を
        // そのまま維持する。
        self.selection_info_display_mode = self.selection_info_display_mode.normalized();
        self.details_selection_bar_mode = self.details_selection_bar_mode.normalized();
        self.fullscreen_side_panel_mode = self.fullscreen_side_panel_mode.normalized();
        self.top_bar_name_display = self.top_bar_name_display.normalized();
        // 手編集や移行で非有限 / 範囲外の名前列幅が混入しても安全にする
        // (列幅と同じ 40.0..=800.0 へ clamp。実行時もレイアウト側で clamp するが二重に守る)。
        if !self.details_name_width.is_finite() {
            self.details_name_width = default_details_name_width();
        } else {
            self.details_name_width = self.details_name_width.clamp(40.0, 800.0);
        }
        if !self.details_selection_bar_name_width.is_finite() {
            self.details_selection_bar_name_width = default_details_name_width();
        } else {
            self.details_selection_bar_name_width =
                self.details_selection_bar_name_width.clamp(40.0, 800.0);
        }
        self.normalize_tag_settings();
        self.normalize_facet_tag_filter();
        if self.facet_filter.edits.remove(&FacetEditFlag::AiAdjustment) {
            self.facet_filter.edits.insert(FacetEditFlag::Adjustment);
        }
        self.facet_filter.restore_extended_date_after_load();
        self.facet_filter.restore_extended_size_after_load();
        self.facet_filter.restore_bookmark_states_after_load();
        self.facet_filter.date_preset = self
            .facet_filter
            .date_preset
            .map(FacetDatePreset::sanitized);
        self.facet_filter.size_preset = self
            .facet_filter
            .size_preset
            .map(FacetSizePreset::sanitized);
        self.facet_filter.duration_preset = self
            .facet_filter
            .duration_preset
            .map(FacetDurationPreset::sanitized);
        self.facet_filter.page_count_preset = self
            .facet_filter
            .page_count_preset
            .map(FacetPageCountPreset::sanitized);
        // 保存時に退避した種類フィルタの Audio を kinds へ戻す (v2.2.0 ダウングレード互換、
        // `FacetFilter::kind_audio_stash` のコメント参照)。
        self.facet_filter.restore_kind_audio_after_load();
    }

    fn normalize_tag_settings(&mut self) {
        let mut cleaned: Vec<TagDef> = Vec::new();
        let mut by_key: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for mut tag in self.tags.drain(..) {
            if tag.id.is_nil() {
                tag.id = Uuid::new_v4();
            }
            tag.name = crate::tags_db::normalize_tag_display_name(&tag.name);
            if tag.tag_key.trim().is_empty() {
                tag.tag_key = crate::tags_db::normalize_tag_key(&tag.name);
            } else {
                tag.tag_key = crate::tags_db::normalize_tag_key(&tag.tag_key);
            }
            if tag.name.is_empty() {
                tag.name = tag.tag_key.clone();
            }
            if tag.tag_key.is_empty()
                || tag.name.chars().count() > 64
                || crate::tags_db::tag_display_name_has_whitespace(&tag.name)
            {
                continue;
            }
            if let Some(&idx) = by_key.get(&tag.tag_key) {
                cleaned[idx].show_shortcut |= tag.show_shortcut;
            } else {
                by_key.insert(tag.tag_key.clone(), cleaned.len());
                cleaned.push(tag);
            }
        }
        self.tags = cleaned;
    }

    fn normalize_facet_tag_filter(&mut self) {
        if self.facet_filter.tags.is_empty() {
            return;
        }
        self.facet_filter.tags = self
            .facet_filter
            .tags
            .iter()
            .map(|tag| crate::tags_db::normalize_tag_key(tag))
            .filter(|tag| !tag.is_empty())
            .collect();
    }

    /// 環境設定ダイアログが**編集しない**フィールドを `src` から取り込む (move)。
    ///
    /// 環境設定ダイアログの「OK」押下は内部的に `*self.settings = state.settings;` で
    /// 全体差し替えするが、state.settings は開いた時点のスナップショットなので、
    /// 開いている間に他ダイアログ (お気に入り編集 / タグ編集 / 補正プリセット等) や
    /// runtime (ツールバー選択 / ウィンドウ移動) で変化した値は消えてしまう。
    ///
    /// このメソッドは「環境設定 UI が触らないフィールド」を列挙し、差し替え直前に
    /// 最新値を state へ移すために使う。**新規に「環境設定 UI から触らないフィールド」を
    /// Settings に追加した場合は、ここにも追記が必要**。逆に「環境設定 UI から触る
    /// フィールド」が増えても、このメソッドには触らなくて良い。
    ///
    /// `src` 側は Vec / String など大きいフィールドは `std::mem::take` で奪うので、
    /// 呼出後は空の既定値になる (呼出元はすぐ `*self = state.settings` で捨てる想定)。
    pub fn overwrite_non_preferences_from(&mut self, src: &mut Settings) {
        self.ref_board_hotkey_hint_shown = src.ref_board_hotkey_hint_shown;
        self.export_batch_presets = std::mem::take(&mut src.export_batch_presets);
        self.combine_presets = std::mem::take(&mut src.combine_presets);
        self.combine_options = src.combine_options.take();
        // 通知を閉じる前の環境設定 draft で既読を巻き戻さない。
        self.whats_new_acknowledged_version
            .clone_from(&src.whats_new_acknowledged_version);
        // ── グリッド / ツールバー runtime 状態 ──
        self.grid_cols = src.grid_cols;
        self.grid_view_mode = src.grid_view_mode;
        self.details_sort_key = src.details_sort_key;
        self.details_sort_ascending = src.details_sort_ascending;
        self.details_size_display_mode = src.details_size_display_mode;
        self.details_timestamp_show_seconds = src.details_timestamp_show_seconds;
        self.details_row_style = src.details_row_style;
        self.details_column_order = src.details_column_order.clone();
        self.details_column_widths = src.details_column_widths.clone();
        self.details_rated_at_width = src.details_rated_at_width;
        self.details_applied_at_width = src.details_applied_at_width;
        self.details_name_width_auto = src.details_name_width_auto;
        self.details_name_width = src.details_name_width;
        self.details_show_preview = src.details_show_preview;
        self.details_show_rating = src.details_show_rating;
        self.details_show_rated_at = src.details_show_rated_at;
        self.details_show_applied_at = src.details_show_applied_at;
        self.details_show_tags = src.details_show_tags;
        self.details_show_kind = src.details_show_kind;
        self.details_show_page_count = src.details_show_page_count;
        self.details_show_place = src.details_show_place;
        self.details_show_size = src.details_show_size;
        self.details_show_modified = src.details_show_modified;
        self.details_show_created = src.details_show_created;
        self.details_show_state = src.details_show_state;
        self.details_show_image_dimensions = src.details_show_image_dimensions;
        self.details_show_video_duration = src.details_show_video_duration;
        self.details_show_video_dimensions = src.details_show_video_dimensions;
        self.details_show_video_codec = src.details_show_video_codec;
        self.details_selection_bar_column_order = src.details_selection_bar_column_order.clone();
        self.details_selection_bar_column_widths = src.details_selection_bar_column_widths.clone();
        self.details_selection_bar_rated_at_width = src.details_selection_bar_rated_at_width;
        self.details_selection_bar_applied_at_width = src.details_selection_bar_applied_at_width;
        self.details_selection_bar_name_width_auto = src.details_selection_bar_name_width_auto;
        self.details_selection_bar_name_width = src.details_selection_bar_name_width;
        self.details_selection_bar_show_preview = src.details_selection_bar_show_preview;
        self.details_selection_bar_show_rating = src.details_selection_bar_show_rating;
        self.details_selection_bar_show_rated_at = src.details_selection_bar_show_rated_at;
        self.details_selection_bar_show_applied_at = src.details_selection_bar_show_applied_at;
        self.details_selection_bar_show_tags = src.details_selection_bar_show_tags;
        self.details_selection_bar_show_kind = src.details_selection_bar_show_kind;
        self.details_selection_bar_show_page_count = src.details_selection_bar_show_page_count;
        self.details_selection_bar_show_place = src.details_selection_bar_show_place;
        self.details_selection_bar_show_size = src.details_selection_bar_show_size;
        self.details_selection_bar_show_modified = src.details_selection_bar_show_modified;
        self.details_selection_bar_show_created = src.details_selection_bar_show_created;
        self.details_selection_bar_show_state = src.details_selection_bar_show_state;
        self.details_selection_bar_show_image_dimensions =
            src.details_selection_bar_show_image_dimensions;
        self.details_selection_bar_show_video_duration =
            src.details_selection_bar_show_video_duration;
        self.details_selection_bar_show_video_dimensions =
            src.details_selection_bar_show_video_dimensions;
        self.details_selection_bar_show_video_codec = src.details_selection_bar_show_video_codec;
        self.facet_filter = src.facet_filter.clone();
        self.thumb_aspect = src.thumb_aspect;
        self.thumb_aspect_auto = src.thumb_aspect_auto;
        self.sort_order = src.sort_order;
        self.rating_view_sort = src.rating_view_sort;
        self.tag_view_sort = src.tag_view_sort;
        self.facet_tag_sort = src.facet_tag_sort;
        self.subfolder_expansion_order = src.subfolder_expansion_order;
        self.subfolder_expansion_max_depth = src.subfolder_expansion_max_depth;
        self.subfolder_expansion_filter_kinds = src.subfolder_expansion_filter_kinds.clone();
        self.subfolder_expansion_filter_date_preset = src.subfolder_expansion_filter_date_preset;
        self.subfolder_expansion_filter_size_preset = src.subfolder_expansion_filter_size_preset;
        self.rating_filter = src.rating_filter;
        self.content_category_filter = src.content_category_filter;
        self.folder_tree_pane_visible = src.folder_tree_pane_visible;
        self.folder_tree_sort_order = src.folder_tree_sort_order;
        self.folder_tree_pane_width_ratio = src.folder_tree_pane_width_ratio;
        // UI 表示倍率は設定メニューから即時変更するため、環境設定ダイアログを開いたまま
        // 変更しても OK 押下時の古い snapshot で巻き戻さない。
        self.ui_scale_factor = src.ui_scale_factor;
        // Music HUD edits must survive an older preferences snapshot.
        self.music_note_color_scheme = src.music_note_color_scheme;
        // ── ツールバー カスタマイズ (v2.0.0: 環境設定ではなくツールバー右クリックで編集) ──
        // 表示/非表示・並び順・行頭・表示形式・出す項目は、環境設定ダイアログを開いている
        // 間にも右クリックメニューから変更できる。OK 押下時に旧 snapshot で巻き戻らないよう、
        // 全て live (= App 側) の値を引き継ぐ。
        self.show_toolbar_cols = src.show_toolbar_cols;
        self.show_toolbar_aspect = src.show_toolbar_aspect;
        self.show_toolbar_sort = src.show_toolbar_sort;
        self.show_facet_sort = src.show_facet_sort;
        self.show_grid_edge_buttons = src.show_grid_edge_buttons;
        self.show_toolbar_drives = src.show_toolbar_drives;
        self.show_toolbar_favorites = src.show_toolbar_favorites;
        self.show_toolbar_smart_folders = src.show_toolbar_smart_folders;
        self.show_toolbar_tags = src.show_toolbar_tags;
        self.show_toolbar_folder_tree_button = src.show_toolbar_folder_tree_button;
        self.show_toolbar_effetune = src.show_toolbar_effetune;
        self.show_toolbar_bookshelf = src.show_toolbar_bookshelf;
        self.show_toolbar_collections = src.show_toolbar_collections;
        self.show_toolbar_rating = src.show_toolbar_rating;
        self.show_toolbar_facet_filter = src.show_toolbar_facet_filter;
        self.toolbar_cols_display = src.toolbar_cols_display;
        self.toolbar_aspect_display = src.toolbar_aspect_display;
        self.toolbar_sort_display = src.toolbar_sort_display;
        self.toolbar_favorites_display = src.toolbar_favorites_display;
        self.toolbar_smart_folders_display = src.toolbar_smart_folders_display;
        self.toolbar_tags_display = src.toolbar_tags_display;
        self.toolbar_bookshelf_display = src.toolbar_bookshelf_display;
        self.toolbar_collections_display = src.toolbar_collections_display;
        self.toolbar_collection_target_id = src.toolbar_collection_target_id;
        self.pinned_collections = std::mem::take(&mut src.pinned_collections);
        self.toolbar_favorites_collapsed = src.toolbar_favorites_collapsed;
        self.toolbar_smart_folders_collapsed = src.toolbar_smart_folders_collapsed;
        self.toolbar_tags_collapsed = src.toolbar_tags_collapsed;
        self.toolbar_bookshelf_collapsed = src.toolbar_bookshelf_collapsed;
        self.toolbar_collections_collapsed = src.toolbar_collections_collapsed;
        self.toolbar_cols_items = std::mem::take(&mut src.toolbar_cols_items);
        self.toolbar_cols_20_options_migrated = src.toolbar_cols_20_options_migrated;
        self.toolbar_cols_details_visible = src.toolbar_cols_details_visible;
        self.toolbar_aspect_items = std::mem::take(&mut src.toolbar_aspect_items);
        self.toolbar_aspect_auto_visible = src.toolbar_aspect_auto_visible;
        self.toolbar_sort_items = std::mem::take(&mut src.toolbar_sort_items);
        self.toolbar_sort_size_options_migrated = src.toolbar_sort_size_options_migrated;
        self.toolbar_sort_name_numeric_desc_options_migrated =
            src.toolbar_sort_name_numeric_desc_options_migrated;
        self.toolbar_sort_rating_options_migrated = src.toolbar_sort_rating_options_migrated;
        self.toolbar_sort_duration_options_migrated = src.toolbar_sort_duration_options_migrated;
        self.toolbar_sort_page_count_options_migrated =
            src.toolbar_sort_page_count_options_migrated;
        self.toolbar_facet_duration_options_migrated = src.toolbar_facet_duration_options_migrated;
        self.toolbar_facet_page_count_options_migrated =
            src.toolbar_facet_page_count_options_migrated;
        self.toolbar_facet_filter_items = std::mem::take(&mut src.toolbar_facet_filter_items);
        self.toolbar_facet_name_filter_index_stash =
            src.toolbar_facet_name_filter_index_stash.take();
        self.facet_name_filter_width = src.facet_name_filter_width;
        self.toolbar_section_order = std::mem::take(&mut src.toolbar_section_order);
        self.toolbar_section_new_row = std::mem::take(&mut src.toolbar_section_new_row);
        self.toolbar_folder_section_migrated = src.toolbar_folder_section_migrated;
        self.toolbar_section_drag_enabled = src.toolbar_section_drag_enabled;
        // ── 操作カスタマイズ (設定メニューの専用ダイアログで編集) ──
        // 環境設定を開いたままキー / 右ドラッグ / リング / ジェスチャ設定を変更して OK した場合、
        // 環境設定側の古い snapshot で巻き戻らないよう live 値を引き継ぐ。
        // 共通編集の値は prepare_preferences_edited_settings_for_commit で三者解決する。
        crate::operation_customize_share::OperationCustomizeBundle::from_settings(src)
            .with_preferences_owned_settings(self)
            .apply_to(self);
        // SNS 分割パネルでライブ更新する直前値。環境設定側の古い snapshot で
        // 投稿先・枚数・継ぎ目・枠比率を巻き戻さない。
        self.sns_split_target = src.sns_split_target.take();
        self.sns_split_count = src.sns_split_count;
        self.sns_split_seam_permille = src.sns_split_seam_permille;
        self.sns_split_frame_ratio = src.sns_split_frame_ratio.take();
        // 3D 写真パネルのライブ調整を古い環境設定 draft で巻き戻さない。
        self.depth_parallax.clone_from(&src.depth_parallax);
        // フォルダバー (アドレス行) の表示設定も v2.0.0 で右クリックメニューへ移したため、
        // 環境設定を開いている間の変更が OK で巻き戻らないよう live 値を引き継ぐ (Codex P2)。
        self.show_toolbar_folder = src.show_toolbar_folder;
        self.show_toolbar_search_container = src.show_toolbar_search_container;
        self.show_toolbar_search_local = src.show_toolbar_search_local;
        self.show_toolbar_search_metadata = src.show_toolbar_search_metadata;
        self.show_toolbar_search_everything = src.show_toolbar_search_everything;
        self.show_address_bar_history_nav = src.show_address_bar_history_nav;
        self.show_address_bar_quick_folders = src.show_address_bar_quick_folders;
        self.show_toolbar_parent_button = src.show_toolbar_parent_button;
        self.show_toolbar_physical_parent_button = src.show_toolbar_physical_parent_button;
        self.show_toolbar_prev_folder = src.show_toolbar_prev_folder;
        self.show_toolbar_next_folder = src.show_toolbar_next_folder;
        self.show_address_bar_favorite_button = src.show_address_bar_favorite_button;
        self.show_address_bar_history_menu = src.show_address_bar_history_menu;
        self.show_address_bar_folder_pin = src.show_address_bar_folder_pin;
        self.show_address_bar_stack_toggle = src.show_address_bar_stack_toggle;
        self.show_address_bar_omitted_entries = src.show_address_bar_omitted_entries;
        self.show_location_drive_list = src.show_location_drive_list;
        self.show_location_reading_history = src.show_location_reading_history;
        self.show_location_rating = src.show_location_rating;
        self.show_location_bookshelf = src.show_location_bookshelf;
        // 整理先の表示切替は環境設定でも編集するため draft 値を維持する。
        self.show_location_desktop = src.show_location_desktop;
        self.show_location_pictures = src.show_location_pictures;
        self.show_location_downloads = src.show_location_downloads;
        self.show_location_videos = src.show_location_videos;
        self.show_location_music = src.show_location_music;
        self.show_location_drive_roots = src.show_location_drive_roots;
        // ── サムネイル画質 (A/B 比較ダイアログで編集) ──
        self.thumb_px = src.thumb_px;
        // テキスト編集中プレビュー解像度 (環境設定外の Ctrl+T 左パネルで編集)。環境設定 OK の
        // 全体差し替えで巻き戻らないよう live 値を引き継ぐ (Codex P3)。
        self.text_preview_scale = src.text_preview_scale;
        self.text_smart_snap_enabled = src.text_smart_snap_enabled;
        self.thumb_quality = src.thumb_quality;
        // ── 縮小時のなめらかさ (画像補正→フィルタでライブ編集) ──
        self.downscale_smoothing_percent = src.downscale_smoothing_percent;
        self.cvd_sim_kind = src.cvd_sim_kind;
        self.cvd_sim_severity_percent = src.cvd_sim_severity_percent;
        // ── 動画プレビュー補正 (native 動画左パネルでライブ編集) ──
        self.video_adjustments = src.video_adjustments.clone();
        self.video_scale_filter = src.video_scale_filter;
        self.video_downscale_smoothing_percent = src.video_downscale_smoothing_percent;
        self.video_anime4k_budget = src.video_anime4k_budget;
        self.video_anime4k_measurement = src.video_anime4k_measurement.clone();
        self.video_preset_slots = src.video_preset_slots.clone();
        // ── キャッシュ系 (環境設定に出ていない項目) ──
        self.cache_videos_always = src.cache_videos_always;
        self.batch_cache_zip_contents = src.batch_cache_zip_contents;
        self.batch_cache_pdf_contents = src.batch_cache_pdf_contents;
        // ── ウィンドウ / ナビゲーション状態 ──
        self.last_folder = src.last_folder.take();
        self.startup_list_restore = src.startup_list_restore.take();
        // カーソル名は `last_folder` と対の実行時状態。環境設定 OK の全体差し替えで
        // 片方だけ live 値、片方だけダイアログ側の値になると対応が崩れる。
        self.last_cursor_name = src.last_cursor_name.take();
        self.last_cursor_rows_above = src.last_cursor_rows_above;
        self.recent_folders = std::mem::take(&mut src.recent_folders);
        self.quick_folder_recent_folders = std::mem::take(&mut src.quick_folder_recent_folders);
        self.search_input_history = std::mem::take(&mut src.search_input_history);
        self.quick_folder_slots = std::mem::take(&mut src.quick_folder_slots);
        self.active_quick_folder_slot = src.active_quick_folder_slot;
        self.quick_folder_drive_current_dirs =
            std::mem::take(&mut src.quick_folder_drive_current_dirs);
        self.window_pos = src.window_pos;
        self.window_size = src.window_size;
        // 最大化 flag は環境設定に出さない実行時状態。`startup_window_state` の方は
        // 利用者が編集する設定なので、ここで live 値へ巻き戻してはいけない。
        self.window_maximized = src.window_maximized;
        self.always_on_top = src.always_on_top;
        self.detached_viewer_enabled = src.detached_viewer_enabled;
        self.detached_viewer_window_placement = src.detached_viewer_window_placement;
        self.detached_viewer_window_physical_placement =
            src.detached_viewer_window_physical_placement;
        // お気に入り表示 overlay は runtime 状態。環境設定を開いている間に viewer context
        // が切り替わっても、古い snapshot の overlay へ巻き戻さない。
        self.favorite_view_overlay = src.favorite_view_overlay.clone();
        // ── お気に入り / スマートフォルダ / タグ (専用ダイアログで編集) ──
        self.favorites = std::mem::take(&mut src.favorites);
        self.smart_folders = std::mem::take(&mut src.smart_folders);
        self.tags = std::mem::take(&mut src.tags);
        // ── 検索インデックス関連 ──
        self.search_index_checks = std::mem::take(&mut src.search_index_checks);
        // ── 製本 runtime 選択 ──
        self.active_book_name = std::mem::take(&mut src.active_book_name);
        self.pinned_books = std::mem::take(&mut src.pinned_books);
        // ── 「アプリケーションで開く」履歴 ──
        self.recent_open_with_apps = std::mem::take(&mut src.recent_open_with_apps);
        self.custom_open_with_apps = std::mem::take(&mut src.custom_open_with_apps);
        // `external_tools` は環境設定ページが正本なので、編集中の値を維持する。
        // ── AI アップスケール runtime 選択 ──
        self.ai_upscale_enabled = src.ai_upscale_enabled;
        self.ai_upscale_model_override = src.ai_upscale_model_override.take();
        // ── 補正プリセット (フルスクリーン `P` / スロットダイアログで編集) ──
        self.global_preset = std::mem::take(&mut src.global_preset);
        self.preset_slots = std::mem::take(&mut src.preset_slots);
        self.colorize_preset_slots = std::mem::take(&mut src.colorize_preset_slots);
        // ── VST3 プラグイン (環境設定→VST3 プラグインページで編集) ──
        // ⚠️ `vst3_plugins` の **構造 (= path / 順序)** は preferences が source of truth
        // (= 旧設計では管理ウィンドウで編集していたが、現設計では preferences で編集する)。
        // 全置換すると preferences で追加したプラグインが OK 押下時に消えるバグが
        // あった (= 2026-04 報告)。
        //
        // ただし **runtime 変動フィールド** (= `bypass` / `user_hidden`) は再生中パネル
        // (vst3_manager.rs) で変わるため、preferences を開いている間にも値が更新される。
        // これらは self (= App) 側が最新値を持っているので、path 一致で entry を引いて
        // self → state へ移送する。これで preferences OK で巻き戻る不具合を回避する
        // (Codex P3 2026-05-01)。
        // legacy migration field (deprecated path/state) のみ App 側を残す。
        self.effetune_gui_pos = src.effetune_gui_pos;
        self.effetune_gui_size = src.effetune_gui_size;
        for entry in self.vst3_plugins.iter_mut() {
            if let Some(latest) = src.vst3_plugins.iter().find(|e| e.path == entry.path) {
                entry.bypass = latest.bypass;
                entry.user_hidden = latest.user_hidden;
                // gui_pos / gui_size / state は runtime 側で更新される field なので、
                // preferences ダイアログを開いている間に変わった最新値を採用する。
                if latest.gui_pos.is_some() {
                    entry.gui_pos = latest.gui_pos;
                }
                if latest.gui_size.is_some() {
                    entry.gui_size = latest.gui_size;
                }
                if latest.state.is_some() {
                    entry.state = latest.state.clone();
                }
            }
        }
        self.vst3_plugin_path = src.vst3_plugin_path.take();
        self.vst3_plugin_state = src.vst3_plugin_state.take();
        // `vst3_gui_visible` は VST ボタン runtime トグルで変わるので App 側を保つ。
        // `vst3_video_compact` / `vst3_panel_pos` も同様 (= プレイバックパネルで切替)。
        self.vst3_gui_visible = src.vst3_gui_visible;
        self.vst3_video_compact = src.vst3_video_compact;
        self.vst3_panel_pos = src.vst3_panel_pos;
        self.vst3_chain_slots = std::mem::take(&mut src.vst3_chain_slots);
    }

    /// 設定を永続化する (Phase 3: SQLite ベース、user save 用)。
    ///
    /// プロセス内最初の user save で 1 回だけ `settings.db.bak1..bak10` を世代ローテし
    /// (`BACKUP_DONE_THIS_SESSION`)、それ以降は in-place で `save_full` のみ実行する。
    /// `MAIN_UNREADABLE_THIS_SESSION` または `settings_db::save_suppressed()` が立って
    /// いれば一切書き込まない。
    ///
    /// Phase 6 (2026-05-14) で `MIV_SETTINGS_SAVE_TRACE` の Phase 0 計装は削除済み。
    /// Phase 0 の実測結果から hot-path upsert API (e.g. `upsert_video_resume_position`) が
    /// 必要かどうかは future Phase 7 で検討する。
    pub fn save(&self) {
        self.save_internal(/* allow_rotation = */ true);
    }

    /// 永続化成否を呼び出し元へ返す必要がある typed write 境界向け。
    pub(crate) fn save_checked(&self) -> bool {
        self.save_internal(/* allow_rotation = */ true)
    }

    /// `Settings::load` 内部の writeback (migration / version_changed) 専用の保存経路
    /// (Codex P2 v13 2026-05-14)。**世代 rotation を発火させない / `BACKUP_DONE_THIS_SESSION`
    /// flag も立てない** ことで、spec §6.1 の「プロセス最初の **user save** で 1 回 rotate」
    /// 規約を維持する。
    fn save_internal_no_rotation(&self) -> bool {
        self.save_internal(false)
    }

    /// 実書き込みは [`Self::save_internal_attempt`] が行い、ここは **成功したときだけ**
    /// [`SAVE_GENERATION`] を進める唯一の場所。抑止による早期 return も、DB エラーも、
    /// 同じ返り値 1 本を通るので「書けていないのに世代が進む」経路を作れない。
    fn save_internal(&self, allow_rotation: bool) -> bool {
        let Ok(_write) = SETTINGS_WRITE_GATE.lock() else {
            settings_diag_log("settings: write gate poisoned");
            return false;
        };
        let landed = self.save_internal_attempt(allow_rotation);
        if landed {
            SAVE_GENERATION.fetch_add(1, Ordering::Relaxed);
        }
        landed
    }

    fn save_internal_attempt(&self, allow_rotation: bool) -> bool {
        // session-wide 抑止フラグ。
        // - `MAIN_UNREADABLE_THIS_SESSION`: settings.rs 上の抑止 (旧来から維持)
        // - `settings_db::save_suppressed()`: settings_db 側の抑止 (Phase 2 で追加)
        // どちらか一つでも立っていたら書込まない。
        if session_save_suppressed() {
            settings_diag_log("settings: save suppressed (session-wide flag set)");
            return false;
        }
        // 保存直前に旧フィールドを新フィールドから導出する。
        // self は &self なので clone してから書き換える。
        let snapshot = {
            let mut s = self.clone();
            // お気に入り配下では対象フィールドに現在の専用値が入っている。永続化だけは
            // overlay が保持する共通値へ戻し、専用値が共通設定へ漏れる経路をここで塞ぐ。
            // 全ての Settings::save() はこの choke point を通る。
            s.clear_favorite_view_overlay();
            s.grid_display_order.normalize();
            s.video_loop = !matches!(s.video_loop_mode, VideoLoopMode::Off);
            let archive_handling = s.archive_file_handling_resolved();
            s.archive_file_handling = archive_handling;
            s.archive_convert_without_dialog = archive_handling == ArchiveFileHandling::Convert;
            s
        };

        let data_dir = crate::data_dir::get();
        // Codex P2 v13 (2026-05-14): allow_rotation == false のときは
        // `BACKUP_DONE_THIS_SESSION` を **触らずに** rotation を skip する。
        // load() 内の migration / version_changed 用 bootstrap save が次回の user save の
        // rotation を消費してしまう事故 (= spec §6.1 違反) を防ぐ。
        let did_rotate = if allow_rotation {
            !BACKUP_DONE_THIS_SESSION.swap(true, Ordering::Relaxed)
        } else {
            false
        };

        // 全体を with_db_result でラップする。global handle が無ければ即 Err。
        let result = crate::settings_db::with_db_result(|db| {
            if did_rotate {
                // プロセス内最初の user save: 世代 rotation を一度だけ走らせる。
                // 失敗してもアプリの動作は継続するため log のみで吸収し、後続の
                // save_full は実行する (= "bak ロテで失敗しても本体は保存" のセマンティクス)。
                if let Err(e) = db.rotate_backups(&data_dir) {
                    settings_diag_log(&format!(
                        "settings: rotate_backups failed (continuing with save_full): {e}"
                    ));
                }
            }
            db.save_full(&snapshot)
        });

        match result {
            Ok(()) => {
                settings_diag_log(&format!(
                    "settings: save ok: favorites={} rotated={did_rotate}",
                    snapshot.favorites.len(),
                ));
                true
            }
            Err(e) => {
                // SaveSuppressed のときは設計通り (= 上の suppress チェックを擦り抜けて
                // boot 経路の Failed 状態に当たったケース)。verbose 化しない。
                if !matches!(e, crate::settings_db::SettingsDbError::SaveSuppressed) {
                    eprintln!("settings save failed: {e}");
                    settings_diag_log(&format!(
                        "settings: save failed: {e} (rotated={did_rotate})"
                    ));
                }
                false
            }
        }
    }

    /// 指定パスが既にお気に入り (重複) に登録されているかを返す。
    pub fn is_favorite(&self, path: &std::path::Path) -> bool {
        self.favorites.iter().any(|f| f.path == path)
    }

    /// 任意の表示名でお気に入りに追加する（重複・上限チェック付き）。
    /// 追加に成功した場合 Ok(()) を返す。UUID は自動発行、index フラグは全 false。
    pub fn try_add_favorite(
        &mut self,
        name: String,
        path: PathBuf,
    ) -> Result<(), FavoriteAddError> {
        if self.is_favorite(&path) {
            return Err(FavoriteAddError::Duplicate);
        }
        if self.favorites.len() >= MAX_FAVORITES {
            return Err(FavoriteAddError::LimitReached { max: MAX_FAVORITES });
        }
        self.favorites.push(FavoriteEntry::new(name, path));
        Ok(())
    }

    /// 任意の表示名でお気に入りに追加する（重複・上限チェック付き）。
    /// 追加された場合 true を返す。UUID は自動発行、index フラグは全 false。
    pub fn add_favorite(&mut self, name: String, path: PathBuf) -> bool {
        self.try_add_favorite(name, path).is_ok()
    }
}

// -----------------------------------------------------------------------
// テスト
// -----------------------------------------------------------------------

#[cfg(test)]
mod tests {
    // §1.1078 段2: released DB/JSON を実際の bootstrap 経路で読む回帰。
    mod archive_auto_1078 {
        use super::*;
        use crate::settings_db::{BootSource, SettingsDb};
        use crate::version_highlights::{self, ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION as CURRENT};

        fn stored() -> Settings {
            crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap()
        }

        fn notices(settings: &Settings) -> Vec<&'static str> {
            notices_at(settings, CURRENT)
        }

        fn notices_at(settings: &Settings, current: &str) -> Vec<&'static str> {
            version_highlights::highlights_to_show(
                settings.whats_new_acknowledged_version.as_deref(),
                current,
                version_highlights::table(),
            )
            .iter()
            .map(|entry| entry.version)
            .collect()
        }

        fn released(handling: ArchiveFileHandling, version: Option<&str>) -> Settings {
            let mut settings = Settings::default();
            settings.set_archive_file_handling(handling);
            settings.last_seen_version = version.map(str::to_owned);
            settings.whats_new_acknowledged_version = None;
            settings.grid_click_selection_mode = GridClickSelectionMode::Check;
            settings.ai_upscale_prefetch_forward = 2;
            settings
        }

        fn save_db(settings: &Settings) {
            SettingsDb::create_new(&crate::data_dir::get())
                .unwrap()
                .save_full(settings)
                .unwrap();
        }

        fn assert_handling(settings: &Settings, expected: ArchiveFileHandling) {
            assert_eq!(settings.archive_file_handling, expected);
            assert_eq!(
                settings.archive_convert_without_dialog,
                expected == ArchiveFileHandling::Convert
            );
        }

        #[test]
        fn clean_install_and_second_boot_keep_current_acknowledgement_without_migrations() {
            let _env = setup_backup_env();
            assert_handling(&Settings::default(), ArchiveFileHandling::Convert);
            // serde defaults still describe an older file, independently of new installs.
            let legacy: Settings = serde_json::from_str("{}").unwrap();
            assert_eq!(legacy.archive_file_handling, ArchiveFileHandling::Legacy);
            assert!(!legacy.archive_convert_without_dialog);
            let first = Settings::load_with_meta_for_version(CURRENT);
            assert_eq!(first.meta.boot_source, BootSource::CleanInstall);
            assert_handling(&first.settings, ArchiveFileHandling::Convert);
            assert_eq!(first.settings.last_seen_version.as_deref(), Some(CURRENT));
            assert_eq!(
                first.settings.whats_new_acknowledged_version.as_deref(),
                Some(CURRENT)
            );
            assert!(notices(&first.settings).is_empty());
            assert_handling(&stored(), ArchiveFileHandling::Convert);
            reset_backup_state_for_test();
            let unchanged = Settings::load_with_meta_for_version(CURRENT);
            assert_eq!(unchanged.meta.boot_source, BootSource::LoadedExistingDb);
            assert_handling(&unchanged.settings, ArchiveFileHandling::Convert);
            assert_eq!(
                unchanged.settings.whats_new_acknowledged_version.as_deref(),
                Some(CURRENT)
            );
            assert!(notices(&unchanged.settings).is_empty());
            // These choices expose an accidental UnknownSaved classification on the next boot.
            let mut choices = first.settings;
            choices.set_archive_file_handling(ArchiveFileHandling::Ask);
            choices.grid_click_selection_mode = GridClickSelectionMode::Check;
            choices.ai_upscale_prefetch_forward = 2;
            assert!(choices.save_checked());
            reset_backup_state_for_test();
            let second = Settings::load_with_meta_for_version(CURRENT);
            assert_eq!(second.meta.boot_source, BootSource::LoadedExistingDb);
            assert_eq!(
                second.meta.previous_last_seen_version.as_deref(),
                Some(CURRENT)
            );
            assert_handling(&second.settings, ArchiveFileHandling::Ask);
            assert_eq!(
                second.settings.grid_click_selection_mode,
                GridClickSelectionMode::Check
            );
            assert_eq!(second.settings.ai_upscale_prefetch_forward, 2);
            assert_eq!(
                second.settings.whats_new_acknowledged_version.as_deref(),
                Some(CURRENT)
            );
            assert!(notices(&second.settings).is_empty());
        }

        #[test]
        fn released_db_migrates_ask_only_and_persists_legacy_bool() {
            for previous in ["0.9.0", "6.2.0", "6.2.9"] {
                for handling in [
                    ArchiveFileHandling::Ask,
                    ArchiveFileHandling::Ignore,
                    ArchiveFileHandling::Convert,
                ] {
                    let _env = setup_backup_env();
                    save_db(&released(handling, Some(previous)));
                    let loaded = Settings::load_with_meta_for_version(CURRENT);
                    assert_eq!(loaded.meta.boot_source, BootSource::LoadedExistingDb);
                    let expected = if handling == ArchiveFileHandling::Ask {
                        ArchiveFileHandling::Convert
                    } else {
                        handling
                    };
                    assert_handling(&loaded.settings, expected);
                    assert_handling(&stored(), expected);
                    assert_eq!(stored().last_seen_version.as_deref(), Some(CURRENT));
                    assert!(notices(&loaded.settings).contains(&CURRENT));
                    // All three migrations are one-time even if the user restores the old choices.
                    let mut choices = loaded.settings;
                    choices.set_archive_file_handling(ArchiveFileHandling::Ask);
                    choices.grid_click_selection_mode = GridClickSelectionMode::Check;
                    choices.ai_upscale_prefetch_forward = 2;
                    assert!(choices.save_checked());
                    reset_backup_state_for_test();
                    let reloaded = Settings::load_with_meta_for_version(CURRENT).settings;
                    assert_handling(&reloaded, ArchiveFileHandling::Ask);
                    assert_eq!(
                        reloaded.grid_click_selection_mode,
                        GridClickSelectionMode::Check,
                    );
                    assert_eq!(reloaded.ai_upscale_prefetch_forward, 2);
                }
            }
        }

        #[test]
        fn released_db_with_legacy_bool_only_resolves_before_boundary_migration() {
            let _env = setup_backup_env();
            save_db(&released(ArchiveFileHandling::Ask, Some("6.2.0")));
            let conn =
                rusqlite::Connection::open(crate::data_dir::get().join("settings.db")).unwrap();
            conn.execute(
                "DELETE FROM settings_kv WHERE key = 'archive_file_handling'",
                [],
            )
            .unwrap();
            drop(conn);
            let loaded = Settings::load_with_meta_for_version(CURRENT);
            assert_handling(&loaded.settings, ArchiveFileHandling::Convert);
            assert_handling(&stored(), ArchiveFileHandling::Convert);
        }

        #[test]
        fn v6_3_or_newer_saved_ask_survives_same_version_upgrade_and_downgrade() {
            for (previous, current) in [
                ("6.3.0", "6.3.0"),
                ("6.3.0", "6.3.1"),
                ("6.3.0", "6.4.0"),
                ("6.4.0", "6.3.0"),
                ("6.2.0", "6.2.1"),
            ] {
                let _env = setup_backup_env();
                save_db(&released(ArchiveFileHandling::Ask, Some(previous)));
                assert_handling(
                    &Settings::load_with_meta_for_version(current).settings,
                    ArchiveFileHandling::Ask,
                );
                assert_handling(&stored(), ArchiveFileHandling::Ask);
            }
        }

        #[test]
        fn unknown_saved_db_json_and_recovered_backup_migrate_once_and_keep_unread_range() {
            for (source, current) in [
                BootSource::LoadedExistingDb,
                BootSource::MigratedFromJson,
                BootSource::RestoredFromDbBackup,
            ]
            .into_iter()
            .flat_map(|source| [CURRENT, "6.4.0"].map(|current| (source, current)))
            {
                let _env = setup_backup_env();
                let dir = crate::data_dir::get();
                if source == BootSource::MigratedFromJson {
                    // v0.8.2-shaped legacy fields; no version, acknowledgement or new enum.
                    std::fs::write(dir.join("settings.json"), br#"{"archive_convert_without_dialog":false,"ai_upscale_prefetch_forward":2}"#).unwrap();
                } else {
                    save_db(&released(ArchiveFileHandling::Ask, None));
                    let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
                    conn.execute("DELETE FROM settings_kv WHERE key IN ('last_seen_version', 'whats_new_acknowledged_version')", []).unwrap();
                    drop(conn);
                    if source == BootSource::RestoredFromDbBackup {
                        let db = SettingsDb::open(&dir).unwrap();
                        db.backup_to(&dir.join("settings.db.bak1")).unwrap();
                        drop(db);
                        std::fs::remove_file(dir.join("settings.db")).unwrap();
                        std::fs::write(dir.join("settings.db"), b"GARBAGE").unwrap();
                        let _ = std::fs::remove_file(dir.join("settings.db-wal"));
                        let _ = std::fs::remove_file(dir.join("settings.db-shm"));
                    }
                }
                let first = Settings::load_with_meta_for_version(current);
                assert_eq!(first.meta.boot_source, source);
                assert_eq!(first.meta.previous_last_seen_version, None);
                assert_handling(&first.settings, ArchiveFileHandling::Convert);
                assert_eq!(
                    first.settings.grid_click_selection_mode,
                    GridClickSelectionMode::Explorer
                );
                assert_eq!(first.settings.ai_upscale_prefetch_forward, 3);
                assert_eq!(
                    first.settings.whats_new_acknowledged_version.as_deref(),
                    Some(UpgradeOrigin::UnknownSaved.notice_acknowledgement_baseline(current))
                );
                let unread = notices_at(&first.settings, current);
                assert!(unread.contains(&CURRENT));
                assert!(
                    !unread.contains(&version_highlights::GRID_CLICK_SELECTION_EXPLORER_VERSION)
                );
                assert!(!unread.contains(&version_highlights::AI_PREFETCH_SPREAD_DEFAULT_VERSION));
                if current == CURRENT {
                    assert_eq!(unread, [CURRENT]);
                }
                let persisted = stored();
                assert_handling(&persisted, ArchiveFileHandling::Convert);
                assert_eq!(
                    persisted.whats_new_acknowledged_version.as_deref(),
                    Some(UpgradeOrigin::UnknownSaved.notice_acknowledgement_baseline(current))
                );
                assert_eq!(persisted.last_seen_version.as_deref(), Some(current));
                reset_backup_state_for_test();
                let undismissed = Settings::load_with_meta_for_version(current);
                assert_eq!(undismissed.meta.boot_source, BootSource::LoadedExistingDb);
                assert_eq!(
                    undismissed.meta.previous_last_seen_version.as_deref(),
                    Some(current)
                );
                assert_eq!(notices_at(&undismissed.settings, current), unread);
                // No acknowledgement: restore old choices but retain the pending notice range.
                let mut choices = first.settings;
                choices.set_archive_file_handling(ArchiveFileHandling::Ask);
                choices.grid_click_selection_mode = GridClickSelectionMode::Check;
                choices.ai_upscale_prefetch_forward = 2;
                assert!(choices.save_checked());
                reset_backup_state_for_test();
                let mut second = Settings::load_with_meta_for_version(current).settings;
                assert_handling(&second, ArchiveFileHandling::Ask);
                assert_eq!(
                    second.grid_click_selection_mode,
                    GridClickSelectionMode::Check
                );
                assert_eq!(second.ai_upscale_prefetch_forward, 2);
                assert_eq!(notices_at(&second, current), unread);
                // Model the existing dialog-close save; no UI or product process is launched.
                second.whats_new_acknowledged_version = Some(current.to_owned());
                assert!(second.save_checked());
                reset_backup_state_for_test();
                let third = Settings::load_with_meta_for_version(current).settings;
                assert!(notices_at(&third, current).is_empty());
                assert_handling(&third, ArchiveFileHandling::Ask);
            }
        }

        #[test]
        fn failed_and_incompatible_boots_do_not_rewrite_version_or_acknowledgement() {
            for incompatible in [false, true] {
                let _env = setup_backup_env();
                let dir = crate::data_dir::get();
                if incompatible {
                    save_db(&released(ArchiveFileHandling::Ask, Some("6.2.0")));
                    let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
                    conn.execute("UPDATE settings_kv SET value = '\"FutureEncoder\"' WHERE key = 'remote_video_encoder'", []).unwrap();
                } else {
                    std::fs::write(dir.join("settings.db"), b"GARBAGE").unwrap();
                }
                let loaded = Settings::load_with_meta_for_version(CURRENT);
                assert_eq!(
                    loaded.meta.boot_source,
                    if incompatible {
                        BootSource::IncompatibleSettings
                    } else {
                        BootSource::FailedFallbackDefault
                    }
                );
                assert!(!loaded.meta.db_loaded);
                assert_eq!(loaded.settings.last_seen_version, None);
                assert_eq!(loaded.settings.whats_new_acknowledged_version, None);
                let origin =
                    UpgradeOrigin::from_boot_source(loaded.meta.boot_source, Some("0.8.2"));
                let mut probe = released(ArchiveFileHandling::Ask, None);
                assert!(!probe.migrate_archive_auto_convert_default(origin, CURRENT));
                assert!(!probe.migrate_grid_click_selection_to_explorer(origin, CURRENT));
                assert!(!probe.migrate_ai_prefetch_forward_for_spreads(origin, CURRENT));
                assert!(
                    version_highlights::highlights_to_show(
                        origin.previous_version(),
                        CURRENT,
                        version_highlights::table()
                    )
                    .is_empty()
                );
                assert!(!loaded.settings.save_checked());
                if incompatible {
                    let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
                    let version: String = conn
                        .query_row(
                            "SELECT value FROM settings_kv WHERE key = 'last_seen_version'",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(version, "\"6.2.0\"");
                    let handling: String = conn
                        .query_row(
                            "SELECT value FROM settings_kv WHERE key = 'archive_file_handling'",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(handling, "\"Ask\"");
                    let acknowledged: String = conn.query_row("SELECT value FROM settings_kv WHERE key = 'whats_new_acknowledged_version'", [], |row| row.get(0)).unwrap();
                    assert_eq!(acknowledged, "null");
                }
            }
        }
    }

    #[test]
    fn board_border_defaults_on_when_absent_and_round_trips() {
        let mut value = serde_json::to_value(Settings::default()).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .remove("ref_board_border_enabled");
        let old: Settings = serde_json::from_value(value).unwrap();
        assert!(old.ref_board_border_enabled);
        let mut changed = old;
        changed.ref_board_border_enabled = false;
        let saved: Settings =
            serde_json::from_value(serde_json::to_value(changed).unwrap()).unwrap();
        assert!(!saved.ref_board_border_enabled);
    }
    #[test]
    fn board_preferences_partial_save_orders_all_fields_and_rolls_back_together_on_failure() {
        use crate::ref_board::preferences::RefBoardPreferences;
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        reset_backup_state_for_test();
        let db =
            std::sync::Arc::new(crate::settings_db::SettingsDb::create_new(guard.path()).unwrap());
        let mut live = Settings::default();
        db.save_full(&live).unwrap();
        crate::settings_db::set_global_db(guard.path(), Some(db.clone()));
        let older = RefBoardPreferencesSaveJob::capture_preferences(
            RefBoardPreferences::from_settings(&live),
        )
        .unwrap();
        live.ref_board_hotkeys.menu.enabled = true;
        live.ref_board_history_enabled = false;
        live.ref_board_border_enabled = false;
        live.ref_board_history_dir = Some(guard.path().join("history"));
        let newest = RefBoardPreferencesSaveJob::capture_preferences(
            RefBoardPreferences::from_settings(&live),
        )
        .unwrap();
        assert!(newest.run().unwrap());
        assert!(!older.run().unwrap());
        assert_eq!(
            RefBoardPreferences::from_settings(&db.load_into_settings().unwrap()),
            RefBoardPreferences::from_settings(&live)
        );
        let stale = RefBoardPreferencesSaveJob::capture_preferences(
            RefBoardPreferences::from_settings(&live),
        )
        .unwrap();
        live.ref_board_history_enabled = true;
        live.ref_board_border_enabled = true;
        live.ref_board_history_dir = Some(guard.path().join("after"));
        live.grid_cols = 7;
        assert!(live.save_checked());
        assert!(!stale.run().unwrap());
        let expected = RefBoardPreferences::from_settings(&live);
        assert_eq!(
            RefBoardPreferences::from_settings(&db.load_into_settings().unwrap()),
            expected
        );
        let conn = rusqlite::Connection::open(guard.path().join("settings.db")).unwrap();
        conn.execute_batch("CREATE TRIGGER refuse_board_directory BEFORE UPDATE ON settings_kv WHEN OLD.key='ref_board_history_dir' BEGIN SELECT RAISE(ABORT,'injected last field failure'); END;").unwrap();
        live.ref_board_hotkeys.menu.set("F13".parse().unwrap());
        live.ref_board_border_enabled = false;
        live.ref_board_history_enabled = false;
        live.ref_board_history_dir = None;
        assert!(
            RefBoardPreferencesSaveJob::capture_preferences(RefBoardPreferences::from_settings(
                &live
            ))
            .unwrap()
            .run()
            .is_err()
        );
        assert_eq!(
            RefBoardPreferences::from_settings(&db.load_into_settings().unwrap()),
            expected
        );
        assert_eq!(db.load_into_settings().unwrap().grid_cols, 7);
        reset_backup_state_for_test();
    }
    #[test]
    fn app_icon_color_settings_default_missing_unknown_and_roundtrip() {
        use super::{AppIconColor, Settings};
        use serde_json::json;

        assert_eq!(Settings::default().app_icon_color, AppIconColor::Pink);
        let missing: Settings = serde_json::from_value(json!({"show_hidden_files": true})).unwrap();
        assert_eq!(missing.app_icon_color, AppIconColor::Pink);
        assert!(missing.show_hidden_files);
        let unknown: Settings = serde_json::from_value(json!({
            "app_icon_color": "future_color",
            "show_hidden_files": true
        }))
        .unwrap();
        assert_eq!(unknown.app_icon_color, AppIconColor::Pink);
        assert!(unknown.show_hidden_files);
        for color in AppIconColor::ALL {
            let original = Settings {
                app_icon_color: color,
                ..Settings::default()
            };
            let raw = serde_json::to_value(&original).unwrap();
            assert_eq!(raw["app_icon_color"], color.key());
            let loaded: Settings = serde_json::from_value(raw).unwrap();
            assert_eq!(loaded.app_icon_color, color);
        }
    }

    #[test]
    fn category_filter_settings_defaults_json_sqlite_and_runtime_copy() {
        for settings in [Settings::default(), serde_json::from_str("{}").unwrap()] {
            assert_eq!(settings.content_category_filter, [true; 5]);
            assert!(settings.facet_filter.auto_tags.is_empty());
        }

        let mut live = Settings::default();
        live.content_category_filter = [true, false, true, false, true];
        live.facet_filter.auto_tags.insert("long_hair".into());
        live.facet_filter.auto_tags.insert("blue_eyes".into());
        let json: Settings = serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
        assert_eq!(json.content_category_filter, live.content_category_filter);
        assert_eq!(json.facet_filter.auto_tags, live.facet_filter.auto_tags);

        let dir = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&live).unwrap();
        let stored = db.load_into_settings().unwrap();
        assert_eq!(stored.content_category_filter, live.content_category_filter);
        assert_eq!(stored.facet_filter.auto_tags, live.facet_filter.auto_tags);

        let mut draft = Settings::default();
        draft.overwrite_non_preferences_from(&mut live);
        assert_eq!(
            draft.content_category_filter,
            [true, false, true, false, true]
        );
        assert_eq!(draft.facet_filter.auto_tags, stored.facet_filter.auto_tags);
    }

    #[test]
    fn facet_auto_tags_activate_and_clear_without_using_manual_tag_state() {
        let mut filter: FacetFilter = serde_json::from_str("{}").unwrap();
        assert!(filter.auto_tags.is_empty());
        assert!(!filter.is_active());
        filter.auto_tags.insert("long_hair".into());
        assert!(filter.is_active());
        // AI tags come from the automatic listing table, not the manual-tag cache.
        assert!(!filter.uses_tag_state());
        filter.clear();
        assert_eq!(filter, FacetFilter::default());
        assert!(!filter.is_active());
    }

    fn assert_auto_tag_defaults(settings: &Settings) {
        assert_eq!(settings.auto_tag_threshold_general, 0.35);
        assert_eq!(settings.auto_tag_threshold_character, 0.35);
        assert_eq!(settings.auto_tag_threshold_copyright, 0.35);
        assert_eq!(settings.auto_tag_cap_general, 20);
        assert_eq!(settings.auto_tag_cap_character, 3);
        assert_eq!(settings.auto_tag_cap_copyright, 2);
        assert_eq!(settings.auto_tag_name_mode, AutoTagNameMode::Both);
    }

    #[test]
    fn auto_tag_settings_defaults_and_threshold_bounds() {
        assert_auto_tag_defaults(&Settings::default());
        assert_auto_tag_defaults(&serde_json::from_str::<Settings>("{}").unwrap());
        let loaded: Settings = serde_json::from_str(
            r#"{
            "auto_tag_threshold_general": -1.0,
            "auto_tag_threshold_character": 2.0,
            "auto_tag_threshold_copyright": 0.6
        }"#,
        )
        .unwrap();
        assert_eq!(loaded.auto_tag_threshold_general, 0.2);
        assert_eq!(loaded.auto_tag_threshold_character, 0.95);
        assert_eq!(loaded.auto_tag_threshold_copyright, 0.6);
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(normalize_auto_tag_threshold(value), 0.35);
            let mut settings = Settings::default();
            settings.auto_tag_threshold_general = value;
            settings.auto_tag_threshold_character = value;
            settings.auto_tag_threshold_copyright = value;
            settings.sanitize();
            assert_auto_tag_defaults(&settings);
        }
        assert!(serde_json::from_str::<Settings>(r#"{"auto_tag_name_mode":"Future"}"#).is_err());
    }

    #[test]
    fn auto_tag_settings_json_and_sqlite_roundtrip_and_legacy_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(dir.path()).unwrap();
        for mode in [
            AutoTagNameMode::Japanese,
            AutoTagNameMode::English,
            AutoTagNameMode::Both,
        ] {
            let mut settings = Settings::default();
            settings.auto_tag_threshold_general = 0.4;
            settings.auto_tag_threshold_character = 0.7;
            settings.auto_tag_threshold_copyright = 0.9;
            settings.auto_tag_cap_general = 17;
            settings.auto_tag_cap_character = 4;
            settings.auto_tag_cap_copyright = 0;
            settings.auto_tag_name_mode = mode;
            let json: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            db.save_full(&settings).unwrap();
            let stored = db.load_into_settings().unwrap();
            for loaded in [json, stored] {
                assert_eq!(loaded.auto_tag_threshold_general, 0.4);
                assert_eq!(loaded.auto_tag_threshold_character, 0.7);
                assert_eq!(loaded.auto_tag_threshold_copyright, 0.9);
                assert_eq!(loaded.auto_tag_cap_general, 17);
                assert_eq!(loaded.auto_tag_cap_character, 4);
                assert_eq!(loaded.auto_tag_cap_copyright, 0);
                assert_eq!(loaded.auto_tag_name_mode, mode);
            }
        }
        drop(db);
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute("DELETE FROM settings_kv WHERE key LIKE 'auto_tag_%'", [])
            .unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(dir.path()).unwrap();
        assert_auto_tag_defaults(&db.load_into_settings().unwrap());
    }

    #[test]
    fn browser818_registration_partial_worker_keeps_full_save_stamp_and_first_backup() {
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        reset_backup_state_for_test();
        let db =
            std::sync::Arc::new(crate::settings_db::SettingsDb::create_new(guard.path()).unwrap());
        let initial = Settings::default();
        db.save_full(&initial).unwrap();
        crate::settings_db::set_global_db(guard.path(), Some(db.clone()));
        let mut full = initial.clone();
        full.browser_integration_enabled = true;
        full.browser_view_output_dir = Some(guard.path().join("images"));
        full.clipboard_capture_min_short_side_px = 420;
        let output = full.browser_view_output_dir.clone();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let before = save_generation();
        let start = barrier.clone();
        let full_writer = std::thread::spawn(move || {
            start.wait();
            full.save_checked()
        });
        let start = barrier.clone();
        let partial_writer = std::thread::spawn(move || {
            start.wait();
            save_browser_integration_worker(true, &output)
        });
        barrier.wait();
        assert!(full_writer.join().unwrap());
        partial_writer.join().unwrap().unwrap();
        assert_eq!(save_generation(), before + 1); // The partial write is not a full-save receipt.
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.browser_integration_enabled);
        assert_eq!(loaded.clipboard_capture_min_short_side_px, 420);
        let backup = tempfile::tempdir().unwrap();
        std::fs::copy(
            guard.path().join("settings.db.bak1"),
            backup.path().join("settings.db"),
        )
        .unwrap();
        let backed_up = crate::settings_db::SettingsDb::open(backup.path())
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert!(!backed_up.browser_integration_enabled);
        assert_eq!(
            backed_up.clipboard_capture_min_short_side_px,
            initial.clipboard_capture_min_short_side_px
        );
        crate::settings_db::set_save_suppressed(true);
        assert!(save_browser_integration_worker(false, &None).is_err());
        assert_eq!(save_generation(), before + 1);
        crate::settings_db::set_save_suppressed(false);
        reset_backup_state_for_test();
    }

    #[test]
    fn ref_board_hotkey_worker_orders_partial_commits_against_newer_partial_and_full_saves() {
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        reset_backup_state_for_test();
        let db =
            std::sync::Arc::new(crate::settings_db::SettingsDb::create_new(guard.path()).unwrap());
        let mut live = Settings::default();
        db.save_full(&live).unwrap();
        crate::settings_db::set_global_db(guard.path(), Some(db.clone()));
        live.ref_board_hotkeys.menu.enabled = true;
        // Capture does not acquire the disk-write gate, even when it is busy.
        let write = SETTINGS_WRITE_GATE.lock().unwrap();
        let older = RefBoardPreferencesSaveJob::capture(live.ref_board_hotkeys.clone()).unwrap();
        live.ref_board_hotkeys.menu.set("F13".parse().unwrap());
        let newer = RefBoardPreferencesSaveJob::capture(live.ref_board_hotkeys.clone()).unwrap();
        drop(write);
        let before = save_generation();
        assert!(newer.run().unwrap());
        assert!(!older.run().unwrap());
        assert_eq!(save_generation(), before);
        assert_eq!(
            db.load_into_settings().unwrap().ref_board_hotkeys,
            live.ref_board_hotkeys
        );
        assert!(guard.path().join("settings.db.bak1").exists());

        let stale = RefBoardPreferencesSaveJob::capture(live.ref_board_hotkeys.clone()).unwrap();
        live.ref_board_hotkeys.menu.set("F14".parse().unwrap());
        live.grid_cols = 7;
        assert!(live.save_checked());
        assert!(!stale.run().unwrap());
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.ref_board_hotkeys, live.ref_board_hotkeys);
        assert_eq!(loaded.grid_cols, 7);

        // The partial job only owns hotkeys; an unrelated dirty live field is
        // not persisted or certified by its write.
        live.ref_board_hotkeys.menu.set("F15".parse().unwrap());
        live.grid_cols = 8;
        let generation = save_generation();
        assert!(
            RefBoardPreferencesSaveJob::capture(live.ref_board_hotkeys.clone())
                .unwrap()
                .run()
                .unwrap()
        );
        assert_eq!(save_generation(), generation);
        assert_eq!(db.load_into_settings().unwrap().grid_cols, 7);
        assert_eq!(
            db.load_into_settings().unwrap().ref_board_hotkeys,
            live.ref_board_hotkeys
        );
        reset_backup_state_for_test();
    }

    #[test]
    fn ref_board_hotkey_worker_rejects_suppression_and_invalidated_settings_family() {
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        reset_backup_state_for_test();
        let db =
            std::sync::Arc::new(crate::settings_db::SettingsDb::create_new(guard.path()).unwrap());
        let initial = Settings::default();
        db.save_full(&initial).unwrap();
        crate::settings_db::set_global_db(guard.path(), Some(db.clone()));
        let mut hotkeys = initial.ref_board_hotkeys.clone();
        hotkeys.menu.enabled = true;
        let suppressed = RefBoardPreferencesSaveJob::capture(hotkeys.clone()).unwrap();
        crate::settings_db::set_save_suppressed(true);
        assert!(suppressed.run().is_err());
        crate::settings_db::set_save_suppressed(false);
        let stale = RefBoardPreferencesSaveJob::capture(hotkeys).unwrap();
        let permit = crate::settings_db::quiesce_settings_family().unwrap();
        permit.resume_local().unwrap();
        assert!(!stale.run().unwrap());
        assert_eq!(
            db.load_into_settings().unwrap().ref_board_hotkeys,
            initial.ref_board_hotkeys
        );
        reset_backup_state_for_test();
    }

    #[test]
    fn agent988_permission_partial_worker_keeps_full_save_stamp_first_backup_and_skips_stale() {
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        reset_backup_state_for_test();
        let db =
            std::sync::Arc::new(crate::settings_db::SettingsDb::create_new(guard.path()).unwrap());
        let initial = Settings::default();
        db.save_full(&initial).unwrap();
        crate::settings_db::set_global_db(guard.path(), Some(db.clone()));

        let before = save_generation();
        let skipped = PermissionSnapshot {
            level: AgentLevel::Organize,
            thumbnails: true,
            ..PermissionSnapshot::default()
        };
        save_agent_permission_worker(skipped, || true).unwrap();
        assert_eq!(save_generation(), before);
        assert_eq!(
            db.load_into_settings().unwrap().agent_level,
            AgentLevel::Disabled
        );
        assert!(!guard.path().join("settings.db.bak1").exists());

        let updated = PermissionSnapshot {
            level: AgentLevel::ReadAndOpen,
            thumbnails: true,
            sidecars: true,
            ..PermissionSnapshot::default()
        };
        save_agent_permission_worker(updated, || false).unwrap();
        assert_eq!(save_generation(), before);
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.agent_level, AgentLevel::ReadAndOpen);
        assert!(loaded.agent_show_thumbnails);
        assert!(loaded.agent_show_sidecars);
        assert!(guard.path().join("settings.db.bak1").exists());

        crate::settings_db::set_save_suppressed(true);
        assert!(save_agent_permission_worker(PermissionSnapshot::default(), || false).is_err());
        assert_eq!(save_generation(), before);
        crate::settings_db::set_save_suppressed(false);
        reset_backup_state_for_test();
    }
    #[test]
    fn physical_parent_button_defaults_off_and_survives_settings_roundtrip() {
        assert!(!Settings::default().show_toolbar_physical_parent_button);
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(!missing.show_toolbar_physical_parent_button);
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(tmp.path()).unwrap();
        for visible in [true, false] {
            let mut live = Settings::default();
            live.show_toolbar_physical_parent_button = visible;
            let decoded: Settings =
                serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
            assert_eq!(decoded.show_toolbar_physical_parent_button, visible);
            db.save_full(&live).unwrap();
            assert_eq!(
                db.load_into_settings()
                    .unwrap()
                    .show_toolbar_physical_parent_button,
                visible
            );
            // Applying an older preferences draft preserves the live toolbar choice.
            let mut draft = Settings::default();
            draft.show_toolbar_physical_parent_button = !visible;
            draft.overwrite_non_preferences_from(&mut live);
            assert_eq!(draft.show_toolbar_physical_parent_button, visible);
        }
    }

    #[test]
    fn notification_duration_defaults_and_sqlite_roundtrip() {
        assert_eq!(
            Settings::default().notification_duration,
            NotificationDuration::Standard
        );
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            missing.notification_duration,
            NotificationDuration::Standard
        );
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(tmp.path()).unwrap();
        for value in [
            NotificationDuration::Short,
            NotificationDuration::Standard,
            NotificationDuration::Long,
        ] {
            let mut settings = Settings::default();
            settings.notification_duration = value;
            settings.grid_cols = 9;
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().notification_duration,
                value
            );
        }
        drop(db);
        let conn = rusqlite::Connection::open(tmp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'notification_duration'",
            [],
        )
        .unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(tmp.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.notification_duration, NotificationDuration::Standard);
        assert_eq!(
            loaded.grid_cols, 9,
            "old settings survive the additive migration"
        );
    }

    #[test]
    fn notification_duration_unknown_value_is_forward_compatible() {
        let mut loaded: Settings =
            serde_json::from_str(r#"{"notification_duration":"future"}"#).unwrap();
        assert_eq!(loaded.notification_duration, NotificationDuration::Unknown);
        assert_eq!(loaded.notification_duration.label(), "標準");
        loaded.sanitize();
        assert_eq!(loaded.notification_duration, NotificationDuration::Standard);
    }

    #[test]
    fn preferences_restore_position_defaults_on_and_sqlite_roundtrip() {
        assert!(Settings::default().preferences_restore_position);
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(missing.preferences_restore_position);
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(tmp.path()).unwrap();
        for enabled in [false, true] {
            let mut settings = Settings::default();
            settings.preferences_restore_position = enabled;
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings()
                    .unwrap()
                    .preferences_restore_position,
                enabled
            );
        }
        drop(db);
        let conn = rusqlite::Connection::open(tmp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'preferences_restore_position'",
            [],
        )
        .unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(tmp.path()).unwrap();
        assert!(
            db.load_into_settings()
                .unwrap()
                .preferences_restore_position
        );
    }

    #[test]
    fn details_name_colors_legacy_missing_and_sqlite_roundtrip() {
        use crate::details_name_colors::{DetailsNameColor, DetailsNameColors};
        let old: Settings = serde_json::from_str(r#"{"details_name_width":222.0}"#).unwrap();
        assert_eq!(old.details_name_colors, DetailsNameColors::default());
        assert_eq!(old.details_name_width, 222.0);
        let mut settings = old;
        settings.details_name_colors.enabled = false;
        settings.details_name_colors.colors[0] = DetailsNameColor::Custom {
            light: [90, 60, 0],
            dark: [214, 186, 102],
        };
        settings.text_contrast = TextContrast::Strong;
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(tmp.path()).unwrap();
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.details_name_colors, settings.details_name_colors);
        assert_eq!(loaded.text_contrast, TextContrast::Strong);
        assert_eq!(loaded.details_name_width, 222.0);
        drop(db);
        let conn = rusqlite::Connection::open(tmp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'details_name_colors'",
            [],
        )
        .unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(tmp.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.details_name_colors, DetailsNameColors::default());
        assert_eq!(loaded.details_name_width, 222.0);
        assert_eq!(loaded.text_contrast, TextContrast::Strong);
    }

    #[test]
    fn folder_cell_background_missing_and_sqlite_roundtrip() {
        use crate::folder_cell_background::FolderCellBackground;
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            settings.folder_cell_background,
            FolderCellBackground::default()
        );
        settings.folder_cell_background = FolderCellBackground {
            enabled: true,
            light: [255, 255, 230],
            dark: [30, 35, 20],
        };
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(tmp.path()).unwrap();
        db.save_full(&settings).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().folder_cell_background,
            settings.folder_cell_background
        );
        drop(db);
        let conn = rusqlite::Connection::open(tmp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'folder_cell_background'",
            [],
        )
        .unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(tmp.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().folder_cell_background,
            FolderCellBackground::default()
        );
    }

    #[test]
    fn thumb_name_settings_serde_defaults_choices_and_clamps_ranges() {
        let missing: Settings = serde_json::from_str("{}").unwrap();
        for defaults in [Settings::default(), missing] {
            assert_eq!(defaults.thumb_name_font_scale_percent, 100);
            assert_eq!(defaults.thumb_name_max_lines, 1);
            assert!(!defaults.thumb_name_prioritize_width);
            assert!(defaults.thumb_show_image_names);
        }
        for percent in THUMB_NAME_FONT_SCALE_PERCENT_OPTIONS {
            for lines in THUMB_NAME_MAX_LINES_MIN..=THUMB_NAME_MAX_LINES_MAX {
                let settings = Settings {
                    thumb_name_font_scale_percent: percent,
                    thumb_name_max_lines: lines,
                    thumb_name_prioritize_width: true,
                    thumb_show_image_names: false,
                    ..Settings::default()
                };
                let restored: Settings =
                    serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
                assert_eq!(restored.thumb_name_font_scale_percent, percent);
                assert_eq!(restored.thumb_name_max_lines, lines);
                assert!(restored.thumb_name_prioritize_width);
                assert!(!restored.thumb_show_image_names);
            }
        }
        for (percent, lines, expected_percent, expected_lines) in [
            (0, 0, 100, 1),
            (99, 1, 100, 1),
            (133, 3, 133, 3),
            (201, 5, 200, 4),
            (u32::MAX, u32::MAX, 200, 4),
        ] {
            let restored: Settings = serde_json::from_value(serde_json::json!({
                "thumb_name_font_scale_percent": percent,
                "thumb_name_max_lines": lines,
            }))
            .unwrap();
            assert_eq!(restored.thumb_name_font_scale_percent, expected_percent);
            assert_eq!(restored.thumb_name_max_lines, expected_lines);
            let mut direct = Settings {
                thumb_name_font_scale_percent: percent,
                thumb_name_max_lines: lines,
                ..Settings::default()
            };
            direct.sanitize();
            assert_eq!(direct.thumb_name_font_scale_percent, expected_percent);
            assert_eq!(direct.thumb_name_max_lines, expected_lines);
        }
    }

    #[test]
    fn thumb_name_settings_db_missing_keys_clamp_and_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key IN ('thumb_name_font_scale_percent', 'thumb_name_max_lines', 'thumb_name_prioritize_width', 'thumb_show_image_names')",
            [],
        )
        .unwrap();
        let missing = db.load_into_settings().unwrap();
        assert_eq!(missing.thumb_name_font_scale_percent, 100);
        assert_eq!(missing.thumb_name_max_lines, 1);
        assert!(!missing.thumb_name_prioritize_width);
        assert!(missing.thumb_show_image_names);
        for (percent, lines, expected_percent, expected_lines) in
            [(0, 0, 100, 1), (201, 5, 200, 4), (175, 3, 175, 3)]
        {
            for (key, value) in [
                ("thumb_name_font_scale_percent", percent),
                ("thumb_name_max_lines", lines),
            ] {
                conn.execute(
                    "INSERT OR REPLACE INTO settings_kv (key, value) VALUES (?1, ?2)",
                    rusqlite::params![key, value.to_string()],
                )
                .unwrap();
            }
            let loaded = db.load_into_settings().unwrap();
            assert_eq!(loaded.thumb_name_font_scale_percent, expected_percent);
            assert_eq!(loaded.thumb_name_max_lines, expected_lines);
            db.save_full(&loaded).unwrap();
            let reread = db.load_into_settings().unwrap();
            assert_eq!(reread.thumb_name_font_scale_percent, expected_percent);
            assert_eq!(reread.thumb_name_max_lines, expected_lines);
        }
        for value in [true, false] {
            let settings = Settings {
                thumb_name_prioritize_width: value,
                thumb_show_image_names: value,
                ..Settings::default()
            };
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().thumb_name_prioritize_width,
                value
            );
            assert_eq!(
                db.load_into_settings().unwrap().thumb_show_image_names,
                value
            );
        }
    }

    #[test]
    fn thumb_show_type_icon_default_and_db_roundtrip() {
        assert_eq!(
            Settings::default().thumb_show_type_icon,
            DEFAULT_THUMB_SHOW_TYPE_ICON
        );
        assert_eq!(
            serde_json::from_str::<Settings>("{}")
                .unwrap()
                .thumb_show_type_icon,
            DEFAULT_THUMB_SHOW_TYPE_ICON
        );
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        for enabled in [false, true] {
            let settings = Settings {
                thumb_show_type_icon: enabled,
                ..Settings::default()
            };
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().thumb_show_type_icon,
                enabled
            );
        }
    }

    #[test]
    fn thumb_cover_auto_crop_binding_default_missing_and_db_roundtrip() {
        assert_eq!(
            Settings::default().thumb_cover_auto_crop_binding,
            ReadingDirection::Rtl
        );
        assert_eq!(
            serde_json::from_str::<Settings>("{}")
                .unwrap()
                .thumb_cover_auto_crop_binding,
            ReadingDirection::Rtl
        );
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        for binding in [ReadingDirection::Rtl, ReadingDirection::Ltr] {
            let settings = Settings {
                thumb_cover_auto_crop_binding: binding,
                ..Settings::default()
            };
            let restored: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(restored.thumb_cover_auto_crop_binding, binding);
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings()
                    .unwrap()
                    .thumb_cover_auto_crop_binding,
                binding
            );
        }
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        for reading in [ReadingDirection::Ltr, ReadingDirection::Rtl] {
            db.save_full(&Settings {
                default_reading_direction: reading,
                ..Settings::default()
            })
            .unwrap();
            conn.execute(
                "DELETE FROM settings_kv WHERE key = 'thumb_cover_auto_crop_binding'",
                [],
            )
            .unwrap();
            assert_eq!(
                db.load_into_settings()
                    .unwrap()
                    .thumb_cover_auto_crop_binding,
                ReadingDirection::Rtl
            );
        }
    }

    #[test]
    fn thumb_cover_auto_crop_default_missing_and_db_roundtrip() {
        assert!(!Settings::default().thumb_cover_auto_crop);
        assert!(
            !serde_json::from_str::<Settings>("{}")
                .unwrap()
                .thumb_cover_auto_crop
        );
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        for enabled in [false, true] {
            let settings = Settings {
                thumb_cover_auto_crop: enabled,
                ..Settings::default()
            };
            let restored: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(restored.thumb_cover_auto_crop, enabled);
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().thumb_cover_auto_crop,
                enabled
            );
        }
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'thumb_cover_auto_crop'",
            [],
        )
        .unwrap();
        assert!(!db.load_into_settings().unwrap().thumb_cover_auto_crop);
    }

    #[test]
    fn thumb_cover_auto_crop_folders_default_missing_and_db_roundtrip() {
        assert!(!Settings::default().thumb_cover_auto_crop_folders);
        assert!(
            !serde_json::from_str::<Settings>("{}")
                .unwrap()
                .thumb_cover_auto_crop_folders
        );
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        for enabled in [false, true] {
            let settings = Settings {
                thumb_cover_auto_crop_folders: enabled,
                ..Settings::default()
            };
            let restored: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(restored.thumb_cover_auto_crop_folders, enabled);
            assert_eq!(
                settings
                    .thumbnail_source_discovery_snapshot()
                    .thumb_cover_auto_crop_folders,
                enabled
            );
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings()
                    .unwrap()
                    .thumb_cover_auto_crop_folders,
                enabled
            );
        }
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'thumb_cover_auto_crop_folders'",
            [],
        )
        .unwrap();
        assert!(
            !db.load_into_settings()
                .unwrap()
                .thumb_cover_auto_crop_folders
        );
    }

    #[test]
    fn thumb_container_icon_kinds_default_missing_and_db_roundtrip() {
        use crate::grid_item::ContainerIconKinds as Kinds;
        assert_eq!(Settings::default().thumb_container_icon_kinds, Kinds::NONE);
        assert_eq!(
            serde_json::from_str::<Settings>("{}")
                .unwrap()
                .thumb_container_icon_kinds,
            Kinds::NONE
        );
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        for mask in 0..8 {
            let kinds = Kinds {
                folder: mask & 1 != 0,
                archive: mask & 2 != 0,
                pdf_epub: mask & 4 != 0,
            };
            let settings = Settings {
                thumb_container_icon_kinds: kinds,
                ..Settings::default()
            };
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().thumb_container_icon_kinds,
                kinds
            );
        }
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'thumb_container_icon_kinds'",
            [],
        )
        .unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().thumb_container_icon_kinds,
            Kinds::NONE
        );
    }

    #[test]
    fn container_icon_kinds_legacy_json_migration_preserves_unrelated_values() {
        use crate::grid_item::ContainerIconKinds as Kinds;
        for (legacy, expected) in [
            (serde_json::json!(true), Kinds::ALL),
            (serde_json::json!(false), Kinds::NONE),
            (serde_json::json!("bad"), Kinds::NONE),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("settings.json");
            std::fs::write(&path, serde_json::json!({"thumb_container_type_icon_only": legacy, "grid_cols": 9, "favorites": [FavoriteEntry::new("kept".into(), "C:/kept".into())]}).to_string()).unwrap();
            let MigrationReadResult::Loaded(mut loaded) = read_settings_json_for_migration(&path)
            else {
                panic!("legacy JSON must load");
            };
            apply_load_time_migrations(&mut loaded);
            assert_eq!(loaded.thumb_container_icon_kinds, expected);
            assert_eq!(loaded.grid_cols, 9);
            assert_eq!(loaded.favorites.len(), 1);
            assert!(
                serde_json::to_value(loaded)
                    .unwrap()
                    .get("thumb_container_type_icon_only")
                    .is_none()
            );
        }
    }

    #[test]
    fn thumb_show_resume_meter_defaults_on_and_preserves_disabled_setting() {
        assert!(Settings::default().thumb_show_resume_meter);
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(missing.thumb_show_resume_meter);
        let disabled: Settings =
            serde_json::from_str(r#"{"thumb_show_resume_meter":false}"#).unwrap();
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&disabled).unwrap()).unwrap();
        assert!(!restored.thumb_show_resume_meter);
    }

    #[test]
    fn clipboard_bake_stage_defaults_to_display_adjust_and_roundtrips_each_stage() {
        use crate::bake_stage::BakeStage;

        assert_eq!(
            Settings::default().bake_stage_clipboard,
            BakeStage::DisplayAdjust
        );
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.bake_stage_clipboard, BakeStage::DisplayAdjust);
        for stage in BakeStage::ALL {
            let settings = Settings {
                bake_stage_clipboard: stage,
                ..Settings::default()
            };
            let restored: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(restored.bake_stage_clipboard, stage);
        }
    }

    #[test]
    fn thumb_show_resume_meter_missing_db_key_defaults_on() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        drop(db);
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'thumb_show_resume_meter'",
            [],
        )
        .unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(temp.path()).unwrap();
        assert!(db.load_into_settings().unwrap().thumb_show_resume_meter);
    }

    #[test]
    fn thumb_show_media_duration_defaults_on_and_preserves_disabled_setting() {
        assert!(Settings::default().thumb_show_media_duration);
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.thumb_show_media_duration);
        let disabled: Settings =
            serde_json::from_str(r#"{"thumb_show_media_duration":false}"#).unwrap();
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&disabled).unwrap()).unwrap();
        assert!(!restored.thumb_show_media_duration);
    }

    #[test]
    fn thumb_show_media_duration_missing_db_key_defaults_on_and_false_roundtrips() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        drop(db);
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'thumb_show_media_duration'",
            [],
        )
        .unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(temp.path()).unwrap();
        let mut loaded = db.load_into_settings().unwrap();
        assert!(loaded.thumb_show_media_duration);
        loaded.thumb_show_media_duration = false;
        db.save_full(&loaded).unwrap();
        drop(db);
        let reopened = crate::settings_db::SettingsDb::open(temp.path()).unwrap();
        assert!(
            !reopened
                .load_into_settings()
                .unwrap()
                .thumb_show_media_duration
        );
    }

    #[test]
    fn thumb_show_page_count_defaults_on_and_preserves_disabled_setting() {
        assert!(Settings::default().thumb_show_page_count);
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.thumb_show_page_count);
        let disabled: Settings =
            serde_json::from_str(r#"{"thumb_show_page_count":false}"#).unwrap();
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&disabled).unwrap()).unwrap();
        assert!(!restored.thumb_show_page_count);
    }

    #[test]
    fn thumb_show_page_count_missing_db_key_defaults_on_and_false_roundtrips() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        drop(db);
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'thumb_show_page_count'",
            [],
        )
        .unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(temp.path()).unwrap();
        let mut loaded = db.load_into_settings().unwrap();
        assert!(loaded.thumb_show_page_count);
        loaded.thumb_show_page_count = false;
        db.save_full(&loaded).unwrap();
        drop(db);
        let reopened = crate::settings_db::SettingsDb::open(temp.path()).unwrap();
        assert!(!reopened.load_into_settings().unwrap().thumb_show_page_count);
    }

    use super::*;

    fn released_image_ext_priority() -> Vec<String> {
        // Literal master/v4.2.0 default: 12 other image formats and 15 RAW formats.
        [
            "png", "bmp", "gif", "tiff", "tif", "webp", "jxl", "avif", "heic", "heif", "jpg",
            "jpeg", "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "raf", "orf", "rw2",
            "pef", "ptx", "rwl", "iiq",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }

    #[test]
    fn image_ext_priority_released_default_appends_exactly_eight_raw_formats() {
        let original = released_image_ext_priority();
        let mut settings = Settings {
            image_ext_priority: original.clone(),
            ..Settings::default()
        };
        apply_load_time_migrations(&mut settings);
        assert_eq!(&settings.image_ext_priority[..original.len()], original);
        assert_eq!(
            &settings.image_ext_priority[original.len()..],
            ["crw", "srw", "3fr", "erf", "kdc", "dcr", "mrw", "mos"]
        );
        assert_eq!(settings.image_ext_priority, default_image_ext_priority());
    }

    #[test]
    fn image_ext_priority_custom_order_and_entries_survive_completion() {
        let original = vec![
            "mos".into(),
            "custom".into(),
            "jpg".into(),
            "png".into(),
            "jpg".into(),
        ];
        let mut settings = Settings {
            image_ext_priority: original.clone(),
            ..Settings::default()
        };
        apply_load_time_migrations(&mut settings);
        assert_eq!(&settings.image_ext_priority[..original.len()], original);
        let expected_tail: Vec<_> = default_image_ext_priority()
            .into_iter()
            .filter(|extension| !original.contains(extension))
            .collect();
        assert_eq!(
            &settings.image_ext_priority[original.len()..],
            expected_tail
        );
    }

    #[test]
    fn image_ext_priority_complete_list_is_unchanged_on_repeated_load_migrations() {
        let mut original = default_image_ext_priority();
        original.reverse();
        original.push("custom".into());
        let mut settings = Settings {
            image_ext_priority: original.clone(),
            ..Settings::default()
        };
        for _ in 0..2 {
            apply_load_time_migrations(&mut settings);
            assert_eq!(settings.image_ext_priority, original);
        }
    }

    #[test]
    fn image_ext_priority_completion_compares_case_insensitively() {
        let original = vec!["CRW".into(), "crw".into(), "PNG".into(), "mOs".into()];
        let mut priority = original.clone();
        assert!(normalize_image_ext_priority(&mut priority));
        assert_eq!(&priority[..original.len()], original);
        let expected_tail: Vec<_> = default_image_ext_priority()
            .into_iter()
            .filter(|extension| {
                !original
                    .iter()
                    .any(|saved| saved.eq_ignore_ascii_case(extension))
            })
            .collect();
        assert_eq!(&priority[original.len()..], expected_tail);
        let completed = priority.clone();
        assert!(!normalize_image_ext_priority(&mut priority));
        assert_eq!(priority, completed);
    }

    #[test]
    fn image_ext_priority_sqlite_load_persists_completion_without_version_change() {
        let _env = setup_backup_env();
        // Finish unrelated first-load migrations so they cannot trigger the writeback for us.
        let mut old = Settings::load();
        old.image_ext_priority = released_image_ext_priority();
        crate::settings_db::with_db_result(|db| db.save_full(&old)).unwrap();

        let loaded = Settings::load_with_meta();
        assert_eq!(
            loaded.meta.previous_last_seen_version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(
            loaded.meta.boot_source,
            crate::settings_db::BootSource::LoadedExistingDb
        );
        assert_eq!(
            loaded.settings.image_ext_priority,
            default_image_ext_priority()
        );
        let stored = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
        assert_eq!(
            stored.image_ext_priority,
            loaded.settings.image_ext_priority
        );
        assert_eq!(
            Settings::load().image_ext_priority,
            stored.image_ext_priority
        );
    }

    #[test]
    fn image_ext_priority_json_migration_persists_completion() {
        let env = setup_backup_env();
        let old = Settings {
            image_ext_priority: released_image_ext_priority(),
            ..Settings::default()
        };
        std::fs::write(
            env._tmp.path().join("settings.json"),
            serde_json::to_vec(&old).unwrap(),
        )
        .unwrap();
        let loaded = Settings::load_with_meta();
        assert_eq!(
            loaded.meta.boot_source,
            crate::settings_db::BootSource::MigratedFromJson
        );
        assert_eq!(
            loaded.settings.image_ext_priority,
            default_image_ext_priority()
        );
        let stored = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
        assert_eq!(
            stored.image_ext_priority,
            loaded.settings.image_ext_priority
        );
    }

    #[test]
    fn music_bass_threads_1162_defaults_and_legacy_json() {
        assert_eq!(
            Settings::default().music_bass_analysis,
            MusicBassAnalysis::Light
        );
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.music_bass_analysis, MusicBassAnalysis::Light);
        assert_eq!(MusicBassAnalysis::Light.worker_count(), 1);
        assert_eq!(MusicBassAnalysis::Off.worker_count(), 0);
        let available = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        assert_eq!(MusicBassAnalysis::Fast.worker_count(), available.min(4));
    }

    #[test]
    fn music_bass_threads_1162_roundtrips_and_preferences_merge() {
        for (mode, name) in [
            (MusicBassAnalysis::Light, "light"),
            (MusicBassAnalysis::Fast, "fast"),
            (MusicBassAnalysis::Off, "off"),
        ] {
            assert_eq!(mode.as_str(), name);
            let mut draft = Settings {
                music_bass_analysis: mode,
                ..Settings::default()
            };
            let restored: Settings =
                serde_json::from_str(&serde_json::to_string(&draft).unwrap()).unwrap();
            assert_eq!(restored.music_bass_analysis, mode);
            let mut live = Settings {
                music_bass_analysis: if mode == MusicBassAnalysis::Off {
                    MusicBassAnalysis::Fast
                } else {
                    MusicBassAnalysis::Off
                },
                ..Settings::default()
            };
            // This preference belongs to the draft, unlike live music HUD choices.
            draft.overwrite_non_preferences_from(&mut live);
            assert_eq!(draft.music_bass_analysis, mode);
        }
    }

    #[test]
    fn music_note_color_defaults_roundtrips_and_survives_preferences_merge() {
        use crate::music_note_color::MusicNoteColorScheme;
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.music_note_color_scheme, MusicNoteColorScheme::Fifths);
        assert_eq!(
            Settings::default().music_note_color_scheme,
            MusicNoteColorScheme::Fifths
        );
        for scheme in [
            MusicNoteColorScheme::Fifths,
            MusicNoteColorScheme::Chromatic,
        ] {
            let mut live = Settings {
                music_note_color_scheme: scheme,
                ..Settings::default()
            };
            let restored: Settings =
                serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
            assert_eq!(restored.music_note_color_scheme, scheme);
            let mut stale_draft = Settings {
                music_note_color_scheme: if scheme == MusicNoteColorScheme::Fifths {
                    MusicNoteColorScheme::Chromatic
                } else {
                    MusicNoteColorScheme::Fifths
                },
                ..Settings::default()
            };
            stale_draft.overwrite_non_preferences_from(&mut live);
            assert_eq!(stale_draft.music_note_color_scheme, scheme);
        }
    }

    #[test]
    fn rating_view_sort_defaults_roundtrips_and_survives_preferences_merge() {
        use crate::rating_view::RatingViewSort;

        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.rating_view_sort, RatingViewSort::RatedAtDesc);
        assert_eq!(
            Settings::default().rating_view_sort,
            RatingViewSort::RatedAtDesc
        );

        let mut live = Settings::default();
        live.rating_view_sort = RatingViewSort::Normal(SortOrder::DateAsc);
        live.sort_order = SortOrder::FileName;
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
        assert_eq!(
            restored.rating_view_sort,
            RatingViewSort::Normal(SortOrder::DateAsc)
        );
        assert_eq!(restored.sort_order, SortOrder::FileName);

        let mut stale_draft = Settings::default();
        stale_draft.overwrite_non_preferences_from(&mut live);
        assert_eq!(
            stale_draft.rating_view_sort,
            RatingViewSort::Normal(SortOrder::DateAsc)
        );
    }

    #[test]
    fn tag_view_sort_defaults_roundtrips_and_survives_preferences_merge() {
        use crate::tag_view::TagViewSort;

        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.tag_view_sort, TagViewSort::PathOrder);
        assert_eq!(Settings::default().tag_view_sort, TagViewSort::PathOrder);
        assert!(missing.details_show_applied_at);
        assert!(missing.details_selection_bar_show_applied_at);
        assert_eq!(missing.details_applied_at_width, None);
        assert_eq!(missing.details_selection_bar_applied_at_width, None);

        for sort in [
            TagViewSort::PathOrder,
            TagViewSort::AppliedAtDesc,
            TagViewSort::AppliedAtAsc,
        ] {
            let mut live = Settings {
                sort_order: SortOrder::DateAsc,
                tag_view_sort: sort,
                details_applied_at_width: Some(171.0),
                details_show_applied_at: false,
                details_selection_bar_applied_at_width: Some(219.0),
                details_selection_bar_show_applied_at: false,
                ..Settings::default()
            };
            let restored: Settings =
                serde_json::from_value(serde_json::to_value(&live).unwrap()).unwrap();
            assert_eq!(restored.tag_view_sort, sort);
            assert_eq!(restored.sort_order, SortOrder::DateAsc);

            let mut draft = Settings::default();
            draft.overwrite_non_preferences_from(&mut live);
            assert_eq!(draft.tag_view_sort, sort);
            assert_eq!(draft.sort_order, SortOrder::DateAsc);
            assert_eq!(draft.details_applied_at_width, Some(171.0));
            assert!(!draft.details_show_applied_at);
            assert_eq!(draft.details_selection_bar_applied_at_width, Some(219.0));
            assert!(!draft.details_selection_bar_show_applied_at);
            assert_eq!(
                live.thumbnail_source_discovery_snapshot().tag_view_sort,
                sort
            );
        }
    }

    #[test]
    fn facet_tag_sort_defaults_roundtrips_and_survives_preferences_merge() {
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.facet_tag_sort, FacetTagSort::Name);
        assert_eq!(Settings::default().facet_tag_sort, FacetTagSort::Name);

        for sort in [FacetTagSort::Name, FacetTagSort::Count] {
            let mut live = Settings {
                facet_tag_sort: sort,
                ..Settings::default()
            };
            live.facet_filter.tags.insert("selected".into());
            let restored: Settings =
                serde_json::from_value(serde_json::to_value(&live).unwrap()).unwrap();
            assert_eq!(restored.facet_tag_sort, sort);
            assert_eq!(restored.facet_filter, live.facet_filter);

            let mut draft = Settings {
                facet_tag_sort: if sort == FacetTagSort::Name {
                    FacetTagSort::Count
                } else {
                    FacetTagSort::Name
                },
                ..Settings::default()
            };
            draft.overwrite_non_preferences_from(&mut live);
            assert_eq!(draft.facet_tag_sort, sort);
            assert_eq!(draft.facet_filter, live.facet_filter);
        }
    }

    #[test]
    fn always_on_top_defaults_off_roundtrips_and_survives_preferences_merge() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.always_on_top);
        assert_eq!(viewer_window_level(false), egui::WindowLevel::Normal);
        assert_eq!(viewer_window_level(true), egui::WindowLevel::AlwaysOnTop);

        let mut live = Settings {
            always_on_top: true,
            ..Settings::default()
        };
        let saved = serde_json::to_string(&live).unwrap();
        assert!(
            serde_json::from_str::<Settings>(&saved)
                .unwrap()
                .always_on_top
        );
        let mut draft = Settings::default();
        draft.overwrite_non_preferences_from(&mut live);
        assert!(draft.always_on_top);

        let mut previous =
            egui::ViewportBuilder::default().with_window_level(viewer_window_level(false));
        let (commands, _) = previous
            .patch(egui::ViewportBuilder::default().with_window_level(viewer_window_level(true)));
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            commands[0],
            egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop)
        ));
    }

    #[test]
    fn page_alone_key_action_writes_opposite_effective_value() {
        assert!(!Settings::default().page_after_cover_alone_enabled);
        assert!(!Settings::default().last_page_alone_enabled);
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.page_after_cover_alone_enabled);
        assert!(!legacy.last_page_alone_enabled);
        for global in [false, true] {
            let selected = PageAlonePreference::FollowGlobal.toggled(global);
            assert_eq!(
                selected,
                if global {
                    PageAlonePreference::Off
                } else {
                    PageAlonePreference::On
                }
            );
            assert_eq!(selected.effective(global), !global);
        }
        assert_eq!(
            PageAlonePreference::On.toggled(false),
            PageAlonePreference::Off
        );
        assert_eq!(
            PageAlonePreference::Off.toggled(true),
            PageAlonePreference::On
        );
    }

    /// ゲームパッドの有効/無効は既定 true。設定を知らない頃のファイルを読んでも、
    /// 既存利用者のパッドを黙って切らない。
    #[test]
    fn the_gamepad_stays_enabled_unless_it_was_turned_off_on_purpose() {
        assert!(Settings::default().gamepad_enabled);

        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(
            missing.gamepad_enabled,
            "この設定を知らない頃のファイルでも、パッドは有効のまま"
        );

        let turned_off: Settings = serde_json::from_str(r#"{"gamepad_enabled":false}"#).unwrap();
        assert!(!turned_off.gamepad_enabled);
        let round_tripped: Settings =
            serde_json::from_str(&serde_json::to_string(&turned_off).unwrap()).unwrap();
        assert!(!round_tripped.gamepad_enabled, "切った状態は次回も残る");
    }

    #[test]
    fn sns_split_settings_have_stable_defaults() {
        let defaults = Settings::default();
        assert_eq!(defaults.sns_split_target.as_deref(), Some("x"));
        assert_eq!(defaults.sns_split_count, 2);
        assert_eq!(defaults.sns_split_seam_permille, 17);
        assert_eq!(defaults.sns_split_frame_ratio.as_deref(), Some("free"));

        let missing_fields: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing_fields.sns_split_target.as_deref(), Some("x"));
        assert_eq!(missing_fields.sns_split_count, 2);
        assert_eq!(missing_fields.sns_split_seam_permille, 17);
        assert_eq!(
            missing_fields.sns_split_frame_ratio.as_deref(),
            Some("free")
        );
    }

    #[test]
    fn sns_split_settings_round_trip_every_panel_selection() {
        let mut saved = Settings::default();
        saved.sns_split_target = Some(
            crate::sns_split::SnsTarget::Instagram
                .stable_key()
                .to_owned(),
        );
        saved.sns_split_count = 4;
        saved.sns_split_seam_permille = 100;
        saved.sns_split_frame_ratio = Some("4:5".to_owned());

        let mut restored: Settings =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        restored.sanitize();
        assert_eq!(restored.sns_split_target.as_deref(), Some("instagram"));
        assert_eq!(restored.sns_split_count, 4);
        assert_eq!(restored.sns_split_seam_permille, 100);
        assert_eq!(restored.sns_split_frame_ratio.as_deref(), Some("4:5"));
    }

    #[test]
    fn sns_split_saved_counts_preserve_valid_values_and_clamp_at_twenty() {
        for input in [4, 20, 21, u8::MAX] {
            let saved = Settings {
                sns_split_count: input,
                ..Settings::default()
            };
            let mut restored: Settings =
                serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            restored.sanitize();
            assert_eq!(restored.sns_split_count, input.min(20));
        }
    }

    #[test]
    fn sns_split_settings_sanitize_unknown_keys_and_out_of_range_numbers() {
        let mut below_minimum: Settings = serde_json::from_str(
            r#"{"sns_split_target":"future-service","sns_split_count":0,"sns_split_seam_permille":65535,"sns_split_frame_ratio":"future-ratio"}"#,
        )
        .unwrap();
        below_minimum.sanitize();
        assert_eq!(below_minimum.sns_split_target.as_deref(), Some("x"));
        assert_eq!(below_minimum.sns_split_count, crate::sns_split::MIN_COUNT);
        assert_eq!(
            below_minimum.sns_split_seam_permille,
            crate::sns_split::MAX_SEAM_PERMILLE
        );
        assert_eq!(below_minimum.sns_split_frame_ratio.as_deref(), Some("free"));

        below_minimum.sns_split_target = Some("instagram".to_owned());
        below_minimum.sns_split_count = u8::MAX;
        below_minimum.sns_split_seam_permille = 0;
        below_minimum.sns_split_frame_ratio = Some("1:1".to_owned());
        below_minimum.sanitize();
        assert_eq!(below_minimum.sns_split_target.as_deref(), Some("instagram"));
        assert_eq!(below_minimum.sns_split_count, crate::sns_split::MAX_COUNT);
        assert_eq!(below_minimum.sns_split_seam_permille, 0);
        assert_eq!(below_minimum.sns_split_frame_ratio.as_deref(), Some("1:1"));

        for key in ["free", "3:4", "4:5", "1:1"] {
            let mut settings = Settings {
                sns_split_frame_ratio: Some(key.to_owned()),
                ..Settings::default()
            };
            settings.sanitize();
            assert_eq!(settings.sns_split_frame_ratio.as_deref(), Some(key));
        }
        for invalid in [None, Some(String::new()), Some("future-ratio".to_owned())] {
            let mut settings = Settings {
                sns_split_frame_ratio: invalid,
                ..Settings::default()
            };
            settings.sanitize();
            assert_eq!(settings.sns_split_frame_ratio.as_deref(), Some("free"));
        }
    }

    #[test]
    fn preferences_ok_preserves_live_sns_split_selection() {
        let mut edited = Settings::default();
        let mut live = Settings::default();
        live.sns_split_target = Some("instagram".to_owned());
        live.sns_split_count = 4;
        live.sns_split_seam_permille = 100;
        live.sns_split_frame_ratio = Some("3:4".to_owned());

        edited.overwrite_non_preferences_from(&mut live);

        assert_eq!(edited.sns_split_target.as_deref(), Some("instagram"));
        assert_eq!(edited.sns_split_count, 4);
        assert_eq!(edited.sns_split_seam_permille, 100);
        assert_eq!(edited.sns_split_frame_ratio.as_deref(), Some("3:4"));
    }

    /// **モードと読み順は互いの逆向きでなければならない。**
    ///
    /// 方向 → モードだけが分割を扱い、モード → 方向が素通りしていたため、横長分割を
    /// 選んでも綴じ方向が付いてこず、**分割の左右とページ送りの左右が食い違った**
    /// (2026-08-26 の実機報告)。片方に variant を足したらここが落ちる。
    #[test]
    fn a_spread_mode_and_its_reading_direction_stay_each_other_s_inverse() {
        for &mode in SpreadMode::all() {
            let Some(direction) = mode.reading_direction() else {
                // 読み順を持たないモードは、方向を変えても動かない。
                assert_eq!(mode.with_reading_direction(ReadingDirection::Ltr), mode);
                assert_eq!(mode.with_reading_direction(ReadingDirection::Rtl), mode);
                continue;
            };
            // 自分の方向を渡しても変わらない。
            assert_eq!(mode.with_reading_direction(direction), mode, "{mode:?}");
            // 反転させると相方になり、その相方は反転後の方向を返す。
            let flipped = mode.with_reading_direction(direction.next());
            assert_ne!(flipped, mode, "{mode:?}");
            assert_eq!(
                flipped.reading_direction(),
                Some(direction.next()),
                "{mode:?}"
            );
            // 元へ戻る。
            assert_eq!(flipped.with_reading_direction(direction), mode, "{mode:?}");
        }

        // ペア並び順は分割を含まない。2 つの問いを取り違えない。
        assert!(!SpreadMode::SplitRtl.is_rtl());
    }

    #[test]
    fn still_and_video_seek_display_settings_have_compatible_defaults_and_round_trip() {
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(!loaded.still_seek_strip_locked);
        assert!(!loaded.still_seek_strip_visible);
        assert_eq!(loaded.still_seek_strip_height, StillSeekStripHeight::Large);
        assert_eq!(
            loaded.still_seek_strip_height_values,
            StillSeekStripHeightValues::default()
        );
        assert_eq!(
            loaded.still_seek_hover_preview_mode,
            StillSeekHoverPreviewMode::Always
        );
        assert_eq!(
            loaded.still_seek_bar_with_strip,
            StillSeekBarWithStrip::Show
        );
        assert_eq!(
            loaded.video_seek_hover_preview_mode,
            VideoSeekHoverPreviewMode::Always
        );
        assert_eq!(
            loaded.video_seek_bar_with_strip,
            VideoSeekBarWithStrip::Show
        );

        let mut settings = Settings::default();
        settings.still_seek_strip_visible = true;
        settings.still_seek_hover_preview_mode = StillSeekHoverPreviewMode::Never;
        settings.video_seek_bar_with_strip = VideoSeekBarWithStrip::Hide;
        let stored = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&stored).unwrap();
        assert!(restored.still_seek_strip_visible);
        assert_eq!(
            restored.still_seek_hover_preview_mode,
            StillSeekHoverPreviewMode::Never
        );
        assert_eq!(
            restored.video_seek_bar_with_strip,
            VideoSeekBarWithStrip::Hide
        );
    }

    #[test]
    fn seek_preview_sizes_default_and_round_trip_independently() {
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.still_seek_preview_size, StillSeekPreviewSize::Large);
        assert_eq!(missing.video_seek_preview_size, VideoSeekPreviewSize::Large);
        assert_eq!(
            missing.still_seek_preview_size_values,
            StillSeekPreviewSizeValues::default()
        );
        assert_eq!(
            missing.video_seek_preview_size_values,
            VideoSeekPreviewSizeValues::default()
        );
        for still in StillSeekPreviewSize::ALL {
            for video in VideoSeekPreviewSize::ALL {
                let mut settings = Settings::default();
                settings.still_seek_preview_size = still;
                settings.video_seek_preview_size = video;
                settings.still_seek_preview_size_values.small = 123;
                settings.video_seek_preview_size_values.maximum = 800;
                let stored = serde_json::to_value(&settings).unwrap();
                let loaded: Settings = serde_json::from_value(stored).unwrap();
                assert_eq!(loaded.still_seek_preview_size, still);
                assert_eq!(loaded.video_seek_preview_size, video);
                assert_eq!(loaded.still_seek_preview_size_values.small, 123);
                assert_eq!(loaded.video_seek_preview_size_values.maximum, 800);
            }
        }
        let partial: Settings = serde_json::from_str(
            r#"{"still_seek_preview_size_values":{"small":250},"video_seek_preview_size_values":{"maximum":900}}"#,
        ).unwrap();
        assert_eq!(partial.still_seek_preview_size_values.small, 250);
        assert_eq!(partial.still_seek_preview_size_values.large, 180);
        assert_eq!(partial.video_seek_preview_size_values.maximum, 900);
        assert_eq!(partial.video_seek_preview_size_values.large, 352);
        let mut out_of_range = partial;
        out_of_range.still_seek_preview_size_values.smallest = 1;
        out_of_range.video_seek_preview_size_values.maximum = 9999;
        assert_eq!(
            out_of_range
                .still_seek_preview_size_values
                .points(StillSeekPreviewSize::Smallest),
            STILL_SEEK_PREVIEW_HEIGHT_MIN_POINTS as f32
        );
        assert_eq!(
            out_of_range
                .video_seek_preview_size_values
                .points(VideoSeekPreviewSize::Maximum),
            VIDEO_SEEK_PREVIEW_WIDTH_MAX_POINTS as f32
        );
        assert_eq!(out_of_range.still_seek_preview_size_values.smallest, 1);
        assert_eq!(out_of_range.video_seek_preview_size_values.maximum, 9999);
        assert!(
            serde_json::from_str::<Settings>(r#"{"video_seek_preview_size":"future_size"}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<Settings>(r#"{"still_seek_preview_size":"future_size"}"#)
                .is_err()
        );
    }

    #[test]
    fn still_seek_strip_height_preserves_legacy_names_and_resolves_independent_values() {
        let mut settings: Settings = serde_json::from_str(
            r#"{"still_seek_strip_height":"smallest","still_seek_strip_height_values":{"smallest":1,"small":47,"medium":73,"large":105,"maximum":999}}"#,
        )
        .unwrap();
        assert_eq!(
            settings.still_seek_strip_height,
            StillSeekStripHeight::Smallest
        );
        assert_eq!(
            settings
                .still_seek_strip_height_values
                .points(settings.still_seek_strip_height),
            STILL_SEEK_STRIP_HEIGHT_MIN_POINTS as f32
        );
        assert_eq!(
            settings
                .still_seek_strip_height_values
                .points(StillSeekStripHeight::Maximum),
            STILL_SEEK_STRIP_HEIGHT_MAX_POINTS as f32
        );

        settings.sanitize();
        let stored = serde_json::to_value(&settings).unwrap();
        assert_eq!(stored["still_seek_strip_height"], "smallest");
        assert_eq!(stored["still_seek_strip_height_values"]["smallest"], 1);
        assert_eq!(stored["still_seek_strip_height_values"]["maximum"], 999);

        for (saved, expected) in [
            ("large", StillSeekStripHeight::Large),
            ("medium", StillSeekStripHeight::Medium),
            ("small", StillSeekStripHeight::Small),
            ("smallest", StillSeekStripHeight::Smallest),
            ("maximum", StillSeekStripHeight::Maximum),
        ] {
            let parsed: Settings = serde_json::from_value(serde_json::json!({
                "still_seek_strip_height": saved
            }))
            .unwrap();
            assert_eq!(parsed.still_seek_strip_height, expected);
        }

        let non_monotonic: Settings = serde_json::from_str(
            r#"{"still_seek_strip_height":"small","still_seek_strip_height_values":{"smallest":36,"small":200,"medium":72,"large":40,"maximum":144}}"#,
        )
        .unwrap();
        assert_eq!(
            non_monotonic
                .still_seek_strip_height_values
                .points(StillSeekStripHeight::Small),
            200.0
        );
        assert_eq!(
            non_monotonic
                .still_seek_strip_height_values
                .points(StillSeekStripHeight::Large),
            40.0
        );

        let partial: Settings =
            serde_json::from_str(r#"{"still_seek_strip_height_values":{"maximum":180}}"#).unwrap();
        assert_eq!(partial.still_seek_strip_height_values.maximum, 180);
        assert_eq!(
            partial.still_seek_strip_height_values.smallest,
            STILL_SEEK_STRIP_HEIGHT_SMALLEST_DEFAULT_POINTS
        );
        assert_eq!(
            partial.still_seek_strip_height_values.large,
            STILL_SEEK_STRIP_HEIGHT_LARGE_DEFAULT_POINTS
        );
    }

    #[test]
    fn still_seek_strip_height_unknown_value_keeps_strict_settings_protection() {
        assert!(
            serde_json::from_str::<Settings>(
                r#"{"still_seek_strip_height":"future_height","video_seek_strip_height":"smallest"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn seek_display_policies_treat_only_thumbnail_strips_as_suppression_input() {
        assert!(StillSeekHoverPreviewMode::Always.is_visible(true));
        assert!(!StillSeekHoverPreviewMode::HideWithThumbnailStrip.is_visible(true));
        assert!(StillSeekHoverPreviewMode::HideWithThumbnailStrip.is_visible(false));
        assert!(!StillSeekHoverPreviewMode::Never.is_visible(false));
        assert!(!StillSeekBarWithStrip::Hide.is_visible(true));
        assert!(StillSeekBarWithStrip::Hide.is_visible(false));
        assert!(!VideoSeekHoverPreviewMode::HideWithThumbnailStrip.is_visible(true));
        assert!(VideoSeekHoverPreviewMode::HideWithThumbnailStrip.is_visible(false));
        assert!(!VideoSeekBarWithStrip::Hide.is_visible(true));
        assert!(VideoSeekBarWithStrip::Hide.is_visible(false));
    }

    #[test]
    fn video_seek_strip_state_defaults_closed_and_round_trips_with_explicit_last_choice() {
        assert_eq!(
            Settings::default().video_seek_strip_state,
            VideoSeekStripState::None
        );
        assert_eq!(
            Settings::default().video_seek_strip_last_choice,
            VideoSeekStripMode::Thumbnails
        );
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(loaded.video_seek_strip_state, VideoSeekStripState::None);
        assert_eq!(
            loaded.video_seek_strip_last_choice,
            VideoSeekStripMode::Thumbnails
        );

        let mut settings = Settings::default();
        settings.video_seek_strip_state = VideoSeekStripState::Waveform;
        settings.video_seek_strip_last_choice = VideoSeekStripMode::Waveform;
        let stored = serde_json::to_value(settings).unwrap();
        assert_eq!(stored["video_seek_strip_state"], "waveform");
        assert_eq!(stored["video_seek_strip_last_choice"], "waveform");
        assert!(stored.get("video_seek_strip_mode").is_none());
        let loaded: Settings = serde_json::from_value(stored).unwrap();
        assert_eq!(loaded.video_seek_strip_state, VideoSeekStripState::Waveform);
        assert_eq!(
            loaded.video_seek_strip_last_choice,
            VideoSeekStripMode::Waveform
        );
    }

    /// 表示範囲・高さ・段階別の実寸・巡回対象は保存され、既定は従来の見え方のまま。
    #[test]
    fn video_seek_strip_span_height_and_cycle_round_trip_with_the_shipped_defaults() {
        use crate::video::seek_strip_layout::{
            SeekStripHeight, SeekStripHeightValues, SeekStripSpan,
            VIDEO_SEEK_STRIP_HEIGHT_LARGE_DEFAULT_POINTS,
            VIDEO_SEEK_STRIP_HEIGHT_MAXIMUM_DEFAULT_POINTS,
            VIDEO_SEEK_STRIP_HEIGHT_SMALLEST_DEFAULT_POINTS,
        };

        // 既定は出荷済みの見え方 (周辺表示・大) で、更新しても見た目が変わらない。
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(loaded.video_seek_strip_span, SeekStripSpan::Window);
        assert_eq!(loaded.video_seek_strip_height, SeekStripHeight::Large);
        assert_eq!(
            loaded.video_seek_strip_height_values,
            SeekStripHeightValues::default()
        );
        assert_eq!(
            loaded.video_seek_strip_cycle,
            crate::video::seek_strip_layout::SeekStripCycleSet::default()
        );

        let mut settings = Settings::default();
        settings.video_seek_strip_span = SeekStripSpan::Whole;
        settings.video_seek_strip_height = SeekStripHeight::Smallest;
        settings.video_seek_strip_height_values.maximum = 288;
        settings.video_seek_strip_height_values.large = 96;
        settings.video_seek_strip_cycle.waveform_whole = false;
        let stored = serde_json::to_value(settings).unwrap();
        assert_eq!(stored["video_seek_strip_span"], "whole");
        assert_eq!(stored["video_seek_strip_height"], "smallest");
        assert_eq!(stored["video_seek_strip_height_values"]["maximum"], 288);
        assert_eq!(stored["video_seek_strip_height_values"]["large"], 96);
        assert_eq!(stored["video_seek_strip_cycle"]["waveform_whole"], false);

        let loaded: Settings = serde_json::from_value(stored).unwrap();
        assert_eq!(loaded.video_seek_strip_span, SeekStripSpan::Whole);
        assert_eq!(loaded.video_seek_strip_height, SeekStripHeight::Smallest);
        assert_eq!(loaded.video_seek_strip_height_values.maximum, 288);
        assert_eq!(loaded.video_seek_strip_height_values.large, 96);
        assert!(!loaded.video_seek_strip_cycle.waveform_whole);
        assert!(loaded.video_seek_strip_cycle.thumbnails_window);

        // 保存値は丸めず、解決時だけ 36..=320 に制限する。項目欠落は段階別既定値。
        let loaded: Settings = serde_json::from_str(
            r#"{"video_seek_strip_height":"maximum","video_seek_strip_height_values":{"maximum":999,"smallest":1}}"#,
        )
        .unwrap();
        assert_eq!(loaded.video_seek_strip_height_values.maximum, 999);
        assert_eq!(loaded.video_seek_strip_height_values.smallest, 1);
        assert_eq!(
            loaded
                .video_seek_strip_height_values
                .points(SeekStripHeight::Maximum),
            320.0
        );
        assert_eq!(
            loaded
                .video_seek_strip_height_values
                .points(SeekStripHeight::Smallest),
            36.0
        );
        assert_eq!(
            loaded.video_seek_strip_height_values.large,
            VIDEO_SEEK_STRIP_HEIGHT_LARGE_DEFAULT_POINTS
        );
        assert_eq!(
            SeekStripHeightValues::default().maximum,
            VIDEO_SEEK_STRIP_HEIGHT_MAXIMUM_DEFAULT_POINTS
        );
        assert_eq!(
            SeekStripHeightValues::default().smallest,
            VIDEO_SEEK_STRIP_HEIGHT_SMALLEST_DEFAULT_POINTS
        );
    }

    #[test]
    fn video_seek_strip_height_unknown_value_keeps_strict_settings_protection() {
        assert!(
            serde_json::from_str::<Settings>(
                r#"{"video_seek_strip_height":"future_height","still_seek_strip_height":"smallest"}"#
            )
            .is_err()
        );
    }

    /// 巡回対象を全部外した設定は読み込みで既定へ戻す。そのままだと `Shift+S` が
    /// 「非表示 → 非表示」になり、キーが無反応になる。
    #[test]
    fn sanitize_restores_a_seek_strip_cycle_that_has_nothing_left_in_it() {
        let mut settings = Settings::default();
        settings.video_seek_strip_cycle = crate::video::seek_strip_layout::SeekStripCycleSet {
            thumbnails_window: false,
            thumbnails_whole: false,
            waveform_window: false,
            waveform_whole: false,
        };
        settings.sanitize();
        assert!(settings.video_seek_strip_cycle.thumbnails_window);

        // 1 つでも残っていれば、その選択をそのまま尊重する。
        let mut settings = Settings::default();
        settings.video_seek_strip_cycle = crate::video::seek_strip_layout::SeekStripCycleSet {
            thumbnails_window: false,
            thumbnails_whole: false,
            waveform_window: false,
            waveform_whole: true,
        };
        settings.sanitize();
        assert!(!settings.video_seek_strip_cycle.thumbnails_window);
        assert!(settings.video_seek_strip_cycle.waveform_whole);
    }

    #[test]
    fn video_seek_strip_three_state_cycle_and_last_choice_restore_are_pure() {
        assert_eq!(
            VideoSeekStripState::None.cycle(),
            VideoSeekStripState::Thumbnails
        );
        assert_eq!(
            VideoSeekStripState::Thumbnails.cycle(),
            VideoSeekStripState::Waveform
        );
        assert_eq!(
            VideoSeekStripState::Waveform.cycle(),
            VideoSeekStripState::None
        );

        let last = VideoSeekStripState::Waveform.last_choice(VideoSeekStripMode::Thumbnails);
        assert_eq!(last, VideoSeekStripMode::Waveform);
        assert_eq!(
            VideoSeekStripState::None.last_choice(last),
            VideoSeekStripMode::Waveform
        );
        assert_eq!(
            VideoSeekStripState::restore(last),
            VideoSeekStripState::Waveform
        );
        assert_eq!(
            VideoSeekStripState::None.toggle(last),
            VideoSeekStripState::Waveform
        );
        assert_eq!(
            VideoSeekStripState::Thumbnails.toggle(last),
            VideoSeekStripState::None
        );
        assert_eq!(
            VideoSeekStripState::Waveform.toggle(last),
            VideoSeekStripState::None
        );
    }

    #[test]
    fn increment_four_mode_migrates_to_last_choice_without_opening_the_strip() {
        let loaded: Settings =
            serde_json::from_str("{\"video_seek_strip_mode\":\"waveform\"}").unwrap();
        assert_eq!(loaded.video_seek_strip_state, VideoSeekStripState::None);
        assert_eq!(
            loaded.video_seek_strip_last_choice,
            VideoSeekStripMode::Waveform
        );
    }

    #[test]
    fn sanitize_keeps_active_seek_strip_state_as_the_explicit_restore_choice() {
        let mut settings = Settings::default();
        settings.video_seek_strip_state = VideoSeekStripState::Waveform;
        settings.video_seek_strip_last_choice = VideoSeekStripMode::Thumbnails;
        settings.sanitize();
        assert_eq!(
            settings.video_seek_strip_last_choice,
            VideoSeekStripMode::Waveform
        );
    }

    #[test]
    fn recycle_bin_delete_confirmation_skip_defaults_off_and_round_trips() {
        assert!(!Settings::default().skip_recycle_bin_delete_confirmation);
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(!loaded.skip_recycle_bin_delete_confirmation);

        let mut settings = Settings::default();
        settings.skip_recycle_bin_delete_confirmation = true;
        let loaded: Settings =
            serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
        assert!(loaded.skip_recycle_bin_delete_confirmation);
    }

    #[test]
    fn windows_context_menu_inline_defaults_off_and_round_trips() {
        assert!(!Settings::default().show_windows_context_menu_inline);
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(!loaded.show_windows_context_menu_inline);

        let mut settings = Settings::default();
        settings.show_windows_context_menu_inline = true;
        let loaded: Settings =
            serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
        assert!(loaded.show_windows_context_menu_inline);
    }

    #[test]
    fn edit_restore_prompt_defaults_on_when_missing() {
        assert!(Settings::default().edit_restore_prompt_enabled);
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(loaded.edit_restore_prompt_enabled);
    }

    #[test]
    fn pdf_worker_count_defaults_and_clamps_supported_range() {
        assert_eq!(Settings::default().pdf_worker_count, 5);
        assert_eq!(clamp_pdf_worker_count(0), 3);
        assert_eq!(clamp_pdf_worker_count(2), 3);
        assert_eq!(clamp_pdf_worker_count(3), 3);
        assert_eq!(clamp_pdf_worker_count(5), 5);
        assert_eq!(clamp_pdf_worker_count(10), 10);
        assert_eq!(clamp_pdf_worker_count(11), 10);
        assert_eq!(clamp_pdf_worker_count(u32::MAX), 10);

        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(loaded.pdf_worker_count, 5);
    }

    #[test]
    fn remote_video_streaming_defaults_and_enum_storage_are_stable() {
        let settings = Settings::default();
        assert!(!settings.remote_service_enabled);
        assert!(settings.remote_video_streaming_enabled);
        assert_eq!(settings.remote_video_encoder, RemoteVideoEncoder::Auto);
        assert_eq!(
            settings.remote_video_quality_default,
            RemoteVideoQuality::Standard
        );
        assert_eq!(settings.remote_video_segment_window, 30);
        assert!(settings.remote_video_mute_local_output);
        assert!(settings.remote_video_hide_local_output);
        assert_eq!(
            serde_json::to_value(RemoteVideoEncoder::Nvenc).unwrap(),
            serde_json::Value::String("Nvenc".to_owned())
        );
        assert_eq!(
            serde_json::to_value(RemoteVideoQuality::High).unwrap(),
            serde_json::Value::String("High".to_owned())
        );
    }

    fn assert_f32_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1.0e-6,
            "actual={actual} expected={expected}"
        );
    }

    fn assert_selection_bar_columns_match_details(settings: &Settings) {
        assert_eq!(
            settings.details_selection_bar_column_order,
            settings.details_column_order
        );
        assert_eq!(
            settings.details_selection_bar_column_widths,
            settings.details_column_widths
        );
        assert_eq!(
            settings.details_selection_bar_rated_at_width,
            settings.details_rated_at_width
        );
        assert_eq!(
            settings.details_selection_bar_applied_at_width,
            settings.details_applied_at_width
        );
        assert_eq!(
            settings.details_selection_bar_show_applied_at,
            settings.details_show_applied_at
        );
        assert_eq!(
            settings.details_selection_bar_show_preview,
            settings.details_show_preview
        );
        assert_eq!(
            settings.details_selection_bar_show_rating,
            settings.details_show_rating
        );
        assert_eq!(
            settings.details_selection_bar_show_rated_at,
            settings.details_show_rated_at
        );
        assert_eq!(
            settings.details_selection_bar_show_tags,
            settings.details_show_tags
        );
        assert_eq!(
            settings.details_selection_bar_show_kind,
            settings.details_show_kind
        );
        assert_eq!(
            settings.details_selection_bar_show_page_count,
            settings.details_show_page_count
        );
        assert_eq!(
            settings.details_selection_bar_show_place,
            settings.details_show_place
        );
        assert_eq!(
            settings.details_selection_bar_show_size,
            settings.details_show_size
        );
        assert_eq!(
            settings.details_selection_bar_show_modified,
            settings.details_show_modified
        );
        assert_eq!(
            settings.details_selection_bar_show_created,
            settings.details_show_created
        );
        assert_eq!(
            settings.details_selection_bar_show_state,
            settings.details_show_state
        );
        assert_eq!(
            settings.details_selection_bar_show_image_dimensions,
            settings.details_show_image_dimensions
        );
        assert_eq!(
            settings.details_selection_bar_show_video_duration,
            settings.details_show_video_duration
        );
        assert_eq!(
            settings.details_selection_bar_show_video_dimensions,
            settings.details_show_video_dimensions
        );
        assert_eq!(
            settings.details_selection_bar_show_video_codec,
            settings.details_show_video_codec
        );
        assert_eq!(
            settings.details_selection_bar_name_width_auto,
            settings.details_name_width_auto
        );
        assert_f32_close(
            settings.details_selection_bar_name_width,
            settings.details_name_width,
        );
    }

    fn selection_bar_data_value(settings: &Settings) -> serde_json::Value {
        let mut object = serde_json::to_value(settings)
            .unwrap()
            .as_object()
            .unwrap()
            .clone();
        object.retain(|key, _| {
            key.starts_with("details_selection_bar_") && key != "details_selection_bar_mode"
        });
        serde_json::Value::Object(object)
    }

    #[test]
    fn ui_scale_defaults_to_one_and_missing_field_uses_default() {
        assert_f32_close(Settings::default().ui_scale_factor, 1.0);
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_f32_close(loaded.ui_scale_factor, 1.0);
    }

    #[test]
    fn ui_font_defaults_and_round_trips_collection_face() {
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(loaded.ui_font, UiFontSettings::default());

        let value = UiFontSettings {
            selection: UiFontSelection::Face {
                display_name: "Meiryo Bold".to_string(),
                path: PathBuf::from(r"C:\Windows\Fonts\meiryob.ttc"),
                face_index: 2,
                post_script_name: "Meiryo-Bold".to_string(),
            },
            vertical_adjust: 1.25,
        };
        let json = serde_json::to_string(&value).unwrap();
        let restored: UiFontSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, value);
    }

    #[test]
    fn ui_font_sanitize_repairs_invalid_selection_and_adjustment() {
        let mut settings = UiFontSettings {
            selection: UiFontSelection::Face {
                display_name: "  ".to_string(),
                path: PathBuf::from("font.exe"),
                face_index: 99,
                post_script_name: String::new(),
            },
            vertical_adjust: f32::INFINITY,
        };
        settings.sanitize();
        assert_eq!(settings, UiFontSettings::default());

        settings.vertical_adjust = 100.0;
        settings.sanitize();
        assert_f32_close(settings.vertical_adjust, UI_FONT_VERTICAL_ADJUST_MAX);
    }

    #[test]
    fn ui_font_source_identity_ignores_display_metadata() {
        let old = UiFontSelection::Face {
            display_name: "Noto Sans JP".to_string(),
            path: PathBuf::from(r"C:\Windows\Fonts\NotoSansJP-Medium.otf"),
            face_index: 0,
            post_script_name: String::new(),
        };
        let relabeled = UiFontSelection::Face {
            display_name: "Noto Sans JP (Medium)".to_string(),
            path: PathBuf::from(r"c:\windows\fonts\NotoSansJP-Medium.otf"),
            face_index: 0,
            post_script_name: "NotoSansJP-Medium".to_string(),
        };
        let other_face = UiFontSelection::Face {
            display_name: "Noto Sans JP (Medium)".to_string(),
            path: PathBuf::from(r"c:\windows\fonts\NotoSansJP-Medium.otf"),
            face_index: 1,
            post_script_name: "NotoSansJP-Medium".to_string(),
        };

        assert!(old.same_source_face(&relabeled));
        assert!(!old.same_source_face(&other_face));
        assert!(!old.same_source_face(&UiFontSelection::Default));
    }

    #[test]
    fn ui_scale_normalizes_to_supported_range_and_steps() {
        for (input, expected) in [
            (0.1, 0.5),
            (0.54, 0.5),
            (0.56, 0.6),
            (1.04, 1.0),
            (1.06, 1.1),
            (2.4, 2.0),
            (f32::NAN, 1.0),
            (f32::INFINITY, 1.0),
        ] {
            assert_f32_close(normalize_ui_scale_factor(input), expected);
        }

        let mut settings = Settings::default();
        settings.ui_scale_factor = 1.46;
        settings.sanitize();
        assert_f32_close(settings.ui_scale_factor, 1.5);
    }

    #[test]
    fn ui_scale_steps_cover_fifty_through_two_hundred_percent() {
        let steps: Vec<_> = ui_scale_factor_steps().collect();
        assert_eq!(steps.len(), 16);
        assert_f32_close(steps[0], 0.5);
        assert_f32_close(steps[15], 2.0);
        for pair in steps.windows(2) {
            assert_f32_close(pair[1] - pair[0], 0.1);
        }
    }

    #[test]
    fn apply_ui_scale_sets_main_context_zoom_factor() {
        let ctx = egui::Context::default();
        let applied = apply_ui_scale_factor(&ctx, 1.46);
        assert_f32_close(applied, 1.5);
        ctx.begin_pass(egui::RawInput::default());
        let _ = ctx.end_pass().drop_without_applying_deltas();
        assert_f32_close(ctx.zoom_factor(), 1.5);
    }

    #[test]
    fn viewport_window_geometry_keeps_physical_size_across_ui_scale_and_dpi() {
        let intended_os_logical = 1600.0_f32;
        for native_ppp in [1.0_f32, 1.25, 1.5, 2.0] {
            let intended_physical = intended_os_logical * native_ppp;
            for ui_scale in [0.5_f32, 1.0, 1.5, 2.0] {
                let viewport_points =
                    window_geometry_to_viewport_points(intended_os_logical, ui_scale);
                let effective_ppp = native_ppp * ui_scale;
                assert!((viewport_points * effective_ppp - intended_physical).abs() < 1.0e-3);
                assert!(
                    (viewport_points_to_window_geometry(viewport_points, ui_scale)
                        - intended_os_logical)
                        .abs()
                        < 1.0e-3
                );
                assert!(
                    (native_pixels_per_point_from_effective(effective_ppp, ui_scale) - native_ppp)
                        .abs()
                        < 1.0e-3
                );
            }
        }
    }

    #[test]
    fn viewport_window_geometry_is_bit_identical_at_one_hundred_percent() {
        for value in [-1920.0_f32, 0.0, 720.5, 3840.0] {
            assert_eq!(
                window_geometry_to_viewport_points(value, 1.0).to_bits(),
                value.to_bits()
            );
            assert_eq!(
                viewport_points_to_window_geometry(value, 1.0).to_bits(),
                value.to_bits()
            );
        }
    }

    // -- Toolbar section order (v2.0.0 Phase 1) --

    #[test]
    fn toolbar_section_render_order_matches_build_flavor_without_changing_saved_order() {
        use ToolbarSectionId as TS;
        // 通常版の設定持込み、重複、将来の既定順にも同じ表示制約を適用する。
        let saved: Vec<TS> =
            serde_json::from_str(r#"["Tags","EffeTune","Cols","EffeTune","Unknown"]"#).unwrap();
        let original = saved.clone();
        for order in [&saved[..], &[][..], TS::default_order()] {
            let all = TS::ordered_with_fallback(order);
            let rendered = TS::render_order(order);
            assert!(rendered.contains(&TS::EffeTune));
            let expected = all.to_vec();
            assert_eq!(rendered, expected);
            assert!(!rendered.contains(&TS::Unknown));
            assert!(all.contains(&TS::EffeTune));
        }
        assert_eq!(saved, original);
        assert_eq!(serde_json::to_value(TS::EffeTune).unwrap(), "EffeTune");
    }

    #[test]
    fn toolbar_section_order_empty_is_default() {
        let got = ToolbarSectionId::ordered_with_fallback(&[]);
        assert_eq!(got, ToolbarSectionId::default_order().to_vec());
    }

    #[test]
    fn section1793_toolbar_drives_default_roundtrip_and_live_carry() {
        assert!(!Settings::default().show_toolbar_drives);
        assert!(
            !serde_json::from_str::<Settings>("{}")
                .unwrap()
                .show_toolbar_drives
        );
        for enabled in [true, false] {
            let mut live = Settings::default();
            live.show_toolbar_drives = enabled;
            let mut edited = live.preferences_snapshot();
            edited.show_toolbar_drives = !enabled;
            edited.overwrite_non_preferences_from(&mut live);
            let loaded: Settings =
                serde_json::from_value(serde_json::to_value(&edited).unwrap()).unwrap();
            assert_eq!(loaded.show_toolbar_drives, enabled);
        }
    }

    #[test]
    fn section1793_toolbar_drives_insert_before_saved_favorites_only() {
        use ToolbarSectionId as TS;
        let old_order: Vec<_> = TS::default_order()
            .iter()
            .copied()
            .filter(|id| *id != TS::Drives)
            .rev()
            .collect();
        let mut expected = old_order.clone();
        let favorites = expected.iter().position(|id| *id == TS::Favorites).unwrap();
        expected.insert(favorites, TS::Drives);
        assert_eq!(TS::ordered_with_fallback(&old_order), expected);
        assert_eq!(TS::ordered_with_fallback(&expected), expected);

        let corrupt = [TS::Tags, TS::Cols];
        let completed = TS::ordered_with_fallback(&corrupt);
        assert_eq!(&completed[..2], &corrupt);
        // 保存順に Favorites が無くても、補った Favorites の直前に入り、末尾は既定順の最後のまま。
        let favorites = completed
            .iter()
            .position(|id| *id == TS::Favorites)
            .unwrap();
        assert_eq!(completed[favorites - 1], TS::Drives);
        assert_eq!(completed.last(), TS::default_order().last());
        assert_eq!(completed.iter().filter(|&&id| id == TS::Drives).count(), 1);

        let explicit = [TS::Drives, TS::Tags, TS::Favorites];
        assert_eq!(&TS::ordered_with_fallback(&explicit)[..3], &explicit);
        let defaults = TS::default_order();
        let favorites = defaults.iter().position(|id| *id == TS::Favorites).unwrap();
        assert_eq!(defaults[favorites - 1], TS::Drives);
    }

    #[test]
    fn section1793_toolbar_drives_upgrade_preserves_row_owners_and_other_fallbacks() {
        use ToolbarSectionId as TS;
        let mut settings = Settings::default();
        settings.toolbar_section_order = TS::default_order()
            .iter()
            .copied()
            .filter(|id| *id != TS::Drives && *id != TS::Collections)
            .collect();
        settings.toolbar_section_new_row = vec![TS::Favorites, TS::Tags];
        let loaded: Settings =
            serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
        let upgraded = TS::ordered_with_fallback(&loaded.toolbar_section_order);
        assert_eq!(loaded.toolbar_section_new_row, [TS::Favorites, TS::Tags]);
        assert_eq!(upgraded.last(), Some(&TS::Collections));
        let without_new: Vec<_> = upgraded
            .into_iter()
            .filter(|id| *id != TS::Drives && *id != TS::Collections)
            .collect();
        assert_eq!(without_new, settings.toolbar_section_order);
    }

    #[test]
    fn toolbar_section_order_appends_missing_in_default_order() {
        // 保存順が一部だけ (Tags を先頭へ) でも、残りは既定順で末尾補完される。
        let saved = vec![ToolbarSectionId::Tags, ToolbarSectionId::Cols];
        let got = ToolbarSectionId::ordered_with_fallback(&saved);
        assert_eq!(got[0], ToolbarSectionId::Tags);
        assert_eq!(got[1], ToolbarSectionId::Cols);
        // 全セクションが過不足なく 1 回ずつ含まれる。
        assert_eq!(got.len(), ToolbarSectionId::default_order().len());
        for &id in ToolbarSectionId::default_order() {
            assert_eq!(
                got.iter().filter(|&&x| x == id).count(),
                1,
                "{id:?} は 1 回だけ含まれるべき"
            );
        }
    }

    #[test]
    fn toolbar_section_order_dedups_corrupt_duplicates() {
        let saved = vec![
            ToolbarSectionId::Cols,
            ToolbarSectionId::Cols,
            ToolbarSectionId::Cols,
        ];
        let got = ToolbarSectionId::ordered_with_fallback(&saved);
        assert_eq!(got.len(), ToolbarSectionId::default_order().len());
        assert_eq!(got[0], ToolbarSectionId::Cols);
        assert_eq!(
            got.iter().filter(|&&x| x == ToolbarSectionId::Cols).count(),
            1
        );
    }

    #[test]
    fn toolbar_section_order_drops_unknown_future_variants() {
        // 将来バージョンの未知セクションは描画順から除外される (forward-compat)。
        let saved = vec![
            ToolbarSectionId::Tags,
            ToolbarSectionId::Unknown,
            ToolbarSectionId::Cols,
        ];
        let got = ToolbarSectionId::ordered_with_fallback(&saved);
        assert!(
            !got.contains(&ToolbarSectionId::Unknown),
            "Unknown は除外されるべき"
        );
        assert_eq!(got.len(), ToolbarSectionId::default_order().len());
        assert_eq!(got[0], ToolbarSectionId::Tags);
        assert_eq!(got[1], ToolbarSectionId::Cols);
    }

    #[test]
    fn toolbar_section_id_deserializes_unknown_tolerantly() {
        // 旧バイナリ × 新データ: 未知の variant 名はエラーにならず Unknown になる。
        let v: Vec<ToolbarSectionId> =
            serde_json::from_str(r#"["Cols","FutureSection","Tags"]"#).unwrap();
        assert_eq!(
            v,
            vec![
                ToolbarSectionId::Cols,
                ToolbarSectionId::Unknown,
                ToolbarSectionId::Tags,
            ]
        );
        // P2c で未出荷の外部ツールセクションを撤去した後も、開発中に保存された順序は
        // 設定全体を読めなくせず、通常の未知セクションと同じく描画前に除外する。
        let removed: ToolbarSectionId = serde_json::from_str(r#""ExternalTools""#).unwrap();
        assert_eq!(removed, ToolbarSectionId::Unknown);
    }

    #[test]
    fn show_toolbar_cols_aspect_sort_default_true_when_missing() {
        // v2.0.0 で追加した表示フラグは、旧 settings JSON (フィールド無し) を読んだとき
        // `default_true` で true になる。false にすると既存ユーザーで列/比率/ソートが
        // 消える退行になるため、欠落 = 表示 (true) を担保する。
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.show_toolbar_cols);
        assert!(s.show_toolbar_aspect);
        assert!(s.show_toolbar_sort);
        assert!(!s.show_facet_sort);
        assert!(
            s.toolbar_section_new_row.is_empty(),
            "新規 new_row 集合は欠落時 空"
        );
        assert_eq!(
            s.toolbar_facet_filter_items,
            default_toolbar_facet_filter_items(),
            "絞り込みバーのボタンは旧 settings 欠落時に全表示"
        );
        assert!(
            s.show_location_drive_list
                && s.show_location_reading_history
                && s.show_location_rating
                && s.show_location_bookshelf
                && s.show_location_file_organize_destinations
                && s.show_location_desktop
                && s.show_location_pictures
                && s.show_location_downloads
                && s.show_location_videos
                && s.show_location_music
                && s.show_location_drive_roots,
            "場所メニュー項目は旧 settings 欠落時に全表示"
        );
    }

    #[test]
    fn media_location_settings_preserve_v411_startup_and_visibility() {
        // These are the unchanged v4.11.0 enum spellings and location flags.
        // Missing new fields must not alter an existing startup choice or hidden destination.
        for mode in [
            "previous",
            "desktop",
            "specific",
            "drives",
            "reading_history",
        ] {
            let old = serde_json::json!({
                "startup_folder_mode": mode,
                "startup_folder_path": "D:/chosen",
                "last_folder": "D:/last",
                "show_location_desktop": false,
                "show_location_pictures": false,
                "show_location_downloads": false,
                "show_location_drive_roots": false,
                "grid_cols": 7
            });
            let loaded: Settings = serde_json::from_value(old.clone()).unwrap();
            let current = serde_json::to_value(&loaded).unwrap();
            for (key, value) in old.as_object().unwrap() {
                assert_eq!(&current[key], value, "{mode}: {key}");
            }
            assert!(loaded.show_location_videos && loaded.show_location_music);
        }
        for (videos, music) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut source = Settings {
                show_location_videos: videos,
                show_location_music: music,
                ..Settings::default()
            };
            let mut draft = Settings::default();
            draft.overwrite_non_preferences_from(&mut source);
            let loaded: Settings =
                serde_json::from_str(&serde_json::to_string(&draft).unwrap()).unwrap();
            assert_eq!(
                (loaded.show_location_videos, loaded.show_location_music),
                (videos, music)
            );
        }
    }

    #[test]
    fn selection_info_display_mode_defaults_to_tooltip() {
        assert_eq!(
            Settings::default().selection_info_display_mode,
            SelectionInfoDisplayMode::Tooltip
        );
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            loaded.selection_info_display_mode,
            SelectionInfoDisplayMode::Tooltip,
            "旧設定でフィールドが欠けていても従来のツールチップ表示を維持する"
        );
    }

    #[test]
    fn grid_click_selection_mode_defaults_to_explorer() {
        assert_eq!(
            Settings::default().grid_click_selection_mode,
            GridClickSelectionMode::Explorer
        );
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            loaded.grid_click_selection_mode,
            GridClickSelectionMode::Explorer,
            "新規インストールとフィールド欠落時はエクスプローラー方式を使う"
        );
    }

    #[test]
    fn pre_v2_9_upgrade_switches_grid_click_selection_to_explorer() {
        let mut settings = Settings::default();
        settings.grid_click_selection_mode = GridClickSelectionMode::Check;

        assert!(
            settings
                .migrate_grid_click_selection_to_explorer(UpgradeOrigin::Version("2.8.9"), "2.9.0")
        );
        assert_eq!(
            settings.grid_click_selection_mode,
            GridClickSelectionMode::Explorer
        );
    }

    #[test]
    fn v2_9_or_newer_previous_version_preserves_user_grid_selection_choice() {
        for (previous, current) in [("2.9.0", "2.9.1"), ("3.0.0", "3.1.0")] {
            let mut settings = Settings::default();
            settings.grid_click_selection_mode = GridClickSelectionMode::Check;

            assert!(!settings.migrate_grid_click_selection_to_explorer(
                UpgradeOrigin::Version(previous),
                current
            ));
            assert_eq!(
                settings.grid_click_selection_mode,
                GridClickSelectionMode::Check,
                "previous={previous}, current={current}"
            );
        }
    }

    #[test]
    fn ai_prefetch_defaults_cover_adjacent_spreads() {
        let settings = Settings::default();
        assert_eq!(settings.ai_upscale_prefetch_forward, 3);
        assert_eq!(settings.ai_upscale_prefetch_back, 2);

        let deserialized: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(deserialized.ai_upscale_prefetch_forward, 3);
        assert_eq!(deserialized.ai_upscale_prefetch_back, 2);
    }

    #[test]
    fn pre_v3_7_upgrade_moves_only_the_legacy_forward_default() {
        let mut settings = Settings::default();
        settings.ai_upscale_prefetch_forward = AI_PREFETCH_FORWARD_LEGACY_DEFAULT;
        settings.ai_upscale_prefetch_back = 1;

        assert!(settings.migrate_ai_prefetch_forward_for_spreads(
            UpgradeOrigin::Version("3.6.0"),
            crate::version_highlights::AI_PREFETCH_SPREAD_DEFAULT_VERSION,
        ));
        assert_eq!(settings.ai_upscale_prefetch_forward, 3);
        assert_eq!(
            settings.ai_upscale_prefetch_back, 1,
            "the user's stored backward window is outside this migration"
        );
    }

    #[test]
    fn ai_prefetch_upgrade_waits_for_v3_7_and_runs_only_across_its_boundary() {
        for (previous, current) in [
            (Some("3.5.0"), "3.6.0"),
            (Some("3.7.0"), "3.7.1"),
            (Some("3.8.0"), "4.0.0"),
            (None, "3.7.0"),
            (Some("unknown"), "3.7.0"),
        ] {
            let mut settings = Settings::default();
            settings.ai_upscale_prefetch_forward = AI_PREFETCH_FORWARD_LEGACY_DEFAULT;

            assert!(
                !settings.migrate_ai_prefetch_forward_for_spreads(
                    previous.map_or(UpgradeOrigin::CleanInstall, UpgradeOrigin::Version),
                    current
                ),
                "previous={previous:?}, current={current}"
            );
            assert_eq!(
                settings.ai_upscale_prefetch_forward, AI_PREFETCH_FORWARD_LEGACY_DEFAULT,
                "previous={previous:?}, current={current}"
            );
        }

        let mut skipped_release = Settings::default();
        skipped_release.ai_upscale_prefetch_forward = AI_PREFETCH_FORWARD_LEGACY_DEFAULT;
        assert!(
            skipped_release
                .migrate_ai_prefetch_forward_for_spreads(UpgradeOrigin::Version("3.6.4"), "3.8.0",)
        );
        assert_eq!(skipped_release.ai_upscale_prefetch_forward, 3);
    }

    #[test]
    fn ai_prefetch_upgrade_preserves_nonlegacy_forward_choices() {
        for stored in [0, 1, 3, 4, 10] {
            let mut settings = Settings::default();
            settings.ai_upscale_prefetch_forward = stored;

            assert!(!settings.migrate_ai_prefetch_forward_for_spreads(
                UpgradeOrigin::Version("3.6.0"),
                crate::version_highlights::AI_PREFETCH_SPREAD_DEFAULT_VERSION,
            ));
            assert_eq!(settings.ai_upscale_prefetch_forward, stored);
        }
    }

    #[test]
    fn ai_prefetch_upgrade_persists_once_across_real_settings_db_reloads() {
        let _env = setup_backup_env();

        // DB を現行版として作り、旧既定の前方 2 と利用者が保存した後方 7 を置く。
        let _ = Settings::load_with_meta_for_version("3.6.0");
        let mut older = Settings::default();
        older.ai_upscale_prefetch_forward = AI_PREFETCH_FORWARD_LEGACY_DEFAULT;
        older.ai_upscale_prefetch_back = 7;
        older.last_seen_version = Some("3.6.0".to_owned());
        older.save();

        // 新セッションの v3.7.0 初回ロードで前方だけが 3 になり、その結果が DB へ残る。
        reset_backup_state_for_test();
        let upgraded = Settings::load_with_meta_for_version("3.7.0");
        assert_eq!(
            upgraded.meta.previous_last_seen_version.as_deref(),
            Some("3.6.0")
        );
        assert_eq!(upgraded.settings.ai_upscale_prefetch_forward, 3);
        assert_eq!(upgraded.settings.ai_upscale_prefetch_back, 7);
        assert_eq!(
            upgraded.settings.last_seen_version.as_deref(),
            Some("3.7.0")
        );

        // 移行後に利用者が前方 2 を選び直した場合、同じ版の次回起動では変えない。
        let mut user_choice = upgraded.settings;
        user_choice.ai_upscale_prefetch_forward = AI_PREFETCH_FORWARD_LEGACY_DEFAULT;
        user_choice.save();
        reset_backup_state_for_test();
        let reloaded = Settings::load_with_meta_for_version("3.7.0");
        assert_eq!(
            reloaded.meta.previous_last_seen_version.as_deref(),
            Some("3.7.0")
        );
        assert_eq!(reloaded.settings.ai_upscale_prefetch_forward, 2);
        assert_eq!(reloaded.settings.ai_upscale_prefetch_back, 7);
    }

    #[test]
    fn whats_new_acknowledgement_migrates_missing_released_field_and_persists_before_dismissal() {
        for current in ["3.9.0", "3.10.0"] {
            let env = setup_backup_env();
            let mut old = Settings::load_with_meta_for_version("3.9.0").settings;
            old.whats_new_acknowledged_version = None;
            old.save();
            // Model a released DB that has no key, rather than just a JSON null value.
            let conn = rusqlite::Connection::open(env._tmp.path().join("settings.db")).unwrap();
            conn.execute(
                "DELETE FROM settings_kv WHERE key = 'whats_new_acknowledged_version'",
                [],
            )
            .unwrap();
            drop(conn);
            reset_backup_state_for_test();
            let loaded = Settings::load_with_meta_for_version(current);
            assert_eq!(
                loaded.settings.whats_new_acknowledged_version.as_deref(),
                Some("3.9.0")
            );
            assert_eq!(loaded.settings.last_seen_version.as_deref(), Some(current));
            let stored = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
            assert_eq!(
                stored.whats_new_acknowledged_version.as_deref(),
                Some("3.9.0")
            );
            // No dialog dismissal/save: a second launch must retain the original range even
            // though the startup/version marker has already advanced. Also covers same-version
            // migration, where the acknowledgement alone must cause bootstrap writeback.
            reset_backup_state_for_test();
            let next = Settings::load_with_meta_for_version(current);
            assert_eq!(
                next.settings.whats_new_acknowledged_version.as_deref(),
                Some("3.9.0")
            );
            let versions = |previous| {
                crate::version_highlights::highlights_to_show(
                    previous,
                    current,
                    crate::version_highlights::table(),
                )
                .iter()
                .map(|entry| entry.version)
                .collect::<Vec<_>>()
            };
            assert_eq!(
                versions(next.settings.whats_new_acknowledged_version.as_deref()),
                versions(Some("3.9.0"))
            );
        }
    }

    #[test]
    fn whats_new_acknowledgement_clean_install_is_current_and_has_no_highlights() {
        let _env = setup_backup_env();
        let loaded = Settings::load_with_meta_for_version("3.10.0");
        assert_eq!(loaded.meta.previous_last_seen_version, None);
        assert_eq!(
            loaded.settings.whats_new_acknowledged_version.as_deref(),
            Some("3.10.0")
        );
        let stored = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
        assert_eq!(
            stored.whats_new_acknowledged_version,
            loaded.settings.whats_new_acknowledged_version
        );
        assert!(
            crate::version_highlights::highlights_to_show(
                stored.whats_new_acknowledged_version.as_deref(),
                "3.10.0",
                crate::version_highlights::table(),
            )
            .is_empty()
        );
    }

    #[test]
    fn whats_new_acknowledgement_survives_stale_preferences_draft() {
        let mut live = Settings::default();
        live.whats_new_acknowledged_version = Some("3.9.0".to_owned());
        let mut draft = live.clone();
        live.whats_new_acknowledged_version = Some("3.11.0".to_owned());
        draft.overwrite_non_preferences_from(&mut live);
        assert_eq!(
            draft.whats_new_acknowledged_version.as_deref(),
            Some("3.11.0")
        );
    }

    #[test]
    fn whats_new_acknowledgement_survives_undismissed_relaunch_and_skipped_upgrades() {
        let _env = setup_backup_env();
        let mut old = Settings::load_with_meta_for_version("3.8.0").settings;
        old.whats_new_acknowledged_version = Some("3.8.0".to_owned());
        old.save();
        for current in ["3.9.0", "3.9.0", "3.10.0"] {
            reset_backup_state_for_test();
            let loaded = Settings::load_with_meta_for_version(current);
            assert_eq!(
                loaded.settings.whats_new_acknowledged_version.as_deref(),
                Some("3.8.0")
            );
            let versions: Vec<_> = crate::version_highlights::highlights_to_show(
                loaded.settings.whats_new_acknowledged_version.as_deref(),
                current,
                crate::version_highlights::table(),
            )
            .iter()
            .map(|entry| entry.version)
            .collect();
            if current == "3.9.0" {
                assert_eq!(versions, ["3.9.0"]);
            } else {
                assert_eq!(versions, ["3.9.0", "3.10.0"]);
            }
        }
    }

    #[test]
    fn grid_selection_upgrade_runs_only_once_after_user_restores_check_mode() {
        let mut settings = Settings::default();
        settings.grid_click_selection_mode = GridClickSelectionMode::Check;
        assert!(
            settings
                .migrate_grid_click_selection_to_explorer(UpgradeOrigin::Version("2.8.0"), "2.9.0")
        );

        settings.grid_click_selection_mode = GridClickSelectionMode::Check;
        assert!(
            !settings
                .migrate_grid_click_selection_to_explorer(UpgradeOrigin::Version("2.9.0"), "2.9.0")
        );
        assert_eq!(
            settings.grid_click_selection_mode,
            GridClickSelectionMode::Check
        );
    }

    #[test]
    fn grid_selection_upgrade_condition_matches_v2_9_highlight_condition() {
        for (previous, current) in [
            (None, "2.9.0"),
            (Some("2.8.0"), "2.8.1"),
            (Some("2.8.0"), "2.9.0"),
            (Some("2.8.0"), "3.0.0"),
            (Some("2.9.0"), "3.0.0"),
            (Some("3.0.0"), "2.9.0"),
        ] {
            let highlight_selected = crate::version_highlights::highlights_to_show(
                previous,
                current,
                crate::version_highlights::table(),
            )
            .iter()
            .any(|entry| {
                entry.version == crate::version_highlights::GRID_CLICK_SELECTION_EXPLORER_VERSION
            });
            let mut settings = Settings::default();
            settings.grid_click_selection_mode = GridClickSelectionMode::Check;
            let migrated = settings.migrate_grid_click_selection_to_explorer(
                previous.map_or(UpgradeOrigin::CleanInstall, UpgradeOrigin::Version),
                current,
            );
            assert_eq!(
                migrated, highlight_selected,
                "previous={previous:?}, current={current}"
            );
        }
    }

    #[test]
    fn grid_click_selection_mode_normalizes_unknown_to_check() {
        let mut loaded: Settings =
            serde_json::from_str(r#"{"grid_click_selection_mode":"FutureMode"}"#).unwrap();
        assert_eq!(
            loaded.grid_click_selection_mode,
            GridClickSelectionMode::Unknown
        );
        loaded.sanitize();
        assert_eq!(
            loaded.grid_click_selection_mode,
            GridClickSelectionMode::Check
        );
    }

    #[test]
    fn grid_background_double_click_settings_default_and_roundtrip() {
        assert!(!Settings::default().grid_background_double_click_parent);
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(!missing.grid_background_double_click_parent);
        // The enum was never released. Its old field is ignored, with no migration.
        let old: Settings = serde_json::from_value(serde_json::json!({
            "grid_background_double_click_action": "parent_folder"
        }))
        .unwrap();
        assert!(!old.grid_background_double_click_parent);
        for enabled in [false, true] {
            let mut settings: Settings = serde_json::from_value(serde_json::json!({
                "grid_background_double_click_parent": enabled
            }))
            .unwrap();
            settings.sanitize();
            let roundtrip: Settings =
                serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
            assert_eq!(roundtrip.grid_background_double_click_parent, enabled);
        }
    }

    #[test]
    fn grid_open_selected_item_on_click_defaults_off_and_survives_sanitize() {
        assert!(!Settings::default().grid_open_selected_item_on_click);
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(!loaded.grid_open_selected_item_on_click);
        let mut loaded: Settings =
            serde_json::from_str(r#"{"grid_open_selected_item_on_click":true}"#).unwrap();
        loaded.sanitize();
        assert!(loaded.grid_open_selected_item_on_click);
    }

    #[test]
    fn grid_open_selected_item_on_click_roundtrips_json() {
        let mut original = Settings::default();
        original.grid_open_selected_item_on_click = true;
        let value = serde_json::to_value(&original).unwrap();
        assert_eq!(
            value["grid_open_selected_item_on_click"],
            serde_json::Value::Bool(true)
        );
        let mut loaded: Settings = serde_json::from_value(value).unwrap();
        loaded.sanitize();
        assert!(loaded.grid_open_selected_item_on_click);
    }

    #[test]
    fn grid_cursor_wrap_defaults_off_and_survives_sanitize() {
        assert!(!Settings::default().grid_cursor_wrap);
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(!loaded.grid_cursor_wrap);
        let mut loaded: Settings = serde_json::from_str(r#"{"grid_cursor_wrap":true}"#).unwrap();
        loaded.sanitize();
        assert!(loaded.grid_cursor_wrap);
    }

    #[test]
    fn grid_cursor_wrap_roundtrips_json() {
        let mut original = Settings::default();
        original.grid_cursor_wrap = true;
        let value = serde_json::to_value(&original).unwrap();
        assert_eq!(value["grid_cursor_wrap"], serde_json::Value::Bool(true));
        let mut loaded: Settings = serde_json::from_value(value).unwrap();
        loaded.sanitize();
        assert!(loaded.grid_cursor_wrap);
    }

    #[test]
    fn fullscreen_manual_nav_wrap_defaults_off_and_survives_sanitize() {
        assert!(!Settings::default().fullscreen_manual_nav_wrap);
        let mut legacy: Settings = serde_json::from_str("{}").unwrap();
        legacy.sanitize();
        assert!(!legacy.fullscreen_manual_nav_wrap);
        let mut enabled: Settings =
            serde_json::from_str(r#"{"fullscreen_manual_nav_wrap":true}"#).unwrap();
        enabled.sanitize();
        assert!(enabled.fullscreen_manual_nav_wrap);
    }

    #[test]
    fn section1069_manual_nav_end_action_all_boolean_combinations() {
        for wrap in [false, true] {
            for advance in [false, true] {
                for backward in [false, true] {
                    let original = Settings {
                        fullscreen_manual_nav_wrap: wrap,
                        fullscreen_manual_nav_advance_folder: advance,
                        fullscreen_manual_nav_advance_backward: backward,
                        ..Settings::default()
                    };
                    let expected = if advance && backward {
                        FsManualNavEndAction::AdvanceBothWays
                    } else if advance {
                        FsManualNavEndAction::AdvanceFolder
                    } else if wrap {
                        FsManualNavEndAction::Wrap
                    } else {
                        FsManualNavEndAction::Stop
                    };
                    assert_eq!(original.fullscreen_manual_nav_end_action(), expected);
                    assert_eq!(expected.moves_folder(), advance);
                    assert_eq!(expected.moves_folder_at(true), advance);
                    assert_eq!(expected.moves_folder_at(false), advance && backward);
                    let value = serde_json::to_value(&original).unwrap();
                    assert_eq!(value["fullscreen_manual_nav_advance_backward"], backward);
                    let mut loaded: Settings = serde_json::from_value(value).unwrap();
                    loaded.sanitize();
                    assert_eq!(loaded.fullscreen_manual_nav_end_action(), expected);
                }
            }
        }
    }

    #[test]
    fn section1069_manual_nav_backward_defaults_off_for_legacy_settings() {
        assert!(!Settings::default().fullscreen_manual_nav_advance_backward);
        let legacy: Settings =
            serde_json::from_str(r#"{"fullscreen_manual_nav_advance_folder":true}"#).unwrap();
        assert!(!legacy.fullscreen_manual_nav_advance_backward);
        assert_eq!(
            legacy.fullscreen_manual_nav_end_action(),
            FsManualNavEndAction::AdvanceFolder
        );
    }

    #[test]
    fn fullscreen_manual_nav_wrap_roundtrips_json() {
        for enabled in [false, true] {
            let original = Settings {
                fullscreen_manual_nav_wrap: enabled,
                ..Settings::default()
            };
            let value = serde_json::to_value(&original).unwrap();
            assert_eq!(value["fullscreen_manual_nav_wrap"], enabled);
            let mut loaded: Settings = serde_json::from_value(value).unwrap();
            loaded.sanitize();
            assert_eq!(loaded.fullscreen_manual_nav_wrap, enabled);
        }
    }

    #[test]
    fn boundary_advance_1023_end_action_defaults_and_legacy_json() {
        let defaults = Settings::default();
        assert!(!defaults.fullscreen_manual_nav_advance_folder);
        assert_eq!(
            defaults.fullscreen_manual_nav_end_action(),
            FsManualNavEndAction::Stop
        );
        for (json, expected) in [
            ("{}", FsManualNavEndAction::Stop),
            (
                r#"{"fullscreen_manual_nav_wrap":true}"#,
                FsManualNavEndAction::Wrap,
            ),
        ] {
            let mut loaded: Settings = serde_json::from_str(json).unwrap();
            loaded.sanitize();
            assert!(!loaded.fullscreen_manual_nav_advance_folder);
            assert_eq!(loaded.fullscreen_manual_nav_end_action(), expected);
        }
    }

    #[test]
    fn boundary_advance_1023_end_action_priority_and_json_roundtrip() {
        for (wrap, advance, expected) in [
            (false, false, FsManualNavEndAction::Stop),
            (true, false, FsManualNavEndAction::Wrap),
            (false, true, FsManualNavEndAction::AdvanceFolder),
            (true, true, FsManualNavEndAction::AdvanceFolder),
        ] {
            let original = Settings {
                fullscreen_manual_nav_wrap: wrap,
                fullscreen_manual_nav_advance_folder: advance,
                ..Settings::default()
            };
            assert_eq!(original.fullscreen_manual_nav_end_action(), expected);
            let value = serde_json::to_value(&original).unwrap();
            assert_eq!(value["fullscreen_manual_nav_advance_folder"], advance);
            let mut loaded: Settings = serde_json::from_value(value).unwrap();
            loaded.sanitize();
            assert_eq!(loaded.fullscreen_manual_nav_wrap, wrap);
            assert_eq!(loaded.fullscreen_manual_nav_advance_folder, advance);
            assert_eq!(loaded.fullscreen_manual_nav_end_action(), expected);
        }
    }

    #[test]
    fn selection_info_display_mode_normalizes_unknown_to_tooltip() {
        let mut loaded: Settings =
            serde_json::from_str(r#"{"selection_info_display_mode":"FutureMode"}"#).unwrap();
        assert_eq!(
            loaded.selection_info_display_mode,
            SelectionInfoDisplayMode::Unknown
        );
        loaded.sanitize();
        assert_eq!(
            loaded.selection_info_display_mode,
            SelectionInfoDisplayMode::Tooltip
        );
    }

    #[test]
    fn details_selection_bar_roundtrips_json() {
        let mut original = Settings::default();
        original.details_selection_bar_mode = DetailsSelectionBarMode::Dedicated;
        original.details_selection_bar_column_order = vec![
            DetailsColumnId::Kind,
            DetailsColumnId::Name,
            DetailsColumnId::Size,
        ];
        original.details_selection_bar_column_widths = vec![
            DetailsColumnWidth {
                column: DetailsColumnId::Kind,
                width: 123.0,
            },
            DetailsColumnWidth {
                column: DetailsColumnId::Size,
                width: 234.0,
            },
        ];
        original.details_selection_bar_rated_at_width = Some(210.0);
        original.details_selection_bar_show_preview = false;
        original.details_selection_bar_show_rating = false;
        original.details_selection_bar_show_rated_at = false;
        original.details_selection_bar_show_tags = false;
        original.details_selection_bar_show_kind = false;
        original.details_selection_bar_show_page_count = false;
        original.details_selection_bar_show_size = false;
        original.details_selection_bar_show_modified = false;
        original.details_selection_bar_show_created = true;
        original.details_selection_bar_show_state = false;
        original.details_selection_bar_show_image_dimensions = true;
        original.details_selection_bar_show_video_duration = true;
        original.details_selection_bar_show_video_dimensions = true;
        original.details_selection_bar_show_video_codec = true;
        original.details_selection_bar_name_width_auto = false;
        original.details_selection_bar_name_width = 321.0;

        let value = serde_json::to_value(&original).unwrap();
        let loaded: Settings = serde_json::from_value(value).unwrap();

        assert_eq!(
            loaded.details_selection_bar_mode,
            DetailsSelectionBarMode::Dedicated
        );
        assert_eq!(
            loaded.details_selection_bar_column_order,
            original.details_selection_bar_column_order
        );
        assert_eq!(
            loaded.details_selection_bar_column_widths,
            original.details_selection_bar_column_widths
        );
        assert_eq!(loaded.details_selection_bar_rated_at_width, Some(210.0));
        assert!(!loaded.details_selection_bar_show_preview);
        assert!(!loaded.details_selection_bar_show_rating);
        assert!(!loaded.details_selection_bar_show_rated_at);
        assert!(!loaded.details_selection_bar_show_tags);
        assert!(!loaded.details_selection_bar_show_kind);
        assert!(!loaded.details_selection_bar_show_page_count);
        assert!(!loaded.details_selection_bar_show_size);
        assert!(!loaded.details_selection_bar_show_modified);
        assert!(loaded.details_selection_bar_show_created);
        assert!(!loaded.details_selection_bar_show_state);
        assert!(loaded.details_selection_bar_show_image_dimensions);
        assert!(loaded.details_selection_bar_show_video_duration);
        assert!(loaded.details_selection_bar_show_video_dimensions);
        assert!(loaded.details_selection_bar_show_video_codec);
        assert!(!loaded.details_selection_bar_name_width_auto);
        assert_f32_close(loaded.details_selection_bar_name_width, 321.0);
    }

    #[test]
    fn details_selection_bar_sanitize_normalizes_unknown_mode_order_and_widths() {
        let mut loaded: Settings =
            serde_json::from_str(r#"{"details_selection_bar_mode":"FutureMode"}"#).unwrap();
        assert_eq!(
            loaded.details_selection_bar_mode,
            DetailsSelectionBarMode::Unknown
        );
        loaded.details_selection_bar_column_order = vec![
            DetailsColumnId::Size,
            DetailsColumnId::Size,
            DetailsColumnId::Name,
        ];
        loaded.details_selection_bar_column_widths = vec![
            DetailsColumnWidth {
                column: DetailsColumnId::Name,
                width: 400.0,
            },
            DetailsColumnWidth {
                column: DetailsColumnId::Size,
                width: 900.0,
            },
        ];
        loaded.details_selection_bar_rated_at_width = Some(900.0);
        loaded.details_selection_bar_name_width = 900.0;

        loaded.sanitize();

        assert_eq!(
            loaded.details_selection_bar_mode,
            DetailsSelectionBarMode::SameAsDetails
        );
        assert_eq!(
            loaded.details_selection_bar_column_order[0],
            DetailsColumnId::Preview
        );
        assert_eq!(
            loaded
                .details_selection_bar_column_order
                .iter()
                .filter(|column| **column == DetailsColumnId::Size)
                .count(),
            1
        );
        assert_eq!(
            loaded.details_selection_bar_column_order.len(),
            DetailsColumnId::default_order().len()
        );
        assert_eq!(loaded.details_selection_bar_column_widths.len(), 1);
        assert_eq!(
            loaded.details_selection_bar_column_widths[0].column,
            DetailsColumnId::Size
        );
        assert_f32_close(loaded.details_selection_bar_column_widths[0].width, 800.0);
        assert_eq!(loaded.details_selection_bar_rated_at_width, Some(800.0));
        assert_f32_close(loaded.details_selection_bar_name_width, 800.0);
    }

    #[test]
    fn copy_details_columns_to_selection_bar_copies_complete_set() {
        let mut settings = Settings::default();
        settings.details_column_order = vec![DetailsColumnId::Size, DetailsColumnId::Name];
        settings.details_column_widths = vec![DetailsColumnWidth {
            column: DetailsColumnId::Size,
            width: 177.0,
        }];
        settings.details_rated_at_width = Some(166.0);
        settings.details_applied_at_width = Some(188.0);
        settings.details_show_applied_at = false;
        settings.details_show_preview = false;
        settings.details_show_rating = false;
        settings.details_show_rated_at = false;
        settings.details_show_tags = false;
        settings.details_show_kind = false;
        settings.details_show_page_count = false;
        settings.details_show_size = false;
        settings.details_show_modified = false;
        settings.details_show_created = true;
        settings.details_show_state = false;
        settings.details_show_image_dimensions = true;
        settings.details_show_video_duration = true;
        settings.details_show_video_dimensions = true;
        settings.details_show_video_codec = true;
        settings.details_name_width_auto = false;
        settings.details_name_width = 288.0;

        settings.copy_details_columns_to_selection_bar();

        assert_selection_bar_columns_match_details(&settings);
    }

    #[test]
    fn bottom_bar_mode_suppresses_tooltip_but_both_keeps_it() {
        assert!(!SelectionInfoDisplayMode::BottomBar.shows_tooltip());
        assert!(SelectionInfoDisplayMode::BottomBar.shows_bottom_bar());
        assert!(SelectionInfoDisplayMode::Both.shows_tooltip());
        assert!(SelectionInfoDisplayMode::Both.shows_bottom_bar());
        assert!(!SelectionInfoDisplayMode::Hidden.shows_tooltip());
        assert!(!SelectionInfoDisplayMode::Hidden.shows_bottom_bar());
    }

    #[test]
    fn top_bar_name_display_defaults_unknown_and_json_roundtrip() {
        assert_eq!(
            Settings::default().top_bar_name_display,
            TopBarNameDisplay::FullPath
        );
        assert_eq!(
            serde_json::from_str::<Settings>("{}")
                .unwrap()
                .top_bar_name_display,
            TopBarNameDisplay::FullPath
        );
        let mut unknown: Settings =
            serde_json::from_str(r#"{"top_bar_name_display":"FutureMode"}"#).unwrap();
        assert_eq!(unknown.top_bar_name_display, TopBarNameDisplay::Unknown);
        unknown.sanitize();
        assert_eq!(unknown.top_bar_name_display, TopBarNameDisplay::FullPath);
        for &mode in TopBarNameDisplay::all() {
            let settings = Settings {
                top_bar_name_display: mode,
                ..Settings::default()
            };
            let loaded: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(loaded.top_bar_name_display, mode);
        }
    }

    #[test]
    fn top_bar_name_display_db_missing_unknown_and_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        for &mode in TopBarNameDisplay::all() {
            db.save_full(&Settings {
                top_bar_name_display: mode,
                ..Settings::default()
            })
            .unwrap();
            assert_eq!(db.load_into_settings().unwrap().top_bar_name_display, mode);
        }
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'top_bar_name_display'",
            [],
        )
        .unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().top_bar_name_display,
            TopBarNameDisplay::FullPath
        );
        conn.execute("INSERT INTO settings_kv (key, value) VALUES ('top_bar_name_display', '\"FutureMode\"')", []).unwrap();
        let mut loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.top_bar_name_display, TopBarNameDisplay::Unknown);
        apply_load_time_migrations(&mut loaded);
        assert_eq!(loaded.top_bar_name_display, TopBarNameDisplay::FullPath);
    }

    #[test]
    fn fullscreen_side_panel_mode_defaults_and_toggles() {
        assert_eq!(
            Settings::default().fullscreen_side_panel_mode,
            FsSidePanelMode::Hover
        );
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(loaded.fullscreen_side_panel_mode, FsSidePanelMode::Hover);
        assert_eq!(FsSidePanelMode::Hover.label(), "通常ホバー");
        assert_eq!(FsSidePanelMode::ClickToShow.label(), "クリック表示");
        assert_eq!(
            FsSidePanelMode::all(),
            &[FsSidePanelMode::Hover, FsSidePanelMode::ClickToShow]
        );
        assert_eq!(
            FsSidePanelMode::Hover.toggled(),
            FsSidePanelMode::ClickToShow
        );
        assert_eq!(
            FsSidePanelMode::ClickToShow.toggled(),
            FsSidePanelMode::Hover
        );
    }

    #[test]
    fn fullscreen_side_panel_mode_normalizes_unknown_to_hover() {
        let mut loaded: Settings =
            serde_json::from_str(r#"{"fullscreen_side_panel_mode":"FutureMode"}"#).unwrap();
        assert_eq!(loaded.fullscreen_side_panel_mode, FsSidePanelMode::Unknown);
        assert_eq!(
            FsSidePanelMode::Unknown.normalized(),
            FsSidePanelMode::Hover
        );
        assert_eq!(
            FsSidePanelMode::Unknown.toggled(),
            FsSidePanelMode::ClickToShow
        );
        loaded.sanitize();
        assert_eq!(loaded.fullscreen_side_panel_mode, FsSidePanelMode::Hover);
    }

    #[test]
    fn thumb_video_hover_preview_defaults_on_and_preserves_explicit_choice() {
        assert!(Settings::default().thumb_video_hover_preview);
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.thumb_video_hover_preview);
        for enabled in [false, true] {
            let loaded: Settings = serde_json::from_value(serde_json::json!({
                "thumb_video_hover_preview": enabled
            }))
            .unwrap();
            assert_eq!(loaded.thumb_video_hover_preview, enabled);
            let roundtrip: Settings =
                serde_json::from_value(serde_json::to_value(loaded).unwrap()).unwrap();
            assert_eq!(roundtrip.thumb_video_hover_preview, enabled);
        }
    }

    #[test]
    fn video_thumbnail_indicator_defaults_to_the_existing_play_icon() {
        assert_eq!(
            Settings::default().video_thumbnail_indicator,
            VideoThumbnailIndicator::PlayIcon
        );
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            loaded.video_thumbnail_indicator,
            VideoThumbnailIndicator::PlayIcon
        );
        assert_eq!(
            VideoThumbnailIndicator::all(),
            &[
                VideoThumbnailIndicator::PlayIcon,
                VideoThumbnailIndicator::BottomLeftBadge,
                VideoThumbnailIndicator::Hidden,
            ]
        );
    }

    #[test]
    fn video_thumbnail_indicator_normalizes_unknown_to_the_existing_default() {
        let mut loaded: Settings =
            serde_json::from_str(r#"{"video_thumbnail_indicator":"FutureIndicator"}"#).unwrap();
        assert_eq!(
            loaded.video_thumbnail_indicator,
            VideoThumbnailIndicator::Unknown
        );
        loaded.sanitize();
        assert_eq!(
            loaded.video_thumbnail_indicator,
            VideoThumbnailIndicator::PlayIcon
        );
    }

    #[test]
    fn audio_thumbnail_indicator_defaults_to_the_music_note_icon() {
        assert_eq!(
            Settings::default().audio_thumbnail_indicator,
            AudioThumbnailIndicator::MusicNoteIcon
        );
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            loaded.audio_thumbnail_indicator,
            AudioThumbnailIndicator::MusicNoteIcon
        );
        assert_eq!(
            AudioThumbnailIndicator::all(),
            &[
                AudioThumbnailIndicator::MusicNoteIcon,
                AudioThumbnailIndicator::BottomLeftBadge,
                AudioThumbnailIndicator::Hidden,
            ]
        );
    }

    #[test]
    fn audio_thumbnail_indicator_normalizes_unknown_to_the_existing_default() {
        let mut loaded: Settings =
            serde_json::from_str(r#"{"audio_thumbnail_indicator":"FutureIndicator"}"#).unwrap();
        assert_eq!(
            loaded.audio_thumbnail_indicator,
            AudioThumbnailIndicator::Unknown
        );
        loaded.sanitize();
        assert_eq!(
            loaded.audio_thumbnail_indicator,
            AudioThumbnailIndicator::MusicNoteIcon
        );
    }

    #[test]
    fn video_bar_locks_default_off_and_bottom_lock_defaults_to_none() {
        let defaults: Settings = serde_json::from_str("{}").unwrap();
        assert!(!defaults.video_top_bar_locked);
        assert!(!defaults.video_seek_bar_locked);
        assert!(!defaults.video_seek_strip_locked);
        assert_eq!(defaults.video_bottom_lock(), BottomBarLock::None);

        let loaded: Settings =
            serde_json::from_str(r#"{"video_top_bar_locked":true,"video_seek_bar_locked":false}"#)
                .unwrap();
        assert!(loaded.video_top_bar_locked);
        assert!(!loaded.video_seek_bar_locked);
        assert!(!loaded.video_seek_strip_locked);
    }

    #[test]
    fn bottom_lock_three_states_round_trip_through_the_persisted_bools() {
        for lock in [
            BottomBarLock::None,
            BottomBarLock::BarOnly,
            BottomBarLock::BarAndStrip,
        ] {
            let (bar_locked, strip_locked) = lock.to_settings();
            assert_eq!(BottomBarLock::from_settings(bar_locked, strip_locked), lock);
        }
    }

    #[test]
    fn still_bottom_lock_defaults_off_and_normalizes_strip_without_bar_on_load() {
        let defaults = Settings::default();
        assert_eq!(defaults.still_bottom_lock(), BottomBarLock::None);
        assert!(!defaults.fullscreen_seek_bar_locked);
        assert!(!defaults.still_seek_strip_locked);

        let mut loaded: Settings = serde_json::from_str(
            r#"{"fullscreen_seek_bar_locked":false,"still_seek_strip_locked":true}"#,
        )
        .unwrap();
        loaded.sanitize();
        assert_eq!(loaded.still_bottom_lock(), BottomBarLock::None);
        assert_eq!(
            (
                loaded.fullscreen_seek_bar_locked,
                loaded.still_seek_strip_locked
            ),
            (false, false)
        );
    }

    #[test]
    fn still_bottom_lock_bar_and_strip_transitions_share_the_invariant() {
        let mut settings = Settings::default();
        settings.set_still_seek_bar_locked(true);
        assert_eq!(settings.still_bottom_lock(), BottomBarLock::BarOnly);

        settings.set_still_seek_strip_locked(true);
        assert_eq!(settings.still_bottom_lock(), BottomBarLock::BarAndStrip);
        assert!(settings.still_seek_strip_visible);

        settings.set_still_seek_bar_locked(false);
        assert_eq!(settings.still_bottom_lock(), BottomBarLock::None);
        assert_eq!(
            (
                settings.fullscreen_seek_bar_locked,
                settings.still_seek_strip_locked
            ),
            (false, false)
        );
    }

    #[test]
    fn still_seek_closing_the_strip_unlocks_only_the_strip() {
        let mut settings = Settings::default();
        settings.set_still_seek_strip_locked(true);
        settings.set_still_seek_strip_visible(false);
        assert!(!settings.still_seek_strip_visible);
        assert_eq!(settings.still_bottom_lock(), BottomBarLock::BarOnly);
    }

    #[test]
    fn video_bottom_lock_with_strip_always_locks_the_bar() {
        for lock in [
            BottomBarLock::None,
            BottomBarLock::BarOnly,
            BottomBarLock::BarAndStrip,
        ] {
            let updated = lock.with_strip(true);
            assert_eq!(updated, BottomBarLock::BarAndStrip);
            assert!(updated.bar_locked());
            assert!(updated.strip_locked());
        }
    }

    #[test]
    fn video_bottom_lock_unlocking_the_bar_always_unlocks_the_strip() {
        for lock in [
            BottomBarLock::None,
            BottomBarLock::BarOnly,
            BottomBarLock::BarAndStrip,
        ] {
            let updated = lock.with_bar(false);
            assert_eq!(updated, BottomBarLock::None);
            assert!(!updated.bar_locked());
            assert!(!updated.strip_locked());
        }
    }

    #[test]
    fn video_bottom_lock_never_serializes_the_unreachable_bool_pair() {
        for lock in [
            BottomBarLock::None,
            BottomBarLock::BarOnly,
            BottomBarLock::BarAndStrip,
        ] {
            assert_ne!(lock.to_settings(), (false, true));
        }
    }

    #[test]
    fn locking_the_strip_also_shows_it_and_locks_the_bar() {
        let mut settings = Settings {
            video_seek_strip_state: VideoSeekStripState::None,
            video_seek_strip_last_choice: VideoSeekStripMode::Waveform,
            ..Settings::default()
        };
        settings.set_video_seek_strip_locked(true);
        assert_eq!(settings.video_bottom_lock(), BottomBarLock::BarAndStrip);
        assert_eq!(
            settings.video_seek_strip_state,
            VideoSeekStripState::Waveform,
            "固定は常に見えている意味なので、なしのまま固定だけ立てない"
        );
    }

    #[test]
    fn locking_the_strip_keeps_the_content_already_chosen() {
        let mut settings = Settings {
            video_seek_strip_state: VideoSeekStripState::Thumbnails,
            video_seek_strip_last_choice: VideoSeekStripMode::Waveform,
            ..Settings::default()
        };
        settings.set_video_seek_strip_locked(true);
        assert_eq!(
            settings.video_seek_strip_state,
            VideoSeekStripState::Thumbnails,
            "既に出ている内容を last_choice で置き換えない"
        );
    }

    #[test]
    fn unlocking_the_strip_leaves_it_on_screen() {
        let mut settings = Settings {
            video_seek_strip_state: VideoSeekStripState::Thumbnails,
            ..Settings::default()
        };
        settings.set_video_seek_strip_locked(true);
        settings.set_video_seek_strip_locked(false);
        assert_eq!(settings.video_bottom_lock(), BottomBarLock::BarOnly);
        assert_eq!(
            settings.video_seek_strip_state,
            VideoSeekStripState::Thumbnails,
            "固定を外しただけで、見えているストリップを畳まない"
        );
    }

    #[test]
    fn video_bottom_lock_normalizes_strip_without_bar_to_none() {
        assert_eq!(
            BottomBarLock::from_settings(false, true),
            BottomBarLock::None
        );
    }

    #[test]
    fn toolbar_facet_filter_items_dedup_unknown_but_preserve_empty() {
        let v: Vec<ToolbarFacetFilterItem> =
            serde_json::from_str(r#"["Ext","FutureFacet","Kind","Ext"]"#).unwrap();
        assert_eq!(
            ToolbarFacetFilterItem::visible_order(&v),
            vec![ToolbarFacetFilterItem::Ext, ToolbarFacetFilterItem::Kind]
        );
        assert!(
            ToolbarFacetFilterItem::visible_order(&[]).is_empty(),
            "空 Vec は「全部隠す」として保持する"
        );
    }

    #[test]
    fn content_category_facet_settings_roundtrip_and_legacy_values() {
        use ToolbarFacetFilterItem as FI;
        assert!(FI::all().contains(&FI::ContentCategory));
        assert!(
            !Settings::default()
                .toolbar_facet_filter_items
                .contains(&FI::ContentCategory)
        );
        let legacy = r#"{"toolbar_facet_filter_items":["Rating","Tags"],"content_category_filter":[false,true,false,true,false]}"#;
        let mut settings: Settings = serde_json::from_str(legacy).unwrap();
        settings.sanitize();
        assert!(
            !settings
                .toolbar_facet_filter_items
                .contains(&FI::ContentCategory)
        );
        assert_eq!(
            settings.content_category_filter,
            [false, true, false, true, false]
        );
        settings
            .toolbar_facet_filter_items
            .insert(1, FI::ContentCategory);
        let json = serde_json::to_string(&settings).unwrap();
        let mut restored: Settings = serde_json::from_str(&json).unwrap();
        restored.sanitize();
        assert_eq!(
            restored.toolbar_facet_filter_items,
            settings.toolbar_facet_filter_items
        );
        assert_eq!(
            restored.content_category_filter,
            settings.content_category_filter
        );

        #[derive(serde::Deserialize, Debug, PartialEq)]
        enum OldItem {
            Rating,
            Tags,
            #[serde(other)]
            Unknown,
        }
        let old: Vec<OldItem> =
            serde_json::from_str(r#"["Rating","ContentCategory","Tags"]"#).unwrap();
        assert_eq!(old, [OldItem::Rating, OldItem::Unknown, OldItem::Tags]);
        assert_eq!(
            FI::visible_order(
                &serde_json::from_str::<Vec<FI>>(
                    r#"["Rating","FutureFacet","ContentCategory","Tags"]"#
                )
                .unwrap()
            ),
            [FI::Rating, FI::ContentCategory, FI::Tags]
        );
    }

    #[test]
    fn facet_name_filter_width_roundtrips_all_choices() {
        for &width in FacetNameFilterWidth::all() {
            let mut settings = Settings::default();
            settings.facet_name_filter_width = width;
            let json = serde_json::to_string(&settings).unwrap();
            let loaded: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(loaded.facet_name_filter_width, width);
        }
        assert_eq!(FacetNameFilterWidth::Small.width(), 90.0);
        assert_eq!(FacetNameFilterWidth::Medium.width(), 140.0);
        assert_eq!(FacetNameFilterWidth::Large.width(), 200.0);
    }

    #[test]
    fn toolbar_name_filter_stash_preserves_order_and_old_enum_shape() {
        let mut settings = Settings::default();
        settings.toolbar_facet_filter_items = vec![
            ToolbarFacetFilterItem::Ext,
            ToolbarFacetFilterItem::NameFilter,
            ToolbarFacetFilterItem::Kind,
        ];
        let mut persisted = settings.clone();
        persisted.stash_toolbar_name_filter_for_persist();
        let json = serde_json::to_value(&persisted).unwrap();

        assert_eq!(
            json["toolbar_facet_filter_items"],
            serde_json::json!(["Ext", "Kind"])
        );
        assert_eq!(json["toolbar_facet_name_filter_index_stash"], 1);

        #[derive(serde::Deserialize, Debug, PartialEq, Eq)]
        enum PreviousToolbarFacetFilterItem {
            Kind,
            Ext,
        }
        let previous: Vec<PreviousToolbarFacetFilterItem> =
            serde_json::from_value(json["toolbar_facet_filter_items"].clone()).unwrap();
        assert_eq!(
            previous,
            vec![
                PreviousToolbarFacetFilterItem::Ext,
                PreviousToolbarFacetFilterItem::Kind,
            ]
        );

        let mut loaded: Settings = serde_json::from_value(json).unwrap();
        loaded.sanitize();
        assert_eq!(
            loaded.toolbar_facet_filter_items,
            settings.toolbar_facet_filter_items
        );
        assert!(loaded.toolbar_facet_name_filter_index_stash.is_none());

        let mut hidden = Settings::default();
        hidden
            .toolbar_facet_filter_items
            .retain(|item| *item != ToolbarFacetFilterItem::NameFilter);
        let mut hidden_persisted = hidden.clone();
        hidden_persisted.stash_toolbar_name_filter_for_persist();
        assert_eq!(
            hidden_persisted.toolbar_facet_name_filter_index_stash,
            Some(TOOLBAR_NAME_FILTER_HIDDEN_STASH)
        );
        hidden_persisted.sanitize();
        assert_eq!(
            hidden_persisted.toolbar_facet_filter_items,
            hidden.toolbar_facet_filter_items
        );

        let mut legacy: Settings = serde_json::from_value(serde_json::json!({
            "toolbar_facet_filter_items": ["Ext", "Kind"]
        }))
        .unwrap();
        legacy.sanitize();
        assert_eq!(
            legacy.toolbar_facet_filter_items,
            vec![
                ToolbarFacetFilterItem::Ext,
                ToolbarFacetFilterItem::Kind,
                ToolbarFacetFilterItem::NameFilter,
            ],
            "the previously-always-visible input must stay visible after upgrading"
        );
    }

    #[test]
    fn post_filter_stash_keeps_persisted_presets_v211_compatible() {
        use crate::adjustment::{PostFilter, PresetSlot};

        let mut settings = Settings::default();
        settings.global_preset.post_filter = PostFilter::UpscalePixelArt;
        settings.preset_slots.slots[0] = Some(PresetSlot {
            name: "sharp".to_owned(),
            params: crate::adjustment::AdjustParams {
                post_filter: PostFilter::UpscaleSharp,
                ..Default::default()
            },
        });
        settings.preset_slots.slots[1] = Some(PresetSlot {
            name: "anime".to_owned(),
            params: crate::adjustment::AdjustParams {
                post_filter: PostFilter::UpscaleAnime,
                ..Default::default()
            },
        });
        settings.preset_slots.slots[2] = Some(PresetSlot {
            name: "legacy".to_owned(),
            params: crate::adjustment::AdjustParams {
                post_filter: PostFilter::Sepia,
                ..Default::default()
            },
        });

        let mut persisted = settings.clone();
        persisted.stash_post_filter_variants_for_persist();
        let json = serde_json::to_value(&persisted).unwrap();

        assert_eq!(json["global_preset"]["post_filter"], "none");
        assert_eq!(
            json["preset_slots"]["slots"][0]["params"]["post_filter"],
            "none"
        );
        assert_eq!(
            json["preset_slots"]["slots"][1]["params"]["post_filter"],
            "none"
        );
        assert_eq!(
            json["preset_slots"]["slots"][2]["params"]["post_filter"],
            "sepia"
        );
        assert_eq!(
            json["post_filter_global_preset_stash"]["sharp_upscale"],
            false
        );
        assert_eq!(
            json["post_filter_global_preset_stash"]["anime_upscale"],
            false
        );
        assert_eq!(
            json["post_filter_global_preset_stash"]["pixel_art_upscale"],
            true
        );
        assert_eq!(
            json["post_filter_preset_slot_stashes"][0]["sharp_upscale"],
            true
        );
        assert_eq!(
            json["post_filter_preset_slot_stashes"][1]["anime_upscale"],
            true
        );
        assert!(
            !json.to_string().contains("upscale_sharp")
                && !json.to_string().contains("upscale_anime")
                && !json.to_string().contains("upscale_pixel_art"),
            "v2.11.0-visible enum fields must contain no new variant"
        );

        #[derive(Debug, PartialEq, serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum V211PostFilter {
            None,
            Sepia,
        }
        #[derive(serde::Deserialize)]
        struct V211AdjustParams {
            post_filter: V211PostFilter,
        }
        #[derive(serde::Deserialize)]
        struct V211PresetSlot {
            params: V211AdjustParams,
        }
        #[derive(serde::Deserialize)]
        struct V211PresetSlots {
            slots: [Option<V211PresetSlot>; 10],
        }
        #[derive(serde::Deserialize)]
        struct V211Settings {
            global_preset: V211AdjustParams,
            preset_slots: V211PresetSlots,
        }

        let old: V211Settings = serde_json::from_value(json.clone())
            .expect("v2.11.0 shape must ignore the additive carrier fields");
        assert_eq!(old.global_preset.post_filter, V211PostFilter::None);
        assert_eq!(
            old.preset_slots.slots[0]
                .as_ref()
                .unwrap()
                .params
                .post_filter,
            V211PostFilter::None
        );
        assert_eq!(
            old.preset_slots.slots[1]
                .as_ref()
                .unwrap()
                .params
                .post_filter,
            V211PostFilter::None
        );
        assert_eq!(
            old.preset_slots.slots[2]
                .as_ref()
                .unwrap()
                .params
                .post_filter,
            V211PostFilter::Sepia
        );

        let mut loaded: Settings = serde_json::from_value(json).unwrap();
        loaded.sanitize();
        assert_eq!(
            loaded.global_preset.post_filter,
            PostFilter::UpscalePixelArt
        );
        assert_eq!(
            loaded.preset_slots.slots[0]
                .as_ref()
                .unwrap()
                .params
                .post_filter,
            PostFilter::UpscaleSharp
        );
        assert_eq!(
            loaded.preset_slots.slots[1]
                .as_ref()
                .unwrap()
                .params
                .post_filter,
            PostFilter::UpscaleAnime
        );
        assert_eq!(
            loaded.preset_slots.slots[2]
                .as_ref()
                .unwrap()
                .params
                .post_filter,
            PostFilter::Sepia
        );
        assert!(!loaded.post_filter_global_preset_stash.sharp_upscale);
        assert!(!loaded.post_filter_global_preset_stash.anime_upscale);
        assert!(!loaded.post_filter_global_preset_stash.pixel_art_upscale);
        assert!(
            loaded
                .post_filter_preset_slot_stashes
                .iter()
                .all(|stash| !stash.sharp_upscale
                    && !stash.anime_upscale
                    && !stash.pixel_art_upscale)
        );
    }

    #[test]
    fn post_filter_stash_restores_each_new_variant_independently() {
        use crate::adjustment::{AdjustParams, PostFilter};

        for variant in [
            PostFilter::UpscaleSharp,
            PostFilter::UpscaleAnime,
            PostFilter::UpscalePixelArt,
        ] {
            let mut params = AdjustParams {
                post_filter: variant,
                ..Default::default()
            };
            let mut stash = PostFilterDowngradeStash::default();
            stash.stash_for_persist(&mut params);
            assert_eq!(params.post_filter, PostFilter::None);
            stash.restore_after_load(&mut params);
            assert_eq!(params.post_filter, variant);
            assert!(!stash.sharp_upscale && !stash.anime_upscale && !stash.pixel_art_upscale);
        }

        let mut params = AdjustParams::default();
        let mut stash = PostFilterDowngradeStash {
            sharp_upscale: true,
            anime_upscale: true,
            pixel_art_upscale: true,
        };
        stash.restore_after_load(&mut params);
        assert_eq!(params.post_filter, PostFilter::UpscaleAnime);
        assert!(!stash.sharp_upscale && !stash.anime_upscale && !stash.pixel_art_upscale);
    }

    #[test]
    fn anime_upscale_source_limit_defaults_to_4096_and_roundtrips() {
        let settings = Settings::default();
        assert_eq!(
            settings.anime_upscale_source_limit,
            AnimeUpscaleSourceLimit::Px4096
        );
        assert_eq!(
            serde_json::to_value(AnimeUpscaleSourceLimit::Px2048).unwrap(),
            serde_json::Value::String("px2048".to_owned())
        );
        assert_eq!(
            serde_json::from_value::<AnimeUpscaleSourceLimit>(serde_json::Value::String(
                "unlimited".to_owned(),
            ))
            .unwrap(),
            AnimeUpscaleSourceLimit::Unlimited
        );
    }

    #[test]
    fn video_scale_filter_defaults_to_standard_and_roundtrips_choices() {
        let settings = Settings::default();
        assert_eq!(settings.video_scale_filter, VideoScaleFilter::Standard);
        assert_eq!(
            settings.video_anime4k_budget,
            crate::video::anime4k_policy::VideoAnime4kBudgetPreset::Standard
        );
        assert!(settings.video_anime4k_measurement.is_none());
        for (filter, serialized) in [
            (VideoScaleFilter::Standard, "standard"),
            (VideoScaleFilter::Sharp, "sharp"),
            (VideoScaleFilter::Nearest, "nearest"),
            (VideoScaleFilter::Anime, "anime"),
        ] {
            assert_eq!(
                serde_json::to_value(filter).unwrap(),
                serde_json::Value::String(serialized.to_owned())
            );
        }
        assert_eq!(
            serde_json::from_value::<VideoScaleFilter>(serde_json::Value::String(
                "os_default".to_owned(),
            ))
            .unwrap(),
            VideoScaleFilter::OsDefault
        );
        assert_eq!(
            settings.video_downscale_smoothing_percent,
            DOWNSCALE_SMOOTHING_PERCENT_MIN
        );
        assert_eq!(
            VideoScaleFilter::ALL.map(VideoScaleFilter::next),
            [
                VideoScaleFilter::Standard,
                VideoScaleFilter::Nearest,
                VideoScaleFilter::Sharp,
                VideoScaleFilter::Anime,
                VideoScaleFilter::OsDefault,
            ]
        );
    }

    #[test]
    fn video_anime4k_budget_and_measurement_roundtrip() {
        use crate::video::anime4k_policy::{
            VIDEO_ANIME4K_MEASUREMENT_SCHEMA, VideoAnime4kAdapterKey, VideoAnime4kBudgetPreset,
            VideoAnime4kMeasurementCache, VideoAnime4kMeasurementPoint, VideoAnime4kVariant,
        };

        let mut selected = Settings::default();
        selected.video_anime4k_budget = VideoAnime4kBudgetPreset::Quality;
        selected.video_anime4k_measurement = Some(VideoAnime4kMeasurementCache {
            schema: VIDEO_ANIME4K_MEASUREMENT_SCHEMA,
            adapter: VideoAnime4kAdapterKey {
                luid_low: 1,
                luid_high: 2,
                vendor_id: 3,
                device_id: 4,
                subsystem_id: 5,
                revision: 6,
                driver_version: 7,
                dedicated_video_memory: 8,
                shared_system_memory: 9,
                description: "test adapter".to_string(),
            },
            points: vec![VideoAnime4kMeasurementPoint {
                variant: VideoAnime4kVariant::Small,
                source_width: 960,
                source_height: 540,
                output_width: 1920,
                output_height: 1080,
                gpu_time_us: 123,
            }],
        });

        let loaded: Settings =
            serde_json::from_str(&serde_json::to_string(&selected).unwrap()).unwrap();
        assert_eq!(
            loaded.video_anime4k_budget,
            VideoAnime4kBudgetPreset::Quality
        );
        assert_eq!(
            loaded.video_anime4k_measurement,
            selected.video_anime4k_measurement
        );
    }

    #[test]
    fn removed_separator_facet_kind_deserializes_as_unknown() {
        // v2.5.0 で FacetItemKind::Separator を撤去した後も、旧 settings に残った
        // 文字列は設定全体を破損扱いにせず、未知の種類として安全に読み込む。
        let kind: FacetItemKind = serde_json::from_str(r#""Separator""#).unwrap();
        assert_eq!(kind, FacetItemKind::Unknown);
    }

    #[test]
    fn facet_name_query_is_session_only() {
        let mut filter = FacetFilter::default();
        filter.name_query = "temporary".to_owned();

        let json = serde_json::to_value(&filter).unwrap();
        assert!(json.get("name_query").is_none());

        let loaded: FacetFilter = serde_json::from_value(serde_json::json!({
            "name_query": "stale"
        }))
        .unwrap();
        assert!(loaded.name_query.is_empty());
    }

    /// 種類フィルタの Audio は保存時に kinds から `kind_audio_stash` へ退避され、
    /// 永続化 JSON の kinds に "Audio" が現れない = v2.2.0 (Audio variant も
    /// `#[serde(other)]` 受け皿も無い) がその settings をエラーなく読める。
    /// これが壊れると v2.2.0 へのダウングレードで settings.db が Corrupted 隔離される。
    #[test]
    fn facet_kind_audio_stash_keeps_persisted_form_v22_compatible() {
        let mut ff = FacetFilter::default();
        ff.kinds.insert(FacetItemKind::Audio);
        ff.kinds.insert(FacetItemKind::Image);

        // 保存形: kinds から Audio が消え、stash が立つ。
        let mut persist = ff.clone();
        persist.stash_kind_audio_for_persist();
        let json = serde_json::to_value(&persist).unwrap();
        let kinds = json["kinds"].as_array().unwrap();
        assert!(
            kinds.iter().all(|k| k != "Audio"),
            "persisted kinds must not contain Audio: {kinds:?}"
        );
        assert_eq!(json["kind_audio_stash"], serde_json::Value::Bool(true));

        // v2.2.0 の FacetFilter 形状シミュレーション: Audio variant 無しの enum で
        // deserialize が成功する (未知フィールド kind_audio_stash は無視される)。
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        enum V22Kind {
            Folder,
            Image,
            Video,
            Zip,
            Pdf,
            Archive,
            ZipImage,
            PdfPage,
            Separator,
            SearchContainer,
        }
        #[derive(serde::Deserialize)]
        struct V22Filter {
            #[serde(default)]
            kinds: Vec<V22Kind>,
        }
        let v22: V22Filter =
            serde_json::from_value(json.clone()).expect("v2.2.0 shape must accept persisted form");
        assert_eq!(v22.kinds.len(), 1, "v2.2.0 側には Image だけ見える");

        // 読み戻し: restore で Audio が kinds に戻り、stash は false に正規化される。
        let mut loaded: FacetFilter = serde_json::from_value(json).unwrap();
        loaded.restore_kind_audio_after_load();
        assert!(loaded.kinds.contains(&FacetItemKind::Audio));
        assert!(loaded.kinds.contains(&FacetItemKind::Image));
        assert!(!loaded.kind_audio_stash);

        // stash → restore の往復で元の実行時状態と一致する。
        let mut roundtrip = ff.clone();
        roundtrip.stash_kind_audio_for_persist();
        roundtrip.restore_kind_audio_after_load();
        assert_eq!(roundtrip, ff);
    }

    #[test]
    fn bookmark_state_stash_keeps_persisted_filters_v26_compatible() {
        let mut facet = FacetFilter::default();
        facet.edits.insert(FacetEditFlag::Tagged);
        facet.edits.insert(FacetEditFlag::Bookmarked);
        facet.edits.insert(FacetEditFlag::Unbookmarked);
        let original = facet.clone();
        facet.stash_bookmark_states_for_persist();
        let json = serde_json::to_value(&facet).unwrap();
        let edits = json["edits"].as_array().unwrap();
        assert!(edits.iter().all(|value| value != "Bookmarked"));
        assert!(edits.iter().all(|value| value != "Unbookmarked"));
        assert_eq!(json["bookmarked_stash"], serde_json::Value::Bool(true));
        assert_eq!(json["unbookmarked_stash"], serde_json::Value::Bool(true));

        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        enum V26EditFlag {
            Adjustment,
            AiAdjustment,
            LocalAdjustment,
            Mask,
            Conceal,
            Annotation,
            Rotation,
            Tagged,
            Untagged,
            Rated,
            Unrated,
        }
        #[derive(serde::Deserialize)]
        struct V26FacetFilter {
            #[serde(default)]
            edits: Vec<V26EditFlag>,
        }
        let v26: V26FacetFilter = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(v26.edits.len(), 1);

        let mut loaded: FacetFilter = serde_json::from_value(json).unwrap();
        loaded.restore_bookmark_states_after_load();
        assert_eq!(loaded, original);

        let mut smart = SmartFolderFilter::default();
        smart.edits.insert(FacetEditFlag::Bookmarked);
        smart.stash_bookmark_states_for_persist();
        assert!(!smart.edits.contains(&FacetEditFlag::Bookmarked));
        assert!(smart.bookmarked_stash);
        smart.restore_bookmark_states_after_load();
        assert!(smart.edits.contains(&FacetEditFlag::Bookmarked));
        assert!(!smart.bookmarked_stash);
    }

    #[test]
    fn facet_extended_date_stash_keeps_persisted_form_v25_compatible() {
        let today = FacetCalendarDate::today_local();
        let mut ff = FacetFilter {
            date_preset: Some(FacetDatePreset::Range {
                start: Some(today),
                end: Some(today),
            }),
            ..FacetFilter::default()
        };
        let original = ff.clone();
        ff.stash_extended_date_for_persist();
        let json = serde_json::to_value(&ff).unwrap();
        assert!(json["date_preset"].is_null());
        assert!(!json["date_extended_stash"].is_null());

        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        enum V25DatePreset {
            Last7Days,
            Last30Days,
            Last365Days,
        }
        #[derive(serde::Deserialize)]
        struct V25FacetFilter {
            #[serde(default)]
            date_preset: Option<V25DatePreset>,
        }
        let v25: V25FacetFilter = serde_json::from_value(json.clone())
            .expect("v2.5.0 shape must ignore the extended date carrier");
        assert!(v25.date_preset.is_none());

        let mut loaded: FacetFilter = serde_json::from_value(json).unwrap();
        loaded.restore_extended_date_after_load();
        assert_eq!(loaded, original);

        let mut legacy = FacetFilter {
            date_preset: Some(FacetDatePreset::Last30Days),
            ..FacetFilter::default()
        };
        legacy.stash_extended_date_for_persist();
        assert_eq!(legacy.date_preset, Some(FacetDatePreset::Last30Days));
        assert!(legacy.date_extended_stash.is_none());
    }

    #[test]
    fn facet_extended_size_stash_keeps_persisted_form_compatible() {
        let range = FacetSizePreset::Range {
            min: Some(FacetSizeValue::new(100, FacetSizeUnit::KB)),
            max: Some(FacetSizeValue::new(2, FacetSizeUnit::MB)),
        };
        let mut facet = FacetFilter {
            size_preset: Some(range),
            ..FacetFilter::default()
        };
        let original = facet.clone();
        facet.stash_extended_size_for_persist();
        let json = serde_json::to_value(&facet).unwrap();
        assert!(json["size_preset"].is_null());
        assert!(!json["size_extended_stash"].is_null());

        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        enum LegacySizePreset {
            Under1MiB,
            MiB1To10,
            MiB10To100,
            Over100MiB,
        }
        #[derive(serde::Deserialize)]
        struct LegacyFacetFilter {
            #[serde(default)]
            size_preset: Option<LegacySizePreset>,
        }
        let legacy: LegacyFacetFilter = serde_json::from_value(json.clone())
            .expect("legacy shape must ignore the extended size carrier");
        assert!(legacy.size_preset.is_none());

        let mut loaded: FacetFilter = serde_json::from_value(json).unwrap();
        loaded.restore_extended_size_after_load();
        assert_eq!(loaded, original);

        let mut old_choice = FacetFilter {
            size_preset: Some(FacetSizePreset::MiB10To100),
            ..FacetFilter::default()
        };
        old_choice.stash_extended_size_for_persist();
        assert_eq!(old_choice.size_preset, Some(FacetSizePreset::MiB10To100));
        assert!(old_choice.size_extended_stash.is_none());

        let mut smart = SmartFolderFilter {
            size_preset: Some(range),
            ..SmartFolderFilter::default()
        };
        let smart_original = smart.clone();
        smart.stash_extended_size_for_persist();
        assert!(smart.size_preset.is_none());
        assert_eq!(smart.size_extended_stash, Some(range));
        smart.restore_extended_size_after_load();
        assert_eq!(smart, smart_original);
    }

    #[test]
    fn page_count_details_stash_keeps_persisted_form_v25_compatible() {
        let mut settings = Settings::default();
        settings.details_sort_key = DetailsSortKey::PageCount;
        settings.details_column_order = vec![
            DetailsColumnId::Preview,
            DetailsColumnId::Name,
            DetailsColumnId::PageCount,
            DetailsColumnId::Size,
        ];
        settings.details_column_widths = vec![
            DetailsColumnWidth {
                column: DetailsColumnId::PageCount,
                width: 96.0,
            },
            DetailsColumnWidth {
                column: DetailsColumnId::Size,
                width: 128.0,
            },
        ];

        let mut persisted = settings.clone();
        persisted.stash_details_page_count_for_persist();
        let json = serde_json::to_value(&persisted).unwrap();

        #[derive(serde::Deserialize, Debug, PartialEq, Eq)]
        enum V25DetailsSortKey {
            Toolbar,
            Name,
            Rating,
            Tags,
            Kind,
            Size,
            Modified,
            Created,
            State,
            ImageDimensions,
            VideoDuration,
            VideoDimensions,
            VideoCodec,
        }
        #[derive(serde::Deserialize, Debug, PartialEq, Eq)]
        enum V25DetailsColumnId {
            Preview,
            Name,
            Rating,
            Tags,
            Kind,
            Size,
            Modified,
            Created,
            State,
            ImageDimensions,
            VideoDuration,
            VideoDimensions,
            VideoCodec,
        }
        #[derive(serde::Deserialize)]
        struct V25DetailsColumnWidth {
            column: V25DetailsColumnId,
            width: f32,
        }
        #[derive(serde::Deserialize)]
        struct V25DetailsSettings {
            details_sort_key: V25DetailsSortKey,
            details_column_order: Vec<V25DetailsColumnId>,
            details_column_widths: Vec<V25DetailsColumnWidth>,
        }

        let v25: V25DetailsSettings = serde_json::from_value(json.clone())
            .expect("v2.5.0 shape must ignore the page-count carriers");
        assert_eq!(v25.details_sort_key, V25DetailsSortKey::Toolbar);
        assert_eq!(
            v25.details_column_order,
            vec![
                V25DetailsColumnId::Preview,
                V25DetailsColumnId::Name,
                V25DetailsColumnId::Size,
            ]
        );
        assert!(
            v25.details_column_widths
                .iter()
                .any(|entry| entry.column == V25DetailsColumnId::Size
                    && (entry.width - 128.0).abs() < 0.1)
        );

        let mut loaded: Settings = serde_json::from_value(json).unwrap();
        loaded.sanitize();
        assert_eq!(loaded.details_sort_key, DetailsSortKey::PageCount);
        assert_eq!(
            loaded
                .details_column_order
                .iter()
                .position(|column| *column == DetailsColumnId::PageCount),
            Some(2)
        );
        assert!(
            loaded
                .details_column_widths
                .iter()
                .any(|entry| entry.column == DetailsColumnId::PageCount
                    && (entry.width - 96.0).abs() < 0.1)
        );
        assert!(!loaded.details_page_count_sort_stash);
        assert!(loaded.details_page_count_column_index_stash.is_none());
        assert!(loaded.details_page_count_column_width_stash.is_none());
    }

    #[test]
    fn place_details_stash_keeps_persisted_form_compatible() {
        let mut settings = Settings::default();
        settings.details_sort_key = DetailsSortKey::Place;
        settings.details_column_order = vec![
            DetailsColumnId::Preview,
            DetailsColumnId::Name,
            DetailsColumnId::Place,
            DetailsColumnId::Size,
        ];
        settings.details_column_widths = vec![
            DetailsColumnWidth {
                column: DetailsColumnId::Place,
                width: 180.0,
            },
            DetailsColumnWidth {
                column: DetailsColumnId::Size,
                width: 128.0,
            },
        ];
        settings.details_selection_bar_column_order = vec![
            DetailsColumnId::Preview,
            DetailsColumnId::Name,
            DetailsColumnId::Place,
            DetailsColumnId::Kind,
        ];
        settings.details_selection_bar_column_widths = vec![DetailsColumnWidth {
            column: DetailsColumnId::Place,
            width: 220.0,
        }];

        let mut persisted = settings.clone();
        persisted.stash_details_place_for_persist();
        let json = serde_json::to_value(&persisted).unwrap();

        #[derive(serde::Deserialize, Debug, PartialEq, Eq)]
        enum PreviousDetailsSortKey {
            Toolbar,
            Name,
            Rating,
            Tags,
            Kind,
            PageCount,
            Size,
            Modified,
            Created,
            State,
            ImageDimensions,
            VideoDuration,
            VideoDimensions,
            VideoCodec,
        }
        #[derive(serde::Deserialize, Debug, PartialEq, Eq)]
        enum PreviousDetailsColumnId {
            Preview,
            Name,
            Rating,
            Tags,
            Kind,
            PageCount,
            Size,
            Modified,
            Created,
            State,
            ImageDimensions,
            VideoDuration,
            VideoDimensions,
            VideoCodec,
        }
        #[derive(serde::Deserialize)]
        struct PreviousDetailsColumnWidth {
            column: PreviousDetailsColumnId,
            width: f32,
        }
        #[derive(serde::Deserialize)]
        struct PreviousSettings {
            details_sort_key: PreviousDetailsSortKey,
            details_column_order: Vec<PreviousDetailsColumnId>,
            details_column_widths: Vec<PreviousDetailsColumnWidth>,
            details_selection_bar_column_order: Vec<PreviousDetailsColumnId>,
            details_selection_bar_column_widths: Vec<PreviousDetailsColumnWidth>,
        }

        let previous: PreviousSettings = serde_json::from_value(json.clone())
            .expect("previous shape must ignore the place-column carriers");
        assert_eq!(previous.details_sort_key, PreviousDetailsSortKey::Toolbar);
        assert_eq!(
            previous.details_column_order,
            vec![
                PreviousDetailsColumnId::Preview,
                PreviousDetailsColumnId::Name,
                PreviousDetailsColumnId::Size,
            ]
        );
        assert_eq!(
            previous.details_selection_bar_column_order,
            vec![
                PreviousDetailsColumnId::Preview,
                PreviousDetailsColumnId::Name,
                PreviousDetailsColumnId::Kind,
            ]
        );
        assert_eq!(previous.details_column_widths.len(), 1);
        assert_eq!(
            previous.details_column_widths[0].column,
            PreviousDetailsColumnId::Size
        );
        assert!((previous.details_column_widths[0].width - 128.0).abs() < 0.1);
        assert!(previous.details_selection_bar_column_widths.is_empty());

        let mut loaded: Settings = serde_json::from_value(json).unwrap();
        loaded.sanitize();
        assert_eq!(loaded.details_sort_key, DetailsSortKey::Place);
        assert_eq!(
            loaded
                .details_column_order
                .iter()
                .position(|column| *column == DetailsColumnId::Place),
            Some(2)
        );
        assert!(loaded.details_column_widths.iter().any(|entry| {
            entry.column == DetailsColumnId::Place && (entry.width - 180.0).abs() < 0.1
        }));
        assert_eq!(
            loaded
                .details_selection_bar_column_order
                .iter()
                .position(|column| *column == DetailsColumnId::Place),
            Some(2)
        );
        assert!(
            loaded
                .details_selection_bar_column_widths
                .iter()
                .any(|entry| {
                    entry.column == DetailsColumnId::Place && (entry.width - 220.0).abs() < 0.1
                })
        );
        assert!(!loaded.details_place_sort_stash);
        assert!(loaded.details_place_column_index_stash.is_none());
        assert!(loaded.details_place_column_width_stash.is_none());
        assert!(
            loaded
                .details_selection_bar_place_column_index_stash
                .is_none()
        );
        assert!(
            loaded
                .details_selection_bar_place_column_width_stash
                .is_none()
        );
    }

    #[test]
    fn extended_details_column_stashes_preserve_relative_order() {
        let mut settings = Settings::default();
        settings.details_column_order = DetailsColumnId::default_order().to_vec();
        settings.details_selection_bar_column_order = DetailsColumnId::default_order().to_vec();
        settings.details_selection_bar_column_order.rotate_left(4);
        settings.details_sort_key = DetailsSortKey::RatedAt;
        settings.details_column_widths = vec![DetailsColumnWidth {
            column: DetailsColumnId::RatedAt,
            width: 154.0,
        }];
        settings.details_selection_bar_column_widths = vec![DetailsColumnWidth {
            column: DetailsColumnId::RatedAt,
            width: 176.0,
        }];
        let expected_details_without_rated_at = settings
            .details_column_order
            .iter()
            .copied()
            .filter(|column| {
                !matches!(
                    column,
                    DetailsColumnId::RatedAt | DetailsColumnId::AppliedAt
                )
            })
            .collect::<Vec<_>>();
        let expected_selection_bar_without_rated_at = settings
            .details_selection_bar_column_order
            .iter()
            .copied()
            .filter(|column| {
                !matches!(
                    column,
                    DetailsColumnId::RatedAt | DetailsColumnId::AppliedAt
                )
            })
            .collect::<Vec<_>>();

        let mut persisted = settings.clone();
        // save_full と同じ順序。RatedAt は位置を保存せず、Place / PageCount は
        // 読み込み時の復元順と逆順に退避して、既知列同士の位置を保つ。
        persisted.stash_details_rated_at_for_persist();
        persisted.stash_details_place_for_persist();
        persisted.stash_details_page_count_for_persist();
        let json = serde_json::to_string(&persisted).unwrap();
        let persisted_fields: serde_json::Value = serde_json::from_str(&json).unwrap();
        for key in [
            "details_sort_key",
            "details_column_order",
            "details_column_widths",
            "details_selection_bar_column_order",
            "details_selection_bar_column_widths",
        ] {
            assert!(
                !persisted_fields[key].to_string().contains("RatedAt"),
                "{key} must remain readable by older details settings"
            );
        }

        let mut loaded: Settings = serde_json::from_str(&json).unwrap();
        loaded.sanitize();
        let loaded_details_without_rated_at = loaded
            .details_column_order
            .iter()
            .copied()
            .filter(|column| {
                !matches!(
                    column,
                    DetailsColumnId::RatedAt | DetailsColumnId::AppliedAt
                )
            })
            .collect::<Vec<_>>();
        let loaded_selection_bar_without_rated_at = loaded
            .details_selection_bar_column_order
            .iter()
            .copied()
            .filter(|column| {
                !matches!(
                    column,
                    DetailsColumnId::RatedAt | DetailsColumnId::AppliedAt
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            loaded_details_without_rated_at,
            expected_details_without_rated_at
        );
        assert_eq!(
            loaded_selection_bar_without_rated_at,
            expected_selection_bar_without_rated_at
        );
        assert_eq!(
            loaded.details_column_order.last(),
            Some(&DetailsColumnId::AppliedAt)
        );
        assert_eq!(
            loaded.details_selection_bar_column_order.last(),
            Some(&DetailsColumnId::AppliedAt)
        );
        assert_eq!(loaded.details_rated_at_width, Some(154.0));
        assert_eq!(loaded.details_selection_bar_rated_at_width, Some(176.0));
        assert_eq!(loaded.details_sort_key, DetailsSortKey::Toolbar);
    }

    #[test]
    fn applied_at_details_stash_keeps_old_fields_readable_and_preserves_column_settings() {
        // A previous reader knows neither AppliedAt nor the added dedicated fields.
        #[derive(Debug, serde::Deserialize, PartialEq, Eq)]
        enum PreviousColumn {
            Name,
            Size,
        }
        #[derive(Debug, serde::Deserialize, PartialEq, Eq)]
        enum PreviousSort {
            Toolbar,
        }
        #[derive(serde::Deserialize)]
        struct PreviousWidth {
            column: PreviousColumn,
            width: f32,
        }
        #[derive(serde::Deserialize)]
        struct PreviousSettings {
            sort_order: SortOrder,
            details_sort_key: PreviousSort,
            details_column_order: Vec<PreviousColumn>,
            details_column_widths: Vec<PreviousWidth>,
            details_selection_bar_column_order: Vec<PreviousColumn>,
            details_selection_bar_column_widths: Vec<PreviousWidth>,
        }

        let mut live = Settings {
            sort_order: SortOrder::DateDesc,
            tag_view_sort: crate::tag_view::TagViewSort::AppliedAtAsc,
            details_sort_key: DetailsSortKey::AppliedAt,
            details_column_order: vec![
                DetailsColumnId::Name,
                DetailsColumnId::AppliedAt,
                DetailsColumnId::Size,
            ],
            details_column_widths: vec![
                DetailsColumnWidth {
                    column: DetailsColumnId::AppliedAt,
                    width: 177.0,
                },
                DetailsColumnWidth {
                    column: DetailsColumnId::Size,
                    width: 120.0,
                },
            ],
            details_show_applied_at: false,
            details_selection_bar_column_order: vec![
                DetailsColumnId::AppliedAt,
                DetailsColumnId::Name,
            ],
            details_selection_bar_column_widths: vec![DetailsColumnWidth {
                column: DetailsColumnId::AppliedAt,
                width: 233.0,
            }],
            details_selection_bar_show_applied_at: false,
            ..Settings::default()
        };
        live.stash_details_rated_at_for_persist();
        let value = serde_json::to_value(&live).unwrap();
        let previous: PreviousSettings = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(previous.sort_order, SortOrder::DateDesc);
        assert_eq!(previous.details_sort_key, PreviousSort::Toolbar);
        assert_eq!(
            previous.details_column_order,
            [PreviousColumn::Name, PreviousColumn::Size]
        );
        assert_eq!(previous.details_column_widths.len(), 1);
        assert_eq!(
            previous.details_column_widths[0].column,
            PreviousColumn::Size
        );
        assert_eq!(previous.details_column_widths[0].width, 120.0);
        assert_eq!(
            previous.details_selection_bar_column_order,
            [PreviousColumn::Name]
        );
        assert!(previous.details_selection_bar_column_widths.is_empty());

        let mut loaded: Settings = serde_json::from_value(value).unwrap();
        loaded.sanitize();
        assert_eq!(
            loaded.tag_view_sort,
            crate::tag_view::TagViewSort::AppliedAtAsc
        );
        assert_eq!(loaded.details_sort_key, DetailsSortKey::Toolbar);
        assert_eq!(loaded.details_applied_at_width, Some(177.0));
        assert_eq!(loaded.details_selection_bar_applied_at_width, Some(233.0));
        assert!(!loaded.details_show_applied_at);
        assert!(!loaded.details_selection_bar_show_applied_at);
        assert!(
            loaded
                .details_column_order
                .contains(&DetailsColumnId::AppliedAt)
        );
        assert!(
            loaded
                .details_selection_bar_column_order
                .contains(&DetailsColumnId::AppliedAt)
        );

        loaded.details_applied_at_width = Some(f32::NAN);
        loaded.details_selection_bar_applied_at_width = Some(900.0);
        loaded.sanitize();
        assert_eq!(loaded.details_applied_at_width, None);
        assert_eq!(loaded.details_selection_bar_applied_at_width, Some(800.0));
    }

    #[test]
    fn stack_separator_defaults_to_underscore_when_missing() {
        // v2.0.0 で追加したファイル名スタックの区切り文字は、旧 settings JSON
        // (フィールド無し) を読んだとき既定 '_' になる (docs/filename-stack-plan.md §6)。
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.stack_separator, '_');
    }

    #[test]
    fn grid_display_order_defaults_to_existing_compatible_rows_when_missing() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.grid_display_order, GridDisplayOrder::default());
        assert_eq!(
            s.grid_display_order.rows()[0],
            [GridItemDisplayKind::Folder, GridItemDisplayKind::Archive]
        );
        assert_eq!(
            s.grid_display_order.rows()[1],
            [GridItemDisplayKind::Image, GridItemDisplayKind::VideoAudio]
        );
    }

    #[test]
    fn grid_display_order_normalizes_duplicates_unknown_and_missing_categories() {
        let order: GridDisplayOrder =
            serde_json::from_str(r#"[["folder","folder","future_kind"],["video_audio"],[],[]]"#)
                .unwrap();
        assert_eq!(
            order.rows()[0],
            [GridItemDisplayKind::Folder, GridItemDisplayKind::Archive]
        );
        assert_eq!(
            order.rows()[1],
            [GridItemDisplayKind::VideoAudio, GridItemDisplayKind::Image]
        );
        assert!(order.rows()[2].is_empty());
        assert!(order.rows()[3].is_empty());

        let corrupt: GridDisplayOrder = serde_json::from_str(r#"{"bad":true}"#).unwrap();
        assert_eq!(corrupt, GridDisplayOrder::default());
    }

    #[test]
    fn toolbar_cols_aspect_sort_dropdown_default_only_for_new_installs() {
        // v2.0.0: 既定ツールバーの幅を狭くするため、列 / 比率 / ソートの表示形式は
        // **新規インストールだけ** プルダウンを既定にする。既存ユーザー (v1.9.0 から更新 =
        // settings.db に当該キーが無い) は展開 (Buttons) のまま維持する。
        //
        // - 新規インストール経路 = `Settings::default()` → プルダウン。
        let d = Settings::default();
        assert_eq!(d.toolbar_cols_display, ToolbarSectionDisplay::Dropdown);
        assert_eq!(d.toolbar_aspect_display, ToolbarSectionDisplay::Dropdown);
        assert_eq!(d.toolbar_sort_display, ToolbarSectionDisplay::Dropdown);

        // - 既存ユーザー経路 = settings_db の `from_value(map)` で当該キーが欠けている状態。
        //   `#[serde(default)]` = `ToolbarSectionDisplay::default()` = Buttons (展開) になる。
        //   ここを Buttons に固定しておくことが「既存ユーザーは変わらない」契約の要。
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(loaded.toolbar_cols_display, ToolbarSectionDisplay::Buttons);
        assert_eq!(
            loaded.toolbar_aspect_display,
            ToolbarSectionDisplay::Buttons
        );
        assert_eq!(loaded.toolbar_sort_display, ToolbarSectionDisplay::Buttons);

        // お気に入り / タグ / 本棚は今回の変更対象外: 新規・既存とも展開のまま。
        assert_eq!(d.toolbar_favorites_display, ToolbarSectionDisplay::Buttons);
        assert_eq!(
            loaded.toolbar_favorites_display,
            ToolbarSectionDisplay::Buttons
        );
    }

    #[test]
    fn collection_toolbar_defaults_roundtrip_and_old_order_appends_the_new_section() {
        let defaults = Settings::default();
        assert!(defaults.show_toolbar_collections);
        assert_eq!(
            defaults.toolbar_collections_display,
            ToolbarSectionDisplay::Buttons
        );
        assert!(!defaults.toolbar_collections_collapsed);
        assert_eq!(
            ToolbarSectionId::default_order()[2],
            ToolbarSectionId::Bookshelf
        );
        assert_eq!(
            ToolbarSectionId::default_order()[3],
            ToolbarSectionId::Collections
        );

        let old_order = ToolbarSectionId::default_order()
            .iter()
            .copied()
            .filter(|section| *section != ToolbarSectionId::Collections)
            .collect::<Vec<_>>();
        let upgraded = ToolbarSectionId::ordered_with_fallback(&old_order);
        assert_eq!(upgraded[..old_order.len()], old_order);
        assert_eq!(upgraded.last(), Some(&ToolbarSectionId::Collections));

        let mut customized = Settings::default();
        customized.show_toolbar_collections = false;
        customized.toolbar_collections_display = ToolbarSectionDisplay::Collapsible;
        let target = Uuid::new_v4();
        customized.toolbar_collection_target_id = Some(target);
        let pinned = Uuid::new_v4();
        customized.pinned_collections = vec![pinned];
        customized.toolbar_collections_collapsed = true;
        let json = serde_json::to_string(&customized).unwrap();
        let mut loaded: Settings = serde_json::from_str(&json).unwrap();
        loaded.sanitize();
        assert!(!loaded.show_toolbar_collections);
        assert_eq!(
            loaded.toolbar_collections_display,
            ToolbarSectionDisplay::Collapsible
        );
        assert_eq!(loaded.toolbar_collection_target_id, Some(target));
        assert_eq!(loaded.pinned_collections, vec![pinned]);
        assert!(loaded.toolbar_collections_collapsed);

        let mut compact = Settings::default();
        compact.toolbar_collections_display = ToolbarSectionDisplay::Dropdown;
        compact.sanitize();
        assert_eq!(
            compact.toolbar_collections_display,
            ToolbarSectionDisplay::Buttons,
            "legacy compact collection toolbar values normalize to the bookshelf layout"
        );
    }

    #[test]
    fn stack_separator_roundtrips() {
        let mut s = Settings::default();
        s.stack_separator = '-';
        let json = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.stack_separator, '-');
    }

    #[test]
    fn toolbar_section_display_unknown_is_tolerant() {
        // 旧バイナリ × 新データ: 未知の表示形式はエラーにならず Unknown (= 展開扱い)。
        let v: ToolbarSectionDisplay = serde_json::from_str("\"FutureMode\"").unwrap();
        assert_eq!(v, ToolbarSectionDisplay::Unknown);
        assert_eq!(v.label(), "展開");
    }

    #[test]
    fn toolbar_section_display_known_variants_roundtrip() {
        for m in ToolbarSectionDisplay::all_with_collapsible() {
            let s = serde_json::to_string(m).unwrap();
            let back: ToolbarSectionDisplay = serde_json::from_str(&s).unwrap();
            assert_eq!(*m, back);
        }
    }

    #[test]
    fn tools_menu_v411_legacy_json_file_uses_shared_migration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let fixture = format!(
            "{{\"menu_layout\":{}}}",
            crate::keymap::V411_MENU_LAYOUT_FIXTURE
        );
        std::fs::write(&path, fixture).unwrap();
        let LoadFileResult::Ok(loaded) = try_parse_settings_file(&path) else {
            panic!("released legacy settings JSON must remain readable");
        };
        let expected: crate::keymap::MenuLayoutSettings =
            serde_json::from_str(crate::keymap::V411_MENU_LAYOUT_FIXTURE).unwrap();
        assert_eq!(loaded.menu_layout, expected);
        assert_eq!(
            serde_json::from_str::<Settings>(&serde_json::to_string(&loaded).unwrap())
                .unwrap()
                .menu_layout,
            expected
        );
    }

    #[test]
    fn menu_layout_defaults_to_catalog_order_when_missing() {
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            loaded.menu_layout,
            crate::keymap::MenuLayoutSettings::default()
        );
        assert_eq!(
            crate::keymap::resolve_menu_layout(&loaded.menu_layout),
            crate::keymap::resolve_menu_layout(&crate::keymap::MenuLayoutSettings::default())
        );
    }

    #[test]
    fn menu_layout_roundtrips_in_settings_as_stable_names() {
        let mut s = Settings::default();
        s.menu_layout = crate::keymap::MenuLayoutSettings {
            top_menu_order: vec!["Help".to_string(), "File".to_string()],
            command_order: vec![crate::keymap::MenuCommandOrderSettings {
                parent: "Help".to_string(),
                commands: vec!["HelpAbout".to_string(), "HelpOpenManual".to_string()],
            }],
            hidden_commands: vec!["HelpOpenLogs".to_string()],
        };

        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("HelpAbout"));
        assert!(!json.contains("ヘルプ"));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.menu_layout, s.menu_layout);
    }

    #[test]
    fn context_menu_layout_defaults_when_missing_and_roundtrips_stable_ids() {
        use crate::context_menu_model::{
            ContextMenuItemId, ContextMenuLayoutSettings, ContextMenuOrderSettings,
            ContextMenuParentId, ContextMenuSeparatorBefore, ContextMenuSeparatorSettings,
        };

        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            loaded.context_menu_layout,
            ContextMenuLayoutSettings::default()
        );

        let mut settings = Settings::default();
        settings.context_menu_layout = ContextMenuLayoutSettings {
            order: vec![ContextMenuOrderSettings {
                parent: ContextMenuParentId::Root.stable_name().to_string(),
                items: vec![
                    ContextMenuItemId::Rename.stable_name().to_string(),
                    ContextMenuItemId::CutFiles.stable_name().to_string(),
                ],
            }],
            hidden_items: vec![ContextMenuItemId::CopyPath.stable_name().to_string()],
            separators: vec![ContextMenuSeparatorSettings {
                item: ContextMenuItemId::Rename.stable_name().to_string(),
                before: ContextMenuSeparatorBefore::Present,
            }],
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains("Rename"));
        assert!(!json.contains("名前の変更"));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.context_menu_layout, settings.context_menu_layout);
    }

    // -- Settings defaults --

    #[test]
    fn missing_show_hidden_files_defaults_to_false() {
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(!loaded.show_hidden_files);
    }

    #[test]
    fn text_smart_snap_defaults_on_and_roundtrips_off() {
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(loaded.text_smart_snap_enabled);

        let mut selected = Settings::default();
        selected.text_smart_snap_enabled = false;
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&selected).unwrap()).unwrap();
        assert!(!restored.text_smart_snap_enabled);
    }

    #[test]
    fn missing_edit_preview_cache_settings_default_to_enabled_one_gb() {
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(loaded.edit_preview_cache_enabled);
        assert_eq!(
            loaded.edit_preview_cache_max_bytes,
            crate::edit_preview_cache::DEFAULT_MAX_BYTES
        );
    }

    #[test]
    fn cache_book_cover_only_defaults_off_and_survives_preferences_merge() {
        assert!(!Settings::default().cache_book_cover_only);
        let legacy: Settings = serde_json::from_str(r#"{"cache_policy":"Always"}"#).unwrap();
        assert!(!legacy.cache_book_cover_only);
        for enabled in [true, false] {
            let mut edited = Settings {
                cache_book_cover_only: enabled,
                ..Settings::default()
            };
            let mut live = Settings {
                cache_book_cover_only: !enabled,
                ..Settings::default()
            };
            edited.overwrite_non_preferences_from(&mut live);
            assert_eq!(edited.cache_book_cover_only, enabled);
            let loaded: Settings =
                serde_json::from_value(serde_json::to_value(&edited).unwrap()).unwrap();
            assert_eq!(loaded.cache_book_cover_only, enabled);
        }
    }

    #[test]
    fn metadata_export_recursive_defaults_to_true() {
        assert!(Settings::default().metadata_export_recursive);

        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(loaded.metadata_export_recursive);

        let mut selected = Settings::default();
        selected.metadata_export_recursive = false;
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&selected).unwrap()).unwrap();
        assert!(!restored.metadata_export_recursive);
    }

    #[test]
    fn startup_maximized_follows_the_chosen_state() {
        // 「通常」は前回が最大化でも最大化しない。
        assert!(!resolve_startup_maximized(StartupWindowState::Normal, true));
        assert!(!resolve_startup_maximized(
            StartupWindowState::Normal,
            false
        ));
        // 「最大化」は前回の状態に関係なく最大化する。
        assert!(resolve_startup_maximized(
            StartupWindowState::Maximized,
            false
        ));
        assert!(resolve_startup_maximized(
            StartupWindowState::Maximized,
            true
        ));
        // 「前回終了時の状態」だけが保存済み flag を見る。これが既定。
        assert!(resolve_startup_maximized(
            StartupWindowState::RememberLast,
            true
        ));
        assert!(!resolve_startup_maximized(
            StartupWindowState::RememberLast,
            false
        ));
    }

    #[test]
    fn window_state_survives_a_settings_round_trip() {
        let mut saved = Settings::default();
        saved.startup_window_state = StartupWindowState::RememberLast;
        saved.window_maximized = true;
        saved.window_pos = Some([120.0, 80.0]);
        saved.window_size = Some([1600.0, 900.0]);

        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(
            restored.startup_window_state,
            StartupWindowState::RememberLast
        );
        assert!(restored.window_maximized);
        // 最大化 flag は復元矩形を潰さない。最大化を解いたときの戻り先が要るので、
        // 両者は別のフィールドとして往復する必要がある。
        assert_eq!(restored.window_pos, Some([120.0, 80.0]));
        assert_eq!(restored.window_size, Some([1600.0, 900.0]));
    }

    #[test]
    fn unknown_startup_window_state_falls_back_to_the_default() {
        // 新しい選択肢を足した版で書いた設定を古い版が読む経路。既定へ落として
        // 起動できることを保証する。
        let loaded: Settings =
            serde_json::from_str(r#"{"startup_window_state":"tiled_to_the_left"}"#).unwrap();
        assert_eq!(
            loaded.startup_window_state,
            StartupWindowState::RememberLast
        );
    }

    #[test]
    fn updating_from_an_older_version_does_not_change_the_first_start() {
        // v3.2.0 までの設定にはこの field も最大化 flag も無い。既定が
        // 「前回終了時の状態」でも、記録が無い以上は通常ウィンドウで起動する。
        // 更新直後に勝手に最大化しないことを固定する。
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            loaded.startup_window_state,
            StartupWindowState::RememberLast
        );
        assert!(!loaded.window_maximized);
        assert!(!resolve_startup_maximized(
            loaded.startup_window_state,
            loaded.window_maximized
        ));
    }

    #[test]
    fn preferences_ok_keeps_the_edited_startup_window_state() {
        // 環境設定 OK は編集済みコピーを live 値で上書きするが、対象は実行時状態だけ。
        // 起動状態は利用者が今そこで選んだ設定なので巻き戻してはいけない。
        let mut edited = Settings::default();
        edited.startup_window_state = StartupWindowState::Maximized;
        edited.window_maximized = false;

        let mut live = Settings::default();
        live.startup_window_state = StartupWindowState::Normal;
        live.window_maximized = true;

        edited.overwrite_non_preferences_from(&mut live);

        assert_eq!(edited.startup_window_state, StartupWindowState::Maximized);
        assert!(edited.window_maximized);
    }

    #[test]
    fn preferences_ok_keeps_edited_external_tools() {
        let mut edited = Settings::default();
        edited.external_tools = vec![crate::external_tool::ExternalTool {
            id: crate::external_tool::ExternalToolId(23),
            name: "Edited Tool".to_string(),
            ..crate::external_tool::ExternalTool::defaults_for_viewing()
        }];
        let mut live = Settings::default();
        live.external_tools = vec![crate::external_tool::ExternalTool {
            id: crate::external_tool::ExternalToolId(17),
            name: "Live Tool".to_string(),
            ..crate::external_tool::ExternalTool::defaults_for_editing()
        }];

        edited.overwrite_non_preferences_from(&mut live);

        assert_eq!(edited.external_tools.len(), 1);
        assert_eq!(
            edited.external_tools[0].id,
            crate::external_tool::ExternalToolId(23)
        );
        assert_eq!(edited.external_tools[0].name, "Edited Tool");
    }

    #[test]
    fn legacy_json_open_with_shapes_deserialize_with_context_specific_rules() {
        let dir = tempfile::TempDir::new().unwrap();
        let existing = dir.path().join("editor.exe");
        std::fs::write(&existing, b"test").unwrap();
        let missing_custom = dir.path().join("missing-custom.exe");
        let mut value = serde_json::to_value(Settings::default()).unwrap();
        let map = value.as_object_mut().unwrap();
        map.insert(
            "recent_open_with_apps".to_string(),
            serde_json::json!([
                {
                    "display_name": "Editor",
                    "exe_path": existing.to_string_lossy()
                },
                {
                    "display_name": "フォト",
                    "exe_path": "フォト"
                }
            ]),
        );
        map.insert(
            "custom_open_with_apps".to_string(),
            serde_json::json!([{
                "display_name": "Missing custom editor",
                "exe_path": missing_custom.to_string_lossy()
            }]),
        );

        let loaded: Settings = serde_json::from_value(value).unwrap();

        assert_eq!(
            loaded.recent_open_with_apps[0].launch,
            crate::external_tool::ExternalToolLaunch::Executable(existing)
        );
        assert_eq!(
            loaded.recent_open_with_apps[1].launch,
            crate::external_tool::ExternalToolLaunch::Association {
                handler_id: "フォト".to_string()
            }
        );
        assert_eq!(
            loaded.custom_open_with_apps,
            vec![LegacyOpenWithApp {
                display_name: "Missing custom editor".to_string(),
                exe_path: missing_custom.to_string_lossy().into_owned(),
            }]
        );
    }

    #[test]
    fn folder_thumb_layout_defaults_and_serialization_roundtrip() {
        let legacy: Settings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(legacy.folder_thumb_layout, FolderThumbLayout::Single);
        for &layout in FolderThumbLayout::all() {
            let settings = Settings {
                folder_thumb_layout: layout,
                ..Settings::default()
            };
            let json = serde_json::to_value(&settings).unwrap();
            assert_eq!(
                json["folder_thumb_layout"],
                serde_json::to_value(layout).unwrap()
            );
            let restored: Settings = serde_json::from_value(json).unwrap();
            assert_eq!(restored.folder_thumb_layout, layout);
        }
    }

    #[test]
    fn v6_defaults_match_missing_fields_and_favorite_view_state() {
        use crate::ring_shortcut::{RingShortcutSettings, ViewerShortRightClickAction};

        let missing: Settings = serde_json::from_str("{}").unwrap();
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        for settings in [
            Settings::default(),
            missing,
            db.load_into_settings().unwrap(),
        ] {
            assert_eq!(settings.archive_cache_max_bytes, 20_000 * 1_000_000);
            assert!(settings.thumb_show_image_names);
            assert_eq!(settings.grid_cols, 6);
            assert_eq!(FavoriteViewState::from_settings(&settings).grid_cols, 6);
            assert!(!settings.show_address_bar_folder_pin);
            assert_eq!(
                settings.ring_shortcuts.short_right_click_image,
                ViewerShortRightClickAction::ContextMenu
            );
            assert_eq!(
                settings.ring_shortcuts.short_right_click_video,
                ViewerShortRightClickAction::ContextMenu
            );
        }
        assert_eq!(
            ViewerShortRightClickAction::default(),
            ViewerShortRightClickAction::ContextMenu
        );
        let ring = RingShortcutSettings::default();
        assert_eq!(
            ring.short_right_click_image,
            ViewerShortRightClickAction::ContextMenu
        );
        assert_eq!(
            ring.short_right_click_video,
            ViewerShortRightClickAction::ContextMenu
        );
    }

    #[test]
    fn v6_defaults_preserve_saved_values_in_json_and_db() {
        use crate::ring_shortcut::ViewerShortRightClickAction;

        let saved: Settings = serde_json::from_str(
            r#"{"archive_cache_max_bytes":0,"thumb_show_image_names":false,"grid_cols":4,
                "show_address_bar_folder_pin":true,"ring_shortcuts":{
                "short_right_click_image":"close_fullscreen",
                "short_right_click_video":"close_fullscreen"}}"#,
        )
        .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        db.save_full(&saved).unwrap();
        for settings in [saved, db.load_into_settings().unwrap()] {
            assert_eq!(settings.archive_cache_max_bytes, 0);
            assert!(!settings.thumb_show_image_names);
            assert_eq!(settings.grid_cols, 4);
            assert!(settings.show_address_bar_folder_pin);
            assert_eq!(
                settings.ring_shortcuts.short_right_click_image,
                ViewerShortRightClickAction::CloseFullscreen
            );
            assert_eq!(
                settings.ring_shortcuts.short_right_click_video,
                ViewerShortRightClickAction::CloseFullscreen
            );
        }
    }

    #[test]
    fn settings_default_values() {
        let s = Settings::default();
        assert_eq!(s.grid_cols, 6);
        assert_eq!(s.thumb_aspect, ThumbAspect::Square);
        assert!(s.favorites.is_empty());
        assert!(s.last_folder.is_none());
        assert_eq!(s.startup_folder_mode, StartupFolderMode::Previous);
        assert!(s.startup_folder_path.is_none());
        assert!(s.reading_history_enabled);
        assert_eq!(
            s.reading_history_limit,
            crate::reading_history_db::READING_HISTORY_LIMIT_DEFAULT
        );
        assert!(s.recent_folders.is_empty());
        assert!(s.external_tools.is_empty());
        assert_eq!(s.quick_folder_slots, [None, None]);
        assert_eq!(
            s.quick_folder_drive_current_dirs,
            [BTreeMap::new(), BTreeMap::new()]
        );
        assert!(s.window_pos.is_none());
        assert!(s.window_size.is_none());
        assert!(!s.window_maximized);
        assert_eq!(s.startup_window_state, StartupWindowState::RememberLast);
        assert_eq!(s.prefetch_back, 4);
        assert_eq!(s.prefetch_forward, 12);
        assert_eq!(
            s.retained_final_ai_cache_max_entries,
            RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_DEFAULT
        );
        assert_eq!(
            s.retained_final_ai_cache_max_mib,
            RETAINED_FINAL_AI_CACHE_MAX_MIB_DEFAULT
        );
        assert_eq!(s.folder_skip_limit, 5);
        assert!(!s.show_hidden_files);
        assert_eq!(s.sort_order, SortOrder::FileName);
        assert_eq!(s.folder_thumb_sort, SortOrder::FileName);
        assert_eq!(s.folder_thumb_layout, FolderThumbLayout::Single);
        assert_eq!(s.subfolder_expansion_order, SubfolderExpansionOrder::Flat);
        assert_eq!(
            s.subfolder_expansion_max_depth,
            SUBFOLDER_EXPANSION_MAX_DEPTH_DEFAULT
        );
        assert!(s.subfolder_expansion_filter_kinds.is_empty());
        assert!(s.subfolder_expansion_filter_date_preset.is_none());
        assert!(s.subfolder_expansion_filter_size_preset.is_none());
        assert_eq!(s.thumb_px, 512);
        assert_eq!(s.thumb_quality, 75);
        assert_eq!(s.cache_policy, CachePolicy::Auto);
        assert!(!s.cache_book_cover_only);
        assert_eq!(s.cache_threshold_ms, 25);
        assert_eq!(s.cache_size_threshold_bytes, 2_000_000);
        assert!(s.cache_videos_always);
        assert!(s.cache_webp_always);
        assert!(s.edit_preview_cache_enabled);
        assert_eq!(
            s.edit_preview_cache_max_bytes,
            crate::edit_preview_cache::DEFAULT_MAX_BYTES
        );
        assert_eq!(s.archive_cache_max_bytes, 20_000 * 1_000_000);
        assert_eq!(s.archive_file_handling, ArchiveFileHandling::Convert);
        assert_eq!(s.epub_file_handling, EpubFileHandling::Ask);
        assert!(s.archive_convert_without_dialog);
        assert_eq!(s.thumb_prev_pages, 2);
        assert_eq!(s.thumb_next_pages, 4);
        assert_eq!(s.gpu_memory_percent, 50);
        assert!(s.thumb_idle_upgrade);
        assert_eq!(s.spread_page_gap_px, 4);
        assert_eq!(s.continuous_reading_gap_px, 20);
        assert_eq!(
            s.fullscreen_image_margin_color,
            FULLSCREEN_IMAGE_MARGIN_COLOR_DEFAULT
        );
        assert_eq!(s.slideshow_interval_secs, 3.0);
        assert_eq!(s.slideshow_continuous_wait_secs, 1.5);
        assert_eq!(s.slideshow_continuous_scroll_secs, 0.2);
        assert_eq!(s.slideshow_continuous_scroll_percent, 50);
        assert_eq!(s.fullscreen_fit_mode, FullscreenFitMode::Page);
        assert_eq!(
            s.downscale_smoothing_percent,
            DOWNSCALE_SMOOTHING_PERCENT_MIN
        );
        assert!(!s.fullscreen_seek_bar_locked);
        assert!(!s.still_seek_strip_locked);
        assert!(!s.fullscreen_top_bar_locked);
        assert_eq!(s.fullscreen_fixed_bar_gap_px, 0);
        assert_eq!(
            s.fullscreen_seek_direction,
            FullscreenSeekDirection::FollowReading
        );
        assert_eq!(
            s.fullscreen_horizontal_cursor_direction,
            FullscreenHorizontalCursorDirection::FollowPage
        );
        assert!(s.fullscreen_page_number_overlay);
        assert!(!s.fullscreen_keep_on_app_switch);
        assert!(!s.fullscreen_navigator_visible);
        assert_eq!(
            s.fullscreen_navigator_corner,
            FullscreenNavigatorCorner::BottomRight
        );
        assert_eq!(
            s.panorama_projection,
            crate::panorama::PanoProjection::Perspective
        );
        assert_eq!(
            s.fullscreen_navigator_size,
            FULLSCREEN_NAVIGATOR_SIZE_DEFAULT
        );
        assert_eq!(
            s.fullscreen_cursor_hide_delay_secs,
            FULLSCREEN_CURSOR_HIDE_DELAY_DEFAULT_SECS
        );
        assert_eq!(s.fullscreen_jump_mode, FullscreenJumpMode::Percent);
        assert_eq!(s.fullscreen_jump_percent, FULLSCREEN_JUMP_PERCENT_DEFAULT);
        assert_eq!(s.fullscreen_fixed_jump_count, 10);
        assert_eq!(s.continuous_reading_wheel_scroll_percent, 20);
        assert_eq!(s.continuous_reading_key_scroll_percent, 16);
        assert_eq!(s.continuous_reading_gamepad_scroll_percent_per_sec, 130);
        assert!(!s.auto_fullscreen_zip_pdf);
        assert!(!s.auto_fullscreen_image_folders);
        assert!(s.show_toolbar_favorites);
        assert!(s.show_toolbar_tags);
        assert!(!s.folder_tree_pane_visible);
        assert_eq!(s.folder_tree_sort_order, FolderTreeSortOrder::NameAsc);
        assert_eq!(
            s.folder_tree_pane_width_ratio,
            default_folder_tree_pane_width_ratio()
        );
        assert!(s.show_toolbar_folder);
        assert!(s.show_toolbar_folder_tree_button);
        assert!(s.show_toolbar_effetune);
        assert!(s.show_toolbar_bookshelf);
        assert!(s.show_address_bar_history_nav);
        assert!(s.show_address_bar_quick_folders);
        assert!(s.show_toolbar_parent_button);
        assert!(!s.show_toolbar_physical_parent_button);
        assert!(s.show_toolbar_prev_folder);
        assert!(s.show_toolbar_next_folder);
        assert!(s.show_toolbar_rating);
        assert!(s.show_toolbar_facet_filter);
        assert!(s.show_address_bar_favorite_button);
        assert!(s.show_address_bar_history_menu);
        assert!(!s.show_address_bar_folder_pin);
        assert!(s.show_address_bar_stack_toggle);
        assert!(s.show_address_bar_omitted_entries);
        assert!(s.show_location_drive_list);
        assert!(s.show_location_reading_history);
        assert!(s.show_location_rating);
        assert!(s.show_location_bookshelf);
        assert!(s.show_location_file_organize_destinations);
        assert!(s.show_location_desktop);
        assert!(s.show_location_pictures);
        assert!(s.show_location_downloads);
        assert!(s.show_location_videos);
        assert!(s.show_location_music);
        assert!(s.show_location_drive_roots);
        assert_eq!(
            s.toolbar_facet_filter_items,
            default_toolbar_facet_filter_items()
        );
        assert_eq!(s.menu_layout, crate::keymap::MenuLayoutSettings::default());
        assert!(s.use_native_shell_context_menu);
        assert!(!s.first_setup_completed);
        assert_eq!(s.ai_feature_mode, AiFeatureMode::Light);
        assert_eq!(s.text_contrast, TextContrast::Standard);
    }

    #[test]
    fn upscale_select_slots_defaults_and_roundtrips_unknown_models() {
        use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.upscale_select_slots.iter().all(Option::is_none));
        settings.upscale_select_slots[4] = Some(UpscaleSelectSlot {
            name: "写真の大きさ".into(),
            rule: UpscaleSelectRule::Size {
                metric: SelectionSizeMetric::Pixels,
                threshold: u64::MAX,
                at_least: Some("future-model".into()),
                below: None,
            },
        });
        let raw = serde_json::to_value(&settings).unwrap();
        assert_eq!(raw["upscale_select_slots"].as_array().unwrap().len(), 5);
        let copy: Settings = serde_json::from_value(raw).unwrap();
        assert_eq!(copy.upscale_select_slots, settings.upscale_select_slots);
        assert_eq!(
            copy.preferences_snapshot().upscale_select_slots,
            settings.upscale_select_slots
        );
    }

    #[test]
    fn ai_upscale_resident_limit_defaults_clamps_on_load_and_roundtrips() {
        assert_eq!(Settings::default().ai_upscale_resident_limit, 3);
        assert_eq!(
            serde_json::from_str::<Settings>("{}")
                .unwrap()
                .ai_upscale_resident_limit,
            3
        );
        for (raw, expected) in [(-1, 1), (0, 1), (1, 1), (3, 3), (5, 5), (6, 5)] {
            let loaded: Settings =
                serde_json::from_value(serde_json::json!({"ai_upscale_resident_limit": raw}))
                    .unwrap();
            assert_eq!(loaded.ai_upscale_resident_limit, expected);
            let encoded = serde_json::to_value(&loaded).unwrap();
            assert_eq!(encoded["ai_upscale_resident_limit"], expected);
            let copy: Settings = serde_json::from_value(encoded).unwrap();
            assert_eq!(copy.ai_upscale_resident_limit, expected);
        }
        for (value, expected) in [(0, 1), (6, 5), (u32::MAX, 5)] {
            let mut settings = Settings {
                ai_upscale_resident_limit: value,
                ..Settings::default()
            };
            settings.sanitize();
            assert_eq!(settings.ai_upscale_resident_limit, expected);
        }
    }

    #[test]
    fn gpu_memory_percent_reads_and_writes_released_persisted_key() {
        let mut persisted = serde_json::to_value(Settings::default()).unwrap();
        let object = persisted.as_object_mut().unwrap();
        object.insert("thumb_vram_cap_percent".to_string(), 37u64.into());
        assert!(!object.contains_key("gpu_memory_percent"));

        let loaded: Settings = serde_json::from_value(persisted).unwrap();
        assert_eq!(loaded.gpu_memory_percent, 37);

        let saved = serde_json::to_value(loaded).unwrap();
        let saved = saved.as_object().unwrap();
        assert_eq!(
            saved.get("thumb_vram_cap_percent").and_then(|v| v.as_u64()),
            Some(37)
        );
        assert!(!saved.contains_key("gpu_memory_percent"));
    }

    #[test]
    fn fullscreen_page_start_position_defaults_and_serde_are_compatible() {
        let defaults = Settings::default();
        assert_eq!(
            defaults.fullscreen_page_start_position,
            FullscreenPageStartPosition::Center
        );
        let mut persisted = serde_json::to_value(defaults).unwrap();
        persisted
            .as_object_mut()
            .unwrap()
            .remove("fullscreen_page_start_position");
        let missing: Settings = serde_json::from_value(persisted.clone()).unwrap();
        assert_eq!(
            missing.fullscreen_page_start_position,
            FullscreenPageStartPosition::Center
        );

        for value in FullscreenPageStartPosition::all() {
            persisted["fullscreen_page_start_position"] = serde_json::to_value(value).unwrap();
            let loaded: Settings = serde_json::from_value(persisted.clone()).unwrap();
            assert_eq!(loaded.fullscreen_page_start_position, *value);
        }
        persisted["fullscreen_page_start_position"] = serde_json::json!("FuturePosition");
        let loaded: Settings = serde_json::from_value(persisted).unwrap();
        assert_eq!(
            loaded.fullscreen_page_start_position,
            FullscreenPageStartPosition::Unknown
        );
        assert_eq!(
            loaded.fullscreen_page_start_position.normalized(),
            FullscreenPageStartPosition::Center
        );
        assert_eq!(loaded.fullscreen_page_start_position.label(), "中央");
    }

    #[test]
    fn fullscreen_seek_direction_default_follows_reading_direction() {
        let follow = FullscreenSeekDirection::default();
        assert!(!follow.is_rtl(ReadingDirection::Ltr));
        assert!(follow.is_rtl(ReadingDirection::Rtl));
        assert!(!FullscreenSeekDirection::LeftToRight.is_rtl(ReadingDirection::Rtl));
        assert!(FullscreenSeekDirection::Unknown.is_rtl(ReadingDirection::Rtl));
    }

    #[test]
    fn fullscreen_horizontal_cursor_direction_selects_only_requested_axis() {
        let page = FullscreenHorizontalCursorDirection::FollowPage;
        let seek = FullscreenHorizontalCursorDirection::FollowSeekBar;
        for page_rtl in [false, true] {
            for seek_rtl in [false, true] {
                assert_eq!(page.is_rtl(page_rtl, seek_rtl), page_rtl);
                assert_eq!(seek.is_rtl(page_rtl, seek_rtl), seek_rtl);
            }
        }
        assert!(FullscreenHorizontalCursorDirection::Unknown.is_rtl(true, false));
    }

    #[test]
    fn section1856_wheel_zoom_step_default_missing_key_and_roundtrip() {
        assert_eq!(
            Settings::default().fullscreen_wheel_zoom_step,
            FullscreenWheelZoomStep::Standard
        );
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            missing.fullscreen_wheel_zoom_step,
            FullscreenWheelZoomStep::Standard
        );
        let choices = [
            (
                FullscreenWheelZoomStep::Standard,
                "Standard",
                "標準（約 14%）",
            ),
            (FullscreenWheelZoomStep::Percent5, "Percent5", "5%"),
            (FullscreenWheelZoomStep::Percent10, "Percent10", "10%"),
            (FullscreenWheelZoomStep::Percent20, "Percent20", "20%"),
            (FullscreenWheelZoomStep::Percent30, "Percent30", "30%"),
            (FullscreenWheelZoomStep::Percent50, "Percent50", "50%"),
            (
                FullscreenWheelZoomStep::Percent100,
                "Percent100",
                "100%（2 倍）",
            ),
        ];
        assert_eq!(
            FullscreenWheelZoomStep::all(),
            &choices.map(|(step, _, _)| step)
        );
        for (step, wire, label) in choices {
            let settings = Settings {
                fullscreen_wheel_zoom_step: step,
                ..Settings::default()
            };
            let value = serde_json::to_value(&settings).unwrap();
            assert_eq!(value["fullscreen_wheel_zoom_step"], wire);
            let loaded: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(loaded.fullscreen_wheel_zoom_step, step);
            assert_eq!(step.label(), label);
        }
    }

    #[test]
    fn section1856_wheel_zoom_step_unknown_means_standard() {
        for wire in ["Unknown", "FutureStep"] {
            let mut settings: Settings = serde_json::from_value(serde_json::json!({
                "fullscreen_wheel_zoom_step": wire
            }))
            .unwrap();
            assert_eq!(
                settings.fullscreen_wheel_zoom_step,
                FullscreenWheelZoomStep::Unknown
            );
            assert_eq!(
                settings.fullscreen_wheel_zoom_step.normalized(),
                FullscreenWheelZoomStep::Standard
            );
            assert_eq!(
                settings.fullscreen_wheel_zoom_step.label(),
                "標準（約 14%）"
            );
            settings.sanitize();
            assert_eq!(
                settings.fullscreen_wheel_zoom_step,
                FullscreenWheelZoomStep::Standard
            );
        }
    }

    #[test]
    fn fullscreen_bound_drag_pan_default_missing_key_and_roundtrip() {
        assert!(!Settings::default().fullscreen_bound_drag_pan);
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(!missing.fullscreen_bound_drag_pan);
        for enabled in [false, true] {
            let settings = Settings {
                fullscreen_bound_drag_pan: enabled,
                ..Settings::default()
            };
            let loaded: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(loaded.fullscreen_bound_drag_pan, enabled);
        }
    }

    #[test]
    fn fullscreen_in_page_scroll_settings_default_and_round_trip_independently() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            settings.fullscreen_up_down_key_action,
            FullscreenUpDownKeyAction::PageTurn
        );
        assert_eq!(
            settings.fullscreen_wheel_action,
            FullscreenWheelAction::PageTurn
        );
        assert_eq!(
            settings.fullscreen_n_scroll_order,
            FullscreenNScrollOrder::VerticalFirst
        );
        for up_down in FullscreenUpDownKeyAction::all() {
            for wheel in FullscreenWheelAction::all() {
                for order in FullscreenNScrollOrder::all() {
                    settings.fullscreen_up_down_key_action = *up_down;
                    settings.fullscreen_wheel_action = *wheel;
                    settings.fullscreen_n_scroll_order = *order;
                    let loaded: Settings =
                        serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
                    assert_eq!(loaded.fullscreen_up_down_key_action, *up_down);
                    assert_eq!(loaded.fullscreen_wheel_action, *wheel);
                    assert_eq!(loaded.fullscreen_n_scroll_order, *order);
                }
            }
        }
    }

    #[test]
    fn fullscreen_in_page_scroll_settings_normalize_unknown_to_existing_defaults() {
        let mut settings: Settings = serde_json::from_str(
            r#"{
            "fullscreen_up_down_key_action": "future_action",
            "fullscreen_wheel_action": "future_action",
            "fullscreen_n_scroll_order": "future_order"
        }"#,
        )
        .unwrap();
        assert_eq!(
            settings.fullscreen_up_down_key_action,
            FullscreenUpDownKeyAction::Unknown
        );
        assert_eq!(
            settings.fullscreen_wheel_action,
            FullscreenWheelAction::Unknown
        );
        assert_eq!(
            settings.fullscreen_n_scroll_order,
            FullscreenNScrollOrder::Unknown
        );
        assert_eq!(settings.fullscreen_up_down_key_action.label(), "ページ送り");
        assert_eq!(settings.fullscreen_wheel_action.label(), "ページ送り");
        assert_eq!(settings.fullscreen_n_scroll_order.label(), "縦優先 (N 字)");
        settings.sanitize();
        assert_eq!(
            settings.fullscreen_up_down_key_action,
            FullscreenUpDownKeyAction::PageTurn
        );
        assert_eq!(
            settings.fullscreen_wheel_action,
            FullscreenWheelAction::PageTurn
        );
        assert_eq!(
            settings.fullscreen_n_scroll_order,
            FullscreenNScrollOrder::VerticalFirst
        );
    }

    #[test]
    fn text_contrast_unknown_value_is_forward_compatible() {
        let mut loaded: Settings =
            serde_json::from_str(r#"{"text_contrast":"future_contrast"}"#).unwrap();
        assert_eq!(loaded.text_contrast, TextContrast::Unknown);
        assert_eq!(loaded.text_contrast.normalized(), TextContrast::Standard);

        loaded.sanitize();

        assert_eq!(loaded.text_contrast, TextContrast::Standard);
    }

    #[test]
    fn effective_auto_fullscreen_zip_pdf_truth_table_preserves_saved_value() {
        for detached in [false, true] {
            for saved_direct_open in [false, true] {
                let mut s = Settings {
                    detached_viewer_open_images_in_window: detached,
                    auto_fullscreen_zip_pdf: saved_direct_open,
                    ..Settings::default()
                };

                assert_eq!(
                    s.effective_auto_fullscreen_zip_pdf(),
                    detached || saved_direct_open,
                    "detached={detached} saved_direct_open={saved_direct_open}"
                );
                assert_eq!(
                    s.auto_fullscreen_zip_pdf, saved_direct_open,
                    "effective mode must not mutate the persisted book display preference"
                );

                s.detached_viewer_open_images_in_window = !detached;
                assert_eq!(
                    s.auto_fullscreen_zip_pdf, saved_direct_open,
                    "switching viewer mode must preserve the saved book display preference"
                );
            }
        }
    }

    #[test]
    fn effective_media_in_media_window_truth_table() {
        // §1.7: 複数ウィンドウモードでは常に true (checkbox は見ない)。
        // フル機能モードでは checkbox に従う。保存値は変異しない。
        for multi_window in [false, true] {
            for media_checkbox in [false, true] {
                let s = Settings {
                    detached_viewer_open_images_in_window: multi_window,
                    fullfeature_media_window: media_checkbox,
                    ..Settings::default()
                };
                assert_eq!(
                    s.effective_media_in_media_window(),
                    multi_window || media_checkbox,
                    "multi_window={multi_window} media_checkbox={media_checkbox}"
                );
                assert_eq!(s.fullfeature_media_window, media_checkbox);
            }
        }
    }

    #[test]
    fn effetune_taskbar_default_missing_and_false_roundtrip() {
        assert!(Settings::default().effetune_show_in_taskbar);
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(missing.effetune_show_in_taskbar);
        let configured = Settings {
            effetune_show_in_taskbar: false,
            ..missing
        };
        let restored: Settings =
            serde_json::from_value(serde_json::to_value(&configured).unwrap()).unwrap();
        assert!(!restored.effetune_show_in_taskbar);

        let mut draft = configured;
        draft.overwrite_non_preferences_from(&mut Settings::default());
        assert!(!draft.effetune_show_in_taskbar);
    }

    #[test]
    fn effetune_runtime_window_rect_survives_preference_apply() {
        let mut edited = Settings::default();
        let mut live = Settings::default();
        edited.show_toolbar_effetune = false;
        live.show_toolbar_effetune = true;
        live.effetune_gui_pos = Some((120, 240));
        live.effetune_gui_size = Some((900, 700));
        edited.overwrite_non_preferences_from(&mut live);
        assert!(edited.show_toolbar_effetune);
        assert_eq!(edited.effetune_gui_pos, Some((120, 240)));
        assert_eq!(edited.effetune_gui_size, Some((900, 700)));
    }

    #[test]
    fn detached_physical_placement_preserves_legacy_only_settings() {
        let legacy = DetachedViewerWindowPlacement {
            x: 4000.0,
            y: 100.0,
            w: 960.0,
            h: 720.0,
            maximized: true,
        };
        let mut stored = serde_json::to_value(Settings::default()).unwrap();
        stored
            .as_object_mut()
            .unwrap()
            .remove("detached_viewer_window_physical_placement");
        stored["detached_viewer_window_placement"] = serde_json::to_value(legacy).unwrap();

        let loaded: Settings = serde_json::from_value(stored).unwrap();
        assert_eq!(loaded.detached_viewer_window_placement, Some(legacy));
        assert_eq!(loaded.detached_viewer_window_physical_placement, None);
    }

    #[test]
    fn detached_physical_placement_roundtrips_without_changing_legacy_value() {
        use crate::detached_window_geometry::{PhysicalRect, PhysicalWindowPlacement};

        let legacy = DetachedViewerWindowPlacement {
            x: 4000.0,
            y: 100.0,
            w: 960.0,
            h: 720.0,
            maximized: false,
        };
        let physical = PhysicalWindowPlacement {
            outer: PhysicalRect {
                left: -1920,
                top: -200,
                right: -720,
                bottom: 700,
            },
            maximized: true,
        };
        let settings = Settings {
            detached_viewer_window_placement: Some(legacy),
            detached_viewer_window_physical_placement: Some(physical),
            ..Settings::default()
        };
        let loaded: Settings =
            serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
        assert_eq!(loaded.detached_viewer_window_placement, Some(legacy));
        assert_eq!(
            loaded.detached_viewer_window_physical_placement,
            Some(physical)
        );
    }

    #[test]
    fn detached_physical_placement_live_copy_keeps_latest_physical_rect() {
        use crate::detached_window_geometry::{PhysicalRect, PhysicalWindowPlacement};

        let mut draft = Settings::default();
        let mut live = Settings::default();
        let physical = PhysicalWindowPlacement {
            outer: PhysicalRect {
                left: 6000,
                top: 2270,
                right: 6960,
                bottom: 2990,
            },
            maximized: false,
        };
        live.detached_viewer_window_physical_placement = Some(physical);
        draft.overwrite_non_preferences_from(&mut live);
        assert_eq!(
            draft.detached_viewer_window_physical_placement,
            Some(physical)
        );

        live.detached_viewer_window_physical_placement = None;
        draft.overwrite_non_preferences_from(&mut live);
        assert_eq!(draft.detached_viewer_window_physical_placement, None);
    }

    #[test]
    fn overwrite_non_preferences_keeps_detached_image_window_preference() {
        let mut edited = Settings::default();
        let mut live = Settings::default();
        edited.detached_viewer_open_images_in_window = true;
        edited.detached_viewer_enabled = false;
        edited.detached_viewer_window_placement = None;
        live.detached_viewer_open_images_in_window = false;
        live.detached_viewer_enabled = true;
        live.detached_viewer_window_placement = Some(DetachedViewerWindowPlacement {
            x: 120.0,
            y: 140.0,
            w: 860.0,
            h: 640.0,
            maximized: true,
        });

        edited.overwrite_non_preferences_from(&mut live);

        assert!(
            edited.detached_viewer_open_images_in_window,
            "the preferences checkbox value must survive OK apply"
        );
        assert!(
            edited.detached_viewer_enabled,
            "runtime F12 detached mode still comes from the live settings"
        );
        assert_eq!(
            edited.detached_viewer_window_placement,
            Some(DetachedViewerWindowPlacement {
                x: 120.0,
                y: 140.0,
                w: 860.0,
                h: 640.0,
                maximized: true,
            })
        );
    }

    #[test]
    fn overwrite_non_preferences_inherits_selection_bar_columns_but_keeps_edited_mode() {
        let mut edited = Settings::default();
        edited.details_selection_bar_mode = DetailsSelectionBarMode::Dedicated;
        edited.details_selection_bar_column_order = vec![DetailsColumnId::Name];
        edited.details_selection_bar_column_widths.clear();
        edited.details_selection_bar_show_size = true;
        edited.details_selection_bar_name_width = 111.0;

        let mut live = Settings::default();
        live.details_selection_bar_mode = DetailsSelectionBarMode::SameAsDetails;
        live.details_selection_bar_column_order =
            vec![DetailsColumnId::Kind, DetailsColumnId::Name];
        live.details_selection_bar_column_widths = vec![DetailsColumnWidth {
            column: DetailsColumnId::Kind,
            width: 199.0,
        }];
        live.details_selection_bar_rated_at_width = Some(188.0);
        live.details_selection_bar_show_rated_at = false;
        live.details_selection_bar_show_size = false;
        live.details_selection_bar_show_video_codec = true;
        live.details_selection_bar_name_width_auto = false;
        live.details_selection_bar_name_width = 333.0;
        let expected_live_data = selection_bar_data_value(&live);

        edited.overwrite_non_preferences_from(&mut live);

        assert_eq!(
            edited.details_selection_bar_mode,
            DetailsSelectionBarMode::Dedicated,
            "the preferences-edited mode must remain on the snapshot"
        );
        assert_eq!(selection_bar_data_value(&edited), expected_live_data);
        assert_eq!(
            edited.details_selection_bar_column_order,
            vec![DetailsColumnId::Kind, DetailsColumnId::Name]
        );
        assert_eq!(
            edited.details_selection_bar_column_widths,
            vec![DetailsColumnWidth {
                column: DetailsColumnId::Kind,
                width: 199.0,
            }]
        );
        assert_eq!(edited.details_selection_bar_rated_at_width, Some(188.0));
        assert!(!edited.details_selection_bar_show_rated_at);
        assert!(!edited.details_selection_bar_show_size);
        assert!(edited.details_selection_bar_show_video_codec);
        assert!(!edited.details_selection_bar_name_width_auto);
        assert_f32_close(edited.details_selection_bar_name_width, 333.0);
    }

    /// 旧設定 (`ai_upscale_skip_px` のみ、新フィールドなし) は `N x N` として
    /// 読み替えられ、新フィールドがあればそちらが優先される
    /// (docs/ai-processing-size-threshold-plan.md)。
    #[test]
    fn ai_size_limit_falls_back_to_legacy_skip_px() {
        use crate::ai::upscale::AiProcessSizeLimit;
        let mut s = Settings::default();
        s.ai_upscale_skip_px = 1024;
        s.ai_denoise_skip_px = 512;
        assert_eq!(s.ai_upscale_limit(), AiProcessSizeLimit::square(1024));
        assert_eq!(s.ai_denoise_limit(), AiProcessSizeLimit::square(512));

        let limit = AiProcessSizeLimit {
            long_edge_px: 4096,
            short_edge_px: 2048,
        };
        s.ai_upscale_size_limit = Some(limit);
        assert_eq!(s.ai_upscale_limit(), limit);
        // denoise 側は引き続き旧値から読み替え
        assert_eq!(s.ai_denoise_limit(), AiProcessSizeLimit::square(512));
    }

    #[test]
    fn manga_size_limit_defaults_missing_and_roundtrips_direct_value() {
        use crate::ai::upscale::AiProcessSizeLimit;

        let expected = AiProcessSizeLimit {
            long_edge_px: 4096,
            short_edge_px: 2048,
        };
        assert_eq!(Settings::default().manga_upscale_size_limit, expected);
        let mut persisted = serde_json::to_value(Settings::default()).unwrap();
        persisted
            .as_object_mut()
            .unwrap()
            .remove("manga_upscale_size_limit");
        // A legacy ordinary limit never supplies the new manga-only default.
        persisted["ai_upscale_skip_px"] = 8192.into();
        let mut loaded: Settings = serde_json::from_value(persisted).unwrap();
        assert_eq!(loaded.manga_upscale_size_limit, expected);
        for &(long_edge_px, short_edge_px) in crate::settings_transfer::stage1::AI_SIZE_OPTIONS {
            loaded.manga_upscale_size_limit = AiProcessSizeLimit {
                long_edge_px,
                short_edge_px,
            };
            let restored: Settings =
                serde_json::from_value(serde_json::to_value(&loaded).unwrap()).unwrap();
            assert_eq!(
                restored.manga_upscale_size_limit,
                loaded.manga_upscale_size_limit
            );
        }
    }

    /// 新フィールドが無い JSON (旧バージョンが保存した設定) を deserialize すると
    /// `None` になり、旧しきい値 `2048` 相当の挙動が維持される (serde 互換ガード)。
    #[test]
    fn ai_size_limit_deserializes_as_none_from_legacy_json() {
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("ai_upscale_size_limit");
        obj.remove("ai_denoise_size_limit");
        obj.insert("ai_upscale_skip_px".into(), 1024.into());
        let s: Settings = serde_json::from_value(v).unwrap();
        assert!(s.ai_upscale_size_limit.is_none());
        assert_eq!(
            s.ai_upscale_limit(),
            crate::ai::upscale::AiProcessSizeLimit::square(1024)
        );
        assert_eq!(
            s.ai_denoise_limit(),
            crate::ai::upscale::AiProcessSizeLimit::square(2048)
        );
    }

    #[test]
    fn spread_cycle_loops_through_keys_1_to_5() {
        // ゲームパッド Select / 見開きトグルはキーボード 1〜5 と同じ順で巡回する。
        assert_eq!(SpreadMode::Single.next_in_spread_cycle(), SpreadMode::Ltr);
        assert_eq!(SpreadMode::Ltr.next_in_spread_cycle(), SpreadMode::LtrCover);
        assert_eq!(SpreadMode::LtrCover.next_in_spread_cycle(), SpreadMode::Rtl);
        assert_eq!(SpreadMode::Rtl.next_in_spread_cycle(), SpreadMode::RtlCover);
        // 末尾 RtlCover からは先頭 Single へループ。
        assert_eq!(
            SpreadMode::RtlCover.next_in_spread_cycle(),
            SpreadMode::Single
        );
        // 巡回外モード (Vertical) からは先頭 Single へ。
        assert_eq!(
            SpreadMode::Vertical.next_in_spread_cycle(),
            SpreadMode::Single
        );
    }

    #[test]
    fn spread_shift_memory_defaults_on_and_preserves_explicit_off() {
        assert!(Settings::default().remember_spread_shift_per_book);
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.remember_spread_shift_per_book);
        let disabled: Settings =
            serde_json::from_str(r#"{"remember_spread_shift_per_book":false}"#).unwrap();
        assert!(!disabled.remember_spread_shift_per_book);
        let restored: Settings =
            serde_json::from_value(serde_json::to_value(disabled).unwrap()).unwrap();
        assert!(!restored.remember_spread_shift_per_book);
    }

    #[test]
    fn page_turn_animation_defaults_off_and_preserves_explicit_values() {
        for settings in [Settings::default(), serde_json::from_str("{}").unwrap()] {
            assert!(!settings.page_turn_animation_enabled);
            assert_eq!(settings.page_turn_animation_duration_ms, 200);
            assert_eq!(
                settings.page_turn_animation_style,
                PageTurnAnimationStyle::Curl
            );
        }
        let settings: Settings = serde_json::from_str(
            r#"{"page_turn_animation_enabled":true,"page_turn_animation_duration_ms":350}"#,
        )
        .unwrap();
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert!(restored.page_turn_animation_enabled);
        assert_eq!(restored.page_turn_animation_duration_ms, 350);
        assert_eq!(
            restored.page_turn_animation_style,
            PageTurnAnimationStyle::Curl
        );
        let snapshot = restored.preferences_snapshot();
        assert!(snapshot.page_turn_animation_enabled);
        assert_eq!(snapshot.page_turn_animation_duration_ms, 350);
        assert_eq!(
            snapshot.page_turn_animation_style,
            PageTurnAnimationStyle::Curl
        );
    }

    #[test]
    fn page_turn_animation_style_roundtrips_snake_case_and_rejects_unknown_values() {
        for (style, wire) in [
            (PageTurnAnimationStyle::Curl, "curl"),
            (PageTurnAnimationStyle::Slide, "slide"),
        ] {
            let settings = Settings {
                page_turn_animation_style: style,
                ..Settings::default()
            };
            let value = serde_json::to_value(&settings).unwrap();
            assert_eq!(value["page_turn_animation_style"], serde_json::json!(wire));
            let restored: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(restored.page_turn_animation_style, style);
            assert_eq!(
                restored.preferences_snapshot().page_turn_animation_style,
                style
            );
        }
        for invalid in [
            serde_json::json!("future_style"),
            serde_json::json!("Slide"),
            serde_json::json!(true),
            serde_json::json!(0),
            serde_json::Value::Null,
        ] {
            assert!(
                serde_json::from_value::<Settings>(serde_json::json!({
                    "page_turn_animation_style": invalid,
                }))
                .is_err()
            );
        }
    }

    #[test]
    fn fullscreen_primary_click_defaults_to_page_turn() {
        for settings in [Settings::default(), serde_json::from_str("{}").unwrap()] {
            assert_eq!(
                settings.fullscreen_primary_click,
                FullscreenPrimaryClickMode::PageTurn
            );
            assert_eq!(
                settings.preferences_snapshot().fullscreen_primary_click,
                FullscreenPrimaryClickMode::PageTurn
            );
        }
    }

    #[test]
    fn fullscreen_primary_click_roundtrips_snake_case_and_rejects_unknown_values() {
        for (mode, wire) in [
            (FullscreenPrimaryClickMode::PageTurn, "page_turn"),
            (
                FullscreenPrimaryClickMode::DoubleClickClose,
                "double_click_close",
            ),
        ] {
            let settings = Settings {
                fullscreen_primary_click: mode,
                ..Settings::default()
            };
            let value = serde_json::to_value(&settings).unwrap();
            assert_eq!(value["fullscreen_primary_click"], serde_json::json!(wire));
            let restored: Settings = serde_json::from_value(value).unwrap();
            assert_eq!(restored.fullscreen_primary_click, mode);
            assert_eq!(
                restored.preferences_snapshot().fullscreen_primary_click,
                mode
            );
        }
        for invalid in [
            serde_json::json!("future_mode"),
            serde_json::json!("DoubleClickClose"),
            serde_json::json!(true),
            serde_json::json!(0),
            serde_json::Value::Null,
        ] {
            assert!(
                serde_json::from_value::<Settings>(serde_json::json!({
                    "fullscreen_primary_click": invalid,
                }))
                .is_err()
            );
        }
    }

    #[test]
    fn removed_single_page_turn_spine_is_ignored_and_not_saved() {
        for legacy_value in [
            serde_json::json!("OwnPage"),
            serde_json::json!("Moving"),
            serde_json::json!("FutureMode"),
            serde_json::json!(true),
            serde_json::Value::Null,
        ] {
            let settings: Settings = serde_json::from_value(serde_json::json!({
                "page_turn_animation_enabled": true,
                "page_turn_animation_duration_ms": 350,
                "page_turn_single_spine": legacy_value,
            }))
            .unwrap();
            assert!(settings.page_turn_animation_enabled);
            assert_eq!(settings.page_turn_animation_duration_ms, 350);
            assert!(
                serde_json::to_value(&settings)
                    .unwrap()
                    .get("page_turn_single_spine")
                    .is_none()
            );
            assert!(
                serde_json::to_value(settings.preferences_snapshot())
                    .unwrap()
                    .get("page_turn_single_spine")
                    .is_none()
            );
        }
    }

    #[test]
    fn page_turn_animation_duration_sanitizes_to_provisional_range() {
        for (input, expected) in [
            (0, 100),
            (99, 100),
            (100, 100),
            (350, 350),
            (600, 600),
            (601, 600),
            (u32::MAX, 600),
        ] {
            let mut settings = Settings {
                page_turn_animation_enabled: true,
                page_turn_animation_duration_ms: input,
                ..Settings::default()
            };
            settings.sanitize();
            assert!(settings.page_turn_animation_enabled);
            assert_eq!(settings.page_turn_animation_duration_ms, expected);
        }
    }

    #[test]
    fn auto_view_trim_global_default_is_off_for_new_and_legacy_settings() {
        assert!(!Settings::default().auto_view_trim_default_enabled);
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.auto_view_trim_default_enabled);
        let enabled: Settings =
            serde_json::from_str(r#"{"auto_view_trim_default_enabled":true}"#).unwrap();
        assert!(enabled.auto_view_trim_default_enabled);
    }

    #[test]
    fn final_cover_spread_defaults_on_and_book_preference_resolves_explicitly() {
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.final_cover_spread_enabled);
        assert!(FinalCoverSpreadPreference::FollowGlobal.effective(true));
        assert!(!FinalCoverSpreadPreference::FollowGlobal.effective(false));
        assert!(FinalCoverSpreadPreference::On.effective(false));
        assert!(!FinalCoverSpreadPreference::Off.effective(true));
        for preference in [
            FinalCoverSpreadPreference::FollowGlobal,
            FinalCoverSpreadPreference::On,
            FinalCoverSpreadPreference::Off,
        ] {
            assert_eq!(
                FinalCoverSpreadPreference::from_int(preference.to_int()),
                Some(preference)
            );
        }
        assert_eq!(FinalCoverSpreadPreference::from_int(3), None);
    }

    #[test]
    fn singleton_spread_placement_defaults_off_and_book_preference_resolves_explicitly() {
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.singleton_spread_first_enabled);
        assert!(!legacy.singleton_spread_last_enabled);
        assert!(SingletonSpreadPlacementPreference::FollowGlobal.effective(true));
        assert!(!SingletonSpreadPlacementPreference::FollowGlobal.effective(false));
        assert!(SingletonSpreadPlacementPreference::Place.effective(false));
        assert!(!SingletonSpreadPlacementPreference::Center.effective(true));
        for preference in [
            SingletonSpreadPlacementPreference::FollowGlobal,
            SingletonSpreadPlacementPreference::Place,
            SingletonSpreadPlacementPreference::Center,
        ] {
            assert_eq!(
                SingletonSpreadPlacementPreference::from_int(preference.to_int()),
                Some(preference)
            );
        }
        assert_eq!(SingletonSpreadPlacementPreference::from_int(3), None);
        let global = SingletonSpreadEndpointSettings {
            first: true,
            last: false,
        };
        assert_eq!(
            SingletonSpreadEndpointPreferences {
                first: SingletonSpreadPlacementPreference::Center,
                last: SingletonSpreadPlacementPreference::Place,
            }
            .effective(global),
            SingletonSpreadEndpointSettings {
                first: false,
                last: true
            }
        );
        assert_eq!(
            SingletonSpreadEndpointPreferences::default().effective(global),
            global
        );
    }

    #[test]
    fn spread_mode_with_reading_direction_preserves_cover_phase() {
        assert_eq!(
            SpreadMode::Ltr.with_reading_direction(ReadingDirection::Rtl),
            SpreadMode::Rtl
        );
        assert_eq!(
            SpreadMode::Rtl.with_reading_direction(ReadingDirection::Ltr),
            SpreadMode::Ltr
        );
        assert_eq!(
            SpreadMode::LtrCover.with_reading_direction(ReadingDirection::Rtl),
            SpreadMode::RtlCover
        );
        assert_eq!(
            SpreadMode::RtlCover.with_reading_direction(ReadingDirection::Ltr),
            SpreadMode::LtrCover
        );
        assert_eq!(
            SpreadMode::Single.with_reading_direction(ReadingDirection::Rtl),
            SpreadMode::Single
        );
        assert_eq!(ReadingDirection::Ltr.next(), ReadingDirection::Rtl);
        assert_eq!(ReadingDirection::Rtl.next(), ReadingDirection::Ltr);
    }

    #[test]
    fn fit_cycle_subset_settings_default_sanitize_and_future_ids() {
        let mut legacy = serde_json::to_value(Settings::default()).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("fullscreen_fit_cycle_excluded");
        let old: Settings = serde_json::from_value(legacy).unwrap();
        assert!(old.fullscreen_fit_cycle_excluded.is_empty());

        let mut settings = Settings::default();
        for &mode in &[
            FullscreenFitMode::Page,
            FullscreenFitMode::Width,
            FullscreenFitMode::Height,
            FullscreenFitMode::SpecifiedScale,
        ] {
            assert!(settings.set_fullscreen_fit_cycle_enabled(mode, false));
        }
        assert!(!settings.set_fullscreen_fit_cycle_enabled(FullscreenFitMode::Original, false));
        assert!(FullscreenFitMode::Original.cycle_enabled(&settings.fullscreen_fit_cycle_excluded));
        assert!(
            !settings
                .fullscreen_fit_cycle_excluded
                .iter()
                .any(|id| id == "FutureScale")
        );

        settings.fullscreen_fit_cycle_excluded = vec![
            "FutureScale".into(),
            "SpecifiedScale".into(),
            "Original".into(),
            "Page".into(),
            "Width".into(),
            "Height".into(),
        ];
        settings.sanitize();
        assert!(FullscreenFitMode::Page.cycle_enabled(&settings.fullscreen_fit_cycle_excluded));
        assert!(
            !FullscreenFitMode::Original.cycle_enabled(&settings.fullscreen_fit_cycle_excluded)
        );
        assert!(
            settings
                .fullscreen_fit_cycle_excluded
                .contains(&"FutureScale".into())
        );
        let mut loaded: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        loaded.sanitize();
        assert_eq!(
            loaded.fullscreen_fit_cycle_excluded,
            settings.fullscreen_fit_cycle_excluded
        );
        let future_only = vec!["FutureScale".to_owned()];
        assert_eq!(
            FullscreenFitMode::Page.next_for_flow(ReadingFlow::Paged, &future_only),
            FullscreenFitMode::Width
        );
    }

    #[test]
    fn specified_scale_defaults_units_limits_and_missing_favorite_compatibility() {
        let defaults: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            defaults.fullscreen_specified_scale,
            FullscreenSpecifiedScale::default()
        );
        assert_eq!(defaults.fullscreen_fit_mode, FullscreenFitMode::Page);
        let mut constraints = FullscreenSpecifiedScale {
            width: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::PercentTenths(0)),
            height: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(u32::MAX)),
        };
        assert!(!constraints.is_valid());
        constraints.sanitize();
        assert_eq!(
            constraints.width,
            SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::PercentTenths(1))
        );
        assert_eq!(
            constraints.height,
            SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(32768))
        );
        assert!(constraints.is_valid());
        assert_eq!(
            SpecifiedScaleAxis::PercentTenths(805).with_pixel_unit(true),
            SpecifiedScaleAxis::LogicalPixels(81)
        );
        assert_eq!(
            SpecifiedScaleAxis::PercentTenths(1).with_pixel_unit(true),
            SpecifiedScaleAxis::LogicalPixels(1)
        );
        assert_eq!(
            SpecifiedScaleAxis::LogicalPixels(32768).with_pixel_unit(false),
            SpecifiedScaleAxis::PercentTenths(10000)
        );
        let explicit_none = FullscreenSpecifiedScale {
            width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(725)),
            height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(900)),
        };
        assert!(explicit_none.is_valid());
        let mut legacy = serde_json::to_value(FavoriteViewState::from_settings(&defaults)).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("fullscreen_specified_scale");
        let inherited: FavoriteViewState = serde_json::from_value(legacy).unwrap();
        assert!(inherited.fullscreen_specified_scale.is_none());
        let mut settings = Settings::default();
        settings.fullscreen_specified_scale = constraints;
        settings.apply_favorite_view_overlay(Uuid::new_v4(), &inherited);
        assert_eq!(settings.fullscreen_specified_scale, constraints);
        assert_eq!(
            settings.preferences_snapshot().fullscreen_specified_scale,
            constraints
        );
        assert!(
            serde_json::to_value(&inherited)
                .unwrap()
                .get("fullscreen_specified_scale")
                .is_none()
        );
        let mut explicit = inherited.clone();
        explicit.fullscreen_specified_scale = Some(explicit_none);
        settings.apply_favorite_view_overlay(Uuid::new_v4(), &explicit);
        assert_eq!(settings.fullscreen_specified_scale, explicit_none);
        assert_eq!(settings.common_fullscreen_specified_scale(), constraints);
        let roundtrip: FavoriteViewState =
            serde_json::from_str(&serde_json::to_string(&explicit).unwrap()).unwrap();
        assert_eq!(roundtrip, explicit);
        settings.clear_favorite_view_overlay();
        assert_eq!(settings.fullscreen_specified_scale, constraints);
    }

    #[test]
    fn specified_scale_disabled_values_survive_toggle_json_and_sanitization() {
        for value in [
            SpecifiedScaleAxis::PercentTenths(725),
            SpecifiedScaleAxis::LogicalPixels(900),
        ] {
            let mut axis = SpecifiedScaleAxisSetting::enabled(value);
            assert_eq!(axis.active(), Some(value));
            axis.enabled = false;
            assert_eq!(axis.active(), None);
            assert_eq!(axis.value, value);
            let json = serde_json::to_string(&axis).unwrap();
            let mut restored: SpecifiedScaleAxisSetting = serde_json::from_str(&json).unwrap();
            assert_eq!(restored, axis);
            restored.enabled = true;
            assert_eq!(restored.active(), Some(value));
        }
        let mut invalid = FullscreenSpecifiedScale {
            width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(0)),
            height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(
                u32::MAX,
            )),
        };
        assert!(!invalid.is_valid());
        invalid.sanitize();
        assert!(invalid.is_valid());
        assert!(!invalid.width.enabled);
        assert!(!invalid.height.enabled);
        assert_eq!(invalid.width.value, SpecifiedScaleAxis::PercentTenths(1));
        assert_eq!(
            invalid.height.value,
            SpecifiedScaleAxis::LogicalPixels(32768)
        );
    }

    #[test]
    fn specified_scale_max_defaults_clamps_and_stays_common_across_favorite_capture_apply() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.fullscreen_specified_scale_max_tenths, 50);
        for (raw, expected) in [(0, 10), (10, 10), (125, 125), (200, 200), (u32::MAX, 200)] {
            settings.fullscreen_specified_scale_max_tenths = raw;
            settings.sanitize();
            assert_eq!(settings.fullscreen_specified_scale_max_tenths, expected);
        }
        settings.fullscreen_specified_scale = FullscreenSpecifiedScale {
            width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(725)),
            height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(900)),
        };
        let favorite = FavoriteViewState::from_settings(&settings);
        let wire = serde_json::to_value(&favorite).unwrap();
        assert!(wire.get("fullscreen_specified_scale_max_tenths").is_none());
        let favorite: FavoriteViewState = serde_json::from_value(wire).unwrap();
        settings.fullscreen_specified_scale_max_tenths = 125;
        settings.apply_favorite_view_overlay(Uuid::new_v4(), &favorite);
        assert_eq!(settings.fullscreen_specified_scale_max_tenths, 125);
        settings.clear_favorite_view_overlay();
        assert_eq!(settings.fullscreen_specified_scale_max_tenths, 125);
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(restored.fullscreen_specified_scale_max_tenths, 125);
        assert_eq!(
            restored.fullscreen_specified_scale,
            settings.fullscreen_specified_scale
        );
    }

    #[test]
    fn specified_scale_cycle_keeps_legacy_exclusions_and_unknown_ids() {
        let mut settings = Settings::default();
        settings.fullscreen_fit_cycle_excluded = vec![
            "Page".into(),
            "Width".into(),
            "Height".into(),
            "Original".into(),
            "FutureScale".into(),
        ];
        settings.sanitize();
        assert!(!FullscreenFitMode::Page.cycle_enabled(&settings.fullscreen_fit_cycle_excluded));
        assert!(
            FullscreenFitMode::SpecifiedScale
                .cycle_enabled(&settings.fullscreen_fit_cycle_excluded)
        );
        assert_eq!(
            FullscreenFitMode::Original.next_for_flow(ReadingFlow::Paged, &[]),
            FullscreenFitMode::SpecifiedScale
        );
        assert_eq!(
            FullscreenFitMode::SpecifiedScale.next_for_flow(ReadingFlow::Paged, &[]),
            FullscreenFitMode::Page
        );
        assert_eq!(
            FullscreenFitMode::Page
                .next_for_flow(ReadingFlow::Paged, &settings.fullscreen_fit_cycle_excluded),
            FullscreenFitMode::SpecifiedScale
        );
        assert!(
            settings
                .fullscreen_fit_cycle_excluded
                .contains(&"FutureScale".to_owned())
        );
    }

    #[test]
    fn fullscreen_fit_mode_cycles_exclude_legacy_margin_fit() {
        assert_eq!(
            FullscreenFitMode::default_for_flow(ReadingFlow::Paged),
            FullscreenFitMode::Page
        );
        assert_eq!(
            FullscreenFitMode::default_for_flow(ReadingFlow::Vertical),
            FullscreenFitMode::Width
        );
        assert_eq!(
            FullscreenFitMode::default_for_flow(ReadingFlow::Horizontal),
            FullscreenFitMode::Height
        );
        assert_eq!(
            FullscreenFitMode::Page.next_for_flow(ReadingFlow::Paged, &[]),
            FullscreenFitMode::Width
        );
        assert_eq!(
            FullscreenFitMode::Page.next_for_flow(ReadingFlow::Vertical, &[]),
            FullscreenFitMode::Width
        );
        assert_eq!(
            FullscreenFitMode::MarginFit.effective_for_flow(ReadingFlow::Horizontal),
            FullscreenFitMode::Page
        );
    }

    #[test]
    fn fit_mode_menu_list_matches_flow() {
        // 余白カットフィットは表示トリムへ移行したため、ページ表示でも候補から外す。
        assert_eq!(
            FullscreenFitMode::selectable_for_flow(ReadingFlow::Paged),
            FullscreenFitMode::all()
        );
        for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
            let modes = FullscreenFitMode::selectable_for_flow(flow);
            assert_eq!(modes.len(), 5);
            assert!(!modes.contains(&FullscreenFitMode::MarginFit));
            // メニュー一覧は [0] 循環の対象集合と一致する。
            for &m in modes {
                assert!(modes.contains(&m.next_for_flow(flow, &[])));
            }
        }
    }

    #[test]
    fn ai_feature_mode_limits_models_without_destroying_saved_choices() {
        use crate::ai::{ImageCategory, ModelKind};

        assert!(!AiFeatureMode::Disabled.allows_upscale_model(ModelKind::UpscaleRealCugan4x));
        assert!(!AiFeatureMode::Disabled.allows_denoise());
        assert_eq!(
            AiFeatureMode::Disabled.auto_upscale_model(ImageCategory::Comic),
            None
        );

        assert!(AiFeatureMode::Light.allows_upscale_model(ModelKind::UpscaleRealEsrGeneralV3));
        assert!(AiFeatureMode::Light.allows_upscale_model(ModelKind::UpscaleRealCugan4x));
        assert!(!AiFeatureMode::Light.allows_upscale_model(ModelKind::UpscaleRealEsrganX4Plus));
        assert!(!AiFeatureMode::Light.allows_denoise());
        assert_eq!(
            AiFeatureMode::Light.auto_upscale_model(ImageCategory::Comic),
            Some(ModelKind::UpscaleRealCugan4x)
        );
        assert_eq!(
            AiFeatureMode::Light.auto_upscale_model(ImageCategory::RealLife),
            Some(ModelKind::UpscaleRealEsrGeneralV3)
        );

        assert!(
            AiFeatureMode::HighQuality.allows_upscale_model(ModelKind::UpscaleRealEsrganX4Plus)
        );
        assert!(AiFeatureMode::HighQuality.allows_denoise());
        assert_eq!(
            AiFeatureMode::HighQuality.auto_upscale_model(ImageCategory::Illustration),
            Some(ImageCategory::Illustration.preferred_upscale_model())
        );
    }

    // -- Settings JSON roundtrip --

    #[test]
    fn file_type_visibility_settings_default_roundtrip_and_future_category() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.file_type_visibility.is_all_visible());
        assert!(
            !old.toolbar_facet_filter_items
                .contains(&ToolbarFacetFilterItem::FileTypeVisibility)
        );
        let mut settings = old;
        settings
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Raw);
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        settings.toolbar_facet_filter_items = vec![
            ToolbarFacetFilterItem::FileTypeVisibility,
            ToolbarFacetFilterItem::Kind,
        ];
        let loaded: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(loaded.file_type_visibility, settings.file_type_visibility);
        assert_eq!(
            loaded.toolbar_facet_filter_items,
            settings.toolbar_facet_filter_items
        );
        assert_eq!(
            ToolbarFacetFilterItem::visible_order(&[
                ToolbarFacetFilterItem::FileTypeVisibility,
                ToolbarFacetFilterItem::Unknown,
                ToolbarFacetFilterItem::FileTypeVisibility,
            ]),
            vec![ToolbarFacetFilterItem::FileTypeVisibility]
        );
        assert!(
            serde_json::from_str::<Settings>(
                r#"{"file_type_visibility":{"excluded_categories":["future"]}}"#
            )
            .is_err()
        );
    }

    #[test]
    fn file_type_visibility_settings_db_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        settings
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Video);
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("cr2".into());
        db.save_full(&settings).unwrap();
        drop(db);
        let db = crate::settings_db::SettingsDb::open(dir.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().file_type_visibility,
            settings.file_type_visibility
        );
    }

    #[test]
    fn settings_roundtrip_json() {
        let mut original = Settings::default();
        original.startup_folder_mode = StartupFolderMode::Specific;
        original.startup_folder_path = Some(PathBuf::from(r"D:\Images"));
        original.recent_folders = vec![
            PathBuf::from(r"D:\Images"),
            PathBuf::from(r"C:\Users\test\Pictures"),
        ];
        original.quick_folder_slots = [
            Some(PathBuf::from(r"D:\Images\Source")),
            Some(PathBuf::from(r"E:\Archive\Dest")),
        ];
        original.quick_folder_drive_current_dirs[0]
            .insert("D:".to_string(), PathBuf::from(r"D:\Images\Source\Nested"));
        original.quick_folder_drive_current_dirs[1]
            .insert("E:".to_string(), PathBuf::from(r"E:\Archive\Dest"));
        original.ring_shortcuts.mouse_flick_enabled = true;
        original.ring_shortcuts.gamepad_ring_enabled = false;
        original.ring_shortcuts.shift_wheel_pair =
            crate::ring_shortcut::WheelPairActionId::ZoomInOut;
        original.ring_shortcuts.alt_wheel_pair =
            crate::ring_shortcut::WheelPairActionId::FolderHistoryPrevNext;
        original.ring_shortcuts.mouse_buttons_grid.back =
            crate::ring_shortcut::RingActionId::GridParentFolder;
        original.ring_shortcuts.mouse_buttons_image.forward =
            crate::ring_shortcut::RingActionId::ImageSlideshow;
        original.ring_shortcuts.mouse_buttons_image.middle =
            crate::ring_shortcut::RingActionId::ImageHome;
        original.ring_shortcuts.mouse_buttons_video.back =
            crate::ring_shortcut::RingActionId::VideoMute;
        original.ring_shortcuts.mouse_nav_prompt_done = true;
        original.ring_shortcuts.grid.slots[0] = crate::ring_shortcut::RingActionId::GridHistoryBack;
        let json = serde_json::to_string(&original).unwrap();
        let loaded: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.grid_cols, original.grid_cols);
        assert_eq!(loaded.thumb_px, original.thumb_px);
        assert_eq!(loaded.thumb_quality, original.thumb_quality);
        assert_eq!(loaded.cache_threshold_ms, original.cache_threshold_ms);
        assert_eq!(loaded.prefetch_back, original.prefetch_back);
        assert_eq!(
            loaded.retained_final_ai_cache_max_entries,
            original.retained_final_ai_cache_max_entries
        );
        assert_eq!(
            loaded.retained_final_ai_cache_max_mib,
            original.retained_final_ai_cache_max_mib
        );
        assert_eq!(loaded.startup_folder_mode, original.startup_folder_mode);
        assert_eq!(loaded.startup_folder_path, original.startup_folder_path);
        assert_eq!(loaded.recent_folders, original.recent_folders);
        assert_eq!(loaded.quick_folder_slots, original.quick_folder_slots);
        assert_eq!(
            loaded.quick_folder_drive_current_dirs,
            original.quick_folder_drive_current_dirs
        );
        assert_eq!(loaded.ring_shortcuts, original.ring_shortcuts);
    }

    #[test]
    fn numeric_sort_tiebreaks_on_lowercase_filename() {
        // 記号差のみのファイル名は natural key が一致するので、tiebreak が
        // 無いと FS の `read_dir` 列挙順依存になる。`SortOrder::Numeric` は
        // ファイル名ソートキーの昇順で安定化させる。
        use crate::ui_helpers::natural_sort_key;
        let mut names = vec![
            "foobar1.jpg",
            "foo-bar1.jpg",
            "foo bar1.jpg",
            "foo#bar1.jpg",
        ];
        names.sort_by(|a, b| SortOrder::Numeric.compare(a, 0, b, 0, natural_sort_key));
        // Windows のファイル名ソートでは '-' は副次的に扱われるため、
        // `foobar` が `foo-bar` より先に来る。
        assert_eq!(
            names,
            vec![
                "foo bar1.jpg",
                "foo#bar1.jpg",
                "foobar1.jpg",
                "foo-bar1.jpg",
            ]
        );
    }

    #[test]
    fn numeric_sort_groups_hash_and_plain_numbers_together() {
        // `#1.jpg` と `1.jpg` の natural key を一致させ、tiebreak で並ぶ。
        // ASCII: '#' (0x23) < '1' (0x31) なので `#1.jpg` が先。
        use crate::ui_helpers::natural_sort_key;
        let mut names = vec!["1.jpg", "#1.jpg", "2.jpg"];
        names.sort_by(|a, b| SortOrder::Numeric.compare(a, 0, b, 0, natural_sort_key));
        assert_eq!(names, vec!["#1.jpg", "1.jpg", "2.jpg"]);
    }

    #[test]
    fn settings_missing_fields_use_defaults() {
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(loaded.text_contrast, TextContrast::Standard);
        assert_eq!(loaded.grid_cols, 6);
        assert_eq!(loaded.thumb_px, 512);
        assert_eq!(loaded.thumb_quality, 75);
        assert_eq!(loaded.video_volume, VIDEO_VOLUME_DEFAULT);
        assert_eq!(loaded.video_playback_speed, 1.0);
        assert_eq!(loaded.video_seek_small_secs, VIDEO_SEEK_SMALL_DEFAULT_SECS);
        assert_eq!(
            loaded.video_seek_medium_secs,
            VIDEO_SEEK_MEDIUM_DEFAULT_SECS
        );
        assert_eq!(loaded.video_seek_large_secs, VIDEO_SEEK_LARGE_DEFAULT_SECS);
        assert_eq!(
            loaded.erase_inpaint_mono_tolerance,
            default_erase_inpaint_mono_tolerance()
        );
        assert_eq!(
            loaded.downscale_smoothing_percent,
            DOWNSCALE_SMOOTHING_PERCENT_MIN
        );
        assert_eq!(
            loaded
                .creative_luts
                .iter()
                .filter(|entry| entry.is_builtin())
                .count(),
            crate::creative_lut::BuiltinCreativeLut::ALL.len()
        );
        assert!(!loaded.ring_shortcuts.mouse_flick_enabled);
        assert!(loaded.ring_shortcuts.gamepad_ring_enabled);
        assert_eq!(
            loaded.ring_shortcuts.shift_wheel_pair,
            crate::ring_shortcut::WheelPairActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.alt_wheel_pair,
            crate::ring_shortcut::WheelPairActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_back_forward_action,
            crate::ring_shortcut::MouseBackForwardActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_buttons_grid.back,
            crate::ring_shortcut::RingActionId::GridHistoryBack
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_buttons_grid.forward,
            crate::ring_shortcut::RingActionId::GridHistoryForward
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_buttons_grid.middle,
            crate::ring_shortcut::RingActionId::None
        );
        assert!(!loaded.ring_shortcuts.mouse_nav_prompt_done);
        assert_eq!(
            loaded.ring_shortcuts.grid.slots[crate::ring_shortcut::RingDirection::Up.slot_index()],
            crate::ring_shortcut::RingActionId::GridParentFolder
        );
        assert_eq!(
            loaded.ring_shortcuts.grid.slots
                [crate::ring_shortcut::RingDirection::DownLeft.slot_index()],
            crate::ring_shortcut::RingActionId::AddToBook
        );
        assert_eq!(
            loaded.ring_shortcuts.grid.slots
                [crate::ring_shortcut::RingDirection::DownRight.slot_index()],
            crate::ring_shortcut::RingActionId::GridToggleCheck
        );
        assert_eq!(
            loaded.ring_shortcuts.image.slots[crate::ring_shortcut::RingDirection::Up.slot_index()],
            crate::ring_shortcut::RingActionId::ImageSlideshow
        );
        assert_eq!(
            loaded.ring_shortcuts.image.slots
                [crate::ring_shortcut::RingDirection::DownLeft.slot_index()],
            crate::ring_shortcut::RingActionId::AddToBook
        );
        assert_eq!(
            loaded.ring_shortcuts.image.slots
                [crate::ring_shortcut::RingDirection::UpLeft.slot_index()],
            crate::ring_shortcut::RingActionId::ImageCapture
        );
        assert_eq!(
            loaded.ring_shortcuts.video.slots[crate::ring_shortcut::RingDirection::Up.slot_index()],
            crate::ring_shortcut::RingActionId::VideoLoop
        );
        assert_eq!(
            loaded.ring_shortcuts.video.slots
                [crate::ring_shortcut::RingDirection::DownLeft.slot_index()],
            crate::ring_shortcut::RingActionId::AddToBook
        );
        assert_eq!(
            loaded.ring_shortcuts.video.slots
                [crate::ring_shortcut::RingDirection::UpLeft.slot_index()],
            crate::ring_shortcut::RingActionId::VideoCapture
        );
        assert_eq!(loaded.fullscreen_fit_mode, FullscreenFitMode::Page);
        assert_eq!(loaded.fullscreen_jump_mode, FullscreenJumpMode::Percent);
        assert!(!loaded.fullscreen_keep_on_app_switch);
        assert_eq!(
            loaded.fullscreen_jump_percent,
            FULLSCREEN_JUMP_PERCENT_DEFAULT
        );
        assert_eq!(loaded.fullscreen_fixed_jump_count, 10);
        assert_eq!(loaded.continuous_reading_wheel_scroll_percent, 20);
        assert_eq!(loaded.continuous_reading_key_scroll_percent, 16);
        assert_eq!(
            loaded.continuous_reading_gamepad_scroll_percent_per_sec,
            130
        );
        assert_eq!(
            loaded.video_continuous_mode,
            crate::video::VideoContinuousMode::Off
        );
        assert_eq!(
            loaded.retained_final_ai_cache_max_entries,
            RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_DEFAULT
        );
        assert_eq!(
            loaded.retained_final_ai_cache_max_mib,
            RETAINED_FINAL_AI_CACHE_MAX_MIB_DEFAULT
        );
        assert!(!loaded.video_muted);
        assert_eq!(loaded.video_deinterlace, VideoDeinterlaceMode::Auto);
        assert!(!loaded.video_grid_open_starts_from_beginning);
        assert!(loaded.favorites.is_empty());
    }

    #[test]
    fn downscale_smoothing_percent_maps_to_bounded_blur_factor() {
        assert!((downscale_smoothing_blur_factor(0) - 1.0).abs() < f32::EPSILON);
        assert!((downscale_smoothing_blur_factor(50) - 1.15).abs() < f32::EPSILON);
        assert!((downscale_smoothing_blur_factor(100) - 1.30).abs() < f32::EPSILON);
        assert!((downscale_smoothing_blur_factor(999) - 1.30).abs() < f32::EPSILON);
    }

    #[test]
    fn downscale_smoothing_percent_roundtrips() {
        let mut selected = Settings::default();
        selected.downscale_smoothing_percent = 50;
        let loaded: Settings =
            serde_json::from_str(&serde_json::to_string(&selected).unwrap()).unwrap();
        assert_eq!(loaded.downscale_smoothing_percent, 50);
    }

    #[test]
    fn cvd_sim_settings_default_roundtrip_and_sanitize() {
        use crate::cvd_sim::CvdSimKind;
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.cvd_sim_kind, CvdSimKind::Deutan);
        assert_eq!(legacy.cvd_sim_severity_percent, 100);
        for (raw, expected) in [(0, 10), (14, 10), (15, 20), (94, 90), (95, 100), (255, 100)] {
            let mut selected = Settings::default();
            selected.cvd_sim_kind = CvdSimKind::Tritan;
            selected.cvd_sim_severity_percent = raw;
            selected.sanitize();
            assert_eq!(selected.cvd_sim_severity_percent, expected);
            let loaded: Settings =
                serde_json::from_str(&serde_json::to_string(&selected).unwrap()).unwrap();
            assert_eq!(loaded.cvd_sim_kind, CvdSimKind::Tritan);
            assert_eq!(loaded.cvd_sim_severity_percent, expected);
        }
    }

    #[test]
    fn cvd_sim_preferences_ok_preserves_live_values() {
        let mut edited = Settings::default();
        let mut live = Settings::default();
        live.cvd_sim_kind = crate::cvd_sim::CvdSimKind::Protan;
        live.cvd_sim_severity_percent = 40;
        edited.overwrite_non_preferences_from(&mut live);
        assert_eq!(edited.cvd_sim_kind, crate::cvd_sim::CvdSimKind::Protan);
        assert_eq!(edited.cvd_sim_severity_percent, 40);
    }

    #[test]
    fn retired_mipmap_settings_are_ignored_during_deserialization() {
        let loaded: Settings = serde_json::from_str(
            r#"{
                "image_mipmap_moire_reduction_enabled": false,
                "image_mipmap_lod_bias": 1.25
            }"#,
        )
        .unwrap();

        assert_eq!(
            loaded.downscale_smoothing_percent,
            DOWNSCALE_SMOOTHING_PERCENT_MIN
        );
        let serialized = serde_json::to_string(&loaded).unwrap();
        assert!(!serialized.contains("image_mipmap_moire_reduction_enabled"));
        assert!(!serialized.contains("image_mipmap_lod_bias"));
    }

    #[test]
    fn ring_shortcuts_sanitize_unknown_and_context_mismatch() {
        let json = r#"{
            "ring_shortcuts": {
                "mouse_flick_enabled": true,
                "gamepad_ring_enabled": false,
                "shift_wheel_pair": "future_wheel",
                "alt_wheel_pair": "zoom_in_out",
                "mouse_back_forward_action": "future_mouse_nav",
                "mouse_buttons_grid": { "back": "future_mouse_button", "forward": "grid_history_forward" },
                "mouse_buttons_image": { "back": "grid_history_back", "forward": "video_capture", "middle": "open_drive_c" },
                "mouse_buttons_video": { "back": "image_capture", "forward": "grid_history_forward", "middle": "image_home" },
                "grid": { "slots": ["future_action", "video_capture"] },
                "image": { "slots": ["video_capture"] },
                "video": { "slots": ["image_capture"] }
            }
        }"#;
        let mut loaded: Settings = serde_json::from_str(json).unwrap();
        loaded.sanitize();

        assert!(loaded.ring_shortcuts.mouse_flick_enabled);
        assert!(loaded.ring_shortcuts.gamepad_ring_enabled);
        assert_eq!(
            loaded.ring_shortcuts.shift_wheel_pair,
            crate::ring_shortcut::WheelPairActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.alt_wheel_pair,
            crate::ring_shortcut::WheelPairActionId::ZoomInOut
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_back_forward_action,
            crate::ring_shortcut::MouseBackForwardActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_buttons_grid.back,
            crate::ring_shortcut::RingActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_buttons_image.forward,
            crate::ring_shortcut::RingActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_buttons_image.middle,
            crate::ring_shortcut::RingActionId::OpenDriveC
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_buttons_video.back,
            crate::ring_shortcut::RingActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.mouse_buttons_video.middle,
            crate::ring_shortcut::RingActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.grid.slots.len(),
            crate::ring_shortcut::RING_SHORTCUT_SLOT_COUNT
        );
        assert_eq!(
            loaded.ring_shortcuts.grid.slots[0],
            crate::ring_shortcut::RingActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.grid.slots[1],
            crate::ring_shortcut::RingActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.image.slots[0],
            crate::ring_shortcut::RingActionId::None
        );
        assert_eq!(
            loaded.ring_shortcuts.video.slots[0],
            crate::ring_shortcut::RingActionId::None
        );
    }

    /// JSON 手編集や移行で `details_name_width` が範囲外でも、sanitize で
    /// 非有限は既定へ、有限は 40.0..=800.0 へクランプされる (実行時のレイアウト
    /// 側 clamp に加えた二重防衛)。
    #[test]
    fn sanitize_clamps_details_name_width() {
        let mut s = Settings::default();
        s.details_name_width = 5.0;
        s.sanitize();
        assert!(
            (s.details_name_width - 40.0).abs() < 0.01,
            "下限 40 へ clamp"
        );

        let mut s = Settings::default();
        s.details_name_width = 5000.0;
        s.sanitize();
        assert!(
            (s.details_name_width - 800.0).abs() < 0.01,
            "上限 800 へ clamp"
        );

        let mut s = Settings::default();
        s.details_name_width = f32::NAN;
        s.sanitize();
        assert!(
            (s.details_name_width - default_details_name_width()).abs() < 0.01,
            "非有限は既定へ"
        );
    }

    /// JSON 手編集等で `folder_skip_limit` が UI レンジ (1..=30) 外に
    /// なっていれば sanitize でクランプされる。下限 0 は Ctrl+↑↓ が
    /// 機能しなくなり、上限超過は ZIP 中身検査込みの DFS が長時間走って
    /// UI 非応答を招くため両側で防衛する。
    #[test]
    fn sanitize_clamps_folder_skip_limit() {
        let mut s = Settings::default();
        s.folder_skip_limit = 0;
        s.sanitize();
        assert_eq!(s.folder_skip_limit, 1);

        let mut s = Settings::default();
        s.folder_skip_limit = 5;
        s.sanitize();
        assert_eq!(s.folder_skip_limit, 5);

        let mut s = Settings::default();
        s.folder_skip_limit = 999;
        s.sanitize();
        assert_eq!(s.folder_skip_limit, 30);
    }

    #[test]
    fn sanitize_clamps_erase_inpaint_mono_tolerance() {
        let mut settings = Settings::default();
        // 0 は「色調合わせ無効」として保持する (下限は 1 ではない)。
        settings.erase_inpaint_mono_tolerance = 0;
        settings.sanitize();
        assert_eq!(settings.erase_inpaint_mono_tolerance, 0);

        settings.erase_inpaint_mono_tolerance = u8::MAX;
        settings.sanitize();
        assert_eq!(settings.erase_inpaint_mono_tolerance, 64);
    }

    #[test]
    fn sanitize_clamps_reading_history_limit() {
        let mut s = Settings::default();
        s.reading_history_limit = 0;
        s.sanitize();
        assert_eq!(s.reading_history_limit, 1);

        s.reading_history_limit = crate::reading_history_db::READING_HISTORY_LIMIT_MAX + 1;
        s.sanitize();
        assert_eq!(
            s.reading_history_limit,
            crate::reading_history_db::READING_HISTORY_LIMIT_MAX
        );
    }

    #[test]
    fn startup_folder_mode_unknown_falls_back_to_previous() {
        let loaded: Settings = serde_json::from_str(
            r#"{
                "startup_folder_mode": "future_mode"
            }"#,
        )
        .unwrap();
        assert_eq!(loaded.startup_folder_mode, StartupFolderMode::Previous);
    }

    #[test]
    fn section1335_legacy_json_migration_preserves_first_target_once() {
        for path in [
            None,
            Some(PathBuf::new()),
            Some(PathBuf::from(r"C:\books\released.zip")),
        ] {
            let mut value = serde_json::to_value(Settings::default()).unwrap();
            value
                .as_object_mut()
                .unwrap()
                .remove("startup_list_restore");
            value["last_folder"] = serde_json::to_value(&path).unwrap();
            value["last_cursor_name"] = serde_json::json!("page.png");
            value["last_cursor_rows_above"] = serde_json::json!(5);
            let mut loaded: Settings = serde_json::from_value(value).unwrap();
            assert!(loaded.migrate_startup_list_restore());
            let target = match path.as_ref() {
                None => StartupListTarget::Unavailable,
                Some(path) if path.as_os_str().is_empty() => StartupListTarget::DriveList,
                Some(path) => StartupListTarget::PhysicalList {
                    logical_path: path.clone(),
                    zip_prefix: None,
                },
            };
            let cursor =
                matches!(target, StartupListTarget::PhysicalList { .. }).then(|| ListCursorHint {
                    name: "page.png".into(),
                    rows_above: Some(5),
                });
            let expected = Some(StartupListRestore::V1 { target, cursor });
            assert_eq!(loaded.startup_list_restore, expected);
            assert_eq!(loaded.last_folder, path);
            assert_eq!(loaded.last_cursor_name.as_deref(), Some("page.png"));
            loaded.last_folder = Some(PathBuf::from(r"C:\other"));
            let mut reloaded: Settings =
                serde_json::from_str(&serde_json::to_string(&loaded).unwrap()).unwrap();
            assert!(!reloaded.migrate_startup_list_restore());
            assert_eq!(reloaded.startup_list_restore, expected);
        }
    }

    #[test]
    fn section1335_preferences_ok_preserves_live_restore_record() {
        let mut live = Settings::default();
        live.startup_list_restore = Some(StartupListRestore::V1 {
            target: StartupListTarget::PhysicalList {
                logical_path: PathBuf::from(r"C:\books\nested.zip"),
                zip_prefix: Some("chapter/".into()),
            },
            cursor: Some(ListCursorHint {
                name: "p2.png".into(),
                rows_above: Some(2),
            }),
        });
        let expected = live.startup_list_restore.clone();
        let mut dialog = Settings::default();
        dialog.overwrite_non_preferences_from(&mut live);
        assert_eq!(dialog.startup_list_restore, expected);
        assert!(!dialog.migrate_startup_list_restore());
        assert_eq!(
            Settings::default().startup_list_restore,
            Some(StartupListRestore::default())
        );
    }

    #[test]
    fn sanitize_clamps_fullscreen_gap_settings() {
        let mut s = Settings::default();
        s.spread_page_gap_px = 999;
        s.continuous_reading_gap_px = 999;
        s.fullscreen_fixed_bar_gap_px = 999;
        s.continuous_reading_wheel_scroll_percent = 0;
        s.continuous_reading_key_scroll_percent = 999;
        s.continuous_reading_gamepad_scroll_percent_per_sec = 999;
        s.slideshow_interval_secs = f32::NAN;
        s.slideshow_continuous_wait_secs = f32::NAN;
        s.slideshow_continuous_scroll_secs = f32::NAN;
        s.slideshow_continuous_scroll_percent = 999;
        s.fullscreen_jump_percent = 999;
        s.fullscreen_fixed_jump_count = 999;
        s.fullscreen_cursor_hide_delay_secs = 99.0;
        s.fullscreen_navigator_size = 9999.0;
        s.retained_final_ai_cache_max_entries = 999;
        s.retained_final_ai_cache_max_mib = 999_999;
        s.downscale_smoothing_percent = 99;
        s.sanitize();
        assert_eq!(s.spread_page_gap_px, 200);
        assert_eq!(s.continuous_reading_gap_px, 200);
        assert_eq!(
            s.fullscreen_fixed_bar_gap_px,
            FULLSCREEN_FIXED_BAR_GAP_MAX_PX
        );
        assert_eq!(s.continuous_reading_wheel_scroll_percent, 1);
        assert_eq!(
            s.downscale_smoothing_percent,
            DOWNSCALE_SMOOTHING_PERCENT_MAX
        );
        assert_eq!(s.continuous_reading_key_scroll_percent, 100);
        assert_eq!(s.continuous_reading_gamepad_scroll_percent_per_sec, 300);
        assert_eq!(s.slideshow_interval_secs, 3.0);
        assert_eq!(s.slideshow_continuous_wait_secs, 1.5);
        assert_eq!(s.slideshow_continuous_scroll_secs, 0.2);
        assert_eq!(s.slideshow_continuous_scroll_percent, 100);
        assert_eq!(s.fullscreen_jump_percent, FULLSCREEN_JUMP_PERCENT_MAX);
        assert_eq!(s.fullscreen_fixed_jump_count, FULLSCREEN_FIXED_JUMP_MAX);
        assert_eq!(
            s.fullscreen_cursor_hide_delay_secs,
            FULLSCREEN_CURSOR_HIDE_DELAY_MAX_SECS
        );
        assert_eq!(s.fullscreen_navigator_size, FULLSCREEN_NAVIGATOR_SIZE_MAX);
        assert_eq!(
            s.retained_final_ai_cache_max_entries,
            RETAINED_FINAL_AI_CACHE_MAX_ENTRIES_MAX
        );
        assert_eq!(
            s.retained_final_ai_cache_max_mib,
            RETAINED_FINAL_AI_CACHE_MAX_MIB_MAX
        );

        s.fullscreen_jump_percent = 0;
        s.fullscreen_fixed_jump_count = 0;
        s.fullscreen_cursor_hide_delay_secs = 0.0;
        s.retained_final_ai_cache_max_entries = 0;
        s.retained_final_ai_cache_max_mib = 0;
        s.sanitize();
        assert_eq!(s.fullscreen_jump_percent, FULLSCREEN_JUMP_PERCENT_MIN);
        assert_eq!(s.fullscreen_fixed_jump_count, FULLSCREEN_FIXED_JUMP_MIN);
        assert_eq!(
            s.fullscreen_cursor_hide_delay_secs,
            FULLSCREEN_CURSOR_HIDE_DELAY_MIN_SECS
        );
        assert_eq!(s.retained_final_ai_cache_max_entries, 0);
        assert_eq!(s.retained_final_ai_cache_max_mib, 0);

        s.fullscreen_cursor_hide_delay_secs = f32::NAN;
        s.fullscreen_navigator_size = f32::NAN;
        s.sanitize();
        assert_eq!(
            s.fullscreen_cursor_hide_delay_secs,
            FULLSCREEN_CURSOR_HIDE_DELAY_DEFAULT_SECS
        );
        assert_eq!(
            s.fullscreen_navigator_size,
            FULLSCREEN_NAVIGATOR_SIZE_DEFAULT
        );
    }

    #[test]
    fn sanitize_migrates_legacy_margin_fit_bool_to_fit_mode() {
        let mut s = Settings::default();
        s.margin_fit_enabled = true;
        s.fullscreen_fit_mode = FullscreenFitMode::Page;
        s.sanitize();
        assert_eq!(s.fullscreen_fit_mode, FullscreenFitMode::MarginFit);
        assert!(s.margin_fit_enabled);

        let mut s = Settings::default();
        s.margin_fit_enabled = true;
        s.fullscreen_fit_mode = FullscreenFitMode::Width;
        s.sanitize();
        assert_eq!(s.fullscreen_fit_mode, FullscreenFitMode::Width);
        assert!(!s.margin_fit_enabled);
    }

    #[test]
    fn sanitize_clamps_video_playback_speed() {
        let mut s = Settings::default();
        s.video_playback_speed = 999.0;
        s.sanitize();
        assert_eq!(
            s.video_playback_speed,
            crate::video::clock::MAX_PLAYBACK_SPEED
        );

        let mut s = Settings::default();
        s.video_playback_speed = f64::NAN;
        s.sanitize();
        assert_eq!(s.video_playback_speed, 1.0);
    }

    #[test]
    fn video_seek_steps_resolve_independently_without_rewriting_stored_values() {
        let mut settings = Settings::default();
        assert_eq!(settings.video_seek_seconds(VideoSeekStep::Small), 1.0);
        assert_eq!(settings.video_seek_seconds(VideoSeekStep::Medium), 5.0);
        assert_eq!(settings.video_seek_seconds(VideoSeekStep::Large), 30.0);

        settings.video_seek_small_secs = 0;
        settings.video_seek_medium_secs = 17;
        settings.video_seek_large_secs = 999;
        assert_eq!(settings.video_seek_seconds(VideoSeekStep::Small), 1.0);
        assert_eq!(settings.video_seek_seconds(VideoSeekStep::Medium), 17.0);
        assert_eq!(settings.video_seek_seconds(VideoSeekStep::Large), 600.0);
        assert_eq!(settings.video_seek_small_secs, 0);
        assert_eq!(settings.video_seek_medium_secs, 17);
        assert_eq!(settings.video_seek_large_secs, 999);
    }

    #[test]
    fn sanitize_clamps_video_seek_thumbnail_tolerance() {
        let mut settings = Settings::default();
        assert_eq!(
            settings.video_seek_thumbnail_tolerance_secs,
            VIDEO_SEEK_THUMBNAIL_TOLERANCE_DEFAULT_SECS
        );

        settings.video_seek_thumbnail_tolerance_secs = 99.0;
        settings.sanitize();
        assert_eq!(
            settings.video_seek_thumbnail_tolerance_secs,
            VIDEO_SEEK_THUMBNAIL_TOLERANCE_MAX_SECS
        );

        settings.video_seek_thumbnail_tolerance_secs = f64::NAN;
        settings.sanitize();
        assert_eq!(
            settings.video_seek_thumbnail_tolerance_secs,
            VIDEO_SEEK_THUMBNAIL_TOLERANCE_DEFAULT_SECS
        );
    }

    #[test]
    fn sanitize_clamps_video_seek_strip_min_interval() {
        let mut settings = Settings::default();
        assert_eq!(
            settings.video_seek_strip_min_interval_secs,
            VIDEO_SEEK_STRIP_MIN_INTERVAL_DEFAULT_SECS
        );

        settings.video_seek_strip_min_interval_secs = 9_999.0;
        settings.sanitize();
        assert_eq!(
            settings.video_seek_strip_min_interval_secs,
            VIDEO_SEEK_STRIP_MIN_INTERVAL_MAX_SECS
        );

        settings.video_seek_strip_min_interval_secs = f64::NAN;
        settings.sanitize();
        assert_eq!(
            settings.video_seek_strip_min_interval_secs,
            VIDEO_SEEK_STRIP_MIN_INTERVAL_DEFAULT_SECS
        );
    }

    #[test]
    fn waveform_span_defaults_and_sanitizes_to_the_preference_range() {
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            loaded.video_seek_strip_waveform_span_secs,
            VIDEO_SEEK_STRIP_WAVEFORM_SPAN_DEFAULT_SECS
        );

        let mut settings = Settings::default();
        settings.video_seek_strip_waveform_span_secs = 1.0;
        settings.sanitize();
        assert_eq!(
            settings.video_seek_strip_waveform_span_secs,
            VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MIN_SECS
        );
        settings.video_seek_strip_waveform_span_secs = 99_999.0;
        settings.sanitize();
        assert_eq!(
            settings.video_seek_strip_waveform_span_secs,
            VIDEO_SEEK_STRIP_WAVEFORM_SPAN_MAX_SECS
        );
        settings.video_seek_strip_waveform_span_secs = f64::NAN;
        settings.sanitize();
        assert_eq!(
            settings.video_seek_strip_waveform_span_secs,
            VIDEO_SEEK_STRIP_WAVEFORM_SPAN_DEFAULT_SECS
        );
    }

    #[test]
    fn sanitize_deduplicates_creative_luts_and_clears_missing_video_selection() {
        let mut settings = Settings::default();
        let id = uuid::Uuid::from_u128(1);
        settings.creative_luts = vec![
            crate::creative_lut::CreativeLutEntry {
                id,
                name: "  First  ".to_string(),
                path: PathBuf::from(r"C:\LUT\first.cube"),
                builtin: None,
            },
            crate::creative_lut::CreativeLutEntry {
                id,
                name: "Duplicate".to_string(),
                path: PathBuf::from(r"C:\LUT\duplicate.cube"),
                builtin: None,
            },
        ];
        settings.video_adjustments.creative_lut.id = Some(uuid::Uuid::from_u128(2));

        settings.sanitize();

        assert_eq!(
            settings
                .creative_luts
                .iter()
                .filter(|entry| entry.is_builtin())
                .count(),
            crate::creative_lut::BuiltinCreativeLut::ALL.len()
        );
        let users: Vec<_> = settings
            .creative_luts
            .iter()
            .filter(|entry| !entry.is_builtin())
            .collect();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].name, "First");
        assert_eq!(settings.video_adjustments.creative_lut.id, None);
    }

    #[test]
    fn sanitize_repairs_legacy_resolve_lut_display_name() {
        let mut settings = Settings::default();
        settings
            .creative_luts
            .push(crate::creative_lut::CreativeLutEntry {
                id: uuid::Uuid::from_u128(10),
                name: "Generated by Resolve".to_owned(),
                path: PathBuf::from(r"C:\LUT\DJI OSMO Action 4 Nature Pro.cube"),
                builtin: None,
            });

        settings.sanitize();

        let user = settings
            .creative_luts
            .iter()
            .find(|entry| !entry.is_builtin())
            .expect("user LUT");
        assert_eq!(user.name, "DJI OSMO Action 4 Nature Pro");
    }

    #[test]
    fn sanitize_migrates_legacy_only_from_grid_autoplay_to_off() {
        let mut s = Settings::default();
        s.video_autoplay = true;
        s.video_autoplay_mode = VideoAutoplayMode::OnlyFromGrid;
        s.sanitize();
        assert_eq!(s.video_autoplay_mode, VideoAutoplayMode::Off);
        assert!(
            !s.video_autoplay,
            "legacy OnlyFromGrid should not be bridged back to Always by video_autoplay"
        );
    }

    #[test]
    fn migrate_legacy_video_loop_promotes_bool_true_to_full() {
        // 旧 bool=true + 新 enum=Off (= 旧バージョンの settings.json を読み込んだ直後)
        // → Full に昇格する。
        let mut s = Settings::default();
        s.video_loop = true;
        s.video_loop_mode = VideoLoopMode::Off;
        let did_migrate = s.migrate_legacy_video_loop();
        assert!(did_migrate);
        assert_eq!(s.video_loop_mode, VideoLoopMode::Full);
    }

    #[test]
    fn migrate_legacy_video_loop_does_not_overwrite_explicit_mode() {
        // 新 enum=Chapter (新ビルドが書いた値) + 旧 bool=false → Chapter のまま、migration なし。
        let mut s = Settings::default();
        s.video_loop = false;
        s.video_loop_mode = VideoLoopMode::Chapter;
        assert!(!s.migrate_legacy_video_loop());
        assert_eq!(s.video_loop_mode, VideoLoopMode::Chapter);
    }

    #[test]
    fn migrate_legacy_video_loop_is_noop_when_bool_false_and_mode_off() {
        let mut s = Settings::default();
        assert!(!s.migrate_legacy_video_loop());
        assert_eq!(s.video_loop_mode, VideoLoopMode::Off);
    }

    #[test]
    fn migrate_legacy_archive_handling_uses_old_without_dialog_bool() {
        let mut s = Settings::default();
        s.archive_file_handling = ArchiveFileHandling::Legacy;
        s.archive_convert_without_dialog = true;

        assert!(s.migrate_legacy_archive_file_handling());
        assert_eq!(s.archive_file_handling, ArchiveFileHandling::Convert);
        assert!(s.archive_convert_without_dialog);

        let mut s = Settings::default();
        s.archive_file_handling = ArchiveFileHandling::Legacy;
        s.archive_convert_without_dialog = false;

        assert!(s.migrate_legacy_archive_file_handling());
        assert_eq!(s.archive_file_handling, ArchiveFileHandling::Ask);
        assert!(!s.archive_convert_without_dialog);
    }

    #[test]
    fn migrate_legacy_archive_handling_keeps_explicit_ignore() {
        let mut s = Settings::default();
        s.archive_file_handling = ArchiveFileHandling::Ignore;
        s.archive_convert_without_dialog = true;

        assert!(s.migrate_legacy_archive_file_handling());
        assert_eq!(s.archive_file_handling, ArchiveFileHandling::Ignore);
        assert!(!s.archive_convert_without_dialog);
    }

    #[test]
    fn missing_epub_handling_defaults_to_ask_without_archive_migration() {
        let mut stored = serde_json::to_value(Settings::default()).unwrap();
        stored.as_object_mut().unwrap().remove("epub_file_handling");
        stored["archive_file_handling"] = serde_json::json!("Convert");
        let loaded: Settings = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(loaded.archive_file_handling, ArchiveFileHandling::Convert);
        assert_eq!(loaded.epub_file_handling, EpubFileHandling::Ask);

        stored["epub_file_handling"] = serde_json::json!("Legacy");
        assert!(serde_json::from_value::<Settings>(stored).is_err());
    }

    #[test]
    fn sanitize_syncs_legacy_bool_from_mode_idempotent() {
        // mode を source of truth として bool を導出。sanitize は idempotent。
        let mut s = Settings::default();
        s.video_loop_mode = VideoLoopMode::Bookmark;
        s.video_loop = false;
        s.sanitize();
        assert!(s.video_loop);

        s.video_loop_mode = VideoLoopMode::Off;
        s.sanitize();
        assert!(!s.video_loop);
        // 2 回目の sanitize でも変化なし
        s.sanitize();
        assert!(!s.video_loop);
        assert_eq!(s.video_loop_mode, VideoLoopMode::Off);
    }

    #[test]
    fn cycle_loop_mode_normal_progression_when_all_available() {
        let f = |m| cycle_loop_mode(m, true, true);
        assert_eq!(f(VideoLoopMode::Off), VideoLoopMode::Full);
        assert_eq!(f(VideoLoopMode::Full), VideoLoopMode::Chapter);
        assert_eq!(f(VideoLoopMode::Chapter), VideoLoopMode::Bookmark);
        assert_eq!(f(VideoLoopMode::Bookmark), VideoLoopMode::Off);
    }

    #[test]
    fn cycle_loop_mode_skips_chapter_when_no_chapters() {
        let f = |m| cycle_loop_mode(m, false, true);
        assert_eq!(f(VideoLoopMode::Off), VideoLoopMode::Full);
        assert_eq!(f(VideoLoopMode::Full), VideoLoopMode::Bookmark);
        assert_eq!(f(VideoLoopMode::Bookmark), VideoLoopMode::Off);
    }

    #[test]
    fn cycle_loop_mode_skips_bookmark_when_no_bookmarks() {
        let f = |m| cycle_loop_mode(m, true, false);
        assert_eq!(f(VideoLoopMode::Off), VideoLoopMode::Full);
        assert_eq!(f(VideoLoopMode::Full), VideoLoopMode::Chapter);
        assert_eq!(f(VideoLoopMode::Chapter), VideoLoopMode::Off);
    }

    #[test]
    fn cycle_loop_mode_skips_both_when_neither_available() {
        let f = |m| cycle_loop_mode(m, false, false);
        assert_eq!(f(VideoLoopMode::Off), VideoLoopMode::Full);
        assert_eq!(f(VideoLoopMode::Full), VideoLoopMode::Off);
    }

    #[test]
    fn cycle_loop_mode_handles_invalid_current_chapter() {
        // 動画 A (CH 有り) で Chapter モードのまま動画 B (CH 無し / BM 有り) に移動した状態。
        // 「無効な現在モードから次に押した時」の挙動を固定する。
        assert_eq!(
            cycle_loop_mode(VideoLoopMode::Chapter, false, true),
            VideoLoopMode::Bookmark
        );
        assert_eq!(
            cycle_loop_mode(VideoLoopMode::Chapter, false, false),
            VideoLoopMode::Off
        );
    }

    #[test]
    fn cycle_loop_mode_handles_invalid_current_bookmark() {
        assert_eq!(
            cycle_loop_mode(VideoLoopMode::Bookmark, true, false),
            VideoLoopMode::Off
        );
        assert_eq!(
            cycle_loop_mode(VideoLoopMode::Bookmark, false, false),
            VideoLoopMode::Off
        );
        assert_eq!(
            cycle_loop_mode(VideoLoopMode::Bookmark, true, true),
            VideoLoopMode::Off
        );
    }

    #[test]
    fn effective_loop_mode_degrades_to_full_when_data_missing() {
        assert_eq!(
            effective_loop_mode(VideoLoopMode::Chapter, false, true),
            VideoLoopMode::Full
        );
        assert_eq!(
            effective_loop_mode(VideoLoopMode::Bookmark, true, false),
            VideoLoopMode::Full
        );
        // 当該データありなら降格しない
        assert_eq!(
            effective_loop_mode(VideoLoopMode::Chapter, true, false),
            VideoLoopMode::Chapter
        );
        // Off / Full は has_* に依存しない
        assert_eq!(
            effective_loop_mode(VideoLoopMode::Off, true, true),
            VideoLoopMode::Off
        );
        assert_eq!(
            effective_loop_mode(VideoLoopMode::Full, false, false),
            VideoLoopMode::Full
        );
    }

    #[test]
    fn start_at_returns_largest_le() {
        let starts = vec![0.0, 5.0, 10.0, 20.0];
        assert_eq!(start_at(&starts, -1.0), None);
        assert_eq!(start_at(&starts, 0.0), Some(0.0));
        assert_eq!(start_at(&starts, 4.99), Some(0.0));
        assert_eq!(start_at(&starts, 5.0), Some(5.0));
        assert_eq!(start_at(&starts, 9.99), Some(5.0));
        assert_eq!(start_at(&starts, 100.0), Some(20.0));
        assert_eq!(start_at(&[], 5.0), None);
    }

    #[test]
    fn first_boundary_after_returns_smallest_gt() {
        let starts = vec![0.0, 5.0, 10.0, 20.0];
        assert_eq!(first_boundary_after(&starts, -1.0), Some(0.0));
        assert_eq!(first_boundary_after(&starts, 0.0), Some(5.0));
        assert_eq!(first_boundary_after(&starts, 4.99), Some(5.0));
        assert_eq!(first_boundary_after(&starts, 5.0), Some(10.0));
        assert_eq!(first_boundary_after(&starts, 19.99), Some(20.0));
        assert_eq!(first_boundary_after(&starts, 20.0), None);
        assert_eq!(first_boundary_after(&starts, 100.0), None);
    }

    #[test]
    fn decide_boundary_action_loops_on_crossing() {
        // prev=9.99, cur=10.01 で boundary 10.00 を跨いだ → Loop へ
        let dec = decide_boundary_action(9.99, 7, 10.01, 7, 0.0, Some(10.0), 0.020);
        assert_eq!(dec, BoundaryDecision::Loop { seek_to: 0.0 });
    }

    #[test]
    fn decide_boundary_action_no_loop_when_not_crossed() {
        // 9.0 → 9.5 はまだ跨いでいない (tol=0.020 マージン外)
        let dec = decide_boundary_action(9.0, 7, 9.5, 7, 0.0, Some(10.0), 0.020);
        assert_eq!(dec, BoundaryDecision::Continue);
    }

    #[test]
    fn decide_boundary_action_baseline_update_on_seek_serial_change() {
        // 境界跨ぎ相当の delta でも serial 変化があれば手動 seek と判断
        let dec = decide_boundary_action(9.99, 7, 10.01, 8, 0.0, Some(10.0), 0.020);
        assert_eq!(dec, BoundaryDecision::BaselineUpdate);
    }

    #[test]
    fn decide_boundary_action_baseline_update_on_backward() {
        let dec = decide_boundary_action(10.0, 7, 9.0, 7, 0.0, Some(10.0), 0.020);
        assert_eq!(dec, BoundaryDecision::BaselineUpdate);
    }

    #[test]
    fn decide_boundary_action_continue_when_no_next_boundary() {
        // 最後の区間 (= duration まで境界なし) では Loop しない (EOF は VideoPlayer 側経路)
        let dec = decide_boundary_action(10.0, 7, 10.5, 7, 5.0, None, 0.020);
        assert_eq!(dec, BoundaryDecision::Continue);
    }

    #[test]
    fn decide_boundary_action_loops_within_tolerance_margin() {
        // tol=0.020, prev=9.99, cur=9.99 + 0.010 → cur >= boundary - tol で発火
        let dec = decide_boundary_action(9.99, 7, 9.99 + 0.010, 7, 0.0, Some(10.0), 0.020);
        assert_eq!(dec, BoundaryDecision::Loop { seek_to: 0.0 });
    }

    #[test]
    fn decide_boundary_action_loops_when_prev_is_just_below_boundary() {
        // prev=9.99, boundary=10.00, cur=10.00 (= boundary に到達)
        // 左辺 prev_pos < boundary は厳密判定 (tol 引かない) なので 9.99 < 10.00 で true
        let dec = decide_boundary_action(9.99, 7, 10.00, 7, 0.0, Some(10.0), 0.020);
        assert_eq!(dec, BoundaryDecision::Loop { seek_to: 0.0 });
    }

    #[test]
    fn decide_boundary_action_no_loop_when_strictly_no_progress() {
        // playing seek/scrub が tol 内に着地して cur == prev_pos のまま再開した場合、
        // 即ループしない (Codex P2 第8ラウンド)。前進ゼロは Continue。
        let dec = decide_boundary_action(9.99, 7, 9.99, 7, 0.0, Some(10.0), 0.020);
        assert_eq!(dec, BoundaryDecision::Continue);
    }

    #[test]
    fn decide_boundary_action_loops_at_low_speed_with_small_delta() {
        // 0.5x 再生 + 60Hz tick 相当 (delta ≈ 8ms)。低速再生でも境界を見逃さない
        // (Codex P1 第10ラウンド)。
        let dec = decide_boundary_action(9.974, 7, 9.982, 7, 0.0, Some(10.0), 0.020);
        assert_eq!(dec, BoundaryDecision::Loop { seek_to: 0.0 });
    }

    #[test]
    fn decide_boundary_action_loops_at_micro_progress() {
        // 1us 単位の進行でも前進している限り境界手前 tol 内なら Loop 発火する。
        let dec = decide_boundary_action(9.9999, 7, 9.99991, 7, 0.0, Some(10.0), 0.020);
        assert_eq!(dec, BoundaryDecision::Loop { seek_to: 0.0 });
    }

    #[test]
    fn sanitize_clamps_video_volume_to_manual_boost_range() {
        let mut s = Settings::default();
        s.video_volume = 10.0;
        s.sanitize();
        assert_eq!(s.video_volume, VIDEO_VOLUME_MAX);

        s.video_volume = -0.5;
        s.sanitize();
        assert_eq!(s.video_volume, 0.0);
    }

    #[test]
    fn video_volume_db_helpers_map_fader_marks() {
        assert_eq!(video_volume_db_to_linear(VIDEO_VOLUME_MUTE_DB), 0.0);
        assert!((video_volume_db_to_linear(0.0) - 1.0).abs() < 1.0e-12);
        assert!((video_volume_db_to_linear(6.0) - 1.9952623149688795).abs() < 1.0e-12);
        assert!((video_volume_db_to_linear(12.0) - 3.981_071_705_534_972_2).abs() < 1.0e-12);
        assert!((video_volume_db_to_linear(18.0) - VIDEO_VOLUME_MAX).abs() < 1.0e-12);

        assert!((video_volume_linear_to_db(1.0) - 0.0).abs() < 1.0e-12);
        assert!((video_volume_linear_to_db(VIDEO_VOLUME_MAX) - 18.0).abs() < 1.0e-12);
        assert_eq!(video_volume_linear_to_db(0.0), VIDEO_VOLUME_MUTE_DB);

        for &mark in &VIDEO_VOLUME_FADER_DB_MARKS {
            let pos = video_volume_db_to_fader_pos(mark);
            assert!((video_volume_fader_pos_to_db(pos) - mark).abs() < 1.0e-9);
            let linear = video_volume_db_to_linear(mark);
            let roundtrip =
                video_volume_fader_pos_to_linear(video_volume_linear_to_fader_pos(linear));
            assert!((roundtrip - linear).abs() < 1.0e-9);
        }
    }

    #[test]
    fn video_volume_step_uses_quarter_fader_mark_steps() {
        let mut up = 1.0;
        for _ in 0..4 {
            up = step_video_volume_by_fader_key_step(up, 1);
        }
        assert!(
            (up - video_volume_db_to_linear(6.0)).abs() < 1.0e-12,
            "four key steps above 0dB should reach the next visible mark"
        );

        let mut down = 1.0;
        for _ in 0..4 {
            down = step_video_volume_by_fader_key_step(down, -1);
        }
        assert!(
            (down - video_volume_db_to_linear(-5.0)).abs() < 1.0e-12,
            "four key steps below 0dB should reach the next visible mark"
        );
        assert!(
            (step_video_volume_by_fader_key_step(1.0, 1) - video_volume_db_to_linear(1.5)).abs()
                < 1.0e-12
        );
        assert_eq!(step_video_volume_by_fader_key_step(0.0, -1), 0.0);

        let mut high = video_volume_db_to_linear(12.0);
        for _ in 0..4 {
            high = step_video_volume_by_fader_key_step(high, 1);
        }
        assert_eq!(
            high, VIDEO_VOLUME_MAX,
            "four key steps above +12dB should reach +18dB"
        );
        assert_eq!(
            step_video_volume_by_fader_key_step(VIDEO_VOLUME_MAX, 1),
            VIDEO_VOLUME_MAX
        );
    }

    #[test]
    fn video_autoplay_mode_choices_hide_legacy_only_from_grid() {
        assert_eq!(
            VideoAutoplayMode::all(),
            &[VideoAutoplayMode::Off, VideoAutoplayMode::Always]
        );
    }

    // -- FavoriteEntry serde --

    #[test]
    fn favorite_cover_auto_crop_preferences_match_labels_and_default() {
        use FavoriteCoverAutoCropPreference::{FollowGlobal, Off, On};

        assert_eq!(
            FavoriteCoverAutoCropPreference::all(),
            &[FollowGlobal, On, Off]
        );
        assert_eq!(FavoriteCoverAutoCropPreference::default(), FollowGlobal);
        assert_eq!(FollowGlobal.label(), "全体設定に従う");
        assert_eq!(On.label(), "切り出す");
        assert_eq!(Off.label(), "切り出さない");
        assert_eq!(
            FavoriteEntry::new("new".into(), PathBuf::from(r"C:\new")).cover_auto_crop,
            FollowGlobal
        );
    }

    #[test]
    fn favorite_cover_auto_crop_json_missing_defaults_to_follow_global() {
        for json in [
            r#""C:\\legacy""#,
            r#"{"name":"old","path":"C:\\old"}"#,
            r#"{"name":"old","path":"C:\\old","auto_index_similar":true,"future_field":1}"#,
        ] {
            let entry: FavoriteEntry = serde_json::from_str(json).unwrap();
            assert_eq!(
                entry.cover_auto_crop,
                FavoriteCoverAutoCropPreference::FollowGlobal
            );
        }
    }

    #[test]
    fn favorite_cover_auto_crop_json_roundtrip_all_preferences() {
        for preference in FavoriteCoverAutoCropPreference::all() {
            let mut entry = FavoriteEntry::new("book".into(), PathBuf::from(r"C:\book"));
            entry.auto_index_similar = true;
            entry.cover_auto_crop = *preference;
            entry.idle_prepare_auto_tags = true;
            entry.idle_prepare_captions = true;
            let json = serde_json::to_value(&entry).unwrap();
            assert_eq!(json.as_object().unwrap().len(), 11);
            assert!(json.get("idle_prepare_captions").is_some());
            assert_eq!(
                json["cover_auto_crop"],
                serde_json::to_value(preference).unwrap()
            );

            let restored: FavoriteEntry = serde_json::from_value(json).unwrap();
            assert_eq!(restored.id, entry.id);
            assert_eq!(restored.name, entry.name);
            assert_eq!(restored.path, entry.path);
            assert!(restored.auto_index_similar);
            assert!(restored.idle_prepare_auto_tags);
            assert!(restored.idle_prepare_captions);
            assert_eq!(restored.cover_auto_crop, *preference);
        }
    }

    #[test]
    fn favorite_deserialize_legacy_string() {
        let json = r#""C:\\foo\\bar""#;
        let entry: FavoriteEntry = serde_json::from_str(json).unwrap();
        assert_eq!(entry.name, "bar");
        assert_eq!(entry.path, PathBuf::from(r"C:\foo\bar"));
        assert_eq!(entry.idle_prepare_range, IdlePrepareRange::All);
    }

    #[test]
    fn idle_prepare_favorite_json_roundtrip_and_unknown_days() {
        let old: FavoriteEntry =
            serde_json::from_value(serde_json::json!({"name":"fiction", "path":"Q:/fiction"}))
                .unwrap();
        assert_eq!(old.idle_prepare_range, IdlePrepareRange::All);
        assert!(!old.idle_prepare_auto_tags);
        assert!(!old.idle_prepare_captions);
        for (days, range) in [
            (0, IdlePrepareRange::All),
            (365, IdlePrepareRange::Year),
            (90, IdlePrepareRange::Days90),
            (30, IdlePrepareRange::Days30),
            (7, IdlePrepareRange::Days7),
        ] {
            let mut source = Settings::default();
            let mut favorite = old.clone();
            favorite.idle_prepare_range = range;
            favorite.auto_index_thumbs = true;
            favorite.idle_prepare_auto_tags = true;
            favorite.idle_prepare_captions = true;
            source.idle_prepare_wait_for_gpu = false;
            source.favorites.push(favorite);
            let json = serde_json::to_value(&source).unwrap();
            assert_eq!(json["favorites"][0]["idle_prepare_range"], days);
            let restored: Settings = serde_json::from_value(json).unwrap();
            assert_eq!(restored.favorites[0].idle_prepare_range, range);
            assert!(restored.favorites[0].auto_index_thumbs);
            assert!(restored.favorites[0].idle_prepare_auto_tags);
            assert!(restored.favorites[0].idle_prepare_captions);
            assert!(!restored.idle_prepare_wait_for_gpu);
        }
        for days in [-1, 1, 31, 999] {
            let favorite: FavoriteEntry = serde_json::from_value(serde_json::json!({"name":"fiction", "path":"Q:/fiction", "idle_prepare_range": days})).unwrap();
            assert_eq!(favorite.idle_prepare_range, IdlePrepareRange::Days7);
        }
        let favorite: FavoriteEntry = serde_json::from_value(serde_json::json!({"name":"fiction", "path":"Q:/fiction", "idle_prepare_range": u64::MAX})).unwrap();
        assert_eq!(favorite.idle_prepare_range, IdlePrepareRange::Days7);
    }

    #[test]
    fn idle_prepare_global_defaults_and_sanitize() {
        let mut settings: Settings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(settings.idle_prepare_enabled);
        assert!(settings.idle_prepare_wait_for_gpu);
        assert_eq!(settings.idle_prepare_quiet_minutes, 3);
        assert!(settings.idle_prepare_while_minimized);
        assert!(!settings.idle_prepare_on_battery);
        assert_eq!(settings.idle_prepare_min_free_gb, 20);
        settings.idle_prepare_quiet_minutes = 4;
        settings.idle_prepare_min_free_gb = 21;
        settings.sanitize();
        assert_eq!(settings.idle_prepare_quiet_minutes, 3);
        assert_eq!(settings.idle_prepare_min_free_gb, 20);
    }

    #[test]
    fn favorite_deserialize_new_format() {
        let json = r#"{"name":"My Folder","path":"C:\\foo"}"#;
        let entry: FavoriteEntry = serde_json::from_str(json).unwrap();
        assert_eq!(entry.name, "My Folder");
        assert_eq!(entry.path, PathBuf::from(r"C:\foo"));
    }

    #[test]
    fn favorite_serialize_always_object() {
        let entry = FavoriteEntry::new("Test".to_string(), PathBuf::from(r"C:\test"));
        let json = serde_json::to_string(&entry).unwrap();
        // オブジェクト形式で出力されることを確認
        assert!(json.contains("\"name\""));
        assert!(json.contains("\"path\""));
        assert!(json.contains("\"id\""));
        assert!(json.contains("\"auto_index_structure\""));
        assert!(json.contains("\"auto_index_metadata\""));
        assert!(json.contains("\"auto_index_thumbs\""));
        assert!(json.contains("\"auto_index_similar\""));
    }

    #[test]
    fn favorite_legacy_string_migrates_to_new_uuid() {
        // 旧形式 (文字列のみ) → UUID は nil で deserialize 後、sanitize で発行される
        let json = r#""C:\\foo\\bar""#;
        let entry: FavoriteEntry = serde_json::from_str(json).unwrap();
        assert!(entry.id.is_nil(), "deserialize 時点では nil");
        assert_eq!(entry.name, "bar");
        assert!(!entry.auto_index_structure);
        assert!(!entry.auto_index_metadata);
        assert!(!entry.auto_index_thumbs);
        assert!(!entry.auto_index_similar);
    }

    #[test]
    fn favorite_new_format_defaults_flags_false() {
        let json = r#"{"name":"a","path":"C:\\x"}"#;
        let entry: FavoriteEntry = serde_json::from_str(json).unwrap();
        assert!(entry.id.is_nil(), "id 欠落時は nil (sanitize で発行)");
        assert_eq!(entry.name, "a");
        assert!(!entry.auto_index_structure);
        assert!(!entry.auto_index_metadata);
        assert!(!entry.auto_index_thumbs);
        assert!(!entry.auto_index_similar);
    }

    #[test]
    fn favorite_full_v08_roundtrip() {
        let mut e = FavoriteEntry::new("x".to_string(), PathBuf::from(r"C:\x"));
        e.auto_index_structure = true;
        e.auto_index_metadata = true;
        e.auto_index_thumbs = false;
        e.auto_index_similar = true;
        // Editing an unrelated visible field while the similar toggle is hidden must preserve
        // the saved value for a future release that re-enables the capability.
        e.name = "renamed".to_owned();
        let json = serde_json::to_string(&e).unwrap();
        let back: FavoriteEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, e.id);
        assert_eq!(back.name, "renamed");
        assert!(back.auto_index_structure);
        assert!(back.auto_index_metadata);
        assert!(!back.auto_index_thumbs);
        assert!(back.auto_index_similar);
    }

    #[test]
    fn sanitize_assigns_uuid_to_nil_favorites() {
        let mut s = Settings::default();
        let mut legacy_fav = FavoriteEntry::new("a".to_string(), PathBuf::from(r"C:\a"));
        legacy_fav.id = Uuid::nil();
        s.favorites.push(legacy_fav);
        s.sanitize();
        assert!(
            !s.favorites[0].id.is_nil(),
            "sanitize で UUID が発行されるはず"
        );
    }

    #[test]
    fn smart_folder_fields_are_backward_compatible_when_missing() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.smart_folders.is_empty());
        assert!(settings.show_toolbar_smart_folders);
        assert_eq!(
            settings.toolbar_smart_folders_display,
            ToolbarSectionDisplay::Buttons
        );
        assert!(!settings.toolbar_smart_folders_collapsed);
        assert!(ToolbarSectionId::default_order().contains(&ToolbarSectionId::SmartFolders));
    }

    #[test]
    fn smart_folder_definition_roundtrips() {
        let mut definition = SmartFolderDefinition::new("未整理の本");
        let mut filter = SmartFolderFilter::default();
        filter.name_contains = "sample".into();
        filter.kinds.insert(FacetItemKind::Video);
        filter.extensions.insert("mp4".into());
        filter.ratings = [true, false, true, false, true, false];
        filter.tags.insert("あとで見る".into());
        filter.include_untagged = true;
        let mut rule = SmartFolderRule::new(PathBuf::from(r"C:\Videos"), true, filter);
        rule.enabled = false;
        definition.rules.push(rule);
        definition.grouping = SubfolderExpansionOrder::FolderGrouped;

        let json = serde_json::to_string(&definition).unwrap();
        assert!(!json.contains("\"sort\""));
        assert!(!json.contains("\"view_mode\""));
        let loaded: SmartFolderDefinition = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded, definition);
    }

    #[test]
    fn sanitize_repairs_smart_folder_ids_paths_and_filters() {
        let mut settings = Settings::default();
        let mut first = SmartFolderDefinition::new("  ");
        first.id = Uuid::nil();
        first.rules = vec![
            SmartFolderRule {
                id: Uuid::nil(),
                source: PathBuf::from(r"C:\Books"),
                enabled: true,
                include_descendants: true,
                filter: SmartFolderFilter::default(),
            },
            SmartFolderRule {
                id: Uuid::nil(),
                source: PathBuf::from(r"C:\Books"),
                enabled: true,
                include_descendants: false,
                filter: SmartFolderFilter::default(),
            },
            SmartFolderRule {
                id: Uuid::nil(),
                source: PathBuf::new(),
                enabled: true,
                include_descendants: false,
                filter: SmartFolderFilter::default(),
            },
        ];
        first.rules[0].filter.kinds.insert(FacetItemKind::Unknown);
        first.rules[0].filter.extensions.insert(" .MP4 ".into());
        first.rules[0].filter.extensions.insert(" . ".into());
        first.rules[0].filter.tags.insert(" あとで見る ".into());
        first.rules[0].filter.tags.insert(" ".into());
        first.rules[0].filter.ratings = [false; 6];
        first.rules[0].filter.date_preset = Some(FacetDatePreset::CustomDays(0));
        let mut second = SmartFolderDefinition::new("two");
        second.id = Uuid::nil();
        settings.smart_folders = vec![first, second];

        settings.sanitize();

        let first = &settings.smart_folders[0];
        assert!(!first.id.is_nil());
        assert_ne!(first.id, settings.smart_folders[1].id);
        assert_eq!(first.name, "スマートフォルダ 1");
        assert_eq!(first.rules.len(), 2);
        assert!(!first.rules[0].id.is_nil());
        assert_ne!(first.rules[0].id, first.rules[1].id);
        assert!(
            !first.rules[0]
                .filter
                .kinds
                .contains(&FacetItemKind::Unknown)
        );
        assert_eq!(
            first.rules[0]
                .filter
                .extensions
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
            ["mp4"]
        );
        assert_eq!(
            first.rules[0]
                .filter
                .tags
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
            ["あとで見る"]
        );
        assert_eq!(first.rules[0].filter.ratings, [true; 6]);
        assert_eq!(
            first.rules[0].filter.date_preset,
            Some(FacetDatePreset::CustomDays(1))
        );
    }

    #[test]
    fn facet_date_custom_days_and_calendar_range_use_local_dates() {
        let now = unix_now_secs();
        assert!(FacetDatePreset::CustomDays(3).matches_mtime(now, now));
        assert!(
            !FacetDatePreset::CustomDays(3).matches_mtime(now.saturating_sub(10 * 86_400), now)
        );

        let today = local_calendar_date_from_unix(now);
        assert!(
            FacetDatePreset::Range {
                start: Some(today),
                end: Some(today),
            }
            .matches_mtime(now, now)
        );
        assert!(
            !FacetDatePreset::Range {
                start: None,
                end: Some(FacetCalendarDate::new(1970, 1, 1)),
            }
            .matches_mtime(now, now)
        );
    }

    #[test]
    fn facet_size_ranges_convert_units_and_keep_existing_boundaries() {
        const KIB: u64 = 1024;
        const MIB: u64 = 1024 * 1024;
        const GIB: u64 = 1024 * 1024 * 1024;

        assert_eq!(FacetSizeValue::new(7, FacetSizeUnit::KB).bytes(), 7 * KIB);
        assert_eq!(FacetSizeValue::new(7, FacetSizeUnit::MB).bytes(), 7 * MIB);
        assert_eq!(FacetSizeValue::new(7, FacetSizeUnit::GB).bytes(), 7 * GIB);

        assert_eq!(
            FacetSizePreset::Range {
                min: Some(FacetSizeValue::new(100, FacetSizeUnit::KB)),
                max: None,
            }
            .range_bytes(),
            (100 * KIB, None)
        );
        assert_eq!(
            FacetSizePreset::Range {
                min: None,
                max: Some(FacetSizeValue::new(2, FacetSizeUnit::MB)),
            }
            .range_bytes(),
            (0, Some(2 * MIB))
        );
        assert_eq!(
            FacetSizePreset::Range {
                min: Some(FacetSizeValue::new(100, FacetSizeUnit::KB)),
                max: Some(FacetSizeValue::new(2, FacetSizeUnit::MB)),
            }
            .range_bytes(),
            (100 * KIB, Some(2 * MIB))
        );

        let reversed = FacetSizePreset::Range {
            min: Some(FacetSizeValue::new(2, FacetSizeUnit::GB)),
            max: Some(FacetSizeValue::new(512, FacetSizeUnit::MB)),
        };
        assert_eq!(reversed.range_bytes(), (512 * MIB, Some(2 * GIB)));
        assert_eq!(
            reversed.sanitized(),
            FacetSizePreset::Range {
                min: Some(FacetSizeValue::new(512, FacetSizeUnit::MB)),
                max: Some(FacetSizeValue::new(2, FacetSizeUnit::GB)),
            }
        );

        assert_eq!(FacetSizePreset::Under1MiB.range_bytes(), (0, Some(MIB)));
        assert_eq!(
            FacetSizePreset::MiB1To10.range_bytes(),
            (MIB, Some(10 * MIB))
        );
        assert_eq!(
            FacetSizePreset::MiB10To100.range_bytes(),
            (10 * MIB, Some(100 * MIB))
        );
        assert_eq!(FacetSizePreset::Over100MiB.range_bytes(), (100 * MIB, None));
    }

    #[test]
    fn facet_date_sanitize_clamps_values_and_orders_range() {
        assert_eq!(
            FacetDatePreset::CustomDays(0).sanitized(),
            FacetDatePreset::CustomDays(1)
        );
        assert_eq!(
            FacetDatePreset::Range {
                start: Some(FacetCalendarDate {
                    year: 2026,
                    month: 13,
                    day: 99,
                }),
                end: Some(FacetCalendarDate::new(2025, 1, 1)),
            }
            .sanitized(),
            FacetDatePreset::Range {
                start: Some(FacetCalendarDate::new(2025, 1, 1)),
                end: Some(FacetCalendarDate::new(2026, 12, 31)),
            }
        );
    }

    // -- ThumbAspect --

    #[test]
    fn thumb_aspect_height_ratio() {
        let eps = 1e-6;
        assert!((ThumbAspect::Square.height_ratio() - 1.0).abs() < eps);
        assert!((ThumbAspect::Landscape16x9.height_ratio() - 9.0 / 16.0).abs() < eps);
        assert!((ThumbAspect::Landscape3x2.height_ratio() - 2.0 / 3.0).abs() < eps);
        assert!((ThumbAspect::Landscape4x3.height_ratio() - 3.0 / 4.0).abs() < eps);
        assert!((ThumbAspect::Portrait3x4.height_ratio() - 4.0 / 3.0).abs() < eps);
        assert!((ThumbAspect::Portrait2x3.height_ratio() - 3.0 / 2.0).abs() < eps);
        assert!((ThumbAspect::Portrait9x16.height_ratio() - 16.0 / 9.0).abs() < eps);
    }

    #[test]
    fn thumb_aspect_all_has_all_variants() {
        assert_eq!(ThumbAspect::all().len(), 7);
    }

    // -- IndexerSpeedProfile (v0.8.0) --

    #[test]
    fn indexer_speed_profile_io_permits() {
        assert_eq!(IndexerSpeedProfile::Low.io_permits(), 1);
        assert_eq!(IndexerSpeedProfile::Medium.io_permits(), 2);
        assert_eq!(IndexerSpeedProfile::High.io_permits(), 4);
    }

    #[test]
    fn indexer_speed_profile_default_is_low() {
        // HDD 環境で UI 応答性を優先するため、既定は 1 permit (Low)。
        // SSD/NVMe 向けに Medium/High を選べる。
        assert_eq!(IndexerSpeedProfile::default(), IndexerSpeedProfile::Low);
    }

    #[test]
    fn indexer_speed_profile_all_has_three_variants() {
        assert_eq!(IndexerSpeedProfile::all().len(), 3);
    }

    #[test]
    fn indexer_speed_profile_roundtrip_serde() {
        for p in IndexerSpeedProfile::all() {
            let json = serde_json::to_string(p).unwrap();
            let back: IndexerSpeedProfile = serde_json::from_str(&json).unwrap();
            assert_eq!(back, *p);
        }
    }

    #[test]
    fn vst3_chain_slots_default_when_missing() {
        let loaded: Settings = serde_json::from_str("{}").unwrap();
        assert!(loaded.vst3_chain_slots.slots.iter().all(Option::is_none));
        assert_eq!(loaded.vst3_panel_pos, None);
    }

    #[test]
    fn vst3_chain_slots_roundtrip() {
        let mut settings = Settings::default();
        settings.vst3_panel_pos = Some([123.0, 456.0]);
        settings.vst3_chain_slots.slots[0] = Some(Vst3ChainPresetSlot {
            name: "Mix".to_string(),
            plugins: vec![Vst3PluginEntry {
                path: r"C:\VST3\Test.vst3".to_string(),
                bypass: true,
                state: Some(std::sync::Arc::from("state")),
                user_hidden: true,
                gui_pos: Some((12, 34)),
                gui_size: Some((640, 480)),
            }],
            gui_visible: false,
            video_compact: true,
        });

        let json = serde_json::to_string(&settings).unwrap();
        let loaded: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.vst3_panel_pos, Some([123.0, 456.0]));
        let slot = loaded.vst3_chain_slots.slots[0].as_ref().unwrap();
        assert_eq!(slot.name, "Mix");
        assert!(!slot.gui_visible);
        assert!(slot.video_compact);
        assert_eq!(slot.plugins.len(), 1);
        assert_eq!(slot.plugins[0].path, r"C:\VST3\Test.vst3");
        assert!(slot.plugins[0].bypass);
        assert_eq!(slot.plugins[0].state.as_deref(), Some("state"));
        assert_eq!(slot.plugins[0].gui_pos, Some((12, 34)));
        assert_eq!(slot.plugins[0].gui_size, Some((640, 480)));
    }

    // -- SortOrder --

    #[test]
    fn sort_order_compare_filename() {
        let ord = SortOrder::FileName;
        let result = ord.compare("Bbb.jpg", 0, "aaa.jpg", 0, |s: &str| s.to_string());
        assert_eq!(result, std::cmp::Ordering::Greater); // "bbb" > "aaa"
    }

    #[test]
    fn sort_order_serde_names_preserve_existing_ascending_values() {
        assert_eq!(
            serde_json::to_string(&SortOrder::FileName).unwrap(),
            "\"FileName\""
        );
        assert_eq!(
            serde_json::to_string(&SortOrder::Numeric).unwrap(),
            "\"Numeric\""
        );
        assert_eq!(
            serde_json::to_string(&SortOrder::FileNameDesc).unwrap(),
            "\"FileNameDesc\""
        );
        assert_eq!(
            serde_json::to_string(&SortOrder::NumericDesc).unwrap(),
            "\"NumericDesc\""
        );
        assert_eq!(
            serde_json::to_string(&SortOrder::RatingAsc).unwrap(),
            "\"RatingAsc\""
        );
        assert_eq!(
            serde_json::to_string(&SortOrder::RatingDesc).unwrap(),
            "\"RatingDesc\""
        );
    }

    #[test]
    fn name_and_numeric_desc_reverse_only_the_primary_key() {
        let metadata = ListingSortMetadata::new(0, None);

        let two = SortOrder::NumericDesc.name_key("page2.jpg");
        let ten = SortOrder::NumericDesc.name_key("page10.jpg");
        assert_eq!(
            SortOrder::NumericDesc.compare_listing_keys(&two, metadata, &ten, metadata),
            std::cmp::Ordering::Greater,
            "descending numeric primary key must put page10 before page2"
        );

        let delimited = SortOrder::NumericDesc.name_key("#2.jpg");
        let plain = SortOrder::NumericDesc.name_key("2.jpg");
        assert_eq!(
            delimited.compare_natural_primary(&plain),
            std::cmp::Ordering::Equal,
            "numeric comparison must continue to ignore delimiters"
        );
        assert_eq!(
            SortOrder::NumericDesc.compare_listing_keys(&delimited, metadata, &plain, metadata),
            delimited.compare_file_name(&plain),
            "equal descending numeric keys must retain an ascending filename tie-break"
        );

        let alpha = SortOrder::FileNameDesc.name_key("alpha.jpg");
        let beta = SortOrder::FileNameDesc.name_key("beta.jpg");
        assert_eq!(
            SortOrder::FileNameDesc.compare_listing_keys(&alpha, metadata, &beta, metadata),
            std::cmp::Ordering::Greater
        );
    }

    #[test]
    fn list_name_numeric_and_date_labels_match_folder_tree() {
        let pairs = [
            (SortOrder::FileName, FolderTreeSortOrder::NameAsc),
            (SortOrder::FileNameDesc, FolderTreeSortOrder::NameDesc),
            (SortOrder::Numeric, FolderTreeSortOrder::NumericAsc),
            (SortOrder::NumericDesc, FolderTreeSortOrder::NumericDesc),
            (SortOrder::DateAsc, FolderTreeSortOrder::DateAsc),
            (SortOrder::DateDesc, FolderTreeSortOrder::DateDesc),
        ];
        for (list, tree) in pairs {
            assert_eq!(list.label(), tree.label());
            assert_eq!(list.short_label(), tree.short_label());
        }
        assert!(SortOrder::Numeric.description().contains("区切りを無視"));
        assert!(
            SortOrder::NumericDesc
                .description()
                .contains("区切りを無視")
        );
    }
    #[cfg(windows)]
    #[test]
    fn sort_order_compare_precomputed_name_keys() {
        let a = SortOrder::FileName.name_key("file2.jpg");
        let b = SortOrder::FileName.name_key("file10.jpg");
        assert_eq!(
            SortOrder::FileName.compare_name_keys(&a, 0, &b, 0),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn sort_order_compare_date() {
        assert_eq!(
            SortOrder::DateAsc.compare("a", 100, "b", 200, |s: &str| s.to_string()),
            std::cmp::Ordering::Less
        );
        assert_eq!(
            SortOrder::DateDesc.compare("a", 100, "b", 200, |s: &str| s.to_string()),
            std::cmp::Ordering::Greater
        );
    }

    /// 日付ソートで mtime が同じ場合はファイル名昇順で安定化する
    /// (mtime_secs は秒精度なので同一秒の衝突は実際に起きる)。
    #[test]
    fn sort_order_compare_date_tiebreak_by_name() {
        let key = |s: &str| s.to_string();
        assert_eq!(
            SortOrder::DateAsc.compare("Bbb", 100, "aaa", 100, key),
            std::cmp::Ordering::Greater,
            "DateAsc 同 mtime: 名前昇順で並ぶべき (Bbb > aaa)"
        );
        assert_eq!(
            SortOrder::DateDesc.compare("Bbb", 100, "aaa", 100, key),
            std::cmp::Ordering::Greater,
            "DateDesc 同 mtime でも名前昇順 (= 新しいもの優先で揃え、同 mtime は名前順)"
        );
    }

    #[test]
    fn size_sort_keeps_unknown_last_in_both_directions_and_ties_by_name() {
        let rows = [
            ("unknown-b", ListingSortMetadata::new(0, None)),
            ("ten", ListingSortMetadata::new(0, Some(10))),
            ("zero-b", ListingSortMetadata::new(0, Some(0))),
            ("zero-a", ListingSortMetadata::new(0, Some(0))),
            ("unknown-a", ListingSortMetadata::new(0, None)),
        ];
        let sorted = |order: SortOrder| {
            let mut rows = rows;
            rows.sort_by(|(a_name, a_meta), (b_name, b_meta)| {
                let a_key = order.name_key(a_name);
                let b_key = order.name_key(b_name);
                order.compare_listing_keys(&a_key, *a_meta, &b_key, *b_meta)
            });
            rows.map(|(name, _)| name)
        };
        assert_eq!(
            sorted(SortOrder::SizeAsc),
            ["zero-a", "zero-b", "ten", "unknown-a", "unknown-b"]
        );
        assert_eq!(
            sorted(SortOrder::SizeDesc),
            ["ten", "zero-a", "zero-b", "unknown-a", "unknown-b"]
        );
    }

    #[test]
    fn duration_sort_rounds_milliseconds_and_keeps_all_unknowns_last() {
        assert_eq!(
            ListingDuration::from_seconds(Some(1.2346)),
            ListingDuration::Known(1235)
        );
        assert_eq!(
            ListingDuration::from_seconds(Some(0.0)),
            ListingDuration::Known(0)
        );
        for seconds in [None, Some(-1.0), Some(f64::NAN), Some(f64::INFINITY)] {
            assert_eq!(
                ListingDuration::from_seconds(seconds),
                ListingDuration::Unavailable
            );
        }
        assert_eq!(
            ListingSortMetadata::new(0, None).duration,
            ListingDuration::Missing
        );
        let rows = [
            ("unknown-b", ListingDuration::Missing),
            ("ten", ListingDuration::Known(10000)),
            ("zero-b", ListingDuration::Known(0)),
            ("zero-a", ListingDuration::Known(0)),
            ("unknown-a", ListingDuration::Unavailable),
        ];
        let sorted = |order: SortOrder| {
            let mut rows = rows;
            rows.sort_by(|(a_name, a), (b_name, b)| {
                let a_meta = ListingSortMetadata {
                    duration: *a,
                    ..ListingSortMetadata::new(0, None)
                };
                let b_meta = ListingSortMetadata {
                    duration: *b,
                    ..ListingSortMetadata::new(0, None)
                };
                order.compare_listing_keys(
                    &order.name_key(a_name),
                    a_meta,
                    &order.name_key(b_name),
                    b_meta,
                )
            });
            rows.map(|(name, _)| name)
        };
        assert_eq!(
            sorted(SortOrder::DurationAsc),
            ["zero-a", "zero-b", "ten", "unknown-a", "unknown-b"]
        );
        assert_eq!(
            sorted(SortOrder::DurationDesc),
            ["ten", "zero-a", "zero-b", "unknown-a", "unknown-b"]
        );
    }

    #[test]
    fn page_count_sort_unknowns_last_both_directions_and_name_ties() {
        assert_eq!(
            ListingSortMetadata::new(0, None).page_count,
            ListingPageCount::Missing
        );
        let rows = [
            ("unknown-b", ListingPageCount::Missing),
            ("ten", ListingPageCount::Known(10)),
            ("zero-b", ListingPageCount::Known(0)),
            ("zero-a", ListingPageCount::Known(0)),
            ("unknown-a", ListingPageCount::Unavailable),
        ];
        let sorted = |order: SortOrder| {
            let mut rows = rows;
            rows.sort_by(|(a_name, a), (b_name, b)| {
                order.compare_listing_keys(
                    &order.name_key(a_name),
                    ListingSortMetadata {
                        page_count: *a,
                        ..ListingSortMetadata::new(0, None)
                    },
                    &order.name_key(b_name),
                    ListingSortMetadata {
                        page_count: *b,
                        ..ListingSortMetadata::new(0, None)
                    },
                )
            });
            rows.map(|(name, _)| name)
        };
        assert_eq!(
            sorted(SortOrder::PageCountAsc),
            ["zero-a", "zero-b", "ten", "unknown-a", "unknown-b"]
        );
        assert_eq!(
            sorted(SortOrder::PageCountDesc),
            ["ten", "zero-a", "zero-b", "unknown-a", "unknown-b"]
        );
    }

    #[test]
    fn page_count_wire_and_scan_common_live_or_saved_favorite_sort() {
        for (order, wire) in [
            (SortOrder::PageCountAsc, "PageCountAsc"),
            (SortOrder::PageCountDesc, "PageCountDesc"),
        ] {
            assert_eq!(
                serde_json::to_value(order).unwrap(),
                serde_json::json!(wire)
            );
            assert_eq!(
                serde_json::from_value::<SortOrder>(serde_json::json!(wire)).unwrap(),
                order
            );
            assert_eq!(order.lazy_metric(), Some(LazyMetric::PageCount));
        }
        let mut settings = Settings::default();
        let mut saved = FavoriteViewState::from_settings(&settings);
        assert!(!settings.listing_may_sort_by_page_count([&saved]));
        saved.sort_order = SortOrder::PageCountDesc;
        assert!(settings.listing_may_sort_by_page_count([&saved]));
        saved.sort_order = SortOrder::FileName;
        settings.sort_order = SortOrder::PageCountAsc;
        assert!(settings.listing_may_sort_by_page_count([&saved]));
        settings.favorite_view_overlay = Some(FavoriteViewOverlay {
            favorite_id: Uuid::new_v4(),
            common: FavoriteViewState::from_settings(&settings),
        });
        settings.sort_order = SortOrder::FileName;
        assert!(settings.listing_may_sort_by_page_count([&saved]));
        settings.favorite_view_overlay = None;
        assert!(!settings.listing_may_sort_by_page_count([&saved]));
        settings.sort_order = SortOrder::DurationAsc;
        assert!(!settings.listing_may_sort_by_page_count([&saved]));
    }

    #[test]
    fn page_count_toolbar_migration_only_extends_untouched_defaults_once() {
        let legacy: Vec<_> = SortOrder::all()
            .iter()
            .copied()
            .filter(|sort| sort.lazy_metric() != Some(LazyMetric::PageCount))
            .collect();
        assert_eq!(legacy.len(), 12);
        let mut old: Settings =
            serde_json::from_value(serde_json::json!({ "toolbar_sort_items": legacy })).unwrap();
        assert!(old.migrate_toolbar_sort_page_count_options());
        assert_eq!(old.toolbar_sort_items, SortOrder::all());
        old.toolbar_sort_items = legacy.clone();
        let mut loaded: Settings =
            serde_json::from_value(serde_json::to_value(old).unwrap()).unwrap();
        assert!(!loaded.migrate_toolbar_sort_page_count_options());
        assert_eq!(loaded.toolbar_sort_items, legacy);
        let mut partial = legacy.clone();
        partial.pop();
        for items in [
            vec![],
            vec![SortOrder::FileName],
            partial,
            legacy.into_iter().rev().collect(),
        ] {
            let mut custom: Settings =
                serde_json::from_value(serde_json::json!({ "toolbar_sort_items": items })).unwrap();
            let before = custom.toolbar_sort_items.clone();
            assert!(custom.migrate_toolbar_sort_page_count_options());
            assert_eq!(custom.toolbar_sort_items, before);
        }
    }

    #[test]
    fn page_facet_1036_preset_boundaries_and_labels() {
        use FacetPageCountPreset as P;
        let expected = [
            (P::Upto10, 1, Some(10), "〜10ページ"),
            (P::Pages11To20, 11, Some(20), "11〜20ページ"),
            (P::Pages21To50, 21, Some(50), "21〜50ページ"),
            (P::Pages51To100, 51, Some(100), "51〜100ページ"),
            (P::Pages101To200, 101, Some(200), "101〜200ページ"),
            (P::Over200, 201, None, "201ページ以上"),
        ];
        assert_eq!(P::all(), expected.map(|(preset, ..)| preset));
        for (preset, min, max, label) in expected {
            assert_eq!(preset.range_pages(), (min, max));
            assert_eq!(preset.label(), label);
            assert!(preset.is_effective());
            assert!(!preset.matches_pages(0));
            assert!(!preset.matches_pages(min - 1));
            assert!(preset.matches_pages(min));
            if let Some(max) = max {
                assert!(preset.matches_pages(max));
                assert!(!preset.matches_pages(max + 1));
            } else {
                assert!(preset.matches_pages(u32::MAX));
            }
            assert_eq!(
                serde_json::from_str::<P>(&serde_json::to_string(&preset).unwrap()).unwrap(),
                preset
            );
        }
        for pages in 1..=201 {
            assert_eq!(
                P::all()
                    .iter()
                    .filter(|preset| preset.matches_pages(pages))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn page_facet_1036_ranges_sanitize_activity_and_wire_compatibility() {
        use FacetPageCountPreset as P;
        for (min, max, expected_min, expected_max, label, active) in [
            (
                Some(100),
                Some(21),
                Some(21),
                Some(100),
                "21〜100ページ",
                true,
            ),
            (Some(21), None, Some(21), None, "21ページ以上", true),
            (None, Some(20), None, Some(20), "20ページ以下", true),
            (Some(0), Some(20), None, Some(20), "20ページ以下", true),
            (Some(21), Some(0), Some(21), None, "21ページ以上", true),
            (Some(1), Some(1), Some(1), Some(1), "1〜1ページ", true),
            (Some(0), Some(0), None, None, "範囲指定", false),
            (None, None, None, None, "範囲指定", false),
        ] {
            let preset = P::Range { min, max };
            let sanitized = P::Range {
                min: expected_min,
                max: expected_max,
            };
            assert_eq!(preset.sanitized(), sanitized);
            assert_eq!(preset.label(), label);
            assert_eq!(preset.is_effective(), active);
            assert!(!preset.matches_pages(0));
            let lower = expected_min.unwrap_or(1);
            assert!(preset.matches_pages(lower));
            if lower > 1 {
                assert!(!preset.matches_pages(lower - 1));
            }
            if let Some(upper) = expected_max {
                assert!(preset.matches_pages(upper));
                assert!(!preset.matches_pages(upper + 1));
            }
            let mut settings = Settings {
                facet_filter: FacetFilter {
                    page_count_preset: Some(preset),
                    ..Default::default()
                },
                ..Default::default()
            };
            assert_eq!(settings.facet_filter.is_active(), active);
            settings.sanitize();
            assert_eq!(settings.facet_filter.page_count_preset, Some(sanitized));
            let wire = serde_json::to_string(&settings.facet_filter).unwrap();
            assert_eq!(
                serde_json::from_str::<FacetFilter>(&wire).unwrap(),
                settings.facet_filter
            );
            settings.facet_filter.clear();
            assert_eq!(settings.facet_filter.page_count_preset, None);
            assert!(!settings.facet_filter.is_active());
        }
        let legacy: FacetFilter =
            serde_json::from_str(r#"{"duration_preset":"Minutes1To10"}"#).unwrap();
        assert_eq!(legacy.page_count_preset, None);
        #[derive(serde::Deserialize)]
        struct PreviousFacetFilter {
            duration_preset: Option<FacetDurationPreset>,
        }
        for preset in P::all().iter().copied().chain([P::Range {
            min: Some(21),
            max: Some(100),
        }]) {
            let filter = FacetFilter {
                page_count_preset: Some(preset),
                ..legacy.clone()
            };
            let previous: PreviousFacetFilter =
                serde_json::from_str(&serde_json::to_string(&filter).unwrap()).unwrap();
            assert_eq!(previous.duration_preset, legacy.duration_preset);
        }
        assert!(
            P::Range {
                min: Some(u32::MAX),
                max: None
            }
            .matches_pages(u32::MAX)
        );
    }

    #[test]
    fn page_facet_1036_toolbar_migrates_only_untouched_defaults_once() {
        let defaults = default_toolbar_facet_filter_items();
        let duration_index = defaults
            .iter()
            .position(|item| *item == ToolbarFacetFilterItem::Duration)
            .unwrap();
        assert_eq!(
            defaults[duration_index + 1],
            ToolbarFacetFilterItem::PageCount
        );
        assert!(Settings::default().toolbar_facet_page_count_options_migrated);
        let legacy: Vec<_> = defaults
            .iter()
            .copied()
            .filter(|item| *item != ToolbarFacetFilterItem::PageCount)
            .collect();
        for stashed in [false, true] {
            let mut settings: Settings = serde_json::from_value(serde_json::json!({
                "toolbar_facet_filter_items": legacy,
                "toolbar_facet_duration_options_migrated": true,
            }))
            .unwrap();
            assert!(!settings.toolbar_facet_page_count_options_migrated);
            if stashed {
                settings.stash_toolbar_name_filter_for_persist();
            }
            let stash = settings.toolbar_facet_name_filter_index_stash;
            assert!(settings.migrate_toolbar_facet_page_count_options());
            assert_eq!(settings.toolbar_facet_name_filter_index_stash, stash);
            settings.sanitize();
            assert_eq!(settings.toolbar_facet_filter_items, defaults);
            settings.toolbar_facet_filter_items = legacy.clone();
            assert!(!settings.migrate_toolbar_facet_page_count_options());
            assert_eq!(settings.toolbar_facet_filter_items, legacy);
        }
        for items in [
            vec![],
            vec![ToolbarFacetFilterItem::Size],
            legacy.iter().copied().rev().collect(),
            legacy
                .iter()
                .copied()
                .filter(|item| *item != ToolbarFacetFilterItem::NameFilter)
                .collect(),
        ] {
            let mut settings = Settings {
                toolbar_facet_filter_items: items.clone(),
                toolbar_facet_page_count_options_migrated: false,
                ..Default::default()
            };
            settings.stash_toolbar_name_filter_for_persist();
            apply_load_time_migrations(&mut settings);
            assert!(settings.toolbar_facet_page_count_options_migrated);
            assert_eq!(settings.toolbar_facet_filter_items, items);
        }
        let mut shared: Settings = serde_json::from_value(serde_json::json!({
            "toolbar_facet_filter_items": legacy,
            "toolbar_facet_duration_options_migrated": true,
        }))
        .unwrap();
        apply_load_time_migrations(&mut shared);
        assert_eq!(shared.toolbar_facet_filter_items, defaults);
        #[derive(Debug, PartialEq, serde::Deserialize)]
        enum PreviousToolbarFacetFilterItem {
            Duration,
            #[serde(other)]
            Unknown,
        }
        assert_eq!(
            serde_json::from_str::<Vec<PreviousToolbarFacetFilterItem>>(
                r#"["Duration","PageCount"]"#
            )
            .unwrap(),
            vec![
                PreviousToolbarFacetFilterItem::Duration,
                PreviousToolbarFacetFilterItem::Unknown
            ]
        );
    }

    #[test]
    fn page_facet_1036_preferences_ok_carries_live_marker_list_and_filter() {
        let mut draft = Settings::default();
        let mut live = Settings {
            toolbar_facet_filter_items: vec![
                ToolbarFacetFilterItem::PageCount,
                ToolbarFacetFilterItem::Duration,
            ],
            toolbar_facet_page_count_options_migrated: false,
            facet_filter: FacetFilter {
                page_count_preset: Some(FacetPageCountPreset::Over200),
                ..Default::default()
            },
            ..Default::default()
        };
        draft.overwrite_non_preferences_from(&mut live);
        assert!(!draft.toolbar_facet_page_count_options_migrated);
        assert_eq!(
            draft.toolbar_facet_filter_items,
            [
                ToolbarFacetFilterItem::PageCount,
                ToolbarFacetFilterItem::Duration
            ]
        );
        assert_eq!(
            draft.facet_filter.page_count_preset,
            Some(FacetPageCountPreset::Over200)
        );
    }

    #[test]
    fn duration_presets_boundaries_ranges_and_legacy_json() {
        for (preset, min, max) in [
            (FacetDurationPreset::Under1Minute, 0, Some(60)),
            (FacetDurationPreset::Minutes1To10, 60, Some(600)),
            (FacetDurationPreset::Minutes10To60, 600, Some(3600)),
            (FacetDurationPreset::Over60Minutes, 3600, None),
        ] {
            assert_eq!(preset.range_seconds(), (min, max));
            assert!(preset.matches_seconds(min as f64));
            assert!(!preset.matches_seconds(min as f64 - 0.001));
            if let Some(max) = max {
                assert!(preset.matches_seconds(max as f64 - 0.001));
                assert!(!preset.matches_seconds(max as f64));
            }
            assert!(!preset.matches_seconds(f64::NAN));
            assert!(!preset.matches_seconds(f64::INFINITY));
        }
        let reversed = FacetDurationPreset::Range {
            min: Some(10),
            max: Some(1),
        };
        assert_eq!(
            reversed.sanitized(),
            FacetDurationPreset::Range {
                min: Some(1),
                max: Some(10)
            }
        );
        assert_eq!(reversed.range_seconds(), (60, Some(600)));
        let empty = FacetDurationPreset::Range {
            min: None,
            max: None,
        };
        assert!(!empty.is_effective());
        let mut filter: FacetFilter = serde_json::from_str("{}").unwrap();
        assert_eq!(filter.duration_preset, None);
        filter.duration_preset = Some(empty);
        assert!(!filter.is_active());
        filter.duration_preset = Some(reversed);
        assert!(filter.is_active());
        assert_eq!(
            serde_json::from_str::<FacetFilter>(&serde_json::to_string(&filter).unwrap()).unwrap(),
            filter
        );
        #[derive(serde::Deserialize)]
        struct OldFacetFilter {
            #[serde(default)]
            size_preset: Option<FacetSizePreset>,
        }
        let old = serde_json::from_str::<OldFacetFilter>(&serde_json::to_string(&filter).unwrap())
            .unwrap();
        assert_eq!(
            old.size_preset, None,
            "old readers ignore the new duration field"
        );
        let mut settings = Settings {
            facet_filter: filter,
            ..Default::default()
        };
        settings.sanitize();
        assert_eq!(
            settings.facet_filter.duration_preset,
            Some(reversed.sanitized())
        );
        assert_eq!(
            FacetDurationPreset::Range {
                min: None,
                max: Some(1)
            }
            .range_seconds(),
            (0, Some(60))
        );
        assert_eq!(
            FacetDurationPreset::Range {
                min: Some(u32::MAX),
                max: None
            }
            .range_seconds(),
            (u64::from(u32::MAX) * 60, None)
        );
    }

    #[test]
    fn duration_sort_wire_and_candidate_allowlists() {
        assert_eq!(SortOrder::all().len(), 14);
        for &order in SortOrder::all() {
            let wire = serde_json::to_string(&order).unwrap();
            assert_eq!(serde_json::from_str::<SortOrder>(&wire).unwrap(), order);
            let settings = Settings {
                sort_order: order,
                ..Default::default()
            };
            let favorite = FavoriteViewState::from_settings(&settings);
            let favorite_wire = serde_json::to_string(&favorite).unwrap();
            assert_eq!(
                serde_json::from_str::<FavoriteViewState>(&favorite_wire).unwrap(),
                favorite
            );
            if order.lazy_metric().is_some() {
                assert!(!SortOrder::collection_options().contains(&order));
                assert!(!SortOrder::folder_thumb_options().contains(&order));
            }
        }
        assert_eq!(
            serde_json::to_string(&SortOrder::DurationAsc).unwrap(),
            "\"DurationAsc\""
        );
        assert_eq!(
            serde_json::to_string(&SortOrder::DurationDesc).unwrap(),
            "\"DurationDesc\""
        );
    }

    #[test]
    fn duration_scan_may_be_needed_by_common_live_or_saved_favorite_sort() {
        let mut settings = Settings::default();
        let mut saved = FavoriteViewState::from_settings(&settings);
        assert!(!settings.listing_may_sort_by_duration([&saved]));
        saved.sort_order = SortOrder::DurationDesc;
        assert!(settings.listing_may_sort_by_duration([&saved]));
        saved.sort_order = SortOrder::FileName;
        settings.sort_order = SortOrder::DurationAsc;
        assert!(settings.listing_may_sort_by_duration([&saved]));
        let common = FavoriteViewState::from_settings(&settings);
        settings.favorite_view_overlay = Some(FavoriteViewOverlay {
            favorite_id: Uuid::new_v4(),
            common,
        });
        settings.sort_order = SortOrder::FileName;
        assert!(settings.listing_may_sort_by_duration([&saved]));
        settings.favorite_view_overlay = None;
        assert!(!settings.listing_may_sort_by_duration([&saved]));
    }

    #[test]
    fn duration_toolbar_migration_only_extends_untouched_defaults_once() {
        let legacy = SortOrder::all()
            .iter()
            .copied()
            .filter(|sort| sort.lazy_metric().is_none())
            .collect::<Vec<_>>();
        let mut old: Settings =
            serde_json::from_value(serde_json::json!({ "toolbar_sort_items": legacy })).unwrap();
        assert!(old.migrate_toolbar_sort_duration_options());
        let duration_defaults: Vec<_> = SortOrder::all()
            .iter()
            .copied()
            .filter(|sort| sort.lazy_metric() != Some(LazyMetric::PageCount))
            .collect();
        assert_eq!(old.toolbar_sort_items, duration_defaults);
        old.toolbar_sort_items
            .retain(|sort| sort.lazy_metric().is_none());
        let mut loaded: Settings =
            serde_json::from_value(serde_json::to_value(old).unwrap()).unwrap();
        assert!(!loaded.migrate_toolbar_sort_duration_options());
        assert_eq!(loaded.toolbar_sort_items, legacy);
        for items in [
            vec![],
            vec![SortOrder::FileName],
            legacy.into_iter().rev().collect(),
        ] {
            let mut custom: Settings =
                serde_json::from_value(serde_json::json!({ "toolbar_sort_items": items })).unwrap();
            let before = custom.toolbar_sort_items.clone();
            assert!(custom.migrate_toolbar_sort_duration_options());
            assert_eq!(custom.toolbar_sort_items, before);
        }
    }

    #[test]
    fn duration_facet_toolbar_migration_respects_name_filter_stash_and_customization() {
        let legacy = default_toolbar_facet_filter_items()
            .into_iter()
            .filter(|item| {
                !matches!(
                    item,
                    ToolbarFacetFilterItem::Duration | ToolbarFacetFilterItem::PageCount
                )
            })
            .collect::<Vec<_>>();
        let mut old: Settings =
            serde_json::from_value(serde_json::json!({ "toolbar_facet_filter_items": legacy }))
                .unwrap();
        old.stash_toolbar_name_filter_for_persist();
        assert!(old.migrate_toolbar_facet_duration_options());
        old.sanitize();
        assert_eq!(
            old.toolbar_facet_filter_items,
            default_toolbar_facet_filter_items()
        );
        old.toolbar_facet_filter_items.retain(|item| {
            !matches!(
                item,
                ToolbarFacetFilterItem::Duration | ToolbarFacetFilterItem::PageCount
            )
        });
        assert!(!old.migrate_toolbar_facet_duration_options());
        assert_eq!(old.toolbar_facet_filter_items, legacy);
        for items in [
            vec![],
            vec![ToolbarFacetFilterItem::Size],
            legacy.into_iter().rev().collect(),
        ] {
            let mut custom = Settings {
                toolbar_facet_filter_items: items.clone(),
                toolbar_facet_duration_options_migrated: false,
                ..Default::default()
            };
            custom.stash_toolbar_name_filter_for_persist();
            assert!(custom.migrate_toolbar_facet_duration_options());
            custom.sanitize();
            assert_eq!(custom.toolbar_facet_filter_items, items);
        }
    }

    #[test]
    #[should_panic(expected = "size list sort requires compare_listing_keys")]
    fn legacy_name_comparator_rejects_size_sort_in_debug_tests() {
        let a = SortOrder::SizeAsc.name_key("a.jpg");
        let b = SortOrder::SizeAsc.name_key("b.jpg");
        let _ = SortOrder::SizeAsc.compare_name_keys(&a, 0, &b, 0);
    }

    #[test]
    fn legacy_toolbar_defaults_gain_size_then_desc_once_without_rewriting_custom_choices() {
        let mut defaults: Settings = serde_json::from_value(serde_json::json!({
            "toolbar_sort_items": ["FileName", "Numeric", "DateAsc", "DateDesc"],
            "folder_thumb_sort": "NumericDesc"
        }))
        .unwrap();
        assert!(defaults.migrate_toolbar_sort_size_options());
        assert_eq!(
            defaults.toolbar_sort_items,
            [
                SortOrder::FileName,
                SortOrder::Numeric,
                SortOrder::DateAsc,
                SortOrder::DateDesc,
                SortOrder::SizeAsc,
                SortOrder::SizeDesc,
            ]
        );
        assert!(defaults.migrate_toolbar_sort_name_numeric_desc_options());
        defaults.sanitize();
        assert_eq!(defaults.toolbar_sort_items, SortOrder::collection_options());
        assert!(defaults.toolbar_sort_size_options_migrated);
        assert!(defaults.toolbar_sort_name_numeric_desc_options_migrated);
        assert_eq!(defaults.folder_thumb_sort, SortOrder::FileName);
        assert_eq!(
            SortOrder::folder_thumb_options(),
            [
                SortOrder::FileName,
                SortOrder::Numeric,
                SortOrder::DateAsc,
                SortOrder::DateDesc,
            ]
        );

        // 移行後に降順2候補だけを隠してcanonical6へ戻しても、markerにより復活させない。
        defaults.toolbar_sort_items = vec![
            SortOrder::FileName,
            SortOrder::Numeric,
            SortOrder::DateAsc,
            SortOrder::DateDesc,
            SortOrder::SizeAsc,
            SortOrder::SizeDesc,
        ];
        let mut reloaded: Settings =
            serde_json::from_value(serde_json::to_value(&defaults).unwrap()).unwrap();
        assert!(!reloaded.migrate_toolbar_sort_size_options());
        assert!(!reloaded.migrate_toolbar_sort_name_numeric_desc_options());
        assert_eq!(reloaded.toolbar_sort_items, defaults.toolbar_sort_items);

        // 既にサイズ候補の移行を終え、その2候補を隠した利用者のcanonical4も補完しない。
        let mut hidden_sizes: Settings = serde_json::from_value(serde_json::json!({
            "toolbar_sort_items": ["FileName", "Numeric", "DateAsc", "DateDesc"],
            "toolbar_sort_size_options_migrated": true
        }))
        .unwrap();
        let hidden_sizes_expected = hidden_sizes.toolbar_sort_items.clone();
        assert!(!hidden_sizes.migrate_toolbar_sort_size_options());
        assert!(hidden_sizes.migrate_toolbar_sort_name_numeric_desc_options());
        assert_eq!(hidden_sizes.toolbar_sort_items, hidden_sizes_expected);

        for custom_items in [
            serde_json::json!([]),
            serde_json::json!(["DateDesc", "FileName"]),
            serde_json::json!([
                "Numeric", "FileName", "DateAsc", "DateDesc", "SizeAsc", "SizeDesc"
            ]),
        ] {
            let mut custom: Settings = serde_json::from_value(serde_json::json!({
                "toolbar_sort_items": custom_items
            }))
            .unwrap();
            let expected = custom.toolbar_sort_items.clone();
            assert!(custom.migrate_toolbar_sort_size_options());
            assert!(custom.migrate_toolbar_sort_name_numeric_desc_options());
            custom.sanitize();
            assert_eq!(custom.toolbar_sort_items, expected);
        }

        let current = Settings::default();
        assert!(current.toolbar_sort_name_numeric_desc_options_migrated);
        assert_eq!(current.toolbar_sort_items.len(), 14);
    }

    #[test]
    fn rating_toolbar_migration_only_extends_untouched_eight_options_once() {
        let canonical = SortOrder::collection_options().to_vec();
        let mut old: Settings = serde_json::from_value(serde_json::json!({
            "toolbar_sort_items": canonical
        }))
        .unwrap();
        assert!(old.migrate_toolbar_sort_rating_options());
        let mut rating_defaults = canonical.clone();
        rating_defaults.extend([SortOrder::RatingAsc, SortOrder::RatingDesc]);
        assert_eq!(old.toolbar_sort_items, rating_defaults);
        assert!(!old.migrate_toolbar_sort_rating_options());
        old.toolbar_sort_items.retain(|sort| !sort.is_rating());
        let mut later_hidden: Settings =
            serde_json::from_value(serde_json::to_value(&old).unwrap()).unwrap();
        assert!(!later_hidden.migrate_toolbar_sort_rating_options());
        assert_eq!(
            later_hidden.toolbar_sort_items,
            SortOrder::collection_options()
        );

        for items in [
            vec![],
            vec![SortOrder::FileName],
            canonical.iter().copied().rev().collect(),
            canonical
                .iter()
                .copied()
                .filter(|sort| *sort != SortOrder::DateAsc)
                .collect(),
        ] {
            let mut custom: Settings = serde_json::from_value(serde_json::json!({
                "toolbar_sort_items": items,
            }))
            .unwrap();
            let before = custom.toolbar_sort_items.clone();
            assert!(custom.migrate_toolbar_sort_rating_options());
            assert_eq!(custom.toolbar_sort_items, before);
        }
    }

    #[test]
    fn section207_folder_migration_json_is_once_and_preserves_customization() {
        use ToolbarSectionId as TS;
        let mut old: Settings = serde_json::from_value(serde_json::json!({
            "toolbar_section_order": ["Tags", "Cols", "Tags", "FutureSection"],
            "toolbar_section_new_row": ["Cols"],
            "show_toolbar_sort": true,
            "show_facet_sort": false,
            "show_toolbar_folder": false,
            "show_address_bar_history_nav": false
        }))
        .unwrap();
        assert!(!old.toolbar_folder_section_migrated);
        assert!(old.migrate_toolbar_folder_section());
        assert_eq!(&old.toolbar_section_order[..2], &[TS::Tags, TS::Cols]);
        assert_eq!(
            old.toolbar_section_order.last(),
            Some(&TS::SearchEverything)
        );
        assert_eq!(
            old.toolbar_section_order
                .iter()
                .filter(|&&id| id == TS::Folder)
                .count(),
            1
        );
        assert_eq!(old.toolbar_section_new_row, [TS::Cols, TS::Folder]);
        assert!(!old.show_toolbar_folder);
        assert!(!old.show_address_bar_history_nav);
        assert!(old.show_toolbar_sort);
        assert!(!old.show_facet_sort);
        old.toolbar_section_new_row.retain(|&id| id != TS::Folder);
        old.toolbar_section_order.rotate_right(1);
        let order = old.toolbar_section_order.clone();
        let mut restart: Settings =
            serde_json::from_value(serde_json::to_value(old).unwrap()).unwrap();
        assert!(!restart.migrate_toolbar_folder_section());
        apply_load_time_migrations(&mut restart);
        assert_eq!(restart.toolbar_section_order, order);
        assert_eq!(restart.toolbar_section_new_row, [TS::Cols]);
        let mut empty: Settings = serde_json::from_str("{}").unwrap();
        apply_load_time_migrations(&mut empty);
        assert!(empty.toolbar_folder_section_migrated);
        assert_eq!(empty.toolbar_section_order, TS::default_order());
        assert_eq!(empty.toolbar_section_new_row, [TS::Folder]);
        assert_eq!(Settings::default().toolbar_section_new_row, [TS::Folder]);
    }

    #[test]
    fn section207_folder_migration_db_writes_marker_and_keeps_later_off() {
        let _env = setup_backup_env();
        let dir = crate::data_dir::get();
        let mut old = Settings::default();
        old.toolbar_section_order = ToolbarSectionId::default_order()
            .iter()
            .copied()
            .filter(|&id| id != ToolbarSectionId::Folder)
            .rev()
            .collect();
        old.toolbar_section_new_row = vec![ToolbarSectionId::Tags];
        old.show_toolbar_folder = false;
        old.show_toolbar_sort = true;
        old.show_facet_sort = false;
        let expected_order = old.toolbar_section_order.clone();
        old.save();
        drop(crate::settings_db::SettingsDb::open(&dir).unwrap());
        let db = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
        db.execute(
            "DELETE FROM settings_kv WHERE key = 'toolbar_folder_section_migrated'",
            [],
        )
        .unwrap();
        drop(db);
        reset_backup_state_for_test();
        let mut migrated = Settings::load();
        assert_eq!(
            &migrated.toolbar_section_order[..expected_order.len()],
            expected_order
        );
        assert_eq!(
            migrated.toolbar_section_order.last(),
            Some(&ToolbarSectionId::Folder)
        );
        assert_eq!(
            migrated.toolbar_section_new_row,
            [ToolbarSectionId::Tags, ToolbarSectionId::Folder]
        );
        let persisted = crate::settings_db::SettingsDb::open(&dir)
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert!(persisted.toolbar_folder_section_migrated);
        assert_eq!(
            persisted.toolbar_section_new_row,
            migrated.toolbar_section_new_row
        );
        migrated
            .toolbar_section_new_row
            .retain(|&id| id != ToolbarSectionId::Folder);
        migrated.toolbar_section_order.rotate_right(1);
        migrated.save();
        reset_backup_state_for_test();
        let restart = Settings::load();
        assert_eq!(restart.toolbar_section_new_row, [ToolbarSectionId::Tags]);
        assert_eq!(
            restart.toolbar_section_order,
            migrated.toolbar_section_order
        );
        assert!(!restart.show_toolbar_folder);
        assert!(restart.show_toolbar_sort);
        assert!(!restart.show_facet_sort);
    }

    #[test]
    fn section207_folder_migration_legacy_json_uses_production_bootstrap() {
        let _env = setup_backup_env();
        let dir = crate::data_dir::get();
        let mut json = serde_json::to_value(Settings::default()).unwrap();
        let object = json.as_object_mut().unwrap();
        object.remove("toolbar_folder_section_migrated");
        object.insert(
            "toolbar_section_order".into(),
            serde_json::json!(["Tags", "Cols"]),
        );
        object.insert("toolbar_section_new_row".into(), serde_json::json!([]));
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();
        let loaded = Settings::load_with_meta();
        assert_eq!(
            loaded.meta.boot_source,
            crate::settings_db::BootSource::MigratedFromJson
        );
        assert_eq!(
            loaded.settings.toolbar_section_order.last(),
            Some(&ToolbarSectionId::SearchEverything)
        );
        assert_eq!(
            loaded.settings.toolbar_section_new_row,
            [ToolbarSectionId::Folder]
        );
        assert!(
            crate::settings_db::SettingsDb::open(&dir)
                .unwrap()
                .load_into_settings()
                .unwrap()
                .toolbar_folder_section_migrated
        );
    }

    // -- CachePolicy --

    #[test]
    fn cache_policy_labels() {
        // 全バリアントにラベルがあることを確認（空でない）
        assert!(!CachePolicy::Off.label().is_empty());
        assert!(!CachePolicy::Auto.label().is_empty());
        assert!(!CachePolicy::Always.label().is_empty());
    }

    // -- Parallelism --

    #[test]
    fn parallelism_manual_min_one() {
        assert_eq!(Parallelism::Manual(0).thread_count(), 1);
        assert_eq!(Parallelism::Manual(1).thread_count(), 1);
        assert_eq!(Parallelism::Manual(4).thread_count(), 4);
    }

    #[test]
    fn parallelism_serde_tagged() {
        let auto: Parallelism = serde_json::from_str(r#"{"mode":"Auto"}"#).unwrap();
        assert_eq!(auto, Parallelism::Auto);

        let manual: Parallelism = serde_json::from_str(r#"{"mode":"Manual","value":4}"#).unwrap();
        assert_eq!(manual, Parallelism::Manual(4));
    }

    // -- add_favorite --

    #[test]
    fn add_favorite_success() {
        let mut s = Settings::default();
        assert!(s.add_favorite("Test".to_string(), PathBuf::from(r"C:\test")));
        assert_eq!(s.favorites.len(), 1);
    }

    #[test]
    fn add_favorite_duplicate() {
        let mut s = Settings::default();
        s.add_favorite("Test".to_string(), PathBuf::from(r"C:\test"));
        assert!(!s.add_favorite("Test2".to_string(), PathBuf::from(r"C:\test")));
        assert_eq!(
            s.try_add_favorite("Test2".to_string(), PathBuf::from(r"C:\test")),
            Err(FavoriteAddError::Duplicate)
        );
        assert_eq!(s.favorites.len(), 1);
    }

    #[test]
    fn add_favorite_max_limit() {
        let mut s = Settings::default();
        for i in 0..MAX_FAVORITES {
            assert!(s.add_favorite(format!("F{i}"), PathBuf::from(format!(r"C:\dir{i}"))));
        }
        assert_eq!(s.favorites.len(), MAX_FAVORITES);
        // 上限を超える追加はできない
        assert!(!s.add_favorite("Overflow".to_string(), PathBuf::from(r"C:\overflow")));
        assert_eq!(
            s.try_add_favorite("Overflow".to_string(), PathBuf::from(r"C:\overflow")),
            Err(FavoriteAddError::LimitReached { max: MAX_FAVORITES })
        );
        assert_eq!(s.favorites.len(), MAX_FAVORITES);
    }

    // -----------------------------------------------------------------
    // Backup / atomic save tests (#1, #2, #3, #4, #5)
    // -----------------------------------------------------------------

    // 旧 BACKUP_TEST_LOCK (= settings.rs ローカル) は Codex P2 v9b 2026-05-14 で
    // 削除。data_dir::set_test_override は process-global なので、settings_db.rs /
    // app/tests.rs と共有の `crate::data_dir::test_override_lock()` に統一する。

    struct BackupTestEnv {
        _tmp: tempfile::TempDir,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for BackupTestEnv {
        fn drop(&mut self) {
            crate::data_dir::set_test_override(None);
            // 後続テストが state を持ち込まないようリセット。
            reset_backup_state_for_test();
        }
    }

    fn setup_backup_env() -> BackupTestEnv {
        let lock = crate::data_dir::test_override_lock();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        crate::data_dir::set_test_override(Some(tmp.path().to_path_buf()));
        reset_backup_state_for_test();
        BackupTestEnv {
            _tmp: tmp,
            _lock: lock,
        }
    }

    fn settings_with_favorite(name: &str) -> Settings {
        let mut s = Settings::default();
        s.add_favorite(name.to_string(), PathBuf::from(format!(r"C:\{name}")));
        s
    }

    #[test]
    fn section1855_default_missing_key_and_live_copy() {
        assert!(!Settings::default().show_grid_edge_buttons);
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(!missing.show_grid_edge_buttons);

        let mut live = Settings::default();
        live.show_grid_edge_buttons = true;
        let mut edited = Settings::default().preferences_snapshot();
        edited.overwrite_non_preferences_from(&mut live);
        assert!(edited.show_grid_edge_buttons);
    }

    #[test]
    fn section1855_settings_save_load_and_missing_db_key() {
        let _env = setup_backup_env();
        let mut settings = Settings::load();
        for visible in [true, false] {
            settings.show_grid_edge_buttons = visible;
            settings.save();
            reset_backup_state_for_test();
            settings = Settings::load();
            assert_eq!(settings.show_grid_edge_buttons, visible);
        }
        let db = rusqlite::Connection::open(crate::data_dir::get().join("settings.db")).unwrap();
        db.execute(
            "DELETE FROM settings_kv WHERE key = 'show_grid_edge_buttons'",
            [],
        )
        .unwrap();
        drop(db);
        reset_backup_state_for_test();
        assert!(!Settings::load().show_grid_edge_buttons);
    }

    fn save_released_toolbar_cols_db(
        dir: &std::path::Path,
        cols: Vec<usize>,
        display: ToolbarSectionDisplay,
    ) {
        let mut old = Settings::default();
        old.toolbar_cols_items = cols;
        old.toolbar_cols_20_options_migrated = false;
        old.toolbar_cols_display = display;
        let db = crate::settings_db::SettingsDb::create_new(dir).unwrap();
        db.save_full(&old).unwrap();
        drop(db);
        // リリース済み DB にはこの新フィールド自体が無い。
        let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
        conn.execute(
            "DELETE FROM settings_kv WHERE key = 'toolbar_cols_20_options_migrated'",
            [],
        )
        .unwrap();
    }

    #[test]
    fn toolbar_cols_20_migrates_released_default_once_and_preserves_later_choice() {
        let _env = setup_backup_env();
        let dir = crate::data_dir::get();
        save_released_toolbar_cols_db(&dir, (1..=10).collect(), ToolbarSectionDisplay::Dropdown);

        let mut loaded = Settings::load_with_meta();
        assert_eq!(
            loaded.meta.boot_source,
            crate::settings_db::BootSource::LoadedExistingDb
        );
        assert_eq!(
            loaded.settings.toolbar_cols_items,
            (1..=20).collect::<Vec<_>>()
        );
        assert!(loaded.settings.toolbar_cols_20_options_migrated);
        let db = crate::settings_db::SettingsDb::open(&dir).unwrap();
        let persisted = db.load_into_settings().unwrap();
        assert_eq!(persisted.toolbar_cols_items, (1..=20).collect::<Vec<_>>());
        assert!(persisted.toolbar_cols_20_options_migrated);
        drop(db);

        // 利用者が追加候補を全部外すと旧既定と同じ配列へ戻るが、印が再移行を防ぐ。
        loaded.settings.toolbar_cols_items = (1..=10).collect();
        loaded.settings.save();
        reset_backup_state_for_test();
        let reloaded = Settings::load();
        assert_eq!(reloaded.toolbar_cols_items, (1..=10).collect::<Vec<_>>());
        assert!(reloaded.toolbar_cols_20_options_migrated);
    }

    #[test]
    fn toolbar_cols_20_migrates_button_display_too() {
        let _env = setup_backup_env();
        let dir = crate::data_dir::get();
        save_released_toolbar_cols_db(&dir, (1..=10).collect(), ToolbarSectionDisplay::Buttons);

        let loaded = Settings::load();
        assert_eq!(loaded.toolbar_cols_display, ToolbarSectionDisplay::Buttons);
        assert_eq!(loaded.toolbar_cols_items, (1..=20).collect::<Vec<_>>());
        assert!(loaded.toolbar_cols_20_options_migrated);
        let persisted = crate::settings_db::SettingsDb::open(&dir)
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert_eq!(
            persisted.toolbar_cols_display,
            ToolbarSectionDisplay::Buttons
        );
        assert_eq!(persisted.toolbar_cols_items, (1..=20).collect::<Vec<_>>());
        assert!(persisted.toolbar_cols_20_options_migrated);
    }

    #[test]
    fn toolbar_cols_20_leaves_custom_subset_untouched_and_marks_it_done() {
        let _env = setup_backup_env();
        let dir = crate::data_dir::get();
        save_released_toolbar_cols_db(&dir, vec![1, 4, 10], ToolbarSectionDisplay::Dropdown);
        let loaded = Settings::load();
        assert_eq!(loaded.toolbar_cols_items, vec![1, 4, 10]);
        assert!(loaded.toolbar_cols_20_options_migrated);
        let persisted = crate::settings_db::SettingsDb::open(&dir)
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert_eq!(persisted.toolbar_cols_items, vec![1, 4, 10]);
        assert!(persisted.toolbar_cols_20_options_migrated);
    }

    #[test]
    fn toolbar_cols_20_clean_install_starts_complete() {
        let _env = setup_backup_env();
        let loaded = Settings::load_with_meta();
        assert_eq!(
            loaded.meta.boot_source,
            crate::settings_db::BootSource::CleanInstall
        );
        assert_eq!(
            loaded.settings.toolbar_cols_items,
            (1..=20).collect::<Vec<_>>()
        );
        assert!(loaded.settings.toolbar_cols_20_options_migrated);
        let persisted = crate::settings_db::SettingsDb::open(&crate::data_dir::get())
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert!(persisted.toolbar_cols_20_options_migrated);
    }

    #[test]
    fn toolbar_cols_20_migrates_released_json_in_portable_data_dir() {
        let _env = setup_backup_env();
        let dir = crate::data_dir::get();
        let mut old = Settings::default();
        old.toolbar_cols_items = (1..=10).collect();
        let mut json = serde_json::to_value(old).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("toolbar_cols_20_options_migrated");
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();
        let loaded = Settings::load_with_meta();
        assert_eq!(
            loaded.meta.boot_source,
            crate::settings_db::BootSource::MigratedFromJson
        );
        assert_eq!(
            loaded.settings.toolbar_cols_items,
            (1..=20).collect::<Vec<_>>()
        );
        assert!(loaded.settings.toolbar_cols_20_options_migrated);
        assert_eq!(
            crate::settings_db::SettingsDb::open(&dir)
                .unwrap()
                .load_into_settings()
                .unwrap()
                .toolbar_cols_items,
            (1..=20).collect::<Vec<_>>()
        );
    }

    #[test]
    fn toolbar_cols_20_migrates_after_db_backup_recovery() {
        let _env = setup_backup_env();
        let dir = crate::data_dir::get();
        save_released_toolbar_cols_db(&dir, (1..=10).collect(), ToolbarSectionDisplay::Dropdown);
        let db = crate::settings_db::SettingsDb::open(&dir).unwrap();
        db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        drop(db);
        std::fs::remove_file(dir.join("settings.db")).unwrap();
        std::fs::write(dir.join("settings.db"), b"GARBAGE-NOT-A-SQLITE-DB-CONTENT").unwrap();
        let _ = std::fs::remove_file(dir.join("settings.db-wal"));
        let _ = std::fs::remove_file(dir.join("settings.db-shm"));
        let loaded = Settings::load_with_meta();
        assert_eq!(
            loaded.meta.boot_source,
            crate::settings_db::BootSource::RestoredFromDbBackup
        );
        assert_eq!(
            loaded.settings.toolbar_cols_items,
            (1..=20).collect::<Vec<_>>()
        );
        assert!(loaded.settings.toolbar_cols_20_options_migrated);
        let persisted = crate::settings_db::SettingsDb::open(&dir)
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert_eq!(persisted.toolbar_cols_items, (1..=20).collect::<Vec<_>>());
        assert!(persisted.toolbar_cols_20_options_migrated);
    }

    #[test]
    fn toolbar_name_numeric_desc_migration_is_persisted_once_in_settings_db() {
        let _env = setup_backup_env();
        let canonical_six = vec![
            SortOrder::FileName,
            SortOrder::Numeric,
            SortOrder::DateAsc,
            SortOrder::DateDesc,
            SortOrder::SizeAsc,
            SortOrder::SizeDesc,
        ];
        let mut previous_release = Settings::default();
        previous_release.toolbar_sort_items = canonical_six.clone();
        previous_release.toolbar_sort_name_numeric_desc_options_migrated = false;
        previous_release.toolbar_sort_rating_options_migrated = false;
        previous_release.toolbar_sort_duration_options_migrated = false;
        previous_release.toolbar_sort_page_count_options_migrated = false;
        previous_release.save();

        reset_backup_state_for_test();
        let mut migrated = Settings::load();
        assert_eq!(migrated.toolbar_sort_items, SortOrder::all());
        assert!(migrated.toolbar_sort_name_numeric_desc_options_migrated);

        migrated.toolbar_sort_items = canonical_six.clone();
        migrated.save();
        reset_backup_state_for_test();
        let reloaded = Settings::load();
        assert_eq!(reloaded.toolbar_sort_items, canonical_six);
        assert!(reloaded.toolbar_sort_name_numeric_desc_options_migrated);
    }

    #[test]
    fn toolbar_rating_options_marker_survives_settings_db_reload() {
        let _env = setup_backup_env();
        let mut old = Settings::default();
        old.toolbar_sort_items = SortOrder::collection_options().to_vec();
        old.toolbar_sort_rating_options_migrated = false;
        old.toolbar_sort_duration_options_migrated = false;
        old.toolbar_sort_page_count_options_migrated = false;
        old.save();

        reset_backup_state_for_test();
        let mut loaded = Settings::load();
        assert_eq!(loaded.toolbar_sort_items, SortOrder::all());
        assert!(loaded.toolbar_sort_rating_options_migrated);
        loaded.toolbar_sort_items = SortOrder::collection_options().to_vec();
        loaded.save();

        reset_backup_state_for_test();
        let hidden = Settings::load();
        assert_eq!(hidden.toolbar_sort_items, SortOrder::collection_options());
        assert!(hidden.toolbar_sort_rating_options_migrated);
    }

    #[test]
    fn page_facet_1036_marker_and_range_survive_settings_db_reload() {
        let _env = setup_backup_env();
        let mut old = Settings::default();
        old.toolbar_facet_filter_items
            .retain(|item| *item != ToolbarFacetFilterItem::PageCount);
        old.toolbar_facet_page_count_options_migrated = false;
        old.facet_filter.page_count_preset = Some(FacetPageCountPreset::Range {
            min: Some(21),
            max: Some(100),
        });
        old.save();

        reset_backup_state_for_test();
        let mut loaded = Settings::load();
        assert_eq!(
            loaded.toolbar_facet_filter_items,
            default_toolbar_facet_filter_items()
        );
        assert!(loaded.toolbar_facet_page_count_options_migrated);
        assert_eq!(
            loaded.facet_filter.page_count_preset,
            old.facet_filter.page_count_preset
        );
        // bootstrap の書き戻しで marker が永続化され、同じ移行が再実行されない。
        let persisted = crate::settings_db::with_db(|db| db.load_into_settings())
            .unwrap()
            .unwrap();
        assert!(persisted.toolbar_facet_page_count_options_migrated);
        // DB の行は保存用の形 (NameFilter を位置 stash へ退避した一覧) で比べる。
        let mut loaded_persist_form = loaded.clone();
        loaded_persist_form.stash_toolbar_name_filter_for_persist();
        assert_eq!(
            persisted.toolbar_facet_filter_items,
            loaded_persist_form.toolbar_facet_filter_items
        );
        assert_eq!(
            persisted.toolbar_facet_name_filter_index_stash,
            loaded_persist_form.toolbar_facet_name_filter_index_stash
        );
        assert!(
            persisted
                .toolbar_facet_filter_items
                .contains(&ToolbarFacetFilterItem::PageCount)
        );

        loaded
            .toolbar_facet_filter_items
            .retain(|item| *item != ToolbarFacetFilterItem::PageCount);
        loaded.save();
        reset_backup_state_for_test();
        let hidden = Settings::load();
        assert!(hidden.toolbar_facet_page_count_options_migrated);
        assert_eq!(
            hidden.toolbar_facet_filter_items,
            loaded.toolbar_facet_filter_items
        );
        assert_eq!(
            hidden.facet_filter.page_count_preset,
            loaded.facet_filter.page_count_preset
        );
    }

    #[test]
    fn toolbar_duration_markers_survive_settings_db_reload_without_restoring_hidden_options() {
        let _env = setup_backup_env();
        let mut old = Settings::default();
        old.toolbar_sort_items
            .retain(|sort| sort.lazy_metric().is_none());
        old.toolbar_facet_filter_items.retain(|item| {
            !matches!(
                item,
                ToolbarFacetFilterItem::Duration | ToolbarFacetFilterItem::PageCount
            )
        });
        old.toolbar_sort_duration_options_migrated = false;
        old.toolbar_sort_page_count_options_migrated = false;
        old.toolbar_facet_duration_options_migrated = false;
        old.save();

        reset_backup_state_for_test();
        let mut loaded = Settings::load();
        assert_eq!(loaded.toolbar_sort_items, SortOrder::all());
        assert_eq!(
            loaded.toolbar_facet_filter_items,
            default_toolbar_facet_filter_items()
        );
        assert!(loaded.toolbar_sort_duration_options_migrated);
        assert!(loaded.toolbar_facet_duration_options_migrated);
        loaded.toolbar_sort_items.retain(|sort| !sort.is_duration());
        loaded
            .toolbar_facet_filter_items
            .retain(|item| *item != ToolbarFacetFilterItem::Duration);
        loaded.save();

        reset_backup_state_for_test();
        let hidden = Settings::load();
        assert_eq!(hidden.toolbar_sort_items, loaded.toolbar_sort_items);
        assert_eq!(
            hidden.toolbar_facet_filter_items,
            loaded.toolbar_facet_filter_items
        );
        assert!(hidden.toolbar_sort_duration_options_migrated);
        assert!(hidden.toolbar_facet_duration_options_migrated);
    }

    #[test]
    fn toolbar_page_count_marker_survives_db_reload_without_restoring_hidden_options() {
        let _env = setup_backup_env();
        let mut old = Settings::default();
        old.toolbar_sort_items
            .retain(|sort| sort.lazy_metric() != Some(LazyMetric::PageCount));
        old.toolbar_sort_page_count_options_migrated = false;
        old.save();
        reset_backup_state_for_test();
        let mut loaded = Settings::load();
        assert_eq!(loaded.toolbar_sort_items, SortOrder::all());
        assert!(loaded.toolbar_sort_page_count_options_migrated);
        loaded
            .toolbar_sort_items
            .retain(|sort| sort.lazy_metric() != Some(LazyMetric::PageCount));
        loaded.save();
        reset_backup_state_for_test();
        let hidden = Settings::load();
        assert_eq!(hidden.toolbar_sort_items, loaded.toolbar_sort_items);
        assert!(hidden.toolbar_sort_page_count_options_migrated);
    }

    #[test]
    fn load_imports_legacy_keymap_ini_into_settings_db() {
        let _env = setup_backup_env();
        let keymap_path = crate::data_dir::get().join("keymap.ini");
        std::fs::write(
            &keymap_path,
            "[Grid]\nGridPin = F13\nGridToggleStackMode = Ctrl+Shift+S\n",
        )
        .unwrap();

        let loaded = Settings::load();
        assert!(loaded.keymap.legacy_ini_migration_done);
        assert!(!keymap_path.exists());
        let backup = loaded
            .keymap
            .legacy_ini_backup
            .as_ref()
            .expect("legacy backup path");
        assert!(std::path::Path::new(backup).exists());
        let keymap = crate::keymap::Keymap::from_settings(&loaded.keymap);
        assert_eq!(
            keymap.effective_chords(crate::keymap::KeyAction::GridPin),
            vec![crate::keymap::Chord::key(crate::keymap::KeyName::F13)]
        );
        assert_eq!(
            keymap.effective_chords(crate::keymap::KeyAction::GridToggleStackMode),
            vec![crate::keymap::Chord::ctrl_shift(crate::keymap::KeyName::S)]
        );

        let reloaded = Settings::load();
        assert_eq!(reloaded.keymap, loaded.keymap);
    }

    /// #1 atomic save / #4 preupgrade: 普通のラウンドトリップで .tmp が残らず、
    ///    保存後の last_seen_version が現バージョンに更新されること。
    ///
    /// Phase 3: 旧 JSON 経路のテスト。SQLite 版は `phase3_sqlite::save_load_roundtrip`。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in phase3_sqlite module"]
    fn save_load_roundtrip_clean() {
        let _env = setup_backup_env();
        let s = settings_with_favorite("alpha");
        s.save();

        let main_path = Settings::settings_path();
        let tmp_path = main_path.with_file_name("settings.json.tmp");
        assert!(main_path.exists(), "main settings.json should exist");
        assert!(!tmp_path.exists(), "tmp file should be cleaned up");

        let loaded = Settings::load();
        assert_eq!(loaded.favorites.len(), 1);
        assert_eq!(loaded.favorites[0].name, "alpha");
        assert_eq!(
            loaded.last_seen_version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }

    /// #2 世代バックアップ: 起動 (= save 1 回) ごとに 1 段ずつ rotate される。
    /// 同プロセス内では 2 回目以降の save() で rotate しない (= bak1 が
    /// "セッション開始時の状態" のまま維持される) ことを確認する。
    ///
    /// Phase 3: 旧 JSON 経路のテスト。SQLite 版は `phase3_sqlite::rotation_*`。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in phase3_sqlite module"]
    fn save_rotates_only_once_per_session() {
        let _env = setup_backup_env();

        let s1 = settings_with_favorite("first");
        s1.save();

        let main_path = Settings::settings_path();
        let bak1 = backup_path(&main_path, 1);
        // 初回 save: 旧 main は無いので bak1 はまだ作られていない。
        assert!(!bak1.exists(), "no rotation source on initial save");

        // 同プロセス内で 2 回保存しても rotation は走らないので bak1 は依然空。
        let s2 = settings_with_favorite("second");
        s2.save();
        assert!(
            !bak1.exists(),
            "second save in same session must not rotate"
        );

        // 別セッションを模す (= rotation flag をリセット) と、次の save で
        // 直前 main が bak1 へ退避される。
        reset_backup_state_for_test();
        let s3 = settings_with_favorite("third");
        s3.save();
        assert!(
            bak1.exists(),
            "next session should rotate prior main into bak1"
        );

        let prior: Settings =
            serde_json::from_str(&std::fs::read_to_string(&bak1).unwrap()).unwrap();
        assert_eq!(prior.favorites[0].name, "second");
    }

    /// 10 セッション分 rotate すると bak10 まで埋まり、それ以降の世代は捨てられる。
    ///
    /// Phase 3: 旧 JSON 経路のテスト。SQLite 版は `phase3_sqlite::rotation_*`。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in phase3_sqlite module"]
    fn rotation_keeps_at_most_10_generations() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();

        // セッション 1..=12 を模す: 各セッションで save 1 回 + rotation flag リセット。
        for i in 1..=12 {
            reset_backup_state_for_test();
            let s = settings_with_favorite(&format!("gen{i}"));
            s.save();
        }

        // bak1..bak10 まで存在し、bak11+ は存在しないこと。
        for n in 1..=BACKUP_COUNT {
            assert!(
                backup_path(&main_path, n).exists(),
                "bak{n} should exist after 12 sessions"
            );
        }
        assert!(
            !backup_path(&main_path, BACKUP_COUNT + 1).exists(),
            "bak{} must not exist (we only keep {} generations)",
            BACKUP_COUNT + 1,
            BACKUP_COUNT
        );

        // bak1 はセッション 11 の状態 (= "gen11") のはず
        // (セッション 12 の save 直前の main は gen11)。
        let bak1: Settings =
            serde_json::from_str(&std::fs::read_to_string(backup_path(&main_path, 1)).unwrap())
                .unwrap();
        assert_eq!(bak1.favorites[0].name, "gen11");
    }

    /// #5 quarantine + #2 auto recovery: 壊れた main は .broken-<TS> へ退避され、
    /// 直近の bak1 から復旧される。
    ///
    /// Phase 3: 旧 JSON 経路のテスト (`.broken-<TS>` リネームは JSON path)。
    /// SQLite 版は `phase3_sqlite::corrupt_recovery_*`。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in phase3_sqlite module"]
    fn corrupt_main_recovers_from_bak1() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();

        // bak1 に良い JSON を仕込む。
        let good = settings_with_favorite("recovered");
        let good_json = serde_json::to_string_pretty(&good).unwrap();
        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();
        std::fs::write(backup_path(&main_path, 1), &good_json).unwrap();

        // main を壊す。
        std::fs::write(&main_path, "{ this is not json").unwrap();

        let loaded = Settings::load();
        assert_eq!(loaded.favorites.len(), 1);
        assert_eq!(loaded.favorites[0].name, "recovered");

        // 壊れた main は .broken-<TS> に rename されている。
        let broken_dir = main_path.parent().unwrap();
        let broken_files: Vec<_> = std::fs::read_dir(broken_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("settings.json.broken-")
            })
            .collect();
        assert!(
            !broken_files.is_empty(),
            "corrupt main should be quarantined as .broken-<TS>"
        );
    }

    /// bak1 も壊れていれば bak2 へフォールバックする (= 新→古に順試行)。
    ///
    /// Phase 3 注: SQLite 化後はこのテストは「壊れた JSON が `boot_settings_db` の
    /// migration 経路で読まれ、bak2 から復旧されるか」を実質的にテストすることになる。
    /// `settings_db::tests::migrate_from_settings_json_*` で同等カバレッジあり。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in settings_db tests"]
    fn corrupt_main_and_bak1_falls_through_to_bak2() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();

        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();
        let good = settings_with_favorite("from_bak2");
        std::fs::write(
            backup_path(&main_path, 2),
            serde_json::to_string_pretty(&good).unwrap(),
        )
        .unwrap();
        // bak1 と main は壊しておく。
        std::fs::write(backup_path(&main_path, 1), "{ corrupt").unwrap();
        std::fs::write(&main_path, "{ corrupt").unwrap();

        let loaded = Settings::load();
        assert_eq!(loaded.favorites[0].name, "from_bak2");
    }

    /// 全滅 (main + bak1..bak10 すべて壊れている) なら Default。
    ///
    /// Phase 3: 旧 JSON 経路。SQLite 版 `settings_db::tests::boot_failed_returns_default_with_suppress`。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in settings_db tests"]
    fn all_broken_falls_back_to_default() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();
        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();

        std::fs::write(&main_path, "{ broken").unwrap();
        for n in 1..=BACKUP_COUNT {
            std::fs::write(backup_path(&main_path, n), "{ broken").unwrap();
        }

        let loaded = Settings::load();
        assert!(loaded.favorites.is_empty());
        assert_eq!(loaded.grid_cols, default_grid_cols());
    }

    /// #4 preupgrade: 過去に保存された JSON のバージョンと現バイナリのバージョンが
    /// 違うとき、現状の settings.json を `settings.json.preupgrade-v<old>` に複製する。
    ///
    /// Phase 3: 旧 JSON 経路のテスト。SQLite 版は `phase3_sqlite::version_preupgrade_snapshot`。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in phase3_sqlite module"]
    fn version_change_creates_preupgrade_snapshot() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();
        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();

        // 旧バージョンで保存された状態を仕込む。
        let mut old = settings_with_favorite("preupgrade_test");
        old.last_seen_version = Some("0.0.0-test-prev".to_string());
        std::fs::write(&main_path, serde_json::to_string_pretty(&old).unwrap()).unwrap();

        let loaded = Settings::load();
        // 現バイナリのバージョンに更新されている。
        assert_eq!(
            loaded.last_seen_version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );

        // preupgrade snapshot が存在し、中身は旧 last_seen_version を持っている。
        let pre = preupgrade_path(&main_path, "0.0.0-test-prev");
        assert!(pre.exists(), "preupgrade snapshot should be created");
        let pre_settings: Settings =
            serde_json::from_str(&std::fs::read_to_string(&pre).unwrap()).unwrap();
        assert_eq!(
            pre_settings.last_seen_version.as_deref(),
            Some("0.0.0-test-prev")
        );
        assert_eq!(pre_settings.favorites[0].name, "preupgrade_test");
    }

    /// 同じ「前バージョン」名の preupgrade snapshot が既に存在するなら上書きしない
    /// (= 同バージョンの起動を繰り返しても、直近 1 回分の素材だけが保存される)。
    ///
    /// Phase 3: 旧 JSON 経路のテスト。SQLite 版は `phase3_sqlite::version_preupgrade_snapshot_not_overwritten`。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in phase3_sqlite module"]
    fn preupgrade_snapshot_is_not_overwritten() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();
        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();

        let pre = preupgrade_path(&main_path, "0.0.0-test-prev");
        std::fs::write(&pre, "EXISTING_SNAPSHOT_CONTENT").unwrap();

        let mut old = settings_with_favorite("snapshot_collision");
        old.last_seen_version = Some("0.0.0-test-prev".to_string());
        std::fs::write(&main_path, serde_json::to_string_pretty(&old).unwrap()).unwrap();

        let _ = Settings::load();

        // 既存ファイルは温存されている (= load 中に上書きしていない)。
        assert_eq!(
            std::fs::read_to_string(&pre).unwrap(),
            "EXISTING_SNAPSHOT_CONTENT"
        );
    }

    /// Codex P2 (#2): try_parse_settings_file は **read I/O 失敗** と
    /// **内容のエラー (UTF-8 / JSON)** を別の variant で返さねばならない。
    #[test]
    fn try_parse_distinguishes_io_from_parse_error() {
        let _env = setup_backup_env();
        let dir = Settings::settings_path().parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();

        // (a) 存在しない -> NotFound
        assert!(matches!(
            try_parse_settings_file(&dir.join("nonexistent.json")),
            LoadFileResult::NotFound
        ));

        // (b) 不正な JSON テキスト -> ParseError
        let bad_json = dir.join("bad.json");
        std::fs::write(&bad_json, b"{ invalid").unwrap();
        assert!(matches!(
            try_parse_settings_file(&bad_json),
            LoadFileResult::ParseError
        ));

        // (c) 不正な UTF-8 バイト列 -> ParseError (Codex 指摘のとおり、
        //     read 段階で読めても内容が不正なら ParseError 扱い)
        let utf8_bad = dir.join("utf8_bad.json");
        std::fs::write(&utf8_bad, &[0xFFu8, 0xFE, 0xFD][..]).unwrap();
        assert!(matches!(
            try_parse_settings_file(&utf8_bad),
            LoadFileResult::ParseError
        ));

        // (d) 正常 -> Ok
        let good = dir.join("good.json");
        std::fs::write(&good, serde_json::to_string(&Settings::default()).unwrap()).unwrap();
        assert!(matches!(
            try_parse_settings_file(&good),
            LoadFileResult::Ok(_)
        ));

        // (e) ディレクトリ -> IoError (read が NotFound 以外の OS エラーで失敗)
        let dir_path = dir.join("isadir.json");
        std::fs::create_dir(&dir_path).unwrap();
        let result = try_parse_settings_file(&dir_path);
        assert!(
            matches!(result, LoadFileResult::IoError),
            "expected IoError for directory path, got {:?}",
            result
        );
    }

    /// Codex P2 (#2): main 読み取りが I/O エラー (一時的かもしれない) のときは
    /// quarantine してはいけない (= ロックが解けたら正常な main を再読みしたい)。
    #[test]
    fn io_error_on_main_does_not_quarantine() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();
        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();

        // bak1 に良い JSON を仕込む。
        let good = settings_with_favorite("from_bak1");
        std::fs::write(
            backup_path(&main_path, 1),
            serde_json::to_string_pretty(&good).unwrap(),
        )
        .unwrap();

        // main を read 不能にする (= ディレクトリにする)。
        std::fs::create_dir(&main_path).unwrap();

        // recovery は走るが quarantine は起きない。main_unreadable フラグも立つ。
        let outcome = try_load_with_recovery(&main_path);
        let recovered = outcome.settings.expect("should recover from bak1");
        assert_eq!(recovered.favorites[0].name, "from_bak1");
        assert!(
            outcome.main_unreadable,
            "outcome must flag main as unreadable when read failed with non-NotFound I/O error"
        );

        // main path は依然ディレクトリのまま (= rename されていない)。
        assert!(
            main_path.is_dir(),
            "main path must not be quarantined on I/O error"
        );

        // .broken-* も作られていないこと。
        let parent = main_path.parent().unwrap();
        let broken_files: Vec<_> = std::fs::read_dir(parent)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("settings.json.broken-")
            })
            .collect();
        assert!(
            broken_files.is_empty(),
            "no quarantine file should be created on I/O error"
        );
    }

    /// Codex P2 (#4 2026-05-09): main が I/O エラーで読めなかったセッションで
    /// `Settings::load()` 全体を通したとき、後段の自動 save (= migration / version
    /// 変更トリガ) が `rotate_backups` で main を bak1 に rename して壊さないこと。
    ///
    /// Phase 3: 旧 JSON 経路のテスト。SQLite 版は
    /// `phase3_sqlite::io_error_save_suppression`。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in phase3_sqlite module"]
    fn io_error_on_main_during_load_does_not_clobber_via_save() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();
        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();

        // bak1 に良い JSON を仕込む (last_seen_version は意図的に旧値にして
        // version_changed = true で save が走る条件を作る)。
        let mut good = settings_with_favorite("from_bak1");
        good.last_seen_version = Some("0.0.0-prev".to_string());
        std::fs::write(
            backup_path(&main_path, 1),
            serde_json::to_string_pretty(&good).unwrap(),
        )
        .unwrap();

        // main を read 不能にする (= ディレクトリにする)。
        std::fs::create_dir(&main_path).unwrap();

        // フル load() を走らせる。in-memory には bak1 の内容、副作用は最小限。
        let loaded = Settings::load();
        assert_eq!(loaded.favorites[0].name, "from_bak1");

        // main path は依然ディレクトリのまま (= save() の rotate / write_atomic で
        // 触られていない)。
        assert!(
            main_path.is_dir(),
            "main path must remain (unrenamed) after Settings::load() with I/O error"
        );

        // bak1 もそのまま (= rotate されていない)。同じ内容で再パースできる。
        let bak1_path = backup_path(&main_path, 1);
        assert!(bak1_path.is_file(), "bak1 should remain a regular file");
        let bak1_loaded: Settings =
            serde_json::from_str(&std::fs::read_to_string(&bak1_path).unwrap()).unwrap();
        assert_eq!(bak1_loaded.favorites[0].name, "from_bak1");

        // 万一サブシステム経由で `settings.save()` が呼ばれてもスキップされる。
        let mut later = loaded.clone();
        later.add_favorite("after_load".to_string(), PathBuf::from(r"C:\after"));
        later.save();
        assert!(
            main_path.is_dir(),
            "explicit save() in unreadable session must remain a no-op"
        );
        let bak1_after: Settings =
            serde_json::from_str(&std::fs::read_to_string(&bak1_path).unwrap()).unwrap();
        assert_eq!(
            bak1_after.favorites[0].name, "from_bak1",
            "bak1 must not be rotated by suppressed save()"
        );
    }

    /// 2026-05-12 復元事故回帰: 「main + bak1..bak10 が全部 load 失敗 (NotFound や
    /// ParseError 等) → built-in default に落ちる」エッジケースで、**bak ファイルが
    /// ディスク上に実在しているなら save を抑止する** ことを固定する。
    ///
    /// Phase 3 で SQLite 経路に切替後は `boot_settings_db` が壊れた JSON 群を
    /// migration 経路で読もうとして `AllFailed` (= 全 ParseError) を返し、
    /// `FailedFallbackDefault` で SAVE_SUPPRESSED が立つ、と等価。
    /// `settings_db::tests::boot_failed_returns_default_with_suppress` でも同様に確認している。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in settings_db tests"]
    fn all_load_failed_with_existing_baks_suppresses_save() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();
        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();

        // main は不在 (= NotFound)、bak1..bak3 は壊れた JSON (= ParseError)。
        // ※ ParseError でも `try_load_with_recovery` は recovery 失敗で skip するだけで、
        //   bak 自体は disk に残る (Codex P2 2026-05-09: 壊れた bak は放置でローテ任せ)。
        let original_bak_contents = b"{ this is not json";
        for n in 1..=3 {
            std::fs::write(backup_path(&main_path, n), original_bak_contents).unwrap();
        }

        // load → 全 ParseError 経由で settings = None → default フォールバック
        let _loaded = Settings::load();

        // 直後の明示的 save() が抑止されることを確認 (= MAIN_UNREADABLE_THIS_SESSION が
        // 立っている)。
        let mut later = Settings::default();
        later.add_favorite("post_load".to_string(), PathBuf::from(r"C:\post"));
        later.save();
        assert!(
            !main_path.exists(),
            "save() must be suppressed when all loads failed but bak files exist on disk"
        );

        // bak ファイルもそのまま (= rotate されていない)。
        for n in 1..=3 {
            let bak = backup_path(&main_path, n);
            assert!(bak.is_file(), "bak{n} should remain on disk");
            let raw = std::fs::read(&bak).unwrap();
            assert_eq!(
                raw, original_bak_contents,
                "bak{n} content must not be touched by suppressed save()"
            );
        }
    }

    /// 「真の初回起動」(= main も bak1..bak10 も実在しない) では、save 抑止は **立たない** こと。
    /// アプリ初回インストール時に save が抑止されると初期 settings.json が作れず壊れる。
    ///
    /// Phase 3: 旧 JSON 経路のテスト。SQLite 版は `phase3_sqlite::pristine_first_launch`。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON path; SQLite equivalent in phase3_sqlite module"]
    fn pristine_first_launch_does_not_suppress_save() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();
        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();

        // main も bak1..bak10 も無い状態で load
        let loaded = Settings::load();
        assert_eq!(loaded.favorites.len(), 0);

        // save が正常に走り、settings.json が作られる
        let mut s = loaded;
        s.add_favorite("first_install".to_string(), PathBuf::from(r"C:\first"));
        s.save();
        assert!(
            main_path.exists(),
            "save() must work on pristine first launch (no bak files exist)"
        );
        let reloaded = Settings::load();
        assert_eq!(reloaded.favorites[0].name, "first_install");
    }

    /// Codex P2 (#3): release ビルド (= main logger 未初期化) でも、復旧経路の
    /// 診断は `<data_dir>/logs/settings.log` に常時記録される。
    ///
    /// Phase 3: 旧 JSON 経路の文字列を検証していたため ignore。SQLite 経路の log は
    /// `phase3_sqlite::diag_log_records_boot_path` で別途検証する。
    #[test]
    #[ignore = "Phase 3: tests legacy JSON diag strings; SQLite equivalent in phase3_sqlite module"]
    fn settings_diag_log_writes_to_persistent_file() {
        let _env = setup_backup_env();
        let main_path = Settings::settings_path();
        std::fs::create_dir_all(main_path.parent().unwrap()).unwrap();

        // 壊れた main + 良い bak1 で recovery + diag log を発生させる。
        std::fs::write(&main_path, "{ corrupt").unwrap();
        let good = settings_with_favorite("diag_test");
        std::fs::write(
            backup_path(&main_path, 1),
            serde_json::to_string_pretty(&good).unwrap(),
        )
        .unwrap();

        let _ = Settings::load();

        let diag_path = crate::data_dir::logs_dir().join("settings.log");
        assert!(diag_path.exists(), "settings.log should be created");
        let content = std::fs::read_to_string(&diag_path).unwrap();
        assert!(
            content.contains("JSON parse failed") || content.contains("UTF-8 decode failed"),
            "diag log should record the parse failure, got: {content}"
        );
        assert!(
            content.contains("recovered from"),
            "diag log should record the recovery, got: {content}"
        );
    }

    /// `safe_version_label`: ファイル名に不適な文字を `_` 化する。
    #[test]
    fn safe_version_label_sanitizes() {
        assert_eq!(safe_version_label("0.9.0"), "0.9.0");
        assert_eq!(safe_version_label("1.0.0-rc1"), "1.0.0-rc1");
        assert_eq!(safe_version_label("evil/path"), "evil_path");
        assert_eq!(safe_version_label("..\\foo"), ".._foo");
        assert_eq!(safe_version_label(""), "unknown");
    }

    // =======================================================================
    // Phase 3 SQLite path tests
    //
    // 旧 JSON 経路の `#[ignore]` テストと等価なシナリオを SQLite 経路で検証する。
    // すべて `setup_backup_env` (= data_dir 共有 lock + state リセット) を使う。
    // =======================================================================
    mod phase3_sqlite {
        use super::*;

        fn data_db_path(env: &BackupTestEnv) -> PathBuf {
            // env は tempdir を保持しているが path 取得は data_dir::get() でできる。
            let _ = env;
            crate::data_dir::get().join("settings.db")
        }

        #[test]
        fn rating_view_sort_db_roundtrip_is_independent_of_normal_sort() {
            use crate::rating_view::RatingViewSort;

            let env = setup_backup_env();
            let _initial = Settings::load();
            assert!(data_db_path(&env).exists());

            let mut settings = Settings::default();
            settings.sort_order = SortOrder::DateDesc;
            settings.rating_view_sort = RatingViewSort::RatedAtAsc;
            settings.save();

            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert_eq!(loaded.sort_order, SortOrder::DateDesc);
            assert_eq!(loaded.rating_view_sort, RatingViewSort::RatedAtAsc);
        }

        #[test]
        fn tag_view_sort_db_roundtrip_and_missing_key_preserve_normal_sort() {
            use crate::tag_view::TagViewSort;

            let env = setup_backup_env();
            let _initial = Settings::load();
            for sort in [
                TagViewSort::AppliedAtAsc,
                TagViewSort::AppliedAtDesc,
                TagViewSort::PathOrder,
            ] {
                let settings = Settings {
                    sort_order: SortOrder::DateDesc,
                    tag_view_sort: sort,
                    details_sort_key: DetailsSortKey::AppliedAt,
                    details_column_order: vec![DetailsColumnId::Name, DetailsColumnId::AppliedAt],
                    details_applied_at_width: Some(177.0),
                    details_show_applied_at: false,
                    details_selection_bar_applied_at_width: Some(233.0),
                    details_selection_bar_show_applied_at: false,
                    ..Settings::default()
                };
                settings.save();
                reset_backup_state_for_test();
                let loaded = Settings::load();
                assert_eq!(loaded.sort_order, SortOrder::DateDesc);
                assert_eq!(loaded.tag_view_sort, sort);
                assert_eq!(loaded.details_sort_key, DetailsSortKey::Toolbar);
                assert_eq!(loaded.details_applied_at_width, Some(177.0));
                assert!(!loaded.details_show_applied_at);
                assert_eq!(loaded.details_selection_bar_applied_at_width, Some(233.0));
                assert!(!loaded.details_selection_bar_show_applied_at);

                let conn = rusqlite::Connection::open(data_db_path(&env)).unwrap();
                let raw: String = conn
                    .query_row(
                        "SELECT value FROM settings_kv WHERE key='tag_view_sort'",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(serde_json::from_str::<TagViewSort>(&raw).unwrap(), sort);
                for key in [
                    "details_sort_key",
                    "details_column_order",
                    "details_column_widths",
                    "details_selection_bar_column_order",
                    "details_selection_bar_column_widths",
                ] {
                    let raw: String = conn
                        .query_row("SELECT value FROM settings_kv WHERE key=?1", [key], |row| {
                            row.get(0)
                        })
                        .unwrap();
                    assert!(!raw.contains("AppliedAt"), "legacy field {key}: {raw}");
                }
            }

            let conn = rusqlite::Connection::open(data_db_path(&env)).unwrap();
            conn.execute("DELETE FROM settings_kv WHERE key='tag_view_sort'", [])
                .unwrap();
            drop(conn);
            reset_backup_state_for_test();
            let missing = Settings::load();
            assert_eq!(missing.tag_view_sort, TagViewSort::PathOrder);
            assert_eq!(missing.sort_order, SortOrder::DateDesc);
        }
        #[test]
        fn facet_tag_sort_db_roundtrip_and_missing_key_defaults_to_name() {
            let env = setup_backup_env();
            let _initial = Settings::load();
            for sort in [FacetTagSort::Name, FacetTagSort::Count] {
                let settings = Settings {
                    facet_tag_sort: sort,
                    ..Settings::default()
                };
                settings.save();
                reset_backup_state_for_test();
                assert_eq!(Settings::load().facet_tag_sort, sort);

                let conn = rusqlite::Connection::open(data_db_path(&env)).unwrap();
                let raw: String = conn
                    .query_row(
                        "SELECT value FROM settings_kv WHERE key='facet_tag_sort'",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(serde_json::from_str::<FacetTagSort>(&raw).unwrap(), sort);
            }
            let conn = rusqlite::Connection::open(data_db_path(&env)).unwrap();
            conn.execute("DELETE FROM settings_kv WHERE key='facet_tag_sort'", [])
                .unwrap();
            drop(conn);
            reset_backup_state_for_test();
            assert_eq!(Settings::load().facet_tag_sort, FacetTagSort::Name);
        }

        fn db_bak_path(env: &BackupTestEnv, n: usize) -> PathBuf {
            let _ = env;
            crate::data_dir::get().join(format!("settings.db.bak{n}"))
        }

        /// 普通の save→load ラウンドトリップで settings.db が作成され、内容が一致する。
        ///
        /// アプリ起動順序を模す: 必ず最初に `Settings::load()` で boot → 続いて `save()`。
        #[test]
        fn save_load_roundtrip() {
            let env = setup_backup_env();
            // boot で CleanInstall → settings.db を作る。
            let _initial = Settings::load();
            assert!(
                data_db_path(&env).exists(),
                "settings.db should be created on first load"
            );
            // ユーザー操作後の save。
            let s = settings_with_favorite("alpha");
            s.save();
            // legacy settings.json は生まれない。
            assert!(!crate::data_dir::get().join("settings.json").exists());
            // 別セッション相当で reload して内容を確認。
            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert_eq!(loaded.favorites.len(), 1);
            assert_eq!(loaded.favorites[0].name, "alpha");
            assert_eq!(
                loaded.last_seen_version.as_deref(),
                Some(env!("CARGO_PKG_VERSION"))
            );
        }

        #[test]
        fn favorite_view_overlay_save_persists_common_values_only() {
            let env = setup_backup_env();
            let _initial = Settings::load();
            assert!(data_db_path(&env).exists());

            let mut settings = Settings::default();
            settings.remember_favorite_view_state = true;
            settings.grid_view_mode = GridViewMode::Thumbnail;
            settings.grid_cols = 3;
            settings.thumb_aspect = ThumbAspect::Landscape16x9;
            settings.thumb_aspect_auto = false;
            settings.sort_order = SortOrder::FileName;
            settings.default_spread_mode = SpreadMode::Single;
            settings.default_reading_flow = ReadingFlow::Paged;
            settings.fullscreen_specified_scale = FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(700)),
                height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(500)),
            };
            settings.fullscreen_specified_scale_max_tenths = 125;
            let common = FavoriteViewState::from_settings(&settings);

            let mut favorite = common.clone();
            favorite.grid_view_mode = GridViewMode::Details;
            favorite.grid_cols = 7;
            favorite.thumb_aspect = ThumbAspect::Portrait2x3;
            favorite.thumb_aspect_auto = true;
            favorite
                .grid_display_order
                .assign(GridItemDisplayKind::VideoAudio, 3);
            favorite.sort_order = SortOrder::DateDesc;
            favorite.default_spread_mode = SpreadMode::RtlCover;
            favorite.default_reading_flow = ReadingFlow::Vertical;
            favorite.fullscreen_specified_scale = Some(FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(725)),
                height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(900)),
            });
            settings.apply_favorite_view_overlay(Uuid::new_v4(), &favorite);

            // お気に入り内の連続操作後を模す。save 後も実行中の有効値は変えない。
            settings.grid_cols = 9;
            assert!(settings.save_checked());
            assert_eq!(settings.grid_cols, 9);
            assert_eq!(settings.grid_view_mode, GridViewMode::Details);
            assert_eq!(settings.fullscreen_specified_scale.width.active(), None);

            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert_eq!(FavoriteViewState::from_settings(&loaded), common);
            assert_eq!(loaded.fullscreen_specified_scale_max_tenths, 125);
            assert!(loaded.remember_favorite_view_state);
            assert!(loaded.favorite_view_overlay.is_none());
        }

        #[test]
        fn folder_tree_sort_defaults_roundtrips_and_stays_outside_favorite_view_state() {
            let missing: Settings = serde_json::from_str("{}").unwrap();
            assert_eq!(missing.folder_tree_sort_order, FolderTreeSortOrder::NameAsc);

            let env = setup_backup_env();
            let _initial = Settings::load();
            assert!(data_db_path(&env).exists());

            let mut settings = Settings::default();
            settings.sort_order = SortOrder::DateDesc;
            settings.folder_tree_sort_order = FolderTreeSortOrder::NumericDesc;
            let favorite = FavoriteViewState::from_settings(&settings);
            let mut applied = Settings::default();
            applied.folder_tree_sort_order = FolderTreeSortOrder::DateAsc;
            favorite.apply_to_settings(&mut applied);
            assert_eq!(applied.sort_order, SortOrder::DateDesc);
            assert_eq!(
                applied.folder_tree_sort_order,
                FolderTreeSortOrder::DateAsc,
                "お気に入り表示状態はツリーの並びを上書きしない"
            );

            settings.save();
            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert_eq!(loaded.sort_order, SortOrder::DateDesc);
            assert_eq!(
                loaded.folder_tree_sort_order,
                FolderTreeSortOrder::NumericDesc
            );
        }

        #[test]
        fn slideshow_order_defaults_legacy_and_settings_kv_roundtrip() {
            assert_eq!(Settings::default().slideshow_order, SlideshowOrder::List);
            let missing: Settings = serde_json::from_str("{}").unwrap();
            assert_eq!(missing.slideshow_order, SlideshowOrder::List);
            for order in [SlideshowOrder::List, SlideshowOrder::Random] {
                let settings = Settings {
                    slideshow_order: order,
                    ..Settings::default()
                };
                let restored: Settings =
                    serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
                assert_eq!(restored.slideshow_order, order);
            }
            let env = setup_backup_env();
            let _initial = Settings::load();
            let mut settings = Settings::default();
            settings.slideshow_order = SlideshowOrder::Random;
            settings.save();
            reset_backup_state_for_test();
            assert_eq!(Settings::load().slideshow_order, SlideshowOrder::Random);
            let conn = rusqlite::Connection::open(data_db_path(&env)).unwrap();
            conn.execute("DELETE FROM settings_kv WHERE key='slideshow_order'", [])
                .unwrap();
            drop(conn);
            reset_backup_state_for_test();
            assert_eq!(Settings::load().slideshow_order, SlideshowOrder::List);
        }

        #[test]
        fn video_click_1147_defaults_and_settings_kv_roundtrip() {
            assert!(Settings::default().video_click_toggles_playback);
            let missing: Settings = serde_json::from_str("{}").unwrap();
            assert!(missing.video_click_toggles_playback);

            let env = setup_backup_env();
            let _initial = Settings::load();
            let mut settings = Settings::default();
            settings.video_click_toggles_playback = false;
            settings.save();
            reset_backup_state_for_test();
            assert!(!Settings::load().video_click_toggles_playback);

            let conn = rusqlite::Connection::open(data_db_path(&env)).unwrap();
            conn.execute(
                "DELETE FROM settings_kv WHERE key='video_click_toggles_playback'",
                [],
            )
            .unwrap();
            drop(conn);
            reset_backup_state_for_test();
            assert!(Settings::load().video_click_toggles_playback);
        }

        #[test]
        fn fullscreen_notice_visibility_settings_db_roundtrip() {
            let missing: Settings = serde_json::from_str("{}").unwrap();
            assert!(missing.fullscreen_boundary_notice_visible);
            assert!(missing.fullscreen_processing_status_visible);
            assert!(missing.fullscreen_prefetch_status_visible);

            let env = setup_backup_env();
            let _initial = Settings::load();
            assert!(data_db_path(&env).exists());

            let mut settings = Settings::default();
            settings.fullscreen_boundary_notice_visible = false;
            settings.fullscreen_processing_status_visible = false;
            settings.fullscreen_prefetch_status_visible = false;
            settings.save();

            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert!(!loaded.fullscreen_boundary_notice_visible);
            assert!(!loaded.fullscreen_processing_status_visible);
            assert!(!loaded.fullscreen_prefetch_status_visible);
        }

        #[test]
        fn fullscreen_image_margin_color_defaults_and_settings_db_roundtrips() {
            let missing: Settings = serde_json::from_str("{}").unwrap();
            assert_eq!(
                missing.fullscreen_image_margin_color,
                FULLSCREEN_IMAGE_MARGIN_COLOR_DEFAULT
            );

            let env = setup_backup_env();
            let _initial = Settings::load();
            assert!(data_db_path(&env).exists());

            let mut settings = Settings::default();
            settings.fullscreen_image_margin_color = [17, 34, 51];
            settings.save();

            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert_eq!(loaded.fullscreen_image_margin_color, [17, 34, 51]);
        }

        /// 連続操作中の保存先送りは「変えた時点の世代」と現在の世代を比べて決める。
        /// 世代が進むのは **実際に書けたときだけ** で、抑止中に進むと「もう書けた」と
        /// 誤判定して値を落とす。
        ///
        /// (2026-08-29 レビュー R-06: シークストリップのレンジをホイール 1 ノッチごとに
        /// 全設定保存していた件の土台)
        #[test]
        fn save_generation_advances_only_when_the_write_landed() {
            let _env = setup_backup_env();
            let _initial = Settings::load();

            let mut settings = Settings::default();
            let before = save_generation();
            assert!(settings.save_checked(), "temp DB への保存は成功するはず");
            let after_first = save_generation();
            assert!(
                after_first > before,
                "書けたのに世代が進んでいない: {before} -> {after_first}"
            );

            settings.video_seek_strip_waveform_span_secs = 42.0;
            assert!(settings.save_checked());
            let after_second = save_generation();
            assert!(
                after_second > after_first,
                "2 回目も進むはず: {after_first} -> {after_second}"
            );

            // 抑止中は書いていないので進めてはいけない。ここで進めると、先送りしていた
            // 呼び出し側が「他の誰かが書いてくれた」と誤解して自分の分を捨てる。
            crate::settings_db::set_save_suppressed(true);
            settings.video_seek_strip_waveform_span_secs = 43.0;
            assert!(!settings.save_checked(), "抑止中の保存は失敗を返すはず");
            assert_eq!(save_generation(), after_second, "抑止中に世代が進んだ");
            crate::settings_db::set_save_suppressed(false);
        }

        #[test]
        fn network_data_dir_notice_dismissal_settings_db_roundtrip() {
            let missing: Settings = serde_json::from_str("{}").unwrap();
            assert!(missing.network_data_dir_notice_dismissed_for.is_none());

            let env = setup_backup_env();
            let _initial = Settings::load();
            assert!(data_db_path(&env).exists());

            let mut settings = Settings::default();
            settings.network_data_dir_notice_dismissed_for =
                Some(r"\\server\share\miv-data".to_owned());
            settings.save();

            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert_eq!(
                loaded.network_data_dir_notice_dismissed_for.as_deref(),
                Some(r"\\server\share\miv-data")
            );
        }

        #[test]
        fn subfolder_expansion_scan_settings_db_roundtrip() {
            let missing: Settings = serde_json::from_str("{}").unwrap();
            assert_eq!(
                missing.subfolder_expansion_max_depth,
                SUBFOLDER_EXPANSION_MAX_DEPTH_DEFAULT
            );
            assert!(missing.subfolder_expansion_filter_kinds.is_empty());
            assert!(missing.subfolder_expansion_filter_date_preset.is_none());
            assert!(missing.subfolder_expansion_filter_size_preset.is_none());

            let env = setup_backup_env();
            let _initial = Settings::load();
            assert!(data_db_path(&env).exists());

            let mut settings = Settings::default();
            settings.subfolder_expansion_max_depth = 2;
            settings
                .subfolder_expansion_filter_kinds
                .insert(FacetItemKind::Image);
            settings
                .subfolder_expansion_filter_kinds
                .insert(FacetItemKind::Pdf);
            settings.subfolder_expansion_filter_date_preset = Some(FacetDatePreset::CustomDays(45));
            settings.subfolder_expansion_filter_size_preset = Some(FacetSizePreset::Range {
                min: Some(FacetSizeValue::new(100, FacetSizeUnit::KB)),
                max: Some(FacetSizeValue::new(2, FacetSizeUnit::MB)),
            });
            settings.save();

            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert_eq!(loaded.subfolder_expansion_max_depth, 2);
            assert_eq!(
                loaded.subfolder_expansion_filter_kinds,
                settings.subfolder_expansion_filter_kinds
            );
            assert_eq!(
                loaded.subfolder_expansion_filter_date_preset,
                Some(FacetDatePreset::CustomDays(45))
            );
            assert_eq!(
                loaded.subfolder_expansion_filter_size_preset,
                Some(FacetSizePreset::Range {
                    min: Some(FacetSizeValue::new(100, FacetSizeUnit::KB)),
                    max: Some(FacetSizeValue::new(2, FacetSizeUnit::MB)),
                })
            );
        }
        #[test]
        fn details_selection_bar_settings_db_roundtrip() {
            let env = setup_backup_env();
            let _initial = Settings::load();
            assert!(data_db_path(&env).exists());

            let mut settings = Settings::default();
            settings.details_selection_bar_mode = DetailsSelectionBarMode::Dedicated;
            settings.details_selection_bar_column_order = DetailsColumnId::default_order()
                .iter()
                .rev()
                .copied()
                .collect();
            settings.details_selection_bar_column_widths = vec![
                DetailsColumnWidth {
                    column: DetailsColumnId::Kind,
                    width: 123.0,
                },
                DetailsColumnWidth {
                    column: DetailsColumnId::Size,
                    width: 234.0,
                },
            ];
            settings.details_selection_bar_rated_at_width = Some(198.0);
            settings.details_selection_bar_show_preview = false;
            settings.details_selection_bar_show_rating = false;
            settings.details_selection_bar_show_rated_at = false;
            settings.details_selection_bar_show_tags = false;
            settings.details_selection_bar_show_kind = false;
            settings.details_selection_bar_show_page_count = false;
            settings.details_selection_bar_show_size = false;
            settings.details_selection_bar_show_modified = false;
            settings.details_selection_bar_show_created = true;
            settings.details_selection_bar_show_state = false;
            settings.details_selection_bar_show_image_dimensions = true;
            settings.details_selection_bar_show_video_duration = true;
            settings.details_selection_bar_show_video_dimensions = true;
            settings.details_selection_bar_show_video_codec = true;
            settings.details_selection_bar_name_width_auto = false;
            settings.details_selection_bar_name_width = 345.0;
            let mut expected = settings.clone();
            // RatedAt の位置は v3.4.0 互換のため保存せず、読み込み時に不足列として
            // 末尾へ補完する。ほかの下部情報バー設定は従来どおり完全に往復する。
            expected
                .details_selection_bar_column_order
                .retain(|column| {
                    !matches!(
                        column,
                        DetailsColumnId::RatedAt | DetailsColumnId::AppliedAt
                    )
                });
            expected
                .details_selection_bar_column_order
                .extend([DetailsColumnId::RatedAt, DetailsColumnId::AppliedAt]);
            let expected_data = selection_bar_data_value(&expected);

            settings.save();
            reset_backup_state_for_test();
            let loaded = Settings::load();

            assert_eq!(
                loaded.details_selection_bar_mode,
                DetailsSelectionBarMode::Dedicated
            );
            assert_eq!(selection_bar_data_value(&loaded), expected_data);
            assert_eq!(loaded.details_selection_bar_rated_at_width, Some(198.0));
            assert!(!loaded.details_selection_bar_show_rated_at);
        }

        /// `thumb_aspect_auto` の save→load ラウンドトリップ。
        /// schema migration なしで `#[serde(default)]` のみで永続化されることを確認。
        #[test]
        fn thumb_aspect_auto_roundtrip() {
            let env = setup_backup_env();
            let _initial = Settings::load();
            assert!(data_db_path(&env).exists());

            let mut s = Settings::default();
            s.grid_view_mode = GridViewMode::Details;
            s.details_sort_key = DetailsSortKey::Size;
            s.details_sort_ascending = false;
            s.details_size_display_mode = DetailsSizeDisplayMode::FixedKb;
            s.details_timestamp_show_seconds = true;
            s.details_row_style = DetailsRowStyle::SeparatorAndStripe;
            s.details_column_order = vec![
                DetailsColumnId::Size,
                DetailsColumnId::Name,
                DetailsColumnId::Modified,
            ];
            s.details_column_widths = vec![
                DetailsColumnWidth {
                    column: DetailsColumnId::Size,
                    width: 128.0,
                },
                DetailsColumnWidth {
                    column: DetailsColumnId::Modified,
                    width: 188.0,
                },
            ];
            s.details_show_preview = false;
            s.details_show_rating = false;
            s.details_show_tags = false;
            s.details_show_kind = false;
            s.details_show_page_count = false;
            s.details_show_size = false;
            s.details_show_modified = false;
            s.details_show_created = true;
            s.details_show_state = false;
            s.details_show_image_dimensions = true;
            s.details_show_video_duration = true;
            s.details_show_video_dimensions = true;
            s.details_show_video_codec = true;
            s.details_name_width_auto = false;
            s.details_name_width = 222.0;
            s.facet_filter.kinds.insert(FacetItemKind::Image);
            // Audio は保存時に kind_audio_stash へ退避され、読み戻しで kinds に復元される
            // (v2.2.0 ダウングレード互換)。roundtrip で往復が壊れていないことを確認する。
            s.facet_filter.kinds.insert(FacetItemKind::Audio);
            s.facet_filter.exts.insert("png".to_string());
            s.facet_filter
                .place_keys
                .insert("c:/pictures/source".to_string());
            s.facet_filter
                .ai_models
                .insert("sd_xl_base_1.0".to_string());
            s.facet_filter.ai_tools.insert("ComfyUI".to_string());
            s.facet_filter.tags.insert("#原神".to_string());
            s.facet_filter.include_untagged = true;
            s.facet_filter.tag_mode = FacetTagMode::All;
            s.facet_filter.date_preset = Some(FacetDatePreset::Last30Days);
            s.facet_filter.size_preset = Some(FacetSizePreset::Range {
                min: Some(FacetSizeValue::new(100, FacetSizeUnit::KB)),
                max: Some(FacetSizeValue::new(2, FacetSizeUnit::MB)),
            });
            s.facet_filter.edits.insert(FacetEditFlag::Tagged);
            s.facet_filter.edit_include_descendants = true;
            s.thumb_aspect_auto = true;
            s.thumb_aspect = ThumbAspect::Portrait2x3;
            s.thumb_tooltip_show_filename = false;
            s.thumb_tooltip_show_image_dimensions = false;
            s.thumb_tooltip_show_video_duration = false;
            s.thumb_tooltip_show_kind = true;
            s.thumb_tooltip_show_page_count = false;
            s.thumb_tooltip_show_file_size = true;
            s.thumb_tooltip_show_modified = true;
            s.thumb_tooltip_show_created = true;
            s.thumb_tooltip_show_video_dimensions = true;
            s.thumb_tooltip_show_video_codec = true;
            s.thumb_tooltip_show_location = true;
            s.thumb_tooltip_show_full_location = true;
            s.thumb_tooltip_show_reading_history_last_read = false;
            s.thumb_tooltip_show_reading_history_progress = false;
            s.fullscreen_left_panel_tab = FullscreenLeftPanelTab::ViewTrim;
            s.toolbar_cols_details_visible = false;
            s.toolbar_aspect_auto_visible = false;
            s.toolbar_cols_display = ToolbarSectionDisplay::Dropdown;
            s.toolbar_aspect_display = ToolbarSectionDisplay::Dropdown;
            s.toolbar_sort_display = ToolbarSectionDisplay::Dropdown;
            s.toolbar_favorites_display = ToolbarSectionDisplay::Collapsible;
            s.toolbar_tags_display = ToolbarSectionDisplay::Dropdown;
            s.toolbar_bookshelf_display = ToolbarSectionDisplay::Collapsible;
            s.toolbar_favorites_collapsed = true;
            s.toolbar_tags_collapsed = true;
            s.toolbar_bookshelf_collapsed = true;
            s.toolbar_facet_filter_items =
                vec![ToolbarFacetFilterItem::Kind, ToolbarFacetFilterItem::Ext];
            s.pinned_books = vec!["テスト本".to_string()];
            s.show_toolbar_bookshelf = false;
            s.show_toolbar_facet_filter = false;
            s.show_toolbar_cols = false;
            s.show_toolbar_aspect = false;
            s.show_toolbar_sort = false;
            s.show_location_reading_history = false;
            s.show_location_rating = false;
            s.show_location_downloads = false;
            s.show_location_videos = false;
            s.show_location_music = false;
            s.show_location_drive_roots = false;
            s.toolbar_section_new_row = vec![ToolbarSectionId::Tags, ToolbarSectionId::Favorites];
            s.ring_shortcuts.mouse_flick_enabled = true;
            s.ring_shortcuts.select_grid_item_on_right_drag_start = true;
            s.ring_shortcuts.gamepad_ring_enabled = false;
            s.ring_shortcuts.shift_wheel_pair =
                crate::ring_shortcut::WheelPairActionId::VideoVolumeUpDown;
            s.ring_shortcuts.alt_wheel_pair =
                crate::ring_shortcut::WheelPairActionId::FolderHistoryPrevNext;
            s.ring_shortcuts.mouse_buttons_grid.back =
                crate::ring_shortcut::RingActionId::GridParentFolder;
            s.ring_shortcuts.mouse_buttons_grid.middle =
                crate::ring_shortcut::RingActionId::QuitApplication;
            s.ring_shortcuts.grid.slots[0] = crate::ring_shortcut::RingActionId::CloseMainWindow;
            s.ring_shortcuts.grid.slots[1] = crate::ring_shortcut::RingActionId::GridScrollTop;
            s.ring_shortcuts.mouse_buttons_image.forward =
                crate::ring_shortcut::RingActionId::ImageSlideshow;
            s.ring_shortcuts.mouse_buttons_image.middle =
                crate::ring_shortcut::RingActionId::ImageHome;
            s.ring_shortcuts.mouse_buttons_video.back =
                crate::ring_shortcut::RingActionId::VideoMute;
            s.ring_shortcuts.mouse_nav_prompt_done = true;
            s.ring_shortcuts.x_picker_hint_shown = true;
            s.ring_shortcuts.image.slots[crate::ring_shortcut::RingDirection::Right.slot_index()] =
                crate::ring_shortcut::RingActionId::ImageCapture;
            s.save();

            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert!(
                loaded.thumb_aspect_auto,
                "thumb_aspect_auto should survive roundtrip"
            );
            assert_eq!(
                loaded.grid_view_mode,
                GridViewMode::Details,
                "grid_view_mode should survive roundtrip"
            );
            assert_eq!(
                loaded.details_sort_key,
                DetailsSortKey::Size,
                "details_sort_key should survive roundtrip"
            );
            assert!(
                !loaded.details_sort_ascending,
                "details_sort_ascending should survive roundtrip"
            );
            assert_eq!(
                loaded.details_size_display_mode,
                DetailsSizeDisplayMode::FixedKb,
                "details_size_display_mode should survive roundtrip"
            );
            assert!(
                loaded.details_timestamp_show_seconds,
                "details_timestamp_show_seconds should survive roundtrip"
            );
            assert_eq!(
                loaded.details_row_style,
                DetailsRowStyle::SeparatorAndStripe,
                "details_row_style should survive roundtrip"
            );
            assert_eq!(
                loaded.details_column_order.first().copied(),
                Some(DetailsColumnId::Preview),
                "new preview column should be inserted at the default leading position"
            );
            assert_eq!(
                loaded.details_column_order.get(1).copied(),
                Some(DetailsColumnId::Size),
                "details_column_order should survive roundtrip"
            );
            assert!(
                loaded
                    .details_column_widths
                    .iter()
                    .any(|entry| entry.column == DetailsColumnId::Size
                        && (entry.width - 128.0).abs() < 0.1),
                "details_column_widths should survive roundtrip"
            );
            assert!(
                !loaded.details_name_width_auto,
                "details_name_width_auto should survive roundtrip"
            );
            assert!(
                (loaded.details_name_width - 222.0).abs() < 0.1,
                "details_name_width should survive roundtrip"
            );
            assert!(
                !loaded.details_show_preview,
                "details_show_preview should survive roundtrip"
            );
            assert!(
                !loaded.details_show_rating,
                "details_show_rating should survive roundtrip"
            );
            assert!(
                !loaded.details_show_tags,
                "details_show_tags should survive roundtrip"
            );
            assert!(
                !loaded.details_show_kind,
                "details_show_kind should survive roundtrip"
            );
            assert!(
                !loaded.details_show_page_count,
                "details_show_page_count should survive roundtrip"
            );
            assert!(
                !loaded.details_show_size,
                "details_show_size should survive roundtrip"
            );
            assert!(
                !loaded.details_show_modified,
                "details_show_modified should survive roundtrip"
            );
            assert!(
                loaded.details_show_created,
                "details_show_created should survive roundtrip"
            );
            assert!(
                !loaded.details_show_state,
                "details_show_state should survive roundtrip"
            );
            assert!(
                loaded.details_show_image_dimensions,
                "details_show_image_dimensions should survive roundtrip"
            );
            assert!(
                loaded.details_show_video_duration,
                "details_show_video_duration should survive roundtrip"
            );
            assert!(
                loaded.details_show_video_dimensions,
                "details_show_video_dimensions should survive roundtrip"
            );
            assert!(
                loaded.details_show_video_codec,
                "details_show_video_codec should survive roundtrip"
            );
            assert!(
                loaded.facet_filter.kinds.contains(&FacetItemKind::Image),
                "facet_filter kinds should survive roundtrip"
            );
            assert!(
                loaded.facet_filter.kinds.contains(&FacetItemKind::Audio),
                "facet_filter Audio kind should survive roundtrip via kind_audio_stash"
            );
            assert!(
                !loaded.facet_filter.kind_audio_stash,
                "kind_audio_stash must be normalized back to false after load"
            );
            assert!(
                loaded.facet_filter.exts.contains("png"),
                "facet_filter extensions should survive roundtrip"
            );
            assert!(
                loaded.facet_filter.place_keys.is_empty(),
                "facet_filter source places are transient and should not survive roundtrip"
            );
            assert!(
                loaded.facet_filter.ai_models.contains("sd_xl_base_1.0"),
                "facet_filter AI model names should survive roundtrip"
            );
            assert!(
                loaded.facet_filter.ai_tools.contains("ComfyUI"),
                "facet_filter AI tool names should survive roundtrip"
            );
            assert!(
                loaded.facet_filter.tags.contains("原神"),
                "facet_filter tags should survive roundtrip"
            );
            assert!(
                loaded.facet_filter.include_untagged,
                "facet_filter include_untagged should survive roundtrip"
            );
            assert_eq!(
                loaded.facet_filter.tag_mode,
                FacetTagMode::All,
                "facet_filter tag mode should survive roundtrip"
            );
            assert_eq!(
                loaded.facet_filter.date_preset,
                Some(FacetDatePreset::Last30Days),
                "facet_filter date preset should survive roundtrip"
            );
            assert_eq!(
                loaded.facet_filter.size_preset,
                Some(FacetSizePreset::Range {
                    min: Some(FacetSizeValue::new(100, FacetSizeUnit::KB)),
                    max: Some(FacetSizeValue::new(2, FacetSizeUnit::MB)),
                }),
                "facet_filter size preset should survive roundtrip"
            );
            assert!(
                loaded.facet_filter.edits.contains(&FacetEditFlag::Tagged),
                "facet_filter edit flags should survive roundtrip"
            );
            assert!(
                loaded.facet_filter.edit_include_descendants,
                "facet_filter edit descendant option should survive roundtrip"
            );
            assert!(
                !loaded.toolbar_cols_details_visible,
                "toolbar_cols_details_visible (false override) should survive roundtrip"
            );
            assert!(
                !loaded.toolbar_aspect_auto_visible,
                "toolbar_aspect_auto_visible (false override) should survive roundtrip"
            );
            assert_eq!(
                loaded.toolbar_cols_display,
                ToolbarSectionDisplay::Dropdown,
                "toolbar_cols_display should survive roundtrip"
            );
            assert_eq!(
                loaded.toolbar_aspect_display,
                ToolbarSectionDisplay::Dropdown,
                "toolbar_aspect_display should survive roundtrip"
            );
            assert_eq!(
                loaded.toolbar_sort_display,
                ToolbarSectionDisplay::Dropdown,
                "toolbar_sort_display should survive roundtrip"
            );
            assert_eq!(
                loaded.toolbar_favorites_display,
                ToolbarSectionDisplay::Collapsible,
                "toolbar_favorites_display should survive roundtrip"
            );
            assert_eq!(
                loaded.toolbar_tags_display,
                ToolbarSectionDisplay::Dropdown,
                "toolbar_tags_display should survive roundtrip"
            );
            assert_eq!(
                loaded.toolbar_bookshelf_display,
                ToolbarSectionDisplay::Collapsible,
                "toolbar_bookshelf_display should survive roundtrip"
            );
            assert!(
                loaded.toolbar_favorites_collapsed
                    && loaded.toolbar_tags_collapsed
                    && loaded.toolbar_bookshelf_collapsed,
                "toolbar *_collapsed flags should survive roundtrip"
            );
            assert_eq!(
                loaded.toolbar_facet_filter_items,
                vec![ToolbarFacetFilterItem::Kind, ToolbarFacetFilterItem::Ext],
                "toolbar_facet_filter_items should survive roundtrip"
            );
            assert_eq!(
                loaded.pinned_books,
                vec!["テスト本".to_string()],
                "pinned_books should survive roundtrip"
            );
            assert!(
                !loaded.show_toolbar_bookshelf,
                "show_toolbar_bookshelf (false override) should survive roundtrip"
            );
            assert!(
                !loaded.show_toolbar_facet_filter,
                "show_toolbar_facet_filter (false override) should survive roundtrip"
            );
            assert!(
                !loaded.show_toolbar_cols
                    && !loaded.show_toolbar_aspect
                    && !loaded.show_toolbar_sort,
                "show_toolbar_cols/aspect/sort (false override) should survive roundtrip"
            );
            assert!(
                !loaded.show_location_reading_history
                    && !loaded.show_location_rating
                    && !loaded.show_location_downloads
                    && !loaded.show_location_videos
                    && !loaded.show_location_music
                    && !loaded.show_location_drive_roots,
                "location menu false overrides should survive roundtrip"
            );
            assert_eq!(
                loaded.toolbar_section_new_row,
                vec![ToolbarSectionId::Tags, ToolbarSectionId::Favorites],
                "toolbar_section_new_row should survive roundtrip"
            );
            assert!(
                loaded.ring_shortcuts.mouse_flick_enabled,
                "ring shortcut mouse toggle should survive roundtrip"
            );
            assert!(
                loaded.ring_shortcuts.select_grid_item_on_right_drag_start,
                "grid right-drag start selection should survive roundtrip"
            );
            assert!(
                loaded.ring_shortcuts.gamepad_ring_enabled,
                "legacy false gamepad X ring toggle should be normalized"
            );
            assert_eq!(
                loaded.ring_shortcuts.shift_wheel_pair,
                crate::ring_shortcut::WheelPairActionId::VideoVolumeUpDown,
                "ring shortcut Shift wheel pair should survive roundtrip"
            );
            assert_eq!(
                loaded.ring_shortcuts.alt_wheel_pair,
                crate::ring_shortcut::WheelPairActionId::FolderHistoryPrevNext,
                "ring shortcut Alt wheel pair should survive roundtrip"
            );
            assert_eq!(
                loaded.ring_shortcuts.mouse_back_forward_action,
                crate::ring_shortcut::MouseBackForwardActionId::None,
                "legacy mouse back/forward action should remain migrated"
            );
            assert_eq!(
                loaded.ring_shortcuts.mouse_buttons_grid.back,
                crate::ring_shortcut::RingActionId::GridParentFolder,
                "grid mouse back button action should survive roundtrip"
            );
            assert_eq!(
                loaded.ring_shortcuts.mouse_buttons_grid.middle,
                crate::ring_shortcut::RingActionId::QuitApplication,
                "grid quit mouse button action should survive roundtrip"
            );
            assert_eq!(
                loaded.ring_shortcuts.grid.slots[0],
                crate::ring_shortcut::RingActionId::CloseMainWindow,
                "grid close-main ring action should survive roundtrip"
            );
            assert_eq!(
                loaded.ring_shortcuts.grid.slots[1],
                crate::ring_shortcut::RingActionId::GridScrollTop,
                "grid scroll-top ring action should survive roundtrip"
            );
            assert_eq!(
                loaded.ring_shortcuts.mouse_buttons_image.forward,
                crate::ring_shortcut::RingActionId::ImageSlideshow,
                "image mouse forward button action should survive roundtrip"
            );
            assert_eq!(
                loaded.ring_shortcuts.mouse_buttons_image.middle,
                crate::ring_shortcut::RingActionId::ImageHome,
                "image mouse middle button action should survive roundtrip"
            );
            assert_eq!(
                loaded.ring_shortcuts.mouse_buttons_video.back,
                crate::ring_shortcut::RingActionId::VideoMute,
                "video mouse back button action should survive roundtrip"
            );
            assert!(
                loaded.ring_shortcuts.mouse_nav_prompt_done,
                "mouse nav prompt flag should survive roundtrip"
            );
            assert!(
                loaded.ring_shortcuts.x_picker_hint_shown,
                "ring shortcut X picker hint flag should survive roundtrip"
            );
            assert_eq!(
                loaded.ring_shortcuts.image.slots
                    [crate::ring_shortcut::RingDirection::Right.slot_index()],
                crate::ring_shortcut::RingActionId::ImageCapture,
                "ring shortcut slots should survive roundtrip"
            );
            assert_eq!(
                loaded.thumb_aspect,
                ThumbAspect::Portrait2x3,
                "manual thumb_aspect should also be preserved"
            );
            assert!(
                !loaded.thumb_tooltip_show_filename,
                "thumb tooltip filename flag should survive roundtrip"
            );
            assert!(
                !loaded.thumb_tooltip_show_image_dimensions,
                "thumb tooltip image dimensions flag should survive roundtrip"
            );
            assert!(
                !loaded.thumb_tooltip_show_video_duration,
                "thumb tooltip video duration flag should survive roundtrip"
            );
            assert!(
                loaded.thumb_tooltip_show_kind,
                "thumb tooltip kind flag should survive roundtrip"
            );
            assert!(
                !loaded.thumb_tooltip_show_page_count,
                "thumb tooltip page count flag should survive roundtrip"
            );
            assert!(
                loaded.thumb_tooltip_show_file_size,
                "thumb tooltip file size flag should survive roundtrip"
            );
            assert!(
                loaded.thumb_tooltip_show_modified,
                "thumb tooltip modified flag should survive roundtrip"
            );
            assert!(
                loaded.thumb_tooltip_show_created,
                "thumb tooltip created flag should survive roundtrip"
            );
            assert!(
                loaded.thumb_tooltip_show_video_dimensions,
                "thumb tooltip video dimensions flag should survive roundtrip"
            );
            assert!(
                loaded.thumb_tooltip_show_video_codec,
                "thumb tooltip video codec flag should survive roundtrip"
            );
            assert!(
                loaded.thumb_tooltip_show_location,
                "thumb tooltip location flag should survive roundtrip"
            );
            assert!(
                loaded.thumb_tooltip_show_full_location,
                "thumb tooltip full location flag should survive roundtrip"
            );
            assert!(
                !loaded.thumb_tooltip_show_reading_history_last_read,
                "thumb tooltip reading-history last-read flag should survive roundtrip"
            );
            assert!(
                !loaded.thumb_tooltip_show_reading_history_progress,
                "thumb tooltip reading-history progress flag should survive roundtrip"
            );
            assert_eq!(
                loaded.fullscreen_left_panel_tab,
                FullscreenLeftPanelTab::ViewTrim,
                "fullscreen left panel tab should survive roundtrip"
            );
        }

        /// プロセス内最初の save だけ rotate_db_backups が走り、2 回目以降は走らない。
        /// reset_backup_state_for_test() で flag を戻すと次の save で再び rotate される。
        #[test]
        fn rotation_runs_once_per_session() {
            let env = setup_backup_env();
            let _initial = Settings::load();
            // 初回 user save: rotate_backups が走り、現在の DB を bak1 に snapshot する。
            let s1 = settings_with_favorite("first");
            s1.save();
            assert!(
                db_bak_path(&env, 1).exists(),
                "bak1 should be created by initial rotate (VACUUM INTO snapshot)"
            );
            let bak1_mtime_after_first = std::fs::metadata(db_bak_path(&env, 1))
                .unwrap()
                .modified()
                .unwrap();

            // 同セッション内の 2 回目 save は rotate を走らせない (mtime 不変)。
            // small sleep to ensure mtime granularity allows detection (no-op assert)
            let mut s2 = settings_with_favorite("second");
            s2.add_favorite("xxx".into(), PathBuf::from(r"C:\xxx"));
            s2.save();
            let bak1_mtime_after_second = std::fs::metadata(db_bak_path(&env, 1))
                .unwrap()
                .modified()
                .unwrap();
            assert_eq!(
                bak1_mtime_after_first, bak1_mtime_after_second,
                "second save in same session must not re-rotate bak1"
            );

            // 別セッションを模す: flag リセット。次の save で bak1 → bak2 → ...
            reset_backup_state_for_test();
            let s3 = settings_with_favorite("third");
            s3.save();
            assert!(
                db_bak_path(&env, 2).exists(),
                "bak2 should appear after second session rotation"
            );
        }

        /// 12 回 rotate しても bak10 までしか残らず、bak11 は作られない。
        #[test]
        fn rotation_caps_at_10_generations() {
            let env = setup_backup_env();
            // 初回 boot で settings.db を作る。
            let _ = Settings::load();
            // セッション 1..=12 を模す。
            for i in 1..=12 {
                reset_backup_state_for_test();
                let s = settings_with_favorite(&format!("gen{i}"));
                s.save();
            }
            for n in 1..=10 {
                assert!(
                    db_bak_path(&env, n).exists(),
                    "bak{n} should exist after 12 rotations"
                );
            }
            assert!(
                !db_bak_path(&env, 11).exists(),
                "bak11 must not exist (10 generations only)"
            );
        }

        /// バージョン変化時に `.preupgrade-v<old>` snapshot が VACUUM INTO で作られる。
        #[test]
        fn version_preupgrade_snapshot() {
            let env = setup_backup_env();
            // 初回 boot で settings.db 作成。
            let _ = Settings::load();
            // 旧バージョンを設定済みの状態を作る。Settings::load() が走った後で last_seen_version
            // は現バージョンに更新済みなので、テスト用に旧値を上書き保存する。
            let mut older = settings_with_favorite("preupgrade_target");
            older.last_seen_version = Some("0.0.0-prev-test".to_string());
            older.save();
            // 新セッション: last_seen_version は旧値のまま読み込まれ、version_changed=true
            // で preupgrade snapshot が作られる。
            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert_eq!(
                loaded.last_seen_version.as_deref(),
                Some(env!("CARGO_PKG_VERSION"))
            );
            let pre = crate::data_dir::get().join(format!(
                "settings.db.preupgrade-v{}",
                safe_version_label("0.0.0-prev-test")
            ));
            assert!(
                pre.exists(),
                "preupgrade snapshot should be created at {}",
                pre.display()
            );
            // ファイル単体で開けるか確認 (= SettingsDb として valid な snapshot)。
            let other = tempfile::TempDir::new().unwrap();
            std::fs::copy(&pre, other.path().join("settings.db")).unwrap();
            let restored = crate::settings_db::SettingsDb::open(other.path()).unwrap();
            let restored_settings = restored.load_into_settings().unwrap();
            assert_eq!(
                restored_settings.last_seen_version.as_deref(),
                Some("0.0.0-prev-test")
            );
            let _ = env;
        }

        /// 同じ「前バージョン」名の preupgrade snapshot が既に存在するなら上書きしない。
        #[test]
        fn version_preupgrade_snapshot_not_overwritten() {
            let env = setup_backup_env();
            // 初回 boot で settings.db 作成。
            let _ = Settings::load();
            // 旧バージョンを設定済み状態にする。
            let mut older = settings_with_favorite("collision_target");
            older.last_seen_version = Some("0.0.0-prev-test".to_string());
            older.save();
            // 同じ "前バージョン" 名の snapshot を手作業で配置 (= 既存ファイル相当)。
            let pre = crate::data_dir::get().join(format!(
                "settings.db.preupgrade-v{}",
                safe_version_label("0.0.0-prev-test")
            ));
            std::fs::write(&pre, b"EXISTING_SENTINEL").unwrap();
            reset_backup_state_for_test();
            let _ = Settings::load();
            // 既存ファイルは温存されている (= 上書きしていない)。
            assert_eq!(std::fs::read(&pre).unwrap(), b"EXISTING_SENTINEL");
            let _ = env;
        }

        /// A clean install has no previous version, so recording the initial version marker must
        /// not manufacture an "upgrade from unknown" snapshot. The bootstrap writeback still
        /// persists the marker for a later, genuine version transition.
        #[test]
        fn clean_install_records_version_without_preupgrade_snapshot() {
            let env = setup_backup_env();
            let initial_version = "3.10.0-clean-install-test";
            let loaded = Settings::load_with_meta_for_version(initial_version);

            assert_eq!(
                loaded.settings.last_seen_version.as_deref(),
                Some(initial_version)
            );
            assert_eq!(
                loaded.meta.boot_source,
                crate::settings_db::BootSource::CleanInstall
            );
            assert!(
                std::fs::read_dir(crate::data_dir::get())
                    .unwrap()
                    .flatten()
                    .all(|entry| !entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("settings.db.preupgrade-v")),
                "clean install must not create a false preupgrade snapshot"
            );

            reset_backup_state_for_test();
            let reloaded = Settings::load_with_meta_for_version(initial_version);
            assert_eq!(
                reloaded.settings.last_seen_version.as_deref(),
                Some(initial_version)
            );
            assert!(
                !crate::data_dir::get()
                    .join("settings.db.preupgrade-vunknown")
                    .exists(),
                "later launches must not inherit a false unknown provenance"
            );
            let _ = env;
        }

        /// 真の初回起動 (= 何もない dir) では SQLite 経路でも save 抑止は立たず、
        /// CleanInstall として settings.db が作られる。
        #[test]
        fn pristine_first_launch() {
            let env = setup_backup_env();
            let loaded = Settings::load();
            assert_eq!(loaded.favorites.len(), 0);
            assert_eq!(
                loaded.ring_shortcuts.mouse_back_forward_action,
                crate::ring_shortcut::MouseBackForwardActionId::None
            );
            assert_eq!(
                loaded.ring_shortcuts.mouse_buttons_grid.back,
                crate::ring_shortcut::RingActionId::GridHistoryBack
            );
            assert_eq!(
                loaded.ring_shortcuts.mouse_buttons_grid.forward,
                crate::ring_shortcut::RingActionId::GridHistoryForward
            );
            assert!(
                loaded.ring_shortcuts.mouse_nav_prompt_done,
                "clean install should silently accept the new mouse back/forward default"
            );
            // load() 内で migration/version トリガで save() が走るか、または明示的に save。
            let mut s = loaded;
            s.add_favorite("first_install".into(), PathBuf::from(r"C:\first"));
            s.save();
            assert!(
                data_db_path(&env).exists(),
                "settings.db must exist after first save"
            );
            let reloaded = Settings::load();
            assert_eq!(reloaded.favorites[0].name, "first_install");
        }

        #[test]
        fn section1335_normal_load_persists_legacy_projection_without_user_rotation() {
            let _env = setup_backup_env();
            let mut legacy = Settings::load();
            legacy.startup_list_restore = None;
            legacy.last_folder = Some(PathBuf::from(r"C:\books\released.zip"));
            legacy.last_cursor_name = Some("page.png".into());
            legacy.last_cursor_rows_above = Some(3);
            legacy.save();
            reset_backup_state_for_test();
            let migrated = Settings::load();
            let expected = Some(StartupListRestore::V1 {
                target: StartupListTarget::PhysicalList {
                    logical_path: legacy.last_folder.clone().unwrap(),
                    zip_prefix: None,
                },
                cursor: Some(ListCursorHint {
                    name: "page.png".into(),
                    rows_above: Some(3),
                }),
            });
            assert_eq!(migrated.startup_list_restore, expected);
            assert!(
                !BACKUP_DONE_THIS_SESSION.load(Ordering::Relaxed),
                "load-time migration must not consume the user-save rotation"
            );
            assert_eq!(
                crate::settings_db::SettingsDb::open(&crate::data_dir::get())
                    .unwrap()
                    .load_into_settings()
                    .unwrap()
                    .startup_list_restore,
                expected
            );
            assert_eq!(Settings::load().startup_list_restore, expected);
        }

        /// settings.db を壊して bak1 から復旧されるシナリオ (= spec §5 decision tree)。
        #[test]
        fn corrupt_main_recovers_from_bak() {
            let env = setup_backup_env();
            // 初回 boot + 1 回 save で bak1 を作る (= rotate_backups で VACUUM INTO)。
            let _ = Settings::load();
            let s = settings_with_favorite("good_state");
            s.save();
            assert!(db_bak_path(&env, 1).exists());
            // main DB を壊す。WAL / SHM も削除して状態を綺麗に。
            std::fs::write(data_db_path(&env), b"NOT A SQLITE DB").unwrap();
            let _ = std::fs::remove_file(crate::data_dir::get().join("settings.db-wal"));
            let _ = std::fs::remove_file(crate::data_dir::get().join("settings.db-shm"));
            reset_backup_state_for_test();
            let loaded = Settings::load();
            assert_eq!(
                loaded.favorites[0].name, "good_state",
                "should recover from bak1"
            );
        }

        /// 全壊 (= main 壊、bak も無く JSON も無い) で開けない状況なら save 抑止。
        /// SQLite 経路では Corrupted 検出時に main DB を quarantine するので、
        /// 元ファイルは `.corrupted-<ts>-<seq>` にリネームされる。
        #[test]
        fn failed_fallback_sets_save_suppressed() {
            let env = setup_backup_env();
            // main を壊し、bak を一切置かない、JSON も無い状態を作る。
            std::fs::write(data_db_path(&env), b"NOT A SQLITE DB").unwrap();
            let loaded = Settings::load();
            // boot は FailedFallbackDefault に倒れ、save 抑止フラグが立つ。
            assert!(MAIN_UNREADABLE_THIS_SESSION.load(Ordering::Relaxed));
            assert!(crate::settings_db::save_suppressed());
            // 続く save() は no-op (= 新しい main DB は作られない、quarantine もうこれ以上発生しない)。
            let mut s = loaded.clone();
            s.add_favorite("ignored".into(), PathBuf::from(r"C:\ignored"));
            s.save();
            // 壊れた main は quarantine されて `.corrupted-*` にリネーム済み。
            // 新しい settings.db は作られない (= save 抑止)。
            assert!(
                !data_db_path(&env).exists(),
                "after FailedFallbackDefault, suppressed save must not create a new settings.db"
            );
            let mut found_corrupted = false;
            for entry in std::fs::read_dir(crate::data_dir::get()).unwrap().flatten() {
                if entry.file_name().to_string_lossy().contains(".corrupted-") {
                    found_corrupted = true;
                    break;
                }
            }
            assert!(
                found_corrupted,
                "corrupt main should be quarantined as .corrupted-*"
            );
            let _ = env;
        }

        /// Codex P2 v13 (2026-05-14): `Settings::load()` 内の migration/version
        /// writeback が rotation を消費しないこと。次の真の user save が初めて
        /// rotation を発火させて bak1 を作る。
        #[test]
        fn load_writeback_does_not_consume_rotation() {
            let env = setup_backup_env();
            // 初回 boot で clean install → settings.db 作成。load() 内部で
            // initial version marker のため save_internal_no_rotation が走る。
            // ここで rotation が走ってしまっていないか確認する。
            let _ = Settings::load();
            // bak1 はまだ無いはず (= load() 内 writeback が rotation を発火させていない)。
            assert!(
                !db_bak_path(&env, 1).exists(),
                "load()-internal writeback must NOT trigger rotation (bak1 should not exist yet)"
            );
            // BACKUP_DONE_THIS_SESSION も立っていないはず。
            assert!(
                !BACKUP_DONE_THIS_SESSION.load(Ordering::Relaxed),
                "BACKUP_DONE_THIS_SESSION must not be set by load()-internal save"
            );
            // 次の **user** save で初めて rotation が走り bak1 が作られる。
            let s = settings_with_favorite("real_user_save");
            s.save();
            assert!(
                db_bak_path(&env, 1).exists(),
                "first user save() should now create bak1 (rotation finally consumed)"
            );
        }

        /// diag log がブート経路を 1 行記録する (Codex P2 #3 の SQLite 等価)。
        #[test]
        fn diag_log_records_boot_path() {
            let env = setup_backup_env();
            let _ = Settings::load();
            let diag = crate::data_dir::logs_dir().join("settings.log");
            assert!(diag.exists(), "settings.log should be created");
            let content = std::fs::read_to_string(&diag).unwrap();
            // boot path or migration kind が記録されている。
            assert!(
                content.contains("settings_db: boot") || content.contains("settings: boot source"),
                "diag log should mention boot path, got:\n{content}"
            );
            let _ = env;
        }
    }

    #[test]
    fn flipbook_settings_default_roundtrip_and_sanitize() {
        use crate::flipbook::model::{FlipbookMode, FlipbookOrder};
        for settings in [
            super::Settings::default(),
            serde_json::from_str("{}").unwrap(),
        ] {
            assert_eq!(settings.flipbook_fps, 12);
            assert_eq!(settings.flipbook_mode, FlipbookMode::Loop);
            assert_eq!(settings.flipbook_order, FlipbookOrder::List);
        }
        let configured = super::Settings {
            flipbook_fps: 24,
            flipbook_mode: FlipbookMode::PingPong,
            flipbook_order: FlipbookOrder::Shuffle,
            ..Default::default()
        };
        let restored: super::Settings =
            serde_json::from_value(serde_json::to_value(&configured).unwrap()).unwrap();
        assert_eq!(restored.flipbook_fps, configured.flipbook_fps);
        assert_eq!(restored.flipbook_mode, configured.flipbook_mode);
        assert_eq!(restored.flipbook_order, configured.flipbook_order);
        for (input, expected) in [(0, 1), (7, 6), (13, 12), (u32::MAX, 60)] {
            let mut settings = super::Settings {
                flipbook_fps: input,
                ..Default::default()
            };
            settings.sanitize();
            assert_eq!(settings.flipbook_fps, expected);
        }
    }

    #[test]
    fn depth_parallax_settings_default_roundtrip_and_sanitize() {
        let defaults: super::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            defaults.depth_parallax,
            crate::depth_parallax::DepthParallaxSettings::default()
        );
        let mut configured = defaults;
        configured.depth_parallax.motion = crate::depth_parallax::MotionKind::FigureEight;
        configured.depth_parallax.strength = 0.035;
        configured.depth_parallax.period_secs = 7.0;
        configured.depth_parallax.focus = 0.7;
        configured.depth_parallax.shape_depth = false;
        let restored: super::Settings =
            serde_json::from_value(serde_json::to_value(&configured).unwrap()).unwrap();
        assert_eq!(restored.depth_parallax, configured.depth_parallax);
        let mut live = restored;
        let mut stale_draft = super::Settings::default();
        stale_draft.overwrite_non_preferences_from(&mut live);
        assert_eq!(stale_draft.depth_parallax, configured.depth_parallax);
        configured.depth_parallax.strength = 1.0;
        configured.depth_parallax.period_secs = 0.0;
        configured.depth_parallax.focus = -1.0;
        configured.sanitize();
        assert_eq!(configured.depth_parallax.strength, 0.05);
        assert_eq!(configured.depth_parallax.period_secs, 1.0);
        assert_eq!(configured.depth_parallax.focus, 0.0);
    }

    #[test]
    fn clipboard_capture_settings_default_off_and_roundtrip() {
        let defaults: super::Settings = serde_json::from_str("{}").unwrap();
        assert!(!defaults.clipboard_capture_image_enabled);
        assert!(!defaults.clipboard_capture_html_enabled);
        assert_eq!(defaults.clipboard_capture_min_short_side_px, 100);
        assert!(defaults.clipboard_capture_output_dir.is_none());
        let configured = super::Settings {
            clipboard_capture_image_enabled: true,
            clipboard_capture_html_enabled: true,
            clipboard_capture_min_short_side_px: 240,
            clipboard_capture_output_dir: Some(std::path::PathBuf::from("C:/captures/clipboard")),
            ..defaults
        };
        let restored: super::Settings =
            serde_json::from_value(serde_json::to_value(&configured).unwrap()).unwrap();
        assert!(restored.clipboard_capture_image_enabled);
        assert!(restored.clipboard_capture_html_enabled);
        assert_eq!(restored.clipboard_capture_min_short_side_px, 240);
        assert_eq!(
            restored.clipboard_capture_output_dir,
            configured.clipboard_capture_output_dir
        );
    }

    #[test]
    fn clipboard_capture_minimum_is_bounded() {
        let mut live = super::Settings {
            clipboard_capture_min_short_side_px: u32::MAX,
            ..Default::default()
        };
        live.sanitize();
        assert_eq!(
            live.clipboard_capture_min_short_side_px,
            super::CLIPBOARD_CAPTURE_MIN_SHORT_SIDE_MAX_PX
        );
    }
}

impl Settings {
    /// A lightweight immutable scan snapshot, without copying histories, preset rows or VST state.
    pub(crate) fn thumbnail_source_discovery_snapshot(&self) -> Self {
        Self {
            book_root: self.book_root.clone(),
            tag_view_sort: self.tag_view_sort,
            // Rating preparation also builds representative survival keys.
            thumb_cover_auto_crop: self.thumb_cover_auto_crop,
            thumb_cover_auto_crop_binding: self.thumb_cover_auto_crop_binding,
            thumb_cover_auto_crop_folders: self.thumb_cover_auto_crop_folders,
            file_type_visibility: self.file_type_visibility.clone(),
            skip_image_if_video_exists: self.skip_image_if_video_exists,
            video_thumb_use_sidecar_image: self.video_thumb_use_sidecar_image,
            show_hidden_files: self.show_hidden_files,
            archive_file_handling: self.archive_file_handling,
            epub_file_handling: self.epub_file_handling,
            skip_duplicate_images: self.skip_duplicate_images,
            image_ext_priority: self.image_ext_priority.clone(),
            susie_enabled: self.susie_enabled,
            indexer_speed_profile: self.indexer_speed_profile,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod thumbnail_discovery_book_policy_tests {
    use super::Settings;

    #[test]
    fn thumbnail_discovery_snapshot_keeps_custom_bookshelf_sidecar_policy() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = temp.path().join("custom-shelf");
        let book = shelf.join("Book");
        let ordinary = temp.path().join("ordinary");
        for folder in [&book, &ordinary] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("page.mp4"), b"video").unwrap();
            std::fs::write(folder.join("page.png"), b"image").unwrap();
        }
        let mut live = Settings {
            book_root: Some(shelf.clone()),
            skip_image_if_video_exists: true,
            video_thumb_use_sidecar_image: true,
            ..Settings::default()
        };
        let snapshot = live.thumbnail_source_discovery_snapshot();
        assert_eq!(snapshot.book_root, Some(shelf.clone()));
        live.book_root = Some(temp.path().join("changed"));
        assert_eq!(snapshot.book_root, Some(shelf));
        let sources = crate::app::folder_scan::discover_aggregate_video_sidecars_while(
            &snapshot,
            &[book.join("page.mp4"), ordinary.join("page.mp4")],
            64,
            || true,
        )
        .unwrap();
        assert_eq!(sources.by_video_path.len(), 1);
        assert_eq!(
            sources
                .by_video_path
                .get(&crate::path_key::normalize_keep_drive(
                    &ordinary.join("page.mp4")
                )),
            Some(&ordinary.join("page.png"))
        );
        assert!(
            !sources
                .by_video_path
                .contains_key(&crate::path_key::normalize_keep_drive(
                    &book.join("page.mp4")
                ))
        );
    }
}

impl serde::Serialize for Settings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Settings::serialize(self, serializer)
    }
}
impl<'de> serde::Deserialize<'de> for Settings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
        if let Some(map) = value.as_object_mut() {
            canonicalize_video_margin_color(map);
            crate::same_name_folder_book::canonicalize(map).map_err(serde::de::Error::custom)?;
            if let Err(error) = canonicalize_container_icon_kinds(map) {
                log::warn!("{error}; using default container icon selection");
            }
        }
        let mut settings =
            Settings::deserialize(value).map_err(<D::Error as serde::de::Error>::custom)?;
        if !settings.save_search_input_history {
            settings.search_input_history.clear();
        }
        Ok(settings)
    }
}

#[cfg(test)]
mod search_input_history_tests {
    use super::*;
    use crate::ui_pinned_search::PinnedSearchKind as Kind;

    #[test]
    fn search_input_history_remove_matches_exact_value_and_preserves_other_kinds_and_order() {
        let mut history = SearchInputHistory::default();
        for kind in Kind::ALL {
            history.record(kind, "oldest");
            history.record(kind, "Cat");
            history.record(kind, "cat");
            history.record(kind, "newest");
        }
        for kind in Kind::ALL {
            assert!(!history.remove(kind, " Cat "));
            assert!(history.remove(kind, "Cat"));
            assert!(!history.remove(kind, "Cat"));
            assert_eq!(history.entries(kind), ["newest", "cat", "oldest"]);
        }
        assert!(history.remove(Kind::Local, "cat"));
        assert_eq!(history.entries(Kind::Local), ["newest", "oldest"]);
        for kind in [Kind::Container, Kind::Metadata, Kind::Everything] {
            assert_eq!(history.entries(kind), ["newest", "cat", "oldest"]);
        }
    }

    #[test]
    fn search_input_history_records_normalized_recent_queries_per_kind() {
        let mut history = SearchInputHistory::default();
        for kind in Kind::ALL {
            history.record(kind, "  猫  ");
            history.record(kind, "Cat");
            history.record(kind, "cat");
            history.record(kind, " \t\n ");
            history.record(kind, &"語".repeat(1_001));
            history.record(kind, " 猫 ");
            assert_eq!(history.entries(kind), ["猫", "cat", "Cat"]);
        }
        assert_eq!(history.len(), 12);
        history.record(Kind::Local, &"語".repeat(1_000));
        assert_eq!(history.entries(Kind::Local)[0].chars().count(), 1_000);
        assert_eq!(history.entries(Kind::Container).len(), 3);
        for i in 0..25 {
            history.record(Kind::Local, &format!("query-{i}"));
        }
        assert_eq!(history.entries(Kind::Local).len(), 20);
        assert_eq!(history.entries(Kind::Local)[0], "query-24");
        assert_eq!(history.entries(Kind::Local)[19], "query-5");
        history.clear();
        assert_eq!(history.len(), 0);
    }

    #[test]
    fn search_input_history_deserialize_drops_invalid_values_and_preserves_newest_order() {
        let mut entries = vec![
            serde_json::json!("  newest  "),
            serde_json::json!("newest"),
            serde_json::json!(null),
            serde_json::json!(42),
            serde_json::json!({}),
            serde_json::json!(" \t "),
            serde_json::json!("語".repeat(1_001)),
            serde_json::json!("Newest"),
        ];
        entries.extend((0..25).map(|i| serde_json::json!(format!("older-{i}"))));
        let history: SearchInputHistory = serde_json::from_value(serde_json::json!({
            "container": entries, "local": false, "metadata": ["  item  "],
            "everything": [" file: ", false], "unknown": ["ignored"]
        }))
        .unwrap();
        assert_eq!(history.entries(Kind::Container).len(), 20);
        assert_eq!(&history.entries(Kind::Container)[..2], ["newest", "Newest"]);
        assert_eq!(history.entries(Kind::Container)[19], "older-17");
        assert!(history.entries(Kind::Local).is_empty());
        assert_eq!(history.entries(Kind::Metadata), ["item"]);
        assert_eq!(history.entries(Kind::Everything), ["file:"]);
        for value in [
            serde_json::json!(null),
            serde_json::json!(42),
            serde_json::json!([]),
        ] {
            let history: SearchInputHistory = serde_json::from_value(value).unwrap();
            assert_eq!(history.len(), 0);
        }
        assert!(!format!("{history:?}").contains("newest"));
    }

    #[test]
    fn search_input_history_sqlite_roundtrip_clear_and_old_missing_keys() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
        let mut settings = Settings::default();
        for kind in Kind::ALL {
            settings.search_input_history.record(kind, kind.label());
        }
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.save_search_input_history);
        assert_eq!(loaded.search_input_history, settings.search_input_history);
        settings.search_input_history.clear();
        db.save_full(&settings).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().search_input_history.len(),
            0
        );
        settings.save_search_input_history = false;
        settings
            .search_input_history
            .record(Kind::Local, "should-disappear");
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(!loaded.save_search_input_history);
        assert_eq!(loaded.search_input_history.len(), 0);
        drop(db);
        let conn = rusqlite::Connection::open(temp.path().join("settings.db")).unwrap();
        conn.execute("DELETE FROM settings_kv WHERE key IN ('save_search_input_history', 'search_input_history')", []).unwrap();
        drop(conn);
        let db = crate::settings_db::SettingsDb::open(temp.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.save_search_input_history);
        assert_eq!(loaded.search_input_history.len(), 0);
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.save_search_input_history);
        assert_eq!(old.search_input_history.len(), 0);
    }
}

/// Split the released shared margin color before defaults or partial merges apply.
/// A present video key wins, including malformed values that callers must validate.
/// Invalid legacy input stays on its original key for validation, without a duplicate issue.
pub(crate) fn canonicalize_video_margin_color(
    map: &mut serde_json::Map<String, serde_json::Value>,
) {
    if !map.contains_key("fullscreen_video_margin_color") {
        if let Some(color) = map.get("fullscreen_image_margin_color").cloned() {
            if serde_json::from_value::<[u8; 3]>(color.clone()).is_ok() {
                map.insert("fullscreen_video_margin_color".into(), color);
            }
        }
    }
}

/// Convert the released all-or-nothing preference before defaults or partial merges apply.
/// A present new key wins even when malformed; each entry point validates it normally.
pub(crate) fn canonicalize_container_icon_kinds(
    map: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    let legacy = map.remove("thumb_container_type_icon_only");
    if !map.contains_key("thumb_container_icon_kinds") {
        if let Some(value) = legacy {
            let old = value
                .as_bool()
                .ok_or_else(|| "invalid bool for thumb_container_type_icon_only".to_string())?;
            let kinds = if old {
                crate::grid_item::ContainerIconKinds::ALL
            } else {
                crate::grid_item::ContainerIconKinds::NONE
            };
            map.insert(
                "thumb_container_icon_kinds".into(),
                serde_json::to_value(kinds).expect("icon kinds are serializable"),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod pinned_search_settings_tests {
    use super::*;
    use crate::ui_pinned_search::PinnedSearchKind as Kind;
    #[test]
    fn section1409_settings_default_roundtrip_unknown_and_live_carry() {
        let defaults = Settings::default();
        let missing: Settings = serde_json::from_str("{}").unwrap();
        for settings in [&defaults, &missing] {
            assert!(Kind::ALL.into_iter().all(|kind| !kind.pinned(settings)));
            assert!(
                Kind::ALL
                    .into_iter()
                    .all(|kind| !settings.toolbar_section_new_row.contains(&kind.section()))
            );
        }
        let order = ToolbarSectionId::default_order();
        let folder = order
            .iter()
            .position(|id| *id == ToolbarSectionId::Folder)
            .unwrap();
        assert_eq!(&order[folder + 1..], &Kind::ALL.map(Kind::section));
        let mut live = Settings::default();
        live.show_toolbar_search_local = true;
        live.show_toolbar_search_everything = true;
        live.toolbar_section_order = Kind::ALL.map(Kind::section).into_iter().rev().collect();
        live.toolbar_section_new_row = vec![ToolbarSectionId::SearchEverything];
        let mut edited = defaults.preferences_snapshot();
        edited.overwrite_non_preferences_from(&mut live);
        let value = serde_json::to_value(&edited).unwrap();
        let loaded: Settings = serde_json::from_value(value).unwrap();
        assert!(loaded.show_toolbar_search_local && loaded.show_toolbar_search_everything);
        assert!(!loaded.show_toolbar_search_container && !loaded.show_toolbar_search_metadata);
        let future: Vec<ToolbarSectionId> = serde_json::from_str(
            r#"["SearchLocal", "FutureSearch", "SearchEverything", "SearchLocal"]"#,
        )
        .unwrap();
        assert_eq!(future[1], ToolbarSectionId::Unknown);
        let complete = ToolbarSectionId::ordered_with_fallback(&future);
        assert_eq!(
            &complete[..2],
            &[
                ToolbarSectionId::SearchLocal,
                ToolbarSectionId::SearchEverything
            ]
        );
        assert_eq!(complete.len(), order.len());
    }
}

#[cfg(test)]
mod label_margin_settings_tests {
    use super::*;

    #[test]
    fn seek_page_label_position_defaults_missing_roundtrip_and_unknown() {
        for settings in [Settings::default(), serde_json::from_str("{}").unwrap()] {
            assert_eq!(
                settings.fullscreen_seek_page_label_position,
                FullscreenSeekPageLabelPosition::FollowBar
            );
        }
        for &position in FullscreenSeekPageLabelPosition::all() {
            let settings = Settings {
                fullscreen_seek_page_label_position: position,
                ..Settings::default()
            };
            let loaded: Settings =
                serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
            assert_eq!(loaded.fullscreen_seek_page_label_position, position);
        }
        let unknown: FullscreenSeekPageLabelPosition =
            serde_json::from_str(r#""FuturePosition""#).unwrap();
        assert_eq!(unknown, FullscreenSeekPageLabelPosition::Unknown);
        assert_eq!(
            unknown.normalized(),
            FullscreenSeekPageLabelPosition::FollowBar
        );
    }

    #[test]
    fn video_margin_color_defaults_legacy_migration_and_explicit_precedence() {
        for settings in [Settings::default(), serde_json::from_str("{}").unwrap()] {
            assert_eq!(
                settings.fullscreen_image_margin_color,
                FULLSCREEN_IMAGE_MARGIN_COLOR_DEFAULT
            );
            assert_eq!(
                settings.fullscreen_video_margin_color,
                FULLSCREEN_IMAGE_MARGIN_COLOR_DEFAULT
            );
        }
        let old: Settings = serde_json::from_value(serde_json::json!({
            "fullscreen_image_margin_color": [17, 34, 51]
        }))
        .unwrap();
        assert_eq!(old.fullscreen_video_margin_color, [17, 34, 51]);
        let separate: Settings = serde_json::from_value(serde_json::json!({
            "fullscreen_image_margin_color": [17, 34, 51],
            "fullscreen_video_margin_color": [90, 80, 70]
        }))
        .unwrap();
        assert_eq!(separate.fullscreen_image_margin_color, [17, 34, 51]);
        assert_eq!(separate.fullscreen_video_margin_color, [90, 80, 70]);
        assert!(
            serde_json::from_value::<Settings>(serde_json::json!({
                "fullscreen_image_margin_color": [17, 34, 51],
                "fullscreen_video_margin_color": [1, 2, 3, 4]
            }))
            .is_err()
        );
    }
}

#[cfg(test)]
mod numeric_1031_filter_range_tests {
    use super::*;
    use FacetRangeSide::{Lower, Upper};

    #[test]
    fn numeric_1031_date_component_empty_range_and_month_length() {
        use FacetDateComponent::{Month, Year};
        assert_eq!(
            facet_date_component_edit(
                FacetCalendarDate::new(2027, 8, 20),
                Month,
                1,
                Some(FacetCalendarDate::new(2026, 6, 15)),
                Lower
            ),
            None
        );
        assert_eq!(
            facet_date_component_edit(FacetCalendarDate::new(2024, 2, 29), Year, 2025, None, Lower),
            Some(FacetCalendarDate::new(2025, 2, 28))
        );
        assert_eq!(facet_page_count_edit_range(Some(0), Lower), 0..=u32::MAX);
        assert_eq!(facet_integer_edit_range(Some(0), Lower), 0..=0);
    }

    #[test]
    fn numeric_1031_reversed_date_label_matches_read_normalization() {
        let reversed = FacetDatePreset::Range {
            start: Some(FacetCalendarDate::new(2027, 8, 20)),
            end: Some(FacetCalendarDate::new(2026, 6, 15)),
        };
        assert_eq!(reversed.label(), "2026-06-15〜2027-08-20");
        assert_eq!(reversed.label(), reversed.sanitized().label());
    }

    #[test]
    fn size_edit_range_rounds_each_endpoint_in_its_own_unit() {
        assert_eq!(
            facet_size_edit_range(FacetSizeUnit::KB, Some(1024 * 1024), Lower),
            Some(0..=1024)
        );
        assert_eq!(
            facet_size_edit_range(FacetSizeUnit::MB, Some(1025 * 1024), Upper),
            Some(2..=u32::MAX)
        );
        assert_eq!(
            facet_size_edit_range(FacetSizeUnit::KB, Some(u64::MAX), Upper),
            None
        );
        assert_eq!(
            facet_size_edit_range(FacetSizeUnit::GB, None, Upper),
            Some(0..=u32::MAX)
        );
    }

    #[test]
    fn bounded_filter_edits_are_unchanged_by_read_normalization() {
        for side in [Lower, Upper] {
            let sibling = FacetCalendarDate::new(2026, 6, 15);
            let range = facet_date_edit_range(Some(sibling), side).unwrap();
            for requested in [
                FacetCalendarDate::new(2025, 1, 1),
                FacetCalendarDate::new(2027, 1, 1),
            ] {
                let edited = requested.clamp(*range.start(), *range.end());
                let (start, end) = if side == Lower {
                    (edited, sibling)
                } else {
                    (sibling, edited)
                };
                let preset = FacetDatePreset::Range {
                    start: Some(start),
                    end: Some(end),
                };
                assert_eq!(preset.sanitized(), preset);
            }
            let range = facet_integer_edit_range(Some(30), side);
            for requested in [0, 25, 99, u32::MAX] {
                let edited = requested.clamp(*range.start(), *range.end());
                let (min, max) = if side == Lower {
                    (edited, 30)
                } else {
                    (30, edited)
                };
                let duration = FacetDurationPreset::Range {
                    min: Some(min),
                    max: Some(max),
                };
                let pages = FacetPageCountPreset::Range {
                    min: Some(min),
                    max: Some(max),
                };
                assert_eq!(duration.sanitized(), duration);
                // Page count uses zero as "unspecified", unlike duration.
                // Keep that existing reader rule and check the effective filter,
                // rather than requiring the stored Option representation to match.
                let expected_pages = FacetPageCountPreset::Range {
                    min: (min > 0).then_some(min),
                    max: (max > 0).then_some(max),
                };
                assert_eq!(pages.sanitized(), expected_pages);
                assert_eq!(expected_pages.sanitized(), expected_pages);
                assert_eq!(pages.range_pages(), (min.max(1), Some(max)));
                for count in [0, 1, 29, 30, 31, u32::MAX] {
                    let expected = count > 0 && count >= min.max(1) && count <= max;
                    assert_eq!(pages.matches_pages(count), expected);
                    assert_eq!(expected_pages.matches_pages(count), expected);
                }
            }
            let range = facet_size_edit_range(FacetSizeUnit::KB, Some(1024 * 1024), side).unwrap();
            let edited = FacetSizeValue::new(
                2048_u32.clamp(*range.start(), *range.end()),
                FacetSizeUnit::KB,
            );
            let sibling = FacetSizeValue::new(1, FacetSizeUnit::MB);
            let (min, max) = if side == Lower {
                (edited, sibling)
            } else {
                (sibling, edited)
            };
            let size = FacetSizePreset::Range {
                min: Some(min),
                max: Some(max),
            };
            assert_eq!(size.sanitized(), size);
        }
    }

    #[test]
    fn date_evaluation_sanitizes_imported_reversed_dates() {
        let now = 1_767_268_800;
        let today = local_calendar_date_from_unix(now);
        let preset = FacetDatePreset::Range {
            start: Some(FacetCalendarDate::new(
                today.year + 1,
                today.month,
                today.day,
            )),
            end: Some(FacetCalendarDate::new(
                today.year - 1,
                today.month,
                today.day,
            )),
        };
        assert!(preset.matches_mtime(now, now));
        assert_eq!(
            preset.matches_mtime(now, now),
            preset.sanitized().matches_mtime(now, now)
        );
    }
}

#[cfg(test)]
mod playback_speed_cycle_tests {
    use super::*;

    #[test]
    fn playback_speed_cycle_sanitize_and_missing_legacy_field() {
        for invalid in [vec![], vec![1.0], vec![1.0, 1.0], vec![f64::NAN, 0.6, 9.0]] {
            assert_eq!(sanitized_video_speed_cycle(&invalid), vec![1.0, 1.5, 2.0]);
        }
        assert_eq!(
            sanitized_video_speed_cycle(&[3.0, 1.5, f64::NAN, 0.6, 0.5, 1.5]),
            vec![0.5, 1.5, 3.0]
        );
        let mut legacy = serde_json::to_value(Settings::default()).unwrap();
        legacy.as_object_mut().unwrap().remove("video_speed_cycle");
        let loaded: Settings = serde_json::from_value(legacy).unwrap();
        assert_eq!(loaded.video_speed_cycle, vec![1.0, 1.5, 2.0]);
        let mut loaded = loaded;
        loaded.video_speed_cycle = vec![3.0, 0.5, 0.5, 0.6];
        loaded.sanitize();
        assert_eq!(loaded.video_speed_cycle, vec![0.5, 3.0]);
    }
}
