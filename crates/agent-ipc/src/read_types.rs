use serde::{Deserialize, Serialize};

use crate::{ItemKind, wire_digest};

/// Normal rows keep their existing JSON shape. An oversized row occupies one
/// position in the page and has a digest identity instead of a truncated path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum PageRow<T> {
    Value(T),
    TooLong(TooLongRow),
}

impl<T> From<T> for PageRow<T> {
    fn from(value: T) -> Self {
        Self::Value(value)
    }
}

impl<T> PageRow<T> {
    pub fn too_long(identity: &(impl Serialize + ?Sized)) -> serde_json::Result<Self> {
        Ok(Self::TooLong(TooLongRow {
            id: wire_digest(identity)?,
            error: RowError::TooLong,
        }))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TooLongRow {
    pub id: String,
    pub error: RowError,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RowError {
    TooLong,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ItemRef {
    pub path: String,
    pub subresource: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LibraryKind {
    Favorites,
    ReadingHistory,
    Bookshelf,
    Bookmarks,
    Rated,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LibraryItem {
    pub path: String,
    pub subresource: Option<String>,
    pub name: String,
    pub kind: ItemKind,
    pub id: Option<String>,
    pub page: Option<u32>,
    /// UTC Unix milliseconds, matching the owning store's timestamps.
    pub added_at: Option<i64>,
    pub last_read_at: Option<i64>,
    pub rated_at: Option<i64>,
    pub rating: Option<u8>,
    /// Present only on favorites; absent in responses from pre-v6 cores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_index: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_index: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LibraryPage {
    pub items: Vec<PageRow<LibraryItem>>,
    pub cursor: Option<String>,
    pub truncated: bool,
}

/// Empty values are distinct from a field that does not apply, cannot be read,
/// or requires bytes above the metadata reader's allocation bound.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum InfoField<T> {
    Present(T),
    NotApplicable,
    Unavailable,
    TooLarge,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DimensionUnit {
    Pixels,
    Points,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Dimensions {
    pub width: u32,
    pub height: u32,
    pub unit: DimensionUnit,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GpsInfo {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: Option<f64>,
}

/// Only these known EXIF columns may cross the agent boundary. No generic map,
/// UserComment, MakerNote, or raw parser payload is part of this wire type.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ExifInfo {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub captured_at: Option<String>,
    pub exposure_time: Option<String>,
    pub f_number: Option<String>,
    pub iso: Option<String>,
    pub focal_length: Option<String>,
    pub orientation: Option<String>,
    pub gps: Option<GpsInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TextValue {
    pub text: String,
    pub truncated: bool,
}

/// Allowlisted embedded video/audio metadata; never a raw container dictionary.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MediaTagsInfo {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub date: Option<String>,
    /// Container creation time, which need not be the camera's capture time.
    pub creation_time: Option<String>,
    pub original_url: Option<String>,
    pub description: Option<TextValue>,
    pub chapters: Vec<String>,
    pub chapter_count: u64,
    pub duration_secs: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codec: Option<String>,
    /// Projection includes this only with independent GPS permission.
    pub gps: Option<GpsInfo>,
    pub truncated_fields: Vec<String>,
}

/// Known XMP post columns only. URLs have passed the HTTP(S) normalizer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PostInfo {
    pub post_url: Option<String>,
    pub author_name: Option<String>,
    pub author_handle: Option<String>,
    pub author_url: Option<String>,
    pub posted_at: Option<String>,
    pub saved_from: Option<String>,
    pub discovered_at: Option<String>,
    pub thread_part: Option<u32>,
    pub media_index: Option<u32>,
    pub media_count: Option<u32>,
    pub text: Option<TextValue>,
    pub quoted_by_url: Option<String>,
    pub quoted_by_handle: Option<String>,
    pub truncated_fields: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum PostField {
    Present(PostInfo),
    None,
    #[default]
    NotApplicable,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidecarEntry {
    pub key: String,
    pub value: TextValue,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidecarInfo {
    /// File name only; sidecar lives beside the source image.
    pub file: String,
    pub text: Option<TextValue>,
    pub entries: Vec<SidecarEntry>,
    pub entries_truncated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum SidecarField {
    Present(SidecarInfo),
    None,
    NotApplicable,
    Unavailable,
    #[default]
    NotPermitted,
}

fn media_not_applicable() -> InfoField<MediaTagsInfo> {
    InfoField::NotApplicable
}

/// General generation fields only. Raw JSON and generator-specific formats are
/// intentionally absent; explanatory values explicitly expose truncation.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenerationInfo {
    pub tool: Option<String>,
    pub model: Option<String>,
    pub prompt: Option<TextValue>,
    pub negative_prompt: Option<TextValue>,
    pub seed: Option<TextValue>,
    pub steps: Option<TextValue>,
    pub sampler: Option<TextValue>,
    pub cfg: Option<TextValue>,
    pub dimensions: Option<TextValue>,
}

/// Caption access is independent of the other metadata columns.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum CaptionField {
    Present(AiCaptionInfo),
    None,
    NotPermitted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AiCaptionInfo {
    pub caption: TextValue,
    pub visible_text: TextValue,
    pub keywords: Vec<String>,
    pub model: String,
    /// UTC Unix milliseconds, matching the caption store.
    pub created_at: i64,
    /// Compares the current source and rotation; None when the source cannot be resolved.
    pub stale: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranscriptInfo {
    pub model: String,
    /// UTC Unix milliseconds, matching the transcript store.
    pub created_at: i64,
    pub audio_stream: Option<usize>,
    /// Seconds relative to the container's start, matching saved segment times.
    pub duration_secs: f64,
    pub segment_count: u64,
    pub char_count: u64,
    pub stale: bool,
}

/// Transcript permission is independent of caption and other metadata access.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum TranscriptField {
    Present(TranscriptInfo),
    None,
    Failed,
    NotPermitted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranscriptSegmentInfo {
    /// Seconds relative to the container's start, without conversion to raw PTS.
    pub start_secs: f64,
    pub end_secs: f64,
    pub text: TextValue,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranscriptPage {
    #[serde(flatten)]
    pub info: TranscriptInfo,
    pub segments: Vec<TranscriptSegmentInfo>,
    pub cursor: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum TranscriptReadResult {
    Present(TranscriptPage),
    None,
    Failed,
    NotApplicable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ItemInfo {
    pub item: ItemRef,
    pub name: String,
    pub kind: ItemKind,
    pub size: InfoField<u64>,
    pub modified: InfoField<i64>,
    pub dimensions: InfoField<Dimensions>,
    pub rating: u8,
    pub tags: InfoField<Vec<String>>,
    pub container_size: Option<u64>,
    pub container_modified: Option<i64>,
    pub container_tags: Vec<String>,
    pub exif: InfoField<ExifInfo>,
    pub generation: InfoField<GenerationInfo>,
    #[serde(default = "media_not_applicable")]
    pub media: InfoField<MediaTagsInfo>,
    #[serde(default)]
    pub post: PostField,
    #[serde(default)]
    pub sidecar: SidecarField,
    pub ai_caption: CaptionField,
    #[serde(default)]
    pub auto_tags: AutoTagsField,
    pub container_ai_caption: Option<CaptionField>,
    pub transcript: TranscriptField,
}

/// The automatic layer is read-only, and permission is checked before store access.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum AutoTagsField {
    Present(AutoTagsInfo),
    #[default]
    None,
    NotPermitted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutoTagTermInfo {
    pub tag: String,
    pub name: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutoTagRatingInfo {
    pub general: f64,
    pub sensitive: f64,
    pub questionable: f64,
    pub explicit: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutoTagsInfo {
    pub general: Vec<AutoTagTermInfo>,
    pub character: Vec<AutoTagTermInfo>,
    pub copyright: Vec<AutoTagTermInfo>,
    pub ratings: AutoTagRatingInfo,
    pub model: String,
    pub vocab_version: String,
    pub created_at: i64,
    /// None when the current image/cover cannot be resolved.
    pub stale: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InfoPage {
    pub items: Vec<PageRow<ItemInfo>>,
    pub cursor: Option<String>,
    pub truncated: bool,
}
