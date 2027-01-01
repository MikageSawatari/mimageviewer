//! 設定永続化 SQLite バックエンド (Phase 1)。
//!
//! `%APPDATA%/mimageviewer/settings.db` に `Settings` を保存する。詳細設計は
//! [docs/settings-sqlite-migration.md](../../docs/settings-sqlite-migration.md)
//! を参照。
//!
//! ## ラウンドトリップ戦略
//!
//! `Settings` 構造体には 80+ フィールドあり、手で全部 SQL カラムに展開するのは
//! メンテ不能。そこで:
//!
//! 1. `serde_json::to_value(&settings)` で全フィールドを `Value::Object` に変換
//! 2. **複合フィールド** (`favorites` / `tags` / `video_resume_positions` /
//!    `vst3_plugins` / `vst3_chain_slots` / `recent_open_with_apps` /
//!    `custom_open_with_apps` / `external_tools`) は別テーブルに切り出してから Map から remove
//! 3. 残り全部を `settings_kv (key, value)` に JSON 値そのままで格納
//!
//! ロード時は逆に複合テーブル → typed struct → JSON Value → Map に挿入してから
//! `serde_json::from_value::<Settings>(Map)` で復元する。ただし
//! `recent_open_with_apps` は互換性維持専用で、テーブル・行・移行だけを残し、通常の
//! 読み書きでは触らない。
//!
//! これにより:
//! - `Settings` に新フィールドが追加されても schema を変えずに自動的に永続化される
//! - 既存の `serde(default)` 属性が「DB 側で欠落していたらデフォルト値」として
//!   そのまま機能する (= 旧 DB を新コードで開いても安全)
//! - 複合テーブルは hash skip (VST3) や hot-path upsert (video_resume_positions)
//!   などの最適化を別個に適用できる

use miv_startup::{Lane, Outcome, Stage, WatchSlot, span, watch_handle};
use std::cell::Cell;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::external_tool::{
    DEFAULT_PDF_RENDER_LONG_EDGE, ExternalTool, ExternalToolId, ExternalToolLaunch, PayloadPolicy,
    SelectionPolicy, SpreadPolicy, VideoPolicy, classify_legacy_recent_launch,
};
use crate::settings::{
    AgentLevel, FavoriteCoverAutoCropPreference, FavoriteEntry, IdlePrepareRange,
    LegacyOpenWithApp, PermissionSnapshot, RecentApp, Settings, TagDef, Vst3ChainPresetSlot,
    Vst3ChainPresetSlots, Vst3PluginEntry,
};

const SCHEMA_VERSION: &str = "1";
const EXTERNAL_TOOLS_MIGRATION_META_KEY: &str = "external_tools_migrated_from_custom_open_with";
const RECENT_OPEN_WITH_LAUNCH_MIGRATION_META_KEY: &str = "recent_open_with_apps_launch_classified";
const FOLDER_THUMB_SORT_DEFAULT_V2_META_KEY: &str = "folder_thumb_sort_default_v2";
const SINGLETON_ENDPOINT_MIGRATION_META_KEY: &str = "singleton_spread_endpoints_v1";
const REMOTE_LISTING_SETTINGS_SQL: &str = r#"SELECT key, value FROM settings_kv WHERE key IN (
    'file_type_visibility', 'sort_order', 'listing_shuffle_seed', 'rating_sort_unrated_position', 'show_hidden_files', 'grid_display_order',
    'archive_file_handling', 'archive_convert_without_dialog', 'epub_file_handling',
    'same_name_folder_book', 'skip_zip_if_folder_exists', 'skip_archive_if_zip_exists', 'skip_epub_if_pdf_exists',
    'skip_image_if_video_exists', 'video_thumb_use_sidecar_image', 'audio_thumbnail_indicator',
    'skip_duplicate_images', 'image_ext_priority', 'book_root',
    'folder_thumb_sort', 'folder_thumb_depth', 'folder_thumb_layout',
    'auto_fullscreen_zip_pdf', 'auto_fullscreen_image_folders', 'book_open_resume',
    'detached_viewer_open_images_in_window', 'thumb_aspect', 'thumb_aspect_auto'
)"#;

/// `settings_kv` に格納する**しない** (= 専用テーブルに切り出される) フィールド名一覧。
/// `Settings` の serde フィールド名と一致させる。
///
/// ⚠️ **将来このリストを増やす場合の migration 注意点** (Codex P3 2026-05-13):
/// 既存環境ではこのキーが `settings_kv` に旧 JSON のままで残っている。`build_settings_from_db`
/// は `read_settings_kv` で map にそれを取り込んだ後、空の新テーブル由来の値で
/// **上書きしてしまう** (`map.insert("vst3_plugins", ...)` が既存値を破棄するため)。
///
/// 新しい complex field をこのリストに追加するときは:
///   1. 同じ load パス内で、新テーブルが空のときだけ legacy JSON を残す分岐を入れる、
///   2. または起動時に一度限りの `settings_kv → 新テーブル` migration step を追加し、
///      完了後 `settings_kv` 側の row を削除する、
///
/// のどちらかを行うこと。**何もせず追加すると初回起動でユーザー設定が消える。**
///
/// `external_tools` は v3.5.0 から専用テーブルが正本。旧 `settings_kv` にこのキーを
/// 書いた版は無く、それ以前の登録は専用の `custom_open_with_apps` →
/// `external_tools` migration で保護する。
/// `video_watched_to_end` も導入時から専用テーブルで、旧 JSON の kv 行は存在しない。
const COMPLEX_FIELDS: &[&str] = &[
    "favorites",
    "tags",
    "video_resume_positions",
    "video_watched_to_end",
    "video_audio_track_choices",
    "vst3_plugins",
    "vst3_chain_slots",
    "recent_open_with_apps",
    "custom_open_with_apps",
    "external_tools",
];

// ---------------------------------------------------------------------------
// SettingsDbError
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub enum SettingsDbError {
    /// SQLite open / I/O 系の transient エラー (= 再起動で直る可能性あり)。
    /// 呼び出し側は `MAIN_UNREADABLE_THIS_SESSION` を立てて save を抑止する。
    Transient(rusqlite::Error),
    /// DB ファイルが壊れている (NotADatabase / DatabaseCorrupt / integrity_check 失敗)。
    /// 呼び出し側は `.corrupted-<ts>` に quarantine してから bak を試行する。
    Corrupted(String),
    /// DB は物理的に正常だが、このバイナリが知らない設定値を含んでいる。
    /// 新しい版で保存した設定を古い版で開いた場合など。quarantine / bak 復旧は
    /// 行わず、ファイルをそのまま残して本セッションの保存を抑止する。
    Incompatible(String),
    /// 権限エラー (% APPDATA% が ReadOnly 等)。
    Permission(rusqlite::Error),
    /// `create_new` が呼ばれたが既に bootstrap 済み DB が存在する状態
    /// (Codex P2 v7 2026-05-13)。Phase 2 の decision tree が family を transient で
    /// 見逃して clean install 経路に倒れたケースを検出する。**この変種を受けた呼び出し側は
    /// `save_full` を呼んではならない** (= ユーザー設定の上書きを防ぐ)。`open()` で
    /// 開き直すか、上層で別の fallback を試す。
    AlreadyBootstrapped,
    /// `create_new` が呼ばれたが家族の有無を確定できなかった (T06 v0.9.0):
    /// metadata が NotFound 以外のエラーを返す or `read_dir` 自体が失敗したケース。
    /// AV / cloud sync / 権限の一時的影響で誤って clean install 経路に倒れて
    /// ユーザー設定を defaults で上書きするのを防ぐため、ここで一旦止めて
    /// セッションを save 抑止に倒す。
    AmbiguousFamilyPresence,
    /// 本セッションの save が抑止されている (Codex P2 v8b-3 2026-05-14)。
    /// `boot_settings_db` が FailedFallbackDefault を返したあとなど。`with_db` が
    /// この variant を返すと、Phase 3 caller は `save_full` を呼ばずに skip する。
    SaveSuppressed,
    /// 設定の復元・完全リセットが settings.db family の排他的所有を取得中。
    /// 呼び出し側は stale settings へ fallback せず、操作完了後に再試行する。
    SettingsFamilyQuiescing,
    /// その他の rusqlite エラー。
    Rusqlite(rusqlite::Error),
    /// JSON ラウンドトリップ失敗。
    Serde(serde_json::Error),
    /// `Mutex` poison。スレッドが panic した状態。
    Poisoned,
}

impl SettingsDbError {
    pub(crate) fn log_detail(&self) -> mimageviewer_safe_log::SafeText {
        match self {
            Self::Transient(error) => crate::safe_format!("Transient {error}"),
            Self::Permission(error) => crate::safe_format!("Permission {error}"),
            Self::Rusqlite(error) => crate::safe_format!("Rusqlite {error}"),
            Self::Corrupted(_) => crate::safe_format!("Corrupted"),
            Self::Incompatible(_) => crate::safe_format!("Incompatible"),
            Self::AlreadyBootstrapped => crate::safe_format!("AlreadyBootstrapped"),
            Self::AmbiguousFamilyPresence => crate::safe_format!("AmbiguousFamilyPresence"),
            Self::SaveSuppressed => crate::safe_format!("SaveSuppressed"),
            Self::SettingsFamilyQuiescing => crate::safe_format!("SettingsFamilyQuiescing"),
            Self::Serde(error) => {
                crate::safe_format!("Serde line={} column={}", error.line(), error.column())
            }
            Self::Poisoned => crate::safe_format!("Poisoned"),
        }
    }
}

impl std::fmt::Display for SettingsDbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transient(e) => write!(f, "transient sqlite error: {e}"),
            Self::Corrupted(msg) => write!(f, "settings.db corrupted: {msg}"),
            Self::Incompatible(msg) => write!(f, "settings.db is newer than this build: {msg}"),
            Self::Permission(e) => write!(f, "permission denied: {e}"),
            Self::AlreadyBootstrapped => {
                write!(f, "create_new called on already-bootstrapped settings.db")
            }
            Self::AmbiguousFamilyPresence => write!(
                f,
                "settings.db family presence is ambiguous (read_dir or metadata failed); \
                 refusing to bootstrap to avoid clobbering existing user data"
            ),
            Self::SaveSuppressed => write!(f, "save suppressed this session"),
            Self::SettingsFamilyQuiescing => {
                write!(f, "settings.db family is quiescing for recovery")
            }
            Self::Rusqlite(e) => write!(f, "sqlite error: {e}"),
            Self::Serde(e) => write!(f, "serde_json error: {e}"),
            Self::Poisoned => write!(f, "settings db mutex poisoned"),
        }
    }
}

impl std::error::Error for SettingsDbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Transient(e) | Self::Permission(e) | Self::Rusqlite(e) => Some(e),
            Self::Serde(e) => Some(e),
            Self::Corrupted(_)
            | Self::Incompatible(_)
            | Self::Poisoned
            | Self::AlreadyBootstrapped
            | Self::AmbiguousFamilyPresence
            | Self::SaveSuppressed
            | Self::SettingsFamilyQuiescing => None,
        }
    }
}

impl From<rusqlite::Error> for SettingsDbError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Rusqlite(e)
    }
}

impl From<serde_json::Error> for SettingsDbError {
    fn from(e: serde_json::Error) -> Self {
        Self::Serde(e)
    }
}

/// SQLite open エラーの分類 (spec §5.1)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenFailureKind {
    /// DB が物理的に壊れている。Corrupted / NotADatabase / integrity_check 失敗。
    /// quarantine 対象。
    Corrupted,
    /// 一時的な I/O 失敗。AV / cloud sync / busy 等。retry 後にも続けば save 抑止。
    Transient,
    /// ファイル権限・read-only。
    Permission,
    /// 分類不能。Transient と同じ扱いだが telemetry 用に区別。
    Other,
}

pub fn classify_open_error(e: &rusqlite::Error) -> OpenFailureKind {
    use rusqlite::ErrorCode::*;
    let err = match e {
        rusqlite::Error::SqliteFailure(err, _) => err,
        _ => return OpenFailureKind::Other,
    };
    match err.code {
        NotADatabase | DatabaseCorrupt => OpenFailureKind::Corrupted,
        DatabaseBusy | DatabaseLocked | CannotOpen | SystemIoFailure => OpenFailureKind::Transient,
        PermissionDenied | ReadOnly => OpenFailureKind::Permission,
        _ => OpenFailureKind::Other,
    }
}

/// `rusqlite::Error` を `SettingsDbError` に変換する。
///
/// spec §5.1 に従い、open 経路 (open + PRAGMA + integrity_check + init_schema) の
/// **どの段階で出たエラーでも** 一貫して分類する。Codex P1 2026-05-13 への対応。
///
/// 同時に primary code と extended_code を `settings_diag_log` に出力する
/// (= `SystemIoFailure` などの内訳を後追いで特定可能にするため、spec §5.1 / P3 対応)。
fn classify_rusqlite_error_for_open(e: rusqlite::Error, where_: &str) -> SettingsDbError {
    if let rusqlite::Error::SqliteFailure(err, _) = &e {
        log_diag(&crate::safe_format!(
            "settings_db: {where_} sqlite error: primary={:?} extended={}",
            err.code,
            err.extended_code
        ));
    } else {
        log_diag(&crate::safe_format!("settings_db: {where_} error: {e}"));
    }
    match classify_open_error(&e) {
        OpenFailureKind::Corrupted => SettingsDbError::Corrupted(format!("{where_}: {e}")),
        OpenFailureKind::Permission => SettingsDbError::Permission(e),
        OpenFailureKind::Transient => SettingsDbError::Transient(e),
        OpenFailureKind::Other => SettingsDbError::Transient(e),
    }
}

/// open エラーが `Transient` 分類かどうか (= retry 候補か)。
fn is_transient_error(e: &SettingsDbError) -> bool {
    matches!(e, SettingsDbError::Transient(_))
}

/// 診断ログヘルパ。`crate::settings::settings_diag_log` は private なので、
/// 同等の append-only sink にここから書く (= `<data_dir>/logs/v2/settings.log`)。
///
/// settings.rs の関数を pub にすると lib との二重定義になる + Phase 6 で
/// 削除予定の経路が増えるため、ここでは独立した実装を持つ (両者が同じ
/// settings.log に append するのは意図的)。
pub(crate) fn log_diag(msg: &mimageviewer_safe_log::SafeText) {
    use std::io::Write;
    crate::logger::write(msg.clone());
    let path = crate::data_dir::logs_dir().join("settings.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = crate::safe_format!("[{timestamp}] {msg}\n");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(line.as_str().as_bytes()));
}

// ---------------------------------------------------------------------------
// SettingsDb
// ---------------------------------------------------------------------------

/// 設定永続化 DB ハンドル。
///
/// `Arc<SettingsDb>` で複数スレッドから共有する。内部の `Mutex<Inner>` が
/// 直列化を担い、`with_db` 経由でアクセスする。
pub struct SettingsDb {
    inner: Mutex<Inner>,
    /// Short-locked in-memory owner of the live AI integration permission snapshot
    /// and its revocation epoch (never held across SQLite I/O).
    ///
    /// Initialized from SQLite whenever a `SettingsDb` handle is opened or created,
    /// updated synchronously on the UI thread via `publish_live_agent_permission`
    /// and after successful `save_full` commits, and read exclusively by
    /// `load_agent_permission` so authorization checks never fall back to SQLite.
    live_agent_permission: Mutex<(PermissionSnapshot, u64)>,
}

/// Test-only RAII guard holding `SettingsDb::inner` so cross-module tests can
/// verify in-memory permission reads never wait on SQLite I/O.
#[cfg(test)]
pub(crate) struct InnerLockGuardForTest<'a> {
    _guard: std::sync::MutexGuard<'a, Inner>,
}

// Allocate distinct permission epochs across reopened DB handles as well as commits.
// A restore/reset can replace the global handle with another ReadOnly DB; its new
// epoch must still revoke results admitted against the previous DB.
static NEXT_AGENT_PERMISSION_EPOCH: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

fn next_agent_permission_epoch() -> u64 {
    NEXT_AGENT_PERMISSION_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Physical-folder listing decisions that must follow settings committed after startup.
///
/// Keep this deliberately smaller than [`Settings`]. A full settings reload also reads
/// histories and potentially large VST state tables that do not affect a folder listing.
/// When a listing starts, the current values below are overlaid on the startup snapshot.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RemoteListingSettings {
    file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    sort_order: crate::settings::SortOrder,
    listing_shuffle_seed: u64,
    rating_sort_unrated_position: crate::rating_sort::RatingSortUnratedPosition,
    show_hidden_files: bool,
    grid_display_order: crate::settings::GridDisplayOrder,
    archive_file_handling: crate::settings::ArchiveFileHandling,
    epub_file_handling: crate::settings::EpubFileHandling,
    archive_convert_without_dialog: bool,
    same_name_folder_book: crate::same_name_folder_book::SameNameFolderBookPolicy,
    skip_archive_if_zip_exists: bool,
    skip_epub_if_pdf_exists: bool,
    skip_image_if_video_exists: bool,
    video_thumb_use_sidecar_image: bool,
    audio_thumbnail_indicator: crate::settings::AudioThumbnailIndicator,
    skip_duplicate_images: bool,
    image_ext_priority: Vec<String>,
    book_root: Option<PathBuf>,
    folder_thumb_sort: crate::settings::SortOrder,
    folder_thumb_depth: u32,
    folder_thumb_layout: crate::settings::FolderThumbLayout,
    book_open_resume: crate::settings::ResumeMode,
    auto_fullscreen_zip_pdf: bool,
    auto_fullscreen_image_folders: bool,
    detached_viewer_open_images_in_window: bool,
    thumb_aspect: crate::settings::ThumbAspect,
    thumb_aspect_auto: bool,
}

pub(crate) struct CaptionSourceSettings {
    pub(crate) books_root: PathBuf,
    pub(crate) folder_thumb_sort: crate::settings::SortOrder,
    pub(crate) folder_thumb_depth: u32,
    pub(crate) visibility: crate::file_type_visibility::FileTypeVisibility,
}

/// Small live snapshot used to resolve one Remote book presentation.
///
/// The long-lived Remote container engine keeps a startup `Settings` value for
/// unrelated rendering defaults. These fields are user-editable while the
/// engine is alive, so one container response reads them together from
/// `settings_kv` rather than mixing a current final-cover switch with stale
/// spread defaults or page gap.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RemoteReadingSettings {
    pub(crate) browser_view_output_dir: Option<PathBuf>,
    pub(crate) remember_spread_shift_per_book: bool,
    pub(crate) apply_default_spread_to_plain_folders: bool,
    pub(crate) default_spread_mode: crate::settings::SpreadMode,
    pub(crate) default_reading_flow: crate::settings::ReadingFlow,
    pub(crate) default_reading_direction: crate::settings::ReadingDirection,
    pub(crate) follow_document_reading_direction: bool,
    pub(crate) final_cover_spread_enabled: bool,
    pub(crate) auto_view_trim_default_enabled: bool,
    pub(crate) margin_fit_enabled: bool,
    pub(crate) fullscreen_fit_mode: crate::settings::FullscreenFitMode,
    pub(crate) singleton_spread_first_enabled: bool,
    pub(crate) singleton_spread_last_enabled: bool,
    pub(crate) page_after_cover_alone_enabled: bool,
    pub(crate) last_page_alone_enabled: bool,
    pub(crate) spread_page_gap_px: u32,
}

impl RemoteReadingSettings {
    #[cfg(test)]
    pub(crate) fn from_settings(settings: &Settings) -> Self {
        Self {
            browser_view_output_dir: settings.browser_view_output_dir.clone(),
            remember_spread_shift_per_book: settings.remember_spread_shift_per_book,
            apply_default_spread_to_plain_folders: settings.apply_default_spread_to_plain_folders,
            default_spread_mode: settings.default_spread_mode,
            default_reading_flow: settings.default_reading_flow,
            default_reading_direction: settings.default_reading_direction,
            follow_document_reading_direction: settings.follow_document_reading_direction,
            final_cover_spread_enabled: settings.final_cover_spread_enabled,
            auto_view_trim_default_enabled: settings.auto_view_trim_default_enabled,
            margin_fit_enabled: settings.margin_fit_enabled,
            fullscreen_fit_mode: settings.fullscreen_fit_mode,
            singleton_spread_first_enabled: settings.singleton_spread_first_enabled,
            singleton_spread_last_enabled: settings.singleton_spread_last_enabled,
            page_after_cover_alone_enabled: settings.page_after_cover_alone_enabled,
            last_page_alone_enabled: settings.last_page_alone_enabled,
            spread_page_gap_px: settings.spread_page_gap_px,
        }
    }
}

impl RemoteListingSettings {
    pub(crate) fn file_type_visibility(&self) -> &crate::file_type_visibility::FileTypeVisibility {
        &self.file_type_visibility
    }

    pub(crate) fn from_settings(settings: &Settings) -> Self {
        Self {
            file_type_visibility: settings.file_type_visibility.clone(),
            sort_order: settings.sort_order,
            listing_shuffle_seed: settings.listing_shuffle_seed,
            rating_sort_unrated_position: settings.rating_sort_unrated_position,
            show_hidden_files: settings.show_hidden_files,
            grid_display_order: settings.grid_display_order.clone(),
            archive_file_handling: settings.archive_file_handling,
            epub_file_handling: settings.epub_file_handling,
            archive_convert_without_dialog: settings.archive_convert_without_dialog,
            same_name_folder_book: settings.same_name_folder_book,
            skip_archive_if_zip_exists: settings.skip_archive_if_zip_exists,
            skip_epub_if_pdf_exists: settings.skip_epub_if_pdf_exists,
            skip_image_if_video_exists: settings.skip_image_if_video_exists,
            video_thumb_use_sidecar_image: settings.video_thumb_use_sidecar_image,
            audio_thumbnail_indicator: settings.audio_thumbnail_indicator.normalized(),
            skip_duplicate_images: settings.skip_duplicate_images,
            image_ext_priority: settings.image_ext_priority.clone(),
            book_root: settings.book_root.clone(),
            folder_thumb_sort: settings.folder_thumb_sort,
            folder_thumb_depth: settings.folder_thumb_depth,
            folder_thumb_layout: settings.folder_thumb_layout,
            book_open_resume: settings.book_open_resume,
            auto_fullscreen_zip_pdf: settings.auto_fullscreen_zip_pdf,
            auto_fullscreen_image_folders: settings.auto_fullscreen_image_folders,
            detached_viewer_open_images_in_window: settings.detached_viewer_open_images_in_window,
            thumb_aspect: settings.thumb_aspect,
            thumb_aspect_auto: settings.thumb_aspect_auto,
        }
    }

    pub(crate) fn apply_to(self, settings: &mut Settings) {
        settings.file_type_visibility = self.file_type_visibility;
        settings.sort_order = self.sort_order;
        settings.listing_shuffle_seed = self.listing_shuffle_seed;
        settings.rating_sort_unrated_position = self.rating_sort_unrated_position;
        settings.show_hidden_files = self.show_hidden_files;
        settings.grid_display_order = self.grid_display_order;
        settings.archive_file_handling = self.archive_file_handling;
        settings.epub_file_handling = self.epub_file_handling;
        settings.archive_convert_without_dialog = self.archive_convert_without_dialog;
        settings.same_name_folder_book = self.same_name_folder_book;
        settings.skip_archive_if_zip_exists = self.skip_archive_if_zip_exists;
        settings.skip_epub_if_pdf_exists = self.skip_epub_if_pdf_exists;
        settings.skip_image_if_video_exists = self.skip_image_if_video_exists;
        settings.video_thumb_use_sidecar_image = self.video_thumb_use_sidecar_image;
        settings.audio_thumbnail_indicator = self.audio_thumbnail_indicator.normalized();
        settings.skip_duplicate_images = self.skip_duplicate_images;
        settings.image_ext_priority = self.image_ext_priority;
        settings.book_root = self.book_root;
        settings.folder_thumb_sort = self.folder_thumb_sort;
        settings.folder_thumb_depth = self.folder_thumb_depth;
        settings.folder_thumb_layout = self.folder_thumb_layout;
        settings.book_open_resume = self.book_open_resume;
        settings.auto_fullscreen_zip_pdf = self.auto_fullscreen_zip_pdf;
        settings.auto_fullscreen_image_folders = self.auto_fullscreen_image_folders;
        settings.detached_viewer_open_images_in_window = self.detached_viewer_open_images_in_window;
        settings.thumb_aspect = self.thumb_aspect;
        settings.thumb_aspect_auto = self.thumb_aspect_auto;
    }
}

struct Inner {
    conn: Connection,
    /// VST3 chain (= `Settings::vst3_plugins`) の **直近 commit 成功時** の中身。
    /// `None` = 未確認 (= 起動直後 / load 前)。現在値と `vst3_chain_unchanged` で
    /// 等しければ DB と in-memory は同じ内容なので DELETE+INSERT をスキップする。
    ///
    /// **hash ではなく現物を保持する理由** (v3.3.1 §1.0b): state chunk は 1 プラグイン
    /// 数 MB あり、内容 hash は実測 6.3ms/保存を要した。`Arc<str>` を保持しておけば
    /// 「同じ `Arc` を指しているか」の O(1) 判定で未変更を確定できる。保持している
    /// 間その確保は生きているので、解放後のアドレス再利用による誤判定も起きない。
    /// 追加のメモリは参照カウント 1 個分で、payload の複製は発生しない。
    last_saved_vst3_chain: Option<Vec<Vst3PluginEntry>>,
    /// VST3 chain slots (preset 10 個) も同様。
    last_saved_vst3_slots: Option<Vst3ChainPresetSlots>,
}

/// The small live settings snapshot needed by still-image final composition.
#[derive(Clone)]
pub(crate) struct AdjustmentRenderSettings {
    pub(crate) file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    pub(crate) favorites: Vec<FavoriteEntry>,
    pub(crate) global_preset: crate::adjustment::AdjustParams,
    pub(crate) creative_luts: Vec<crate::creative_lut::CreativeLutEntry>,
    pub(crate) conceal_preset: crate::conceal::ConcealPreset,
    pub(crate) ai_feature_mode: crate::settings::AiFeatureMode,
    pub(crate) ai_upscale_limit: crate::ai::upscale::AiProcessSizeLimit,
    pub(crate) ai_denoise_limit: crate::ai::upscale::AiProcessSizeLimit,
    pub(crate) manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit,
    pub(crate) ai_backend: Option<String>,
    pub(crate) erase_inpaint_mono_tolerance: u8,
    pub(crate) retained_final_ai_cache_max_entries: usize,
    pub(crate) retained_final_ai_cache_max_mib: u64,
    pub(crate) raw_brightness: crate::raw::RawBrightness,
}

impl AdjustmentRenderSettings {
    #[cfg(test)]
    pub(crate) fn from_settings(settings: &Settings) -> Self {
        Self {
            file_type_visibility: settings.file_type_visibility.clone(),
            favorites: settings.favorites.clone(),
            global_preset: settings.global_preset.clone(),
            creative_luts: settings.creative_luts.clone(),
            conceal_preset: crate::conceal::ConcealPreset::from_settings(settings),
            ai_feature_mode: settings.ai_feature_mode,
            ai_upscale_limit: settings.ai_upscale_limit(),
            ai_denoise_limit: settings.ai_denoise_limit(),
            manga_upscale_limit: settings.manga_upscale_size_limit,
            ai_backend: settings.ai_backend.clone(),
            erase_inpaint_mono_tolerance: settings.erase_inpaint_mono_tolerance,
            retained_final_ai_cache_max_entries: settings.retained_final_ai_cache_max_entries,
            retained_final_ai_cache_max_mib: settings.retained_final_ai_cache_max_mib,
            raw_brightness: settings.raw_brightness,
        }
    }
}

/// Transient 失敗時の retry 回数 + 間隔 (spec §5)。
///
/// spec の「50ms backoff で最大 3 回 retry」を厳格に解釈し、
/// **初回 + 3 retries = 計 4 attempts、間に 50ms sleep を最大 3 回** とする
/// (Codex P2 2026-05-13: 元の 3 attempts/2 sleeps は緩い解釈だったため引き上げ)。
const OPEN_RETRY_ATTEMPTS: u32 = 4;
const OPEN_RETRY_BACKOFF_MS: u64 = 50;

/// `SettingsDb::open` / `create_new` で使う open mode 選択 (Codex P2 v3 2026-05-13)。
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenMode {
    /// 既存の main DB を開く。`SQLITE_OPEN_CREATE` を **付けない** ことで、
    /// AV / cloud sync 等で一時的にファイルが消えても新規 DB が作られず、
    /// `CannotOpen` → `Transient` として上層に伝わる。spec §5 の
    /// 「family が見える → open existing」経路で使う想定。
    RequireExisting,
    /// 新規 DB を作成する (= bootstrap)。クリーンインストール / JSON migration 直後 /
    /// quarantine 後の fresh-init で使う。Phase 2 から呼ばれる。
    CreateNew,
}

impl SettingsDb {
    /// `<data_dir>/settings.db` を **既存ファイル前提で** 開く。
    ///
    /// `Transient` 分類のエラーは spec §5 に従って `OPEN_RETRY_ATTEMPTS` 回まで
    /// 自動 retry する。`Corrupted` / `Permission` は即座に返す
    /// (= 環境ステータスが変わらないと直らない)。
    ///
    /// `SQLITE_OPEN_CREATE` を **付けない** ので、ファイルが (transient かつ) 不在
    /// なら `CannotOpen` → `Transient` が上層に返る。空 DB の自動作成でユーザー設定が
    /// defaults に上書きされる事故 (= 今回の SQLite 移行の主動機) を構造的に防ぐ
    /// (Codex P2 v3 2026-05-13)。
    ///
    /// クリーンインストールや migration 直後の fresh-init には [`create_new`] を使うこと。
    pub fn open(data_dir: &Path) -> Result<Self, SettingsDbError> {
        Self::open_with_mode(data_dir, OpenMode::RequireExisting)
    }

    /// `<data_dir>/settings.db` を新規作成して開く (= bootstrap)。
    ///
    /// `SQLITE_OPEN_CREATE` フラグを付ける。ファイルが存在しなければ作成し、
    /// 既存 bootstrapped DB ならエラー (`AlreadyBootstrapped`) を返す。
    /// Phase 2 のクリーンインストール / JSON migration 直後 / quarantine 後の
    /// fresh-init で使う。retry セマンティクスは [`open`] と同じ。
    ///
    /// **2 段の safety net** (Codex P2 v7 + v8 2026-05-13):
    /// 1. 呼び出し直前に `settings_db_family_exists()` を確認 — family の **どれかが**
    ///    可視なら、Phase 2 が transient な family-miss-detect で誤って clean-install
    ///    経路を選んでいる疑いが強いので、`AlreadyBootstrapped` で fail-fast する。
    ///    これで bak chain が孤立して救えなくなる事故を防ぐ。
    /// 2. main DB を CREATE フラグ込みで開いた後、`bootstrap_complete` row が
    ///    既に存在すれば `AlreadyBootstrapped` (= 既存ユーザー設定を握っている DB を
    ///    save_full(Default::default()) で消すのを防ぐ)。
    pub fn create_new(data_dir: &Path) -> Result<Self, SettingsDbError> {
        // T06 (v0.9.0): tri-state pre-check。`Present` は従来通り `AlreadyBootstrapped`、
        // `Ambiguous` (metadata の non-NotFound エラーや read_dir 失敗) は判定不能なので
        // 新規 `AmbiguousFamilyPresence` で fail-fast。両方 Ok を消すことで、AV / cloud
        // sync の transient ノイズで `settings.db` を defaults で上書きする事故を防ぐ。
        match settings_db_family_presence(data_dir) {
            FamilyPresence::Present => {
                log_diag(&crate::safe_format!(
                    "settings_db: create_new pre-check: family is visible; \
                     refusing to clobber existing setup"
                ));
                return Err(SettingsDbError::AlreadyBootstrapped);
            }
            FamilyPresence::Ambiguous => {
                log_diag(&crate::safe_format!(
                    "settings_db: create_new pre-check: family presence ambiguous \
                     (metadata or read_dir transient failure); refusing to bootstrap"
                ));
                return Err(SettingsDbError::AmbiguousFamilyPresence);
            }
            FamilyPresence::ConfirmedAbsent => {}
        }
        // T06 (v0.9.0): open 中の任意の段階 (PRAGMA / integrity / init_schema) で失敗した
        // 場合、`Connection::open_with_flags` が既に settings.db (+ -wal / -shm) を
        // ファイルシステムに作っている可能性がある。これを残すと次回起動で family が
        // 見えてしまい quarantine 経路に倒れる → 旧 JSON migration が遠回りに。
        // ここでまとめて掃除しておく (= save_full 前の orphan を最小化)。
        //
        // ただし `AlreadyBootstrapped` は **既存の実 DB** が見つかったことを意味する
        // (pre-check が transient I/O で family を見落としていたケース)。これを消すと
        // ユーザー設定を失う。AlreadyBootstrapped だけは cleanup を skip する
        // (Codex P1 round 2 反映)。
        match Self::open_with_mode(data_dir, OpenMode::CreateNew) {
            Ok(db) => Ok(db),
            Err(SettingsDbError::AlreadyBootstrapped) => Err(SettingsDbError::AlreadyBootstrapped),
            Err(e) => {
                cleanup_orphan_db_after_failed_bootstrap(data_dir);
                Err(e)
            }
        }
    }

    fn open_with_mode(data_dir: &Path, mode: OpenMode) -> Result<Self, SettingsDbError> {
        startup_operation(Stage::SettingsOpen, || {
            Self::open_with_mode_inner(data_dir, mode)
        })
    }

    fn open_with_mode_inner(data_dir: &Path, mode: OpenMode) -> Result<Self, SettingsDbError> {
        let path = settings_db_path(data_dir);
        if let Some(parent) = path.parent() {
            // dir 作成失敗は無視 (= conn open でも同じエラーが出るのでそちらに任せる)。
            let _ = std::fs::create_dir_all(parent);
        }

        let mut last_err: Option<SettingsDbError> = None;
        for attempt in 0..OPEN_RETRY_ATTEMPTS {
            let attempt_span = startup_span(Stage::SettingsOpen)
                .detail(crate::safe_format!("attempt={}", attempt + 1));
            let attempt_result = Self::try_open_once(&path, mode);
            attempt_span.finish(if attempt_result.is_ok() {
                Outcome::Ok
            } else {
                Outcome::Error
            });
            match attempt_result {
                Ok(db) => {
                    if attempt > 0 {
                        log_diag(&crate::safe_format!(
                            "settings_db: open succeeded on attempt {} after transient failure",
                            attempt + 1
                        ));
                    }
                    return Ok(db);
                }
                Err(e) if is_transient_error(&e) => {
                    log_diag(&crate::safe_format!(
                        "settings_db: open attempt {} failed (transient): {e}",
                        attempt + 1,
                        e = e.log_detail()
                    ));
                    last_err = Some(e);
                    if attempt + 1 < OPEN_RETRY_ATTEMPTS {
                        std::thread::sleep(std::time::Duration::from_millis(OPEN_RETRY_BACKOFF_MS));
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Err(last_err
            .unwrap_or_else(|| SettingsDbError::Rusqlite(rusqlite::Error::QueryReturnedNoRows)))
    }

    /// open の 1 回ぶんの実行。pragma / integrity_check / init_schema を一気通貫で実行する。
    /// 途中のどのステップで `rusqlite::Error` が出ても、`classify_rusqlite_error_for_open`
    /// を通すことで Corrupted / Permission / Transient へ正しく分類される (Codex P1 対応)。
    fn try_open_once(path: &Path, mode: OpenMode) -> Result<Self, SettingsDbError> {
        startup_operation(Stage::SettingsOpen, || {
            Self::try_open_once_inner(path, mode)
        })
    }

    fn try_open_once_inner(path: &Path, mode: OpenMode) -> Result<Self, SettingsDbError> {
        use rusqlite::OpenFlags;
        let flags = match mode {
            OpenMode::RequireExisting => {
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI
            }
            OpenMode::CreateNew => {
                OpenFlags::SQLITE_OPEN_READ_WRITE
                    | OpenFlags::SQLITE_OPEN_CREATE
                    | OpenFlags::SQLITE_OPEN_URI
            }
        };
        let conn = Connection::open_with_flags(path, flags)
            .map_err(|e| classify_rusqlite_error_for_open(e, "Connection::open"))?;
        // 既存 DB がこのバイナリより新しい版で保存されている場合、PRAGMA や schema
        // migration を実行する前に止める。downgrade 起動は「読むだけ」で終わらせ、
        // app_version や schema を古い版で書き換えないことが不変条件。
        if mode == OpenMode::RequireExisting {
            reject_newer_app_version(&conn)?;
        }
        apply_pragmas(&conn).map_err(|e| classify_rusqlite_error_for_open(e, "apply_pragmas"))?;
        check_integrity_classified(&conn)?;
        // Codex P3 v5 (2026-05-13): `RequireExisting` で開いたファイルが「形式上 OK な
        // 空 DB」であってもそのまま init_schema を走らせると defaults でロードされる事故が
        // 起きる (= bak / JSON migration への fallback を奪う)。Phase 2 で書き込まれる
        // `schema_meta.schema_version` の存在を必須条件にし、無ければ `Corrupted` 扱いで
        // 上層に bak 試行を委ねる。
        if mode == OpenMode::RequireExisting {
            ensure_existing_db_initialized(&conn)?;
        }
        // Codex P2 v7 (2026-05-13): `CreateNew` が呼ばれたが既存 DB が bootstrap 済みなら、
        // family の transient miss-detect から「clean install 経路」に誤って倒れている
        // 可能性が高い。**ここで止めないと続く `save_full(Settings::default())` で
        // ユーザー設定が上書き全消去される**。Corrupted ではなく専用の `AlreadyBootstrapped`
        // を返し、Phase 2 caller に「もう `save_full` を呼ぶな、別経路で recover しろ」と
        // 伝える。
        if mode == OpenMode::CreateNew && existing_bootstrap_marker_present(&conn)? {
            log_diag(&crate::safe_format!(
                "settings_db: create_new called on already-bootstrapped DB; \
                 refusing to clobber (Codex P2 v7)"
            ));
            return Err(SettingsDbError::AlreadyBootstrapped);
        }
        init_schema(&conn).map_err(|e| classify_rusqlite_error_for_open(e, "init_schema"))?;
        let initial_permission = read_agent_permission(&conn).map_err(|e| match e {
            SettingsDbError::Rusqlite(err) => {
                classify_rusqlite_error_for_open(err, "read_agent_permission")
            }
            other => other,
        })?;

        Ok(Self {
            inner: Mutex::new(Inner {
                conn,
                last_saved_vst3_chain: None,
                last_saved_vst3_slots: None,
            }),
            live_agent_permission: Mutex::new((initial_permission, next_agent_permission_epoch())),
        })
    }

    /// 全テーブルを読んで `Settings` を再構築する。
    ///
    /// 完了時点で in-memory と DB が一致するので、VST3 hash を初期化する
    /// (= 起動後最初の `save_full` で無駄に DELETE+INSERT しないため)。
    pub fn load_into_settings(&self) -> Result<Settings, SettingsDbError> {
        startup_operation(Stage::Settings, || self.load_into_settings_inner())
    }

    fn load_into_settings_inner(&self) -> Result<Settings, SettingsDbError> {
        let mut inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        // 未知 enum の Incompatible だけは返す。これは「新しい版が書いた設定」の合図で、
        // 上層が save 抑止へ倒すために要る。それ以外 (書き込み失敗など) で load 全体を
        // 失敗させない: transaction rollback により旧値のまま + marker 無しで残るので次の
        // load で再試行できる。ここで Err を返すと健全な DB を quarantine 経路へ落とす
        // 危険がある (`migrate_folder_thumb_sort_default_v2` と同じ方針)。
        match migrate_external_tools_from_custom_open_with(&inner.conn) {
            Ok(true) => log_diag(&crate::safe_format!(
                "settings_db: migrated custom open-with applications to external tools"
            )),
            Ok(false) => {}
            Err(e @ SettingsDbError::Incompatible(_)) => return Err(e),
            Err(e) => log_diag(&crate::safe_format!(
                "settings_db: external tool migration failed; retrying on the next load: {e}",
                e = e.log_detail()
            )),
        }
        match migrate_recent_open_with_launch(&inner.conn) {
            Ok(true) => log_diag(&crate::safe_format!(
                "settings_db: classified recent open-with launch kinds"
            )),
            Ok(false) => {}
            Err(e @ SettingsDbError::Incompatible(_)) => return Err(e),
            Err(e) => log_diag(&crate::safe_format!(
                "settings_db: recent open-with launch migration failed; retrying on the next load: {e}",
                e = e.log_detail()
            )),
        }
        // 既定値だけを揃える移行なので、書き込み失敗は設定ロード全体を失敗させない。
        // transaction rollback により旧値のまま + marker 無しとなり、次の load で再試行する。
        match migrate_folder_thumb_sort_default_v2(&inner.conn) {
            Ok(true) => log_diag(&crate::safe_format!(
                "settings_db: migrated folder thumbnail sort default from Numeric to FileName"
            )),
            Ok(false) => {}
            Err(e) => log_diag(&crate::safe_format!(
                "settings_db: folder thumbnail sort default migration failed; \
                 continuing with stored settings and retrying on the next load: {e}",
                e = e.log_detail()
            )),
        }
        match migrate_singleton_spread_endpoints(&inner.conn) {
            Ok(true) => log_diag(&crate::safe_format!(
                "settings_db: migrated singleton spread endpoint settings"
            )),
            Ok(false) => {}
            Err(e) => log_diag(&crate::safe_format!(
                "settings_db: singleton endpoint migration failed; projecting legacy value and suppressing save until retry: {e}",
                e = e.log_detail()
            )),
        }
        let settings = build_settings_from_db(&inner.conn)?;
        inner.last_saved_vst3_chain = Some(settings.vst3_plugins.clone());
        inner.last_saved_vst3_slots = Some(settings.vst3_chain_slots.clone());

        Ok(settings)
    }

    /// Read only values that can change the final still-image composition.
    /// Remote calls this at the start of every Page request, after UI commits.
    pub(crate) fn load_adjustment_render_settings(
        &self,
    ) -> Result<AdjustmentRenderSettings, SettingsDbError> {
        self.load_adjustment_render_settings_with_lock_wait(false)
            .map(|(settings, _)| settings)
    }

    pub(crate) fn load_adjustment_render_settings_with_lock_wait(
        &self,
        measure_lock_wait: bool,
    ) -> Result<(AdjustmentRenderSettings, f64), SettingsDbError> {
        let lock_started = measure_lock_wait.then(std::time::Instant::now);
        let inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        let lock_wait_ms = lock_started
            .map(|started| started.elapsed().as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        let defaults = Settings::default();
        let upscale_skip_px = read_settings_kv_typed(&inner.conn, "ai_upscale_skip_px", || {
            defaults.ai_upscale_skip_px
        })?;
        let denoise_skip_px = read_settings_kv_typed(&inner.conn, "ai_denoise_skip_px", || {
            defaults.ai_denoise_skip_px
        })?;
        let conceal_preset = crate::conceal::ConcealPreset {
            name: "現在の設定".to_string(),
            conceal_type: read_settings_kv_typed(
                &inner.conn,
                "conceal_type",
                crate::conceal::ConcealType::default,
            )?,
            mosaic_tile_mode: read_settings_kv_typed(
                &inner.conn,
                "conceal_mosaic_tile_mode",
                crate::conceal::TileSizeMode::default,
            )?,
            mosaic_boundary: read_settings_kv_typed(
                &inner.conn,
                "conceal_mosaic_boundary",
                crate::conceal::MosaicBoundary::default,
            )?,
            fill_opacity_percent: read_settings_kv_typed(
                &inner.conn,
                "conceal_fill_opacity_percent",
                crate::conceal::default_fill_opacity,
            )?,
            fill_edge: read_settings_kv_typed(
                &inner.conn,
                "conceal_fill_edge",
                crate::conceal::FillEdge::default,
            )?,
            blur_radius_px: read_settings_kv_typed(
                &inner.conn,
                "conceal_blur_radius_px",
                crate::conceal::default_blur_radius_px,
            )?,
            blur_mode: read_settings_kv_typed(
                &inner.conn,
                "conceal_blur_mode",
                crate::conceal::BlurMode::default,
            )?,
            blur_feather: read_settings_kv_typed(&inner.conn, "conceal_blur_feather", || false)?,
        };
        Ok((
            AdjustmentRenderSettings {
                file_type_visibility: read_settings_kv_typed(
                    &inner.conn,
                    "file_type_visibility",
                    || defaults.file_type_visibility.clone(),
                )?,
                favorites: read_favorites(&inner.conn)?,
                global_preset: read_settings_kv_typed(
                    &inner.conn,
                    "global_preset",
                    crate::adjustment::AdjustParams::default,
                )?,
                creative_luts: read_settings_kv_typed(&inner.conn, "creative_luts", || {
                    crate::creative_lut::builtin_creative_lut_entries()
                })?,
                conceal_preset,
                ai_feature_mode: read_settings_kv_typed(
                    &inner.conn,
                    "ai_feature_mode",
                    crate::settings::AiFeatureMode::default,
                )?,
                ai_upscale_limit: read_settings_kv_typed(
                    &inner.conn,
                    "ai_upscale_size_limit",
                    || None,
                )?
                .unwrap_or_else(|| crate::ai::upscale::AiProcessSizeLimit::square(upscale_skip_px)),
                ai_denoise_limit: read_settings_kv_typed(
                    &inner.conn,
                    "ai_denoise_size_limit",
                    || None,
                )?
                .unwrap_or_else(|| crate::ai::upscale::AiProcessSizeLimit::square(denoise_skip_px)),
                manga_upscale_limit: read_settings_kv_typed(
                    &inner.conn,
                    "manga_upscale_size_limit",
                    crate::settings::default_manga_upscale_size_limit,
                )?,
                ai_backend: read_settings_kv_typed(&inner.conn, "ai_backend", || None)?,
                erase_inpaint_mono_tolerance: read_settings_kv_typed(
                    &inner.conn,
                    "erase_inpaint_mono_tolerance",
                    crate::settings::default_erase_inpaint_mono_tolerance,
                )?
                .clamp(1, 64),
                retained_final_ai_cache_max_entries: read_settings_kv_typed(
                    &inner.conn,
                    "retained_final_ai_cache_max_entries",
                    || defaults.retained_final_ai_cache_max_entries,
                )?,
                retained_final_ai_cache_max_mib: read_settings_kv_typed(
                    &inner.conn,
                    "retained_final_ai_cache_max_mib",
                    || defaults.retained_final_ai_cache_max_mib,
                )?,
                raw_brightness: read_settings_kv_typed(&inner.conn, "raw_brightness", || {
                    defaults.raw_brightness
                })?,
            },
            lock_wait_ms,
        ))
    }

    /// Read only the settings used to scan and materialize one physical-folder listing.
    ///
    /// The selected keys are fetched in one query while holding the shared DB lock once. The
    /// startup snapshot supplies serde-compatible defaults for keys absent from an older DB.
    pub(crate) fn load_remote_listing_settings(
        &self,
        fallback: &Settings,
    ) -> Result<RemoteListingSettings, SettingsDbError> {
        let inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        let mut settings = RemoteListingSettings::from_settings(fallback);
        for (key, raw) in read_remote_listing_settings(&inner.conn)? {
            apply_remote_listing_setting(&mut settings, &key, &raw)?;
        }
        crate::settings::normalize_image_ext_priority(&mut settings.image_ext_priority);
        settings.audio_thumbnail_indicator = settings.audio_thumbnail_indicator.normalized();
        Ok(settings)
    }

    /// Worker-only read projection; does not run startup migration or update saved state.
    pub(crate) fn load_caption_source_settings(
        &self,
    ) -> Result<CaptionSourceSettings, SettingsDbError> {
        let mut settings = Settings::default();
        {
            let inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
            let mut statement = inner.conn.prepare("SELECT key, value FROM settings_kv WHERE key IN ('book_root','folder_thumb_sort','folder_thumb_depth','file_type_visibility')")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (key, raw) = row?;
                match key.as_str() {
                    "book_root" => {
                        settings.book_root = serde_json::from_str(&raw)
                            .map_err(classify_settings_deserialization_error)?
                    }
                    "folder_thumb_sort" => {
                        settings.folder_thumb_sort = serde_json::from_str(&raw)
                            .map_err(classify_settings_deserialization_error)?
                    }
                    "folder_thumb_depth" => {
                        settings.folder_thumb_depth = serde_json::from_str(&raw)
                            .map_err(classify_settings_deserialization_error)?
                    }
                    "file_type_visibility" => {
                        settings.file_type_visibility = serde_json::from_str(&raw)
                            .map_err(classify_settings_deserialization_error)?
                    }
                    _ => unreachable!(),
                }
            }
        }
        Ok(CaptionSourceSettings {
            books_root: settings.books_root_path(),
            folder_thumb_sort: settings.folder_thumb_sort,
            folder_thumb_depth: settings.folder_thumb_depth,
            visibility: settings.file_type_visibility,
        })
    }

    /// Read only the settings that determine one Remote book layout.
    ///
    /// Missing keys in an older DB use the startup snapshot, matching the
    /// serde/default compatibility of a full settings load. The plain-folder opt-in
    /// always defaults to false when absent. The shared DB lock
    /// is held once so the layout values form one request snapshot.
    pub(crate) fn load_remote_reading_settings(
        &self,
        fallback: &Settings,
    ) -> Result<RemoteReadingSettings, SettingsDbError> {
        let inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        let endpoints = read_singleton_endpoint_settings(&inner.conn)?;
        Ok(RemoteReadingSettings {
            browser_view_output_dir: read_settings_kv_typed(
                &inner.conn,
                "browser_view_output_dir",
                || fallback.browser_view_output_dir.clone(),
            )?,
            apply_default_spread_to_plain_folders: read_settings_kv_typed(
                &inner.conn,
                "apply_default_spread_to_plain_folders",
                || false,
            )?,
            default_reading_flow: read_settings_kv_typed(
                &inner.conn,
                "default_reading_flow",
                || fallback.default_reading_flow,
            )?,
            remember_spread_shift_per_book: read_settings_kv_typed(
                &inner.conn,
                "remember_spread_shift_per_book",
                || fallback.remember_spread_shift_per_book,
            )?,
            default_spread_mode: read_settings_kv_typed(
                &inner.conn,
                "default_spread_mode",
                || fallback.default_spread_mode,
            )?,
            default_reading_direction: read_settings_kv_typed(
                &inner.conn,
                "default_reading_direction",
                || fallback.default_reading_direction,
            )?,
            follow_document_reading_direction: read_settings_kv_typed(
                &inner.conn,
                "follow_document_reading_direction",
                || fallback.follow_document_reading_direction,
            )?,
            final_cover_spread_enabled: read_settings_kv_typed(
                &inner.conn,
                "final_cover_spread_enabled",
                || fallback.final_cover_spread_enabled,
            )?,
            auto_view_trim_default_enabled: read_settings_kv_typed(
                &inner.conn,
                "auto_view_trim_default_enabled",
                || false,
            )?,
            margin_fit_enabled: read_settings_kv_typed(&inner.conn, "margin_fit_enabled", || {
                fallback.margin_fit_enabled
            })?,
            fullscreen_fit_mode: read_settings_kv_typed(
                &inner.conn,
                "fullscreen_fit_mode",
                || fallback.fullscreen_fit_mode,
            )?,
            singleton_spread_first_enabled: endpoints.first,
            singleton_spread_last_enabled: endpoints.last,
            page_after_cover_alone_enabled: read_settings_kv_typed(
                &inner.conn,
                "page_after_cover_alone_enabled",
                || fallback.page_after_cover_alone_enabled,
            )?,
            last_page_alone_enabled: read_settings_kv_typed(
                &inner.conn,
                "last_page_alone_enabled",
                || fallback.last_page_alone_enabled,
            )?,
            spread_page_gap_px: read_settings_kv_typed(&inner.conn, "spread_page_gap_px", || {
                fallback.spread_page_gap_px
            })?,
        })
    }

    /// Agent worker が各要求の受付・応答時に現在の許可範囲だけを読む。
    pub fn load_agent_level(&self) -> Result<AgentLevel, SettingsDbError> {
        self.load_agent_permission()
            .map(|(snapshot, _)| snapshot.level)
    }

    /// Read permission and its revocation epoch together from the initialized
    /// in-memory owner without locking `inner` or reading SQLite. A worker must
    /// compare the admitted epoch before returning data, even when the level is
    /// ReadOnly again after an intervening disable. Unrelated settings saves keep
    /// the epoch.
    pub fn load_agent_permission(&self) -> Result<(PermissionSnapshot, u64), SettingsDbError> {
        let live = self
            .live_agent_permission
            .lock()
            .map_err(|_| SettingsDbError::Poisoned)?;
        Ok(*live)
    }

    /// Test helper: acquire the SQLite `inner` mutex directly so cross-module
    /// tests can verify in-memory permission reads never wait on SQLite I/O.
    #[cfg(test)]
    pub(crate) fn lock_inner_for_test(&self) -> InnerLockGuardForTest<'_> {
        InnerLockGuardForTest {
            _guard: self.inner.lock().unwrap(),
        }
    }

    /// Publish a new live permission snapshot in memory without touching SQLite or
    /// locking `inner`. Advances the permission epoch whenever the snapshot changes.
    pub(crate) fn publish_live_agent_permission(&self, snapshot: PermissionSnapshot) -> u64 {
        let mut live = self
            .live_agent_permission
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if live.0 == snapshot {
            return live.1;
        }
        let epoch = next_agent_permission_epoch();
        *live = (snapshot, epoch);
        epoch
    }

    /// Worker-only agent permission write; updates only the 9 permission keys in
    /// one transaction without overwriting unrelated settings.
    ///
    /// Live authorization reads stay on `live_agent_permission`, so committing to
    /// SQLite never switches the read source or overwrites a newer in-memory state.
    pub(crate) fn save_agent_permission(
        &self,
        snapshot: PermissionSnapshot,
    ) -> Result<(), SettingsDbError> {
        let mut inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        if !existing_bootstrap_marker_present(&inner.conn)?
            || !singleton_endpoint_marker_present(&inner.conn)?
        {
            return Err(SettingsDbError::SaveSuppressed);
        }
        read_singleton_endpoint_settings(&inner.conn)?;
        let tx = inner.conn.transaction()?;
        write_agent_permission_kv(&tx, snapshot)?;
        tx.commit()?;
        Ok(())
    }

    /// Remote の集約系 worker が現在の共有並び順だけを読む。
    pub(crate) fn load_sort_order(&self) -> Result<crate::settings::SortOrder, SettingsDbError> {
        let inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        read_settings_kv_typed(
            &inner.conn,
            "sort_order",
            crate::settings::SortOrder::default,
        )
    }

    /// Worker-only browser registration write; never serializes an old Settings
    /// snapshot over unrelated settings or touches the permission epoch.
    pub(crate) fn save_browser_integration(
        &self,
        enabled: bool,
        output: &Option<PathBuf>,
    ) -> Result<(), SettingsDbError> {
        let mut inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        if !existing_bootstrap_marker_present(&inner.conn)?
            || !singleton_endpoint_marker_present(&inner.conn)?
        {
            return Err(SettingsDbError::SaveSuppressed);
        }
        read_singleton_endpoint_settings(&inner.conn)?;
        let tx = inner.conn.transaction()?;
        for (key, value) in [
            (
                "browser_integration_enabled",
                serde_json::to_string(&enabled)?,
            ),
            ("browser_view_output_dir", serde_json::to_string(output)?),
        ] {
            tx.execute("INSERT INTO settings_kv(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, value])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// One accepted board commit is atomic; never replace unrelated settings.
    pub(crate) fn save_ref_board_preferences(
        &self,
        preferences: &crate::ref_board::preferences::RefBoardPreferences,
    ) -> Result<(), SettingsDbError> {
        let mut inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        if !existing_bootstrap_marker_present(&inner.conn)?
            || !singleton_endpoint_marker_present(&inner.conn)?
        {
            return Err(SettingsDbError::SaveSuppressed);
        }
        read_singleton_endpoint_settings(&inner.conn)?;
        let tx = inner.conn.transaction()?;
        for (key, value) in [
            (
                "ref_board_hotkeys",
                serde_json::to_string(&preferences.hotkeys)?,
            ),
            (
                "ref_board_history_enabled",
                serde_json::to_string(&preferences.history_enabled)?,
            ),
            (
                "ref_board_border_enabled",
                serde_json::to_string(&preferences.border_enabled)?,
            ),
            (
                "ref_board_history_dir",
                serde_json::to_string(&preferences.history_dir)?,
            ),
        ] {
            tx.execute("INSERT INTO settings_kv(key,value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key,value])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// `Settings` を全テーブルに書き出す。
    ///
    /// rotation には触れない (= bootstrap save と user save 両方が共有)。
    /// - 小サイズ table: transaction 内で DELETE+INSERT (削除・並べ替えを反映)
    /// - VST3 大型 table: hash で変更検出、未変更なら skip
    /// - commit 成功後にのみ hash を更新する (= 「メモリ更新済み、DB 未更新」防止)
    pub fn save_full(&self, settings: &Settings) -> Result<(), SettingsDbError> {
        let mut inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        let bootstrapped = existing_bootstrap_marker_present(&inner.conn)?;
        if bootstrapped {
            if !singleton_endpoint_marker_present(&inner.conn)? {
                return Err(SettingsDbError::SaveSuppressed);
            }
            read_singleton_endpoint_settings(&inner.conn)?;
        }
        let new_agent_permission = agent_permission_from_settings(settings);

        // 1. 事前の差分判定 (transaction 外)。共有 `Arc` の同一性で見るので O(行数)。
        let chain_changed = inner
            .last_saved_vst3_chain
            .as_deref()
            .is_none_or(|prev| !vst3_chain_unchanged(prev, &settings.vst3_plugins));
        let slots_changed = inner
            .last_saved_vst3_slots
            .as_ref()
            .is_none_or(|prev| !vst3_slots_unchanged(prev, &settings.vst3_chain_slots));

        // 2. Settings 全体を Value::Object 化、複合フィールドを取り出す。
        // v2.5.0 が知らない enum variant は、旧版が無視できる追加フィールドへ退避した
        // clone を永続化する。live state は変更しない。
        let mut persisted = settings.clone();
        persisted.stash_post_filter_variants_for_persist();
        persisted.stash_toolbar_name_filter_for_persist();
        // RatedAt は位置を復元せず不足列として末尾へ戻すため、先に除去する。
        // これにより、続く Place / PageCount の位置キャリアは実際に保存される列順を測る。
        persisted.stash_details_rated_at_for_persist();
        // Column carriers are restored PageCount -> Place during sanitize, so remove them
        // in the reverse order to preserve their relative positions when both are present.
        persisted.stash_details_place_for_persist();
        persisted.stash_details_page_count_for_persist();
        persisted.facet_filter.stash_kind_audio_for_persist();
        persisted.facet_filter.stash_extended_date_for_persist();
        persisted.facet_filter.stash_extended_size_for_persist();
        persisted.facet_filter.stash_bookmark_states_for_persist();
        for definition in &mut persisted.smart_folders {
            for rule in &mut definition.rules {
                rule.filter.stash_extended_size_for_persist();
                rule.filter.stash_bookmark_states_for_persist();
            }
        }
        // VST3 の 2 フィールドは `extract_complex_fields` が直後に捨てるだけなので、
        // `Value` を組み立てる前に外す。残したままだと state chunk (実機で 32MB) を
        // 毎回 JSON 文字列へ複製してから捨てることになる (v3.3.1 §1.0b、実測 10.5ms)。
        // 実際の行の書き出しは下で `settings` (= 元の参照) から行う。
        // `strip_vst3_payload_before_kv` が COMPLEX_FIELDS との対応を保証する。
        strip_vst3_payload_before_kv(&mut persisted);
        let mut value = serde_json::to_value(&persisted)?;
        let map = match value.as_object_mut() {
            Some(m) => m,
            None => {
                return Err(SettingsDbError::Serde(serde::de::Error::custom(
                    "Settings did not serialize to a JSON object",
                )));
            }
        };
        let complex = extract_complex_fields(map);

        // 3. transaction 内で DB 更新
        let tx = inner.conn.unchecked_transaction()?;
        write_settings_kv(&tx, map)?;
        write_favorites(&tx, &settings.favorites)?;
        write_tags(&tx, &settings.tags)?;
        write_video_resume_positions(&tx, &settings.video_resume_positions)?;
        write_video_watched_to_end(&tx, &settings.video_watched_to_end)?;
        write_video_audio_track_choices(&tx, &settings.video_audio_track_choices)?;
        // `custom_open_with_apps` は移行元の照合用にテーブルと既存行を残すが、
        // 外部ツール UI への載せ替え後は更新しない。
        write_external_tools(&tx, &settings.external_tools)?;
        if chain_changed {
            write_vst3_plugins(&tx, &settings.vst3_plugins)?;
        }
        if slots_changed {
            write_vst3_chain_slots(&tx, &settings.vst3_chain_slots)?;
        }
        // Codex P1 v6 (2026-05-13): `bootstrap_complete = '1'` を schema_meta に書く。
        // この marker が **無いまま** RequireExisting で開かれた DB は「init_schema は
        // 通ったが最初の save_full 前に crash した状態」と判別され、Corrupted 扱いで
        // bak / JSON fallback に倒れる (= defaults 上書き事故の追加防御)。
        // INSERT OR IGNORE で冪等 (= 2 回目以降は no-op)。schema_meta 自体は init_schema
        // で作成済み。本 marker は **commit と同 transaction 内** で書く必要がある
        // (= "save_full の中身が永続化された瞬間に marker も付く" 不変条件)。
        // この save が **新規 DB の最初の保存** かどうか。marker を書いてよいのはここだけで、
        // 判定は marker を立てるのと同じ transaction の中で行う。
        let bootstrap_save = !existing_bootstrap_marker_present(&tx)?;
        tx.execute(
            "INSERT OR IGNORE INTO schema_meta(key, value) VALUES ('bootstrap_complete', '1')",
            [],
        )?;
        // 新規 bootstrap は Settings の既定値 (FileName) をそのまま保存し、同じ
        // transaction で「既定変更の適用済み」だけを記録する。既存 DB の値変更は
        // load_into_settings 冒頭の migration が値と marker を原子的に書く。
        //
        // **既存 DB の通常保存では書かない。** migration が I/O / SQL 失敗で rollback した
        // 直後は「値は旧いまま・marker 無し = 次の load で再試行する」状態で、そこへ通常保存が
        // marker だけ立てると再試行が永久に止まる。移行元が旧 `custom_open_with_apps` の
        // 場合、利用者の登録アプリが UI から消えたまま戻らない (v3.5.0 レビュー F15)。
        // marker を立ててよいのは「移行を実行した migration 自身」と「移行対象が原理的に
        // 存在しない新規 DB の bootstrap」の 2 つだけ。
        if bootstrap_save {
            tx.execute(
                "INSERT OR IGNORE INTO schema_meta(key, value) VALUES (?1, '1')",
                params![SINGLETON_ENDPOINT_MIGRATION_META_KEY],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO schema_meta(key, value) VALUES (?1, '1')",
                params![FOLDER_THUMB_SORT_DEFAULT_V2_META_KEY],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO schema_meta(key, value) VALUES (?1, '1')",
                params![EXTERNAL_TOOLS_MIGRATION_META_KEY],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO schema_meta(key, value) VALUES (?1, '1')",
                params![RECENT_OPEN_WITH_LAUNCH_MIGRATION_META_KEY],
            )?;
        }
        // app_version は DB を「開いた版」ではなく、設定内容を最後に正常保存した版を示す。
        // backup rotation はこの save より前に走るため、bak1 側には直前の保存版が残る。
        tx.execute(
            "INSERT INTO schema_meta(key, value) VALUES ('app_version', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![env!("CARGO_PKG_VERSION")],
        )?;
        // 補足: complex は読み捨ててもよいが、unused 警告を避けるために保持する
        // (= 将来 complex 側だけ partial save する API を追加するときに使う)。
        let _ = complex;
        tx.commit()?;

        // 4. commit 成功してから「直近保存した中身」を更新する。
        {
            let mut live = self
                .live_agent_permission
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if live.0 != new_agent_permission {
                *live = (new_agent_permission, next_agent_permission_epoch());
            }
        }
        // clone は `Arc` の参照カウント加算だけで、state chunk は複製されない。
        if chain_changed {
            inner.last_saved_vst3_chain = Some(settings.vst3_plugins.clone());
        }
        if slots_changed {
            inner.last_saved_vst3_slots = Some(settings.vst3_chain_slots.clone());
        }
        Ok(())
    }

    /// Worker-only favorite additions through the existing Settings owner. Other
    /// fields (including geometry changed while the modal is shown) are preserved.
    pub(crate) fn copy_folder_zip_favorites(
        &self,
        pairs: &[(FavoriteEntry, FavoriteEntry)],
        phase: crate::image_folder_zip_metadata::CopyPhase,
    ) -> Result<(), SettingsDbError> {
        let mut inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        let tx = inner.conn.transaction()?;
        let mut current = read_favorites(&tx)?;
        for (old, new) in pairs {
            if !current
                .iter()
                .any(|f| favorite_entries_equal(std::slice::from_ref(f), std::slice::from_ref(old)))
            {
                return Err(SettingsDbError::Corrupted(
                    "source favorite changed during conversion".into(),
                ));
            }
            if let Some(existing) = current.iter().find(|f| {
                crate::path_key::normalize_keep_drive(&f.path)
                    == crate::path_key::normalize_keep_drive(&new.path)
            }) {
                if !favorite_entries_equal(
                    std::slice::from_ref(existing),
                    std::slice::from_ref(new),
                ) {
                    return Err(SettingsDbError::Corrupted(
                        crate::image_folder_zip_metadata::CONFLICT.into(),
                    ));
                }
            } else {
                current.push(new.clone());
            }
        }
        if current.len() > crate::settings::MAX_FAVORITES {
            return Err(SettingsDbError::Corrupted("favorite limit exceeded".into()));
        }
        if phase == crate::image_folder_zip_metadata::CopyPhase::Apply {
            write_favorites(&tx, &current)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// `PRAGMA wal_checkpoint(TRUNCATE)` を実行する。WAL の全 frame を main に
    /// 統合 + WAL ファイルを 0 バイトに truncate する。
    ///
    /// 2026-05-17 Codex P2 対応で追加。`settings_restore::restore_from` の atomic rename
    /// 直前に呼べば、main が self-contained になるので、rename 失敗時に「未 checkpoint
    /// の WAL データ消失」事故を避けられる。
    ///
    /// **戻り値の検査** (2026-05-17 Codex P1 round 2): SQLite の `PRAGMA wal_checkpoint`
    /// は `(busy, log, checkpointed)` の 3 列を返す。`execute_batch` だとこの行を
    /// 取りこぼして「busy で実は何も checkpoint されていない」を見逃す。`query_row`
    /// で busy を読み取り、`busy != 0` なら `Transient` で fail する (= 呼び出し側は
    /// retry または abort を判断できる)。
    pub fn checkpoint_truncate(&self) -> Result<(), SettingsDbError> {
        let inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        let (busy, log, checkpointed): (i64, i64, i64) =
            inner
                .conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
        if busy != 0 {
            // 別 reader/writer が WAL を握っていて TRUNCATE できなかった。
            // restore 系の呼び出し元は「main が self-contained でないかも」を意味するので
            // ここで abort してもらう。Transient ラップで分類する。
            return Err(SettingsDbError::Transient(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::DatabaseBusy,
                    extended_code: 0,
                },
                Some(format!(
                    "wal_checkpoint(TRUNCATE) busy=1 log={log} checkpointed={checkpointed}"
                )),
            )));
        }
        Ok(())
    }

    /// `VACUUM INTO` で snapshot を作成する。
    ///
    /// `target` が存在しないことを呼び出し側で保証する (SQLite の VACUUM INTO は
    /// target が既存だとエラーになる)。世代 rotation の Phase 5 で使う。
    pub fn backup_to(&self, target: &Path) -> Result<(), SettingsDbError> {
        let inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        // VACUUM INTO はパラメータ binding が使えないので、target をエスケープして
        // 埋め込む。target は呼出側 (rotate_db_backups) が生成する制御パスなので
        // injection リスクは低いが、シングルクオートだけ二重化する。
        let target_str = target.to_string_lossy();
        let escaped = target_str.replace('\'', "''");
        let sql = format!("VACUUM INTO '{escaped}'");
        inner.conn.execute_batch(&sql)?;
        Ok(())
    }

    /// `schema_meta.migrated_from_json_at = <unix_ts>` を冪等に書く。
    /// Phase 2 で JSON migration を完了したときに 1 回だけ呼ぶ。既存の row があれば
    /// 上書きせずそのまま (= 最初の migration 時刻が安定する)。
    pub fn record_migrated_from_json(&self) -> Result<(), SettingsDbError> {
        let inner = self.inner.lock().map_err(|_| SettingsDbError::Poisoned)?;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        inner.conn.execute(
            "INSERT OR IGNORE INTO schema_meta(key, value) VALUES ('migrated_from_json_at', ?1)",
            params![ts.to_string()],
        )?;
        Ok(())
    }

    /// 世代バックアップ (spec §6.1) を 1 回だけ実行する。
    ///
    /// プロセス内最初の user save で 1 回だけ呼ぶ前提 (= `BACKUP_DONE_THIS_SESSION`
    /// に相当するフラグは呼出側で管理)。bootstrap save (= clean install / migration
    /// 直後の最初の save_full) では呼ばない。
    ///
    /// 動作:
    /// 1. `bak10` を削除 (存在しない場合は無視)
    /// 2. `bak9` → `bak10`, `bak8` → `bak9`, ..., `bak1` → `bak2` (rename)
    /// 3. `VACUUM INTO bak1` で現在 DB の snapshot を作成
    ///
    /// 1 と 2 の rename 中に crash しても disk 上は seek 可能な状態を保つ
    /// (= `VACUUM INTO` は別ファイル作成なので main DB は無事)。
    /// crash 後の再起動では bak1 が「前回 session 開始時の状態」のままになる。
    pub fn rotate_backups(&self, data_dir: &Path) -> Result<(), SettingsDbError> {
        // T42 (Codex P2 / 2026-05-16) の snapshot-first 順序は tags.db と共有の正本
        // (`crate::db_backup::rotate_generation_backups`) に集約した。フロー詳細と
        // crash 安全性の根拠はそちらのモジュールコメントを参照。
        crate::db_backup::rotate_generation_backups(
            data_dir,
            "settings.db",
            crate::db_backup::MAX_GENERATIONS,
            &|msg| log_diag(&crate::safe_format!("settings_db: {msg}")),
            &|tmp| self.backup_to(tmp).map_err(|e| e.to_string()),
        )
        .map_err(|msg| {
            SettingsDbError::Rusqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::CannotOpen,
                    extended_code: 0,
                },
                Some(msg),
            ))
        })
    }

    /// テスト用: in-memory SQLite を直接開く。
    #[cfg(test)]
    fn open_in_memory_for_test() -> Result<Self, SettingsDbError> {
        let conn = Connection::open_in_memory()?;
        apply_pragmas(&conn)?;
        init_schema(&conn)?;
        let initial_permission = read_agent_permission(&conn)?;
        Ok(Self {
            inner: Mutex::new(Inner {
                conn,
                last_saved_vst3_chain: None,
                last_saved_vst3_slots: None,
            }),
            live_agent_permission: Mutex::new((initial_permission, next_agent_permission_epoch())),
        })
    }
}

// ---------------------------------------------------------------------------
// パス / family 判定
// ---------------------------------------------------------------------------

pub fn settings_db_path(data_dir: &Path) -> PathBuf {
    data_dir.join("settings.db")
}

/// Ambiguous を Ambiguous と判定する前のリトライ回数 (T06 v0.9.0 Codex P2 反映)。
/// AV / cloud sync の一瞬の blip が原因なら 1-2 リトライで Present / ConfirmedAbsent に
/// 落ち着くケースが多いので、ユーザーに「save 抑止セッション」を強いる前に試行する。
const FAMILY_PRESENCE_RETRY_ATTEMPTS: u32 = 3;
const FAMILY_PRESENCE_RETRY_BACKOFF_MS: u64 = 80;

/// `settings_db_family_presence` を `Ambiguous` が出るうちは最大 N 回リトライする。
/// `Present` / `ConfirmedAbsent` に落ち着いたら即返す。
pub fn settings_db_family_presence_with_retry(data_dir: &Path) -> FamilyPresence {
    for attempt in 0..FAMILY_PRESENCE_RETRY_ATTEMPTS {
        let presence = settings_db_family_presence(data_dir);
        if presence != FamilyPresence::Ambiguous {
            if attempt > 0 {
                log_diag(&crate::safe_format!(
                    "settings_db: family presence stabilized to {} on attempt {}",
                    presence.log_kind(),
                    attempt + 1
                ));
            }
            return presence;
        }
        if attempt + 1 < FAMILY_PRESENCE_RETRY_ATTEMPTS {
            std::thread::sleep(std::time::Duration::from_millis(
                FAMILY_PRESENCE_RETRY_BACKOFF_MS,
            ));
        }
    }
    FamilyPresence::Ambiguous
}

/// 家族存在判定の三状態 (T06 v0.9.0)。bool で「無い」と返していた経路を
/// `ConfirmedAbsent` / `Ambiguous` に分割し、Ambiguous の場合は decision tree が
/// 「clean install で defaults を書く」誤判定を起こさず save 抑止に倒せるようにする。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FamilyPresence {
    /// 家族のいずれか 1 つ以上が物理的に確認できた。
    Present,
    /// 全 metadata が NotFound + `read_dir` が成功 + マッチするエントリゼロ。
    /// 「本当に何も無い」と断定できた状態 (= clean install 経路へ進める)。
    ConfirmedAbsent,
    /// per-file metadata が NotFound 以外のエラーを返した、もしくは `read_dir`
    /// 自体が失敗 / iterator が途中で error を返したケース。判定不能なので
    /// 上層は save 抑止 + 既存データ保護に倒す。
    Ambiguous,
}

impl FamilyPresence {
    pub(crate) fn log_kind(self) -> &'static str {
        match self {
            Self::Present => "Present",
            Self::ConfirmedAbsent => "ConfirmedAbsent",
            Self::Ambiguous => "Ambiguous",
        }
    }
}

/// `settings.db` family (本体 + WAL/SHM + bak1..bak10) の存在を tri-state で判定する
/// (T06 v0.9.0)。bool 版 (`settings_db_family_exists`) は本関数の `Present` をラップする
/// 後方互換 wrapper。
///
/// `Ambiguous` の根拠:
/// - per-file `metadata` が NotFound 以外のエラー (PermissionDenied / 一時 I/O 等) を返した
/// - `read_dir` 自体が NotFound 以外のエラーを返した
/// - `read_dir` の iterator が途中で error を返した
///
/// `read_dir` が NotFound (= data_dir 自体が存在しない) のケースは ConfirmedAbsent と
/// 同等に扱う (新規環境の clean install を許可するため。data_dir が ambiguous なら
/// per-file metadata 側で先に Ambiguous が立つ)。
pub fn settings_db_family_presence(data_dir: &Path) -> FamilyPresence {
    let stage = startup_span(Stage::SettingsFamily);
    let result = settings_db_family_presence_inner(data_dir);
    stage.finish(if result == FamilyPresence::Ambiguous {
        Outcome::Error
    } else {
        Outcome::Ok
    });
    result
}

fn settings_db_family_presence_inner(data_dir: &Path) -> FamilyPresence {
    let mut ambiguous = false;
    let candidates = family_filenames();
    for name in &candidates {
        let p = data_dir.join(name);
        match std::fs::metadata(&p) {
            Ok(_) => return FamilyPresence::Present,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => ambiguous = true,
        }
    }
    // 経路 2: read_dir 列挙 — entry ごとに error を許容しないため flatten() を使わない。
    match std::fs::read_dir(data_dir) {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(e) => {
                        if let Some(name) = e.file_name().to_str()
                            && is_family_filename(name)
                        {
                            return FamilyPresence::Present;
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
            // data_dir 自体が無い: 新規環境とみなして clean install を許可。
            if ambiguous {
                FamilyPresence::Ambiguous
            } else {
                FamilyPresence::ConfirmedAbsent
            }
        }
        Err(_) => FamilyPresence::Ambiguous,
    }
}

/// `settings.db` family (本体 + WAL/SHM + bak1..bak10) のいずれかが物理的に
/// 存在するか。
///
/// 後方互換 wrapper: `settings_db_family_presence(d) == Present` のシュガー。
/// `Ambiguous` を「家族なし」とは扱いたくないため、ブール判定では false を返す
/// (= 呼び出し側が判定不能を `Present` と誤認しないように、保守的に false 寄り)。
/// 新規コードは `settings_db_family_presence` で三状態を見ること。
pub fn settings_db_family_exists(data_dir: &Path) -> bool {
    matches!(
        settings_db_family_presence(data_dir),
        FamilyPresence::Present
    )
}

/// `settings.db` family の正準ファイル名一覧。
/// `settings_restore` モジュールも同じ家族定義に依存するので `pub(crate)` 公開。
pub(crate) fn family_filenames() -> Vec<String> {
    let mut v = vec![
        "settings.db".to_string(),
        "settings.db-wal".to_string(),
        "settings.db-shm".to_string(),
    ];
    for i in 1..=10 {
        v.push(format!("settings.db.bak{i}"));
    }
    v
}

fn is_family_filename(name: &str) -> bool {
    if name == "settings.db" || name == "settings.db-wal" || name == "settings.db-shm" {
        return true;
    }
    if let Some(rest) = name.strip_prefix("settings.db.bak") {
        // spec §6 で定義された世代 = **正準形の** bak1..bak10 のみ。
        // 範囲外 (bak0 / bak11 / bak100) と先頭ゼロ (bak01) は family 扱いしない
        // (Codex P3 v4/v5 2026-05-13: 異物を family と誤判定すると、main 不在時に
        // save 抑止に倒れてクリーンインストール経路が永久に動かなくなる)。
        // 「rotate_db_backups が生成する canonical 名以外は無視する」ポリシー。
        if let Ok(n) = rest.parse::<u32>() {
            // 先頭ゼロを弾く: parse は "01" -> 1 を許すが正準形 1 桁とは違う。
            if rest == n.to_string() {
                return (1..=10).contains(&n);
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// open / pragmas / schema
// ---------------------------------------------------------------------------

fn startup_span(stage: Stage) -> miv_startup::Span {
    let operation = span(Lane::Core, stage);
    match watch_handle(WatchSlot::CoreStartup) {
        Some(watch) => operation.watched(watch),
        None => operation,
    }
}

fn startup_operation<T, E>(stage: Stage, operation: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    let operation_span = startup_span(stage);
    let result = operation();
    operation_span.finish(if result.is_ok() {
        Outcome::Ok
    } else {
        Outcome::Error
    });
    result
}

fn apply_pragmas(conn: &Connection) -> rusqlite::Result<()> {
    startup_operation(Stage::SettingsPragma, || apply_pragmas_inner(conn))
}

fn apply_pragmas_inner(conn: &Connection) -> rusqlite::Result<()> {
    // journal_mode=WAL は in-memory DB で no-op になるので silently ignore する
    // (rusqlite が "memory" を返すケース)。本番では WAL に切り替わる。
    let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    conn.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA wal_autocheckpoint = 1000;
         PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;",
    )?;
    Ok(())
}

/// bootstrap 済み DB に存在しなければならないテーブル一覧 (Codex P2 v11 2026-05-14)。
/// 1 つでも消えていたら `init_schema` の `CREATE IF NOT EXISTS` で silently 再作成
/// される → empty で load → save_full で完全消去、を防ぐために事前検査する。
const REQUIRED_TABLES_AFTER_BOOTSTRAP: &[&str] = &[
    "schema_meta",
    "settings_kv",
    "favorites",
    "tags",
    "video_resume_positions",
    "vst3_plugins",
    "vst3_chain_slots",
    "recent_open_with_apps",
    "custom_open_with_apps",
];

/// `RequireExisting` モードで開いた DB が **bootstrap 完了済み** (= 最初の save_full が
/// 成功して中身が書かれた) 既存ファイルであることを保証する。
///
/// SQLite は空ファイル (0 バイト) や形式上有効な空 DB を `Connection::open` で
/// 受け付けてしまう。`init_schema` だけが走り `save_full` 前に crash したケースも
/// 「テーブルとスキーマだけ存在し中身ゼロ」になる。そのまま defaults でロードすると
/// bak / JSON migration への fallback 経路が奪われる
/// (Codex P3 v5 + P1 v6 2026-05-13)。
///
/// 判定段階:
/// 1. `schema_meta` テーブルが存在するか (= 完全に空の DB 検出)
/// 2. `schema_version` row があるか (= init_schema 終了確認、partial-init 検出)
/// 3. `bootstrap_complete = '1'` row があるか (= 最初の save_full がコミットされたか)
/// 4. 必須テーブル全部が存在するか (Codex P2 v11 2026-05-14: テーブル単位の消失検出)
///
/// 3 の marker は `save_full` の transaction 内で書く (= 中身と同じ瞬間に永続化される)。
/// この四段確認で「init_schema 後 / save_full 前に crash」「個別テーブル消失」のいずれも
/// Corrupted として bak 経路へ倒す。
fn ensure_existing_db_initialized(conn: &Connection) -> Result<(), SettingsDbError> {
    // schema_meta テーブル自体の存在をまず見る。
    let table_exists: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_meta'",
            [],
            |_| Ok(true),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            _ => Err(e),
        })
        .map_err(|e| classify_rusqlite_error_for_open(e, "ensure_existing_db_initialized:table"))?;
    if !table_exists {
        log_diag(&crate::safe_format!(
            "settings_db: RequireExisting open: schema_meta table missing (empty or partial DB)"
        ));
        return Err(SettingsDbError::Corrupted(
            "RequireExisting: schema_meta table missing".to_string(),
        ));
    }
    // schema_version row が無ければ partial-init として Corrupted 扱い。
    let has_version: bool = conn
        .query_row(
            "SELECT 1 FROM schema_meta WHERE key = 'schema_version'",
            [],
            |_| Ok(true),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            _ => Err(e),
        })
        .map_err(|e| {
            classify_rusqlite_error_for_open(e, "ensure_existing_db_initialized:version")
        })?;
    if !has_version {
        log_diag(&crate::safe_format!(
            "settings_db: RequireExisting open: schema_version row missing"
        ));
        return Err(SettingsDbError::Corrupted(
            "RequireExisting: schema_version row missing".to_string(),
        ));
    }
    // bootstrap_complete marker (Codex P1 v6): save_full が **一度も commit を成功させて
    // いない** 状態を検出する。`init_schema` だけ通って save_full 前に crash したケースは
    // schema_version はあるがこの marker は無い。
    let has_bootstrap: bool = conn
        .query_row(
            "SELECT 1 FROM schema_meta WHERE key = 'bootstrap_complete'",
            [],
            |_| Ok(true),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            _ => Err(e),
        })
        .map_err(|e| {
            classify_rusqlite_error_for_open(e, "ensure_existing_db_initialized:bootstrap")
        })?;
    if !has_bootstrap {
        log_diag(&crate::safe_format!(
            "settings_db: RequireExisting open: bootstrap_complete marker missing \
             (init_schema ran but no save_full committed)"
        ));
        return Err(SettingsDbError::Corrupted(
            "RequireExisting: bootstrap_complete marker missing".to_string(),
        ));
    }
    // Codex P2 v11 (2026-05-14): 個別テーブルの消失検出。`init_schema` の
    // CREATE IF NOT EXISTS が silently 再作成して empty で load される事故を防ぐ。
    let mut stmt = conn
        .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")
        .map_err(|e| classify_rusqlite_error_for_open(e, "ensure_existing_db_initialized:enum"))?;
    for table in REQUIRED_TABLES_AFTER_BOOTSTRAP {
        let exists: bool = stmt
            .query_row([table], |_| Ok(true))
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(false),
                _ => Err(e),
            })
            .map_err(|e| {
                classify_rusqlite_error_for_open(e, "ensure_existing_db_initialized:table_check")
            })?;
        if !exists {
            log_diag(&crate::safe_format!(
                "settings_db: RequireExisting open: required table '{table}' missing"
            ));
            return Err(SettingsDbError::Corrupted(format!(
                "RequireExisting: required table '{table}' missing"
            )));
        }
    }
    // `external_tools` did not exist in released databases, so it cannot be in the
    // unconditional list above: doing so would reject every legitimate upgrade before
    // `init_schema` can create the table. Once the migration marker exists, however, the
    // table is authoritative and must receive the same missing-table protection.
    let external_tools_are_authoritative = conn
        .query_row(
            "SELECT 1 FROM schema_meta WHERE key = ?1",
            params![EXTERNAL_TOOLS_MIGRATION_META_KEY],
            |_| Ok(()),
        )
        .optional()
        .map_err(|error| {
            classify_rusqlite_error_for_open(
                error,
                "ensure_existing_db_initialized:external_tools_marker",
            )
        })?
        .is_some();
    if external_tools_are_authoritative {
        let exists = stmt
            .query_row(["external_tools"], |_| Ok(true))
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok(false),
                _ => Err(error),
            })
            .map_err(|error| {
                classify_rusqlite_error_for_open(
                    error,
                    "ensure_existing_db_initialized:external_tools_table",
                )
            })?;
        if !exists {
            log_diag(&crate::safe_format!(
                "settings_db: RequireExisting open: authoritative external_tools table missing"
            ));
            return Err(SettingsDbError::Corrupted(
                "RequireExisting: required table 'external_tools' missing".to_string(),
            ));
        }
    }
    Ok(())
}

/// `schema_meta.bootstrap_complete` row が既に存在するか確認する
/// (Codex P2 v7 2026-05-13)。`schema_meta` テーブル自体が無い場合 (= 完全に空の DB) は
/// false を返す (= bootstrap 未完了)。
fn existing_bootstrap_marker_present(conn: &Connection) -> Result<bool, SettingsDbError> {
    // schema_meta が無いと query が落ちるので、まずテーブル存在チェック。
    let table_exists: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_meta'",
            [],
            |_| Ok(true),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            _ => Err(e),
        })
        .map_err(|e| classify_rusqlite_error_for_open(e, "bootstrap_marker:table"))?;
    if !table_exists {
        return Ok(false);
    }
    let present: bool = conn
        .query_row(
            "SELECT 1 FROM schema_meta WHERE key = 'bootstrap_complete'",
            [],
            |_| Ok(true),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            _ => Err(e),
        })
        .map_err(|e| classify_rusqlite_error_for_open(e, "bootstrap_marker:row"))?;
    Ok(present)
}

/// `PRAGMA integrity_check(1)` を回し、SQLite エラーは open 系として分類、
/// 戻り文字列が "ok" 以外なら `Corrupted` を返す (Codex P1 対応で旧
/// `check_integrity` を retire したものの代替)。
fn check_integrity_classified(conn: &Connection) -> Result<(), SettingsDbError> {
    startup_operation(Stage::SettingsIntegrity, || {
        check_integrity_classified_inner(conn)
    })
}

fn check_integrity_classified_inner(conn: &Connection) -> Result<(), SettingsDbError> {
    let result: String = conn
        .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))
        .map_err(|e| classify_rusqlite_error_for_open(e, "integrity_check"))?;
    if result.eq_ignore_ascii_case("ok") {
        Ok(())
    } else {
        log_diag(&crate::safe_format!(
            "settings_db: integrity_check returned non-ok: {result}"
        ));
        Err(SettingsDbError::Corrupted(format!(
            "integrity_check returned: {result}"
        )))
    }
}

/// `schema_meta.app_version` が実行中バイナリより新しい場合、既存 DB を一切更新する前に
/// `Incompatible` を返す。row が無い旧 DB や semver でない開発版ラベルは、従来どおり
/// deserialize による実互換性判定へ委ねる。
fn reject_newer_app_version(conn: &Connection) -> Result<(), SettingsDbError> {
    let meta_exists = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_meta'",
            [],
            |_| Ok(true),
        )
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            other => Err(other),
        })
        .map_err(|error| {
            classify_rusqlite_error_for_open(error, "find schema_meta before version check")
        })?;
    if !meta_exists {
        return Ok(());
    }
    let stored = match conn.query_row(
        "SELECT value FROM schema_meta WHERE key = 'app_version'",
        [],
        |row| row.get::<_, String>(0),
    ) {
        Ok(version) => version,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(()),
        Err(error) => {
            return Err(classify_rusqlite_error_for_open(
                error,
                "read schema_meta.app_version",
            ));
        }
    };
    let Ok(stored_version) = semver::Version::parse(stored.trim_start_matches('v')) else {
        return Ok(());
    };
    let Ok(current_version) = semver::Version::parse(env!("CARGO_PKG_VERSION")) else {
        return Ok(());
    };
    if stored_version > current_version {
        return Err(SettingsDbError::Incompatible(format!(
            "saved by mImageViewer {stored}; current build is {}",
            env!("CARGO_PKG_VERSION")
        )));
    }
    Ok(())
}

fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    startup_operation(Stage::SettingsSchema, || init_schema_inner(conn))
}

fn init_schema_inner(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_meta (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS settings_kv (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS favorites (
            id                    BLOB PRIMARY KEY,
            name                  TEXT NOT NULL,
            path                  TEXT NOT NULL,
            sort_index            INTEGER NOT NULL,
            auto_index_structure  INTEGER NOT NULL DEFAULT 0,
            auto_index_metadata   INTEGER NOT NULL DEFAULT 0,
            auto_index_thumbs     INTEGER NOT NULL DEFAULT 0,
            auto_index_similar    INTEGER NOT NULL DEFAULT 0,
            cover_auto_crop       INTEGER NOT NULL DEFAULT 0,
            idle_prepare_range    INTEGER NOT NULL DEFAULT 0,
            idle_prepare_auto_tags INTEGER NOT NULL DEFAULT 0,
            idle_prepare_captions INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS favorites_sort ON favorites(sort_index);

         CREATE TABLE IF NOT EXISTS tags (
            id             BLOB PRIMARY KEY,
            name           TEXT NOT NULL,
            tag_key        TEXT,
            show_shortcut  INTEGER NOT NULL DEFAULT 1,
            sort_index     INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS tags_sort ON tags(sort_index);

         CREATE TABLE IF NOT EXISTS video_resume_positions (
            path_normalized TEXT PRIMARY KEY,
            position_secs   REAL NOT NULL,
            updated_at      INTEGER NOT NULL,
            media_time      INTEGER NOT NULL DEFAULT 0
         );

         CREATE TABLE IF NOT EXISTS video_watched_to_end (
            path_normalized TEXT PRIMARY KEY,
            updated_at      INTEGER NOT NULL
         );

         CREATE TABLE IF NOT EXISTS video_audio_track_choices (
            path_normalized TEXT PRIMARY KEY,
            stream_index INTEGER NOT NULL,
            codec TEXT NOT NULL,
            language TEXT,
            channels INTEGER,
            title TEXT,
            updated_at INTEGER NOT NULL
         );

         CREATE TABLE IF NOT EXISTS vst3_plugins (
            plugin_path  TEXT PRIMARY KEY,
            chain_index  INTEGER NOT NULL UNIQUE,
            plugin_name  TEXT,
            bypass       INTEGER NOT NULL DEFAULT 0,
            user_hidden  INTEGER NOT NULL DEFAULT 0,
            gui_pos_x    INTEGER,
            gui_pos_y    INTEGER,
            gui_size_w   INTEGER,
            gui_size_h   INTEGER,
            state        TEXT
         );

         CREATE TABLE IF NOT EXISTS vst3_chain_slots (
            slot_index     INTEGER PRIMARY KEY,
            name           TEXT NOT NULL,
            gui_visible    INTEGER NOT NULL DEFAULT 1,
            video_compact  INTEGER NOT NULL DEFAULT 0,
            plugins_json   TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS recent_open_with_apps (
            exe_path      TEXT PRIMARY KEY,
            display_name  TEXT NOT NULL,
            sort_index    INTEGER NOT NULL,
            launch_kind   TEXT
         );
         CREATE INDEX IF NOT EXISTS recent_apps_sort
            ON recent_open_with_apps(sort_index);

         CREATE TABLE IF NOT EXISTS custom_open_with_apps (
            exe_path      TEXT PRIMARY KEY,
            display_name  TEXT NOT NULL,
            sort_index    INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS custom_apps_sort
            ON custom_open_with_apps(sort_index);

         CREATE TABLE IF NOT EXISTS external_tools (
            id                   INTEGER PRIMARY KEY,
            name                 TEXT NOT NULL,
            launch_kind          TEXT NOT NULL,
            launch_value         TEXT,
            arguments            TEXT NOT NULL,
            working_directory    TEXT,
            show_console         INTEGER NOT NULL DEFAULT 0,
            payload              TEXT NOT NULL,
            video                TEXT NOT NULL,
            spread               TEXT NOT NULL,
            selection            TEXT NOT NULL,
            confirmation_threshold INTEGER NOT NULL,
            max_targets          INTEGER NOT NULL,
            pdf_render_long_edge INTEGER NOT NULL,
            keep_temp            INTEGER NOT NULL,
            sort_index           INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS external_tools_sort
            ON external_tools(sort_index);",
    )?;
    if !table_has_column(conn, "recent_open_with_apps", "launch_kind")? {
        conn.execute(
            "ALTER TABLE recent_open_with_apps ADD COLUMN launch_kind TEXT",
            [],
        )?;
    }
    if !table_has_column(conn, "video_resume_positions", "media_time")? {
        conn.execute(
            "ALTER TABLE video_resume_positions ADD COLUMN media_time INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    migrate_favorites_table(conn)?;
    // `external_tools` は v3.5.0 で出荷済み。登録を保持したまま列だけを追加する。
    // 開発中に使っていた shape marker による DROP TABLE 経路へ戻してはならない。
    if !table_has_column(conn, "external_tools", "show_console")? {
        conn.execute(
            "ALTER TABLE external_tools
             ADD COLUMN show_console INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    migrate_tags_table(conn)?;

    // schema_version は schema migration 後の現行値へ更新する。新しい版の DB は
    // reject_newer_app_version で init_schema より前に止まるため、downgrade では触らない。
    // app_version は open では書き換えず、save_full の commit 内で
    // 「最後に正常保存した版」へ更新する。
    // migrated_from_json_at は Phase 2 (JSON migration) でセットされる。
    let app_version = env!("CARGO_PKG_VERSION");
    conn.execute(
        "INSERT INTO schema_meta(key, value) VALUES ('schema_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![SCHEMA_VERSION],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO schema_meta(key, value) VALUES ('app_version', ?1)",
        params![app_version],
    )?;
    Ok(())
}

/// `FavoriteEntry` はリリース済みの永続型なので、列追加は既存行を保つ ALTER で行う。
/// JSON 側の serde default だけでは SQLite の複合テーブルを移行できない。
fn migrate_favorites_table(conn: &Connection) -> rusqlite::Result<()> {
    if !table_has_column(conn, "favorites", "auto_index_similar")? {
        conn.execute(
            "ALTER TABLE favorites
             ADD COLUMN auto_index_similar INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !table_has_column(conn, "favorites", "cover_auto_crop")? {
        conn.execute(
            "ALTER TABLE favorites
             ADD COLUMN cover_auto_crop INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    // v6.10 (§1.1268). Keep new columns after every released step above.
    if !table_has_column(conn, "favorites", "idle_prepare_captions")? {
        conn.execute(
            "ALTER TABLE favorites ADD COLUMN idle_prepare_captions INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !table_has_column(conn, "favorites", "idle_prepare_auto_tags")? {
        conn.execute(
            "ALTER TABLE favorites ADD COLUMN idle_prepare_auto_tags INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !table_has_column(conn, "favorites", "idle_prepare_range")? {
        conn.execute(
            "ALTER TABLE favorites ADD COLUMN idle_prepare_range INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}
fn table_has_column(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |row| {
        let name: String = row.get(1)?;
        Ok(name)
    })?;
    for row in rows {
        if row? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn migrate_tags_table(conn: &Connection) -> rusqlite::Result<()> {
    if !table_has_column(conn, "tags", "tag_key")? {
        conn.execute("ALTER TABLE tags ADD COLUMN tag_key TEXT", [])?;
    }
    if !table_has_column(conn, "tags", "show_shortcut")? {
        conn.execute(
            "ALTER TABLE tags ADD COLUMN show_shortcut INTEGER NOT NULL DEFAULT 1",
            [],
        )?;
    }
    normalize_tags_table_rows(conn)?;
    conn.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS tags_tag_key ON tags(tag_key)",
        [],
    )?;
    Ok(())
}

fn normalize_tags_table_rows(conn: &Connection) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(
        "SELECT id, name, tag_key, show_shortcut, sort_index
         FROM tags
         ORDER BY sort_index ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        let id: Vec<u8> = row.get(0)?;
        let name: String = row.get(1)?;
        let tag_key: Option<String> = row.get(2)?;
        let show_shortcut: i64 = row.get(3)?;
        let sort_index: i64 = row.get(4)?;
        Ok((
            id,
            name,
            tag_key.unwrap_or_default(),
            show_shortcut != 0,
            sort_index,
        ))
    })?;

    let mut merged: Vec<(Vec<u8>, String, String, bool, i64)> = Vec::new();
    let mut key_to_idx: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for row in rows {
        let (id, name, tag_key, show_shortcut, sort_index) = row?;
        let name = crate::tags_db::normalize_tag_display_name(&name);
        let key = if tag_key.trim().is_empty() {
            crate::tags_db::normalize_tag_key(&name)
        } else {
            crate::tags_db::normalize_tag_key(&tag_key)
        };
        if key.is_empty() || name.chars().count() > 64 {
            continue;
        }
        let display = if name.is_empty() { key.clone() } else { name };
        if let Some(&idx) = key_to_idx.get(&key) {
            merged[idx].3 |= show_shortcut;
        } else {
            key_to_idx.insert(key.clone(), merged.len());
            merged.push((id, display, key, show_shortcut, sort_index));
        }
    }

    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM tags", [])?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO tags (id, name, tag_key, show_shortcut, sort_index)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for (idx, (id, name, tag_key, show_shortcut, _old_sort)) in merged.iter().enumerate() {
            insert.execute(params![
                id.as_slice(),
                name,
                tag_key,
                *show_shortcut as i64,
                idx as i64
            ])?;
        }
    }
    tx.commit()
}

// ---------------------------------------------------------------------------
// settings_kv (scalar / 小 array / 中 struct)
// ---------------------------------------------------------------------------

/// `settings_kv` へ載せる `Value` を組み立てる前に VST3 の payload を落とす。
///
/// この 2 フィールドは [`COMPLEX_FIELDS`] に含まれ、`extract_complex_fields` が
/// `settings_kv` から取り除いて読み捨てる。つまり **`Value` に載せる意味が無い**。
/// にもかかわらず `serde_json::to_value` は先に 32MB の base64 を複製するので、
/// 保存のたびに 10ms を捨てていた。ここで空にしておけば、後段の
/// `extract_complex_fields` は該当キーを見つけられず (= 何も取り出さず)、
/// `write_settings_kv` に渡る map の内容は従来と厳密に同じになる。
///
/// **行そのものの書き出しには影響しない**: `write_vst3_plugins` /
/// `write_vst3_chain_slots` は `persisted` ではなく元の `settings` を読む。
fn strip_vst3_payload_before_kv(persisted: &mut Settings) {
    debug_assert!(COMPLEX_FIELDS.contains(&"vst3_plugins"));
    debug_assert!(COMPLEX_FIELDS.contains(&"vst3_chain_slots"));
    persisted.vst3_plugins = Vec::new();
    persisted.vst3_chain_slots = Vst3ChainPresetSlots::default();
}

fn extract_complex_fields(map: &mut Map<String, Value>) -> Map<String, Value> {
    let mut taken = Map::new();
    for name in COMPLEX_FIELDS {
        if let Some(v) = map.remove(*name) {
            taken.insert((*name).to_string(), v);
        }
    }
    taken
}

/// v3.2.0 でフォルダ代表画像の既定を一覧と同じ FileName へ揃える一度きりの移行。
///
/// `settings_kv` は全フィールドを常に保存するため、旧既定の Numeric と利用者が明示した
/// Numeric を区別できない。marker が無い bootstrap 済み DB だけを一度 FileName にし、
/// 値と marker を同じ transaction で commit する。marker があれば利用者の現在値を守る。
fn migrate_folder_thumb_sort_default_v2(conn: &Connection) -> Result<bool, SettingsDbError> {
    let tx = conn.unchecked_transaction()?;
    let bootstrap_complete = tx
        .query_row(
            "SELECT 1 FROM schema_meta WHERE key = 'bootstrap_complete'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    if !bootstrap_complete {
        tx.commit()?;
        return Ok(false);
    }

    let already_migrated = tx
        .query_row(
            "SELECT 1 FROM schema_meta WHERE key = ?1",
            params![FOLDER_THUMB_SORT_DEFAULT_V2_META_KEY],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    if already_migrated {
        tx.commit()?;
        return Ok(false);
    }

    let file_name = serde_json::to_string(&crate::settings::SortOrder::FileName)?;
    tx.execute(
        "INSERT INTO settings_kv(key, value) VALUES ('folder_thumb_sort', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![file_name],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO schema_meta(key, value) VALUES (?1, '1')",
        params![FOLDER_THUMB_SORT_DEFAULT_V2_META_KEY],
    )?;
    tx.commit()?;
    Ok(true)
}

fn singleton_endpoint_marker_present(conn: &Connection) -> Result<bool, SettingsDbError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM schema_meta WHERE key = ?1",
            params![SINGLETON_ENDPOINT_MIGRATION_META_KEY],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some())
}

/// The marker is the authority. A partial pair of new keys cannot supersede the
/// released value, even when the current process failed to commit migration.
fn read_singleton_endpoint_settings(
    conn: &Connection,
) -> Result<crate::settings::SingletonSpreadEndpointSettings, SettingsDbError> {
    let read_raw = |key: &str| -> Result<Option<bool>, SettingsDbError> {
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings_kv WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|raw| serde_json::from_str(&raw).map_err(SettingsDbError::from))
            .transpose()
    };
    if !singleton_endpoint_marker_present(conn)? {
        let legacy = read_raw("singleton_spread_placement_enabled")?.unwrap_or(false);
        return Ok(crate::settings::SingletonSpreadEndpointSettings {
            first: legacy,
            last: legacy,
        });
    }
    let first = read_raw("singleton_spread_first_enabled")?.ok_or_else(|| {
        SettingsDbError::Incompatible(
            "completed singleton endpoint migration lacks first key".into(),
        )
    })?;
    let last = read_raw("singleton_spread_last_enabled")?.ok_or_else(|| {
        SettingsDbError::Incompatible(
            "completed singleton endpoint migration lacks last key".into(),
        )
    })?;
    Ok(crate::settings::SingletonSpreadEndpointSettings { first, last })
}

fn migrate_singleton_spread_endpoints(conn: &Connection) -> Result<bool, SettingsDbError> {
    let tx = conn.unchecked_transaction()?;
    if !existing_bootstrap_marker_present(&tx)? || singleton_endpoint_marker_present(&tx)? {
        tx.commit()?;
        return Ok(false);
    }
    let settings = read_singleton_endpoint_settings(&tx)?;
    for (key, value) in [
        ("singleton_spread_first_enabled", settings.first),
        ("singleton_spread_last_enabled", settings.last),
    ] {
        tx.execute(
            "INSERT INTO settings_kv(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, serde_json::to_string(&value)?],
        )?;
    }
    tx.execute(
        "INSERT INTO schema_meta(key, value) VALUES (?1, '1')",
        params![SINGLETON_ENDPOINT_MIGRATION_META_KEY],
    )?;
    tx.commit()?;
    Ok(true)
}

fn write_settings_kv(
    tx: &rusqlite::Transaction<'_>,
    map: &Map<String, Value>,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM settings_kv", [])?;
    let mut stmt = tx.prepare("INSERT INTO settings_kv(key, value) VALUES (?1, ?2)")?;
    for (k, v) in map.iter() {
        // serde_json::to_string は基本的に失敗しないが、念のため to_string を経由する。
        let s = v.to_string();
        stmt.execute(params![k, s])?;
    }
    Ok(())
}

fn read_settings_kv(conn: &Connection) -> Result<Map<String, Value>, SettingsDbError> {
    let mut stmt = conn.prepare("SELECT key, value FROM settings_kv")?;
    let rows = stmt.query_map([], |row| {
        let k: String = row.get(0)?;
        let v: String = row.get(1)?;
        Ok((k, v))
    })?;
    let mut map = Map::new();
    for row in rows {
        let (k, raw) = row?;
        // Codex P2 v10 (2026-05-14): settings_kv 行が壊れた JSON だったら Corrupted で返す
        // (favorites.id / plugins_json と対称)。Serde で返すと Phase 2 の bak fallback 経路に
        // 拾われない懸念があるため。
        let parsed: Value = serde_json::from_str(&raw).map_err(|e| {
            SettingsDbError::Corrupted(format!("settings_kv[{k}] value not valid JSON: {e}"))
        })?;
        map.insert(k, parsed);
    }
    Ok(map)
}

// ---------------------------------------------------------------------------
// favorites
// ---------------------------------------------------------------------------

fn write_favorites(
    tx: &rusqlite::Transaction<'_>,
    favorites: &[FavoriteEntry],
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM favorites", [])?;
    let mut stmt = tx.prepare(
        "INSERT INTO favorites
            (id, name, path, sort_index,
             auto_index_structure, auto_index_metadata, auto_index_thumbs,
             auto_index_similar, cover_auto_crop, idle_prepare_range, idle_prepare_auto_tags, idle_prepare_captions)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for (idx, fav) in favorites.iter().enumerate() {
        stmt.execute(params![
            fav.id.as_bytes().as_slice(),
            fav.name,
            fav.path.to_string_lossy().as_ref(),
            idx as i64,
            fav.auto_index_structure as i64,
            fav.auto_index_metadata as i64,
            fav.auto_index_thumbs as i64,
            fav.auto_index_similar as i64,
            match fav.cover_auto_crop {
                FavoriteCoverAutoCropPreference::FollowGlobal => 0_i64,
                FavoriteCoverAutoCropPreference::On => 1,
                FavoriteCoverAutoCropPreference::Off => 2,
            },
            fav.idle_prepare_range.days(),
            fav.idle_prepare_auto_tags as i64,
            fav.idle_prepare_captions as i64,
        ])?;
    }
    Ok(())
}

fn read_favorites(conn: &Connection) -> Result<Vec<FavoriteEntry>, SettingsDbError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, path, auto_index_structure, auto_index_metadata, auto_index_thumbs,
                auto_index_similar, cover_auto_crop, idle_prepare_range, idle_prepare_auto_tags, idle_prepare_captions
         FROM favorites
         ORDER BY sort_index ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        let id_bytes: Vec<u8> = row.get(0)?;
        let name: String = row.get(1)?;
        let path: String = row.get(2)?;
        let auto_index_structure: i64 = row.get(3)?;
        let auto_index_metadata: i64 = row.get(4)?;
        let auto_index_thumbs: i64 = row.get(5)?;
        let auto_index_similar: i64 = row.get(6)?;
        let cover_auto_crop: i64 = row.get(7)?;
        Ok((
            id_bytes,
            name,
            path,
            auto_index_structure != 0,
            auto_index_metadata != 0,
            auto_index_thumbs != 0,
            auto_index_similar != 0,
            match cover_auto_crop {
                1 => FavoriteCoverAutoCropPreference::On,
                2 => FavoriteCoverAutoCropPreference::Off,
                _ => FavoriteCoverAutoCropPreference::FollowGlobal,
            },
            IdlePrepareRange::from_days(row.get(8)?),
            row.get::<_, i64>(9)? != 0,
            row.get::<_, i64>(10)? != 0,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (
            id_bytes,
            name,
            path,
            ais,
            aim,
            ait,
            aiv,
            cover_auto_crop,
            idle_prepare_range,
            idle_prepare_auto_tags,
            idle_prepare_captions,
        ) = row?;
        // Codex P2 v8 (2026-05-13): UUID 長が 16 でないなら row 破損。silently nil に
        // fallback すると save_full 後に「ユーザーが個別 favorite を編集していた状態」
        // が消える。Corrupted で上層に伝え、bak / JSON migration へ倒す。
        let id = Uuid::from_slice(&id_bytes).map_err(|e| {
            SettingsDbError::Corrupted(format!(
                "favorites.id bytes invalid (len={}, name={name:?}): {e}",
                id_bytes.len()
            ))
        })?;
        out.push(FavoriteEntry {
            id,
            name,
            path: PathBuf::from(path),
            auto_index_structure: ais,
            auto_index_metadata: aim,
            auto_index_thumbs: ait,
            idle_prepare_auto_tags,
            idle_prepare_captions,
            idle_prepare_range,
            auto_index_similar: aiv,
            cover_auto_crop,
        });
    }
    Ok(out)
}

/// Remote の favorite 一覧を追従する read-only reader。
///
/// hot path は `PRAGMA data_version` だけを読み、別 connection の commit を観測した時だけ
/// favorites 全件を読み直す。書き込み connection と snapshot を共有しないため、本体 UI の
/// favorites 追加・削除を再起動なしで検出できる。
pub(crate) struct SettingsFavoritesReader {
    conn: Connection,
    data_version: i64,
    favorites: Arc<Vec<FavoriteEntry>>,
}

impl SettingsFavoritesReader {
    pub(crate) fn open_existing_read_only_at(
        path: &Path,
        initial: Vec<FavoriteEntry>,
    ) -> Result<Self, SettingsDbError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )?;
        conn.execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=5000;")?;
        let (data_version, favorites) = read_stable_favorites(&conn)?;
        let favorites = if favorite_entries_equal(&favorites, &initial) {
            initial
        } else {
            favorites
        };
        Ok(Self {
            conn,
            data_version,
            favorites: Arc::new(favorites),
        })
    }

    pub(crate) fn current(&mut self) -> Result<Arc<Vec<FavoriteEntry>>, SettingsDbError> {
        let current = sqlite_data_version(&self.conn)?;
        if current == self.data_version {
            return Ok(Arc::clone(&self.favorites));
        }
        let (data_version, favorites) = read_stable_favorites(&self.conn)?;
        self.data_version = data_version;
        if !favorite_entries_equal(&favorites, &self.favorites) {
            self.favorites = Arc::new(favorites);
        }
        Ok(Arc::clone(&self.favorites))
    }

    pub(crate) fn cached(&self) -> Arc<Vec<FavoriteEntry>> {
        Arc::clone(&self.favorites)
    }
}

fn read_stable_favorites(conn: &Connection) -> Result<(i64, Vec<FavoriteEntry>), SettingsDbError> {
    for _ in 0..3 {
        let before = sqlite_data_version(conn)?;
        let favorites = read_favorites(conn)?;
        let after = sqlite_data_version(conn)?;
        if before == after {
            return Ok((after, favorites));
        }
    }
    Err(SettingsDbError::Transient(rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error {
            code: rusqlite::ErrorCode::DatabaseBusy,
            extended_code: 0,
        },
        Some("favorites changed repeatedly while reading".to_owned()),
    )))
}

fn sqlite_data_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA data_version", [], |row| row.get(0))
}

fn favorite_entries_equal(left: &[FavoriteEntry], right: &[FavoriteEntry]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.id == right.id
                && left.name == right.name
                && left.path == right.path
                && left.auto_index_structure == right.auto_index_structure
                && left.auto_index_metadata == right.auto_index_metadata
                && left.auto_index_thumbs == right.auto_index_thumbs
                && left.idle_prepare_auto_tags == right.idle_prepare_auto_tags
                && left.idle_prepare_captions == right.idle_prepare_captions
                && left.idle_prepare_range == right.idle_prepare_range
                && left.auto_index_similar == right.auto_index_similar
                && left.cover_auto_crop == right.cover_auto_crop
        })
}

// ---------------------------------------------------------------------------
// tags
// ---------------------------------------------------------------------------

fn write_tags(tx: &rusqlite::Transaction<'_>, tags: &[TagDef]) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM tags", [])?;
    let mut stmt = tx.prepare(
        "INSERT OR IGNORE INTO tags (id, name, tag_key, show_shortcut, sort_index)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (idx, tag) in tags.iter().enumerate() {
        let name = crate::tags_db::normalize_tag_display_name(&tag.name);
        let tag_key = if tag.tag_key.trim().is_empty() {
            crate::tags_db::normalize_tag_key(&name)
        } else {
            crate::tags_db::normalize_tag_key(&tag.tag_key)
        };
        if name.is_empty() || tag_key.is_empty() {
            continue;
        }
        stmt.execute(params![
            tag.id.as_bytes().as_slice(),
            name,
            tag_key,
            tag.show_shortcut as i64,
            idx as i64,
        ])?;
    }
    Ok(())
}

fn read_tags(conn: &Connection) -> Result<Vec<TagDef>, SettingsDbError> {
    let mut stmt =
        conn.prepare("SELECT id, name, tag_key, show_shortcut FROM tags ORDER BY sort_index ASC")?;
    let rows = stmt.query_map([], |row| {
        let id_bytes: Vec<u8> = row.get(0)?;
        let name: String = row.get(1)?;
        let tag_key: Option<String> = row.get(2)?;
        let show_shortcut: i64 = row.get(3)?;
        Ok((
            id_bytes,
            name,
            tag_key.unwrap_or_default(),
            show_shortcut != 0,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id_bytes, name, tag_key, show_shortcut) = row?;
        // Codex P2 v8: 同上。silently new_v4 すると tag id が安定でなくなる。
        let id = Uuid::from_slice(&id_bytes).map_err(|e| {
            SettingsDbError::Corrupted(format!(
                "tags.id bytes invalid (len={}, name={name:?}): {e}",
                id_bytes.len()
            ))
        })?;
        let name = crate::tags_db::normalize_tag_display_name(&name);
        let tag_key = if tag_key.trim().is_empty() {
            crate::tags_db::normalize_tag_key(&name)
        } else {
            crate::tags_db::normalize_tag_key(&tag_key)
        };
        if name.is_empty() || tag_key.is_empty() {
            continue;
        }
        out.push(TagDef {
            id,
            tag_key,
            name,
            show_shortcut,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// video_resume_positions
// ---------------------------------------------------------------------------

fn write_video_resume_positions(
    tx: &rusqlite::Transaction<'_>,
    map: &std::collections::HashMap<String, crate::settings::VideoResumePosition>,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM video_resume_positions", [])?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut stmt = tx.prepare(
        "INSERT INTO video_resume_positions (path_normalized, position_secs, updated_at, media_time)
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (path, position) in map.iter() {
        let secs = position.stored_secs();
        // f64 が非有限値 (NaN / Inf) で入ってきた場合は弾く (SQLite の REAL は IEEE 754
        // を許容するが、後段で round/clamp する箇所で問題化するため)。
        if !secs.is_finite() {
            continue;
        }
        let media_time = matches!(position, crate::settings::VideoResumePosition::Media(_));
        stmt.execute(params![path, secs, now, media_time])?;
    }
    Ok(())
}

fn read_video_resume_positions(
    conn: &Connection,
) -> Result<std::collections::HashMap<String, crate::settings::VideoResumePosition>, SettingsDbError>
{
    let mut stmt = conn
        .prepare("SELECT path_normalized, position_secs, media_time FROM video_resume_positions")?;
    let rows = stmt.query_map([], |row| {
        let path: String = row.get(0)?;
        let secs: f64 = row.get(1)?;
        let media_time: bool = row.get(2)?;
        Ok((path, secs, media_time))
    })?;
    let mut out = std::collections::HashMap::new();
    for row in rows {
        let (path, secs, media_time) = row?;
        if secs.is_finite() {
            let position = if media_time {
                crate::settings::VideoResumePosition::Media(secs)
            } else {
                crate::settings::VideoResumePosition::LegacyRaw(secs)
            };
            out.insert(path, position);
        }
    }
    Ok(out)
}

fn write_video_watched_to_end(
    tx: &rusqlite::Transaction<'_>,
    paths: &std::collections::HashSet<String>,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM video_watched_to_end", [])?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut stmt = tx.prepare(
        "INSERT INTO video_watched_to_end (path_normalized, updated_at) VALUES (?1, ?2)",
    )?;
    for path in paths {
        stmt.execute(params![path, now])?;
    }
    Ok(())
}

fn read_video_watched_to_end(
    conn: &Connection,
) -> Result<std::collections::HashSet<String>, SettingsDbError> {
    let mut stmt = conn.prepare("SELECT path_normalized FROM video_watched_to_end")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
}

fn write_video_audio_track_choices(
    tx: &rusqlite::Transaction<'_>,
    map: &std::collections::HashMap<String, crate::video::SavedAudioTrackChoice>,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM video_audio_track_choices", [])?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut stmt = tx.prepare(
        "INSERT INTO video_audio_track_choices
         (path_normalized, stream_index, codec, language, channels, title, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for (path, choice) in map {
        stmt.execute(params![
            path,
            choice.stream_index as i64,
            choice.codec,
            choice.language,
            choice.channels.map(i64::from),
            choice.title,
            now,
        ])?;
    }
    Ok(())
}

fn read_video_audio_track_choices(
    conn: &Connection,
) -> Result<std::collections::HashMap<String, crate::video::SavedAudioTrackChoice>, SettingsDbError>
{
    let mut stmt = conn.prepare(
        "SELECT path_normalized, stream_index, codec, language, channels, title
         FROM video_audio_track_choices",
    )?;
    let rows = stmt.query_map([], |row| {
        let index: i64 = row.get(1)?;
        let channels: Option<i64> = row.get(4)?;
        Ok((
            row.get::<_, String>(0)?,
            crate::video::SavedAudioTrackChoice {
                stream_index: usize::try_from(index)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(1, index))?,
                codec: row.get(2)?,
                language: row.get(3)?,
                channels: channels
                    .map(|value| {
                        u32::try_from(value)
                            .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(4, value))
                    })
                    .transpose()?,
                title: row.get(5)?,
            },
        ))
    })?;
    rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
}

// ---------------------------------------------------------------------------
// vst3_plugins
// ---------------------------------------------------------------------------

fn write_vst3_plugins(
    tx: &rusqlite::Transaction<'_>,
    plugins: &[Vst3PluginEntry],
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM vst3_plugins", [])?;
    let mut stmt = tx.prepare(
        "INSERT INTO vst3_plugins
            (plugin_path, chain_index, plugin_name,
             bypass, user_hidden,
             gui_pos_x, gui_pos_y, gui_size_w, gui_size_h, state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for (idx, p) in plugins.iter().enumerate() {
        let plugin_name: Option<String> = None; // 現状 Vst3PluginEntry に name 無し
        let (gpx, gpy) = p
            .gui_pos
            .map(|(x, y)| (Some(x as i64), Some(y as i64)))
            .unwrap_or((None, None));
        let (gsw, gsh) = p
            .gui_size
            .map(|(w, h)| (Some(w as i64), Some(h as i64)))
            .unwrap_or((None, None));
        stmt.execute(params![
            p.path,
            idx as i64,
            plugin_name,
            p.bypass as i64,
            p.user_hidden as i64,
            gpx,
            gpy,
            gsw,
            gsh,
            p.state,
        ])?;
    }
    Ok(())
}

fn read_vst3_plugins(conn: &Connection) -> Result<Vec<Vst3PluginEntry>, SettingsDbError> {
    let mut stmt = conn.prepare(
        "SELECT plugin_path, bypass, user_hidden,
                gui_pos_x, gui_pos_y, gui_size_w, gui_size_h, state
         FROM vst3_plugins
         ORDER BY chain_index ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        let path: String = row.get(0)?;
        let bypass: i64 = row.get(1)?;
        let user_hidden: i64 = row.get(2)?;
        let gpx: Option<i64> = row.get(3)?;
        let gpy: Option<i64> = row.get(4)?;
        let gsw: Option<i64> = row.get(5)?;
        let gsh: Option<i64> = row.get(6)?;
        let state: Option<String> = row.get(7)?;
        Ok((path, bypass, user_hidden, gpx, gpy, gsw, gsh, state))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (path, bypass, user_hidden, gpx, gpy, gsw, gsh, state) = row?;
        let gui_pos = match (gpx, gpy) {
            (Some(x), Some(y)) => Some((x as i32, y as i32)),
            _ => None,
        };
        let gui_size = match (gsw, gsh) {
            (Some(w), Some(h)) if w >= 0 && h >= 0 => Some((w as u32, h as u32)),
            _ => None,
        };
        out.push(Vst3PluginEntry {
            path,
            bypass: bypass != 0,
            state: state.map(std::sync::Arc::from),
            user_hidden: user_hidden != 0,
            gui_pos,
            gui_size,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// vst3_chain_slots
// ---------------------------------------------------------------------------

fn write_vst3_chain_slots(
    tx: &rusqlite::Transaction<'_>,
    slots: &Vst3ChainPresetSlots,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM vst3_chain_slots", [])?;
    let mut stmt = tx.prepare(
        "INSERT INTO vst3_chain_slots
            (slot_index, name, gui_visible, video_compact, plugins_json)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (idx, slot_opt) in slots.slots.iter().enumerate() {
        if let Some(slot) = slot_opt {
            let plugins_json = match serde_json::to_string(&slot.plugins) {
                Ok(s) => s,
                // ここに到達するなら serde 側の bug。空配列にフォールバック。
                Err(_) => "[]".to_string(),
            };
            stmt.execute(params![
                idx as i64,
                slot.name,
                slot.gui_visible as i64,
                slot.video_compact as i64,
                plugins_json,
            ])?;
        }
    }
    Ok(())
}

fn read_vst3_chain_slots(conn: &Connection) -> Result<Vst3ChainPresetSlots, SettingsDbError> {
    let mut stmt = conn.prepare(
        "SELECT slot_index, name, gui_visible, video_compact, plugins_json
         FROM vst3_chain_slots
         ORDER BY slot_index ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        let idx: i64 = row.get(0)?;
        let name: String = row.get(1)?;
        let gui_visible: i64 = row.get(2)?;
        let video_compact: i64 = row.get(3)?;
        let plugins_json: String = row.get(4)?;
        Ok((idx, name, gui_visible, video_compact, plugins_json))
    })?;
    let mut out = Vst3ChainPresetSlots::default();
    let max_slot = out.slots.len();
    for row in rows {
        let (idx, name, gui_visible, video_compact, plugins_json) = row?;
        // Codex P2 v9 (2026-05-14): out-of-range slot_index は silently skip せず Corrupted。
        // skip すると次の save_full DELETE+INSERT で当該 preset 行が永久に消えるため、
        // plugins_json の壊れ方と同じく上層の bak / JSON fallback に倒す。
        if idx < 0 || (idx as usize) >= max_slot {
            return Err(SettingsDbError::Corrupted(format!(
                "vst3_chain_slots.slot_index out of range: {idx} (max {})",
                max_slot - 1
            )));
        }
        // Codex P2 v8 (2026-05-13): plugins_json が壊れていれば slot 全体を捨てるのではなく
        // Corrupted を返して上層の bak / JSON fallback に倒す (= silently empty slot に
        // ならないようにする)。
        let plugins: Vec<Vst3PluginEntry> = serde_json::from_str(&plugins_json).map_err(|e| {
            SettingsDbError::Corrupted(format!("vst3_chain_slots[{idx}].plugins_json invalid: {e}"))
        })?;
        out.slots[idx as usize] = Some(Vst3ChainPresetSlot {
            name,
            plugins,
            gui_visible: gui_visible != 0,
            video_compact: video_compact != 0,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// recent / custom open-with apps
// ---------------------------------------------------------------------------

fn read_recent_apps(conn: &Connection) -> Result<Vec<RecentApp>, SettingsDbError> {
    let mut stmt = conn.prepare(
        "SELECT exe_path, display_name, launch_kind
         FROM recent_open_with_apps
         ORDER BY sort_index ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        let exe_path: String = row.get(0)?;
        let display_name: String = row.get(1)?;
        let launch_kind: Option<String> = row.get(2)?;
        Ok((exe_path, display_name, launch_kind))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (stored_value, display_name, launch_kind) = row?;
        let launch = match launch_kind {
            Some(kind) => external_tool_launch_from_storage(&kind, Some(stored_value))?,
            None => {
                classify_legacy_recent_launch(&stored_value, Path::new(&stored_value).is_file())
            }
        };
        out.push(RecentApp {
            display_name,
            launch,
        });
    }
    Ok(out)
}

fn read_legacy_open_with_apps(
    conn: &Connection,
) -> Result<Vec<LegacyOpenWithApp>, SettingsDbError> {
    let mut stmt = conn.prepare(
        "SELECT exe_path, display_name
         FROM custom_open_with_apps
         ORDER BY sort_index ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(LegacyOpenWithApp {
            exe_path: row.get(0)?,
            display_name: row.get(1)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// external tools
// ---------------------------------------------------------------------------

fn payload_policy_text(value: PayloadPolicy) -> &'static str {
    match value {
        PayloadPolicy::TempEdited => "TempEdited",
        PayloadPolicy::TempOriginal => "TempOriginal",
        PayloadPolicy::OriginalFile => "OriginalFile",
    }
}

fn video_policy_text(value: VideoPolicy) -> &'static str {
    match value {
        VideoPolicy::File => "File",
        VideoPolicy::CurrentFrame => "CurrentFrame",
    }
}

fn spread_policy_text(value: SpreadPolicy) -> &'static str {
    match value {
        SpreadPolicy::Merged => "Merged",
        SpreadPolicy::BothPages => "BothPages",
        SpreadPolicy::MainPageOnly => "MainPageOnly",
    }
}

fn selection_policy_text(value: SelectionPolicy) -> &'static str {
    match value {
        SelectionPolicy::Single => "Single",
        SelectionPolicy::Each => "Each",
        SelectionPolicy::Batch => "Batch",
    }
}

fn external_tool_launch_storage(value: &ExternalToolLaunch) -> (&'static str, Option<String>) {
    match value {
        ExternalToolLaunch::Executable(path) => {
            ("Executable", Some(path.to_string_lossy().into_owned()))
        }
        ExternalToolLaunch::Association { handler_id } => ("Association", Some(handler_id.clone())),
        ExternalToolLaunch::OsDefault => ("OsDefault", None),
    }
}

fn external_tool_launch_from_storage(
    kind: &str,
    value: Option<String>,
) -> Result<ExternalToolLaunch, SettingsDbError> {
    match kind {
        "Executable" => value
            .map(PathBuf::from)
            .map(ExternalToolLaunch::Executable)
            .ok_or_else(|| {
                SettingsDbError::Corrupted("Executable launch is missing its path".to_string())
            }),
        "Association" => value
            .map(|handler_id| ExternalToolLaunch::Association { handler_id })
            .ok_or_else(|| {
                SettingsDbError::Corrupted(
                    "Association launch is missing its handler id".to_string(),
                )
            }),
        "OsDefault" if value.as_deref().is_none_or(str::is_empty) => {
            Ok(ExternalToolLaunch::OsDefault)
        }
        "OsDefault" => Err(SettingsDbError::Corrupted(
            "OsDefault launch unexpectedly has a value".to_string(),
        )),
        other => Err(SettingsDbError::Incompatible(format!(
            "unknown external tool launch kind: {other}"
        ))),
    }
}

fn write_external_tools(
    tx: &rusqlite::Transaction<'_>,
    tools: &[ExternalTool],
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM external_tools", [])?;
    let mut stmt = tx.prepare(
        "INSERT INTO external_tools (
            id, name, launch_kind, launch_value, arguments, working_directory,
            show_console, payload, video, spread, selection, confirmation_threshold,
            max_targets, pdf_render_long_edge, keep_temp, sort_index
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?;
    // パスは既存の recent/custom テーブルと同じく TEXT (UTF-8) で持つ。Windows の
    // ファイルダイアログが返すパスは有効な UTF-16 なので、ここで lossy になるのは
    // 手で不正な値を入れた場合だけ。その場合も spawn 時に「起動できません」として
    // 表面化するので、保存全体を失敗させるより局所化する方を採る。
    for (sort_index, tool) in tools.iter().enumerate() {
        let (launch_kind, launch_value) = external_tool_launch_storage(&tool.launch);
        let working_directory = tool
            .working_directory
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        stmt.execute(params![
            i64::from(tool.id.0),
            tool.name,
            launch_kind,
            launch_value,
            tool.arguments,
            working_directory,
            i64::from(tool.show_console),
            payload_policy_text(tool.payload),
            video_policy_text(tool.video),
            spread_policy_text(tool.spread),
            selection_policy_text(tool.selection),
            i64::from(tool.confirmation_threshold),
            i64::from(tool.max_targets),
            i64::from(tool.pdf_render_long_edge),
            i64::from(tool.keep_temp),
            sort_index as i64,
        ])?;
    }
    Ok(())
}

struct ExternalToolRow {
    id: i64,
    name: String,
    launch_kind: String,
    launch_value: Option<String>,
    arguments: String,
    working_directory: Option<String>,
    show_console: i64,
    payload: String,
    video: String,
    spread: String,
    selection: String,
    confirmation_threshold: i64,
    max_targets: i64,
    pdf_render_long_edge: i64,
    keep_temp: i64,
}

fn parse_external_tool_enum<T>(text: String) -> Result<T, SettingsDbError>
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value(Value::String(text)).map_err(classify_settings_deserialization_error)
}

fn read_external_tools(conn: &Connection) -> Result<Vec<ExternalTool>, SettingsDbError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, launch_kind, launch_value, arguments, working_directory,
                show_console, payload, video, spread, selection, confirmation_threshold,
                max_targets, pdf_render_long_edge, keep_temp
         FROM external_tools
         ORDER BY sort_index ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(ExternalToolRow {
            id: row.get(0)?,
            name: row.get(1)?,
            launch_kind: row.get(2)?,
            launch_value: row.get(3)?,
            arguments: row.get(4)?,
            working_directory: row.get(5)?,
            show_console: row.get(6)?,
            payload: row.get(7)?,
            video: row.get(8)?,
            spread: row.get(9)?,
            selection: row.get(10)?,
            confirmation_threshold: row.get(11)?,
            max_targets: row.get(12)?,
            pdf_render_long_edge: row.get(13)?,
            keep_temp: row.get(14)?,
        })
    })?;
    let mut tools = Vec::new();
    for row in rows {
        let row = row?;
        let id = u32::try_from(row.id).map_err(|_| {
            SettingsDbError::Corrupted(format!("external_tools.id out of range: {}", row.id))
        })?;
        let pdf_render_long_edge = u32::try_from(row.pdf_render_long_edge).map_err(|_| {
            SettingsDbError::Corrupted(format!(
                "external_tools.pdf_render_long_edge out of range: {}",
                row.pdf_render_long_edge
            ))
        })?;
        let pdf_render_long_edge = if pdf_render_long_edge == 0 {
            DEFAULT_PDF_RENDER_LONG_EDGE
        } else {
            pdf_render_long_edge
        };
        let confirmation_threshold = u32::try_from(row.confirmation_threshold).map_err(|_| {
            SettingsDbError::Corrupted(format!(
                "external_tools.confirmation_threshold out of range: {}",
                row.confirmation_threshold
            ))
        })?;
        let max_targets = u32::try_from(row.max_targets).map_err(|_| {
            SettingsDbError::Corrupted(format!(
                "external_tools.max_targets out of range: {}",
                row.max_targets
            ))
        })?;
        tools.push(ExternalTool {
            id: ExternalToolId(id),
            name: row.name,
            launch: external_tool_launch_from_storage(&row.launch_kind, row.launch_value)?,
            arguments: row.arguments,
            working_directory: row.working_directory.map(PathBuf::from),
            show_console: row.show_console != 0,
            payload: parse_external_tool_enum(row.payload)?,
            video: parse_external_tool_enum(row.video)?,
            spread: parse_external_tool_enum(row.spread)?,
            selection: parse_external_tool_enum(row.selection)?,
            confirmation_threshold,
            max_targets,
            pdf_render_long_edge,
            keep_temp: row.keep_temp != 0,
        });
    }
    Ok(tools)
}

fn external_tools_from_legacy_apps(apps: &[LegacyOpenWithApp]) -> Vec<ExternalTool> {
    apps.iter()
        .enumerate()
        .map(|(index, app)| ExternalTool {
            id: ExternalToolId((index as u32) + 1),
            name: app.display_name.clone(),
            launch: ExternalToolLaunch::Executable(PathBuf::from(&app.exe_path)),
            ..ExternalTool::defaults_for_viewing()
        })
        .collect()
}

/// Migrate released `custom_open_with_apps` rows exactly once.
///
/// The marker and inserted rows share one transaction. If a marker is lost while
/// external tools remain, only the marker is restored so registrations are never duplicated.
fn migrate_external_tools_from_custom_open_with(
    conn: &Connection,
) -> Result<bool, SettingsDbError> {
    let tx = conn.unchecked_transaction()?;
    let already_migrated = tx
        .query_row(
            "SELECT 1 FROM schema_meta WHERE key = ?1",
            params![EXTERNAL_TOOLS_MIGRATION_META_KEY],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if already_migrated {
        tx.commit()?;
        return Ok(false);
    }

    let external_tool_count: i64 =
        tx.query_row("SELECT COUNT(*) FROM external_tools", [], |row| row.get(0))?;
    let migrated = if external_tool_count == 0 {
        let legacy_apps = read_legacy_open_with_apps(&tx)?;
        let tools = external_tools_from_legacy_apps(&legacy_apps);
        write_external_tools(&tx, &tools)?;
        !tools.is_empty()
    } else {
        // Validate before publishing the marker. An unknown future enum must leave the
        // database unchanged and surface as Incompatible, just like settings_kv values.
        let _ = read_external_tools(&tx)?;
        false
    };
    tx.execute(
        "INSERT OR IGNORE INTO schema_meta(key, value) VALUES (?1, '1')",
        params![EXTERNAL_TOOLS_MIGRATION_META_KEY],
    )?;
    tx.commit()?;
    Ok(migrated)
}

/// Classify released `recent_open_with_apps` rows exactly once.
///
/// `launch_kind IS NULL` is the row-level source of truth for legacy data. If the marker is
/// lost after a successful migration, already classified rows are only validated and the
/// marker is restored; filesystem changes therefore cannot silently change their launch kind.
fn migrate_recent_open_with_launch(conn: &Connection) -> Result<bool, SettingsDbError> {
    let tx = conn.unchecked_transaction()?;
    let already_migrated = tx
        .query_row(
            "SELECT 1 FROM schema_meta WHERE key = ?1",
            params![RECENT_OPEN_WITH_LAUNCH_MIGRATION_META_KEY],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if already_migrated {
        tx.commit()?;
        return Ok(false);
    }

    let mut stmt = tx.prepare(
        "SELECT exe_path
         FROM recent_open_with_apps
         WHERE launch_kind IS NULL
         ORDER BY sort_index ASC",
    )?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut legacy_values = Vec::new();
    for row in rows {
        legacy_values.push(row?);
    }
    drop(stmt);

    for stored_value in &legacy_values {
        let launch = classify_legacy_recent_launch(stored_value, Path::new(stored_value).is_file());
        let (launch_kind, _) = external_tool_launch_storage(&launch);
        tx.execute(
            "UPDATE recent_open_with_apps
             SET launch_kind = ?1
             WHERE exe_path = ?2 AND launch_kind IS NULL",
            params![launch_kind, stored_value],
        )?;
    }

    // Unknown future launch kinds must leave the marker absent and surface as Incompatible.
    let _ = read_recent_apps(&tx)?;
    tx.execute(
        "INSERT OR IGNORE INTO schema_meta(key, value) VALUES (?1, '1')",
        params![RECENT_OPEN_WITH_LAUNCH_MIGRATION_META_KEY],
    )?;
    tx.commit()?;
    Ok(!legacy_values.is_empty())
}

// ---------------------------------------------------------------------------
// load 側: 全テーブル → Settings
// ---------------------------------------------------------------------------

fn build_settings_from_db(conn: &Connection) -> Result<Settings, SettingsDbError> {
    let mut map = read_settings_kv(conn)?;
    let endpoints = read_singleton_endpoint_settings(conn)?;
    map.insert(
        "singleton_spread_first_enabled".into(),
        Value::Bool(endpoints.first),
    );
    map.insert(
        "singleton_spread_last_enabled".into(),
        Value::Bool(endpoints.last),
    );

    // 複合テーブルを読み、JSON Value にして Map に挿入する。
    let favorites = read_favorites(conn)?;
    let tags = read_tags(conn)?;
    let video_resume_positions = read_video_resume_positions(conn)?;
    let video_watched_to_end = read_video_watched_to_end(conn)?;
    let video_audio_track_choices = read_video_audio_track_choices(conn)?;
    let vst3_plugins = read_vst3_plugins(conn)?;
    let vst3_chain_slots = read_vst3_chain_slots(conn)?;
    let custom_apps = read_legacy_open_with_apps(conn)?;
    let external_tools = read_external_tools(conn)?;

    map.insert("favorites".into(), serde_json::to_value(favorites)?);
    map.insert("tags".into(), serde_json::to_value(tags)?);
    map.insert(
        "video_resume_positions".into(),
        serde_json::to_value(video_resume_positions)?,
    );
    map.insert(
        "video_watched_to_end".into(),
        serde_json::to_value(video_watched_to_end)?,
    );
    map.insert(
        "video_audio_track_choices".into(),
        serde_json::to_value(video_audio_track_choices)?,
    );
    map.insert("vst3_plugins".into(), serde_json::to_value(vst3_plugins)?);
    map.insert(
        "vst3_chain_slots".into(),
        serde_json::to_value(vst3_chain_slots)?,
    );
    map.insert(
        "custom_open_with_apps".into(),
        serde_json::to_value(custom_apps)?,
    );
    map.insert(
        "external_tools".into(),
        serde_json::to_value(external_tools)?,
    );

    // 型不一致は通常 Corrupted だが、unknown variant / unknown field は「新しい版で追加された
    // 設定を古い版が読んだ」可能性が高い。これを Corrupted にすると、正常な main と
    // bak1..bak10 を順に quarantine して設定を失う。未知値だけは Incompatible に分離し、
    // 上層で DB family を無変更のまま save 抑止へ倒す。
    //
    // 意図的な安全側トレードオフ: SQLite の構造が正常なまま enum 文字列だけが壊れた場合も
    // `unknown variant` になるため、自動 bak 復旧ではなく Incompatible + 手動復元へ倒れる。
    // 値破損を自動判別して正常な将来版設定と区別できない以上、バックアップ連鎖を quarantine
    // するより原本温存を優先する。`unknown field` は現在の Settings が未知 field を無視するため
    // 通常は到達せず、将来 `deny_unknown_fields` を導入した場合の防御として残す。
    let mut settings: Settings = serde_json::from_value(Value::Object(map))
        .map_err(classify_settings_deserialization_error)?;
    settings.fullscreen_progress_style = settings.fullscreen_progress_style.normalized();
    Ok(settings)
}

fn read_remote_listing_settings(
    conn: &Connection,
) -> Result<Vec<(String, String)>, SettingsDbError> {
    let mut stmt = conn.prepare_cached(REMOTE_LISTING_SETTINGS_SQL)?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let rows = rows.collect::<Result<Vec<_>, _>>()?;
    let mut values = serde_json::Map::new();
    for (key, raw) in rows {
        values.insert(
            key,
            serde_json::from_str(&raw).map_err(classify_settings_deserialization_error)?,
        );
    }
    crate::same_name_folder_book::canonicalize(&mut values)
        .map_err(SettingsDbError::Incompatible)?;
    Ok(values
        .into_iter()
        .map(|(key, value)| (key, value.to_string()))
        .collect())
}

fn apply_remote_listing_setting(
    settings: &mut RemoteListingSettings,
    key: &str,
    raw: &str,
) -> Result<(), SettingsDbError> {
    macro_rules! assign {
        ($field:ident) => {
            settings.$field =
                serde_json::from_str(raw).map_err(classify_settings_deserialization_error)?
        };
    }
    match key {
        "file_type_visibility" => assign!(file_type_visibility),
        "sort_order" => assign!(sort_order),
        "listing_shuffle_seed" => assign!(listing_shuffle_seed),
        "rating_sort_unrated_position" => assign!(rating_sort_unrated_position),
        "show_hidden_files" => assign!(show_hidden_files),
        "grid_display_order" => assign!(grid_display_order),
        "archive_file_handling" => assign!(archive_file_handling),
        "epub_file_handling" => assign!(epub_file_handling),
        "archive_convert_without_dialog" => assign!(archive_convert_without_dialog),
        "same_name_folder_book" => assign!(same_name_folder_book),
        "skip_archive_if_zip_exists" => assign!(skip_archive_if_zip_exists),
        "skip_epub_if_pdf_exists" => assign!(skip_epub_if_pdf_exists),
        "skip_image_if_video_exists" => assign!(skip_image_if_video_exists),
        "video_thumb_use_sidecar_image" => assign!(video_thumb_use_sidecar_image),
        "audio_thumbnail_indicator" => assign!(audio_thumbnail_indicator),
        "skip_duplicate_images" => assign!(skip_duplicate_images),
        "image_ext_priority" => assign!(image_ext_priority),
        "book_root" => assign!(book_root),
        "folder_thumb_sort" => assign!(folder_thumb_sort),
        "folder_thumb_depth" => assign!(folder_thumb_depth),
        "folder_thumb_layout" => assign!(folder_thumb_layout),
        "book_open_resume" => assign!(book_open_resume),
        "auto_fullscreen_zip_pdf" => assign!(auto_fullscreen_zip_pdf),
        "auto_fullscreen_image_folders" => assign!(auto_fullscreen_image_folders),
        "detached_viewer_open_images_in_window" => {
            assign!(detached_viewer_open_images_in_window)
        }
        "thumb_aspect" => assign!(thumb_aspect),
        "thumb_aspect_auto" => assign!(thumb_aspect_auto),
        _ => debug_assert!(false, "unexpected remote listing setting: {key}"),
    }
    Ok(())
}

fn agent_permission_from_settings(settings: &Settings) -> PermissionSnapshot {
    PermissionSnapshot {
        level: settings.agent_level,
        thumbnails: settings.agent_show_thumbnails,
        gps: settings.agent_show_gps,
        sidecars: settings.agent_show_sidecars,
        ai_captions: settings.agent_show_ai_captions,
        auto_tags: settings.agent_show_auto_tags,
        transcripts: settings.agent_show_transcripts,
        current_view: settings.agent_show_current_view,
        settings: settings.agent_allow_settings,
    }
}

fn write_agent_permission_kv(
    tx: &rusqlite::Transaction<'_>,
    snapshot: PermissionSnapshot,
) -> Result<(), SettingsDbError> {
    for (key, value) in [
        ("agent_level", serde_json::to_string(&snapshot.level)?),
        (
            "agent_show_thumbnails",
            serde_json::to_string(&snapshot.thumbnails)?,
        ),
        ("agent_show_gps", serde_json::to_string(&snapshot.gps)?),
        (
            "agent_show_sidecars",
            serde_json::to_string(&snapshot.sidecars)?,
        ),
        (
            "agent_show_ai_captions",
            serde_json::to_string(&snapshot.ai_captions)?,
        ),
        (
            "agent_show_auto_tags",
            serde_json::to_string(&snapshot.auto_tags)?,
        ),
        (
            "agent_show_transcripts",
            serde_json::to_string(&snapshot.transcripts)?,
        ),
        (
            "agent_show_current_view",
            serde_json::to_string(&snapshot.current_view)?,
        ),
        (
            "agent_allow_settings",
            serde_json::to_string(&snapshot.settings)?,
        ),
    ] {
        tx.execute(
            "INSERT INTO settings_kv(key, value) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
    }
    Ok(())
}

fn read_agent_permission(conn: &Connection) -> Result<PermissionSnapshot, SettingsDbError> {
    Ok(PermissionSnapshot {
        level: read_settings_kv_typed(conn, "agent_level", AgentLevel::default)?,
        thumbnails: read_settings_kv_typed(conn, "agent_show_thumbnails", || false)?,
        gps: read_settings_kv_typed(conn, "agent_show_gps", || false)?,
        sidecars: read_settings_kv_typed(conn, "agent_show_sidecars", || false)?,
        ai_captions: read_settings_kv_typed(conn, "agent_show_ai_captions", || false)?,
        auto_tags: read_settings_kv_typed(conn, "agent_show_auto_tags", || false)?,
        transcripts: read_settings_kv_typed(conn, "agent_show_transcripts", || false)?,
        current_view: read_settings_kv_typed(conn, "agent_show_current_view", || false)?,
        settings: read_settings_kv_typed(conn, "agent_allow_settings", || false)?,
    })
}

fn read_settings_kv_typed<T>(
    conn: &Connection,
    key: &str,
    default: impl FnOnce() -> T,
) -> Result<T, SettingsDbError>
where
    T: serde::de::DeserializeOwned,
{
    let raw = match conn.query_row(
        "SELECT value FROM settings_kv WHERE key = ?1",
        [key],
        |row| row.get::<_, String>(0),
    ) {
        Ok(raw) => raw,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(default()),
        Err(error) => return Err(error.into()),
    };
    serde_json::from_str(&raw).map_err(classify_settings_deserialization_error)
}

fn classify_settings_deserialization_error(error: serde_json::Error) -> SettingsDbError {
    let message = error.to_string();
    if message.contains("unknown variant") || message.contains("unknown field") {
        SettingsDbError::Incompatible(format!(
            "settings_kv contains a value unknown to this build: {message}"
        ))
    } else {
        SettingsDbError::Corrupted(format!(
            "settings_kv shape mismatch in from_value: {message}"
        ))
    }
}

// ---------------------------------------------------------------------------
// VST3 dirty 検出 (直近保存した中身との比較)
// ---------------------------------------------------------------------------

/// state chunk が変わっていないか。
///
/// 同じ `Arc` を指していれば中身も同じ (`Vst3PluginEntry::state` は差し替えでしか
/// 変わらない)。別の `Arc` になっていたときだけ内容比較へ落とす — 再確保だけで
/// 中身が同じケースを「変更あり」と扱うと数十 MB の DELETE+INSERT が走るので、
/// 稀な 1 回の memcmp のほうが安い。
fn vst3_state_unchanged(a: &Option<Arc<str>>, b: &Option<Arc<str>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => Arc::ptr_eq(x, y) || x == y,
        _ => false,
    }
}

fn vst3_entry_unchanged(a: &Vst3PluginEntry, b: &Vst3PluginEntry) -> bool {
    a.path == b.path
        && a.bypass == b.bypass
        && a.user_hidden == b.user_hidden
        && a.gui_pos == b.gui_pos
        && a.gui_size == b.gui_size
        && vst3_state_unchanged(&a.state, &b.state)
}

fn vst3_chain_unchanged(a: &[Vst3PluginEntry], b: &[Vst3PluginEntry]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| vst3_entry_unchanged(x, y))
}

fn vst3_slots_unchanged(a: &Vst3ChainPresetSlots, b: &Vst3ChainPresetSlots) -> bool {
    a.slots.len() == b.slots.len()
        && a.slots
            .iter()
            .zip(b.slots.iter())
            .all(|(x, y)| match (x, y) {
                (None, None) => true,
                (Some(x), Some(y)) => {
                    x.name == y.name
                        && x.gui_visible == y.gui_visible
                        && x.video_compact == y.video_compact
                        && vst3_chain_unchanged(&x.plugins, &y.plugins)
                }
                _ => false,
            })
}

// ---------------------------------------------------------------------------
// Phase 2: quarantine / JSON migration / boot decision tree (spec §5)
// ---------------------------------------------------------------------------

/// quarantine 名のユニーク化 counter (Codex P2 v8b-4 2026-05-14)。
/// 同一秒内に複数回 quarantine を呼ぶケース (= bak から復旧 → 再失敗 → quarantine)
/// で `.corrupted-<ts>` が衝突するのを防ぐ。
static QUARANTINE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `<data_dir>/settings.db{,-wal,-shm}` を 3 セットで `.corrupted-<ts>-<seq>` にリネームする。
///
/// spec §6.2 に従い、Corrupted 検出時に main DB だけでなく WAL / SHM も一緒に退避する。
/// これで新しい DB を作り直したときに古い WAL の recovery で誤った内容が混入するのを防ぐ。
/// T06 (v0.9.0): `create_new` 中 / `save_full` の最初のコミット前に失敗した場合に、
/// `Connection::open_with_flags` (SQLITE_OPEN_CREATE) や apply_pragmas が作った
/// `settings.db` + `-wal` + `-shm` を **bootstrap_complete マーカー無し** の状態で
/// 残さずに掃除する。
///
/// これをしないと次回起動で `settings_db_family_exists` が true を返し、
/// `boot_recover_from_bak` が orphan を quarantine するために 1 ブート分余計に
/// `.corrupted-<ts>` を生成する。さらに JSON migration 経路では legacy JSON が
/// 無傷でも family が「true」になるため、quarantine 経由でしか migration を
/// 再試行できなくなる (旧データは保存されるが UX が悪化)。
///
/// **Defense-in-depth** (Codex P1 round 3 反映): 削除前に必ず DB をプローブして
/// `bootstrap_complete` マーカーが「**確実に欠落**」している場合のみ削除する。
/// pre-check が family を見落とした (transient) せいで実 DB に対して `create_new` が
/// 呼ばれ、`open_with_mode` が apply_pragmas / integrity_check 段階で transient エラーを
/// 返したケースで、誤って実 DB を消す事故を防ぐ。マーカーの読み取り自体が失敗した
/// (権限・破損等) 場合も「断定不能 → 触らない」に倒す。次回起動の `ensure_existing_db_initialized`
/// が改めて Corrupted 判定して quarantine 経路に倒すので、データロスにはならない。
///
/// `Path::exists()` は permission denied で false を返すため不採用。`remove_file` を
/// 直接呼び、NotFound は no-op、その他は警告 log のみで継続する (外部ツールが
/// 一瞬掴んでいるケースも想定して fatal にしない)。
fn cleanup_orphan_db_after_failed_bootstrap(data_dir: &Path) {
    match probe_bootstrap_marker(data_dir) {
        BootstrapMarkerProbe::ConfirmedAbsent => {
            // safe to delete
        }
        BootstrapMarkerProbe::Present => {
            log_diag(&crate::safe_format!(
                "settings_db: skipping orphan cleanup: bootstrap_complete marker present \
                 (pre-check likely missed a real DB; preserving it for next boot)"
            ));
            return;
        }
        BootstrapMarkerProbe::Unknown => {
            log_diag(&crate::safe_format!(
                "settings_db: skipping orphan cleanup: bootstrap marker readback failed; \
                 preserving files for next boot to classify (quarantine if truly Corrupted)"
            ));
            return;
        }
    }
    // Codex P2 round 3: 削除順序を sidecar (-wal / -shm) → main にする。理由:
    // main を先に消して sidecar の削除が AV / ロックで失敗すると、次回起動で
    // 「main 無し + sidecar 残り」状態になり、`settings_db_family_presence` が
    // sidecar を検出して `Present` を返す → `SettingsDb::open` は main 不在で
    // CannotOpen → Transient 扱い → `FailedFallbackDefault` で **save 抑止が永久化**。
    // sidecar 先削除なら、sidecar 失敗で main を残す判断ができる:
    // - sidecar 全部成功 → main 削除 → clean state
    // - sidecar 1 つでも失敗 → main を残す → 次回起動の classifier が marker 欠落で
    //   Corrupted 判定 → quarantine 経路に正常に倒せる
    let mut sidecar_failure = false;
    for name in ["settings.db-wal", "settings.db-shm"] {
        let p = data_dir.join(name);
        match std::fs::remove_file(&p) {
            Ok(_) => log_diag(&crate::safe_format!(
                "settings_db: removed orphan {} after failed bootstrap",
                p.display()
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                sidecar_failure = true;
                log_diag(&crate::safe_format!(
                    "settings_db: failed to remove orphan sidecar {}: {e} \
                     (keeping main file too so next boot can classify and quarantine)",
                    p.display()
                ));
            }
        }
    }
    if sidecar_failure {
        return;
    }
    let main = settings_db_path(data_dir);
    match std::fs::remove_file(&main) {
        Ok(_) => log_diag(&crate::safe_format!(
            "settings_db: removed orphan {} after failed bootstrap",
            main.display()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log_diag(&crate::safe_format!(
            "settings_db: failed to remove orphan {}: {e} (next boot may quarantine it)",
            main.display()
        )),
    }
}

/// `<data_dir>/settings.db` の `schema_meta` テーブルから `bootstrap_complete` 行が
/// **確実に欠落** しているかを READ_ONLY オープンで判定する (T06 v0.9.0)。
///
/// 戻り値:
/// - `Present`: marker 行が見つかった (= 実 bootstrap 済み DB、絶対に消さない)
/// - `ConfirmedAbsent`: 開けて schema_meta 検索した結果 row が無かった (= orphan)
/// - `Unknown`: ファイルが無い / 開けない / SQL が走らなかった等、断定不能
///   (= 触らない方が安全。次回起動が classifier で正しく扱う)
fn probe_bootstrap_marker(data_dir: &Path) -> BootstrapMarkerProbe {
    use rusqlite::OpenFlags;
    let path = settings_db_path(data_dir);
    // ファイルが無いなら cleanup は no-op になるので Unknown でも実害なし。
    let conn = match Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    ) {
        Ok(c) => c,
        Err(_) => return BootstrapMarkerProbe::Unknown,
    };
    match conn.query_row(
        "SELECT 1 FROM schema_meta WHERE key = 'bootstrap_complete'",
        [],
        |_| Ok(true),
    ) {
        Ok(true) => BootstrapMarkerProbe::Present,
        Ok(false) => BootstrapMarkerProbe::Unknown, // 到達しないが念のため
        Err(rusqlite::Error::QueryReturnedNoRows) => BootstrapMarkerProbe::ConfirmedAbsent,
        Err(_) => BootstrapMarkerProbe::Unknown,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BootstrapMarkerProbe {
    Present,
    ConfirmedAbsent,
    Unknown,
}

/// ファイルが無いものは無視する (= NotFound はエラーにしない)。
///
/// 同一秒内の複数回呼び出し (= bak から復旧 → 再失敗 → 再 quarantine) で `.corrupted-<ts>`
/// が衝突して rename が失敗するのを防ぐため、unix epoch 秒 + プロセス内 atomic counter で
/// suffix を一意化する (Codex P2 v8b-4 2026-05-14)。
///
/// **削除順序** (T06 Codex P2 round 4 反映): sidecar (-wal / -shm) → main の順で
/// 退避する。main を先に動かして sidecar の rename が AV / ロックで失敗すると、
/// 次回起動で「main 無し + sidecar 残り」状態 → family_exists が Present、しかし
/// `SettingsDb::open` は main 不在で CannotOpen を返し save 抑止が永久化する。
/// sidecar 先退避で 1 つでも失敗すれば main を残し、次回起動の classifier が
/// 改めて Corrupted 判定して quarantine を retry できる。
///
/// `Path::exists()` は permission denied で false を返すため使わない (= NotFound と
/// 真の不在を区別できないので、rename の戻り値で NotFound を直接判定する)。
///
/// 戻り値 (T06 Codex P2 round 5 反映): `QuarantineResult { moved, complete }`。
/// `complete == false` は sidecar 退避が失敗して **main をあえて残したまま** 中断した
/// 状態を意味する。caller (`boot_recover_from_bak`) はこれを受けて bak 復旧に進まず
/// 即座に save 抑止に倒す必要がある (= stale sidecar が新しい main と組み合わさる
/// 事故を防ぐ)。
pub fn quarantine_db_files(data_dir: &Path) -> QuarantineResult {
    use std::sync::atomic::Ordering;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let seq = QUARANTINE_COUNTER.fetch_add(1, Ordering::Relaxed);
    quarantine_with_suffix(data_dir, &format!("{ts}-{seq}"))
}

/// `quarantine_db_files` の suffix 注入可能版。テストから決定的に dst パスを予測する
/// 用途 + production は `{ts}-{seq}` を渡す。pub ではなく crate-private。
pub(crate) fn quarantine_with_suffix(data_dir: &Path, suffix: &str) -> QuarantineResult {
    // T06 Codex P2 round 6 反映: **all-or-nothing rollback** で partial-move 状態を
    // ディスクに残さない。`-wal` だけ動いて `-shm` / main が動かなかった状態を残すと、
    // 次回起動で SQLite が main を開いて WAL 不在のため checkpoint 済み内容 (= stale)
    // を silently load する事故が起きる。本関数は失敗時に successful rename を逆順で
    // 復元してから `complete=false` を返す。
    let mut moved_pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    // 順序: sidecar → main。失敗したら moved_pairs を逆順で undo。
    for name in ["settings.db-wal", "settings.db-shm", "settings.db"] {
        let src = data_dir.join(name);
        let dst = data_dir.join(format!("{name}.corrupted-{suffix}"));
        match std::fs::rename(&src, &dst) {
            Ok(_) => {
                log_diag(&crate::safe_format!(
                    "settings_db: quarantined {} -> {}",
                    src.display(),
                    dst.display()
                ));
                moved_pairs.push((src, dst));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // 元から無い: no-op、moved_pairs に積まない (undo の対象でもない)
            }
            Err(e) => {
                log_diag(&crate::safe_format!(
                    "settings_db: quarantine rename failed at {}: {e}; rolling back \
                     {} successful rename(s) to restore original family state",
                    src.display(),
                    moved_pairs.len()
                ));
                // 逆順で undo: dst → src へ rename し直す (best-effort)
                for (orig_src, orig_dst) in moved_pairs.iter().rev() {
                    match std::fs::rename(orig_dst, orig_src) {
                        Ok(_) => log_diag(&crate::safe_format!(
                            "settings_db: quarantine rollback restored {}",
                            orig_src.display()
                        )),
                        Err(rollback_err) => log_diag(&crate::safe_format!(
                            "settings_db: PERSISTENT-DISK-INCONSISTENCY: quarantine rollback FAILED \
                             {} -> {}: {rollback_err}. Family is now in partial-move state. \
                             Save will be suppressed; next boot will retry. If the problem \
                             persists, the user must manually move .corrupted-* files back.",
                            orig_dst.display(),
                            orig_src.display()
                        )),
                    }
                }
                return QuarantineResult {
                    moved: 0,
                    complete: false,
                };
            }
        }
    }
    // 隔離も消える仕組みが無く、起きるたびに settings.db 1 個ぶんが積み上がっていた
    // (§1.0c、実機で 22 セット 775MB)。**今回の隔離が完了してから**古い世代を落とす。
    // 3 ファイルで 1 セットなので、セット単位で消す。
    crate::db_backup::prune_backup_groups(
        data_dir,
        crate::db_backup::RETAINED_UNROTATED_BACKUPS,
        &|msg| log_diag(&crate::safe_format!("settings_db: {msg}")),
        &|name| crate::db_backup::quarantine_group_of("settings.db", name),
    );
    QuarantineResult {
        moved: moved_pairs.len(),
        complete: true,
    }
}

/// T06 Codex P2 round 5: `quarantine_db_files` の戻り値。`complete == false` は
/// sidecar または main の rename が失敗して family が不整合のまま残った状態を示す。
/// caller (boot_recover_from_bak) は **bak 復旧経路に進んではならない** (stale sidecar が
/// 新しい main と混在して corruption を引き起こす危険を避ける)。
#[derive(Debug, Clone, Copy)]
pub struct QuarantineResult {
    pub moved: usize,
    pub complete: bool,
}

/// `<data_dir>` 配下の旧 `settings.json{,.bak1..bak10}` を `.migrated-<ts>` にリネームする。
/// `data_dir` 引数を**唯一の真**として使う (= グローバル `data_dir::get()` には依存しない、
/// Codex P2 v8b-2 2026-05-14)。これで data_dir override と引数が乖離しても DB と JSON が
/// 別 dir に分裂しない。
///
/// 戻り値: リネームしたファイル数。リネーム失敗は個別に log するが abort はしない
/// (= 一部成功 + 一部失敗が起きても migration 全体は通す)。
fn rename_legacy_json_files(data_dir: &Path) -> usize {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let main = data_dir.join("settings.json");
    let files = crate::settings::legacy_json_files_for_migration(&main);
    let mut moved = 0;
    for src in files {
        let mut name = match src.file_name() {
            Some(n) => n.to_owned(),
            None => continue,
        };
        name.push(format!(".migrated-{ts}"));
        let dst = src.with_file_name(name);
        match std::fs::rename(&src, &dst) {
            Ok(_) => {
                log_diag(&crate::safe_format!(
                    "settings_db: migrated json renamed {} -> {}",
                    src.display(),
                    dst.display()
                ));
                moved += 1;
            }
            Err(e) => {
                log_diag(&crate::safe_format!(
                    "settings_db: migrate rename failed {} -> {}: {e}",
                    src.display(),
                    dst.display()
                ));
            }
        }
    }
    moved
}

/// 旧 `settings.json` (+ bak1..bak10) を読み取り、`<data_dir>/settings.db` を作成して
/// 内容を保存し、旧 JSON ファイルを `.migrated-<ts>` にリネームする (spec §5 + §7)。
///
/// 戻り値:
/// - `Ok((db, settings))` — migration 成功。Phase 3 caller は `settings` を使う。
/// - `Err(SettingsDbError)` — JSON が読めない / DB create に失敗 / save に失敗。
///
/// 注意: 副作用順序は spec §7 に従い「DB 作成 → save_full → JSON リネーム」。途中で
/// crash しても旧 JSON が残っているので次回起動でやり直せる (= 二重 migration は
/// `family が見えるので migrate しない` 分岐で自然に排除される)。
pub fn migrate_from_settings_json(
    data_dir: &Path,
) -> Result<(SettingsDb, Settings), SettingsDbError> {
    startup_operation(Stage::SettingsJsonMigration, || {
        migrate_from_settings_json_inner(data_dir)
    })
}

fn migrate_from_settings_json_inner(
    data_dir: &Path,
) -> Result<(SettingsDb, Settings), SettingsDbError> {
    // Codex P2 v8b-2 (2026-05-14): data_dir 引数を **唯一の真** として使う。
    // `data_dir::get()` 経由のパスは一切経由しない。これで data_dir override と
    // 引数が乖離しても DB と JSON が別 dir に分裂しない。
    let main = data_dir.join("settings.json");
    let mut loaded = match crate::settings::read_settings_json_for_migration(&main) {
        crate::settings::MigrationReadResult::Loaded(s) => s,
        crate::settings::MigrationReadResult::MainUnreadable => {
            // Codex P1 v11 (2026-05-14): main が transient I/O 失敗で読めないだけのケースは
            // **絶対に bak から migrate しない**。Transient で上層に伝えて save 抑止に倒す。
            // 上層 (boot_settings_db_inner) はこれを FailedFallbackDefault に変換する。
            log_diag(&crate::safe_format!(
                "settings_db: migrate_from_settings_json: main settings.json transient I/O; \
                 aborting migration"
            ));
            // 専用の SettingsDbError variant を新設しない代わりに、Transient で表現する。
            // ただし rusqlite::Error は要らないので、ダミー Error を入れる。
            return Err(SettingsDbError::Transient(
                rusqlite::Error::QueryReturnedNoRows,
            ));
        }
        crate::settings::MigrationReadResult::AllFailed => {
            log_diag(&crate::safe_format!(
                "settings_db: migrate_from_settings_json: no readable JSON found"
            ));
            return Err(SettingsDbError::Corrupted(
                "no readable settings.json (or bak) for migration".to_string(),
            ));
        }
    };

    // Codex P2 v8b-1 (2026-05-14): Settings::load 経路と同じ load-time migrations を
    // 適用してから DB に書く。これをしないと:
    // - favorites の id が全部 Uuid::nil() で残り PRIMARY KEY 衝突 → save_full 失敗
    // - 旧 vst3_plugin_path/state が新 Vec に流れない
    // - 旧 video_loop=true が video_loop_mode に伝わらない
    crate::settings::apply_load_time_migrations(&mut loaded);
    if loaded.external_tools.is_empty() {
        loaded.external_tools = external_tools_from_legacy_apps(&loaded.custom_open_with_apps);
    }
    // JSON 時代から初めて SQLite へ移る利用者も既存利用者に含まれる。save_full が
    // この値と folder_thumb_sort_default_v2 marker を同じ transaction で保存する。
    loaded.folder_thumb_sort = crate::settings::SortOrder::FileName;

    // 新規 DB を bootstrap。family が見える環境では `create_new` が AlreadyBootstrapped を
    // 返すので、Phase 2 caller が migrate_from_settings_json を呼ぶ前に
    // `settings_db_family_exists()` で false を確認している前提。
    let db = SettingsDb::create_new(data_dir)?;
    // T06 (v0.9.0): save_full が失敗すると bootstrap_complete 未書き込みの orphan が残り、
    // 次回起動で family=true → quarantine 経由でしか migration を再試行できなくなる。
    // ここで db を先に drop してから orphan を削除する (Windows でファイルロック回避)。
    if let Err(e) = db.save_full(&loaded) {
        drop(db);
        cleanup_orphan_db_after_failed_bootstrap(data_dir);
        return Err(e);
    }
    db.record_migrated_from_json()?;
    // JSON を rename する前に WAL を main DB へ checkpoint して self-contained にする。
    // synchronous=NORMAL+WAL では commit はアプリ crash には耐えるが、checkpoint で main DB が
    // fsync されるまで OS/電源断には非保証。これを怠ると commit 後・WAL 永続化前の電源断で
    // settings.db が「Present だが空 (bootstrap_complete 喪失)」になり、boot tree が Present 分岐を
    // short-circuit して移行を再試行できず設定喪失に至る窓がある (v1.0.0 データ整合性レビュー DI-6)。
    // checkpoint に失敗した場合は legacy JSON を rename せず fallback として残す。
    let moved = match db.checkpoint_truncate() {
        Ok(()) => rename_legacy_json_files(data_dir),
        Err(e) => {
            log_diag(&crate::safe_format!(
                "settings_db: migrate checkpoint failed ({e:?}); keeping legacy JSON as fallback"
            ));
            0
        }
    };
    log_diag(&crate::safe_format!(
        "settings_db: migrate_from_settings_json: bootstrap complete, {moved} legacy file(s) renamed"
    ));
    Ok((db, loaded))
}

/// spec §5 の起動時決定木の入口。Phase 3 で `Settings::load` から呼ぶ想定。
///
/// 戻り値の `BootOutcome` を見て:
/// - `settings` を in-memory state として使う
/// - `db.is_some()` ならその DB が今セッションの永続化先。`save_full` で write する。
/// - `db.is_none()` (= `suppress_save == true`) なら本セッションは save 抑止する
///   (現行 `MAIN_UNREADABLE_THIS_SESSION` 相当)。
///
/// 副作用: 成功時に `GLOBAL_DB` を初期化する (= 後続の `with_db` がブロックせず動く)。
/// 失敗時は `GLOBAL_DB` をクリアする (= save 抑止状態)。
///
/// **並列 boot の直列化** (Codex P2 v13b 2026-05-14): spec §8 で並列 `Settings::load()`
/// は Phase 4 で撲滅予定だが、それまでの間 `BOOT_LOCK` で boot 全体を直列化する。
/// 2 番目以降の caller は GLOBAL_DB がすでに populate されていれば fast-path で
/// `LoadedExistingDb` を返し、bootstrap を二重に実行しない。これで「先に走った boot が
/// migration / clean install を完了する前に後発の boot が AlreadyBootstrapped を見て
/// FailedFallbackDefault に倒れ、SAVE_SUPPRESSED でセッション全体を poison」する race を
/// 防ぐ。
pub fn boot_settings_db(data_dir: &Path) -> BootOutcome {
    let stage = startup_span(Stage::Settings);
    let result = boot_settings_db_observed(data_dir);
    let stage = stage.detail(crate::safe_format!("source={}", result.source.log_kind()));
    stage.finish(if result.db.is_some() {
        Outcome::Ok
    } else {
        Outcome::Error
    });
    result
}

fn boot_settings_db_observed(data_dir: &Path) -> BootOutcome {
    let _boot_guard = BOOT_LOCK.lock().unwrap_or_else(|p| p.into_inner());

    // Fast-path: 同じ data_dir で既に boot 済みなら、その handle で再 load する。
    let preexisting: Option<Arc<SettingsDb>> = {
        let guard = GLOBAL_DB.lock().unwrap_or_else(|p| p.into_inner());
        guard.as_ref().and_then(|(d, arc)| {
            if d == data_dir {
                Some(Arc::clone(arc))
            } else {
                None
            }
        })
    };
    if let Some(arc) = preexisting {
        match arc.load_into_settings() {
            Ok(settings) => {
                log_diag(&crate::safe_format!(
                    "settings_db: boot: GLOBAL_DB already populated; \
                     returning LoadedExistingDb on fast path"
                ));
                // T45 (Codex P2 / 2026-05-16): slow path は `set_global_db` 経由で
                // SAVE_SUPPRESSED をクリアするが fast-path は GLOBAL_DB 更新だけで
                // クリアフラグが残る不整合 (前回 session が SaveSuppressed で抜けた
                // ケースで次回も save 抑止が継続する潜在 bug)。`set_global_db` を
                // 経由して suppress=false を確実にする。
                set_global_db(data_dir, Some(Arc::clone(&arc)));
                return BootOutcome {
                    settings,
                    db: Some(arc),
                    source: BootSource::LoadedExistingDb,
                };
            }
            Err(e) => {
                // Should be extremely rare (DB went bad between boots in the same
                // process). Fall through to the full decision tree.
                log_diag(&crate::safe_format!(
                    "settings_db: boot fast-path load_into_settings failed: {e}; \
                     falling back to full decision tree",
                    e = e.log_detail()
                ));
            }
        }
    }

    let outcome = boot_settings_db_inner(data_dir);
    // GLOBAL_DB の同期。Phase 3 で `Settings::save()` が `with_db` 経由で書く。
    set_global_db(data_dir, outcome.db.clone());
    outcome
}

/// Phase 4 までの暫定: `boot_settings_db` 全体を直列化するための lock。
/// Phase 4 で並列 caller (susie-init / folder_tree / app::default) を撲滅したら
/// 撤去予定。
static BOOT_LOCK: Mutex<()> = Mutex::new(());

pub struct BootOutcome {
    /// このセッションで使う Settings。
    pub settings: Settings,
    /// 永続化先 DB ハンドル。`None` なら本セッションは save を一切しない (= 残骸保護)。
    pub db: Option<Arc<SettingsDb>>,
    /// 起動経路 (telemetry / log 用)。
    pub source: BootSource,
}

impl std::fmt::Debug for BootOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BootOutcome")
            .field("settings", &"<Settings>")
            .field("db", &self.db.as_ref().map(|_| "<SettingsDb>"))
            .field("source", &self.source)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootSource {
    /// 既存の `settings.db` を開いて load した。
    LoadedExistingDb,
    /// 既存 main DB が壊れていたので bak1..bak10 から復旧した。
    RestoredFromDbBackup,
    /// `settings.json` から migration して新規 `settings.db` を作った。
    MigratedFromJson,
    /// `settings.json` も `settings.db` も無く、clean install として bootstrap した。
    CleanInstall,
    /// 設定 DB は正常だが、このバイナリより新しい版の設定を含む。
    /// DB family を変更せず、既定値を一時表示して本セッションの保存を抑止する。
    IncompatibleSettings,
    /// すべての復旧経路が失敗。Defaults を返し、本セッションでは save を抑止する。
    FailedFallbackDefault,
}

impl BootSource {
    pub(crate) fn log_kind(self) -> &'static str {
        match self {
            Self::LoadedExistingDb => "LoadedExistingDb",
            Self::RestoredFromDbBackup => "RestoredFromDbBackup",
            Self::MigratedFromJson => "MigratedFromJson",
            Self::CleanInstall => "CleanInstall",
            Self::IncompatibleSettings => "IncompatibleSettings",
            Self::FailedFallbackDefault => "FailedFallbackDefault",
        }
    }
}

fn boot_settings_db_inner(data_dir: &Path) -> BootOutcome {
    // T06 (v0.9.0): tri-state で family を判定する。`Ambiguous` (metadata の non-NotFound
    // エラーや read_dir 自体の失敗) は **decision tree を一切進めず** save 抑止に倒す。
    // bool で false に潰すと、AV / 権限の一時的影響で「JSON 無し」「DB 無し」と誤判定し
    // clean install 経路に倒れて defaults でユーザー設定を上書きする事故が起きる。
    //
    // `_with_retry` 版を使い、一瞬の AV / cloud sync blip では `Ambiguous` を確定させない
    // (3 回試行 + 80ms backoff)。
    let db_presence = settings_db_family_presence_with_retry(data_dir);
    if db_presence == FamilyPresence::Ambiguous {
        log_diag(&crate::safe_format!(
            "settings_db: boot: DB family presence ambiguous (metadata / read_dir transient \
             failure); suppressing save this session to avoid clobbering existing user data"
        ));
        return BootOutcome {
            settings: Settings::default(),
            db: None,
            source: BootSource::FailedFallbackDefault,
        };
    }
    if db_presence == FamilyPresence::Present {
        match SettingsDb::open(data_dir) {
            Ok(db) => match db.load_into_settings() {
                Ok(settings) => {
                    log_diag(&crate::safe_format!(
                        "settings_db: boot: loaded existing settings.db"
                    ));
                    return BootOutcome {
                        settings,
                        db: Some(Arc::new(db)),
                        source: BootSource::LoadedExistingDb,
                    };
                }
                Err(e) => {
                    // Codex P2 v10 (2026-05-14): Corrupted のときだけ bak 経路に倒す。
                    // Transient / Permission / Rusqlite (= 非破損) は quarantine しないで
                    // FailedFallbackDefault + save 抑止に倒す。誤って quarantine すると
                    // **正常な DB が `.corrupted-*` に飛ばされて永久に失われる**。
                    drop(db);
                    match e {
                        SettingsDbError::Corrupted(msg) => {
                            log_diag(&crate::safe_format!(
                                "settings_db: boot: load_into_settings reports Corrupted ({msg}); attempting bak recovery"
                            ));
                            return boot_recover_from_bak(data_dir);
                        }
                        SettingsDbError::Incompatible(message) => {
                            log_diag(&crate::safe_format!(
                                "settings_db: boot: settings are incompatible with this build ({message}); \
                                 leaving DB family untouched and suppressing save"
                            ));
                            return BootOutcome {
                                settings: Settings::default(),
                                db: None,
                                source: BootSource::IncompatibleSettings,
                            };
                        }
                        other => {
                            log_diag(&crate::safe_format!(
                                "settings_db: boot: load_into_settings non-corruption failure ({other}); \
                                 suppressing save this session (DB left untouched)"
                            ));
                            return BootOutcome {
                                settings: Settings::default(),
                                db: None,
                                source: BootSource::FailedFallbackDefault,
                            };
                        }
                    }
                }
            },
            Err(SettingsDbError::Corrupted(msg)) => {
                log_diag(&crate::safe_format!(
                    "settings_db: boot: main DB corrupted ({msg}); attempting bak recovery"
                ));
                return boot_recover_from_bak(data_dir);
            }
            Err(SettingsDbError::Transient(e)) => {
                log_diag(&crate::safe_format!(
                    "settings_db: boot: main DB transient I/O failure after retries ({e}); \
                     suppressing save this session"
                ));
                return BootOutcome {
                    settings: Settings::default(),
                    db: None,
                    source: BootSource::FailedFallbackDefault,
                };
            }
            Err(SettingsDbError::Permission(e)) => {
                log_diag(&crate::safe_format!(
                    "settings_db: boot: permission error opening main DB ({e}); \
                     suppressing save this session"
                ));
                return BootOutcome {
                    settings: Settings::default(),
                    db: None,
                    source: BootSource::FailedFallbackDefault,
                };
            }
            Err(SettingsDbError::Incompatible(message)) => {
                log_diag(&crate::safe_format!(
                    "settings_db: boot: settings were saved by a newer build ({message}); \
                     leaving DB family untouched and suppressing save"
                ));
                return BootOutcome {
                    settings: Settings::default(),
                    db: None,
                    source: BootSource::IncompatibleSettings,
                };
            }
            Err(other) => {
                log_diag(&crate::safe_format!(
                    "settings_db: boot: unexpected open error: {}",
                    other.log_detail()
                ));
                return BootOutcome {
                    settings: Settings::default(),
                    db: None,
                    source: BootSource::FailedFallbackDefault,
                };
            }
        }
    }

    // 2. DB family は ConfirmedAbsent。legacy `settings.json` を tri-state + retry で判定。
    //    T06 (v0.9.0): `Ambiguous` は「JSON 無し」と扱わない (= 旧データを破棄しない)。
    //    AV / cloud sync の transient で metadata エラーが返るケースを clean install に
    //    倒すと、ユーザーの実設定が defaults で永久消失する。
    let json_presence = crate::settings::legacy_json_family_presence_with_retry(data_dir);
    if json_presence == FamilyPresence::Ambiguous {
        log_diag(&crate::safe_format!(
            "settings_db: boot: legacy settings.json family presence ambiguous; \
             suppressing save this session to avoid clobbering"
        ));
        return BootOutcome {
            settings: Settings::default(),
            db: None,
            source: BootSource::FailedFallbackDefault,
        };
    }
    if json_presence == FamilyPresence::Present {
        match migrate_from_settings_json(data_dir) {
            Ok((db, settings)) => {
                log_diag(&crate::safe_format!(
                    "settings_db: boot: migrated from settings.json"
                ));
                return BootOutcome {
                    settings,
                    db: Some(Arc::new(db)),
                    source: BootSource::MigratedFromJson,
                };
            }
            Err(e) => {
                // Codex P1 v11 (2026-05-14): migration が Transient で abort したケースも
                // ここに来る。両方とも FailedFallbackDefault に倒すが、log message で
                // 区別できるようにする (Transient: main が次回読める可能性が高い)。
                log_diag(&crate::safe_format!(
                    "settings_db: boot: JSON migration failed: {e}",
                    e = e.log_detail()
                ));
                return BootOutcome {
                    settings: Settings::default(),
                    db: None,
                    source: BootSource::FailedFallbackDefault,
                };
            }
        }
    }

    // 3. 何もない: clean install
    match SettingsDb::create_new(data_dir) {
        Ok(db) => {
            let settings = Settings::default();
            if let Err(e) = db.save_full(&settings) {
                log_diag(&crate::safe_format!(
                    "settings_db: boot: clean install save_full failed: {e}; suppressing save",
                    e = e.log_detail()
                ));
                // T06 (v0.9.0): save_full 失敗の orphan を掃除する。残すと次回起動で
                // family=true に見えて quarantine 経由になり .corrupted-<ts> を生む。
                drop(db);
                cleanup_orphan_db_after_failed_bootstrap(data_dir);
                return BootOutcome {
                    settings,
                    db: None,
                    source: BootSource::FailedFallbackDefault,
                };
            }
            log_diag(&crate::safe_format!("settings_db: boot: clean install"));
            BootOutcome {
                settings,
                db: Some(Arc::new(db)),
                source: BootSource::CleanInstall,
            }
        }
        Err(e) => {
            log_diag(&crate::safe_format!(
                "settings_db: boot: clean install failed: {e}",
                e = e.log_detail()
            ));
            BootOutcome {
                settings: Settings::default(),
                db: None,
                source: BootSource::FailedFallbackDefault,
            }
        }
    }
}

/// 壊れた main DB の家族を quarantine し、bak1..bak10 を新しい順に試行して復旧する。
fn boot_recover_from_bak(data_dir: &Path) -> BootOutcome {
    let stage = startup_span(Stage::SettingsRecovery);
    let result = boot_recover_from_bak_inner(data_dir);
    stage.finish(if result.db.is_some() {
        Outcome::Ok
    } else {
        Outcome::Error
    });
    result
}

fn boot_recover_from_bak_inner(data_dir: &Path) -> BootOutcome {
    let result = quarantine_db_files(data_dir);
    // T06 Codex P2 round 5: quarantine が不完全 (sidecar 退避失敗で main を残した、
    // または main 退避失敗) のまま bak 復旧に進むと、新しい main (bak1 を copy したもの)
    // が残った stale -wal / -shm を読みに行って corruption を起こす危険がある。
    // 安全側に倒して bak 復旧を skip し、save 抑止のまま次回起動の retry に委ねる。
    if !result.complete {
        log_diag(&crate::safe_format!(
            "settings_db: boot: quarantine incomplete ({moved} moved); \
             skipping bak restore to avoid mixing stale sidecars with restored main; \
             suppressing save this session",
            moved = result.moved
        ));
        return BootOutcome {
            settings: Settings::default(),
            db: None,
            source: BootSource::FailedFallbackDefault,
        };
    }
    log_diag(&crate::safe_format!(
        "settings_db: boot: quarantined {moved} file(s); now scanning bak1..bak10",
        moved = result.moved
    ));
    for n in 1..=10 {
        let bak_name = format!("settings.db.bak{n}");
        let bak_path = data_dir.join(&bak_name);
        if !bak_path.exists() {
            continue;
        }
        // bak を main 位置に copy して open する (= rename だと bak が消えるが、再起動時に
        // 同じ bak をまた使いたい場合があるので copy で残す)。
        let main_path = settings_db_path(data_dir);
        if let Err(e) = std::fs::copy(&bak_path, &main_path) {
            log_diag(&crate::safe_format!(
                "settings_db: boot: failed to copy settings.db.bak{n} -> settings.db: {e}"
            ));
            continue;
        }
        log_diag(&crate::safe_format!(
            "settings_db: boot: restored from settings.db.bak{n}; opening"
        ));
        match SettingsDb::open(data_dir) {
            Ok(db) => match db.load_into_settings() {
                Ok(settings) => {
                    return BootOutcome {
                        settings,
                        db: Some(Arc::new(db)),
                        source: BootSource::RestoredFromDbBackup,
                    };
                }
                Err(e) => {
                    // Codex P2 v10 (2026-05-14): Corrupted のときだけ quarantine + 次の bak。
                    // Transient / Permission は I/O 状況が悪いだけで bak 自体は無事の可能性が
                    // 高いので bak chain を勝手に消費せず即座に save 抑止に倒す。
                    drop(db);
                    match e {
                        SettingsDbError::Corrupted(msg) => {
                            log_diag(&crate::safe_format!(
                                "settings_db: boot: restored settings.db.bak{n} loads as Corrupted ({msg}); \
                                 quarantining and trying next bak"
                            ));
                            let r = quarantine_db_files(data_dir);
                            if !r.complete {
                                // T06 Codex P2 round 5: quarantine incomplete でも次の bak に
                                // 進むと、新 bak1 の copy が古い -wal / -shm と組み合わさる。
                                // 安全側で abort。
                                log_diag(&crate::safe_format!(
                                    "settings_db: boot: quarantine incomplete during bak retry; \
                                     aborting bak chain"
                                ));
                                return BootOutcome {
                                    settings: Settings::default(),
                                    db: None,
                                    source: BootSource::FailedFallbackDefault,
                                };
                            }
                            continue;
                        }
                        SettingsDbError::Incompatible(message) => {
                            log_diag(&crate::safe_format!(
                                "settings_db: boot: restored settings.db.bak{n} is incompatible ({message}); \
                                 aborting bak chain to preserve remaining backups"
                            ));
                            return BootOutcome {
                                settings: Settings::default(),
                                db: None,
                                source: BootSource::IncompatibleSettings,
                            };
                        }
                        other => {
                            log_diag(&crate::safe_format!(
                                "settings_db: boot: restored settings.db.bak{n} loaded with non-corruption error ({other}); \
                                 aborting bak chain to preserve remaining backups"
                            ));
                            return BootOutcome {
                                settings: Settings::default(),
                                db: None,
                                source: BootSource::FailedFallbackDefault,
                            };
                        }
                    }
                }
            },
            Err(e) => {
                // Codex P2 v10 (2026-05-14): 同上。Corrupted のみ quarantine、その他は abort。
                match e {
                    SettingsDbError::Corrupted(msg) => {
                        log_diag(&crate::safe_format!(
                            "settings_db: boot: restored settings.db.bak{n} open Corrupted ({msg}); \
                             quarantining and trying next bak"
                        ));
                        let r = quarantine_db_files(data_dir);
                        if !r.complete {
                            log_diag(&crate::safe_format!(
                                "settings_db: boot: quarantine incomplete during bak retry; \
                                 aborting bak chain"
                            ));
                            return BootOutcome {
                                settings: Settings::default(),
                                db: None,
                                source: BootSource::FailedFallbackDefault,
                            };
                        }
                        continue;
                    }
                    SettingsDbError::Incompatible(message) => {
                        log_diag(&crate::safe_format!(
                            "settings_db: boot: restored settings.db.bak{n} is incompatible ({message}); \
                             aborting bak chain to preserve remaining backups"
                        ));
                        return BootOutcome {
                            settings: Settings::default(),
                            db: None,
                            source: BootSource::IncompatibleSettings,
                        };
                    }
                    other => {
                        log_diag(&crate::safe_format!(
                            "settings_db: boot: restored settings.db.bak{n} open failed with non-corruption error ({other}); \
                             aborting bak chain to preserve remaining backups"
                        ));
                        return BootOutcome {
                            settings: Settings::default(),
                            db: None,
                            source: BootSource::FailedFallbackDefault,
                        };
                    }
                }
            }
        }
    }
    log_diag(&crate::safe_format!(
        "settings_db: boot: bak recovery exhausted; suppressing save this session"
    ));
    BootOutcome {
        settings: Settings::default(),
        db: None,
        source: BootSource::FailedFallbackDefault,
    }
}

// ---------------------------------------------------------------------------
// lazy global (with_db / with_db_result)
// ---------------------------------------------------------------------------

static GLOBAL_DB: Mutex<Option<(PathBuf, Arc<SettingsDb>)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsFamilyAccessPhase {
    Active,
    Quiescing(u64),
    Quiesced(u64),
}

#[derive(Debug)]
struct SettingsFamilyAccessState {
    phase: SettingsFamilyAccessPhase,
    active_outer_leases: usize,
    next_generation: u64,
}

impl Default for SettingsFamilyAccessState {
    fn default() -> Self {
        Self {
            phase: SettingsFamilyAccessPhase::Active,
            active_outer_leases: 0,
            next_generation: 1,
        }
    }
}

static SETTINGS_FAMILY_ACCESS: OnceLock<(Mutex<SettingsFamilyAccessState>, Condvar)> =
    OnceLock::new();

fn settings_family_access() -> &'static (Mutex<SettingsFamilyAccessState>, Condvar) {
    SETTINGS_FAMILY_ACCESS.get_or_init(|| {
        (
            Mutex::new(SettingsFamilyAccessState::default()),
            Condvar::new(),
        )
    })
}

thread_local! {
    /// Nested `with_db` calls belong to the already admitted outer operation. Counting them as
    /// separate process leases would deadlock the outer closure when quiescing starts midway.
    static SETTINGS_FAMILY_READ_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// RAII admission for one logical settings-family read/write operation.
///
/// The outermost lease contributes to the process-wide active count. Nested calls on the same
/// thread only increment the thread-local depth and remain admitted even if quiescing begins after
/// the outer call started.
pub(crate) struct SettingsFamilyReadLease {
    /// TLS depth must be released on the acquiring thread.
    _not_send: PhantomData<std::rc::Rc<()>>,
}

/// Identity of the admitted settings family, including same-path restore/reset.
/// Capture is metadata-only; acquire the actual read lease on the worker thread.
#[derive(Clone, Copy)]
pub(crate) struct SettingsFamilyEpoch(u64);

impl SettingsFamilyEpoch {
    pub(crate) fn capture() -> Result<Self, SettingsDbError> {
        let state = settings_family_access()
            .0
            .lock()
            .map_err(|_| SettingsDbError::Poisoned)?;
        if state.phase != SettingsFamilyAccessPhase::Active {
            return Err(SettingsDbError::SettingsFamilyQuiescing);
        }
        Ok(Self(state.next_generation))
    }

    pub(crate) fn is_current(self) -> bool {
        settings_family_access().0.lock().is_ok_and(|state| {
            state.phase == SettingsFamilyAccessPhase::Active && state.next_generation == self.0
        })
    }
}

impl Drop for SettingsFamilyReadLease {
    fn drop(&mut self) {
        let became_zero = SETTINGS_FAMILY_READ_DEPTH.with(|depth| {
            let current = depth.get();
            debug_assert!(current > 0, "settings-family lease depth underflow");
            let next = current.saturating_sub(1);
            depth.set(next);
            next == 0
        });
        if !became_zero {
            return;
        }
        let (state, changed) = settings_family_access();
        let mut state = state.lock().unwrap_or_else(|poison| poison.into_inner());
        debug_assert!(state.active_outer_leases > 0);
        state.active_outer_leases = state.active_outer_leases.saturating_sub(1);
        if state.active_outer_leases == 0 {
            changed.notify_all();
        }
    }
}

/// Admit one settings-family access without waiting. Remote's persistent favorites reader and the
/// AI registry's final Ready-publication fence call this directly; ordinary DB callers are covered
/// by `with_db` below.
pub(crate) fn acquire_settings_family_read_lease()
-> Result<SettingsFamilyReadLease, SettingsDbError> {
    let nested = SETTINGS_FAMILY_READ_DEPTH.with(|depth| {
        let current = depth.get();
        if current == 0 {
            false
        } else {
            depth.set(current.saturating_add(1));
            true
        }
    });
    if nested {
        return Ok(SettingsFamilyReadLease {
            _not_send: PhantomData,
        });
    }

    let (state, _) = settings_family_access();
    let mut state = state.lock().map_err(|_| SettingsDbError::Poisoned)?;
    if state.phase != SettingsFamilyAccessPhase::Active {
        return Err(SettingsDbError::SettingsFamilyQuiescing);
    }
    state.active_outer_leases = state.active_outer_leases.saturating_add(1);
    drop(state);
    SETTINGS_FAMILY_READ_DEPTH.with(|depth| depth.set(1));
    Ok(SettingsFamilyReadLease {
        _not_send: PhantomData,
    })
}

/// Exclusive proof that every admitted settings-family access completed before a restore/reset.
/// It is deliberately non-Clone and is validated by generation at each destructive boundary.
pub(crate) struct SettingsFamilyMutationPermit {
    generation: u64,
}

impl SettingsFamilyMutationPermit {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn validate(&self) -> Result<(), SettingsDbError> {
        let (state, _) = settings_family_access();
        let state = state.lock().map_err(|_| SettingsDbError::Poisoned)?;
        if state.phase == SettingsFamilyAccessPhase::Quiesced(self.generation)
            && state.active_outer_leases == 0
        {
            Ok(())
        } else {
            Err(SettingsDbError::SettingsFamilyQuiescing)
        }
    }

    /// Reopen ordinary settings access after a family-unchanged/recoverable result.
    pub(crate) fn resume_local(self) -> Result<(), SettingsDbError> {
        let (state, changed) = settings_family_access();
        let mut state = state.lock().map_err(|_| SettingsDbError::Poisoned)?;
        if state.phase != SettingsFamilyAccessPhase::Quiesced(self.generation)
            || state.active_outer_leases != 0
        {
            return Err(SettingsDbError::SettingsFamilyQuiescing);
        }
        state.phase = SettingsFamilyAccessPhase::Active;
        changed.notify_all();
        Ok(())
    }
}

/// Block only the calling worker until all process-wide settings-family leases drain. The UI must
/// never invoke this directly.
pub(crate) fn quiesce_settings_family() -> Result<SettingsFamilyMutationPermit, SettingsDbError> {
    if SETTINGS_FAMILY_READ_DEPTH.with(|depth| depth.get() != 0) {
        return Err(SettingsDbError::SettingsFamilyQuiescing);
    }
    let (state, changed) = settings_family_access();
    let mut state = state.lock().map_err(|_| SettingsDbError::Poisoned)?;
    if state.phase != SettingsFamilyAccessPhase::Active {
        return Err(SettingsDbError::SettingsFamilyQuiescing);
    }
    let generation = state.next_generation;
    state.next_generation = state.next_generation.wrapping_add(1).max(1);
    state.phase = SettingsFamilyAccessPhase::Quiescing(generation);
    changed.notify_all();
    while state.active_outer_leases != 0 {
        state = changed
            .wait(state)
            .unwrap_or_else(|poison| poison.into_inner());
        if state.phase != SettingsFamilyAccessPhase::Quiescing(generation) {
            return Err(SettingsDbError::SettingsFamilyQuiescing);
        }
    }
    state.phase = SettingsFamilyAccessPhase::Quiesced(generation);
    Ok(SettingsFamilyMutationPermit { generation })
}

/// 本セッションの save を完全に抑止するフラグ (Codex P2 v8b-3 2026-05-14)。
///
/// `boot_settings_db` が `BootOutcome.db == None` を返すとき (= 全復旧経路が失敗)
/// にセットする。`with_db` はこのフラグが立っているとき `Transient` の代わりに
/// `Suppressed` を返し、lazy re-open を試みない。これで Phase 3 で
/// `Settings::save()` が誤って `with_db` 経由で defaults を書き戻す事故を防ぐ。
///
/// Phase 3 で `Settings::save()` 直接側にも対称的なフラグを設ける予定 (=
/// 旧 `MAIN_UNREADABLE_THIS_SESSION` のセマンティクス継承)。
static SAVE_SUPPRESSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 本セッションの save 抑止を強制する / 解除する。
pub fn set_save_suppressed(suppressed: bool) {
    SAVE_SUPPRESSED.store(suppressed, std::sync::atomic::Ordering::Relaxed);
}

pub fn save_suppressed() -> bool {
    SAVE_SUPPRESSED.load(std::sync::atomic::Ordering::Relaxed)
}

/// `boot_settings_db` から GLOBAL_DB をセット / クリアする。
///
/// `db == Some(arc)` → 次の `with_db` で arc を返す。save 抑止フラグもクリア。
/// `db == None` → save 抑止フラグを立てる (= `with_db` は `Suppressed` を返す)。
pub(crate) fn set_global_db(data_dir: &Path, db: Option<Arc<SettingsDb>>) {
    let suppress = db.is_none();
    // T44 (Codex P2 / 2026-05-16): poison を握り潰さず recover する。`with_db` は
    // poison を `SettingsDbError::Poisoned` で扱うが、ここで諦めて何もしない設計だと
    // (a) GLOBAL_DB が古い db のまま残ってしまう (b) SAVE_SUPPRESSED が更新されず、
    // save 経路と boot 経路の挙動が乖離する。`unwrap_or_else(|p| p.into_inner())` で
    // poison から復旧して必ず GLOBAL_DB を書き換える (= 整合性を優先)。
    let mut guard = GLOBAL_DB.lock().unwrap_or_else(|p| p.into_inner());
    *guard = db.map(|arc| (data_dir.to_path_buf(), arc));
    drop(guard);
    set_save_suppressed(suppress);
}

/// Publish a new live AI integration permission snapshot into the active global
/// `SettingsDb` without blocking on SQLite I/O or triggering a lazy DB boot.
pub(crate) fn publish_live_agent_permission(snapshot: PermissionSnapshot) {
    let db_arc: Option<Arc<SettingsDb>> = {
        let guard = GLOBAL_DB.lock().unwrap_or_else(|p| p.into_inner());
        let current_dir = crate::data_dir::get();
        match guard.as_ref() {
            Some((dir, arc)) if dir == &current_dir => Some(Arc::clone(arc)),
            _ => None,
        }
    };
    if let Some(db) = db_arc {
        db.publish_live_agent_permission(snapshot);
    }
}

/// グローバル `SettingsDb` ハンドルを使って closure を実行する。
///
/// **Phase 2 以降**: `boot_settings_db` が予め global を populate しているので、
/// `with_db` は populate された Arc を取り出すだけ。`GLOBAL_DB` が **None** の
/// ケース (= 旧 Phase 1 互換、または test setup が `reset_global_for_test` で
/// クリアした直後) では boot decision tree を経由して lazy に populate する。
///
/// **save 抑止状態** (Codex P2 v8b-3 2026-05-14): `SAVE_SUPPRESSED` が立っている間は
/// `SettingsDbError::SaveSuppressed` を返し、lazy re-open を試みない。これで
/// `boot_settings_db` が FailedFallbackDefault を返した後、Phase 3 caller が誤って
/// defaults を DB に書き戻すのを防ぐ。
///
/// **data_dir 変更検知** (2026-05-17 事故対応): `GLOBAL_DB` が `Some(old_dir, _)` を
/// 保持しているのに `data_dir::get()` が別 dir を返した場合、process 中に data_dir が
/// **入れ替わった** ことを意味する。本番では DATA_DIR が `OnceLock` で固定されており
/// 起き得ない。test override の不整合 (TEST_OVERRIDE をクリアしたのに GLOBAL_DB に旧
/// dir の handle が残った状態) で発生する。旧仕様はここで `boot_settings_db_inner` を
/// new dir に対して再実行し、結果を GLOBAL_DB に差し替えてから caller の save_full を
/// 続行していたが、これだと「test 用 in-memory state を本番 APPDATA の settings.db に
/// 書き出す」事故が起きる (2026-05-16 夜、cargo test 中に実害)。fail-fast に倒して
/// `SAVE_SUPPRESSED` を永続的に立てる。
///
/// - 内部 lock は `Arc<SettingsDb>` を clone する間だけ。closure 実行中は
///   global lock を持たない (= 並列 `with_db` がブロックしない)
pub fn with_db<R>(f: impl FnOnce(&SettingsDb) -> R) -> Result<R, SettingsDbError> {
    // Family ownership takes precedence over save suppression. Restore/reset intentionally turns
    // suppression on after quiescing; Remote callers must continue to receive the retryable Busy
    // classification throughout that mutation instead of an unrelated persistence failure.
    let _family_lease = acquire_settings_family_read_lease()?;
    if save_suppressed() {
        return Err(SettingsDbError::SaveSuppressed);
    }
    let db_arc: Arc<SettingsDb> = {
        let mut guard = GLOBAL_DB.lock().map_err(|_| SettingsDbError::Poisoned)?;
        let current_dir = crate::data_dir::get();
        // `GLOBAL_DB` の状態を 3 ケースに分類する:
        //   (a) None                       → lazy first boot (test setup 直後など)
        //   (b) Some((d, _)) where d == c  → 既に populate 済み、そのまま使う
        //   (c) Some((d, _)) where d != c  → data_dir 変更検知、fail-fast
        let mismatched_old: Option<PathBuf> = match guard.as_ref() {
            Some((d, _)) if d != &current_dir => Some(d.clone()),
            _ => None,
        };
        if let Some(old_dir) = mismatched_old {
            // (c) data_dir が process 内で入れ替わった = 異常状態。
            // 詳細は関数 doc の "data_dir 変更検知" 節参照。
            log_diag(&crate::safe_format!(
                "settings_db: with_db: data_dir changed (was={}, new={}); \
                 refusing to re-route — set_save_suppressed and return SaveSuppressed",
                old_dir.display(),
                current_dir.display(),
            ));
            drop(guard);
            set_save_suppressed(true);
            return Err(SettingsDbError::SaveSuppressed);
        }
        if guard.is_none() {
            // (a) GLOBAL_DB が空 → 初回 lazy boot。boot decision tree を経由する。
            // (本番では main の Settings::load() が事前に populate するので
            //  この経路は test 専用。)
            drop(guard);
            let outcome = boot_settings_db_inner(&current_dir);
            set_global_db(&current_dir, outcome.db.clone());
            if save_suppressed() {
                return Err(SettingsDbError::SaveSuppressed);
            }
            guard = GLOBAL_DB.lock().map_err(|_| SettingsDbError::Poisoned)?;
        }
        // (b) 既に populate 済み、または上で populate したので必ず Some。
        Arc::clone(&guard.as_ref().expect("populated above or already Some").1)
    };
    Ok(f(&db_arc))
}

/// `with_db` の variant。closure が `Result` を返すケースで nested Result を flatten する。
pub fn with_db_result<X>(
    f: impl FnOnce(&SettingsDb) -> Result<X, SettingsDbError>,
) -> Result<X, SettingsDbError> {
    with_db(f).and_then(std::convert::identity)
}

/// 稼働中の `GLOBAL_DB` (= 開いている SQLite ハンドル) で
/// `PRAGMA wal_checkpoint(TRUNCATE)` を実行し、WAL の内容を main に統合 + WAL を
/// 0 バイトに truncate する。
///
/// 2026-05-17 Codex P2 対応で追加。`settings_restore::restore_from` が bak から
/// 復元する直前に呼んで `settings.db` を self-contained にしておけば、後段の
/// atomic rename が失敗しても「main は最新で、WAL 消失による直近設定の巻き戻り」
/// が起きない。
///
/// `with_db` は通らず GLOBAL_DB から直接 Arc を取り出すので、`SAVE_SUPPRESSED` の
/// 影響を受けない。`GLOBAL_DB` が None (= まだ boot していない) なら no-op。
fn checkpoint_global_db() -> Result<(), SettingsDbError> {
    let arc: Option<Arc<SettingsDb>> = {
        let guard = GLOBAL_DB.lock().unwrap_or_else(|p| p.into_inner());
        guard.as_ref().map(|(_, a)| Arc::clone(a))
    };
    if let Some(arc) = arc {
        arc.checkpoint_truncate()?;
    }
    Ok(())
}

/// Restore/reset-only checkpoint. The exclusive permit proves that no ordinary `with_db` closure
/// or Remote favorites read can retain a concurrent settings-family handle.
pub(crate) fn checkpoint_global_db_for_mutation(
    permit: &SettingsFamilyMutationPermit,
) -> Result<(), SettingsDbError> {
    permit.validate()?;
    checkpoint_global_db()
}

/// Restore/reset-only global handle release. Boot and test setup continue to use `set_global_db`;
/// destructive family mutation must come through this generation-checked boundary.
pub(crate) fn take_global_db_for_mutation(
    data_dir: &Path,
    permit: &SettingsFamilyMutationPermit,
) -> Result<(), SettingsDbError> {
    permit.validate()?;
    set_global_db(data_dir, None);
    Ok(())
}

/// Test helper: clone the active global `SettingsDb` handle for the current
/// test `data_dir` without acquiring a settings-family lease.
#[cfg(test)]
pub(crate) fn global_db_for_test() -> Arc<SettingsDb> {
    let guard = GLOBAL_DB.lock().unwrap();
    let current_dir = crate::data_dir::get();
    match guard.as_ref() {
        Some((dir, arc)) if dir == &current_dir => Arc::clone(arc),
        _ => panic!("global SettingsDb is not initialized for current test data_dir"),
    }
}

/// テスト用: グローバル DB ハンドルをクリアする。
///
/// `data_dir::set_test_override` で dir を切り替えた直後に呼ぶと、次の
/// `with_db` で確実に再 open される (= 前回テストの handle が残らない)。
#[cfg(test)]
pub fn reset_global_for_test() {
    if let Ok(mut guard) = GLOBAL_DB.lock() {
        *guard = None;
    }
    SETTINGS_FAMILY_READ_DEPTH.with(|depth| {
        assert_eq!(
            depth.get(),
            0,
            "settings-family lease leaked on the test thread"
        );
    });
    let (state, changed) = settings_family_access();
    let mut state = state.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(
        state.active_outer_leases, 0,
        "settings-family lease leaked across test isolation"
    );
    state.phase = SettingsFamilyAccessPhase::Active;
    state.next_generation = state.next_generation.wrapping_add(1).max(1);
    changed.notify_all();
}

// ---------------------------------------------------------------------------
// テスト用 RAII guard (crate 内の他モジュールからも使える)
// ---------------------------------------------------------------------------

/// data_dir override をテンポラリ dir にセットし、global DB handle と
/// SAVE_SUPPRESSED フラグもクリアする RAII ガード。
///
/// `data_dir::TestDataDirGuard` (TEST_OVERRIDE と lock しか触らない軽量版) と
/// 違い、こちらは settings_db の global 状態もリセットするので、`SettingsDb` /
/// `with_db` を触るテスト向け。drop で全部巻き戻る。
///
/// 直列化ロックは `crate::data_dir::test_override_lock()` (= process-global) を
/// 使うので、settings.rs / app/tests.rs 等他ファイルのテストとも安全に
/// インターロックする (Codex P2 v8b-5 2026-05-14)。
///
/// 2026-05-17: `settings_restore` モジュールのテストからも使えるよう、旧 `mod tests`
/// 内のプライベート定義から `pub(crate)` 公開へ昇格。
#[cfg(test)]
pub(crate) struct DataDirOverrideGuard {
    _tempdir: tempfile::TempDir,
    path: PathBuf,
    _serial: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl DataDirOverrideGuard {
    pub(crate) fn new() -> Self {
        let serial = crate::data_dir::test_override_lock();
        let tempdir = tempfile::TempDir::new().unwrap();
        let path = tempdir.path().to_path_buf();
        crate::data_dir::set_test_override(Some(path.clone()));
        reset_global_for_test();
        set_save_suppressed(false);
        Self {
            _tempdir: tempdir,
            path,
            _serial: serial,
        }
    }
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
impl Drop for DataDirOverrideGuard {
    fn drop(&mut self) {
        crate::data_dir::set_test_override(None);
        reset_global_for_test();
        set_save_suppressed(false);
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    #[test]
    fn tools_menu_v411_settings_db_migrates_once_and_preserves_new_customization() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "UPDATE settings_kv SET value = ?1 WHERE key = 'menu_layout'",
                [crate::keymap::V411_MENU_LAYOUT_FIXTURE],
            )
            .unwrap();
        let mut loaded = db.load_into_settings().unwrap();
        let expected: crate::keymap::MenuLayoutSettings =
            serde_json::from_str(crate::keymap::V411_MENU_LAYOUT_FIXTURE).unwrap();
        assert_eq!(loaded.menu_layout, expected);
        loaded.menu_layout.top_menu_order = vec!["Tools".into(), "Help".into()];
        loaded
            .menu_layout
            .hidden_commands
            .push("ConvertToZip".into());
        loaded
            .menu_layout
            .command_order
            .push(crate::keymap::MenuCommandOrderSettings {
                parent: "Tools".into(),
                commands: vec![
                    "VideoShowUpscaleTasks".into(),
                    "ToolsShowCaptionProgress".into(),
                ],
            });
        db.save_full(&loaded).unwrap();
        drop(db);
        let reopened = SettingsDb::open(dir.path()).unwrap();
        assert_eq!(
            reopened.load_into_settings().unwrap().menu_layout,
            loaded.menu_layout
        );
    }

    #[test]
    fn agent_level_defaults_disabled_and_roundtrips_live_changes() {
        assert_eq!(Settings::default().agent_level, AgentLevel::Disabled);
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.agent_level, AgentLevel::Disabled);

        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        assert_eq!(db.load_agent_level().unwrap(), AgentLevel::Disabled);
        for (level, stored) in [
            (AgentLevel::ReadOnly, "read_only"),
            (AgentLevel::Disabled, "disabled"),
            (AgentLevel::ReadAndOpen, "read_and_open"),
            (AgentLevel::Organize, "organize"),
            (AgentLevel::ReadOnly, "read_only"),
        ] {
            let settings = Settings {
                agent_level: level,
                ..Settings::default()
            };
            db.save_full(&settings).unwrap();
            assert_eq!(db.load_agent_level().unwrap(), level);
            assert_eq!(db.load_into_settings().unwrap().agent_level, level);
            assert_eq!(
                serde_json::to_value(&settings).unwrap()["agent_level"],
                stored
            );
        }
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        assert_eq!(db.load_agent_level().unwrap(), AgentLevel::ReadOnly);
    }

    #[test]
    fn agent_permission_snapshot_roundtrips_and_revokes_each_changed_permission() {
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(!missing.agent_show_thumbnails);
        assert!(!missing.agent_show_gps);
        assert!(!missing.agent_show_ai_captions);
        assert!(!missing.agent_show_transcripts);
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        assert_eq!(
            db.load_agent_permission().unwrap().0,
            PermissionSnapshot::default()
        );
        let mut settings = Settings {
            agent_level: AgentLevel::ReadAndOpen,
            agent_show_thumbnails: true,
            agent_show_gps: true,
            agent_show_ai_captions: true,
            agent_show_transcripts: true,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        let admitted = db.load_agent_permission().unwrap();
        assert_eq!(
            admitted.0,
            PermissionSnapshot {
                auto_tags: false,
                current_view: false,
                settings: false,

                level: AgentLevel::ReadAndOpen,
                thumbnails: true,
                gps: true,
                sidecars: false,
                ai_captions: true,
                transcripts: true,
            }
        );
        db.save_full(&settings).unwrap();
        assert_eq!(db.load_agent_permission().unwrap(), admitted);
        settings.grid_cols += 1;
        db.save_full(&settings).unwrap();
        assert_eq!(db.load_agent_permission().unwrap(), admitted);

        let mut previous = admitted;
        for (level, thumbnails, gps, ai_captions, transcripts) in [
            (AgentLevel::ReadAndOpen, false, true, true, true),
            (AgentLevel::ReadAndOpen, true, true, true, true),
            (AgentLevel::ReadAndOpen, true, false, true, true),
            (AgentLevel::ReadAndOpen, true, true, true, true),
            (AgentLevel::ReadAndOpen, true, true, false, true),
            (AgentLevel::ReadAndOpen, true, true, true, true),
            (AgentLevel::ReadAndOpen, true, true, true, false),
            (AgentLevel::ReadAndOpen, true, true, true, true),
            (AgentLevel::ReadOnly, true, true, true, true),
            (AgentLevel::ReadAndOpen, true, true, true, true),
        ] {
            settings.agent_level = level;
            settings.agent_show_thumbnails = thumbnails;
            settings.agent_show_gps = gps;
            settings.agent_show_ai_captions = ai_captions;
            settings.agent_show_transcripts = transcripts;
            db.save_full(&settings).unwrap();
            let current = db.load_agent_permission().unwrap();
            assert_eq!(
                current.0,
                PermissionSnapshot {
                    auto_tags: false,
                    current_view: false,
                    settings: false,

                    level,
                    thumbnails,
                    gps,
                    sidecars: false,
                    ai_captions,
                    transcripts,
                }
            );
            assert_ne!(current.1, previous.1);
            assert_eq!(db.load_agent_level().unwrap(), level);
            previous = current;
        }
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        let reopened = db.load_agent_permission().unwrap();
        assert_eq!(reopened.0, previous.0);
        assert_ne!(reopened.1, previous.1);
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.agent_show_thumbnails);
        assert!(loaded.agent_show_gps);
        assert!(loaded.agent_show_ai_captions);
        assert!(loaded.agent_show_transcripts);
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key IN ('agent_show_thumbnails', 'agent_show_gps', 'agent_show_ai_captions', 'agent_show_transcripts')",
                [],
            )
            .unwrap();
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        let missing = db.load_agent_permission().unwrap().0;
        assert_eq!(missing.level, AgentLevel::ReadAndOpen);
        assert!(!missing.thumbnails);
        assert!(!missing.gps);
        assert!(!missing.ai_captions);
        assert!(!missing.transcripts);
        assert!(!db.load_into_settings().unwrap().agent_show_transcripts);
    }

    #[test]
    fn agent_sidecar_permission_defaults_off_roundtrips_and_advances_epoch() {
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(!missing.agent_show_sidecars);
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings {
            agent_level: AgentLevel::ReadOnly,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        let mut previous = db.load_agent_permission().unwrap();
        assert!(!previous.0.sidecars);
        for allowed in [true, false, true] {
            settings.agent_show_sidecars = allowed;
            db.save_full(&settings).unwrap();
            let current = db.load_agent_permission().unwrap();
            assert_eq!(current.0.sidecars, allowed);
            assert_ne!(current.1, previous.1);
            assert_eq!(
                db.load_into_settings().unwrap().agent_show_sidecars,
                allowed
            );
            db.save_full(&settings).unwrap();
            assert_eq!(db.load_agent_permission().unwrap(), current);
            previous = current;
        }
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        assert!(db.load_agent_permission().unwrap().0.sidecars);
        assert!(db.load_into_settings().unwrap().agent_show_sidecars);
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'agent_show_sidecars'",
                [],
            )
            .unwrap();
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        assert!(!db.load_agent_permission().unwrap().0.sidecars);
        assert!(!db.load_into_settings().unwrap().agent_show_sidecars);
    }

    #[test]
    fn failed_sidecar_permission_commit_preserves_snapshot_and_epoch() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings {
            agent_level: AgentLevel::ReadOnly,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        let admitted = db.load_agent_permission().unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute_batch(
                "CREATE TRIGGER reject_agent_sidecars BEFORE INSERT ON settings_kv
             WHEN NEW.key = 'agent_show_sidecars' BEGIN SELECT RAISE(ABORT, 'fixture failure'); END;",
            )
            .unwrap();
        settings.agent_show_sidecars = true;
        assert!(db.save_full(&settings).is_err());
        assert_eq!(db.load_agent_permission().unwrap(), admitted);
        assert!(!db.load_into_settings().unwrap().agent_show_sidecars);
    }

    #[test]
    fn agent_auto_tag_permission_defaults_off_and_advances_epoch_independently() {
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(!missing.agent_show_auto_tags);
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings {
            agent_level: AgentLevel::ReadOnly,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        let mut previous = db.load_agent_permission().unwrap();
        assert!(!previous.0.auto_tags);
        for allowed in [true, false] {
            settings.agent_show_auto_tags = allowed;
            db.save_full(&settings).unwrap();
            let current = db.load_agent_permission().unwrap();
            assert_eq!(current.0.auto_tags, allowed);
            assert_ne!(current.1, previous.1);
            assert_eq!(
                db.load_into_settings().unwrap().agent_show_auto_tags,
                allowed
            );
            db.save_full(&settings).unwrap();
            assert_eq!(db.load_agent_permission().unwrap(), current);
            previous = current;
        }
    }

    #[test]
    fn agent_guide_permissions_default_off_roundtrip_and_advance_epoch_independently() {
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert!(!missing.agent_show_current_view && !missing.agent_allow_settings);
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings {
            agent_level: AgentLevel::ReadOnly,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        let mut previous = db.load_agent_permission().unwrap();
        for (current_view, allow_settings) in
            [(true, false), (true, true), (false, true), (false, false)]
        {
            settings.agent_show_current_view = current_view;
            settings.agent_allow_settings = allow_settings;
            db.save_full(&settings).unwrap();
            let snapshot = db.load_agent_permission().unwrap();
            assert_eq!(snapshot.0.current_view, current_view);
            assert_eq!(snapshot.0.settings, allow_settings);
            assert_ne!(snapshot.1, previous.1);
            let loaded = db.load_into_settings().unwrap();
            assert_eq!(loaded.agent_show_current_view, current_view);
            assert_eq!(loaded.agent_allow_settings, allow_settings);
            db.save_full(&settings).unwrap();
            assert_eq!(db.load_agent_permission().unwrap(), snapshot);
            previous = snapshot;
        }
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        let loaded = db.load_agent_permission().unwrap();
        assert!(!loaded.0.current_view && !loaded.0.settings);
        db.inner.lock().unwrap().conn.execute("DELETE FROM settings_kv WHERE key IN ('agent_show_current_view','agent_allow_settings')", []).unwrap();
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(!loaded.agent_show_current_view && !loaded.agent_allow_settings);
        let loaded = db.load_agent_permission().unwrap().0;
        assert!(!loaded.current_view && !loaded.settings);
    }

    #[test]
    fn failed_permission_commit_preserves_snapshot_and_epoch() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings {
            agent_level: AgentLevel::ReadOnly,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        let admitted = db.load_agent_permission().unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute_batch(
                "CREATE TRIGGER reject_agent_transcripts BEFORE INSERT ON settings_kv
             WHEN NEW.key = 'agent_show_transcripts' BEGIN SELECT RAISE(ABORT, 'fixture failure'); END;",
            )
            .unwrap();
        settings.agent_show_transcripts = true;
        assert!(db.save_full(&settings).is_err());
        assert_eq!(db.load_agent_permission().unwrap(), admitted);
    }

    #[test]
    fn live_agent_permission_and_partial_save_preserve_epoch_and_unrelated_settings() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let initial = Settings {
            grid_cols: 7,
            agent_level: AgentLevel::ReadOnly,
            ..Settings::default()
        };
        db.save_full(&initial).unwrap();
        let before = db.load_agent_permission().unwrap();

        let next = PermissionSnapshot {
            level: AgentLevel::Organize,
            thumbnails: true,
            gps: true,
            sidecars: true,
            ai_captions: true,
            auto_tags: true,
            transcripts: true,
            current_view: true,
            settings: true,
        };
        let live_epoch = db.publish_live_agent_permission(next);
        assert_ne!(live_epoch, before.1);
        // Live permission takes effect in memory immediately before SQLite write.
        assert_eq!(db.load_agent_permission().unwrap(), (next, live_epoch));
        assert_eq!(
            db.load_into_settings().unwrap().agent_level,
            AgentLevel::ReadOnly
        );

        // Persisting the same snapshot settles SQLite without advancing epoch again,
        // and preserves unrelated settings.
        db.save_agent_permission(next).unwrap();
        assert_eq!(db.load_agent_permission().unwrap(), (next, live_epoch));
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.grid_cols, 7);
        assert_eq!(agent_permission_from_settings(&loaded), next);

        // Publishing a newer snapshot while an older snapshot commits must not
        // clobber the live overlay.
        let newer = PermissionSnapshot {
            level: AgentLevel::Disabled,
            ..next
        };
        let newer_epoch = db.publish_live_agent_permission(newer);
        assert_ne!(newer_epoch, live_epoch);
        db.save_agent_permission(next).unwrap();
        assert_eq!(db.load_agent_permission().unwrap(), (newer, newer_epoch));

        // Round-trip back to the DB value still preserves the newly published epoch.
        let roundtrip_epoch = db.publish_live_agent_permission(next);
        assert_ne!(roundtrip_epoch, live_epoch);
        assert_ne!(roundtrip_epoch, newer_epoch);
        db.save_agent_permission(next).unwrap();
        assert_eq!(db.load_agent_permission().unwrap(), (next, roundtrip_epoch));
    }

    #[test]
    fn load_agent_permission_completes_without_sqlite_inner_lock_after_reopen_and_saves() {
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = TempDir::new().unwrap();
        let initial = Settings {
            agent_level: AgentLevel::ReadOnly,
            agent_show_thumbnails: true,
            agent_show_sidecars: true,
            ..Settings::default()
        };
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&initial).unwrap();
        }

        // Reopen without calling `publish_live_agent_permission()`.
        // Under the old design (HEAD^), `live_agent_permission` stayed `None` after
        // `open`, `save_full`, and `save_agent_permission`, so holding `inner`
        // caused `load_agent_permission()` to block and time out at every stage below.
        let db = Arc::new(SettingsDb::open(dir.path()).unwrap());
        let load_while_inner_locked = |stage: &str| -> (PermissionSnapshot, u64) {
            let inner_guard = db.inner.lock().unwrap();
            let reader_db = Arc::clone(&db);
            let (tx, rx) = mpsc::channel();
            let reader = std::thread::spawn(move || {
                let _ = tx.send(reader_db.load_agent_permission());
            });
            let result = rx.recv_timeout(Duration::from_secs(2));
            // Release `inner` before joining/asserting so a regression never hangs.
            drop(inner_guard);
            reader.join().unwrap();
            result
                .unwrap_or_else(|_| {
                    panic!("load_agent_permission must not wait on SQLite inner lock ({stage})")
                })
                .unwrap()
        };

        // 1. Immediately after reopen, before any publish.
        let admitted = load_while_inner_locked("immediately after reopen without publish");
        assert_eq!(admitted.0.level, AgentLevel::ReadOnly);
        assert!(admitted.0.thumbnails && admitted.0.sidecars);

        // 2. After `save_full` commits to SQLite.
        let updated = Settings {
            agent_show_sidecars: false,
            ..initial
        };
        db.save_full(&updated).unwrap();
        let after_save_full = load_while_inner_locked("after save_full");
        assert_eq!(after_save_full.0.level, AgentLevel::ReadOnly);
        assert!(after_save_full.0.thumbnails && !after_save_full.0.sidecars);
        assert_ne!(after_save_full.1, admitted.1);

        // 3. After `publish_live_agent_permission` + `save_agent_permission`.
        let shrunk = PermissionSnapshot {
            thumbnails: false,
            ..after_save_full.0
        };
        let shrunk_epoch = db.publish_live_agent_permission(shrunk);
        assert_ne!(shrunk_epoch, after_save_full.1);
        db.save_agent_permission(shrunk).unwrap();
        let after_partial_save = load_while_inner_locked("after save_agent_permission");
        assert_eq!(after_partial_save, (shrunk, shrunk_epoch));
    }

    #[test]
    fn load_agent_permission_observes_concurrent_shrink_without_sqlite_fallback() {
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = TempDir::new().unwrap();
        let initial = Settings {
            agent_level: AgentLevel::ReadOnly,
            agent_show_thumbnails: true,
            agent_show_sidecars: true,
            ..Settings::default()
        };
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&initial).unwrap();
        }

        // Reopen so the handle starts purely from the on-disk DB with zero prior
        // `publish_live_agent_permission()` calls (the state where HEAD^ had
        // `live_agent_permission == None`).
        //
        // No hook is placed inside `load_agent_permission()`: in the single-owner
        // design there is no gap between checking `live` and reading SQLite (a hook
        // before locking `live` would also observe `Some(shrunk)` in HEAD^, while a
        // hook after reading `*live` would run after the snapshot was already copied).
        // Instead, holding `inner` directly exposes HEAD^'s exact race:
        //   1. `reader_before` sees `live == None`, releases `live`, and stalls on `inner`.
        //   2. `publish_live_agent_permission(shrunk)` completes without locking `inner`.
        //   3. Releasing `inner` lets `reader_before` read the stale pre-shrink SQLite row.
        // Under the single-owner design, `reader_before` completes immediately before
        // the shrink without touching `inner`, and `reader_after` immediately observes
        // `(shrunk, shrunk_epoch)` while `inner` is still held and SQLite is unchanged.
        let db = Arc::new(SettingsDb::open(dir.path()).unwrap());
        let admitted = db.load_agent_permission().unwrap();
        assert_eq!(admitted.0.level, AgentLevel::ReadOnly);
        assert!(admitted.0.thumbnails && admitted.0.sidecars);

        let shrunk = PermissionSnapshot {
            thumbnails: false,
            sidecars: false,
            ..admitted.0
        };

        let inner_guard = db.inner.lock().unwrap();

        let pre_db = Arc::clone(&db);
        let (pre_tx, pre_rx) = mpsc::channel();
        let reader_before = std::thread::spawn(move || {
            let _ = pre_tx.send(pre_db.load_agent_permission());
        });
        let pre_result = pre_rx.recv_timeout(Duration::from_secs(2));

        // Shrink permission in memory while `inner` is still held and SQLite has
        // not been written yet.
        let pub_db = Arc::clone(&db);
        let (pub_tx, pub_rx) = mpsc::channel();
        let publisher = std::thread::spawn(move || {
            let _ = pub_tx.send(pub_db.publish_live_agent_permission(shrunk));
        });
        let shrunk_epoch_result = pub_rx.recv_timeout(Duration::from_secs(2));

        let post_db = Arc::clone(&db);
        let (post_tx, post_rx) = mpsc::channel();
        let reader_after = std::thread::spawn(move || {
            let _ = post_tx.send(post_db.load_agent_permission());
        });
        let post_result = post_rx.recv_timeout(Duration::from_secs(2));

        // Release `inner` before joining and asserting so a regression never hangs.
        drop(inner_guard);
        reader_before.join().unwrap();
        publisher.join().unwrap();
        reader_after.join().unwrap();

        let shrunk_epoch = shrunk_epoch_result
            .expect("publish_live_agent_permission must not wait on SQLite inner lock");
        assert_ne!(shrunk_epoch, admitted.1);

        let pre_observed = pre_result
            .unwrap_or_else(|_| {
                let late = pre_rx.try_recv().ok();
                panic!(
                    "load_agent_permission stalled on SQLite inner lock across shrink \
                     (HEAD^ live==None race; late return after inner release: {late:?})"
                );
            })
            .unwrap();
        assert_eq!(pre_observed, admitted);

        let post_observed = post_result
            .expect("load_agent_permission after shrink must not wait on SQLite inner lock")
            .unwrap();
        assert_eq!(post_observed, (shrunk, shrunk_epoch));
        assert_ne!(post_observed, admitted);

        // SQLite still holds the pre-shrink values until the worker persists them,
        // and persisting does not advance epoch a second time or roll it back.
        let on_disk = db.load_into_settings().unwrap();
        assert!(on_disk.agent_show_thumbnails && on_disk.agent_show_sidecars);
        db.save_agent_permission(shrunk).unwrap();
        assert_eq!(db.load_agent_permission().unwrap(), (shrunk, shrunk_epoch));
    }

    #[test]
    fn agent_level_missing_key_disables_and_invalid_value_returns_error() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let settings = Settings {
            agent_level: AgentLevel::ReadOnly,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute("DELETE FROM settings_kv WHERE key = 'agent_level'", [])
            .unwrap();
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        assert_eq!(db.load_agent_level().unwrap(), AgentLevel::Disabled);
        assert_eq!(
            db.load_into_settings().unwrap().agent_level,
            AgentLevel::Disabled
        );

        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "INSERT INTO settings_kv (key, value) VALUES ('agent_level', ?1)",
                [r#""future_permission""#],
            )
            .unwrap();
        drop(db);
        assert!(matches!(
            SettingsDb::open(dir.path()),
            Err(SettingsDbError::Incompatible(_))
        ));
    }

    #[test]
    fn plain_folder_spread_settings_roundtrip_and_missing_key_default() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        assert!(!settings.apply_default_spread_to_plain_folders);
        settings.apply_default_spread_to_plain_folders = true;
        db.save_full(&settings).unwrap();
        assert!(
            db.load_into_settings()
                .unwrap()
                .apply_default_spread_to_plain_folders
        );
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'apply_default_spread_to_plain_folders'",
                [],
            )
            .unwrap();
        assert!(
            !db.load_into_settings()
                .unwrap()
                .apply_default_spread_to_plain_folders
        );
        let mut json = serde_json::to_value(&settings).unwrap();
        // Even a stale ON startup snapshot must not enable a missing, default-OFF live key.
        assert!(
            !db.load_remote_reading_settings(&settings)
                .unwrap()
                .apply_default_spread_to_plain_folders
        );
        json.as_object_mut()
            .unwrap()
            .remove("apply_default_spread_to_plain_folders");
        assert!(
            !serde_json::from_value::<Settings>(json)
                .unwrap()
                .apply_default_spread_to_plain_folders
        );
    }

    #[test]
    fn page_turn_animation_roundtrip_and_missing_keys() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let settings = Settings {
            page_turn_animation_enabled: true,
            page_turn_animation_duration_ms: 350,
            page_turn_animation_style: PageTurnAnimationStyle::Slide,
            grid_cols: 7,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.page_turn_animation_enabled);
        assert_eq!(loaded.page_turn_animation_duration_ms, 350);
        assert_eq!(
            loaded.page_turn_animation_style,
            PageTurnAnimationStyle::Slide
        );
        let stored_style: String = db
            .inner
            .lock()
            .unwrap()
            .conn
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'page_turn_animation_style'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_style, r#""slide""#);
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'page_turn_animation_style'",
                [],
            )
            .unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.page_turn_animation_enabled);
        assert_eq!(loaded.page_turn_animation_duration_ms, 350);
        assert_eq!(
            loaded.page_turn_animation_style,
            PageTurnAnimationStyle::Curl
        );
        db.inner.lock().unwrap().conn.execute(
            "DELETE FROM settings_kv WHERE key IN ('page_turn_animation_enabled', 'page_turn_animation_duration_ms')",
            [],
        ).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(!loaded.page_turn_animation_enabled);
        assert_eq!(loaded.page_turn_animation_duration_ms, 200);
        assert_eq!(
            loaded.page_turn_animation_style,
            PageTurnAnimationStyle::Curl
        );
        assert_eq!(loaded.grid_cols, 7);
    }

    #[test]
    fn page_turn_animation_unknown_style_returns_incompatible_without_rewriting() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        db.save_full(&Settings::default()).unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "UPDATE settings_kv SET value = ?1 WHERE key = 'page_turn_animation_style'",
                [r#""future_style""#],
            )
            .unwrap();
        assert!(matches!(
            db.load_into_settings(),
            Err(SettingsDbError::Incompatible(_))
        ));
        let value: String = db
            .inner
            .lock()
            .unwrap()
            .conn
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'page_turn_animation_style'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value, r#""future_style""#);
    }

    #[test]
    fn fullscreen_primary_click_roundtrip_and_missing_key() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let settings = Settings {
            fullscreen_primary_click: FullscreenPrimaryClickMode::DoubleClickClose,
            grid_cols: 7,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().fullscreen_primary_click,
            FullscreenPrimaryClickMode::DoubleClickClose
        );
        let stored: String = db
            .inner
            .lock()
            .unwrap()
            .conn
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'fullscreen_primary_click'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, r#""double_click_close""#);
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'fullscreen_primary_click'",
                [],
            )
            .unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(
            loaded.fullscreen_primary_click,
            FullscreenPrimaryClickMode::PageTurn
        );
        assert_eq!(loaded.grid_cols, 7);
    }

    #[test]
    fn fullscreen_primary_click_unknown_value_returns_incompatible_without_rewriting() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        db.save_full(&Settings::default()).unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "UPDATE settings_kv SET value = ?1 WHERE key = 'fullscreen_primary_click'",
                [r#""future_mode""#],
            )
            .unwrap();
        assert!(matches!(
            db.load_into_settings(),
            Err(SettingsDbError::Incompatible(_))
        ));
        let value: String = db
            .inner
            .lock()
            .unwrap()
            .conn
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'fullscreen_primary_click'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value, r#""future_mode""#);
    }

    use super::*;
    use crate::external_tool::{
        ExternalToolLaunch, PayloadPolicy, SelectionPolicy, SpreadPolicy, VideoPolicy, next_id,
    };
    use crate::settings::{
        FullscreenPrimaryClickMode, LegacyOpenWithApp, PageTurnAnimationStyle, Settings, SortOrder,
        TagDef,
    };
    use std::collections::HashMap;
    use std::path::PathBuf;
    use tempfile::TempDir;

    #[test]
    fn skip_offline_change_scan_roundtrip_and_released_missing_key() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        assert!(!settings.skip_offline_change_scan);
        settings.skip_offline_change_scan = true;
        settings.grid_cols = 7;
        db.save_full(&settings).unwrap();
        assert!(db.load_into_settings().unwrap().skip_offline_change_scan);
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'skip_offline_change_scan'",
                [],
            )
            .unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(!loaded.skip_offline_change_scan);
        assert_eq!(loaded.grid_cols, 7);
    }

    #[test]
    fn section1856_full_settings_payload_and_db_without_zoom_step_use_standard() {
        use crate::settings::{FullscreenWheelAction, FullscreenWheelZoomStep};

        let source = Settings {
            fullscreen_wheel_zoom_step: FullscreenWheelZoomStep::Percent100,
            fullscreen_wheel_action: FullscreenWheelAction::Zoom,
            fullscreen_n_scroll_step_percent: 50,
            grid_cols: 7,
            show_hidden_files: true,
            ..Settings::default()
        };
        let assert_missing_step = |loaded: &Settings| {
            assert_eq!(
                loaded.fullscreen_wheel_zoom_step,
                FullscreenWheelZoomStep::Standard
            );
            assert_eq!(
                loaded.fullscreen_wheel_action,
                source.fullscreen_wheel_action
            );
            assert_eq!(
                loaded.fullscreen_n_scroll_step_percent,
                source.fullscreen_n_scroll_step_percent
            );
            assert_eq!(loaded.grid_cols, source.grid_cols);
            assert_eq!(loaded.show_hidden_files, source.show_hidden_files);
        };

        let mut payload = serde_json::to_value(&source).unwrap();
        assert_eq!(
            payload
                .as_object_mut()
                .unwrap()
                .remove("fullscreen_wheel_zoom_step"),
            Some(Value::String("Percent100".into()))
        );
        // build_settings_from_db uses this same from_value path for its reconstructed payload.
        let loaded: Settings = serde_json::from_value(payload).unwrap();
        assert_missing_step(&loaded);

        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&source).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().fullscreen_wheel_zoom_step,
            source.fullscreen_wheel_zoom_step
        );
        let removed = db
            .inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'fullscreen_wheel_zoom_step'",
                [],
            )
            .unwrap();
        assert_eq!(removed, 1);
        assert_missing_step(&db.load_into_settings().unwrap());
    }

    #[test]
    fn effetune_editor_rect_round_trips_with_the_normal_full_save() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        settings.grid_cols = 7;
        settings.effetune_gui_pos = Some((10, 20));
        settings.effetune_gui_size = Some((800, 600));
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.grid_cols, 7);
        assert_eq!(loaded.effetune_gui_pos, Some((10, 20)));
        assert_eq!(loaded.effetune_gui_size, Some((800, 600)));
    }

    #[test]
    fn effetune_pre_limiter_default_missing_blob_and_db_roundtrip() {
        assert!(Settings::default().effetune_pre_limiter_enabled);
        let mut blob = serde_json::to_value(Settings::default()).unwrap();
        blob.as_object_mut()
            .unwrap()
            .remove("effetune_pre_limiter_enabled");
        assert!(
            serde_json::from_value::<Settings>(blob)
                .unwrap()
                .effetune_pre_limiter_enabled
        );
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let settings = Settings {
            effetune_pre_limiter_enabled: false,
            ..Settings::default()
        };
        db.save_full(&settings).unwrap();
        assert!(
            !db.load_into_settings()
                .unwrap()
                .effetune_pre_limiter_enabled
        );
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'effetune_pre_limiter_enabled'",
                [],
            )
            .unwrap();
        assert!(
            db.load_into_settings()
                .unwrap()
                .effetune_pre_limiter_enabled
        );
    }

    #[test]
    fn effetune_minimized_default_missing_blob_and_db_roundtrip() {
        assert!(!Settings::default().effetune_keep_visible_when_minimized);
        let mut blob = serde_json::to_value(Settings::default()).unwrap();
        blob.as_object_mut()
            .unwrap()
            .remove("effetune_keep_visible_when_minimized");
        let old: Settings = serde_json::from_value(blob).unwrap();
        assert!(!old.effetune_keep_visible_when_minimized);
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        for enabled in [true, false] {
            let settings = Settings {
                effetune_keep_visible_when_minimized: enabled,
                ..Settings::default()
            };
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings()
                    .unwrap()
                    .effetune_keep_visible_when_minimized,
                enabled
            );
        }
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'effetune_keep_visible_when_minimized'",
                [],
            )
            .unwrap();
        assert!(
            !db.load_into_settings()
                .unwrap()
                .effetune_keep_visible_when_minimized
        );
    }

    #[test]
    fn effetune_auto_open_default_missing_blob_and_db_roundtrip() {
        assert!(!Settings::default().effetune_auto_open_on_video);
        let mut blob = serde_json::to_value(Settings::default()).unwrap();
        blob.as_object_mut()
            .unwrap()
            .remove("effetune_auto_open_on_video");
        let old: Settings = serde_json::from_value(blob).unwrap();
        assert!(!old.effetune_auto_open_on_video);
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        for enabled in [true, false] {
            let settings = Settings {
                effetune_auto_open_on_video: enabled,
                effetune_keep_visible_when_minimized: true,
                ..Settings::default()
            };
            db.save_full(&settings).unwrap();
            let loaded = db.load_into_settings().unwrap();
            assert_eq!(loaded.effetune_auto_open_on_video, enabled);
            assert!(loaded.effetune_keep_visible_when_minimized);
        }
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'effetune_auto_open_on_video'",
                [],
            )
            .unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(!loaded.effetune_auto_open_on_video);
        assert!(loaded.effetune_keep_visible_when_minimized);
    }

    #[test]
    fn twenty_grid_columns_roundtrip_without_changing_toolbar_choices() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        settings.grid_cols = 20;
        settings.toolbar_cols_items = vec![1, 4, 10];
        db.save_full(&settings).unwrap();

        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.grid_cols, 20);
        assert_eq!(loaded.toolbar_cols_items, vec![1, 4, 10]);
    }

    #[test]
    fn quick_folder_active_slot_roundtrip_and_missing_key_default() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        for active in [
            Some(crate::settings::QuickFolderSlotId::A),
            Some(crate::settings::QuickFolderSlotId::B),
            None,
        ] {
            let mut settings = Settings::default();
            settings.active_quick_folder_slot = active;
            let mut stale_preferences = Settings::default();
            let mut live = settings.clone();
            stale_preferences.overwrite_non_preferences_from(&mut live);
            assert_eq!(stale_preferences.active_quick_folder_slot, active);
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().active_quick_folder_slot,
                active
            );
            let json = serde_json::to_value(&settings).unwrap();
            assert_eq!(
                serde_json::from_value::<Settings>(json)
                    .unwrap()
                    .active_quick_folder_slot,
                active
            );
        }
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'active_quick_folder_slot'",
                [],
            )
            .unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().active_quick_folder_slot,
            Some(crate::settings::QuickFolderSlotId::A)
        );
        let mut old_json = serde_json::to_value(Settings::default()).unwrap();
        old_json
            .as_object_mut()
            .unwrap()
            .remove("active_quick_folder_slot");
        assert_eq!(
            serde_json::from_value::<Settings>(old_json)
                .unwrap()
                .active_quick_folder_slot,
            Some(crate::settings::QuickFolderSlotId::A)
        );
    }

    #[test]
    fn section1335_missing_db_record_migrates_once_and_roundtrips_with_prefix() {
        use crate::settings::{ListCursorHint, StartupListRestore, StartupListTarget};
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut legacy = Settings::default();
        legacy.last_folder = Some(PathBuf::from(r"C:\books\released.zip"));
        legacy.last_cursor_name = Some("page.png".into());
        legacy.last_cursor_rows_above = Some(4);
        db.save_full(&legacy).unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'startup_list_restore'",
                [],
            )
            .unwrap();
        let mut loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.startup_list_restore, None);
        crate::settings::apply_load_time_migrations(&mut loaded);
        assert_eq!(
            loaded.startup_list_restore,
            Some(StartupListRestore::V1 {
                target: StartupListTarget::PhysicalList {
                    logical_path: legacy.last_folder.clone().unwrap(),
                    zip_prefix: None,
                },
                cursor: Some(ListCursorHint {
                    name: "page.png".into(),
                    rows_above: Some(4)
                }),
            })
        );
        loaded.last_folder = Some(PathBuf::from(r"C:\books\another.zip"));
        db.save_full(&loaded).unwrap();
        let mut repeated = db.load_into_settings().unwrap();
        assert!(!repeated.migrate_startup_list_restore());
        assert_eq!(repeated.startup_list_restore, loaded.startup_list_restore);
        repeated.startup_list_restore = Some(StartupListRestore::V1 {
            target: StartupListTarget::PhysicalList {
                logical_path: PathBuf::from(r"C:\books\nested.zip"),
                zip_prefix: Some("chapter/inner.zip/pages/".into()),
            },
            cursor: Some(ListCursorHint {
                name: "p2.png".into(),
                rows_above: Some(2),
            }),
        });
        db.save_full(&repeated).unwrap();
        drop(db);
        assert_eq!(
            SettingsDb::open(dir.path())
                .unwrap()
                .load_into_settings()
                .unwrap()
                .startup_list_restore,
            repeated.startup_list_restore
        );
    }

    fn sample_settings() -> Settings {
        let mut s = Settings::default();
        s.grid_cols = 7;
        s.grid_click_selection_mode = crate::settings::GridClickSelectionMode::Explorer;
        s.grid_open_selected_item_on_click = true;
        s.grid_cursor_wrap = true;
        s.fullscreen_manual_nav_wrap = true;
        s.ui_scale_factor = 1.5;
        s.thumb_quality = 88;
        s.last_folder = Some(PathBuf::from(r"C:\Users\test\Pictures"));
        s.favorites = vec![
            FavoriteEntry {
                id: Uuid::new_v4(),
                name: "Pics".to_string(),
                path: PathBuf::from(r"C:\Pics"),
                auto_index_structure: true,
                auto_index_metadata: false,
                auto_index_thumbs: true,
                idle_prepare_auto_tags: false,
                idle_prepare_captions: false,
                idle_prepare_range: crate::settings::IdlePrepareRange::All,
                auto_index_similar: true,
                cover_auto_crop: FavoriteCoverAutoCropPreference::On,
            },
            FavoriteEntry {
                id: Uuid::new_v4(),
                name: "Videos".to_string(),
                path: PathBuf::from(r"D:\Videos"),
                auto_index_structure: false,
                auto_index_metadata: true,
                auto_index_thumbs: false,
                idle_prepare_auto_tags: false,
                idle_prepare_captions: false,
                idle_prepare_range: crate::settings::IdlePrepareRange::All,
                auto_index_similar: false,
                cover_auto_crop: FavoriteCoverAutoCropPreference::Off,
            },
        ];
        s.tags = vec![
            TagDef::new("原神".to_string()),
            TagDef::new("風景".to_string()),
        ];
        let mut resume = HashMap::new();
        resume.insert(
            r"C:\v\a.mp4".to_string(),
            crate::settings::VideoResumePosition::Media(12.5),
        );
        resume.insert(
            r"C:\v\b.mkv".to_string(),
            crate::settings::VideoResumePosition::Media(3600.25),
        );
        s.video_resume_positions = resume;
        s.video_grid_open_starts_from_beginning = true;
        s.video_playback_speed = 1.75;
        s.video_continuous_mode = crate::video::VideoContinuousMode::ContinuousLoop;
        s.video_muted = true;
        s.video_preset_slots.slots[0] = Some(crate::creative_lut::VideoPresetSlot {
            name: "Warm".to_string(),
            adjustments: crate::creative_lut::VideoAdjustments {
                brightness: 12.0,
                temperature: 24.0,
                ..Default::default()
            },
        });
        s.external_tools = vec![ExternalTool {
            id: ExternalToolId(12),
            name: "Photoshop".to_string(),
            launch: ExternalToolLaunch::Executable(PathBuf::from(r"C:\bin\ps.exe")),
            ..ExternalTool::defaults_for_editing()
        }];
        s.detached_viewer_open_images_in_window = true;
        s.menu_layout = crate::keymap::MenuLayoutSettings {
            top_menu_order: vec!["Help".to_string(), "File".to_string()],
            command_order: vec![crate::keymap::MenuCommandOrderSettings {
                parent: "Help".to_string(),
                commands: vec!["HelpAbout".to_string(), "HelpOpenManual".to_string()],
            }],
            hidden_commands: vec!["HelpOpenLogs".to_string()],
        };
        s.keymap = crate::keymap::KeymapSettings {
            overrides: vec![
                crate::keymap::KeyBindingOverride {
                    action: "GridPin".to_string(),
                    chords: vec!["F13".to_string()],
                },
                crate::keymap::KeyBindingOverride {
                    action: "GridToggleStackMode".to_string(),
                    chords: vec!["Ctrl+Shift+S".to_string()],
                },
            ],
            legacy_ini_migration_done: true,
            legacy_ini_backup: Some("keymap.ini.imported.bak".to_string()),
        };
        s.vst3_plugins = vec![
            Vst3PluginEntry {
                path: r"C:\vst3\eq.vst3".to_string(),
                bypass: false,
                state: Some(std::sync::Arc::from("AAAA")),
                user_hidden: false,
                gui_pos: Some((100, 200)),
                gui_size: Some((640, 480)),
            },
            Vst3PluginEntry {
                path: r"C:\vst3\comp.vst3".to_string(),
                bypass: true,
                state: None,
                user_hidden: true,
                gui_pos: None,
                gui_size: None,
            },
        ];
        s.vst3_chain_slots.slots[0] = Some(Vst3ChainPresetSlot {
            name: "Slot 1".to_string(),
            plugins: s.vst3_plugins.clone(),
            gui_visible: false,
            video_compact: true,
        });
        s.vst3_chain_slots.slots[5] = Some(Vst3ChainPresetSlot {
            name: "Slot 5".to_string(),
            plugins: vec![],
            gui_visible: true,
            video_compact: false,
        });
        s
    }

    fn assert_settings_eq(a: &Settings, b: &Settings) {
        // DB には旧版が読める downgrade carrier 形式を保存するため、通常起動と同じ
        // load-time migration を通した live state 同士を比較する。
        let mut restored = b.clone();
        crate::settings::apply_load_time_migrations(&mut restored);
        // 大型構造体なのでフィールドごと比較はせず、serde の JSON で同等性を見る。
        let aj = serde_json::to_value(a).unwrap();
        let bj = serde_json::to_value(&restored).unwrap();
        assert_eq!(aj, bj, "Settings did not round-trip via SQLite");
    }

    fn nondefault_external_tools() -> Vec<ExternalTool> {
        vec![
            ExternalTool {
                id: ExternalToolId(41),
                name: "Editor A".to_string(),
                launch: ExternalToolLaunch::Executable(PathBuf::from(r"C:\Tools\a.exe")),
                arguments: "--edit {file}".to_string(),
                working_directory: Some(PathBuf::from(r"C:\Work A")),
                show_console: true,
                payload: PayloadPolicy::OriginalFile,
                video: VideoPolicy::File,
                spread: SpreadPolicy::BothPages,
                selection: SelectionPolicy::Each,
                confirmation_threshold: 3,
                max_targets: 8,
                pdf_render_long_edge: 2048,
                keep_temp: true,
            },
            ExternalTool {
                id: ExternalToolId(7),
                name: "Pre-edit Tool".to_string(),
                launch: ExternalToolLaunch::Association {
                    handler_id: "PreEdit.App".to_string(),
                },
                arguments: "--pre-edit {file}".to_string(),
                working_directory: None,
                show_console: false,
                payload: PayloadPolicy::TempOriginal,
                video: VideoPolicy::CurrentFrame,
                spread: SpreadPolicy::MainPageOnly,
                selection: SelectionPolicy::Batch,
                confirmation_threshold: 17,
                max_targets: 40,
                pdf_render_long_edge: 8192,
                keep_temp: false,
            },
            ExternalTool {
                id: ExternalToolId(90),
                name: String::new(),
                launch: ExternalToolLaunch::OsDefault,
                arguments: "{file} --readonly".to_string(),
                working_directory: Some(PathBuf::from(r"D:\Viewer")),
                show_console: false,
                payload: PayloadPolicy::TempEdited,
                video: VideoPolicy::CurrentFrame,
                spread: SpreadPolicy::BothPages,
                selection: SelectionPolicy::Each,
                confirmation_threshold: 0,
                max_targets: 1,
                pdf_render_long_edge: 1024,
                keep_temp: true,
            },
        ]
    }

    fn seed_legacy_custom_apps(db: &SettingsDb) {
        let inner = db.inner.lock().unwrap();
        inner
            .conn
            .execute_batch(
                "DELETE FROM external_tools;
                 DELETE FROM custom_open_with_apps;
                 DELETE FROM schema_meta
                   WHERE key = 'external_tools_migrated_from_custom_open_with';
                 INSERT INTO custom_open_with_apps (exe_path, display_name, sort_index)
                   VALUES ('C:\\Tools\\second.exe', 'Second', 20);
                 INSERT INTO custom_open_with_apps (exe_path, display_name, sort_index)
                   VALUES ('C:\\Tools\\first.exe', 'First', 10);",
            )
            .unwrap();
    }

    fn external_tools_migration_marker_present(db: &SettingsDb) -> bool {
        let inner = db.inner.lock().unwrap();
        inner
            .conn
            .query_row(
                "SELECT 1 FROM schema_meta WHERE key = ?1",
                params![EXTERNAL_TOOLS_MIGRATION_META_KEY],
                |_| Ok(()),
            )
            .optional()
            .unwrap()
            .is_some()
    }

    fn recent_launch_migration_marker_present(db: &SettingsDb) -> bool {
        let inner = db.inner.lock().unwrap();
        inner
            .conn
            .query_row(
                "SELECT 1 FROM schema_meta WHERE key = ?1",
                params![RECENT_OPEN_WITH_LAUNCH_MIGRATION_META_KEY],
                |_| Ok(()),
            )
            .optional()
            .unwrap()
            .is_some()
    }

    fn set_folder_thumb_sort_migration_state(
        db: &SettingsDb,
        sort: SortOrder,
        marker_present: bool,
    ) {
        let inner = db.inner.lock().unwrap();
        let raw = serde_json::to_string(&sort).unwrap();
        inner
            .conn
            .execute(
                "INSERT INTO settings_kv(key, value) VALUES ('folder_thumb_sort', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![raw],
            )
            .unwrap();
        if marker_present {
            inner
                .conn
                .execute(
                    "INSERT OR IGNORE INTO schema_meta(key, value) VALUES (?1, '1')",
                    params![FOLDER_THUMB_SORT_DEFAULT_V2_META_KEY],
                )
                .unwrap();
        } else {
            inner
                .conn
                .execute(
                    "DELETE FROM schema_meta WHERE key = ?1",
                    params![FOLDER_THUMB_SORT_DEFAULT_V2_META_KEY],
                )
                .unwrap();
        }
    }

    fn folder_thumb_sort_migration_marker_present(db: &SettingsDb) -> bool {
        let inner = db.inner.lock().unwrap();
        inner
            .conn
            .query_row(
                "SELECT 1 FROM schema_meta WHERE key = ?1",
                params![FOLDER_THUMB_SORT_DEFAULT_V2_META_KEY],
                |_| Ok(()),
            )
            .optional()
            .unwrap()
            .is_some()
    }

    fn stored_folder_thumb_sort(db: &SettingsDb) -> SortOrder {
        let inner = db.inner.lock().unwrap();
        let raw: String = inner
            .conn
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'folder_thumb_sort'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    #[test]
    fn folder_thumb_sort_default_migration_updates_markerless_existing_db_atomically() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        settings.folder_thumb_sort = SortOrder::Numeric;
        db.save_full(&settings).unwrap();
        set_folder_thumb_sort_migration_state(&db, SortOrder::Numeric, false);
        drop(db);

        let db = SettingsDb::open(dir.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();

        assert_eq!(loaded.folder_thumb_sort, SortOrder::FileName);
        assert_eq!(stored_folder_thumb_sort(&db), SortOrder::FileName);
        assert!(folder_thumb_sort_migration_marker_present(&db));
    }

    #[test]
    fn folder_thumb_sort_default_migration_preserves_marker_present_numeric_choice() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        settings.folder_thumb_sort = SortOrder::Numeric;
        db.save_full(&settings).unwrap();
        drop(db);

        let db = SettingsDb::open(dir.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();

        assert_eq!(loaded.folder_thumb_sort, SortOrder::Numeric);
        assert_eq!(stored_folder_thumb_sort(&db), SortOrder::Numeric);
        assert!(folder_thumb_sort_migration_marker_present(&db));
    }

    #[test]
    fn folder_thumb_sort_default_clean_bootstrap_stores_file_name_and_marker() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();

        assert_eq!(stored_folder_thumb_sort(&db), SortOrder::FileName);
        assert!(folder_thumb_sort_migration_marker_present(&db));
    }

    #[test]
    fn folder_thumb_sort_default_migration_is_idempotent_across_reopen() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        settings.folder_thumb_sort = SortOrder::Numeric;
        db.save_full(&settings).unwrap();
        set_folder_thumb_sort_migration_state(&db, SortOrder::Numeric, false);
        drop(db);

        let db = SettingsDb::open(dir.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().folder_thumb_sort,
            SortOrder::FileName
        );
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().folder_thumb_sort,
            SortOrder::FileName
        );
        assert!(folder_thumb_sort_migration_marker_present(&db));
    }

    #[test]
    fn folder_thumb_sort_default_migration_failure_keeps_settings_and_retries_next_load() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        settings.grid_cols = 17;
        settings.folder_thumb_sort = SortOrder::Numeric;
        db.save_full(&settings).unwrap();
        set_folder_thumb_sort_migration_state(&db, SortOrder::Numeric, false);
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute_batch(
                    "CREATE TRIGGER fail_folder_thumb_sort_default_marker
                     BEFORE INSERT ON schema_meta
                     WHEN NEW.key = 'folder_thumb_sort_default_v2'
                     BEGIN
                         SELECT RAISE(ABORT, 'forced marker failure');
                     END;",
                )
                .unwrap();
        }

        let loaded = db
            .load_into_settings()
            .expect("migration failure must not fail the settings load");

        assert_eq!(loaded.grid_cols, 17, "other stored settings must survive");
        assert_eq!(loaded.folder_thumb_sort, SortOrder::Numeric);
        assert_eq!(stored_folder_thumb_sort(&db), SortOrder::Numeric);
        assert!(!folder_thumb_sort_migration_marker_present(&db));

        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute_batch("DROP TRIGGER fail_folder_thumb_sort_default_marker;")
                .unwrap();
        }
        let retried = db
            .load_into_settings()
            .expect("the next load must retry the migration");
        assert_eq!(retried.grid_cols, 17);
        assert_eq!(retried.folder_thumb_sort, SortOrder::FileName);
        assert_eq!(stored_folder_thumb_sort(&db), SortOrder::FileName);
        assert!(folder_thumb_sort_migration_marker_present(&db));
    }

    #[test]
    fn roundtrip_default_settings() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let original = Settings::default();
        db.save_full(&original).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_settings_eq(&original, &loaded);
    }

    #[test]
    fn video_resume_media_basis_upgrade_is_additive_and_idempotent() {
        use crate::settings::VideoResumePosition::{LegacyRaw, Media};
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        // A released DB has completed its initial settings transaction.
        db.save_full(&Settings::default()).unwrap();
        drop(db);
        let conn = Connection::open(dir.path().join("settings.db")).unwrap();
        // Recreate the released three-column shape, including a raw row.
        conn.execute_batch(
            "DROP TABLE video_resume_positions;
             CREATE TABLE video_resume_positions (
                path_normalized TEXT PRIMARY KEY,
                position_secs REAL NOT NULL,
                updated_at INTEGER NOT NULL
             );
             INSERT INTO video_resume_positions VALUES ('old.ts', 36004.0, 123);",
        )
        .unwrap();
        drop(conn);
        for _ in 0..2 {
            let db = SettingsDb::open(dir.path()).unwrap();
            let mut loaded = db.load_into_settings().unwrap();
            assert_eq!(loaded.video_resume_positions["old.ts"], LegacyRaw(36004.0));
            // An unrelated setting save rewrites the entire map, without migrating unopened rows.
            loaded.video_volume = 0.25;
            loaded
                .video_resume_positions
                .insert("new.ts".into(), Media(4.0));
            db.save_full(&loaded).unwrap();
            let reread = db.load_into_settings().unwrap();
            assert_eq!(reread.video_resume_positions["old.ts"], LegacyRaw(36004.0));
            assert_eq!(reread.video_resume_positions["new.ts"], Media(4.0));
            let inner = db.inner.lock().unwrap();
            let row: (f64, i64) = inner.conn.query_row(
                "SELECT position_secs, media_time FROM video_resume_positions WHERE path_normalized = 'old.ts'",
                [], |row| Ok((row.get(0)?, row.get(1)?)),
            ).unwrap();
            assert_eq!(row, (36004.0, 0));
        }
        // The normal periodic-save value replaces the old row with an explicit media basis.
        let db = SettingsDb::open(dir.path()).unwrap();
        let mut loaded = db.load_into_settings().unwrap();
        loaded
            .video_resume_positions
            .insert("old.ts".into(), Media(4.0));
        db.save_full(&loaded).unwrap();
        drop(db);
        let db = SettingsDb::open(dir.path()).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().video_resume_positions["old.ts"],
            Media(4.0)
        );
    }

    #[test]
    fn video_resume_legacy_json_numbers_retain_raw_basis_through_db_roundtrip() {
        use crate::settings::VideoResumePosition::{LegacyRaw, Media};
        let legacy: Settings =
            serde_json::from_str(r#"{"video_resume_positions":{"old.ts":36004.0,"old.mp4":4.0}}"#)
                .unwrap();
        assert_eq!(legacy.video_resume_positions["old.ts"], LegacyRaw(36004.0));
        assert_eq!(legacy.video_resume_positions["old.mp4"], LegacyRaw(4.0));
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        db.save_full(&legacy).unwrap();
        let mut loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.video_resume_positions, legacy.video_resume_positions);
        loaded
            .video_resume_positions
            .insert("new.ts".into(), Media(4.0));
        let json = serde_json::to_string(&loaded).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored.video_resume_positions,
            loaded.video_resume_positions
        );
    }

    #[test]
    fn video_watched_to_end_upgrades_old_db_without_changing_resume_positions() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        settings.video_resume_positions.insert(
            "c:/media/unfinished.mp4".into(),
            crate::settings::VideoResumePosition::Media(123.5),
        );
        db.save_full(&settings).unwrap();
        drop(db);
        let conn = Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute("DROP TABLE video_watched_to_end", []).unwrap();
        drop(conn);

        let db = SettingsDb::open(dir.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.video_watched_to_end.is_empty());
        assert_eq!(
            loaded.video_resume_positions,
            settings.video_resume_positions
        );
        // Opening repeatedly keeps the old resume data and the additive table intact.
        drop(db);
        let reopened = SettingsDb::open(dir.path()).unwrap();
        assert_eq!(
            reopened
                .load_into_settings()
                .unwrap()
                .video_resume_positions,
            settings.video_resume_positions
        );
    }

    #[test]
    fn video_watched_to_end_roundtrips_clears_and_stays_out_of_settings_kv() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.video_watched_to_end.extend([
            "c:/media/finished.mp4".into(),
            "d:/music/finished.flac".into(),
        ]);
        settings.video_resume_positions.insert(
            "c:/media/unfinished.mp4".into(),
            crate::settings::VideoResumePosition::Media(12.5),
        );
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.video_watched_to_end, settings.video_watched_to_end);
        assert_eq!(
            loaded.video_resume_positions,
            settings.video_resume_positions
        );
        {
            let inner = db.inner.lock().unwrap();
            assert_eq!(
                inner
                    .conn
                    .query_row("SELECT COUNT(*) FROM video_watched_to_end", [], |row| row
                        .get::<_, usize>(
                        0
                    ))
                    .unwrap(),
                2
            );
            assert_eq!(
                inner
                    .conn
                    .query_row(
                        "SELECT COUNT(*) FROM settings_kv WHERE key = 'video_watched_to_end'",
                        [],
                        |row| row.get::<_, usize>(0)
                    )
                    .unwrap(),
                0
            );
        }
        settings.video_watched_to_end.clear();
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.video_watched_to_end.is_empty());
        assert_eq!(
            loaded.video_resume_positions,
            settings.video_resume_positions
        );
    }

    #[test]
    fn video_watched_to_end_serde_missing_defaults_to_empty() {
        let mut json = serde_json::to_value(Settings::default()).unwrap();
        json.as_object_mut().unwrap().remove("video_watched_to_end");
        let loaded: Settings = serde_json::from_value(json).unwrap();
        assert!(loaded.video_watched_to_end.is_empty());
        assert!(Settings::default().video_watched_to_end.is_empty());
    }

    #[test]
    fn saved_audio_track_choices_roundtrip_clear_and_upgrade_old_db() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        drop(db);
        // A released database predates this additional table.
        let conn = Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute("DROP TABLE video_audio_track_choices", [])
            .unwrap();
        drop(conn);
        let db = SettingsDb::open(dir.path()).unwrap();
        assert!(
            db.load_into_settings()
                .unwrap()
                .video_audio_track_choices
                .is_empty()
        );
        let choice = crate::video::SavedAudioTrackChoice {
            stream_index: 3,
            codec: "flac".into(),
            language: Some("jpn".into()),
            channels: Some(2),
            title: Some("日本語の解説".into()),
        };
        let mut settings = Settings::default();
        settings
            .video_audio_track_choices
            .insert("test-path".into(), choice.clone());
        db.save_full(&settings).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().video_audio_track_choices["test-path"],
            choice
        );
        settings.video_audio_track_choices.clear();
        db.save_full(&settings).unwrap();
        assert!(
            db.load_into_settings()
                .unwrap()
                .video_audio_track_choices
                .is_empty()
        );
    }

    #[test]
    fn external_tool_launch_three_kinds_roundtrip_with_every_field() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.external_tools = nondefault_external_tools();

        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();

        assert_eq!(loaded.external_tools, settings.external_tools);
        assert!(matches!(
            loaded.external_tools[0].launch,
            ExternalToolLaunch::Executable(_)
        ));
        assert!(matches!(
            loaded.external_tools[1].launch,
            ExternalToolLaunch::Association { .. }
        ));
        assert_eq!(
            loaded.external_tools[2].launch,
            ExternalToolLaunch::OsDefault
        );
    }

    #[test]
    fn external_tool_pdf_render_edge_zero_loads_as_default_without_changing_nonzero_values() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.external_tools = nondefault_external_tools();
        settings.external_tools[0].pdf_render_long_edge = 0;

        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();

        assert_eq!(
            loaded.external_tools[0].pdf_render_long_edge,
            DEFAULT_PDF_RENDER_LONG_EDGE
        );
        assert_eq!(loaded.external_tools[1].pdf_render_long_edge, 8192);
        assert_eq!(loaded.external_tools[2].pdf_render_long_edge, 1024);
    }

    #[test]
    fn released_external_tools_gain_show_console_without_losing_registrations() {
        let dir = TempDir::new().unwrap();
        let mut expected = ExternalTool::defaults_for_viewing();
        expected.id = ExternalToolId(41);
        expected.name = "Shipped Script".to_string();
        expected.launch = ExternalToolLaunch::Executable(PathBuf::from("script.py"));
        expected.arguments = "--read-only {files}".to_string();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            let mut settings = Settings::default();
            settings.external_tools = vec![expected.clone()];
            db.save_full(&settings).unwrap();
        }

        // v3.5.0 の列構成へ戻し、開発中 shape marker も残した状態を再現する。
        let conn = Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute_batch(
            "DROP INDEX external_tools_sort;
             ALTER TABLE external_tools RENAME TO external_tools_current;
             CREATE TABLE external_tools (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                launch_kind TEXT NOT NULL,
                launch_value TEXT,
                arguments TEXT NOT NULL,
                working_directory TEXT,
                payload TEXT NOT NULL,
                video TEXT NOT NULL,
                spread TEXT NOT NULL,
                selection TEXT NOT NULL,
                confirmation_threshold INTEGER NOT NULL,
                max_targets INTEGER NOT NULL,
                pdf_render_long_edge INTEGER NOT NULL,
                keep_temp INTEGER NOT NULL,
                sort_index INTEGER NOT NULL
             );
             INSERT INTO external_tools (
                id, name, launch_kind, launch_value, arguments, working_directory,
                payload, video, spread, selection, confirmation_threshold, max_targets,
                pdf_render_long_edge, keep_temp, sort_index
             )
             SELECT id, name, launch_kind, launch_value, arguments, working_directory,
                    payload, video, spread, selection, confirmation_threshold, max_targets,
                    pdf_render_long_edge, keep_temp, sort_index
             FROM external_tools_current;
             DROP TABLE external_tools_current;
             CREATE INDEX external_tools_sort ON external_tools(sort_index);
             INSERT INTO schema_meta(key, value)
               VALUES ('external_tools_unreleased_shape', 'stale-development-marker')
               ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
        )
        .unwrap();
        drop(conn);

        let db = SettingsDb::open(dir.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.external_tools, [expected]);
        let inner = db.inner.lock().unwrap();
        assert!(table_has_column(&inner.conn, "external_tools", "show_console").unwrap());
        let stored: i64 = inner
            .conn
            .query_row(
                "SELECT show_console FROM external_tools WHERE id = 41",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, 0);
    }

    #[test]
    fn released_recent_table_schema_is_extended_then_classified() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE recent_open_with_apps (
                exe_path TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                sort_index INTEGER NOT NULL
             );
             INSERT INTO recent_open_with_apps(exe_path, display_name, sort_index)
               VALUES ('フォト', 'フォト', 0);",
        )
        .unwrap();

        init_schema(&conn).unwrap();
        assert!(table_has_column(&conn, "recent_open_with_apps", "launch_kind").unwrap());
        assert!(migrate_recent_open_with_launch(&conn).unwrap());

        let stored_kind: String = conn
            .query_row(
                "SELECT launch_kind FROM recent_open_with_apps WHERE exe_path = 'フォト'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_kind, "Association");
        let loaded = read_recent_apps(&conn).unwrap();
        assert_eq!(
            loaded[0].launch,
            ExternalToolLaunch::Association {
                handler_id: "フォト".to_string()
            }
        );
    }

    #[test]
    fn recent_launch_migration_classifies_existing_non_path_and_missing_path() {
        let dir = TempDir::new().unwrap();
        let existing = dir.path().join("viewer.exe");
        std::fs::write(&existing, b"test").unwrap();
        let missing = dir.path().join("missing.exe");
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute(
                    "DELETE FROM schema_meta WHERE key = ?1",
                    params![RECENT_OPEN_WITH_LAUNCH_MIGRATION_META_KEY],
                )
                .unwrap();
            inner
                .conn
                .execute("DELETE FROM recent_open_with_apps", [])
                .unwrap();
            for (index, (value, name)) in [
                (existing.to_string_lossy().into_owned(), "Existing"),
                ("フォト".to_string(), "Photos"),
                (missing.to_string_lossy().into_owned(), "Missing"),
            ]
            .into_iter()
            .enumerate()
            {
                inner
                    .conn
                    .execute(
                        "INSERT INTO recent_open_with_apps
                            (exe_path, display_name, sort_index, launch_kind)
                         VALUES (?1, ?2, ?3, NULL)",
                        params![value, name, index as i64],
                    )
                    .unwrap();
            }
        }

        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.recent_open_with_apps.is_empty());
        let migrated = {
            let inner = db.inner.lock().unwrap();
            read_recent_apps(&inner.conn).unwrap()
        };

        assert_eq!(migrated[0].launch, ExternalToolLaunch::Executable(existing));
        assert_eq!(
            migrated[1].launch,
            ExternalToolLaunch::Association {
                handler_id: "フォト".to_string()
            }
        );
        assert_eq!(
            migrated[2].launch,
            ExternalToolLaunch::Association {
                handler_id: missing.to_string_lossy().into_owned()
            }
        );
        assert!(recent_launch_migration_marker_present(&db));
    }

    #[test]
    fn markerless_classified_recent_rows_are_not_classified_twice() {
        let dir = TempDir::new().unwrap();
        let late_file = dir.path().join("late-viewer.exe");
        let stored_value = late_file.to_string_lossy().into_owned();
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute("DELETE FROM recent_open_with_apps", [])
                .unwrap();
            inner
                .conn
                .execute(
                    "DELETE FROM schema_meta WHERE key = ?1",
                    params![RECENT_OPEN_WITH_LAUNCH_MIGRATION_META_KEY],
                )
                .unwrap();
            inner
                .conn
                .execute(
                    "INSERT INTO recent_open_with_apps
                        (exe_path, display_name, sort_index, launch_kind)
                     VALUES (?1, 'Late', 0, NULL)",
                    params![stored_value],
                )
                .unwrap();
        }
        let first = db.load_into_settings().unwrap();
        assert!(first.recent_open_with_apps.is_empty());
        let first_rows = {
            let inner = db.inner.lock().unwrap();
            read_recent_apps(&inner.conn).unwrap()
        };
        assert!(matches!(
            first_rows[0].launch,
            ExternalToolLaunch::Association { .. }
        ));

        std::fs::write(&late_file, b"now exists").unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute(
                    "DELETE FROM schema_meta WHERE key = ?1",
                    params![RECENT_OPEN_WITH_LAUNCH_MIGRATION_META_KEY],
                )
                .unwrap();
        }

        let reloaded = db.load_into_settings().unwrap();
        assert!(reloaded.recent_open_with_apps.is_empty());
        let reloaded_rows = {
            let inner = db.inner.lock().unwrap();
            read_recent_apps(&inner.conn).unwrap()
        };
        assert_eq!(reloaded_rows, first_rows);
        db.save_full(&reloaded).unwrap();
        assert!(recent_launch_migration_marker_present(&db));
        let inner = db.inner.lock().unwrap();
        let stored_kind: String = inner
            .conn
            .query_row(
                "SELECT launch_kind FROM recent_open_with_apps WHERE display_name = 'Late'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_kind, "Association");
    }

    #[test]
    fn external_tool_ids_survive_reordering_and_next_id_uses_maximum() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.external_tools = nondefault_external_tools();
        settings.external_tools.rotate_left(1);
        let expected_ids: Vec<_> = settings.external_tools.iter().map(|tool| tool.id).collect();

        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        let loaded_ids: Vec<_> = loaded.external_tools.iter().map(|tool| tool.id).collect();

        assert_eq!(loaded_ids, expected_ids);
        assert_eq!(next_id(&loaded.external_tools), ExternalToolId(91));
    }

    #[test]
    fn migrates_legacy_custom_apps_in_order_and_keeps_source_rows() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        seed_legacy_custom_apps(&db);

        let mut loaded = db.load_into_settings().unwrap();

        assert_eq!(loaded.external_tools.len(), 2);
        assert_eq!(loaded.external_tools[0].id, ExternalToolId(1));
        assert_eq!(loaded.external_tools[0].name, "First");
        assert_eq!(
            loaded.external_tools[0].launch,
            ExternalToolLaunch::Executable(PathBuf::from(r"C:\Tools\first.exe"))
        );
        assert_eq!(loaded.external_tools[0].arguments, "{files}");
        assert_eq!(loaded.external_tools[1].id, ExternalToolId(2));
        assert_eq!(loaded.external_tools[1].name, "Second");
        assert_eq!(loaded.external_tools[1].payload, PayloadPolicy::TempEdited);
        assert_eq!(loaded.external_tools[1].confirmation_threshold, 5);
        assert_eq!(loaded.external_tools[1].max_targets, 10);
        assert!(external_tools_migration_marker_present(&db));

        // save_full は読み取り専用の移行元フィールドを書き戻さない。旧 write が残って
        // いれば、この clear によって legacy table も空になるため回帰を検出できる。
        loaded.custom_open_with_apps.clear();
        db.save_full(&loaded).unwrap();

        let inner = db.inner.lock().unwrap();
        let legacy_count: i64 = inner
            .conn
            .query_row("SELECT COUNT(*) FROM custom_open_with_apps", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(legacy_count, 2, "legacy source rows must remain intact");
    }

    #[test]
    fn external_tools_migration_runs_only_once() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        seed_legacy_custom_apps(&db);
        let mut loaded = db.load_into_settings().unwrap();
        loaded.external_tools[0].name = "Edited after migration".to_string();
        loaded.external_tools.remove(1);
        db.save_full(&loaded).unwrap();

        let reloaded = db.load_into_settings().unwrap();

        assert_eq!(reloaded.external_tools.len(), 1);
        assert_eq!(reloaded.external_tools[0].name, "Edited after migration");
    }

    #[test]
    fn markerless_database_with_external_tools_does_not_duplicate_legacy_apps() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.external_tools = vec![nondefault_external_tools().remove(0)];
        db.save_full(&settings).unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute(
                    "INSERT INTO custom_open_with_apps (exe_path, display_name, sort_index)
                     VALUES ('C:\\Legacy\\legacy.exe', 'Legacy', 0)",
                    [],
                )
                .unwrap();
            inner
                .conn
                .execute(
                    "DELETE FROM schema_meta WHERE key = ?1",
                    params![EXTERNAL_TOOLS_MIGRATION_META_KEY],
                )
                .unwrap();
        }

        let loaded = db.load_into_settings().unwrap();

        assert_eq!(loaded.external_tools.len(), 1);
        assert_eq!(loaded.external_tools[0].id, ExternalToolId(41));
        assert!(external_tools_migration_marker_present(&db));
    }

    /// 移行が一度失敗した後、**ふつうの保存**が「移行済み」を確定させてはいけない。
    ///
    /// `load_into_settings` は移行の I/O / SQL 失敗を握り潰して読み進む契約で、その代わり
    /// 「値は旧いまま・marker 無し」を残して次の load で再試行する。`save_full` が marker を
    /// 無条件に立てていたので、移行が失敗した回に別の設定を変えて保存するだけで再試行が
    /// 止まり、旧 `custom_open_with_apps` の登録が UI から永久に消えていた (F15)。
    #[test]
    fn a_failed_external_tool_migration_is_still_retried_after_an_ordinary_save() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        db.save_full(&Settings::default()).unwrap();
        seed_legacy_custom_apps(&db);
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute_batch(
                    "CREATE TRIGGER miv_fail_external_tool_insert
                     BEFORE INSERT ON external_tools
                     BEGIN SELECT RAISE(ABORT, 'injected migration failure'); END;",
                )
                .unwrap();
        }

        let loaded = db.load_into_settings().unwrap();
        assert!(
            loaded.external_tools.is_empty(),
            "移行が失敗した回は空のまま読み進む"
        );
        assert!(
            !external_tools_migration_marker_present(&db),
            "失敗した移行は marker を残さない (再試行の前提)"
        );

        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute_batch("DROP TRIGGER miv_fail_external_tool_insert;")
                .unwrap();
        }

        // 障害が直った後、外部ツールとは関係のない設定変更を保存する。
        let mut settings = loaded.clone();
        settings.pdf_worker_count = 7;
        db.save_full(&settings).unwrap();
        assert!(
            !external_tools_migration_marker_present(&db),
            "通常保存は自分が実行していない移行を確定させない"
        );

        let reloaded = db.load_into_settings().unwrap();
        assert_eq!(
            reloaded.external_tools.len(),
            2,
            "次の load で移行をやり直し、旧登録が戻る"
        );
        assert!(external_tools_migration_marker_present(&db));
    }

    #[test]
    fn unknown_external_tool_policy_returns_incompatible() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.external_tools = vec![nondefault_external_tools().remove(0)];
        db.save_full(&settings).unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute("UPDATE external_tools SET payload = 'FuturePolicy'", [])
                .unwrap();
            inner
                .conn
                .execute(
                    "DELETE FROM schema_meta WHERE key = ?1",
                    params![EXTERNAL_TOOLS_MIGRATION_META_KEY],
                )
                .unwrap();
        }

        let error = match db.load_into_settings() {
            Ok(_) => panic!("unknown enum variant must not load"),
            Err(error) => error,
        };

        assert!(
            matches!(error, SettingsDbError::Incompatible(_)),
            "expected Incompatible, got: {error:?}"
        );
        assert!(!external_tools_migration_marker_present(&db));
    }

    #[test]
    fn pdf_worker_count_roundtrips_through_settings_db() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut original = Settings::default();
        original.pdf_worker_count = 10;

        db.save_full(&original).unwrap();
        let loaded = db.load_into_settings().unwrap();

        assert_eq!(loaded.pdf_worker_count, 10);
    }

    #[test]
    fn audio_thumbnail_indicator_roundtrips_and_normalizes_live_unknown() {
        use crate::settings::AudioThumbnailIndicator;
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        for &indicator in AudioThumbnailIndicator::all() {
            settings.audio_thumbnail_indicator = indicator;
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().audio_thumbnail_indicator,
                indicator
            );
        }
        settings.audio_thumbnail_indicator = AudioThumbnailIndicator::Unknown;
        db.save_full(&settings).unwrap();
        let mut snapshot = Settings::default();
        db.load_remote_listing_settings(&snapshot)
            .unwrap()
            .apply_to(&mut snapshot);
        assert_eq!(
            snapshot.audio_thumbnail_indicator,
            AudioThumbnailIndicator::MusicNoteIcon
        );
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'audio_thumbnail_indicator'",
                [],
            )
            .unwrap();
        snapshot.audio_thumbnail_indicator = AudioThumbnailIndicator::MusicNoteIcon;
        db.load_remote_listing_settings(&snapshot)
            .unwrap()
            .apply_to(&mut snapshot);
        assert_eq!(
            snapshot.audio_thumbnail_indicator,
            AudioThumbnailIndicator::MusicNoteIcon
        );
    }

    #[test]
    fn container_icon_kinds_released_db_and_copied_portable_db_migrate_once() {
        use crate::grid_item::ContainerIconKinds as Kinds;
        let partial = Kinds {
            folder: true,
            archive: false,
            pdf_epub: true,
        };
        for (legacy, new, expected) in [
            (Some(serde_json::json!(true)), None, Kinds::ALL),
            (Some(serde_json::json!(false)), None, Kinds::NONE),
            (None, None, Kinds::NONE),
            (Some(serde_json::json!("bad")), None, Kinds::NONE),
            (Some(serde_json::json!(true)), Some(partial), partial),
            (Some(serde_json::json!("bad")), Some(partial), partial),
        ] {
            let source = TempDir::new().unwrap();
            let portable = TempDir::new().unwrap();
            {
                let db = SettingsDb::create_new(source.path()).unwrap();
                let mut original = Settings::default();
                original.grid_cols = 9;
                original
                    .favorites
                    .push(FavoriteEntry::new("kept".into(), PathBuf::from("C:/kept")));
                db.save_full(&original).unwrap();
                let inner = db.inner.lock().unwrap();
                inner
                    .conn
                    .execute(
                        "DELETE FROM settings_kv WHERE key='thumb_container_icon_kinds'",
                        [],
                    )
                    .unwrap();
                if let Some(new) = new {
                    inner.conn.execute("INSERT INTO settings_kv(key,value) VALUES('thumb_container_icon_kinds',?1)", [serde_json::to_string(&new).unwrap()]).unwrap();
                }
                if let Some(legacy) = legacy {
                    inner.conn.execute("INSERT INTO settings_kv(key,value) VALUES('thumb_container_type_icon_only',?1)", [legacy.to_string()]).unwrap();
                }
                inner
                    .conn
                    .execute(
                        "UPDATE schema_meta SET value='5.1.0' WHERE key='app_version'",
                        [],
                    )
                    .unwrap();
            }
            std::fs::copy(
                source.path().join("settings.db"),
                portable.path().join("settings.db"),
            )
            .unwrap();
            for dir in [source.path(), portable.path()] {
                let db = SettingsDb::open(dir).unwrap();
                let loaded = db.load_into_settings().unwrap();
                assert_eq!(loaded.thumb_container_icon_kinds, expected);
                assert_eq!(loaded.grid_cols, 9);
                assert_eq!(loaded.favorites.len(), 1);
                assert_eq!(loaded.favorites[0].name, "kept");
                db.save_full(&loaded).unwrap();
                let count: i64 = db.inner.lock().unwrap().conn.query_row("SELECT count(*) FROM settings_kv WHERE key='thumb_container_type_icon_only'", [], |row| row.get(0)).unwrap();
                assert_eq!(count, 0);
                let mut changed = loaded;
                changed.thumb_container_icon_kinds = partial;
                db.save_full(&changed).unwrap();
                drop(db);
                assert_eq!(
                    SettingsDb::open(dir)
                        .unwrap()
                        .load_into_settings()
                        .unwrap()
                        .thumb_container_icon_kinds,
                    partial
                );
            }
        }
    }

    #[test]
    fn container_icon_kinds_malformed_new_db_value_never_uses_legacy() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        db.save_full(&Settings::default()).unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute(
                    "UPDATE settings_kv SET value='\"bad\"' WHERE key='thumb_container_icon_kinds'",
                    [],
                )
                .unwrap();
            inner.conn.execute("INSERT INTO settings_kv(key,value) VALUES('thumb_container_type_icon_only','true')", []).unwrap();
        }
        assert!(db.load_into_settings().is_err());
    }

    #[test]
    fn same_name_folder_book_released_db_and_copied_portable_db_migrate_once() {
        use crate::same_name_folder_book::{KEY, LEGACY_KEY, SameNameFolderBookPolicy as Policy};
        for (old, expected) in [(true, Policy::PreferBook), (false, Policy::ShowBoth)] {
            let source = TempDir::new().unwrap();
            let portable = TempDir::new().unwrap();
            {
                let db = SettingsDb::create_new(source.path()).unwrap();
                let mut original = Settings::default();
                original.grid_cols = 9;
                original
                    .favorites
                    .push(FavoriteEntry::new("kept".into(), PathBuf::from("C:/kept")));
                db.save_full(&original).unwrap();
                let inner = db.inner.lock().unwrap();
                inner
                    .conn
                    .execute("DELETE FROM settings_kv WHERE key=?1", [KEY])
                    .unwrap();
                inner
                    .conn
                    .execute(
                        "INSERT INTO settings_kv(key,value) VALUES(?1,?2)",
                        params![LEGACY_KEY, old.to_string()],
                    )
                    .unwrap();
                inner
                    .conn
                    .execute(
                        "UPDATE schema_meta SET value='4.5.0' WHERE key='app_version'",
                        [],
                    )
                    .unwrap();
            }
            std::fs::copy(
                source.path().join("settings.db"),
                portable.path().join("settings.db"),
            )
            .unwrap();
            for dir in [source.path(), portable.path()] {
                let db = SettingsDb::open(dir).unwrap();
                let loaded = db.load_into_settings().unwrap();
                assert_eq!(loaded.same_name_folder_book, expected);
                assert_eq!(loaded.grid_cols, 9);
                assert_eq!(loaded.favorites.len(), 1);
                let mut remote = Settings::default();
                db.load_remote_listing_settings(&remote)
                    .unwrap()
                    .apply_to(&mut remote);
                assert_eq!(remote.same_name_folder_book, expected);
                db.save_full(&loaded).unwrap();
                {
                    let inner = db.inner.lock().unwrap();
                    let legacy: i64 = inner
                        .conn
                        .query_row(
                            "SELECT count(*) FROM settings_kv WHERE key=?1",
                            [LEGACY_KEY],
                            |r| r.get(0),
                        )
                        .unwrap();
                    assert_eq!(legacy, 0);
                }
                let mut changed = loaded;
                changed.same_name_folder_book = Policy::PreferFolder;
                db.save_full(&changed).unwrap();
                drop(db);
                assert_eq!(
                    SettingsDb::open(dir)
                        .unwrap()
                        .load_into_settings()
                        .unwrap()
                        .same_name_folder_book,
                    Policy::PreferFolder
                );
            }
        }
    }

    #[test]
    fn same_name_folder_book_unknown_new_value_protects_db_and_remote() {
        use crate::same_name_folder_book::{KEY, LEGACY_KEY};
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        db.save_full(&Settings::default()).unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute(
                    "UPDATE settings_kv SET value='\"future\"' WHERE key=?1",
                    [KEY],
                )
                .unwrap();
            inner
                .conn
                .execute(
                    "INSERT INTO settings_kv(key,value) VALUES(?1,'false')",
                    [LEGACY_KEY],
                )
                .unwrap();
        }
        assert!(matches!(
            db.load_into_settings(),
            Err(SettingsDbError::Incompatible(_))
        ));
        assert!(matches!(
            db.load_remote_listing_settings(&Settings::default()),
            Err(SettingsDbError::Incompatible(_))
        ));
    }

    #[test]
    fn older_reader_classifies_listing_shuffle_as_incompatible() {
        #[derive(serde::Deserialize)]
        enum PreviousSortOrder {
            FileName,
            FileNameDesc,
            Numeric,
            NumericDesc,
            DateAsc,
            DateDesc,
            SizeAsc,
            SizeDesc,
            DurationAsc,
            DurationDesc,
            RatingAsc,
            RatingDesc,
            PageCountAsc,
            PageCountDesc,
        }
        let wire = serde_json::to_string(&crate::settings::SortOrder::Shuffle).unwrap();
        let error = match serde_json::from_str::<PreviousSortOrder>(&wire) {
            Ok(_) => panic!("previous reader must reject listing shuffle"),
            Err(error) => error,
        };
        assert!(matches!(
            classify_settings_deserialization_error(error),
            SettingsDbError::Incompatible(_)
        ));
    }

    #[test]
    fn shuffle_settings_seed_roundtrip_and_remote_overlay_preserve_full_u64() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let settings = Settings {
            sort_order: crate::settings::SortOrder::Shuffle,
            listing_shuffle_seed: u64::MAX,
            ..Default::default()
        };
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.sort_order, settings.sort_order);
        assert_eq!(loaded.listing_shuffle_seed, u64::MAX);
        assert!(loaded.toolbar_sort_shuffle_option_migrated);
        let overlay = db
            .load_remote_listing_settings(&Settings::default())
            .unwrap();
        let mut startup = Settings::default();
        overlay.apply_to(&mut startup);
        assert_eq!(startup.sort_order, crate::settings::SortOrder::Shuffle);
        assert_eq!(startup.listing_shuffle_seed, u64::MAX);
    }

    #[test]
    fn shuffle_missing_seed_defaults_to_zero_and_toolbar_marker_roundtrips() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings
            .toolbar_sort_items
            .retain(|order| *order != crate::settings::SortOrder::Shuffle);
        settings.toolbar_sort_shuffle_option_migrated = false;
        db.save_full(&settings).unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'listing_shuffle_seed'",
                [],
            )
            .unwrap();
        let mut loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.listing_shuffle_seed, 0);
        crate::settings::apply_load_time_migrations(&mut loaded);
        assert_eq!(loaded.toolbar_sort_items, crate::settings::SortOrder::all());
        assert!(loaded.toolbar_sort_shuffle_option_migrated);
        loaded
            .toolbar_sort_items
            .retain(|order| *order != crate::settings::SortOrder::Shuffle);
        db.save_full(&loaded).unwrap();
        let mut restored = db.load_into_settings().unwrap();
        crate::settings::apply_load_time_migrations(&mut restored);
        assert_eq!(restored.toolbar_sort_items, loaded.toolbar_sort_items);
        assert!(restored.toolbar_sort_shuffle_option_migrated);
    }

    #[test]
    fn remote_listing_settings_overlay_reads_every_live_field_only() {
        use crate::settings::{
            ArchiveFileHandling, GridDisplayOrder, GridItemDisplayKind, SortOrder, ThumbAspect,
        };

        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut live = Settings::default();
        live.sort_order = SortOrder::RatingDesc;
        live.rating_sort_unrated_position = crate::rating_sort::RatingSortUnratedPosition::BelowAll;
        live.show_hidden_files = true;
        live.grid_display_order = GridDisplayOrder::from_rows([
            vec![GridItemDisplayKind::Image],
            vec![GridItemDisplayKind::VideoAudio],
            vec![GridItemDisplayKind::Archive],
            vec![GridItemDisplayKind::Folder],
        ]);
        live.archive_file_handling = ArchiveFileHandling::Ignore;
        live.epub_file_handling = crate::settings::EpubFileHandling::Convert;
        live.archive_convert_without_dialog = true;
        live.same_name_folder_book =
            crate::same_name_folder_book::SameNameFolderBookPolicy::ShowBoth;
        live.skip_archive_if_zip_exists = false;
        live.skip_epub_if_pdf_exists = false;
        live.skip_image_if_video_exists = false;
        live.video_thumb_use_sidecar_image = false;
        live.audio_thumbnail_indicator = crate::settings::AudioThumbnailIndicator::Hidden;
        live.skip_duplicate_images = false;
        live.image_ext_priority = vec!["avif".to_owned(), "png".to_owned()];
        live.book_root = Some(PathBuf::from(r"D:\Books"));
        live.folder_thumb_sort = SortOrder::DateDesc;
        live.folder_thumb_depth = 5;
        live.folder_thumb_layout = crate::settings::FolderThumbLayout::Grid4;
        live.book_open_resume = crate::settings::ResumeMode::FromStart;
        live.auto_fullscreen_zip_pdf = true;
        live.auto_fullscreen_image_folders = true;
        live.detached_viewer_open_images_in_window = true;
        live.thumb_aspect = ThumbAspect::Portrait3x4;
        live.thumb_aspect_auto = true;
        db.save_full(&live).unwrap();

        let mut startup_snapshot = Settings::default();
        startup_snapshot.thumb_quality = 17;
        db.load_remote_listing_settings(&startup_snapshot)
            .unwrap()
            .apply_to(&mut startup_snapshot);

        crate::settings::normalize_image_ext_priority(&mut live.image_ext_priority);
        assert_eq!(
            RemoteListingSettings::from_settings(&startup_snapshot),
            RemoteListingSettings::from_settings(&live)
        );
        assert_eq!(startup_snapshot.thumb_quality, 17);
    }

    #[test]
    fn folder_grid_remote_listing_settings_tracks_live_generation_conditions() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let startup = Settings::default();
        let mut live = startup.clone();
        live.book_open_resume = crate::settings::ResumeMode::FromStart;
        live.folder_thumb_layout = crate::settings::FolderThumbLayout::Grid4;
        live.folder_thumb_sort = crate::settings::SortOrder::NumericDesc;
        live.folder_thumb_depth = 5;
        live.book_root = Some(PathBuf::from("D:/Books"));
        live.file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Video);
        db.save_full(&live).unwrap();
        let mut first = startup.clone();
        db.load_remote_listing_settings(&startup)
            .unwrap()
            .apply_to(&mut first);
        assert_eq!(
            RemoteListingSettings::from_settings(&first),
            RemoteListingSettings::from_settings(&live)
        );

        live.book_open_resume = crate::settings::ResumeMode::Resume;
        live.folder_thumb_layout = crate::settings::FolderThumbLayout::Single;
        live.folder_thumb_sort = crate::settings::SortOrder::DateDesc;
        live.folder_thumb_depth = 1;
        live.book_root = None;
        live.file_type_visibility = Default::default();
        db.save_full(&live).unwrap();
        let mut next = startup.clone();
        db.load_remote_listing_settings(&startup)
            .unwrap()
            .apply_to(&mut next);
        assert_eq!(
            RemoteListingSettings::from_settings(&next),
            RemoteListingSettings::from_settings(&live)
        );
        assert_eq!(
            first.folder_thumb_layout,
            crate::settings::FolderThumbLayout::Grid4
        );
        assert_eq!(first.folder_thumb_depth, 5);
        assert_ne!(first.book_open_resume, next.book_open_resume);
        assert_ne!(first.book_root, next.book_root);
        assert_ne!(first.file_type_visibility, next.file_type_visibility);
    }

    #[test]
    fn image_ext_priority_remote_overlay_completes_old_lists_without_writing() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let original = vec!["MOS".into(), "custom".into(), "png".into()];
        let old = Settings {
            image_ext_priority: original.clone(),
            ..Settings::default()
        };
        db.save_full(&old).unwrap();
        let mut mirror = Settings::default();
        db.load_remote_listing_settings(&mirror)
            .unwrap()
            .apply_to(&mut mirror);
        assert_eq!(&mirror.image_ext_priority[..original.len()], original);
        assert_eq!(
            mirror.image_ext_priority.len(),
            crate::settings::default_image_ext_priority().len() + 1
        );
        assert!(
            !mirror
                .image_ext_priority
                .iter()
                .any(|extension| extension == "mos")
        );
        assert_eq!(
            db.load_into_settings().unwrap().image_ext_priority,
            original
        );
    }

    #[test]
    fn remote_listing_settings_uses_startup_fallback_for_missing_old_key() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        db.save_full(&Settings::default()).unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'video_thumb_use_sidecar_image'",
                [],
            )
            .unwrap();
        let mut startup_snapshot = Settings::default();
        startup_snapshot.video_thumb_use_sidecar_image = false;

        db.load_remote_listing_settings(&startup_snapshot)
            .unwrap()
            .apply_to(&mut startup_snapshot);

        assert!(!startup_snapshot.video_thumb_use_sidecar_image);
    }

    #[test]
    fn ref_board_hotkeys_db_defaults_roundtrip_and_invalid_values_are_retained() {
        use crate::ref_board::hotkey::{Hotkey, Hotkeys};
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        assert_eq!(
            db.load_into_settings()
                .unwrap()
                .ref_board_hotkeys
                .resolved(),
            Hotkeys::default()
        );
        let mut settings = Settings::default();
        settings
            .ref_board_hotkeys
            .toggle_display
            .set("F13".parse().unwrap());
        settings.ref_board_hotkeys.toggle_display.enabled = true;
        db.save_full(&settings).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().ref_board_hotkeys,
            settings.ref_board_hotkeys
        );
        let mut raw = serde_json::to_value(&settings.ref_board_hotkeys).unwrap();
        raw["menu"]["key"] = serde_json::json!("F12");
        let raw_text = raw.to_string();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "UPDATE settings_kv SET value = ?1 WHERE key = 'ref_board_hotkeys'",
                [&raw_text],
            )
            .unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.ref_board_hotkeys.resolved().menu, Hotkey::None);
        assert_eq!(
            loaded.ref_board_hotkeys.resolved().toggle_display,
            "F13".parse().unwrap()
        );
        assert_eq!(
            serde_json::to_value(&loaded.ref_board_hotkeys).unwrap(),
            raw
        );
        // Even an unrelated subsequent save retains the invalid original value.
        db.save_full(&loaded).unwrap();
        let saved: String = db
            .inner
            .lock()
            .unwrap()
            .conn
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'ref_board_hotkeys'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&saved).unwrap(),
            raw
        );
        let legacy = serde_json::json!({"menu":"Ctrl+Shift+Alt+Z", "toggle_display":"none", "toggle_mode":{"broken":true}});
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "UPDATE settings_kv SET value=?1 WHERE key='ref_board_hotkeys'",
                [legacy.to_string()],
            )
            .unwrap();
        let legacy = db.load_into_settings().unwrap().ref_board_hotkeys;
        assert!(legacy.menu.enabled);
        assert_eq!(legacy.resolved().menu.to_string(), "Ctrl+Shift+Alt+Z");
        assert!(!legacy.toggle_display.enabled);
        assert_eq!(
            legacy.toggle_display.effective().to_string(),
            "Ctrl+Shift+Alt+X"
        );
        assert_eq!(
            legacy.toggle_mode,
            crate::ref_board::hotkey_preferences::RefBoardHotkeys::default().toggle_mode
        );
    }

    #[test]
    fn auto_view_trim_default_kv_roundtrip_and_missing_key_are_off() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        for enabled in [true, false] {
            let settings = Settings {
                auto_view_trim_default_enabled: enabled,
                ..Settings::default()
            };
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings()
                    .unwrap()
                    .auto_view_trim_default_enabled,
                enabled
            );
            assert_eq!(
                db.load_remote_reading_settings(&Settings::default())
                    .unwrap()
                    .auto_view_trim_default_enabled,
                enabled
            );
        }
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'auto_view_trim_default_enabled'",
                [],
            )
            .unwrap();
        assert!(
            !db.load_into_settings()
                .unwrap()
                .auto_view_trim_default_enabled
        );
        let fallback = Settings {
            auto_view_trim_default_enabled: true,
            ..Settings::default()
        };
        assert!(
            !db.load_remote_reading_settings(&fallback)
                .unwrap()
                .auto_view_trim_default_enabled
        );
    }

    #[test]
    fn browser870_remote_reading_settings_tracks_live_output_root_and_default() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut live = Settings {
            browser_view_output_dir: Some(PathBuf::from("C:/browser-old")),
            ..Default::default()
        };
        db.save_full(&live).unwrap();
        let fallback = live.clone();
        for output in [Some(PathBuf::from("D:/browser-new")), None] {
            live.browser_view_output_dir = output.clone();
            db.save_browser_integration(false, &output).unwrap();
            assert_eq!(
                db.load_remote_reading_settings(&fallback)
                    .unwrap()
                    .browser_view_output_dir,
                output
            );
        }
    }

    #[test]
    fn remote_reading_settings_are_live_and_keep_missing_old_key_defaults() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut live = Settings::default();
        live.default_spread_mode = crate::settings::SpreadMode::RtlCover;
        live.apply_default_spread_to_plain_folders = true;
        live.default_reading_flow = crate::settings::ReadingFlow::Horizontal;
        live.default_reading_direction = crate::settings::ReadingDirection::Rtl;
        live.final_cover_spread_enabled = false;
        live.auto_view_trim_default_enabled = true;
        live.margin_fit_enabled = true;
        live.fullscreen_fit_mode = crate::settings::FullscreenFitMode::MarginFit;
        live.singleton_spread_first_enabled = true;
        live.singleton_spread_last_enabled = true;
        live.spread_page_gap_px = 19;
        db.save_full(&live).unwrap();

        let mut fallback = Settings::default();
        fallback.default_spread_mode = crate::settings::SpreadMode::Ltr;
        fallback.default_reading_direction = crate::settings::ReadingDirection::Ltr;
        fallback.final_cover_spread_enabled = true;
        fallback.singleton_spread_first_enabled = false;
        fallback.singleton_spread_last_enabled = false;
        fallback.spread_page_gap_px = 3;
        assert_eq!(
            db.load_remote_reading_settings(&fallback).unwrap(),
            RemoteReadingSettings::from_settings(&live)
        );

        db.inner
            .lock()
            .unwrap()
            .conn
            .execute_batch(
                "DELETE FROM settings_kv WHERE key = 'final_cover_spread_enabled';
                 DELETE FROM settings_kv WHERE key = 'singleton_spread_last_enabled';",
            )
            .unwrap();
        assert!(db.load_remote_reading_settings(&fallback).is_err());
    }

    #[test]
    fn singleton_endpoint_bootstrap_and_released_value_migration() {
        for legacy in [Some(true), Some(false), None] {
            let db = SettingsDb::open_in_memory_for_test().unwrap();
            db.save_full(&Settings::default()).unwrap();
            {
                let inner = db.inner.lock().unwrap();
                assert!(singleton_endpoint_marker_present(&inner.conn).unwrap());
                assert_eq!(
                    read_singleton_endpoint_settings(&inner.conn).unwrap(),
                    crate::settings::SingletonSpreadEndpointSettings::default()
                );
                inner
                    .conn
                    .execute(
                        "DELETE FROM schema_meta WHERE key = ?1",
                        params![SINGLETON_ENDPOINT_MIGRATION_META_KEY],
                    )
                    .unwrap();
                inner.conn.execute(
                    "DELETE FROM settings_kv WHERE key IN ('singleton_spread_first_enabled', 'singleton_spread_last_enabled', 'singleton_spread_placement_enabled')",
                    [],
                ).unwrap();
                if let Some(value) = legacy {
                    inner.conn.execute(
                        "INSERT INTO settings_kv(key, value) VALUES ('singleton_spread_placement_enabled', ?1)",
                        [serde_json::to_string(&value).unwrap()],
                    ).unwrap();
                }
                // One new key without the marker is explicitly incomplete.
                inner.conn.execute(
                    "INSERT INTO settings_kv(key, value) VALUES ('singleton_spread_first_enabled', 'false')",
                    [],
                ).unwrap();
                assert_eq!(
                    read_singleton_endpoint_settings(&inner.conn).unwrap(),
                    crate::settings::SingletonSpreadEndpointSettings::from(legacy.unwrap_or(false))
                );
            }
            assert!(matches!(
                db.save_full(&Settings::default()),
                Err(SettingsDbError::SaveSuppressed)
            ));
            let loaded = db.load_into_settings().unwrap();
            assert_eq!(
                loaded.singleton_spread_first_enabled,
                legacy.unwrap_or(false)
            );
            assert_eq!(
                loaded.singleton_spread_last_enabled,
                legacy.unwrap_or(false)
            );
            assert_eq!(
                db.load_remote_reading_settings(&Settings::default())
                    .unwrap()
                    .singleton_spread_last_enabled,
                legacy.unwrap_or(false)
            );
            db.save_full(&loaded).unwrap();
        }
    }

    #[test]
    fn singleton_endpoint_failed_migration_projects_old_then_retries_and_backup_recovers() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute(
                    "DELETE FROM schema_meta WHERE key = ?1",
                    params![SINGLETON_ENDPOINT_MIGRATION_META_KEY],
                )
                .unwrap();
            inner.conn.execute(
                "INSERT INTO settings_kv(key, value) VALUES ('singleton_spread_placement_enabled', 'true')",
                [],
            ).unwrap();
            inner
                .conn
                .execute_batch(
                    "CREATE TRIGGER fail_singleton_endpoint BEFORE UPDATE ON settings_kv
                 WHEN NEW.key = 'singleton_spread_last_enabled'
                 BEGIN SELECT RAISE(ABORT, 'injected migration failure'); END;",
                )
                .unwrap();
        }
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.singleton_spread_first_enabled && loaded.singleton_spread_last_enabled);
        assert!(matches!(
            db.save_full(&loaded),
            Err(SettingsDbError::SaveSuppressed)
        ));
        {
            let inner = db.inner.lock().unwrap();
            assert!(!singleton_endpoint_marker_present(&inner.conn).unwrap());
            inner
                .conn
                .execute_batch("DROP TRIGGER fail_singleton_endpoint")
                .unwrap();
        }
        let backup = dir.path().join("settings.db.bak1");
        db.backup_to(&backup).unwrap();
        let recovered_dir = TempDir::new().unwrap();
        std::fs::copy(&backup, recovered_dir.path().join("settings.db")).unwrap();
        let recovered = SettingsDb::open(recovered_dir.path()).unwrap();
        let recovered_settings = recovered.load_into_settings().unwrap();
        assert!(recovered_settings.singleton_spread_first_enabled);
        assert!(recovered_settings.singleton_spread_last_enabled);
        assert!(singleton_endpoint_marker_present(&recovered.inner.lock().unwrap().conn).unwrap());
        let retried = db.load_into_settings().unwrap();
        assert!(retried.singleton_spread_first_enabled && retried.singleton_spread_last_enabled);
        db.save_full(&retried).unwrap();
    }

    #[test]
    fn roundtrip_populated_settings() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let original = sample_settings();
        db.save_full(&original).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_settings_eq(&original, &loaded);
        assert_eq!(loaded.ui_scale_factor, 1.5);

        assert_eq!(
            loaded.grid_click_selection_mode,
            crate::settings::GridClickSelectionMode::Explorer
        );
        assert!(loaded.grid_open_selected_item_on_click);
        assert!(loaded.grid_cursor_wrap);
        assert!(loaded.fullscreen_manual_nav_wrap);
        let video_slot = loaded.video_preset_slots.slots[0]
            .as_ref()
            .expect("video preset slot restored from settings_kv");
        assert_eq!(video_slot.name, "Warm");
        assert_eq!(video_slot.adjustments.brightness, 12.0);
        assert_eq!(video_slot.adjustments.temperature, 24.0);
    }

    #[test]
    fn adjustment_render_settings_are_read_from_each_committed_snapshot() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        let favorite = FavoriteEntry {
            id: Uuid::new_v4(),
            name: "nested".to_owned(),
            path: PathBuf::from(r"C:\Pictures\nested"),
            auto_index_structure: false,
            auto_index_metadata: false,
            auto_index_thumbs: false,
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
            auto_index_similar: false,
            cover_auto_crop: FavoriteCoverAutoCropPreference::FollowGlobal,
        };
        settings.favorites = vec![favorite.clone()];
        settings.global_preset.brightness = 11.0;
        settings.conceal_type = crate::conceal::ConcealType::BlackFill;
        settings.conceal_fill_opacity_percent = 73;
        settings.erase_inpaint_mono_tolerance = 9;
        settings.raw_brightness = crate::raw::RawBrightness::MatchPreview;
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".to_owned());
        db.save_full(&settings).unwrap();

        let first = db.load_adjustment_render_settings().unwrap();
        assert_eq!(first.file_type_visibility, settings.file_type_visibility);
        assert_eq!(first.favorites.len(), 1);
        assert_eq!(first.favorites[0].id, favorite.id);
        assert_eq!(first.favorites[0].path, favorite.path);
        assert_eq!(first.global_preset.brightness, 11.0);
        assert_eq!(first.erase_inpaint_mono_tolerance, 9);
        assert_eq!(
            first.raw_brightness,
            crate::raw::RawBrightness::MatchPreview
        );
        assert_eq!(first.creative_luts, settings.creative_luts);
        assert_eq!(
            first.conceal_preset,
            crate::conceal::ConcealPreset::from_settings(&settings)
        );

        settings.favorites.clear();
        settings.global_preset.brightness = 37.0;
        settings.creative_luts.clear();
        settings.conceal_type = crate::conceal::ConcealType::Blur;
        settings.conceal_blur_radius_px = 41.0;
        settings.erase_inpaint_mono_tolerance = 27;
        settings.raw_brightness = crate::raw::RawBrightness::None;
        settings.file_type_visibility.excluded_extensions.clear();
        db.save_full(&settings).unwrap();

        let second = db.load_adjustment_render_settings().unwrap();
        assert_eq!(second.file_type_visibility, settings.file_type_visibility);
        assert!(second.favorites.is_empty());
        assert_eq!(second.global_preset.brightness, 37.0);
        assert_eq!(second.erase_inpaint_mono_tolerance, 27);
        assert_eq!(second.raw_brightness, crate::raw::RawBrightness::None);
        assert!(second.creative_luts.is_empty());
        assert_eq!(
            second.conceal_preset,
            crate::conceal::ConcealPreset::from_settings(&settings)
        );
    }

    #[test]
    fn progress_style_db_roundtrip_and_unknown_normalization() {
        use crate::settings::FullscreenProgressStyle as Style;
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        for &style in Style::all() {
            settings.fullscreen_progress_style = style;
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().fullscreen_progress_style,
                style
            );
        }
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "UPDATE settings_kv SET value = ?1 WHERE key = 'fullscreen_progress_style'",
                [r#""FutureStyle""#],
            )
            .unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().fullscreen_progress_style,
            Style::Standard
        );
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'fullscreen_progress_style'",
                [],
            )
            .unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().fullscreen_progress_style,
            Style::Standard
        );
    }

    #[test]
    fn label_margin_settings_db_roundtrip_and_legacy_color_stays_independent() {
        use crate::settings::FullscreenSeekPageLabelPosition as Position;
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.fullscreen_image_margin_color = [17, 34, 51];
        settings.fullscreen_video_margin_color = [90, 80, 70];
        for &position in Position::all() {
            settings.fullscreen_seek_page_label_position = position;
            db.save_full(&settings).unwrap();
            let loaded = db.load_into_settings().unwrap();
            assert_eq!(loaded.fullscreen_seek_page_label_position, position);
            assert_eq!(loaded.fullscreen_image_margin_color, [17, 34, 51]);
            assert_eq!(loaded.fullscreen_video_margin_color, [90, 80, 70]);
        }
        db.inner.lock().unwrap().conn.execute(
            "DELETE FROM settings_kv WHERE key IN ('fullscreen_video_margin_color', 'fullscreen_seek_page_label_position')",
            [],
        ).unwrap();
        let mut migrated = db.load_into_settings().unwrap();
        assert_eq!(migrated.fullscreen_video_margin_color, [17, 34, 51]);
        assert_eq!(
            migrated.fullscreen_seek_page_label_position,
            Position::FollowBar
        );
        migrated.fullscreen_image_margin_color = [200, 150, 100];
        db.save_full(&migrated).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.fullscreen_image_margin_color, [200, 150, 100]);
        assert_eq!(loaded.fullscreen_video_margin_color, [17, 34, 51]);

        // Even a migrated black must be saved explicitly, rather than derived again later.
        db.inner.lock().unwrap().conn.execute(
            "DELETE FROM settings_kv WHERE key IN ('fullscreen_image_margin_color', 'fullscreen_video_margin_color')",
            [],
        ).unwrap();
        let missing = db.load_into_settings().unwrap();
        assert_eq!(missing.fullscreen_image_margin_color, [0; 3]);
        assert_eq!(missing.fullscreen_video_margin_color, [0; 3]);
        db.inner.lock().unwrap().conn.execute(
            "INSERT INTO settings_kv(key, value) VALUES ('fullscreen_image_margin_color', '[0,0,0]')",
            [],
        ).unwrap();
        let mut migrated_black = db.load_into_settings().unwrap();
        assert_eq!(migrated_black.fullscreen_video_margin_color, [0; 3]);
        migrated_black.fullscreen_image_margin_color = [255; 3];
        db.save_full(&migrated_black).unwrap();
        assert_eq!(
            db.load_into_settings()
                .unwrap()
                .fullscreen_video_margin_color,
            [0; 3]
        );
    }

    #[test]
    fn manga_size_limit_db_roundtrip_and_missing_key_default() {
        use crate::ai::upscale::AiProcessSizeLimit;

        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let default = crate::settings::default_manga_upscale_size_limit();
        assert_eq!(
            db.load_adjustment_render_settings()
                .unwrap()
                .manga_upscale_limit,
            default
        );
        let mut settings = Settings::default();
        for &(long_edge_px, short_edge_px) in crate::settings_transfer::stage1::AI_SIZE_OPTIONS {
            settings.manga_upscale_size_limit = AiProcessSizeLimit {
                long_edge_px,
                short_edge_px,
            };
            db.save_full(&settings).unwrap();
            assert_eq!(
                db.load_into_settings().unwrap().manga_upscale_size_limit,
                settings.manga_upscale_size_limit
            );
            let live = db.load_adjustment_render_settings().unwrap();
            assert_eq!(live.manga_upscale_limit, settings.manga_upscale_size_limit);
            assert_eq!(
                AdjustmentRenderSettings::from_settings(&settings).manga_upscale_limit,
                live.manga_upscale_limit
            );
        }
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'manga_upscale_size_limit'",
                [],
            )
            .unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().manga_upscale_size_limit,
            default
        );
        assert_eq!(
            db.load_adjustment_render_settings()
                .unwrap()
                .manga_upscale_limit,
            default
        );
    }

    #[test]
    fn adjustment_render_settings_default_missing_erase_tone_tolerance() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let loaded = db.load_adjustment_render_settings().unwrap();
        assert_eq!(
            loaded.erase_inpaint_mono_tolerance,
            crate::settings::default_erase_inpaint_mono_tolerance()
        );
    }

    #[test]
    fn idle_prepare_settings_db_roundtrip_and_unknown_range() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.idle_prepare_enabled = false;
        settings.idle_prepare_wait_for_gpu = false;
        settings.idle_prepare_quiet_minutes = 30;
        settings.idle_prepare_while_minimized = false;
        settings.idle_prepare_on_battery = true;
        settings.idle_prepare_min_free_gb = 100;
        let mut favorite = FavoriteEntry::new("fiction".into(), PathBuf::from("Q:/fiction"));
        favorite.idle_prepare_range = IdlePrepareRange::Days90;
        favorite.auto_index_thumbs = true;
        favorite.idle_prepare_auto_tags = true;
        settings.favorites.push(favorite);
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(favorite_entries_equal(
            &settings.favorites,
            &loaded.favorites
        ));
        assert!(!loaded.idle_prepare_enabled);
        assert!(!loaded.idle_prepare_wait_for_gpu);
        assert_eq!(loaded.idle_prepare_quiet_minutes, 30);
        assert!(!loaded.idle_prepare_while_minimized);
        assert!(loaded.idle_prepare_on_battery);
        assert_eq!(loaded.idle_prepare_min_free_gb, 100);
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute("UPDATE favorites SET idle_prepare_range=123", [])
            .unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().favorites[0].idle_prepare_range,
            IdlePrepareRange::Days7
        );
    }

    #[test]
    fn idle_prepare_auto_tags_migration_preserves_existing_range() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        let mut favorite = FavoriteEntry::new("fiction".into(), PathBuf::from("Q:/fiction"));
        favorite.idle_prepare_range = IdlePrepareRange::Days90;
        favorite.auto_index_thumbs = true;
        settings.favorites.push(favorite);
        db.save_full(&settings).unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute(
                    "ALTER TABLE favorites DROP COLUMN idle_prepare_auto_tags",
                    [],
                )
                .unwrap();
            migrate_favorites_table(&inner.conn).unwrap();
        }
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(
            loaded.favorites[0].idle_prepare_range,
            IdlePrepareRange::Days90
        );
        assert!(loaded.favorites[0].auto_index_thumbs);
        assert!(!loaded.favorites[0].idle_prepare_auto_tags);
        let mut changed = loaded;
        changed.favorites[0].idle_prepare_auto_tags = true;
        assert!(!favorite_entries_equal(
            &settings.favorites,
            &changed.favorites
        ));
        db.save_full(&changed).unwrap();
        assert!(db.load_into_settings().unwrap().favorites[0].idle_prepare_auto_tags);
    }

    #[test]
    fn upgrade_1268_keeps_released_steps_first_and_released_values() {
        // The statements run in source order, so this fixes the released order too.
        let source = include_str!("settings_db.rs");
        let start = source.find("fn migrate_favorites_table").unwrap();
        let body = &source[start..start + source[start..].find("\n}").unwrap()];
        let steps = body
            .split("table_has_column(conn, \"favorites\", \"")
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            steps,
            [
                "auto_index_similar",
                "cover_auto_crop",
                "idle_prepare_captions",
                "idle_prepare_auto_tags",
                "idle_prepare_range",
            ]
        );

        // v6.9.0 has the two released columns and no idle_prepare data.
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let db = SettingsDb::create_new(dir).unwrap();
        let mut settings = Settings::default();
        let mut first = FavoriteEntry::new("fiction".into(), PathBuf::from("Q:/fiction"));
        first.auto_index_similar = true;
        first.cover_auto_crop = crate::settings::FavoriteCoverAutoCropPreference::On;
        first.auto_index_metadata = true;
        let second = FavoriteEntry::new("other".into(), PathBuf::from("Q:/other"));
        settings.favorites = vec![first.clone(), second.clone()];
        settings.sort_order = crate::settings::SortOrder::Shuffle;
        settings.listing_shuffle_seed = u64::MAX;
        settings.skip_offline_change_scan = true;
        settings
            .toolbar_sort_items
            .retain(|order| *order != crate::settings::SortOrder::Shuffle);
        db.save_full(&settings).unwrap();
        drop(db);
        let conn = Connection::open(dir.join("settings.db")).unwrap();
        conn.execute_batch(
            "ALTER TABLE favorites DROP COLUMN idle_prepare_range;
             ALTER TABLE favorites DROP COLUMN idle_prepare_auto_tags;
             ALTER TABLE favorites DROP COLUMN idle_prepare_captions;
             DELETE FROM settings_kv WHERE key LIKE 'idle_prepare_%';",
        )
        .unwrap();
        drop(conn);
        for _ in 0..2 {
            let db = SettingsDb::open(dir).unwrap();
            let mut loaded = db.load_into_settings().unwrap();
            crate::settings::apply_load_time_migrations(&mut loaded);
            assert!(favorite_entries_equal(
                &loaded.favorites,
                &[first.clone(), second.clone()]
            ));
            assert_eq!(loaded.sort_order, settings.sort_order);
            assert_eq!(loaded.listing_shuffle_seed, u64::MAX);
            assert!(loaded.skip_offline_change_scan);
            // Shuffle was removed by the user after its migration, so it stays removed.
            assert_eq!(loaded.toolbar_sort_items, settings.toolbar_sort_items);
            assert!(loaded.idle_prepare_enabled);
            db.save_full(&loaded).unwrap();
        }
    }

    #[test]
    fn idle_prepare_caption_column_migration_preserves_older_settings() {
        for released in [false, true] {
            let guard = DataDirOverrideGuard::new();
            let dir = guard.path();
            let db = SettingsDb::create_new(dir).unwrap();
            let mut settings = Settings::default();
            let mut favorite = FavoriteEntry::new("fiction".into(), PathBuf::from("Q:/fiction"));
            favorite.auto_index_thumbs = true;
            if !released {
                favorite.idle_prepare_auto_tags = true;
                favorite.idle_prepare_range = IdlePrepareRange::Days90;
            }
            settings.favorites.push(favorite.clone());
            settings.minimize_to_tray_on_close = true;
            settings.idle_prepare_quiet_minutes = 10;
            db.save_full(&settings).unwrap();
            drop(db);
            let conn = Connection::open(dir.join("settings.db")).unwrap();
            conn.execute_batch("ALTER TABLE favorites DROP COLUMN idle_prepare_captions;")
                .unwrap();
            if released {
                conn.execute_batch("ALTER TABLE favorites DROP COLUMN idle_prepare_auto_tags; ALTER TABLE favorites DROP COLUMN idle_prepare_range; DELETE FROM settings_kv WHERE key LIKE 'idle_prepare_%';").unwrap();
            }
            drop(conn);
            let db = SettingsDb::open(dir).unwrap();
            let mut loaded = db.load_into_settings().unwrap();
            assert!(favorite_entries_equal(&loaded.favorites, &[favorite]));
            assert!(loaded.minimize_to_tray_on_close);
            assert_eq!(
                loaded.idle_prepare_quiet_minutes,
                if released { 3 } else { 10 }
            );
            assert!(!loaded.favorites[0].idle_prepare_captions);
            loaded.favorites[0].idle_prepare_captions = true;
            db.save_full(&loaded).unwrap();
            drop(db);
            let db = SettingsDb::open(dir).unwrap();
            assert!(db.load_into_settings().unwrap().favorites[0].idle_prepare_captions);
        }
    }

    #[test]
    fn idle_prepare_released_schema_and_backup_restore() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let db = SettingsDb::create_new(dir).unwrap();
        let mut settings = Settings::default();
        let favorite = FavoriteEntry::new("fiction".into(), PathBuf::from("Q:/fiction"));
        settings.favorites.push(favorite.clone());
        db.save_full(&settings).unwrap();
        drop(db);
        // Simulate the previous released schema and missing KV keys.
        let conn = Connection::open(dir.join("settings.db")).unwrap();
        conn.execute_batch("ALTER TABLE favorites DROP COLUMN idle_prepare_range; ALTER TABLE favorites DROP COLUMN idle_prepare_auto_tags; ALTER TABLE favorites DROP COLUMN idle_prepare_captions; DELETE FROM settings_kv WHERE key LIKE 'idle_prepare_%';").unwrap();
        drop(conn);
        let outcome = boot_settings_db(dir);
        assert_eq!(outcome.source, BootSource::LoadedExistingDb);
        assert!(favorite_entries_equal(
            &outcome.settings.favorites,
            &[favorite]
        ));
        assert!(outcome.settings.idle_prepare_enabled);
        assert!(outcome.settings.idle_prepare_wait_for_gpu);
        assert!(!outcome.settings.favorites[0].idle_prepare_auto_tags);
        assert!(!outcome.settings.favorites[0].idle_prepare_captions);
        assert_eq!(outcome.settings.idle_prepare_quiet_minutes, 3);
        assert!(outcome.settings.idle_prepare_while_minimized);
        assert!(!outcome.settings.idle_prepare_on_battery);
        assert_eq!(outcome.settings.idle_prepare_min_free_gb, 20);
        let mut updated = outcome.settings.clone();
        updated.favorites[0].idle_prepare_range = IdlePrepareRange::Days30;
        updated.favorites[0].idle_prepare_auto_tags = true;
        updated.favorites[0].idle_prepare_captions = true;
        updated.idle_prepare_wait_for_gpu = false;
        updated.idle_prepare_quiet_minutes = 10;
        let db = outcome.db.as_ref().unwrap();
        db.save_full(&updated).unwrap();
        db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        drop(outcome);
        // Boot caches the open connection. Release it before damaging the
        // disposable fixture, so the second boot exercises restore.
        reset_global_for_test();
        std::fs::remove_file(dir.join("settings.db")).unwrap();
        std::fs::write(dir.join("settings.db"), b"fictional corrupted DB").unwrap();
        let _ = std::fs::remove_file(dir.join("settings.db-wal"));
        let _ = std::fs::remove_file(dir.join("settings.db-shm"));
        let restored = boot_settings_db(dir);
        assert_eq!(restored.source, BootSource::RestoredFromDbBackup);
        assert_eq!(
            restored.settings.favorites[0].idle_prepare_range,
            IdlePrepareRange::Days30
        );
        assert_eq!(restored.settings.idle_prepare_quiet_minutes, 10);
        assert!(restored.settings.favorites[0].idle_prepare_auto_tags);
        assert!(restored.settings.favorites[0].idle_prepare_captions);
        assert!(!restored.settings.idle_prepare_wait_for_gpu);
    }

    #[test]
    fn favorite_cover_auto_crop_db_roundtrip_all_preferences() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.favorites = FavoriteCoverAutoCropPreference::all()
            .iter()
            .enumerate()
            .map(|(index, preference)| {
                let mut favorite = FavoriteEntry::new(
                    format!("favorite{index}"),
                    PathBuf::from(format!("C:/books/{index}")),
                );
                favorite.cover_auto_crop = *preference;
                favorite
            })
            .collect();
        db.save_full(&settings).unwrap();

        let loaded = db.load_into_settings().unwrap();
        assert!(favorite_entries_equal(
            &settings.favorites,
            &loaded.favorites
        ));
        let inner = db.inner.lock().unwrap();
        let mut statement = inner
            .conn
            .prepare("SELECT cover_auto_crop FROM favorites ORDER BY sort_index")
            .unwrap();
        let values = statement
            .query_map([], |row| row.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(values, vec![0, 1, 2]);
    }

    #[test]
    fn favorite_cover_auto_crop_db_unknown_values_follow_global() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        let mut favorite = FavoriteEntry::new("book".into(), PathBuf::from(r"C:\book"));
        favorite.cover_auto_crop = FavoriteCoverAutoCropPreference::On;
        settings.favorites.push(favorite);
        db.save_full(&settings).unwrap();

        for unknown in [-1, 3, i64::MIN, i64::MAX] {
            db.inner
                .lock()
                .unwrap()
                .conn
                .execute("UPDATE favorites SET cover_auto_crop = ?1", [unknown])
                .unwrap();
            let loaded = db.load_into_settings().unwrap();
            assert_eq!(
                loaded.favorites[0].cover_auto_crop,
                FavoriteCoverAutoCropPreference::FollowGlobal,
                "unknown stored value: {unknown}"
            );
        }
    }

    #[test]
    fn favorite_cover_auto_crop_reader_observes_preference_only_changes() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        settings
            .favorites
            .push(FavoriteEntry::new("book".into(), PathBuf::from(r"C:\book")));
        db.save_full(&settings).unwrap();
        let mut reader = SettingsFavoritesReader::open_existing_read_only_at(
            &settings_db_path(dir.path()),
            settings.favorites.clone(),
        )
        .unwrap();
        let mut previous = reader.current().unwrap();

        for preference in [
            FavoriteCoverAutoCropPreference::On,
            FavoriteCoverAutoCropPreference::Off,
            FavoriteCoverAutoCropPreference::FollowGlobal,
        ] {
            settings.favorites[0].cover_auto_crop = preference;
            db.save_full(&settings).unwrap();
            let current = reader.current().unwrap();
            assert!(!Arc::ptr_eq(&previous, &current));
            assert_eq!(current[0].cover_auto_crop, preference);
            db.save_full(&settings).unwrap();
            assert!(Arc::ptr_eq(&current, &reader.current().unwrap()));
            previous = current;
        }
    }

    #[test]
    fn favorites_reader_observes_committed_add_rename_order_and_delete() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        let mut settings = Settings::default();
        let first = FavoriteEntry::new("first".to_owned(), PathBuf::from(r"C:\first"));
        let second = FavoriteEntry::new("second".to_owned(), PathBuf::from(r"C:\second"));
        settings.favorites = vec![first.clone()];
        db.save_full(&settings).unwrap();

        let mut reader = SettingsFavoritesReader::open_existing_read_only_at(
            &settings_db_path(dir.path()),
            settings.favorites.clone(),
        )
        .unwrap();
        assert_eq!(reader.current().unwrap()[0].id, first.id);

        let mut renamed = first.clone();
        renamed.name = "renamed".to_owned();
        settings.favorites = vec![second.clone(), renamed];
        db.save_full(&settings).unwrap();

        let refreshed = reader.current().unwrap();
        assert_eq!(refreshed.len(), 2);
        assert_eq!(refreshed[0].id, second.id);
        assert_eq!(refreshed[1].name, "renamed");

        settings.favorites = vec![second];
        db.save_full(&settings).unwrap();
        let refreshed = reader.current().unwrap();
        assert_eq!(refreshed.len(), 1);
        assert_ne!(refreshed[0].id, first.id);
    }

    #[test]
    fn post_filter_downgrade_stash_roundtrips_through_settings_db() {
        use crate::adjustment::{AdjustParams, PostFilter, PresetSlot};

        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut original = Settings::default();
        original.global_preset.post_filter = PostFilter::UpscaleSharp;
        original.preset_slots.slots[9] = Some(PresetSlot {
            name: "pixel art".to_owned(),
            params: AdjustParams {
                post_filter: PostFilter::UpscalePixelArt,
                ..Default::default()
            },
        });
        db.save_full(&original).unwrap();

        {
            let inner = db.inner.lock().unwrap();
            for key in ["global_preset", "preset_slots"] {
                let value: String = inner
                    .conn
                    .query_row(
                        "SELECT value FROM settings_kv WHERE key = ?1",
                        [key],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert!(
                    !value.contains("upscale_sharp") && !value.contains("upscale_pixel_art"),
                    "v2.11.0-visible {key} JSON must not contain a new enum variant"
                );
            }
        }

        let mut loaded = db.load_into_settings().unwrap();
        crate::settings::apply_load_time_migrations(&mut loaded);
        assert_eq!(loaded.global_preset.post_filter, PostFilter::UpscaleSharp);
        assert_eq!(
            loaded.preset_slots.slots[9]
                .as_ref()
                .unwrap()
                .params
                .post_filter,
            PostFilter::UpscalePixelArt
        );
    }

    #[test]
    fn media_location_settings_load_v411_missing_keys_and_roundtrip() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let original = Settings {
            startup_folder_mode: crate::settings::StartupFolderMode::Specific,
            startup_folder_path: Some(PathBuf::from("D:/chosen")),
            show_location_desktop: false,
            show_location_pictures: false,
            show_location_downloads: false,
            show_location_videos: false,
            show_location_music: false,
            ..Settings::default()
        };
        db.save_full(&original).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(!loaded.show_location_videos && !loaded.show_location_music);
        // v4.11.0 stores the same settings_kv schema without these two new keys.
        db.inner.lock().unwrap().conn.execute(
            "DELETE FROM settings_kv WHERE key IN ('show_location_videos', 'show_location_music')",
            [],
        ).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.show_location_videos && loaded.show_location_music);
        assert!(
            !loaded.show_location_desktop
                && !loaded.show_location_pictures
                && !loaded.show_location_downloads
        );
        assert_eq!(loaded.startup_folder_mode, original.startup_folder_mode);
        assert_eq!(loaded.startup_folder_path, original.startup_folder_path);
    }

    #[test]
    fn missing_grid_display_order_uses_additive_settings_default() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        db.save_full(&Settings::default()).unwrap();
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute(
                    "DELETE FROM settings_kv WHERE key = 'grid_display_order'",
                    [],
                )
                .unwrap();
        }
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(
            loaded.grid_display_order,
            crate::settings::GridDisplayOrder::default()
        );
    }

    #[test]
    fn missing_touch_chrome_learned_flags_do_not_quarantine() {
        let guard = DataDirOverrideGuard::new();
        let db = SettingsDb::create_new(guard.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        drop(db);
        let conn = Connection::open(guard.path().join("settings.db")).unwrap();
        for key in ["touch_still_chrome_learned", "touch_video_chrome_learned"] {
            conn.execute("DELETE FROM settings_kv WHERE key = ?1", [key])
                .unwrap();
        }
        drop(conn);

        let outcome = boot_settings_db(guard.path());
        assert_eq!(outcome.source, BootSource::LoadedExistingDb);
        assert!(!outcome.settings.touch_still_chrome_learned);
        assert!(!outcome.settings.touch_video_chrome_learned);
        assert!(
            !std::fs::read_dir(guard.path())
                .unwrap()
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().contains(".corrupted-"))
        );
    }

    #[test]
    fn favorite_cover_auto_crop_released_table_migrates_without_quarantine() {
        let guard = DataDirOverrideGuard::new();
        let db = SettingsDb::create_new(guard.path()).unwrap();
        let mut settings = Settings::default();
        let mut favorite = FavoriteEntry::new(
            "既存のお気に入り".to_owned(),
            PathBuf::from(r"C:\Pictures\old"),
        );
        favorite.auto_index_structure = true;
        favorite.auto_index_metadata = true;
        favorite.auto_index_thumbs = true;
        favorite.auto_index_similar = true;
        settings.favorites.push(favorite.clone());
        db.save_full(&settings).unwrap();
        drop(db);

        // 自動切り出し列のないリリース済みの表を再現し、元の行を保持して移行する。
        let conn = Connection::open(guard.path().join("settings.db")).unwrap();
        conn.execute_batch(
            "ALTER TABLE favorites RENAME TO favorites_legacy;
             DROP INDEX favorites_sort;
             CREATE TABLE favorites (
                id                    BLOB PRIMARY KEY,
                name                  TEXT NOT NULL,
                path                  TEXT NOT NULL,
                sort_index            INTEGER NOT NULL,
                auto_index_structure  INTEGER NOT NULL DEFAULT 0,
                auto_index_metadata   INTEGER NOT NULL DEFAULT 0,
                auto_index_thumbs     INTEGER NOT NULL DEFAULT 0,
                auto_index_similar    INTEGER NOT NULL DEFAULT 0
             );
             INSERT INTO favorites
                (id, name, path, sort_index, auto_index_structure,
                 auto_index_metadata, auto_index_thumbs, auto_index_similar)
             SELECT id, name, path, sort_index, auto_index_structure,
                    auto_index_metadata, auto_index_thumbs, auto_index_similar
             FROM favorites_legacy;
             DROP TABLE favorites_legacy;",
        )
        .unwrap();
        drop(conn);

        let outcome = boot_settings_db(guard.path());
        assert_eq!(outcome.source, BootSource::LoadedExistingDb);
        let db = outcome.db.as_ref().unwrap();
        assert!(favorite_entries_equal(
            &outcome.settings.favorites,
            std::slice::from_ref(&favorite)
        ));
        let inner = db.inner.lock().unwrap();
        assert_eq!(
            inner
                .conn
                .query_row("SELECT cover_auto_crop FROM favorites", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        // 再適用しても列の追加を繰り返さない。
        migrate_favorites_table(&inner.conn).unwrap();
        assert!(
            !std::fs::read_dir(guard.path())
                .unwrap()
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().contains(".corrupted-"))
        );
    }

    #[test]
    fn released_favorites_table_without_similar_flag_migrates_without_quarantine() {
        let guard = DataDirOverrideGuard::new();
        let db = SettingsDb::create_new(guard.path()).unwrap();
        let mut settings = Settings::default();
        let mut favorite = FavoriteEntry::new(
            "既存のお気に入り".to_owned(),
            PathBuf::from(r"C:\Pictures\old"),
        );
        favorite.auto_index_structure = true;
        favorite.auto_index_metadata = true;
        favorite.auto_index_similar = true;
        settings.favorites.push(favorite);
        db.save_full(&settings).unwrap();
        drop(db);

        // リリース済みの旧 favorites schema を実ファイル上に再現する。
        let conn = Connection::open(guard.path().join("settings.db")).unwrap();
        conn.execute_batch(
            "ALTER TABLE favorites RENAME TO favorites_legacy;
             DROP INDEX favorites_sort;
             CREATE TABLE favorites (
                id                    BLOB PRIMARY KEY,
                name                  TEXT NOT NULL,
                path                  TEXT NOT NULL,
                sort_index            INTEGER NOT NULL,
                auto_index_structure  INTEGER NOT NULL DEFAULT 0,
                auto_index_metadata   INTEGER NOT NULL DEFAULT 0,
                auto_index_thumbs     INTEGER NOT NULL DEFAULT 0
             );
             INSERT INTO favorites
                (id, name, path, sort_index, auto_index_structure,
                 auto_index_metadata, auto_index_thumbs)
             SELECT id, name, path, sort_index, auto_index_structure,
                    auto_index_metadata, auto_index_thumbs
             FROM favorites_legacy;
             DROP TABLE favorites_legacy;",
        )
        .unwrap();
        drop(conn);

        let outcome = boot_settings_db(guard.path());
        assert_eq!(outcome.source, BootSource::LoadedExistingDb);
        assert!(outcome.db.is_some());
        assert_eq!(outcome.settings.favorites.len(), 1);
        let loaded = &outcome.settings.favorites[0];
        assert!(loaded.auto_index_structure);
        assert!(loaded.auto_index_metadata);
        assert!(!loaded.auto_index_similar);
        assert_eq!(
            loaded.cover_auto_crop,
            FavoriteCoverAutoCropPreference::FollowGlobal
        );
        assert!(
            !std::fs::read_dir(guard.path())
                .unwrap()
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().contains(".corrupted-"))
        );
    }

    #[test]
    fn touch_chrome_learned_flags_roundtrip_independently() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.touch_still_chrome_learned = true;
        db.save_full(&settings).unwrap();

        let loaded = db.load_into_settings().unwrap();
        assert!(loaded.touch_still_chrome_learned);
        assert!(!loaded.touch_video_chrome_learned);

        settings.touch_still_chrome_learned = false;
        settings.touch_video_chrome_learned = true;
        db.save_full(&settings).unwrap();

        let loaded = db.load_into_settings().unwrap();
        assert!(!loaded.touch_still_chrome_learned);
        assert!(loaded.touch_video_chrome_learned);
    }

    #[test]
    fn migrates_legacy_tags_table_to_tag_key_and_shortcut_columns() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE tags (
                id          BLOB PRIMARY KEY,
                name        TEXT NOT NULL,
                sort_index  INTEGER NOT NULL
             );
             CREATE INDEX tags_sort ON tags(sort_index);",
        )
        .unwrap();
        let keep_id = Uuid::new_v4();
        let dup_id = Uuid::new_v4();
        conn.execute(
            "INSERT INTO tags (id, name, sort_index) VALUES (?1, ?2, ?3)",
            params![keep_id.as_bytes().as_slice(), "#ＦＡＴＥ", 0_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tags (id, name, sort_index) VALUES (?1, ?2, ?3)",
            params![dup_id.as_bytes().as_slice(), "fate", 1_i64],
        )
        .unwrap();

        init_schema(&conn).unwrap();
        assert!(table_has_column(&conn, "tags", "tag_key").unwrap());
        assert!(table_has_column(&conn, "tags", "show_shortcut").unwrap());

        let tags = read_tags(&conn).unwrap();
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].id, keep_id, "first sort_index row should win");
        assert_eq!(tags[0].name, "FATE");
        assert_eq!(tags[0].tag_key, "fate");
        assert!(tags[0].show_shortcut);
    }

    #[test]
    fn roundtrip_via_disk_file() {
        let dir = TempDir::new().unwrap();
        let original = sample_settings();
        {
            // 初回は bootstrap なので `create_new` (= CREATE フラグあり)。
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&original).unwrap();
        }
        // 再 open して同一性を確認 (= WAL の checkpoint も含めて永続化されているか)。
        // ここは `open` (= CREATE なし) で十分 (= 既に file 存在)。
        let db2 = SettingsDb::open(dir.path()).unwrap();
        let loaded = db2.load_into_settings().unwrap();
        assert_settings_eq(&original, &loaded);
    }

    #[test]
    fn open_existing_fails_when_main_missing() {
        // Codex P2 v3 (2026-05-13): family が見える / 見えないに関わらず、main DB が
        // 存在しない状態で `SettingsDb::open()` を呼んでも **空の DB を作って成功させない**。
        // 必ず Transient で失敗し、上層の save 抑止経路に届くこと。
        // 2026-05-17: DataDirOverrideGuard で TEST_OVERRIDE を立てて log_diag が
        // data_dir::default() の panic ガードに当たらないようにする。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let err = match SettingsDb::open(dir) {
            Ok(_) => panic!("open() should not create a new DB when main is missing"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Transient(_)),
            "expected Transient (file missing), got: {err:?}"
        );
        // 副作用として settings.db を物理的に作っていないことを確認 (= CREATE フラグなし)。
        assert!(!dir.join("settings.db").exists());
    }

    #[test]
    fn create_new_creates_missing_db() {
        // `create_new` は CREATE フラグ付きなので、最初に呼んだときに DB を作る。
        // 続いて save_full を実行することで bootstrap_complete marker が書かれ、
        // 後続の `open` (= RequireExisting) が成功するようになる。
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        assert!(dir.path().join("settings.db").exists());
        let _db2 = SettingsDb::open(dir.path()).unwrap();
    }

    #[test]
    fn favorites_order_preserved() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut s = Settings::default();
        s.favorites = (0..5)
            .map(|i| FavoriteEntry::new(format!("name{i}"), PathBuf::from(format!("C:\\p{i}"))))
            .collect();
        db.save_full(&s).unwrap();
        let loaded = db.load_into_settings().unwrap();
        let names: Vec<&str> = loaded.favorites.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["name0", "name1", "name2", "name3", "name4"]);
    }

    #[test]
    fn vst3_plugins_chain_index_unique() {
        // chain_index UNIQUE 制約が効いているか直接 SQL で確認。
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let inner = db.inner.lock().unwrap();
        let r = inner.conn.execute(
            "INSERT INTO vst3_plugins (plugin_path, chain_index) VALUES ('a', 0)",
            [],
        );
        assert!(r.is_ok());
        let r2 = inner.conn.execute(
            "INSERT INTO vst3_plugins (plugin_path, chain_index) VALUES ('b', 0)",
            [],
        );
        assert!(r2.is_err(), "duplicate chain_index should fail");
    }

    /// `vst3_plugins` に「sentinel」行を直挿入する。次に `save_full` が `DELETE+INSERT`
    /// を走らせれば消える。未変更 skip が効けば残る。これで「2 回目の save_full が VST3
    /// テーブルを実際に書き直したか」を観測する。
    fn inject_vst3_sentinel(db: &SettingsDb) {
        let inner = db.inner.lock().unwrap();
        inner
            .conn
            .execute(
                "INSERT INTO vst3_plugins (plugin_path, chain_index)
                 VALUES ('___sentinel___', 9999)",
                [],
            )
            .unwrap();
    }

    fn sentinel_present(db: &SettingsDb) -> bool {
        let inner = db.inner.lock().unwrap();
        let count: i64 = inner
            .conn
            .query_row(
                "SELECT COUNT(*) FROM vst3_plugins WHERE plugin_path = '___sentinel___'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        count > 0
    }

    #[test]
    fn vst3_skip_on_unchanged_save() {
        // 同じ Settings を 2 回保存したとき、2 回目は直近保存した中身と一致するので
        // DELETE+INSERT がスキップされる。sentinel 行を入れて生き残るか確認する。
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let s = sample_settings();
        db.save_full(&s).unwrap();
        inject_vst3_sentinel(&db);
        assert!(sentinel_present(&db));
        db.save_full(&s).unwrap();
        assert!(
            sentinel_present(&db),
            "sentinel must survive: hash skip should have prevented DELETE+INSERT"
        );
    }

    #[test]
    fn vst3_skip_invalidated_on_change() {
        // VST3 内容が変わったら DELETE+INSERT が走り、sentinel は消える。
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut s = sample_settings();
        db.save_full(&s).unwrap();
        inject_vst3_sentinel(&db);
        assert!(sentinel_present(&db));
        // bypass を反転して 2 回目を保存する → 未変更でなくなる → DELETE+INSERT
        s.vst3_plugins[0].bypass = !s.vst3_plugins[0].bypass;
        db.save_full(&s).unwrap();
        assert!(
            !sentinel_present(&db),
            "sentinel must be gone: content changed should trigger DELETE+INSERT"
        );
    }

    /// state chunk の**中身**が変わったときも DELETE+INSERT が走ること。
    ///
    /// v3.3.1 で dirty 判定を内容 hash から共有 `Arc` の同一性比較へ変えた。
    /// 同一性だけを見て内容比較の fallback を落とすと、**別の `Arc` に差し替えられた
    /// 新しい state が保存されない**方向には倒れない (別 `Arc` = 変更ありと判定される)
    /// が、逆に「同じ長さの別内容」を取りこぼす実装へ後退しないことをここで固定する。
    #[test]
    fn vst3_state_content_change_forces_rewrite() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut s = sample_settings();
        s.vst3_plugins[0].state = Some(std::sync::Arc::from("AAAA"));
        db.save_full(&s).unwrap();
        inject_vst3_sentinel(&db);
        assert!(sentinel_present(&db));

        // 長さは同じで中身だけ違う state に差し替える。
        s.vst3_plugins[0].state = Some(std::sync::Arc::from("BBBB"));
        db.save_full(&s).unwrap();
        assert!(
            !sentinel_present(&db),
            "state の中身が変われば DELETE+INSERT が走らなければならない"
        );

        let loaded = read_vst3_plugins(&db.inner.lock().unwrap().conn).unwrap();
        assert_eq!(loaded[0].state.as_deref(), Some("BBBB"));
    }

    /// 同じ内容で確保し直しただけの `Arc` は「未変更」として扱うこと。
    ///
    /// `Arc::ptr_eq` だけで判定すると、`merge_from` などで entry を作り直した直後の
    /// 保存が毎回 32MB の DELETE+INSERT を走らせてしまう。内容比較の fallback が
    /// 効いていることを sentinel で観測する。
    #[test]
    fn vst3_reallocated_identical_state_is_not_a_change() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut s = sample_settings();
        db.save_full(&s).unwrap();
        inject_vst3_sentinel(&db);
        assert!(sentinel_present(&db));

        // 中身は同じだが別確保の Arc に差し替える (= ptr_eq は false になる)。
        let same_text = s.vst3_plugins[0].state.as_deref().unwrap().to_string();
        let reallocated: std::sync::Arc<str> = std::sync::Arc::from(same_text.as_str());
        assert!(!std::sync::Arc::ptr_eq(
            s.vst3_plugins[0].state.as_ref().unwrap(),
            &reallocated
        ));
        s.vst3_plugins[0].state = Some(reallocated);

        db.save_full(&s).unwrap();
        assert!(
            sentinel_present(&db),
            "中身が同じなら確保し直しただけで書き直してはいけない"
        );
    }

    /// `strip_vst3_payload_before_kv` が `settings_kv` の内容も往復も変えないこと。
    ///
    /// この関数は「`extract_complex_fields` がどうせ捨てる」ことを根拠に
    /// `Value` 構築前へ前倒ししただけなので、**捨てる側が対象キーを持たなくなったら
    /// 意味が変わる**。settings_kv に VST3 のキーが出ないことと、VST3 の行自体は
    /// 従来どおり往復することを同時に固定する。
    #[test]
    fn vst3_payload_never_reaches_settings_kv_but_still_round_trips() {
        // strip の前提: この 2 キーは complex 側が引き取る。ここが外れたら
        // strip は「捨てられる値を先に外す」ではなく「保存すべき値を落とす」になる。
        assert!(COMPLEX_FIELDS.contains(&"vst3_plugins"));
        assert!(COMPLEX_FIELDS.contains(&"vst3_chain_slots"));

        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let s = sample_settings();
        db.save_full(&s).unwrap();

        let inner = db.inner.lock().unwrap();
        for key in ["vst3_plugins", "vst3_chain_slots"] {
            let count: i64 = inner
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM settings_kv WHERE key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 0, "{key} は settings_kv に載ってはいけない");
        }
        // VST3 以外の設定は従来どおり settings_kv に載る。
        let grid_cols: i64 = inner
            .conn
            .query_row(
                "SELECT COUNT(*) FROM settings_kv WHERE key = 'grid_cols'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(grid_cols, 1);

        let plugins = read_vst3_plugins(&inner.conn).unwrap();
        assert_eq!(plugins.len(), s.vst3_plugins.len());
        assert_eq!(plugins[0].path, s.vst3_plugins[0].path);
        assert_eq!(plugins[0].state.as_deref(), Some("AAAA"));
        let slots = read_vst3_chain_slots(&inner.conn).unwrap();
        assert_eq!(
            slots.slots[0].as_ref().unwrap().name,
            s.vst3_chain_slots.slots[0].as_ref().unwrap().name
        );
        assert_eq!(
            slots.slots[0].as_ref().unwrap().plugins[0].state.as_deref(),
            Some("AAAA")
        );
    }

    /// `Settings::clone` が state chunk を複製しないこと。
    ///
    /// 保存経路は `Settings` を 2 回 clone する。ここが deep copy に戻ると、
    /// 書き直さないと分かっている行のために毎回数十 ms を払う状態に逆戻りする
    /// (v3.3.1 §1.0b、実測 41ms → 0.13ms)。
    #[test]
    fn settings_clone_shares_the_vst3_state_payload() {
        let s = sample_settings();
        let cloned = s.clone();
        assert!(std::sync::Arc::ptr_eq(
            s.vst3_plugins[0].state.as_ref().unwrap(),
            cloned.vst3_plugins[0].state.as_ref().unwrap()
        ));
    }

    #[test]
    fn vst3_slots_skip_on_unchanged_save() {
        // chain と同じく、slots 側も未変更 skip が効くか sentinel で確認する。
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let s = sample_settings();
        db.save_full(&s).unwrap();
        // slot 用 sentinel: slot_index=99 を直挿入 (PRIMARY KEY なので衝突なし)。
        {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .execute(
                    "INSERT INTO vst3_chain_slots
                        (slot_index, name, gui_visible, video_compact, plugins_json)
                     VALUES (99, '___sentinel___', 1, 0, '[]')",
                    [],
                )
                .unwrap();
        }
        db.save_full(&s).unwrap();
        let count: i64 = {
            let inner = db.inner.lock().unwrap();
            inner
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM vst3_chain_slots WHERE slot_index = 99",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        };
        assert_eq!(
            count, 1,
            "slots hash skip should prevent DELETE+INSERT on unchanged content"
        );
    }

    #[test]
    fn schema_meta_records_version() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let inner = db.inner.lock().unwrap();
        let v: String = inner
            .conn
            .query_row(
                "SELECT value FROM schema_meta WHERE key = 'schema_version'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        let app_v: String = inner
            .conn
            .query_row(
                "SELECT value FROM schema_meta WHERE key = 'app_version'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(app_v, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn opening_db_preserves_saved_app_version_until_successful_save() {
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        let conn = Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute(
            "UPDATE schema_meta SET value = '0.1.0' WHERE key = 'app_version'",
            [],
        )
        .unwrap();
        drop(conn);

        let db = SettingsDb::open(dir.path()).unwrap();
        {
            let inner = db.inner.lock().unwrap();
            let saved: String = inner
                .conn
                .query_row(
                    "SELECT value FROM schema_meta WHERE key = 'app_version'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(saved, "0.1.0", "open must not rewrite backup provenance");
        }
        db.save_full(&Settings::default()).unwrap();
        let inner = db.inner.lock().unwrap();
        let saved: String = inner
            .conn
            .query_row(
                "SELECT value FROM schema_meta WHERE key = 'app_version'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn opening_db_saved_by_newer_version_is_read_only_rejected() {
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        let path = dir.path().join("settings.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE schema_meta SET value = '999.0.0' WHERE key = 'app_version'",
            [],
        )
        .unwrap();
        drop(conn);

        let error = match SettingsDb::open(dir.path()) {
            Ok(_) => panic!("newer settings must not open"),
            Err(error) => error,
        };
        assert!(matches!(error, SettingsDbError::Incompatible(_)));
        let conn = Connection::open(&path).unwrap();
        let saved: String = conn
            .query_row(
                "SELECT value FROM schema_meta WHERE key = 'app_version'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, "999.0.0", "downgrade open rewrote app_version");
    }

    #[test]
    fn nonfinite_resume_position_is_dropped() {
        // 直接 HashMap に NaN を入れたケースで save が失敗せず、その row が抜けるか。
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut s = Settings::default();
        let mut resume = HashMap::new();
        resume.insert(
            "ok".to_string(),
            crate::settings::VideoResumePosition::Media(10.0),
        );
        resume.insert(
            "bad".to_string(),
            crate::settings::VideoResumePosition::Media(f64::NAN),
        );
        s.video_resume_positions = resume;
        db.save_full(&s).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.video_resume_positions.len(), 1);
        assert!(loaded.video_resume_positions.contains_key("ok"));
        assert!(!loaded.video_resume_positions.contains_key("bad"));
    }

    #[test]
    fn family_filename_classifier() {
        assert!(is_family_filename("settings.db"));
        assert!(is_family_filename("settings.db-wal"));
        assert!(is_family_filename("settings.db-shm"));
        assert!(is_family_filename("settings.db.bak1"));
        assert!(is_family_filename("settings.db.bak10"));
        assert!(!is_family_filename("settings.db.bak"));
        assert!(!is_family_filename("settings.db.bakX"));
        assert!(!is_family_filename("settings.db.foo"));
        assert!(!is_family_filename("settings.json"));
        // spec §6 範囲外 / 非正準形 (Codex P3 v4/v5 2026-05-13)。
        assert!(!is_family_filename("settings.db.bak0"));
        assert!(!is_family_filename("settings.db.bak11"));
        assert!(!is_family_filename("settings.db.bak100"));
        // 先頭ゼロは非正準なので弾く (Codex P3 v5)。
        assert!(!is_family_filename("settings.db.bak01"));
        assert!(!is_family_filename("settings.db.bak001"));
    }

    #[test]
    fn require_existing_rejects_empty_sqlite_db() {
        // Codex P3 v5 (2026-05-13): 0 バイトファイルや形式上 OK な空 DB を
        // RequireExisting で開いたとき、defaults でロードせず Corrupted にする。
        // これで上層が bak / JSON migration の fallback を試行できる。
        let dir = TempDir::new().unwrap();
        let main_path = dir.path().join("settings.db");

        // ケース 1: 完全に 0 バイトのファイル。SQLite 的には valid な空 DB と扱われる
        // (= integrity_check は ok を返す)。
        std::fs::File::create(&main_path).unwrap();
        let err = match SettingsDb::open(dir.path()) {
            Ok(_) => panic!("empty file should not pass RequireExisting"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "empty DB should be Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn require_existing_rejects_partial_init() {
        // ケース 2: schema_meta テーブルはあるが schema_version row が無い (= partial init)。
        let dir = TempDir::new().unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute_batch("CREATE TABLE schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
            .unwrap();
        drop(conn);
        let err = match SettingsDb::open(dir.path()) {
            Ok(_) => panic!("partial init should not pass RequireExisting"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "partial init should be Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn create_new_refuses_when_only_bak_exists() {
        // Codex P2 v8 (2026-05-13): family pre-check。main DB が無くても、bak / WAL / SHM が
        // どれか 1 つでも見えるなら create_new は AlreadyBootstrapped で fail-fast する。
        // これで「main だけ transient で消えて、Phase 2 が clean install と誤判定」しても
        // bak chain が orphan 化せず生き残る。
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("settings.db.bak1"), b"dummy").unwrap();
        let err = match SettingsDb::create_new(dir.path()) {
            Ok(_) => panic!("create_new should refuse when bak1 is visible"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::AlreadyBootstrapped),
            "expected AlreadyBootstrapped, got: {err:?}"
        );
        // settings.db を **作らない** (= 既存の bak1 が clean install に巻き込まれない)。
        assert!(!dir.path().join("settings.db").exists());
    }

    #[test]
    fn corrupted_favorite_uuid_returns_corrupted() {
        // Codex P2 v8 (2026-05-13): row 内の UUID バイト長が 16 でない (= 破損) なら
        // silently nil-uuid に fallback せず Corrupted を返す。
        let dir = TempDir::new().unwrap();
        // bootstrap 済み DB を作る → ファイルを直接書き換えて UUID 列を 8 バイトに。
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            let mut s = Settings::default();
            s.favorites
                .push(FavoriteEntry::new("name".into(), PathBuf::from(r"C:\\X")));
            db.save_full(&s).unwrap();
        }
        // 中身を壊す: id を 8 バイトに置換。
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute("UPDATE favorites SET id = X'0102030405060708' WHERE 1", [])
            .unwrap();
        drop(conn);
        let db = SettingsDb::open(dir.path()).unwrap();
        let err = match db.load_into_settings() {
            Ok(_) => panic!("corrupted UUID should fail load_into_settings"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "expected Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn require_existing_rejects_missing_table() {
        // Codex P2 v11 (2026-05-14): bootstrap 済み DB で必須テーブルの 1 つが消えていたら
        // Corrupted。init_schema が CREATE IF NOT EXISTS で silently 再作成する経路を塞ぐ。
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        // 直接 SQL で `favorites` テーブルを drop。
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute_batch("DROP TABLE favorites;").unwrap();
        drop(conn);
        let err = match SettingsDb::open(dir.path()) {
            Ok(_) => panic!("missing favorites table should fail RequireExisting"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "expected Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn require_existing_rejects_missing_external_tools_after_migration() {
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute_batch("DROP TABLE external_tools;").unwrap();
        drop(conn);

        let error = match SettingsDb::open(dir.path()) {
            Ok(_) => panic!("missing external_tools table should fail RequireExisting"),
            Err(error) => error,
        };

        assert!(
            matches!(error, SettingsDbError::Corrupted(_)),
            "expected Corrupted, got: {error:?}"
        );
    }

    #[test]
    fn markerless_legacy_database_can_create_and_migrate_external_tools_table() {
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute_batch(
            "DROP TABLE external_tools;
             DELETE FROM schema_meta
               WHERE key = 'external_tools_migrated_from_custom_open_with';
             INSERT INTO custom_open_with_apps (exe_path, display_name, sort_index)
               VALUES ('C:\\Legacy\\editor.exe', 'Legacy Editor', 0);",
        )
        .unwrap();
        drop(conn);

        let db = SettingsDb::open(dir.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();

        assert_eq!(loaded.external_tools.len(), 1);
        assert_eq!(loaded.external_tools[0].name, "Legacy Editor");
        assert!(external_tools_migration_marker_present(&db));
    }

    #[test]
    fn corrupted_settings_kv_value_returns_corrupted() {
        // Codex P2 v10 (2026-05-14): settings_kv の value 文字列が JSON として
        // parse できなければ Corrupted を返す。
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        // settings_kv に壊れた行を 1 つ追加 (= 既存の任意 key を壊すと parse 経路に乗る)。
        conn.execute(
            "INSERT INTO settings_kv (key, value) VALUES ('__broken__', 'not json')",
            [],
        )
        .unwrap();
        drop(conn);
        let db = SettingsDb::open(dir.path()).unwrap();
        let err = match db.load_into_settings() {
            Ok(_) => panic!("malformed settings_kv value should fail load"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "expected Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn settings_kv_shape_mismatch_returns_corrupted() {
        // Codex P2 v10 (2026-05-14): settings_kv の値は valid JSON だが型が違う
        // (grid_cols が文字列など) ケース。最終 from_value が Serde で落ちる経路を
        // Corrupted に統一する。
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        // grid_cols は usize として load される。"foo" 文字列だと from_value が落ちる。
        conn.execute(
            "UPDATE settings_kv SET value = '\"foo\"' WHERE key = 'grid_cols'",
            [],
        )
        .unwrap();
        drop(conn);
        let db = SettingsDb::open(dir.path()).unwrap();
        let err = match db.load_into_settings() {
            Ok(_) => panic!("shape mismatch should fail load"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "expected Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn settings_kv_unknown_variant_returns_incompatible() {
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute(
            "UPDATE settings_kv
             SET value = '[\"Preview\",\"FutureColumn\"]'
             WHERE key = 'details_column_order'",
            [],
        )
        .unwrap();
        drop(conn);

        let db = SettingsDb::open(dir.path()).unwrap();
        let err = match db.load_into_settings() {
            Ok(_) => panic!("unknown enum variant must not load"),
            Err(error) => error,
        };
        assert!(
            matches!(err, SettingsDbError::Incompatible(_)),
            "expected Incompatible, got: {err:?}"
        );
    }

    #[test]
    fn page_count_details_are_persisted_without_v25_unknown_variants() {
        let dir = TempDir::new().unwrap();
        let mut settings = Settings::default();
        settings.details_sort_key = crate::settings::DetailsSortKey::PageCount;
        settings.details_column_order = vec![
            crate::settings::DetailsColumnId::Preview,
            crate::settings::DetailsColumnId::Name,
            crate::settings::DetailsColumnId::PageCount,
            crate::settings::DetailsColumnId::Size,
        ];
        settings.details_column_widths = vec![
            crate::settings::DetailsColumnWidth {
                column: crate::settings::DetailsColumnId::PageCount,
                width: 96.0,
            },
            crate::settings::DetailsColumnWidth {
                column: crate::settings::DetailsColumnId::Size,
                width: 128.0,
            },
        ];

        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&settings).unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        let read = |key: &str| -> String {
            conn.query_row(
                "SELECT value FROM settings_kv WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .unwrap()
        };

        assert_eq!(read("details_sort_key"), "\"Toolbar\"");
        assert_eq!(
            read("details_column_order"),
            "[\"Preview\",\"Name\",\"Size\"]"
        );
        assert!(!read("details_column_widths").contains("PageCount"));
        assert_eq!(read("details_page_count_sort_stash"), "true");
        assert_eq!(read("details_page_count_column_index_stash"), "2");
        assert_eq!(read("details_page_count_column_width_stash"), "96.0");
    }

    #[test]
    fn rated_at_details_are_persisted_without_v340_unknown_variants() {
        let dir = TempDir::new().unwrap();
        let mut settings = Settings::default();
        settings.details_sort_key = crate::settings::DetailsSortKey::RatedAt;
        settings.details_column_order = vec![
            crate::settings::DetailsColumnId::Preview,
            crate::settings::DetailsColumnId::Name,
            crate::settings::DetailsColumnId::RatedAt,
            crate::settings::DetailsColumnId::Size,
        ];
        settings.details_column_widths = vec![
            crate::settings::DetailsColumnWidth {
                column: crate::settings::DetailsColumnId::RatedAt,
                width: 154.0,
            },
            crate::settings::DetailsColumnWidth {
                column: crate::settings::DetailsColumnId::Size,
                width: 128.0,
            },
        ];
        settings.details_selection_bar_column_order = vec![
            crate::settings::DetailsColumnId::Name,
            crate::settings::DetailsColumnId::RatedAt,
        ];
        settings.details_selection_bar_column_widths = vec![crate::settings::DetailsColumnWidth {
            column: crate::settings::DetailsColumnId::RatedAt,
            width: 176.0,
        }];
        settings.details_show_rated_at = false;
        settings.details_selection_bar_show_rated_at = false;

        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&settings).unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        let read = |key: &str| -> String {
            conn.query_row(
                "SELECT value FROM settings_kv WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .unwrap()
        };
        for key in [
            "details_sort_key",
            "details_column_order",
            "details_column_widths",
            "details_selection_bar_column_order",
            "details_selection_bar_column_widths",
        ] {
            assert!(
                !read(key).contains("RatedAt"),
                "{key} must remain readable by older details settings"
            );
        }
        assert_eq!(read("details_sort_key"), r#""Toolbar""#);
        assert_eq!(read("details_rated_at_width"), "154.0");
        assert_eq!(read("details_selection_bar_rated_at_width"), "176.0");
        drop(conn);

        let mut loaded = db.load_into_settings().unwrap();
        crate::settings::apply_load_time_migrations(&mut loaded);
        assert_eq!(
            loaded.details_sort_key,
            crate::settings::DetailsSortKey::Toolbar
        );
        assert!(
            loaded
                .details_column_order
                .contains(&crate::settings::DetailsColumnId::RatedAt)
        );
        assert!(
            loaded
                .details_selection_bar_column_order
                .contains(&crate::settings::DetailsColumnId::RatedAt)
        );
        assert_eq!(loaded.details_rated_at_width, Some(154.0));
        assert_eq!(loaded.details_selection_bar_rated_at_width, Some(176.0));
        assert!(!loaded.details_show_rated_at);
        assert!(!loaded.details_selection_bar_show_rated_at);
    }

    #[test]
    fn toolbar_name_filter_is_stashed_out_of_released_enum_array() {
        let dir = TempDir::new().unwrap();
        let mut settings = Settings::default();
        settings.toolbar_facet_filter_items = vec![
            crate::settings::ToolbarFacetFilterItem::Ext,
            crate::settings::ToolbarFacetFilterItem::NameFilter,
            crate::settings::ToolbarFacetFilterItem::Kind,
        ];

        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&settings).unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        let read = |key: &str| -> String {
            conn.query_row(
                "SELECT value FROM settings_kv WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .unwrap()
        };

        assert_eq!(read("toolbar_facet_filter_items"), r#"["Ext","Kind"]"#);
        assert_eq!(read("toolbar_facet_name_filter_index_stash"), "1");
    }

    #[test]
    fn facet_name_filter_width_roundtrips_through_settings_db() {
        use crate::settings::FacetNameFilterWidth;

        let db = SettingsDb::open_in_memory_for_test().unwrap();
        for &width in FacetNameFilterWidth::all() {
            let mut settings = Settings::default();
            settings.facet_name_filter_width = width;
            db.save_full(&settings).unwrap();
            let mut loaded = db.load_into_settings().unwrap();
            crate::settings::apply_load_time_migrations(&mut loaded);
            assert_eq!(loaded.facet_name_filter_width, width);
        }
    }

    #[test]
    fn chrome_suppression_settings_kv_roundtrip_and_missing_released_key_keep_raw_locks() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let mut settings = Settings::default();
        settings.fullscreen_top_bar_locked = true;
        settings.set_still_bottom_lock(crate::settings::BottomBarLock::BarAndStrip);
        settings.video_top_bar_locked = true;
        settings.set_video_bottom_lock(crate::settings::BottomBarLock::BarAndStrip);
        settings.fullscreen_chrome_suppression = crate::settings::FullscreenChromeSuppression {
            top: true,
            bottom: true,
            info: true,
            navigator: true,
        };
        db.save_full(&settings).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(
            loaded.fullscreen_chrome_suppression,
            settings.fullscreen_chrome_suppression
        );
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'fullscreen_chrome_suppression'",
                [],
            )
            .unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(
            loaded.fullscreen_chrome_suppression,
            crate::settings::FullscreenChromeSuppression::default()
        );
        assert!(loaded.fullscreen_top_bar_locked && loaded.video_top_bar_locked);
        assert_eq!(
            loaded.still_bottom_lock(),
            crate::settings::BottomBarLock::BarAndStrip
        );
        assert_eq!(
            loaded.video_bottom_lock(),
            crate::settings::BottomBarLock::BarAndStrip
        );
    }

    #[test]
    fn place_details_are_persisted_without_unknown_variants() {
        let dir = TempDir::new().unwrap();
        let mut settings = Settings::default();
        settings.details_sort_key = crate::settings::DetailsSortKey::Place;
        settings.details_column_order = vec![
            crate::settings::DetailsColumnId::Name,
            crate::settings::DetailsColumnId::Place,
            crate::settings::DetailsColumnId::Size,
        ];
        settings.details_column_widths = vec![crate::settings::DetailsColumnWidth {
            column: crate::settings::DetailsColumnId::Place,
            width: 180.0,
        }];
        settings.details_selection_bar_column_order = vec![
            crate::settings::DetailsColumnId::Name,
            crate::settings::DetailsColumnId::Place,
        ];
        settings.details_selection_bar_column_widths = vec![crate::settings::DetailsColumnWidth {
            column: crate::settings::DetailsColumnId::Place,
            width: 220.0,
        }];

        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&settings).unwrap();
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        let read = |key: &str| -> String {
            conn.query_row(
                "SELECT value FROM settings_kv WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .unwrap()
        };

        assert_eq!(read("details_sort_key"), r#""Toolbar""#);
        assert!(!read("details_column_order").contains("Place"));
        assert!(!read("details_column_widths").contains("Place"));
        assert!(!read("details_selection_bar_column_order").contains("Place"));
        assert!(!read("details_selection_bar_column_widths").contains("Place"));
        assert_eq!(read("details_place_sort_stash"), "true");
        assert_eq!(read("details_place_column_index_stash"), "1");
        assert_eq!(read("details_place_column_width_stash"), "180.0");
        assert_eq!(read("details_selection_bar_place_column_index_stash"), "1");
        assert_eq!(
            read("details_selection_bar_place_column_width_stash"),
            "220.0"
        );
    }

    #[test]
    fn out_of_range_vst3_slot_index_returns_corrupted() {
        // Codex P2 v9 (2026-05-14): vst3_chain_slots.slot_index が 0..=9 を外れた値で
        // 入っていたら、silently skip せず Corrupted を返す (= 次の save_full で永久消失
        // する隙を作らない)。
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute(
            "INSERT INTO vst3_chain_slots
                (slot_index, name, gui_visible, video_compact, plugins_json)
             VALUES (42, 'oops', 1, 0, '[]')",
            [],
        )
        .unwrap();
        drop(conn);
        let db = SettingsDb::open(dir.path()).unwrap();
        let err = match db.load_into_settings() {
            Ok(_) => panic!("out-of-range slot_index should fail load_into_settings"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "expected Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn corrupted_vst3_slot_plugins_json_returns_corrupted() {
        // 同上 (Codex P2 v8): plugins_json が壊れていたら Corrupted を返す。
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            let mut s = Settings::default();
            s.vst3_chain_slots.slots[0] = Some(Vst3ChainPresetSlot {
                name: "slot".into(),
                plugins: vec![],
                gui_visible: true,
                video_compact: false,
            });
            db.save_full(&s).unwrap();
        }
        let conn = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
        conn.execute(
            "UPDATE vst3_chain_slots SET plugins_json = 'NOT JSON' WHERE slot_index = 0",
            [],
        )
        .unwrap();
        drop(conn);
        let db = SettingsDb::open(dir.path()).unwrap();
        let err = match db.load_into_settings() {
            Ok(_) => panic!("corrupted plugins_json should fail load_into_settings"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "expected Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn create_new_refuses_already_bootstrapped_db() {
        // Codex P2 v7 (2026-05-13): family が transient で見えなかったケースで
        // Phase 2 が誤って clean-install 経路を選び `create_new` を呼んでも、
        // 既存 DB が bootstrap_complete を持っていれば即座に AlreadyBootstrapped で
        // 失敗し、続く save_full でユーザー設定が上書き全消去されるのを防ぐ。
        let dir = TempDir::new().unwrap();
        // 既存 bootstrapped DB を作る。
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            let mut s = Settings::default();
            s.grid_cols = 12; // ユーザー設定だと識別できるよう特殊値
            db.save_full(&s).unwrap();
        }
        // ここで再度 `create_new` を呼ぶ → AlreadyBootstrapped。
        let err = match SettingsDb::create_new(dir.path()) {
            Ok(_) => panic!("create_new on bootstrapped DB should fail"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::AlreadyBootstrapped),
            "expected AlreadyBootstrapped, got: {err:?}"
        );
        // 既存内容が無事であることを確認 (= `open` で読めて grid_cols = 12 のまま)。
        let db = SettingsDb::open(dir.path()).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(
            loaded.grid_cols, 12,
            "user settings must survive the refused create_new"
        );
    }

    #[test]
    fn require_existing_rejects_init_without_save() {
        // Codex P1 v6 (2026-05-13): create_new で init_schema は走ったが、最初の
        // save_full が呼ばれる前に crash 等で終了した状態。schema_version はあるが
        // bootstrap_complete marker は無い。RequireExisting は Corrupted にすべき。
        //
        // 復旧経路 (Phase 2): open() が Corrupted を返したら、ファイルを quarantine
        // (= 物理的に rename / delete) して bak chain に倒す or 再度 create_new。
        // 本テストは「open が Corrupted を返す」までで終わらせる (= recovery 部分は
        // Phase 2 で family pre-check 経由になるため Phase 1 の単体テスト範囲外)。
        // 2026-05-17: 失敗経路の `log_diag` が `data_dir::get()` を呼ぶので、
        // `DataDirOverrideGuard` で TEST_OVERRIDE を立てて default() panic ガードを回避する。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        // create_new は init_schema を走らせて schema_version を書くが、
        // save_full を呼ばないまま drop すれば bootstrap_complete は付かない。
        {
            let _db = SettingsDb::create_new(dir).unwrap();
            // 意図的に save_full しない。
        }
        // settings.db ファイルは存在する。
        assert!(dir.join("settings.db").exists());
        let err = match SettingsDb::open(dir) {
            Ok(_) => panic!("init-without-save should not pass RequireExisting"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "init-without-save should be Corrupted, got: {err:?}"
        );
        // 復旧: 残骸を物理削除 → create_new + save_full で再 bootstrap → open 成功。
        std::fs::remove_file(dir.join("settings.db")).unwrap();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        let _ok = SettingsDb::open(dir).expect("after rebootstrap, open should succeed");
    }

    #[test]
    fn family_exists_detects_main_db() {
        let dir = TempDir::new().unwrap();
        assert!(!settings_db_family_exists(dir.path()));
        std::fs::write(dir.path().join("settings.db"), b"x").unwrap();
        assert!(settings_db_family_exists(dir.path()));
    }

    #[test]
    fn family_exists_detects_bak_only() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("settings.db.bak3"), b"x").unwrap();
        assert!(settings_db_family_exists(dir.path()));
    }

    // T06 (v0.9.0): tri-state family presence tests

    #[test]
    fn family_presence_present_when_main_db_visible() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("settings.db"), b"x").unwrap();
        assert_eq!(
            settings_db_family_presence(dir.path()),
            FamilyPresence::Present
        );
    }

    #[test]
    fn family_presence_confirmed_absent_in_clean_data_dir() {
        let dir = TempDir::new().unwrap();
        assert_eq!(
            settings_db_family_presence(dir.path()),
            FamilyPresence::ConfirmedAbsent
        );
    }

    #[test]
    fn family_presence_confirmed_absent_when_data_dir_does_not_exist() {
        // data_dir 自体が無い場合: 新規環境とみなして ConfirmedAbsent。
        let dir = TempDir::new().unwrap();
        let nonexistent = dir.path().join("never_created");
        assert_eq!(
            settings_db_family_presence(&nonexistent),
            FamilyPresence::ConfirmedAbsent
        );
    }

    #[test]
    fn family_presence_present_detects_bak_files() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("settings.db.bak5"), b"x").unwrap();
        assert_eq!(
            settings_db_family_presence(dir.path()),
            FamilyPresence::Present
        );
    }

    #[test]
    fn family_presence_ignores_non_family_files() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("unrelated.json"), b"x").unwrap();
        std::fs::write(dir.path().join("settings.db.bak0"), b"x").unwrap(); // out of range
        std::fs::write(dir.path().join("settings.db.bak11"), b"x").unwrap(); // out of range
        assert_eq!(
            settings_db_family_presence(dir.path()),
            FamilyPresence::ConfirmedAbsent
        );
    }

    #[test]
    fn cleanup_orphan_db_removes_main_wal_shm_when_marker_absent() {
        // T06: bootstrap_complete 未書き込みの orphan を削除する。
        // defense-in-depth (Codex P1 round 3) で marker 検証が入ったため、テストには
        // 「marker が無い実 SQLite ファイル」が必要。`create_new` だけ呼んで `save_full`
        // を呼ばないと正しくその状態が作れる。
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        drop(db); // marker 書かれていない状態でファイルを残す
        let main = dir.path().join("settings.db");
        assert!(main.exists());
        // bak は orphan ではないので残るべき
        std::fs::write(dir.path().join("settings.db.bak1"), b"valuable bak").unwrap();

        cleanup_orphan_db_after_failed_bootstrap(dir.path());

        assert!(!main.exists(), "main orphan should be removed");
        // bak は cleanup の責務外で touch されない
        assert!(dir.path().join("settings.db.bak1").exists());
    }

    #[test]
    fn cleanup_orphan_db_handles_missing_files() {
        // 全部 NotFound でも error にならない (no-op)。
        let dir = TempDir::new().unwrap();
        cleanup_orphan_db_after_failed_bootstrap(dir.path());
        // panic / 例外なし
    }

    #[test]
    fn create_new_refuses_on_ambiguous_via_dedicated_error() {
        // FamilyPresence::Ambiguous を擬似的に再現するのは難しい (実際の I/O 失敗が必要)
        // ため、ここでは AmbiguousFamilyPresence error 文字列が想定通り表示されることだけ
        // 確認する。実発火の検証は手動 / 統合テストで。
        let err = SettingsDbError::AmbiguousFamilyPresence;
        let msg = format!("{err}");
        assert!(msg.contains("ambiguous"), "{msg}");
        assert!(msg.contains("refusing"), "{msg}");
    }

    #[test]
    fn probe_bootstrap_marker_finds_marker_in_real_db() {
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&sample_settings()).unwrap();
        drop(db);
        assert_eq!(
            probe_bootstrap_marker(dir.path()),
            BootstrapMarkerProbe::Present
        );
    }

    #[test]
    fn probe_bootstrap_marker_returns_unknown_when_db_missing() {
        let dir = TempDir::new().unwrap();
        // settings.db を一切作らない
        assert_eq!(
            probe_bootstrap_marker(dir.path()),
            BootstrapMarkerProbe::Unknown
        );
    }

    #[test]
    fn probe_bootstrap_marker_returns_unknown_for_corrupt_file() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("settings.db"), b"not a real sqlite db").unwrap();
        // SQLite が開けない (header mismatch) → query 不能 → Unknown を強制したい
        assert_eq!(
            probe_bootstrap_marker(dir.path()),
            BootstrapMarkerProbe::Unknown
        );
    }

    /// T06 Codex P2 round 3 回帰: sidecar 削除失敗で main が残ること。
    /// AV / ロックで -wal の削除が失敗するシナリオの代用として、sidecar をディレクトリ
    /// として作る (ファイルとして remove_file できない)。
    #[test]
    fn cleanup_keeps_main_when_sidecar_removal_fails() {
        let dir = TempDir::new().unwrap();
        // 正規 create_new で marker 欠落 orphan を作る
        let db = SettingsDb::create_new(dir.path()).unwrap();
        drop(db);
        let main = dir.path().join("settings.db");
        assert!(main.exists());

        // -wal が存在しない場合は NotFound でスキップされるため、テストの邪魔に
        // ならない。-shm をディレクトリにして remove_file を失敗させる。
        let shm = dir.path().join("settings.db-shm");
        // 既存 -shm があれば消してから dir を作る (SQLite が事前に作っているかも)
        let _ = std::fs::remove_file(&shm);
        std::fs::create_dir(&shm).unwrap();

        cleanup_orphan_db_after_failed_bootstrap(dir.path());

        // sidecar 削除失敗で main は残るはず
        assert!(
            main.exists(),
            "main DB must be preserved when sidecar removal fails (next boot will classify and quarantine)"
        );
        // 後片付け: テスト用の dir を消す
        let _ = std::fs::remove_dir(&shm);
    }

    /// T06 Codex P1 round 3 回帰: cleanup の defense-in-depth。pre-check 経由でなく
    /// cleanup 関数を直接呼んでも、bootstrap_complete マーカーがある DB は削除しない。
    /// この経路は実コードでは `try_open_once` が apply_pragmas / integrity_check 等で
    /// transient エラーを返したケースに相当する (= pre-check 見落とし + 実 DB 存在)。
    #[test]
    fn cleanup_does_not_delete_real_db_with_bootstrap_marker() {
        let dir = TempDir::new().unwrap();
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&sample_settings()).unwrap();
        }
        let main_path = dir.path().join("settings.db");
        let initial_size = std::fs::metadata(&main_path).unwrap().len();
        assert!(initial_size > 0);

        // pre-check / open_with_mode を経由せず、cleanup を直接呼ぶ
        cleanup_orphan_db_after_failed_bootstrap(dir.path());

        // 実 DB は無傷
        assert_eq!(
            std::fs::metadata(&main_path).unwrap().len(),
            initial_size,
            "real bootstrapped DB must NOT be deleted by cleanup"
        );
        let _ = SettingsDb::open(dir.path()).expect("DB still openable after cleanup");
    }

    /// T06 Codex P1 round 3 回帰: 逆ケース。bootstrap_complete マーカーを欠く orphan
    /// (= `create_new` が schema 適用までは成功したが `save_full` 前に失敗した状態) は
    /// cleanup で削除される。
    #[test]
    fn cleanup_removes_orphan_db_without_bootstrap_marker() {
        let dir = TempDir::new().unwrap();
        // `create_new` だけ呼んで `save_full` を呼ばない → schema はあるが marker 無し
        let db = SettingsDb::create_new(dir.path()).unwrap();
        drop(db);
        let main_path = dir.path().join("settings.db");
        assert!(main_path.exists());

        cleanup_orphan_db_after_failed_bootstrap(dir.path());

        assert!(
            !main_path.exists(),
            "orphan DB without bootstrap marker should be removed"
        );
    }

    /// T06 Codex P1 round 2 回帰: pre-check が family を見落とした状態で `create_new`
    /// → `open_with_mode` が `AlreadyBootstrapped` を返したとき、cleanup を skip する
    /// (= 既存の正常な DB を消さない) ことを確認する。
    #[test]
    fn create_new_already_bootstrapped_does_not_delete_existing_db() {
        let dir = TempDir::new().unwrap();
        // 1. 通常ルートで bootstrap 済み DB を作る
        {
            let db = SettingsDb::create_new(dir.path()).unwrap();
            db.save_full(&sample_settings()).unwrap();
        }
        let main_path = dir.path().join("settings.db");
        let initial_size = std::fs::metadata(&main_path).unwrap().len();
        assert!(initial_size > 0);

        // 2. 同じ data_dir で create_new を再実行する。pre-check の tri-state は
        //    Present を検出して即 AlreadyBootstrapped を返すはず (cleanup なし)
        match SettingsDb::create_new(dir.path()) {
            Ok(_) => panic!("create_new should refuse, got Ok"),
            Err(SettingsDbError::AlreadyBootstrapped) => {} // OK
            Err(other) => panic!("expected AlreadyBootstrapped, got: {other:?}"),
        }

        // 3. 実 DB ファイルは無傷
        let after_size = std::fs::metadata(&main_path).unwrap().len();
        assert_eq!(initial_size, after_size, "valid DB must NOT be removed");

        // 4. 中身も読み戻せる (内容が破壊されていない)
        let _ = SettingsDb::open(dir.path()).expect("DB still openable");
    }

    #[test]
    fn backup_to_creates_snapshot() {
        // `sample_settings()` は呼ぶたびに新規 UUID を振るので、save 用と比較用で
        // 1 回だけ作って使い回す。
        let original = sample_settings();
        let dir = TempDir::new().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&original).unwrap();
        let target = dir.path().join("settings.db.bak1");
        db.backup_to(&target).unwrap();
        assert!(target.exists());
        // snapshot 単独で再 open して中身を確認する。
        // VACUUM INTO は独立した DB ファイルを作るので、別 dir に移してから開く。
        let other_dir = TempDir::new().unwrap();
        let bak_in_other = other_dir.path().join("settings.db");
        std::fs::copy(&target, &bak_in_other).unwrap();
        let restored = SettingsDb::open(other_dir.path()).unwrap();
        let restored_settings = restored.load_into_settings().unwrap();
        assert_settings_eq(&original, &restored_settings);
    }

    #[test]
    fn open_corrupted_file_reports_corrupted() {
        // Codex P1 (2026-05-13) 対応: open / PRAGMA / integrity_check / init_schema の
        // どの段階で NotADatabase が surface しても `Corrupted` に分類されるべき。
        // `Rusqlite` や `Transient` で逃げる挙動は許容しない。
        // 2026-05-17: 失敗経路の `log_diag` が `data_dir::get()` を呼ぶので、
        // `DataDirOverrideGuard` で TEST_OVERRIDE を立てて default() panic ガードを回避する。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let path = dir.join("settings.db");
        // 「SQLite ヘッダではない」16 バイトを書く。
        std::fs::write(&path, b"NOT A SQLITE DB!").unwrap();
        let err = match SettingsDb::open(dir) {
            Ok(_) => panic!("should fail to open a non-sqlite file"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "expected Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn classify_open_error_categories() {
        // Codex P1 (2026-05-13) 補強: 分類関数の挙動が spec §5.1 と一致するか直接確認する。
        // 2026-05-17: 後段で `classify_rusqlite_error_for_open` を呼ぶと内部で `log_diag`
        // → `data_dir::get()` が走るので、`DataDirOverrideGuard` で TEST_OVERRIDE を立てて
        // default() の panic ガードを回避する。
        let _guard = DataDirOverrideGuard::new();
        fn make_err(code: rusqlite::ErrorCode) -> rusqlite::Error {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code,
                    extended_code: 0,
                },
                None,
            )
        }
        use rusqlite::ErrorCode::*;
        assert_eq!(
            classify_open_error(&make_err(NotADatabase)),
            OpenFailureKind::Corrupted
        );
        assert_eq!(
            classify_open_error(&make_err(DatabaseCorrupt)),
            OpenFailureKind::Corrupted
        );
        assert_eq!(
            classify_open_error(&make_err(DatabaseBusy)),
            OpenFailureKind::Transient
        );
        assert_eq!(
            classify_open_error(&make_err(DatabaseLocked)),
            OpenFailureKind::Transient
        );
        assert_eq!(
            classify_open_error(&make_err(CannotOpen)),
            OpenFailureKind::Transient
        );
        assert_eq!(
            classify_open_error(&make_err(SystemIoFailure)),
            OpenFailureKind::Transient
        );
        assert_eq!(
            classify_open_error(&make_err(PermissionDenied)),
            OpenFailureKind::Permission
        );
        assert_eq!(
            classify_open_error(&make_err(ReadOnly)),
            OpenFailureKind::Permission
        );
        // Non-SqliteFailure variants -> Other (= retry 候補にする側)
        assert_eq!(
            classify_open_error(&rusqlite::Error::QueryReturnedNoRows),
            OpenFailureKind::Other
        );
        // 未知の SqliteFailure code は Other に落ち、open 経路で Transient へ昇格する
        // (Codex P3 2026-05-13: spec §5.1 のテーブル「default」行のカバレッジ)。
        let unknown = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: ApiMisuse,
                extended_code: 0,
            },
            None,
        );
        assert_eq!(classify_open_error(&unknown), OpenFailureKind::Other);
        // classify_rusqlite_error_for_open は Other を Transient に昇格させる。
        let err = classify_rusqlite_error_for_open(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: ApiMisuse,
                    extended_code: 0,
                },
                None,
            ),
            "test",
        );
        assert!(
            matches!(err, SettingsDbError::Transient(_)),
            "unknown sqlite code should be promoted to Transient: {err:?}"
        );
    }

    // -----------------------------------------------------------------------
    // Phase 2: migration / quarantine / boot decision tree
    //
    // 以下のテストは `data_dir::set_test_override` を使うので、`data_dir_serial()` で
    // 直列化する。プロセス内で同時 1 本だけ走る前提。
    // -----------------------------------------------------------------------

    /// `data_dir` 配下に JSON settings ファイルを書く小さなヘルパ。
    fn write_legacy_json(dir: &Path, name: &str, settings: &Settings) {
        let json = serde_json::to_string_pretty(settings).unwrap();
        std::fs::write(dir.join(name), json).unwrap();
    }

    #[test]
    fn quarantine_db_files_renames_family() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        std::fs::write(dir.join("settings.db"), b"data").unwrap();
        std::fs::write(dir.join("settings.db-wal"), b"wal").unwrap();
        std::fs::write(dir.join("settings.db-shm"), b"shm").unwrap();
        let result = quarantine_db_files(dir);
        assert_eq!(result.moved, 3);
        assert!(result.complete);
        assert!(!dir.join("settings.db").exists());
        assert!(!dir.join("settings.db-wal").exists());
        assert!(!dir.join("settings.db-shm").exists());
        // .corrupted-<ts> が 3 つ生まれているか read_dir で確認。
        let mut corrupted = 0;
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains(".corrupted-") {
                corrupted += 1;
            }
        }
        assert_eq!(corrupted, 3);
    }

    #[test]
    fn quarantine_db_files_handles_missing() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        // 空 dir で呼んでも error にせず 0 / complete=true を返すこと。
        let result = quarantine_db_files(dir);
        assert_eq!(result.moved, 0);
        assert!(result.complete);
    }

    // T06 Codex P2 round 4: quarantine が sidecar 先に処理することの直接確認は
    // Windows では rename 失敗の安定した注入手段が無いため (ディレクトリも rename 可能、
    // ロック注入には Windows API が必要)、code review で担保する。
    // sidecar 失敗時の main 保持の対称的振る舞いは `cleanup_keeps_main_when_sidecar_removal_fails`
    // で remove_file 版を検証済み。両者は同じ早期 return パターンを使う。

    /// T06 Codex P2 round 6: quarantine 失敗時の rollback を**確定的に**検証する。
    /// `quarantine_with_suffix` を test-only でエクスポートし、dst パスを予測可能にして、
    /// main の予定 dst パスに先回りで非空ディレクトリを置く。fs::rename は dst が非空 dir
    /// だと失敗 (Windows: ERROR_ACCESS_DENIED、Linux: ENOTEMPTY) なので、main 段階で
    /// 必ず失敗 → 既に成功していた -wal / -shm が rollback されるはず。
    #[test]
    fn quarantine_rolls_back_when_main_rename_fails() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        std::fs::write(dir.join("settings.db"), b"data").unwrap();
        std::fs::write(dir.join("settings.db-wal"), b"wal").unwrap();
        std::fs::write(dir.join("settings.db-shm"), b"shm").unwrap();
        // main の予定 dst パスに **空でないディレクトリ** を先回りで置いて rename を失敗
        // させる。fs::rename は dst が非空 dir だと失敗する。
        let suffix = "test-rollback";
        let blocker_dir = dir.join(format!("settings.db.corrupted-{suffix}"));
        std::fs::create_dir(&blocker_dir).unwrap();
        std::fs::write(blocker_dir.join("blocker"), b"blocker").unwrap();

        let result = quarantine_with_suffix(dir, suffix);

        assert!(
            !result.complete,
            "main rename must fail when dst is a non-empty directory"
        );
        // rollback で全部戻っていること
        assert!(dir.join("settings.db").exists(), "main untouched");
        assert!(
            dir.join("settings.db-wal").exists(),
            "wal rolled back to original"
        );
        assert!(
            dir.join("settings.db-shm").exists(),
            "shm rolled back to original"
        );
        // 後片付け
        let _ = std::fs::remove_file(blocker_dir.join("blocker"));
        let _ = std::fs::remove_dir(&blocker_dir);
    }

    #[test]
    fn migrate_from_settings_json_roundtrip() {
        // Phase 2 のコア integration test: 旧 settings.json を作って migration を回し、
        // settings.db に同等内容が入ること + 旧 JSON が .migrated-<ts> にリネームされること。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let mut original = Settings::default();
        original.grid_cols = 9;
        original.thumb_quality = 77;
        original.folder_thumb_sort = SortOrder::Numeric;
        original
            .favorites
            .push(FavoriteEntry::new("Pics".into(), PathBuf::from(r"C:\Pics")));
        original.tags.push(TagDef::new("原神".into()));
        original.custom_open_with_apps = vec![LegacyOpenWithApp {
            display_name: "Legacy Editor".to_string(),
            exe_path: r"C:\Legacy\editor.exe".to_string(),
        }];
        write_legacy_json(dir, "settings.json", &original);
        // bak1 も置いて読み比較で main 優先を確認 (= main があれば bak は読まない)。
        let mut bak = original.clone();
        bak.grid_cols = 999;
        write_legacy_json(dir, "settings.json.bak1", &bak);

        let (db, loaded) = migrate_from_settings_json(dir).expect("migration should succeed");
        // 値ベースで一致確認。
        assert_eq!(loaded.grid_cols, 9);
        assert_eq!(loaded.thumb_quality, 77);
        assert_eq!(loaded.folder_thumb_sort, SortOrder::FileName);
        assert_eq!(loaded.favorites.len(), 1);
        assert_eq!(loaded.tags.len(), 1);
        assert_eq!(loaded.external_tools.len(), 1);
        assert_eq!(loaded.external_tools[0].name, "Legacy Editor");
        // settings.db が物理的に存在し、再 open で同じ内容が出てくる。
        assert!(dir.join("settings.db").exists());
        let reloaded = db.load_into_settings().unwrap();
        assert_eq!(reloaded.grid_cols, 9);
        assert_eq!(reloaded.folder_thumb_sort, SortOrder::FileName);
        assert_eq!(reloaded.external_tools, loaded.external_tools);
        assert!(folder_thumb_sort_migration_marker_present(&db));
        assert!(external_tools_migration_marker_present(&db));
        // 旧 JSON ファイルは .migrated-<ts> にリネームされて消えている。
        assert!(!dir.join("settings.json").exists());
        assert!(!dir.join("settings.json.bak1").exists());
        let mut migrated_files = 0;
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains(".migrated-") {
                migrated_files += 1;
            }
        }
        assert_eq!(migrated_files, 2, "main + bak1 should be migrated");

        // schema_meta に migrated_from_json_at が記録されている。
        let inner = db.inner.lock().unwrap();
        let ts: String = inner
            .conn
            .query_row(
                "SELECT value FROM schema_meta WHERE key = 'migrated_from_json_at'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!ts.is_empty(), "migrated_from_json_at must be set");
    }

    #[test]
    fn migrate_from_settings_json_uses_bak_when_main_missing() {
        // settings.json は無いが bak1 だけ残っているケース。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let mut original = Settings::default();
        original.grid_cols = 5;
        write_legacy_json(dir, "settings.json.bak1", &original);
        let (_db, loaded) = migrate_from_settings_json(dir).expect("bak migration should work");
        assert_eq!(loaded.grid_cols, 5);
        assert!(!dir.join("settings.json.bak1").exists());
    }

    #[test]
    fn migrate_aborts_when_main_io_error_even_with_bak() {
        // Codex P1 v11 (2026-05-14): main が transient I/O 失敗 (この例ではディレクトリと
        // 同名衝突で `read` が IoError を返す) なら、bak が読めても migration は abort し、
        // bak を main と誤認した DB を作らない。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        // settings.json を **ディレクトリ** として作る → std::fs::read は IoError を返す。
        std::fs::create_dir(dir.join("settings.json")).unwrap();
        // bak1 は valid な JSON を置く (本来なら復旧候補)。
        let mut original = Settings::default();
        original.grid_cols = 7;
        write_legacy_json(dir, "settings.json.bak1", &original);
        // migration を試みると Transient で abort する。
        let err = match migrate_from_settings_json(dir) {
            Ok(_) => panic!("migration must abort when main is unreadable"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Transient(_)),
            "expected Transient, got: {err:?}"
        );
        // settings.db は **作られていない**。
        assert!(!dir.join("settings.db").exists());
        // bak1 は **リネームされていない** (= まだ復旧に使える)。
        assert!(dir.join("settings.json.bak1").exists());
    }

    #[test]
    fn migrate_from_settings_json_no_json_returns_corrupted() {
        // JSON が一切無い dir では migration は失敗する (= caller は clean install に倒す)。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let err = match migrate_from_settings_json(dir) {
            Ok(_) => panic!("expected migration failure on empty dir"),
            Err(e) => e,
        };
        assert!(
            matches!(err, SettingsDbError::Corrupted(_)),
            "no JSON should map to Corrupted, got: {err:?}"
        );
    }

    #[test]
    fn section292_clean_install_defaults_persist_only_once() {
        let guard = DataDirOverrideGuard::new();
        let first = boot_settings_db(guard.path());
        assert_eq!(first.source, BootSource::CleanInstall);
        assert!(!first.settings.show_toolbar_sort);
        assert!(first.settings.show_facet_sort);
        let mut edited = first.settings.clone();
        edited.show_toolbar_sort = true;
        edited.show_facet_sort = false;
        first.db.unwrap().save_full(&edited).unwrap();
        let second = boot_settings_db(guard.path());
        assert_eq!(second.source, BootSource::LoadedExistingDb);
        assert!(second.settings.show_toolbar_sort);
        assert!(!second.settings.show_facet_sort);
    }

    #[test]
    fn section292_legacy_db_and_json_keep_top_sort_customization() {
        for json in [false, true] {
            for top in [None, Some(false), Some(true)] {
                let guard = DataDirOverrideGuard::new();
                let mut original = Settings::default();
                original.show_toolbar_sort = top.unwrap_or(true);
                original.toolbar_section_order.reverse();
                original.toolbar_sort_items = vec![crate::settings::SortOrder::DateDesc];
                original.toolbar_sort_display = crate::settings::ToolbarSectionDisplay::Buttons;
                if json {
                    let mut value = serde_json::to_value(&original).unwrap();
                    value.as_object_mut().unwrap().remove("show_facet_sort");
                    if top.is_none() {
                        value.as_object_mut().unwrap().remove("show_toolbar_sort");
                    }
                    std::fs::write(
                        guard.path().join("settings.json"),
                        serde_json::to_vec(&value).unwrap(),
                    )
                    .unwrap();
                } else {
                    let db = SettingsDb::create_new(guard.path()).unwrap();
                    db.save_full(&original).unwrap();
                    db.inner
                        .lock()
                        .unwrap()
                        .conn
                        .execute("DELETE FROM settings_kv WHERE key = 'show_facet_sort'", [])
                        .unwrap();
                    if top.is_none() {
                        db.inner
                            .lock()
                            .unwrap()
                            .conn
                            .execute(
                                "DELETE FROM settings_kv WHERE key = 'show_toolbar_sort'",
                                [],
                            )
                            .unwrap();
                    }
                }
                let boot = boot_settings_db(guard.path());
                assert_eq!(
                    boot.source,
                    if json {
                        BootSource::MigratedFromJson
                    } else {
                        BootSource::LoadedExistingDb
                    }
                );
                assert_eq!(boot.settings.show_toolbar_sort, top.unwrap_or(true));
                assert!(!boot.settings.show_facet_sort);
                assert_eq!(
                    boot.settings.toolbar_section_order,
                    original.toolbar_section_order
                );
                assert_eq!(
                    boot.settings.toolbar_sort_items,
                    original.toolbar_sort_items
                );
                assert_eq!(
                    boot.settings.toolbar_sort_display,
                    original.toolbar_sort_display
                );
            }
        }
    }

    #[test]
    fn boot_clean_install() {
        let guard = DataDirOverrideGuard::new();
        let outcome = boot_settings_db(guard.path());
        assert_eq!(outcome.source, BootSource::CleanInstall);
        assert!(outcome.db.is_some());
        // 続けて with_db 経由でアクセスできる (= GLOBAL_DB が populate されている)。
        with_db(|db| {
            let _ = db.load_into_settings().unwrap();
        })
        .unwrap();
    }

    #[test]
    fn boot_loads_existing_db() {
        let guard = DataDirOverrideGuard::new();
        let mut s = Settings::default();
        s.grid_cols = 6;
        {
            let db = SettingsDb::create_new(guard.path()).unwrap();
            db.save_full(&s).unwrap();
        }
        let outcome = boot_settings_db(guard.path());
        assert_eq!(outcome.source, BootSource::LoadedExistingDb);
        assert_eq!(outcome.settings.grid_cols, 6);
    }

    #[test]
    fn boot_preserves_main_and_backups_for_unknown_remote_video_encoder() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&Settings::default()).unwrap();
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        }
        let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
        conn.execute(
            "UPDATE settings_kv
             SET value = '\"FutureEncoder\"'
             WHERE key = 'remote_video_encoder'",
            [],
        )
        .unwrap();
        drop(conn);

        let outcome = boot_settings_db(dir);

        assert_eq!(outcome.source, BootSource::IncompatibleSettings);
        assert!(outcome.db.is_none());
        assert!(save_suppressed());
        assert!(dir.join("settings.db").is_file(), "main DB must remain");
        assert!(
            dir.join("settings.db.bak1").is_file(),
            "backup chain must remain"
        );
        assert_eq!(
            std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupted-"))
                .count(),
            0,
            "forward-incompatible settings must never be quarantined"
        );

        let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
        let stored: String = conn
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'remote_video_encoder'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(stored.contains("FutureEncoder"), "main DB was replaced");
    }

    #[test]
    fn older_reader_treats_rating_sort_as_incompatible_without_quarantine() {
        #[derive(serde::Deserialize)]
        enum OldSortOrder {
            FileName,
            FileNameDesc,
            Numeric,
            NumericDesc,
            DateAsc,
            DateDesc,
            SizeAsc,
            SizeDesc,
        }
        let written = serde_json::to_string(&crate::settings::SortOrder::RatingDesc).unwrap();
        assert!(serde_json::from_str::<OldSortOrder>(&written).is_err());

        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            let settings = Settings {
                sort_order: crate::settings::SortOrder::RatingDesc,
                rating_sort_unrated_position:
                    crate::rating_sort::RatingSortUnratedPosition::BelowAll,
                ..Default::default()
            };
            db.save_full(&settings).unwrap();
            let loaded = db.load_into_settings().unwrap();
            assert_eq!(loaded.sort_order, settings.sort_order);
            assert_eq!(
                loaded.rating_sort_unrated_position,
                settings.rating_sort_unrated_position
            );
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        }
        // A future variant stands in for RatingDesc when this code is the old reader.
        let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
        conn.execute(
            "UPDATE settings_kv SET value = '\"FutureRatingDesc\"' WHERE key = 'sort_order'",
            [],
        )
        .unwrap();
        drop(conn);
        let outcome = boot_settings_db(dir);
        assert_eq!(outcome.source, BootSource::IncompatibleSettings);
        assert!(save_suppressed());
        assert!(dir.join("settings.db").is_file());
        assert!(dir.join("settings.db.bak1").is_file());
        assert_eq!(
            std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .filter(|entry| { entry.file_name().to_string_lossy().contains(".corrupted-") })
                .count(),
            0
        );
        let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
        let stored: String = conn
            .query_row(
                "SELECT value FROM settings_kv WHERE key = 'sort_order'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, "\"FutureRatingDesc\"");
    }

    #[test]
    fn duration_settings_roundtrip_and_older_reader_preserves_incompatible_db() {
        #[derive(serde::Deserialize)]
        enum OldSortOrder {
            FileName,
            FileNameDesc,
            Numeric,
            NumericDesc,
            DateAsc,
            DateDesc,
            SizeAsc,
            SizeDesc,
            RatingAsc,
            RatingDesc,
        }
        for order in [
            crate::settings::SortOrder::DurationAsc,
            crate::settings::SortOrder::DurationDesc,
        ] {
            let wire = serde_json::to_string(&order).unwrap();
            let error = match serde_json::from_str::<OldSortOrder>(&wire) {
                Ok(_) => panic!("old sort enum must reject duration sort"),
                Err(error) => error,
            };
            assert!(matches!(
                classify_settings_deserialization_error(error),
                SettingsDbError::Incompatible(_)
            ));
        }
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            let mut settings = Settings {
                sort_order: crate::settings::SortOrder::DurationDesc,
                ..Default::default()
            };
            settings.facet_filter.duration_preset =
                Some(crate::settings::FacetDurationPreset::Range {
                    min: Some(1),
                    max: Some(10),
                });
            db.save_full(&settings).unwrap();
            let loaded = db.load_into_settings().unwrap();
            assert_eq!(loaded.sort_order, settings.sort_order);
            assert_eq!(
                loaded.facet_filter.duration_preset,
                settings.facet_filter.duration_preset
            );
            assert_eq!(loaded.toolbar_sort_items, settings.toolbar_sort_items);
            assert!(loaded.toolbar_sort_duration_options_migrated);
            assert!(loaded.toolbar_facet_duration_options_migrated);
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        }
        // This build's unknown variant exercises the same Incompatible boot path as an old build
        // reading DurationDesc, without compiling a separate historical executable.
        let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
        conn.execute(
            "UPDATE settings_kv SET value = '\"FutureDurationDesc\"' WHERE key = 'sort_order'",
            [],
        )
        .unwrap();
        drop(conn);
        let before_main = std::fs::read(dir.join("settings.db")).unwrap();
        let before_backup = std::fs::read(dir.join("settings.db.bak1")).unwrap();
        let outcome = boot_settings_db(dir);
        assert_eq!(outcome.source, BootSource::IncompatibleSettings);
        assert!(outcome.db.is_none());
        assert!(save_suppressed());
        assert_eq!(std::fs::read(dir.join("settings.db")).unwrap(), before_main);
        assert_eq!(
            std::fs::read(dir.join("settings.db.bak1")).unwrap(),
            before_backup
        );
        assert_eq!(
            std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupted-"))
                .count(),
            0
        );
    }

    #[test]
    fn page_count_settings_roundtrip_and_older_reader_preserves_incompatible_db() {
        #[derive(serde::Deserialize)]
        enum OldSortOrder {
            FileName,
            FileNameDesc,
            Numeric,
            NumericDesc,
            DateAsc,
            DateDesc,
            SizeAsc,
            SizeDesc,
            DurationAsc,
            DurationDesc,
            RatingAsc,
            RatingDesc,
        }
        for order in [
            crate::settings::SortOrder::PageCountAsc,
            crate::settings::SortOrder::PageCountDesc,
        ] {
            let wire = serde_json::to_string(&order).unwrap();
            let error = match serde_json::from_str::<OldSortOrder>(&wire) {
                Ok(_) => panic!("old sort enum must reject page count sort"),
                Err(error) => error,
            };
            assert!(matches!(
                classify_settings_deserialization_error(error),
                SettingsDbError::Incompatible(_)
            ));
        }
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            let settings = Settings {
                sort_order: crate::settings::SortOrder::PageCountDesc,
                ..Default::default()
            };
            db.save_full(&settings).unwrap();
            let loaded = db.load_into_settings().unwrap();
            assert_eq!(loaded.sort_order, settings.sort_order);
            assert_eq!(loaded.toolbar_sort_items, settings.toolbar_sort_items);
            assert!(loaded.toolbar_sort_page_count_options_migrated);

            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        }
        // Favorite view state is persisted separately from common settings.
        let favorite_path = dir.join("adjustment.db");
        let favorites = [
            crate::settings::SortOrder::PageCountAsc,
            crate::settings::SortOrder::PageCountDesc,
        ]
        .map(|order| {
            let mut state = crate::settings::FavoriteViewState::from_settings(&Settings::default());
            state.sort_order = order;
            (uuid::Uuid::new_v4(), state)
        });
        {
            let db = crate::adjustment_db::AdjustmentDb::open_at(&favorite_path).unwrap();
            for (id, state) in &favorites {
                db.set_favorite_view_state(*id, state).unwrap();
            }
        }
        {
            let db = crate::adjustment_db::AdjustmentDb::open_at(&favorite_path).unwrap();
            let loaded = db.load_all_favorite_view_states();
            for (id, state) in &favorites {
                assert_eq!(loaded.get(id), Some(state));
            }
        }
        #[derive(serde::Deserialize)]
        struct OldFavoriteViewState {
            #[serde(rename = "sort_order")]
            _sort_order: OldSortOrder,
        }
        let before_favorites = std::fs::read(&favorite_path).unwrap();
        {
            let conn = rusqlite::Connection::open_with_flags(
                &favorite_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            for (id, _) in &favorites {
                let raw: String = conn
                    .query_row(
                        "SELECT state_json FROM favorite_view_states WHERE favorite_id = ?1",
                        [id.to_string()],
                        |row| row.get(0),
                    )
                    .unwrap();
                let error = match serde_json::from_str::<OldFavoriteViewState>(&raw) {
                    Ok(_) => panic!("old favorite view reader must reject page count order"),
                    Err(error) => error,
                };
                assert!(matches!(
                    classify_settings_deserialization_error(error),
                    SettingsDbError::Incompatible(_)
                ));
            }
        }
        assert_eq!(std::fs::read(&favorite_path).unwrap(), before_favorites);
        let before_legacy_reads = std::fs::read(dir.join("settings.db")).unwrap();
        let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
        // Use the production typed DB reader with the previous version's enum.
        assert!(matches!(
            read_settings_kv_typed::<OldSortOrder>(&conn, "sort_order", || OldSortOrder::FileName),
            Err(SettingsDbError::Incompatible(_))
        ));
        assert!(matches!(
            read_settings_kv_typed::<Vec<OldSortOrder>>(&conn, "toolbar_sort_items", Vec::new),
            Err(SettingsDbError::Incompatible(_))
        ));
        assert_eq!(
            std::fs::read(dir.join("settings.db")).unwrap(),
            before_legacy_reads
        );
        // Exercise this build's Incompatible boot path without a historical executable.
        conn.execute(
            "UPDATE settings_kv SET value = '\"FuturePageCountDesc\"' WHERE key = 'sort_order'",
            [],
        )
        .unwrap();
        drop(conn);
        let before_main = std::fs::read(dir.join("settings.db")).unwrap();
        let before_backup = std::fs::read(dir.join("settings.db.bak1")).unwrap();
        let outcome = boot_settings_db(dir);
        assert_eq!(outcome.source, BootSource::IncompatibleSettings);
        assert!(outcome.db.is_none());
        assert!(save_suppressed());
        assert_eq!(std::fs::read(dir.join("settings.db")).unwrap(), before_main);
        assert_eq!(
            std::fs::read(dir.join("settings.db.bak1")).unwrap(),
            before_backup
        );
        assert_eq!(
            std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupted-"))
                .count(),
            0
        );
    }

    #[test]
    fn unknown_remote_video_encoder_is_incompatible_not_corrupted() {
        let dir = tempfile::tempdir().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        let future = serde_json::to_string("FutureEncoder").unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "UPDATE settings_kv SET value = ?1 WHERE key = ?2",
                params![future, "remote_video_encoder"],
            )
            .unwrap();
        let error = match db.load_into_settings() {
            Ok(_) => panic!("future remote video encoder must be rejected"),
            Err(error) => error,
        };
        assert!(matches!(error, SettingsDbError::Incompatible(_)));
    }

    #[test]
    fn unknown_remote_video_local_output_value_is_incompatible_not_corrupted() {
        let dir = tempfile::tempdir().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        let future = serde_json::to_string("FutureOutputMode").unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "UPDATE settings_kv SET value = ?1 WHERE key = ?2",
                params![future, "remote_video_hide_local_output"],
            )
            .unwrap();
        let error = match db.load_into_settings() {
            Ok(_) => panic!("future remote video output value must be rejected"),
            Err(error) => error,
        };
        assert!(matches!(error, SettingsDbError::Incompatible(_)));
    }

    #[test]
    fn unknown_remote_video_quality_is_incompatible_not_corrupted() {
        let dir = tempfile::tempdir().unwrap();
        let db = SettingsDb::create_new(dir.path()).unwrap();
        db.save_full(&Settings::default()).unwrap();
        let future = serde_json::to_string("FutureQuality").unwrap();
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "UPDATE settings_kv SET value = ?1 WHERE key = ?2",
                params![future, "remote_video_quality_default"],
            )
            .unwrap();
        let error = match db.load_into_settings() {
            Ok(_) => panic!("future remote video quality must be rejected"),
            Err(error) => error,
        };
        assert!(matches!(error, SettingsDbError::Incompatible(_)));
    }

    #[test]
    fn boot_migrates_from_json() {
        let guard = DataDirOverrideGuard::new();
        let mut s = Settings::default();
        s.grid_cols = 11;
        write_legacy_json(guard.path(), "settings.json", &s);
        let outcome = boot_settings_db(guard.path());
        assert_eq!(outcome.source, BootSource::MigratedFromJson);
        assert_eq!(outcome.settings.grid_cols, 11);
        assert!(!guard.path().join("settings.json").exists());
        assert!(guard.path().join("settings.db").exists());
    }

    #[test]
    fn boot_restores_from_bak_when_main_corrupted() {
        // bootstrapped DB を作ってから main を壊し、bak1 を別 dir で create_new + save 経由で
        // 用意して、boot が bak から復旧することを確認する。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        // 1) main を作って save (bootstrap_complete を立てる)
        let mut s = Settings::default();
        s.grid_cols = 21;
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&s).unwrap();
            // 2) bak1 として VACUUM INTO で snapshot を取る
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        }
        // 3) main を壊す (= NotADatabase になる程度に上書き)。
        //    WAL / SHM が残っていると open 時に「main は壊れているが WAL から戻る」可能性が
        //    あるため、まとめて削除しておく。
        std::fs::remove_file(dir.join("settings.db")).unwrap();
        std::fs::write(dir.join("settings.db"), b"GARBAGE-NOT-A-SQLITE-DB-CONTENT").unwrap();
        let _ = std::fs::remove_file(dir.join("settings.db-wal"));
        let _ = std::fs::remove_file(dir.join("settings.db-shm"));
        // 4) boot を回す。Corrupted 検出 → quarantine → bak1 から copy → open 成功。
        let outcome = boot_settings_db(dir);
        assert_eq!(outcome.source, BootSource::RestoredFromDbBackup);
        assert_eq!(outcome.settings.grid_cols, 21);
    }

    #[test]
    fn boot_recovers_released_singleton_value_from_backup_then_migrates_both_endpoints() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&Settings::default()).unwrap();
            {
                let inner = db.inner.lock().unwrap();
                inner
                    .conn
                    .execute(
                        "DELETE FROM schema_meta WHERE key = ?1",
                        params![SINGLETON_ENDPOINT_MIGRATION_META_KEY],
                    )
                    .unwrap();
                inner.conn.execute("INSERT INTO settings_kv(key, value) VALUES ('singleton_spread_placement_enabled', 'true')", []).unwrap();
                inner.conn.execute("DELETE FROM settings_kv WHERE key IN ('singleton_spread_first_enabled', 'singleton_spread_last_enabled')", []).unwrap();
            }
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        }
        std::fs::remove_file(dir.join("settings.db")).unwrap();
        std::fs::write(dir.join("settings.db"), b"GARBAGE-NOT-A-SQLITE-DB-CONTENT").unwrap();
        let _ = std::fs::remove_file(dir.join("settings.db-wal"));
        let _ = std::fs::remove_file(dir.join("settings.db-shm"));
        let outcome = boot_settings_db(dir);
        assert_eq!(outcome.source, BootSource::RestoredFromDbBackup);
        assert!(outcome.settings.singleton_spread_first_enabled);
        assert!(outcome.settings.singleton_spread_last_enabled);
        assert!(
            singleton_endpoint_marker_present(&outcome.db.unwrap().inner.lock().unwrap().conn)
                .unwrap()
        );
    }

    #[test]
    fn boot_failed_returns_default_with_suppress() {
        // 復旧の bak も json も無い + DB が transient で開けない状況をシミュレートする。
        // 簡単に作れるシナリオ: 「main は壊れている、bak も無い、json も無い」。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        std::fs::write(dir.join("settings.db"), b"GARBAGE").unwrap();
        let outcome = boot_settings_db(dir);
        assert_eq!(outcome.source, BootSource::FailedFallbackDefault);
        assert!(outcome.db.is_none());
        assert!(!outcome.settings.show_toolbar_sort);
        assert!(outcome.settings.show_facet_sort);
        // SAVE_SUPPRESSED が立っており、後続の with_db は SaveSuppressed で fail-fast する
        // (Codex P2 v8b-3 2026-05-14)。
        assert!(save_suppressed());
        let err = with_db(|_db| ()).expect_err("with_db should be suppressed");
        assert!(
            matches!(err, SettingsDbError::SaveSuppressed),
            "expected SaveSuppressed, got: {err:?}"
        );
    }

    #[test]
    fn concurrent_boots_dont_poison_session() {
        // Codex P2 v13b (2026-05-14): 並列 Settings::load() (= boot_settings_db) は
        // Phase 4 で撲滅予定だが、それまでの暫定で BOOT_LOCK + GLOBAL_DB fast-path で
        // 直列化する。2 番目以降の boot は FailedFallbackDefault に倒れず、
        // LoadedExistingDb を返すこと。
        //
        // テスト方針: data_dir override は process-global なので、本テスト内では
        // 1 スレッドで boot_settings_db を順番に 2 回呼ぶ。最初は CleanInstall、
        // 2 回目は GLOBAL_DB fast-path で LoadedExistingDb。これで「2 回目の boot で
        // AlreadyBootstrapped → FailedFallbackDefault → SAVE_SUPPRESSED」の事故を
        // 起こさないことを確認する。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let first = boot_settings_db(dir);
        assert_eq!(first.source, BootSource::CleanInstall);
        assert!(first.db.is_some());
        assert!(!save_suppressed());
        // 2 回目の boot: GLOBAL_DB に既に Arc があるので fast-path に乗る。
        let second = boot_settings_db(dir);
        assert_eq!(
            second.source,
            BootSource::LoadedExistingDb,
            "second boot should hit fast path, not re-run decision tree"
        );
        assert!(second.db.is_some());
        // SAVE_SUPPRESSED は依然 OFF (= 2 回目の boot で poison されない)。
        assert!(!save_suppressed());
    }

    #[test]
    fn boot_clears_save_suppressed_on_success() {
        // 成功 boot の後は save 抑止が解除されていること (= 直前のテストの状態が残らない)。
        let guard = DataDirOverrideGuard::new();
        // 強制的に suppressed 状態を作る → boot が成功して解除されるか確認。
        set_save_suppressed(true);
        let outcome = boot_settings_db(guard.path());
        assert_eq!(outcome.source, BootSource::CleanInstall);
        assert!(!save_suppressed());
        with_db(|_db| ()).expect("with_db should succeed after a fresh boot");
    }

    #[test]
    fn settings_family_nested_leases_release_on_last_drop_even_out_of_order() {
        let _guard = DataDirOverrideGuard::new();
        let outer = acquire_settings_family_read_lease().expect("outer lease");
        let inner = acquire_settings_family_read_lease().expect("nested lease");
        drop(outer);
        SETTINGS_FAMILY_READ_DEPTH.with(|depth| assert_eq!(depth.get(), 1));
        {
            let (state, _) = settings_family_access();
            let state = state.lock().unwrap();
            assert_eq!(state.active_outer_leases, 1);
            assert_eq!(state.phase, SettingsFamilyAccessPhase::Active);
        }
        drop(inner);
        SETTINGS_FAMILY_READ_DEPTH.with(|depth| assert_eq!(depth.get(), 0));
        let (state, _) = settings_family_access();
        assert_eq!(state.lock().unwrap().active_outer_leases, 0);
    }

    #[test]
    fn settings_family_quiesce_drains_existing_outer_and_rejects_new_thread() {
        let _guard = DataDirOverrideGuard::new();
        let active = acquire_settings_family_read_lease().expect("active lease");
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            tx.send(quiesce_settings_family()).unwrap();
        });
        {
            let (state, changed) = settings_family_access();
            let mut state = state.lock().unwrap();
            while matches!(state.phase, SettingsFamilyAccessPhase::Active) {
                state = changed.wait(state).unwrap();
            }
            assert!(matches!(
                state.phase,
                SettingsFamilyAccessPhase::Quiescing(_)
            ));
        }
        let rejected = std::thread::spawn(|| {
            matches!(
                acquire_settings_family_read_lease(),
                Err(SettingsDbError::SettingsFamilyQuiescing)
            )
        })
        .join()
        .expect("admission thread");
        assert!(rejected, "new thread must be rejected while quiescing");
        assert!(
            rx.try_recv().is_err(),
            "quiesce must wait for the active lease"
        );
        drop(active);
        let permit = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("quiesce completion")
            .expect("mutation permit");
        permit.validate().expect("current generation");
        permit.resume_local().expect("resume active domain");
        worker.join().unwrap();
    }

    #[test]
    fn settings_family_busy_precedes_save_suppression_during_mutation() {
        let _guard = DataDirOverrideGuard::new();
        let permit = quiesce_settings_family().expect("mutation permit");
        set_save_suppressed(true);
        assert!(matches!(
            with_db(|_| ()),
            Err(SettingsDbError::SettingsFamilyQuiescing)
        ));
        set_save_suppressed(false);
        permit.resume_local().expect("resume active domain");
    }

    /// 2026-05-17 事故ガード回帰テスト: `with_db` は `GLOBAL_DB` の dir と
    /// `data_dir::get()` の不一致を検出したら `SaveSuppressed` を返し、
    /// `SAVE_SUPPRESSED` を永続的に立てること。旧仕様の「new dir に re-boot して
    /// 再ルートする」は本番 APPDATA を defaults で踏み潰す事故 (2026-05-16 夜) を
    /// 起こすので塞いだ。
    #[test]
    fn with_db_data_dir_mismatch_suppresses_save() {
        // 1) 最初の dir で boot して GLOBAL_DB = Some((dir_a, db_a)) にする。
        let guard_a = DataDirOverrideGuard::new();
        let outcome = boot_settings_db(guard_a.path());
        assert_eq!(outcome.source, BootSource::CleanInstall);
        assert!(outcome.db.is_some());
        assert!(!save_suppressed());

        // 2) GLOBAL_DB は (dir_a, _) のまま、`TEST_OVERRIDE` だけ別 dir に差し替える。
        //    DataDirOverrideGuard::Drop は GLOBAL_DB を None にしてしまうので、ここでは
        //    `set_test_override` だけを直接呼んで「TEST_OVERRIDE と GLOBAL_DB が
        //    不一致」状態を意図的に作る。
        let tmp_b = tempfile::TempDir::new().expect("tempdir b");
        crate::data_dir::set_test_override(Some(tmp_b.path().to_path_buf()));

        // 3) with_db を呼ぶと "data_dir changed" 検知で SaveSuppressed を返すこと。
        let err = with_db(|_db| ()).expect_err("with_db should refuse mismatched data_dir");
        assert!(
            matches!(err, SettingsDbError::SaveSuppressed),
            "expected SaveSuppressed, got: {err:?}"
        );
        // 4) `SAVE_SUPPRESSED` は立ったままで、続く with_db も即 fail する。
        assert!(save_suppressed());
        let err2 = with_db(|_db| ()).expect_err("after suppression, with_db keeps failing");
        assert!(matches!(err2, SettingsDbError::SaveSuppressed));

        // 5) `guard_a` の Drop で GLOBAL_DB / TEST_OVERRIDE / SAVE_SUPPRESSED が片付く。
        //    GLOBAL_DB は dir_a の handle を持ったまま test を抜けるので、Drop が
        //    `reset_global_for_test()` で確実にクリアする必要がある (旧 app/tests.rs
        //    の OverrideGuard はこれを呼んでおらず、2026-05-17 事故の遠因だった)。
    }

    #[test]
    fn migrate_applies_load_time_migrations() {
        // Codex P2 v8b-1 (2026-05-14): nil-UUID favorite が複数あっても save_full が
        // PRIMARY KEY 衝突しない (= sanitize で個別 UUID が振られる)。
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        // 旧形式の favorite (= 文字列で path だけ書く) を 2 つ持つ JSON を用意。
        // Settings の Deserialize 実装が Legacy 形式を受け付け、id = Uuid::nil() として
        // load される (sanitize 前)。
        let raw = r#"{
            "favorites": ["C:\\A", "C:\\B"],
            "vst3_plugin_path": "C:\\X.vst3",
            "vst3_plugin_state": "AAA"
        }"#;
        std::fs::write(dir.join("settings.json"), raw).unwrap();
        let (_, loaded) =
            migrate_from_settings_json(dir).expect("migration should succeed with sanitize");
        assert_eq!(loaded.favorites.len(), 2);
        // 両方の id が nil でなく、かつ異なることを確認 (sanitize で新規 UUID 発行済み)。
        assert!(!loaded.favorites[0].id.is_nil());
        assert!(!loaded.favorites[1].id.is_nil());
        assert_ne!(loaded.favorites[0].id, loaded.favorites[1].id);
        // vst3 legacy が Vec に流れていること。
        assert_eq!(loaded.vst3_plugins.len(), 1);
        assert_eq!(loaded.vst3_plugin_path, None);
        assert_eq!(loaded.vst3_plugin_state, None);
    }
}

#[cfg(test)]
mod playback_speed_cycle_tests {
    use super::*;

    #[test]
    fn playback_speed_cycle_db_save_reload_and_missing_key() {
        let db = SettingsDb::open_in_memory_for_test().unwrap();
        let settings = crate::settings::Settings {
            video_speed_cycle: vec![0.5, 1.25, 3.0],
            ..Default::default()
        };
        db.save_full(&settings).unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().video_speed_cycle,
            settings.video_speed_cycle
        );
        db.inner
            .lock()
            .unwrap()
            .conn
            .execute(
                "DELETE FROM settings_kv WHERE key = 'video_speed_cycle'",
                [],
            )
            .unwrap();
        assert_eq!(
            db.load_into_settings().unwrap().video_speed_cycle,
            vec![1.0, 1.5, 2.0]
        );
    }
}
