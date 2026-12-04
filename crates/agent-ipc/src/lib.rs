//! Private, versioned wire contract between the core and the stdio MCP adapter.
//!
//! Compatibility contract (docs/next-release-backlog.md §1.789):
//! - Wire changes are additive: new commands, payloads only for new commands,
//!   and fields. Preserve existing field names, types, and meanings. Defaults
//!   let the core read omitted request fields; old adapters ignore unknown
//!   response fields (response-only additions do not require defaults).
//! - Never add variants to enums an old adapter can receive, including errors
//!   and row kinds, without translating them for its negotiated version.
//! - Preserve old adapters' frame, image, row, and page budgets on their responses.
//! - Adapters deserialize typed IPC and build structuredContent from their own
//!   types, discarding unknown response fields instead of forwarding raw JSON.
//! - Keep the handshake independent of business types: 4-byte LE length, UTF-8
//!   JSON, MAX_FRAME_BYTES cap, request
//!   {"id":…,"command":{"type":"hello","version":N,…}}, response
//!   {"id":…,"result":{"Ok":{"type":"hello","data":{"version":N}}}}.
//! - Freeze shipped adapter types/frames and verify decoding, structuredContent,
//!   and output budgets. Raise MIN only as a planned, documented design change.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

mod read_types;
pub use read_types::*;
mod folder_types;
pub use folder_types::*;
mod unique_json;
pub use unique_json::parse_unique_json;
mod operations_types;
pub use operations_types::*;
mod page_budget;
pub use page_budget::bound_page_rows;
mod settings_types;
pub use settings_types::*;
mod favorite_types;
pub use favorite_types::*;
mod stack_script_types;
pub use stack_script_types::*;
mod operation_script_types;
pub use operation_script_types::*;
mod sound_chain_types;
pub use sound_chain_types::*;

pub const AGENT_PROTOCOL_VERSION: u32 = 10;
pub const MIN_ADAPTER_PROTOCOL_VERSION: u32 = 3;
/// Fixed pipe namespace identifier, unrelated to business IPC versions. Never change it.
pub const AGENT_PIPE_NAMESPACE: &str = "mimageviewer-agent-v3";
pub const VERSION_MISMATCH_MESSAGE: &str = "mIV と AI 連携の版が違います。mIV を終了して起動し直し、AI アプリを再起動 (Claude Code は MCP の再接続) してください。直らない時は、AI アプリを終了してから mIV のファイルを置き換え直してください";
pub const MAX_CLIENT_NAME_CHARS: usize = 128;
pub const MAX_CLIENT_VERSION_CHARS: usize = 64;

