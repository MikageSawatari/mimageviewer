//! 明示操作によるポータブル・メタ情報のエクスポート / インポート。
//!
//! 既存の `mimageviewer.dat`（編集情報の自動 sidecar）とは責務を分離し、
//! `mimageviewer.meta.miv` directory に、フォルダ単位で分割したユーザー作成メタ情報をまとめる。
//! 自動 sidecar の設定が OFF でも、この manifest 単体で別環境へ復元できる。
//! このモジュールの公開 API は worker スレッドから呼ぶこと。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const SIDECAR_FILENAME: &str = crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME;
/// v2.7.0では安定化のため非公開にしたが、v2.8.0の継続開発で再び有効化する。
/// 未リリース機能を緊急にrelease buildから外す場合だけ、このgateをfalseへ戻す。
pub(crate) const UI_ENABLED: bool = true;

/// Worker-only semantic validation/backup reused by image-folder conversion.
/// This reads a single page through the same typed family readers as transfer;
/// it does not create a transfer bundle or copy source sync receipts.
pub(crate) fn folder_zip_page_backup(
    data_dir: &Path,
    path: &Path,
) -> Result<crate::sidecar::SidecarEntry, String> {
    let cancel = AtomicBool::new(false);
    let mut entries = vec![
        make_enumerated(path, "page".into(), PortableEntryKind::File, &cancel)
            .map_err(|e| e.to_string())?,
    ];
    attach_metadata(data_dir, &mut entries, &cancel, &mut |_| {}).map_err(|e| e.to_string())?;
    let entry = entries.pop().unwrap().portable;
    validate_page_state(&entry.page_state, "page").map_err(|e| e.to_string())?;
    let state = entry.page_state;
    Ok(crate::sidecar::SidecarEntry {
        adjust: state.adjustment,
        mask: state.mask,
        conceal: state.conceal,
        local_adjust_layers: state.local_adjust_layers.map(std::sync::Arc::new),
        export_crop: state.export_crop,
        comic: state.comic,
        tags: None,
    })
}
const FORMAT_NAME: &str = "mimageviewer-portable-metadata";
const SHARD_FORMAT_NAME: &str = "mimageviewer-portable-metadata-shard";
const FORMAT_VERSION: u32 = 15;
const AUTO_TAG_FORMAT_VERSION: u32 = 15;

mod auto_tag_transfer;
use auto_tag_transfer::PortableAutoTags;
const TRANSCRIPT_FORMAT_VERSION: u32 = 14;
const COVER_CROP_FORMAT_VERSION: u32 = 13;
const COMPOSITION_FORMAT_VERSION: u32 = 11;
const AI_CAPTION_FORMAT_VERSION: u32 = 12;
const SPREAD_SHIFT_FORMAT_VERSION: u32 = 10;
const LEGACY_FORMAT_VERSION: u32 = 9;
const PREVIOUS_FORMAT_VERSION: u32 = 8;
const RELEASED_FORMAT_VERSION: u32 = 7;
const BUNDLE_MANIFEST_FILENAME: &str = "manifest.json";
const GENERATIONS_DIRNAME: &str = "generations";
const SHARDS_DIRNAME: &str = "shards";
const SHARD_EXTENSION: &str = "jsonl";
const EXPORT_BATCH_ENTRIES: usize = 4_096;
/// Importはこのいずれかへ達した時点でdurable commitする。item内はSAVEPOINTで
/// 隔離するため、1件の不正値は同じbatchの他itemを巻き戻さない。
///
/// プロセス異常終了時は現在batch（最大この予算）だけがrollbackされ、完了済みbatchは
/// 保持される。明示キャンセルと通常の走査エラーでは現在batchもcommitしてから終端へ進む。
const IMPORT_TRANSACTION_BATCH_ENTRIES: usize = 256;
const IMPORT_TRANSACTION_BATCH_BYTES: usize = 64 * 1024 * 1024;
const IMPORT_TRANSACTION_BATCH_TIME: std::time::Duration = std::time::Duration::from_millis(500);
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// 総exportサイズではなく、単一の物理項目recordにだけ適用する防御上限。
const MAX_RECORD_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SHARD_HEADER_BYTES: u64 = 256 * 1024;
const MAX_PATH_CHARS: usize = 32_768;
const MAX_MEMBER_KEY_CHARS: usize = 65_536;
const MAX_TITLE_CHARS: usize = 1_024;
const MAX_BOOKMARKS_PER_ENTRY: usize = 100_000;
const MAX_RECURSION_DEPTH: usize = 40;
const MAX_MASK_PIXELS: u64 = 100_000_000;
const MAX_MASK_BYTES: usize = 64 * 1024 * 1024;
const MAX_VIDEO_THUMB_BYTES: usize = 16 * 1024 * 1024;
const MAX_REPORTED_PATHS: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferPhase {
    Scanning,
    ReadingMetadata,
    WritingSidecar,
    ReadingSidecar,
    Importing,
}

#[derive(Clone, Debug)]
pub struct TransferProgress {
    pub phase: TransferPhase,
    pub processed: usize,
    pub total: usize,
    pub current_path: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportSummary {
    pub entries: usize,
    pub ratings: usize,
    pub tagged_items: usize,
    pub timed_bookmarks: usize,
    pub book_bookmarks: usize,
    pub page_states: usize,
    pub container_states: usize,
    pub spread_shifts: usize,
    pub compositions: usize,
    pub auto_tags: usize,
    pub ai_captions: usize,
    pub transcripts: usize,
    pub thumbnail_pins: usize,
    /// セキュリティ上再帰しなかったjunction / symlink directoryの数。
    pub skipped_reparse_directories: usize,
    /// UIへ表示する先頭分。総数は`skipped_reparse_directories`を参照する。
    pub skipped_reparse_paths: Vec<String>,
    #[cfg(test)]
    pub metadata_batches: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportPreview {
    pub entries: usize,
    pub existing_entries: usize,
    pub missing_entries: usize,
    pub kind_mismatch_entries: usize,
    pub changed_files: usize,
    pub recursive: bool,
    pub exported_at_ms: i64,
    pub spread_shift_additions: usize,
    pub spread_shift_replacements: usize,
    pub spread_shift_removals: usize,
    pub composition_additions: usize,
    pub composition_replacements: usize,
    pub composition_removals: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ImportSummary {
    pub total_entries: usize,
    pub applied_entries: usize,
    pub skipped_missing: usize,
    pub skipped_kind_mismatch: usize,
    pub skipped_changed: usize,
    pub failed_entries: usize,
    /// UIへ表示する項目単位失敗の先頭分。総数は`failed_entries`を参照する。
    pub failed_items: Vec<ImportFailure>,
    pub cancelled: bool,
    /// preflight後の2回目の走査、または終端cache再取得で失敗した場合の終端エラー。
    /// それ以前にcommitしたbatchは保持される。
    pub incomplete_error: Option<String>,
    pub changed: ImportChangedSections,
    /// Changes that were durably committed by the import writer.  This is kept
    /// separate from `changed`, which describes sections present in the bundle.
    pub committed: ImportCommittedChanges,
    #[cfg(test)]
    pub transaction_batches: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportCommittedChanges {
    pub store_mutations: crate::rename_key_migration::StoreMutationEffects,
    pub rotation_keys: BTreeSet<String>,
    /// Actual spread-row additions/replacements/removals, published after commit.
    pub spread_keys: BTreeSet<String>,
    /// Physical items whose caption was changed or removed, published after commit.
    pub auto_tags: usize,
    pub ai_captions: usize,
    pub transcripts: usize,
    pub video_pins: usize,
    pub folder_pins: usize,
    pub spread_shift_additions: usize,
    pub spread_shift_replacements: usize,
    pub spread_shift_removals: usize,
    /// Actual changed logical scope keys, published only after batch commit.
    pub spread_shift_scopes: BTreeSet<String>,
    /// Captured logical roots with committed Set additions/replacements.
    pub spread_shift_observation_roots: BTreeSet<PathBuf>,
    pub composition_additions: usize,
    pub composition_replacements: usize,
    pub composition_removals: usize,
    pub composition_scopes: BTreeSet<String>,
    pub composition_observation_roots: BTreeSet<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportFailure {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportChangedSections {
    pub ratings: bool,
    pub tags: bool,
    pub timed_bookmarks: bool,
    pub book_bookmarks: bool,
    pub page_state: bool,
    pub container_state: bool,
    pub spread_shift: bool,
    pub composition: bool,
    pub auto_tags: bool,
    pub ai_captions: bool,
    pub transcripts: bool,
    pub thumbnail_pins: bool,
}

impl ImportChangedSections {
    /// 索引通知・表示の失効は同じSTORESの宣言から決める。
    pub(crate) fn store_mutations(self) -> crate::rename_key_migration::StoreMutationEffects {
        use crate::rename_key_migration::{STORES, StoreDisplayCache, StoreMutationEffects};
        let mut effects = StoreMutationEffects::default();
        for descriptor in STORES {
            let changed = match descriptor.derived_text {
                Some(crate::derived_text::DerivedTextKind::Caption) => self.ai_captions,
                Some(crate::derived_text::DerivedTextKind::Transcript) => self.transcripts,
                None => {
                    self.auto_tags && descriptor.display_cache == Some(StoreDisplayCache::AutoTag)
                }
            };
            if changed {
                effects.record_rows_changed(descriptor, 1);
            }
            if self.thumbnail_pins && descriptor.display_cache == Some(StoreDisplayCache::Caption) {
                effects.record_display_cache_stale(descriptor);
            }
        }
        effects
    }
}

impl ManifestSections {
    fn changed(self) -> ImportChangedSections {
        ImportChangedSections {
            ratings: self.ratings,
            tags: self.tags,
            timed_bookmarks: self.timed_bookmarks,
            book_bookmarks: self.book_bookmarks,
            page_state: self.page_state,
            container_state: self.container_state,
            spread_shift: self.spread_shift,
            composition: self.composition,
            auto_tags: self.auto_tags,
            ai_captions: self.ai_captions,
            transcripts: self.transcripts,
            thumbnail_pins: self.thumbnail_pins,
        }
    }
}

pub struct ImportPageStateSnapshot {
    pub adjusted: std::collections::BTreeSet<String>,
    pub local_adjusted: std::collections::BTreeSet<String>,
    pub masked: std::collections::BTreeSet<String>,
    pub concealed: std::collections::BTreeSet<String>,
    pub comic: std::collections::BTreeSet<String>,
    pub rotated: std::collections::BTreeMap<String, crate::rotation_db::Rotation>,
    pub cropped: std::collections::BTreeSet<String>,
}

/// import完了後の全体編集badge索引をworker上で再構築する。UI側は各Setの所有権を
/// swapするだけなので、巨大familyの削除走査をUI frameへ持ち込まない。
pub fn load_import_page_state_snapshot(
    data_dir: &Path,
) -> Result<ImportPageStateSnapshot, TransferError> {
    load_import_page_state_snapshot_cancellable(data_dir, &AtomicBool::new(false))
}

/// 終端refresh worker向け。各DBの全体索引取得間で終了専用cancelを確認する。
pub fn load_import_page_state_snapshot_cancellable(
    data_dir: &Path,
    cancel: &AtomicBool,
) -> Result<ImportPageStateSnapshot, TransferError> {
    let adjusted = load_import_key_set(
        &data_dir.join("adjustment.db"),
        "SELECT page_path FROM page_params",
        cancel,
    )?;
    let local_adjusted = load_import_key_set(
        &data_dir.join("local_adjust.db"),
        "SELECT page_path FROM local_adjust_pages",
        cancel,
    )?;
    let masked = load_import_key_set(
        &data_dir.join("mask.db"),
        "SELECT path FROM masks WHERE path NOT LIKE '\\_\\_slot\\_%' ESCAPE '\\'",
        cancel,
    )?;
    let concealed = load_import_key_set(
        &data_dir.join("conceal.db"),
        "SELECT page_path FROM conceal_entries
         WHERE page_path NOT LIKE '\\_\\_slot\\_%' ESCAPE '\\'",
        cancel,
    )?;
    let comic = load_import_key_set(
        &data_dir.join("comic.db"),
        "SELECT page_path FROM comic_entries",
        cancel,
    )?;
    check_cancel(cancel)?;
    let conn = open_readonly(&data_dir.join("rotation.db"))?;
    let mut statement = conn
        .prepare("SELECT path, angle FROM rotations WHERE angle != 0")
        .map_err(db_error)?;
    let mut rows = statement.query([]).map_err(db_error)?;
    let mut rotated = std::collections::BTreeMap::new();
    let mut processed = 0usize;
    while let Some(row) = rows.next().map_err(db_error)? {
        if processed % 512 == 0 {
            check_cancel(cancel)?;
        }
        let angle = crate::rotation_db::Rotation::from_degrees(row.get(1).map_err(db_error)?);
        if !angle.is_none() {
            rotated.insert(row.get::<_, String>(0).map_err(db_error)?, angle);
        }
        processed = processed.saturating_add(1);
    }
    check_cancel(cancel)?;
    let cropped = load_import_key_set(
        &data_dir.join("export_crop.db"),
        "SELECT page_path FROM export_crop_pages",
        cancel,
    )?;
    Ok(ImportPageStateSnapshot {
        adjusted,
        local_adjusted,
        masked,
        concealed,
        comic,
        rotated,
        cropped,
    })
}

fn load_import_key_set(
    path: &Path,
    sql: &str,
    cancel: &AtomicBool,
) -> Result<std::collections::BTreeSet<String>, TransferError> {
    check_cancel(cancel)?;
    let conn = open_readonly(path)?;
    let mut statement = conn.prepare(sql).map_err(db_error)?;
    let mut rows = statement.query([]).map_err(db_error)?;
    let mut keys = std::collections::BTreeSet::new();
    let mut processed = 0usize;
    while let Some(row) = rows.next().map_err(db_error)? {
        if processed % 512 == 0 {
            check_cancel(cancel)?;
        }
        keys.insert(row.get::<_, String>(0).map_err(db_error)?);
        processed = processed.saturating_add(1);
    }
    check_cancel(cancel)?;
    Ok(keys)
}

#[derive(Debug)]
pub enum TransferError {
    Cancelled,
    Io(String),
    Invalid(String),
    Database(String),
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "キャンセルされました"),
            Self::Io(message) => write!(f, "ファイル操作に失敗しました: {message}"),
            Self::Invalid(message) => write!(f, "メタ情報ファイルが不正です: {message}"),
            Self::Database(message) => write!(f, "メタ情報DBの操作に失敗しました: {message}"),
        }
    }
}

impl std::error::Error for TransferError {}

#[cfg(test)]
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    exported_at_ms: i64,
    recursive: bool,
    sections: ManifestSections,
    entries: Vec<PortableEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BundleManifest {
    format: String,
    version: u32,
    generation: String,
    exported_at_ms: i64,
    recursive: bool,
    sections: ManifestSections,
    shard_count: u64,
    entry_count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ShardHeader {
    format: String,
    version: u32,
    generation: String,
    folder: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct ManifestSections {
    ratings: bool,
    tags: bool,
    timed_bookmarks: bool,
    book_bookmarks: bool,
    #[serde(default)]
    page_state: bool,
    #[serde(default)]
    container_state: bool,
    #[serde(default)]
    spread_shift: bool,
    #[serde(default)]
    composition: bool,
    #[serde(default)]
    auto_tags: bool,
    #[serde(default)]
    ai_captions: bool,
    #[serde(default)]
    transcripts: bool,
    #[serde(default)]
    thumbnail_pins: bool,
}

impl Default for ManifestSections {
    fn default() -> Self {
        Self {
            ratings: true,
            tags: true,
            timed_bookmarks: true,
            book_bookmarks: true,
            page_state: true,
            container_state: true,
            spread_shift: true,
            composition: true,
            auto_tags: true,
            ai_captions: true,
            transcripts: true,
            thumbnail_pins: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PortableEntryKind {
    File,
    Directory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PortableMediaKind {
    Directory,
    Image,
    Video,
    Audio,
    Zip,
    Pdf,
    ConvertibleArchive,
    OtherFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PortableVirtualKeyBase {
    Source,
    ConvertedCache,
}

impl Default for PortableVirtualKeyBase {
    fn default() -> Self {
        Self::Source
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FileFingerprint {
    size: u64,
    modified_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableEntry {
    path: String,
    kind: PortableEntryKind,
    media_kind: PortableMediaKind,
    virtual_key_base: PortableVirtualKeyBase,
    container_key_base: PortableVirtualKeyBase,
    fingerprint: Option<FileFingerprint>,
    rating: Option<PortableRating>,
    #[serde(default)]
    tags: Vec<PortableTag>,
    tags_decided: bool,
    #[serde(default)]
    timed_bookmarks: Vec<PortableTimedBookmark>,
    #[serde(default)]
    book_bookmarks: Vec<PortableBookBookmark>,
    #[serde(default, skip_serializing_if = "PortablePageState::is_empty")]
    page_state: PortablePageState,
    #[serde(default, skip_serializing_if = "PortableContainerState::is_empty")]
    container_state: PortableContainerState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spread_shift_family: Option<PortableSpreadShiftFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    composition_family: Option<PortableCompositionFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ai_caption: Option<PortableAiCaption>,
    /// Missing leaves the layer alone; explicit null deletes all three tables.
    #[serde(
        default,
        deserialize_with = "auto_tag_transfer::deserialize_presence",
        skip_serializing_if = "Option::is_none"
    )]
    auto_tags: Option<Option<PortableAutoTags>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transcript: Option<PortableTranscript>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    nested_containers: Vec<PortableNestedContainer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    video_pin: Option<PortableVideoPin>,
    #[serde(default)]
    virtual_items: Vec<PortableVirtualItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PortableTranscript {
    audio_stream: usize,
    model_id: String,
    config_version: i64,
    lang: String,
    duration_ms: u64,
    segments: Vec<crate::transcript_db::TranscriptSegment>,
    removed_counts: crate::transcript_db::RemovedCounts,
    mtime: i64,
    size: u64,
    created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PortableAiCaption {
    #[serde(default)]
    rotation: i32,
    model_id: String,
    prompt_version: i64,
    lang: String,
    caption: String,
    visible_text: String,
    keywords: Vec<String>,
    cover_ref: String,
    mtime_ms: i64,
    size: u64,
    created_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableVirtualItem {
    member_key: String,
    rating: Option<PortableRating>,
    #[serde(default)]
    tags: Vec<PortableTag>,
    tags_decided: bool,
    #[serde(default, skip_serializing_if = "PortablePageState::is_empty")]
    page_state: PortablePageState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableTag {
    name: String,
    /// `tags.db.item_tags.applied_at` と同じUnix秒。
    applied_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PortablePageState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rotation_degrees: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adjustment: Option<crate::adjustment::AdjustParams>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mask: Option<crate::sidecar::SidecarMask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conceal: Option<crate::sidecar::SidecarMask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_adjust_layers: Option<Vec<local_adjust_core::LocalAdjustmentLayer>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    export_crop: Option<crate::export_crop::CropSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    comic: Option<Vec<comic_core::AnnotationObject>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view_trim: Option<crate::view_trim::ViewTrimPageOverride>,
}

impl PortablePageState {
    fn is_empty(&self) -> bool {
        self.rotation_degrees.is_none()
            && self.adjustment.is_none()
            && self.mask.is_none()
            && self.conceal.is_none()
            && self.local_adjust_layers.is_none()
            && self.export_crop.is_none()
            && self.comic.is_none()
            && self.view_trim.is_none()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PortableContainerState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spread: Option<PortableSpreadState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    final_cover_spread: Option<crate::settings::FinalCoverSpreadPreference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    singleton_spread_placement: Option<crate::settings::SingletonSpreadPlacementPreference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    singleton_spread_endpoints: Option<crate::settings::SingletonSpreadEndpointPreferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page_alone_preferences: Option<crate::settings::PageAlonePreferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view_trim: Option<crate::view_trim::ViewTrimBookState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder_thumb_pin: Option<PortableFolderThumbPin>,
}

impl PortableContainerState {
    fn is_empty(&self) -> bool {
        self.spread.is_none()
            && self.final_cover_spread.is_none()
            && self.singleton_spread_placement.is_none()
            && self.singleton_spread_endpoints.is_none()
            && self.page_alone_preferences.is_none()
            && self.view_trim.is_none()
            && self.folder_thumb_pin.is_none()
    }

    fn has_view_state(&self) -> bool {
        self.spread.is_some()
            || self.final_cover_spread.is_some()
            || self.singleton_spread_placement.is_some()
            || self.singleton_spread_endpoints.is_some()
            || self.page_alone_preferences.is_some()
            || self.view_trim.is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableNestedContainer {
    member_key: String,
    #[serde(default)]
    state: PortableContainerState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableSpreadShiftFamily {
    coverage: crate::book_scope::BookScopeCoverage,
    scopes: Vec<PortableSpreadShiftScope>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableSpreadShiftScope {
    scope_prefix: String,
    anchor_ref: crate::spread_shift::SpreadShiftPageRef,
}

/// Logical KeepDrive scopes, independent of the spread/trim source-cache origin.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableCompositionFamily {
    coverage: crate::book_scope::BookScopeCoverage,
    scopes: Vec<PortableCompositionScope>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableCompositionScope {
    scope_prefix: String,
    composition: crate::book_composition::BookComposition,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct PortableSpreadState {
    mode: i32,
    flow: i32,
    direction: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableFolderThumbPin {
    source_kind: String,
    source_rel: String,
    source_entry: Option<String>,
    source_page: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_pin_cover_crop"
    )]
    cover_crop: Option<[u32; 4]>,
}

// Preserve a malformed crop as an invalid value so import can report it while retaining the pin.
fn deserialize_pin_cover_crop<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<[u32; 4]>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_value(value).unwrap_or([u32::MAX; 4])))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableVideoPin {
    pin_pts_secs: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thumb_webp_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thumb_pts_secs: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableRating {
    stars: u8,
    rated_at_ms: Option<i64>,
    kind: Option<String>,
    entry_name: Option<String>,
    page_num: Option<u32>,
    dir_prefix: Option<String>,
    archive_format: Option<String>,
    zipdir_is_archive: Option<bool>,
    zipdir_representative: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableTimedBookmark {
    pts_secs: f64,
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thumb_webp_base64: Option<String>,
    created_at_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PortableBookBookmark {
    container_kind: String,
    page_kind: String,
    page_value: String,
    page_index_hint: usize,
    created_at_ms: i64,
    title: Option<String>,
}

struct EnumeratedEntry {
    path: PathBuf,
    portable: PortableEntry,
}

struct ShardedEnumeratedEntry {
    shard_path: PathBuf,
    entry: EnumeratedEntry,
}

#[derive(Default)]
struct BundleCounts {
    shards: u64,
    entries: u64,
}

/// `root` と同じフォルダの固定 sidecar directory へエクスポートする。
/// folder shardをbatch単位で逐次生成し、完成したgenerationだけをpointerで公開する。
pub fn export_at<F>(
    data_dir: &Path,
    root: &Path,
    recursive: bool,
    cancel: &AtomicBool,
    mut progress: F,
) -> Result<ExportSummary, TransferError>
where
    F: FnMut(TransferProgress),
{
    validate_root(root)?;
    progress(TransferProgress {
        phase: TransferPhase::Scanning,
        processed: 0,
        total: 0,
        current_path: None,
    });

    let exported_at_ms = now_ms();
    let generation = uuid::Uuid::new_v4().simple().to_string();
    let mut staging = BundleStaging::create(root, &generation)?;
    let mut summary = ExportSummary::default();
    let mut counts = BundleCounts::default();
    let mut batch = Vec::with_capacity(EXPORT_BATCH_ENTRIES);
    let mut visited = DiskDuplicateGuard::new()?;
    let _ = visited.insert(&crate::fs_entry::directory_visit_key(root))?;
    let shards_dir = staging.shards_dir();
    let export_result = export_directory_shard(
        data_dir,
        root,
        root,
        recursive,
        0,
        &generation,
        &shards_dir,
        cancel,
        &mut progress,
        &mut visited,
        &mut batch,
        &mut counts,
        &mut summary,
    );
    if let Err(error) = export_result {
        staging.abort();
        return Err(error);
    }
    flush_export_batch(
        data_dir,
        &mut batch,
        cancel,
        &mut progress,
        &mut counts,
        &mut summary,
    )?;
    check_cancel(cancel)?;

    let manifest = BundleManifest {
        format: FORMAT_NAME.to_string(),
        version: FORMAT_VERSION,
        generation,
        exported_at_ms,
        recursive,
        sections: ManifestSections::default(),
        shard_count: counts.shards,
        entry_count: counts.entries,
    };
    validate_bundle_manifest(&manifest)?;
    progress(TransferProgress {
        phase: TransferPhase::WritingSidecar,
        processed: 0,
        total: usize_from_count(manifest.entry_count, "項目数")?,
        current_path: Some(SIDECAR_FILENAME.to_string()),
    });
    staging.publish(&manifest, cancel)?;
    progress(TransferProgress {
        phase: TransferPhase::WritingSidecar,
        processed: usize_from_count(manifest.entry_count, "項目数")?,
        total: usize_from_count(manifest.entry_count, "項目数")?,
        current_path: Some(SIDECAR_FILENAME.to_string()),
    });
    Ok(summary)
}

/// sidecar を検証し、適用前の確認画面に必要な件数を返す。DB は変更しない。
pub fn inspect_import_at<F>(
    root: &Path,
    cancel: &AtomicBool,
    progress: F,
) -> Result<ImportPreview, TransferError>
where
    F: FnMut(TransferProgress),
{
    inspect_import_impl(None, root, cancel, progress)
}

/// Include the covered shift additions/replacements/removals in the one confirmation.
pub fn inspect_import_with_data_at<F>(
    data_dir: &Path,
    root: &Path,
    cancel: &AtomicBool,
    progress: F,
) -> Result<ImportPreview, TransferError>
where
    F: FnMut(TransferProgress),
{
    inspect_import_impl(Some(data_dir), root, cancel, progress)
}

fn inspect_import_impl<F>(
    data_dir: Option<&Path>,
    root: &Path,
    cancel: &AtomicBool,
    mut progress: F,
) -> Result<ImportPreview, TransferError>
where
    F: FnMut(TransferProgress),
{
    validate_root(root)?;
    progress(TransferProgress {
        phase: TransferPhase::ReadingSidecar,
        processed: 0,
        total: 0,
        current_path: Some(SIDECAR_FILENAME.to_string()),
    });
    let manifest = read_bundle_manifest(root, cancel)?;
    let total = usize_from_count(manifest.entry_count, "項目数")?;
    let canonical_root = fs::canonicalize(root)
        .map_err(|error| TransferError::Io(format!("{}: {error}", root.display())))?;
    let mut preview = ImportPreview {
        entries: total,
        recursive: manifest.recursive,
        exported_at_ms: manifest.exported_at_ms,
        ..ImportPreview::default()
    };
    visit_bundle_entries(root, &manifest, cancel, |entry, index, _record_bytes| {
        check_cancel(cancel)?;
        let path = resolve_entry_path(root, &canonical_root, &entry.path)?;
        validate_bookmark_page_targets(&path, entry)?;
        match verify_target(&path, entry, cancel)? {
            TargetState::Ready => {
                preview.existing_entries += 1;
                if manifest.sections.spread_shift
                    && let Some(data_dir) = data_dir
                    && let Some(family) = &entry.spread_shift_family
                {
                    let previous = read_spread_shift_family_at(data_dir, &path, &family.coverage)?;
                    let changes = spread_shift_family_changes(&path, family, &previous)?;
                    preview.spread_shift_additions += changes.additions;
                    preview.spread_shift_replacements += changes.replacements;
                    preview.spread_shift_removals += changes.removals;
                }
                if manifest.sections.composition
                    && let Some(data_dir) = data_dir
                    && let Some(family) = &entry.composition_family
                {
                    let previous = read_composition_family_at(data_dir, &path, &family.coverage)?;
                    let changes =
                        composition_family_changes(&path, entry.media_kind, family, &previous)?;
                    preview.composition_additions += changes.additions;
                    preview.composition_replacements += changes.replacements;
                    preview.composition_removals += changes.removals;
                }
            }
            TargetState::Missing => preview.missing_entries += 1,
            TargetState::KindMismatch => preview.kind_mismatch_entries += 1,
            TargetState::Changed => preview.changed_files += 1,
        }
        progress(TransferProgress {
            phase: TransferPhase::ReadingSidecar,
            processed: index + 1,
            total,
            current_path: Some(entry.path.clone()),
        });
        Ok(())
    })?;
    Ok(preview)
}

/// sidecar に記載された物理項目を 1 件ずつ上書きする。
/// キャンセル時は完了済み項目を保持し、未着手項目には触れない。
pub fn import_at<F>(
    data_dir: &Path,
    root: &Path,
    cancel: &AtomicBool,
    progress: F,
) -> Result<ImportSummary, TransferError>
where
    F: FnMut(TransferProgress),
{
    import_at_with_clock(data_dir, root, cancel, progress, std::time::Instant::now)
}

fn import_at_with_clock<F, C>(
    data_dir: &Path,
    root: &Path,
    cancel: &AtomicBool,
    progress: F,
    batch_now: C,
) -> Result<ImportSummary, TransferError>
where
    F: FnMut(TransferProgress),
    C: Fn() -> std::time::Instant,
{
    let started = std::time::Instant::now();
    if crate::perf::is_enabled() {
        crate::perf::event("metadata_import", "begin", None, 0, &[]);
    }
    let result = import_at_batched(data_dir, root, cancel, progress, batch_now);
    let outcome = match &result {
        Ok(summary) if summary.cancelled => "cancelled",
        Ok(summary) if summary.incomplete_error.is_some() || summary.failed_entries > 0 => {
            "partial"
        }
        Ok(_) => "success",
        Err(_) => "error",
    };
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    if crate::perf::is_enabled() {
        crate::perf::event(
            "metadata_import",
            "end",
            None,
            0,
            &[
                ("outcome", serde_json::Value::from(outcome)),
                ("ms", serde_json::Value::from(elapsed_ms)),
            ],
        );
    }
    let error_suffix = result
        .as_ref()
        .err()
        .map(|error| format!(" error={error}"))
        .unwrap_or_default();
    crate::logger::log(format!(
        "metadata import end: outcome={outcome} total_ms={elapsed_ms:.1}{error_suffix}"
    ));
    result
}

fn import_at_batched<F, C>(
    data_dir: &Path,
    root: &Path,
    cancel: &AtomicBool,
    mut progress: F,
    batch_now: C,
) -> Result<ImportSummary, TransferError>
where
    F: FnMut(TransferProgress),
    C: Fn() -> std::time::Instant,
{
    validate_root(root)?;
    let manifest_started = std::time::Instant::now();
    let manifest = read_bundle_manifest(root, cancel)?;
    let manifest_ms = manifest_started.elapsed().as_secs_f64() * 1000.0;
    let total = usize_from_count(manifest.entry_count, "項目数")?;
    let canonical_root = fs::canonicalize(root)
        .map_err(|error| TransferError::Io(format!("{}: {error}", root.display())))?;
    let preflight_started = std::time::Instant::now();
    visit_bundle_entries(root, &manifest, cancel, |entry, index, _record_bytes| {
        let path = resolve_entry_path(root, &canonical_root, &entry.path)?;
        validate_bookmark_page_targets(&path, entry)?;
        progress(TransferProgress {
            phase: TransferPhase::ReadingSidecar,
            processed: index + 1,
            total,
            current_path: Some(entry.path.clone()),
        });
        Ok(())
    })?;
    let preflight_ms = preflight_started.elapsed().as_secs_f64() * 1000.0;

    let database_open_started = std::time::Instant::now();
    ensure_database_schemas(data_dir)?;
    // Declared before the connection so unwind drops SQLite first and only then
    // publishes completion for any still-open batch.
    let _trim_book_write = manifest
        .sections
        .container_state
        .then(|| crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin());
    let mut page_edit_write: Option<crate::page_edit_write_epoch::EditWriteGuard<'static>> = None;
    let mut rating_write: Option<crate::page_edit_write_epoch::EditWriteGuard<'static>> = None;
    let mut tag_write: Option<crate::page_edit_write_epoch::EditWriteGuard<'static>> = None;
    let mut auto_tag_write: Option<crate::page_edit_write_epoch::EditWriteGuard<'static>> = None;
    let conn = open_import_connection(data_dir)?;
    let database_open_ms = database_open_started.elapsed().as_secs_f64() * 1000.0;
    let mut summary = ImportSummary {
        total_entries: total,
        changed: manifest.sections.changed(),
        ..ImportSummary::default()
    };
    let mut batch_entries = 0usize;
    let mut batch_bytes = 0usize;
    let mut batch_applied = 0usize;
    let mut batch_video_pin_changes = 0usize;
    let mut batch_folder_pin_changes = 0usize;
    let mut batch_auto_tag_changes = 0usize;
    let mut batch_ai_caption_changes = 0usize;
    let mut batch_transcript_changes = 0usize;
    let mut batch_store_mutations = crate::rename_key_migration::StoreMutationEffects::default();
    let mut batch_rotation_keys = BTreeSet::new();
    let mut batch_spread_keys = BTreeSet::new();
    let mut batch_spread_shift_changes = SpreadShiftFamilyChanges::default();
    let mut batch_composition_changes = CompositionFamilyChanges::default();
    let mut batch_started = batch_now();
    let mut batch_active = false;
    let apply_started = std::time::Instant::now();
    let mut target_verify_ms = 0.0_f64;
    let mut sql_apply_ms = 0.0_f64;
    let mut commit_ms = 0.0_f64;
    let mut max_commit_ms = 0.0_f64;
    let mut transaction_batches = 0usize;
    let mut applied_virtual_items = 0usize;
    let mut applied_record_bytes = 0usize;
    let mut automatic_sidecar_sync_cache: HashMap<PathBuf, Option<(String, i64)>> = HashMap::new();
    let mut automatic_sidecar_adjustment_sync_written: HashSet<String> = HashSet::new();
    let mut automatic_sidecar_tag_sync_written: HashSet<String> = HashSet::new();

    let apply_result =
        visit_bundle_entries(root, &manifest, cancel, |entry, index, record_bytes| {
            progress(TransferProgress {
                phase: TransferPhase::Importing,
                processed: index,
                total,
                current_path: Some(entry.path.clone()),
            });
            let target_started = std::time::Instant::now();
            let path = resolve_entry_path(root, &canonical_root, &entry.path)?;
            validate_bookmark_page_targets(&path, entry)?;
            let target_state = verify_target(&path, entry, cancel)?;
            target_verify_ms += target_started.elapsed().as_secs_f64() * 1000.0;
            match target_state {
                TargetState::Missing => summary.skipped_missing += 1,
                TargetState::KindMismatch => summary.skipped_kind_mismatch += 1,
                TargetState::Changed => summary.skipped_changed += 1,
                TargetState::Ready => {
                    if !batch_active {
                        // Preserve the legacy import publication contract, but
                        // an isolated automatic-layer import owns only its epoch.
                        if manifest.sections.page_state
                            || manifest.sections.container_state
                            || manifest.sections.spread_shift
                            || manifest.sections.composition
                            || manifest.sections.thumbnail_pins
                            || manifest.sections.ratings
                            || manifest.sections.tags
                            || manifest.sections.ai_captions
                            || manifest.sections.transcripts
                            || manifest.sections.timed_bookmarks
                            || manifest.sections.book_bookmarks
                        {
                            page_edit_write =
                                Some(crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin());
                        }
                        if manifest.sections.ratings {
                            rating_write = Some(crate::rating_db::RATING_WRITES.begin());
                        }
                        if manifest.sections.tags {
                            tag_write = Some(crate::tags_db::TAG_WRITES.begin());
                        }
                        begin_import_batch(&conn)?;
                        batch_active = true;
                        batch_started = batch_now();
                    }
                    if manifest.sections.auto_tags
                        && entry.auto_tags.is_some()
                        && auto_tag_write.is_none()
                    {
                        auto_tag_write = Some(crate::auto_tags::AUTO_TAG_WRITES.begin());
                    }
                    let discovered_sidecar_sync = automatic_sidecar_sync_cached(
                        &mut automatic_sidecar_sync_cache,
                        &path,
                        entry.kind,
                    );
                    let sidecar_sync =
                        discovered_sidecar_sync
                            .as_ref()
                            .and_then(|(folder_key, modified_secs)| {
                                let write_adjustment = manifest.sections.page_state
                                    && matches!(
                                        entry.media_kind,
                                        PortableMediaKind::Image
                                            | PortableMediaKind::Zip
                                            | PortableMediaKind::Pdf
                                            | PortableMediaKind::ConvertibleArchive
                                    )
                                    && !automatic_sidecar_adjustment_sync_written
                                        .contains(folder_key);
                                let write_tags = manifest.sections.tags
                                    && !automatic_sidecar_tag_sync_written.contains(folder_key);
                                (write_adjustment || write_tags).then(|| {
                                    (
                                        folder_key.clone(),
                                        *modified_secs,
                                        write_adjustment,
                                        write_tags,
                                    )
                                })
                            });
                    let sidecar_sync_flags = sidecar_sync.as_ref().map(
                        |(folder_key, _, write_adjustment, write_tags)| {
                            (folder_key.clone(), *write_adjustment, *write_tags)
                        },
                    );
                    let item_apply_started = std::time::Instant::now();
                    conn.execute_batch("SAVEPOINT metadata_import_item")
                        .map_err(db_error)?;
                    match apply_entry(
                        &conn,
                        data_dir,
                        &path,
                        entry,
                        manifest.sections,
                        manifest.exported_at_ms,
                        sidecar_sync,
                    ) {
                        Ok(outcome) => {
                            conn.execute_batch("RELEASE metadata_import_item")
                                .map_err(db_error)?;
                            let video_pin_changed = outcome.video_pin_changed;
                            let folder_pin_changed = outcome.folder_pin_changed;
                            for failure in outcome.skipped_folder_pins {
                                crate::logger::log(format!(
                                    "metadata import: partially applied {}: {}",
                                    failure.path, failure.reason
                                ));
                                summary.failed_entries = summary.failed_entries.saturating_add(1);
                                if summary.failed_items.len() < MAX_REPORTED_PATHS {
                                    summary.failed_items.push(failure);
                                }
                            }
                            if let Some((folder_key, write_adjustment, write_tags)) =
                                sidecar_sync_flags
                            {
                                if write_adjustment {
                                    automatic_sidecar_adjustment_sync_written
                                        .insert(folder_key.clone());
                                }
                                if write_tags {
                                    automatic_sidecar_tag_sync_written.insert(folder_key);
                                }
                            }
                            batch_applied = batch_applied.saturating_add(1);
                            batch_video_pin_changes = batch_video_pin_changes
                                .saturating_add(usize::from(video_pin_changed));
                            batch_folder_pin_changes = batch_folder_pin_changes
                                .saturating_add(usize::from(folder_pin_changed));
                            batch_spread_shift_changes.merge(outcome.spread_shift);
                            batch_composition_changes.merge(outcome.composition);
                            batch_auto_tag_changes += usize::from(outcome.auto_tags_changed);
                            batch_ai_caption_changes += usize::from(outcome.ai_caption_changed);
                            batch_transcript_changes += usize::from(outcome.transcript_changed);
                            batch_store_mutations.merge(outcome.store_mutations);
                            batch_rotation_keys.extend(outcome.rotation_keys);
                            batch_spread_keys.extend(outcome.spread_keys);
                        }
                        Err(error) => {
                            conn.execute_batch(
                                "ROLLBACK TO metadata_import_item; RELEASE metadata_import_item",
                            )
                            .map_err(db_error)?;
                            crate::logger::log(format!(
                                "metadata import: failed to apply {}: {error}",
                                entry.path
                            ));
                            summary.failed_entries = summary.failed_entries.saturating_add(1);
                            if summary.failed_items.len() < MAX_REPORTED_PATHS {
                                summary.failed_items.push(ImportFailure {
                                    path: entry.path.clone(),
                                    reason: error.to_string(),
                                });
                            }
                        }
                    }
                    sql_apply_ms += item_apply_started.elapsed().as_secs_f64() * 1000.0;
                    batch_entries = batch_entries.saturating_add(1);
                    batch_bytes = batch_bytes.saturating_add(record_bytes);
                    applied_record_bytes = applied_record_bytes.saturating_add(record_bytes);
                    applied_virtual_items =
                        applied_virtual_items.saturating_add(entry.virtual_items.len());
                }
            }
            if batch_entries > 0
                && (batch_entries >= IMPORT_TRANSACTION_BATCH_ENTRIES
                    || batch_bytes >= IMPORT_TRANSACTION_BATCH_BYTES
                    || batch_now().duration_since(batch_started) >= IMPORT_TRANSACTION_BATCH_TIME)
            {
                let commit_started = std::time::Instant::now();
                commit_import_batch(&conn)?;
                drop(page_edit_write.take());
                drop(rating_write.take());
                drop(tag_write.take());
                drop(auto_tag_write.take());
                let current_commit_ms = commit_started.elapsed().as_secs_f64() * 1000.0;
                commit_ms += current_commit_ms;
                max_commit_ms = max_commit_ms.max(current_commit_ms);
                transaction_batches = transaction_batches.saturating_add(1);
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "metadata_import",
                        "batch_commit",
                        None,
                        0,
                        &[
                            ("batch", serde_json::Value::from(transaction_batches as u64)),
                            ("entries", serde_json::Value::from(batch_entries as u64)),
                            ("applied", serde_json::Value::from(batch_applied as u64)),
                            ("bytes", serde_json::Value::from(batch_bytes as u64)),
                            ("commit_ms", serde_json::Value::from(current_commit_ms)),
                        ],
                    );
                }
                summary.applied_entries = summary.applied_entries.saturating_add(batch_applied);
                summary.committed.auto_tags += std::mem::take(&mut batch_auto_tag_changes);
                summary.committed.ai_captions += std::mem::take(&mut batch_ai_caption_changes);
                summary.committed.transcripts += std::mem::take(&mut batch_transcript_changes);
                summary
                    .committed
                    .store_mutations
                    .merge(std::mem::take(&mut batch_store_mutations));
                summary
                    .committed
                    .rotation_keys
                    .append(&mut batch_rotation_keys);
                summary.committed.spread_keys.append(&mut batch_spread_keys);
                summary.committed.video_pins = summary
                    .committed
                    .video_pins
                    .saturating_add(batch_video_pin_changes);
                summary.committed.folder_pins = summary
                    .committed
                    .folder_pins
                    .saturating_add(batch_folder_pin_changes);
                publish_spread_shift_changes(
                    &mut summary.committed,
                    std::mem::take(&mut batch_spread_shift_changes),
                );
                publish_composition_changes(
                    &mut summary.committed,
                    std::mem::take(&mut batch_composition_changes),
                );
                #[cfg(test)]
                {
                    summary.transaction_batches += 1;
                }
                batch_active = false;
                batch_entries = 0;
                batch_bytes = 0;
                batch_applied = 0;
                batch_video_pin_changes = 0;
                batch_folder_pin_changes = 0;
                batch_started = batch_now();
            }
            progress(TransferProgress {
                phase: TransferPhase::Importing,
                processed: index + 1,
                total,
                current_path: Some(entry.path.clone()),
            });
            Ok(())
        });

    // cancel / shard I/O errorでも、仕様どおり完了済みitemは保持する。異常終了だけは
    // SQLiteが現在batchを一括rollbackする。
    let commit_result = if batch_active {
        let commit_started = std::time::Instant::now();
        let result = commit_import_batch(&conn);
        drop(page_edit_write.take());
        drop(rating_write.take());
        drop(tag_write.take());
        drop(auto_tag_write.take());
        let current_commit_ms = commit_started.elapsed().as_secs_f64() * 1000.0;
        commit_ms += current_commit_ms;
        max_commit_ms = max_commit_ms.max(current_commit_ms);
        if result.is_ok() {
            transaction_batches = transaction_batches.saturating_add(1);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "metadata_import",
                    "batch_commit",
                    None,
                    0,
                    &[
                        ("batch", serde_json::Value::from(transaction_batches as u64)),
                        ("entries", serde_json::Value::from(batch_entries as u64)),
                        ("applied", serde_json::Value::from(batch_applied as u64)),
                        ("bytes", serde_json::Value::from(batch_bytes as u64)),
                        ("commit_ms", serde_json::Value::from(current_commit_ms)),
                    ],
                );
            }
        }
        result
    } else {
        Ok(())
    };
    if commit_result.is_ok() {
        summary.committed.auto_tags += batch_auto_tag_changes;
        summary.committed.ai_captions += batch_ai_caption_changes;
        summary.committed.transcripts += batch_transcript_changes;
        summary
            .committed
            .store_mutations
            .merge(batch_store_mutations);
        summary
            .committed
            .rotation_keys
            .append(&mut batch_rotation_keys);
        summary.committed.spread_keys.append(&mut batch_spread_keys);
        summary.applied_entries = summary.applied_entries.saturating_add(batch_applied);
        summary.committed.video_pins = summary
            .committed
            .video_pins
            .saturating_add(batch_video_pin_changes);
        summary.committed.folder_pins = summary
            .committed
            .folder_pins
            .saturating_add(batch_folder_pin_changes);
        publish_spread_shift_changes(&mut summary.committed, batch_spread_shift_changes);
        publish_composition_changes(&mut summary.committed, batch_composition_changes);
        #[cfg(test)]
        if batch_active {
            summary.transaction_batches += 1;
        }
    }
    let terminal = apply_result.and(commit_result);
    match terminal {
        Ok(()) => {}
        Err(TransferError::Cancelled) => summary.cancelled = true,
        Err(error) => summary.incomplete_error = Some(error.to_string()),
    }
    let apply_ms = apply_started.elapsed().as_secs_f64() * 1000.0;
    let outcome = if summary.cancelled {
        "cancelled"
    } else if summary.incomplete_error.is_some() || summary.failed_entries > 0 {
        "partial"
    } else {
        "success"
    };
    crate::logger::log(format!(
        "metadata import: outcome={outcome} entries={} applied={} virtual={} bytes={} \
         manifest_ms={manifest_ms:.1} preflight_ms={preflight_ms:.1} db_open_ms={database_open_ms:.1} \
         apply_ms={apply_ms:.1} target_verify_ms={target_verify_ms:.1} sql_apply_ms={sql_apply_ms:.1} \
         video_pin_changes={} commits={transaction_batches} commit_ms={commit_ms:.1} \
         max_commit_ms={max_commit_ms:.1}",
        summary.total_entries,
        summary.applied_entries,
        applied_virtual_items,
        applied_record_bytes,
        summary.committed.video_pins,
    ));
    if crate::perf::is_enabled() {
        crate::perf::event(
            "metadata_import",
            "apply_summary",
            None,
            0,
            &[
                ("outcome", serde_json::Value::from(outcome)),
                (
                    "entries",
                    serde_json::Value::from(summary.total_entries as u64),
                ),
                (
                    "applied",
                    serde_json::Value::from(summary.applied_entries as u64),
                ),
                (
                    "virtual_items",
                    serde_json::Value::from(applied_virtual_items as u64),
                ),
                (
                    "bytes",
                    serde_json::Value::from(applied_record_bytes as u64),
                ),
                ("manifest_ms", serde_json::Value::from(manifest_ms)),
                ("preflight_ms", serde_json::Value::from(preflight_ms)),
                ("db_open_ms", serde_json::Value::from(database_open_ms)),
                ("apply_ms", serde_json::Value::from(apply_ms)),
                (
                    "target_verify_ms",
                    serde_json::Value::from(target_verify_ms),
                ),
                ("sql_apply_ms", serde_json::Value::from(sql_apply_ms)),
                (
                    "commits",
                    serde_json::Value::from(transaction_batches as u64),
                ),
                ("commit_ms", serde_json::Value::from(commit_ms)),
                ("max_commit_ms", serde_json::Value::from(max_commit_ms)),
            ],
        );
    }
    Ok(summary)
}

fn begin_import_batch(conn: &Connection) -> Result<(), TransferError> {
    conn.execute_batch("BEGIN IMMEDIATE").map_err(db_error)
}

fn commit_import_batch(conn: &Connection) -> Result<(), TransferError> {
    conn.execute_batch("COMMIT").map_err(|error| {
        let _ = conn.execute_batch("ROLLBACK");
        db_error(error)
    })
}

/// 仮想項目のDB identity。ZIP member名は表示・manifestではcaseを保持するが、
/// mIVのpage keyはcase-insensitiveなので全store・refresh経路で同じ形に揃える。
fn canonical_virtual_item_key(base_key: &str, member_key: &str) -> String {
    format!("{base_key}::{}", canonical_member_key(member_key))
}

/// archive member / 仮想containerの共通identity。manifestではWindows由来の`\`も
/// 有効な区切りとして受理するため、重複検査と全DB key生成の前に`/`へ統一する。
fn canonical_member_key(member_key: &str) -> String {
    member_key.replace('\\', "/").to_lowercase()
}

fn validate_root(root: &Path) -> Result<(), TransferError> {
    if !root.is_dir() {
        return Err(TransferError::Invalid(format!(
            "対象フォルダが存在しません: {}",
            root.display()
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn export_directory_shard<F>(
    data_dir: &Path,
    root: &Path,
    dir: &Path,
    recursive: bool,
    depth: usize,
    generation: &str,
    shards_dir: &Path,
    cancel: &AtomicBool,
    progress: &mut F,
    visited: &mut DiskDuplicateGuard,
    batch: &mut Vec<ShardedEnumeratedEntry>,
    counts: &mut BundleCounts,
    summary: &mut ExportSummary,
) -> Result<(), TransferError>
where
    F: FnMut(TransferProgress),
{
    if depth > MAX_RECURSION_DEPTH {
        return Err(TransferError::Invalid(format!(
            "フォルダ階層が深すぎます（上限 {MAX_RECURSION_DEPTH} 階層）"
        )));
    }
    check_cancel(cancel)?;
    let folder = if dir == root {
        ".".to_string()
    } else {
        relative_string(root, dir)?
    };
    let shard_path = shards_dir.join(shard_filename(&folder));
    let file = File::options()
        .write(true)
        .create_new(true)
        .open(&shard_path)
        .map_err(|error| {
            TransferError::Io(format!(
                "{}: {error}（大小文字だけが異なるフォルダがないか確認してください）",
                shard_path.display()
            ))
        })?;
    let mut writer = BufWriter::new(file);
    write_json_line(
        &mut writer,
        &ShardHeader {
            format: SHARD_FORMAT_NAME.to_string(),
            version: FORMAT_VERSION,
            generation: generation.to_string(),
            folder: folder.clone(),
        },
        cancel,
        MAX_SHARD_HEADER_BYTES,
    )?;
    counts.shards = counts
        .shards
        .checked_add(1)
        .ok_or_else(|| TransferError::Invalid("shard数が表現範囲を超えています".into()))?;
    writer
        .flush()
        .map_err(|error| TransferError::Io(format!("{}: {error}", shard_path.display())))?;
    writer
        .get_ref()
        .sync_all()
        .map_err(|error| TransferError::Io(format!("{}: {error}", shard_path.display())))?;
    drop(writer);

    if dir == root {
        batch.push(ShardedEnumeratedEntry {
            shard_path: shard_path.clone(),
            entry: make_enumerated(root, ".".to_string(), PortableEntryKind::Directory, cancel)?,
        });
    }
    let children = fs::read_dir(dir)
        .map_err(|error| TransferError::Io(format!("{}: {error}", dir.display())))?;
    for child in children {
        check_cancel(cancel)?;
        let child = child.map_err(|error| TransferError::Io(error.to_string()))?;
        if is_sidecar_name(&child.file_name())
            || is_automatic_sidecar_name(&child.file_name())
            || is_temp_sidecar_name(&child.file_name())
        {
            continue;
        }
        let file_type = child
            .file_type()
            .map_err(|error| TransferError::Io(error.to_string()))?;
        let kind = crate::fs_entry::classify_dir_entry(&child, &file_type);
        let portable_kind = match kind {
            crate::fs_entry::DirEntryKind::Directory
            | crate::fs_entry::DirEntryKind::ReparseDirectory => PortableEntryKind::Directory,
            crate::fs_entry::DirEntryKind::File => PortableEntryKind::File,
            crate::fs_entry::DirEntryKind::Other => continue,
        };
        let path = child.path();
        let rel = relative_string(root, &path)?;
        batch.push(ShardedEnumeratedEntry {
            shard_path: shard_path.clone(),
            entry: make_enumerated(&path, rel.clone(), portable_kind, cancel)?,
        });
        if recursive && kind == crate::fs_entry::DirEntryKind::ReparseDirectory {
            summary.skipped_reparse_directories =
                summary.skipped_reparse_directories.saturating_add(1);
            if summary.skipped_reparse_paths.len() < MAX_REPORTED_PATHS {
                summary.skipped_reparse_paths.push(rel.clone());
            }
        }
        progress(TransferProgress {
            phase: TransferPhase::Scanning,
            processed: usize_from_count(
                counts.entries.saturating_add(batch.len() as u64),
                "項目数",
            )?,
            total: 0,
            current_path: Some(rel),
        });
        if batch.len() >= EXPORT_BATCH_ENTRIES {
            flush_export_batch(data_dir, batch, cancel, progress, counts, summary)?;
        }
        if recursive
            && kind == crate::fs_entry::DirEntryKind::Directory
            && visited.insert(&crate::fs_entry::directory_visit_key(&path))?
        {
            export_directory_shard(
                data_dir,
                root,
                &path,
                true,
                depth + 1,
                generation,
                shards_dir,
                cancel,
                progress,
                visited,
                batch,
                counts,
                summary,
            )?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn flush_export_batch<F>(
    data_dir: &Path,
    batch: &mut Vec<ShardedEnumeratedEntry>,
    cancel: &AtomicBool,
    progress: &mut F,
    counts: &mut BundleCounts,
    summary: &mut ExportSummary,
) -> Result<(), TransferError>
where
    F: FnMut(TransferProgress),
{
    if batch.is_empty() {
        return Ok(());
    }
    #[cfg(test)]
    {
        summary.metadata_batches += 1;
    }
    let drained = std::mem::replace(batch, Vec::with_capacity(EXPORT_BATCH_ENTRIES));
    let mut destinations = drained
        .iter()
        .map(|entry| entry.shard_path.clone())
        .collect::<Vec<_>>();
    let mut entries = drained
        .into_iter()
        .map(|entry| entry.entry)
        .collect::<Vec<_>>();
    attach_metadata(data_dir, &mut entries, cancel, progress)?;
    let mut entries = entries.into_iter();
    debug_assert_eq!(entries.len(), destinations.len());
    let mut current_writer: Option<(PathBuf, BufWriter<File>)> = None;
    for (entry, shard_path) in entries.by_ref().zip(destinations.drain(..)) {
        check_cancel(cancel)?;
        validate_portable_entry(&entry.portable)?;
        if current_writer
            .as_ref()
            .is_none_or(|(current, _)| current != &shard_path)
        {
            if let Some((path, mut writer)) = current_writer.take() {
                flush_and_sync_shard(&path, &mut writer)?;
            }
            let file = File::options()
                .append(true)
                .open(&shard_path)
                .map_err(|error| TransferError::Io(format!("{}: {error}", shard_path.display())))?;
            current_writer = Some((shard_path.clone(), BufWriter::new(file)));
        }
        write_json_line(
            &mut current_writer.as_mut().expect("opened above").1,
            &entry.portable,
            cancel,
            MAX_RECORD_BYTES,
        )?;
        summarize_entry(summary, &entry.portable);
        counts.entries = counts
            .entries
            .checked_add(1)
            .ok_or_else(|| TransferError::Invalid("項目数が表現範囲を超えています".into()))?;
    }
    if let Some((path, mut writer)) = current_writer.take() {
        flush_and_sync_shard(&path, &mut writer)?;
    }
    Ok(())
}

fn flush_and_sync_shard(path: &Path, writer: &mut BufWriter<File>) -> Result<(), TransferError> {
    writer
        .flush()
        .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?;
    writer
        .get_ref()
        .sync_all()
        .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))
}

fn make_enumerated(
    path: &Path,
    rel: String,
    kind: PortableEntryKind,
    cancel: &AtomicBool,
) -> Result<EnumeratedEntry, TransferError> {
    check_cancel(cancel)?;
    let media_kind = portable_media_kind(path, kind);
    let fingerprint = if kind == PortableEntryKind::File {
        let metadata = fs::metadata(path)
            .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?;
        Some(FileFingerprint {
            size: metadata.len(),
            modified_ms: metadata.modified().ok().and_then(system_time_ms),
        })
    } else {
        None
    };
    Ok(EnumeratedEntry {
        path: path.to_path_buf(),
        portable: PortableEntry {
            path: rel,
            kind,
            media_kind,
            virtual_key_base: PortableVirtualKeyBase::Source,
            container_key_base: PortableVirtualKeyBase::Source,
            fingerprint,
            rating: None,
            tags: Vec::new(),
            tags_decided: false,
            timed_bookmarks: Vec::new(),
            book_bookmarks: Vec::new(),
            page_state: PortablePageState::default(),
            container_state: PortableContainerState::default(),
            spread_shift_family: None,
            composition_family: None,
            auto_tags: Some(None),
            ai_caption: None,
            transcript: None,
            nested_containers: Vec::new(),
            video_pin: None,
            virtual_items: Vec::new(),
        },
    })
}

fn portable_media_kind(path: &Path, kind: PortableEntryKind) -> PortableMediaKind {
    if kind == PortableEntryKind::Directory {
        return PortableMediaKind::Directory;
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if crate::folder_tree::is_recognized_image_ext(&extension) {
        PortableMediaKind::Image
    } else if crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&extension.as_str()) {
        PortableMediaKind::Video
    } else if crate::folder_tree::SUPPORTED_AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        PortableMediaKind::Audio
    } else if crate::folder_tree::is_zip_extension(&extension) {
        PortableMediaKind::Zip
    } else if crate::folder_tree::is_paged_document_path(path) {
        PortableMediaKind::Pdf
    } else if crate::archive_converter::ArchiveFormat::from_extension(&extension).is_some() {
        PortableMediaKind::ConvertibleArchive
    } else {
        PortableMediaKind::OtherFile
    }
}

/// read-only のメタ情報 DB ごとに、一時DBへ今回の物理キーだけを登録する。
/// `CROSS JOIN` の外側をこの小さい表に固定し、主DBの path index を exact/range seek
/// することで、対象フォルダが小さいときにグローバルDB全体を走査しない。
fn prepare_metadata_scope(
    conn: &mut Connection,
    physical_index: &HashMap<String, usize>,
    page_index: &HashMap<String, usize>,
    cancel: &AtomicBool,
) -> Result<(), TransferError> {
    conn.execute_batch(
        "CREATE TEMP TABLE metadata_transfer_scope (
            item_key      TEXT PRIMARY KEY,
            virtual_lower TEXT NOT NULL,
            virtual_upper TEXT NOT NULL
         ) WITHOUT ROWID;
         CREATE TEMP TABLE metadata_transfer_physical_scope (
             item_key TEXT PRIMARY KEY
         ) WITHOUT ROWID;",
    )
    .map_err(db_error)?;
    let tx = conn.transaction().map_err(db_error)?;
    {
        let mut insert_page = tx
            .prepare(
                "INSERT INTO metadata_transfer_scope
                    (item_key, virtual_lower, virtual_upper)
                 VALUES (?1, ?2, ?3)",
            )
            .map_err(db_error)?;
        for key in page_index.keys() {
            check_cancel(cancel)?;
            insert_page
                .execute(params![key, format!("{key}::"), format!("{key}:;")])
                .map_err(db_error)?;
        }
        let mut insert_physical = tx
            .prepare("INSERT INTO metadata_transfer_physical_scope (item_key) VALUES (?1)")
            .map_err(db_error)?;
        for key in physical_index.keys() {
            check_cancel(cancel)?;
            insert_physical.execute([key]).map_err(db_error)?;
        }
    }
    tx.commit().map_err(db_error)
}

struct ExportPageIndex {
    keys: HashMap<String, usize>,
    cache_bases: HashMap<String, usize>,
    active_cache_entries: HashSet<usize>,
}

fn prepare_export_page_index(
    data_dir: &Path,
    entries: &[EnumeratedEntry],
    physical_index: &HashMap<String, usize>,
) -> Result<ExportPageIndex, TransferError> {
    let mut page_index = ExportPageIndex {
        keys: physical_index.clone(),
        cache_bases: HashMap::new(),
        active_cache_entries: HashSet::new(),
    };
    let has_convertible_pages = entries.iter().any(|entry| {
        matches!(
            entry.portable.media_kind,
            PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
        )
    });
    if !has_convertible_pages {
        return Ok(page_index);
    }
    for (entry_index, entry) in entries.iter().enumerate() {
        if !matches!(
            entry.portable.media_kind,
            PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
        ) {
            continue;
        }
        let cache_base = crate::path_key::normalize_keep_drive(
            &crate::archive_cache::cache_zip_path_for_data_dir(data_dir, &entry.path),
        );
        if let Some(previous) = page_index.keys.insert(cache_base.clone(), entry_index)
            && previous != entry_index
        {
            return Err(TransferError::Database(format!(
                "変換cache keyが別項目と重複しています: {}",
                entry.path.display()
            )));
        }
        page_index.cache_bases.insert(cache_base, entry_index);
    }
    let db_path = data_dir.join("archive_cache.db");
    match db_path.try_exists() {
        Ok(false) => return Ok(page_index),
        Ok(true) => {}
        Err(error) => {
            return Err(TransferError::Io(format!(
                "{}を確認できません: {error}",
                db_path.display()
            )));
        }
    }
    let connection = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| {
        TransferError::Database(format!("{}を読み取れません: {error}", db_path.display()))
    })?;
    for (entry_index, entry) in entries.iter().enumerate() {
        if !matches!(
            entry.portable.media_kind,
            PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
        ) {
            continue;
        }
        let Some(fingerprint) = entry.portable.fingerprint.as_ref() else {
            continue;
        };
        let source_key = crate::path_key::normalize(&entry.path);
        let row = match connection.query_row(
            "SELECT src_mtime, src_size, cached_zip_path
                   FROM converted_archives
                  WHERE src_path_key = ?1",
            [&source_key],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        ) {
            Ok(row) => row,
            Err(rusqlite::Error::QueryReturnedNoRows) => continue,
            Err(error) => {
                return Err(TransferError::Database(format!(
                    "archive_cache.db: {}: {error}",
                    entry.path.display()
                )));
            }
        };
        let (source_mtime, source_size, cached_path) = row;
        let fingerprint_mtime = fingerprint.modified_ms.map(|value| value.div_euclid(1000));
        let cached_path = PathBuf::from(cached_path);
        let expected_cached_path =
            crate::archive_cache::cache_zip_path_for_data_dir(data_dir, &entry.path);
        if source_size < 0
            || source_size as u64 != fingerprint.size
            || fingerprint_mtime != Some(source_mtime)
            || crate::path_key::normalize_keep_drive(&cached_path)
                != crate::path_key::normalize_keep_drive(&expected_cached_path)
            || !expected_cached_path.is_file()
        {
            continue;
        }
        page_index.active_cache_entries.insert(entry_index);
    }
    Ok(page_index)
}

fn locate_export_page_key(
    key: &str,
    page_index: &ExportPageIndex,
    page_origins: &mut [Option<PortableVirtualKeyBase>],
    entries: &[EnumeratedEntry],
) -> Result<Option<(usize, Option<String>)>, TransferError> {
    let Some((entry_index, member)) = locate_item_key(key, &page_index.keys) else {
        return Ok(None);
    };
    if member.is_some() {
        let base = key.split_once("::").map(|(base, _)| base).unwrap_or(key);
        let origin = if page_index.cache_bases.get(base) == Some(&entry_index) {
            PortableVirtualKeyBase::ConvertedCache
        } else {
            PortableVirtualKeyBase::Source
        };
        if let Some(previous) = page_origins[entry_index]
            && previous != origin
        {
            return Err(TransferError::Database(format!(
                "変換ページのメタ情報がsource keyとcache keyの両方にあります: {}。同じアーカイブを直接閲覧と変換キャッシュの両方で編集した可能性があります",
                entries[entry_index].path.display()
            )));
        }
        page_origins[entry_index] = Some(origin);
    }
    Ok(Some((entry_index, member)))
}

fn finalize_export_page_bases(
    entries: &mut [EnumeratedEntry],
    page_index: &ExportPageIndex,
    page_origins: &[Option<PortableVirtualKeyBase>],
) {
    for (entry_index, entry) in entries.iter_mut().enumerate() {
        if !matches!(
            entry.portable.media_kind,
            PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
        ) {
            continue;
        }
        entry.portable.virtual_key_base = match page_origins[entry_index] {
            // 実際にDBで見つかったoriginは、拡張子やcache管理行からの推測より強い。
            // 直接閲覧RAR/CBRはConvertibleArchiveだがsource keyを参照する。
            Some(origin) => origin,
            None if page_index.active_cache_entries.contains(&entry_index)
                || entry.portable.media_kind == PortableMediaKind::ConvertibleArchive =>
            {
                PortableVirtualKeyBase::ConvertedCache
            }
            None => PortableVirtualKeyBase::Source,
        };
    }
}

fn attach_metadata<F>(
    data_dir: &Path,
    entries: &mut [EnumeratedEntry],
    cancel: &AtomicBool,
    progress: &mut F,
) -> Result<(), TransferError>
where
    F: FnMut(TransferProgress),
{
    let index: HashMap<String, usize> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| (crate::path_key::normalize_keep_drive(&entry.path), index))
        .collect();
    let page_index = prepare_export_page_index(data_dir, entries, &index)?;
    let mut page_origins = vec![None; entries.len()];
    let mut virtual_index: HashMap<(usize, String), usize> = HashMap::new();
    let mut metadata_rows = 0usize;

    let rating_path = data_dir.join("rating.db");
    if rating_path.is_file() {
        let mut conn = open_readonly(&rating_path)?;
        prepare_metadata_scope(&mut conn, &index, &page_index.keys, cancel)?;
        let mut stmt = conn
            .prepare(
                "SELECT r.path, r.stars, r.rated_at_ms, r.kind, r.entry_name, r.page_num,
                        r.dir_prefix, r.archive_format, r.zipdir_is_archive,
                        r.zipdir_representative
                   FROM metadata_transfer_physical_scope AS s
                  CROSS JOIN ratings AS r
                  WHERE r.path = s.item_key
                 UNION ALL
                 SELECT r.path, r.stars, r.rated_at_ms, r.kind, r.entry_name, r.page_num,
                        r.dir_prefix, r.archive_format, r.zipdir_is_archive,
                        r.zipdir_representative
                   FROM metadata_transfer_scope AS s
                  CROSS JOIN ratings AS r
                  WHERE r.path >= s.virtual_lower AND r.path < s.virtual_upper",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                let key: String = row.get(0)?;
                let stars: i64 = row.get(1)?;
                let kind: Option<i64> = row.get(3)?;
                if !(1..=5).contains(&stars) {
                    return Err(invalid_db_value(
                        1,
                        rusqlite::types::Type::Integer,
                        format!("rating.db: {key}: stars={stars}"),
                    ));
                }
                let kind = kind
                    .map(|value| {
                        rating_kind_name(value).ok_or_else(|| {
                            invalid_db_value(
                                3,
                                rusqlite::types::Type::Integer,
                                format!("rating.db: {key}: kind={value}"),
                            )
                        })
                    })
                    .transpose()?
                    .map(str::to_string);
                let page_num = row
                    .get::<_, Option<i64>>(5)?
                    .map(|value| {
                        u32::try_from(value).map_err(|_| {
                            invalid_db_value(
                                5,
                                rusqlite::types::Type::Integer,
                                format!("rating.db: {key}: page_num={value}"),
                            )
                        })
                    })
                    .transpose()?;
                Ok((
                    key,
                    PortableRating {
                        stars: stars as u8,
                        rated_at_ms: row.get(2)?,
                        kind,
                        entry_name: row.get(4)?,
                        page_num,
                        dir_prefix: row.get(6)?,
                        archive_format: row.get(7)?,
                        zipdir_is_archive: row.get::<_, Option<i64>>(8)?.map(|value| value != 0),
                        zipdir_representative: row.get(9)?,
                    },
                ))
            })
            .map_err(db_error)?;
        for row in rows {
            check_cancel(cancel)?;
            let (key, rating) = row.map_err(db_error)?;
            report_metadata_progress(&mut metadata_rows, &key, progress);
            let located = locate_export_page_key(&key, &page_index, &mut page_origins, entries)?
                .or_else(|| {
                    index
                        .get(&key)
                        .copied()
                        .map(|entry_index| (entry_index, None))
                });
            if let Some((entry_index, member)) = located {
                if let Some(member) = member {
                    let virtual_item =
                        get_virtual_item(entries, &mut virtual_index, entry_index, member);
                    virtual_item.rating = Some(rating);
                } else {
                    entries[entry_index].portable.rating = Some(rating);
                }
            }
        }
    }

    let tags_path = data_dir.join("tags.db");
    if tags_path.is_file() {
        let mut conn = open_readonly(&tags_path)?;
        prepare_metadata_scope(&mut conn, &index, &page_index.keys, cancel)?;
        let mut tags_by_key: HashMap<String, Vec<PortableTag>> = HashMap::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT t.item_key, t.tag, t.applied_at, t.tag_key
                       FROM metadata_transfer_physical_scope AS s
                      CROSS JOIN item_tags AS t
                      WHERE t.item_key = s.item_key
                     UNION ALL
                     SELECT t.item_key, t.tag, t.applied_at, t.tag_key
                       FROM metadata_transfer_scope AS s
                      CROSS JOIN item_tags AS t
                      WHERE t.item_key >= s.virtual_lower
                        AND t.item_key < s.virtual_upper
                      ORDER BY 3, 4",
                )
                .map_err(db_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        PortableTag {
                            name: row.get(1)?,
                            applied_at: row.get(2)?,
                        },
                    ))
                })
                .map_err(db_error)?;
            for row in rows {
                check_cancel(cancel)?;
                let (key, tag) = row.map_err(db_error)?;
                report_metadata_progress(&mut metadata_rows, &key, progress);
                tags_by_key.entry(key).or_default().push(tag);
            }
        }
        let mut decided = HashSet::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT t.item_key
                       FROM metadata_transfer_physical_scope AS s
                      CROSS JOIN tag_item_state AS t
                      WHERE t.item_key = s.item_key
                     UNION ALL
                     SELECT t.item_key
                       FROM metadata_transfer_scope AS s
                      CROSS JOIN tag_item_state AS t
                      WHERE t.item_key >= s.virtual_lower
                        AND t.item_key < s.virtual_upper",
                )
                .map_err(db_error)?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(db_error)?;
            for row in rows {
                check_cancel(cancel)?;
                let key = row.map_err(db_error)?;
                report_metadata_progress(&mut metadata_rows, &key, progress);
                decided.insert(key);
            }
        }
        decided.extend(tags_by_key.keys().cloned());
        for key in decided {
            check_cancel(cancel)?;
            let tags = tags_by_key.remove(&key).unwrap_or_default();
            let located = locate_export_page_key(&key, &page_index, &mut page_origins, entries)?
                .or_else(|| {
                    index
                        .get(&key)
                        .copied()
                        .map(|entry_index| (entry_index, None))
                });
            if let Some((entry_index, member)) = located {
                if let Some(member) = member {
                    let item = get_virtual_item(entries, &mut virtual_index, entry_index, member);
                    item.tags = tags;
                    item.tags_decided = true;
                } else {
                    entries[entry_index].portable.tags = tags;
                    entries[entry_index].portable.tags_decided = true;
                }
            }
        }
    }

    let video_path = data_dir.join("video_bookmarks.db");
    if video_path.is_file() {
        let mut conn = open_readonly(&video_path)?;
        prepare_metadata_scope(&mut conn, &index, &index, cancel)?;
        let mut stmt = conn
            .prepare(
                "SELECT v.path, v.pts_secs, v.title, v.thumb_webp, v.created_at
                   FROM metadata_transfer_physical_scope AS s
                  CROSS JOIN video_bookmarks AS v
                  WHERE v.path = s.item_key
                  ORDER BY v.path, v.pts_secs, v.id",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                let thumb_webp_base64 = row
                    .get::<_, Option<Vec<u8>>>(3)?
                    .filter(|bytes| !bytes.is_empty())
                    .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes));
                let created_at: i64 = row.get(4)?;
                Ok((
                    row.get::<_, String>(0)?,
                    PortableTimedBookmark {
                        pts_secs: row.get(1)?,
                        title: row
                            .get::<_, Option<String>>(2)?
                            .filter(|value| !value.is_empty()),
                        thumb_webp_base64,
                        created_at_ms: created_at.saturating_mul(1000),
                    },
                ))
            })
            .map_err(db_error)?;
        for row in rows {
            check_cancel(cancel)?;
            let (key, bookmark) = row.map_err(db_error)?;
            report_metadata_progress(&mut metadata_rows, &key, progress);
            if let Some(&entry_index) = index.get(&key) {
                entries[entry_index].portable.timed_bookmarks.push(bookmark);
            }
        }
    }

    let book_path = data_dir.join("book_bookmarks.db");
    if let Some(mut conn) = crate::book_bookmarks::open_readonly_at(&book_path).map_err(db_error)? {
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(db_error)?;
        prepare_metadata_scope(&mut conn, &index, &index, cancel)?;
        let mut stmt = conn
            .prepare(
                "SELECT b.container_key, b.container_kind, b.page_kind, b.page_value,
                        b.page_index_hint, b.created_at_ms, b.title
                   FROM metadata_transfer_physical_scope AS s
                  CROSS JOIN book_bookmarks AS b
                  WHERE b.container_key = s.item_key
                  ORDER BY b.container_key, b.page_index_hint, b.id",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                let key: String = row.get(0)?;
                let raw_page_index: i64 = row.get(4)?;
                let page_index_hint = usize::try_from(raw_page_index).map_err(|_| {
                    invalid_db_value(
                        4,
                        rusqlite::types::Type::Integer,
                        format!("book_bookmarks.db: {key}: page_index_hint={raw_page_index}"),
                    )
                })?;
                Ok((
                    key,
                    PortableBookBookmark {
                        container_kind: row.get(1)?,
                        page_kind: row.get(2)?,
                        page_value: row.get(3)?,
                        page_index_hint,
                        created_at_ms: row.get(5)?,
                        title: row
                            .get::<_, Option<String>>(6)?
                            .filter(|value| !value.is_empty()),
                    },
                ))
            })
            .map_err(db_error)?;
        for row in rows {
            check_cancel(cancel)?;
            let (key, bookmark) = row.map_err(db_error)?;
            report_metadata_progress(&mut metadata_rows, &key, progress);
            if let Some(&entry_index) = index.get(&key) {
                entries[entry_index].portable.book_bookmarks.push(bookmark);
            }
        }
    }

    attach_extended_metadata(
        data_dir,
        entries,
        &index,
        &page_index,
        &mut page_origins,
        &mut virtual_index,
        cancel,
        &mut metadata_rows,
        progress,
    )?;

    finalize_export_page_bases(entries, &page_index, &page_origins);
    attach_spread_shift_metadata(data_dir, entries, cancel, &mut metadata_rows, progress)?;
    attach_composition_metadata(data_dir, entries, cancel, &mut metadata_rows, progress)?;
    auto_tag_transfer::attach_metadata(
        data_dir,
        entries,
        &index,
        cancel,
        &mut metadata_rows,
        progress,
    )?;
    attach_ai_caption_metadata(
        data_dir,
        entries,
        &index,
        cancel,
        &mut metadata_rows,
        progress,
    )?;
    attach_transcript_metadata(
        data_dir,
        entries,
        &index,
        cancel,
        &mut metadata_rows,
        progress,
    )?;
    for entry in entries {
        entry
            .portable
            .virtual_items
            .sort_by(|a, b| a.member_key.cmp(&b.member_key));
        entry
            .portable
            .nested_containers
            .sort_by(|a, b| a.member_key.cmp(&b.member_key));
    }
    progress(TransferProgress {
        phase: TransferPhase::ReadingMetadata,
        processed: metadata_rows,
        total: 0,
        current_path: None,
    });
    Ok(())
}

fn attach_ai_caption_metadata<F>(
    data_dir: &Path,
    entries: &mut [EnumeratedEntry],
    index: &HashMap<String, usize>,
    cancel: &AtomicBool,
    metadata_rows: &mut usize,
    progress: &mut F,
) -> Result<(), TransferError>
where
    F: FnMut(TransferProgress),
{
    let path = data_dir.join("ai_caption.db");
    if !path.is_file() {
        return Ok(());
    }
    let mut conn = open_readonly(&path)?;
    if !crate::ai_caption_db::schema_is_published(&conn).map_err(db_error)? {
        return Ok(());
    }
    prepare_metadata_scope(&mut conn, index, &HashMap::new(), cancel)?;
    // Captions belong only to physical items, never virtual page families.
    let rotation_column =
        if crate::ai_caption_db::CaptionDb::has_rotation_column(&conn).map_err(db_error)? {
            "c.rotation"
        } else {
            "0"
        };
    let mut stmt = conn
        .prepare(
            &format!("SELECT c.item_key, c.model_id, c.prompt_version, c.lang, c.caption,
                c.visible_text, c.keywords, c.cover_ref, c.mtime_ms, c.size, c.created_at, {rotation_column}
         FROM metadata_transfer_physical_scope AS s CROSS JOIN captions AS c
         WHERE c.item_key = s.item_key AND c.status = 'ok'"),
        )
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |row| {
            let keywords_json: String = row.get(6)?;
            let keywords =
                serde_json::from_str::<Vec<String>>(&keywords_json).map_err(|error| {
                    invalid_db_value(
                        6,
                        rusqlite::types::Type::Text,
                        format!("ai_caption.db: keywords: {error}"),
                    )
                })?;
            Ok((
                row.get::<_, String>(0)?,
                PortableAiCaption {
                    rotation: row.get(11)?,
                    model_id: row.get(1)?,
                    prompt_version: row.get(2)?,
                    lang: row.get(3)?,
                    caption: row.get(4)?,
                    visible_text: row.get(5)?,
                    keywords,
                    cover_ref: row.get(7)?,
                    mtime_ms: row.get(8)?,
                    size: row.get(9)?,
                    created_at: row.get(10)?,
                },
            ))
        })
        .map_err(db_error)?;
    for row in rows {
        check_cancel(cancel)?;
        let (key, caption) = row.map_err(db_error)?;
        validate_ai_caption(&caption)?;
        report_metadata_progress(metadata_rows, &key, progress);
        if let Some(&entry_index) = index.get(&key) {
            entries[entry_index].portable.ai_caption = Some(caption);
        }
    }
    Ok(())
}

fn attach_transcript_metadata<F>(
    data_dir: &Path,
    entries: &mut [EnumeratedEntry],
    index: &HashMap<String, usize>,
    cancel: &AtomicBool,
    metadata_rows: &mut usize,
    progress: &mut F,
) -> Result<(), TransferError>
where
    F: FnMut(TransferProgress),
{
    let path = data_dir.join("transcript.db");
    if !path.is_file() {
        return Ok(());
    }
    let mut conn = open_readonly(&path)?;
    if !crate::ai_caption_db::schema_is_published(&conn).map_err(db_error)? {
        return Ok(());
    }
    prepare_metadata_scope(&mut conn, index, &HashMap::new(), cancel)?;
    let mut stmt = conn
        .prepare(
            "SELECT t.item_key,t.audio_stream,t.model_id,t.config_version,t.lang,
        t.duration_ms,t.segments,t.removed_counts,t.mtime,t.size,t.created_at
        FROM metadata_transfer_physical_scope AS s CROSS JOIN transcripts AS t
        WHERE t.item_key=s.item_key AND t.status='ok'",
        )
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |row| {
            let segments: String = row.get(6)?;
            let removed_counts: String = row.get(7)?;
            Ok((
                row.get::<_, String>(0)?,
                PortableTranscript {
                    audio_stream: usize::try_from(row.get::<_, i64>(1)?).map_err(|_| {
                        invalid_db_value(
                            1,
                            rusqlite::types::Type::Integer,
                            "transcript.db: audio_stream".into(),
                        )
                    })?,
                    model_id: row.get(2)?,
                    config_version: row.get(3)?,
                    lang: row.get(4)?,
                    duration_ms: row.get(5)?,
                    segments: serde_json::from_str(&segments).map_err(|error| {
                        invalid_db_value(
                            6,
                            rusqlite::types::Type::Text,
                            format!("transcript.db: segments: {error}"),
                        )
                    })?,
                    removed_counts: serde_json::from_str(&removed_counts).map_err(|error| {
                        invalid_db_value(
                            7,
                            rusqlite::types::Type::Text,
                            format!("transcript.db: removed_counts: {error}"),
                        )
                    })?,
                    mtime: row.get(8)?,
                    size: row.get(9)?,
                    created_at: row.get(10)?,
                },
            ))
        })
        .map_err(db_error)?;
    for row in rows {
        check_cancel(cancel)?;
        let (key, transcript) = row.map_err(db_error)?;
        validate_portable_transcript(&transcript)?;
        report_metadata_progress(metadata_rows, &key, progress);
        if let Some(&entry_index) = index.get(&key) {
            entries[entry_index].portable.transcript = Some(transcript);
        }
    }
    Ok(())
}

fn attach_spread_shift_metadata<F>(
    data_dir: &Path,
    entries: &mut [EnumeratedEntry],
    cancel: &AtomicBool,
    metadata_rows: &mut usize,
    progress: &mut F,
) -> Result<(), TransferError>
where
    F: FnMut(TransferProgress),
{
    let db_path = data_dir.join("spread_shift.db");
    let conn = if db_path.is_file() {
        let conn = open_readonly(&db_path)?;
        crate::spread_shift::validate_database_schema(&conn).map_err(TransferError::Database)?;
        conn.execute_batch("BEGIN").map_err(db_error)?;
        Some(conn)
    } else {
        None
    };
    for entry in entries {
        check_cancel(cancel)?;
        let coverage = match entry.portable.media_kind {
            PortableMediaKind::Directory | PortableMediaKind::Pdf => {
                crate::book_scope::BookScopeCoverage::Root
            }
            PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive => {
                crate::book_scope::BookScopeCoverage::Family
            }
            _ => continue,
        };
        let previous = match &conn {
            Some(conn) => read_spread_shift_family(conn, "spread_shifts", &entry.path, &coverage)?,
            None => HashMap::new(),
        };
        let mut scopes = Vec::with_capacity(previous.len());
        for (scope_prefix, anchor_ref) in previous {
            report_metadata_progress(metadata_rows, &scope_prefix, progress);
            scopes.push(PortableSpreadShiftScope {
                scope_prefix,
                anchor_ref,
            });
        }
        scopes.sort_by(|left, right| left.scope_prefix.cmp(&right.scope_prefix));
        let family = PortableSpreadShiftFamily { coverage, scopes };
        validate_spread_shift_family(&family, entry.portable.media_kind)?;
        // Explicit covered-empty families remove stale destination values too.
        entry.portable.spread_shift_family = Some(family);
    }
    if let Some(conn) = conn {
        conn.execute_batch("COMMIT").map_err(db_error)?;
    }
    Ok(())
}

fn validate_spread_shift_family(
    family: &PortableSpreadShiftFamily,
    media_kind: PortableMediaKind,
) -> Result<(), TransferError> {
    family.coverage.validate().map_err(TransferError::Invalid)?;
    if family.scopes.len() > MAX_BOOKMARKS_PER_ENTRY {
        return Err(TransferError::Invalid(
            "見開き調整のscope数が上限を超えています".into(),
        ));
    }
    let mut seen = HashSet::new();
    for scope in &family.scopes {
        let key = crate::book_scope::BookScopeKey::new(Path::new("scope"), &scope.scope_prefix)
            .map_err(TransferError::Invalid)?;
        if key.level_prefix != scope.scope_prefix
            || !seen.insert(key.storage_key())
            || !family.coverage.contains(&scope.scope_prefix)
        {
            return Err(TransferError::Invalid(
                "見開き調整のscopeが重複またはcoverage外です".into(),
            ));
        }
        scope
            .anchor_ref
            .validate()
            .map_err(TransferError::Invalid)?;
        match (&scope.anchor_ref, media_kind) {
            (
                crate::spread_shift::SpreadShiftPageRef::RelativePath(_),
                PortableMediaKind::Directory,
            )
            | (
                crate::spread_shift::SpreadShiftPageRef::DocumentPageIdentity(_),
                PortableMediaKind::Pdf,
            ) if scope.scope_prefix.is_empty() => {}
            (
                crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(member),
                PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive,
            ) => {
                let prefix = scope.scope_prefix.trim_end_matches('/').to_lowercase();
                let member = member.replace('\\', "/").to_lowercase();
                if !prefix.is_empty() && !member.starts_with(&format!("{prefix}/")) {
                    return Err(TransferError::Invalid(
                        "見開き調整の基点がscope外です".into(),
                    ));
                }
            }
            _ => {
                return Err(TransferError::Invalid(
                    "見開き調整の本・ページ種別が一致しません".into(),
                ));
            }
        }
    }
    Ok(())
}

type StoredSpreadShiftFamily = HashMap<String, crate::spread_shift::SpreadShiftPageRef>;

fn read_spread_shift_family_at(
    data_dir: &Path,
    root: &Path,
    coverage: &crate::book_scope::BookScopeCoverage,
) -> Result<StoredSpreadShiftFamily, TransferError> {
    let path = data_dir.join("spread_shift.db");
    if !path.is_file() {
        return Ok(HashMap::new());
    }
    let conn = open_readonly(&path)?;
    crate::spread_shift::validate_database_schema(&conn).map_err(TransferError::Database)?;
    conn.execute_batch("BEGIN").map_err(db_error)?;
    let result = read_spread_shift_family(&conn, "spread_shifts", root, coverage)?;
    conn.execute_batch("COMMIT").map_err(db_error)?;
    Ok(result)
}

fn read_spread_shift_family(
    conn: &Connection,
    table: &str,
    root: &Path,
    coverage: &crate::book_scope::BookScopeCoverage,
) -> Result<StoredSpreadShiftFamily, TransferError> {
    coverage.validate().map_err(TransferError::Invalid)?;
    let root_key = crate::book_scope::BookScopeKey::new(root, "")
        .map_err(TransferError::Invalid)?
        .storage_key();
    let mut values = HashMap::new();
    let mut read_rows = |sql: &str, parameters: Vec<String>| -> Result<(), TransferError> {
        let mut stmt = conn.prepare_cached(sql).map_err(db_error)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(parameters), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(db_error)?;
        for row in rows {
            let (key, json) = row.map_err(db_error)?;
            let prefix = if key == root_key {
                ""
            } else {
                key.strip_prefix(&format!("{root_key}/")).ok_or_else(|| {
                    TransferError::Database("見開き調整のscope keyが不正です".into())
                })?
            };
            let scope = crate::book_scope::BookScopeKey::new(root, prefix)
                .map_err(TransferError::Database)?;
            if scope.storage_key() != key || !coverage.contains(prefix) {
                return Err(TransferError::Database(
                    "見開き調整のscope keyが不正です".into(),
                ));
            }
            let anchor: crate::spread_shift::SpreadShiftPageRef = serde_json::from_str(&json)
                .map_err(|error| {
                    TransferError::Database(format!("見開き調整の基点が不正です: {error}"))
                })?;
            anchor.validate().map_err(TransferError::Database)?;
            values.insert(prefix.to_owned(), anchor);
        }
        Ok(())
    };
    match coverage {
        crate::book_scope::BookScopeCoverage::Family => read_rows(
            &format!(
                "SELECT path, anchor_ref FROM {table} WHERE path = ?1 OR (path >= ?2 AND path < ?3)"
            ),
            vec![
                root_key.clone(),
                format!("{root_key}/"),
                format!("{root_key}0"),
            ],
        )?,
        crate::book_scope::BookScopeCoverage::Root => read_rows(
            &format!("SELECT path, anchor_ref FROM {table} WHERE path = ?1"),
            vec![root_key.clone()],
        )?,
        crate::book_scope::BookScopeCoverage::Prefixes(prefixes) => {
            for prefix in prefixes {
                let key = crate::book_scope::BookScopeKey::new(root, prefix)
                    .map_err(TransferError::Invalid)?
                    .storage_key();
                read_rows(
                    &format!("SELECT path, anchor_ref FROM {table} WHERE path = ?1"),
                    vec![key],
                )?;
            }
        }
    }
    Ok(values)
}

#[derive(Default)]
struct SpreadShiftFamilyChanges {
    additions: usize,
    replacements: usize,
    removals: usize,
    scopes: BTreeSet<String>,
    observation_roots: BTreeSet<PathBuf>,
}

impl SpreadShiftFamilyChanges {
    fn merge(&mut self, other: Self) {
        self.additions += other.additions;
        self.replacements += other.replacements;
        self.removals += other.removals;
        self.scopes.extend(other.scopes);
        self.observation_roots.extend(other.observation_roots);
    }
}

fn publish_spread_shift_changes(
    committed: &mut ImportCommittedChanges,
    changes: SpreadShiftFamilyChanges,
) {
    committed.spread_shift_additions += changes.additions;
    committed.spread_shift_replacements += changes.replacements;
    committed.spread_shift_removals += changes.removals;
    committed.spread_shift_scopes.extend(changes.scopes);
    committed
        .spread_shift_observation_roots
        .extend(changes.observation_roots);
}

fn spread_shift_family_changes(
    root: &Path,
    family: &PortableSpreadShiftFamily,
    previous: &StoredSpreadShiftFamily,
) -> Result<SpreadShiftFamilyChanges, TransferError> {
    let mut changes = SpreadShiftFamilyChanges::default();
    let mut desired = HashMap::new();
    for scope in &family.scopes {
        let key = crate::book_scope::BookScopeKey::new(root, &scope.scope_prefix)
            .map_err(TransferError::Invalid)?;
        let prefix = key.level_prefix.to_lowercase();
        desired.insert(prefix.clone(), &scope.anchor_ref);
        match previous.get(&prefix) {
            Some(old) if old == &scope.anchor_ref => continue,
            Some(_) => changes.replacements += 1,
            None => changes.additions += 1,
        }
        changes.scopes.insert(key.storage_key());
        if !matches!(
            scope.anchor_ref,
            crate::spread_shift::SpreadShiftPageRef::RelativePath(_)
        ) {
            changes.observation_roots.insert(root.to_path_buf());
        }
    }
    for prefix in previous.keys() {
        if !desired.contains_key(prefix) {
            changes.removals += 1;
            changes.scopes.insert(
                crate::book_scope::BookScopeKey::new(root, prefix)
                    .map_err(TransferError::Invalid)?
                    .storage_key(),
            );
        }
    }
    Ok(changes)
}

fn apply_spread_shift_family(
    tx: &Connection,
    root: &Path,
    family: &PortableSpreadShiftFamily,
) -> Result<SpreadShiftFamilyChanges, TransferError> {
    let previous =
        read_spread_shift_family(tx, "spread_shift.spread_shifts", root, &family.coverage)?;
    let changes = spread_shift_family_changes(root, family, &previous)?;
    if changes.scopes.is_empty() {
        return Ok(changes);
    }
    // One item SAVEPOINT owns both covered omission removal and replacements.
    for prefix in previous.keys() {
        let key = crate::book_scope::BookScopeKey::new(root, prefix)
            .map_err(TransferError::Invalid)?
            .storage_key();
        tx.prepare_cached("DELETE FROM spread_shift.spread_shifts WHERE path = ?1")
            .map_err(db_error)?
            .execute([key])
            .map_err(db_error)?;
    }
    for scope in &family.scopes {
        let key = crate::book_scope::BookScopeKey::new(root, &scope.scope_prefix)
            .map_err(TransferError::Invalid)?
            .storage_key();
        let json = serde_json::to_string(&scope.anchor_ref)
            .map_err(|error| TransferError::Invalid(error.to_string()))?;
        tx.prepare_cached(
            "INSERT INTO spread_shift.spread_shifts (path, anchor_ref) VALUES (?1, ?2)",
        )
        .map_err(db_error)?
        .execute(params![key, json])
        .map_err(db_error)?;
    }
    Ok(changes)
}

fn composition_domain(
    media_kind: PortableMediaKind,
    prefix: &str,
) -> Result<crate::book_composition::PageDomain, TransferError> {
    use crate::book_composition::PageDomain;
    match media_kind {
        PortableMediaKind::Directory if prefix.is_empty() => Ok(PageDomain::ImageFolder),
        PortableMediaKind::Pdf if prefix.is_empty() => Ok(PageDomain::Document),
        PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive => {
            Ok(PageDomain::ArchiveLevel {
                prefix: prefix.into(),
            })
        }
        _ => Err(TransferError::Invalid(
            "本の構成の本・scope種別が一致しません".into(),
        )),
    }
}

fn validate_composition_family(
    family: &PortableCompositionFamily,
    media_kind: PortableMediaKind,
) -> Result<(), TransferError> {
    family.coverage.validate().map_err(TransferError::Invalid)?;
    composition_domain(media_kind, "")?;
    let root_only = match &family.coverage {
        crate::book_scope::BookScopeCoverage::Root => true,
        crate::book_scope::BookScopeCoverage::Prefixes(prefixes) => {
            prefixes.iter().all(String::is_empty)
        }
        crate::book_scope::BookScopeCoverage::Family => false,
    };
    if matches!(
        media_kind,
        PortableMediaKind::Directory | PortableMediaKind::Pdf
    ) && !root_only
    {
        return Err(TransferError::Invalid(
            "この本の構成はrootだけを対象にできます".into(),
        ));
    }
    if family.scopes.len() > MAX_BOOKMARKS_PER_ENTRY {
        return Err(TransferError::Invalid(
            "本の構成のscope数が上限を超えています".into(),
        ));
    }
    let mut seen = HashSet::new();
    for scope in &family.scopes {
        let normalized = crate::book_scope::normalize_level_prefix(&scope.scope_prefix)
            .map_err(TransferError::Invalid)?;
        if normalized != scope.scope_prefix
            || !seen.insert(normalized)
            || !family.coverage.contains(&scope.scope_prefix)
        {
            return Err(TransferError::Invalid(
                "本の構成のscopeが重複またはcoverage外です".into(),
            ));
        }
        let domain = composition_domain(media_kind, &scope.scope_prefix)?;
        scope
            .composition
            .validate(&domain)
            .map_err(|error| TransferError::Invalid(error.to_string()))?;
    }
    Ok(())
}

type StoredCompositionFamily = HashMap<String, crate::book_composition::store::StoredComposition>;

fn read_composition_family_at(
    data_dir: &Path,
    root: &Path,
    coverage: &crate::book_scope::BookScopeCoverage,
) -> Result<StoredCompositionFamily, TransferError> {
    let path = data_dir.join("book_composition.db");
    if !path
        .try_exists()
        .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?
    {
        return Ok(HashMap::new());
    }
    let conn = open_readonly(&path)?;
    crate::book_composition::store::validate_database_schema(&conn)
        .map_err(TransferError::Database)?;
    conn.execute_batch("BEGIN").map_err(db_error)?;
    let values = read_composition_family(&conn, "book_compositions", root, coverage)?;
    conn.execute_batch("COMMIT").map_err(db_error)?;
    Ok(values)
}

fn read_composition_family(
    conn: &Connection,
    table: &str,
    root: &Path,
    coverage: &crate::book_scope::BookScopeCoverage,
) -> Result<StoredCompositionFamily, TransferError> {
    coverage.validate().map_err(TransferError::Invalid)?;
    let root_key = crate::book_scope::BookScopeKey::new(root, "")
        .map_err(TransferError::Invalid)?
        .storage_key();
    let mut values = HashMap::new();
    let mut read_rows = |sql: &str, parameters: Vec<String>| -> Result<(), TransferError> {
        let mut stmt = conn.prepare_cached(sql).map_err(db_error)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(parameters), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(db_error)?;
        for row in rows {
            let (key, revision, schema, json) = row.map_err(db_error)?;
            let prefix = if key == root_key {
                ""
            } else {
                key.strip_prefix(&format!("{root_key}/")).ok_or_else(|| {
                    TransferError::Database("本の構成のscope keyが不正です".into())
                })?
            };
            let scope = crate::book_scope::BookScopeKey::new(root, prefix)
                .map_err(TransferError::Database)?;
            if scope.storage_key() != key || !coverage.contains(prefix) {
                return Err(TransferError::Database(
                    "本の構成のscope keyが不正です".into(),
                ));
            }
            let stored = crate::book_composition::store::decode_row(&key, revision, schema, &json)
                .map_err(TransferError::Database)?;
            values.insert(prefix.to_owned(), stored);
        }
        Ok(())
    };
    let select =
        format!("SELECT book_key, revision, schema_version, composition_json FROM {table}");
    match coverage {
        crate::book_scope::BookScopeCoverage::Family => read_rows(
            &format!("{select} WHERE book_key = ?1 OR (book_key >= ?2 AND book_key < ?3)"),
            vec![
                root_key.clone(),
                format!("{root_key}/"),
                format!("{root_key}0"),
            ],
        )?,
        crate::book_scope::BookScopeCoverage::Root => read_rows(
            &format!("{select} WHERE book_key = ?1"),
            vec![root_key.clone()],
        )?,
        crate::book_scope::BookScopeCoverage::Prefixes(prefixes) => {
            for prefix in prefixes {
                let key = crate::book_scope::BookScopeKey::new(root, prefix)
                    .map_err(TransferError::Invalid)?
                    .storage_key();
                read_rows(&format!("{select} WHERE book_key = ?1"), vec![key])?;
            }
        }
    }
    Ok(values)
}

fn attach_composition_metadata<F>(
    data_dir: &Path,
    entries: &mut [EnumeratedEntry],
    cancel: &AtomicBool,
    metadata_rows: &mut usize,
    progress: &mut F,
) -> Result<(), TransferError>
where
    F: FnMut(TransferProgress),
{
    let db_path = data_dir.join("book_composition.db");
    let conn = if db_path
        .try_exists()
        .map_err(|error| TransferError::Io(format!("{}: {error}", db_path.display())))?
    {
        let conn = open_readonly(&db_path)?;
        crate::book_composition::store::validate_database_schema(&conn)
            .map_err(TransferError::Database)?;
        conn.execute_batch("BEGIN").map_err(db_error)?;
        Some(conn)
    } else {
        None
    };
    for entry in entries {
        check_cancel(cancel)?;
        let coverage = match entry.portable.media_kind {
            PortableMediaKind::Directory | PortableMediaKind::Pdf => {
                crate::book_scope::BookScopeCoverage::Root
            }
            PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive => {
                crate::book_scope::BookScopeCoverage::Family
            }
            _ => continue,
        };
        let previous = match &conn {
            Some(conn) => {
                read_composition_family(conn, "book_compositions", &entry.path, &coverage)?
            }
            None => HashMap::new(),
        };
        let mut scopes = Vec::with_capacity(previous.len());
        for (scope_prefix, stored) in previous {
            let domain = composition_domain(entry.portable.media_kind, &scope_prefix)?;
            if domain != stored.domain {
                return Err(TransferError::Database(format!(
                    "本の構成の種類が不正です: {}",
                    entry.path.display()
                )));
            }
            report_metadata_progress(metadata_rows, &scope_prefix, progress);
            scopes.push(PortableCompositionScope {
                scope_prefix,
                composition: stored.composition,
            });
        }
        scopes.sort_by(|left, right| left.scope_prefix.cmp(&right.scope_prefix));
        let family = PortableCompositionFamily { coverage, scopes };
        validate_composition_family(&family, entry.portable.media_kind)?;
        entry.portable.composition_family = Some(family);
    }
    if let Some(conn) = conn {
        conn.execute_batch("COMMIT").map_err(db_error)?;
    }
    Ok(())
}

#[derive(Default)]
struct CompositionFamilyChanges {
    additions: usize,
    replacements: usize,
    removals: usize,
    scopes: BTreeSet<String>,
    observation_roots: BTreeSet<PathBuf>,
}

impl CompositionFamilyChanges {
    fn merge(&mut self, other: Self) {
        self.additions += other.additions;
        self.replacements += other.replacements;
        self.removals += other.removals;
        self.scopes.extend(other.scopes);
        self.observation_roots.extend(other.observation_roots);
    }
}

fn publish_composition_changes(
    committed: &mut ImportCommittedChanges,
    changes: CompositionFamilyChanges,
) {
    committed.composition_additions += changes.additions;
    committed.composition_replacements += changes.replacements;
    committed.composition_removals += changes.removals;
    committed.composition_scopes.extend(changes.scopes);
    committed
        .composition_observation_roots
        .extend(changes.observation_roots);
}

fn composition_family_changes(
    root: &Path,
    media_kind: PortableMediaKind,
    family: &PortableCompositionFamily,
    previous: &StoredCompositionFamily,
) -> Result<CompositionFamilyChanges, TransferError> {
    let mut changes = CompositionFamilyChanges::default();
    for (prefix, stored) in previous {
        if composition_domain(media_kind, prefix)? != stored.domain {
            return Err(TransferError::Database(
                "本の構成の保存種類が一致しません".into(),
            ));
        }
    }
    let mut desired = HashSet::new();
    for scope in &family.scopes {
        desired.insert(scope.scope_prefix.as_str());
        match previous.get(&scope.scope_prefix) {
            Some(old) if same_composition_content(&old.composition, &scope.composition) => continue,
            Some(_) => changes.replacements += 1,
            None => changes.additions += 1,
        }
        changes.scopes.insert(
            crate::book_scope::BookScopeKey::new(root, &scope.scope_prefix)
                .map_err(TransferError::Invalid)?
                .storage_key(),
        );
        if media_kind != PortableMediaKind::Directory {
            changes.observation_roots.insert(root.to_path_buf());
        }
    }
    for prefix in previous.keys() {
        if !desired.contains(prefix.as_str()) {
            changes.removals += 1;
            changes.scopes.insert(
                crate::book_scope::BookScopeKey::new(root, prefix)
                    .map_err(TransferError::Invalid)?
                    .storage_key(),
            );
        }
    }
    Ok(changes)
}

fn apply_composition_family(
    tx: &Connection,
    root: &Path,
    media_kind: PortableMediaKind,
    family: &PortableCompositionFamily,
) -> Result<CompositionFamilyChanges, TransferError> {
    validate_composition_family(family, media_kind)?;
    let previous = read_composition_family(
        tx,
        "book_composition.book_compositions",
        root,
        &family.coverage,
    )?;
    let changes = composition_family_changes(root, media_kind, family, &previous)?;
    let desired: HashSet<_> = family
        .scopes
        .iter()
        .map(|scope| scope.scope_prefix.as_str())
        .collect();
    for scope in &family.scopes {
        let key = crate::book_scope::BookScopeKey::new(root, &scope.scope_prefix)
            .map_err(TransferError::Invalid)?
            .storage_key();
        let domain = composition_domain(media_kind, &scope.scope_prefix)?;
        crate::book_composition::store::replace_row_in(
            tx,
            "book_composition.book_compositions",
            &key,
            &domain,
            &scope.composition,
        )
        .map_err(TransferError::Database)?;
    }
    for prefix in previous.keys() {
        if !desired.contains(prefix.as_str()) {
            let key = crate::book_scope::BookScopeKey::new(root, prefix)
                .map_err(TransferError::Invalid)?
                .storage_key();
            crate::book_composition::store::remove_row_in(
                tx,
                "book_composition.book_compositions",
                &key,
            )
            .map_err(TransferError::Database)?;
        }
    }
    Ok(changes)
}

fn same_composition_content(
    left: &crate::book_composition::BookComposition,
    right: &crate::book_composition::BookComposition,
) -> bool {
    let mut left = left.clone();
    let mut right = right.clone();
    left.revision = 0;
    right.revision = 0;
    left == right
}

fn page_state_for_key_mut<'a>(
    entries: &'a mut [EnumeratedEntry],
    virtual_index: &mut HashMap<(usize, String), usize>,
    physical_index: &HashMap<String, usize>,
    key: &str,
) -> Option<&'a mut PortablePageState> {
    let (entry_index, member) = locate_item_key(key, physical_index)?;
    Some(if let Some(member) = member {
        &mut get_virtual_item(entries, virtual_index, entry_index, member).page_state
    } else {
        &mut entries[entry_index].portable.page_state
    })
}

fn get_nested_container<'a>(
    entries: &'a mut [EnumeratedEntry],
    index: &mut HashMap<(usize, String), usize>,
    entry_index: usize,
    member: String,
) -> &'a mut PortableContainerState {
    let key = (entry_index, member.clone());
    let container_index = if let Some(&index) = index.get(&key) {
        index
    } else {
        let new_index = entries[entry_index].portable.nested_containers.len();
        entries[entry_index]
            .portable
            .nested_containers
            .push(PortableNestedContainer {
                member_key: member,
                state: PortableContainerState::default(),
            });
        index.insert(key, new_index);
        new_index
    };
    &mut entries[entry_index].portable.nested_containers[container_index].state
}

fn locate_container_key(
    key: &str,
    physical_index: &HashMap<String, usize>,
    entries: &[EnumeratedEntry],
) -> Option<(usize, Option<String>)> {
    if let Some(&index) = physical_index.get(key) {
        return Some((index, None));
    }
    let mut end = key.len();
    while let Some(offset) = key[..end].rfind('/') {
        let base = &key[..offset];
        if let Some(&index) = physical_index.get(base) {
            if entries[index].portable.kind == PortableEntryKind::File {
                let member = &key[offset + 1..];
                if !member.is_empty() {
                    return Some((index, Some(member.to_string())));
                }
            }
        }
        end = offset;
    }
    None
}

fn prepare_container_scope(
    conn: &mut Connection,
    entries: &[EnumeratedEntry],
    physical_index: &HashMap<String, usize>,
    cancel: &AtomicBool,
) -> Result<(), TransferError> {
    conn.execute_batch(
        "DROP TABLE IF EXISTS temp.metadata_transfer_container_scope;
         CREATE TEMP TABLE metadata_transfer_container_scope (
             item_key TEXT PRIMARY KEY,
             nested_lower TEXT NOT NULL,
             nested_upper TEXT NOT NULL,
             include_nested INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )
    .map_err(db_error)?;
    let tx = conn.transaction().map_err(db_error)?;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO metadata_transfer_container_scope
                    (item_key, nested_lower, nested_upper, include_nested)
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(db_error)?;
        for (key, &entry_index) in physical_index {
            check_cancel(cancel)?;
            insert
                .execute(params![
                    key,
                    format!("{key}/"),
                    format!("{key}0"),
                    i64::from(entries[entry_index].portable.kind == PortableEntryKind::File),
                ])
                .map_err(db_error)?;
        }
    }
    tx.commit().map_err(db_error)
}

struct ExportContainerIndex {
    keys: HashMap<String, usize>,
    cache_bases: HashMap<String, usize>,
}

fn prepare_export_container_index(
    data_dir: &Path,
    entries: &[EnumeratedEntry],
    source_index: &HashMap<String, usize>,
) -> Result<ExportContainerIndex, TransferError> {
    let mut container_index = ExportContainerIndex {
        keys: source_index.clone(),
        cache_bases: HashMap::new(),
    };
    for (entry_index, entry) in entries.iter().enumerate() {
        if !matches!(
            entry.portable.media_kind,
            PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
        ) {
            continue;
        }
        let cache_base = crate::path_key::normalize(
            &crate::archive_cache::cache_zip_path_for_data_dir(data_dir, &entry.path),
        );
        if let Some(previous) = container_index.keys.insert(cache_base.clone(), entry_index)
            && previous != entry_index
        {
            return Err(TransferError::Database(format!(
                "変換cache keyが別項目と重複しています: {}",
                entry.path.display()
            )));
        }
        container_index.cache_bases.insert(cache_base, entry_index);
    }
    Ok(container_index)
}

fn locate_export_container_key(
    key: &str,
    container_index: &ExportContainerIndex,
    container_origins: &mut [Option<PortableVirtualKeyBase>],
    entries: &[EnumeratedEntry],
) -> Result<Option<(usize, Option<String>)>, TransferError> {
    let located = if let Some(&entry_index) = container_index.keys.get(key) {
        Some((entry_index, None, key))
    } else {
        let mut located = None;
        let mut end = key.len();
        while let Some(offset) = key[..end].rfind('/') {
            let base = &key[..offset];
            if let Some(&entry_index) = container_index.keys.get(base)
                && entries[entry_index].portable.kind == PortableEntryKind::File
            {
                let member = &key[offset + 1..];
                if !member.is_empty() {
                    located = Some((entry_index, Some(member.to_string()), base));
                    break;
                }
            }
            end = offset;
        }
        located
    };
    let Some((entry_index, member, base)) = located else {
        return Ok(None);
    };
    let origin = if container_index.cache_bases.get(base) == Some(&entry_index) {
        PortableVirtualKeyBase::ConvertedCache
    } else {
        PortableVirtualKeyBase::Source
    };
    if let Some(previous) = container_origins[entry_index]
        && previous != origin
    {
        return Err(TransferError::Database(format!(
            "変換コンテナのメタ情報がsource keyとcache keyの両方にあります: {}。同じアーカイブを直接閲覧と変換キャッシュの両方で編集した可能性があります",
            entries[entry_index].path.display()
        )));
    }
    container_origins[entry_index] = Some(origin);
    Ok(Some((entry_index, member)))
}

fn attach_extended_metadata<F>(
    data_dir: &Path,
    entries: &mut [EnumeratedEntry],
    physical_index: &HashMap<String, usize>,
    page_index: &ExportPageIndex,
    page_origins: &mut [Option<PortableVirtualKeyBase>],
    virtual_index: &mut HashMap<(usize, String), usize>,
    cancel: &AtomicBool,
    metadata_rows: &mut usize,
    progress: &mut F,
) -> Result<(), TransferError>
where
    F: FnMut(TransferProgress),
{
    let mut attach_page_rows = |db_name: &str,
                                sql: &str,
                                mut apply: Box<
        dyn FnMut(&rusqlite::Row<'_>, &str, &mut PortablePageState) -> rusqlite::Result<()>,
    >|
     -> Result<(), TransferError> {
        let path = data_dir.join(db_name);
        if !path.is_file() {
            return Ok(());
        }
        let mut conn = open_readonly(&path)?;
        prepare_metadata_scope(&mut conn, physical_index, &page_index.keys, cancel)?;
        let mut stmt = conn.prepare(sql).map_err(db_error)?;
        let mut rows = stmt.query([]).map_err(db_error)?;
        while let Some(row) = rows.next().map_err(db_error)? {
            check_cancel(cancel)?;
            let key: String = row.get(0).map_err(db_error)?;
            report_metadata_progress(metadata_rows, &key, progress);
            locate_export_page_key(&key, page_index, page_origins, entries)?;
            if let Some(state) =
                page_state_for_key_mut(entries, virtual_index, &page_index.keys, &key)
            {
                apply(row, &key, state).map_err(db_error)?;
            }
        }
        Ok(())
    };

    attach_page_rows(
        "rotation.db",
        "SELECT r.path, r.angle
           FROM metadata_transfer_scope AS s CROSS JOIN rotations AS r
          WHERE r.path = s.item_key
         UNION ALL
         SELECT r.path, r.angle
           FROM metadata_transfer_scope AS s CROSS JOIN rotations AS r
          WHERE r.path >= s.virtual_lower AND r.path < s.virtual_upper",
        Box::new(|row, key, state| {
            let angle = row.get::<_, i32>(1)?;
            if !matches!(angle, 90 | 180 | 270) {
                return Err(invalid_db_value(
                    1,
                    rusqlite::types::Type::Integer,
                    format!("rotation.db: {key}: angle={angle}"),
                ));
            }
            state.rotation_degrees = Some(angle);
            Ok(())
        }),
    )?;
    attach_page_rows(
        "adjustment.db",
        "SELECT p.page_path, p.params_json
           FROM metadata_transfer_scope AS s CROSS JOIN page_params AS p
          WHERE p.page_path = s.item_key
         UNION ALL
         SELECT p.page_path, p.params_json
           FROM metadata_transfer_scope AS s CROSS JOIN page_params AS p
          WHERE p.page_path >= s.virtual_lower AND p.page_path < s.virtual_upper",
        Box::new(|row, _key, state| {
            let json: String = row.get(1)?;
            state.adjustment = Some(parse_db_json(&json, 1)?);
            Ok(())
        }),
    )?;
    attach_page_rows(
        "mask.db",
        "SELECT m.path, m.mask_data, m.width, m.height, m.vectors
           FROM metadata_transfer_scope AS s CROSS JOIN masks AS m
          WHERE m.path = s.item_key
         UNION ALL
         SELECT m.path, m.mask_data, m.width, m.height, m.vectors
           FROM metadata_transfer_scope AS s CROSS JOIN masks AS m
          WHERE m.path >= s.virtual_lower AND m.path < s.virtual_upper",
        Box::new(|row, key, state| {
            let raw: Vec<u8> = row.get(1)?;
            let width: i64 = row.get(2)?;
            let height: i64 = row.get(3)?;
            let vectors: Option<String> = row.get(4)?;
            let width = u32::try_from(width)
                .ok()
                .filter(|value| *value != 0)
                .ok_or_else(|| {
                    invalid_db_value(
                        2,
                        rusqlite::types::Type::Integer,
                        format!("mask.db: {key}: width={width}"),
                    )
                })?;
            let height = u32::try_from(height)
                .ok()
                .filter(|value| *value != 0)
                .ok_or_else(|| {
                    invalid_db_value(
                        3,
                        rusqlite::types::Type::Integer,
                        format!("mask.db: {key}: height={height}"),
                    )
                })?;
            let shapes = vectors
                .as_deref()
                .map(crate::mask_db::try_shapes_from_json)
                .transpose()
                .map_err(|error| {
                    invalid_db_value(
                        4,
                        rusqlite::types::Type::Text,
                        format!("mask.db: {key}: vectors JSON: {error}"),
                    )
                })?
                .unwrap_or_default();
            state.mask = Some(crate::sidecar::SidecarMask::from_raw(
                &raw, &shapes, width, height,
            ));
            Ok(())
        }),
    )?;
    attach_page_rows(
        "conceal.db",
        "SELECT c.page_path, c.bitmap_data, c.bitmap_w, c.bitmap_h, c.shapes
           FROM metadata_transfer_scope AS s CROSS JOIN conceal_entries AS c
          WHERE c.page_path = s.item_key
         UNION ALL
         SELECT c.page_path, c.bitmap_data, c.bitmap_w, c.bitmap_h, c.shapes
           FROM metadata_transfer_scope AS s CROSS JOIN conceal_entries AS c
          WHERE c.page_path >= s.virtual_lower AND c.page_path < s.virtual_upper",
        Box::new(|row, key, state| {
            let raw: Vec<u8> = row.get(1)?;
            let width: i64 = row.get(2)?;
            let height: i64 = row.get(3)?;
            let vectors: Option<String> = row.get(4)?;
            let width = u32::try_from(width)
                .ok()
                .filter(|value| *value != 0)
                .ok_or_else(|| {
                    invalid_db_value(
                        2,
                        rusqlite::types::Type::Integer,
                        format!("conceal.db: {key}: width={width}"),
                    )
                })?;
            let height = u32::try_from(height)
                .ok()
                .filter(|value| *value != 0)
                .ok_or_else(|| {
                    invalid_db_value(
                        3,
                        rusqlite::types::Type::Integer,
                        format!("conceal.db: {key}: height={height}"),
                    )
                })?;
            let shapes = vectors
                .as_deref()
                .map(crate::mask_db::try_shapes_from_json)
                .transpose()
                .map_err(|error| {
                    invalid_db_value(
                        4,
                        rusqlite::types::Type::Text,
                        format!("conceal.db: {key}: shapes JSON: {error}"),
                    )
                })?
                .unwrap_or_default();
            state.conceal = Some(crate::sidecar::SidecarMask::from_raw(
                &raw, &shapes, width, height,
            ));
            Ok(())
        }),
    )?;
    attach_page_rows(
        "local_adjust.db",
        "SELECT p.page_path, p.layers_json
           FROM metadata_transfer_scope AS s CROSS JOIN local_adjust_pages AS p
          WHERE p.page_path = s.item_key
         UNION ALL
         SELECT p.page_path, p.layers_json
           FROM metadata_transfer_scope AS s CROSS JOIN local_adjust_pages AS p
          WHERE p.page_path >= s.virtual_lower AND p.page_path < s.virtual_upper",
        Box::new(|row, _key, state| {
            let json: String = row.get(1)?;
            state.local_adjust_layers = Some(parse_db_json(&json, 1)?);
            Ok(())
        }),
    )?;
    attach_page_rows(
        "export_crop.db",
        "SELECT p.page_path, p.min_x, p.min_y, p.max_x, p.max_y, p.aspect_mode,
                p.source_width, p.source_height
           FROM metadata_transfer_scope AS s CROSS JOIN export_crop_pages AS p
          WHERE p.page_path = s.item_key
         UNION ALL
         SELECT p.page_path, p.min_x, p.min_y, p.max_x, p.max_y, p.aspect_mode,
                p.source_width, p.source_height
           FROM metadata_transfer_scope AS s CROSS JOIN export_crop_pages AS p
          WHERE p.page_path >= s.virtual_lower AND p.page_path < s.virtual_upper",
        Box::new(|row, _key, state| {
            let aspect: String = row.get(5)?;
            state.export_crop = Some(crate::export_crop::CropSettings {
                rect: crate::export_crop::CropRect {
                    min_x: row.get(1)?,
                    min_y: row.get(2)?,
                    max_x: row.get(3)?,
                    max_y: row.get(4)?,
                },
                aspect_mode: crate::export_crop::CropAspectMode::from_stable_key(&aspect),
                source_size: crate::export_crop::read_source_size(row, 6, 7)?,
            });
            Ok(())
        }),
    )?;
    attach_page_rows(
        "comic.db",
        "SELECT c.page_path, c.doc_json
           FROM metadata_transfer_scope AS s CROSS JOIN comic_entries AS c
          WHERE c.page_path = s.item_key
         UNION ALL
         SELECT c.page_path, c.doc_json
           FROM metadata_transfer_scope AS s CROSS JOIN comic_entries AS c
          WHERE c.page_path >= s.virtual_lower AND c.page_path < s.virtual_upper",
        Box::new(|row, _key, state| {
            let json: String = row.get(1)?;
            state.comic = Some(parse_db_json(&json, 1)?);
            Ok(())
        }),
    )?;
    attach_page_rows(
        "view_trim.db",
        "SELECT p.page_path, p.override_json
           FROM metadata_transfer_scope AS s CROSS JOIN view_trim_pages AS p
          WHERE p.page_path = s.item_key
         UNION ALL
         SELECT p.page_path, p.override_json
           FROM metadata_transfer_scope AS s CROSS JOIN view_trim_pages AS p
          WHERE p.page_path >= s.virtual_lower AND p.page_path < s.virtual_upper",
        Box::new(|row, _key, state| {
            let json: String = row.get(1)?;
            state.view_trim = Some(parse_db_json(&json, 1)?);
            Ok(())
        }),
    )?;
    drop(attach_page_rows);

    let stripped_index: HashMap<String, usize> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| (crate::path_key::normalize(&entry.path), index))
        .collect();
    let container_index = prepare_export_container_index(data_dir, entries, &stripped_index)?;
    let mut container_origins = vec![None; entries.len()];
    let mut nested_index = HashMap::new();

    let spread_path = data_dir.join("spread.db");
    if spread_path.is_file() {
        let mut conn = open_readonly(&spread_path)?;
        prepare_container_scope(&mut conn, entries, &container_index.keys, cancel)?;
        let mut stmt = conn
            .prepare(
                "SELECT p.path, p.mode, p.flow, p.direction
                   FROM metadata_transfer_container_scope AS s CROSS JOIN spreads AS p
                  WHERE p.path = s.item_key
                     OR (s.include_nested != 0 AND p.path >= s.nested_lower AND p.path < s.nested_upper)",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    PortableSpreadState {
                        mode: row.get(1)?,
                        flow: row.get(2)?,
                        direction: row.get(3)?,
                    },
                ))
            })
            .map_err(db_error)?;
        for row in rows {
            check_cancel(cancel)?;
            let (key, spread) = row.map_err(db_error)?;
            report_metadata_progress(metadata_rows, &key, progress);
            if let Some((entry_index, member)) = locate_export_container_key(
                &key,
                &container_index,
                &mut container_origins,
                entries,
            )? {
                if let Some(member) = member {
                    get_nested_container(entries, &mut nested_index, entry_index, member).spread =
                        Some(spread);
                } else {
                    entries[entry_index].portable.container_state.spread = Some(spread);
                }
            }
        }
        let has_final_cover_table = conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM sqlite_master
                     WHERE type = 'table' AND name = 'final_cover_spreads'
                 )",
                [],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false);
        if has_final_cover_table {
            let mut stmt = conn
                .prepare(
                    "SELECT p.path, p.preference
                       FROM metadata_transfer_container_scope AS s
                       CROSS JOIN final_cover_spreads AS p
                      WHERE p.path = s.item_key
                         OR (s.include_nested != 0
                             AND p.path >= s.nested_lower AND p.path < s.nested_upper)",
                )
                .map_err(db_error)?;
            let rows = stmt
                .query_map([], |row| {
                    let value = row.get::<_, i32>(1)?;
                    Ok((
                        row.get::<_, String>(0)?,
                        crate::settings::FinalCoverSpreadPreference::from_int(value),
                    ))
                })
                .map_err(db_error)?;
            for row in rows {
                check_cancel(cancel)?;
                let (key, preference) = row.map_err(db_error)?;
                let Some(preference) = preference else {
                    continue;
                };
                report_metadata_progress(metadata_rows, &key, progress);
                if let Some((entry_index, member)) = locate_export_container_key(
                    &key,
                    &container_index,
                    &mut container_origins,
                    entries,
                )? {
                    if let Some(member) = member {
                        get_nested_container(entries, &mut nested_index, entry_index, member)
                            .final_cover_spread = Some(preference);
                    } else {
                        entries[entry_index]
                            .portable
                            .container_state
                            .final_cover_spread = Some(preference);
                    }
                }
            }
        }
        let has_singleton_placement_table = conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM sqlite_master
                     WHERE type = 'table' AND name = 'singleton_spread_placements'
                 )",
                [],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false);
        let endpoint_table_exists = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'singleton_spread_endpoint_placements')",
                [],
                |row| row.get::<_, bool>(0),
            )
            .map_err(db_error)?;
        let marker_table_exists = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'spread_meta')",
                [],
                |row| row.get::<_, bool>(0),
            )
            .map_err(db_error)?;
        let has_singleton_endpoint_table = if marker_table_exists {
            let completed = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM spread_meta WHERE key = 'singleton_endpoint_placements_v1' AND value = '1')",
                [],
                |row| row.get::<_, bool>(0),
            ).map_err(db_error)?;
            if completed && !endpoint_table_exists {
                return Err(TransferError::Invalid(
                    "見開き端の移行済み表がありません".into(),
                ));
            }
            completed
        } else {
            false
        };
        if has_singleton_placement_table && !has_singleton_endpoint_table {
            let mut stmt = conn
                .prepare(
                    "SELECT p.path, p.preference
                       FROM metadata_transfer_container_scope AS s
                       CROSS JOIN singleton_spread_placements AS p
                      WHERE p.path = s.item_key
                         OR (s.include_nested != 0
                             AND p.path >= s.nested_lower AND p.path < s.nested_upper)",
                )
                .map_err(db_error)?;
            let rows = stmt
                .query_map([], |row| {
                    let value = row.get::<_, i32>(1)?;
                    Ok((
                        row.get::<_, String>(0)?,
                        crate::settings::SingletonSpreadPlacementPreference::from_int(value),
                    ))
                })
                .map_err(db_error)?;
            for row in rows {
                check_cancel(cancel)?;
                let (key, preference) = row.map_err(db_error)?;
                let Some(preference) = preference else {
                    continue;
                };
                report_metadata_progress(metadata_rows, &key, progress);
                if let Some((entry_index, member)) = locate_export_container_key(
                    &key,
                    &container_index,
                    &mut container_origins,
                    entries,
                )? {
                    if let Some(member) = member {
                        get_nested_container(entries, &mut nested_index, entry_index, member)
                            .singleton_spread_endpoints = Some(preference.into());
                    } else {
                        entries[entry_index]
                            .portable
                            .container_state
                            .singleton_spread_endpoints = Some(preference.into());
                    }
                }
            }
        }
        if has_singleton_endpoint_table {
            let mut stmt = conn
                .prepare(
                    "SELECT p.path, p.first_preference, p.last_preference
                   FROM metadata_transfer_container_scope AS s
                   CROSS JOIN singleton_spread_endpoint_placements AS p
                  WHERE p.path = s.item_key
                     OR (s.include_nested != 0
                         AND p.path >= s.nested_lower AND p.path < s.nested_upper)",
                )
                .map_err(db_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i32>(1)?,
                        row.get::<_, i32>(2)?,
                    ))
                })
                .map_err(db_error)?;
            for row in rows {
                check_cancel(cancel)?;
                let (key, first, last) = row.map_err(db_error)?;
                let preferences = crate::settings::SingletonSpreadEndpointPreferences {
                    first: crate::settings::SingletonSpreadPlacementPreference::from_int(first)
                        .ok_or_else(|| {
                            TransferError::Invalid("先頭単ページ設定が不正です".into())
                        })?,
                    last: crate::settings::SingletonSpreadPlacementPreference::from_int(last)
                        .ok_or_else(|| {
                            TransferError::Invalid("末尾単ページ設定が不正です".into())
                        })?,
                };
                report_metadata_progress(metadata_rows, &key, progress);
                if let Some((entry_index, member)) = locate_export_container_key(
                    &key,
                    &container_index,
                    &mut container_origins,
                    entries,
                )? {
                    if let Some(member) = member {
                        get_nested_container(entries, &mut nested_index, entry_index, member)
                            .singleton_spread_endpoints = Some(preferences);
                    } else {
                        entries[entry_index]
                            .portable
                            .container_state
                            .singleton_spread_endpoints = Some(preferences);
                    }
                }
            }
        }
        let has_page_alone_table = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'page_alone_preferences')",
            [],
            |row| row.get::<_, bool>(0),
        ).map_err(db_error)?;
        if has_page_alone_table {
            let mut stmt = conn
                .prepare(
                    "SELECT p.path, p.after_cover_preference, p.last_preference
                   FROM metadata_transfer_container_scope AS s
                   CROSS JOIN page_alone_preferences AS p
                  WHERE p.path = s.item_key
                     OR (s.include_nested != 0
                         AND p.path >= s.nested_lower AND p.path < s.nested_upper)",
                )
                .map_err(db_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i32>(1)?,
                        row.get::<_, i32>(2)?,
                    ))
                })
                .map_err(db_error)?;
            for row in rows {
                check_cancel(cancel)?;
                let (key, after_cover, last) = row.map_err(db_error)?;
                let preferences = crate::settings::PageAlonePreferences {
                    after_cover: crate::settings::PageAlonePreference::from_int(after_cover)
                        .ok_or_else(|| {
                            TransferError::Invalid("表紙の次の単独設定が不正です".into())
                        })?,
                    last: crate::settings::PageAlonePreference::from_int(last).ok_or_else(
                        || TransferError::Invalid("最終ページの単独設定が不正です".into()),
                    )?,
                };
                report_metadata_progress(metadata_rows, &key, progress);
                if let Some((entry_index, member)) = locate_export_container_key(
                    &key,
                    &container_index,
                    &mut container_origins,
                    entries,
                )? {
                    if let Some(member) = member {
                        get_nested_container(entries, &mut nested_index, entry_index, member)
                            .page_alone_preferences = Some(preferences);
                    } else {
                        entries[entry_index]
                            .portable
                            .container_state
                            .page_alone_preferences = Some(preferences);
                    }
                }
            }
        }
    }

    let view_trim_path = data_dir.join("view_trim.db");
    if view_trim_path.is_file() {
        let mut conn = open_readonly(&view_trim_path)?;
        prepare_container_scope(&mut conn, entries, &container_index.keys, cancel)?;
        let mut stmt = conn
            .prepare(
                "SELECT p.book_key, p.state_json
                   FROM metadata_transfer_container_scope AS s CROSS JOIN view_trim_books AS p
                  WHERE p.book_key = s.item_key
                     OR (s.include_nested != 0 AND p.book_key >= s.nested_lower AND p.book_key < s.nested_upper)",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(db_error)?;
        for row in rows {
            check_cancel(cancel)?;
            let (key, json) = row.map_err(db_error)?;
            report_metadata_progress(metadata_rows, &key, progress);
            let state = serde_json::from_str(&json).map_err(|error| {
                TransferError::Database(format!("view_trim.db state_json: {error}"))
            })?;
            if let Some((entry_index, member)) = locate_export_container_key(
                &key,
                &container_index,
                &mut container_origins,
                entries,
            )? {
                if let Some(member) = member {
                    get_nested_container(entries, &mut nested_index, entry_index, member)
                        .view_trim = Some(state);
                } else {
                    entries[entry_index].portable.container_state.view_trim = Some(state);
                }
            }
        }
    }

    for (entry_index, entry) in entries.iter_mut().enumerate() {
        entry.portable.container_key_base =
            container_origins[entry_index].unwrap_or(PortableVirtualKeyBase::Source);
    }

    let folder_pin_path = data_dir.join("folder_thumb_pins.db");
    if folder_pin_path.is_file() {
        let mut conn = open_readonly(&folder_pin_path)?;
        prepare_container_scope(&mut conn, entries, physical_index, cancel)?;
        let mut stmt = conn
            .prepare(
                "SELECT p.*
                   FROM metadata_transfer_container_scope AS s
                  CROSS JOIN folder_thumb_pins AS p
                  WHERE p.container_key = s.item_key
                     OR (s.include_nested != 0 AND p.container_key >= s.nested_lower AND p.container_key < s.nested_upper)",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                let key: String = row.get(0)?;
                let raw_page = row.get::<_, Option<i64>>(4)?;
                let source_page = raw_page
                    .map(|value| {
                        u32::try_from(value).map_err(|_| {
                            invalid_db_value(
                                4,
                                rusqlite::types::Type::Integer,
                                format!("folder_thumb_pins.db: {key}: source_page={value}"),
                            )
                        })
                    })
                    .transpose()?;
                Ok((
                    key,
                    PortableFolderThumbPin {
                        source_kind: row.get(1)?,
                        source_rel: row.get(2)?,
                        source_entry: row.get(3)?,
                        source_page,
                        cover_crop: crate::folder_thumb_pins::decode_cover_crop(row)
                            .map(|c| c.values()),
                    },
                ))
            })
            .map_err(db_error)?;
        for row in rows {
            check_cancel(cancel)?;
            let (key, pin) = row.map_err(db_error)?;
            report_metadata_progress(metadata_rows, &key, progress);
            if let Some((entry_index, member)) = locate_container_key(&key, physical_index, entries)
            {
                if let Some(member) = member {
                    get_nested_container(entries, &mut nested_index, entry_index, member)
                        .folder_thumb_pin = Some(pin);
                } else {
                    entries[entry_index]
                        .portable
                        .container_state
                        .folder_thumb_pin = Some(pin);
                }
            }
        }
    }

    let video_pin_path = data_dir.join("video_pins.db");
    if video_pin_path.is_file() {
        let mut conn = open_readonly(&video_pin_path)?;
        prepare_metadata_scope(&mut conn, physical_index, physical_index, cancel)?;
        let mut stmt = conn
            .prepare(
                "SELECT p.path, p.pin_pts_secs, p.thumb_webp, p.thumb_pts_secs
                   FROM metadata_transfer_physical_scope AS s CROSS JOIN video_pins AS p
                  WHERE p.path = s.item_key",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                let webp: Option<Vec<u8>> = row.get(2)?;
                Ok((
                    row.get::<_, String>(0)?,
                    PortableVideoPin {
                        pin_pts_secs: row.get(1)?,
                        thumb_webp_base64: webp
                            .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)),
                        thumb_pts_secs: row.get(3)?,
                    },
                ))
            })
            .map_err(db_error)?;
        for row in rows {
            check_cancel(cancel)?;
            let (key, pin) = row.map_err(db_error)?;
            report_metadata_progress(metadata_rows, &key, progress);
            if let Some(&entry_index) = physical_index.get(&key) {
                entries[entry_index].portable.video_pin = Some(pin);
            }
        }
    }
    Ok(())
}

/// Bundles are made to be handed to other people, so a row read out of one is exactly
/// the input a mask budget is for.
fn parse_db_json<T: serde::de::DeserializeOwned>(json: &str, column: usize) -> rusqlite::Result<T> {
    let _mask_budget = local_adjust_core::mask_codec::DocumentBudget::open();
    serde_json::from_str(json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn report_metadata_progress<F>(processed: &mut usize, key: &str, progress: &mut F)
where
    F: FnMut(TransferProgress),
{
    *processed += 1;
    if *processed == 1 || *processed % 128 == 0 {
        progress(TransferProgress {
            phase: TransferPhase::ReadingMetadata,
            processed: *processed,
            total: 0,
            current_path: Some(key.to_string()),
        });
    }
}

fn get_virtual_item<'a>(
    entries: &'a mut [EnumeratedEntry],
    index: &mut HashMap<(usize, String), usize>,
    entry_index: usize,
    member: String,
) -> &'a mut PortableVirtualItem {
    let key = (entry_index, member.clone());
    let virtual_index = if let Some(&index) = index.get(&key) {
        index
    } else {
        let new_index = entries[entry_index].portable.virtual_items.len();
        entries[entry_index]
            .portable
            .virtual_items
            .push(PortableVirtualItem {
                member_key: member,
                rating: None,
                tags: Vec::new(),
                tags_decided: false,
                page_state: PortablePageState::default(),
            });
        index.insert(key, new_index);
        new_index
    };
    &mut entries[entry_index].portable.virtual_items[virtual_index]
}

fn locate_item_key(
    key: &str,
    physical_index: &HashMap<String, usize>,
) -> Option<(usize, Option<String>)> {
    if let Some(&index) = physical_index.get(key) {
        return Some((index, None));
    }
    let (base, member) = key.split_once("::")?;
    physical_index
        .get(base)
        .copied()
        .map(|index| (index, Some(member.to_string())))
}

fn summarize_entry(summary: &mut ExportSummary, entry: &PortableEntry) {
    summary.entries += 1;
    summary.ratings += usize::from(entry.rating.is_some());
    summary.tagged_items += usize::from(!entry.tags.is_empty());
    summary.timed_bookmarks += entry.timed_bookmarks.len();
    summary.book_bookmarks += entry.book_bookmarks.len();
    summary.page_states += usize::from(!entry.page_state.is_empty());
    summary.container_states += usize::from(entry.container_state.has_view_state());
    summary.spread_shifts += entry
        .spread_shift_family
        .as_ref()
        .map_or(0, |family| family.scopes.len());
    summary.auto_tags += usize::from(matches!(entry.auto_tags, Some(Some(_))));
    summary.ai_captions += usize::from(entry.ai_caption.is_some());
    summary.transcripts += usize::from(entry.transcript.is_some());
    summary.compositions += entry
        .composition_family
        .as_ref()
        .map_or(0, |family| family.scopes.len());
    summary.container_states += entry
        .nested_containers
        .iter()
        .filter(|container| container.state.has_view_state())
        .count();
    summary.thumbnail_pins += usize::from(entry.video_pin.is_some());
    summary.thumbnail_pins += usize::from(entry.container_state.folder_thumb_pin.is_some());
    summary.thumbnail_pins += entry
        .nested_containers
        .iter()
        .filter(|container| container.state.folder_thumb_pin.is_some())
        .count();
    for virtual_item in &entry.virtual_items {
        summary.ratings += usize::from(virtual_item.rating.is_some());
        summary.tagged_items += usize::from(!virtual_item.tags.is_empty());
        summary.page_states += usize::from(!virtual_item.page_state.is_empty());
    }
}

fn read_bundle_manifest(root: &Path, cancel: &AtomicBool) -> Result<BundleManifest, TransferError> {
    check_cancel(cancel)?;
    let bundle_dir = root.join(SIDECAR_FILENAME);
    ensure_plain_directory(&bundle_dir)?;
    let path = bundle_dir.join(BUNDLE_MANIFEST_FILENAME);
    ensure_plain_file(&path)?;
    let metadata = fs::metadata(&path)
        .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?;
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(TransferError::Invalid(format!(
            "manifestサイズが上限 {} KiB を超えています",
            MAX_MANIFEST_BYTES / 1024
        )));
    }
    let file = File::open(&path)
        .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?;
    let reader = BufReader::new(file.take(MAX_MANIFEST_BYTES + 1));
    let reader = CancelReader {
        inner: reader,
        cancel,
    };
    let mut manifest: BundleManifest = serde_json::from_reader(reader).map_err(|error| {
        if cancel.load(Ordering::Relaxed) {
            TransferError::Cancelled
        } else {
            TransferError::Invalid(format!("JSON: {error}"))
        }
    })?;
    validate_bundle_manifest(&manifest)?;
    // Earlier versions cannot authorize composition replacement, even when a
    // producer retained an unknown field while rewriting an older bundle.
    if manifest.version < COMPOSITION_FORMAT_VERSION {
        manifest.sections.composition = false;
    }
    if manifest.version < AUTO_TAG_FORMAT_VERSION {
        manifest.sections.auto_tags = false;
    }
    if manifest.version < TRANSCRIPT_FORMAT_VERSION {
        manifest.sections.transcripts = false;
    }
    if manifest.version < AI_CAPTION_FORMAT_VERSION {
        manifest.sections.ai_captions = false;
    }
    let generation_dir = bundle_generation_dir(&bundle_dir, &manifest.generation);
    ensure_plain_directory(&generation_dir)?;
    ensure_plain_directory(&generation_dir.join(SHARDS_DIRNAME))?;
    check_cancel(cancel)?;
    Ok(manifest)
}

fn visit_bundle_entries<F>(
    root: &Path,
    manifest: &BundleManifest,
    cancel: &AtomicBool,
    mut visit: F,
) -> Result<(), TransferError>
where
    F: FnMut(&PortableEntry, usize, usize) -> Result<(), TransferError>,
{
    let bundle_dir = root.join(SIDECAR_FILENAME);
    let shards_dir = bundle_generation_dir(&bundle_dir, &manifest.generation).join(SHARDS_DIRNAME);
    ensure_plain_directory(&shards_dir)?;

    let mut shard_count = 0_u64;
    let mut entry_count = 0_u64;
    let mut saw_root_shard = false;
    let mut duplicate_guard = DiskDuplicateGuard::new()?;
    let shards = fs::read_dir(&shards_dir)
        .map_err(|error| TransferError::Io(format!("{}: {error}", shards_dir.display())))?;
    for shard in shards {
        check_cancel(cancel)?;
        let shard = shard.map_err(|error| TransferError::Io(error.to_string()))?;
        let path = shard.path();
        ensure_plain_file(&path)?;
        let name = shard.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| TransferError::Invalid("Unicodeでないshard名があります".into()))?;
        if !name.ends_with(&format!(".{SHARD_EXTENSION}")) {
            return Err(TransferError::Invalid(format!(
                "不明なshardファイルがあります: {name}"
            )));
        }

        let file = File::open(&path)
            .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?;
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        if !read_bounded_line(
            &mut reader,
            &mut line,
            MAX_SHARD_HEADER_BYTES,
            cancel,
            &path,
        )? {
            return Err(TransferError::Invalid(format!(
                "shard headerがありません: {name}"
            )));
        }
        let header: ShardHeader = parse_json_record(&line, &path, 1)?;
        validate_shard_header(&header, manifest, name)?;
        saw_root_shard |= header.folder == ".";
        shard_count = shard_count
            .checked_add(1)
            .ok_or_else(|| TransferError::Invalid("shard数が表現範囲を超えています".into()))?;

        let mut line_number = 1_usize;
        while read_bounded_line(&mut reader, &mut line, MAX_RECORD_BYTES, cancel, &path)? {
            line_number += 1;
            let mut entry: PortableEntry = parse_json_record(&line, &path, line_number)?;
            if manifest.version < COVER_CROP_FORMAT_VERSION {
                if let Some(pin) = &mut entry.container_state.folder_thumb_pin {
                    pin.cover_crop = None;
                }
                for nested in &mut entry.nested_containers {
                    if let Some(pin) = &mut nested.state.folder_thumb_pin {
                        pin.cover_crop = None;
                    }
                }
            }
            validate_portable_entry(&entry)?;
            validate_shard_entry_path(&header.folder, &entry.path)?;
            let identity = entry.path.to_lowercase();
            if !duplicate_guard.insert(&identity)? {
                return Err(TransferError::Invalid(format!(
                    "bundle内のパスが重複しています: {}",
                    entry.path
                )));
            }
            let index = usize_from_count(entry_count, "項目数")?;
            visit(&entry, index, line.len())?;
            entry_count = entry_count
                .checked_add(1)
                .ok_or_else(|| TransferError::Invalid("項目数が表現範囲を超えています".into()))?;
        }
    }
    if !saw_root_shard {
        return Err(TransferError::Invalid(
            "root folderのshardがありません".into(),
        ));
    }
    if shard_count != manifest.shard_count || entry_count != manifest.entry_count {
        return Err(TransferError::Invalid(format!(
            "manifest件数とshard内容が一致しません（shard {shard_count}/{}, 項目 {entry_count}/{}）",
            manifest.shard_count, manifest.entry_count
        )));
    }
    Ok(())
}

/// 件数に比例するHashSetをRAMへ保持せず、OSの一時領域に置いたSQLite indexで
/// 完全な重複検査を行う。import pathとexport済みdirectoryの双方で使い、
/// cacheを4MiBへ制限して巨大な単一フォルダでも検証メモリを抑える。
struct DiskDuplicateGuard {
    conn: Connection,
    // Connectionを先にdropしてからWindows上の一時DBを削除するため、この順序を保つ。
    _temp_dir: tempfile::TempDir,
}

impl DiskDuplicateGuard {
    fn new() -> Result<Self, TransferError> {
        let temp_dir = tempfile::Builder::new()
            .prefix("miv-metadata-duplicates-")
            .tempdir()
            .map_err(|error| TransferError::Io(format!("重複検査用一時領域: {error}")))?;
        let path = temp_dir.path().join("seen.db");
        let conn = Connection::open(&path).map_err(db_error)?;
        conn.execute_batch(
            "PRAGMA journal_mode=OFF;
             PRAGMA synchronous=OFF;
             PRAGMA temp_store=FILE;
             PRAGMA cache_size=-4096;
             CREATE TABLE seen_paths (
                 path TEXT PRIMARY KEY
             ) WITHOUT ROWID;
             BEGIN;",
        )
        .map_err(db_error)?;
        Ok(Self {
            conn,
            _temp_dir: temp_dir,
        })
    }

    fn insert(&mut self, path: &str) -> Result<bool, TransferError> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO seen_paths(path) VALUES (?1)",
                params![path],
            )
            .map(|changed| changed == 1)
            .map_err(db_error)
    }
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    output: &mut Vec<u8>,
    max_bytes: u64,
    cancel: &AtomicBool,
    path: &Path,
) -> Result<bool, TransferError> {
    output.clear();
    loop {
        check_cancel(cancel)?;
        let available = reader
            .fill_buf()
            .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?;
        if available.is_empty() {
            return Ok(!output.is_empty());
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.map_or(available.len(), |position| position + 1);
        let new_len = (output.len() as u64)
            .checked_add(take as u64)
            .ok_or_else(|| TransferError::Invalid("recordサイズが表現範囲を超えています".into()))?;
        if new_len > max_bytes {
            return Err(TransferError::Invalid(format!(
                "単一recordが上限 {} MiBを超えています: {}",
                max_bytes / 1024 / 1024,
                path.display()
            )));
        }
        output.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            while output
                .last()
                .is_some_and(|byte| matches!(byte, b'\n' | b'\r'))
            {
                output.pop();
            }
            if output.is_empty() {
                return Err(TransferError::Invalid(format!(
                    "空のJSON recordがあります: {}",
                    path.display()
                )));
            }
            return Ok(true);
        }
    }
}

fn parse_json_record<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    path: &Path,
    line: usize,
) -> Result<T, TransferError> {
    serde_json::from_slice(bytes).map_err(|error| {
        TransferError::Invalid(format!("{}:{line}: JSON: {error}", path.display()))
    })
}

fn validate_bundle_manifest(manifest: &BundleManifest) -> Result<(), TransferError> {
    if manifest.format != FORMAT_NAME {
        return Err(TransferError::Invalid(
            "形式識別子が一致しません".to_string(),
        ));
    }
    if ![
        RELEASED_FORMAT_VERSION,
        PREVIOUS_FORMAT_VERSION,
        LEGACY_FORMAT_VERSION,
        SPREAD_SHIFT_FORMAT_VERSION,
        COMPOSITION_FORMAT_VERSION,
        AI_CAPTION_FORMAT_VERSION,
        COVER_CROP_FORMAT_VERSION,
        TRANSCRIPT_FORMAT_VERSION,
        FORMAT_VERSION,
    ]
    .contains(&manifest.version)
    {
        return Err(TransferError::Invalid(format!(
            "未対応のバージョンです: {}（v{} / v{} / v{} / v{} / v{} / v{} / v{} / v{} / v{}を受け入れます）",
            manifest.version,
            RELEASED_FORMAT_VERSION,
            PREVIOUS_FORMAT_VERSION,
            LEGACY_FORMAT_VERSION,
            SPREAD_SHIFT_FORMAT_VERSION,
            COMPOSITION_FORMAT_VERSION,
            AI_CAPTION_FORMAT_VERSION,
            COVER_CROP_FORMAT_VERSION,
            TRANSCRIPT_FORMAT_VERSION,
            FORMAT_VERSION
        )));
    }
    validate_generation(&manifest.generation)?;
    if manifest.shard_count == 0 || manifest.entry_count == 0 {
        return Err(TransferError::Invalid(
            "shard数または項目数が0です".to_string(),
        ));
    }
    if !manifest.recursive && manifest.shard_count != 1 {
        return Err(TransferError::Invalid(
            "非再帰manifestにはroot shard以外を含められません".to_string(),
        ));
    }
    usize_from_count(manifest.entry_count, "項目数")?;
    Ok(())
}

fn validate_shard_header(
    header: &ShardHeader,
    manifest: &BundleManifest,
    filename: &str,
) -> Result<(), TransferError> {
    if header.format != SHARD_FORMAT_NAME
        || header.version != manifest.version
        || header.generation != manifest.generation
    {
        return Err(TransferError::Invalid(format!(
            "shard headerがmanifestと一致しません: {filename}"
        )));
    }
    validate_relative_path(&header.folder)?;
    if filename != shard_filename(&header.folder) {
        return Err(TransferError::Invalid(format!(
            "folderとshard名が一致しません: {filename}"
        )));
    }
    Ok(())
}

fn validate_shard_entry_path(folder: &str, entry_path: &str) -> Result<(), TransferError> {
    let valid = if folder == "." {
        entry_path == "." || !entry_path.contains('/')
    } else {
        entry_path.rsplit_once('/').is_some_and(|(parent, child)| {
            !child.is_empty() && parent.to_lowercase() == folder.to_lowercase()
        })
    };
    if valid {
        Ok(())
    } else {
        Err(TransferError::Invalid(format!(
            "項目がfolder shardの直下ではありません: {folder} -> {entry_path}"
        )))
    }
}

fn usize_from_count(value: u64, label: &str) -> Result<usize, TransferError> {
    usize::try_from(value)
        .map_err(|_| TransferError::Invalid(format!("{label}がこの環境の表現範囲を超えています")))
}

#[cfg(test)]
fn validate_manifest(manifest: &Manifest) -> Result<(), TransferError> {
    if manifest.format != FORMAT_NAME {
        return Err(TransferError::Invalid(
            "形式識別子が一致しません".to_string(),
        ));
    }
    if ![
        RELEASED_FORMAT_VERSION,
        PREVIOUS_FORMAT_VERSION,
        LEGACY_FORMAT_VERSION,
        SPREAD_SHIFT_FORMAT_VERSION,
        COMPOSITION_FORMAT_VERSION,
        AI_CAPTION_FORMAT_VERSION,
        COVER_CROP_FORMAT_VERSION,
        TRANSCRIPT_FORMAT_VERSION,
        FORMAT_VERSION,
    ]
    .contains(&manifest.version)
    {
        return Err(TransferError::Invalid(format!(
            "未対応のバージョンです: {}（v{} / v{} / v{} / v{} / v{} / v{} / v{} / v{} / v{}を受け入れます）",
            manifest.version,
            RELEASED_FORMAT_VERSION,
            PREVIOUS_FORMAT_VERSION,
            LEGACY_FORMAT_VERSION,
            SPREAD_SHIFT_FORMAT_VERSION,
            COMPOSITION_FORMAT_VERSION,
            AI_CAPTION_FORMAT_VERSION,
            COVER_CROP_FORMAT_VERSION,
            TRANSCRIPT_FORMAT_VERSION,
            FORMAT_VERSION
        )));
    }
    let mut paths = HashSet::new();
    for entry in &manifest.entries {
        let normalized = entry.path.to_lowercase();
        if !paths.insert(normalized) {
            return Err(TransferError::Invalid(format!(
                "パスが重複しています: {}",
                entry.path
            )));
        }
        validate_portable_entry(entry)?;
    }
    Ok(())
}

fn validate_portable_entry(entry: &PortableEntry) -> Result<(), TransferError> {
    validate_relative_path(&entry.path)?;
    let kind_pair_is_valid = matches!(
        (entry.kind, entry.media_kind),
        (PortableEntryKind::Directory, PortableMediaKind::Directory)
            | (
                PortableEntryKind::File,
                PortableMediaKind::Image
                    | PortableMediaKind::Video
                    | PortableMediaKind::Audio
                    | PortableMediaKind::Zip
                    | PortableMediaKind::Pdf
                    | PortableMediaKind::ConvertibleArchive
                    | PortableMediaKind::OtherFile
            )
    );
    if !kind_pair_is_valid
        || (entry.virtual_key_base == PortableVirtualKeyBase::ConvertedCache
            && !matches!(
                entry.media_kind,
                PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
            ))
        || (entry.container_key_base == PortableVirtualKeyBase::ConvertedCache
            && !matches!(
                entry.media_kind,
                PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
            ))
    {
        return Err(TransferError::Invalid(format!(
            "ファイル種別が不正です: {}",
            entry.path
        )));
    }
    if entry.kind == PortableEntryKind::File && entry.fingerprint.is_none() {
        return Err(TransferError::Invalid(format!(
            "ファイルの照合情報がありません: {}",
            entry.path
        )));
    }
    if !entry.timed_bookmarks.is_empty()
        && !matches!(
            entry.media_kind,
            PortableMediaKind::Video | PortableMediaKind::Audio
        )
    {
        return Err(TransferError::Invalid(format!(
            "時刻ブックマークを保存できないファイル種別です: {}",
            entry.path
        )));
    }
    if entry.video_pin.is_some() && entry.media_kind != PortableMediaKind::Video {
        return Err(TransferError::Invalid(format!(
            "動画ピンを保存できないファイル種別です: {}",
            entry.path
        )));
    }
    if !entry.page_state.is_empty() && entry.media_kind != PortableMediaKind::Image {
        return Err(TransferError::Invalid(format!(
            "ページ編集情報を保存できないファイル種別です: {}",
            entry.path
        )));
    }
    let is_container = matches!(
        entry.media_kind,
        PortableMediaKind::Directory
            | PortableMediaKind::Zip
            | PortableMediaKind::Pdf
            | PortableMediaKind::ConvertibleArchive
    );
    if (!entry.container_state.is_empty()
        || !entry.book_bookmarks.is_empty()
        || entry.spread_shift_family.is_some()
        || entry.composition_family.is_some())
        && !is_container
    {
        return Err(TransferError::Invalid(format!(
            "本・コンテナ情報を保存できないファイル種別です: {}",
            entry.path
        )));
    }
    if let Some(family) = &entry.spread_shift_family {
        validate_spread_shift_family(family, entry.media_kind)?;
    }
    if let Some(family) = &entry.composition_family {
        validate_composition_family(family, entry.media_kind)?;
    }
    if !entry.virtual_items.is_empty()
        && !matches!(
            entry.media_kind,
            PortableMediaKind::Zip | PortableMediaKind::Pdf | PortableMediaKind::ConvertibleArchive
        )
    {
        return Err(TransferError::Invalid(format!(
            "仮想ページを保存できないファイル種別です: {}",
            entry.path
        )));
    }
    if !entry.nested_containers.is_empty()
        && !matches!(
            entry.media_kind,
            PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
        )
    {
        return Err(TransferError::Invalid(format!(
            "入れ子コンテナを保存できないファイル種別です: {}",
            entry.path
        )));
    }
    validate_rating(entry.rating.as_ref())?;
    if let Some(kind) = entry
        .rating
        .as_ref()
        .and_then(|rating| rating.kind.as_deref())
    {
        let compatible = matches!(
            (entry.media_kind, kind),
            (PortableMediaKind::Directory, "folder")
                | (PortableMediaKind::Image, "image")
                | (PortableMediaKind::Video, "video")
                | (PortableMediaKind::Audio, "audio")
                | (PortableMediaKind::Zip, "zip_file")
                | (PortableMediaKind::Pdf, "pdf_file")
                | (PortableMediaKind::ConvertibleArchive, "convertible_archive")
        );
        if !compatible {
            return Err(TransferError::Invalid(format!(
                "評価種別とファイル種別が一致しません: {}",
                entry.path
            )));
        }
    }
    if !entry.tags_decided && !entry.tags.is_empty() {
        return Err(TransferError::Invalid(format!(
            "タグ未決定の項目にタグがあります: {}",
            entry.path
        )));
    }
    validate_tags(&entry.tags)?;
    if let Some(transcript) = &entry.transcript {
        validate_portable_transcript(transcript)?;
    }
    if let Some(Some(auto_tags)) = &entry.auto_tags {
        auto_tag_transfer::validate(auto_tags)?;
    }
    if let Some(caption) = &entry.ai_caption {
        validate_ai_caption(caption)?;
    }
    if entry.timed_bookmarks.len() > MAX_BOOKMARKS_PER_ENTRY
        || entry.book_bookmarks.len() > MAX_BOOKMARKS_PER_ENTRY
        || entry.virtual_items.len() > MAX_BOOKMARKS_PER_ENTRY
        || entry.nested_containers.len() > MAX_BOOKMARKS_PER_ENTRY
    {
        return Err(TransferError::Invalid(format!(
            "1項目あたりのメタ情報が多すぎます: {}",
            entry.path
        )));
    }
    for bookmark in &entry.timed_bookmarks {
        if !bookmark.pts_secs.is_finite() || bookmark.pts_secs < 0.0 {
            return Err(TransferError::Invalid(format!(
                "ブックマーク位置が不正です: {}",
                entry.path
            )));
        }
        validate_title(bookmark.title.as_deref())?;
        validate_timed_bookmark_thumb(bookmark, &entry.path)?;
    }
    for bookmark in &entry.book_bookmarks {
        validate_book_bookmark(bookmark, entry.media_kind, &entry.path)?;
        validate_title(bookmark.title.as_deref())?;
    }
    validate_page_state(&entry.page_state, &entry.path)?;
    validate_container_state(&entry.container_state, &entry.path)?;
    validate_video_pin(entry.video_pin.as_ref(), &entry.path)?;
    let mut member_keys = HashSet::new();
    for item in &entry.virtual_items {
        let canonical_member = canonical_member_key(&item.member_key);
        if validate_member_key(&item.member_key).is_err()
            || !member_keys.insert(canonical_member.clone())
        {
            return Err(TransferError::Invalid(format!(
                "仮想項目キーが不正または重複しています: {}",
                entry.path
            )));
        }
        validate_rating(item.rating.as_ref())?;
        if entry.media_kind == PortableMediaKind::Pdf {
            let page_num = portable_pdf_page_num(&canonical_member).ok_or_else(|| {
                TransferError::Invalid(format!(
                    "PDF仮想ページキーが不正です: {} / {}",
                    entry.path, item.member_key
                ))
            })?;
            if let Some(rating) = &item.rating
                && (rating.kind.as_deref() != Some("pdf_page") || rating.page_num != Some(page_num))
            {
                return Err(TransferError::Invalid(format!(
                    "PDF仮想ページの評価情報がキーと一致しません: {} / {}",
                    entry.path, item.member_key
                )));
            }
        }
        if let Some(kind) = item
            .rating
            .as_ref()
            .and_then(|rating| rating.kind.as_deref())
        {
            let compatible = matches!(
                (entry.media_kind, kind),
                (
                    PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive,
                    "zip_image" | "zip_dir",
                ) | (PortableMediaKind::Pdf, "pdf_page")
            );
            if !compatible {
                return Err(TransferError::Invalid(format!(
                    "仮想項目の評価種別が不正です: {}",
                    entry.path
                )));
            }
        }
        if !item.tags_decided && !item.tags.is_empty() {
            return Err(TransferError::Invalid(format!(
                "タグ未決定の仮想項目にタグがあります: {} / {}",
                entry.path, item.member_key
            )));
        }
        validate_tags(&item.tags)?;
        validate_page_state(&item.page_state, &entry.path)?;
    }
    let mut container_keys = HashSet::new();
    for container in &entry.nested_containers {
        if entry.kind != PortableEntryKind::File
            || validate_member_key(&container.member_key).is_err()
            || !container_keys.insert(canonical_member_key(&container.member_key))
        {
            return Err(TransferError::Invalid(format!(
                "仮想コンテナキーが不正または重複しています: {}",
                entry.path
            )));
        }
        validate_container_state(&container.state, &entry.path)?;
    }
    Ok(())
}

fn validate_member_key(value: &str) -> Result<(), TransferError> {
    validate_bookmark_page_path(value, "仮想項目")
}

fn portable_pdf_page_num(member_key: &str) -> Option<u32> {
    let value = member_key.strip_prefix("page_")?;
    let page_num = value.parse::<u32>().ok()?;
    (format!("page_{page_num}") == member_key).then_some(page_num)
}

fn validate_page_state(state: &PortablePageState, entry_path: &str) -> Result<(), TransferError> {
    if state
        .rotation_degrees
        .is_some_and(|degrees| !matches!(degrees, 90 | 180 | 270))
    {
        return Err(TransferError::Invalid(format!(
            "回転角が不正です: {entry_path}"
        )));
    }
    if let Some(mask) = &state.mask {
        validate_mask(mask, entry_path)?;
    }
    if let Some(mask) = &state.conceal {
        validate_mask(mask, entry_path)?;
    }
    if state
        .local_adjust_layers
        .as_ref()
        .is_some_and(|layers| layers.len() > MAX_BOOKMARKS_PER_ENTRY)
        || state
            .comic
            .as_ref()
            .is_some_and(|objects| objects.len() > MAX_BOOKMARKS_PER_ENTRY)
    {
        return Err(TransferError::Invalid(format!(
            "ページ編集情報が多すぎます: {entry_path}"
        )));
    }
    if let Some(crop) = state.export_crop {
        let rect = crop.rect;
        let values = [rect.min_x, rect.min_y, rect.max_x, rect.max_y];
        if values.iter().any(|value| !value.is_finite())
            || rect.min_x < 0.0
            || rect.min_y < 0.0
            || rect.min_x >= rect.max_x
            || rect.min_y >= rect.max_y
        {
            return Err(TransferError::Invalid(format!(
                "書き出しクロップが不正です: {entry_path}"
            )));
        }
        if crop.source_size.is_some() && crop.valid_source_size().is_none() {
            return Err(TransferError::Invalid(format!(
                "書き出しクロップの基準寸法が不正です: {entry_path}"
            )));
        }
    }
    if let Some(page_trim) = state.view_trim {
        validate_trim_margins(page_trim.margins, entry_path)?;
    }
    Ok(())
}

fn validate_mask(
    mask: &crate::sidecar::SidecarMask,
    entry_path: &str,
) -> Result<(), TransferError> {
    let pixels = u64::from(mask.w).saturating_mul(u64::from(mask.h));
    if mask.w == 0
        || mask.h == 0
        || pixels > MAX_MASK_PIXELS
        || mask.vectors.len() > MAX_BOOKMARKS_PER_ENTRY
    {
        return Err(TransferError::Invalid(format!(
            "マスク寸法または要素数が不正です: {entry_path}"
        )));
    }
    let decoded = mask.decode().ok_or_else(|| {
        TransferError::Invalid(format!("マスクの base64 が不正です: {entry_path}"))
    })?;
    if decoded.len() > MAX_MASK_BYTES {
        return Err(TransferError::Invalid(format!(
            "マスクデータが大きすぎます: {entry_path}"
        )));
    }
    let expected_bytes = usize::try_from((pixels + 7) / 8)
        .map_err(|_| TransferError::Invalid(format!("マスク寸法が不正です: {entry_path}")))?;
    let mut unpacked = Vec::with_capacity(expected_bytes.min(1024 * 1024));
    let mut decoder = flate2::read::DeflateDecoder::new(decoded.as_slice())
        .take(u64::try_from(expected_bytes).unwrap_or(u64::MAX) + 1);
    decoder
        .read_to_end(&mut unpacked)
        .map_err(|_| TransferError::Invalid(format!("マスク圧縮データが不正です: {entry_path}")))?;
    if unpacked.len() != expected_bytes {
        return Err(TransferError::Invalid(format!(
            "マスク圧縮データの長さが不正です: {entry_path}"
        )));
    }
    Ok(())
}

fn validate_trim_margins(
    margins: crate::view_trim::ViewTrimMargins,
    entry_path: &str,
) -> Result<(), TransferError> {
    let values = [margins.left, margins.top, margins.right, margins.bottom];
    if values.iter().any(|value| {
        !value.is_finite() || *value < 0.0 || *value > crate::view_trim::MAX_VIEW_TRIM_MARGIN
    }) {
        return Err(TransferError::Invalid(format!(
            "表示トリム値が不正です: {entry_path}"
        )));
    }
    Ok(())
}

fn validate_container_state(
    state: &PortableContainerState,
    entry_path: &str,
) -> Result<(), TransferError> {
    if let Some(spread) = state.spread {
        if !crate::spread_db::valid_stored_mode(spread.mode)
            || !(0..=2).contains(&spread.flow)
            || !(0..=1).contains(&spread.direction)
        {
            return Err(TransferError::Invalid(format!(
                "見開き設定が不正です: {entry_path}"
            )));
        }
    }
    if let Some(trim) = state.view_trim {
        validate_trim_margins(trim.book_settings.single, entry_path)?;
        validate_trim_margins(trim.book_settings.spread_left, entry_path)?;
        validate_trim_margins(trim.book_settings.spread_right, entry_path)?;
        let linked = trim.book_settings.spread_linked;
        for value in [linked.top, linked.bottom, linked.inner, linked.outer] {
            if !value.is_finite() || value < 0.0 || value > crate::view_trim::MAX_VIEW_TRIM_MARGIN {
                return Err(TransferError::Invalid(format!(
                    "表示トリム値が不正です: {entry_path}"
                )));
            }
        }
    }
    if let Some(pin) = &state.folder_thumb_pin {
        for value in [
            Some(pin.source_kind.as_str()),
            Some(pin.source_rel.as_str()),
            pin.source_entry.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if value.contains('\0') || value.chars().count() > MAX_MEMBER_KEY_CHARS {
                return Err(TransferError::Invalid(format!(
                    "代表サムネ設定が不正です: {entry_path}"
                )));
            }
        }
        if !pin.source_rel.is_empty() {
            crate::folder_thumb_pins::validate_rel(&pin.source_rel).map_err(|error| {
                TransferError::Invalid(format!("代表サムネ設定が不正です: {entry_path}: {error}"))
            })?;
        }
        if let Some(entry) = pin.source_entry.as_deref() {
            let entry = entry.trim_end_matches('/');
            if entry.is_empty() || validate_member_key(entry).is_err() {
                return Err(TransferError::Invalid(format!(
                    "代表サムネ設定が不正です: {entry_path}"
                )));
            }
        }
        if !folder_pin_source_kind_is_known(&pin.source_kind) {
            crate::logger::log(format!(
                "metadata import preflight: unsupported folder thumbnail source_kind={} at {} will be skipped",
                pin.source_kind, entry_path
            ));
            return Ok(());
        }
        let source = portable_folder_pin_source(pin).ok_or_else(|| {
            TransferError::Invalid(format!("代表サムネ設定が不正です: {entry_path}"))
        })?;
        crate::folder_thumb_pins::validate_source(&source).map_err(|error| {
            TransferError::Invalid(format!("代表サムネ設定が不正です: {entry_path}: {error}"))
        })?;
    }
    Ok(())
}

fn validate_timed_bookmark_thumb(
    bookmark: &PortableTimedBookmark,
    entry_path: &str,
) -> Result<(), TransferError> {
    let Some(encoded) = &bookmark.thumb_webp_base64 else {
        return Ok(());
    };
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.as_bytes())
        .map_err(|_| {
            TransferError::Invalid(format!(
                "時刻ブックマークの動画サムネの base64 が不正です: {entry_path}"
            ))
        })?;
    if decoded.len() > MAX_VIDEO_THUMB_BYTES {
        return Err(TransferError::Invalid(format!(
            "時刻ブックマークの動画サムネが大きすぎます: {entry_path}"
        )));
    }
    Ok(())
}

fn validate_video_pin(
    pin: Option<&PortableVideoPin>,
    entry_path: &str,
) -> Result<(), TransferError> {
    let Some(pin) = pin else {
        return Ok(());
    };
    if !pin.pin_pts_secs.is_finite()
        || pin.pin_pts_secs < 0.0
        || pin
            .thumb_pts_secs
            .is_some_and(|value| !value.is_finite() || value < 0.0)
    {
        return Err(TransferError::Invalid(format!(
            "動画ピン位置が不正です: {entry_path}"
        )));
    }
    if let Some(encoded) = &pin.thumb_webp_base64 {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| {
                TransferError::Invalid(format!("動画サムネの base64 が不正です: {entry_path}"))
            })?;
        if decoded.len() > MAX_VIDEO_THUMB_BYTES {
            return Err(TransferError::Invalid(format!(
                "動画サムネが大きすぎます: {entry_path}"
            )));
        }
    }
    Ok(())
}

fn portable_folder_pin_source(
    pin: &PortableFolderThumbPin,
) -> Option<crate::folder_thumb_pins::FolderPinSource> {
    use crate::folder_thumb_pins::{FileKind, FolderPinSource};
    match pin.source_kind.as_str() {
        "image" | "video" | "folder" | "zipfile" | "pdffile" | "archive"
            if pin.source_entry.is_none() && pin.source_page.is_none() =>
        {
            Some(FolderPinSource::File {
                rel: pin.source_rel.clone(),
                kind: FileKind::from_db_str(&pin.source_kind)?,
            })
        }
        "zipentry" if pin.source_page.is_none() => Some(FolderPinSource::ZipEntry {
            zip_rel: pin.source_rel.clone(),
            entry: pin.source_entry.clone()?,
        }),
        "zipdir" if pin.source_page.is_none() => Some(FolderPinSource::ZipDir {
            zip_rel: pin.source_rel.clone(),
            dir_prefix: pin.source_entry.clone()?,
        }),
        "pdfpage" if pin.source_entry.is_none() => Some(FolderPinSource::PdfPage {
            pdf_rel: pin.source_rel.clone(),
            page: pin.source_page?,
        }),
        _ => None,
    }
}

fn folder_pin_source_kind_is_known(source_kind: &str) -> bool {
    matches!(
        source_kind,
        "image"
            | "video"
            | "folder"
            | "zipfile"
            | "pdffile"
            | "archive"
            | "zipentry"
            | "zipdir"
            | "pdfpage"
    )
}

fn validate_rating(rating: Option<&PortableRating>) -> Result<(), TransferError> {
    let Some(rating) = rating else {
        return Ok(());
    };
    if !(1..=5).contains(&rating.stars) {
        return Err(TransferError::Invalid(
            "評価値は1〜5である必要があります".to_string(),
        ));
    }
    if let Some(kind) = &rating.kind {
        if rating_kind_value(kind).is_none() {
            return Err(TransferError::Invalid(format!(
                "評価項目の種類が不正です: {kind}"
            )));
        }
    }
    for value in [
        rating.entry_name.as_deref(),
        rating.dir_prefix.as_deref(),
        rating.archive_format.as_deref(),
        rating.zipdir_representative.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if value.chars().count() > MAX_MEMBER_KEY_CHARS || value.contains('\0') {
            return Err(TransferError::Invalid(
                "評価復元情報が長すぎます".to_string(),
            ));
        }
    }
    Ok(())
}

fn validate_tags(tags: &[PortableTag]) -> Result<(), TransferError> {
    if tags.len() > MAX_BOOKMARKS_PER_ENTRY {
        return Err(TransferError::Invalid("タグ数が多すぎます".to_string()));
    }
    let mut keys = HashSet::with_capacity(tags.len());
    for tag in tags {
        if !crate::tags_db::is_valid_tag_display_name(&tag.name)
            || !keys.insert(crate::tags_db::normalize_tag_key(&tag.name))
        {
            return Err(TransferError::Invalid(
                "不正または重複したタグ名があります".to_string(),
            ));
        }
    }
    Ok(())
}

fn validate_title(title: Option<&str>) -> Result<(), TransferError> {
    if title.is_some_and(|value| value.chars().count() > MAX_TITLE_CHARS || value.contains('\0')) {
        Err(TransferError::Invalid(
            "ブックマーク名が長すぎます".to_string(),
        ))
    } else {
        Ok(())
    }
}

fn validate_book_bookmark(
    bookmark: &PortableBookBookmark,
    media_kind: PortableMediaKind,
    entry_path: &str,
) -> Result<(), TransferError> {
    let valid_pair = matches!(
        (
            bookmark.container_kind.as_str(),
            bookmark.page_kind.as_str(),
            media_kind,
        ),
        (
            "compiled_book" | "image_folder",
            "relative_path",
            PortableMediaKind::Directory,
        ) | ("zip", "archive_entry", PortableMediaKind::Zip)
            | (
                "other_archive",
                "archive_entry",
                PortableMediaKind::ConvertibleArchive,
            )
            | ("pdf", "pdf_page", PortableMediaKind::Pdf)
    );
    if !valid_pair {
        return Err(TransferError::Invalid(format!(
            "本ブックマークのコンテナとページ種別の組み合わせが不正です: {entry_path}"
        )));
    }

    match bookmark.page_kind.as_str() {
        "relative_path" | "archive_entry" => {
            validate_bookmark_page_path(&bookmark.page_value, entry_path)
        }
        "pdf_page" => {
            let valid = !bookmark.page_value.is_empty()
                && bookmark.page_value.chars().count() <= MAX_MEMBER_KEY_CHARS
                && !bookmark.page_value.contains('\0')
                && bookmark
                    .page_value
                    .parse::<u32>()
                    .is_ok_and(|page| page.to_string() == bookmark.page_value);
            if valid {
                Ok(())
            } else {
                Err(TransferError::Invalid(format!(
                    "本ブックマークのページ指定が不正です: {entry_path}"
                )))
            }
        }
        _ => Err(TransferError::Invalid(format!(
            "本ブックマークのページ種別が不正です: {entry_path}"
        ))),
    }
}

/// 本ブックマークのページ指定は OS パスや archive member として後段へ渡る。
/// `\\` も区切りとして扱い、絶対パス、drive-relative path、`.` / `..` を拒否する。
fn validate_bookmark_page_path(value: &str, entry_path: &str) -> Result<(), TransferError> {
    let normalized = value.replace('\\', "/");
    let has_drive_prefix = normalized.as_bytes().get(1) == Some(&b':')
        && normalized
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic);
    let invalid = normalized.is_empty()
        || normalized.chars().count() > MAX_MEMBER_KEY_CHARS
        || normalized.contains('\0')
        || normalized.starts_with('/')
        || has_drive_prefix
        || normalized
            .split('/')
            .any(|component| component.is_empty() || component == "." || component == "..");
    if invalid {
        Err(TransferError::Invalid(format!(
            "本ブックマークのページ指定が不正です: {entry_path}"
        )))
    } else {
        Ok(())
    }
}

fn validate_relative_path(value: &str) -> Result<(), TransferError> {
    if value.is_empty()
        || value.chars().count() > MAX_PATH_CHARS
        || value.contains('\0')
        || value.contains('\\')
    {
        return Err(TransferError::Invalid(format!(
            "不正な相対パスです: {value}"
        )));
    }
    if value == "." {
        return Ok(());
    }
    let path = Path::new(value);
    if path
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
        || value
            .split('/')
            .any(|component| component.is_empty() || component == "." || component == "..")
    {
        return Err(TransferError::Invalid(format!(
            "不正な相対パスです: {value}"
        )));
    }
    Ok(())
}

fn resolve_entry_path(
    root: &Path,
    canonical_root: &Path,
    relative: &str,
) -> Result<PathBuf, TransferError> {
    validate_relative_path(relative)?;
    let path = if relative == "." {
        root.to_path_buf()
    } else {
        root.join(relative)
    };
    if let Ok(canonical_target) = fs::canonicalize(&path) {
        let root_key = crate::path_key::normalize_keep_drive(canonical_root);
        let target_key = crate::path_key::normalize_keep_drive(&canonical_target);
        let descendant_prefix = if root_key.ends_with('/') {
            root_key.clone()
        } else {
            format!("{root_key}/")
        };
        if target_key != root_key && !target_key.starts_with(&descendant_prefix) {
            return Err(TransferError::Invalid(format!(
                "フォルダ外を指すパスです: {relative}"
            )));
        }
    }
    Ok(path)
}

fn validate_bookmark_page_targets(
    container_path: &Path,
    entry: &PortableEntry,
) -> Result<(), TransferError> {
    if let Some(family) = &entry.composition_family {
        for scope in &family.scopes {
            for page in scope.composition.pages() {
                if let crate::book_composition::CompositionPageRef::RelativePath { path: relative } =
                    page
                    && matches!(
                        crate::book_bookmarks::resolve_relative_page_path(container_path, relative),
                        crate::book_bookmarks::RelativePagePathResolution::Unsafe
                    )
                {
                    return Err(TransferError::Invalid(format!(
                        "本の構成のページがコンテナ外を指しています: {} / {relative}",
                        entry.path
                    )));
                }
            }
        }
    }
    if let Some(family) = &entry.spread_shift_family {
        for scope in &family.scopes {
            if let crate::spread_shift::SpreadShiftPageRef::RelativePath(relative) =
                &scope.anchor_ref
                && matches!(
                    crate::book_bookmarks::resolve_relative_page_path(container_path, relative),
                    crate::book_bookmarks::RelativePagePathResolution::Unsafe
                )
            {
                return Err(TransferError::Invalid(format!(
                    "見開き調整の基点がコンテナ外を指しています: {} / {relative}",
                    entry.path
                )));
            }
        }
    }
    for bookmark in &entry.book_bookmarks {
        if bookmark.page_kind != "relative_path" {
            continue;
        }
        if matches!(
            crate::book_bookmarks::resolve_relative_page_path(container_path, &bookmark.page_value),
            crate::book_bookmarks::RelativePagePathResolution::Unsafe
        ) {
            return Err(TransferError::Invalid(format!(
                "本ブックマークがコンテナ外を指しています: {} / {}",
                entry.path, bookmark.page_value
            )));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TargetState {
    Ready,
    Missing,
    KindMismatch,
    Changed,
}

fn image_other_file_pair(left: PortableMediaKind, right: PortableMediaKind) -> bool {
    matches!(
        (left, right),
        (PortableMediaKind::Image, PortableMediaKind::OtherFile)
            | (PortableMediaKind::OtherFile, PortableMediaKind::Image)
    )
}

fn verify_target(
    path: &Path,
    entry: &PortableEntry,
    cancel: &AtomicBool,
) -> Result<TargetState, TransferError> {
    check_cancel(cancel)?;
    let Ok(metadata) = fs::metadata(path) else {
        return Ok(TargetState::Missing);
    };
    let local_media_kind = portable_media_kind(path, entry.kind);
    if local_media_kind != entry.media_kind
        && !image_other_file_pair(local_media_kind, entry.media_kind)
    {
        return Ok(TargetState::KindMismatch);
    }
    Ok(match entry.kind {
        PortableEntryKind::Directory if metadata.is_dir() => TargetState::Ready,
        PortableEntryKind::File if metadata.is_file() => {
            let Some(fingerprint) = entry.fingerprint.as_ref() else {
                return Ok(TargetState::Changed);
            };
            if fingerprint.size != metadata.len() {
                return Ok(TargetState::Changed);
            }
            TargetState::Ready
        }
        _ => TargetState::Changed,
    })
}

fn ensure_database_schemas(data_dir: &Path) -> Result<(), TransferError> {
    fs::create_dir_all(data_dir).map_err(|error| TransferError::Io(error.to_string()))?;
    drop(
        crate::rating_db::RatingDb::open_at(data_dir.join("rating.db"))
            .map_err(|error| schema_open_error("rating.db", error))?,
    );
    drop(
        crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db"))
            .map_err(|error| schema_open_error("tags.db", error))?,
    );
    drop(
        crate::video_bookmarks::VideoBookmarkDb::open_at(&data_dir.join("video_bookmarks.db"))
            .map_err(|error| schema_open_error("video_bookmarks.db", error))?,
    );
    crate::book_bookmarks::ensure_schema_at(&data_dir.join("book_bookmarks.db"))
        .map_err(|error| schema_open_error("book_bookmarks.db", error))?;
    drop(
        crate::adjustment_db::AdjustmentDb::open_at(&data_dir.join("adjustment.db"))
            .map_err(|error| schema_open_error("adjustment.db", error))?,
    );
    drop(
        crate::mask_db::MaskDb::open_at(&data_dir.join("mask.db"))
            .map_err(|error| schema_open_error("mask.db", error))?,
    );
    drop(
        crate::conceal_db::ConcealDb::open_at(&data_dir.join("conceal.db"))
            .map_err(|error| schema_open_error("conceal.db", error))?,
    );
    drop(
        crate::local_adjust_db::LocalAdjustDb::open_at(&data_dir.join("local_adjust.db"))
            .map_err(|error| schema_open_error("local_adjust.db", error))?,
    );
    drop(
        crate::export_crop::CropDb::open_at(&data_dir.join("export_crop.db"))
            .map_err(|error| schema_open_error("export_crop.db", error))?,
    );
    drop(
        crate::comic_db::ComicDb::open_at(&data_dir.join("comic.db"))
            .map_err(|error| schema_open_error("comic.db", error))?,
    );
    drop(
        crate::view_trim_db::ViewTrimDb::open_at(&data_dir.join("view_trim.db"))
            .map_err(|error| schema_open_error("view_trim.db", error))?,
    );
    drop(
        crate::rotation_db::RotationDb::open_at(&data_dir.join("rotation.db"))
            .map_err(|error| schema_open_error("rotation.db", error))?,
    );
    drop(
        crate::spread_db::SpreadDb::open_at(&data_dir.join("spread.db"))
            .map_err(|error| schema_open_error("spread.db", error))?,
    );
    crate::spread_shift::initialize_database_at(&data_dir.join("spread_shift.db"))
        .map_err(TransferError::Database)?;
    drop(
        crate::ai_caption_db::CaptionDb::open_at(&data_dir.join("ai_caption.db"))
            .map_err(|error| schema_open_error("ai_caption.db", error))?,
    );
    drop(
        crate::transcript_db::TranscriptDb::open_at(data_dir.join("transcript.db"))
            .map_err(|error| schema_open_error("transcript.db", error))?,
    );
    crate::book_composition::store::initialize_database_at(&data_dir.join("book_composition.db"))
        .map_err(TransferError::Database)?;
    drop(
        crate::folder_thumb_pins::FolderThumbPinDb::open_at(&data_dir.join("folder_thumb_pins.db"))
            .map_err(|error| schema_open_error("folder_thumb_pins.db", error))?,
    );
    drop(
        crate::video_pins::VideoPinDb::open_at(&data_dir.join("video_pins.db"))
            .map_err(|error| schema_open_error("video_pins.db", error))?,
    );
    Ok(())
}

fn schema_open_error(filename: &str, error: rusqlite::Error) -> TransferError {
    TransferError::Database(format!(
        "{filename}を開いてスキーマを確認できませんでした: {error}"
    ))
}

fn attach_error(filename: &str, error: rusqlite::Error) -> TransferError {
    TransferError::Database(format!("{filename}をATTACHできませんでした: {error}"))
}

#[derive(Debug, PartialEq, Eq)]
enum TagsRollbackJournalAttempt {
    Success,
    Retry(TagsRollbackJournalFailure),
}

#[derive(Debug, PartialEq, Eq)]
enum TagsRollbackJournalFailure {
    UnchangedMode(String),
    QueryError(String),
}

fn classify_tags_rollback_journal_attempt(
    result: Result<String, String>,
) -> TagsRollbackJournalAttempt {
    match result {
        Ok(mode) if mode.eq_ignore_ascii_case("delete") => TagsRollbackJournalAttempt::Success,
        Ok(mode) => {
            TagsRollbackJournalAttempt::Retry(TagsRollbackJournalFailure::UnchangedMode(mode))
        }
        Err(error) => {
            TagsRollbackJournalAttempt::Retry(TagsRollbackJournalFailure::QueryError(error))
        }
    }
}

fn tags_rollback_journal_failure_message(failure: &TagsRollbackJournalFailure) -> String {
    match failure {
        TagsRollbackJournalFailure::UnchangedMode(mode) => format!(
            "他の接続がtags.dbを開いたままのため、tags.db を安全なjournal modeへ切り替えられませんでした: {mode}"
        ),
        TagsRollbackJournalFailure::QueryError(_) => {
            "他の接続がtags.dbを開いたままのため、tags.dbをrollback journalへ切り替えられませんでした"
                .to_string()
        }
    }
}

fn switch_tags_to_rollback_journal(conn: &Connection) -> Result<(), TransferError> {
    const ATTEMPTS: usize = 5;
    const ATTEMPT_BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(100);
    const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(375);
    const IMPORT_BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

    // journal mode切替だけは短い上限で再試行する。5回のbusy待ちと4回の間隔を
    // 合わせても約2秒で打ち切り、UI側で解放できなかった接続を無限に待たない。
    conn.busy_timeout(ATTEMPT_BUSY_TIMEOUT).map_err(|error| {
        TransferError::Database(format!(
            "tags.dbのjournal mode切替待機を設定できませんでした: {error}"
        ))
    })?;

    let switch_result: Result<(), TransferError> = (|| {
        let mut last_failure = None;
        for attempt in 1..=ATTEMPTS {
            let query_result = conn
                .query_row("PRAGMA tags.journal_mode = DELETE", [], |row| row.get(0))
                .map_err(|error| error.to_string());
            match classify_tags_rollback_journal_attempt(query_result) {
                TagsRollbackJournalAttempt::Success => return Ok(()),
                TagsRollbackJournalAttempt::Retry(failure) => {
                    let detail = match &failure {
                        TagsRollbackJournalFailure::UnchangedMode(mode) => {
                            format!("journal mode remained {mode}")
                        }
                        TagsRollbackJournalFailure::QueryError(error) => error.clone(),
                    };
                    crate::logger::log(format!(
                        "metadata import: tags.db journal mode switch failed ({attempt}/{ATTEMPTS}): {detail}"
                    ));
                    last_failure = Some(failure);
                    if attempt < ATTEMPTS {
                        std::thread::sleep(RETRY_DELAY);
                    }
                }
            }
        }
        let failure = last_failure.expect("ATTEMPTS must be greater than zero");
        Err(TransferError::Database(
            tags_rollback_journal_failure_message(&failure),
        ))
    })();

    // 成否に関係なく、journal mode切替専用の短いtimeoutからimport用の値へ戻す。
    // 切替失敗と復元失敗が重なった場合は、最後に観測した切替結果を利用者へ返し、
    // 復元失敗は診断ログへ残す。
    let restore_result = conn.busy_timeout(IMPORT_BUSY_TIMEOUT).map_err(|error| {
        TransferError::Database(format!(
            "tags.dbのimport待機時間を復元できませんでした: {error}"
        ))
    });
    match (switch_result, restore_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Ok(()), Err(restore_error)) => Err(restore_error),
        (Err(switch_error), Ok(())) => Err(switch_error),
        (Err(switch_error), Err(restore_error)) => {
            crate::logger::log(format!(
                "metadata import: tags.db busy timeout restore failed after journal mode switch failure: {restore_error}"
            ));
            Err(switch_error)
        }
    }
}

fn open_import_connection(data_dir: &Path) -> Result<Connection, TransferError> {
    let conn = Connection::open(data_dir.join("rating.db"))
        .map_err(|error| schema_open_error("rating.db", error))?;
    // 15 storeのfamily delete / sparse insertを項目ごとに再利用する。既定16では
    // statement種類数を下回り、巨大importでprepare/finalizeが再発する。
    conn.set_prepared_statement_cache_capacity(64);
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(db_error)?;
    conn.execute(
        "ATTACH DATABASE ?1 AS tags",
        [data_dir.join("tags.db").to_string_lossy().as_ref()],
    )
    .map_err(|error| attach_error("tags.db", error))?;
    conn.execute(
        "ATTACH DATABASE ?1 AS video",
        [data_dir
            .join("video_bookmarks.db")
            .to_string_lossy()
            .as_ref()],
    )
    .map_err(|error| attach_error("video_bookmarks.db", error))?;
    conn.execute(
        "ATTACH DATABASE ?1 AS book",
        [data_dir
            .join("book_bookmarks.db")
            .to_string_lossy()
            .as_ref()],
    )
    .map_err(|error| attach_error("book_bookmarks.db", error))?;
    for (schema, filename) in [
        ("adjustment", "adjustment.db"),
        ("mask", "mask.db"),
        ("conceal", "conceal.db"),
        ("local_adjust", "local_adjust.db"),
        ("crop", "export_crop.db"),
        ("comic", "comic.db"),
        ("view_trim", "view_trim.db"),
        ("rotation", "rotation.db"),
        ("spread", "spread.db"),
        ("spread_shift", "spread_shift.db"),
        ("book_composition", "book_composition.db"),
        ("ai_caption", "ai_caption.db"),
        ("transcript", "transcript.db"),
        ("folder_pin", "folder_thumb_pins.db"),
        ("video_pin", "video_pins.db"),
    ] {
        conn.execute(
            &format!("ATTACH DATABASE ?1 AS {schema}"),
            [data_dir.join(filename).to_string_lossy().as_ref()],
        )
        .map_err(|error| attach_error(filename, error))?;
    }

    // TagsDb normally uses WAL for concurrent UI reads.  A transaction spanning
    // WAL and rollback-journal databases has no SQLite super-journal and is not
    // crash-atomic.  The UI transfers ownership of its idle TagsDb connection to
    // the import worker before this point, so it is safe to switch tags.db to a
    // rollback journal for the duration of import.  TagsDb::open restores WAL
    // after the import connection has been dropped.
    switch_tags_to_rollback_journal(&conn)?;

    // Same invariant as edit_bundle::apply_atomic: every participant must use a
    // disk rollback journal so SQLite can coordinate them with a super-journal.
    for schema in [
        "main",
        "tags",
        "video",
        "book",
        "adjustment",
        "mask",
        "conceal",
        "local_adjust",
        "crop",
        "comic",
        "view_trim",
        "rotation",
        "spread",
        "spread_shift",
        "book_composition",
        "ai_caption",
        "transcript",
        "folder_pin",
        "video_pin",
    ] {
        let mode: String = conn
            .query_row(&format!("PRAGMA {schema}.journal_mode"), [], |row| {
                row.get(0)
            })
            .map_err(db_error)?;
        if ["wal", "memory", "off"]
            .iter()
            .any(|unsafe_mode| mode.eq_ignore_ascii_case(unsafe_mode))
        {
            return Err(TransferError::Database(format!(
                "{schema} DBが{mode}モードのため、安全なメタ情報importを実行できません"
            )));
        }
    }
    Ok(conn)
}

#[derive(Default)]
struct ApplyEntryOutcome {
    skipped_folder_pins: Vec<ImportFailure>,
    video_pin_changed: bool,
    folder_pin_changed: bool,
    spread_shift: SpreadShiftFamilyChanges,
    composition: CompositionFamilyChanges,
    auto_tags_changed: bool,
    ai_caption_changed: bool,
    transcript_changed: bool,
    store_mutations: crate::rename_key_migration::StoreMutationEffects,
    rotation_keys: BTreeSet<String>,
    spread_keys: BTreeSet<String>,
}

fn validate_ai_caption(caption: &PortableAiCaption) -> Result<(), TransferError> {
    crate::ai_caption_db::validate_caption(
        &caption.caption,
        &caption.visible_text,
        &caption.keywords,
    )
    .map_err(|error| TransferError::Invalid(format!("AI説明文: {error}")))?;
    if !matches!(caption.rotation, 0 | 90 | 180 | 270) {
        return Err(TransferError::Invalid(
            "AI説明文の回転角度が不正です".into(),
        ));
    }
    if caption.size > i64::MAX as u64 {
        return Err(TransferError::Invalid(
            "AI説明文のファイルサイズが不正です".into(),
        ));
    }
    Ok(())
}

fn apply_ai_caption(
    tx: &Connection,
    key: &str,
    caption: Option<&PortableAiCaption>,
) -> Result<bool, TransferError> {
    let Some(caption) = caption else {
        return tx
            .prepare_cached("DELETE FROM ai_caption.captions WHERE item_key = ?1")
            .map_err(db_error)?
            .execute([key])
            .map(|count| count > 0)
            .map_err(db_error);
    };
    let keywords = serde_json::to_string(&caption.keywords)
        .map_err(|error| TransferError::Invalid(format!("AI説明文: {error}")))?;
    // A no-op must neither count as a change nor issue a new revision.
    tx.prepare_cached(
        "INSERT INTO ai_caption.captions
            (item_key, mtime_ms, size, model_id, prompt_version, lang, caption,
             visible_text, keywords, cover_ref, status, created_at, rotation)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'ok', ?11, ?12)
         ON CONFLICT(item_key) DO UPDATE SET
            mtime_ms=excluded.mtime_ms, size=excluded.size, model_id=excluded.model_id,
            prompt_version=excluded.prompt_version, lang=excluded.lang, caption=excluded.caption,
            visible_text=excluded.visible_text, keywords=excluded.keywords,
            cover_ref=excluded.cover_ref, status='ok', created_at=excluded.created_at, rotation=excluded.rotation
         WHERE captions.mtime_ms IS NOT excluded.mtime_ms OR captions.size IS NOT excluded.size
            OR captions.model_id IS NOT excluded.model_id OR captions.prompt_version IS NOT excluded.prompt_version
            OR captions.lang IS NOT excluded.lang OR captions.caption IS NOT excluded.caption
            OR captions.visible_text IS NOT excluded.visible_text OR captions.keywords IS NOT excluded.keywords
            OR captions.cover_ref IS NOT excluded.cover_ref OR captions.status IS NOT 'ok'
            OR captions.created_at IS NOT excluded.created_at OR captions.rotation IS NOT excluded.rotation",
    ).map_err(db_error)?.execute(params![
        key, caption.mtime_ms, caption.size, caption.model_id, caption.prompt_version, caption.lang,
        caption.caption, caption.visible_text, keywords, caption.cover_ref, caption.created_at, caption.rotation,
    ]).map(|count| count > 0).map_err(db_error)
}

fn validate_portable_transcript(transcript: &PortableTranscript) -> Result<(), TransferError> {
    crate::transcript_db::validate_transcript(&transcript.segments, transcript.duration_ms)
        .map_err(|error| TransferError::Invalid(format!("文字起こし: {error}")))?;
    if transcript.size > i64::MAX as u64 || transcript.audio_stream > i64::MAX as usize {
        return Err(TransferError::Invalid(
            "文字起こしの署名またはトラック番号が不正です".into(),
        ));
    }
    Ok(())
}

fn apply_transcript(
    tx: &Connection,
    key: &str,
    transcript: Option<&PortableTranscript>,
) -> Result<bool, TransferError> {
    let Some(transcript) = transcript else {
        return tx
            .prepare_cached("DELETE FROM transcript.transcripts WHERE item_key=?1")
            .map_err(db_error)?
            .execute([key])
            .map(|count| count > 0)
            .map_err(db_error);
    };
    let segments = serde_json::to_string(&transcript.segments)
        .map_err(|error| TransferError::Invalid(error.to_string()))?;
    let removed_counts = serde_json::to_string(&transcript.removed_counts)
        .map_err(|error| TransferError::Invalid(error.to_string()))?;
    // 同じ取り込みでは版番号も索引反映待ちも進めない。
    tx.prepare_cached("INSERT INTO transcript.transcripts
        (item_key,mtime,size,audio_stream,model_id,config_version,lang,duration_ms,segments,removed_counts,status,created_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'ok',?11)
        ON CONFLICT(item_key) DO UPDATE SET mtime=excluded.mtime,size=excluded.size,audio_stream=excluded.audio_stream,
            model_id=excluded.model_id,config_version=excluded.config_version,lang=excluded.lang,duration_ms=excluded.duration_ms,
            segments=excluded.segments,removed_counts=excluded.removed_counts,status='ok',created_at=excluded.created_at
        WHERE transcripts.mtime IS NOT excluded.mtime OR transcripts.size IS NOT excluded.size
            OR transcripts.audio_stream IS NOT excluded.audio_stream OR transcripts.model_id IS NOT excluded.model_id
            OR transcripts.config_version IS NOT excluded.config_version OR transcripts.lang IS NOT excluded.lang
            OR transcripts.duration_ms IS NOT excluded.duration_ms OR transcripts.segments IS NOT excluded.segments
            OR transcripts.removed_counts IS NOT excluded.removed_counts OR transcripts.status IS NOT 'ok'
            OR transcripts.created_at IS NOT excluded.created_at").map_err(db_error)?
        .execute(params![key,transcript.mtime,transcript.size,transcript.audio_stream as i64,transcript.model_id,
            transcript.config_version,transcript.lang,transcript.duration_ms,segments,removed_counts,transcript.created_at])
        .map(|count| count > 0).map_err(db_error)
}

fn apply_entry(
    tx: &Connection,
    data_dir: &Path,
    path: &Path,
    entry: &PortableEntry,
    sections: ManifestSections,
    fallback_time_ms: i64,
    automatic_sidecar_sync: Option<(String, i64, bool, bool)>,
) -> Result<ApplyEntryOutcome, TransferError> {
    let mut outcome = ApplyEntryOutcome::default();
    let base_key = crate::path_key::normalize_keep_drive(path);
    let deterministic_cache_key = matches!(
        entry.media_kind,
        PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
    )
    .then(|| {
        crate::path_key::normalize_keep_drive(&crate::archive_cache::cache_zip_path_for_data_dir(
            data_dir, path,
        ))
    });
    let page_base_key = match entry.virtual_key_base {
        PortableVirtualKeyBase::Source => base_key.clone(),
        PortableVirtualKeyBase::ConvertedCache => deterministic_cache_key
            .clone()
            .ok_or_else(|| TransferError::Invalid("変換cacheのファイル種別が不正です".into()))?,
    };
    let container_source_key = crate::path_key::normalize(path);
    let container_cache_key = matches!(
        entry.media_kind,
        PortableMediaKind::Zip | PortableMediaKind::ConvertibleArchive
    )
    .then(|| {
        crate::path_key::normalize(&crate::archive_cache::cache_zip_path_for_data_dir(
            data_dir, path,
        ))
    });
    let container_target_key = match entry.container_key_base {
        PortableVirtualKeyBase::Source => container_source_key.clone(),
        PortableVirtualKeyBase::ConvertedCache => container_cache_key
            .clone()
            .ok_or_else(|| TransferError::Invalid("変換cacheのファイル種別が不正です".into()))?,
    };
    let supports_timed_bookmarks = matches!(
        entry.media_kind,
        PortableMediaKind::Video | PortableMediaKind::Audio
    );
    let supports_container = matches!(
        entry.media_kind,
        PortableMediaKind::Directory
            | PortableMediaKind::Zip
            | PortableMediaKind::Pdf
            | PortableMediaKind::ConvertibleArchive
    );
    let supports_page_state = entry.media_kind == PortableMediaKind::Image
        || matches!(
            entry.media_kind,
            PortableMediaKind::Zip | PortableMediaKind::Pdf | PortableMediaKind::ConvertibleArchive
        );
    if sections.auto_tags
        && let Some(auto_tags) = &entry.auto_tags
    {
        outcome.auto_tags_changed = auto_tag_transfer::apply(tx, &base_key, auto_tags.as_ref())?;
    }
    if sections.ai_captions {
        outcome.ai_caption_changed = apply_ai_caption(tx, &base_key, entry.ai_caption.as_ref())?;
    }
    if sections.transcripts {
        outcome.transcript_changed = apply_transcript(tx, &base_key, entry.transcript.as_ref())?;
    }
    for descriptor in crate::rename_key_migration::STORES {
        let changed = match descriptor.display_cache {
            Some(crate::rename_key_migration::StoreDisplayCache::Caption) => {
                outcome.ai_caption_changed
            }
            Some(crate::rename_key_migration::StoreDisplayCache::Transcript) => {
                outcome.transcript_changed
            }
            Some(crate::rename_key_migration::StoreDisplayCache::AutoTag) => {
                outcome.auto_tags_changed
            }
            None => false,
        };
        if changed {
            outcome.store_mutations.record_rows_changed(descriptor, 1);
        }
    }
    if sections.ratings {
        delete_page_key_family(
            tx,
            "ratings",
            "path",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        if let Some(rating) = &entry.rating {
            insert_rating(tx, &base_key, path, rating)?;
        }
        for item in &entry.virtual_items {
            if let Some(rating) = &item.rating {
                insert_rating(
                    tx,
                    &canonical_virtual_item_key(&page_base_key, &item.member_key),
                    path,
                    rating,
                )?;
            }
        }
    }
    if sections.tags {
        delete_page_key_family(
            tx,
            "tags.item_tags",
            "item_key",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        delete_page_key_family(
            tx,
            "tags.tag_item_state",
            "item_key",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        insert_tags(
            tx,
            &base_key,
            &entry.tags,
            entry.tags_decided,
            fallback_time_ms,
        )?;
        for item in &entry.virtual_items {
            insert_tags(
                tx,
                &canonical_virtual_item_key(&page_base_key, &item.member_key),
                &item.tags,
                item.tags_decided,
                fallback_time_ms,
            )?;
        }
    }
    if sections.timed_bookmarks && supports_timed_bookmarks {
        tx.prepare_cached("DELETE FROM video.video_bookmarks WHERE path = ?1")
            .map_err(db_error)?
            .execute([&base_key])
            .map_err(db_error)?;
        for bookmark in &entry.timed_bookmarks {
            let thumb_webp = bookmark
                .thumb_webp_base64
                .as_ref()
                .map(|encoded| base64::engine::general_purpose::STANDARD.decode(encoded.as_bytes()))
                .transpose()
                .map_err(|_| {
                    TransferError::Invalid(format!(
                        "時刻ブックマークの動画サムネの base64 が不正です: {}",
                        entry.path
                    ))
                })?
                .filter(|bytes| !bytes.is_empty());
            tx.prepare_cached(
                "INSERT INTO video.video_bookmarks
                    (path, pts_secs, title, thumb_webp, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(db_error)?
            .execute(params![
                base_key,
                bookmark.pts_secs,
                bookmark.title.as_deref(),
                thumb_webp,
                bookmark.created_at_ms.div_euclid(1000),
            ])
            .map_err(db_error)?;
        }
    }
    if sections.book_bookmarks && supports_container {
        tx.prepare_cached("DELETE FROM book.book_bookmarks WHERE container_key = ?1")
            .map_err(db_error)?
            .execute([&base_key])
            .map_err(db_error)?;
        for bookmark in &entry.book_bookmarks {
            let page_key = match bookmark.page_kind.as_str() {
                "relative_path" | "archive_entry" => canonical_member_key(&bookmark.page_value),
                "pdf_page" => bookmark.page_value.clone(),
                _ => {
                    return Err(TransferError::Invalid(
                        "本ブックマーク種別が不正です".into(),
                    ));
                }
            };
            tx.prepare_cached(
                "INSERT INTO book.book_bookmarks
                    (container_key, container_path, container_kind, page_kind, page_value,
                     page_key, page_index_hint, created_at_ms, title)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .map_err(db_error)?
            .execute(params![
                base_key,
                path.to_string_lossy().as_ref(),
                bookmark.container_kind,
                bookmark.page_kind,
                bookmark.page_value,
                page_key,
                bookmark.page_index_hint.min(i64::MAX as usize) as i64,
                bookmark.created_at_ms,
                bookmark.title.as_deref(),
            ])
            .map_err(db_error)?;
        }
    }
    if let Some((folder_key, modified_secs, write_adjustment, write_tags)) = automatic_sidecar_sync
    {
        // 明示 import が正本になった後、同じ場所へ残っている自動 backup の旧値を
        // 「DB に行が無い」項目へ再 import して復活させない。明示bundleのsectionが
        // 対象外なら、その種類の自動sidecar同期状態には触れない。
        if write_adjustment {
            tx.prepare_cached(
                "INSERT INTO adjustment.sidecar_sync (folder_key, sidecar_mtime)
                 VALUES (?1, ?2)
                 ON CONFLICT(folder_key) DO UPDATE SET sidecar_mtime = ?2",
            )
            .map_err(db_error)?
            .execute(params![folder_key, modified_secs])
            .map_err(db_error)?;
        }
        if write_tags {
            tx.prepare_cached(
                "INSERT INTO tags.tag_sidecar_sync (folder_key, sidecar_mtime)
                 VALUES (?1, ?2)
                 ON CONFLICT(folder_key) DO UPDATE SET sidecar_mtime = ?2",
            )
            .map_err(db_error)?
            .execute(params![folder_key, modified_secs])
            .map_err(db_error)?;
        }
    }
    if sections.page_state && supports_page_state {
        let previous_rotations = read_rotation_family(
            tx,
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        delete_page_key_family(
            tx,
            "adjustment.page_params",
            "page_path",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        delete_page_key_family(
            tx,
            "mask.masks",
            "path",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        delete_page_key_family(
            tx,
            "conceal.conceal_entries",
            "page_path",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        delete_page_key_family(
            tx,
            "local_adjust.local_adjust_pages",
            "page_path",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        delete_page_key_family(
            tx,
            "crop.export_crop_pages",
            "page_path",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        delete_page_key_family(
            tx,
            "comic.comic_entries",
            "page_path",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        delete_page_key_family(
            tx,
            "view_trim.view_trim_pages",
            "page_path",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        delete_page_key_family(
            tx,
            "rotation.rotations",
            "path",
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        insert_page_state(tx, &base_key, &entry.page_state)?;
        for item in &entry.virtual_items {
            insert_page_state(
                tx,
                &canonical_virtual_item_key(&page_base_key, &item.member_key),
                &item.page_state,
            )?;
        }
        let current_rotations = read_rotation_family(
            tx,
            &base_key,
            &page_base_key,
            deterministic_cache_key.as_deref(),
        )?;
        for key in previous_rotations.keys().chain(current_rotations.keys()) {
            if previous_rotations.get(key).copied().unwrap_or_default()
                != current_rotations.get(key).copied().unwrap_or_default()
            {
                outcome.rotation_keys.insert(key.clone());
            }
        }
    }
    if sections.container_state && supports_container {
        let include_nested = entry.kind == PortableEntryKind::File;
        let previous_spreads = read_spread_family(
            tx,
            &container_source_key,
            container_cache_key.as_deref(),
            include_nested,
        )?;
        delete_container_key_family(
            tx,
            "spread.spreads",
            "path",
            &container_source_key,
            container_cache_key.as_deref(),
            include_nested,
        )?;
        delete_container_key_family(
            tx,
            "spread.final_cover_spreads",
            "path",
            &container_source_key,
            container_cache_key.as_deref(),
            include_nested,
        )?;
        delete_container_key_family(
            tx,
            "spread.singleton_spread_placements",
            "path",
            &container_source_key,
            container_cache_key.as_deref(),
            include_nested,
        )?;
        delete_container_key_family(
            tx,
            "spread.singleton_spread_endpoint_placements",
            "path",
            &container_source_key,
            container_cache_key.as_deref(),
            include_nested,
        )?;
        delete_container_key_family(
            tx,
            "spread.page_alone_preferences",
            "path",
            &container_source_key,
            container_cache_key.as_deref(),
            include_nested,
        )?;
        delete_container_key_family(
            tx,
            "view_trim.view_trim_books",
            "book_key",
            &container_source_key,
            container_cache_key.as_deref(),
            include_nested,
        )?;
        insert_container_state(tx, &container_target_key, false, &entry.container_state)?;
        for container in &entry.nested_containers {
            insert_container_state(
                tx,
                &join_container_key(&container_target_key, &container.member_key),
                true,
                &container.state,
            )?;
        }
        let current_spreads = read_spread_family(
            tx,
            &container_source_key,
            container_cache_key.as_deref(),
            include_nested,
        )?;
        for key in previous_spreads.keys().chain(current_spreads.keys()) {
            if previous_spreads.get(key) != current_spreads.get(key) {
                outcome.spread_keys.insert(key.clone());
            }
        }
    }
    if sections.spread_shift
        && let Some(family) = &entry.spread_shift_family
    {
        outcome.spread_shift = apply_spread_shift_family(tx, path, family)?;
    }
    if sections.composition
        && let Some(family) = &entry.composition_family
    {
        outcome.composition = apply_composition_family(tx, path, entry.media_kind, family)?;
    }
    if sections.thumbnail_pins {
        if supports_container {
            // Trigger-owned revision observes deletions and nested pins as well as inserts.
            // This remains item-local until its SAVEPOINT and outer batch commit succeed.
            let pin_revision =
                || {
                    tx.query_row(
                "SELECT revision FROM folder_pin.folder_thumb_pin_revision WHERE singleton = 1",
                [], |row| row.get::<_, i64>(0),
            ).map_err(db_error)
                };
            let previous_pin_revision = pin_revision()?;
            let include_nested = entry.kind == PortableEntryKind::File;
            // 未知 kind は「その pin 1 件を適用しない」扱いなので、取り込み先に同じ
            // container の既存 pin があれば保持する。family 一括 DELETE の巻き添えに
            // すると skip ではなく remove になってしまう。
            let mut skipped_pin_keys = Vec::new();
            if entry
                .container_state
                .folder_thumb_pin
                .as_ref()
                .is_some_and(|pin| !folder_pin_source_kind_is_known(&pin.source_kind))
            {
                skipped_pin_keys.push(base_key.clone());
            }
            for container in &entry.nested_containers {
                if container
                    .state
                    .folder_thumb_pin
                    .as_ref()
                    .is_some_and(|pin| !folder_pin_source_kind_is_known(&pin.source_kind))
                {
                    skipped_pin_keys.push(join_container_key(&base_key, &container.member_key));
                }
            }
            delete_container_family_except(
                tx,
                "folder_pin.folder_thumb_pins",
                "container_key",
                &base_key,
                include_nested,
                &skipped_pin_keys,
            )?;
            if let Some(reason) = insert_folder_pin(
                tx,
                &base_key,
                entry.container_state.folder_thumb_pin.as_ref(),
            )? {
                outcome.skipped_folder_pins.push(ImportFailure {
                    path: entry.path.clone(),
                    reason,
                });
            }
            for container in &entry.nested_containers {
                if let Some(reason) = insert_folder_pin(
                    tx,
                    &join_container_key(&base_key, &container.member_key),
                    container.state.folder_thumb_pin.as_ref(),
                )? {
                    outcome.skipped_folder_pins.push(ImportFailure {
                        path: format!("{}::{}", entry.path, container.member_key),
                        reason,
                    });
                }
            }
            outcome.folder_pin_changed = previous_pin_revision != pin_revision()?;
        }
        if entry.media_kind == PortableMediaKind::Video {
            let deleted = tx
                .prepare_cached("DELETE FROM video_pin.video_pins WHERE path = ?1")
                .map_err(db_error)?
                .execute([&base_key])
                .map_err(db_error)?;
            outcome.video_pin_changed |= deleted > 0;
        }
        if let Some(pin) = &entry.video_pin {
            let webp = pin
                .thumb_webp_base64
                .as_ref()
                .map(|encoded| base64::engine::general_purpose::STANDARD.decode(encoded.as_bytes()))
                .transpose()
                .map_err(|_| TransferError::Invalid("動画サムネの base64 が不正です".into()))?;
            tx.prepare_cached(
                "INSERT INTO video_pin.video_pins
                        (path, pin_pts_secs, thumb_webp, thumb_pts_secs)
                     VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(db_error)?
            .execute(params![
                base_key,
                pin.pin_pts_secs,
                webp,
                pin.thumb_pts_secs
            ])
            .map_err(db_error)?;
            outcome.video_pin_changed = true;
        }
    }
    Ok(outcome)
}

fn automatic_sidecar_sync_cached(
    cache: &mut HashMap<PathBuf, Option<(String, i64)>>,
    path: &Path,
    kind: PortableEntryKind,
) -> Option<(String, i64)> {
    let folder = match kind {
        PortableEntryKind::Directory => path,
        PortableEntryKind::File => path.parent()?,
    };
    if let Some(cached) = cache.get(folder) {
        return cached.clone();
    }
    let value = fs::metadata(folder.join(crate::sidecar::SIDECAR_FILENAME))
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map(|modified| {
            (
                crate::adjustment_db::normalize_path(folder),
                modified.as_secs().min(i64::MAX as u64) as i64,
            )
        });
    cache.insert(folder.to_path_buf(), value.clone());
    value
}

fn insert_page_state(
    tx: &Connection,
    key: &str,
    state: &PortablePageState,
) -> Result<(), TransferError> {
    if let Some(angle) = state.rotation_degrees {
        tx.prepare_cached("INSERT INTO rotation.rotations (path, angle) VALUES (?1, ?2)")
            .map_err(db_error)?
            .execute(params![key, angle])
            .map_err(db_error)?;
    }
    if let Some(adjustment) = &state.adjustment {
        let json = serde_json::to_string(adjustment)
            .map_err(|error| TransferError::Invalid(format!("画像補正: {error}")))?;
        tx.prepare_cached(
            "INSERT INTO adjustment.page_params (page_path, params_json) VALUES (?1, ?2)",
        )
        .map_err(db_error)?
        .execute(params![key, json])
        .map_err(db_error)?;
    }
    insert_mask(tx, "mask.masks", "path", key, state.mask.as_ref())?;
    insert_mask(
        tx,
        "conceal.conceal_entries",
        "page_path",
        key,
        state.conceal.as_ref(),
    )?;
    if let Some(layers) = &state.local_adjust_layers {
        let json = serde_json::to_string(layers)
            .map_err(|error| TransferError::Invalid(format!("部分補正: {error}")))?;
        tx.prepare_cached(
            "INSERT INTO local_adjust.local_adjust_pages (page_path, layers_json, updated_at)
             VALUES (?1, ?2, unixepoch())",
        )
        .map_err(db_error)?
        .execute(params![key, json])
        .map_err(db_error)?;
    }
    if let Some(crop) = state.export_crop {
        tx.prepare_cached(
            "INSERT INTO crop.export_crop_pages
                (page_path, min_x, min_y, max_x, max_y, aspect_mode,
                 source_width, source_height, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, unixepoch())",
        )
        .map_err(db_error)?
        .execute(params![
            key,
            crop.rect.min_x,
            crop.rect.min_y,
            crop.rect.max_x,
            crop.rect.max_y,
            crop.aspect_mode.stable_key(),
            crop.valid_source_size()
                .and_then(|size| i64::try_from(size[0]).ok()),
            crop.valid_source_size()
                .and_then(|size| i64::try_from(size[1]).ok()),
        ])
        .map_err(db_error)?;
    }
    if let Some(objects) = &state.comic {
        let json = serde_json::to_string(objects)
            .map_err(|error| TransferError::Invalid(format!("テキスト注釈: {error}")))?;
        tx.prepare_cached(
            "INSERT INTO comic.comic_entries (page_path, doc_version, doc_json)
             VALUES (?1, ?2, ?3)",
        )
        .map_err(db_error)?
        .execute(params![key, crate::comic_db::DOC_VERSION, json])
        .map_err(db_error)?;
    }
    if let Some(view_trim) = state.view_trim {
        let json = serde_json::to_string(&view_trim)
            .map_err(|error| TransferError::Invalid(format!("表示トリム: {error}")))?;
        tx.prepare_cached(
            "INSERT INTO view_trim.view_trim_pages (page_path, override_json, updated_at)
             VALUES (?1, ?2, unixepoch())",
        )
        .map_err(db_error)?
        .execute(params![key, json])
        .map_err(db_error)?;
    }
    Ok(())
}

fn insert_mask(
    tx: &Connection,
    table: &str,
    key_column: &str,
    key: &str,
    mask: Option<&crate::sidecar::SidecarMask>,
) -> Result<(), TransferError> {
    let Some(mask) = mask else {
        return Ok(());
    };
    let data = mask
        .decode()
        .ok_or_else(|| TransferError::Invalid("マスクの base64 が不正です".into()))?;
    let vectors = crate::mask_db::shapes_to_json(&mask.vectors);
    let sql = if table == "mask.masks" {
        format!(
            "INSERT INTO {table} ({key_column}, mask_data, width, height, vectors)
             VALUES (?1, ?2, ?3, ?4, ?5)"
        )
    } else {
        format!(
            "INSERT INTO {table} ({key_column}, bitmap_data, bitmap_w, bitmap_h, shapes)
             VALUES (?1, ?2, ?3, ?4, ?5)"
        )
    };
    tx.prepare_cached(&sql)
        .map_err(db_error)?
        .execute(params![key, data, mask.w, mask.h, vectors])
        .map_err(db_error)?;
    Ok(())
}

fn insert_container_state(
    tx: &Connection,
    stripped_key: &str,
    has_fallback: bool,
    state: &PortableContainerState,
) -> Result<(), TransferError> {
    if let Some(spread) = state.spread {
        tx.prepare_cached(
            "INSERT INTO spread.spreads (path, mode, flow, direction)
                 VALUES (?1, ?2, ?3, ?4)",
        )
        .map_err(db_error)?
        .execute(params![
            stripped_key,
            spread.mode,
            spread.flow,
            spread.direction
        ])
        .map_err(db_error)?;
    }
    if let Some(preference) = state.final_cover_spread {
        tx.prepare_cached(
            "INSERT INTO spread.final_cover_spreads (path, preference) VALUES (?1, ?2)",
        )
        .map_err(db_error)?
        .execute(params![stripped_key, preference.to_int()])
        .map_err(db_error)?;
    }
    let endpoint_preferences = state.singleton_spread_endpoints.or_else(|| {
        state.singleton_spread_placement.map(|preference| {
            crate::settings::SingletonSpreadEndpointPreferences {
                first: preference,
                last: preference,
            }
        })
    });
    if let Some(preferences) = endpoint_preferences {
        tx.prepare_cached(
            "INSERT INTO spread.singleton_spread_endpoint_placements (path, first_preference, last_preference) VALUES (?1, ?2, ?3)",
        )
        .map_err(db_error)?
        .execute(params![stripped_key, preferences.first.to_int(), preferences.last.to_int()])
        .map_err(db_error)?;
    }
    if let Some(preferences) = state.page_alone_preferences {
        tx.prepare_cached(
            "INSERT INTO spread.page_alone_preferences (path, after_cover_preference, last_preference) VALUES (?1, ?2, ?3)",
        ).map_err(db_error)?
        .execute(params![stripped_key, preferences.after_cover.to_int(), preferences.last.to_int()])
        .map_err(db_error)?;
    }
    if let Some(view_trim) = state.view_trim {
        crate::view_trim_db::write_transferred_book_state(
            tx,
            stripped_key,
            has_fallback,
            view_trim,
        )
        .map_err(db_error)?;
    }
    Ok(())
}

fn insert_folder_pin(
    tx: &Connection,
    key: &str,
    pin: Option<&PortableFolderThumbPin>,
) -> Result<Option<String>, TransferError> {
    let Some(pin) = pin else {
        return Ok(None);
    };
    if !folder_pin_source_kind_is_known(&pin.source_kind) {
        let reason = format!(
            "未対応の代表サムネ種別「{}」をスキップしました",
            pin.source_kind
        );
        crate::logger::log(format!(
            "metadata import: skipping folder thumbnail pin at {key}: {reason}"
        ));
        return Ok(Some(reason));
    }
    let source = portable_folder_pin_source(pin)
        .ok_or_else(|| TransferError::Invalid("代表サムネ設定が不正です".into()))?;
    let (crop, skipped) = match pin.cover_crop {
        None => (None, None),
        Some(values) if source.supports_cover_crop() => {
            match crate::folder_thumb_pins::CoverCrop::new(values) {
                Ok(crop) => (crop, None),
                Err(_) => (
                    None,
                    Some("代表サムネの範囲が不正なため、範囲だけをスキップしました".to_owned()),
                ),
            }
        }
        Some(_) => (
            None,
            Some("代表サムネの範囲を適用できない画像のため、範囲だけをスキップしました".to_owned()),
        ),
    };
    let columns = [
        "container_key",
        "source_kind",
        "source_rel",
        "source_entry",
        "source_page",
        "cover_crop_x0",
        "cover_crop_y0",
        "cover_crop_x1",
        "cover_crop_y1",
        "cover_crop_source",
    ]
    .map(str::to_owned);
    use rusqlite::types::Value;
    let values = [
        Value::Text(key.into()),
        Value::Text(pin.source_kind.clone()),
        Value::Text(pin.source_rel.clone()),
        pin.source_entry.clone().map_or(Value::Null, Value::Text),
        pin.source_page
            .map_or(Value::Null, |page| Value::Integer(i64::from(page))),
        crop.map_or(Value::Null, |c| Value::Integer(i64::from(c.values()[0]))),
        crop.map_or(Value::Null, |c| Value::Integer(i64::from(c.values()[1]))),
        crop.map_or(Value::Null, |c| Value::Integer(i64::from(c.values()[2]))),
        crop.map_or(Value::Null, |c| Value::Integer(i64::from(c.values()[3]))),
        crop.map_or(Value::Null, |_| Value::Text(source.cover_crop_binding())),
    ];
    crate::folder_thumb_pins::write_pin_values(
        tx,
        "folder_pin.folder_thumb_pins",
        &columns,
        &values,
        crate::folder_thumb_pins::PinRowWrite::Insert,
    )
    .map_err(db_error)?;
    if let Some(reason) = &skipped {
        crate::logger::log(format!("metadata import: {key}: {reason}"));
    }
    Ok(skipped)
}

fn delete_container_family(
    tx: &Connection,
    table: &str,
    column: &str,
    base_key: &str,
    include_nested: bool,
) -> Result<(), TransferError> {
    let sql = if include_nested {
        format!(
            "DELETE FROM {table} WHERE {column} = ?1
                OR ({column} >= ?1 || '/' AND {column} < ?1 || '0')"
        )
    } else {
        format!("DELETE FROM {table} WHERE {column} = ?1")
    };
    tx.prepare_cached(&sql)
        .map_err(db_error)?
        .execute([base_key])
        .map_err(db_error)?;
    Ok(())
}

fn delete_container_family_except(
    tx: &Connection,
    table: &str,
    column: &str,
    base_key: &str,
    include_nested: bool,
    excluded_keys: &[String],
) -> Result<(), TransferError> {
    if excluded_keys.is_empty() {
        return delete_container_family(tx, table, column, base_key, include_nested);
    }
    let family = if include_nested {
        format!("({column} = ?1 OR ({column} >= ?1 || '/' AND {column} < ?1 || '0'))")
    } else {
        format!("{column} = ?1")
    };
    let placeholders = (2..=excluded_keys.len() + 1)
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("DELETE FROM {table} WHERE {family} AND {column} NOT IN ({placeholders})");
    tx.prepare_cached(&sql)
        .map_err(db_error)?
        .execute(rusqlite::params_from_iter(
            std::iter::once(base_key).chain(excluded_keys.iter().map(String::as_str)),
        ))
        .map_err(db_error)?;
    Ok(())
}

fn read_spread_family(
    tx: &Connection,
    source_key: &str,
    cache_key: Option<&str>,
    include_nested: bool,
) -> Result<std::collections::BTreeMap<String, (i32, i32, i32)>, TransferError> {
    // Match the exact source/cache family that delete_container_key_family replaces.
    let mut statement = tx
        .prepare_cached(
            "SELECT path, mode, flow, direction FROM spread.spreads
         WHERE path = ?1 OR (?3 AND path >= ?1 || '/' AND path < ?1 || '0')
            OR path = ?2 OR (?3 AND path >= ?2 || '/' AND path < ?2 || '0')",
        )
        .map_err(db_error)?;
    statement
        .query_map(
            params![source_key, cache_key.unwrap_or(source_key), include_nested],
            |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?))),
        )
        .map_err(db_error)?
        .collect::<Result<_, _>>()
        .map_err(db_error)
}

fn delete_container_key_family(
    tx: &Connection,
    table: &str,
    column: &str,
    source_key: &str,
    deterministic_cache_key: Option<&str>,
    include_nested: bool,
) -> Result<(), TransferError> {
    let alternate_key = deterministic_cache_key.filter(|cache_key| *cache_key != source_key);
    if let Some(alternate_key) = alternate_key {
        let sql = if include_nested {
            format!(
                "DELETE FROM {table}
                  WHERE {column} = ?1
                     OR ({column} >= ?1 || '/' AND {column} < ?1 || '0')
                     OR {column} = ?2
                     OR ({column} >= ?2 || '/' AND {column} < ?2 || '0')"
            )
        } else {
            format!("DELETE FROM {table} WHERE {column} = ?1 OR {column} = ?2")
        };
        tx.prepare_cached(&sql)
            .map_err(db_error)?
            .execute(params![source_key, alternate_key])
            .map_err(db_error)?;
        Ok(())
    } else {
        delete_container_family(tx, table, column, source_key, include_nested)
    }
}

fn join_container_key(base: &str, member: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        canonical_member_key(member)
    )
}

fn read_rotation_family(
    tx: &Connection,
    base_key: &str,
    page_base_key: &str,
    cache_key: Option<&str>,
) -> Result<HashMap<String, crate::rotation_db::Rotation>, TransferError> {
    let alternate = if page_base_key != base_key {
        page_base_key
    } else {
        cache_key.unwrap_or(base_key)
    };
    tx.prepare_cached("SELECT path, angle FROM rotation.rotations WHERE path = ?1 OR (path >= ?1 || '::' AND path < ?1 || ':;') OR path = ?2 OR (path >= ?2 || '::' AND path < ?2 || ':;')")
        .map_err(db_error)?.query_map(params![base_key, alternate], |row| Ok((row.get(0)?, crate::rotation_db::Rotation::from_degrees(row.get(1)?)))).map_err(db_error)?
        .collect::<rusqlite::Result<HashMap<_,_>>>().map_err(db_error)
}

fn delete_page_key_family(
    tx: &Connection,
    table: &str,
    column: &str,
    base_key: &str,
    page_base_key: &str,
    deterministic_cache_key: Option<&str>,
) -> Result<(), TransferError> {
    let alternate_key = if page_base_key != base_key {
        Some(page_base_key)
    } else {
        deterministic_cache_key.filter(|cache_key| *cache_key != base_key)
    };
    debug_assert!(
        deterministic_cache_key
            .map(|cache_key| cache_key == base_key || Some(cache_key) == alternate_key)
            .unwrap_or(true),
        "page base must be either the source key or deterministic cache key"
    );
    if let Some(alternate_key) = alternate_key {
        let sql = format!(
            "DELETE FROM {table}
              WHERE {column} = ?1
                 OR ({column} >= ?1 || '::' AND {column} < ?1 || ':;')
                 OR {column} = ?2
                 OR ({column} >= ?2 || '::' AND {column} < ?2 || ':;')"
        );
        tx.prepare_cached(&sql)
            .map_err(db_error)?
            .execute(params![base_key, alternate_key])
            .map_err(db_error)?;
    } else {
        delete_key_family(tx, table, column, base_key)?;
    }
    Ok(())
}

fn delete_key_family(
    tx: &Connection,
    table: &str,
    column: &str,
    base_key: &str,
) -> Result<(), TransferError> {
    let sql = format!(
        "DELETE FROM {table}
          WHERE {column} = ?1
             OR ({column} >= ?1 || '::' AND {column} < ?1 || ':;')"
    );
    tx.prepare_cached(&sql)
        .map_err(db_error)?
        .execute([base_key])
        .map_err(db_error)?;
    Ok(())
}

fn insert_rating(
    tx: &Connection,
    key: &str,
    source_path: &Path,
    rating: &PortableRating,
) -> Result<(), TransferError> {
    tx.prepare_cached(
        "INSERT INTO ratings
            (path, stars, rated_at_ms, source_path, kind, entry_name, page_num,
             dir_prefix, archive_format, zipdir_is_archive, zipdir_representative)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )
    .map_err(db_error)?
    .execute(params![
        key,
        rating.stars,
        rating.rated_at_ms,
        source_path.to_string_lossy().as_ref(),
        rating.kind.as_deref().and_then(rating_kind_value),
        rating.entry_name.as_deref(),
        rating.page_num.map(i64::from),
        rating.dir_prefix.as_deref(),
        rating.archive_format.as_deref(),
        rating.zipdir_is_archive.map(i64::from),
        rating.zipdir_representative.as_deref(),
    ])
    .map_err(db_error)?;
    Ok(())
}

fn insert_tags(
    tx: &Connection,
    key: &str,
    tags: &[PortableTag],
    tags_decided: bool,
    fallback_time_ms: i64,
) -> Result<(), TransferError> {
    for tag in tags {
        let display = crate::tags_db::normalize_tag_display_name(&tag.name);
        let tag_key = crate::tags_db::normalize_tag_key(&display);
        tx.prepare_cached(
            "INSERT INTO tags.item_tags (item_key, tag, tag_key, applied_at)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .map_err(db_error)?
        .execute(params![key, display, tag_key, tag.applied_at])
        .map_err(db_error)?;
    }
    if tags_decided {
        let decided_at = fallback_time_ms.div_euclid(1000);
        tx.prepare_cached(
            "INSERT INTO tags.tag_item_state (item_key, decided_at, source)
             VALUES (?1, ?2, ?3)",
        )
        .map_err(db_error)?
        .execute(params![
            key,
            decided_at,
            crate::tags_db::source::METADATA_IMPORT
        ])
        .map_err(db_error)?;
    }
    Ok(())
}

fn open_readonly(path: &Path) -> Result<Connection, TransferError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(db_error)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(db_error)?;
    Ok(conn)
}

enum BundlePublishMode {
    ExistingDirectory,
    NewBundle,
}

struct BundleStaging {
    destination: PathBuf,
    bundle_dir: PathBuf,
    generation_dir: PathBuf,
    mode: BundlePublishMode,
    published: bool,
}

impl BundleStaging {
    fn create(root: &Path, generation: &str) -> Result<Self, TransferError> {
        validate_generation(generation)?;
        let destination = root.join(SIDECAR_FILENAME);
        let existing = match fs::symlink_metadata(&destination) {
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(TransferError::Io(format!(
                    "{}: {error}",
                    destination.display()
                )));
            }
        };
        let (bundle_dir, mode, old_generation) = match existing {
            Some(metadata) if metadata.is_dir() && !metadata_is_reparse(&metadata) => {
                let old_generation = read_existing_generation(&destination);
                (
                    destination.clone(),
                    BundlePublishMode::ExistingDirectory,
                    old_generation,
                )
            }
            Some(metadata) if metadata.is_file() && !metadata_is_reparse(&metadata) => (
                root.join(format!(
                    ".{SIDECAR_FILENAME}.{}.tmp",
                    uuid::Uuid::new_v4().simple()
                )),
                BundlePublishMode::NewBundle,
                None,
            ),
            Some(_) => {
                return Err(TransferError::Invalid(format!(
                    "sidecarが通常のファイルまたはフォルダではありません: {}",
                    destination.display()
                )));
            }
            None => (
                root.join(format!(
                    ".{SIDECAR_FILENAME}.{}.tmp",
                    uuid::Uuid::new_v4().simple()
                )),
                BundlePublishMode::NewBundle,
                None,
            ),
        };

        if matches!(mode, BundlePublishMode::NewBundle) {
            fs::create_dir(&bundle_dir)
                .map_err(|error| TransferError::Io(format!("{}: {error}", bundle_dir.display())))?;
        } else {
            ensure_plain_directory(&bundle_dir)?;
            let manifest_path = bundle_dir.join(BUNDLE_MANIFEST_FILENAME);
            match fs::symlink_metadata(&manifest_path) {
                Ok(_) => ensure_plain_file(&manifest_path)?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(TransferError::Io(format!(
                        "{}: {error}",
                        manifest_path.display()
                    )));
                }
            }
        }
        let generations_dir = bundle_dir.join(GENERATIONS_DIRNAME);
        match fs::symlink_metadata(&generations_dir) {
            Ok(_) => ensure_plain_directory(&generations_dir)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&generations_dir).map_err(|error| {
                    TransferError::Io(format!("{}: {error}", generations_dir.display()))
                })?;
            }
            Err(error) => {
                return Err(TransferError::Io(format!(
                    "{}: {error}",
                    generations_dir.display()
                )));
            }
        }
        // 前回crashでpointer公開前に残ったgenerationは、現在のmanifestが指す
        // generationだけを保護して次回export開始時にbest-effort回収する。
        if matches!(mode, BundlePublishMode::ExistingDirectory)
            && let Some(active) = old_generation.as_deref()
        {
            cleanup_bundle_generations(&bundle_dir, active);
        }
        let generation_dir = bundle_generation_dir(&bundle_dir, generation);
        fs::create_dir(&generation_dir)
            .map_err(|error| TransferError::Io(format!("{}: {error}", generation_dir.display())))?;
        let shards_dir = generation_dir.join(SHARDS_DIRNAME);
        fs::create_dir(&shards_dir)
            .map_err(|error| TransferError::Io(format!("{}: {error}", shards_dir.display())))?;
        Ok(Self {
            destination,
            bundle_dir,
            generation_dir,
            mode,
            published: false,
        })
    }

    fn shards_dir(&self) -> PathBuf {
        self.generation_dir.join(SHARDS_DIRNAME)
    }

    fn publish(
        &mut self,
        manifest: &BundleManifest,
        cancel: &AtomicBool,
    ) -> Result<(), TransferError> {
        write_bundle_manifest_atomic(&self.bundle_dir, manifest, cancel)?;
        match self.mode {
            BundlePublishMode::ExistingDirectory => {
                self.published = true;
            }
            BundlePublishMode::NewBundle => {
                let backup = self.destination.with_file_name(format!(
                    ".{SIDECAR_FILENAME}.{}.old.tmp",
                    uuid::Uuid::new_v4().simple()
                ));
                let had_previous = self.destination.exists();
                if had_previous {
                    fs::rename(&self.destination, &backup).map_err(|error| {
                        TransferError::Io(format!("{}: {error}", self.destination.display()))
                    })?;
                }
                if let Err(error) = fs::rename(&self.bundle_dir, &self.destination) {
                    if had_previous {
                        let _ = fs::rename(&backup, &self.destination);
                    }
                    return Err(TransferError::Io(format!(
                        "{}: {error}",
                        self.destination.display()
                    )));
                }
                self.published = true;
                if had_previous {
                    let _ = fs::remove_file(&backup);
                }
            }
        }
        crate::sidecar::clear_hidden_system_preserving_other_attributes(&self.destination);
        cleanup_bundle_generations(&self.destination, self.generation_name());
        Ok(())
    }

    fn generation_name(&self) -> &str {
        self.generation_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
    }

    fn abort(&mut self) {
        if self.published {
            return;
        }
        let target = match self.mode {
            BundlePublishMode::ExistingDirectory => &self.generation_dir,
            BundlePublishMode::NewBundle => &self.bundle_dir,
        };
        let _ = fs::remove_dir_all(target);
        self.published = true;
    }
}

fn cleanup_bundle_generations(bundle_dir: &Path, keep: &str) {
    if validate_generation(keep).is_err() {
        return;
    }
    let generations_dir = bundle_dir.join(GENERATIONS_DIRNAME);
    let Ok(entries) = fs::read_dir(&generations_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name == keep || validate_generation(&name).is_err() {
            continue;
        }
        let path = entry.path();
        let removable = fs::symlink_metadata(&path)
            .ok()
            .is_some_and(|metadata| metadata.is_dir() && !metadata_is_reparse(&metadata));
        if removable {
            let cleanup = (|| -> Result<(), String> {
                let shards = path.join(SHARDS_DIRNAME);
                crate::addon::reject_pack_links("metadata export", &path, &shards)
                    .map_err(crate::addon::PackScanError::message)?;
                let mut files = Vec::new();
                match fs::read_dir(&shards) {
                    Ok(entries) => {
                        for entry in entries {
                            let name = entry.map_err(|e| e.to_string())?.file_name();
                            if name
                                .to_str()
                                .and_then(|name| name.strip_suffix(".jsonl"))
                                .is_some_and(|name| {
                                    name.len() == 64
                                        && name.bytes().all(|byte| byte.is_ascii_hexdigit())
                                })
                            {
                                files.push(Path::new(SHARDS_DIRNAME).join(name));
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.to_string()),
                }
                crate::owned_files::remove_listed(
                    "metadata export",
                    &path,
                    &files,
                    &[SHARDS_DIRNAME.into()],
                )?;
                crate::owned_files::remove_empty_root("metadata export", &path);
                Ok(())
            })();
            if let Err(error) = cleanup {
                crate::logger::log(format!(
                    "metadata export: unpublished generation cleanup failed {}: {error}",
                    path.display()
                ));
            }
        }
    }
}

impl Drop for BundleStaging {
    fn drop(&mut self) {
        self.abort();
    }
}

fn write_bundle_manifest_atomic(
    bundle_dir: &Path,
    manifest: &BundleManifest,
    cancel: &AtomicBool,
) -> Result<(), TransferError> {
    let destination = bundle_dir.join(BUNDLE_MANIFEST_FILENAME);
    let temp = bundle_dir.join(format!(
        ".{BUNDLE_MANIFEST_FILENAME}.{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let result = (|| {
        let file = File::create(&temp)
            .map_err(|error| TransferError::Io(format!("{}: {error}", temp.display())))?;
        let mut writer = BufWriter::new(file);
        {
            let mut cancel_writer = CancelWriter {
                inner: &mut writer,
                cancel,
                written: 0,
                max_bytes: MAX_MANIFEST_BYTES,
            };
            serde_json::to_writer_pretty(&mut cancel_writer, manifest).map_err(|error| {
                if cancel.load(Ordering::Relaxed) {
                    TransferError::Cancelled
                } else {
                    TransferError::Io(error.to_string())
                }
            })?;
        }
        writer
            .flush()
            .map_err(|error| TransferError::Io(error.to_string()))?;
        writer
            .get_ref()
            .sync_all()
            .map_err(|error| TransferError::Io(error.to_string()))?;
        check_cancel(cancel)?;
        replace_file_atomic(&temp, &destination)
            .map_err(|error| TransferError::Io(format!("{}: {error}", destination.display())))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn write_json_line<T: Serialize, W: Write>(
    writer: &mut W,
    value: &T,
    cancel: &AtomicBool,
    max_bytes: u64,
) -> Result<(), TransferError> {
    let mut cancel_writer = CancelWriter {
        inner: writer,
        cancel,
        written: 0,
        max_bytes,
    };
    serde_json::to_writer(&mut cancel_writer, value).map_err(|error| {
        if cancel.load(Ordering::Relaxed) {
            TransferError::Cancelled
        } else {
            TransferError::Io(error.to_string())
        }
    })?;
    cancel_writer.write_all(b"\n").map_err(|error| {
        if cancel.load(Ordering::Relaxed) {
            TransferError::Cancelled
        } else {
            TransferError::Io(error.to_string())
        }
    })
}

fn bundle_generation_dir(bundle_dir: &Path, generation: &str) -> PathBuf {
    bundle_dir.join(GENERATIONS_DIRNAME).join(generation)
}

fn shard_filename(folder: &str) -> String {
    let identity = folder.to_lowercase();
    format!(
        "{:x}.{SHARD_EXTENSION}",
        Sha256::digest(identity.as_bytes())
    )
}

fn validate_generation(value: &str) -> Result<(), TransferError> {
    if value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(TransferError::Invalid(
            "generation識別子が不正です".to_string(),
        ))
    }
}

fn read_existing_generation(bundle_dir: &Path) -> Option<String> {
    let path = bundle_dir.join(BUNDLE_MANIFEST_FILENAME);
    ensure_plain_file(&path).ok()?;
    let metadata = fs::metadata(&path).ok()?;
    if metadata.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    let manifest: BundleManifest =
        serde_json::from_reader(BufReader::new(File::open(path).ok()?)).ok()?;
    validate_bundle_manifest(&manifest).ok()?;
    Some(manifest.generation)
}

fn ensure_plain_directory(path: &Path) -> Result<(), TransferError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?;
    if metadata.is_dir() && !metadata_is_reparse(&metadata) {
        Ok(())
    } else {
        Err(TransferError::Invalid(format!(
            "通常のフォルダではありません: {}",
            path.display()
        )))
    }
}

fn ensure_plain_file(path: &Path) -> Result<(), TransferError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?;
    if metadata.is_file() && !metadata_is_reparse(&metadata) {
        Ok(())
    } else {
        Err(TransferError::Invalid(format!(
            "通常のファイルではありません: {}",
            path.display()
        )))
    }
}

#[cfg(windows)]
fn metadata_is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn metadata_is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

#[cfg(test)]
fn write_manifest_atomic(
    root: &Path,
    manifest: &Manifest,
    cancel: &AtomicBool,
) -> Result<(), TransferError> {
    validate_manifest(manifest)?;
    let generation = uuid::Uuid::new_v4().simple().to_string();
    let mut staging = BundleStaging::create(root, &generation)?;
    let shards_dir = staging.shards_dir();
    let mut by_folder: HashMap<String, Vec<&PortableEntry>> = HashMap::new();
    for entry in &manifest.entries {
        let folder = if entry.path == "." {
            ".".to_string()
        } else {
            entry
                .path
                .rsplit_once('/')
                .map_or_else(|| ".".to_string(), |(parent, _)| parent.to_string())
        };
        by_folder.entry(folder).or_default().push(entry);
    }
    by_folder.entry(".".to_string()).or_default();
    let mut folders = by_folder.into_iter().collect::<Vec<_>>();
    folders.sort_by(|a, b| a.0.cmp(&b.0));
    for (folder, mut entries) in folders {
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        let path = shards_dir.join(shard_filename(&folder));
        let mut writer = BufWriter::new(
            File::options()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|error| TransferError::Io(format!("{}: {error}", path.display())))?,
        );
        write_json_line(
            &mut writer,
            &ShardHeader {
                format: SHARD_FORMAT_NAME.to_string(),
                version: FORMAT_VERSION,
                generation: generation.clone(),
                folder,
            },
            cancel,
            MAX_SHARD_HEADER_BYTES,
        )?;
        for entry in entries {
            write_json_line(&mut writer, entry, cancel, MAX_RECORD_BYTES)?;
        }
        writer
            .flush()
            .map_err(|error| TransferError::Io(error.to_string()))?;
    }
    let bundle_manifest = BundleManifest {
        format: FORMAT_NAME.to_string(),
        version: FORMAT_VERSION,
        generation,
        exported_at_ms: manifest.exported_at_ms,
        recursive: manifest.recursive,
        sections: manifest.sections,
        shard_count: folders_len_for_manifest(&manifest.entries),
        entry_count: manifest.entries.len() as u64,
    };
    staging.publish(&bundle_manifest, cancel)
}

#[cfg(test)]
fn folders_len_for_manifest(entries: &[PortableEntry]) -> u64 {
    let mut folders = HashSet::from([".".to_string()]);
    for entry in entries {
        if let Some((parent, _)) = entry.path.rsplit_once('/') {
            folders.insert(parent.to_lowercase());
        }
    }
    folders.len() as u64
}

#[cfg(test)]
fn read_manifest(root: &Path, cancel: &AtomicBool) -> Result<Manifest, TransferError> {
    let bundle = read_bundle_manifest(root, cancel)?;
    let mut entries = Vec::new();
    visit_bundle_entries(root, &bundle, cancel, |entry, _, _record_bytes| {
        entries.push(entry.clone());
        Ok(())
    })?;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Manifest {
        format: bundle.format,
        version: bundle.version,
        exported_at_ms: bundle.exported_at_ms,
        recursive: bundle.recursive,
        sections: bundle.sections,
        entries,
    })
}

#[cfg(windows)]
fn replace_file_atomic(temp: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::PCWSTR;

    let temp_wide: Vec<u16> = temp.as_os_str().encode_wide().chain([0]).collect();
    let destination_wide: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        MoveFileExW(
            PCWSTR(temp_wide.as_ptr()),
            PCWSTR(destination_wide.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| std::io::Error::other(error.to_string()))
}

#[cfg(not(windows))]
fn replace_file_atomic(temp: &Path, destination: &Path) -> std::io::Result<()> {
    fs::rename(temp, destination)
}

fn relative_string(root: &Path, path: &Path) -> Result<String, TransferError> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| TransferError::Invalid(format!("対象外のパスです: {}", path.display())))?;
    let mut parts = Vec::new();
    for component in relative.components() {
        let Component::Normal(value) = component else {
            return Err(TransferError::Invalid(format!(
                "相対パスへ変換できません: {}",
                path.display()
            )));
        };
        let Some(value) = value.to_str() else {
            return Err(TransferError::Invalid(format!(
                "Unicodeで表せないファイル名です: {}",
                path.display()
            )));
        };
        parts.push(value);
    }
    Ok(parts.join("/"))
}

fn is_temp_sidecar_name(name: &std::ffi::OsStr) -> bool {
    crate::fs_entry::is_internal_app_entry_name(name)
        && !name
            .to_string_lossy()
            .eq_ignore_ascii_case(SIDECAR_FILENAME)
}

fn is_sidecar_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.eq_ignore_ascii_case(SIDECAR_FILENAME))
}

fn is_automatic_sidecar_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.eq_ignore_ascii_case(crate::sidecar::SIDECAR_FILENAME))
}

fn rating_kind_name(value: i64) -> Option<&'static str> {
    match value {
        0 => Some("image"),
        1 => Some("video"),
        2 => Some("folder"),
        3 => Some("zip_file"),
        4 => Some("pdf_file"),
        5 => Some("convertible_archive"),
        6 => Some("zip_image"),
        7 => Some("pdf_page"),
        8 => Some("zip_dir"),
        9 => Some("audio"),
        _ => None,
    }
}

fn rating_kind_value(value: &str) -> Option<i64> {
    match value {
        "image" => Some(0),
        "video" => Some(1),
        "folder" => Some(2),
        "zip_file" => Some(3),
        "pdf_file" => Some(4),
        "convertible_archive" => Some(5),
        "zip_image" => Some(6),
        "pdf_page" => Some(7),
        "zip_dir" => Some(8),
        "audio" => Some(9),
        _ => None,
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), TransferError> {
    if cancel.load(Ordering::Relaxed) {
        Err(TransferError::Cancelled)
    } else {
        Ok(())
    }
}

fn system_time_ms(value: SystemTime) -> Option<i64> {
    value
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
}

fn now_ms() -> i64 {
    system_time_ms(SystemTime::now()).unwrap_or(0)
}

fn db_error(error: rusqlite::Error) -> TransferError {
    TransferError::Database(error.to_string())
}

fn invalid_db_value(
    column: usize,
    value_type: rusqlite::types::Type,
    message: String,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        value_type,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            message,
        )),
    )
}

struct CancelReader<'a, R> {
    inner: R,
    cancel: &'a AtomicBool,
}

impl<R: Read> Read for CancelReader<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "metadata transfer cancelled",
            ));
        }
        self.inner.read(buffer)
    }
}

struct CancelWriter<'a, W> {
    inner: W,
    cancel: &'a AtomicBool,
    written: u64,
    max_bytes: u64,
}

impl<W: Write> Write for CancelWriter<'_, W> {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "metadata transfer cancelled",
            ));
        }
        let requested = u64::try_from(buffer.len()).unwrap_or(u64::MAX);
        if self.written.saturating_add(requested) > self.max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "metadata sidecar exceeds {} MiB",
                    self.max_bytes / 1024 / 1024
                ),
            ));
        }
        let written = self.inner.write(buffer)?;
        self.written = self
            .written
            .saturating_add(u64::try_from(written).unwrap_or(u64::MAX));
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn view_trim_packages_share_versioned_codec_and_preserve_nested_markers() {
        use super::*;
        use crate::view_trim::{
            ViewTrimBookPreference, ViewTrimBookSettings, ViewTrimBookState, ViewTrimMargins,
        };
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("ATTACH DATABASE ':memory:' AS view_trim;
            CREATE TABLE view_trim.view_trim_books(book_key TEXT PRIMARY KEY,state_json TEXT NOT NULL,updated_at INTEGER);").unwrap();
        let settings = ViewTrimBookSettings {
            enabled: true,
            single: ViewTrimMargins {
                left: 0.09,
                ..Default::default()
            },
            ..Default::default()
        };
        for preference in [
            ViewTrimBookPreference::FollowGlobal,
            ViewTrimBookPreference::None,
            ViewTrimBookPreference::Auto,
            ViewTrimBookPreference::Manual,
        ] {
            let state = ViewTrimBookState {
                preference,
                book_settings: settings,
            };
            let package = PortableContainerState {
                view_trim: Some(state),
                ..Default::default()
            };
            let json = serde_json::to_string(&package).unwrap();
            assert!(json.contains("\"version\":2"));
            let restored: PortableContainerState = serde_json::from_str(&json).unwrap();
            validate_container_state(&restored, "book.zip").unwrap();
            // Explicit import replaces even an unreadable destination row.
            conn.execute(
                "INSERT OR REPLACE INTO view_trim.view_trim_books VALUES('book.zip','invalid',0)",
                [],
            )
            .unwrap();
            insert_container_state(&conn, "book.zip", false, &restored).unwrap();
            let stored: String = conn
                .query_row(
                    "SELECT state_json FROM view_trim.view_trim_books WHERE book_key='book.zip'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                serde_json::from_str::<ViewTrimBookState>(&stored).unwrap(),
                state
            );
        }
        let marker = PortableContainerState {
            view_trim: Some(ViewTrimBookState::default()),
            ..Default::default()
        };
        let marker: PortableContainerState =
            serde_json::from_slice(&serde_json::to_vec(&marker).unwrap()).unwrap();
        insert_container_state(&conn, "book.zip/nested", true, &marker).unwrap();
        let stored: String = conn
            .query_row(
                "SELECT state_json FROM view_trim.view_trim_books WHERE book_key='book.zip/nested'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<ViewTrimBookState>(&stored).unwrap(),
            ViewTrimBookState::default()
        );
        insert_container_state(&conn, "book.zip", false, &marker).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM view_trim.view_trim_books WHERE book_key='book.zip'",
                [],
                |r| r.get::<_, usize>(0)
            )
            .unwrap(),
            0
        );

        for (mode, expected) in [
            ("none", ViewTrimBookPreference::None),
            ("auto", ViewTrimBookPreference::Auto),
            ("book", ViewTrimBookPreference::Manual),
        ] {
            let json =
                serde_json::json!({"view_trim":{"apply_mode":mode,"book_settings":settings}});
            let old_package: PortableContainerState = serde_json::from_value(json).unwrap();
            assert_eq!(old_package.view_trim.unwrap().preference, expected);
            insert_container_state(&conn, "book.zip", false, &old_package).unwrap();
            let stored: String = conn
                .query_row(
                    "SELECT state_json FROM view_trim.view_trim_books WHERE book_key='book.zip'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&stored).unwrap()["version"],
                2
            );
            assert_eq!(
                serde_json::from_str::<ViewTrimBookState>(&stored)
                    .unwrap()
                    .book_settings,
                settings
            );
        }
        for invalid in [
            serde_json::json!({"version":3,"preference":"auto"}),
            serde_json::json!({"version":2,"apply_mode":"auto"}),
        ] {
            assert!(
                serde_json::from_value::<PortableContainerState>(
                    serde_json::json!({"view_trim":invalid})
                )
                .is_err()
            );
        }
    }

    #[test]
    fn composition_view_mode_transfer_preserves_exact_codec_and_dormant_binding() {
        use super::*;
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("ATTACH DATABASE ':memory:' AS spread;
            CREATE TABLE spread.spreads(path TEXT PRIMARY KEY,mode INTEGER,flow INTEGER,direction INTEGER);").unwrap();
        let mut modes = (0..=7).collect::<Vec<_>>();
        for class in 1..=3 {
            for binding in (0..=7).chain(std::iter::once(255)) {
                for explicit_flow in [0, 8192] {
                    modes.push(4096 | explicit_flow | (class << 8) | binding);
                }
            }
        }
        for mode in modes {
            let source = PortableContainerState {
                spread: Some(PortableSpreadState {
                    mode,
                    flow: 2,
                    direction: 1,
                }),
                ..Default::default()
            };
            let json = serde_json::to_vec(&source).unwrap();
            let restored: PortableContainerState = serde_json::from_slice(&json).unwrap();
            validate_container_state(&restored, "book.pdf").unwrap();
            let key = format!("book-{mode}.pdf");
            insert_container_state(&conn, &key, false, &restored).unwrap();
            let stored: (i32, i32, i32) = conn
                .query_row(
                    "SELECT mode,flow,direction FROM spread.spreads WHERE path=?1",
                    [&key],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(stored, (mode, 2, 1));
        }
        for mode in [-1, 8, 4096, 4096 | 256 | 8, 4096 | 256 | 16384, 8192 | 256] {
            let state = PortableContainerState {
                spread: Some(PortableSpreadState {
                    mode,
                    flow: 0,
                    direction: 0,
                }),
                ..Default::default()
            };
            assert!(
                validate_container_state(&state, "book.pdf").is_err(),
                "accepted invalid mode {mode}"
            );
        }
    }

    use super::*;

    #[test]
    fn epub_transfer_uses_paged_book_metadata_kind() {
        assert_eq!(
            portable_media_kind(Path::new("book.EPUB"), PortableEntryKind::File),
            PortableMediaKind::Pdf
        );
        assert_eq!(
            portable_media_kind(Path::new("book.pdf"), PortableEntryKind::File),
            PortableMediaKind::Pdf
        );
    }

    fn no_progress(_: TransferProgress) {}

    fn shift_family(
        coverage: crate::book_scope::BookScopeCoverage,
        scopes: &[(&str, &str)],
    ) -> PortableSpreadShiftFamily {
        PortableSpreadShiftFamily {
            coverage,
            scopes: scopes
                .iter()
                .map(|(prefix, member)| PortableSpreadShiftScope {
                    scope_prefix: (*prefix).into(),
                    anchor_ref: crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(
                        (*member).into(),
                    ),
                })
                .collect(),
        }
    }

    fn set_shift(data_dir: &Path, root: &Path, prefix: &str, member: &str) {
        let key = crate::book_scope::BookScopeKey::new(root, prefix)
            .unwrap()
            .storage_key();
        let value = serde_json::to_string(&crate::spread_shift::SpreadShiftPageRef::ArchiveEntry(
            member.into(),
        ))
        .unwrap();
        Connection::open(data_dir.join("spread_shift.db"))
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO spread_shifts (path, anchor_ref) VALUES (?1, ?2)",
                params![key, value],
            )
            .unwrap();
    }

    #[test]
    fn spread_shift_image_folder_with_archive_extension_has_no_file_observation() {
        let family = PortableSpreadShiftFamily {
            coverage: crate::book_scope::BookScopeCoverage::Root,
            scopes: vec![PortableSpreadShiftScope {
                scope_prefix: String::new(),
                anchor_ref: crate::spread_shift::SpreadShiftPageRef::RelativePath(
                    "page.jpg".into(),
                ),
            }],
        };
        let changes =
            spread_shift_family_changes(Path::new("C:/books/folder.zip"), &family, &HashMap::new())
                .unwrap();
        assert_eq!(changes.additions, 1);
        assert!(changes.observation_roots.is_empty());
    }

    #[test]
    fn spread_shift_nonempty_family_removes_omitted_scope_and_preserves_adjacent_roots() {
        let temp = tempfile::TempDir::new().unwrap();
        init_data_dir(temp.path());
        let root = Path::new("C:/books/a%_book.zip");
        set_shift(temp.path(), root, "", "old.jpg");
        set_shift(temp.path(), root, "chapter", "chapter/old.jpg");
        set_shift(
            temp.path(),
            Path::new("C:/books/a%_book.zip2"),
            "chapter",
            "chapter/other.jpg",
        );
        let conn = open_import_connection(temp.path()).unwrap();
        conn.execute_batch("BEGIN; SAVEPOINT item").unwrap();
        let family = shift_family(
            crate::book_scope::BookScopeCoverage::Family,
            &[("", "new.jpg")],
        );
        let changes = apply_spread_shift_family(&conn, root, &family).unwrap();
        assert_eq!(
            (changes.additions, changes.replacements, changes.removals),
            (0, 1, 1)
        );
        assert_eq!(
            changes.observation_roots,
            BTreeSet::from([root.to_path_buf()])
        );
        assert_eq!(
            read_spread_shift_family(&conn, "spread_shift.spread_shifts", root, &family.coverage)
                .unwrap()
                .len(),
            1
        );
        // Item failure restores both the replaced root and omitted chapter.
        conn.execute_batch("ROLLBACK TO item; RELEASE item; COMMIT")
            .unwrap();
        let original = read_spread_shift_family_at(temp.path(), root, &family.coverage).unwrap();
        assert_eq!(original.len(), 2);
        assert_eq!(
            original[""],
            crate::spread_shift::SpreadShiftPageRef::ArchiveEntry("old.jpg".into())
        );
        assert_eq!(
            read_spread_shift_family_at(
                temp.path(),
                Path::new("C:/books/a%_book.zip2"),
                &family.coverage
            )
            .unwrap()
            .len(),
            1
        );
    }

    #[test]
    fn spread_shift_explicit_coverage_preserves_nested_outside_and_empty_clears_without_observation()
     {
        let temp = tempfile::TempDir::new().unwrap();
        init_data_dir(temp.path());
        let root = Path::new("D:/book.zip");
        set_shift(temp.path(), root, "chapter", "chapter/one.jpg");
        set_shift(
            temp.path(),
            root,
            "chapter/inner.zip",
            "chapter/inner.zip/one.jpg",
        );
        let conn = open_import_connection(temp.path()).unwrap();
        conn.execute_batch("BEGIN").unwrap();
        let family = shift_family(
            crate::book_scope::BookScopeCoverage::Prefixes(vec!["chapter".into()]),
            &[],
        );
        let changes = apply_spread_shift_family(&conn, root, &family).unwrap();
        assert_eq!(changes.removals, 1);
        assert!(changes.observation_roots.is_empty());
        conn.execute_batch("COMMIT").unwrap();
        let remaining = read_spread_shift_family_at(
            temp.path(),
            root,
            &crate::book_scope::BookScopeCoverage::Family,
        )
        .unwrap();
        assert_eq!(remaining.len(), 1);
        assert!(remaining.contains_key("chapter/inner.zip"));
    }

    #[test]
    fn spread_shift_family_rejects_unsafe_duplicate_outside_and_wrong_page_kind() {
        for family in [
            shift_family(
                crate::book_scope::BookScopeCoverage::Family,
                &[("../chapter", "a.jpg")],
            ),
            shift_family(
                crate::book_scope::BookScopeCoverage::Family,
                &[("chapter", "chapter/a.jpg"), ("chapter", "chapter/b.jpg")],
            ),
            shift_family(
                crate::book_scope::BookScopeCoverage::Root,
                &[("chapter", "chapter/a.jpg")],
            ),
            shift_family(
                crate::book_scope::BookScopeCoverage::Family,
                &[("chapter", "another/a.jpg")],
            ),
            shift_family(
                crate::book_scope::BookScopeCoverage::Family,
                &[("chapter", "chapter/../a.jpg")],
            ),
        ] {
            assert!(validate_spread_shift_family(&family, PortableMediaKind::Zip).is_err());
        }
        let family = shift_family(
            crate::book_scope::BookScopeCoverage::Family,
            &[("chapter/inner.zip", "chapter/inner.zip/cover.jpg")],
        );
        validate_spread_shift_family(&family, PortableMediaKind::Zip).unwrap();
        assert!(validate_spread_shift_family(&family, PortableMediaKind::Pdf).is_err());
    }

    #[test]
    fn spread_shift_import_cancel_commits_captured_roots_and_same_value_has_no_observation() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        for name in ["one.zip", "two.zip"] {
            fs::write(source.join(name), b"same").unwrap();
            fs::copy(source.join(name), destination.join(name)).unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        for name in ["one.zip", "two.zip"] {
            set_shift(
                &source_data,
                &source.join(name),
                "chapter",
                "chapter/page.jpg",
            );
        }
        let cancel = AtomicBool::new(false);
        assert_eq!(
            export_at(&source_data, &source, false, &cancel, no_progress)
                .unwrap()
                .spread_shifts,
            2
        );
        copy_sidecar_bundle(&source, &destination);
        let preview =
            inspect_import_with_data_at(&destination_data, &destination, &cancel, no_progress)
                .unwrap();
        assert_eq!(preview.spread_shift_additions, 2);
        let mut captured = None;
        let summary = import_at(&destination_data, &destination, &cancel, |progress| {
            if progress.phase == TransferPhase::Importing && progress.processed == 2 {
                captured = progress.current_path.clone();
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
        assert!(summary.cancelled);
        assert_eq!(summary.committed.spread_shift_additions, 1);
        let changed_root = destination.join(captured.unwrap());
        assert_eq!(
            summary.committed.spread_shift_observation_roots,
            BTreeSet::from([changed_root.clone()])
        );
        assert_eq!(
            summary.committed.spread_shift_scopes,
            BTreeSet::from([
                crate::book_scope::BookScopeKey::new(&changed_root, "chapter")
                    .unwrap()
                    .storage_key()
            ])
        );
        cancel.store(false, Ordering::Relaxed);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.committed.spread_shift_additions, 1);
        assert_eq!(summary.committed.spread_shift_replacements, 0);
        assert!(
            !summary
                .committed
                .spread_shift_observation_roots
                .contains(&changed_root)
        );
        let noop = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert!(noop.committed.spread_shift_scopes.is_empty());
        assert!(noop.committed.spread_shift_observation_roots.is_empty());
        fs::remove_file(&changed_root).unwrap();
        let skipped = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(skipped.skipped_missing, 1);
        assert!(skipped.committed.spread_shift_scopes.is_empty());
        assert!(skipped.committed.spread_shift_observation_roots.is_empty());
    }

    #[test]
    fn spread_shift_failed_item_rolls_back_coverage_delete_and_publishes_no_roots() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("book.zip"), b"same").unwrap();
        fs::copy(source.join("book.zip"), destination.join("book.zip")).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_shift(&source_data, &source.join("book.zip"), "", "new.jpg");
        set_shift(
            &destination_data,
            &destination.join("book.zip"),
            "chapter",
            "chapter/old.jpg",
        );
        Connection::open(destination_data.join("spread_shift.db")).unwrap().execute_batch(
            "CREATE TRIGGER refuse_shift_insert BEFORE INSERT ON spread_shifts BEGIN SELECT RAISE(ABORT, 'fixture rejection'); END;"
        ).unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 1);
        assert!(summary.committed.spread_shift_observation_roots.is_empty());
        assert!(summary.committed.spread_shift_scopes.is_empty());
        let retained = read_spread_shift_family_at(
            &destination_data,
            &destination.join("book.zip"),
            &crate::book_scope::BookScopeCoverage::Family,
        )
        .unwrap();
        assert_eq!(retained.len(), 1);
        assert!(retained.contains_key("chapter"));
    }

    #[test]
    fn spread_shift_absent_field_preserves_values_for_all_legacy_versions() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("book.zip"), b"same").unwrap();
        init_data_dir(&data);
        set_shift(&data, &root.join("book.zip"), "chapter", "chapter/old.jpg");
        let cancel = AtomicBool::new(false);
        export_at(&data, &root, false, &cancel, no_progress).unwrap();
        rewrite_root_shard_entries(&root, &cancel, |entry| entry.spread_shift_family = None);
        for version in [7, 8, 9] {
            let mut manifest = read_bundle_manifest(&root, &cancel).unwrap();
            manifest.version = version;
            manifest.sections.spread_shift = false;
            let bundle = root.join(SIDECAR_FILENAME);
            fs::write(
                bundle.join(BUNDLE_MANIFEST_FILENAME),
                serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
            let shard_path = bundle_generation_dir(&bundle, &manifest.generation)
                .join(SHARDS_DIRNAME)
                .join(shard_filename("."));
            let contents = fs::read_to_string(&shard_path).unwrap();
            let mut lines = contents.lines();
            let mut header: ShardHeader = serde_json::from_str(lines.next().unwrap()).unwrap();
            header.version = version;
            let rewritten = format!(
                "{}\n{}\n",
                serde_json::to_string(&header).unwrap(),
                lines.collect::<Vec<_>>().join("\n")
            );
            fs::write(&shard_path, rewritten).unwrap();
            let summary = import_at(&data, &root, &cancel, no_progress).unwrap();
            assert!(summary.committed.spread_shift_scopes.is_empty());
            assert_eq!(
                read_spread_shift_family_at(
                    &data,
                    &root.join("book.zip"),
                    &crate::book_scope::BookScopeCoverage::Family
                )
                .unwrap()
                .len(),
                1
            );
        }
    }

    #[cfg(windows)]
    fn bundle_file_attributes(root: &Path) -> u32 {
        use std::os::windows::fs::MetadataExt;
        fs::metadata(root.join(SIDECAR_FILENAME))
            .unwrap()
            .file_attributes()
    }

    #[cfg(windows)]
    fn hidden_system_attribute_mask() -> u32 {
        use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
        FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0
    }

    #[cfg(windows)]
    #[test]
    fn new_export_publishes_bundle_without_hidden_or_system_attributes() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        init_data_dir(&data);

        export_at(&data, &root, false, &AtomicBool::new(false), no_progress).unwrap();

        assert_eq!(
            bundle_file_attributes(&root) & hidden_system_attribute_mask(),
            0
        );
    }

    #[cfg(windows)]
    #[test]
    fn reexport_clears_hidden_and_system_from_existing_bundle() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        init_data_dir(&data);
        let cancel = AtomicBool::new(false);
        export_at(&data, &root, false, &cancel, no_progress).unwrap();
        crate::sidecar::mark_hidden_system(&root.join(SIDECAR_FILENAME));
        assert_eq!(
            bundle_file_attributes(&root) & hidden_system_attribute_mask(),
            hidden_system_attribute_mask()
        );

        export_at(&data, &root, false, &cancel, no_progress).unwrap();

        assert_eq!(
            bundle_file_attributes(&root) & hidden_system_attribute_mask(),
            0
        );
    }

    #[test]
    fn page_state_validation_accepts_source_pixel_crop_coordinates() {
        let state = PortablePageState {
            export_crop: Some(crate::export_crop::CropSettings {
                rect: crate::export_crop::CropRect {
                    min_x: 25.0,
                    min_y: 40.0,
                    max_x: 1_600.0,
                    max_y: 900.0,
                },
                aspect_mode: crate::export_crop::CropAspectMode::Ratio16x9,
                source_size: Some([2_000, 1_000]),
            }),
            ..PortablePageState::default()
        };

        validate_page_state(&state, "image.png")
            .expect("crop coordinates are stored in source-image pixels, not normalized 0..=1");
    }

    #[test]
    fn page_state_validation_rejects_unsafe_crop_coordinates() {
        for rect in [
            crate::export_crop::CropRect {
                min_x: f32::INFINITY,
                min_y: 0.0,
                max_x: 100.0,
                max_y: 100.0,
            },
            crate::export_crop::CropRect {
                min_x: -1.0,
                min_y: 0.0,
                max_x: 100.0,
                max_y: 100.0,
            },
            crate::export_crop::CropRect {
                min_x: 100.0,
                min_y: 0.0,
                max_x: 100.0,
                max_y: 100.0,
            },
        ] {
            let state = PortablePageState {
                export_crop: Some(crate::export_crop::CropSettings {
                    rect,
                    aspect_mode: crate::export_crop::CropAspectMode::Free,
                    source_size: None,
                }),
                ..PortablePageState::default()
            };
            assert!(validate_page_state(&state, "image.png").is_err());
        }
    }

    fn copy_sidecar_bundle(source_root: &Path, destination_root: &Path) {
        fn copy_directory(source: &Path, destination: &Path) {
            fs::create_dir(destination).unwrap();
            for entry in fs::read_dir(source).unwrap() {
                let entry = entry.unwrap();
                let source_path = entry.path();
                let destination_path = destination.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy_directory(&source_path, &destination_path);
                } else {
                    fs::copy(source_path, destination_path).unwrap();
                }
            }
        }

        copy_directory(
            &source_root.join(SIDECAR_FILENAME),
            &destination_root.join(SIDECAR_FILENAME),
        );
    }

    fn rewrite_root_shard_entries(
        root: &Path,
        cancel: &AtomicBool,
        mut rewrite: impl FnMut(&mut PortableEntry),
    ) {
        let manifest = read_bundle_manifest(root, cancel).unwrap();
        let shard = bundle_generation_dir(&root.join(SIDECAR_FILENAME), &manifest.generation)
            .join(SHARDS_DIRNAME)
            .join(shard_filename("."));
        let contents = fs::read_to_string(&shard).unwrap();
        let mut lines = contents.lines();
        let mut rewritten = String::new();
        rewritten.push_str(lines.next().unwrap());
        rewritten.push('\n');
        for line in lines {
            let mut entry: PortableEntry = serde_json::from_str(line).unwrap();
            rewrite(&mut entry);
            rewritten.push_str(&serde_json::to_string(&entry).unwrap());
            rewritten.push('\n');
        }
        fs::write(shard, rewritten).unwrap();
    }

    fn init_data_dir(path: &Path) {
        ensure_database_schemas(path).unwrap();
    }

    #[test]
    fn export_book_bookmarks_before_schema_initialization_is_empty() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let data = temp.path().join("data");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&data).unwrap();
        fs::write(source.join("page.jpg"), b"image fixture").unwrap();
        let writer = Connection::open(data.join("book_bookmarks.db")).unwrap();

        let summary =
            export_at(&data, &source, true, &AtomicBool::new(false), no_progress).unwrap();
        assert!(summary.entries > 0);
        assert_eq!(summary.book_bookmarks, 0);
        let tables: i64 = writer
            .query_row("SELECT COUNT(*) FROM sqlite_master", [], |row| row.get(0))
            .unwrap();
        assert_eq!(tables, 0);
    }

    #[test]
    fn section1675_inner_resume_transfer_excluded() {
        use crate::book_resume_db::{BookResumeDb, BookResumeWriter, PageIdentity};
        use crate::book_resume_key::BookResumeKey;
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        let source_book = source.join("book.zip");
        let destination_book = destination.join("book.zip");
        fs::write(&source_book, b"same archive fixture").unwrap();
        fs::write(&destination_book, b"same archive fixture").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        Connection::open(source_data.join("rating.db"))
            .unwrap()
            .execute(
                "INSERT INTO ratings (path,stars,rated_at_ms,source_path,kind)
                 VALUES (?1,4,1234,?2,?3)",
                params![
                    crate::path_key::normalize_keep_drive(&source_book),
                    source_book.to_string_lossy().as_ref(),
                    crate::rating_db::RatingItemKind::ZipFile.to_db(),
                ],
            )
            .unwrap();
        let source_inner = BookResumeKey::archive(&source_book, &["A".into()]).unwrap();
        let source_root = BookResumeKey::legacy(&source_book);
        let destination_root = BookResumeKey::legacy(&destination_book);
        let destination_inner = BookResumeKey::archive(&destination_book, &["A".into()]).unwrap();
        let destination_sibling = BookResumeKey::archive(&destination_book, &["B".into()]).unwrap();
        for (data, root, inner, book, page, entry) in [
            (
                &source_data,
                &source_root,
                &source_inner,
                &source_book,
                2,
                "A/003.jpg",
            ),
            (
                &destination_data,
                &destination_root,
                &destination_sibling,
                &destination_book,
                8,
                "B/009.jpg",
            ),
        ] {
            let writer = BookResumeWriter::spawn_at(data.join("book_resume.db")).unwrap();
            assert!(writer.record_key_identity(root, page + 40, None, None));
            assert!(writer.record_key_identity(
                inner,
                page,
                None,
                Some(PageIdentity::Archive {
                    container: crate::path_key::normalize_keep_drive(book),
                    entry_name: entry.into(),
                })
            ));
            // Drop drains the real typed writer before the export/import transaction.
            drop(writer);
        }
        let before = BookResumeDb::open_at(&destination_data.join("book_resume.db")).unwrap();
        let root_before = before.get_position_key(&destination_root).unwrap();
        let sibling_before = before.get_position_key(&destination_sibling).unwrap();
        assert_eq!(before.count(), 2);
        drop(before);
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        let manifest = read_manifest(&source, &cancel).unwrap();
        let wire = serde_json::to_string(&manifest).unwrap();
        assert!(!wire.contains("miv:zipbook:"));
        assert!(!wire.contains("book_resume"));
        copy_sidecar_bundle(&source, &destination);
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        assert_eq!(
            Connection::open(destination_data.join("rating.db"))
                .unwrap()
                .query_row(
                    "SELECT stars,kind FROM ratings WHERE path=?1",
                    [crate::path_key::normalize_keep_drive(&destination_book)],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                )
                .unwrap(),
            (4, crate::rating_db::RatingItemKind::ZipFile.to_db())
        );
        let after = BookResumeDb::open_at(&destination_data.join("book_resume.db")).unwrap();
        assert_eq!(after.count(), 2);
        assert_eq!(after.get_position_key(&destination_root), Some(root_before));
        assert_eq!(
            after.get_position_key(&destination_sibling),
            Some(sibling_before)
        );
        assert!(after.get_position_key(&destination_inner).is_none());
        assert!(after.get_position_key(&source_inner).is_none());
        let source_after = BookResumeDb::open_at(&source_data.join("book_resume.db")).unwrap();
        assert_eq!(source_after.count(), 2);
        assert_eq!(
            source_after.get_position_key(&source_inner).unwrap().page,
            2
        );
    }

    fn transfer_caption() -> PortableAiCaption {
        PortableAiCaption {
            rotation: 90,
            model_id: "test-model@revision".into(),
            prompt_version: 1,
            lang: "ja".into(),
            caption: "画像の説明".into(),
            visible_text: "画像内の文字".into(),
            keywords: vec!["検索語".into()],
            cover_ref: "chapter/cover.jpg".into(),
            // Deliberately different from the destination: import preserves the
            // generation signature rather than replacing it with current stat.
            mtime_ms: 123,
            size: 456,
            created_at: 789,
        }
    }

    fn set_transfer_caption(data: &Path, key: &str, status: &str, caption: &PortableAiCaption) {
        Connection::open(data.join("ai_caption.db"))
            .unwrap()
            .execute(
                "INSERT INTO captions (item_key, mtime_ms, size, model_id, prompt_version,
                    lang, caption, visible_text, keywords, cover_ref, status, created_at, rotation)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    key,
                    caption.mtime_ms,
                    caption.size,
                    caption.model_id,
                    caption.prompt_version,
                    caption.lang,
                    caption.caption,
                    caption.visible_text,
                    serde_json::to_string(&caption.keywords).unwrap(),
                    caption.cover_ref,
                    status,
                    caption.created_at,
                    caption.rotation,
                ],
            )
            .unwrap();
    }

    fn rewrite_transfer_version(root: &Path, version: u32) {
        let cancel = AtomicBool::new(false);
        let mut manifest = read_bundle_manifest(root, &cancel).unwrap();
        manifest.version = version;
        let bundle = root.join(SIDECAR_FILENAME);
        fs::write(
            bundle.join(BUNDLE_MANIFEST_FILENAME),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let shards = bundle_generation_dir(&bundle, &manifest.generation).join(SHARDS_DIRNAME);
        for shard in fs::read_dir(shards).unwrap() {
            let path = shard.unwrap().path();
            let contents = fs::read_to_string(&path).unwrap();
            let mut lines = contents.lines();
            let mut header: ShardHeader = serde_json::from_str(lines.next().unwrap()).unwrap();
            header.version = version;
            fs::write(
                path,
                format!(
                    "{}\n{}\n",
                    serde_json::to_string(&header).unwrap(),
                    lines.collect::<Vec<_>>().join("\n")
                ),
            )
            .unwrap();
        }
    }

    #[test]
    fn book_page_origins_are_excluded_from_metadata_export_and_import() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("images");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&root).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let page = root.join("0001_page.png");
        fs::write(&page, b"page bytes").unwrap();
        set_rating(&source_data, &page, 4);
        let key = crate::adjustment_db::normalize_path(&page);
        let source_origin = temp.path().join("PRIVATE-BOOK-ORIGIN-1345.zip");
        let destination_origin = temp.path().join("keep-destination.pdf");
        let save = |data: &Path, container: &Path, kind: &str, location: &str| {
            crate::book_page_origin::initialize_database_at(&data.join("book_page_origin.db"))
                .unwrap();
            let conn = Connection::open(data.join("book_page_origin.db")).unwrap();
            conn.execute(
                "INSERT INTO book_page_origins VALUES (?1, ?2, ?3, ?4)",
                params![key, container.to_string_lossy(), kind, location],
            )
            .unwrap();
        };
        save(
            &source_data,
            &source_origin,
            "archive_entry",
            "PRIVATE-ENTRY-1345.png",
        );
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &root, false, &cancel, no_progress).unwrap();
        let bundle = root.join(SIDECAR_FILENAME);
        let manifest = read_bundle_manifest(&root, &cancel).unwrap();
        let shards = bundle_generation_dir(&bundle, &manifest.generation).join(SHARDS_DIRNAME);
        for file in fs::read_dir(shards).unwrap() {
            let text = fs::read_to_string(file.unwrap().path()).unwrap();
            for private in [
                "PRIVATE-BOOK-ORIGIN-1345",
                "PRIVATE-ENTRY-1345",
                "book_page_origins",
            ] {
                assert!(
                    !text.contains(private),
                    "origin leaked into metadata: {private}"
                );
            }
        }
        let imported = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        assert!(!destination_data.join("book_page_origin.db").exists());
        save(&destination_data, &destination_origin, "document_page", "7");
        let repeated = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert_eq!(repeated.failed_entries, 0);
        for (data, expected) in [
            (
                &source_data,
                (
                    source_origin.to_string_lossy().into_owned(),
                    "archive_entry",
                    "PRIVATE-ENTRY-1345.png",
                ),
            ),
            (
                &destination_data,
                (
                    destination_origin.to_string_lossy().into_owned(),
                    "document_page",
                    "7",
                ),
            ),
        ] {
            let conn = Connection::open(data.join("book_page_origin.db")).unwrap();
            let rows: Vec<(String, String, String, String)> = conn.prepare(
                "SELECT page_key, container, kind, page FROM book_page_origins ORDER BY page_key")
                .unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .unwrap().collect::<Result<_, _>>().unwrap();
            assert_eq!(
                rows,
                vec![(
                    key.clone(),
                    expected.0,
                    expected.1.into(),
                    expected.2.into()
                )]
            );
        }
    }

    #[test]
    fn loop_animation_drafts_and_recipes_are_excluded_from_metadata_transfer() {
        use crate::loop_anim::store;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("images");
        fs::create_dir_all(&root).unwrap();
        let source_data = tmp.path().join("source");
        let destination = tmp.path().join("destination");
        init_data_dir(&source_data);
        init_data_dir(&destination);
        let output = root.join("animation.png");
        fs::write(&output, b"image bytes").unwrap();
        set_rating(&source_data, &output, 4);
        let doc = store::test_doc(&output);
        let key = crate::adjustment_db::normalize_path(&output);
        let recipe =
            store::test_recipe(store::test_doc(&tmp.path().join("private-loop-source.png")));
        store::save_draft(&source_data, &key, &doc).unwrap();
        store::save_recipe(&source_data, &output, &recipe).unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &root, false, &cancel, no_progress).unwrap();
        let bundle = root.join(SIDECAR_FILENAME);
        let manifest = read_bundle_manifest(&root, &cancel).unwrap();
        let shards = bundle_generation_dir(&bundle, &manifest.generation).join(SHARDS_DIRNAME);
        for file in fs::read_dir(shards).unwrap() {
            let text = fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!text.contains("private-loop-source.png"));
            assert!(!text.contains("loop_anim_drafts"));
            assert!(!text.contains("loop_anim_recipes"));
        }
        let imported = import_at(&destination, &root, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        assert!(!destination.join("loop_animation.db").exists());
        assert!(!imported.committed.store_mutations.loop_anim_index_stale());
        store::save_draft(&destination, &key, &doc).unwrap();
        store::save_recipe(&destination, &output, &recipe).unwrap();
        let repeated = import_at(&destination, &root, &cancel, no_progress).unwrap();
        assert_eq!(repeated.failed_entries, 0);
        assert!(!repeated.committed.store_mutations.loop_anim_index_stale());
        assert_eq!(
            store::read_draft(&destination, &key, doc.source.clone()).unwrap(),
            Some(doc)
        );
        assert_eq!(
            store::read_recipe(&destination, &output).unwrap(),
            Some(recipe)
        );
    }

    #[test]
    fn image_combine_recipes_are_excluded_from_metadata_export_and_import() {
        use crate::image_combine::store::{load_recipe, save_recipe};
        use crate::image_combine::{
            CombineFormat, CombineItemSpec, CombineOptions, CombineRecipe, CombineSourceRef,
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("images");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&root).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let output = root.join("joined.png");
        fs::write(&output, b"image bytes").unwrap();
        set_rating(&source_data, &output, 4);
        let recipe = CombineRecipe {
            v: 1,
            options: CombineOptions::default(),
            format: CombineFormat::Png,
            items: vec![CombineItemSpec {
                composition_identity: None,
                annotation_space: None,
                source: CombineSourceRef::File {
                    path: temp.path().join("private-input.png"),
                },
                label_override: Some("PRIVATE-COMBINE-LABEL-904".into()),
            }],
        };
        save_recipe(&source_data, &output, &recipe).unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &root, false, &cancel, no_progress).unwrap();
        let bundle = root.join(SIDECAR_FILENAME);
        let manifest = read_bundle_manifest(&root, &cancel).unwrap();
        let shards = bundle_generation_dir(&bundle, &manifest.generation).join(SHARDS_DIRNAME);
        for file in fs::read_dir(shards).unwrap() {
            let text = fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!text.contains("private-input.png"));
            assert!(!text.contains("PRIVATE-COMBINE-LABEL-904"));
            assert!(!text.contains("combine_recipes"));
        }
        let imported = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        assert!(!destination_data.join("combine.db").exists());
        assert!(load_recipe(&destination_data, &output).unwrap().is_none());
        let mut destination_recipe = recipe.clone();
        destination_recipe.items[0].label_override = Some("keep destination composition".into());
        save_recipe(&destination_data, &output, &destination_recipe).unwrap();
        let repeated = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert_eq!(repeated.failed_entries, 0);
        assert!(!repeated.committed.store_mutations.combine_index_stale());
        assert_eq!(
            load_recipe(&destination_data, &output).unwrap(),
            Some(destination_recipe)
        );
        assert_eq!(load_recipe(&source_data, &output).unwrap(), Some(recipe));
    }

    #[test]
    fn derived_text_export_skips_unpublished_schema_and_reads_published_rows() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        init_data_dir(&data);
        let path = root.join("voice.mp4");
        fs::write(&path, b"audio").unwrap();
        for filename in ["ai_caption.db", "transcript.db"] {
            fs::remove_file(data.join(filename)).unwrap();
            // 初回 open 後、DDL と user_version の公開 commit より前の状態。
            Connection::open(data.join(filename)).unwrap();
        }
        let cancel = AtomicBool::new(false);
        let before = export_at(&data, &root, false, &cancel, no_progress).unwrap();
        assert_eq!((before.ai_captions, before.transcripts), (0, 0));
        crate::ai_caption_db::CaptionDb::open_at(data.join("ai_caption.db")).unwrap();
        let key = crate::transcript_db::TranscriptDb::normalize_path(&path);
        set_transfer_caption(&data, &key, "ok", &transfer_caption());
        let db = crate::transcript_db::TranscriptDb::open_at(data.join("transcript.db")).unwrap();
        db.save(&crate::transcript_db::SaveRequest {
            item_path: path.clone(),
            signature: crate::transcript_db::FileSignature::from_metadata(
                &fs::metadata(&path).unwrap(),
            )
            .unwrap(),
            model_id: "test".into(),
            config_version: 1,
            lang: "ja".into(),
            result: crate::transcript_db::TranscriptResult::Ok {
                segments: vec![(0, 0, "言葉".into())],
                removed_counts: Default::default(),
                duration_ms: 0,
                audio_stream: 0,
            },
        })
        .unwrap();
        drop(db);
        let published = export_at(&data, &root, false, &cancel, no_progress).unwrap();
        assert_eq!((published.ai_captions, published.transcripts), (1, 1));
    }

    #[test]
    fn derived_text_export_rejects_unknown_version_and_published_missing_table() {
        for filename in ["ai_caption.db", "transcript.db"] {
            for version in [1, 2] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().join("root");
                let data = temp.path().join("data");
                fs::create_dir_all(&root).unwrap();
                fs::write(root.join("voice.mp4"), b"audio").unwrap();
                init_data_dir(&data);
                fs::remove_file(data.join(filename)).unwrap();
                let conn = Connection::open(data.join(filename)).unwrap();
                conn.pragma_update(None, "user_version", version).unwrap();
                drop(conn);
                assert!(
                    export_at(&data, &root, false, &AtomicBool::new(false), no_progress).is_err(),
                    "{filename}: version {version}"
                );
            }
        }
    }

    #[test]
    fn transcript_transfer_roundtrip_counts_noop_and_explicit_empty_removal() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        fs::create_dir_all(&root).unwrap();
        init_data_dir(&source);
        init_data_dir(&destination);
        let path = root.join("voice.mp4");
        fs::write(&path, b"audio").unwrap();
        let req = crate::transcript_db::SaveRequest {
            item_path: path.clone(),
            signature: crate::transcript_db::FileSignature::from_metadata(
                &fs::metadata(&path).unwrap(),
            )
            .unwrap(),
            model_id: "whisper@abc".into(),
            config_version: 1,
            lang: "ja".into(),
            result: crate::transcript_db::TranscriptResult::Ok {
                segments: vec![(0, 1234, "保存する言葉".into())],
                removed_counts: crate::transcript_db::RemovedCounts {
                    stock: 2,
                    repeat: 3,
                },
                audio_stream: 1,
                duration_ms: 1234,
            },
        };
        let db = crate::transcript_db::TranscriptDb::open_at(source.join("transcript.db")).unwrap();
        db.save(&req).unwrap();
        let key = crate::transcript_db::TranscriptDb::normalize_path(&path);
        let expected = db.get(&key).unwrap().unwrap();
        drop(db);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            export_at(&source, &root, false, &cancel, no_progress)
                .unwrap()
                .transcripts,
            1
        );
        let manifest = read_bundle_manifest(&root, &cancel).unwrap();
        assert!(manifest.sections.transcripts);
        assert_eq!(manifest.version, FORMAT_VERSION);
        let imported = import_at(&destination, &root, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        assert_eq!(imported.committed.transcripts, 1);
        assert!(
            imported
                .committed
                .store_mutations
                .transcript_display_stale()
        );
        assert!(imported.committed.store_mutations.derived_text_changed());
        let destination_db =
            crate::transcript_db::TranscriptDb::open_read_only(destination.join("transcript.db"))
                .unwrap()
                .unwrap();
        let actual = destination_db.get(&key).unwrap().unwrap();
        assert_eq!(actual.signature, expected.signature);
        assert_eq!(actual.segments, expected.segments);
        assert_eq!(actual.removed_counts, expected.removed_counts);
        assert_eq!(actual.audio_stream, expected.audio_stream);
        assert_eq!(actual.created_at, expected.created_at);
        assert!(!actual.indexed);
        drop(destination_db);
        let noop = import_at(&destination, &root, &cancel, no_progress).unwrap();
        assert_eq!(noop.committed.transcripts, 0);
        assert!(!noop.committed.store_mutations.transcript_display_stale());
        let mut disabled = manifest.clone();
        disabled.sections.transcripts = false;
        fs::write(
            root.join(SIDECAR_FILENAME).join(BUNDLE_MANIFEST_FILENAME),
            serde_json::to_vec(&disabled).unwrap(),
        )
        .unwrap();
        rewrite_root_shard_entries(&root, &cancel, |entry| entry.transcript = None);
        let ignored = import_at(&destination, &root, &cancel, no_progress).unwrap();
        assert!(!ignored.changed.transcripts);
        assert_eq!(ignored.committed.transcripts, 0);
        fs::write(
            root.join(SIDECAR_FILENAME).join(BUNDLE_MANIFEST_FILENAME),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let removed = import_at(&destination, &root, &cancel, no_progress).unwrap();
        assert_eq!(removed.committed.transcripts, 1);
        assert!(removed.committed.store_mutations.transcript_display_stale());
        let conn = Connection::open(destination.join("transcript.db")).unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM transcripts", [], |row| row
                .get::<_, usize>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM transcript_removed WHERE item_key=?1",
                [&key],
                |row| row.get::<_, usize>(0)
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn transcript_and_caption_import_effects_follow_store_descriptors() {
        let transcript = ImportChangedSections {
            transcripts: true,
            ..Default::default()
        }
        .store_mutations();
        assert!(transcript.transcript_display_stale());
        assert!(transcript.derived_text_changed());
        assert!(!transcript.caption_display_stale());
        let caption = ImportChangedSections {
            ai_captions: true,
            ..Default::default()
        }
        .store_mutations();
        assert!(caption.derived_text_changed());
        assert!(caption.caption_display_stale());
        assert!(!caption.transcript_display_stale());
        let pins = ImportChangedSections {
            thumbnail_pins: true,
            ..Default::default()
        }
        .store_mutations();
        assert!(pins.caption_display_stale());
        assert!(!pins.derived_text_changed());
        assert!(!pins.transcript_display_stale());
    }

    #[test]
    fn ai_caption_transfer_roundtrip_counts_noop_and_explicit_empty_removal() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&root).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        for name in ["image.jpg", "failed.jpg", "book.zip"] {
            fs::write(root.join(name), b"same").unwrap();
        }
        let key = crate::path_key::normalize_keep_drive(&root.join("image.jpg"));
        let caption = transfer_caption();
        set_transfer_caption(&source_data, &key, "ok", &caption);
        set_transfer_caption(&destination_data, &key, "failed", &caption);
        set_transfer_caption(
            &source_data,
            &crate::path_key::normalize_keep_drive(&root.join("failed.jpg")),
            "failed",
            &caption,
        );
        let virtual_key = format!(
            "{}::page.jpg",
            crate::path_key::normalize_keep_drive(&root.join("book.zip"))
        );
        set_transfer_caption(&source_data, &virtual_key, "ok", &caption);
        let untouched_key = crate::path_key::normalize_keep_drive(&root.join("not-mentioned.jpg"));
        set_transfer_caption(&destination_data, &untouched_key, "ok", &caption);
        let cancel = AtomicBool::new(false);
        let exported = export_at(&source_data, &root, false, &cancel, no_progress).unwrap();
        assert_eq!(exported.ai_captions, 1);
        let manifest = read_bundle_manifest(&root, &cancel).unwrap();
        assert_eq!(manifest.version, FORMAT_VERSION);
        assert!(manifest.sections.ai_captions);
        visit_bundle_entries(&root, &manifest, &cancel, |entry, _, _| {
            if entry.path == "image.jpg" {
                assert_eq!(entry.ai_caption.as_ref(), Some(&caption));
            } else {
                assert!(entry.ai_caption.is_none());
            }
            for item in &entry.virtual_items {
                assert!(
                    serde_json::to_value(item)
                        .unwrap()
                        .get("ai_caption")
                        .is_none()
                );
            }
            Ok(())
        })
        .unwrap();
        let imported = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        assert!(imported.changed.ai_captions);
        assert_eq!(imported.committed.ai_captions, 1);
        let conn = Connection::open(destination_data.join("ai_caption.db")).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT rotation FROM captions WHERE item_key=?1",
                [&key],
                |row| row.get::<_, i32>(0)
            )
            .unwrap(),
            90
        );
        let (mtime, size, rev, indexed): (i64, u64, i64, i64) = conn
            .query_row(
                "SELECT mtime_ms, size, rev, indexed FROM captions WHERE item_key=?1",
                [&key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!((mtime, size, indexed), (123, 456, 0));
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM captions", [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            2
        );
        drop(conn);
        let noop = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert_eq!(noop.committed.ai_captions, 0);
        let conn = Connection::open(destination_data.join("ai_caption.db")).unwrap();
        assert_eq!(
            conn.query_row("SELECT rev FROM captions WHERE item_key=?1", [&key], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap(),
            rev
        );
        drop(conn);
        // An omitted section never authorizes clearing an existing caption.
        let mut disabled = manifest.clone();
        disabled.sections.ai_captions = false;
        fs::write(
            root.join(SIDECAR_FILENAME).join(BUNDLE_MANIFEST_FILENAME),
            serde_json::to_vec(&disabled).unwrap(),
        )
        .unwrap();
        rewrite_root_shard_entries(&root, &cancel, |entry| entry.ai_caption = None);
        let ignored = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert!(!ignored.changed.ai_captions);
        assert_eq!(ignored.committed.ai_captions, 0);
        fs::write(
            root.join(SIDECAR_FILENAME).join(BUNDLE_MANIFEST_FILENAME),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let removed = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert_eq!(removed.committed.ai_captions, 1);
        let conn = Connection::open(destination_data.join("ai_caption.db")).unwrap();
        assert_eq!(
            conn.query_row("SELECT item_key FROM captions", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            untouched_key
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM caption_removed WHERE item_key=?1",
                [&key],
                |r| r.get::<_, usize>(0)
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn ai_caption_rotation_legacy_export_and_json_default_preserve_existing_description() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let root = temp.path().join("root");
        fs::create_dir_all(&root).unwrap();
        init_data_dir(&data);
        let path = root.join("image.jpg");
        fs::write(&path, b"image").unwrap();
        let key = crate::path_key::normalize_keep_drive(&path);
        let mut expected = transfer_caption();
        expected.rotation = 0;
        set_transfer_caption(&data, &key, "ok", &expected);
        let conn = Connection::open(data.join("ai_caption.db")).unwrap();
        conn.execute_batch("DROP TRIGGER captions_upd; ALTER TABLE captions DROP COLUMN rotation;")
            .unwrap();
        drop(conn);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            export_at(&data, &root, false, &cancel, no_progress)
                .unwrap()
                .ai_captions,
            1
        );
        let manifest = read_bundle_manifest(&root, &cancel).unwrap();
        let mut caption_entries = 0;
        visit_bundle_entries(&root, &manifest, &cancel, |entry, _, _| {
            if entry.path == "image.jpg" {
                assert_eq!(entry.ai_caption.as_ref(), Some(&expected));
                caption_entries += 1;
            } else {
                assert!(entry.ai_caption.is_none());
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(caption_entries, 1);
        let mut wire = serde_json::to_value(&expected).unwrap();
        wire.as_object_mut().unwrap().remove("rotation");
        assert_eq!(
            serde_json::from_value::<PortableAiCaption>(wire)
                .unwrap()
                .rotation,
            0
        );
    }

    #[test]
    fn ai_caption_rotation_import_publishes_only_committed_effective_changes() {
        use crate::rotation_db::{Rotation, RotationDb};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        fs::create_dir_all(&root).unwrap();
        init_data_dir(&source);
        init_data_dir(&destination);
        let mut keys = Vec::new();
        for name in ["changed.png", "same.png", "removed.png", "failed.png"] {
            let path = root.join(name);
            fs::write(&path, b"image").unwrap();
            keys.push(crate::path_key::normalize_keep_drive(&path));
        }
        let before = RotationDb::open_at(&source.join("rotation.db")).unwrap();
        before.set_key(&keys[0], Rotation::Cw90).unwrap();
        before.set_key(&keys[1], Rotation::Cw180).unwrap();
        before.set_key(&keys[3], Rotation::Cw90).unwrap();
        let after = RotationDb::open_at(&destination.join("rotation.db")).unwrap();
        after.set_key(&keys[0], Rotation::Cw270).unwrap();
        after.set_key(&keys[1], Rotation::Cw180).unwrap();
        after.set_key(&keys[2], Rotation::Cw90).unwrap();
        after.set_key(&keys[3], Rotation::Cw270).unwrap();
        let conn = Connection::open(destination.join("rotation.db")).unwrap();
        // Trigger failures happen after the old family was deleted, so the
        // enclosing item's SAVEPOINT must restore its old angle as well.
        conn.execute("CREATE TABLE rejected_rotation(path TEXT)", [])
            .unwrap();
        conn.execute("INSERT INTO rejected_rotation VALUES (?1)", [&keys[3]])
            .unwrap();
        conn.execute_batch("CREATE TRIGGER reject_rotation AFTER INSERT ON rotations WHEN EXISTS(SELECT 1 FROM rejected_rotation WHERE path=NEW.path) BEGIN SELECT RAISE(ABORT, 'fixture rejection'); END;").unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source, &root, false, &cancel, no_progress).unwrap();
        let imported = import_at(&destination, &root, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 1);
        assert_eq!(
            imported.committed.rotation_keys,
            [keys[0].clone(), keys[2].clone()].into_iter().collect()
        );
        assert_eq!(after.get_key(&keys[3]), Some(Rotation::Cw270));
        let unchanged = import_at(&destination, &root, &cancel, no_progress).unwrap();
        assert_eq!(unchanged.failed_entries, 1);
        assert!(unchanged.committed.rotation_keys.is_empty());
    }

    #[test]
    fn ai_caption_transfer_v7_to_v11_keep_captions_and_v11_imports_composition() {
        use crate::book_scope::BookScopeCoverage;
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("book.zip"), b"same").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let key = crate::path_key::normalize_keep_drive(&root.join("book.zip"));
        let caption = transfer_caption();
        set_transfer_caption(&destination_data, &key, "ok", &caption);
        set_composition(
            &source_data,
            &root.join("book.zip"),
            "",
            PortableMediaKind::Zip,
            &archive_composition("cover.jpg"),
        );
        let cancel = AtomicBool::new(false);
        for version in 7..=11 {
            export_at(&source_data, &root, false, &cancel, no_progress).unwrap();
            rewrite_transfer_version(&root, version);
            let imported = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
            assert_eq!(imported.failed_entries, 0, "v{version}");
            assert!(!imported.changed.ai_captions, "v{version}");
            assert_eq!(imported.committed.ai_captions, 0);
            let conn = Connection::open(destination_data.join("ai_caption.db")).unwrap();
            assert_eq!(
                conn.query_row(
                    "SELECT caption FROM captions WHERE item_key=?1",
                    [&key],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                caption.caption
            );
            if version == COMPOSITION_FORMAT_VERSION {
                assert!(imported.changed.composition);
                assert_eq!(imported.committed.composition_additions, 1);
                assert_eq!(
                    read_composition_family_at(
                        &destination_data,
                        &root.join("book.zip"),
                        &BookScopeCoverage::Root
                    )
                    .unwrap()
                    .len(),
                    1
                );
            } else {
                assert!(!imported.changed.composition);
                assert!(imported.committed.composition_scopes.is_empty());
            }
        }
    }

    #[test]
    fn ai_caption_transfer_validates_limits_and_keyword_types() {
        let mut entry = plain_portable_entry("image.jpg", PortableMediaKind::Image);
        let mut caption = transfer_caption();
        caption.caption = "説".repeat(400);
        caption.visible_text = "文".repeat(400);
        caption.keywords = vec!["語".repeat(32); 20];
        entry.ai_caption = Some(caption.clone());
        validate_portable_entry(&entry).unwrap();
        let mut invalid = caption.clone();
        invalid.caption.push('説');
        entry.ai_caption = Some(invalid);
        assert!(validate_portable_entry(&entry).is_err());
        let mut invalid = caption.clone();
        invalid.visible_text.push('文');
        entry.ai_caption = Some(invalid);
        assert!(validate_portable_entry(&entry).is_err());
        let mut invalid = caption.clone();
        invalid.keywords.push("extra".into());
        entry.ai_caption = Some(invalid);
        assert!(validate_portable_entry(&entry).is_err());
        let mut invalid = caption.clone();
        invalid.keywords[0].push('語');
        entry.ai_caption = Some(invalid);
        assert!(validate_portable_entry(&entry).is_err());
        let mut wire = serde_json::to_value(caption).unwrap();
        for invalid in [
            serde_json::json!("word"),
            serde_json::json!([1]),
            serde_json::Value::Null,
        ] {
            wire["keywords"] = invalid;
            assert!(serde_json::from_value::<PortableAiCaption>(wire.clone()).is_err());
        }
        let mut sections = serde_json::to_value(ManifestSections::default()).unwrap();
        sections.as_object_mut().unwrap().remove("ai_captions");
        assert!(
            !serde_json::from_value::<ManifestSections>(sections)
                .unwrap()
                .ai_captions
        );
    }

    #[test]
    fn ai_caption_transfer_item_rollback_does_not_publish_caption_changes() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("image.jpg"), b"same").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let key = crate::path_key::normalize_keep_drive(&root.join("image.jpg"));
        set_transfer_caption(&source_data, &key, "ok", &transfer_caption());
        set_rating(&source_data, &root.join("image.jpg"), 5);
        Connection::open(destination_data.join("rating.db")).unwrap().execute_batch(
            "CREATE TRIGGER refuse_rating BEFORE INSERT ON ratings BEGIN SELECT RAISE(ABORT, 'fixture rejection'); END;"
        ).unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &root, false, &cancel, no_progress).unwrap();
        let imported = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 1);
        assert_eq!(imported.committed.ai_captions, 0);
        let conn = Connection::open(destination_data.join("ai_caption.db")).unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM captions", [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row("SELECT n FROM caption_seq", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn ai_caption_transfer_rejects_wal_participant() {
        let temp = tempfile::TempDir::new().unwrap();
        init_data_dir(temp.path());
        let conn = Connection::open(temp.path().join("ai_caption.db")).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        drop(conn);
        let error = open_import_connection(temp.path())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("ai_caption"), "{error}");
        assert!(error.contains("wal"), "{error}");
    }

    fn transfer_composition(
        page: crate::book_composition::CompositionPageRef,
    ) -> crate::book_composition::BookComposition {
        use crate::book_composition::*;
        let mut record = BookComposition::new(ReadingDirection::Rtl, vec![page.clone()]);
        record.cover_enabled = true;
        record.page_overrides.push(PageOverrideEntry {
            page,
            directive: PageOverride::BlankOpposite {
                page_side: PageSide::Leading,
            },
        });
        record
    }

    fn archive_composition(member: &str) -> crate::book_composition::BookComposition {
        transfer_composition(crate::book_composition::CompositionPageRef::ArchiveEntry {
            entry_name: member.into(),
        })
    }

    fn set_composition(
        data: &Path,
        root: &Path,
        prefix: &str,
        media: PortableMediaKind,
        composition: &crate::book_composition::BookComposition,
    ) {
        let key = crate::book_scope::BookScopeKey::new(root, prefix)
            .unwrap()
            .storage_key();
        let domain = composition_domain(media, prefix).unwrap();
        let mut conn = Connection::open(data.join("book_composition.db")).unwrap();
        let tx = conn.transaction().unwrap();
        crate::book_composition::store::replace_row_in(
            &tx,
            "book_compositions",
            &key,
            &domain,
            composition,
        )
        .unwrap();
        tx.commit().unwrap();
    }

    #[test]
    fn composition_transfer_exact_coverage_local_revision_and_savepoint_rollback() {
        use crate::book_scope::BookScopeCoverage;
        let temp = tempfile::TempDir::new().unwrap();
        init_data_dir(temp.path());
        let root = Path::new("C:/books/a%_book.zip");
        for (prefix, member) in [
            ("", "old.jpg"),
            ("chapter", "chapter/old.jpg"),
            ("chapter/inner.zip", "chapter/inner.zip/old.jpg"),
        ] {
            set_composition(
                temp.path(),
                root,
                prefix,
                PortableMediaKind::Zip,
                &archive_composition(member),
            );
        }
        for other in ["D:/books/a%_book.zip", "C:/books/a%_book.zip2"] {
            set_composition(
                temp.path(),
                Path::new(other),
                "",
                PortableMediaKind::Zip,
                &archive_composition("other.jpg"),
            );
        }
        let mut replacement = archive_composition("new.jpg");
        replacement.revision = u64::MAX;
        let family = PortableCompositionFamily {
            coverage: BookScopeCoverage::Prefixes(vec!["".into(), "chapter".into()]),
            scopes: vec![PortableCompositionScope {
                scope_prefix: "".into(),
                composition: replacement,
            }],
        };
        let conn = open_import_connection(temp.path()).unwrap();
        conn.execute_batch("BEGIN; SAVEPOINT item").unwrap();
        let changes =
            apply_composition_family(&conn, root, PortableMediaKind::Zip, &family).unwrap();
        assert_eq!(
            (changes.additions, changes.replacements, changes.removals),
            (0, 1, 1)
        );
        let current = read_composition_family(
            &conn,
            "book_composition.book_compositions",
            root,
            &BookScopeCoverage::Family,
        )
        .unwrap();
        assert_eq!(current[""].composition.revision, 2);
        assert!(current.contains_key("chapter/inner.zip"));
        conn.execute_batch("ROLLBACK TO item; RELEASE item; COMMIT")
            .unwrap();
        assert_eq!(
            read_composition_family_at(temp.path(), root, &BookScopeCoverage::Family)
                .unwrap()
                .len(),
            3
        );
        conn.execute_batch("BEGIN").unwrap();
        apply_composition_family(&conn, root, PortableMediaKind::Zip, &family).unwrap();
        conn.execute_batch("COMMIT").unwrap();
        let noop = apply_composition_family(&conn, root, PortableMediaKind::Zip, &family).unwrap();
        assert!(noop.scopes.is_empty());
        assert!(noop.observation_roots.is_empty());
        for other in ["D:/books/a%_book.zip", "C:/books/a%_book.zip2"] {
            assert_eq!(
                read_composition_family_at(temp.path(), Path::new(other), &BookScopeCoverage::Root)
                    .unwrap()
                    .len(),
                1
            );
        }
        let clear = PortableCompositionFamily {
            coverage: BookScopeCoverage::Family,
            scopes: vec![],
        };
        let changes =
            apply_composition_family(&conn, root, PortableMediaKind::Zip, &clear).unwrap();
        assert_eq!(changes.removals, 2);
        assert!(changes.observation_roots.is_empty());
    }

    #[test]
    fn composition_transfer_validates_all_scope_and_model_contracts() {
        use crate::book_scope::BookScopeCoverage;
        let valid = PortableCompositionScope {
            scope_prefix: "chapter".into(),
            composition: archive_composition("chapter/page.jpg"),
        };
        let family = PortableCompositionFamily {
            coverage: BookScopeCoverage::Family,
            scopes: vec![valid.clone()],
        };
        validate_composition_family(&family, PortableMediaKind::Zip).unwrap();
        for scopes in [
            vec![valid.clone(), valid.clone()],
            vec![PortableCompositionScope {
                scope_prefix: "../chapter".into(),
                ..valid.clone()
            }],
            vec![PortableCompositionScope {
                scope_prefix: "CHAPTER".into(),
                ..valid.clone()
            }],
            vec![PortableCompositionScope {
                composition: archive_composition("chapter/sub/page.jpg"),
                ..valid.clone()
            }],
            vec![PortableCompositionScope {
                composition: archive_composition("chapter/../page.jpg"),
                ..valid.clone()
            }],
            vec![PortableCompositionScope {
                composition: archive_composition("D:/page.jpg"),
                ..valid.clone()
            }],
            vec![PortableCompositionScope {
                composition: transfer_composition(
                    crate::book_composition::CompositionPageRef::PdfPage { page_num: 0 },
                ),
                ..valid.clone()
            }],
        ] {
            assert!(
                validate_composition_family(
                    &PortableCompositionFamily {
                        coverage: BookScopeCoverage::Family,
                        scopes
                    },
                    PortableMediaKind::Zip
                )
                .is_err()
            );
        }
        assert!(
            validate_composition_family(
                &PortableCompositionFamily {
                    coverage: BookScopeCoverage::Root,
                    ..family.clone()
                },
                PortableMediaKind::Zip
            )
            .is_err()
        );
        assert!(validate_composition_family(&family, PortableMediaKind::Pdf).is_err());
        for kind in [
            PortableMediaKind::Directory,
            PortableMediaKind::Pdf,
            PortableMediaKind::Image,
        ] {
            assert!(
                validate_composition_family(
                    &PortableCompositionFamily {
                        coverage: BookScopeCoverage::Family,
                        scopes: vec![]
                    },
                    kind
                )
                .is_err()
            );
        }
        let mut malformed = serde_json::to_value(&family).unwrap();
        malformed["scopes"][0]["composition"]["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<PortableCompositionFamily>(malformed).is_err());
        let mut unknown = family;
        unknown.scopes[0].composition.schema_version += 1;
        assert!(validate_composition_family(&unknown, PortableMediaKind::Zip).is_err());
    }

    #[test]
    fn composition_transfer_folder_owner_and_document_number_round_trip() {
        use crate::book_composition::CompositionPageRef;
        use crate::book_scope::BookScopeCoverage;
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(source.join("folder")).unwrap();
        fs::create_dir_all(destination.join("folder")).unwrap();
        fs::write(source.join("page.jpg"), b"image").unwrap();
        fs::write(source.join("folder/page.jpg"), b"image").unwrap();
        for name in ["book.pdf", "book.epub"] {
            fs::write(source.join(name), b"document").unwrap();
            fs::copy(source.join(name), destination.join(name)).unwrap();
        }
        fs::copy(source.join("page.jpg"), destination.join("page.jpg")).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let folder = transfer_composition(CompositionPageRef::RelativePath {
            path: "page.jpg".into(),
        });
        for root in [&source, &source.join("folder")] {
            set_composition(
                &source_data,
                root,
                "",
                PortableMediaKind::Directory,
                &folder,
            );
        }
        for name in ["book.pdf", "book.epub"] {
            let mut document = transfer_composition(CompositionPageRef::PdfPage { page_num: 23 });
            let missing_hidden = CompositionPageRef::PdfPage { page_num: 99 };
            document.page_order.push(missing_hidden.clone());
            document.hidden_pages.push(missing_hidden.clone());
            document
                .page_overrides
                .push(crate::book_composition::PageOverrideEntry {
                    page: missing_hidden,
                    directive: crate::book_composition::PageOverride::Alone,
                });
            set_composition(
                &source_data,
                &source.join(name),
                "",
                PortableMediaKind::Pdf,
                &document,
            );
        }
        let cancel = AtomicBool::new(false);
        let exported = export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        assert_eq!(exported.compositions, 4);
        let manifest = read_manifest(&source, &cancel).unwrap();
        for owner in [".", "folder", "book.pdf", "book.epub"] {
            assert_eq!(
                manifest
                    .entries
                    .iter()
                    .find(|entry| entry.path == owner)
                    .unwrap()
                    .composition_family
                    .as_ref()
                    .unwrap()
                    .scopes
                    .len(),
                1
            );
        }
        assert!(
            manifest
                .entries
                .iter()
                .find(|entry| entry.path == "page.jpg")
                .unwrap()
                .composition_family
                .is_none()
        );
        assert!(
            manifest
                .entries
                .iter()
                .all(|entry| entry.path != "folder/page.jpg")
        );
        copy_sidecar_bundle(&source, &destination);
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(imported.committed.composition_additions, 4);
        assert_eq!(
            imported.committed.composition_observation_roots,
            BTreeSet::from([destination.join("book.pdf"), destination.join("book.epub")])
        );
        for root in [
            &destination,
            &destination.join("folder"),
            &destination.join("book.pdf"),
            &destination.join("book.epub"),
        ] {
            let restored =
                read_composition_family_at(&destination_data, root, &BookScopeCoverage::Root)
                    .unwrap();
            assert_eq!(restored[""].composition.revision, 1);
            let original = read_composition_family_at(
                &source_data,
                &source.join(root.strip_prefix(&destination).unwrap()),
                &BookScopeCoverage::Root,
            )
            .unwrap();
            assert!(same_composition_content(
                &restored[""].composition,
                &original[""].composition
            ));
            let wire = serde_json::to_value(&restored[""].composition).unwrap();
            assert!(wire.get("units").is_none());
            assert!(wire.get("cover").is_none());
            assert!(wire["cover_enabled"].as_bool().unwrap());
            assert!(wire["page_overrides"].as_array().unwrap().len() >= 1);
        }
        assert!(!destination_data.join("reading_history.db").exists());
        assert!(!destination_data.join("book_resume.db").exists());
    }

    #[test]
    fn composition_transfer_old_absent_and_section_absent_keep_new_empty_clears() {
        use crate::book_scope::BookScopeCoverage;
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("book.zip"), b"same").unwrap();
        init_data_dir(&data);
        set_composition(
            &data,
            &root.join("book.zip"),
            "chapter",
            PortableMediaKind::Zip,
            &archive_composition("chapter/old.jpg"),
        );
        let cancel = AtomicBool::new(false);
        export_at(&data, &root, false, &cancel, no_progress).unwrap();
        rewrite_root_shard_entries(&root, &cancel, |entry| entry.composition_family = None);
        for version in [7, 8, 9, 10, COMPOSITION_FORMAT_VERSION, FORMAT_VERSION] {
            let mut manifest = read_bundle_manifest(&root, &cancel).unwrap();
            manifest.version = version;
            manifest.sections.composition = true;
            let bundle = root.join(SIDECAR_FILENAME);
            fs::write(
                bundle.join(BUNDLE_MANIFEST_FILENAME),
                serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
            let shard = bundle_generation_dir(&bundle, &manifest.generation)
                .join(SHARDS_DIRNAME)
                .join(shard_filename("."));
            let contents = fs::read_to_string(&shard).unwrap();
            let mut lines = contents.lines();
            let mut header: ShardHeader = serde_json::from_str(lines.next().unwrap()).unwrap();
            header.version = version;
            fs::write(
                shard,
                format!(
                    "{}\n{}\n",
                    serde_json::to_string(&header).unwrap(),
                    lines.collect::<Vec<_>>().join("\n")
                ),
            )
            .unwrap();
            rewrite_root_shard_entries(&root, &cancel, |entry| {
                if entry.path == "book.zip" && version < COMPOSITION_FORMAT_VERSION {
                    // Legacy versions cannot turn a retained modern field into
                    // permission to clear receiver data.
                    entry.composition_family = Some(PortableCompositionFamily {
                        coverage: BookScopeCoverage::Family,
                        scopes: vec![],
                    });
                } else {
                    entry.composition_family = None;
                }
            });
            let imported = import_at(&data, &root, &cancel, no_progress).unwrap();
            assert!(imported.committed.composition_scopes.is_empty());
            assert_eq!(
                read_composition_family_at(
                    &data,
                    &root.join("book.zip"),
                    &BookScopeCoverage::Family
                )
                .unwrap()
                .len(),
                1
            );
        }
        rewrite_root_shard_entries(&root, &cancel, |entry| {
            if entry.path == "book.zip" {
                entry.composition_family = Some(PortableCompositionFamily {
                    coverage: BookScopeCoverage::Family,
                    scopes: vec![],
                });
            }
        });
        let mut manifest = read_bundle_manifest(&root, &cancel).unwrap();
        manifest.sections.composition = false;
        fs::write(
            root.join(SIDECAR_FILENAME).join(BUNDLE_MANIFEST_FILENAME),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(
            import_at(&data, &root, &cancel, no_progress)
                .unwrap()
                .committed
                .composition_scopes
                .is_empty()
        );
        manifest.sections.composition = true;
        fs::write(
            root.join(SIDECAR_FILENAME).join(BUNDLE_MANIFEST_FILENAME),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let preview = inspect_import_with_data_at(&data, &root, &cancel, no_progress).unwrap();
        assert_eq!(preview.composition_removals, 1);
        let imported = import_at(&data, &root, &cancel, no_progress).unwrap();
        assert_eq!(imported.committed.composition_removals, 1);
        assert!(imported.committed.composition_observation_roots.is_empty());
        assert!(
            read_composition_family_at(&data, &root.join("book.zip"), &BookScopeCoverage::Family)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn composition_transfer_cancel_publishes_only_committed_scope_and_noop_has_no_edit() {
        use crate::book_scope::BookScopeCoverage;
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        for name in ["one.zip", "two.zip"] {
            fs::write(source.join(name), b"same").unwrap();
            fs::copy(source.join(name), destination.join(name)).unwrap();
            set_composition(
                &source_data,
                &source.join(name),
                "chapter",
                PortableMediaKind::Zip,
                &archive_composition("chapter/page.jpg"),
            );
        }
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        assert_eq!(
            inspect_import_with_data_at(&destination_data, &destination, &cancel, no_progress)
                .unwrap()
                .composition_additions,
            2
        );
        let mut captured = None;
        let imported = import_at(&destination_data, &destination, &cancel, |progress| {
            if progress.phase == TransferPhase::Importing && progress.processed == 2 {
                captured = progress.current_path.clone();
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
        assert!(imported.cancelled);
        assert_eq!(imported.committed.composition_additions, 1);
        let changed_root = destination.join(captured.unwrap());
        assert_eq!(
            imported.committed.composition_observation_roots,
            BTreeSet::from([changed_root.clone()])
        );
        assert_eq!(
            imported.committed.composition_scopes,
            BTreeSet::from([
                crate::book_scope::BookScopeKey::new(&changed_root, "chapter")
                    .unwrap()
                    .storage_key()
            ])
        );
        assert_eq!(
            read_composition_family_at(
                &destination_data,
                &changed_root,
                &BookScopeCoverage::Family
            )
            .unwrap()
            .len(),
            1
        );
        cancel.store(false, Ordering::Relaxed);
        assert_eq!(
            import_at(&destination_data, &destination, &cancel, no_progress)
                .unwrap()
                .committed
                .composition_additions,
            1
        );
        let noop = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert!(noop.committed.composition_scopes.is_empty());
        assert!(noop.committed.composition_observation_roots.is_empty());
    }

    #[test]
    fn composition_transfer_failed_item_rolls_back_replacement_and_covered_removal() {
        use crate::book_scope::BookScopeCoverage;
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("book.zip"), b"same").unwrap();
        fs::copy(source.join("book.zip"), destination.join("book.zip")).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_composition(
            &source_data,
            &source.join("book.zip"),
            "",
            PortableMediaKind::Zip,
            &archive_composition("new.jpg"),
        );
        for (prefix, member) in [("", "old.jpg"), ("chapter", "chapter/old.jpg")] {
            set_composition(
                &destination_data,
                &destination.join("book.zip"),
                prefix,
                PortableMediaKind::Zip,
                &archive_composition(member),
            );
        }
        Connection::open(destination_data.join("book_composition.db")).unwrap().execute_batch(
            "CREATE TRIGGER refuse_composition_delete BEFORE DELETE ON book_compositions BEGIN SELECT RAISE(ABORT, 'fixture rejection'); END;"
        ).unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 1);
        assert!(imported.committed.composition_scopes.is_empty());
        assert!(imported.committed.composition_observation_roots.is_empty());
        let retained = read_composition_family_at(
            &destination_data,
            &destination.join("book.zip"),
            &BookScopeCoverage::Family,
        )
        .unwrap();
        assert_eq!(retained.len(), 2);
        assert_eq!(retained[""].composition.revision, 1);
        assert!(same_composition_content(
            &retained[""].composition,
            &archive_composition("old.jpg")
        ));
        assert!(retained.contains_key("chapter"));
    }

    #[test]
    fn composition_transfer_missing_changed_and_kind_mismatch_keep_existing_rows() {
        use crate::book_scope::BookScopeCoverage;
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        for name in ["missing.zip", "changed.zip", "kind.zip"] {
            fs::write(source.join(name), b"same").unwrap();
            set_composition(
                &source_data,
                &source.join(name),
                "",
                PortableMediaKind::Zip,
                &archive_composition("new.jpg"),
            );
            set_composition(
                &destination_data,
                &destination.join(name),
                "",
                PortableMediaKind::Zip,
                &archive_composition("old.jpg"),
            );
        }
        fs::write(destination.join("changed.zip"), b"different-size").unwrap();
        fs::copy(source.join("kind.zip"), destination.join("kind.zip")).unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        rewrite_root_shard_entries(&source, &cancel, |entry| {
            if entry.path == "kind.zip" {
                entry.media_kind = PortableMediaKind::Pdf;
                entry.composition_family = Some(PortableCompositionFamily {
                    coverage: BookScopeCoverage::Root,
                    scopes: vec![PortableCompositionScope {
                        scope_prefix: "".into(),
                        composition: transfer_composition(
                            crate::book_composition::CompositionPageRef::PdfPage { page_num: 0 },
                        ),
                    }],
                });
            }
        });
        copy_sidecar_bundle(&source, &destination);
        let preview =
            inspect_import_with_data_at(&destination_data, &destination, &cancel, no_progress)
                .unwrap();
        assert_eq!(
            (
                preview.missing_entries,
                preview.changed_files,
                preview.kind_mismatch_entries
            ),
            (1, 1, 1)
        );
        assert_eq!(
            (
                preview.composition_additions,
                preview.composition_replacements,
                preview.composition_removals
            ),
            (0, 0, 0)
        );
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(
            (
                imported.skipped_missing,
                imported.skipped_changed,
                imported.skipped_kind_mismatch
            ),
            (1, 1, 1)
        );
        assert!(imported.committed.composition_scopes.is_empty());
        for name in ["missing.zip", "changed.zip", "kind.zip"] {
            let retained = read_composition_family_at(
                &destination_data,
                &destination.join(name),
                &BookScopeCoverage::Root,
            )
            .unwrap();
            assert!(same_composition_content(
                &retained[""].composition,
                &archive_composition("old.jpg")
            ));
        }
    }

    #[test]
    fn composition_transfer_preview_counts_and_actual_counts_follow_destination_changes() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        for name in ["add.zip", "replace.zip", "clear.zip"] {
            fs::write(source.join(name), b"same").unwrap();
            fs::copy(source.join(name), destination.join(name)).unwrap();
        }
        for name in ["add.zip", "replace.zip"] {
            set_composition(
                &source_data,
                &source.join(name),
                "",
                PortableMediaKind::Zip,
                &archive_composition("new.jpg"),
            );
        }
        for name in ["replace.zip", "clear.zip"] {
            set_composition(
                &destination_data,
                &destination.join(name),
                "",
                PortableMediaKind::Zip,
                &archive_composition("old.jpg"),
            );
        }
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let preview =
            inspect_import_with_data_at(&destination_data, &destination, &cancel, no_progress)
                .unwrap();
        assert_eq!(
            (
                preview.composition_additions,
                preview.composition_replacements,
                preview.composition_removals
            ),
            (1, 1, 1)
        );
        set_composition(
            &destination_data,
            &destination.join("add.zip"),
            "",
            PortableMediaKind::Zip,
            &archive_composition("changed-after-preview.jpg"),
        );
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(
            (
                imported.committed.composition_additions,
                imported.committed.composition_replacements,
                imported.committed.composition_removals
            ),
            (0, 2, 1)
        );
        assert_eq!(imported.committed.composition_scopes.len(), 3);
        assert_eq!(
            imported.committed.composition_observation_roots,
            BTreeSet::from([destination.join("add.zip"), destination.join("replace.zip")])
        );
    }

    #[test]
    fn composition_transfer_invalid_payload_preflight_preserves_all_destination_rows() {
        use crate::book_scope::BookScopeCoverage;
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("book.zip"), b"same").unwrap();
        init_data_dir(&data);
        set_composition(
            &data,
            &root.join("book.zip"),
            "",
            PortableMediaKind::Zip,
            &archive_composition("old.jpg"),
        );
        let cancel = AtomicBool::new(false);
        export_at(&data, &root, false, &cancel, no_progress).unwrap();
        rewrite_root_shard_entries(&root, &cancel, |entry| {
            if entry.path == "book.zip" {
                entry.composition_family.as_mut().unwrap().scopes[0]
                    .composition
                    .schema_version = 999;
            }
        });
        let before = fs::read(data.join("book_composition.db")).unwrap();
        assert!(matches!(
            import_at(&data, &root, &cancel, no_progress),
            Err(TransferError::Invalid(_))
        ));
        assert_eq!(fs::read(data.join("book_composition.db")).unwrap(), before);
        let retained =
            read_composition_family_at(&data, &root.join("book.zip"), &BookScopeCoverage::Root)
                .unwrap();
        assert!(same_composition_content(
            &retained[""].composition,
            &archive_composition("old.jpg")
        ));
        assert_eq!(retained[""].composition.revision, 1);
    }

    #[test]
    fn classify_tags_rollback_journal_attempt_accepts_delete() {
        assert_eq!(
            classify_tags_rollback_journal_attempt(Ok("delete".to_string())),
            TagsRollbackJournalAttempt::Success
        );
    }

    #[test]
    fn classify_tags_rollback_journal_attempt_accepts_delete_case_insensitively() {
        assert_eq!(
            classify_tags_rollback_journal_attempt(Ok("DELETE".to_string())),
            TagsRollbackJournalAttempt::Success
        );
    }

    #[test]
    fn classify_tags_rollback_journal_attempt_retries_unchanged_mode() {
        assert_eq!(
            classify_tags_rollback_journal_attempt(Ok("wal".to_string())),
            TagsRollbackJournalAttempt::Retry(TagsRollbackJournalFailure::UnchangedMode(
                "wal".to_string()
            ))
        );
    }

    #[test]
    fn classify_tags_rollback_journal_attempt_retries_query_error() {
        assert_eq!(
            classify_tags_rollback_journal_attempt(Err("database is locked".to_string())),
            TagsRollbackJournalAttempt::Retry(TagsRollbackJournalFailure::QueryError(
                "database is locked".to_string()
            ))
        );
    }

    #[test]
    fn tags_rollback_journal_failure_message_preserves_last_observation_kind() {
        let unchanged_mode = tags_rollback_journal_failure_message(
            &TagsRollbackJournalFailure::UnchangedMode("wal".to_string()),
        );
        assert!(
            unchanged_mode.contains("wal"),
            "変更されなかったmode名を示す: {unchanged_mode}"
        );
        assert!(
            unchanged_mode.contains("他の接続"),
            "保持接続が原因だと示す: {unchanged_mode}"
        );

        let query_error = tags_rollback_journal_failure_message(
            &TagsRollbackJournalFailure::QueryError("database is locked".to_string()),
        );
        assert!(
            query_error.contains("他の接続"),
            "保持接続が原因だと示す: {query_error}"
        );
        assert!(
            query_error.contains("rollback journal"),
            "失敗した切替段階を示す: {query_error}"
        );
        assert!(
            !query_error.contains("database is locked"),
            "SQLiteの生エラーだけを利用者へ返さない: {query_error}"
        );
    }

    #[test]
    fn open_import_connection_names_held_tags_db_instead_of_raw_locked_error() {
        let temp = tempfile::TempDir::new().unwrap();
        init_data_dir(temp.path());
        let _held_tags = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();

        let error = match open_import_connection(temp.path()) {
            Ok(_) => panic!("別接続がtags.dbを保持中ならjournal mode切替を拒否する"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("tags.db"), "対象DB名を示す: {error}");
        assert!(
            error.contains("他の接続"),
            "保持接続が原因だと示す: {error}"
        );
        assert!(
            error.contains("rollback journal"),
            "失敗した切替段階を示す: {error}"
        );
        assert!(
            !error.contains("database is locked"),
            "SQLiteの生エラーだけを利用者へ返さない: {error}"
        );
    }

    #[test]
    fn open_import_connection_succeeds_without_held_tags_db_connection() {
        let temp = tempfile::TempDir::new().unwrap();
        init_data_dir(temp.path());
        let connection = open_import_connection(temp.path())
            .expect("他のtags.db接続が無い通常状態ならimport connectionを開ける");
        drop(connection);
    }

    fn plain_portable_entry(path: &str, media_kind: PortableMediaKind) -> PortableEntry {
        PortableEntry {
            path: path.to_string(),
            kind: PortableEntryKind::File,
            media_kind,
            virtual_key_base: PortableVirtualKeyBase::Source,
            container_key_base: PortableVirtualKeyBase::Source,
            fingerprint: Some(FileFingerprint {
                size: 1,
                modified_ms: None,
            }),
            rating: None,
            tags: Vec::new(),
            tags_decided: false,
            timed_bookmarks: Vec::new(),
            book_bookmarks: Vec::new(),
            page_state: PortablePageState::default(),
            container_state: PortableContainerState::default(),
            spread_shift_family: None,
            composition_family: None,
            auto_tags: None,
            ai_caption: None,
            transcript: None,
            nested_containers: Vec::new(),
            video_pin: None,
            virtual_items: Vec::new(),
        }
    }

    fn set_tag_state(data_dir: &Path, item_key: &str) {
        Connection::open(data_dir.join("tags.db"))
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO tag_item_state (item_key, decided_at, source)
                 VALUES (?1, 123, 'test')",
                [item_key],
            )
            .unwrap();
    }

    fn tag_state_exists(data_dir: &Path, item_key: &str) -> bool {
        Connection::open(data_dir.join("tags.db"))
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM tag_item_state WHERE item_key = ?1)",
                [item_key],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn set_rating(data_dir: &Path, path: &Path, stars: i64) {
        let conn = Connection::open(data_dir.join("rating.db")).unwrap();
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let kind = if crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&extension.as_str()) {
            1
        } else {
            0
        };
        conn.execute(
            "INSERT OR REPLACE INTO ratings (path, stars, rated_at_ms, source_path, kind)
             VALUES (?1, ?2, 1234, ?3, ?4)",
            params![
                crate::path_key::normalize_keep_drive(path),
                stars,
                path.to_string_lossy().as_ref(),
                kind,
            ],
        )
        .unwrap();
    }

    fn rating(data_dir: &Path, path: &Path) -> Option<i64> {
        let conn = Connection::open(data_dir.join("rating.db")).unwrap();
        conn.query_row(
            "SELECT stars FROM ratings WHERE path = ?1",
            [crate::path_key::normalize_keep_drive(path)],
            |row| row.get(0),
        )
        .ok()
    }

    fn set_tags(data_dir: &Path, path: &Path, tags: &[&str]) {
        let tags_db_path = data_dir.join("tags.db");
        let mut db = crate::tags_db::TagsDb::open_at(&tags_db_path).unwrap();
        db.set_item_tags(
            &crate::path_key::normalize_keep_drive(path),
            tags,
            crate::tags_db::source::EDIT,
        )
        .unwrap();
        // Imports require exclusive access to switch this fixture out of WAL mode.
        crate::tags_db::backup_test_support::wait(&tags_db_path);
    }

    fn set_tags_with_applied_at(data_dir: &Path, item_key: &str, tags: &[(&str, i64)]) {
        let conn = Connection::open(data_dir.join("tags.db")).unwrap();
        for (name, applied_at) in tags {
            let display = crate::tags_db::normalize_tag_display_name(name);
            conn.execute(
                "INSERT INTO item_tags (item_key, tag, tag_key, applied_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    item_key,
                    display,
                    crate::tags_db::normalize_tag_key(name),
                    applied_at
                ],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO tag_item_state (item_key, decided_at, source)
             VALUES (?1, ?2, ?3)",
            params![
                item_key,
                tags.iter()
                    .map(|(_, applied_at)| *applied_at)
                    .max()
                    .unwrap_or(0),
                crate::tags_db::source::EDIT
            ],
        )
        .unwrap();
    }

    fn tags_with_applied_at(data_dir: &Path, item_key: &str) -> Vec<(String, i64)> {
        let conn = Connection::open(data_dir.join("tags.db")).unwrap();
        let mut statement = conn
            .prepare(
                "SELECT tag, applied_at
                   FROM item_tags
                  WHERE item_key = ?1
                  ORDER BY applied_at ASC, tag COLLATE NOCASE ASC",
            )
            .unwrap();
        statement
            .query_map([item_key], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    fn tags(data_dir: &Path, path: &Path) -> Vec<String> {
        crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db"))
            .unwrap()
            .get_item_tags(&crate::path_key::normalize_keep_drive(path))
            .into_iter()
            .map(|tag| tag.tag)
            .collect()
    }

    fn manifest_with_bookmark(
        entry_kind: PortableEntryKind,
        container_kind: &str,
        page_kind: &str,
        page_value: &str,
    ) -> Manifest {
        let entry_path = match (entry_kind, container_kind) {
            (PortableEntryKind::Directory, _) => "book",
            (_, "pdf") => "book.pdf",
            (_, "other_archive") => "book.7z",
            _ => "book.zip",
        };
        Manifest {
            format: FORMAT_NAME.to_string(),
            version: FORMAT_VERSION,
            exported_at_ms: 0,
            recursive: false,
            sections: ManifestSections::default(),
            entries: vec![PortableEntry {
                path: entry_path.to_string(),
                kind: entry_kind,
                media_kind: match (entry_kind, container_kind) {
                    (PortableEntryKind::Directory, _) => PortableMediaKind::Directory,
                    (_, "pdf") => PortableMediaKind::Pdf,
                    (_, "other_archive") => PortableMediaKind::ConvertibleArchive,
                    _ => PortableMediaKind::Zip,
                },
                virtual_key_base: PortableVirtualKeyBase::Source,
                container_key_base: PortableVirtualKeyBase::Source,
                fingerprint: (entry_kind == PortableEntryKind::File).then_some(FileFingerprint {
                    size: 1,
                    modified_ms: None,
                }),
                rating: None,
                tags: Vec::new(),
                tags_decided: false,
                timed_bookmarks: Vec::new(),
                book_bookmarks: vec![PortableBookBookmark {
                    container_kind: container_kind.to_string(),
                    page_kind: page_kind.to_string(),
                    page_value: page_value.to_string(),
                    page_index_hint: 0,
                    created_at_ms: 0,
                    title: None,
                }],
                page_state: PortablePageState::default(),
                container_state: PortableContainerState::default(),
                spread_shift_family: None,
                composition_family: None,
                auto_tags: None,
                ai_caption: None,
                transcript: None,
                nested_containers: Vec::new(),
                video_pin: None,
                virtual_items: Vec::new(),
            }],
        }
    }

    #[test]
    fn round_trip_maps_physical_and_virtual_metadata_to_new_root() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::create_dir_all(destination.join("nested")).unwrap();
        fs::write(source.join("a.jpg"), b"abc").unwrap();
        fs::write(destination.join("a.jpg"), b"abc").unwrap();
        fs::write(source.join("clip.mp4"), b"video").unwrap();
        fs::write(destination.join("clip.mp4"), b"video").unwrap();
        fs::write(source.join("nested/book.zip"), b"zip").unwrap();
        fs::write(destination.join("nested/book.zip"), b"zip").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        set_rating(&source_data, &source.join("a.jpg"), 4);
        let physical_source_key = crate::path_key::normalize_keep_drive(&source.join("a.jpg"));
        // 辞書順とは逆の古い→新しい順を作り、表示順と候補時刻の双方を検証する。
        set_tags_with_applied_at(
            &source_data,
            &physical_source_key,
            &[("Zulu", 100), ("Alpha", 300)],
        );
        let virtual_source_key = format!(
            "{}::page/001.jpg",
            crate::path_key::normalize_keep_drive(&source.join("nested/book.zip"))
        );
        let conn = Connection::open(source_data.join("rating.db")).unwrap();
        conn.execute(
            "INSERT INTO ratings (path, stars, rated_at_ms, source_path, kind, entry_name)
             VALUES (?1, 5, 5678, ?2, 6, 'page/001.jpg')",
            params![
                virtual_source_key,
                source.join("nested/book.zip").to_string_lossy().as_ref()
            ],
        )
        .unwrap();
        set_tags_with_applied_at(
            &source_data,
            &virtual_source_key,
            &[("VirtualZulu", 200), ("VirtualAlpha", 500)],
        );
        let video = Connection::open(source_data.join("video_bookmarks.db")).unwrap();
        video
            .execute(
                "INSERT INTO video_bookmarks (path, pts_secs, title, created_at)
                 VALUES (?1, 12.5, '場面', 99)",
                [crate::path_key::normalize_keep_drive(
                    &source.join("clip.mp4"),
                )],
            )
            .unwrap();
        let book = Connection::open(source_data.join("book_bookmarks.db")).unwrap();
        let book_path = source.join("nested/book.zip");
        book.execute(
            "INSERT INTO book_bookmarks
                (container_key, container_path, container_kind, page_kind, page_value,
                 page_key, page_index_hint, created_at_ms, title)
             VALUES (?1, ?2, 'zip', 'archive_entry', 'page/001.jpg',
                     'page/001.jpg', 0, 777, '表紙')",
            params![
                crate::path_key::normalize_keep_drive(&book_path),
                book_path.to_string_lossy().as_ref()
            ],
        )
        .unwrap();

        let cancel = AtomicBool::new(false);
        let exported = export_at(&source_data, &source, true, &cancel, no_progress).unwrap();
        assert_eq!(exported.ratings, 2);
        copy_sidecar_bundle(&source, &destination);
        // 実アプリと同様、rollback-journal DB のアイドル接続が開いたままでも別 worker
        // 接続から attached transaction を実行できることを確認する。WAL の tags.db
        // connection は UI から worker へ移して閉じた後に import_at を呼ぶ。
        let _open_rating =
            crate::rating_db::RatingDb::open_at(destination_data.join("rating.db")).unwrap();
        let _open_video = crate::video_bookmarks::VideoBookmarkDb::open_at(
            &destination_data.join("video_bookmarks.db"),
        )
        .unwrap();
        let _open_book = Connection::open(destination_data.join("book_bookmarks.db")).unwrap();
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        assert_eq!(
            rating(&destination_data, &destination.join("a.jpg")),
            Some(4)
        );
        assert_eq!(
            tags(&destination_data, &destination.join("a.jpg")),
            vec!["Zulu", "Alpha"]
        );
        let physical_destination_key =
            crate::path_key::normalize_keep_drive(&destination.join("a.jpg"));
        assert_eq!(
            tags_with_applied_at(&destination_data, &physical_destination_key),
            vec![("Zulu".to_string(), 100), ("Alpha".to_string(), 300)]
        );

        let virtual_destination_key = format!(
            "{}::page/001.jpg",
            crate::path_key::normalize_keep_drive(&destination.join("nested/book.zip"))
        );
        let conn = Connection::open(destination_data.join("rating.db")).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT stars FROM ratings WHERE path = ?1",
                [&virtual_destination_key],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            5
        );
        assert_eq!(
            tags_with_applied_at(&destination_data, &virtual_destination_key),
            vec![
                ("VirtualZulu".to_string(), 200),
                ("VirtualAlpha".to_string(), 500),
            ]
        );
        let destination_tags =
            crate::tags_db::TagsDb::open_at(&destination_data.join("tags.db")).unwrap();
        assert_eq!(
            destination_tags
                .find_exact("Alpha")
                .expect("physical tag summary")
                .last_applied_at,
            300
        );
        assert_eq!(
            destination_tags
                .find_exact("VirtualAlpha")
                .expect("virtual tag summary")
                .last_applied_at,
            500
        );
        assert_eq!(
            destination_tags
                .find_by_prefix("", 10)
                .into_iter()
                .map(|summary| (summary.tag, summary.last_applied_at))
                .collect::<Vec<_>>(),
            vec![
                ("VirtualAlpha".to_string(), 500),
                ("Alpha".to_string(), 300),
                ("VirtualZulu".to_string(), 200),
                ("Zulu".to_string(), 100),
            ],
            "recent-tag candidates must retain their pre-transfer ordering"
        );
        let video = Connection::open(destination_data.join("video_bookmarks.db")).unwrap();
        let video_row = video
            .query_row(
                "SELECT path, pts_secs, title, created_at FROM video_bookmarks",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, f64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            video_row,
            (
                crate::path_key::normalize_keep_drive(&destination.join("clip.mp4")),
                12.5,
                "場面".to_string(),
                99,
            )
        );
        let book = Connection::open(destination_data.join("book_bookmarks.db")).unwrap();
        let book_row = book
            .query_row(
                "SELECT container_key, container_path, page_value, title FROM book_bookmarks",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            book_row,
            (
                crate::path_key::normalize_keep_drive(&destination.join("nested/book.zip")),
                destination
                    .join("nested/book.zip")
                    .to_string_lossy()
                    .into_owned(),
                "page/001.jpg".to_string(),
                "表紙".to_string(),
            )
        );
    }

    #[test]
    fn timed_bookmark_thumbnails_round_trip_with_null_preserved() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        let source_video = source.join("clip.mp4");
        let destination_video = destination.join("clip.mp4");
        fs::write(&source_video, b"same-video").unwrap();
        fs::write(&destination_video, b"same-video").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        let source_key = crate::path_key::normalize_keep_drive(&source_video);
        Connection::open(source_data.join("video_bookmarks.db"))
            .unwrap()
            .execute(
                "INSERT INTO video_bookmarks
                    (path, pts_secs, title, thumb_webp, created_at)
                 VALUES (?1, 1.5, 'thumb', ?2, 10),
                        (?1, 3.0, 'null', NULL, 20)",
                params![source_key, b"webp-bookmark-thumb".as_slice()],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        let manifest = read_manifest(&source, &cancel).unwrap();
        let bookmarks = &manifest
            .entries
            .iter()
            .find(|entry| entry.path == "clip.mp4")
            .unwrap()
            .timed_bookmarks;
        assert_eq!(bookmarks.len(), 2);
        assert!(bookmarks[0].thumb_webp_base64.is_some());
        assert!(bookmarks[1].thumb_webp_base64.is_none());

        copy_sidecar_bundle(&source, &destination);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 0);
        let destination_key = crate::path_key::normalize_keep_drive(&destination_video);
        let conn = Connection::open(destination_data.join("video_bookmarks.db")).unwrap();
        let mut statement = conn
            .prepare(
                "SELECT thumb_webp FROM video_bookmarks
                  WHERE path = ?1 ORDER BY pts_secs",
            )
            .unwrap();
        let thumbs = statement
            .query_map([destination_key], |row| row.get::<_, Option<Vec<u8>>>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(thumbs, vec![Some(b"webp-bookmark-thumb".to_vec()), None]);
    }

    #[test]
    fn physical_tag_decision_state_round_trips_without_suppressing_undecided_seed() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        for name in ["decided-empty.jpg", "undecided.jpg", "tagged.jpg"] {
            fs::write(source.join(name), name.as_bytes()).unwrap();
            fs::write(destination.join(name), name.as_bytes()).unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        let source_decided =
            crate::path_key::normalize_keep_drive(&source.join("decided-empty.jpg"));
        let source_tagged = crate::path_key::normalize_keep_drive(&source.join("tagged.jpg"));
        set_tag_state(&source_data, &source_decided);
        set_tags_with_applied_at(&source_data, &source_tagged, &[("new-tag", 456)]);
        for name in ["decided-empty.jpg", "undecided.jpg", "tagged.jpg"] {
            let key = crate::path_key::normalize_keep_drive(&destination.join(name));
            set_tags_with_applied_at(&destination_data, &key, &[("stale", 1)]);
        }

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        let manifest = read_manifest(&source, &cancel).unwrap();
        for (path, decided) in [
            ("decided-empty.jpg", true),
            ("undecided.jpg", false),
            ("tagged.jpg", true),
        ] {
            assert_eq!(
                manifest
                    .entries
                    .iter()
                    .find(|entry| entry.path == path)
                    .unwrap()
                    .tags_decided,
                decided,
                "unexpected tag decision state for {path}"
            );
        }

        copy_sidecar_bundle(&source, &destination);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 0);
        let destination_decided =
            crate::path_key::normalize_keep_drive(&destination.join("decided-empty.jpg"));
        let destination_undecided =
            crate::path_key::normalize_keep_drive(&destination.join("undecided.jpg"));
        let destination_tagged =
            crate::path_key::normalize_keep_drive(&destination.join("tagged.jpg"));
        assert!(tags(&destination_data, &destination.join("decided-empty.jpg")).is_empty());
        assert!(tag_state_exists(&destination_data, &destination_decided));
        assert!(tags(&destination_data, &destination.join("undecided.jpg")).is_empty());
        assert!(!tag_state_exists(&destination_data, &destination_undecided));
        assert_eq!(
            tags(&destination_data, &destination.join("tagged.jpg")),
            vec!["new-tag"]
        );
        assert!(tag_state_exists(&destination_data, &destination_tagged));
    }

    #[test]
    fn zip_and_pdf_virtual_tag_decision_state_round_trips() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        for name in ["book.zip", "book.pdf"] {
            fs::write(source.join(name), name.as_bytes()).unwrap();
            fs::write(destination.join(name), name.as_bytes()).unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        let zip_members = ["decided.jpg", "undecided.jpg", "tagged.jpg"];
        let pdf_members = ["page_0", "page_1", "page_2"];
        let source_zip_base = crate::path_key::normalize_keep_drive(&source.join("book.zip"));
        let source_pdf_base = crate::path_key::normalize_keep_drive(&source.join("book.pdf"));
        let source_zip_keys =
            zip_members.map(|member| canonical_virtual_item_key(&source_zip_base, member));
        let source_pdf_keys =
            pdf_members.map(|member| canonical_virtual_item_key(&source_pdf_base, member));
        let ratings = Connection::open(source_data.join("rating.db")).unwrap();
        for (key, member) in source_zip_keys.iter().zip(zip_members) {
            ratings
                .execute(
                    "INSERT INTO ratings (path, stars, kind, entry_name)
                     VALUES (?1, 4, 6, ?2)",
                    params![key, member],
                )
                .unwrap();
        }
        for (page_num, key) in source_pdf_keys.iter().enumerate() {
            ratings
                .execute(
                    "INSERT INTO ratings (path, stars, kind, page_num)
                     VALUES (?1, 4, 7, ?2)",
                    params![key, page_num as i64],
                )
                .unwrap();
        }
        set_tag_state(&source_data, &source_zip_keys[0]);
        set_tag_state(&source_data, &source_pdf_keys[0]);
        set_tags_with_applied_at(&source_data, &source_zip_keys[2], &[("zip-tag", 300)]);
        set_tags_with_applied_at(&source_data, &source_pdf_keys[2], &[("pdf-tag", 400)]);

        let destination_zip_base =
            crate::path_key::normalize_keep_drive(&destination.join("book.zip"));
        let destination_pdf_base =
            crate::path_key::normalize_keep_drive(&destination.join("book.pdf"));
        let destination_zip_keys =
            zip_members.map(|member| canonical_virtual_item_key(&destination_zip_base, member));
        let destination_pdf_keys =
            pdf_members.map(|member| canonical_virtual_item_key(&destination_pdf_base, member));
        for key in destination_zip_keys
            .iter()
            .chain(destination_pdf_keys.iter())
        {
            set_tags_with_applied_at(&destination_data, key, &[("stale", 1)]);
        }

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        let manifest = read_manifest(&source, &cancel).unwrap();
        for (path, members) in [("book.zip", &zip_members), ("book.pdf", &pdf_members)] {
            let entry = manifest
                .entries
                .iter()
                .find(|entry| entry.path == path)
                .unwrap();
            for (member, decided) in members.iter().zip([true, false, true]) {
                assert_eq!(
                    entry
                        .virtual_items
                        .iter()
                        .find(|item| item.member_key == *member)
                        .unwrap()
                        .tags_decided,
                    decided,
                    "unexpected tag decision state for {path}::{member}"
                );
            }
        }

        copy_sidecar_bundle(&source, &destination);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 0);
        for (keys, expected_tag) in [
            (&destination_zip_keys, "zip-tag"),
            (&destination_pdf_keys, "pdf-tag"),
        ] {
            assert!(tags_with_applied_at(&destination_data, &keys[0]).is_empty());
            assert!(tag_state_exists(&destination_data, &keys[0]));
            assert!(tags_with_applied_at(&destination_data, &keys[1]).is_empty());
            assert!(!tag_state_exists(&destination_data, &keys[1]));
            assert_eq!(
                tags_with_applied_at(&destination_data, &keys[2]),
                vec![(
                    expected_tag.to_string(),
                    if expected_tag == "zip-tag" { 300 } else { 400 }
                )]
            );
            assert!(tag_state_exists(&destination_data, &keys[2]));
        }
    }

    #[test]
    fn converted_archive_pages_round_trip_via_environment_local_cache_key() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        let source_archive = source.join("book.7z");
        let destination_archive = destination.join("book.7z");
        fs::write(&source_archive, b"same-archive").unwrap();
        fs::write(&destination_archive, b"same-archive").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        let source_cache =
            crate::archive_cache::cache_zip_path_for_data_dir(&source_data, &source_archive);
        fs::create_dir_all(source_cache.parent().unwrap()).unwrap();
        fs::write(&source_cache, b"converted-zip").unwrap();
        let source_metadata = fs::metadata(&source_archive).unwrap();
        let source_mtime = source_metadata
            .modified()
            .ok()
            .and_then(system_time_ms)
            .unwrap()
            .div_euclid(1000);
        let archive_cache = Connection::open(source_data.join("archive_cache.db")).unwrap();
        archive_cache
            .execute_batch(
                "CREATE TABLE converted_archives (
                    src_path_key TEXT PRIMARY KEY,
                    src_mtime INTEGER NOT NULL,
                    src_size INTEGER NOT NULL,
                    cached_zip_path TEXT NOT NULL
                 );",
            )
            .unwrap();
        archive_cache
            .execute(
                "INSERT INTO converted_archives
                    (src_path_key, src_mtime, src_size, cached_zip_path)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    crate::path_key::normalize(&source_archive),
                    source_mtime,
                    source_metadata.len() as i64,
                    source_cache.to_string_lossy().as_ref(),
                ],
            )
            .unwrap();

        let source_page = canonical_virtual_item_key(
            &crate::path_key::normalize_keep_drive(&source_cache),
            "Pages/Cover.JPG",
        );
        Connection::open(source_data.join("rating.db"))
            .unwrap()
            .execute(
                "INSERT INTO ratings
                    (path, stars, rated_at_ms, source_path, kind, entry_name)
                 VALUES (?1, 5, 123, ?2, 6, 'Pages/Cover.JPG')",
                params![source_page, source_archive.to_string_lossy().as_ref()],
            )
            .unwrap();
        Connection::open(source_data.join("rotation.db"))
            .unwrap()
            .execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, 270)",
                [&source_page],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        let exported = read_manifest(&source, &cancel).unwrap();
        let archive_entry = exported
            .entries
            .iter()
            .find(|entry| entry.path == "book.7z")
            .unwrap();
        assert_eq!(
            archive_entry.virtual_key_base,
            PortableVirtualKeyBase::ConvertedCache
        );
        assert_eq!(archive_entry.virtual_items.len(), 1);

        copy_sidecar_bundle(&source, &destination);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 0);
        let destination_cache = crate::archive_cache::cache_zip_path_for_data_dir(
            &destination_data,
            &destination_archive,
        );
        let destination_page = canonical_virtual_item_key(
            &crate::path_key::normalize_keep_drive(&destination_cache),
            "Pages/Cover.JPG",
        );
        assert_eq!(
            Connection::open(destination_data.join("rating.db"))
                .unwrap()
                .query_row(
                    "SELECT stars FROM ratings WHERE path = ?1",
                    [&destination_page],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            5
        );
        assert_eq!(
            Connection::open(destination_data.join("rotation.db"))
                .unwrap()
                .query_row(
                    "SELECT angle FROM rotations WHERE path = ?1",
                    [&destination_page],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            270
        );
    }

    #[test]
    fn converted_archive_container_states_round_trip_via_environment_local_cache_key() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        let source_archive = source.join("book.rar");
        let destination_archive = destination.join("book.rar");
        fs::write(&source_archive, b"same-rar").unwrap();
        fs::write(&destination_archive, b"same-rar").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_shift(&source_data, &source_archive, "vol01", "vol01/cover.jpg");
        set_composition(
            &source_data,
            &source_archive,
            "",
            PortableMediaKind::ConvertibleArchive,
            &archive_composition("root.jpg"),
        );
        set_composition(
            &source_data,
            &source_archive,
            "vol01",
            PortableMediaKind::ConvertibleArchive,
            &archive_composition("vol01/cover.jpg"),
        );

        let source_cache_key = crate::path_key::normalize(
            &crate::archive_cache::cache_zip_path_for_data_dir(&source_data, &source_archive),
        );
        let source_nested_key = join_container_key(&source_cache_key, "vol01");
        let trim = crate::view_trim::ViewTrimBookState {
            preference: crate::view_trim::ViewTrimBookPreference::Manual,
            book_settings: crate::view_trim::ViewTrimBookSettings {
                enabled: true,
                single: crate::view_trim::ViewTrimMargins {
                    left: 0.01,
                    top: 0.02,
                    right: 0.03,
                    bottom: 0.04,
                },
                ..Default::default()
            },
        };
        let trim_json = serde_json::to_string(&trim).unwrap();
        let spread = Connection::open(source_data.join("spread.db")).unwrap();
        spread
            .execute(
                "INSERT INTO spreads (path, mode, flow, direction) VALUES (?1, 2, 1, 1), (?2, 3, 2, 0)",
                params![source_cache_key, source_nested_key],
            )
            .unwrap();
        let view_trim = Connection::open(source_data.join("view_trim.db")).unwrap();
        view_trim
            .execute(
                "INSERT INTO view_trim_books (book_key, state_json) VALUES (?1, ?3), (?2, ?3)",
                params![source_cache_key, source_nested_key, trim_json],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        let exported = export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        assert_eq!(exported.container_states, 2);
        assert_eq!(exported.compositions, 2);
        let manifest = read_manifest(&source, &cancel).unwrap();
        let archive_entry = manifest
            .entries
            .iter()
            .find(|entry| entry.path == "book.rar")
            .unwrap();
        assert_eq!(
            archive_entry.container_key_base,
            PortableVirtualKeyBase::ConvertedCache
        );
        assert!(archive_entry.container_state.spread.is_some());
        assert!(archive_entry.container_state.view_trim.is_some());
        assert_eq!(
            archive_entry
                .composition_family
                .as_ref()
                .unwrap()
                .scopes
                .len(),
            2
        );
        let shift_family = archive_entry.spread_shift_family.as_ref().unwrap();
        assert_eq!(shift_family.scopes.len(), 1);
        assert_eq!(shift_family.scopes[0].scope_prefix, "vol01");
        assert_eq!(archive_entry.nested_containers.len(), 1);

        let destination_source_key = crate::path_key::normalize(&destination_archive);
        let destination_cache_key =
            crate::path_key::normalize(&crate::archive_cache::cache_zip_path_for_data_dir(
                &destination_data,
                &destination_archive,
            ));
        let old_trim_json =
            serde_json::to_string(&crate::view_trim::ViewTrimBookState::default()).unwrap();
        let destination_spread = Connection::open(destination_data.join("spread.db")).unwrap();
        for base in [&destination_source_key, &destination_cache_key] {
            destination_spread
                .execute(
                    "INSERT INTO spreads (path, mode, flow, direction) VALUES (?1, 1, 1, 0), (?2, 1, 1, 0)",
                    params![base, join_container_key(base, "vol01")],
                )
                .unwrap();
        }
        let destination_trim = Connection::open(destination_data.join("view_trim.db")).unwrap();
        for base in [&destination_source_key, &destination_cache_key] {
            destination_trim
                .execute(
                    "INSERT INTO view_trim_books (book_key, state_json) VALUES (?1, ?3), (?2, ?3)",
                    params![base, join_container_key(base, "vol01"), old_trim_json],
                )
                .unwrap();
        }

        copy_sidecar_bundle(&source, &destination);
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        assert_eq!(
            imported.committed.spread_keys,
            BTreeSet::from([
                destination_source_key.clone(),
                join_container_key(&destination_source_key, "vol01"),
                destination_cache_key.clone(),
                join_container_key(&destination_cache_key, "vol01"),
            ])
        );
        assert_eq!(imported.skipped_kind_mismatch, 0);
        assert_eq!(imported.committed.spread_shift_additions, 1);
        assert_eq!(imported.committed.composition_additions, 2);
        assert_eq!(
            imported.committed.composition_observation_roots,
            BTreeSet::from([destination_archive.clone()])
        );
        let logical_compositions = read_composition_family_at(
            &destination_data,
            &destination_archive,
            &crate::book_scope::BookScopeCoverage::Family,
        )
        .unwrap();
        assert!(logical_compositions.contains_key(""));
        assert!(logical_compositions.contains_key("vol01"));
        assert!(
            read_composition_family_at(
                &destination_data,
                &crate::archive_cache::cache_zip_path_for_data_dir(
                    &destination_data,
                    &destination_archive
                ),
                &crate::book_scope::BookScopeCoverage::Family,
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            imported.committed.spread_shift_observation_roots,
            BTreeSet::from([destination_archive.clone()])
        );
        let logical_shifts = read_spread_shift_family_at(
            &destination_data,
            &destination_archive,
            &crate::book_scope::BookScopeCoverage::Family,
        )
        .unwrap();
        assert!(logical_shifts.contains_key("vol01"));
        let destination_nested_key = join_container_key(&destination_cache_key, "vol01");
        assert_eq!(
            destination_spread
                .query_row(
                    "SELECT mode, flow, direction FROM spreads WHERE path = ?1",
                    [&destination_cache_key],
                    |row| Ok((
                        row.get::<_, i32>(0)?,
                        row.get::<_, i32>(1)?,
                        row.get::<_, i32>(2)?
                    ))
                )
                .unwrap(),
            (2, 1, 1)
        );
        assert_eq!(
            destination_spread
                .query_row(
                    "SELECT mode, flow, direction FROM spreads WHERE path = ?1",
                    [&destination_nested_key],
                    |row| Ok((
                        row.get::<_, i32>(0)?,
                        row.get::<_, i32>(1)?,
                        row.get::<_, i32>(2)?
                    ))
                )
                .unwrap(),
            (3, 2, 0)
        );
        assert_eq!(
            destination_spread
                .query_row(
                    "SELECT COUNT(*) FROM spreads WHERE path = ?1 OR (path >= ?1 || '/' AND path < ?1 || '0')",
                    [&destination_source_key],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            destination_trim
                .query_row(
                    "SELECT COUNT(*) FROM view_trim_books WHERE book_key = ?1 OR (book_key >= ?1 || '/' AND book_key < ?1 || '0')",
                    [&destination_source_key],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        for key in [&destination_cache_key, &destination_nested_key] {
            assert_eq!(
                destination_trim
                    .query_row(
                        "SELECT state_json FROM view_trim_books WHERE book_key = ?1",
                        [key],
                        |row| row.get::<_, String>(0)
                    )
                    .unwrap(),
                trim_json
            );
        }
    }

    #[test]
    fn container_state_export_rejects_source_and_cache_origin_conflict() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        let archive = root.join("book.rar");
        fs::write(&archive, b"rar").unwrap();
        init_data_dir(&data);
        let source_key = crate::path_key::normalize(&archive);
        let cache_key = crate::path_key::normalize(
            &crate::archive_cache::cache_zip_path_for_data_dir(&data, &archive),
        );
        Connection::open(data.join("spread.db"))
            .unwrap()
            .execute(
                "INSERT INTO spreads (path, mode, flow, direction) VALUES (?1, 2, 1, 1)",
                [&source_key],
            )
            .unwrap();
        Connection::open(data.join("view_trim.db"))
            .unwrap()
            .execute(
                "INSERT INTO view_trim_books (book_key, state_json) VALUES (?1, ?2)",
                params![
                    cache_key,
                    serde_json::to_string(&crate::view_trim::ViewTrimBookState::default()).unwrap()
                ],
            )
            .unwrap();

        let error =
            export_at(&data, &root, false, &AtomicBool::new(false), no_progress).unwrap_err();
        assert!(matches!(
            error,
            TransferError::Database(message)
                if message.contains("source key")
                    && message.contains("cache key")
                    && message.contains("book.rar")
                    && message.contains("直接閲覧と変換キャッシュの両方で編集")
        ));
    }

    #[test]
    fn zip_and_directory_container_states_round_trip_via_source_keys() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(source.join("folder-book")).unwrap();
        fs::create_dir_all(destination.join("folder-book")).unwrap();
        fs::write(source.join("folder-book/001.jpg"), b"page").unwrap();
        fs::write(destination.join("folder-book/001.jpg"), b"page").unwrap();
        fs::write(source.join("book.zip"), b"zip").unwrap();
        fs::write(destination.join("book.zip"), b"zip").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        let source_folder_key = crate::path_key::normalize(&source.join("folder-book"));
        let source_zip_key = crate::path_key::normalize(&source.join("book.zip"));
        Connection::open(source_data.join("spread.db"))
            .unwrap()
            .execute(
                "INSERT INTO spreads (path, mode, flow, direction) VALUES (?1, 4, 2, 0), (?2, 2, 1, 1)",
                params![source_folder_key, source_zip_key],
            )
            .unwrap();
        let trim_json = serde_json::to_string(&crate::view_trim::ViewTrimBookState {
            preference: crate::view_trim::ViewTrimBookPreference::None,
            ..Default::default()
        })
        .unwrap();
        Connection::open(source_data.join("view_trim.db"))
            .unwrap()
            .execute(
                "INSERT INTO view_trim_books (book_key, state_json) VALUES (?1, ?2)",
                params![source_zip_key, trim_json],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        let exported = export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        assert_eq!(exported.container_states, 2);
        let manifest = read_manifest(&source, &cancel).unwrap();
        for path in ["folder-book", "book.zip"] {
            assert_eq!(
                manifest
                    .entries
                    .iter()
                    .find(|entry| entry.path == path)
                    .unwrap()
                    .container_key_base,
                PortableVirtualKeyBase::Source
            );
        }

        copy_sidecar_bundle(&source, &destination);
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        let destination_folder_key = crate::path_key::normalize(&destination.join("folder-book"));
        let destination_zip_key = crate::path_key::normalize(&destination.join("book.zip"));
        let spread = Connection::open(destination_data.join("spread.db")).unwrap();
        assert_eq!(
            spread
                .query_row(
                    "SELECT mode, flow, direction FROM spreads WHERE path = ?1",
                    [&destination_folder_key],
                    |row| Ok((
                        row.get::<_, i32>(0)?,
                        row.get::<_, i32>(1)?,
                        row.get::<_, i32>(2)?
                    ))
                )
                .unwrap(),
            (4, 2, 0)
        );
        assert_eq!(
            spread
                .query_row(
                    "SELECT mode, flow, direction FROM spreads WHERE path = ?1",
                    [&destination_zip_key],
                    |row| Ok((
                        row.get::<_, i32>(0)?,
                        row.get::<_, i32>(1)?,
                        row.get::<_, i32>(2)?
                    ))
                )
                .unwrap(),
            (2, 1, 1)
        );
        let destination_cache_key =
            crate::path_key::normalize(&crate::archive_cache::cache_zip_path_for_data_dir(
                &destination_data,
                &destination.join("book.zip"),
            ));
        assert_eq!(
            spread
                .query_row(
                    "SELECT COUNT(*) FROM spreads WHERE path = ?1",
                    [&destination_cache_key],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            Connection::open(destination_data.join("view_trim.db"))
                .unwrap()
                .query_row(
                    "SELECT state_json FROM view_trim_books WHERE book_key = ?1",
                    [&destination_zip_key],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            trim_json
        );
    }

    #[test]
    fn independent_spread_preferences_round_trip_without_materializing_spread_rows() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        let source_book = source.join("book.zip");
        let destination_book = destination.join("book.zip");
        fs::write(&source_book, b"same-book").unwrap();
        fs::write(&destination_book, b"same-book").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        let source_key = crate::path_key::normalize(&source_book);
        let source_nested = join_container_key(&source_key, "nested");
        let source_spread = Connection::open(source_data.join("spread.db")).unwrap();
        source_spread
            .execute(
                "INSERT INTO final_cover_spreads (path, preference) VALUES (?1, 2), (?2, 0)",
                params![&source_key, &source_nested],
            )
            .unwrap();
        source_spread
            .execute(
                "INSERT INTO singleton_spread_endpoint_placements (path, first_preference, last_preference) VALUES (?1, 1, 2), (?2, 0, 0)",
                params![&source_key, &source_nested],
            )
            .unwrap();
        source_spread
            .execute(
                "INSERT INTO page_alone_preferences (path, after_cover_preference, last_preference) VALUES (?1, 2, 1), (?2, 0, 0)",
                params![&source_key, &source_nested],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        let exported = export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        assert_eq!(exported.container_states, 2);
        let manifest = read_manifest(&source, &cancel).unwrap();
        let entry = manifest
            .entries
            .iter()
            .find(|entry| entry.path == "book.zip")
            .unwrap();
        assert!(entry.container_state.spread.is_none());
        assert_eq!(
            entry.container_state.final_cover_spread,
            Some(crate::settings::FinalCoverSpreadPreference::Off)
        );
        assert_eq!(
            entry.nested_containers[0].state.final_cover_spread,
            Some(crate::settings::FinalCoverSpreadPreference::FollowGlobal)
        );
        assert_eq!(
            entry.container_state.singleton_spread_endpoints,
            Some(crate::settings::SingletonSpreadEndpointPreferences {
                first: crate::settings::SingletonSpreadPlacementPreference::Place,
                last: crate::settings::SingletonSpreadPlacementPreference::Center,
            })
        );
        assert_eq!(
            entry.nested_containers[0].state.singleton_spread_endpoints,
            Some(crate::settings::SingletonSpreadEndpointPreferences::default())
        );
        assert_eq!(
            entry.container_state.page_alone_preferences,
            Some(crate::settings::PageAlonePreferences {
                after_cover: crate::settings::PageAlonePreference::Off,
                last: crate::settings::PageAlonePreference::On,
            })
        );
        assert_eq!(
            entry.nested_containers[0].state.page_alone_preferences,
            Some(crate::settings::PageAlonePreferences::default())
        );

        copy_sidecar_bundle(&source, &destination);
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        let destination_key = crate::path_key::normalize(&destination_book);
        let destination_nested = PathBuf::from(join_container_key(&destination_key, "nested"));
        let destination_absent = PathBuf::from(join_container_key(&destination_key, "absent"));
        let spread =
            crate::spread_db::SpreadDb::open_at(&destination_data.join("spread.db")).unwrap();
        assert_eq!(spread.count(), 2);
        assert!(spread.get(&destination_book).is_none());
        assert_eq!(
            Connection::open(destination_data.join("spread.db"))
                .unwrap()
                .query_row("SELECT COUNT(*) FROM spreads", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            spread.get_final_cover_spread_preference_with_fallback(
                &destination_nested,
                Some(&destination_book),
            ),
            crate::settings::FinalCoverSpreadPreference::FollowGlobal
        );
        assert_eq!(
            spread.get_final_cover_spread_preference_with_fallback(
                &destination_absent,
                Some(&destination_book),
            ),
            crate::settings::FinalCoverSpreadPreference::Off
        );
        assert_eq!(
            spread
                .get_singleton_spread_endpoint_preferences_with_fallback(
                    &destination_nested,
                    Some(&destination_book),
                )
                .unwrap(),
            crate::settings::SingletonSpreadEndpointPreferences::default()
        );
        assert_eq!(
            spread
                .get_singleton_spread_endpoint_preferences_with_fallback(
                    &destination_absent,
                    Some(&destination_book),
                )
                .unwrap(),
            crate::settings::SingletonSpreadEndpointPreferences {
                first: crate::settings::SingletonSpreadPlacementPreference::Place,
                last: crate::settings::SingletonSpreadPlacementPreference::Center,
            }
        );
        assert_eq!(
            spread
                .get_page_alone_preferences_with_fallback(
                    &destination_nested,
                    Some(&destination_book)
                )
                .unwrap(),
            crate::settings::PageAlonePreferences::default()
        );
        assert_eq!(
            spread
                .get_page_alone_preferences_with_fallback(
                    &destination_absent,
                    Some(&destination_book)
                )
                .unwrap(),
            crate::settings::PageAlonePreferences {
                after_cover: crate::settings::PageAlonePreference::Off,
                last: crate::settings::PageAlonePreference::On,
            }
        );
    }

    #[test]
    fn released_v7_v8_bundle_import_preserves_root_and_nested_explicit_follow_global() {
        for version in [RELEASED_FORMAT_VERSION, PREVIOUS_FORMAT_VERSION] {
            let temp = tempfile::TempDir::new().unwrap();
            let source = temp.path().join("source");
            let destination = temp.path().join("destination");
            let source_data = temp.path().join("source-data");
            let destination_data = temp.path().join("destination-data");
            fs::create_dir_all(&source).unwrap();
            fs::create_dir_all(&destination).unwrap();
            let source_book = source.join("book.zip");
            let destination_book = destination.join("book.zip");
            fs::write(&source_book, b"same-book").unwrap();
            fs::write(&destination_book, b"same-book").unwrap();
            init_data_dir(&source_data);
            init_data_dir(&destination_data);
            let source_key = crate::path_key::normalize(&source_book);
            let source_nested = join_container_key(&source_key, "nested");
            Connection::open(source_data.join("spread.db")).unwrap().execute(
            "INSERT INTO singleton_spread_endpoint_placements(path, first_preference, last_preference) VALUES (?1, 0, 0), (?2, 0, 0)",
            params![&source_key, &source_nested],
        ).unwrap();
            let cancel = AtomicBool::new(false);
            export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
            copy_sidecar_bundle(&source, &destination);
            rewrite_root_shard_entries(&destination, &cancel, |entry| {
                let convert = |state: &mut PortableContainerState| {
                    state.page_alone_preferences = None;
                    if state.singleton_spread_endpoints.take().is_some() {
                        state.singleton_spread_placement =
                            Some(crate::settings::SingletonSpreadPlacementPreference::FollowGlobal);
                    }
                };
                convert(&mut entry.container_state);
                for nested in &mut entry.nested_containers {
                    convert(&mut nested.state);
                }
            });
            let bundle_dir = destination.join(SIDECAR_FILENAME);
            let manifest_path = bundle_dir.join(BUNDLE_MANIFEST_FILENAME);
            let mut manifest: BundleManifest =
                serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
            manifest.version = version;
            let shard_path = bundle_generation_dir(&bundle_dir, &manifest.generation)
                .join(SHARDS_DIRNAME)
                .join(shard_filename("."));
            let contents = fs::read_to_string(&shard_path).unwrap();
            let mut lines = contents.lines();
            let mut header: ShardHeader = serde_json::from_str(lines.next().unwrap()).unwrap();
            header.version = version;
            let rewritten = std::iter::once(serde_json::to_string(&header).unwrap())
                .chain(lines.map(str::to_owned))
                .collect::<Vec<_>>()
                .join("\n")
                + "\n";
            fs::write(&shard_path, rewritten).unwrap();
            fs::write(
                &manifest_path,
                serde_json::to_vec_pretty(&manifest).unwrap(),
            )
            .unwrap();
            let imported =
                import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
            assert_eq!(imported.failed_entries, 0);
            let dest_key = crate::path_key::normalize(&destination_book);
            let dest_nested = join_container_key(&dest_key, "nested");
            let conn = Connection::open(destination_data.join("spread.db")).unwrap();
            for key in [dest_key, dest_nested] {
                assert_eq!(conn.query_row(
                "SELECT first_preference, last_preference FROM singleton_spread_endpoint_placements WHERE path = ?1",
                [key],
                |row| Ok((row.get::<_, i32>(0)?, row.get::<_, i32>(1)?)),
            ).unwrap(), (0, 0));
            }
            let spread =
                crate::spread_db::SpreadDb::open_at(&destination_data.join("spread.db")).unwrap();
            assert_eq!(
                spread
                    .get_page_alone_preferences_with_fallback(&destination_book, None)
                    .unwrap(),
                crate::settings::PageAlonePreferences::default()
            );
        }
    }

    #[test]
    fn converted_archive_pages_survive_cache_prune_before_export() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        let source_archive = source.join("book.7z");
        let destination_archive = destination.join("book.7z");
        fs::write(&source_archive, b"same-archive").unwrap();
        fs::write(&destination_archive, b"same-archive").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        let source_cache =
            crate::archive_cache::cache_zip_path_for_data_dir(&source_data, &source_archive);
        fs::create_dir_all(source_cache.parent().unwrap()).unwrap();
        fs::write(&source_cache, b"converted-zip").unwrap();
        let source_metadata = fs::metadata(&source_archive).unwrap();
        let source_mtime = source_metadata
            .modified()
            .ok()
            .and_then(system_time_ms)
            .unwrap()
            .div_euclid(1000);
        let archive_cache = Connection::open(source_data.join("archive_cache.db")).unwrap();
        archive_cache
            .execute_batch(
                "CREATE TABLE converted_archives (
                    src_path_key TEXT PRIMARY KEY,
                    src_mtime INTEGER NOT NULL,
                    src_size INTEGER NOT NULL,
                    cached_zip_path TEXT NOT NULL
                 );",
            )
            .unwrap();
        archive_cache
            .execute(
                "INSERT INTO converted_archives
                    (src_path_key, src_mtime, src_size, cached_zip_path)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    crate::path_key::normalize(&source_archive),
                    source_mtime,
                    source_metadata.len() as i64,
                    source_cache.to_string_lossy().as_ref(),
                ],
            )
            .unwrap();

        let source_page = canonical_virtual_item_key(
            &crate::path_key::normalize_keep_drive(&source_cache),
            "Pages/Cover.JPG",
        );
        Connection::open(source_data.join("rating.db"))
            .unwrap()
            .execute(
                "INSERT INTO ratings
                    (path, stars, rated_at_ms, source_path, kind, entry_name)
                 VALUES (?1, 5, 123, ?2, 6, 'Pages/Cover.JPG')",
                params![source_page, source_archive.to_string_lossy().as_ref()],
            )
            .unwrap();
        Connection::open(source_data.join("rotation.db"))
            .unwrap()
            .execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, 270)",
                [&source_page],
            )
            .unwrap();

        archive_cache
            .execute(
                "DELETE FROM converted_archives WHERE src_path_key = ?1",
                [crate::path_key::normalize(&source_archive)],
            )
            .unwrap();
        drop(archive_cache);
        fs::remove_file(&source_cache).unwrap();

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        let exported = read_manifest(&source, &cancel).unwrap();
        let archive_entry = exported
            .entries
            .iter()
            .find(|entry| entry.path == "book.7z")
            .unwrap();
        assert_eq!(
            archive_entry.virtual_key_base,
            PortableVirtualKeyBase::ConvertedCache
        );
        assert_eq!(archive_entry.virtual_items.len(), 1);

        copy_sidecar_bundle(&source, &destination);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 0);
        let destination_cache = crate::archive_cache::cache_zip_path_for_data_dir(
            &destination_data,
            &destination_archive,
        );
        let destination_page = canonical_virtual_item_key(
            &crate::path_key::normalize_keep_drive(&destination_cache),
            "Pages/Cover.JPG",
        );
        assert_eq!(
            Connection::open(destination_data.join("rating.db"))
                .unwrap()
                .query_row(
                    "SELECT stars FROM ratings WHERE path = ?1",
                    [&destination_page],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            5
        );
        assert_eq!(
            Connection::open(destination_data.join("rotation.db"))
                .unwrap()
                .query_row(
                    "SELECT angle FROM rotations WHERE path = ?1",
                    [&destination_page],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            270
        );
    }

    #[test]
    fn direct_read_rar_source_page_metadata_round_trips_without_cache_remap() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        let source_archive = source.join("book.rar");
        let destination_archive = destination.join("book.rar");
        fs::write(&source_archive, b"same-rar").unwrap();
        fs::write(&destination_archive, b"same-rar").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        // 有効な変換cache行が残っていても、実際にsource keyで観測したページ情報を優先する。
        let source_cache =
            crate::archive_cache::cache_zip_path_for_data_dir(&source_data, &source_archive);
        fs::create_dir_all(source_cache.parent().unwrap()).unwrap();
        fs::write(&source_cache, b"converted-zip").unwrap();
        let source_metadata = fs::metadata(&source_archive).unwrap();
        let source_mtime = source_metadata
            .modified()
            .ok()
            .and_then(system_time_ms)
            .unwrap()
            .div_euclid(1000);
        let archive_cache = Connection::open(source_data.join("archive_cache.db")).unwrap();
        archive_cache
            .execute_batch(
                "CREATE TABLE converted_archives (
                    src_path_key TEXT PRIMARY KEY,
                    src_mtime INTEGER NOT NULL,
                    src_size INTEGER NOT NULL,
                    cached_zip_path TEXT NOT NULL
                 );",
            )
            .unwrap();
        archive_cache
            .execute(
                "INSERT INTO converted_archives
                    (src_path_key, src_mtime, src_size, cached_zip_path)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    crate::path_key::normalize(&source_archive),
                    source_mtime,
                    source_metadata.len() as i64,
                    source_cache.to_string_lossy().as_ref(),
                ],
            )
            .unwrap();

        let source_page = canonical_virtual_item_key(
            &crate::path_key::normalize_keep_drive(&source_archive),
            "Pages/Cover.JPG",
        );
        Connection::open(source_data.join("rating.db"))
            .unwrap()
            .execute(
                "INSERT INTO ratings
                    (path, stars, rated_at_ms, source_path, kind, entry_name)
                 VALUES (?1, 4, 123, ?2, 6, 'Pages/Cover.JPG')",
                params![source_page, source_archive.to_string_lossy().as_ref()],
            )
            .unwrap();
        set_tags_with_applied_at(&source_data, &source_page, &[("直読み", 456)]);
        Connection::open(source_data.join("rotation.db"))
            .unwrap()
            .execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, 90)",
                [&source_page],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        let exported = read_manifest(&source, &cancel).unwrap();
        let archive_entry = exported
            .entries
            .iter()
            .find(|entry| entry.path == "book.rar")
            .unwrap();
        assert_eq!(
            archive_entry.virtual_key_base,
            PortableVirtualKeyBase::Source
        );
        assert_eq!(archive_entry.virtual_items.len(), 1);

        let destination_cache = crate::archive_cache::cache_zip_path_for_data_dir(
            &destination_data,
            &destination_archive,
        );
        let destination_cache_page = canonical_virtual_item_key(
            &crate::path_key::normalize_keep_drive(&destination_cache),
            "Pages/Cover.JPG",
        );
        Connection::open(destination_data.join("rating.db"))
            .unwrap()
            .execute(
                "INSERT INTO ratings
                    (path, stars, rated_at_ms, source_path, kind, entry_name)
                 VALUES (?1, 1, 1, ?2, 6, 'Pages/Cover.JPG')",
                params![
                    destination_cache_page,
                    destination_archive.to_string_lossy().as_ref()
                ],
            )
            .unwrap();
        set_tags_with_applied_at(
            &destination_data,
            &destination_cache_page,
            &[("旧cache", 1)],
        );
        Connection::open(destination_data.join("rotation.db"))
            .unwrap()
            .execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, 270)",
                [&destination_cache_page],
            )
            .unwrap();

        copy_sidecar_bundle(&source, &destination);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 0);
        let destination_page = canonical_virtual_item_key(
            &crate::path_key::normalize_keep_drive(&destination_archive),
            "Pages/Cover.JPG",
        );
        assert_eq!(
            Connection::open(destination_data.join("rating.db"))
                .unwrap()
                .query_row(
                    "SELECT stars FROM ratings WHERE path = ?1",
                    [&destination_page],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            4
        );
        assert_eq!(
            tags_with_applied_at(&destination_data, &destination_page),
            vec![("直読み".to_string(), 456)]
        );
        assert_eq!(
            Connection::open(destination_data.join("rotation.db"))
                .unwrap()
                .query_row(
                    "SELECT angle FROM rotations WHERE path = ?1",
                    [&destination_page],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            90
        );

        assert_eq!(
            Connection::open(destination_data.join("rating.db"))
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM ratings WHERE path = ?1",
                    [&destination_cache_page],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert!(tags_with_applied_at(&destination_data, &destination_cache_page).is_empty());
        assert_eq!(
            Connection::open(destination_data.join("tags.db"))
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM tag_item_state WHERE item_key = ?1",
                    [&destination_cache_page],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            Connection::open(destination_data.join("rotation.db"))
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM rotations WHERE path = ?1",
                    [&destination_cache_page],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
    }

    #[test]
    fn converted_archive_source_and_cache_page_metadata_are_a_conflict() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        let archive = root.join("book.7z");
        fs::write(&archive, b"archive").unwrap();
        init_data_dir(&data);

        let source_page = canonical_virtual_item_key(
            &crate::path_key::normalize_keep_drive(&archive),
            "page.jpg",
        );
        let cache = crate::archive_cache::cache_zip_path_for_data_dir(&data, &archive);
        let cache_page =
            canonical_virtual_item_key(&crate::path_key::normalize_keep_drive(&cache), "page.jpg");
        Connection::open(data.join("rating.db"))
            .unwrap()
            .execute(
                "INSERT INTO ratings (path, stars, kind, entry_name)
                 VALUES (?1, 5, 6, 'page.jpg')",
                [&source_page],
            )
            .unwrap();
        Connection::open(data.join("rotation.db"))
            .unwrap()
            .execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, 90)",
                [&cache_page],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        assert!(matches!(
            export_at(&data, &root, false, &cancel, no_progress),
            Err(TransferError::Database(message))
                if message.contains("source key")
                    && message.contains("cache key")
                    && message.contains("book.7z")
                    && message.contains("直接閲覧と変換キャッシュの両方で編集")
        ));
    }

    #[test]
    fn converted_archive_export_reports_archive_cache_open_and_query_failures() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("book.7z"), b"archive").unwrap();
        init_data_dir(&data);
        let cache_db = data.join("archive_cache.db");
        let cancel = AtomicBool::new(false);

        fs::create_dir(&cache_db).unwrap();
        assert!(matches!(
            export_at(&data, &root, false, &cancel, no_progress),
            Err(TransferError::Database(message))
                if message.contains("archive_cache.db")
        ));
        fs::remove_dir(&cache_db).unwrap();

        Connection::open(&cache_db)
            .unwrap()
            .execute_batch("CREATE TABLE unrelated (id INTEGER PRIMARY KEY);")
            .unwrap();
        assert!(matches!(
            export_at(&data, &root, false, &cancel, no_progress),
            Err(TransferError::Database(message))
                if message.contains("archive_cache.db") && message.contains("book.7z")
        ));
    }

    #[test]
    fn mixed_case_virtual_member_uses_one_canonical_key_for_all_databases() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("library");
        let data_dir = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("book.zip"), b"zip").unwrap();
        init_data_dir(&data_dir);

        let mixed_member = r"Pages\Cover.JPG";
        let mixed_container = r"Chapters\Volume.ONE";
        let manifest = Manifest {
            format: FORMAT_NAME.to_string(),
            version: FORMAT_VERSION,
            exported_at_ms: 123_000,
            recursive: false,
            sections: ManifestSections::default(),
            entries: vec![PortableEntry {
                path: "book.zip".to_string(),
                kind: PortableEntryKind::File,
                media_kind: PortableMediaKind::Zip,
                virtual_key_base: PortableVirtualKeyBase::Source,
                container_key_base: PortableVirtualKeyBase::Source,
                fingerprint: Some(FileFingerprint {
                    size: 3,
                    modified_ms: None,
                }),
                rating: None,
                tags: Vec::new(),
                tags_decided: false,
                timed_bookmarks: Vec::new(),
                book_bookmarks: Vec::new(),
                page_state: PortablePageState::default(),
                container_state: PortableContainerState::default(),
                spread_shift_family: None,
                composition_family: None,
                auto_tags: None,
                ai_caption: None,
                transcript: None,
                nested_containers: vec![PortableNestedContainer {
                    member_key: mixed_container.to_string(),
                    state: PortableContainerState {
                        spread: Some(PortableSpreadState {
                            mode: 2,
                            flow: 0,
                            direction: 1,
                        }),
                        ..PortableContainerState::default()
                    },
                }],
                video_pin: None,
                virtual_items: vec![PortableVirtualItem {
                    member_key: mixed_member.to_string(),
                    rating: Some(PortableRating {
                        stars: 4,
                        rated_at_ms: Some(456),
                        kind: Some("zip_image".to_string()),
                        entry_name: Some(mixed_member.to_string()),
                        page_num: None,
                        dir_prefix: None,
                        archive_format: None,
                        zipdir_is_archive: None,
                        zipdir_representative: None,
                    }),
                    tags: vec![PortableTag {
                        name: "MixedCase".to_string(),
                        applied_at: 456,
                    }],
                    tags_decided: true,
                    page_state: PortablePageState {
                        rotation_degrees: Some(90),
                        ..PortablePageState::default()
                    },
                }],
            }],
        };
        let cancel = AtomicBool::new(false);
        write_manifest_atomic(&root, &manifest, &cancel).unwrap();

        let base_key = crate::path_key::normalize_keep_drive(&root.join("book.zip"));
        let canonical_key = canonical_virtual_item_key(&base_key, mixed_member);
        let raw_key = format!("{base_key}::{mixed_member}");
        let summary = import_at(&data_dir, &root, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 0);

        let rating_db = Connection::open(data_dir.join("rating.db")).unwrap();
        assert_eq!(
            rating_db
                .query_row(
                    "SELECT stars FROM ratings WHERE path = ?1",
                    [&canonical_key],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            4
        );
        assert_eq!(
            rating_db
                .query_row(
                    "SELECT COUNT(*) FROM ratings WHERE path = ?1",
                    [&raw_key],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );

        let tags_db = crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db")).unwrap();
        assert_eq!(
            tags_db
                .get_item_tags(&canonical_key)
                .into_iter()
                .map(|tag| tag.tag)
                .collect::<Vec<_>>(),
            vec!["MixedCase"]
        );
        assert!(tags_db.get_item_tags(&raw_key).is_empty());

        let rotation_db = Connection::open(data_dir.join("rotation.db")).unwrap();
        assert_eq!(
            rotation_db
                .query_row(
                    "SELECT angle FROM rotations WHERE path = ?1",
                    [&canonical_key],
                    |row| row.get::<_, i32>(0)
                )
                .unwrap(),
            90
        );
        let snapshot = load_import_page_state_snapshot(&data_dir).unwrap();
        assert!(snapshot.rotated.contains_key(&canonical_key));
        let stripped_base = crate::path_key::normalize(&root.join("book.zip"));
        let canonical_container_key = join_container_key(&stripped_base, mixed_container);
        let raw_container_key = format!("{stripped_base}/{mixed_container}");
        let spread_db = Connection::open(data_dir.join("spread.db")).unwrap();
        assert_eq!(
            spread_db
                .query_row(
                    "SELECT mode FROM spreads WHERE path = ?1",
                    [&canonical_container_key],
                    |row| row.get::<_, i32>(0)
                )
                .unwrap(),
            2
        );
        assert_eq!(
            spread_db
                .query_row(
                    "SELECT COUNT(*) FROM spreads WHERE path = ?1",
                    [&raw_container_key],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
    }

    #[test]
    fn slash_variants_are_duplicate_virtual_and_nested_member_keys() {
        let virtual_item = |member_key: &str| PortableVirtualItem {
            member_key: member_key.to_string(),
            rating: None,
            tags: Vec::new(),
            tags_decided: false,
            page_state: PortablePageState::default(),
        };
        let nested_container = |member_key: &str| PortableNestedContainer {
            member_key: member_key.to_string(),
            state: PortableContainerState::default(),
        };
        let mut manifest = Manifest {
            format: FORMAT_NAME.to_string(),
            version: FORMAT_VERSION,
            exported_at_ms: 0,
            recursive: false,
            sections: ManifestSections::default(),
            entries: vec![PortableEntry {
                path: "book.zip".to_string(),
                kind: PortableEntryKind::File,
                media_kind: PortableMediaKind::Zip,
                virtual_key_base: PortableVirtualKeyBase::Source,
                container_key_base: PortableVirtualKeyBase::Source,
                fingerprint: Some(FileFingerprint {
                    size: 1,
                    modified_ms: None,
                }),
                rating: None,
                tags: Vec::new(),
                tags_decided: false,
                timed_bookmarks: Vec::new(),
                book_bookmarks: Vec::new(),
                page_state: PortablePageState::default(),
                container_state: PortableContainerState::default(),
                spread_shift_family: None,
                composition_family: None,
                auto_tags: None,
                ai_caption: None,
                transcript: None,
                nested_containers: Vec::new(),
                video_pin: None,
                virtual_items: vec![virtual_item("A/B"), virtual_item(r"A\B")],
            }],
        };
        assert!(matches!(
            validate_manifest(&manifest),
            Err(TransferError::Invalid(message))
                if message.contains("仮想項目キーが不正または重複")
        ));

        manifest.entries[0].virtual_items.clear();
        manifest.entries[0].nested_containers =
            vec![nested_container("A/B"), nested_container(r"A\B")];
        assert!(matches!(
            validate_manifest(&manifest),
            Err(TransferError::Invalid(message))
                if message.contains("仮想コンテナキーが不正または重複")
        ));
    }

    #[test]
    fn item_import_rolls_back_all_stores_on_late_write_failure() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("clip.mp4"), b"same-video").unwrap();
        fs::write(destination.join("clip.mp4"), b"same-video").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        let source_path = source.join("clip.mp4");
        set_rating(&source_data, &source_path, 5);
        Connection::open(source_data.join("video_pins.db"))
            .unwrap()
            .execute(
                "INSERT INTO video_pins (path, pin_pts_secs, thumb_webp, thumb_pts_secs)
                 VALUES (?1, 9.0, ?2, 9.0)",
                params![
                    crate::path_key::normalize_keep_drive(&source_path),
                    b"new-thumb".as_slice()
                ],
            )
            .unwrap();

        let destination_path = destination.join("clip.mp4");
        set_rating(&destination_data, &destination_path, 2);
        let video_pins = Connection::open(destination_data.join("video_pins.db")).unwrap();
        video_pins
            .execute(
                "INSERT INTO video_pins (path, pin_pts_secs, thumb_webp, thumb_pts_secs)
                 VALUES (?1, 1.0, ?2, 1.0)",
                params![
                    crate::path_key::normalize_keep_drive(&destination_path),
                    b"old-thumb".as_slice()
                ],
            )
            .unwrap();
        // video_pin is written after rating and all page/container stores.  A late
        // failure here must roll the main rating DB back through the same attached
        // transaction, not leave a partially imported physical item.
        video_pins
            .execute_batch(
                "CREATE TRIGGER fail_metadata_import_video_pin
                 BEFORE INSERT ON video_pins
                 BEGIN
                     SELECT RAISE(FAIL, 'injected late import failure');
                 END;",
            )
            .unwrap();
        drop(video_pins);

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        // The manifest also contains the root directory entry; only clip.mp4 is
        // fault-injected and must remain wholly at its previous state.
        assert_eq!(imported.applied_entries, 1);
        assert_eq!(imported.failed_entries, 1);
        assert_eq!(imported.committed.video_pins, 0);
        assert_eq!(imported.failed_items.len(), 1);
        assert_eq!(imported.failed_items[0].path, "clip.mp4");
        assert!(
            imported.failed_items[0]
                .reason
                .contains("injected late import failure")
        );
        assert_eq!(rating(&destination_data, &destination_path), Some(2));
        let video_pins = Connection::open(destination_data.join("video_pins.db")).unwrap();
        let old_pin = video_pins
            .query_row(
                "SELECT pin_pts_secs, thumb_webp FROM video_pins WHERE path = ?1",
                [crate::path_key::normalize_keep_drive(&destination_path)],
                |row| Ok((row.get::<_, f64>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )
            .unwrap();
        assert_eq!(old_pin, (1.0, b"old-thumb".to_vec()));
    }

    #[test]
    fn archive_folder_thumbnail_pin_round_trips() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("book.7z"), b"same-archive").unwrap();
        fs::write(destination.join("book.7z"), b"same-archive").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        Connection::open(source_data.join("folder_thumb_pins.db"))
            .unwrap()
            .execute(
                "INSERT INTO folder_thumb_pins
                    (container_key, source_kind, source_rel, source_entry, source_page)
                 VALUES (?1, 'archive', 'book.7z', NULL, NULL)",
                [crate::path_key::normalize_keep_drive(&source)],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 0);
        assert_eq!(
            Connection::open(destination_data.join("folder_thumb_pins.db"))
                .unwrap()
                .query_row(
                    "SELECT source_kind, source_rel FROM folder_thumb_pins WHERE container_key = ?1",
                    [crate::path_key::normalize_keep_drive(&destination)],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .unwrap(),
            ("archive".to_string(), "book.7z".to_string())
        );
    }

    #[test]
    fn unknown_folder_thumbnail_pin_kind_is_skipped_without_blocking_other_metadata() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("cover.jpg"), b"same-image").unwrap();
        fs::write(destination.join("cover.jpg"), b"same-image").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_rating(&source_data, &source.join("cover.jpg"), 5);
        Connection::open(source_data.join("folder_thumb_pins.db"))
            .unwrap()
            .execute(
                "INSERT INTO folder_thumb_pins
                    (container_key, source_kind, source_rel, source_entry, source_page)
                 VALUES (?1, 'image', 'cover.jpg', NULL, NULL)",
                [crate::path_key::normalize_keep_drive(&source)],
            )
            .unwrap();
        Connection::open(destination_data.join("folder_thumb_pins.db"))
            .unwrap()
            .execute(
                "INSERT INTO folder_thumb_pins
                    (container_key, source_kind, source_rel, source_entry, source_page)
                 VALUES (?1, 'image', 'cover.jpg', NULL, NULL)",
                [crate::path_key::normalize_keep_drive(&destination)],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        rewrite_root_shard_entries(&destination, &cancel, |entry| {
            if entry.path == "."
                && let Some(pin) = entry.container_state.folder_thumb_pin.as_mut()
            {
                pin.source_kind = "future-container".to_string();
            }
        });

        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 1);
        assert_eq!(summary.failed_items.len(), 1);
        assert_eq!(summary.failed_items[0].path, ".");
        assert!(summary.failed_items[0].reason.contains("future-container"));
        assert_eq!(
            rating(&destination_data, &destination.join("cover.jpg")),
            Some(5)
        );
        let existing_pin: (String, String) = Connection::open(
            destination_data.join("folder_thumb_pins.db"),
        )
        .unwrap()
        .query_row(
            "SELECT source_kind, source_rel FROM folder_thumb_pins WHERE container_key = ?1",
            [crate::path_key::normalize_keep_drive(&destination)],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
        assert_eq!(existing_pin, ("image".to_string(), "cover.jpg".to_string()));
    }

    #[test]
    fn v7_round_trip_is_self_contained_without_automatic_sidecar() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        let edited_image = "ChatGPT Image 2026年6月7日 15_49_45 (1).png";
        let image_book = Path::new("原神").join("ヨォーヨ");
        let image_book_page = "001.png";
        fs::create_dir_all(source.join(&image_book)).unwrap();
        fs::create_dir_all(destination.join(&image_book)).unwrap();
        for name in [edited_image, "book.zip", "clip.mp4"] {
            fs::write(source.join(name), name.as_bytes()).unwrap();
            fs::write(destination.join(name), name.as_bytes()).unwrap();
        }
        fs::write(
            source.join(&image_book).join(image_book_page),
            image_book_page.as_bytes(),
        )
        .unwrap();
        fs::write(
            destination.join(&image_book).join(image_book_page),
            image_book_page.as_bytes(),
        )
        .unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        assert!(!source.join(crate::sidecar::SIDECAR_FILENAME).exists());
        set_rating(&source_data, &source.join(edited_image), 3);
        set_tags(
            &source_data,
            &source.join(edited_image),
            &["AI", "テキスト注釈"],
        );

        let source_root = crate::path_key::normalize(&source);
        let source_root_keep = crate::path_key::normalize_keep_drive(&source);
        let source_image_book = crate::path_key::normalize(&source.join(&image_book));
        let source_image_book_keep =
            crate::path_key::normalize_keep_drive(&source.join(&image_book));
        let source_nested_book = join_container_key(
            &crate::path_key::normalize(&source.join("book.zip")),
            "特典用",
        );
        let source_nested_book_keep = join_container_key(
            &crate::path_key::normalize_keep_drive(&source.join("book.zip")),
            "特典用",
        );
        let image_key = crate::path_key::normalize_keep_drive(&source.join(edited_image));
        let virtual_key = format!(
            "{}::特典用/001.jpg",
            crate::path_key::normalize_keep_drive(&source.join("book.zip"))
        );
        Connection::open(source_data.join("video_bookmarks.db"))
            .unwrap()
            .execute(
                "INSERT INTO video_bookmarks (path, pts_secs, title, created_at)
                 VALUES (?1, 8.25, '虹色の場面', 99)",
                [crate::path_key::normalize_keep_drive(
                    &source.join("clip.mp4"),
                )],
            )
            .unwrap();
        Connection::open(source_data.join("book_bookmarks.db"))
            .unwrap()
            .execute(
                "INSERT INTO book_bookmarks
                    (container_key, container_path, container_kind, page_kind, page_value,
                     page_key, page_index_hint, created_at_ms, title)
                 VALUES (?1, ?2, 'zip', 'archive_entry', '特典用/001.jpg',
                         '特典用/001.jpg', 0, 777, '表紙')",
                params![
                    crate::path_key::normalize_keep_drive(&source.join("book.zip")),
                    source.join("book.zip").to_string_lossy().as_ref()
                ],
            )
            .unwrap();
        let spread = Connection::open(source_data.join("spread.db")).unwrap();
        for (path, mode, flow, direction) in [
            (&source_root, 2, 1, 1),
            (&source_image_book, 4, 2, 0),
            (&source_nested_book, 3, 2, 0),
        ] {
            spread
                .execute(
                    "INSERT INTO spreads (path, mode, flow, direction)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![path, mode, flow, direction],
                )
                .unwrap();
        }
        let book_trim = crate::view_trim::ViewTrimBookState {
            preference: crate::view_trim::ViewTrimBookPreference::Manual,
            book_settings: crate::view_trim::ViewTrimBookSettings {
                enabled: true,
                single: crate::view_trim::ViewTrimMargins {
                    left: 0.01,
                    top: 0.02,
                    right: 0.03,
                    bottom: 0.04,
                },
                ..Default::default()
            },
        };
        let page_trim = crate::view_trim::ViewTrimPageOverride::from_margins(
            crate::view_trim::ViewTrimMargins {
                left: 0.05,
                top: 0.06,
                right: 0.07,
                bottom: 0.08,
            },
        );
        let view_trim = Connection::open(source_data.join("view_trim.db")).unwrap();
        view_trim
            .execute(
                "INSERT INTO view_trim_books (book_key, state_json) VALUES (?1, ?2)",
                params![source_root, serde_json::to_string(&book_trim).unwrap()],
            )
            .unwrap();
        view_trim
            .execute(
                "INSERT INTO view_trim_pages (page_path, override_json) VALUES (?1, ?2)",
                params![image_key, serde_json::to_string(&page_trim).unwrap()],
            )
            .unwrap();
        Connection::open(source_data.join("rotation.db"))
            .unwrap()
            .execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, 90), (?2, 270)",
                params![image_key, virtual_key],
            )
            .unwrap();
        let mut adjustment = crate::adjustment::AdjustParams::default();
        adjustment.brightness = 12.0;
        adjustment.contrast = -8.0;
        adjustment.gamma = 1.2;
        adjustment.saturation = 15.0;
        adjustment.smart_sharpen = 24;
        let adjustment_json = serde_json::to_string(&adjustment).unwrap();
        Connection::open(source_data.join("adjustment.db"))
            .unwrap()
            .execute(
                "INSERT INTO page_params (page_path, params_json) VALUES (?1, ?2)",
                params![image_key, adjustment_json],
            )
            .unwrap();
        let erase_mask = crate::mask_db::compress_mask(&[true, false, false, true]);
        Connection::open(source_data.join("mask.db"))
            .unwrap()
            .execute(
                "INSERT INTO masks (path, mask_data, width, height, vectors)
                 VALUES (?1, ?2, 2, 2, '[]')",
                params![image_key, erase_mask],
            )
            .unwrap();
        let conceal_mask = crate::mask_db::compress_mask(&[false, true, true, false]);
        Connection::open(source_data.join("conceal.db"))
            .unwrap()
            .execute(
                "INSERT INTO conceal_entries
                    (page_path, bitmap_w, bitmap_h, bitmap_data, shapes)
                 VALUES (?1, 2, 2, ?2, '[]')",
                params![image_key, conceal_mask],
            )
            .unwrap();
        let local_layers = vec![local_adjust_core::LocalAdjustmentLayer::new(
            "修復／塗り",
            local_adjust_core::LocalMask::Full,
            local_adjust_core::LocalEffect::None,
        )];
        let local_layers_json = serde_json::to_string(&local_layers).unwrap();
        Connection::open(source_data.join("local_adjust.db"))
            .unwrap()
            .execute(
                "INSERT INTO local_adjust_pages (page_path, layers_json) VALUES (?1, ?2)",
                params![image_key, local_layers_json],
            )
            .unwrap();
        Connection::open(source_data.join("export_crop.db"))
            .unwrap()
            .execute(
                "INSERT INTO export_crop_pages
                    (page_path, min_x, min_y, max_x, max_y, aspect_mode,
                     source_width, source_height)
                 VALUES (?1, 63.3854256, 33.5276108, 1024.0, 1024.0, 'free',
                         2048, 1536)",
                [&image_key],
            )
            .unwrap();
        let mut text = comic_core::TextBlock {
            text: "ガーン".to_string(),
            size_px: 157.0,
            ..Default::default()
        };
        text.bold = true;
        let annotations = vec![comic_core::AnnotationObject::new_text(
            1,
            (701.0, 344.0),
            text,
        )];
        let annotations_json = serde_json::to_string(&annotations).unwrap();
        Connection::open(source_data.join("comic.db"))
            .unwrap()
            .execute(
                "INSERT INTO comic_entries (page_path, doc_version, doc_json)
                 VALUES (?1, 1, ?2)",
                params![image_key, annotations_json],
            )
            .unwrap();
        Connection::open(source_data.join("folder_thumb_pins.db"))
            .unwrap()
            .execute(
                "INSERT INTO folder_thumb_pins
                    (container_key, source_kind, source_rel, source_entry, source_page)
                 VALUES (?1, 'image', ?2, NULL, NULL)",
                params![source_root_keep, edited_image],
            )
            .unwrap();
        Connection::open(source_data.join("folder_thumb_pins.db"))
            .unwrap()
            .execute(
                "INSERT INTO folder_thumb_pins
                    (container_key, source_kind, source_rel, source_entry, source_page)
                 VALUES (?1, 'image', ?2, NULL, NULL)",
                params![source_image_book_keep, image_book_page],
            )
            .unwrap();
        Connection::open(source_data.join("folder_thumb_pins.db"))
            .unwrap()
            .execute(
                "INSERT INTO folder_thumb_pins
                    (container_key, source_kind, source_rel, source_entry, source_page)
                 VALUES (?1, 'zipentry', '', '特典用/001.jpg', NULL)",
                [&source_nested_book_keep],
            )
            .unwrap();
        Connection::open(source_data.join("video_pins.db"))
            .unwrap()
            .execute(
                "INSERT INTO video_pins (path, pin_pts_secs, thumb_webp, thumb_pts_secs)
                 VALUES (?1, 12.5, ?2, 12.5)",
                params![
                    crate::path_key::normalize_keep_drive(&source.join("clip.mp4")),
                    b"webp".as_slice()
                ],
            )
            .unwrap();

        let cancel = AtomicBool::new(false);
        let exported = export_at(&source_data, &source, true, &cancel, no_progress).unwrap();
        assert!(exported.page_states >= 2);
        assert!(exported.container_states >= 3);
        assert_eq!(exported.thumbnail_pins, 4);
        copy_sidecar_bundle(&source, &destination);
        let imported = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(imported.failed_entries, 0);
        assert_eq!(imported.committed.video_pins, 1);

        let destination_root = crate::path_key::normalize(&destination);
        let destination_root_keep = crate::path_key::normalize_keep_drive(&destination);
        let destination_image =
            crate::path_key::normalize_keep_drive(&destination.join(edited_image));
        let destination_virtual = format!(
            "{}::特典用/001.jpg",
            crate::path_key::normalize_keep_drive(&destination.join("book.zip"))
        );
        assert_eq!(
            rating(&destination_data, &destination.join(edited_image)),
            Some(3)
        );
        assert_eq!(
            tags(&destination_data, &destination.join(edited_image)),
            vec!["AI", "テキスト注釈"]
        );
        assert_eq!(
            Connection::open(destination_data.join("video_bookmarks.db"))
                .unwrap()
                .query_row(
                    "SELECT path, pts_secs, title FROM video_bookmarks",
                    [],
                    |row| Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, f64>(1)?,
                        row.get::<_, String>(2)?
                    ))
                )
                .unwrap(),
            (
                crate::path_key::normalize_keep_drive(&destination.join("clip.mp4")),
                8.25,
                "虹色の場面".to_string()
            )
        );
        assert_eq!(
            Connection::open(destination_data.join("book_bookmarks.db"))
                .unwrap()
                .query_row(
                    "SELECT container_key, page_value, title FROM book_bookmarks",
                    [],
                    |row| Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?
                    ))
                )
                .unwrap(),
            (
                crate::path_key::normalize_keep_drive(&destination.join("book.zip")),
                "特典用/001.jpg".to_string(),
                "表紙".to_string()
            )
        );
        assert_eq!(
            Connection::open(destination_data.join("spread.db"))
                .unwrap()
                .query_row(
                    "SELECT mode, flow, direction FROM spreads WHERE path = ?1",
                    [&destination_root],
                    |row| Ok((
                        row.get::<_, i32>(0)?,
                        row.get::<_, i32>(1)?,
                        row.get::<_, i32>(2)?
                    ))
                )
                .unwrap(),
            (2, 1, 1)
        );
        let destination_image_book = crate::path_key::normalize(&destination.join(&image_book));
        assert_eq!(
            Connection::open(destination_data.join("spread.db"))
                .unwrap()
                .query_row(
                    "SELECT mode, flow, direction FROM spreads WHERE path = ?1",
                    [&destination_image_book],
                    |row| Ok((
                        row.get::<_, i32>(0)?,
                        row.get::<_, i32>(1)?,
                        row.get::<_, i32>(2)?
                    ))
                )
                .unwrap(),
            (4, 2, 0)
        );
        let destination_nested_book = join_container_key(
            &crate::path_key::normalize(&destination.join("book.zip")),
            "特典用",
        );
        assert_eq!(
            Connection::open(destination_data.join("spread.db"))
                .unwrap()
                .query_row(
                    "SELECT mode, flow, direction FROM spreads WHERE path = ?1",
                    [&destination_nested_book],
                    |row| Ok((
                        row.get::<_, i32>(0)?,
                        row.get::<_, i32>(1)?,
                        row.get::<_, i32>(2)?
                    ))
                )
                .unwrap(),
            (3, 2, 0)
        );
        let destination_view_trim =
            Connection::open(destination_data.join("view_trim.db")).unwrap();
        assert_eq!(
            destination_view_trim
                .query_row(
                    "SELECT state_json FROM view_trim_books WHERE book_key = ?1",
                    [&destination_root],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            serde_json::to_string(&book_trim).unwrap()
        );
        assert_eq!(
            destination_view_trim
                .query_row(
                    "SELECT override_json FROM view_trim_pages WHERE page_path = ?1",
                    [&destination_image],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            serde_json::to_string(&page_trim).unwrap()
        );
        let rotations = Connection::open(destination_data.join("rotation.db")).unwrap();
        assert_eq!(
            rotations
                .query_row(
                    "SELECT angle FROM rotations WHERE path = ?1",
                    [&destination_image],
                    |row| row.get::<_, i32>(0)
                )
                .unwrap(),
            90
        );
        assert_eq!(
            rotations
                .query_row(
                    "SELECT angle FROM rotations WHERE path = ?1",
                    [&destination_virtual],
                    |row| row.get::<_, i32>(0)
                )
                .unwrap(),
            270
        );
        for (db, table, column) in [
            ("adjustment.db", "page_params", "page_path"),
            ("mask.db", "masks", "path"),
            ("conceal.db", "conceal_entries", "page_path"),
            ("local_adjust.db", "local_adjust_pages", "page_path"),
            ("export_crop.db", "export_crop_pages", "page_path"),
            ("comic.db", "comic_entries", "page_path"),
        ] {
            let count = Connection::open(destination_data.join(db))
                .unwrap()
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE {column} = ?1"),
                    [&destination_image],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap();
            assert_eq!(count, 1, "missing imported state in {db}");
        }
        assert_eq!(
            Connection::open(destination_data.join("adjustment.db"))
                .unwrap()
                .query_row(
                    "SELECT params_json FROM page_params WHERE page_path = ?1",
                    [&destination_image],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            adjustment_json
        );
        assert_eq!(
            Connection::open(destination_data.join("mask.db"))
                .unwrap()
                .query_row(
                    "SELECT mask_data, width, height, vectors FROM masks WHERE path = ?1",
                    [&destination_image],
                    |row| Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        row.get::<_, u32>(1)?,
                        row.get::<_, u32>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                )
                .unwrap(),
            (erase_mask, 2, 2, None)
        );
        assert_eq!(
            Connection::open(destination_data.join("conceal.db"))
                .unwrap()
                .query_row(
                    "SELECT bitmap_data, bitmap_w, bitmap_h, shapes
                       FROM conceal_entries WHERE page_path = ?1",
                    [&destination_image],
                    |row| Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        row.get::<_, u32>(1)?,
                        row.get::<_, u32>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                )
                .unwrap(),
            (conceal_mask, 2, 2, None)
        );
        assert_eq!(
            Connection::open(destination_data.join("local_adjust.db"))
                .unwrap()
                .query_row(
                    "SELECT layers_json FROM local_adjust_pages WHERE page_path = ?1",
                    [&destination_image],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            local_layers_json
        );
        assert_eq!(
            Connection::open(destination_data.join("comic.db"))
                .unwrap()
                .query_row(
                    "SELECT doc_version, doc_json FROM comic_entries WHERE page_path = ?1",
                    [&destination_image],
                    |row| Ok((row.get::<_, i32>(0)?, row.get::<_, String>(1)?))
                )
                .unwrap(),
            (1, annotations_json)
        );
        assert_eq!(
            Connection::open(destination_data.join("export_crop.db"))
                .unwrap()
                .query_row(
                    "SELECT min_x, min_y, max_x, max_y, aspect_mode,
                            source_width, source_height
                       FROM export_crop_pages WHERE page_path = ?1",
                    [&destination_image],
                    |row| Ok((
                        row.get::<_, f32>(0)?,
                        row.get::<_, f32>(1)?,
                        row.get::<_, f32>(2)?,
                        row.get::<_, f32>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                    ))
                )
                .unwrap(),
            (
                63.3854256,
                33.5276108,
                1024.0,
                1024.0,
                "free".to_string(),
                2048,
                1536,
            ),
            "crop coordinates and their source raster size must round-trip together"
        );
        assert_eq!(
            Connection::open(destination_data.join("folder_thumb_pins.db"))
                .unwrap()
                .query_row(
                    "SELECT source_kind, source_rel FROM folder_thumb_pins WHERE container_key = ?1",
                    [&destination_root_keep],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                )
                .unwrap(),
            ("image".to_string(), edited_image.to_string())
        );
        assert_eq!(
            Connection::open(destination_data.join("folder_thumb_pins.db"))
                .unwrap()
                .query_row(
                    "SELECT source_kind, source_rel FROM folder_thumb_pins WHERE container_key = ?1",
                    [crate::path_key::normalize_keep_drive(
                        &destination.join(&image_book)
                    )],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                )
                .unwrap(),
            ("image".to_string(), image_book_page.to_string())
        );
        assert_eq!(
            Connection::open(destination_data.join("folder_thumb_pins.db"))
                .unwrap()
                .query_row(
                    "SELECT source_kind, source_entry FROM folder_thumb_pins WHERE container_key = ?1",
                    [join_container_key(
                        &crate::path_key::normalize_keep_drive(&destination.join("book.zip")),
                        "特典用"
                    )],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                )
                .unwrap(),
            ("zipentry".to_string(), "特典用/001.jpg".to_string())
        );
        assert_eq!(
            Connection::open(destination_data.join("video_pins.db"))
                .unwrap()
                .query_row(
                    "SELECT pin_pts_secs, thumb_webp FROM video_pins WHERE path = ?1",
                    [crate::path_key::normalize_keep_drive(
                        &destination.join("clip.mp4")
                    )],
                    |row| Ok((row.get::<_, f64>(0)?, row.get::<_, Vec<u8>>(1)?))
                )
                .unwrap(),
            (12.5, b"webp".to_vec())
        );
        assert!(!destination.join(crate::sidecar::SIDECAR_FILENAME).exists());
    }

    #[test]
    fn import_clears_listed_empty_metadata_and_preserves_unlisted_items() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("listed.jpg"), b"x").unwrap();
        fs::write(destination.join("listed.jpg"), b"x").unwrap();
        fs::write(destination.join("unlisted.jpg"), b"y").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_rating(&destination_data, &destination.join("listed.jpg"), 5);
        set_tags(
            &destination_data,
            &destination.join("listed.jpg"),
            &["古い"],
        );
        let stale_virtual_key = format!(
            "{}::stale-page",
            crate::path_key::normalize_keep_drive(&destination.join("listed.jpg"))
        );
        Connection::open(destination_data.join("rating.db"))
            .unwrap()
            .execute(
                "INSERT INTO ratings (path, stars) VALUES (?1, 4)",
                [&stale_virtual_key],
            )
            .unwrap();
        crate::tags_db::TagsDb::open_at(&destination_data.join("tags.db"))
            .unwrap()
            .set_item_tags(
                &stale_virtual_key,
                ["古いページ"],
                crate::tags_db::source::EDIT,
            )
            .unwrap();
        set_rating(&destination_data, &destination.join("unlisted.jpg"), 3);

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let _summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();

        assert_eq!(
            rating(&destination_data, &destination.join("listed.jpg")),
            None
        );
        assert!(tags(&destination_data, &destination.join("listed.jpg")).is_empty());
        assert_eq!(
            Connection::open(destination_data.join("rating.db"))
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM ratings WHERE path = ?1",
                    [&stale_virtual_key],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert!(
            crate::tags_db::TagsDb::open_at(&destination_data.join("tags.db"))
                .unwrap()
                .get_item_tags(&stale_virtual_key)
                .is_empty()
        );
        assert_eq!(
            rating(&destination_data, &destination.join("unlisted.jpg")),
            Some(3)
        );
    }

    #[test]
    fn v6_and_older_bundles_are_rejected_with_supported_version_message() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.jpg"), b"x").unwrap();
        init_data_dir(&data);

        let cancel = AtomicBool::new(false);
        export_at(&data, &root, false, &cancel, no_progress).unwrap();
        let path = root.join(SIDECAR_FILENAME).join(BUNDLE_MANIFEST_FILENAME);
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for version in [6, 5] {
            json["version"] = serde_json::Value::from(version);
            fs::write(&path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
            assert!(matches!(
                inspect_import_at(&root, &cancel, no_progress),
                Err(TransferError::Invalid(message))
                    if message.contains("未対応のバージョン")
                        && message.contains(&version.to_string())
                    && message.contains("v7 / v8 / v9 / v10 / v11 / v12 / v13 / v14 / v15を受け入れます")
            ));
        }
    }

    #[test]
    fn v7_import_marks_existing_automatic_sidecar_as_consumed() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("a.jpg"), b"x").unwrap();
        fs::write(destination.join("a.jpg"), b"x").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let automatic_sidecar = destination.join(crate::sidecar::SIDECAR_FILENAME);
        fs::write(&automatic_sidecar, br#"{"version":1,"items":{}}"#).unwrap();
        let modified_secs = fs::metadata(&automatic_sidecar)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;

        import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        let folder_key = crate::adjustment_db::normalize_path(&destination);
        assert_eq!(
            Connection::open(destination_data.join("adjustment.db"))
                .unwrap()
                .query_row(
                    "SELECT sidecar_mtime FROM sidecar_sync WHERE folder_key = ?1",
                    [&folder_key],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            modified_secs
        );
        assert_eq!(
            Connection::open(destination_data.join("tags.db"))
                .unwrap()
                .query_row(
                    "SELECT sidecar_mtime FROM tag_sidecar_sync WHERE folder_key = ?1",
                    [&folder_key],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            modified_secs
        );
    }

    #[test]
    fn nonrecursive_export_does_not_include_nested_file() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("top.jpg"), b"x").unwrap();
        fs::write(root.join("nested/deep.jpg"), b"y").unwrap();
        init_data_dir(&data);
        let cancel = AtomicBool::new(false);
        let summary = export_at(&data, &root, false, &cancel, no_progress).unwrap();
        assert_eq!(summary.entries, 3); // root + immediate file + immediate directory
        let manifest = read_manifest(&root, &cancel).unwrap();
        assert!(
            !manifest
                .entries
                .iter()
                .any(|entry| entry.path == "nested/deep.jpg")
        );
    }

    #[test]
    fn recursive_export_writes_one_streaming_shard_per_folder() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::create_dir_all(root.join("empty")).unwrap();
        fs::write(root.join("root.jpg"), b"r").unwrap();
        fs::write(root.join("a/a.jpg"), b"a").unwrap();
        fs::write(root.join("a/b/b.jpg"), b"b").unwrap();
        init_data_dir(&data);

        let cancel = AtomicBool::new(false);
        let summary = export_at(&data, &root, true, &cancel, no_progress).unwrap();
        let manifest = read_bundle_manifest(&root, &cancel).unwrap();
        assert_eq!(summary.entries, 7);
        assert_eq!(manifest.entry_count, 7);
        assert_eq!(manifest.shard_count, 4);

        let shards = bundle_generation_dir(&root.join(SIDECAR_FILENAME), &manifest.generation)
            .join(SHARDS_DIRNAME);
        for (folder, records) in [(".", 4), ("a", 2), ("a/b", 1), ("empty", 0)] {
            let shard = shards.join(shard_filename(folder));
            assert!(shard.is_file(), "missing shard for {folder}");
            assert_eq!(
                fs::read_to_string(shard).unwrap().lines().count(),
                records + 1,
                "header + direct entries for {folder}"
            );
        }
    }

    #[test]
    fn export_metadata_batch_spans_many_small_folders() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        for index in 0..100 {
            let folder = root.join(format!("d{index:03}"));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("page.jpg"), b"x").unwrap();
        }
        init_data_dir(&data);

        let summary = export_at(&data, &root, true, &AtomicBool::new(false), no_progress).unwrap();
        assert_eq!(summary.entries, 201);
        assert_eq!(
            summary.metadata_batches, 1,
            "small folders must share one bounded metadata DB scope"
        );
    }

    #[test]
    fn second_pass_parse_failure_returns_committed_summary() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        for name in ["a.jpg", "b.jpg"] {
            fs::write(source.join(name), b"x").unwrap();
            fs::write(destination.join(name), b"x").unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);

        let manifest = read_bundle_manifest(&destination, &cancel).unwrap();
        let shard =
            bundle_generation_dir(&destination.join(SIDECAR_FILENAME), &manifest.generation)
                .join(SHARDS_DIRNAME)
                .join(shard_filename("."));
        let lines = fs::read_to_string(&shard).unwrap();
        let mut padded = String::new();
        for (index, line) in lines.lines().enumerate() {
            if index == 0 {
                padded.push_str(line);
            } else {
                let mut value: serde_json::Value = serde_json::from_str(line).unwrap();
                value
                    .as_object_mut()
                    .unwrap()
                    .insert("test_padding".to_string(), "x".repeat(64 * 1024).into());
                padded.push_str(&serde_json::to_string(&value).unwrap());
            }
            padded.push('\n');
        }
        fs::write(&shard, padded).unwrap();

        let mut truncated = false;
        let summary = import_at(&destination_data, &destination, &cancel, |progress| {
            if !truncated && progress.phase == TransferPhase::Importing && progress.processed == 1 {
                File::options()
                    .write(true)
                    .truncate(true)
                    .open(&shard)
                    .unwrap();
                truncated = true;
            }
        })
        .unwrap();

        assert!(truncated);
        assert!(summary.incomplete_error.is_some());
        assert!(summary.applied_entries >= 1);
    }

    #[test]
    fn export_crosses_streaming_batch_boundary_without_a_total_entry_cap() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        for index in 0..=EXPORT_BATCH_ENTRIES {
            fs::write(root.join(format!("{index:05}.jpg")), b"x").unwrap();
        }
        init_data_dir(&data);

        let cancel = AtomicBool::new(false);
        let summary = export_at(&data, &root, false, &cancel, no_progress).unwrap();
        let manifest = read_bundle_manifest(&root, &cancel).unwrap();
        let expected = EXPORT_BATCH_ENTRIES + 2; // root + batch boundaryを越えるfile群
        assert_eq!(summary.entries, expected);
        assert_eq!(manifest.entry_count, expected as u64);
        assert_eq!(manifest.shard_count, 1);
        assert_eq!(
            read_manifest(&root, &cancel).unwrap().entries.len(),
            expected
        );
    }

    struct TestImportClock {
        now: std::cell::Cell<std::time::Instant>,
    }

    impl TestImportClock {
        fn new() -> Self {
            Self {
                now: std::cell::Cell::new(std::time::Instant::now()),
            }
        }

        fn now(&self) -> std::time::Instant {
            self.now.get()
        }

        fn advance(&self, duration: std::time::Duration) {
            self.now.set(self.now.get() + duration);
        }
    }

    #[test]
    fn import_uses_bounded_outer_transactions_instead_of_per_item_commits() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        for index in 0..600 {
            let name = format!("{index:04}.jpg");
            fs::write(source.join(&name), b"x").unwrap();
            fs::write(destination.join(&name), b"x").unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);

        let clock = TestImportClock::new();
        let summary = import_at_with_clock(
            &destination_data,
            &destination,
            &cancel,
            no_progress,
            || clock.now(),
        )
        .unwrap();
        assert_eq!(summary.applied_entries, 601);
        assert_eq!(summary.transaction_batches, 3);
    }

    #[test]
    fn import_time_boundary_commits_at_deadline_and_resets_for_next_batch() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_rating(&source_data, &source, 4);
        Connection::open(source_data.join("rating.db"))
            .unwrap()
            .execute("UPDATE ratings SET kind = 2", [])
            .unwrap();
        for name in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
            fs::write(source.join(name), b"x").unwrap();
            fs::write(destination.join(name), b"x").unwrap();
            set_rating(&source_data, &source.join(name), 4);
        }
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let clock = TestImportClock::new();
        let mut seen = HashSet::new();
        let mut paths: Vec<PathBuf> = Vec::new();
        let summary = import_at_with_clock(
            &destination_data,
            &destination,
            &cancel,
            |progress| {
                if progress.phase != TransferPhase::Importing {
                    return;
                }
                let relative = progress.current_path.unwrap();
                if !seen.insert(relative.clone()) {
                    return; // The post-item callback repeats this path.
                }
                let path = if relative == "." {
                    destination.clone()
                } else {
                    destination.join(relative)
                };
                match paths.len() {
                    1 => clock.advance(
                        IMPORT_TRANSACTION_BATCH_TIME - std::time::Duration::from_millis(1),
                    ),
                    2 => {
                        assert_eq!(
                            rating(&destination_data, &paths[0]),
                            None,
                            "499ms must leave the first batch uncommitted"
                        );
                        clock.advance(std::time::Duration::from_millis(1));
                    }
                    3 => {
                        for previous in &paths {
                            assert_eq!(
                                rating(&destination_data, previous),
                                Some(4),
                                "500ms must publish the first three items"
                            );
                        }
                    }
                    4 => {
                        clock.advance(
                            IMPORT_TRANSACTION_BATCH_TIME - std::time::Duration::from_millis(1),
                        );
                        assert_eq!(
                            rating(&destination_data, &paths[3]),
                            None,
                            "the next batch gets a fresh deadline"
                        );
                    }
                    _ => {}
                }
                paths.push(path);
            },
            || clock.now(),
        )
        .unwrap();
        assert_eq!(paths.len(), 5);
        assert_eq!(summary.applied_entries, 5);
        assert_eq!(summary.transaction_batches, 2);
        for path in paths {
            assert_eq!(rating(&destination_data, &path), Some(4));
        }
    }

    #[test]
    fn manifest_count_mismatch_is_rejected_before_any_database_write() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("a.jpg"), b"x").unwrap();
        fs::write(destination.join("a.jpg"), b"x").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_rating(&source_data, &source.join("a.jpg"), 1);
        set_rating(&destination_data, &destination.join("a.jpg"), 5);

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let manifest_path = destination
            .join(SIDECAR_FILENAME)
            .join(BUNDLE_MANIFEST_FILENAME);
        let mut manifest: BundleManifest =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest.entry_count += 1;
        fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

        assert!(matches!(
            import_at(
                &destination_data,
                &destination,
                &cancel,
                no_progress
            ),
            Err(TransferError::Invalid(message)) if message.contains("manifest件数")
        ));
        assert_eq!(
            rating(&destination_data, &destination.join("a.jpg")),
            Some(5)
        );
    }

    #[test]
    fn export_reads_only_metadata_for_enumerated_items() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let outside = temp.path().join("outside");
        let data = temp.path().join("data");
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(root.join("inside.jpg"), b"x").unwrap();
        fs::write(root.join("nested/deep.jpg"), b"x").unwrap();
        fs::write(outside.join("other.jpg"), b"x").unwrap();
        init_data_dir(&data);
        set_rating(&data, &root.join("inside.jpg"), 1);
        set_rating(&data, &root.join("nested/deep.jpg"), 2);
        set_rating(&data, &outside.join("other.jpg"), 3);

        let cancel = AtomicBool::new(false);
        let mut read_rows = 0;
        let summary = export_at(&data, &root, false, &cancel, |progress| {
            if progress.phase == TransferPhase::ReadingMetadata {
                read_rows = read_rows.max(progress.processed);
            }
        })
        .unwrap();
        assert_eq!(summary.ratings, 1);
        assert_eq!(read_rows, 1);

        // Empty automatic-layer lookups above are not metadata rows. Once
        // records exist, count their actual rows, still only within this scope.
        let tags = crate::tags_db::TagsDb::open_at(&data.join("tags.db")).unwrap();
        for path in [
            root.join("inside.jpg"),
            root.join("nested/deep.jpg"),
            outside.join("other.jpg"),
        ] {
            let key = crate::tags_db::item_key_for_path(&path);
            tags.connection().execute(
                "INSERT INTO auto_tag_items (item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at) VALUES (?1,1,'model','vocab',0.2,0,0,'',0,1,0,0,0,1)",
                [&key],
            ).unwrap();
            for tag in ["one", "two"] {
                crate::auto_tag_store::test_insert_tag(
                    tags.connection(),
                    &key,
                    tag,
                    "general",
                    0.9,
                )
                .unwrap();
            }
            tags.connection()
                .execute("INSERT INTO auto_tag_hidden VALUES (?1,'hidden',1)", [&key])
                .unwrap();
        }
        drop(tags);
        let mut read_rows = 0;
        let summary = export_at(&data, &root, false, &cancel, |progress| {
            if progress.phase == TransferPhase::ReadingMetadata {
                read_rows = read_rows.max(progress.processed);
            }
        })
        .unwrap();
        assert_eq!(summary.ratings, 1);
        assert_eq!(summary.auto_tags, 1);
        assert_eq!(
            read_rows, 5,
            "one rating + one automatic record + two terms + one hidden term; no nested/outside rows"
        );
    }

    #[test]
    fn metadata_scope_query_seeks_rating_path_index() {
        let temp = tempfile::TempDir::new().unwrap();
        let data = temp.path().join("data");
        init_data_dir(&data);
        let mut scope = HashMap::new();
        scope.insert("c:/photos/a.jpg".to_string(), 0);
        let cancel = AtomicBool::new(false);
        let mut conn = open_readonly(&data.join("rating.db")).unwrap();
        prepare_metadata_scope(&mut conn, &scope, &scope, &cancel).unwrap();
        let mut stmt = conn
            .prepare(
                "EXPLAIN QUERY PLAN
                 SELECT r.path
                   FROM metadata_transfer_scope AS s
                  CROSS JOIN ratings AS r
                  WHERE r.path = s.item_key
                 UNION ALL
                 SELECT r.path
                   FROM metadata_transfer_scope AS s
                  CROSS JOIN ratings AS r
                  WHERE r.path >= s.virtual_lower AND r.path < s.virtual_upper",
            )
            .unwrap();
        let details = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(
            details.iter().any(|detail| detail.contains("SEARCH r")),
            "query plan should seek the ratings path index: {details:?}"
        );
        assert!(
            details.iter().all(|detail| !detail.contains("SCAN r")),
            "query plan must not scan the global ratings table: {details:?}"
        );
    }

    #[test]
    fn family_delete_uses_indexed_range_and_keeps_neighbor_keys() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE values_by_key (item_key TEXT PRIMARY KEY);
             INSERT INTO values_by_key VALUES
                ('c:/book.zip'),
                ('c:/book.zip::page/1.jpg'),
                ('c:/book.zip::page/2.jpg'),
                ('c:/book.zip:;neighbor'),
                ('c:/book.zipx::page/1.jpg');",
        )
        .unwrap();
        let mut plan = conn
            .prepare(
                "EXPLAIN QUERY PLAN
                 DELETE FROM values_by_key
                  WHERE item_key = ?1
                     OR (item_key >= ?1 || '::' AND item_key < ?1 || ':;')",
            )
            .unwrap();
        let details = plan
            .query_map(["c:/book.zip"], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(
            details.iter().any(|detail| detail.contains("SEARCH")),
            "family delete should seek the primary-key index: {details:?}"
        );
        assert!(
            details.iter().all(|detail| !detail.contains("SCAN")),
            "family delete must not scan the global table: {details:?}"
        );

        delete_key_family(&conn, "values_by_key", "item_key", "c:/book.zip").unwrap();
        let remaining = conn
            .prepare("SELECT item_key FROM values_by_key ORDER BY item_key")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            remaining,
            vec![
                "c:/book.zip:;neighbor".to_string(),
                "c:/book.zipx::page/1.jpg".to_string()
            ]
        );
    }

    #[test]
    fn export_scan_observes_cancel_between_directory_entries() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        for index in 0..16 {
            fs::write(root.join(format!("{index:02}.jpg")), b"x").unwrap();
        }
        init_data_dir(&data);
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            export_at(&data, &root, false, &cancel, |progress| {
                if progress.phase == TransferPhase::Scanning {
                    cancel.store(true, Ordering::Relaxed);
                }
            }),
            Err(TransferError::Cancelled)
        ));
        assert!(!root.join(SIDECAR_FILENAME).exists());
    }

    #[test]
    fn recursive_export_rejects_excessive_depth_instead_of_truncating() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        let mut nested = root.clone();
        for index in 0..=MAX_RECURSION_DEPTH {
            nested.push(format!("d{index}"));
            fs::create_dir(&nested).unwrap();
        }
        init_data_dir(&data);
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            export_at(&data, &root, true, &cancel, no_progress),
            Err(TransferError::Invalid(message)) if message.contains("深すぎます")
        ));
        assert!(!root.join(SIDECAR_FILENAME).exists());
    }

    #[test]
    fn recursive_export_reports_skipped_reparse_directories() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let outside = temp.path().join("outside");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("hidden.jpg"), b"x").unwrap();
        let link = root.join("linked");
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&outside, &link).is_err() {
            return;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        init_data_dir(&data);

        let summary = export_at(&data, &root, true, &AtomicBool::new(false), no_progress).unwrap();
        assert_eq!(summary.skipped_reparse_directories, 1);
        assert_eq!(summary.skipped_reparse_paths, vec!["linked".to_string()]);
        let manifest = read_manifest(&root, &AtomicBool::new(false)).unwrap();
        assert!(manifest.entries.iter().any(|entry| entry.path == "linked"));
        assert!(
            manifest
                .entries
                .iter()
                .all(|entry| entry.path != "linked/hidden.jpg")
        );
    }

    #[test]
    fn sidecar_writer_rejects_data_beyond_its_limit() {
        let cancel = AtomicBool::new(false);
        let mut output = Vec::new();
        let mut writer = CancelWriter {
            inner: &mut output,
            cancel: &cancel,
            written: 0,
            max_bytes: 3,
        };
        assert!(writer.write_all(b"1234").is_err());
        assert!(output.is_empty());
    }

    #[test]
    fn export_cancel_preserves_existing_sidecar() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.jpg"), b"x").unwrap();
        fs::write(root.join(SIDECAR_FILENAME), b"old").unwrap();
        init_data_dir(&data);
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            export_at(&data, &root, false, &cancel, no_progress),
            Err(TransferError::Cancelled)
        ));
        assert_eq!(fs::read(root.join(SIDECAR_FILENAME)).unwrap(), b"old");
    }

    #[test]
    fn export_cancel_preserves_published_bundle_generation() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.jpg"), b"x").unwrap();
        init_data_dir(&data);
        let cancel = AtomicBool::new(false);
        export_at(&data, &root, false, &cancel, no_progress).unwrap();
        let manifest_path = root.join(SIDECAR_FILENAME).join(BUNDLE_MANIFEST_FILENAME);
        let before = fs::read(&manifest_path).unwrap();
        let before_manifest: BundleManifest = serde_json::from_slice(&before).unwrap();

        assert!(matches!(
            export_at(&data, &root, false, &cancel, |progress| {
                if progress.phase == TransferPhase::Scanning {
                    cancel.store(true, Ordering::Relaxed);
                }
            }),
            Err(TransferError::Cancelled)
        ));
        assert_eq!(fs::read(&manifest_path).unwrap(), before);
        assert!(inspect_import_at(&root, &AtomicBool::new(false), no_progress).is_ok());
        let generations = fs::read_dir(root.join(SIDECAR_FILENAME).join(GENERATIONS_DIRNAME))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(generations.len(), 1);
        assert_eq!(generations[0].to_string_lossy(), before_manifest.generation);
    }

    #[test]
    fn successful_reexport_atomically_switches_to_the_new_generation() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.jpg"), b"a").unwrap();
        init_data_dir(&data);
        let cancel = AtomicBool::new(false);
        export_at(&data, &root, false, &cancel, no_progress).unwrap();
        let first = read_bundle_manifest(&root, &cancel).unwrap();

        fs::write(root.join("b.jpg"), b"b").unwrap();
        export_at(&data, &root, false, &cancel, no_progress).unwrap();
        let second = read_bundle_manifest(&root, &cancel).unwrap();
        assert_ne!(first.generation, second.generation);
        assert_eq!(second.entry_count, 3);
        let bundle = root.join(SIDECAR_FILENAME);
        assert!(!bundle_generation_dir(&bundle, &first.generation).exists());
        assert!(bundle_generation_dir(&bundle, &second.generation).is_dir());
    }

    #[test]
    fn successful_reexport_collects_unpublished_generations() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.jpg"), b"a").unwrap();
        init_data_dir(&data);
        let cancel = AtomicBool::new(false);
        export_at(&data, &root, false, &cancel, no_progress).unwrap();

        let bundle = root.join(SIDECAR_FILENAME);
        let stale = uuid::Uuid::new_v4().simple().to_string();
        let stale_dir = bundle_generation_dir(&bundle, &stale);
        fs::create_dir_all(stale_dir.join(SHARDS_DIRNAME)).unwrap();
        fs::write(
            stale_dir.join(SHARDS_DIRNAME).join(shard_filename("old")),
            vec![1_u8; 1024],
        )
        .unwrap();

        export_at(&data, &root, false, &cancel, no_progress).unwrap();
        assert!(!stale_dir.exists());
        let active = read_bundle_manifest(&root, &cancel).unwrap().generation;
        let generations = fs::read_dir(bundle.join(GENERATIONS_DIRNAME))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(generations, vec![active]);
    }

    #[test]
    fn old_generation_cleanup_preserves_unknown_files() {
        let temp = tempfile::tempdir().unwrap();
        let stale = uuid::Uuid::new_v4().simple().to_string();
        let keep = uuid::Uuid::new_v4().simple().to_string();
        let generation = bundle_generation_dir(temp.path(), &stale);
        let shards = generation.join(SHARDS_DIRNAME);
        fs::create_dir_all(&shards).unwrap();
        fs::write(generation.join("orphan.bin"), b"user").unwrap();
        fs::write(shards.join("memo.txt"), b"user").unwrap();
        fs::write(shards.join(shard_filename("old")), b"owned").unwrap();
        cleanup_bundle_generations(temp.path(), &keep);
        assert!(generation.join("orphan.bin").is_file());
        assert!(shards.join("memo.txt").is_file());
        assert!(!shards.join(shard_filename("old")).exists());
    }

    #[test]
    fn import_cancel_keeps_completed_entries_without_touching_remaining_entries() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        for name in ["a.jpg", "b.jpg"] {
            fs::write(source.join(name), b"x").unwrap();
            fs::write(destination.join(name), b"x").unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_rating(&source_data, &source.join("a.jpg"), 1);
        set_rating(&source_data, &source.join("b.jpg"), 2);
        set_rating(&destination_data, &destination.join("a.jpg"), 4);
        set_rating(&destination_data, &destination.join("b.jpg"), 5);

        let export_cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &export_cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);

        let import_cancel = AtomicBool::new(false);
        let mut completed_file = None;
        let summary = import_at(
            &destination_data,
            &destination,
            &import_cancel,
            |progress| {
                // rootに続く最初のfile transaction完了後に止める。read_dir順には依存しない。
                if progress.phase == TransferPhase::Importing && progress.processed == 2 {
                    completed_file = progress.current_path.clone();
                    import_cancel.store(true, Ordering::Relaxed);
                }
            },
        )
        .unwrap();
        assert!(summary.cancelled);
        assert_eq!(summary.applied_entries, 2);
        let completed_file = completed_file.unwrap();
        let (completed_rating, untouched_rating) = if completed_file == "a.jpg" {
            (1, 5)
        } else {
            assert_eq!(completed_file, "b.jpg");
            (2, 4)
        };
        assert_eq!(
            rating(&destination_data, &destination.join(&completed_file)),
            Some(completed_rating)
        );
        let untouched = if completed_file == "a.jpg" {
            "b.jpg"
        } else {
            "a.jpg"
        };
        assert_eq!(
            rating(&destination_data, &destination.join(untouched)),
            Some(untouched_rating)
        );
    }

    #[test]
    fn committed_video_pin_changes_survive_a_later_cancelled_batch_only_after_commit() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        for index in 0..IMPORT_TRANSACTION_BATCH_ENTRIES {
            let name = format!("{index:04}.mp4");
            fs::write(source.join(&name), b"video").unwrap();
            fs::write(destination.join(&name), b"video").unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let first = source.join("0000.mp4");
        Connection::open(source_data.join("video_pins.db"))
            .unwrap()
            .execute(
                "INSERT INTO video_pins (path, pin_pts_secs, thumb_webp, thumb_pts_secs)
                 VALUES (?1, 1.0, ?2, 1.0)",
                params![
                    crate::path_key::normalize_keep_drive(&first),
                    b"committed-thumb".as_slice()
                ],
            )
            .unwrap();

        let export_cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &export_cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let import_cancel = AtomicBool::new(false);
        let clock = TestImportClock::new();
        let summary = import_at_with_clock(
            &destination_data,
            &destination,
            &import_cancel,
            |progress| {
                if progress.phase == TransferPhase::Importing
                    && progress.processed == IMPORT_TRANSACTION_BATCH_ENTRIES
                {
                    import_cancel.store(true, Ordering::Relaxed);
                }
            },
            || clock.now(),
        )
        .unwrap();

        assert!(summary.cancelled);
        assert_eq!(summary.transaction_batches, 1);
        assert_eq!(summary.committed.video_pins, 1);
    }

    #[test]
    fn import_without_an_existing_or_exported_video_pin_reports_no_committed_pin_change() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("clip.mp4"), b"video").unwrap();
        fs::write(destination.join("clip.mp4"), b"video").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);

        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();

        assert!(summary.applied_entries > 0);
        assert_eq!(summary.committed.video_pins, 0);
    }

    #[test]
    fn committed_folder_pin_changes_cover_insert_removal_and_noop_import() {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource, FolderThumbPinDb};
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(source.join("album")).unwrap();
        fs::create_dir_all(destination.join("album")).unwrap();
        for root in [&source, &destination] {
            fs::write(root.join("album/cover.jpg"), b"image").unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let pins = FolderThumbPinDb::open_at(&source_data.join("folder_thumb_pins.db")).unwrap();
        pins.set(
            &source.join("album"),
            &FolderPinSource::File {
                rel: "cover.jpg".into(),
                kind: FileKind::Image,
            },
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, true, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let inserted = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(inserted.committed.folder_pins, 1);
        assert_eq!(inserted.committed.video_pins, 0);
        let destination_pins =
            FolderThumbPinDb::open_at(&destination_data.join("folder_thumb_pins.db")).unwrap();
        assert!(
            destination_pins
                .lookup(&destination.join("album"))
                .is_some()
        );
        pins.remove(&source.join("album")).unwrap();
        export_at(&source_data, &source, true, &cancel, no_progress).unwrap();
        // The fixture copier creates a new bundle directory. Replace only this TempDir bundle.
        fs::remove_dir_all(destination.join(SIDECAR_FILENAME)).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let removed = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(removed.committed.folder_pins, 1);
        assert!(
            destination_pins
                .lookup(&destination.join("album"))
                .is_none()
        );
        let unchanged = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(unchanged.committed.folder_pins, 0);
    }

    #[test]
    fn changed_file_is_reported_and_skipped() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("a.jpg"), b"short").unwrap();
        fs::write(destination.join("a.jpg"), b"different-size").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_rating(&source_data, &source.join("a.jpg"), 1);
        set_rating(&destination_data, &destination.join("a.jpg"), 5);

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let preview = inspect_import_at(&destination, &cancel, no_progress).unwrap();
        assert_eq!(preview.changed_files, 1);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.skipped_changed, 1);
        assert_eq!(
            rating(&destination_data, &destination.join("a.jpg")),
            Some(5)
        );
    }

    #[test]
    fn image_other_file_environment_mismatch_is_applied() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        for name in ["plugin.codex_unknown_image", "known.jpg"] {
            fs::write(source.join(name), b"same").unwrap();
            fs::write(destination.join(name), b"same").unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_tags(
            &source_data,
            &source.join("plugin.codex_unknown_image"),
            &["plugin-image"],
        );
        set_tags(&source_data, &source.join("known.jpg"), &["built-in-image"]);

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        rewrite_root_shard_entries(&source, &cancel, |entry| match entry.path.as_str() {
            "plugin.codex_unknown_image" => entry.media_kind = PortableMediaKind::Image,
            "known.jpg" => entry.media_kind = PortableMediaKind::OtherFile,
            _ => {}
        });
        copy_sidecar_bundle(&source, &destination);

        let preview = inspect_import_at(&destination, &cancel, no_progress).unwrap();
        assert_eq!(preview.existing_entries, 3);
        assert_eq!(preview.kind_mismatch_entries, 0);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.applied_entries, 3);
        assert_eq!(summary.skipped_kind_mismatch, 0);
        assert_eq!(
            tags(
                &destination_data,
                &destination.join("plugin.codex_unknown_image")
            ),
            vec!["plugin-image"]
        );
        assert_eq!(
            tags(&destination_data, &destination.join("known.jpg")),
            vec!["built-in-image"]
        );
    }

    #[test]
    fn incompatible_media_kind_skips_only_that_entry() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        for name in ["good.png", "mismatch.jpg"] {
            fs::write(source.join(name), b"same").unwrap();
            fs::write(destination.join(name), b"same").unwrap();
        }
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_tags(&source_data, &source.join("good.png"), &["new-good"]);
        set_tags(
            &source_data,
            &source.join("mismatch.jpg"),
            &["must-not-apply"],
        );
        set_tags(
            &destination_data,
            &destination.join("mismatch.jpg"),
            &["old-value"],
        );

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        rewrite_root_shard_entries(&source, &cancel, |entry| {
            if entry.path == "mismatch.jpg" {
                entry.media_kind = PortableMediaKind::Video;
            }
        });
        copy_sidecar_bundle(&source, &destination);

        let preview = inspect_import_at(&destination, &cancel, no_progress).unwrap();
        assert_eq!(preview.existing_entries, 2);
        assert_eq!(preview.kind_mismatch_entries, 1);
        assert_eq!(preview.changed_files, 0);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.applied_entries, 2);
        assert_eq!(summary.skipped_kind_mismatch, 1);
        assert_eq!(summary.skipped_changed, 0);
        assert_eq!(
            tags(&destination_data, &destination.join("good.png")),
            vec!["new-good"]
        );
        assert_eq!(
            tags(&destination_data, &destination.join("mismatch.jpg")),
            vec!["old-value"]
        );
    }

    #[test]
    fn same_path_kind_and_size_are_applied_without_reading_file_content() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("a.jpg"), b"source").unwrap();
        fs::write(destination.join("a.jpg"), b"target").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        set_rating(&source_data, &source.join("a.jpg"), 1);
        set_rating(&destination_data, &destination.join("a.jpg"), 5);

        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let preview = inspect_import_at(&destination, &cancel, no_progress).unwrap();
        assert_eq!(preview.existing_entries, 2);
        assert_eq!(preview.changed_files, 0);
        let summary = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(summary.applied_entries, 2);
        assert_eq!(summary.skipped_changed, 0);
        assert_eq!(
            rating(&destination_data, &destination.join("a.jpg")),
            Some(1)
        );
    }

    #[test]
    fn timed_bookmark_thumbnail_validation_rejects_invalid_and_oversized_base64() {
        let mut entry = plain_portable_entry("movie.mp4", PortableMediaKind::Video);
        entry.timed_bookmarks.push(PortableTimedBookmark {
            pts_secs: 1.0,
            title: None,
            thumb_webp_base64: Some("not-base64".to_string()),
            created_at_ms: 0,
        });
        assert!(matches!(
            validate_portable_entry(&entry),
            Err(TransferError::Invalid(message))
                if message.contains("時刻ブックマークの動画サムネの base64 が不正")
        ));

        entry.timed_bookmarks[0].thumb_webp_base64 = Some(
            base64::engine::general_purpose::STANDARD.encode(vec![0u8; MAX_VIDEO_THUMB_BYTES + 1]),
        );
        assert!(matches!(
            validate_portable_entry(&entry),
            Err(TransferError::Invalid(message))
                if message.contains("時刻ブックマークの動画サムネが大きすぎます")
        ));
    }

    #[test]
    fn undecided_tag_state_rejects_nonempty_physical_and_virtual_tags() {
        let tag = PortableTag {
            name: "invalid".to_string(),
            applied_at: 1,
        };
        let mut physical = plain_portable_entry("image.jpg", PortableMediaKind::Image);
        physical.tags.push(tag.clone());
        assert!(matches!(
            validate_portable_entry(&physical),
            Err(TransferError::Invalid(message))
                if message.contains("タグ未決定の項目にタグがあります")
        ));

        let mut archive = plain_portable_entry("book.zip", PortableMediaKind::Zip);
        archive.virtual_items.push(PortableVirtualItem {
            member_key: "page.jpg".to_string(),
            rating: None,
            tags: vec![tag],
            tags_decided: false,
            page_state: PortablePageState::default(),
        });
        assert!(matches!(
            validate_portable_entry(&archive),
            Err(TransferError::Invalid(message))
                if message.contains("タグ未決定の仮想項目にタグがあります")
        ));
    }

    #[test]
    fn media_kind_rejects_incompatible_metadata_sections() {
        let mut image = plain_portable_entry("image.jpg", PortableMediaKind::Image);
        image.timed_bookmarks.push(PortableTimedBookmark {
            pts_secs: 1.0,
            title: None,
            thumb_webp_base64: None,
            created_at_ms: 0,
        });
        assert!(validate_portable_entry(&image).is_err());

        let mut audio = plain_portable_entry("song.mp3", PortableMediaKind::Audio);
        audio.video_pin = Some(PortableVideoPin {
            pin_pts_secs: 1.0,
            thumb_webp_base64: None,
            thumb_pts_secs: None,
        });
        assert!(validate_portable_entry(&audio).is_err());

        let mut video = plain_portable_entry("movie.mp4", PortableMediaKind::Video);
        video.page_state.rotation_degrees = Some(90);
        assert!(validate_portable_entry(&video).is_err());

        let mut other = plain_portable_entry("notes.txt", PortableMediaKind::OtherFile);
        other.virtual_items.push(PortableVirtualItem {
            member_key: "page.jpg".to_string(),
            rating: None,
            tags: Vec::new(),
            tags_decided: false,
            page_state: PortablePageState::default(),
        });
        assert!(validate_portable_entry(&other).is_err());

        let pdf_rating = |page_num| PortableRating {
            stars: 4,
            rated_at_ms: Some(123),
            kind: Some("pdf_page".to_string()),
            entry_name: None,
            page_num: Some(page_num),
            dir_prefix: None,
            archive_format: None,
            zipdir_is_archive: None,
            zipdir_representative: None,
        };
        let mut pdf = plain_portable_entry("book.pdf", PortableMediaKind::Pdf);
        pdf.virtual_items.push(PortableVirtualItem {
            member_key: "cover.jpg".to_string(),
            rating: None,
            tags: Vec::new(),
            tags_decided: false,
            page_state: PortablePageState::default(),
        });
        assert!(validate_portable_entry(&pdf).is_err());

        pdf.virtual_items[0].member_key = "page_02".to_string();
        assert!(validate_portable_entry(&pdf).is_err());

        pdf.virtual_items[0].member_key = "page_2".to_string();
        pdf.virtual_items[0].rating = Some(pdf_rating(3));
        assert!(validate_portable_entry(&pdf).is_err());

        pdf.virtual_items[0].rating = Some(pdf_rating(2));
        assert!(validate_portable_entry(&pdf).is_ok());

        let mut invalid_container_origin =
            plain_portable_entry("image.jpg", PortableMediaKind::Image);
        invalid_container_origin.container_key_base = PortableVirtualKeyBase::ConvertedCache;
        assert!(validate_portable_entry(&invalid_container_origin).is_err());

        let mut valid_container_origin = plain_portable_entry("book.zip", PortableMediaKind::Zip);
        valid_container_origin.container_key_base = PortableVirtualKeyBase::ConvertedCache;
        assert!(validate_portable_entry(&valid_container_origin).is_ok());
    }

    #[test]
    fn export_rejects_invalid_source_database_values_instead_of_dropping_them() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        let image = root.join("image.jpg");
        fs::write(&image, b"image").unwrap();
        init_data_dir(&data);
        let key = crate::path_key::normalize_keep_drive(&image);
        Connection::open(data.join("rating.db"))
            .unwrap()
            .execute(
                "INSERT INTO ratings (path, stars, source_path)
                 VALUES (?1, 9, ?2)",
                params![key, image.to_string_lossy().as_ref()],
            )
            .unwrap();
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            export_at(&data, &root, false, &cancel, no_progress),
            Err(TransferError::Database(message))
                if message.contains("rating.db") && message.contains("stars=9")
        ));

        Connection::open(data.join("rating.db"))
            .unwrap()
            .execute("DELETE FROM ratings", [])
            .unwrap();
        Connection::open(data.join("rotation.db"))
            .unwrap()
            .execute(
                "INSERT INTO rotations (path, angle) VALUES (?1, 45)",
                [&key],
            )
            .unwrap();
        assert!(matches!(
            export_at(&data, &root, false, &cancel, no_progress),
            Err(TransferError::Database(message))
                if message.contains("rotation.db") && message.contains("angle=45")
        ));

        Connection::open(data.join("rotation.db"))
            .unwrap()
            .execute("DELETE FROM rotations", [])
            .unwrap();
        Connection::open(data.join("mask.db"))
            .unwrap()
            .execute(
                "INSERT INTO masks (path, mask_data, width, height, vectors)
                 VALUES (?1, ?2, 1, 1, 'not json')",
                params![key, vec![0_u8]],
            )
            .unwrap();
        assert!(matches!(
            export_at(&data, &root, false, &cancel, no_progress),
            Err(TransferError::Database(message))
                if message.contains("mask.db") && message.contains("vectors JSON")
        ));

        Connection::open(data.join("mask.db"))
            .unwrap()
            .execute("DELETE FROM masks", [])
            .unwrap();
        Connection::open(data.join("conceal.db"))
            .unwrap()
            .execute(
                "INSERT INTO conceal_entries
                    (page_path, bitmap_w, bitmap_h, bitmap_data, shapes)
                 VALUES (?1, 1, 1, ?2, 'not json')",
                params![key, vec![0_u8]],
            )
            .unwrap();
        assert!(matches!(
            export_at(&data, &root, false, &cancel, no_progress),
            Err(TransferError::Database(message))
                if message.contains("conceal.db") && message.contains("shapes JSON")
        ));
    }

    #[test]
    fn rejects_parent_path_and_newer_version() {
        let base = Manifest {
            format: FORMAT_NAME.to_string(),
            version: FORMAT_VERSION,
            exported_at_ms: 0,
            recursive: false,
            sections: ManifestSections::default(),
            entries: vec![PortableEntry {
                path: "../escape.jpg".to_string(),
                kind: PortableEntryKind::File,
                media_kind: PortableMediaKind::Image,
                virtual_key_base: PortableVirtualKeyBase::Source,
                container_key_base: PortableVirtualKeyBase::Source,
                fingerprint: Some(FileFingerprint {
                    size: 1,
                    modified_ms: None,
                }),
                rating: None,
                tags: Vec::new(),
                tags_decided: false,
                timed_bookmarks: Vec::new(),
                book_bookmarks: Vec::new(),
                page_state: PortablePageState::default(),
                container_state: PortableContainerState::default(),
                spread_shift_family: None,
                composition_family: None,
                auto_tags: None,
                ai_caption: None,
                transcript: None,
                nested_containers: Vec::new(),
                video_pin: None,
                virtual_items: Vec::new(),
            }],
        };
        assert!(matches!(
            validate_manifest(&base),
            Err(TransferError::Invalid(_))
        ));
        let mut newer = base;
        newer.entries.clear();
        newer.version += 1;
        assert!(matches!(
            validate_manifest(&newer),
            Err(TransferError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_unsafe_bookmark_page_paths_and_mismatched_kinds() {
        for value in [
            "../../outside.jpg",
            "../outside.jpg",
            "/outside.jpg",
            r"C:\outside.jpg",
            r"chapter\..\outside.jpg",
        ] {
            assert!(matches!(
                validate_manifest(&manifest_with_bookmark(
                    PortableEntryKind::Directory,
                    "image_folder",
                    "relative_path",
                    value,
                )),
                Err(TransferError::Invalid(_))
            ));
        }
        assert!(matches!(
            validate_manifest(&manifest_with_bookmark(
                PortableEntryKind::File,
                "zip",
                "archive_entry",
                "../outside.jpg",
            )),
            Err(TransferError::Invalid(_))
        ));

        for (entry_kind, container_kind, page_kind, value) in [
            (PortableEntryKind::File, "pdf", "relative_path", "001.jpg"),
            (
                PortableEntryKind::Directory,
                "image_folder",
                "pdf_page",
                "0",
            ),
            (PortableEntryKind::File, "zip", "pdf_page", "0"),
            (
                PortableEntryKind::Directory,
                "image_folder",
                "relative_path",
                "001.jpg",
            ),
        ] {
            let manifest = manifest_with_bookmark(entry_kind, container_kind, page_kind, value);
            let should_be_valid = container_kind == "image_folder" && page_kind == "relative_path";
            assert_eq!(validate_manifest(&manifest).is_ok(), should_be_valid);
        }
        assert!(
            validate_manifest(&manifest_with_bookmark(
                PortableEntryKind::File,
                "zip",
                "archive_entry",
                r"chapter\001.jpg",
            ))
            .is_ok()
        );
        assert!(
            validate_manifest(&manifest_with_bookmark(
                PortableEntryKind::File,
                "pdf",
                "pdf_page",
                "42",
            ))
            .is_ok()
        );
    }

    #[test]
    fn rejects_unsafe_or_malformed_v7_state_before_import() {
        let mut base =
            manifest_with_bookmark(PortableEntryKind::File, "zip", "archive_entry", "page.jpg");
        base.entries[0].book_bookmarks.clear();
        assert!(validate_manifest(&base).is_ok());

        let mut invalid_nested = base.clone();
        invalid_nested.entries[0]
            .nested_containers
            .push(PortableNestedContainer {
                member_key: "../outside".to_string(),
                state: PortableContainerState::default(),
            });
        assert!(matches!(
            validate_manifest(&invalid_nested),
            Err(TransferError::Invalid(_))
        ));

        let mut invalid_pin = base.clone();
        invalid_pin.entries[0].container_state.folder_thumb_pin = Some(PortableFolderThumbPin {
            source_kind: "image".to_string(),
            source_rel: "../outside.jpg".to_string(),
            source_entry: None,
            source_page: None,
            cover_crop: None,
        });
        assert!(matches!(
            validate_manifest(&invalid_pin),
            Err(TransferError::Invalid(_))
        ));

        let mut unknown_pin = base.clone();
        unknown_pin.entries[0].container_state.folder_thumb_pin = Some(PortableFolderThumbPin {
            source_kind: "future-container".to_string(),
            source_rel: "book.future".to_string(),
            source_entry: None,
            source_page: None,
            cover_crop: None,
        });
        assert!(validate_manifest(&unknown_pin).is_ok());

        let mut unsafe_unknown_pin = unknown_pin.clone();
        unsafe_unknown_pin.entries[0]
            .container_state
            .folder_thumb_pin
            .as_mut()
            .unwrap()
            .source_rel = "../outside.future".to_string();
        assert!(matches!(
            validate_manifest(&unsafe_unknown_pin),
            Err(TransferError::Invalid(_))
        ));

        let mut nul_unknown_pin = unknown_pin.clone();
        nul_unknown_pin.entries[0]
            .container_state
            .folder_thumb_pin
            .as_mut()
            .unwrap()
            .source_kind = "future\0container".to_string();
        assert!(matches!(
            validate_manifest(&nul_unknown_pin),
            Err(TransferError::Invalid(_))
        ));

        let mut oversized_unknown_pin = unknown_pin;
        oversized_unknown_pin.entries[0]
            .container_state
            .folder_thumb_pin
            .as_mut()
            .unwrap()
            .source_kind = "x".repeat(MAX_MEMBER_KEY_CHARS + 1);
        assert!(matches!(
            validate_manifest(&oversized_unknown_pin),
            Err(TransferError::Invalid(_))
        ));

        let mut invalid_mask = base.clone();
        invalid_mask.entries[0].page_state.mask = Some(crate::sidecar::SidecarMask {
            w: 2,
            h: 2,
            data: base64::engine::general_purpose::STANDARD.encode([1, 2, 3]),
            vectors: Vec::new(),
        });
        assert!(matches!(
            validate_manifest(&invalid_mask),
            Err(TransferError::Invalid(_))
        ));

        let mut invalid_spread = base;
        invalid_spread.entries[0].container_state.spread = Some(PortableSpreadState {
            mode: 99,
            flow: 0,
            direction: 0,
        });
        assert!(matches!(
            validate_manifest(&invalid_spread),
            Err(TransferError::Invalid(_))
        ));
    }

    #[test]
    fn import_rejects_existing_reparse_path_outside_root() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.jpg"), b"x").unwrap();
        let link = root.join("link");
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&outside, &link).is_err() {
            // Developer Mode / symlink privilege がない環境では作成不能。
            return;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        let manifest = Manifest {
            format: FORMAT_NAME.to_string(),
            version: FORMAT_VERSION,
            exported_at_ms: 0,
            recursive: true,
            sections: ManifestSections::default(),
            entries: vec![PortableEntry {
                path: "link/secret.jpg".to_string(),
                kind: PortableEntryKind::File,
                media_kind: PortableMediaKind::Image,
                virtual_key_base: PortableVirtualKeyBase::Source,
                container_key_base: PortableVirtualKeyBase::Source,
                fingerprint: Some(FileFingerprint {
                    size: 1,
                    modified_ms: None,
                }),
                rating: None,
                tags: Vec::new(),
                tags_decided: false,
                timed_bookmarks: Vec::new(),
                book_bookmarks: Vec::new(),
                page_state: PortablePageState::default(),
                container_state: PortableContainerState::default(),
                spread_shift_family: None,
                composition_family: None,
                auto_tags: None,
                ai_caption: None,
                transcript: None,
                nested_containers: Vec::new(),
                video_pin: None,
                virtual_items: Vec::new(),
            }],
        };
        let cancel = AtomicBool::new(false);
        write_manifest_atomic(&root, &manifest, &cancel).unwrap();
        assert!(matches!(
            inspect_import_at(&root, &cancel, no_progress),
            Err(TransferError::Invalid(message)) if message.contains("フォルダ外")
        ));
    }

    #[test]
    fn import_rejects_bookmark_page_reparse_path_outside_container() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let album = root.join("album");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&album).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.jpg"), b"x").unwrap();
        let link = album.join("link");
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&outside, &link).is_err() {
            return;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        let mut manifest = manifest_with_bookmark(
            PortableEntryKind::Directory,
            "image_folder",
            "relative_path",
            "link/secret.jpg",
        );
        manifest.entries[0].path = "album".to_string();
        let cancel = AtomicBool::new(false);
        write_manifest_atomic(&root, &manifest, &cancel).unwrap();
        assert!(matches!(
            inspect_import_at(&root, &cancel, no_progress),
            Err(TransferError::Invalid(message)) if message.contains("コンテナ外")
        ));
    }

    #[test]
    fn import_rejects_missing_bookmark_page_below_external_reparse_path() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let album = root.join("album");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&album).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let link = album.join("link");
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&outside, &link).is_err() {
            return;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        let mut manifest = manifest_with_bookmark(
            PortableEntryKind::Directory,
            "image_folder",
            "relative_path",
            "link/future.jpg",
        );
        manifest.entries[0].path = "album".to_string();
        let cancel = AtomicBool::new(false);
        write_manifest_atomic(&root, &manifest, &cancel).unwrap();
        assert!(matches!(
            inspect_import_at(&root, &cancel, no_progress),
            Err(TransferError::Invalid(message)) if message.contains("コンテナ外")
        ));
    }

    #[test]
    fn import_allows_safe_missing_bookmark_page() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let album = root.join("album");
        let data = temp.path().join("data");
        fs::create_dir_all(album.join("chapter")).unwrap();
        init_data_dir(&data);

        let mut manifest = manifest_with_bookmark(
            PortableEntryKind::Directory,
            "image_folder",
            "relative_path",
            "chapter/future.jpg",
        );
        manifest.entries[0].path = "album".to_string();
        let cancel = AtomicBool::new(false);
        write_manifest_atomic(&root, &manifest, &cancel).unwrap();
        let preview = inspect_import_at(&root, &cancel, no_progress).unwrap();
        assert_eq!(preview.existing_entries, 1);
        let summary = import_at(&data, &root, &cancel, no_progress).unwrap();
        assert_eq!(summary.applied_entries, 1);
        assert!(matches!(
            crate::book_bookmarks::resolve_relative_page_path(&album, "chapter/future.jpg"),
            crate::book_bookmarks::RelativePagePathResolution::Missing(_)
        ));
    }

    #[test]
    fn cover_crop_metadata_roundtrip_ignores_stale_binding_and_v12_unknown_field() {
        use crate::folder_thumb_pins::{CoverCrop, FileKind, FolderPinSource, FolderThumbPinDb};
        for (version, stale) in [
            (FORMAT_VERSION, false),
            (FORMAT_VERSION, true),
            (COVER_CROP_FORMAT_VERSION, false),
            (AI_CAPTION_FORMAT_VERSION, false),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("root");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("a.jpg"), b"image").unwrap();
            fs::write(root.join("b.jpg"), b"image").unwrap();
            let source_data = temp.path().join("source-data");
            let destination_data = temp.path().join("destination-data");
            init_data_dir(&source_data);
            init_data_dir(&destination_data);
            let db = FolderThumbPinDb::open_at(&source_data.join("folder_thumb_pins.db")).unwrap();
            let crop = CoverCrop::new([0, 0, 400_000, 1_000_000]).unwrap();
            db.set_with_cover_crop(
                &root,
                &FolderPinSource::File {
                    rel: "a.jpg".into(),
                    kind: FileKind::Image,
                },
                crop,
            )
            .unwrap();
            if stale {
                // Export must validate stale bindings left by a DB predating the trigger.
                Connection::open(source_data.join("folder_thumb_pins.db"))
                    .unwrap()
                    .execute_batch(
                        "DROP TRIGGER folder_thumb_pin_clear_stale_cover_crop;
                        UPDATE folder_thumb_pins SET source_rel='b.jpg'",
                    )
                    .unwrap();
            }
            let cancel = AtomicBool::new(false);
            export_at(&source_data, &root, false, &cancel, no_progress).unwrap();
            let exported = read_manifest(&root, &cancel).unwrap();
            assert_eq!(exported.version, FORMAT_VERSION);
            let pin = exported
                .entries
                .iter()
                .find(|e| e.path == ".")
                .unwrap()
                .container_state
                .folder_thumb_pin
                .as_ref()
                .unwrap();
            assert_eq!(
                pin.cover_crop,
                if stale {
                    None
                } else {
                    crop.map(|c| c.values())
                }
            );
            if version < FORMAT_VERSION {
                rewrite_transfer_version(&root, version);
            }
            let summary = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
            assert_eq!(summary.failed_entries, 0);
            let imported =
                FolderThumbPinDb::open_at(&destination_data.join("folder_thumb_pins.db"))
                    .unwrap()
                    .lookup(&root)
                    .unwrap();
            assert_eq!(imported.source.rel(), if stale { "b.jpg" } else { "a.jpg" });
            assert_eq!(
                imported.cover_crop,
                if stale || version < COVER_CROP_FORMAT_VERSION {
                    None
                } else {
                    crop
                }
            );
        }
    }

    #[test]
    fn cover_crop_metadata_invalid_range_reports_skip_and_still_imports_pin() {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource, FolderThumbPinDb};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.jpg"), b"image").unwrap();
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        FolderThumbPinDb::open_at(&source_data.join("folder_thumb_pins.db"))
            .unwrap()
            .set(
                &root,
                &FolderPinSource::File {
                    rel: "a.jpg".into(),
                    kind: FileKind::Image,
                },
            )
            .unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &root, false, &cancel, no_progress).unwrap();
        rewrite_root_shard_entries(&root, &cancel, |entry| {
            if let Some(pin) = &mut entry.container_state.folder_thumb_pin {
                pin.cover_crop = Some([0, 0, 9_999, 1_000_000]);
            }
        });
        let summary = import_at(&destination_data, &root, &cancel, no_progress).unwrap();
        assert_eq!(summary.failed_entries, 1);
        assert_eq!(summary.failed_items.len(), 1);
        assert!(!summary.failed_items[0].reason.is_empty());
        let imported = FolderThumbPinDb::open_at(&destination_data.join("folder_thumb_pins.db"))
            .unwrap()
            .lookup(&root)
            .unwrap();
        assert_eq!(imported.source.rel(), "a.jpg");
        assert_eq!(imported.cover_crop, None);
        for malformed in [
            serde_json::json!([-1, 0, 500_000, 1_000_000]),
            serde_json::json!([0, 0, 10]),
            serde_json::json!("bad"),
        ] {
            let parsed: PortableFolderThumbPin = serde_json::from_value(serde_json::json!({"source_kind":"image", "source_rel":"a.jpg", "source_entry":null,"source_page":null,"cover_crop":malformed})).unwrap();
            assert!(crate::folder_thumb_pins::CoverCrop::new(parsed.cover_crop.unwrap()).is_err());
        }
    }

    #[test]
    fn spread1430_import_reports_only_actual_spread_row_changes() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        let source_data = temp.path().join("source-data");
        let destination_data = temp.path().join("destination-data");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join("book.zip"), b"same book").unwrap();
        fs::write(destination.join("book.zip"), b"same book").unwrap();
        init_data_dir(&source_data);
        init_data_dir(&destination_data);
        let source_key = crate::path_key::normalize(&source.join("book.zip"));
        let destination_key = crate::path_key::normalize(&destination.join("book.zip"));
        let nested = join_container_key(&destination_key, "removed");
        let source_db = Connection::open(source_data.join("spread.db")).unwrap();
        let destination_db = Connection::open(destination_data.join("spread.db")).unwrap();
        source_db
            .execute(
                "INSERT INTO spreads(path,mode,flow,direction) VALUES (?1,2,1,1)",
                [&source_key],
            )
            .unwrap();
        destination_db
            .execute(
                "INSERT INTO spreads(path,mode,flow,direction) VALUES (?1,2,1,1),(?2,3,0,0)",
                params![destination_key, nested],
            )
            .unwrap();
        let cancel = AtomicBool::new(false);
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let removed_nested =
            import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(removed_nested.failed_entries, 0);
        assert_eq!(
            removed_nested.committed.spread_keys,
            BTreeSet::from([nested])
        );
        let unchanged = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert!(unchanged.committed.spread_keys.is_empty());
        destination_db
            .execute(
                "UPDATE spreads SET mode=4 WHERE path=?1",
                [&destination_key],
            )
            .unwrap();
        let replaced = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(
            replaced.committed.spread_keys,
            BTreeSet::from([destination_key.clone()])
        );
        source_db.execute("DELETE FROM spreads", []).unwrap();
        source_db
            .execute(
                "INSERT INTO final_cover_spreads(path,preference) VALUES (?1,2)",
                [&source_key],
            )
            .unwrap();
        export_at(&source_data, &source, false, &cancel, no_progress).unwrap();
        // copy_sidecar_bundle creates a fresh destination with create_dir. Replace
        // only this TempDir-owned transfer bundle before copying the new export;
        // keep the imported DB intact so the removal notification is still tested.
        fs::remove_dir_all(destination.join(SIDECAR_FILENAME)).unwrap();
        copy_sidecar_bundle(&source, &destination);
        let removed = import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert_eq!(
            removed.committed.spread_keys,
            BTreeSet::from([destination_key])
        );
        let preference_only =
            import_at(&destination_data, &destination, &cancel, no_progress).unwrap();
        assert!(preference_only.committed.spread_keys.is_empty());
    }
}