/// Self-reported MCP identity; never an authorization credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientIdentity {
    pub name: String,
    pub version: String,
}
impl ClientIdentity {
    pub fn new(name: &str, version: &str) -> Self {
        Self {
            name: name.chars().take(MAX_CLIENT_NAME_CHARS).collect(),
            version: version.chars().take(MAX_CLIENT_VERSION_CHARS).collect(),
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RequestKind {
    Tool,
    Internal,
}
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
/// AI writes only; existing user script files retain the core's 1 MiB read cap.
pub const MAX_STACK_SCRIPT_SOURCE_BYTES: usize = 256 * 1024;
/// Complete UTF-8 source cap for operation-script reads and writes.
pub const MAX_OPERATION_SCRIPT_SOURCE_BYTES: usize = 256 * 1024;
pub const MAX_OPERATION_SCRIPT_FAILURE_REASON_CHARS: usize = 500;
pub const DEFAULT_LIMIT: u32 = 50;
pub const MAX_LIMIT: u32 = 200;
pub const MAX_INFO_LIMIT: u32 = 50;
pub const DEFAULT_FOLDER_LIMIT: u32 = 100;
pub const MAX_THUMBNAIL_ITEMS: usize = 20;
pub const MAX_WRITE_ITEMS: usize = 500;
pub const MAX_WRITE_TAGS: usize = 10;
pub const DEFAULT_THUMBNAIL_SIDE: u32 = 256;
pub const MAX_LEGACY_THUMBNAIL_SIDE: u32 = 512;
pub const MAX_THUMBNAIL_SIDE: u32 = 1568;
/// Absolute decoder cap; negotiated request budgets can be smaller.
pub const MAX_THUMBNAIL_WIRE_IMAGE_BYTES: usize = 1024 * 1024;
pub const MAX_THUMBNAIL_IMAGE_BYTES: usize = 256 * 1024;
pub const MAX_THUMBNAIL_TOTAL_BYTES: usize = 1024 * 1024;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThumbnailBudget {
    pub max_image_bytes: usize,
    pub max_total_bytes: usize,
    pub max_images: usize,
}

/// Clamp only after the caller has validated the minimum side.
pub fn clamp_thumbnail_side(protocol_version: u32, long_side: u32) -> u32 {
    long_side.min(if protocol_version >= 5 {
        MAX_THUMBNAIL_SIDE
    } else {
        MAX_LEGACY_THUMBNAIL_SIDE
    })
}

/// Shared producer/consumer budget for the negotiated version and request side.
pub fn thumbnail_budget(protocol_version: u32, clamped_long_side: u32) -> ThumbnailBudget {
    if protocol_version >= 5 && clamped_long_side > MAX_LEGACY_THUMBNAIL_SIDE {
        ThumbnailBudget {
            max_image_bytes: MAX_THUMBNAIL_WIRE_IMAGE_BYTES,
            max_total_bytes: 2 * 1024 * 1024,
            max_images: 4,
        }
    } else {
        ThumbnailBudget {
            max_image_bytes: MAX_THUMBNAIL_IMAGE_BYTES,
            max_total_bytes: MAX_THUMBNAIL_TOTAL_BYTES,
            max_images: MAX_THUMBNAIL_ITEMS,
        }
    }
}

/// All non-image budgets count the structured JSON and its escaped text copy.
pub const MAX_ITEM_CHARS: usize = 12_000;
pub const MCP_ENVELOPE_RESERVE_CHARS: usize = 2_000;
pub const MAX_MCP_RESPONSE_CHARS: usize = 40_000;
pub const MAX_PAGE_CHARS: usize = MAX_MCP_RESPONSE_CHARS - MCP_ENVELOPE_RESERVE_CHARS;

/// The exact content contribution shared by core pagination and the MCP envelope.
pub fn mcp_content_chars<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<usize> {
    let serialized = serde_json::to_string(value)?;
    Ok(serialized.chars().count() + serde_json::to_string(&serialized)?.chars().count())
}

/// Digest normalized arguments or an omitted row's identity without retaining
/// long paths or argument arrays inside the cursor/marker.
pub fn wire_digest<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<String> {
    let digest = Sha256::digest(serde_json::to_vec(value)?);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    pub id: u64,
    pub command: Command,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    Hello {
        version: u32,
        client_name: String,
        client_version: String,
        request_kind: RequestKind,
    },
    Status,
    GetViewState,
    GetOperations(OperationsQuery),
    SetOperations(OperationEdits),
    GetSettings {
        query: Option<String>,
        keys: Option<Vec<String>>,
        page: Option<u32>,
    },
    SetSettings {
        changes: serde_json::Map<String, serde_json::Value>,
    },
    SetFavorite {
        path: String,
        name: Option<String>,
        item_index: Option<bool>,
        container_index: Option<bool>,
    },
    StackScript {
        source: Option<String>,
        part: Option<u32>,
        expected_sha256: Option<String>,
    },
    OperationScript {
        source: Option<String>,
        part: Option<u32>,
        expected_sha256: Option<String>,
    },
    SoundChain(SoundChainRequest),
    SearchItems {
        query: String,
        kind: Option<ItemKind>,
        limit: Option<u32>,
        cursor: Option<String>,
    },
    ListTags {
        choice: TagChoice,
        limit: Option<u32>,
        cursor: Option<String>,
    },
    ItemsByTag {
        tag: String,
        kind: Option<ItemKind>,
        limit: Option<u32>,
        cursor: Option<String>,
    },
    ListCollections {
        limit: Option<u32>,
        cursor: Option<String>,
    },
    GetCollection {
        id: Option<String>,
        name: Option<String>,
        limit: Option<u32>,
        cursor: Option<String>,
    },
    ListLibrary {
        kind: LibraryKind,
        stars: Option<u8>,
        #[serde(default)]
        max_stars: Option<u8>,
        limit: Option<u32>,
        cursor: Option<String>,
    },
    GetItemInfo {
        items: Vec<ItemRef>,
        limit: Option<u32>,
        cursor: Option<String>,
    },
    GetTranscript {
        item: ItemRef,
        start_secs: Option<f64>,
        cursor: Option<String>,
    },
    ListFolder {
        path: String,
        subresource: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        media: bool,
        #[serde(default)]
        min_stars: Option<u8>,
        #[serde(default)]
        max_stars: Option<u8>,
        #[serde(default)]
        kinds: Option<Vec<FolderKind>>,
        #[serde(default)]
        recursive: bool,
        #[serde(default)]
        max_depth: Option<u32>,
        #[serde(default)]
        name_contains: Option<String>,
        #[serde(default)]
        extensions: Option<Vec<String>>,
        #[serde(default)]
        tagged: Option<bool>,
        limit: Option<u32>,
        cursor: Option<String>,
    },
    SummarizeFolder {
        path: String,
        subresource: Option<String>,
        #[serde(default)]
        min_stars: Option<u8>,
        #[serde(default)]
        max_stars: Option<u8>,
        #[serde(default)]
        kinds: Option<Vec<FolderKind>>,
        #[serde(default)]
        recursive: bool,
        #[serde(default)]
        max_depth: Option<u32>,
        #[serde(default)]
        name_contains: Option<String>,
        #[serde(default)]
        extensions: Option<Vec<String>>,
        #[serde(default)]
        tagged: Option<bool>,
    },
    GetThumbnail {
        items: Vec<ItemRef>,
        long_side: Option<u32>,
        cursor: Option<String>,
    },
    OpenInViewer {
        path: String,
    },
    CreateCollection {
        name: String,
    },
    RenameCollection {
        id: String,
        name: String,
    },
    AddToCollection {
        id: String,
        items: Vec<ItemRef>,
    },
    RemoveFromCollection {
        id: String,
        items: Vec<ItemRef>,
    },
    AddTags {
        items: Vec<ItemRef>,
        tags: Vec<String>,
    },
    RemoveTags {
        items: Vec<ItemRef>,
        tags: Vec<String>,
    },
    SetRating {
        items: Vec<ItemRef>,
        stars: u8,
    },
    Cancel {
        request_id: u64,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Response {
    pub id: u64,
    pub result: Result<Payload, AgentError>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Payload {
    Hello { version: u32 },
    Status(StatusPayload),
    ViewState(ViewState),
    Operations(OperationsPage),
    OperationsWrite(OperationsWriteResult),
    Settings(SettingsPage),
    SettingsWrite(SettingsWriteResult),
    FavoriteWrite(FavoriteWriteResult),
    StackScript(StackScriptResult),
    OperationScript(OperationScriptResult),
    SoundChain(SoundChainResult),
    Items(ItemPage),
    Tags(TagPage),
    Collections(CollectionPage),
    Library(LibraryPage),
    Info(InfoPage),
    Transcript(TranscriptReadResult),
    Folder(FolderPage),
    FolderSummary(FolderSummary),
    Thumbnails(ThumbnailResponse),
    Opened(OpenResult),
    CollectionWrite(CollectionWriteResult),
    TagWrite(MetadataWriteResult),
    RatingWrite(MetadataWriteResult),
    Cancelled,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenResult {
    pub status: OpenStatus,
    pub message: String,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OpenStatus {
    Accepted,
}
/// Completed collection actor result. Item outcomes refer to zero-based input
/// positions, grouped by status so all 500 results fit the MCP output budget.
/// Every input position occurs exactly once; paths are never repeated here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum CollectionWriteResult {
    Created {
        id: String,
    },
    Renamed {
        id: String,
        changed: bool,
    },
    Items {
        id: String,
        outcomes: Vec<CollectionItemOutcome>,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CollectionItemOutcome {
    Added {
        indices: Vec<u16>,
    },
    Duplicate {
        indices: Vec<u16>,
    },
    Removed {
        indices: Vec<u16>,
    },
    NotPresent {
        indices: Vec<u16>,
    },
    CapacityRejected {
        indices: Vec<u16>,
    },
    Skipped {
        indices: Vec<u16>,
        reason: CollectionSkipReason,
    },
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CollectionSkipReason {
    InvalidPath,
    NotFound,
    UnsupportedSubresource,
    UnsupportedType,
}
/// Input positions are grouped by status/reason, with every input represented
/// exactly once. Tag acceptance is Queued; its actual result appears in the
/// in-memory change record. Ratings return Changed/Unchanged after writing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MetadataWriteResult {
    pub outcomes: Vec<MetadataItemOutcome>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum MetadataItemOutcome {
    Queued {
        indices: Vec<u16>,
    },
    Changed {
        indices: Vec<u16>,
    },
    Unchanged {
        indices: Vec<u16>,
    },
    Skipped {
        indices: Vec<u16>,
        reason: MetadataSkipReason,
    },
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MetadataSkipReason {
    InvalidPath,
    NotFound,
    UnsupportedType,
    UnsupportedSubresource,
    Unavailable,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Image,
    Pdf,
    Video,
    Audio,
    Archive,
    Folder,
    Other,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentLevel {
    #[default]
    Disabled,
    ReadOnly,
    ReadAndOpen,
    Organize,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PermissionSnapshot {
    pub level: AgentLevel,
    pub thumbnails: bool,
    pub gps: bool,
    #[serde(default)]
    pub sidecars: bool,
    #[serde(default)]
    pub ai_captions: bool,
    #[serde(default)]
    pub auto_tags: bool,
    #[serde(default)]
    pub transcripts: bool,
    #[serde(default)]
    pub current_view: bool,
    #[serde(default)]
    pub settings: bool,
}

/// Snapshot of the logical target in the main viewer context, not render state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ViewState {
    pub view: ViewKind,
    pub folder: Option<String>,
    pub fullscreen: bool,
    pub item: Option<ViewItem>,
    pub search: ViewSearch,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ViewKind {
    Folder,
    SearchResults,
    Tag,
    ReadingHistory,
    Bookmark,
    Rating,
    SmartFolder,
    SubfolderExpansion,
    DriveList,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ViewItem {
    pub path: String,
    pub subresource: Option<String>,
    pub name: String,
    pub kind: ItemKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ViewSearch {
    pub item_index: bool,
    pub favorite: Option<ViewFavorite>,
    pub favorite_root: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ViewFavorite {
    pub path: String,
    pub name: String,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TagChoice {
    Pinned,
    Recent,
    Frequent,
    All,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StatusPayload {
    pub search_scope: Vec<String>,
    pub search_scope_truncated: bool,
    pub app_version: String,
    pub permission: PermissionSnapshot,
    pub fts_ready: bool,
    pub remote_active: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    /// Only tag-view results carry match provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_manual: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_auto: Option<bool>,
    pub path: String,
    pub subresource: Option<String>,
    pub name: String,
    pub kind: ItemKind,
    pub tags: Option<Vec<String>>,
    pub container_tags: Option<Vec<String>>,
    pub rating: u8,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ItemPage {
    pub items: Vec<PageRow<Item>>,
    pub cursor: Option<String>,
    pub truncated: bool,
}
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TagSource {
    #[default]
    Manual,
    Ai,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tag {
    #[serde(default)]
    pub source: TagSource,
    pub name: String,
    pub count: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TagPage {
    pub tags: Vec<PageRow<Tag>>,
    pub cursor: Option<String>,
    pub truncated: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub count: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CollectionPage {
    pub collections: Vec<PageRow<Collection>>,
    pub cursor: Option<String>,
    pub truncated: bool,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Disabled,
    PermissionChanged,
    NotReady,
    BadRequest,
    Conflict,
    VersionMismatch,
    Busy,
    Cancelled,
    Timeout,
    Internal,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentError {
    pub code: ErrorCode,
    pub message: String,
}
impl AgentError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
impl std::fmt::Display for AgentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for AgentError {}

/// The adapter accepts only its own version echoed by the core, independently of MCP.
pub fn check_version(version: u32) -> Result<(), AgentError> {
    if version == AGENT_PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(version_mismatch())
    }
}

/// Core compatibility is deliberately one-way: older adapters, never newer ones.
pub fn supports_adapter_version(version: u32) -> bool {
    (MIN_ADAPTER_PROTOCOL_VERSION..=AGENT_PROTOCOL_VERSION).contains(&version)
}

pub fn version_mismatch() -> AgentError {
    AgentError::new(ErrorCode::VersionMismatch, VERSION_MISMATCH_MESSAGE)
}

/// A clean EOF returns None; partial headers and bodies are errors. Validate before allocation.
pub fn read_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> io::Result<Option<T>> {
    let mut header = [0; 4];
    loop {
        match reader.read(&mut header[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    reader.read_exact(&mut header[1..])?;
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid agent frame length",
        ));
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    parse_unique_json(&bytes)
        .and_then(serde_json::from_value)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "agent frame too large",
        ));
    }
    writer.write_all(&(bytes.len() as u32).to_le_bytes())?;
    writer.write_all(&bytes)?;
    writer.flush()
}

/// Absolute lexical resolution shared by core and adapter; never opens the data directory.
pub fn resolve_data_dir(path: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other.as_os_str()),
        }
    }
    Ok(resolved)
}

/// Caller resolves relative paths and dot segments first; this function performs no filesystem I/O.
pub fn derive_pipe_name(resolved_absolute_data_dir: &Path, user_sid: &str) -> io::Result<String> {
    if !resolved_absolute_data_dir.is_absolute()
        || !user_sid.starts_with("S-")
        || !user_sid
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'S' || b == b'-')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected absolute data directory and Windows SID",
        ));
    }
    let path = resolved_absolute_data_dir.to_str().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "data directory is not Unicode")
    })?;
    let path = path.replace('/', "\\").to_lowercase();
    let path = path
        .strip_prefix(r"\\?\unc\")
        .map(|p| format!(r"\\{p}"))
        .unwrap_or_else(|| path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned());
    let normalized = path.trim_end_matches('\\');
    let digest = Sha256::digest(normalized.as_bytes());
    let hash: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        r"\\.\pipe\{AGENT_PIPE_NAMESPACE}-{user_sid}-{hash}"
    ))
}

#[cfg(windows)]
pub fn current_user_sid() -> io::Result<String> {
    use windows::{
        Win32::{
            Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree},
            Security::{
                Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY,
                TOKEN_USER, TokenUser,
            },
            System::Threading::{GetCurrentProcess, OpenProcessToken},
        },
        core::PWSTR,
    };
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .map_err(io::Error::other)?;
    let result = (|| {
        let mut len = 0;
        let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut len) };
        if len < std::mem::size_of::<TOKEN_USER>() as u32 {
            return Err(io::Error::last_os_error());
        }
        let mut data = vec![0usize; (len as usize).div_ceil(std::mem::size_of::<usize>())];
        unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                Some(data.as_mut_ptr().cast()),
                len,
                &mut len,
            )
        }
        .map_err(io::Error::other)?;
        let user = unsafe { &*data.as_ptr().cast::<TOKEN_USER>() };
        let mut text = PWSTR::null();
        unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }.map_err(io::Error::other)?;
        let result = unsafe { text.to_string() }.map_err(io::Error::other);
        unsafe {
            let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        }
        result
    })();
    unsafe {
        let _ = CloseHandle(token);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handshake_version_requires_exact_equality() {
        for version in [0, 1, 2, 3, AGENT_PROTOCOL_VERSION, u32::MAX] {
            if version == AGENT_PROTOCOL_VERSION {
                assert!(check_version(version).is_ok());
            } else {
                let error = check_version(version).unwrap_err();
                assert_eq!(error.code, ErrorCode::VersionMismatch);
                assert_eq!(error.message, VERSION_MISMATCH_MESSAGE);
            }
        }
    }
    #[test]
    fn frame_roundtrip_and_boundaries() {
        let request = Request {
            id: 4,
            command: Command::SearchItems {
                query: "猫".into(),
                kind: Some(ItemKind::Image),
                limit: Some(50),
                cursor: None,
            },
        };
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &request).unwrap();
        assert_eq!(
            read_frame::<_, Request>(&mut &bytes[..]).unwrap(),
            Some(request)
        );
        assert!(read_frame::<_, Request>(&mut &[][..]).unwrap().is_none());
        for bad in [
            vec![1],
            vec![0, 0, 0, 0],
            ((MAX_FRAME_BYTES + 1) as u32).to_le_bytes().to_vec(),
            vec![2, 0, 0, 0, b'{'],
        ] {
            assert!(read_frame::<_, Request>(&mut &bad[..]).is_err());
        }
        assert!(write_frame(&mut Vec::new(), &"x".repeat(MAX_FRAME_BYTES)).is_err());
        let expanded = "猫".repeat(400_000);
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &expanded).unwrap();
        assert!(bytes.len() > 1024 * 1024);
        assert_eq!(
            read_frame::<_, String>(&mut &bytes[..]).unwrap(),
            Some(expanded)
        );
    }
    #[test]
    fn namespace_is_normalized_and_isolated() {
        let sid = "S-1-5-21-123";
        let base = derive_pipe_name(Path::new(r"C:\Users\Test\data"), sid).unwrap();
        assert!(base.starts_with(r"\\.\pipe\mimageviewer-agent-v3-"));
        assert_eq!(
            base,
            derive_pipe_name(Path::new("c:/users/test/data/"), sid).unwrap()
        );
        assert_eq!(
            base,
            derive_pipe_name(Path::new(r"\\?\C:\Users\Test\data"), sid).unwrap()
        );
        assert_ne!(base, derive_pipe_name(Path::new(r"C:\other"), sid).unwrap());
        assert_ne!(
            base,
            derive_pipe_name(Path::new(r"C:\Users\Test\data"), "S-1-5-21-124").unwrap()
        );
        assert!(derive_pipe_name(Path::new("relative"), sid).is_err());
        assert!(derive_pipe_name(Path::new(r"C:\data"), "invalid/name").is_err());
        let unc = derive_pipe_name(Path::new(r"\\server\share\data"), sid).unwrap();
        assert_eq!(
            unc,
            derive_pipe_name(Path::new(r"\\?\unc\SERVER\share\DATA"), sid).unwrap()
        );
    }
    #[test]
    fn lexical_resolution_does_not_require_existing_directories() {
        let resolved = resolve_data_dir(Path::new(
            r"C:\miv-nonexistent-namespace-test\folder\..\data\.\",
        ))
        .unwrap();
        assert_eq!(
            resolved,
            PathBuf::from(r"C:\miv-nonexistent-namespace-test\data")
        );
        assert!(
            resolve_data_dir(Path::new(r".\not-created\..\data"))
                .unwrap()
                .is_absolute()
        );
        assert_eq!(
            derive_pipe_name(&resolved, "S-1-5-21-1").unwrap(),
            derive_pipe_name(
                &resolve_data_dir(Path::new(r"c:/miv-nonexistent-namespace-test/data/")).unwrap(),
                "S-1-5-21-1"
            )
            .unwrap()
        );
    }
    #[test]
    fn handshake_identity_and_request_kind_are_explicit() {
        let hello = serde_json::json!({
            "id": 1,
            "command": {
                "type": "hello", "version": AGENT_PROTOCOL_VERSION,
                "client_name": "app", "client_version": "1.2", "request_kind": "internal"
            }
        });
        let request: Request = serde_json::from_value(hello.clone()).unwrap();
        assert_eq!(
            request.command,
            Command::Hello {
                version: AGENT_PROTOCOL_VERSION,
                client_name: "app".into(),
                client_version: "1.2".into(),
                request_kind: RequestKind::Internal,
            }
        );
        for field in ["client_version", "request_kind"] {
            let mut incomplete = hello.clone();
            incomplete["command"].as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<Request>(incomplete).is_err());
        }
        assert_eq!(AGENT_PROTOCOL_VERSION, 10);
    }

    #[test]
    fn typed_wire_variants_roundtrip_and_malformed_json_is_rejected() {
        let commands = vec![
            Command::Hello {
                version: AGENT_PROTOCOL_VERSION,
                client_name: "fixture".into(),
                client_version: "1".into(),
                request_kind: RequestKind::Tool,
            },
            Command::Status,
            Command::GetViewState,
            Command::ListTags {
                choice: TagChoice::Pinned,
                limit: Some(17),
                cursor: Some("tags-cursor".into()),
            },
            Command::ItemsByTag {
                tag: "猫".into(),
                kind: None,
                limit: None,
                cursor: Some("opaque".into()),
            },
            Command::ListCollections {
                limit: Some(23),
                cursor: Some("collections-cursor".into()),
            },
            Command::GetCollection {
                id: Some("collection-id".into()),
                name: None,
                limit: Some(1),
                cursor: None,
            },
            Command::ListLibrary {
                max_stars: None,
                kind: LibraryKind::Rated,
                stars: Some(3),
                limit: Some(2),
                cursor: None,
            },
            Command::GetItemInfo {
                items: vec![ItemRef {
                    path: "C:/books/cat.zip".into(),
                    subresource: Some("001.png".into()),
                }],
                limit: Some(MAX_INFO_LIMIT),
                cursor: Some("info-cursor".into()),
            },
            Command::GetTranscript {
                item: ItemRef {
                    path: "C:/videos/cat.mkv".into(),
                    subresource: None,
                },
                start_secs: Some(12.5),
                cursor: Some("transcript-cursor".into()),
            },
            Command::Cancel { request_id: 2 },
            Command::OpenInViewer {
                path: "C:/books/猫.zip".into(),
            },
        ];
        for command in commands {
            let request = Request { id: 2, command };
            let mut bytes = vec![];
            write_frame(&mut bytes, &request).unwrap();
            assert_eq!(
                read_frame::<_, Request>(&mut &bytes[..]).unwrap(),
                Some(request)
            );
        }
        assert!(read_frame::<_, Request>(&mut &[1, 0, 0, 0, b'{'][..]).is_err());
        let response = Response {
            id: 1,
            result: Err(AgentError::new(
                ErrorCode::PermissionChanged,
                "許可が変更されました",
            )),
        };
        assert_eq!(
            serde_json::to_value(&response).unwrap()["result"]["Err"]["code"],
            "permission_changed"
        );
        let mut bytes = vec![];
        write_frame(&mut bytes, &response).unwrap();
        assert_eq!(
            read_frame::<_, Response>(&mut &bytes[..]).unwrap(),
            Some(response)
        );
    }

    #[test]
    fn permission_order_and_serde_include_read_and_open_without_enabling_defaults() {
        assert!(AgentLevel::Disabled < AgentLevel::ReadOnly);
        assert!(AgentLevel::ReadOnly < AgentLevel::ReadAndOpen);
        assert!(AgentLevel::ReadAndOpen < AgentLevel::Organize);
        assert_eq!(
            serde_json::to_string(&AgentLevel::Organize).unwrap(),
            r#""organize""#
        );
        assert_eq!(
            serde_json::from_str::<AgentLevel>(r#""organize""#).unwrap(),
            AgentLevel::Organize
        );
        assert_eq!(
            serde_json::to_string(&AgentLevel::ReadAndOpen).unwrap(),
            r#""read_and_open""#
        );
        assert_eq!(
            PermissionSnapshot::default(),
            PermissionSnapshot {
                sidecars: false,
                auto_tags: false,
                current_view: false,
                settings: false,

                level: AgentLevel::Disabled,
                thumbnails: false,
                gps: false,
                ai_captions: false,
                transcripts: false,
            }
        );
    }

    #[test]
    fn collection_write_wire_roundtrips_grouped_input_positions() {
        assert_eq!(AGENT_PROTOCOL_VERSION, 10);
        let reference = ItemRef {
            path: "C:/本.zip".into(),
            subresource: Some("001.png".into()),
        };
        for command in [
            Command::CreateCollection {
                name: "同名可".into(),
            },
            Command::RenameCollection {
                id: "id".into(),
                name: "改名".into(),
            },
            Command::AddToCollection {
                id: "id".into(),
                items: vec![reference.clone()],
            },
            Command::RemoveFromCollection {
                id: "id".into(),
                items: vec![reference],
            },
        ] {
            let mut bytes = vec![];
            write_frame(&mut bytes, &command).unwrap();
            assert_eq!(
                read_frame::<_, Command>(&mut &bytes[..]).unwrap(),
                Some(command)
            );
        }
        for result in [
            CollectionWriteResult::Created { id: "id".into() },
            CollectionWriteResult::Renamed {
                id: "id".into(),
                changed: false,
            },
            CollectionWriteResult::Items {
                id: "id".into(),
                outcomes: vec![CollectionItemOutcome::Skipped {
                    indices: (0..MAX_WRITE_ITEMS as u16).collect(),
                    reason: CollectionSkipReason::UnsupportedSubresource,
                }],
            },
        ] {
            let response = Response {
                id: 1,
                result: Ok(Payload::CollectionWrite(result)),
            };
            let json = serde_json::to_value(&response).unwrap();
            assert_eq!(serde_json::from_value::<Response>(json).unwrap(), response);
            assert!(mcp_content_chars(&response).unwrap() < MAX_PAGE_CHARS);
        }
        assert_eq!(
            serde_json::to_value(ErrorCode::Conflict).unwrap(),
            "conflict"
        );
    }

    #[test]
    fn caption_and_transcript_permissions_default_false() {
        let old = r#"{"level":"read_only","thumbnails":true,"gps":false}"#;
        let mut permission: PermissionSnapshot = serde_json::from_str(old).unwrap();
        assert!(!permission.ai_captions);
        assert!(!permission.transcripts);
        assert!(!permission.auto_tags);
        permission.ai_captions = true;
        permission.transcripts = true;
        permission.auto_tags = true;
        assert_eq!(
            serde_json::from_str::<PermissionSnapshot>(
                &serde_json::to_string(&permission).unwrap()
            )
            .unwrap(),
            permission
        );
        assert_eq!(AGENT_PROTOCOL_VERSION, 10);
    }

    #[test]
    fn transcript_wire_roundtrips_tagged_states_and_flattened_pages() {
        let info = TranscriptInfo {
            model: "fixture-model".into(),
            created_at: 1_730_000_000_000,
            audio_stream: Some(2),
            duration_secs: 60.5,
            segment_count: 2,
            char_count: 8,
            stale: false,
        };
        for field in [
            TranscriptField::Present(info.clone()),
            TranscriptField::None,
            TranscriptField::Failed,
            TranscriptField::NotPermitted,
        ] {
            let value = serde_json::to_value(&field).unwrap();
            assert_eq!(
                serde_json::from_value::<TranscriptField>(value.clone()).unwrap(),
                field
            );
            assert_eq!(
                value.get("value").is_some(),
                matches!(field, TranscriptField::Present(_))
            );
        }
        let page = TranscriptPage {
            info,
            segments: vec![TranscriptSegmentInfo {
                start_secs: 12.5,
                end_secs: 15.0,
                text: TextValue {
                    text: "猫の声".into(),
                    truncated: true,
                },
            }],
            cursor: Some("opaque".into()),
            truncated: true,
        };
        let value = serde_json::to_value(&page).unwrap();
        assert!(value.get("info").is_none());
        assert_eq!(value["model"], "fixture-model");
        assert_eq!(value["segments"][0]["start_secs"], 12.5);
        assert_eq!(value["segments"][0]["text"]["truncated"], true);
        for read in [
            TranscriptReadResult::Present(page),
            TranscriptReadResult::None,
            TranscriptReadResult::Failed,
            TranscriptReadResult::NotApplicable,
        ] {
            let response = Response {
                id: 5,
                result: Ok(Payload::Transcript(read.clone())),
            };
            let mut bytes = vec![];
            write_frame(&mut bytes, &response).unwrap();
            assert_eq!(
                read_frame::<_, Response>(&mut &bytes[..]).unwrap(),
                Some(response)
            );
            let value = serde_json::to_value(&read).unwrap();
            assert_eq!(
                value.get("value").is_some(),
                matches!(read, TranscriptReadResult::Present(_))
            );
        }
        assert!(serde_json::from_str::<TranscriptField>(r#"{"status":"not_applicable"}"#).is_err());
        assert!(
            serde_json::from_str::<TranscriptReadResult>(r#"{"status":"not_permitted"}"#).is_err()
        );
        assert!(serde_json::from_str::<TranscriptReadResult>(r#"{"status":"present"}"#).is_err());
    }

    #[test]
    fn metadata_write_wire_roundtrips_and_full_batch_outcomes_fit_budget() {
        assert_eq!(AGENT_PROTOCOL_VERSION, 10);
        let reference = ItemRef {
            path: "C:/本.zip".into(),
            subresource: Some("001.png".into()),
        };
        for command in [
            Command::AddTags {
                items: vec![reference.clone()],
                tags: vec!["猫".into()],
            },
            Command::RemoveTags {
                items: vec![reference.clone()],
                tags: vec!["猫".into()],
            },
            Command::SetRating {
                items: vec![reference],
                stars: 0,
            },
        ] {
            let mut bytes = vec![];
            write_frame(&mut bytes, &command).unwrap();
            assert_eq!(
                read_frame::<_, Command>(&mut &bytes[..]).unwrap(),
                Some(command)
            );
        }
        for payload in [
            Payload::TagWrite(MetadataWriteResult {
                outcomes: vec![MetadataItemOutcome::Queued {
                    indices: (0..MAX_WRITE_ITEMS as u16).collect(),
                }],
            }),
            Payload::RatingWrite(MetadataWriteResult {
                outcomes: vec![
                    MetadataItemOutcome::Changed {
                        indices: (0..200).collect(),
                    },
                    MetadataItemOutcome::Unchanged {
                        indices: (200..400).collect(),
                    },
                    MetadataItemOutcome::Skipped {
                        indices: (400..500).collect(),
                        reason: MetadataSkipReason::Unavailable,
                    },
                ],
            }),
        ] {
            let response = Response {
                id: 1,
                result: Ok(payload),
            };
            let value = serde_json::to_value(&response).unwrap();
            assert_eq!(serde_json::from_value::<Response>(value).unwrap(), response);
            assert!(mcp_content_chars(&response).unwrap() < MAX_PAGE_CHARS);
        }
        assert_eq!(MAX_WRITE_TAGS, 10);
        for reason in [
            MetadataSkipReason::InvalidPath,
            MetadataSkipReason::NotFound,
            MetadataSkipReason::UnsupportedType,
            MetadataSkipReason::UnsupportedSubresource,
            MetadataSkipReason::Unavailable,
        ] {
            let outcome = MetadataItemOutcome::Skipped {
                indices: vec![0],
                reason,
            };
            let value = serde_json::to_value(&outcome).unwrap();
            assert_eq!(
                serde_json::from_value::<MetadataItemOutcome>(value).unwrap(),
                outcome
            );
        }
    }

    #[test]
    fn open_wire_uses_typed_accepted_result_without_changing_protocol_version() {
        assert_eq!(AGENT_PROTOCOL_VERSION, 10);
        assert_eq!(
            serde_json::to_value(Command::OpenInViewer {
                path: "C:/猫.png".into(),
            })
            .unwrap(),
            serde_json::json!({"type":"open_in_viewer","path":"C:/猫.png"})
        );
        let response = Response {
            id: 9,
            result: Ok(Payload::Opened(OpenResult {
                status: OpenStatus::Accepted,
                message: "mIV で開く処理を始めました".into(),
            })),
        };
        let value = serde_json::to_value(&response).unwrap();
        assert_eq!(value["result"]["Ok"]["type"], "opened");
        assert_eq!(value["result"]["Ok"]["data"]["status"], "accepted");
        let mut bytes = vec![];
        write_frame(&mut bytes, &response).unwrap();
        assert_eq!(
            read_frame::<_, Response>(&mut &bytes[..]).unwrap(),
            Some(response)
        );
        assert!(
            serde_json::from_value::<OpenResult>(serde_json::json!({
                "status":"displayed", "message":"done"
            }))
            .is_err()
        );
    }

    #[test]
    fn content_budget_matches_actual_structured_and_escaped_text_envelope() {
        for text in ["猫🦊", "a\"\\\n\r\t\u{0000}", "", "plain text"] {
            let value = serde_json::json!({"prompt": text.repeat(1000)});
            let structured = serde_json::to_string(&value).unwrap();
            let text = serde_json::to_string(&structured).unwrap();
            assert_eq!(
                mcp_content_chars(&value).unwrap(),
                structured.chars().count() + text.chars().count()
            );
            let empty = serde_json::to_string(&serde_json::json!({
                "structuredContent": null,
                "content": [{"type":"text","text": null}]
            }))
            .unwrap();
            let envelope = serde_json::to_string(&serde_json::json!({
                "structuredContent": value,
                "content": [{"type":"text","text": structured}]
            }))
            .unwrap();
            assert_eq!(
                envelope.chars().count() - (empty.chars().count() - 8),
                mcp_content_chars(&value).unwrap()
            );
        }
        assert_eq!(MAX_ITEM_CHARS, 12_000);
        assert_eq!(
            MAX_PAGE_CHARS + MCP_ENVELOPE_RESERVE_CHARS,
            MAX_MCP_RESPONSE_CHARS
        );
        assert_eq!(MAX_FRAME_BYTES, 4 * 1024 * 1024);
    }

    #[test]
    fn oversized_row_marker_has_stable_bounded_identity_and_preserves_position() {
        let identity = ItemRef {
            path: format!("C:/{}.png", "猫\\\"".repeat(15_000)),
            subresource: Some("001.png".into()),
        };
        let omitted = PageRow::<Item>::too_long(&identity).unwrap();
        let PageRow::TooLong(marker) = &omitted else {
            panic!()
        };
        assert_eq!(marker.id.len(), 64);
        assert_eq!(marker.id, wire_digest(&identity).unwrap());
        assert!(mcp_content_chars(&omitted).unwrap() <= MAX_ITEM_CHARS);
        let page = ItemPage {
            items: vec![omitted],
            cursor: Some("next-input-position".into()),
            truncated: true,
        };
        let json = serde_json::to_value(&page).unwrap();
        assert_eq!(json["items"][0]["error"], "too_long");
        assert_eq!(json["cursor"], "next-input-position");
        assert!(json["items"][0].get("path").is_none());
        assert_eq!(serde_json::from_value::<ItemPage>(json).unwrap(), page);
        let normal = Tag {
            source: TagSource::Manual,
            name: "猫".into(),
            count: 1,
        };
        assert_eq!(
            serde_json::to_value(PageRow::Value(normal.clone())).unwrap(),
            serde_json::to_value(normal).unwrap()
        );
    }

    #[test]
    fn typed_metadata_discards_unknown_fields_and_distinguishes_unavailable_from_empty() {
        let exif: ExifInfo = serde_json::from_value(serde_json::json!({
            "make":"camera", "UserComment":"SECRET", "MakerNote":"SECRET", "unknown":"SECRET"
        }))
        .unwrap();
        let json = serde_json::to_string(&exif).unwrap();
        assert!(json.contains("camera"));
        assert!(!json.contains("SECRET"));
        let generation: GenerationInfo = serde_json::from_value(serde_json::json!({
            "prompt":{"text":"cat", "truncated":true},
            "raw":"SECRET", "prompt_json":{"secret":true}, "workflow_json":"SECRET"
        }))
        .unwrap();
        let json = serde_json::to_string(&generation).unwrap();
        assert!(!json.contains("SECRET"));
        assert!(!json.contains("workflow_json"));
        assert_eq!(
            generation.prompt.unwrap(),
            TextValue {
                text: "cat".into(),
                truncated: true
            }
        );
        assert_ne!(
            serde_json::to_value(InfoField::<Vec<String>>::NotApplicable).unwrap(),
            serde_json::to_value(InfoField::Present(Vec::<String>::new())).unwrap()
        );
    }
    #[cfg(windows)]
    #[test]
    fn sid_is_available() {
        assert!(current_user_sid().unwrap().starts_with("S-1-"));
    }
}
