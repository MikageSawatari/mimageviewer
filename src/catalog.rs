use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cover_auto_material::AutoMaterial;
use crate::cover_identity::CoverIdentity;

// RW migration invalidates capability snapshots held by separate RO connections.
static THUMBNAIL_SCHEMA_GENERATION: AtomicU64 = AtomicU64::new(1);

const CATALOG_VERSION: &str = "2";
const PDF_LAYOUT_DIMS_META_KEY: &str = "pdf_layout_dims_version";
const PDF_LAYOUT_DIMS_VERSION: &str = "2";
pub const THUMB_LONG_SIDE: u32 = 512;

/// A known media identity includes empty files and epoch-zero timestamps.
/// Failure to obtain either stamp component is an unknown identity.
pub(crate) fn media_source_identity_from_metadata(
    metadata: &std::fs::Metadata,
) -> Option<(i64, i64)> {
    metadata.modified().ok()?;
    Some((
        crate::ui_helpers::mtime_secs(metadata),
        i64::try_from(metadata.len()).ok()?,
    ))
}

pub(crate) fn media_source_identity(path: &Path) -> Option<(i64, i64)> {
    media_source_identity_from_metadata(&std::fs::metadata(path).ok()?)
}

// -----------------------------------------------------------------------
// DB path helpers
// -----------------------------------------------------------------------

use crate::path_key;

/// `{cache_dir}/{xx}/{sha256}.db` の形式で DB ファイルパスを返す。
/// xx はハッシュ hex 先頭2文字（256サブフォルダに分散）。
pub fn db_path_for(cache_dir: &Path, folder_path: &Path) -> PathBuf {
    // 通常のサブフォルダは従来どおりドライブ文字を捨て、リムーバブルドライブの
    // レター変更でもキャッシュを引き継ぐ。一方でドライブルートだけは `C:\Photos`
    // と `D:\Photos` のような直下同名項目が同じ root catalog / 同じ basename key に
    // 衝突するため、ドライブ文字を保持して DB 自体を分離する。
    let normalized = if path_key::is_drive_or_share_root(folder_path) {
        path_key::normalize_keep_drive(folder_path)
    } else {
        path_key::normalize(folder_path)
    };
    let hash = format!("{:x}", Sha256::digest(normalized.as_bytes()));
    cache_dir.join(&hash[..2]).join(format!("{}.db", hash))
}

// -----------------------------------------------------------------------
// キャッシュエントリ
// -----------------------------------------------------------------------

/// Reconstruct absolute page keys from the reader's source, never meta.folder_path.
fn cover_drive_for(folder: &Path) -> Option<char> {
    let value = folder.to_string_lossy();
    let bytes = value.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| char::from(bytes[0].to_ascii_lowercase()))
}

#[derive(Clone)]
pub struct CacheEntry {
    pub mtime: i64,
    pub file_size: i64,
    pub jpeg_data: Vec<u8>,
    /// The page represented by these pixels, independently of display rotation.
    pub cover: CoverIdentity,
    pub auto_material: AutoMaterial,
    /// 元画像 / PDF thumbnail raster のピクセル寸法 (幅, 高さ)。
    /// 旧バージョンで保存されたエントリには NULL が入るため Option で表現する。
    pub source_dims: Option<(u32, u32)>,
    /// raster の整数丸めに依存しないレイアウト寸法。PDF page box を 1/1000 point で
    /// 保持する。通常画像と旧エントリは NULL。
    pub layout_dims: Option<(u32, u32)>,
    pub folder_provenance: Option<FolderThumbProvenance>,
    pub selection_proof: Option<FolderSelectionProof>,
}

/// Worker-only inventory: representative invalidation must not fetch raster blobs.
#[derive(Clone)]
pub(crate) struct ThumbnailHeader {
    pub(crate) filename: String,
    pub(crate) cover: CoverIdentity,
    pub(crate) auto_material: AutoMaterial,
    pub(crate) folder_provenance: Option<FolderThumbProvenance>,
    pub(crate) selection_proof: Option<FolderSelectionProof>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FolderThumbProvenance {
    AutoSelected,
    Seeded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogRevision {
    pub instance_id: String,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CatalogProofState {
    Present(CatalogRevision),
    Absent,
    Unverifiable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogProofDependency {
    pub directory: PathBuf,
    pub state: CatalogProofState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSelectionWinner {
    pub path: PathBuf,
    pub mtime: i64,
    pub file_size: i64,
    pub archive_row_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSelectionProof {
    pub directories: Vec<CatalogProofDependency>,
    /// Required in serialized v3 proofs. Older proofs that lack this field
    /// cannot silently deserialize as "no pin dependency".
    pub pin_store: PinStoreProof,
    pub winner: FolderSelectionWinner,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<GridSelectionProof>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridSelectionProof {
    pub effective_books_root: PathBuf,
    pub composite: Option<CompositeSelectionProof>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositeSelectionProof {
    pub source_directory: CompositeSourceDirectory,
    pub slots: Vec<CompositeSlotStamp>,
    pub rotation: CompositeRotationSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositeSourceDirectory {
    pub path: PathBuf,
    pub mtime: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositeSlotStamp {
    pub path: PathBuf,
    pub mtime: i64,
    pub file_size: i64,
}

/// The UI compares only settings and memory; default known-folder resolution
/// belongs exclusively to worker-side proof validation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositeRotationSnapshot {
    pub book_root_setting: Option<PathBuf>,
    pub slots: Vec<CompositeSlotRotation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositeSlotRotation {
    pub key: Option<String>,
    pub angle: i32,
}

pub fn composite_rotations_current(
    snapshot: &CompositeRotationSnapshot,
    current_book_root_setting: &Option<PathBuf>,
    mut lookup: impl FnMut(&str) -> Option<i32>,
) -> bool {
    snapshot.book_root_setting == *current_book_root_setting
        && snapshot.slots.iter().all(|slot| {
            slot.key
                .as_deref()
                .is_none_or(|key| lookup(key) == Some(slot.angle))
        })
}

#[cfg(test)]
mod folder_grid_proof_tests {
    use super::*;

    #[test]
    fn folder_grid_single_proof_json_is_byte_identical_and_legacy_readable() {
        let proof = FolderSelectionProof {
            directories: vec![],
            pin_store: PinStoreProof::NotConsulted,
            winner: FolderSelectionWinner {
                path: PathBuf::from("cover.jpg"),
                mtime: 17,
                file_size: 23,
                archive_row_key: None,
            },
            grid: None,
        };
        let released = r#"{"directories":[],"pin_store":"NotConsulted","winner":{"path":"cover.jpg","mtime":17,"file_size":23,"archive_row_key":null}}"#;
        assert_eq!(serde_json::to_string(&proof).unwrap(), released);
        assert_eq!(
            serde_json::from_str::<FolderSelectionProof>(released).unwrap(),
            proof
        );
    }

    #[test]
    fn folder_grid_rotation_predicate_has_identical_database_and_memory_answers() {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("rotation.db");
        let db = crate::rotation_db::RotationDb::open_at(&path).unwrap();
        let key = "c:/pictures/page.png";
        db.set_key(key, crate::rotation_db::Rotation::Cw90).unwrap();
        let snapshot = CompositeRotationSnapshot {
            book_root_setting: None,
            slots: vec![
                CompositeSlotRotation {
                    key: Some(key.into()),
                    angle: 90,
                },
                CompositeSlotRotation {
                    key: None,
                    angle: 0,
                },
            ],
        };
        let memory = std::collections::BTreeMap::from([(key.to_owned(), 90)]);
        let readonly = crate::rotation_db::RotationDb::open_readonly_at(&path).unwrap();
        for expected in [0, 90, 180, 270] {
            let mut changed = snapshot.clone();
            changed.slots[0].angle = expected;
            let from_db = composite_rotations_current(&changed, &None, |key| {
                crate::edit_source::read_caption_rotation(Some(&readonly), Some(key))
                    .ok()
                    .map(|r| r.degrees())
            });
            let from_memory = composite_rotations_current(&changed, &None, |key| {
                Some(memory.get(key).copied().unwrap_or(0))
            });
            assert_eq!(from_db, from_memory);
            assert_eq!(from_db, expected == 90);
        }
        assert!(!composite_rotations_current(
            &snapshot,
            &Some("c:/books".into()),
            |_| Some(90)
        ));
        assert!(!composite_rotations_current(&snapshot, &None, |_| None));
        let no_key = CompositeRotationSnapshot {
            book_root_setting: None,
            slots: vec![CompositeSlotRotation {
                key: None,
                angle: 0,
            }],
        };
        assert!(composite_rotations_current(&no_key, &None, |_| panic!(
            "book slot has no lookup"
        )));
    }

    #[test]
    fn folder_grid_rgba_webp_roundtrip_retains_transparent_slots() {
        let mut image = image::RgbaImage::new(32, 32);
        image::imageops::replace(
            &mut image,
            &image::RgbaImage::from_pixel(15, 15, image::Rgba([200, 50, 20, 255])),
            0,
            0,
        );
        let (bytes, w, h) = encode_thumb_webp_rgba_with_aspect_dims(
            &image::DynamicImage::ImageRgba8(image),
            32,
            80.0,
            (32, 32),
        )
        .unwrap();
        let (rw, rh, rgba) = decode_thumb_to_rgba(&bytes).unwrap();
        assert_eq!((rw, rh), (w, h));
        assert_eq!(rgba[3], 255);
        assert_eq!(*rgba.last().unwrap(), 0);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinStoreProof {
    NotConsulted,
    Observed(CatalogProofState),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CatalogFileStamp {
    db: FileComponentStamp,
    wal: WalFileStamp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileComponentStamp {
    created: Option<std::time::SystemTime>,
    modified: Option<std::time::SystemTime>,
    len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WalFileStamp {
    Absent,
    Present(FileComponentStamp),
    Unverifiable,
}

impl FileComponentStamp {
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        Self {
            created: metadata.created().ok(),
            modified: metadata.modified().ok(),
            len: metadata.len(),
        }
    }
}

impl CatalogFileStamp {
    fn from_path(db_path: &Path, metadata: &std::fs::Metadata) -> Self {
        let mut wal_name = db_path.as_os_str().to_os_string();
        wal_name.push("-wal");
        let wal = match std::fs::metadata(PathBuf::from(wal_name)) {
            Ok(metadata) => WalFileStamp::Present(FileComponentStamp::from_metadata(&metadata)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => WalFileStamp::Absent,
            Err(_) => WalFileStamp::Unverifiable,
        };
        Self {
            db: FileComponentStamp::from_metadata(metadata),
            wal,
        }
    }
}

// Failed legacy initialization is memoized by path and file identity/stamp for
// this process. The selection worker is the sole caller of this path.
fn failed_legacy_initializations() -> &'static Mutex<HashMap<PathBuf, CatalogFileStamp>> {
    static FAILED: OnceLock<Mutex<HashMap<PathBuf, CatalogFileStamp>>> = OnceLock::new();
    FAILED.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(test)]
fn legacy_init_attempts() -> &'static Mutex<HashMap<PathBuf, usize>> {
    static ATTEMPTS: OnceLock<Mutex<HashMap<PathBuf, usize>>> = OnceLock::new();
    ATTEMPTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn valid_dims(width: Option<u32>, height: Option<u32>) -> Option<(u32, u32)> {
    match (width, height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => Some((width, height)),
        _ => None,
    }
}

/// ZIP / 画像のみフォルダ / 変換対象アーカイブのページ数キャッシュ種別。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerPageKind {
    Folder = 1,
    Zip = 2,
    Archive = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContainerPageMeta {
    /// `None` は走査に成功したが、本として扱う対象ではなかったことを表す。
    pub page_count: Option<u32>,
}

/// A definitive media probe result. Interrupted probes are never persisted.
#[derive(Clone, Debug, PartialEq)]
pub enum VideoMeta {
    Read {
        duration_secs: Option<f64>,
        dims: Option<(u32, u32)>,
        codec: Option<String>,
    },
    Unreadable,
}

/// Only definitive results belong in this cache. Transient I/O, cancellation,
/// timeouts, and unavailable video XMP must not be passed to the writer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaTagsCache {
    pub readable: bool,
    pub payload: Option<String>,
}

/// A duration-only catalog row, retaining the exact source identity for listing snapshots.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VideoDurationFact {
    pub(crate) filename: String,
    pub(crate) mtime: i64,
    pub(crate) file_size: i64,
    pub(crate) readable: bool,
    pub(crate) duration_secs: Option<f64>,
}

/// Stored page counts retain every component of their cache identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContainerPageCountFact {
    pub(crate) filename: String,
    pub(crate) kind: i64,
    pub(crate) mtime: i64,
    pub(crate) file_size: i64,
    pub(crate) fingerprint: i64,
    pub(crate) page_count: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PdfPageCountFact {
    pub(crate) filename: String,
    pub(crate) mtime: i64,
    pub(crate) file_size: i64,
    pub(crate) page_count: u32,
    pub(crate) password_required: bool,
}

/// 保存済みサムネのバイト列からヘッダのみで `(w, h)` を取り出す。
/// フォーマットは auto-detect (`with_guessed_format`)。これは旧バージョンが JPEG で
/// 保存していたエントリ ([`decode_thumb_to_color_image`] が "WebP or old JPEG" の
/// 両方を読んでいる) との互換性のため。フルデコードは走らない
/// (`ImageReader::into_dimensions` はチャンクヘッダだけを読む)。
pub fn decode_thumb_dims(data: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

// -----------------------------------------------------------------------
// CatalogDb
// -----------------------------------------------------------------------

// Shared exclusively by catalogs in one cache directory. The owner never holds
// its state lock while acquiring a connection lock or doing filesystem/SQLite I/O.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CatalogAdmission {
    Admitted(u64),
    DisplayOnly(u64),
}

#[derive(Debug)]
pub(crate) enum CatalogDeleteOperation {
    All,
    OlderThan(u64),
    Folder(PathBuf),
}

#[derive(Debug)]
enum CatalogAccessState {
    Accepting(u64),
    Deleting {
        epoch: u64,
        operation: CatalogDeleteOperation,
    },
}

enum AudioArtCacheNotice {
    Fresh,
    Pending(String),
    Shown,
}

struct CatalogAccessInner {
    state: CatalogAccessState,
    active: usize,
    connections: Vec<std::sync::Weak<CatalogConnection>>,
    audio_art_notice: AudioArtCacheNotice,
}

/// Ordinary listing and parent-thumbnail requests use the same persisted stamp.
pub(crate) fn file_stamp(meta: &std::fs::Metadata) -> (i64, i64) {
    (crate::ui_helpers::mtime_secs(meta), meta.len() as i64)
}

/// Captured before handing a general catalog job to a worker. A job may
/// display source pixels after maintenance, but must never adopt a newer epoch
/// in order to recreate or populate catalogs deleted since its acceptance.
#[derive(Clone)]
pub(crate) struct CatalogWork {
    cache_dir: PathBuf,
    admission: CatalogAdmission,
}

impl CatalogWork {
    pub(crate) fn capture(cache_dir: &Path) -> Self {
        Self::with_admission(cache_dir, CatalogAccess::for_cache_dir(cache_dir).admit())
    }

    pub(crate) fn with_admission(cache_dir: &Path, admission: CatalogAdmission) -> Self {
        Self {
            cache_dir: cache_dir.to_path_buf(),
            admission,
        }
    }

    pub(crate) fn open(&self, folder: &Path) -> rusqlite::Result<CatalogDb> {
        CatalogDb::open_admitted(&self.cache_dir, folder, self.admission)
    }

    pub(crate) fn identity(&self) -> (&Path, CatalogAdmission) {
        (&self.cache_dir, self.admission)
    }

    pub(crate) fn open_existing(&self, folder: &Path) -> rusqlite::Result<Option<CatalogDb>> {
        CatalogDb::open_existing_read_only_admitted(&self.cache_dir, folder, self.admission)
    }

    pub(crate) fn is_admitted(&self) -> bool {
        self.access().is_admitted(self.admission)
    }

    /// Existing-file update only. Retain this job's admission; maintenance must
    /// never let a delayed deletion recreate an old catalog or its directories.
    pub(crate) fn open_existing_for_update(
        &self,
        folder: &Path,
    ) -> rusqlite::Result<Option<CatalogDb>> {
        let access = self.access();
        let _lease = access.lease(self.admission)?;
        let path = db_path_for(&self.cache_dir, folder);
        if !catalog_file_exists(&path)? {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let generation = THUMBNAIL_SCHEMA_GENERATION.load(Ordering::Acquire);
        let columns = ThumbnailColumns::detect(&conn)?;
        Ok(Some(CatalogDb::from_connection(
            conn,
            access.clone(),
            self.admission,
            generation,
            columns,
            cover_drive_for(folder),
        )))
    }

    /// Lazy Collection and ordinary-parent lookups require the current columns.
    /// Publish one complete schema snapshot, never a reader of a newly created
    /// file whose writer has not installed `thumbnails` yet. Do not migrate on lookup.
    pub(crate) fn open_existing_collection_parent(
        &self,
        identity: &Path,
    ) -> rusqlite::Result<Option<CatalogDb>> {
        let access = self.access();
        let _lease = access.lease(self.admission)?;
        let path = db_path_for(&self.cache_dir, identity);
        if !catalog_file_exists(&path)? {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let schema_generation = THUMBNAIL_SCHEMA_GENERATION.load(Ordering::Acquire);
        // One statement/snapshot decides the immutable reader capabilities.
        // An incomplete valid SQLite file is a miss, not a cached legacy reader.
        let columns = {
            let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('thumbnails')")?;
            stmt.query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<HashSet<_>>>()?
        };
        let required = [
            "filename",
            "mtime",
            "file_size",
            "width",
            "height",
            "thumb_data",
            "source_width",
            "source_height",
            "layout_width",
            "layout_height",
            "folder_provenance",
            "selection_proof",
        ];
        if !required.iter().all(|column| columns.contains(*column)) {
            return Ok(None);
        }
        Ok(Some(CatalogDb::from_connection(
            conn,
            access.clone(),
            self.admission,
            schema_generation,
            ThumbnailColumns::from_names(&columns),
            cover_drive_for(identity),
        )))
    }

    pub(crate) fn access(&self) -> std::sync::Arc<CatalogAccess> {
        CatalogAccess::for_cache_dir(&self.cache_dir)
    }
}

/// New cache data only. The lexical Collection identity retains drive/UNC and
/// never adopts the ambiguous basename rows of a legacy physical catalog.
pub(crate) fn collection_source_parent_identity(parent: &Path) -> Option<PathBuf> {
    let source = crate::collection_store::CollectionSourcePath::from_trusted(parent).ok()?;
    let hash = format!(
        "{:x}",
        Sha256::digest(source.key().normalized_path().as_bytes())
    );
    Some(PathBuf::from("__collection_source_parent_v1__").join(hash))
}

impl Default for CatalogWork {
    fn default() -> Self {
        Self::capture(&default_cache_dir())
    }
}

pub struct CatalogAccess {
    inner: Mutex<CatalogAccessInner>,
    changed: std::sync::Condvar,
}

impl CatalogAccess {
    fn new() -> Self {
        Self {
            inner: Mutex::new(CatalogAccessInner {
                state: CatalogAccessState::Accepting(0),
                active: 0,
                connections: Vec::new(),
                audio_art_notice: AudioArtCacheNotice::Fresh,
            }),
            changed: std::sync::Condvar::new(),
        }
    }

    pub fn for_cache_dir(cache_dir: &Path) -> std::sync::Arc<Self> {
        static OWNERS: OnceLock<Mutex<HashMap<String, std::sync::Arc<CatalogAccess>>>> =
            OnceLock::new();
        let mut owners = OWNERS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap();
        let key = path_key::normalize_keep_drive(cache_dir);
        if let Some(owner) = owners.get(&key).cloned() {
            return owner;
        }
        let owner = std::sync::Arc::new(Self::new());
        owners.insert(key, owner.clone());
        owner
    }

    pub fn admit(&self) -> CatalogAdmission {
        match self.inner.lock().unwrap().state {
            CatalogAccessState::Accepting(epoch) => CatalogAdmission::Admitted(epoch),
            CatalogAccessState::Deleting { epoch, .. } => CatalogAdmission::DisplayOnly(epoch),
        }
    }

    /// Expected epoch retirement is not a rare cache fault or a user notice.
    pub fn is_admitted(&self, admission: CatalogAdmission) -> bool {
        matches!((self.admit(), admission), (CatalogAdmission::Admitted(current), CatalogAdmission::Admitted(epoch)) if current == epoch)
    }

    /// One rebuildable-cache notice per process/cache directory; no retry state.
    pub fn record_cache_error(&self, detail: impl Into<String>) {
        let mut inner = self.inner.lock().unwrap();
        if matches!(inner.audio_art_notice, AudioArtCacheNotice::Fresh) {
            inner.audio_art_notice = AudioArtCacheNotice::Pending(detail.into());
        }
    }

    /// Memory-only UI polling. A notice can be consumed only once.
    pub fn take_cache_notice(&self) -> Option<String> {
        let mut inner = self.inner.lock().unwrap();
        if !matches!(inner.audio_art_notice, AudioArtCacheNotice::Pending(_)) {
            return None;
        }
        let AudioArtCacheNotice::Pending(detail) =
            std::mem::replace(&mut inner.audio_art_notice, AudioArtCacheNotice::Shown)
        else {
            unreachable!()
        };
        Some(detail)
    }

    /// Worker-only continuation of a catalog-only lookup, never an extraction retry.
    pub fn wait_read_admission(&self, cancel: &AtomicBool) -> Option<CatalogAdmission> {
        self.wait_read_admission_with(|| cancel.load(Ordering::Relaxed))
    }

    pub fn wait_read_admission_with(
        &self,
        canceled: impl Fn() -> bool,
    ) -> Option<CatalogAdmission> {
        loop {
            if canceled() {
                return None;
            }
            let inner = self.inner.lock().unwrap();
            if let CatalogAccessState::Accepting(epoch) = inner.state {
                return Some(CatalogAdmission::Admitted(epoch));
            }
            let _wait = self
                .changed
                .wait_timeout(inner, std::time::Duration::from_millis(20))
                .unwrap();
        }
    }

    fn lease(
        self: &std::sync::Arc<Self>,
        admission: CatalogAdmission,
    ) -> rusqlite::Result<CatalogLease> {
        let mut inner = self.inner.lock().unwrap();
        if !matches!((&inner.state, admission), (CatalogAccessState::Accepting(current), CatalogAdmission::Admitted(epoch)) if *current == epoch)
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        inner.active += 1;
        Ok(CatalogLease {
            owner: self.clone(),
        })
    }

    fn close_lease(self: &std::sync::Arc<Self>) -> CatalogLease {
        // Existing registered handles may close during Deleting. Keep the close
        // in the drain count, without permitting any new SQL or connection open.
        self.inner.lock().unwrap().active += 1;
        CatalogLease {
            owner: self.clone(),
        }
    }

    fn register(&self, connection: &std::sync::Arc<CatalogConnection>) {
        let mut inner = self.inner.lock().unwrap();
        inner
            .connections
            .retain(|connection| connection.strong_count() > 0);
        inner
            .connections
            .push(std::sync::Arc::downgrade(connection));
    }

    /// Memory-only invalidation before starting the cache-maint worker.
    pub(crate) fn begin_delete(
        self: &std::sync::Arc<Self>,
        operation: CatalogDeleteOperation,
    ) -> rusqlite::Result<CatalogDeletion> {
        let mut inner = self.inner.lock().unwrap();
        let CatalogAccessState::Accepting(epoch) = inner.state else {
            return Err(rusqlite::Error::InvalidQuery);
        };
        inner.state = CatalogAccessState::Deleting {
            epoch: epoch.wrapping_add(1),
            operation,
        };
        Ok(CatalogDeletion {
            owner: self.clone(),
        })
    }
}

struct CatalogLease {
    owner: std::sync::Arc<CatalogAccess>,
}
impl Drop for CatalogLease {
    fn drop(&mut self) {
        let mut inner = self.owner.inner.lock().unwrap();
        inner.active -= 1;
        if inner.active == 0 {
            self.owner.changed.notify_all();
        }
    }
}

pub(crate) struct CatalogDeletion {
    owner: std::sync::Arc<CatalogAccess>,
}
impl CatalogDeletion {
    pub(crate) fn retire_connections(&self) {
        self.retire_connections_after_drain(|| {});
    }

    fn retire_connections_after_drain(&self, after_drain: impl FnOnce()) {
        let operation = {
            let inner = self.owner.inner.lock().unwrap();
            match &inner.state {
                CatalogAccessState::Deleting {
                    operation: CatalogDeleteOperation::All,
                    ..
                } => "all".to_owned(),
                CatalogAccessState::Deleting {
                    operation: CatalogDeleteOperation::OlderThan(days),
                    ..
                } => format!("older_than_{days}"),
                CatalogAccessState::Deleting {
                    operation: CatalogDeleteOperation::Folder(folder),
                    ..
                } => format!("folder:{}", folder.display()),
                CatalogAccessState::Accepting(_) => return,
            }
        };
        crate::log!("catalog maintenance retire operation={operation}");
        let connections = {
            let mut inner = self.owner.inner.lock().unwrap();
            while inner.active != 0 {
                inner = self.owner.changed.wait(inner).unwrap();
            }
            std::mem::take(&mut inner.connections)
        };
        after_drain();
        for connection in connections
            .into_iter()
            .filter_map(|connection| connection.upgrade())
        {
            let old = std::mem::replace(
                &mut *connection.state.lock().unwrap(),
                CatalogConnectionState::Retired,
            );
            drop(old); // SQLite close is worker-owned, outside both state locks.
        }
        // A final Arc can begin normal Drop after the first drain and take its
        // Connection just before retirement. That close owns a close lease;
        // wait for it before remove_file, even though the registry now sees Retired.
        let mut inner = self.owner.inner.lock().unwrap();
        while inner.active != 0 {
            inner = self.owner.changed.wait(inner).unwrap();
        }
    }
}
impl Drop for CatalogDeletion {
    fn drop(&mut self) {
        let mut inner = self.owner.inner.lock().unwrap();
        if let CatalogAccessState::Deleting { epoch, .. } = inner.state {
            inner.state = CatalogAccessState::Accepting(epoch);
        }
        self.owner.changed.notify_all();
    }
}

enum CatalogConnectionState {
    Open { connection: Connection, epoch: u64 },
    Retired,
}
struct CatalogConnection {
    state: Mutex<CatalogConnectionState>,
}
struct CatalogConnectionGuard<'a>(std::sync::MutexGuard<'a, CatalogConnectionState>);
impl std::ops::Deref for CatalogConnectionGuard<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        match &*self.0 {
            CatalogConnectionState::Open { connection, .. } => connection,
            CatalogConnectionState::Retired => {
                unreachable!("retired connection guards are never issued")
            }
        }
    }
}
impl std::ops::DerefMut for CatalogConnectionGuard<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        match &mut *self.0 {
            CatalogConnectionState::Open { connection, .. } => connection,
            CatalogConnectionState::Retired => {
                unreachable!("retired connection guards are never issued")
            }
        }
    }
}
impl CatalogConnection {
    fn new(connection: Connection, admission: CatalogAdmission) -> std::sync::Arc<Self> {
        let CatalogAdmission::Admitted(epoch) = admission else {
            unreachable!()
        };
        std::sync::Arc::new(Self {
            state: Mutex::new(CatalogConnectionState::Open { connection, epoch }),
        })
    }
    fn lock(&self) -> rusqlite::Result<CatalogConnectionGuard<'_>> {
        let guard = self.state.lock().unwrap();
        if matches!(*guard, CatalogConnectionState::Retired) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok(CatalogConnectionGuard(guard))
    }
    #[cfg(test)]
    fn try_lock(&self) -> Result<CatalogConnectionGuard<'_>, ()> {
        self.state
            .try_lock()
            .map(CatalogConnectionGuard)
            .map_err(|_| ())
    }
}

// Declaration order matters: release the connection/transaction before the lease.
struct CatalogPhase<'a> {
    connection: CatalogConnectionGuard<'a>,
    _lease: CatalogLease,
}
impl std::ops::Deref for CatalogPhase<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.connection
    }
}
impl std::ops::DerefMut for CatalogPhase<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.connection
    }
}

/// On-disk versions share the released audioart namespace and prune inventory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmbeddedArtKind {
    Mp3V1,
    EpubCoverV1,
}
impl EmbeddedArtKind {
    fn version(self) -> &'static str {
        match self {
            Self::Mp3V1 => "v1",
            Self::EpubCoverV1 => "epub1",
        }
    }
    const ALL: [Self; 2] = [Self::Mp3V1, Self::EpubCoverV1];
}

#[derive(Clone, Debug)]
pub struct AudioArtCatalogScope {
    pub parent: PathBuf,
    prefix: String,
}
impl AudioArtCatalogScope {
    pub fn new(parent: &Path) -> Self {
        let normalized = path_key::normalize_keep_drive(parent);
        let hash = format!("{:x}", Sha256::digest(normalized.as_bytes()));
        Self {
            parent: parent.to_owned(),
            prefix: format!("audioart:{hash}:"),
        }
    }
    pub fn key_for(&self, source: &Path) -> String {
        self.key_for_kind(source, EmbeddedArtKind::Mp3V1)
    }
    pub fn key_for_kind(&self, source: &Path, kind: EmbeddedArtKind) -> String {
        let basename = source
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        format!("{}{}:{basename}", self.prefix, kind.version())
    }
    fn accepts_key(&self, key: &str) -> bool {
        EmbeddedArtKind::ALL
            .into_iter()
            .any(|kind| key.starts_with(&format!("{}{}:", self.prefix, kind.version())))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioArtSourceStamp {
    /// Unix seconds for v1 audio; FILETIME ticks for epub1. Compared only for equality.
    pub mtime_secs: i64,
    pub file_size: i64,
}
impl AudioArtSourceStamp {
    pub fn read(path: &Path) -> Option<Self> {
        media_source_identity(path).map(|(mtime_secs, file_size)| Self {
            mtime_secs,
            file_size,
        })
    }
}

fn catalog_file_exists(path: &Path) -> rusqlite::Result<bool> {
    path.try_exists()
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

pub enum AudioArtCached {
    Miss,
    Pixels(CacheEntry),
    NoArt,
}

fn ensure_audio_art_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS audio_art_absence (filename TEXT NOT NULL PRIMARY KEY, mtime INTEGER NOT NULL, file_size INTEGER NOT NULL);")
}

/// Worker-only APIs return owned values and drop all handles before source work.
pub fn lookup_audio_art(
    cache_dir: &Path,
    scope: &AudioArtCatalogScope,
    key: &str,
    stamp: AudioArtSourceStamp,
    admission: CatalogAdmission,
) -> rusqlite::Result<AudioArtCached> {
    if !scope.accepts_key(key) {
        return Err(rusqlite::Error::InvalidQuery);
    }

    let Some(db) =
        CatalogDb::open_existing_read_only_admitted(cache_dir, &scope.parent, admission)?
    else {
        return Ok(AudioArtCached::Miss);
    };
    let conn = db.phase()?;
    let has_absence: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='audio_art_absence')", [], |row| row.get(0))?;
    let cover_column = if db.thumbnail_columns(&conn)?.cover {
        "cover_key"
    } else {
        "NULL"
    };
    let sql = if has_absence {
        format!(
            "SELECT thumb_data, source_width, source_height, {cover_column} FROM thumbnails WHERE filename=?1 AND mtime=?2 AND file_size=?3 UNION ALL SELECT NULL, NULL, NULL, NULL FROM audio_art_absence WHERE filename=?1 AND mtime=?2 AND file_size=?3 LIMIT 1"
        )
    } else {
        format!(
            "SELECT thumb_data, source_width, source_height, {cover_column} FROM thumbnails WHERE filename=?1 AND mtime=?2 AND file_size=?3 LIMIT 1"
        )
    };
    let row = conn
        .query_row(
            &sql,
            params![key, stamp.mtime_secs, stamp.file_size],
            |row| {
                Ok((
                    row.get::<_, Option<Vec<u8>>>(0)?,
                    row.get::<_, Option<u32>>(1)?,
                    row.get::<_, Option<u32>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?;
    Ok(match row {
        Some((Some(jpeg_data), width, height, cover)) => AudioArtCached::Pixels(CacheEntry {
            mtime: stamp.mtime_secs,
            file_size: stamp.file_size,
            jpeg_data,
            cover: CoverIdentity::from_sql(cover.as_deref(), db.cover_drive),
            auto_material: AutoMaterial::NotAutomatic,
            source_dims: valid_dims(width, height),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
        }),
        Some((None, _, _, _)) => AudioArtCached::NoArt,
        None => AudioArtCached::Miss,
    })
}

pub fn save_audio_art_pixels(
    cache_dir: &Path,
    scope: &AudioArtCatalogScope,
    key: &str,
    entry: &CacheEntry,
    admission: CatalogAdmission,
    cancel: &AtomicBool,
) -> rusqlite::Result<bool> {
    save_audio_art_pixels_with_cancel_check(cache_dir, scope, key, entry, admission, &|| {
        cancel.load(Ordering::Relaxed)
    })
}

pub fn save_audio_art_pixels_with_cancel_check(
    cache_dir: &Path,
    scope: &AudioArtCatalogScope,
    key: &str,
    entry: &CacheEntry,
    admission: CatalogAdmission,
    should_cancel: &impl Fn() -> bool,
) -> rusqlite::Result<bool> {
    if !scope.accepts_key(key) {
        return Err(rusqlite::Error::InvalidQuery);
    }

    if should_cancel() {
        return Ok(false);
    }
    let Some((width, height)) = decode_thumb_dims(&entry.jpeg_data) else {
        return Ok(false);
    };
    let db = CatalogDb::open_admitted(cache_dir, &scope.parent, admission)?;
    let conn = db.phase()?;
    ensure_audio_art_schema(&conn)?;
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM audio_art_absence WHERE filename=?1", [key])?;
    tx.execute("INSERT OR REPLACE INTO thumbnails (filename,mtime,file_size,width,height,thumb_data,source_width,source_height,cover_key,auto_crops) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)", params![key,entry.mtime,entry.file_size,width,height,entry.jpeg_data,entry.source_dims.map(|d| d.0),entry.source_dims.map(|d| d.1),CoverIdentity::Unrotatable.to_sql(db.cover_drive),entry.auto_material.encode()])?;
    if should_cancel() {
        return Ok(false);
    }
    tx.commit()?;
    Ok(true)
}

pub fn save_audio_art_absence(
    cache_dir: &Path,
    scope: &AudioArtCatalogScope,
    key: &str,
    stamp: AudioArtSourceStamp,
    admission: CatalogAdmission,
    cancel: &AtomicBool,
) -> rusqlite::Result<bool> {
    save_audio_art_absence_with_cancel_check(cache_dir, scope, key, stamp, admission, &|| {
        cancel.load(Ordering::Relaxed)
    })
}

pub fn save_audio_art_absence_with_cancel_check(
    cache_dir: &Path,
    scope: &AudioArtCatalogScope,
    key: &str,
    stamp: AudioArtSourceStamp,
    admission: CatalogAdmission,
    should_cancel: &impl Fn() -> bool,
) -> rusqlite::Result<bool> {
    if !scope.accepts_key(key) {
        return Err(rusqlite::Error::InvalidQuery);
    }

    if should_cancel() {
        return Ok(false);
    }
    let db = CatalogDb::open_admitted(cache_dir, &scope.parent, admission)?;
    let conn = db.phase()?;
    ensure_audio_art_schema(&conn)?;
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM thumbnails WHERE filename=?1", [key])?;
    tx.execute(
        "INSERT OR REPLACE INTO audio_art_absence (filename,mtime,file_size) VALUES (?1,?2,?3)",
        params![key, stamp.mtime_secs, stamp.file_size],
    )?;
    if should_cancel() {
        return Ok(false);
    }
    tx.commit()?;
    Ok(true)
}

/// Caller must supply a completed, unfaceted physical inventory for this parent.
pub fn prune_audio_art_scope(
    cache_dir: &Path,
    scope: &AudioArtCatalogScope,
    complete_inventory: &HashSet<String>,
    admission: CatalogAdmission,
    cancel: &AtomicBool,
) -> rusqlite::Result<usize> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(0);
    }
    if !catalog_file_exists(&db_path_for(cache_dir, &scope.parent))? {
        return Ok(0);
    }
    let db = CatalogDb::open_admitted(cache_dir, &scope.parent, admission)?;
    let conn = db.phase()?;
    ensure_audio_art_schema(&conn)?;
    let tx = conn.unchecked_transaction()?;
    let names = {
        let mut stmt = tx.prepare("SELECT filename FROM thumbnails WHERE substr(filename,1,?1)=?2 UNION SELECT filename FROM audio_art_absence WHERE substr(filename,1,?1)=?2")?;
        stmt.query_map(params![scope.prefix.len(), scope.prefix], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut deleted = 0;
    for key in names {
        if cancel.load(Ordering::Relaxed) {
            return Ok(0);
        }
        let basename = key
            .strip_prefix(&scope.prefix)
            .and_then(|key| key.split_once(':'))
            .map(|(_, basename)| basename);
        if basename.is_some_and(|basename| complete_inventory.contains(basename)) {
            continue;
        }
        deleted += tx.execute("DELETE FROM thumbnails WHERE filename=?1", [&key])?;
        deleted += tx.execute("DELETE FROM audio_art_absence WHERE filename=?1", [&key])?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok(0);
    }
    tx.commit()?;
    Ok(deleted)
}

pub struct CatalogDb {
    conn: std::sync::Arc<CatalogConnection>,
    access: std::sync::Arc<CatalogAccess>,
    admission: CatalogAdmission,
    /// Immutable identity for worker-only CacheOnly continuation, not connection state.
    database_path: Option<PathBuf>,
    thumbnail_columns: Mutex<(u64, ThumbnailColumns)>,
    /// Opened source folder's drive, independent of the shared database path.
    cover_drive: Option<char>,
    read_only: bool,
}

#[derive(Clone, Copy, Default)]
struct ThumbnailColumns {
    layout: bool,
    proof: bool,
    cover: bool,
    auto_material: bool,
}

impl ThumbnailColumns {
    const CURRENT: Self = Self {
        layout: true,
        proof: true,
        cover: true,
        auto_material: true,
    };

    fn from_names(columns: &HashSet<String>) -> Self {
        Self {
            layout: columns.contains("layout_width") && columns.contains("layout_height"),
            proof: columns.contains("folder_provenance") && columns.contains("selection_proof"),
            cover: columns.contains("cover_key"),
            auto_material: columns.contains("auto_crops"),
        }
    }

    fn detect(conn: &Connection) -> rusqlite::Result<Self> {
        let mut statement = conn.prepare("SELECT name FROM pragma_table_info('thumbnails')")?;
        let names = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        Ok(Self::from_names(&names))
    }

    fn is_current(self) -> bool {
        self.layout && self.proof && self.cover && self.auto_material
    }
}

/// NULL is legacy absence only; modern automatic keys require a stored kind.
fn decode_auto_material(filename: &str, value: Option<&str>) -> Option<AutoMaterial> {
    match value {
        Some(value) => AutoMaterial::decode(value),
        None => (!crate::thumb_loader::representative_auto_crop_key_parts(filename).is_some_and(
            |(_, token, _)| {
                token.starts_with("|autocrop:v3:")
                    || token.starts_with("|autocrop:v3f:")
                    || token.starts_with("|autocrop:v4:")
                    || token.starts_with("|autocrop:v4f:")
                    || token.starts_with("|autocrop:v4r:")
            },
        ))
        .then_some(AutoMaterial::NotAutomatic),
    }
}

/// journal mode の変更は排他ロックを要求するため、**`busy_timeout` が効かない**。SQLite は
/// デッドロックを避けるためこの競合を待たず、即 `SQLITE_BUSY` (`database is locked`) を返す。
///
/// mode はファイルに永続するので、**必要なのは作成時の 1 回だけ**。それなのに従来は開くたびに
/// 実行していて、一覧を開いた瞬間にサムネイル worker 12 本が同じ新規カタログへ殺到すると、
/// 数本が即失敗していた (2026-08-13 の実害: 一覧の 2 枚が記号のまま残った。再要求はされない)。
///
/// 既に WAL ならまず何もしない。これで 2 回目以降の open はロックを取りに行かない。変換が要る
/// ときだけ直列化し、他所で先に変換されていればそれで目的は果たされている。
fn ensure_wal_journal(conn: &Connection) -> rusqlite::Result<()> {
    if journal_mode_is_wal(conn)? {
        return Ok(());
    }
    // 同一プロセス内の競合はここで消える。別プロセスとの競合は下の再確認で拾う。
    static CONVERT: Mutex<()> = Mutex::new(());
    let _serialized = CONVERT.lock().unwrap_or_else(|error| error.into_inner());
    if journal_mode_is_wal(conn)? {
        return Ok(());
    }
    match conn.execute_batch("PRAGMA journal_mode=WAL;") {
        Ok(()) => Ok(()),
        Err(error) if journal_mode_is_wal(conn).unwrap_or(false) => {
            let _ = error;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn journal_mode_is_wal(conn: &Connection) -> rusqlite::Result<bool> {
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    Ok(mode.eq_ignore_ascii_case("wal"))
}

impl Drop for CatalogDb {
    fn drop(&mut self) {
        let _close = self.access.close_lease();
        // Keep the registered Arc alive until physical close finishes. A maintenance
        // worker can therefore upgrade it and serialize close through this mutex.
        let old = std::mem::replace(
            &mut *self.conn.state.lock().unwrap(),
            CatalogConnectionState::Retired,
        );
        drop(old);
    }
}

impl CatalogDb {
    fn phase(&self) -> rusqlite::Result<CatalogPhase<'_>> {
        let lease = self.access.lease(self.admission)?;
        let connection = self.conn.lock()?;
        if !matches!((&*connection.0, self.admission), (CatalogConnectionState::Open { epoch: current, .. }, CatalogAdmission::Admitted(epoch)) if *current == epoch)
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok(CatalogPhase {
            connection,
            _lease: lease,
        })
    }

    pub fn is_retired(&self) -> bool {
        // Warm UI lookup touches only memory. Never acquire the SQLite mutex here.
        !matches!((self.access.admit(), self.admission), (CatalogAdmission::Admitted(current), CatalogAdmission::Admitted(epoch)) if current == epoch)
    }

    /// Continue one existing CacheOnly lookup after maintenance. The old handle
    /// remains permanently Retired; this temporary handle never creates/migrates
    /// a catalog and cannot promote the request to source decoding or new writes.
    pub fn resume_cache_only_after_maintenance(
        &self,
        key: &str,
        cancel: &impl Fn() -> bool,
    ) -> rusqlite::Result<Option<CacheEntry>> {
        let Some(db) = self.resume_cache_only_catalog_after_maintenance(cancel)? else {
            return Ok(None);
        };
        let entry = db.load_one(key)?;
        if cancel() {
            return Ok(None);
        }
        Ok(entry)
    }

    /// A short read-only successor for one cache-only lookup using its original
    /// database identity. It must remain on the worker and is never cached.
    pub fn resume_cache_only_catalog_after_maintenance(
        &self,
        cancel: &impl Fn() -> bool,
    ) -> rusqlite::Result<Option<Self>> {
        let Some(path) = self.database_path.as_deref() else {
            return Ok(None);
        };
        let Some(admission) = self.access.wait_read_admission_with(cancel) else {
            return Ok(None);
        };
        let _lease = self.access.lease(admission)?;
        if cancel() || !catalog_file_exists(path)? {
            return Ok(None);
        }
        let db =
            Self::open_read_only_at_path(path, self.access.clone(), admission, self.cover_drive)?;
        if cancel() {
            return Ok(None);
        }
        Ok(Some(db))
    }

    fn from_connection(
        connection: Connection,
        access: std::sync::Arc<CatalogAccess>,
        admission: CatalogAdmission,
        schema_generation: u64,
        columns: ThumbnailColumns,
        cover_drive: Option<char>,
    ) -> Self {
        let read_only = connection
            .is_readonly(rusqlite::DatabaseName::Main)
            .unwrap_or(true);
        let database_path = connection
            .path()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let conn = CatalogConnection::new(connection, admission);
        access.register(&conn);
        Self {
            conn,
            access,
            admission,
            database_path,
            thumbnail_columns: Mutex::new((schema_generation, columns)),
            cover_drive,
            read_only,
        }
    }

    fn thumbnail_columns(&self, conn: &Connection) -> rusqlite::Result<ThumbnailColumns> {
        let generation = THUMBNAIL_SCHEMA_GENERATION.load(Ordering::Acquire);
        let mut cached = self.thumbnail_columns.lock().unwrap();
        if cached.0 != generation {
            // A migrated writer (including every App catalog-cache producer)
            // already knows all supported columns. Other catalogs' migrations
            // must not introduce schema SQL into its UI-side warm reads.
            // Only a legacy RO capability snapshot can gain missing columns;
            // those handles are opened/read by the thumbnail I/O workers.
            if !cached.1.is_current() {
                cached.1 = ThumbnailColumns::detect(conn)?;
            }
            cached.0 = generation;
        }
        Ok(cached.1)
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Synthetic catalog namespaces retain their physical source separately.
    /// Apply before publishing this handle so all readers use the same drive.
    pub(crate) fn with_cover_source_folder(mut self, folder: &Path) -> Self {
        self.cover_drive = cover_drive_for(folder);
        self
    }

    pub(crate) fn record_cache_error(&self, detail: impl Into<String>) {
        if !self.is_retired() {
            self.access.record_cache_error(detail);
        }
    }

    /// Open one existing catalog for a folder-representative selection. Legacy
    /// catalogs receive only the additive revision schema, without migrations or
    /// thumbnail-row changes. A failed initialization remains readable but its
    /// revision state is Unverifiable.
    pub fn open_for_folder_selection(
        cache_dir: &Path,
        folder_path: &Path,
    ) -> Result<Option<Self>, String> {
        let access = CatalogAccess::for_cache_dir(cache_dir);
        let admission = access.admit();
        let _lease = access.lease(admission).map_err(|error| error.to_string())?;
        let db_path = db_path_for(cache_dir, folder_path);
        let metadata = match std::fs::metadata(&db_path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let db = Self::open_read_only_at_path(
            &db_path,
            access.clone(),
            admission,
            cover_drive_for(folder_path),
        )
        .map_err(|error| error.to_string())?;
        if matches!(db.revision_state(), CatalogProofState::Present(_)) {
            failed_legacy_initializations()
                .lock()
                .unwrap()
                .remove(&db_path);
            return Ok(Some(db));
        }
        let stamp = CatalogFileStamp::from_path(&db_path, &metadata);
        if failed_legacy_initializations()
            .lock()
            .unwrap()
            .get(&db_path)
            == Some(&stamp)
        {
            return Ok(Some(db));
        }
        #[cfg(test)]
        {
            *legacy_init_attempts()
                .lock()
                .unwrap()
                .entry(db_path.clone())
                .or_default() += 1;
        }
        let initialization = (|| -> rusqlite::Result<()> {
            let conn = Connection::open(&db_path)?;
            conn.busy_timeout(std::time::Duration::from_secs(2))?;
            init_folder_selection_revision_schema(&conn)
        })();
        if initialization.is_ok() {
            failed_legacy_initializations()
                .lock()
                .unwrap()
                .remove(&db_path);
            return Self::open_read_only_at_path(
                &db_path,
                access.clone(),
                admission,
                cover_drive_for(folder_path),
            )
            .map(Some)
            .map_err(|error| error.to_string());
        }
        {
            let __log_arg_1 = &(initialization.unwrap_err());
            crate::log!(
                "folder selection legacy catalog initialization failed: {}: {}",
                db_path.display(),
                __log_arg_1
            )
        };
        // Initialization can partially alter the schema before failing. Store
        // the post-attempt stamp so that this very attempt cannot trigger an
        // immediate retry on the next failed proof validation.
        let after = std::fs::metadata(&db_path)
            .map(|metadata| CatalogFileStamp::from_path(&db_path, &metadata))
            .unwrap_or(stamp);
        failed_legacy_initializations()
            .lock()
            .unwrap()
            .insert(db_path, after);
        Ok(Some(db))
    }

    pub fn revision_state(&self) -> CatalogProofState {
        let Ok(conn) = self.phase() else {
            return CatalogProofState::Unverifiable;
        };
        conn.query_row(
            "SELECT instance_id, revision, ready FROM folder_selection_revision WHERE singleton = 1",
            [],
            |row| {
                let instance_id: String = row.get(0)?;
                let revision: i64 = row.get(1)?;
                let ready: i64 = row.get(2)?;
                Ok((ready == 1).then(|| CatalogRevision {
                    instance_id,
                    revision,
                }))
            },
        )
        .ok()
        .flatten()
        .map(CatalogProofState::Present)
        .unwrap_or(CatalogProofState::Unverifiable)
    }

    /// One candidate stamp and the catalog revision from the same short SQLite
    /// snapshot. The resolver calls this only as it reaches a candidate, which
    /// lets it check cancellation and stop before later rows are queried.
    pub fn load_stamp_snapshot(
        &self,
        key: &str,
    ) -> rusqlite::Result<(CatalogProofState, Option<(i64, i64)>)> {
        let conn = self.phase()?;
        let tx = conn.unchecked_transaction()?;
        let stamp = tx
            .query_row(
                "SELECT mtime, file_size FROM thumbnails WHERE filename = ?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let revision = tx
            .query_row(
                "SELECT instance_id, revision, ready FROM folder_selection_revision WHERE singleton = 1",
                [],
                |row| {
                    let instance_id: String = row.get(0)?;
                    let revision: i64 = row.get(1)?;
                    let ready: i64 = row.get(2)?;
                    Ok((ready == 1).then(|| CatalogRevision {
                        instance_id,
                        revision,
                    }))
                },
            )
            .ok()
            .flatten()
            .map(CatalogProofState::Present)
            .unwrap_or(CatalogProofState::Unverifiable);
        tx.commit()?;
        Ok((revision, stamp))
    }

    /// Idle preparation reads only the primary key and signature, including
    /// legacy catalogs that have no geometry/cover/proof columns.
    pub(crate) fn thumbnail_stamps(
        &self,
        names: &[&str],
        all_names: bool,
    ) -> rusqlite::Result<HashMap<String, (i64, i64)>> {
        let conn = self.phase()?;
        let mut stamps = HashMap::new();
        if all_names {
            let mut stmt = conn.prepare("SELECT filename,mtime,file_size FROM thumbnails")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))?;
            for row in rows {
                let (name, stamp) = row?;
                stamps.insert(name, stamp);
            }
        } else {
            let mut stmt =
                conn.prepare_cached("SELECT mtime,file_size FROM thumbnails WHERE filename=?1")?;
            for &name in names {
                if let Some(stamp) = stmt
                    .query_row([name], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?
                {
                    stamps.insert(name.to_owned(), stamp);
                }
            }
        }
        Ok(stamps)
    }

    pub(crate) fn thumbnail_stamp(&self, name: &str) -> rusqlite::Result<Option<(i64, i64)>> {
        let conn = self.phase()?;
        let mut stmt =
            conn.prepare_cached("SELECT mtime,file_size FROM thumbnails WHERE filename=?1")?;
        stmt.query_row([name], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
    }
    /// cache_dir 配下の適切な場所に DB を開く（なければ作成）。
    /// サブディレクトリも自動作成する。
    pub fn open(cache_dir: &Path, folder_path: &Path) -> rusqlite::Result<Self> {
        let access = CatalogAccess::for_cache_dir(cache_dir);
        Self::open_admitted(cache_dir, folder_path, access.admit())
    }

    pub fn open_admitted(
        cache_dir: &Path,
        folder_path: &Path,
        admission: CatalogAdmission,
    ) -> rusqlite::Result<Self> {
        let access = CatalogAccess::for_cache_dir(cache_dir);
        let _lease = access.lease(admission)?;
        let db_path = db_path_for(cache_dir, folder_path);
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let mut conn = Connection::open(&db_path)?;
        ensure_wal_journal(&conn)?;
        conn.execute_batch("PRAGMA synchronous=NORMAL;")?;
        init_schema(&conn)?;
        migrate_pdf_layout_dims(&mut conn, folder_path)?;
        Ok(Self::from_connection(
            conn,
            access.clone(),
            admission,
            THUMBNAIL_SCHEMA_GENERATION.load(Ordering::Acquire),
            ThumbnailColumns::CURRENT,
            cover_drive_for(folder_path),
        ))
    }

    /// 既存 catalog だけを読み取り専用で開く。ファイル不在では空 DB を作らず Ok(None)。
    /// 呼び出し元はサムネイル重 I/O worker に限定し、UI スレッドから cold open しないこと。
    pub fn open_existing_read_only(
        cache_dir: &Path,
        folder_path: &Path,
    ) -> rusqlite::Result<Option<Self>> {
        let access = CatalogAccess::for_cache_dir(cache_dir);
        Self::open_existing_read_only_admitted(cache_dir, folder_path, access.admit())
    }

    pub fn open_existing_read_only_admitted(
        cache_dir: &Path,
        folder_path: &Path,
        admission: CatalogAdmission,
    ) -> rusqlite::Result<Option<Self>> {
        let access = CatalogAccess::for_cache_dir(cache_dir);
        let _lease = access.lease(admission)?;
        let db_path = db_path_for(cache_dir, folder_path);
        if !catalog_file_exists(&db_path)? {
            return Ok(None);
        }
        Self::open_read_only_at_path(
            &db_path,
            access.clone(),
            admission,
            cover_drive_for(folder_path),
        )
        .map(Some)
    }

    fn open_read_only_at_path(
        db_path: &Path,
        access: std::sync::Arc<CatalogAccess>,
        admission: CatalogAdmission,
        cover_drive: Option<char>,
    ) -> rusqlite::Result<Self> {
        let _lease = access.lease(admission)?;
        let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // Capture the epoch before detection: a migration racing the query
        // leaves an older epoch and is therefore rechecked on the worker read.
        let schema_generation = THUMBNAIL_SCHEMA_GENERATION.load(Ordering::Acquire);
        let columns = ThumbnailColumns::detect(&conn)?;
        Ok(Self::from_connection(
            conn,
            access.clone(),
            admission,
            schema_generation,
            columns,
            cover_drive,
        ))
    }

    /// `load_all` は `thumb_data` も SELECT する。実測で 1 行あたり平均 35 KiB あり
    /// (4,628 枚のカタログで 157 MiB)、5 万枚のフォルダでは寸法を知るためだけに
    /// 1.7 GB を運ぶことになる。整数列だけで答えられる問いにはこちらを使う。
    ///
    /// `page_dims` があるキーは、最後の WebP 保存より新しい寸法として優先する。
    /// 値の `None` は「行はあるが寸法列が NULL」(寸法列より前に保存された古いエントリ) を、
    /// key の不在は「行が無い」を表す。blob からの復元が要る呼び出し側は、前者のときだけ
    /// `load_one` で個別に取り直す。
    pub fn load_source_dims(&self) -> rusqlite::Result<HashMap<String, Option<(u32, u32)>>> {
        self.load_source_dims_for_stamp(None)
    }

    /// EPUB page dimensions belonging to one immutable converted generation.
    /// The same integer columns hold PDF file attributes in ordinary catalogs.
    pub fn load_source_dims_matching(
        &self,
        mtime: i64,
        file_size: i64,
    ) -> rusqlite::Result<HashMap<String, Option<(u32, u32)>>> {
        self.load_source_dims_for_stamp(Some((mtime, file_size)))
    }

    fn load_source_dims_for_stamp(
        &self,
        stamp: Option<(i64, i64)>,
    ) -> rusqlite::Result<HashMap<String, Option<(u32, u32)>>> {
        let conn = self.phase()?;
        // Read-only legacy/Collection catalogs must stay readable without creating tables.
        let has_page_dims: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='page_dims')",
            [],
            |row| row.get(0),
        )?;
        let filter = if stamp.is_some() {
            "mtime = ?1 AND file_size = ?2 AND "
        } else {
            ""
        };
        let mut sql = format!(
            "SELECT filename, source_width, source_height FROM thumbnails WHERE {filter}substr(filename,1,9) <> 'audioart:'"
        );
        if has_page_dims {
            // One SELECT snapshot, with newer dimensions-only records visited last.
            sql.push_str(&format!(
                " UNION ALL SELECT filename, source_width, source_height FROM page_dims WHERE {filter}substr(filename,1,9) <> 'audioart:'"
            ));
        }
        let mut stmt = conn.prepare(&sql)?;
        let mut map = HashMap::new();
        let values = stamp.map(|(mtime, size)| [mtime, size]);
        let iter = stmt.query_map(rusqlite::params_from_iter(values.iter().flatten()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<u32>>(1)?,
                row.get::<_, Option<u32>>(2)?,
            ))
        })?;
        for (filename, width, height) in iter.flatten() {
            map.insert(filename, valid_dims(width, height));
        }
        Ok(map)
    }

    /// Record current page dimensions while preserving any previously saved WebP,
    /// including its original stamp. A later WebP INSERT removes this row atomically.
    pub fn save_page_dims(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        source_dims: Option<(u32, u32)>,
        layout_dims: Option<(u32, u32)>,
    ) -> rusqlite::Result<()> {
        let conn = self.phase()?;
        conn.execute(
            "INSERT OR REPLACE INTO page_dims \
             (filename, mtime, file_size, source_width, source_height, layout_width, layout_height) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                filename,
                mtime,
                file_size,
                source_dims.map(|dims| dims.0),
                source_dims.map(|dims| dims.1),
                layout_dims.map(|dims| dims.0),
                layout_dims.map(|dims| dims.1),
            ],
        )?;
        Ok(())
    }

    pub(crate) fn thumbnail_headers(&self) -> rusqlite::Result<Vec<ThumbnailHeader>> {
        let conn = self.phase()?;
        let columns = self.thumbnail_columns(&conn)?;
        let cover = if columns.cover { "cover_key" } else { "NULL" };
        let material = if columns.auto_material {
            "auto_crops"
        } else {
            "NULL"
        };
        let proof = if columns.proof {
            "folder_provenance, selection_proof"
        } else {
            "NULL, NULL"
        };
        let sql = format!(
            "SELECT filename, {cover}, {material}, {proof} FROM thumbnails WHERE substr(filename,1,9) <> 'audioart:'"
        );
        let mut statement = conn.prepare(&sql)?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut headers = Vec::new();
        for row in rows {
            let (filename, cover, material, provenance, proof) = row?;
            let Some(auto_material) = decode_auto_material(&filename, material.as_deref()) else {
                continue;
            };
            headers.push(ThumbnailHeader {
                filename,
                cover: CoverIdentity::from_sql(cover.as_deref(), self.cover_drive),
                auto_material,
                folder_provenance: provenance.and_then(|value| serde_json::from_str(&value).ok()),
                selection_proof: proof.and_then(|value| serde_json::from_str(&value).ok()),
            });
        }
        Ok(headers)
    }

    /// DB 内の全エントリを HashMap<filename, CacheEntry> として返す（一括 SELECT）。
    pub fn load_all(&self) -> rusqlite::Result<HashMap<String, CacheEntry>> {
        let conn = self.phase()?;
        let columns = self.thumbnail_columns(&conn)?;
        let layout_columns = if columns.layout {
            "layout_width, layout_height"
        } else {
            "NULL, NULL"
        };
        let proof_columns = if columns.proof {
            "folder_provenance, selection_proof"
        } else {
            "NULL, NULL"
        };
        let cover_column = if columns.cover { "cover_key" } else { "NULL" };
        let material_column = if columns.auto_material {
            "auto_crops"
        } else {
            "NULL"
        };
        let sql = format!(
            "SELECT filename, mtime, file_size, thumb_data, source_width, source_height, \
                    {layout_columns}, {proof_columns}, {cover_column}, {material_column} FROM thumbnails WHERE substr(filename,1,9) <> 'audioart:'"
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut map = HashMap::new();
        let iter = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, Option<u32>>(4)?,
                row.get::<_, Option<u32>>(5)?,
                row.get::<_, Option<u32>>(6)?,
                row.get::<_, Option<u32>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<String>>(11)?,
            ))
        })?;
        for item in iter.flatten() {
            let (
                filename,
                mtime,
                file_size,
                jpeg_data,
                src_w,
                src_h,
                layout_w,
                layout_h,
                provenance,
                proof,
                cover,
                material,
            ) = item;
            let Some(auto_material) = decode_auto_material(&filename, material.as_deref()) else {
                continue;
            };
            let source_dims = match (src_w, src_h) {
                (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
                _ => None,
            };
            map.insert(
                filename,
                CacheEntry {
                    mtime,
                    file_size,
                    jpeg_data,
                    cover: CoverIdentity::from_sql(cover.as_deref(), self.cover_drive),
                    auto_material,
                    source_dims,
                    layout_dims: valid_dims(layout_w, layout_h),
                    folder_provenance: provenance
                        .and_then(|value| serde_json::from_str(&value).ok()),
                    selection_proof: proof.and_then(|value| serde_json::from_str(&value).ok()),
                },
            );
        }
        Ok(map)
    }

    /// Thumbnail payload existence without reading or decoding it. Dimensions-only
    /// rows with NULL pixels do not count, matching the rows accepted by `load_all`.
    pub fn contains_filename(&self, filename: &str) -> rusqlite::Result<bool> {
        let conn = self.phase()?;
        let mut statement = conn.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM thumbnails WHERE filename = ?1 AND thumb_data IS NOT NULL)",
        )?;
        statement.query_row(params![filename], |row| row.get(0))
    }

    /// Compare the fields owned by a video seed without decoding unrelated
    /// thumbnail metadata or allocating a second copy of its stored pixels.
    pub fn matches_video_seed(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        thumb_data: &[u8],
        cover: &CoverIdentity,
    ) -> rusqlite::Result<bool> {
        let conn = self.phase()?;
        let columns = self.thumbnail_columns(&conn)?;
        let cover_column = if columns.cover { "cover_key" } else { "NULL" };
        let sql = format!(
            "SELECT mtime, file_size, thumb_data, {cover_column} FROM thumbnails \
             WHERE filename = ?1 AND thumb_data IS NOT NULL"
        );
        let mut statement = conn.prepare_cached(&sql)?;
        statement
            .query_row(params![filename], |row| {
                if row.get::<_, i64>(0)? != mtime || row.get::<_, i64>(1)? != file_size {
                    return Ok(false);
                }
                let pixels = row.get_ref(2)?;
                let rusqlite::types::ValueRef::Blob(pixels) = pixels else {
                    return Err(rusqlite::Error::InvalidColumnType(
                        2,
                        "thumb_data".to_owned(),
                        pixels.data_type(),
                    ));
                };
                if pixels != thumb_data {
                    return Ok(false);
                }
                let stored_cover = row.get::<_, Option<String>>(3)?;
                Ok(CoverIdentity::from_sql(stored_cover.as_deref(), self.cover_drive) == *cover)
            })
            .optional()
            .map(|matches| matches.unwrap_or(false))
    }

    /// Read only row names under a literal prefix, including `%` and `_` in names.
    pub fn list_filenames_with_prefix(&self, prefix: &str) -> rusqlite::Result<Vec<String>> {
        let conn = self.phase()?;
        let mut statement =
            conn.prepare("SELECT filename FROM thumbnails WHERE substr(filename, 1, ?1) = ?2")?;
        let rows = statement.query_map(params![prefix.chars().count() as i64, prefix], |row| {
            row.get(0)
        })?;
        rows.collect()
    }

    /// 単一エントリのみ取り出す。`load_all` を呼ぶほどではないが特定 key だけ確認したい
    /// 場合用 (例: 仮想フォルダ進入時の親 catalog からの seed lookup)。
    pub fn load_one(&self, filename: &str) -> rusqlite::Result<Option<CacheEntry>> {
        let conn = self.phase()?;
        let columns = self.thumbnail_columns(&conn)?;
        let layout_columns = if columns.layout {
            "layout_width, layout_height"
        } else {
            "NULL, NULL"
        };
        let proof_columns = if columns.proof {
            "folder_provenance, selection_proof"
        } else {
            "NULL, NULL"
        };
        let cover_column = if columns.cover { "cover_key" } else { "NULL" };
        let material_column = if columns.auto_material {
            "auto_crops"
        } else {
            "NULL"
        };
        let sql = format!(
            "SELECT mtime, file_size, thumb_data, source_width, source_height, \
                    {layout_columns}, {proof_columns}, {cover_column}, {material_column} FROM thumbnails WHERE filename = ?1"
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let mut iter = stmt.query_map(params![filename], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, Option<u32>>(3)?,
                row.get::<_, Option<u32>>(4)?,
                row.get::<_, Option<u32>>(5)?,
                row.get::<_, Option<u32>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, Option<String>>(10)?,
            ))
        })?;
        if let Some(item) = iter.next() {
            let (
                mtime,
                file_size,
                jpeg_data,
                src_w,
                src_h,
                layout_w,
                layout_h,
                provenance,
                proof,
                cover,
                material,
            ) = item?;
            let Some(auto_material) = decode_auto_material(filename, material.as_deref()) else {
                return Ok(None);
            };
            let source_dims = match (src_w, src_h) {
                (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
                _ => None,
            };
            return Ok(Some(CacheEntry {
                mtime,
                file_size,
                jpeg_data,
                cover: CoverIdentity::from_sql(cover.as_deref(), self.cover_drive),
                auto_material,
                source_dims,
                layout_dims: valid_dims(layout_w, layout_h),
                folder_provenance: provenance.and_then(|value| serde_json::from_str(&value).ok()),
                selection_proof: proof.and_then(|value| serde_json::from_str(&value).ok()),
            }));
        }
        Ok(None)
    }

    /// `filename` が `prefix` で始まるエントリのうち、mtime / size が最も新しいものを
    /// 1 件だけ返す。フォルダ代表サムネのように base key と `#pin:` 派生 key の
    /// どちらにも既存サムネが残り得る場合の cache-only 参照に使う。
    pub fn load_latest_with_prefix(
        &self,
        prefix: &str,
    ) -> rusqlite::Result<Option<(String, CacheEntry)>> {
        self.load_latest_with_prefix_matching(prefix, None)
    }

    /// As above, but generation validation happens before selecting a winner.
    pub fn load_latest_with_prefix_matching(
        &self,
        prefix: &str,
        stamp: Option<(i64, i64)>,
    ) -> rusqlite::Result<Option<(String, CacheEntry)>> {
        self.load_latest_with_prefix_filtered(prefix, stamp, false)
    }

    /// Cache-only approximation must not copy a row with a representative crop identity.
    pub(crate) fn load_latest_uncropped_with_prefix_matching(
        &self,
        prefix: &str,
        stamp: Option<(i64, i64)>,
    ) -> rusqlite::Result<Option<(String, CacheEntry)>> {
        self.load_latest_with_prefix_filtered(prefix, stamp, true)
    }

    fn load_latest_with_prefix_filtered(
        &self,
        prefix: &str,
        stamp: Option<(i64, i64)>,
        uncropped_only: bool,
    ) -> rusqlite::Result<Option<(String, CacheEntry)>> {
        let conn = self.phase()?;
        let columns = self.thumbnail_columns(&conn)?;
        let layout_columns = if columns.layout {
            "layout_width, layout_height"
        } else {
            "NULL, NULL"
        };
        let proof_columns = if columns.proof {
            "folder_provenance, selection_proof"
        } else {
            "NULL, NULL"
        };
        let cover_column = if columns.cover { "cover_key" } else { "NULL" };
        let material_column = if columns.auto_material {
            "auto_crops"
        } else {
            "NULL"
        };
        let sql = format!(
            "SELECT filename, mtime, file_size, thumb_data, source_width, source_height, \
                    {layout_columns}, {proof_columns}, {cover_column}, {material_column} FROM thumbnails \
             WHERE substr(filename, 1, ?1) = ?2 AND (?3 IS NULL OR (mtime = ?3 AND file_size = ?4)) \
             AND (?5 = 0 OR (instr(filename, '|crop:') = 0 AND instr(filename, '|autocrop:') = 0)) \
             ORDER BY mtime DESC, file_size DESC, filename DESC \
             LIMIT 1"
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut iter = stmt.query_map(
            params![
                prefix.chars().count() as i64,
                prefix,
                stamp.map(|stamp| stamp.0),
                stamp.map(|stamp| stamp.1),
                uncropped_only
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, Option<u32>>(4)?,
                    row.get::<_, Option<u32>>(5)?,
                    row.get::<_, Option<u32>>(6)?,
                    row.get::<_, Option<u32>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, Option<String>>(10)?,
                    row.get::<_, Option<String>>(11)?,
                ))
            },
        )?;
        if let Some(item) = iter.next() {
            let (
                filename,
                mtime,
                file_size,
                jpeg_data,
                src_w,
                src_h,
                layout_w,
                layout_h,
                provenance,
                proof,
                cover,
                material,
            ) = item?;
            let Some(auto_material) = decode_auto_material(&filename, material.as_deref()) else {
                return Ok(None);
            };
            let source_dims = match (src_w, src_h) {
                (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
                _ => None,
            };
            return Ok(Some((
                filename,
                CacheEntry {
                    mtime,
                    file_size,
                    jpeg_data,
                    cover: CoverIdentity::from_sql(cover.as_deref(), self.cover_drive),
                    auto_material,
                    source_dims,
                    layout_dims: valid_dims(layout_w, layout_h),
                    folder_provenance: provenance
                        .and_then(|value| serde_json::from_str(&value).ok()),
                    selection_proof: proof.and_then(|value| serde_json::from_str(&value).ok()),
                },
            )));
        }
        Ok(None)
    }

    /// サムネイルを INSERT OR REPLACE で保存する。
    ///
    /// `width` / `height` はキャッシュされる WebP サムネイルの寸法、
    /// `source_dims` は元画像 / PDF raster のピクセル寸法 (未取得なら None)。
    /// `cover` identifies the page represented by the unrotated pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn save(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        width: u32,
        height: u32,
        source_dims: Option<(u32, u32)>,
        jpeg_data: &[u8],
        cover: &CoverIdentity,
        auto_material: AutoMaterial,
    ) -> rusqlite::Result<()> {
        self.save_with_layout_dims(
            filename,
            mtime,
            file_size,
            width,
            height,
            source_dims,
            None,
            jpeg_data,
            cover,
            auto_material,
        )
    }

    /// `save` に raster と独立したレイアウト寸法を付加する PDF 用保存経路。
    #[allow(clippy::too_many_arguments)]
    pub fn save_with_layout_dims(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        width: u32,
        height: u32,
        source_dims: Option<(u32, u32)>,
        layout_dims: Option<(u32, u32)>,
        jpeg_data: &[u8],
        cover: &CoverIdentity,
        auto_material: AutoMaterial,
    ) -> rusqlite::Result<()> {
        self.save_with_folder_proof(
            filename,
            mtime,
            file_size,
            width,
            height,
            source_dims,
            layout_dims,
            jpeg_data,
            None,
            None,
            cover,
            auto_material,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_with_folder_proof(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        width: u32,
        height: u32,
        source_dims: Option<(u32, u32)>,
        layout_dims: Option<(u32, u32)>,
        jpeg_data: &[u8],
        provenance: Option<FolderThumbProvenance>,
        proof: Option<&FolderSelectionProof>,
        cover: &CoverIdentity,
        auto_material: AutoMaterial,
    ) -> rusqlite::Result<()> {
        let conn = self.phase()?;
        let src_w: Option<u32> = source_dims.map(|(w, _)| w);
        let src_h: Option<u32> = source_dims.map(|(_, h)| h);
        let layout_w: Option<u32> = layout_dims.map(|(w, _)| w);
        let layout_h: Option<u32> = layout_dims.map(|(_, h)| h);
        let provenance_json = provenance
            .map(|value| serde_json::to_string(&value))
            .transpose()
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        let proof_json = proof
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        conn.execute(
            "INSERT OR REPLACE INTO thumbnails \
              (filename, mtime, file_size, width, height, thumb_data, source_width, source_height, \
               layout_width, layout_height, folder_provenance, selection_proof, cover_key, auto_crops) \
              VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                filename,
                mtime,
                file_size,
                width,
                height,
                jpeg_data,
                src_w,
                src_h,
                layout_w,
                layout_h,
                provenance_json,
                proof_json,
                cover.to_sql(self.cover_drive),
                auto_material.encode()
            ],
        )?;
        Ok(())
    }

    /// サムネバイト列のヘッダから `(w, h)` だけを取り出して `save` する薄いラッパ。
    /// `CacheEntry` には寸法フィールドが無いため、save 経由では `(w, h)` を呼び出し側で
    /// 用意する必要がある。仮想フォルダの seed / write-back のように「親 catalog から
    /// バイトをそのままミラーする」用途で繰り返し書きがちなので集約した。
    /// ヘッダのみ解析なのでフルデコードは走らない。
    ///
    /// 戻り値の `bool` は「実際に保存できたか」。`false` は「寸法を取り出せず保存を断念
    /// した」を意味する (= 壊れたバイト列)。呼び出し側はこれをもとに「cache_map にも
    /// 入れない」ことで、サムネ表示時に `Failed` 状態に陥るのを防げる。
    pub fn save_thumb_bytes(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        source_dims: Option<(u32, u32)>,
        jpeg_data: &[u8],
        cover: &CoverIdentity,
        auto_material: AutoMaterial,
    ) -> rusqlite::Result<bool> {
        self.save_thumb_bytes_with_layout_dims(
            filename,
            mtime,
            file_size,
            source_dims,
            None,
            jpeg_data,
            cover,
            auto_material,
        )
    }

    /// `save_thumb_bytes` の PDF レイアウト寸法付き版。
    pub fn save_thumb_bytes_with_layout_dims(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        source_dims: Option<(u32, u32)>,
        layout_dims: Option<(u32, u32)>,
        jpeg_data: &[u8],
        cover: &CoverIdentity,
        auto_material: AutoMaterial,
    ) -> rusqlite::Result<bool> {
        let Some((w, h)) = decode_thumb_dims(jpeg_data) else {
            // 寸法が取れない (= 壊れたバイト列) なら保存を断念。SQLite スキーマ上
            // width/height は NOT NULL なので 0 を入れると整合性が壊れる。
            return Ok(false);
        };
        self.save_with_layout_dims(
            filename,
            mtime,
            file_size,
            w,
            h,
            source_dims,
            layout_dims,
            jpeg_data,
            cover,
            auto_material,
        )?;
        Ok(true)
    }

    pub fn save_auto_folder_bytes(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        source_dims: Option<(u32, u32)>,
        layout_dims: Option<(u32, u32)>,
        data: &[u8],
        proof: Option<&FolderSelectionProof>,
        cover: &CoverIdentity,
        auto_material: AutoMaterial,
    ) -> rusqlite::Result<bool> {
        let Some((width, height)) = decode_thumb_dims(data) else {
            return Ok(false);
        };
        self.save_with_folder_proof(
            filename,
            mtime,
            file_size,
            width,
            height,
            source_dims,
            layout_dims,
            data,
            Some(FolderThumbProvenance::AutoSelected),
            proof,
            cover,
            auto_material,
        )?;
        Ok(true)
    }

    pub fn save_seeded_folder_bytes(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        source_dims: Option<(u32, u32)>,
        data: &[u8],
        cover: &CoverIdentity,
        auto_material: AutoMaterial,
    ) -> rusqlite::Result<bool> {
        let Some((width, height)) = decode_thumb_dims(data) else {
            return Ok(false);
        };
        self.save_with_folder_proof(
            filename,
            mtime,
            file_size,
            width,
            height,
            source_dims,
            None,
            data,
            Some(FolderThumbProvenance::Seeded),
            None,
            cover,
            auto_material,
        )?;
        Ok(true)
    }

    /// 単一エントリを `filename` キーで削除する。該当行が無くてもエラーにしない。
    ///
    /// 用途: フォルダ代表ピンが Video を指していたが対応する `video_pins` の WebP が
    /// 消えた / 空になった場合、`folderthumb:{dir}#pin:...` のキャッシュ行を明示的に
    /// 削除して worker を auto-pick fallback に落とすため (Codex Phase C P2 指摘)。
    pub fn delete_one(&self, filename: &str) -> rusqlite::Result<()> {
        let conn = self.phase()?;
        conn.execute(
            "DELETE FROM thumbnails WHERE filename = ?1",
            params![filename],
        )?;
        Ok(())
    }

    /// A successful file mutation must discard rebuildable facts, even when
    /// the replacement has exactly the same size and modification timestamp.
    pub(crate) fn invalidate_video_file(&self, path: &Path) -> rusqlite::Result<()> {
        let Some(filename) = path.file_name().and_then(|name| name.to_str()) else {
            return Ok(());
        };
        let conn = self.phase()?;
        let tx = conn.unchecked_transaction()?;
        for table in ["thumbnails", "page_dims", "video_meta"] {
            let present: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                [table],
                |row| row.get(0),
            )?;
            if present {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE filename = ?1"),
                    [filename],
                )?;
            }
        }
        let has_media_tags: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='media_tags')",
            [],
            |row| row.get(0),
        )?;
        if has_media_tags {
            tx.execute(
                "DELETE FROM media_tags WHERE source_key = ?1",
                [crate::path_key::normalize_keep_drive(path)],
            )?;
        }
        tx.commit()
    }

    pub(crate) fn delete_exact_keys(&self, filenames: &[String]) -> rusqlite::Result<()> {
        let conn = self.phase()?;
        let tx = conn.unchecked_transaction()?;
        {
            let mut statement = tx.prepare("DELETE FROM thumbnails WHERE filename = ?1")?;
            for filename in filenames {
                statement.execute(params![filename])?;
            }
        }
        tx.commit()
    }

    /// Worker-owned pin refresh publication. Check cancellation inside the catalog write
    /// boundary so a superseded waiter cannot overwrite a newer refresh's video seed.
    pub(crate) fn commit_pin_materializations(
        &self,
        deletes: &[String],
        seeds: &[(String, CacheEntry)],
        cancel: &std::sync::atomic::AtomicBool,
    ) -> rusqlite::Result<bool> {
        use std::sync::atomic::Ordering;
        let conn = self.phase()?;
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let tx = conn.unchecked_transaction()?;
        for key in deletes {
            if cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            tx.execute("DELETE FROM thumbnails WHERE filename = ?1", params![key])?;
        }
        for (key, entry) in seeds {
            if cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let Some((width, height)) = decode_thumb_dims(&entry.jpeg_data) else {
                continue;
            };
            tx.execute(
                "INSERT OR REPLACE INTO thumbnails \
                 (filename, mtime, file_size, width, height, thumb_data, source_width, source_height, \
                  layout_width, layout_height, folder_provenance, selection_proof, cover_key, auto_crops) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, NULL, NULL, ?7, NULL, ?8, ?9)",
                params![key, entry.mtime, entry.file_size, width, height, entry.jpeg_data,
                    serde_json::to_string(&FolderThumbProvenance::Seeded).unwrap(), entry.cover.to_sql(self.cover_drive), entry.auto_material.encode()],
            )?;
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    /// 存続 inventory に対応しない行を両表から削除する。EPUB pin は pending identity
    /// に対応する解決済み世代も保持するが、読取キー・stamp の完全一致は変えない。
    pub fn delete_missing(&self, existing: &HashSet<String>) -> rusqlite::Result<()> {
        let conn = self.phase()?;
        let tx = conn.unchecked_transaction()?;
        for table in ["thumbnails", "page_dims"] {
            let db_names: Vec<String> = {
                let mut stmt = tx.prepare(&format!(
                    "SELECT filename FROM {table} WHERE substr(filename,1,9) <> 'audioart:'"
                ))?;
                stmt.query_map([], |r| r.get(0))?.flatten().collect()
            };
            for name in db_names {
                if !crate::thumbnail_cache_key::inventory_retains_key(existing, &name) {
                    tx.execute(
                        &format!("DELETE FROM {table} WHERE filename = ?1"),
                        params![name],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    // -------------------------------------------------------------------
    // PDF ページ数メタキャッシュ (v1.0.0)
    //
    // load_pdf_as_folder で Enter→ページ一覧の体感を瞬時にするため、PDFium による
    // PDF open + 構造解析 (warm 5-30ms / cold 100-1300ms) の結果をフォルダごとの
    // catalog DB に永続化する。lookup 時に mtime/file_size が一致すれば cache hit
    // とみなし、即座に N セルの placeholder grid を立てる (= 824ms 待ちを回避)。
    //
    // `password_required` は「最後に成功した enumerate がパスワード保護下だったか」
    // を記録する。パスワード保存なしで cache hit のグリッドを見せると、後で保存
    // パスワードが削除された場合に保護を bypass してしまうため、cache 利用前に
    // `password_required==1 && pdf_passwords にエントリ無し` の組み合わせを
    // 明示的に弾く (Codex P1 対応)。
    // -------------------------------------------------------------------

    /// PDF メタキャッシュをルックアップする。
    ///
    /// `(filename, mtime, file_size)` が完全に一致した場合のみ `Some((page_count,
    /// password_required))` を返す。mtime/file_size 不一致は cache miss (None)。
    /// `password_required == true` の場合、呼び出し側は更に「保存パスワードがある」
    /// ことを確認してから cache を利用すること。
    pub fn get_pdf_meta(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
    ) -> rusqlite::Result<Option<(u32, bool)>> {
        let conn = self.phase()?;
        let mut stmt = conn.prepare(
            "SELECT page_count, password_required FROM pdf_meta \
             WHERE filename = ?1 AND mtime = ?2 AND file_size = ?3",
        )?;
        let result = stmt
            .query_row(params![filename, mtime, file_size], |r| {
                let page_count: i64 = r.get(0)?;
                let pw_req: i64 = r.get(1)?;
                Ok((page_count.max(0) as u32, pw_req != 0))
            })
            .ok();
        Ok(result)
    }

    /// PDF メタキャッシュを INSERT OR REPLACE する。
    /// `page_count == 0` のような無効値もそのまま記録 (= 後で stale 検出に使える)。
    /// `password_required` は呼び出し側が「この PDF 固有の保存パスワードが必要」と
    /// 確信している場合だけ true を渡すこと。session 経由の暫定パスワードでは
    /// `set_pdf_meta_thumb` 側を使う (既存値を保持する)。
    pub fn set_pdf_meta(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        page_count: u32,
        password_required: bool,
    ) -> rusqlite::Result<()> {
        let conn = self.phase()?;
        conn.execute(
            "INSERT OR REPLACE INTO pdf_meta \
             (filename, mtime, file_size, page_count, password_required) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                filename,
                mtime,
                file_size,
                page_count as i64,
                if password_required { 1i64 } else { 0i64 },
            ],
        )?;
        Ok(())
    }

    /// 既存 `pdf_meta` 行が **同じ mtime/file_size のとき** のみ `page_count` を更新する。
    /// それ以外 (新規行 / mtime or file_size 変化) は no-op。
    ///
    /// 用途: password=Some だが「この PDF の保存パスワードがある」とは確信できない
    /// 経路 (= session-level の `pdf_current_password` が居座っているだけかもしれない、
    /// or ユーザーがダイアログで入力したが「保存しない」を選んだ)。
    ///
    /// **mtime/file_size 一致条件の理由 (Codex P1 round 3 対応)**:
    /// 単純な `UPDATE WHERE filename=?` だと、stale な「非暗号化版」の行が、暗号化版に
    /// ファイル置換された後の UPDATE で新 mtime/size を被って lookup hit するようになる
    /// → password_required=0 が保持されたまま placeholder で bypass される。
    /// mtime/file_size が既存行と一致するときだけ更新することで、
    ///   - ファイル不変 (= mtime/size 同じ) → 既存 password_required の確信を保ったまま
    ///     page_count を verify update (実質 no-op になることが多い)
    ///   - ファイル変化 (= mtime/size 違う) → no-op、stale 行はそのまま放置。次回 lookup
    ///     で mtime mismatch して miss するので、確信あり経路で改めて書き直される
    /// が成立する。
    pub fn set_pdf_meta_thumb(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        page_count: u32,
    ) -> rusqlite::Result<()> {
        let conn = self.phase()?;
        conn.execute(
            "UPDATE pdf_meta \
             SET page_count = ?4 \
             WHERE filename = ?1 AND mtime = ?2 AND file_size = ?3",
            params![filename, mtime, file_size, page_count as i64],
        )?;
        Ok(())
    }

    /// `password 不要が確信できる場合**用の UPSERT。
    /// 新規行・既存行とも `password_required=0` で書き込み、
    /// `page_count`/`mtime`/`file_size` を更新する。
    ///
    /// 用途: サムネワーカーが `pdf_password=None` で render に成功した場合 (=
    /// PDFium 側で「パスワード不要」と判明した = 確信あり)。
    ///
    /// **既存行の `password_required` も上書きする理由 (review #1 対応)**:
    /// 呼び出し側の不変条件「password=None で render 成功」が成立しているので、
    /// (filename, mtime, file_size) の組合せで指している今のファイルは確実に
    /// 非保護。既存行 `password_required=1` を保持してしまうと、保護版を
    /// 非保護版に差し替えた場合に永続的に「保護扱い」が残り、placeholder grid が
    /// 表示できず無意味なパスワード入力ダイアログを毎回開く羽目になる。
    /// 「render が None で通った時点で password_required は 0 と判明した」事実を
    /// そのまま反映する。
    pub fn set_pdf_meta_safe(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        page_count: u32,
    ) -> rusqlite::Result<()> {
        let conn = self.phase()?;
        conn.execute(
            "INSERT INTO pdf_meta \
             (filename, mtime, file_size, page_count, password_required) \
             VALUES (?1, ?2, ?3, ?4, 0) \
             ON CONFLICT(filename) DO UPDATE SET \
               mtime = excluded.mtime, \
               file_size = excluded.file_size, \
               page_count = excluded.page_count, \
               password_required = 0",
            params![filename, mtime, file_size, page_count as i64],
        )?;
        Ok(())
    }

    /// ZIP / 画像のみフォルダ / 変換対象アーカイブのページ数を、内容 identity と判定設定
    /// fingerprint が完全一致するときだけ返す。失敗結果は保存せず、`page_count=NULL` はフォルダを
    /// 正常に走査した結果「本として扱う対象外」だったことを表す。
    pub fn get_container_page_meta(
        &self,
        filename: &str,
        kind: ContainerPageKind,
        mtime: i64,
        file_size: i64,
        fingerprint: i64,
    ) -> rusqlite::Result<Option<ContainerPageMeta>> {
        let conn = self.phase()?;
        let mut stmt = conn.prepare(
            "SELECT page_count FROM container_page_meta \
             WHERE filename = ?1 AND kind = ?2 AND mtime = ?3 \
               AND file_size = ?4 AND fingerprint = ?5",
        )?;
        stmt.query_row(
            params![filename, kind as i64, mtime, file_size, fingerprint],
            |row| {
                let count: Option<i64> = row.get(0)?;
                Ok(ContainerPageMeta {
                    page_count: count.map(|value| value.max(0) as u32),
                })
            },
        )
        .optional()
    }

    /// Read a folder's duration facts in one query without probing or changing its schema.
    pub(crate) fn load_video_duration_facts(&self) -> rusqlite::Result<Vec<VideoDurationFact>> {
        let conn = self.phase()?;
        let mut stmt = conn.prepare(
            "SELECT filename, mtime, file_size, readable, duration_secs FROM video_meta",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(VideoDurationFact {
                filename: row.get(0)?,
                mtime: row.get(1)?,
                file_size: row.get(2)?,
                readable: row.get(3)?,
                duration_secs: row.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// Two read-only SELECTs; never initialize or migrate page-count tables.
    pub(crate) fn load_listing_page_count_facts(
        &self,
    ) -> rusqlite::Result<(Vec<ContainerPageCountFact>, Vec<PdfPageCountFact>)> {
        let conn = self.phase()?;
        let mut containers = conn.prepare(
            "SELECT filename, kind, mtime, file_size, fingerprint, page_count FROM container_page_meta",
        )?;
        let containers = containers
            .query_map([], |row| {
                let count: Option<i64> = row.get(5)?;
                Ok(ContainerPageCountFact {
                    filename: row.get(0)?,
                    kind: row.get(1)?,
                    mtime: row.get(2)?,
                    file_size: row.get(3)?,
                    fingerprint: row.get(4)?,
                    page_count: count.and_then(|value| u32::try_from(value).ok()),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut pdfs = conn.prepare(
            "SELECT filename, mtime, file_size, page_count, password_required FROM pdf_meta",
        )?;
        let pdfs = pdfs
            .query_map([], |row| {
                let count: i64 = row.get(3)?;
                Ok(PdfPageCountFact {
                    filename: row.get(0)?,
                    mtime: row.get(1)?,
                    file_size: row.get(2)?,
                    page_count: u32::try_from(count).unwrap_or(0),
                    password_required: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((containers, pdfs))
    }

    pub fn get_video_meta(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
    ) -> rusqlite::Result<Option<VideoMeta>> {
        let conn = self.phase()?;
        conn.query_row(
            "SELECT readable, duration_secs, width, height, codec FROM video_meta \
             WHERE filename = ?1 AND mtime = ?2 AND file_size = ?3",
            params![filename, mtime, file_size],
            |row| {
                let readable: bool = row.get(0)?;
                if !readable {
                    return Ok(VideoMeta::Unreadable);
                }
                Ok(VideoMeta::Read {
                    duration_secs: row.get(1)?,
                    dims: valid_dims(row.get(2)?, row.get(3)?),
                    codec: row.get(4)?,
                })
            },
        )
        .optional()
    }

    /// Recheck the source without holding a catalog mutex or SQLite write lock.
    /// Cancellation is checked around the OS stat, which cannot be interrupted.
    pub fn set_video_meta(
        &self,
        source_path: &Path,
        filename: &str,
        mtime: i64,
        file_size: i64,
        meta: &VideoMeta,
        cancel: &AtomicBool,
    ) -> rusqlite::Result<bool> {
        self.set_video_meta_with_source_check(filename, mtime, file_size, meta, cancel, || {
            media_source_identity(source_path)
        })
    }

    fn set_video_meta_with_source_check(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        meta: &VideoMeta,
        cancel: &AtomicBool,
        source_check: impl FnOnce() -> Option<(i64, i64)>,
    ) -> rusqlite::Result<bool> {
        self.set_video_meta_with_checks(
            filename,
            mtime,
            file_size,
            meta,
            &|| cancel.load(Ordering::Relaxed),
            source_check,
        )
    }

    pub(crate) fn set_video_meta_with_cancel_check(
        &self,
        source_path: &Path,
        filename: &str,
        mtime: i64,
        file_size: i64,
        meta: &VideoMeta,
        interrupted: &impl Fn() -> bool,
    ) -> rusqlite::Result<bool> {
        self.set_video_meta_with_checks(filename, mtime, file_size, meta, interrupted, || {
            media_source_identity(source_path)
        })
    }

    fn set_video_meta_with_checks(
        &self,
        filename: &str,
        mtime: i64,
        file_size: i64,
        meta: &VideoMeta,
        interrupted: &impl Fn() -> bool,
        source_check: impl FnOnce() -> Option<(i64, i64)>,
    ) -> rusqlite::Result<bool> {
        if interrupted() {
            return Ok(false);
        }
        let identity = source_check();
        if interrupted() || identity != Some((mtime, file_size)) {
            return Ok(false);
        }
        let (readable, duration_secs, dims, codec) = match meta {
            VideoMeta::Read {
                duration_secs,
                dims,
                codec,
            } => (true, *duration_secs, *dims, codec.as_deref()),
            VideoMeta::Unreadable => (false, None, None, None),
        };
        let mut conn = self.phase()?;
        if interrupted() {
            return Ok(false);
        }
        // The IMMEDIATE transaction contains only SQL writes. A source change
        // after the stat may let this result replace a newer worker's row, but
        // lookups require exact mtime/size equality: that stale row is a miss,
        // costing one later probe rather than publishing incorrect metadata.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if interrupted() {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO video_meta \
             (filename, mtime, file_size, readable, duration_secs, width, height, codec) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(filename) DO UPDATE SET \
               mtime = excluded.mtime, file_size = excluded.file_size, \
               readable = excluded.readable, duration_secs = excluded.duration_secs, \
               width = excluded.width, height = excluded.height, codec = excluded.codec",
            params![
                filename,
                mtime,
                file_size,
                readable,
                duration_secs,
                dims.map(|(w, _)| w),
                dims.map(|(_, h)| h),
                codec
            ],
        )?;
        if interrupted() {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn get_media_tags(
        &self,
        source_path: &Path,
        mtime: i64,
        file_size: i64,
        extractor_version: i64,
    ) -> rusqlite::Result<Option<MediaTagsCache>> {
        let conn = self.phase()?;
        conn.query_row(
            "SELECT readable, payload FROM media_tags WHERE source_key=?1 AND mtime=?2 AND file_size=?3 AND extractor_version=?4",
            params![crate::path_key::normalize_keep_drive(source_path), mtime, file_size, extractor_version],
            |row| Ok(MediaTagsCache { readable: row.get(0)?, payload: row.get(1)? }),
        ).optional()
    }

    /// As for video_meta, source stat happens outside both catalog and SQL locks.
    /// A retired admission prevents all writes, including to a newly opened DB.
    pub fn set_media_tags(
        &self,
        source_path: &Path,
        mtime: i64,
        file_size: i64,
        extractor_version: i64,
        value: &MediaTagsCache,
        cancel: &AtomicBool,
    ) -> rusqlite::Result<bool> {
        self.set_media_tags_with_source_check(
            source_path,
            mtime,
            file_size,
            extractor_version,
            value,
            cancel,
            || media_source_identity(source_path),
        )
    }

    fn set_media_tags_with_source_check(
        &self,
        source_path: &Path,
        mtime: i64,
        file_size: i64,
        extractor_version: i64,
        value: &MediaTagsCache,
        cancel: &AtomicBool,
        source_check: impl FnOnce() -> Option<(i64, i64)>,
    ) -> rusqlite::Result<bool> {
        self.set_media_tags_with_checks(
            source_path,
            mtime,
            file_size,
            extractor_version,
            value,
            &|| cancel.load(Ordering::Relaxed),
            source_check,
        )
    }

    pub(crate) fn set_media_tags_with_cancel_check(
        &self,
        source_path: &Path,
        mtime: i64,
        file_size: i64,
        extractor_version: i64,
        value: &MediaTagsCache,
        interrupted: &impl Fn() -> bool,
    ) -> rusqlite::Result<bool> {
        self.set_media_tags_with_checks(
            source_path,
            mtime,
            file_size,
            extractor_version,
            value,
            interrupted,
            || media_source_identity(source_path),
        )
    }

    fn set_media_tags_with_checks(
        &self,
        source_path: &Path,
        mtime: i64,
        file_size: i64,
        extractor_version: i64,
        value: &MediaTagsCache,
        interrupted: &impl Fn() -> bool,
        source_check: impl FnOnce() -> Option<(i64, i64)>,
    ) -> rusqlite::Result<bool> {
        if interrupted() || self.is_retired() {
            return Ok(false);
        }
        let identity = source_check();
        if interrupted() || identity != Some((mtime, file_size)) || self.is_retired() {
            return Ok(false);
        }
        let mut conn = self.phase()?;
        if interrupted() {
            return Ok(false);
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if interrupted() {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO media_tags (source_key,mtime,file_size,extractor_version,readable,payload) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(source_key) DO UPDATE SET mtime=excluded.mtime,file_size=excluded.file_size,extractor_version=excluded.extractor_version,readable=excluded.readable,payload=excluded.payload",
            params![crate::path_key::normalize_keep_drive(source_path), mtime, file_size, extractor_version, value.readable, if value.readable { value.payload.as_deref() } else { None }],
        )?;
        if interrupted() {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn set_container_page_meta(
        &self,
        filename: &str,
        kind: ContainerPageKind,
        mtime: i64,
        file_size: i64,
        fingerprint: i64,
        page_count: Option<u32>,
    ) -> rusqlite::Result<()> {
        let conn = self.phase()?;
        conn.execute(
            "INSERT INTO container_page_meta \
             (filename, kind, mtime, file_size, fingerprint, page_count) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT(filename, kind) DO UPDATE SET \
               mtime = excluded.mtime, file_size = excluded.file_size, \
               fingerprint = excluded.fingerprint, page_count = excluded.page_count",
            params![
                filename,
                kind as i64,
                mtime,
                file_size,
                fingerprint,
                page_count.map(i64::from),
            ],
        )?;
        Ok(())
    }
}

fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    let previous_schema: i64 = conn.query_row("PRAGMA schema_version", [], |row| row.get(0))?;
    // The INSERT trigger is the common WebP publication boundary, including
    // direct SQL from audio-art and pin batches. Its DELETE is part of the same
    // SQLite statement/transaction; dimensions-only writes never touch WebPs.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (
             key   TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS thumbnails (
             filename       TEXT    NOT NULL PRIMARY KEY,
             mtime          INTEGER NOT NULL,
             file_size      INTEGER NOT NULL,
             width          INTEGER NOT NULL,
             height         INTEGER NOT NULL,
             thumb_data     BLOB    NOT NULL,
             source_width   INTEGER,
             source_height  INTEGER,
             layout_width   INTEGER,
              layout_height  INTEGER,
              folder_provenance TEXT,
              selection_proof TEXT,
              cover_key TEXT,
              auto_crops TEXT
         );
         CREATE TABLE IF NOT EXISTS page_dims (
             filename       TEXT    NOT NULL PRIMARY KEY,
             mtime          INTEGER NOT NULL,
             file_size      INTEGER NOT NULL,
             source_width   INTEGER,
             source_height  INTEGER,
             layout_width   INTEGER,
             layout_height  INTEGER
         );
         CREATE TRIGGER IF NOT EXISTS thumbnail_replaces_page_dims
         AFTER INSERT ON thumbnails BEGIN
             DELETE FROM page_dims WHERE filename = NEW.filename;
         END;
         CREATE TABLE IF NOT EXISTS pdf_meta (
             filename          TEXT    NOT NULL PRIMARY KEY,
             mtime             INTEGER NOT NULL,
             file_size         INTEGER NOT NULL,
             page_count        INTEGER NOT NULL,
             password_required INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS container_page_meta (
             filename       TEXT    NOT NULL,
             kind           INTEGER NOT NULL,
             mtime          INTEGER NOT NULL,
             file_size      INTEGER NOT NULL,
             fingerprint    INTEGER NOT NULL,
             page_count     INTEGER,
             PRIMARY KEY(filename, kind)
         );
         CREATE TABLE IF NOT EXISTS video_meta (
             filename       TEXT    NOT NULL PRIMARY KEY,
             mtime          INTEGER NOT NULL,
             file_size      INTEGER NOT NULL,
             readable       INTEGER NOT NULL,
             duration_secs  REAL,
             width          INTEGER,
             height         INTEGER,
             codec          TEXT
         );
         CREATE TABLE IF NOT EXISTS media_tags (
             source_key TEXT NOT NULL PRIMARY KEY,
             mtime INTEGER NOT NULL,
             file_size INTEGER NOT NULL,
             extractor_version INTEGER NOT NULL,
             readable INTEGER NOT NULL,
             payload TEXT
         );",
    )?;
    // Trigger ownership is at the catalog layer. Install before any migration or
    // delete_missing can mutate thumbnail rows.
    init_folder_selection_revision_schema(conn)?;
    // 非破壊マイグレーション。open ごとの ALTER 失敗ログを避け、並行 open が同時に
    // missing を観測した場合だけ duplicate column を idempotent success として扱う。
    add_thumbnail_column_if_missing(
        conn,
        "source_width",
        "ALTER TABLE thumbnails ADD COLUMN source_width INTEGER",
    )?;
    add_thumbnail_column_if_missing(
        conn,
        "source_height",
        "ALTER TABLE thumbnails ADD COLUMN source_height INTEGER",
    )?;
    add_thumbnail_column_if_missing(
        conn,
        "layout_width",
        "ALTER TABLE thumbnails ADD COLUMN layout_width INTEGER",
    )?;
    add_thumbnail_column_if_missing(
        conn,
        "layout_height",
        "ALTER TABLE thumbnails ADD COLUMN layout_height INTEGER",
    )?;
    add_thumbnail_column_if_missing(
        conn,
        "folder_provenance",
        "ALTER TABLE thumbnails ADD COLUMN folder_provenance TEXT",
    )?;
    add_thumbnail_column_if_missing(
        conn,
        "selection_proof",
        "ALTER TABLE thumbnails ADD COLUMN selection_proof TEXT",
    )?;

    // バージョン不一致（スキーマ変更）の場合は全削除して再生成
    add_thumbnail_column_if_missing(
        conn,
        "cover_key",
        "ALTER TABLE thumbnails ADD COLUMN cover_key TEXT",
    )?;

    add_thumbnail_column_if_missing(
        conn,
        "auto_crops",
        "ALTER TABLE thumbnails ADD COLUMN auto_crops TEXT",
    )?;

    let version: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'version'", [], |r| {
            r.get(0)
        })
        .ok();
    if version.as_deref() != Some(CATALOG_VERSION) {
        conn.execute_batch("DELETE FROM thumbnails;")?;
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('version', ?1)",
            params![CATALOG_VERSION],
        )?;
    }
    let current_schema: i64 = conn.query_row("PRAGMA schema_version", [], |row| row.get(0))?;
    if current_schema != previous_schema {
        THUMBNAIL_SCHEMA_GENERATION.fetch_add(1, Ordering::Release);
    }
    Ok(())
}

fn init_folder_selection_revision_schema(conn: &Connection) -> rusqlite::Result<()> {
    if folder_selection_revision_ready(conn)? {
        return Ok(());
    }
    // Serialize first-time setup in this process. The ready marker is set only
    // after all triggers exist; interrupted setup is retried on the next open.
    static INIT: Mutex<()> = Mutex::new(());
    let _guard = INIT.lock().unwrap_or_else(|error| error.into_inner());
    if folder_selection_revision_ready(conn)? {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS folder_selection_revision (
             singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
             instance_id TEXT NOT NULL,
             revision INTEGER NOT NULL,
             ready INTEGER NOT NULL DEFAULT 0
         );",
    )?;
    let has_ready = conn
        .query_row(
            "SELECT 1 FROM pragma_table_info('folder_selection_revision') WHERE name = 'ready' LIMIT 1",
            [], |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !has_ready {
        match conn.execute(
            "ALTER TABLE folder_selection_revision ADD COLUMN ready INTEGER NOT NULL DEFAULT 0",
            [],
        ) {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(_, Some(message)))
                if message.contains("duplicate column name") => {}
            Err(error) => return Err(error),
        }
    }
    conn.execute(
        "INSERT OR IGNORE INTO folder_selection_revision (singleton, instance_id, revision, ready)
         VALUES (1, ?1, 0, 0)",
        [uuid::Uuid::new_v4().to_string()],
    )?;
    conn.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS folder_selection_revision_insert
         AFTER INSERT ON thumbnails
         WHEN NEW.filename LIKE 'zipthumb:%' OR NEW.filename LIKE 'pdfthumb:%'
              OR (NEW.filename LIKE 'folderthumb:%' AND instr(NEW.filename, '#pin:') > 0)
         BEGIN
             UPDATE folder_selection_revision SET revision = revision + 1 WHERE singleton = 1;
         END;
         CREATE TRIGGER IF NOT EXISTS folder_selection_revision_update
         AFTER UPDATE ON thumbnails
         WHEN NEW.filename LIKE 'zipthumb:%' OR NEW.filename LIKE 'pdfthumb:%'
              OR OLD.filename LIKE 'zipthumb:%' OR OLD.filename LIKE 'pdfthumb:%'
              OR (NEW.filename LIKE 'folderthumb:%' AND instr(NEW.filename, '#pin:') > 0)
              OR (OLD.filename LIKE 'folderthumb:%' AND instr(OLD.filename, '#pin:') > 0)
         BEGIN
             UPDATE folder_selection_revision SET revision = revision + 1 WHERE singleton = 1;
         END;
         CREATE TRIGGER IF NOT EXISTS folder_selection_revision_delete
         AFTER DELETE ON thumbnails
         WHEN OLD.filename LIKE 'zipthumb:%' OR OLD.filename LIKE 'pdfthumb:%'
              OR (OLD.filename LIKE 'folderthumb:%' AND instr(OLD.filename, '#pin:') > 0)
         BEGIN
             UPDATE folder_selection_revision SET revision = revision + 1 WHERE singleton = 1;
         END;",
    )?;
    conn.execute(
        "UPDATE folder_selection_revision SET ready = 1 WHERE singleton = 1 AND ready = 0",
        [],
    )?;
    Ok(())
}

fn folder_selection_revision_ready(conn: &Connection) -> rusqlite::Result<bool> {
    match conn.query_row(
        "SELECT ready FROM folder_selection_revision WHERE singleton = 1",
        [],
        |row| row.get::<_, i64>(0),
    ) {
        Ok(ready) => Ok(ready == 1),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
        Err(error)
            if error.to_string().contains("no such table")
                || error.to_string().contains("no such column") =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Released catalogs store PDF thumbnail raster pixels in `source_*`, but do not
/// contain the page box needed for exact layout. The short-lived development
/// schema version 1 instead wrote page-box units into `source_*`. Neither row can
/// be upgraded from the cached WebP alone, so invalidate only PDF-derived rows
/// once and regenerate both independent dimension pairs.
///
/// A catalog whose owner is a PDF contains its virtual `page_NNNN` rows only;
/// ordinary folder catalogs may contain `pdfthumb:` representative rows beside
/// unrelated image/ZIP entries, which must remain intact.
fn migrate_pdf_layout_dims(conn: &mut Connection, folder_path: &Path) -> rusqlite::Result<()> {
    let current: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            [PDF_LAYOUT_DIMS_META_KEY],
            |row| row.get(0),
        )
        .optional()?;
    if current.as_deref() == Some(PDF_LAYOUT_DIMS_VERSION) {
        return Ok(());
    }

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Another opener may have completed the migration while this connection
    // waited for the write lock. Recheck under the transaction before deleting.
    let version: Option<String> = tx
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            [PDF_LAYOUT_DIMS_META_KEY],
            |row| row.get(0),
        )
        .optional()?;
    if version.as_deref() == Some(PDF_LAYOUT_DIMS_VERSION) {
        return tx.commit();
    }
    let is_pdf_catalog = folder_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
    if is_pdf_catalog {
        tx.execute("DELETE FROM thumbnails", [])?;
    } else {
        tx.execute(
            "DELETE FROM thumbnails WHERE filename LIKE 'pdfthumb:%'",
            [],
        )?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
        params![PDF_LAYOUT_DIMS_META_KEY, PDF_LAYOUT_DIMS_VERSION],
    )?;
    tx.commit()
}

fn add_thumbnail_column_if_missing(
    conn: &Connection,
    column: &str,
    alter_sql: &str,
) -> rusqlite::Result<()> {
    if thumbnail_column_exists(conn, column)? {
        return Ok(());
    }
    match conn.execute(alter_sql, []) {
        Ok(_) => Ok(()),
        Err(rusqlite::Error::SqliteFailure(_, Some(message)))
            if message.contains("duplicate column name") =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn thumbnail_column_exists(conn: &Connection, column: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM pragma_table_info('thumbnails') WHERE name = ?1 LIMIT 1",
            [column],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

// -----------------------------------------------------------------------
// WebP エンコード・デコードヘルパー
// -----------------------------------------------------------------------

/// 画像を `long_side` px にリサイズし、ロッシー WebP でエンコードする。
/// `quality` は 0.0–100.0 (JPEG の quality と同等の意味)。
/// 戻り値: (webp_bytes, width, height)
///
/// リサイズは SIMD 実装の `fast_image_resize` を Lanczos3 で使用する
/// (image crate のスカラー Lanczos3 より 3-5 倍速い)。
pub fn encode_thumb_webp(
    img: &image::DynamicImage,
    long_side: u32,
    quality: f32,
) -> Option<(Vec<u8>, u32, u32)> {
    encode_thumb_webp_with_source_dims(img, long_side, quality, (img.width(), img.height()))
}

/// `encode_thumb_webp` variant that uses canonical source dimensions for aspect.
///
/// PDF page boxes and DCT-scaled JPEG buffers can differ slightly from the decoded
/// raster's already-rounded aspect. The output still never exceeds `long_side` or
/// upscales the supplied raster.
pub fn encode_thumb_webp_with_source_dims(
    img: &image::DynamicImage,
    long_side: u32,
    quality: f32,
    source_dims: (u32, u32),
) -> Option<(Vec<u8>, u32, u32)> {
    encode_thumb_webp_with_aspect_dims(img, long_side, quality, source_dims)
}

/// `encode_thumb_webp` variant that uses dimensions supplied only for aspect.
/// The values may be pixel source dimensions or PDF page-layout dimensions.
pub fn encode_thumb_webp_with_aspect_dims(
    img: &image::DynamicImage,
    long_side: u32,
    quality: f32,
    aspect_dims: (u32, u32),
) -> Option<(Vec<u8>, u32, u32)> {
    let thumb = crate::fast_resize::resize_dynamic_fit_with_source_aspect(
        img,
        long_side,
        long_side,
        aspect_dims,
        crate::fast_resize::Quality::Lanczos3,
    );
    let rgb = thumb.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    let encoder = webp::Encoder::from_rgb(rgb.as_raw(), w, h);
    let webp_data = encoder.encode(quality.clamp(1.0, 100.0));
    Some((webp_data.to_vec(), w, h))
}

/// Composite rows alone retain transparent slots and gutters. Keep the released
/// RGB encoder above untouched for all single-image rows.
pub fn encode_thumb_webp_rgba_with_aspect_dims(
    img: &image::DynamicImage,
    long_side: u32,
    quality: f32,
    aspect_dims: (u32, u32),
) -> Option<(Vec<u8>, u32, u32)> {
    let thumb = crate::fast_resize::resize_dynamic_fit_with_source_aspect(
        img,
        long_side,
        long_side,
        aspect_dims,
        crate::fast_resize::Quality::Lanczos3,
    )
    .to_rgba8();
    let (w, h) = thumb.dimensions();
    let encoded = webp::Encoder::from_rgba(thumb.as_raw(), w, h).encode(quality.clamp(1.0, 100.0));
    Some((encoded.to_vec(), w, h))
}

/// キャッシュされたサムネイル (WebP あるいは旧 JPEG) を egui::ColorImage にデコードする。
/// `image::load_from_memory` が自動でフォーマット判定するため両対応。
pub fn decode_thumb_to_color_image(data: &[u8]) -> Option<egui::ColorImage> {
    let (w, h, rgba) = decode_thumb_to_rgba(data)?;
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        &rgba,
    ))
}

/// `image::load_from_memory` でデコードして RGBA8 + (w, h) を返す。
/// `decode_thumb_to_color_image` と動画タイル サムネ cache の WebP 復元で共用。
pub fn decode_thumb_to_rgba(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(data).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    Some((w, h, rgba.into_raw()))
}

/// キャッシュディレクトリのデフォルト位置（DATA_DIR\cache）
pub fn default_cache_dir() -> PathBuf {
    crate::data_dir::get().join("cache")
}

// -----------------------------------------------------------------------
// キャッシュ管理ユーティリティ
// -----------------------------------------------------------------------

/// cache_dir 配下の .db ファイル数と合計バイト数を返す。
pub fn cache_stats(cache_dir: &Path) -> (usize, u64) {
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    collect_db_files(cache_dir, &mut |meta| {
        count += 1;
        total_bytes += meta.len();
    });
    (count, total_bytes)
}

/// cache_dir 配下で最終更新時刻が `days` 日以上前の .db ファイルを削除する。
/// Actual outcomes, including files retained by external locks or I/O errors.
pub(crate) struct CatalogDeleteReport {
    pub deleted: usize,
    pub failures: Vec<(PathBuf, String)>,
}
impl CatalogDeleteReport {
    pub(crate) fn error_message(&self) -> Option<String> {
        (!self.failures.is_empty()).then(|| {
            format!(
                "{} 件を削除しましたが、{} 件を削除できませんでした: {}",
                self.deleted,
                self.failures.len(),
                self.failures[0].1
            )
        })
    }
}

/// Existing public helpers also cross the same boundary (worker callers only).
pub fn delete_old_cache(cache_dir: &Path, days: u64) -> usize {
    let access = CatalogAccess::for_cache_dir(cache_dir);
    let Ok(deletion) = access.begin_delete(CatalogDeleteOperation::OlderThan(days)) else {
        return 0;
    };
    deletion.retire_connections();
    delete_old_cache_under_delete(cache_dir, days).deleted
}

pub fn delete_all_cache(cache_dir: &Path) -> usize {
    let access = CatalogAccess::for_cache_dir(cache_dir);
    let Ok(deletion) = access.begin_delete(CatalogDeleteOperation::All) else {
        return 0;
    };
    deletion.retire_connections();
    delete_all_cache_under_delete(cache_dir).deleted
}

pub(crate) fn delete_old_cache_under_delete(cache_dir: &Path, days: u64) -> CatalogDeleteReport {
    let now = std::time::SystemTime::now();
    let threshold = std::time::Duration::from_secs(days.saturating_mul(24 * 3600));
    delete_catalog_files(cache_dir, false, |meta| {
        let age = meta
            .modified()
            .ok()
            .and_then(|mtime| now.duration_since(mtime).ok())
            .unwrap_or(std::time::Duration::ZERO);
        age >= threshold
    })
}

pub(crate) fn delete_all_cache_under_delete(cache_dir: &Path) -> CatalogDeleteReport {
    delete_catalog_files(cache_dir, true, |_| true)
}

/// Only call after CatalogDeletion has drained and closed all catalog connections.
/// Never erase sidecars if deleting the DB failed: it may still have a live reader.
fn delete_catalog_unit(path: &Path) -> std::io::Result<()> {
    remove_cache_file_if_present(path)?;
    delete_catalog_sidecars(path)?;
    Ok(())
}

fn remove_cache_file_if_present(path: &Path) -> std::io::Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn delete_catalog_sidecars(path: &Path) -> std::io::Result<()> {
    for suffix in ["-wal", "-shm"] {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        remove_cache_file_if_present(Path::new(&name))?;
    }
    Ok(())
}

fn delete_catalog_files(
    cache_dir: &Path,
    clear_legacy_orphans: bool,
    select: impl Fn(&std::fs::Metadata) -> bool,
) -> CatalogDeleteReport {
    let mut report = CatalogDeleteReport {
        deleted: 0,
        failures: Vec::new(),
    };
    let top = match std::fs::read_dir(cache_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return report,
        Err(error) => {
            report
                .failures
                .push((cache_dir.to_owned(), error.to_string()));
            return report;
        }
    };
    for entry in top {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                report
                    .failures
                    .push((cache_dir.to_owned(), error.to_string()));
                continue;
            }
        };
        let sub = entry.path();
        match entry.file_type() {
            // Do not follow symlinks/junctions outside the cache during cleanup.
            Ok(kind) if kind.is_dir() && !kind.is_symlink() => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    match entry.metadata() {
                        Ok(metadata) if metadata.file_attributes() & 0x400 == 0 => {}
                        Ok(_) => continue,
                        Err(error) => {
                            report.failures.push((sub, error.to_string()));
                            continue;
                        }
                    }
                }
            }
            Ok(_) => continue,
            Err(error) => {
                report.failures.push((sub, error.to_string()));
                continue;
            }
        }
        let entries = match std::fs::read_dir(&sub) {
            Ok(entries) => entries,
            Err(error) => {
                report.failures.push((sub, error.to_string()));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    report.failures.push((sub.clone(), error.to_string()));
                    continue;
                }
            };
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("db") {
                if clear_legacy_orphans {
                    // A surviving DB (including one whose deletion failed) owns
                    // its sidecars. Admission stays closed throughout this scan.
                    let name = entry.file_name();
                    if let Some(db_name) = name.to_str().and_then(|name| {
                        name.strip_suffix(".db-wal")
                            .or_else(|| name.strip_suffix(".db-shm"))
                    }) {
                        let db_path = path.with_file_name(format!("{db_name}.db"));
                        let result = db_path.try_exists().and_then(|exists| {
                            if !exists {
                                remove_cache_file_if_present(&path)?;
                            }
                            Ok(())
                        });
                        if let Err(error) = result {
                            report.failures.push((path, error.to_string()));
                        }
                    }
                }
                continue;
            }
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) => {
                    report.failures.push((path, error.to_string()));
                    continue;
                }
            };
            if !select(&metadata) {
                continue;
            }
            let result = remove_cache_file_if_present(&path).and_then(|removed| {
                report.deleted += usize::from(removed);
                delete_catalog_sidecars(&path)
            });
            if let Err(error) = result {
                report.failures.push((path, error.to_string()));
            }
        }
    }
    for (path, error) in &report.failures {
        crate::log!("catalog delete failed: {}: {error}", path.display());
    }
    report
}

/// Delete general rows and only this parent's audio scope in a drive-shared DB.
/// This exclusive maintenance connection is closed before the deletion token drops.
pub(crate) fn delete_folder_cache_under_delete(
    cache_dir: &Path,
    parent: &Path,
) -> rusqlite::Result<bool> {
    // One caller-owned deletion/drain covers both members. Do not turn a
    // read-only Collection open/remove into cache-dir-wide retirement.
    let legacy = delete_legacy_folder_cache_under_delete(cache_dir, parent);
    let collection: rusqlite::Result<bool> = (|| {
        let Some(identity) = collection_source_parent_identity(parent) else {
            return Ok(false);
        };
        let path = db_path_for(cache_dir, &identity);
        let existed = catalog_file_exists(&path)?;
        delete_catalog_unit(&path)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        Ok(existed)
    })();
    Ok(legacy? | collection?)
}

fn delete_legacy_folder_cache_under_delete(
    cache_dir: &Path,
    parent: &Path,
) -> rusqlite::Result<bool> {
    let path = db_path_for(cache_dir, parent);
    if !catalog_file_exists(&path)? {
        delete_catalog_sidecars(&path)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        return Ok(false);
    }
    let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let scope = AudioArtCatalogScope::new(parent);
    let tx = connection.unchecked_transaction()?;
    tx.execute("DELETE FROM thumbnails WHERE substr(filename,1,9) <> 'audioart:' OR substr(filename,1,?1)=?2", params![scope.prefix.len(),scope.prefix])?;
    let has_absence: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='audio_art_absence')", [], |row| row.get(0))?;
    if has_absence {
        tx.execute(
            "DELETE FROM audio_art_absence WHERE substr(filename,1,?1)=?2",
            params![scope.prefix.len(), scope.prefix],
        )?;
    }
    for table in ["pdf_meta", "container_page_meta", "video_meta", "page_dims"] {
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [table],
            |row| row.get(0),
        )?;
        if present {
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    let has_media_tags: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='media_tags')",
        [],
        |row| row.get(0),
    )?;
    if has_media_tags {
        // DB names intentionally omit drive letters. Remove only direct children
        // of this full-drive parent, preserving sibling drives and subfolders.
        let prefix = format!(
            "{}/",
            crate::path_key::normalize_keep_drive(parent).trim_end_matches('/')
        );
        tx.execute(
            "DELETE FROM media_tags WHERE substr(source_key,1,?1)=?2 AND instr(substr(source_key,?1+1),'/')=0",
            params![prefix.chars().count(), prefix],
        )?;
    }
    tx.commit()?;
    let remaining: i64 =
        connection.query_row("SELECT count(*) FROM thumbnails", [], |row| row.get(0))?;
    let remaining_absence: i64 = if has_absence {
        connection.query_row("SELECT count(*) FROM audio_art_absence", [], |row| {
            row.get(0)
        })?
    } else {
        0
    };
    let remaining_media_tags: i64 = if has_media_tags {
        connection.query_row("SELECT count(*) FROM media_tags", [], |row| row.get(0))?
    } else {
        0
    };
    drop(connection);
    if remaining == 0 && remaining_absence == 0 && remaining_media_tags == 0 {
        delete_catalog_unit(&path)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    }
    Ok(true)
}

/// cache_dir 配下の .db ファイルのパスとメタデータを列挙してコールバックを呼ぶ。
fn collect_db_paths(cache_dir: &Path, cb: &mut impl FnMut(&Path, std::fs::Metadata)) {
    let Ok(top) = std::fs::read_dir(cache_dir) else {
        return;
    };
    for entry in top.flatten() {
        // per-entry GetFileAttributes syscall を避けるため file_type を 1 回取る
        // (docs/ui-responsiveness.md §4)。キャッシュ全走査は数千フォルダ規模になるので効く。
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let sub = entry.path();
        let Ok(sub_entries) = std::fs::read_dir(&sub) else {
            continue;
        };
        for file in sub_entries.flatten() {
            let p = file.path();
            if p.extension().and_then(|e| e.to_str()) == Some("db") {
                if let Ok(meta) = file.metadata() {
                    cb(&p, meta);
                }
            }
        }
    }
}

/// collect_db_paths の統計専用バリアント（パス不要）。
fn collect_db_files(cache_dir: &Path, cb: &mut impl FnMut(std::fs::Metadata)) {
    collect_db_paths(cache_dir, &mut |_, meta| cb(meta));
}

// -----------------------------------------------------------------------
// テスト
// -----------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    /// テスト用: in-memory SQLite で CatalogDb を作成する。
    fn open_in_memory() -> CatalogDb {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")
            .unwrap();
        init_schema(&conn).unwrap();
        CatalogDb::from_connection(
            conn,
            std::sync::Arc::new(CatalogAccess::new()),
            CatalogAdmission::Admitted(0),
            THUMBNAIL_SCHEMA_GENERATION.load(Ordering::Acquire),
            ThumbnailColumns::CURRENT,
            Some('c'),
        )
    }

    #[test]
    fn listing_page_count_bulk_read_preserves_identity_on_read_only_connection() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("books");
        let writer = CatalogDb::open(temp.path(), &folder).unwrap();
        writer
            .set_container_page_meta("images", ContainerPageKind::Folder, 12, 0, 77, Some(3))
            .unwrap();
        writer
            .set_container_page_meta("book.zip", ContainerPageKind::Zip, 13, 42, 78, Some(9))
            .unwrap();
        writer
            .set_container_page_meta("ordinary", ContainerPageKind::Folder, 14, 0, 77, None)
            .unwrap();
        writer.set_pdf_meta("book.pdf", 15, 43, 10, false).unwrap();
        writer.set_pdf_meta("locked.pdf", 16, 44, 11, true).unwrap();
        writer.set_pdf_meta("book.epub", 17, 45, 12, false).unwrap();
        let reader = CatalogDb::open_existing_read_only(temp.path(), &folder)
            .unwrap()
            .unwrap();
        let schema_before: i64 = reader
            .phase()
            .unwrap()
            .query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap();
        let (mut containers, mut pdfs) = reader.load_listing_page_count_facts().unwrap();
        containers.sort_by(|a, b| a.filename.cmp(&b.filename));
        pdfs.sort_by(|a, b| a.filename.cmp(&b.filename));
        assert_eq!(containers.len(), 3);
        assert_eq!(
            containers[0],
            ContainerPageCountFact {
                filename: "book.zip".into(),
                kind: ContainerPageKind::Zip as i64,
                mtime: 13,
                file_size: 42,
                fingerprint: 78,
                page_count: Some(9),
            }
        );
        assert_eq!(containers[1].file_size, 0);
        assert_eq!(containers[2].page_count, None);
        assert_eq!(pdfs.len(), 3);
        assert_eq!(
            pdfs[2],
            PdfPageCountFact {
                filename: "locked.pdf".into(),
                mtime: 16,
                file_size: 44,
                page_count: 11,
                password_required: true,
            }
        );
        assert!(
            reader
                .phase()
                .unwrap()
                .execute("DELETE FROM pdf_meta", [])
                .is_err()
        );
        let schema_after: i64 = reader
            .phase()
            .unwrap()
            .query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(schema_before, schema_after);
    }

    #[test]
    fn listing_page_count_bulk_read_does_not_migrate_missing_tables() {
        let temp = tempfile::tempdir().unwrap();
        for table in ["container_page_meta", "pdf_meta"] {
            let folder = temp.path().join(table);
            let writer = CatalogDb::open(temp.path(), &folder).unwrap();
            writer
                .phase()
                .unwrap()
                .execute_batch(&format!("DROP TABLE {table}"))
                .unwrap();
            let reader = CatalogDb::open_existing_read_only(temp.path(), &folder)
                .unwrap()
                .unwrap();
            assert!(reader.load_listing_page_count_facts().is_err());
            let count: i64 = writer
                .phase()
                .unwrap()
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 0);
        }
    }

    #[test]
    fn video_duration_bulk_read_keeps_source_identity_and_uses_read_only_connection() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("media");
        let writer = CatalogDb::open(temp.path(), &folder).unwrap();
        writer.phase().unwrap().execute_batch(
            "INSERT INTO video_meta (filename, mtime, file_size, readable, duration_secs) VALUES
             ('movie.mp4', 12, 34, 1, 6.25),
             ('empty.mp3', 0, 0, 1, NULL),
             ('broken.mp4', 56, 78, 0, NULL);",
        ).unwrap();
        let reader = CatalogDb::open_existing_read_only(temp.path(), &folder)
            .unwrap()
            .unwrap();
        let schema_before: i64 = reader
            .phase()
            .unwrap()
            .query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap();
        let mut rows = reader.load_video_duration_facts().unwrap();
        rows.sort_by(|a, b| a.filename.cmp(&b.filename));
        assert_eq!(
            rows,
            vec![
                VideoDurationFact {
                    filename: "broken.mp4".into(),
                    mtime: 56,
                    file_size: 78,
                    readable: false,
                    duration_secs: None
                },
                VideoDurationFact {
                    filename: "empty.mp3".into(),
                    mtime: 0,
                    file_size: 0,
                    readable: true,
                    duration_secs: None
                },
                VideoDurationFact {
                    filename: "movie.mp4".into(),
                    mtime: 12,
                    file_size: 34,
                    readable: true,
                    duration_secs: Some(6.25)
                },
            ]
        );
        assert!(
            reader
                .phase()
                .unwrap()
                .execute("DELETE FROM video_meta", [])
                .is_err()
        );
        let schema_after: i64 = reader
            .phase()
            .unwrap()
            .query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(schema_before, schema_after);
    }

    #[test]
    fn video_duration_read_does_not_initialize_missing_catalog_or_migrate_old_schema() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing");
        assert!(
            CatalogDb::open_existing_read_only(temp.path(), &missing)
                .unwrap()
                .is_none()
        );
        assert!(!db_path_for(temp.path(), &missing).exists());

        let folder = temp.path().join("old");
        let writer = CatalogDb::open(temp.path(), &folder).unwrap();
        writer
            .phase()
            .unwrap()
            .execute("DROP TABLE video_meta", [])
            .unwrap();
        let reader = CatalogDb::open_existing_read_only(temp.path(), &folder)
            .unwrap()
            .unwrap();
        assert!(reader.load_video_duration_facts().is_err());
        let count: i64 = writer
            .phase()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='video_meta'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            count, 0,
            "read-only duration loading must not migrate the catalog"
        );
    }

    #[test]
    fn auto_material_literal_zip_page_null_row_is_a_hit_with_auto_off() {
        let db = open_in_memory();
        let pixels = encode_thumb_webp(&image::DynamicImage::new_rgb8(2, 3), 3, 80.0)
            .unwrap()
            .0;
        for key in [
            "cover|autocrop:v2:rtl#pin:001.jpg",
            "cover|autocrop:v2:ltr",
            "cover|autocrop:v3:rtl#pin:001.jpg",
            "cover|autocrop:v3:ltr",
            "cover|autocrop:v3f:rtl",
        ] {
            let request = crate::thumb_loader::LoadRequest {
                path: PathBuf::from("book.zip"),
                zip_entry: Some(key.into()),
                ..Default::default()
            };
            assert_eq!(
                crate::thumb_loader::cache_key_for_request(&request).unwrap(),
                key
            );
            assert!(crate::thumb_loader::representative_auto_crop_key_parts(key).is_none());
            db.save(
                key,
                1,
                2,
                2,
                3,
                None,
                &pixels,
                &CoverIdentity::Unknown,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            db.phase()
                .unwrap()
                .execute(
                    "UPDATE thumbnails SET auto_crops=NULL WHERE filename=?1",
                    [key],
                )
                .unwrap();
            assert_eq!(
                db.load_one(key).unwrap().unwrap().auto_material,
                AutoMaterial::NotAutomatic
            );
            assert_eq!(db.load_all().unwrap()[key].jpeg_data, pixels);
            assert_eq!(
                db.load_latest_with_prefix(key)
                    .unwrap()
                    .unwrap()
                    .1
                    .auto_material,
                AutoMaterial::NotAutomatic
            );
        }
    }

    #[test]
    fn auto_material_complete_catalog_reads_do_not_redetect_columns() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("drive-list");
        let writer = CatalogDb::open(temp.path(), &folder).unwrap();
        writer
            .save(
                "thumb",
                1,
                2,
                2,
                3,
                None,
                b"pixels",
                &CoverIdentity::Unknown,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let reader = CatalogDb::open_existing_read_only(temp.path(), &folder)
            .unwrap()
            .unwrap();
        for db in [&writer, &reader] {
            assert_ne!(db.thumbnail_columns.lock().unwrap().0, 0);
            let conn = db.phase().unwrap();
            conn.authorizer(Some(|context: AuthContext<'_>| match context.action {
                AuthAction::Pragma { .. }
                | AuthAction::Read {
                    table_name: "pragma_table_info",
                    ..
                } => Authorization::Deny,
                _ => Authorization::Allow,
            }));
            assert!(
                ThumbnailColumns::detect(&conn).is_err(),
                "the test must forbid schema detection"
            );
        }
        for migrated_elsewhere in [false, true] {
            if migrated_elsewhere {
                // Simulate an unrelated worker migration while UI keeps its
                // complete writer / warm reader. It must not add schema SQL.
                let _other = CatalogDb::open(temp.path(), &temp.path().join("other")).unwrap();
            }
            for db in [&writer, &reader] {
                assert!(db.load_one("thumb").unwrap().is_some());
                assert!(db.load_all().unwrap().contains_key("thumb"));
                assert!(db.load_latest_with_prefix("thumb").unwrap().is_some());
            }
        }
    }

    #[test]
    fn auto_material_roundtrip_reopen_and_folder_copy_preserves_each_kind() {
        use crate::cover_auto_material::AutoCropResults;
        use crate::folder_thumb_pins::CoverCrop;
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("books");
        let crop = CoverCrop::new([500_000, 0, 1_000_000, 1_000_000]).unwrap();
        let materials = [
            AutoMaterial::Automatic(AutoCropResults::new([crop, None, crop, None])),
            AutoMaterial::NotAutomatic,
            AutoMaterial::LegacyV1,
        ];
        let bytes = encode_thumb_webp(&image::DynamicImage::new_rgb8(8, 5), 8, 80.0)
            .unwrap()
            .0;
        let db = CatalogDb::open(temp.path(), &folder).unwrap();
        for (index, material) in materials.iter().copied().enumerate() {
            db.save_thumb_bytes_with_layout_dims(
                &format!("zipthumb:child{index}|autocrop:v3:rtl"),
                1,
                2,
                Some((2000, 1200)),
                Some((600_000, 400_000)),
                &bytes,
                &CoverIdentity::Unknown,
                material,
            )
            .unwrap();
        }
        drop(db);
        let reader = CatalogDb::open_existing_read_only(temp.path(), &folder)
            .unwrap()
            .unwrap();
        let parent = CatalogDb::open(temp.path(), &temp.path().join("parent")).unwrap();
        let all = reader.load_all().unwrap();
        for (index, material) in materials.iter().copied().enumerate() {
            let key = format!("zipthumb:child{index}|autocrop:v3:rtl");
            assert_eq!(all[&key].auto_material, material);
            let entry = reader.load_one(&key).unwrap().unwrap();
            assert_eq!(entry.auto_material, material);
            assert_eq!(
                reader
                    .load_latest_with_prefix(&key)
                    .unwrap()
                    .unwrap()
                    .1
                    .auto_material,
                material
            );
            let parent_key = format!("folderthumb:auto-v3:{index}|autocrop:v3:rtl");
            assert!(
                parent
                    .save_auto_folder_bytes(
                        &parent_key,
                        1,
                        2,
                        entry.source_dims,
                        entry.layout_dims,
                        &entry.jpeg_data,
                        None,
                        &entry.cover,
                        entry.auto_material,
                    )
                    .unwrap()
            );
            let copied = parent.load_one(&parent_key).unwrap().unwrap();
            assert_eq!(copied.auto_material, material);
            assert_eq!(copied.jpeg_data, bytes);
            assert_eq!(copied.source_dims, entry.source_dims);
            assert_eq!(copied.layout_dims, entry.layout_dims);
        }
    }

    #[test]
    fn auto_material_v3_null_and_malformed_are_misses_in_all_readers() {
        let db = open_in_memory();
        for (key, value) in [
            ("zipthumb:null|autocrop:v3:rtl", None),
            ("folderthumb:null|autocrop:v3f:rtl", None),
            (
                "folderthumb:bad|autocrop:v3f:ltr",
                Some("automatic-v1:-;-;-"),
            ),
            ("zipthumb:bad|autocrop:v3:ltr", Some("automatic-v1:-;-;-")),
            ("zipthumb:pinned|autocrop:v3:rtl#pin:page", None),
            ("zipthumb:null|autocrop:v4:rtl", None),
            ("folderthumb:null|autocrop:v4f:rtl", None),
            ("zipthumb:bad|autocrop:v4:ltr", Some("automatic-v1:-;-;-")),
            ("folderthumb:bad|autocrop:v4f:ltr", Some("broken")),
            ("archivethumb:rar:null.rar|autocrop:v4r:rtl", None),
            ("archivethumb:rar:bad.cbr|autocrop:v4r:ltr", Some("broken")),
            ("zipdir:null/|autocrop:v4r:rtl#pin:cover", None),
            ("zipdir:bad/|autocrop:v4r:ltr", Some("automatic-v1:-;-;-")),
            (
                "pdfthumb:pinned|autocrop:v4:rtl#pin:pdf|page|1|generation:17:4096",
                None,
            ),
            ("zipthumb:legacy-bad|autocrop:v2:ltr", Some("broken")),
            ("ordinary-malformed", Some("broken")),
        ] {
            db.save(
                key,
                1,
                2,
                2,
                3,
                None,
                b"pixels",
                &CoverIdentity::Unknown,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            db.phase()
                .unwrap()
                .execute(
                    "UPDATE thumbnails SET auto_crops=?1 WHERE filename=?2",
                    params![value, key],
                )
                .unwrap();
            assert!(db.load_one(key).unwrap().is_none());
            assert!(!db.load_all().unwrap().contains_key(key));
            assert!(db.load_latest_with_prefix(key).unwrap().is_none());
            assert!(
                !db.thumbnail_headers()
                    .unwrap()
                    .iter()
                    .any(|header| header.filename == key)
            );
        }
    }

    #[test]
    fn cover_rotation_header_inventory_uses_legacy_columns_without_fetching_blobs() {
        let db = open_in_memory();
        db.phase()
            .unwrap()
            .execute_batch(
                "DROP TABLE thumbnails;
            CREATE TABLE thumbnails(filename TEXT PRIMARY KEY, thumb_data TEXT);
            INSERT INTO thumbnails VALUES('ordinary.jpg', 'not a raster blob');",
            )
            .unwrap();
        let legacy = ThumbnailColumns::detect(&db.phase().unwrap()).unwrap();
        *db.thumbnail_columns.lock().unwrap() =
            (THUMBNAIL_SCHEMA_GENERATION.load(Ordering::Acquire), legacy);
        let headers = db.thumbnail_headers().unwrap();
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].filename, "ordinary.jpg");
        assert_eq!(headers[0].cover, CoverIdentity::Legacy);
        assert_eq!(headers[0].auto_material, AutoMaterial::NotAutomatic);
        db.delete_exact_keys(&["ordinary.jpg-more".into()]).unwrap();
        assert_eq!(db.thumbnail_headers().unwrap().len(), 1);
        db.delete_exact_keys(&["ordinary.jpg".into()]).unwrap();
        assert!(db.thumbnail_headers().unwrap().is_empty());
    }

    #[test]
    fn cover_rotation_existing_update_never_creates_or_reacquires_admission() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("absent-cache");
        let folder = temp.path().join("book-parent");
        let work = CatalogWork::capture(&cache);
        assert!(work.open_existing_for_update(&folder).unwrap().is_none());
        assert!(!cache.exists());
        let db = work.open(&folder).unwrap();
        db.save(
            "keep",
            1,
            2,
            3,
            4,
            None,
            b"not decoded",
            &CoverIdentity::Unknown,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        let update = work.open_existing_for_update(&folder).unwrap().unwrap();
        assert_eq!(update.thumbnail_headers().unwrap().len(), 1);
        assert_eq!(delete_all_cache(&cache), 1);
        assert!(work.open_existing_for_update(&folder).is_err());
        assert!(!db_path_for(&cache, &folder).exists());
    }

    #[test]
    fn auto_material_legacy_v1_v2_null_rows_are_hits_in_all_readers() {
        let db = open_in_memory();
        for key in [
            "zipthumb:old|autocrop:v1:rtl",
            "zipthumb:old|autocrop:v2:rtl",
            "folderthumb:old|autocrop:v2f:ltr",
            "zipthumb:pinned|autocrop:v2:rtl#pin:page",
        ] {
            db.save(
                key,
                1,
                2,
                2,
                3,
                None,
                b"legacy",
                &CoverIdentity::Unknown,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            db.phase()
                .unwrap()
                .execute(
                    "UPDATE thumbnails SET auto_crops=NULL WHERE filename=?1",
                    [key],
                )
                .unwrap();
            assert_eq!(
                db.load_one(key).unwrap().unwrap().auto_material,
                AutoMaterial::NotAutomatic
            );
            assert_eq!(
                db.load_all().unwrap()[key].auto_material,
                AutoMaterial::NotAutomatic
            );
            assert_eq!(
                db.load_latest_with_prefix(key)
                    .unwrap()
                    .unwrap()
                    .1
                    .auto_material,
                AutoMaterial::NotAutomatic
            );
        }
    }

    #[test]
    fn auto_material_existing_readonly_handle_refreshes_after_other_handle_migration() {
        use crate::cover_auto_material::AutoCropResults;
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("books");
        let path = db_path_for(temp.path(), &folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO meta VALUES ('version','2');
            CREATE TABLE thumbnails (filename TEXT PRIMARY KEY, mtime INTEGER, file_size INTEGER,
                width INTEGER, height INTEGER, thumb_data BLOB, source_width INTEGER, source_height INTEGER);
            INSERT INTO thumbnails VALUES ('old',1,2,3,4,X'0102',30,40);").unwrap();
        drop(old);
        let reader = CatalogDb::open_existing_read_only(temp.path(), &folder)
            .unwrap()
            .unwrap();
        assert_eq!(
            reader.load_one("old").unwrap().unwrap().auto_material,
            AutoMaterial::NotAutomatic
        );
        assert!(
            !reader
                .thumbnail_columns(&reader.phase().unwrap())
                .unwrap()
                .auto_material
        );
        let writer = CatalogDb::open(temp.path(), &folder).unwrap();
        let material = AutoMaterial::Automatic(AutoCropResults::new([None; 4]));
        let key = "zipthumb:book|autocrop:v3:rtl";
        writer
            .save(
                key,
                1,
                2,
                3,
                4,
                None,
                b"pixels",
                &CoverIdentity::Unknown,
                material,
            )
            .unwrap();
        assert_eq!(
            reader.load_one(key).unwrap().unwrap().auto_material,
            material
        );
        assert_eq!(reader.load_all().unwrap()[key].auto_material, material);
        assert_eq!(
            reader
                .load_latest_with_prefix(key)
                .unwrap()
                .unwrap()
                .1
                .auto_material,
            material
        );
    }

    #[test]
    fn video_seed_match_checks_each_owned_field_without_decoding_other_metadata() {
        let db = open_in_memory();
        let cover = CoverIdentity::Page("c:/books/clip.mp4".into());
        let pixels = b"stored video pixels";
        db.save(
            "seed",
            17,
            4096,
            8,
            12,
            None,
            pixels,
            &cover,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        assert!(
            db.matches_video_seed("seed", 17, 4096, pixels, &cover)
                .unwrap()
        );
        assert!(
            !db.matches_video_seed("missing", 17, 4096, pixels, &cover)
                .unwrap()
        );
        assert!(
            !db.matches_video_seed("seed", 18, 4096, pixels, &cover)
                .unwrap()
        );
        assert!(
            !db.matches_video_seed("seed", 17, 8192, pixels, &cover)
                .unwrap()
        );
        assert!(
            !db.matches_video_seed("seed", 17, 4096, b"changed pixels", &cover)
                .unwrap()
        );
        assert!(
            !db.matches_video_seed("seed", 17, 4096, pixels, &CoverIdentity::Legacy)
                .unwrap()
        );
        assert!(
            !db.matches_video_seed(
                "seed",
                17,
                4096,
                pixels,
                &CoverIdentity::Page("c:/books/other.mp4".into())
            )
            .unwrap()
        );

        // The video seed contract does not consume dimensions, auto-crop material
        // or selection proof. A full worker load remains responsible for those.
        db.phase().unwrap().execute(
            "UPDATE thumbnails SET source_width='invalid integer', auto_crops='invalid material', selection_proof='invalid proof' WHERE filename='seed'", [],
        ).unwrap();
        assert!(db.load_one("seed").is_err());
        assert!(
            db.matches_video_seed("seed", 17, 4096, pixels, &cover)
                .unwrap()
        );
    }

    #[test]
    fn video_seed_match_decodes_raw_cover_values_like_full_entry_load() {
        let mut db = open_in_memory();
        let pixels = b"video pixels";
        db.save(
            "seed",
            1,
            2,
            8,
            12,
            None,
            pixels,
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        for raw in [
            None,
            Some("u"),
            Some("n"),
            Some("p:d:/external/clip.mp4"),
            Some("q:/books/clip.mp4"),
            Some("future:value"),
        ] {
            db.phase()
                .unwrap()
                .execute(
                    "UPDATE thumbnails SET cover_key=?1 WHERE filename='seed'",
                    params![raw],
                )
                .unwrap();
            let expected = db.load_one("seed").unwrap().unwrap().cover;
            assert!(
                db.matches_video_seed("seed", 1, 2, pixels, &expected)
                    .unwrap(),
                "{raw:?}"
            );
            let different = if expected == CoverIdentity::Legacy {
                CoverIdentity::Unknown
            } else {
                CoverIdentity::Legacy
            };
            assert!(
                !db.matches_video_seed("seed", 1, 2, pixels, &different)
                    .unwrap(),
                "{raw:?}"
            );
        }
        db.phase()
            .unwrap()
            .execute(
                "UPDATE thumbnails SET cover_key='q:/books/clip.mp4' WHERE filename='seed'",
                [],
            )
            .unwrap();
        db.cover_drive = Some('e');
        let expected = db.load_one("seed").unwrap().unwrap().cover;
        assert_eq!(expected, CoverIdentity::Page("e:/books/clip.mp4".into()));
        assert!(
            db.matches_video_seed("seed", 1, 2, pixels, &expected)
                .unwrap()
        );
        db.cover_drive = None;
        let expected = db.load_one("seed").unwrap().unwrap().cover;
        assert_eq!(expected, CoverIdentity::Unknown);
        assert!(
            db.matches_video_seed("seed", 1, 2, pixels, &expected)
                .unwrap()
        );
    }

    #[test]
    fn video_seed_match_accepts_legacy_cover_schema_and_rejects_null_pixels() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE thumbnails (filename TEXT PRIMARY KEY, mtime INTEGER, file_size INTEGER, thumb_data BLOB, source_width INTEGER, source_height INTEGER);
            INSERT INTO thumbnails VALUES ('legacy',1,2,X'0102',8,12);
            INSERT INTO thumbnails VALUES ('dims-only',1,2,NULL,8,12);").unwrap();
        let db = CatalogDb::from_connection(
            conn,
            std::sync::Arc::new(CatalogAccess::new()),
            CatalogAdmission::Admitted(0),
            THUMBNAIL_SCHEMA_GENERATION.load(Ordering::Acquire),
            ThumbnailColumns::default(),
            Some('c'),
        );
        let expected = db.load_one("legacy").unwrap().unwrap().cover;
        assert_eq!(expected, CoverIdentity::Legacy);
        assert!(
            db.matches_video_seed("legacy", 1, 2, &[1, 2], &expected)
                .unwrap()
        );
        assert!(
            !db.matches_video_seed("legacy", 1, 2, &[1, 2], &CoverIdentity::Unknown)
                .unwrap()
        );
        assert!(
            !db.matches_video_seed("dims-only", 1, 2, &[], &CoverIdentity::Legacy)
                .unwrap()
        );
        assert!(!db.contains_filename("dims-only").unwrap());
        assert!(
            !db.matches_video_seed("missing", 1, 2, &[], &CoverIdentity::Legacy)
                .unwrap()
        );
    }

    #[test]
    fn filename_inventory_uses_literal_unicode_prefix_without_reading_payloads() {
        let db = open_in_memory();
        let prefix = "folderthumb:日本%_本#pin:";
        let first = format!("{prefix}first");
        let second = format!("{prefix}second");
        let wildcard_neighbor = "folderthumb:日本XX本#pin:other";
        let case_neighbor = "folderthumb:日本%_本#PIN:other";
        // Invalid payload columns must not affect these filename-only reads.
        for key in [
            first.as_str(),
            second.as_str(),
            wildcard_neighbor,
            case_neighbor,
        ] {
            db.conn.lock().unwrap().execute(
                "INSERT INTO thumbnails (filename, mtime, file_size, width, height, thumb_data) VALUES (?1, 1, 2, 3, 4, 'invalid pixels')",
                params![key],
            ).unwrap();
        }
        assert!(db.contains_filename(&first).unwrap());
        assert!(!db.contains_filename(prefix).unwrap());
        let mut keys = db.list_filenames_with_prefix(prefix).unwrap();
        keys.sort();
        assert_eq!(keys, vec![first, second]);
        assert!(db.list_filenames_with_prefix("absent").unwrap().is_empty());
        assert_eq!(db.list_filenames_with_prefix("").unwrap().len(), 4);
        db.save_page_dims("dims-only", 1, 2, Some((3, 4)), None)
            .unwrap();
        assert!(!db.contains_filename("dims-only").unwrap());
        assert!(db.list_filenames_with_prefix("dims-").unwrap().is_empty());
    }

    #[test]
    fn pin_materialization_batch_rolls_back_delete_when_seed_fails() {
        let db = open_in_memory();
        db.save(
            "old",
            1,
            1,
            1,
            1,
            None,
            b"old",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.conn.lock().unwrap().execute_batch("CREATE TRIGGER reject_seed BEFORE INSERT ON thumbnails WHEN NEW.filename = 'seed' BEGIN SELECT RAISE(ABORT, 'rejected seed'); END;").unwrap();
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([0, 0, 0, 255]),
        ))
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::WebP,
        )
        .unwrap();
        let seed = CacheEntry {
            mtime: 2,
            file_size: 2,
            jpeg_data: bytes,
            cover: CoverIdentity::Legacy,
            auto_material: AutoMaterial::NotAutomatic,
            source_dims: None,
            layout_dims: None,
            folder_provenance: Some(FolderThumbProvenance::Seeded),
            selection_proof: None,
        };
        assert!(
            db.commit_pin_materializations(
                &["old".into()],
                &[("seed".into(), seed)],
                &std::sync::atomic::AtomicBool::new(false)
            )
            .is_err()
        );
        assert_eq!(db.load_one("old").unwrap().unwrap().jpeg_data, b"old");
        assert!(db.load_one("seed").unwrap().is_none());
    }

    #[test]
    fn pin_materialization_cancelled_owner_cannot_delete_newer_seed() {
        let db = std::sync::Arc::new(open_in_memory());
        db.save(
            "newer",
            2,
            2,
            1,
            1,
            None,
            b"newer",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        let guard = db.conn.lock().unwrap();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_db = db.clone();
        let worker_cancel = cancel.clone();
        let worker = std::thread::spawn(move || {
            worker_db
                .commit_pin_materializations(&["newer".into()], &[], &worker_cancel)
                .unwrap()
        });
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        drop(guard);
        assert!(!worker.join().unwrap());
        assert_eq!(db.load_one("newer").unwrap().unwrap().jpeg_data, b"newer");
    }

    fn revision(db: &CatalogDb) -> CatalogRevision {
        match db.revision_state() {
            CatalogProofState::Present(value) => value,
            state => panic!("expected catalog revision, got {state:?}"),
        }
    }

    #[test]
    fn folder_selection_revision_triggers_cover_archive_and_child_pin_rows() {
        let db = open_in_memory();
        let initial = revision(&db);
        let mut expected = initial.revision;
        for key in [
            "zipthumb:book.zip",
            "zipthumb:C:\\books\\book.cbz#pin:page",
            "pdfthumb:book.pdf",
            "pdfthumb:C:\\books\\book.pdf#pin:page",
            "folderthumb:auto-v2:numeric:d3:child#pin:video",
            "folderthumb:auto-v3:numeric:d3:C:\\child#pin:folder",
        ] {
            db.save(
                key,
                1,
                2,
                1,
                1,
                None,
                b"bytes",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            expected += 1;
            assert_eq!(revision(&db).revision, expected, "insert {key}");
            db.save(
                key,
                2,
                3,
                1,
                1,
                None,
                b"bytes2",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            expected += 1;
            assert_eq!(revision(&db).revision, expected, "replace {key}");
            db.delete_one(key).unwrap();
            expected += 1;
            assert_eq!(revision(&db).revision, expected, "delete {key}");
        }
        db.save(
            "folderthumb:auto-v3:numeric:d3:parent",
            1,
            2,
            1,
            1,
            None,
            b"bytes",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "image.jpg",
            1,
            2,
            1,
            1,
            None,
            b"bytes",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        assert_eq!(
            revision(&db).revision,
            expected,
            "automatic rows must not churn revision"
        );
    }

    #[test]
    fn folder_proof_without_pin_provenance_cannot_deserialize_as_no_dependency() {
        let proof = FolderSelectionProof {
            grid: None,
            directories: Vec::new(),
            pin_store: PinStoreProof::NotConsulted,
            winner: FolderSelectionWinner {
                path: PathBuf::from("cover.jpg"),
                mtime: 1,
                file_size: 2,
                archive_row_key: None,
            },
        };
        let mut value = serde_json::to_value(&proof).unwrap();
        value.as_object_mut().unwrap().remove("pin_store");
        assert!(serde_json::from_value::<FolderSelectionProof>(value).is_err());
        assert_eq!(
            serde_json::from_str::<FolderSelectionProof>(&serde_json::to_string(&proof).unwrap())
                .unwrap(),
            proof
        );
    }

    #[test]
    fn folder_selection_revision_covers_delete_missing_and_recreated_catalog() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let folder = temp.path().join("folder");
        let db = CatalogDb::open(&cache, &folder).unwrap();
        let first_instance = revision(&db).instance_id;
        db.save(
            "zipthumb:book.zip",
            1,
            2,
            1,
            1,
            None,
            b"bytes",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        let before = revision(&db).revision;
        db.delete_missing(&HashSet::new()).unwrap();
        assert_eq!(revision(&db).revision, before + 1);
        drop(db);
        assert_eq!(delete_all_cache(&cache), 1);
        let reopened = CatalogDb::open(&cache, &folder).unwrap();
        assert_ne!(revision(&reopened).instance_id, first_instance);
    }

    #[test]
    fn folder_selection_identity_detects_age_and_current_folder_cache_deletion() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let folder = temp.path().join("folder");
        let db = CatalogDb::open(&cache, &folder).unwrap();
        let first = revision(&db);
        drop(db);
        assert_eq!(delete_old_cache(&cache, 0), 1);
        assert!(
            CatalogDb::open_for_folder_selection(&cache, &folder)
                .unwrap()
                .is_none()
        );
        let recreated = CatalogDb::open(&cache, &folder).unwrap();
        assert_ne!(revision(&recreated).instance_id, first.instance_id);
        drop(recreated);
        // Cache manager's current-folder mode removes this exact hashed file.
        std::fs::remove_file(db_path_for(&cache, &folder)).unwrap();
        assert!(
            CatalogDb::open_for_folder_selection(&cache, &folder)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn folder_selection_non_not_found_open_failure_is_not_absent() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let folder = temp.path().join("folder");
        let path = db_path_for(&cache, &folder);
        std::fs::create_dir_all(&path).unwrap();
        assert!(CatalogDb::open_for_folder_selection(&cache, &folder).is_err());
    }

    #[test]
    fn folder_selection_initializes_released_catalog_without_rewriting_rows() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let folder = temp.path().join("folder");
        let path = db_path_for(&cache, &folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (
            filename TEXT NOT NULL PRIMARY KEY, mtime INTEGER NOT NULL,
            file_size INTEGER NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL,
            thumb_data BLOB NOT NULL, source_width INTEGER, source_height INTEGER
        );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO thumbnails VALUES ('zipthumb:book.zip', 1, 2, 1, 1, X'01', NULL, NULL)",
            [],
        )
        .unwrap();
        drop(conn);

        let db = CatalogDb::open_for_folder_selection(&cache, &folder)
            .unwrap()
            .unwrap();
        assert!(matches!(db.revision_state(), CatalogProofState::Present(_)));
        assert_eq!(
            db.load_stamp_snapshot("zipthumb:book.zip").unwrap().1,
            Some((1, 2))
        );
        assert_eq!(
            db.load_one("zipthumb:book.zip").unwrap().unwrap().jpeg_data,
            vec![1]
        );
        drop(db);
        let writable = CatalogDb::open(&cache, &folder).unwrap();
        // Opening an old schema may prune released rows; triggers were installed
        // before that migration. Exercise a fresh row through the public writer.
        writable
            .save(
                "zipthumb:book.zip",
                1,
                2,
                1,
                1,
                None,
                b"bytes",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let before = revision(&writable).revision;
        writable.delete_one("zipthumb:book.zip").unwrap();
        assert_eq!(revision(&writable).revision, before + 1);
    }

    #[test]
    fn incomplete_revision_setup_is_repaired_before_selection() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let folder = temp.path().join("folder");
        let path = db_path_for(&cache, &folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (
            filename TEXT NOT NULL PRIMARY KEY, mtime INTEGER NOT NULL,
            file_size INTEGER NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL,
            thumb_data BLOB NOT NULL, source_width INTEGER, source_height INTEGER
        );
        CREATE TABLE folder_selection_revision (
            singleton INTEGER PRIMARY KEY, instance_id TEXT NOT NULL, revision INTEGER NOT NULL
        );
        INSERT INTO folder_selection_revision VALUES (1, 'old-instance', 12);
        INSERT INTO thumbnails VALUES ('zipthumb:book.zip', 1, 2, 1, 1, X'01', NULL, NULL);",
        )
        .unwrap();
        drop(conn);
        let db = CatalogDb::open_for_folder_selection(&cache, &folder)
            .unwrap()
            .unwrap();
        assert_eq!(
            revision(&db),
            CatalogRevision {
                instance_id: "old-instance".to_owned(),
                revision: 12,
            }
        );
        assert!(db.load_one("zipthumb:book.zip").unwrap().is_some());
        drop(db);
        let writer = Connection::open(&path).unwrap();
        writer
            .execute(
                "DELETE FROM thumbnails WHERE filename = 'zipthumb:book.zip'",
                [],
            )
            .unwrap();
        drop(writer);
        let db = CatalogDb::open_for_folder_selection(&cache, &folder)
            .unwrap()
            .unwrap();
        assert_eq!(revision(&db).revision, 13);
    }

    #[test]
    fn failed_legacy_initialization_is_memoized_until_catalog_file_changes() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let folder = temp.path().join("folder");
        let path = db_path_for(&cache, &folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (
                filename TEXT PRIMARY KEY, mtime INTEGER, file_size INTEGER,
                thumb_data BLOB
            );
            CREATE TABLE folder_selection_revision (wrong INTEGER);",
        )
        .unwrap();
        drop(conn);
        for _ in 0..3 {
            let db = CatalogDb::open_for_folder_selection(&cache, &folder)
                .unwrap()
                .unwrap();
            assert_eq!(db.revision_state(), CatalogProofState::Unverifiable);
        }
        assert_eq!(legacy_init_attempts().lock().unwrap().get(&path), Some(&1));

        // Replace the failed legacy file. Its different identity and size must
        // permit exactly one new initialization attempt.
        std::fs::remove_file(&path).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (
                filename TEXT PRIMARY KEY, mtime INTEGER, file_size INTEGER,
                thumb_data BLOB
            );
            INSERT INTO thumbnails VALUES ('zipthumb:book.zip', 1, 2, zeroblob(20000));",
        )
        .unwrap();
        drop(conn);
        let db = CatalogDb::open_for_folder_selection(&cache, &folder)
            .unwrap()
            .unwrap();
        assert!(matches!(db.revision_state(), CatalogProofState::Present(_)));
        assert_eq!(legacy_init_attempts().lock().unwrap().get(&path), Some(&2));
    }

    #[test]
    fn failed_legacy_initialization_retries_after_wal_only_change() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let folder = temp.path().join("folder");
        let path = db_path_for(&cache, &folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode=WAL;
             CREATE TABLE thumbnails (
                 filename TEXT PRIMARY KEY, mtime INTEGER, file_size INTEGER,
                 thumb_data BLOB
             );
             CREATE TABLE folder_selection_revision (wrong INTEGER);",
            )
            .unwrap();
        for _ in 0..2 {
            let db = CatalogDb::open_for_folder_selection(&cache, &folder)
                .unwrap()
                .unwrap();
            assert_eq!(db.revision_state(), CatalogProofState::Unverifiable);
        }
        assert_eq!(legacy_init_attempts().lock().unwrap().get(&path), Some(&1));
        let before = CatalogFileStamp::from_path(&path, &std::fs::metadata(&path).unwrap());
        writer
            .execute(
                "INSERT INTO thumbnails VALUES ('zipthumb:book.zip', 1, 2, zeroblob(10000))",
                [],
            )
            .unwrap();
        let after = CatalogFileStamp::from_path(&path, &std::fs::metadata(&path).unwrap());
        assert_eq!(
            before.db, after.db,
            "the main db file should not have changed"
        );
        assert_ne!(
            before.wal, after.wal,
            "the WAL must identify the changed catalog"
        );
        let db = CatalogDb::open_for_folder_selection(&cache, &folder)
            .unwrap()
            .unwrap();
        assert_eq!(db.revision_state(), CatalogProofState::Unverifiable);
        assert_eq!(legacy_init_attempts().lock().unwrap().get(&path), Some(&2));
    }

    #[test]
    fn malformed_legacy_revision_is_unverifiable_but_rows_remain_readable() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let folder = temp.path().join("folder");
        let path = db_path_for(&cache, &folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (
            filename TEXT NOT NULL PRIMARY KEY, mtime INTEGER NOT NULL,
            file_size INTEGER NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL,
            thumb_data BLOB NOT NULL, source_width INTEGER, source_height INTEGER
        );
        CREATE TABLE folder_selection_revision (wrong INTEGER);
        INSERT INTO thumbnails VALUES ('pdfthumb:book.pdf', 1, 2, 1, 1, X'01', NULL, NULL);",
        )
        .unwrap();
        drop(conn);
        let db = CatalogDb::open_for_folder_selection(&cache, &folder)
            .unwrap()
            .unwrap();
        let (state, stamps) = db.load_stamp_snapshot("pdfthumb:book.pdf").unwrap();
        assert_eq!(state, CatalogProofState::Unverifiable);
        assert_eq!(stamps, Some((1, 2)));
        assert!(db.load_one("pdfthumb:book.pdf").unwrap().is_some());
    }

    // -- db_path_for --

    #[test]
    fn db_path_for_deterministic() {
        let cache = Path::new(r"C:\cache");
        let folder = Path::new(r"D:\photos\2024");
        let a = db_path_for(cache, folder);
        let b = db_path_for(cache, folder);
        assert_eq!(a, b);
    }

    #[test]
    fn db_path_for_different_paths() {
        let cache = Path::new(r"C:\cache");
        let a = db_path_for(cache, Path::new(r"D:\photos\2024"));
        let b = db_path_for(cache, Path::new(r"D:\photos\2025"));
        assert_ne!(a, b);
    }

    #[test]
    fn db_path_for_case_insensitive() {
        let cache = Path::new(r"C:\cache");
        let a = db_path_for(cache, Path::new(r"C:\Photos\Vacation"));
        let b = db_path_for(cache, Path::new(r"D:\photos\vacation"));
        // ドライブ文字は除去され、小文字化されるので同じパスになるはず
        assert_eq!(a, b);
    }

    #[test]
    fn db_path_for_drive_roots_keeps_drive_letter() {
        let cache = Path::new(r"C:\cache");
        let c = db_path_for(cache, Path::new(r"C:\"));
        let d = db_path_for(cache, Path::new(r"D:\"));
        assert_ne!(c, d, "ドライブルート catalog は直下同名項目の衝突を避ける");
    }

    #[test]
    fn db_path_for_non_root_still_ignores_drive_letter() {
        let cache = Path::new(r"C:\cache");
        let c = db_path_for(cache, Path::new(r"C:\Photos"));
        let d = db_path_for(cache, Path::new(r"D:\photos"));
        assert_eq!(c, d, "非 root は従来どおりドライブレター変更に追従する");
    }

    #[test]
    fn db_path_for_structure() {
        let cache = Path::new(r"C:\cache");
        let result = db_path_for(cache, Path::new(r"D:\test"));
        let result_str = result.to_string_lossy();
        // {cache_dir}/{xx}/{hash}.db の形式
        assert!(result_str.starts_with(r"C:\cache\"));
        assert!(result_str.ends_with(".db"));
        // xx サブディレクトリが2文字の hex
        let relative = result.strip_prefix(cache).unwrap();
        let components: Vec<_> = relative.components().collect();
        assert_eq!(components.len(), 2); // xx/ と hash.db
    }

    // -- CatalogDb schema --

    #[test]
    fn catalog_delete_all_closes_live_handles() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("music");
        let db = std::sync::Arc::new(CatalogDb::open(temp.path(), &folder).unwrap());
        db.save(
            "photo.jpg",
            1,
            2,
            1,
            1,
            None,
            b"pixels",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        assert_eq!(delete_all_cache(temp.path()), 1);
        assert!(!db_path_for(temp.path(), &folder).exists());
        assert!(db.load_one("photo.jpg").is_err());
    }

    fn epub_cover_catalog_fixture() -> (
        tempfile::TempDir,
        AudioArtCatalogScope,
        String,
        CatalogAdmission,
        AudioArtSourceStamp,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let scope = AudioArtCatalogScope::new(&temp.path().join("books"));
        let key = scope.key_for_kind(
            &scope.parent.join("BOOK.EPUB"),
            EmbeddedArtKind::EpubCoverV1,
        );
        let admission = CatalogAccess::for_cache_dir(temp.path()).admit();
        let stamp = AudioArtSourceStamp {
            mtime_secs: 133_000_000_000_000_001,
            file_size: 123,
        };
        (temp, scope, key, admission, stamp)
    }
    #[test]
    fn epub_cover_catalog_key_versions_are_validated_and_mp3_rows_coexist() {
        let (temp, scope, key, admission, stamp) = epub_cover_catalog_fixture();
        let cancel = AtomicBool::new(false);
        assert!(key.ends_with(":epub1:book.epub"));
        let mp3 = scope.key_for(&scope.parent.join("book.mp3"));
        assert!(mp3.ends_with(":v1:book.mp3"));
        for key in [&key, &mp3] {
            save_audio_art_absence(temp.path(), &scope, key, stamp, admission, &cancel).unwrap();
            assert!(matches!(
                lookup_audio_art(temp.path(), &scope, key, stamp, admission).unwrap(),
                AudioArtCached::NoArt
            ));
        }
        let invalid = key.replace(":epub1:", ":epub2:");
        assert!(lookup_audio_art(temp.path(), &scope, &invalid, stamp, admission).is_err());
        assert!(
            save_audio_art_absence(temp.path(), &scope, &invalid, stamp, admission, &cancel)
                .is_err()
        );
    }
    #[test]
    fn epub_cover_catalog_pixels_and_absence_replace_each_other_with_exact_filetime() {
        let (temp, scope, key, admission, stamp) = epub_cover_catalog_fixture();
        let cancel = AtomicBool::new(false);
        save_audio_art_absence(temp.path(), &scope, &key, stamp, admission, &cancel).unwrap();
        let entry = CacheEntry {
            mtime: stamp.mtime_secs,
            file_size: stamp.file_size,
            jpeg_data: encode_thumb_webp(&image::DynamicImage::new_rgb8(2, 3), 3, 80.0)
                .unwrap()
                .0,
            source_dims: Some((2, 3)),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
            cover: CoverIdentity::Unrotatable,
            auto_material: AutoMaterial::NotAutomatic,
        };
        save_audio_art_pixels(temp.path(), &scope, &key, &entry, admission, &cancel).unwrap();
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::Pixels(_)
        ));
        let newer = AudioArtSourceStamp {
            mtime_secs: stamp.mtime_secs + 1,
            ..stamp
        };
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, newer, admission).unwrap(),
            AudioArtCached::Miss
        ));
        save_audio_art_absence(temp.path(), &scope, &key, newer, admission, &cancel).unwrap();
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, newer, admission).unwrap(),
            AudioArtCached::NoArt
        ));
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::Miss
        ));
    }
    #[test]
    fn epub_cover_catalog_is_excluded_from_general_load_and_missing_prune() {
        let (temp, scope, key, admission, stamp) = epub_cover_catalog_fixture();
        let cancel = AtomicBool::new(false);
        let entry = CacheEntry {
            mtime: stamp.mtime_secs,
            file_size: stamp.file_size,
            jpeg_data: encode_thumb_webp(&image::DynamicImage::new_rgb8(2, 3), 3, 80.0)
                .unwrap()
                .0,
            source_dims: Some((2, 3)),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
            cover: CoverIdentity::Unrotatable,
            auto_material: AutoMaterial::NotAutomatic,
        };
        save_audio_art_pixels(temp.path(), &scope, &key, &entry, admission, &cancel).unwrap();
        let db = CatalogDb::open(temp.path(), &scope.parent).unwrap();
        assert!(db.load_all().unwrap().is_empty());
        assert!(db.load_source_dims().unwrap().is_empty());
        db.delete_missing(&HashSet::new()).unwrap();
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::Pixels(_)
        ));
    }
    #[test]
    fn epub_cover_catalog_inventory_preserves_present_and_prunes_removed_books() {
        let (temp, scope, key, admission, stamp) = epub_cover_catalog_fixture();
        let cancel = AtomicBool::new(false);
        let missing = scope.key_for_kind(
            &scope.parent.join("gone.epub"),
            EmbeddedArtKind::EpubCoverV1,
        );
        let mp3 = scope.key_for(&scope.parent.join("song.mp3"));
        for key in [&key, &missing, &mp3] {
            save_audio_art_absence(temp.path(), &scope, key, stamp, admission, &cancel).unwrap();
        }
        let inventory = HashSet::from(["book.epub".to_owned(), "song.mp3".to_owned()]);
        assert_eq!(
            prune_audio_art_scope(temp.path(), &scope, &inventory, admission, &cancel).unwrap(),
            1
        );
        for key in [&key, &mp3] {
            assert!(matches!(
                lookup_audio_art(temp.path(), &scope, key, stamp, admission).unwrap(),
                AudioArtCached::NoArt
            ));
        }
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &missing, stamp, admission).unwrap(),
            AudioArtCached::Miss
        ));
    }
    #[test]
    fn epub_cover_catalog_folder_deletion_removes_both_result_kinds() {
        let (temp, scope, key, admission, stamp) = epub_cover_catalog_fixture();
        let cancel = AtomicBool::new(false);
        save_audio_art_absence(temp.path(), &scope, &key, stamp, admission, &cancel).unwrap();
        let positive = scope.key_for_kind(
            &scope.parent.join("pixels.epub"),
            EmbeddedArtKind::EpubCoverV1,
        );
        let entry = CacheEntry {
            mtime: stamp.mtime_secs,
            file_size: stamp.file_size,
            jpeg_data: encode_thumb_webp(&image::DynamicImage::new_rgb8(2, 3), 3, 80.0)
                .unwrap()
                .0,
            source_dims: Some((2, 3)),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
            cover: CoverIdentity::Unrotatable,
            auto_material: AutoMaterial::NotAutomatic,
        };
        save_audio_art_pixels(temp.path(), &scope, &positive, &entry, admission, &cancel).unwrap();
        let access = CatalogAccess::for_cache_dir(temp.path());
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        deletion.retire_connections();
        delete_folder_cache_under_delete(temp.path(), &scope.parent).unwrap();
        drop(deletion);
        let fresh = CatalogAccess::for_cache_dir(temp.path()).admit();
        for key in [&key, &positive] {
            assert!(matches!(
                lookup_audio_art(temp.path(), &scope, key, stamp, fresh).unwrap(),
                AudioArtCached::Miss
            ));
        }
    }

    #[test]
    fn audio_art_scope_keeps_drive_rows_and_negative_results_through_general_prune() {
        let temp = tempfile::tempdir().unwrap();
        let c = AudioArtCatalogScope::new(Path::new(r"C:\Music"));
        let d = AudioArtCatalogScope::new(Path::new(r"D:\Music"));
        assert_eq!(
            db_path_for(temp.path(), &c.parent),
            db_path_for(temp.path(), &d.parent)
        );
        let admission = CatalogAccess::for_cache_dir(temp.path()).admit();
        let cancel = AtomicBool::new(false);
        let stamp = AudioArtSourceStamp {
            mtime_secs: 7,
            file_size: 13,
        };
        let ck = c.key_for(&c.parent.join("song.mp3"));
        let dk = d.key_for(&d.parent.join("song.mp3"));
        assert_ne!(ck, dk);
        let image = image::DynamicImage::new_rgb8(2, 3);
        let entry = CacheEntry {
            mtime: 7,
            file_size: 13,
            jpeg_data: encode_thumb_webp(&image, 2, 80.0).unwrap().0,
            cover: CoverIdentity::Legacy,
            auto_material: AutoMaterial::NotAutomatic,
            source_dims: Some((2, 3)),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
        };
        save_audio_art_pixels(temp.path(), &c, &ck, &entry, admission, &cancel).unwrap();
        save_audio_art_pixels(temp.path(), &d, &dk, &entry, admission, &cancel).unwrap();
        let cn = c.key_for(&c.parent.join("empty.mp3"));
        let dn = d.key_for(&d.parent.join("empty.mp3"));
        save_audio_art_absence(temp.path(), &c, &cn, stamp, admission, &cancel).unwrap();
        save_audio_art_absence(temp.path(), &d, &dn, stamp, admission, &cancel).unwrap();
        let db = CatalogDb::open(temp.path(), &c.parent).unwrap();
        db.save(
            "photo.jpg",
            1,
            1,
            1,
            1,
            None,
            b"photo",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        assert_eq!(db.load_all().unwrap().len(), 1);
        assert_eq!(db.load_source_dims().unwrap().len(), 1);
        assert!(db.load_source_dims_matching(7, 13).unwrap().is_empty());
        db.delete_missing(&HashSet::new()).unwrap();
        assert!(matches!(
            lookup_audio_art(temp.path(), &c, &ck, stamp, admission).unwrap(),
            AudioArtCached::Pixels(entry) if entry.cover == CoverIdentity::Unrotatable
        ));
        assert!(matches!(
            lookup_audio_art(temp.path(), &d, &dk, stamp, admission).unwrap(),
            AudioArtCached::Pixels(_)
        ));
        assert!(matches!(
            lookup_audio_art(temp.path(), &c, &cn, stamp, admission).unwrap(),
            AudioArtCached::NoArt
        ));
        assert!(matches!(
            lookup_audio_art(temp.path(), &d, &dn, stamp, admission).unwrap(),
            AudioArtCached::NoArt
        ));
        let complete = HashSet::from(["empty.mp3".to_owned()]);
        assert_eq!(
            prune_audio_art_scope(temp.path(), &c, &complete, admission, &cancel).unwrap(),
            1
        );
        assert!(matches!(
            lookup_audio_art(temp.path(), &c, &ck, stamp, admission).unwrap(),
            AudioArtCached::Miss
        ));
        assert!(matches!(
            lookup_audio_art(temp.path(), &c, &cn, stamp, admission).unwrap(),
            AudioArtCached::NoArt
        ));
        assert!(matches!(
            lookup_audio_art(temp.path(), &d, &dk, stamp, admission).unwrap(),
            AudioArtCached::Pixels(_)
        ));
        assert!(matches!(
            lookup_audio_art(temp.path(), &d, &dn, stamp, admission).unwrap(),
            AudioArtCached::NoArt
        ));
    }

    #[test]
    fn audio_art_positive_and_absence_are_atomic_exclusive_and_stamp_exact() {
        let temp = tempfile::tempdir().unwrap();
        let scope = AudioArtCatalogScope::new(&temp.path().join("music"));
        let key = scope.key_for(&scope.parent.join("song.mp3"));
        let admission = CatalogAccess::for_cache_dir(temp.path()).admit();
        let cancel = AtomicBool::new(false);
        let stamp = AudioArtSourceStamp {
            mtime_secs: 0,
            file_size: 0,
        };
        assert!(
            save_audio_art_absence(temp.path(), &scope, &key, stamp, admission, &cancel).unwrap()
        );
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::NoArt
        ));
        assert!(matches!(
            lookup_audio_art(
                temp.path(),
                &scope,
                &key,
                AudioArtSourceStamp {
                    mtime_secs: 1,
                    ..stamp
                },
                admission
            )
            .unwrap(),
            AudioArtCached::Miss
        ));
        assert!(matches!(
            lookup_audio_art(
                temp.path(),
                &scope,
                &key,
                AudioArtSourceStamp {
                    file_size: 1,
                    ..stamp
                },
                admission
            )
            .unwrap(),
            AudioArtCached::Miss
        ));
        let entry = CacheEntry {
            mtime: 0,
            file_size: 0,
            jpeg_data: encode_thumb_webp(&image::DynamicImage::new_rgb8(2, 2), 2, 80.0)
                .unwrap()
                .0,
            source_dims: Some((2, 2)),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
            cover: CoverIdentity::Legacy,
            auto_material: AutoMaterial::NotAutomatic,
        };
        save_audio_art_pixels(temp.path(), &scope, &key, &entry, admission, &cancel).unwrap();
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::Pixels(_)
        ));
        let db = CatalogDb::open(temp.path(), &scope.parent).unwrap();
        assert_eq!(
            db.phase()
                .unwrap()
                .query_row("SELECT count(*) FROM audio_art_absence", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        save_audio_art_absence(temp.path(), &scope, &key, stamp, admission, &cancel).unwrap();
        assert!(db.load_one(&key).unwrap().is_none());
        cancel.store(true, Ordering::Relaxed);
        assert!(
            !save_audio_art_pixels(temp.path(), &scope, &key, &entry, admission, &cancel).unwrap()
        );
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::NoArt
        ));
    }

    #[test]
    fn audio_art_lookup_old_read_only_schema_is_miss_without_schema_or_file_creation() {
        let temp = tempfile::tempdir().unwrap();
        let scope = AudioArtCatalogScope::new(&temp.path().join("music"));
        let key = scope.key_for(&scope.parent.join("song.mp3"));
        let admission = CatalogAccess::for_cache_dir(temp.path()).admit();
        let stamp = AudioArtSourceStamp {
            mtime_secs: 1,
            file_size: 2,
        };
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::Miss
        ));
        assert!(!db_path_for(temp.path(), &scope.parent).exists());
        let db = CatalogDb::open(temp.path(), &scope.parent).unwrap();
        db.save(
            "original.jpg",
            1,
            2,
            1,
            1,
            None,
            b"released",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::Miss
        ));
        assert_eq!(
            db.phase()
                .unwrap()
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name='audio_art_absence'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            db.load_one("original.jpg").unwrap().unwrap().jpeg_data,
            b"released"
        );
    }

    #[test]
    fn general_catalog_work_retains_admission_for_unvisited_folders() {
        for expiry in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let work = CatalogWork::capture(temp.path());
            let first = temp.path().join("first");
            drop(work.open(&first).unwrap());
            if expiry {
                assert_eq!(delete_old_cache(temp.path(), 0), 1);
            } else {
                assert_eq!(delete_all_cache(temp.path()), 1);
            }
            let unvisited = temp.path().join("later");
            assert!(work.open(&unvisited).is_err());
            assert!(!db_path_for(temp.path(), &unvisited).exists());
            let access = CatalogAccess::for_cache_dir(temp.path());
            let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
            let during = CatalogWork::capture(temp.path());
            deletion.retire_connections();
            drop(deletion);
            assert!(during.open(&unvisited).is_err());
            assert!(!db_path_for(temp.path(), &unvisited).exists());
            drop(CatalogWork::capture(temp.path()).open(&unvisited).unwrap());
            assert!(db_path_for(temp.path(), &unvisited).exists());
        }
    }

    fn catalog_test_sidecar(path: &Path, suffix: &str) -> PathBuf {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        PathBuf::from(name)
    }

    fn assert_catalog_unit_absent(path: &Path) {
        for member in [
            path.to_owned(),
            catalog_test_sidecar(path, "-wal"),
            catalog_test_sidecar(path, "-shm"),
        ] {
            assert!(
                !member.exists(),
                "remaining cache file: {}",
                member.display()
            );
        }
    }

    fn persist_catalog_wal_after_close(db: &CatalogDb) {
        let phase = db.phase().unwrap();
        let mut persist = 1_i32;
        // SQLite's supported persistent-WAL mode deterministically leaves real
        // sidecars after close, without corrupting a DB or leaking a connection.
        let result = unsafe {
            rusqlite::ffi::sqlite3_file_control(
                phase.handle(),
                c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_PERSIST_WAL,
                (&mut persist as *mut i32).cast(),
            )
        };
        assert_eq!(result, rusqlite::ffi::SQLITE_OK);
    }

    #[test]
    fn catalog_clear_closes_live_wal_connections_for_every_delete_route() {
        for operation in [
            CatalogDeleteOperation::All,
            CatalogDeleteOperation::OlderThan(0),
            CatalogDeleteOperation::Folder(PathBuf::from(r"C:\clear-wal")),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let parent = Path::new(r"C:\clear-wal");
            let path = db_path_for(temp.path(), parent);
            let db = CatalogDb::open(temp.path(), parent).unwrap();
            db.save(
                "photo.jpg",
                1,
                2,
                1,
                1,
                None,
                b"cached",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            let reader = CatalogDb::open_existing_read_only(temp.path(), parent)
                .unwrap()
                .unwrap();
            persist_catalog_wal_after_close(&db);
            persist_catalog_wal_after_close(&reader);
            assert!(
                catalog_test_sidecar(&path, "-wal")
                    .metadata()
                    .unwrap()
                    .len()
                    > 0
            );
            assert!(catalog_test_sidecar(&path, "-shm").exists());

            match operation {
                CatalogDeleteOperation::All => assert_eq!(delete_all_cache(temp.path()), 1),
                CatalogDeleteOperation::OlderThan(days) => {
                    assert_eq!(delete_old_cache(temp.path(), days), 1);
                }
                CatalogDeleteOperation::Folder(folder) => {
                    let deletion = CatalogAccess::for_cache_dir(temp.path())
                        .begin_delete(CatalogDeleteOperation::Folder(folder.clone()))
                        .unwrap();
                    deletion.retire_connections();
                    assert!(delete_folder_cache_under_delete(temp.path(), &folder).unwrap());
                }
            }
            // Arc holders can survive clearing, but the physical connections cannot.
            assert!(db.load_one("photo.jpg").is_err());
            assert!(reader.load_one("photo.jpg").is_err());
            assert_catalog_unit_absent(&path);
        }
    }

    #[test]
    fn catalog_clear_recovers_legacy_orphans_only_in_the_selected_scope() {
        let temp = tempfile::tempdir().unwrap();
        let first = Path::new(r"C:\orphan-first");
        let second = Path::new(r"C:\orphan-second");
        for folder in [first, second] {
            let path = db_path_for(temp.path(), folder);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            for suffix in ["-wal", "-shm"] {
                std::fs::write(catalog_test_sidecar(&path, suffix), b"legacy orphan").unwrap();
            }
        }
        let first_path = db_path_for(temp.path(), first);
        let second_path = db_path_for(temp.path(), second);
        let deletion = CatalogAccess::for_cache_dir(temp.path())
            .begin_delete(CatalogDeleteOperation::Folder(first.to_owned()))
            .unwrap();
        deletion.retire_connections();
        delete_folder_cache_under_delete(temp.path(), first).unwrap();
        drop(deletion);
        assert_catalog_unit_absent(&first_path);
        assert!(catalog_test_sidecar(&second_path, "-wal").exists());
        // Age-based deletion cannot infer the missing DB's age.
        assert_eq!(delete_old_cache(temp.path(), 0), 0);
        assert!(catalog_test_sidecar(&second_path, "-wal").exists());
        assert_eq!(delete_all_cache(temp.path()), 0);
        assert_catalog_unit_absent(&second_path);
    }

    #[test]
    fn catalog_clear_does_not_close_or_delete_another_cache_directory() {
        let temp = tempfile::tempdir().unwrap();
        let cleared_cache = temp.path().join("cleared");
        let other_cache = temp.path().join("other");
        let parent = Path::new(r"C:\same-folder");
        let cleared = CatalogDb::open(&cleared_cache, parent).unwrap();
        let other = CatalogDb::open(&other_cache, parent).unwrap();
        other
            .save(
                "keep.jpg",
                1,
                2,
                1,
                1,
                None,
                b"keep",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let other_path = db_path_for(&other_cache, parent);
        let wal = catalog_test_sidecar(&other_path, "-wal");
        let before = std::fs::read(&wal).unwrap();
        assert_eq!(delete_all_cache(&cleared_cache), 1);
        assert!(cleared.is_retired());
        assert_catalog_unit_absent(&db_path_for(&cleared_cache, parent));
        assert!(!other.is_retired());
        assert_eq!(std::fs::read(&wal).unwrap(), before);
        assert!(catalog_test_sidecar(&other_path, "-shm").exists());
        assert_eq!(
            other.load_one("keep.jpg").unwrap().unwrap().jpeg_data,
            b"keep"
        );
    }

    #[cfg(windows)]
    #[test]
    fn catalog_clear_keeps_wal_of_externally_open_database_when_db_delete_fails() {
        let temp = tempfile::tempdir().unwrap();
        let path = db_path_for(temp.path(), Path::new(r"C:\external"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A connection outside CatalogAccess models another process holding the DB.
        let external = Connection::open(&path).unwrap();
        external
            .execute_batch(
                "PRAGMA journal_mode=WAL; CREATE TABLE keep(value); INSERT INTO keep VALUES(42);",
            )
            .unwrap();
        let wal = catalog_test_sidecar(&path, "-wal");
        let before = std::fs::read(&wal).unwrap();
        let orphan = path.parent().unwrap().join("legacy.db-wal");
        std::fs::write(&orphan, b"old").unwrap();
        let deletion = CatalogAccess::for_cache_dir(temp.path())
            .begin_delete(CatalogDeleteOperation::All)
            .unwrap();
        deletion.retire_connections();
        let report = delete_all_cache_under_delete(temp.path());
        assert_eq!(report.deleted, 0);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(std::fs::read(&wal).unwrap(), before);
        assert!(catalog_test_sidecar(&path, "-shm").exists());
        assert!(!orphan.exists());
        assert_eq!(
            external
                .query_row("SELECT value FROM keep", [], |row| row.get::<_, i32>(0))
                .unwrap(),
            42
        );
        drop(deletion);
        drop(external);
    }

    #[test]
    fn catalog_maintenance_drains_existing_phase_and_rejects_stale_and_display_only_writes() {
        let temp = tempfile::tempdir().unwrap();
        let scope = AudioArtCatalogScope::new(&temp.path().join("music"));
        let key = scope.key_for(&scope.parent.join("song.mp3"));
        let access = CatalogAccess::for_cache_dir(temp.path());
        let admitted = access.admit();
        let db = std::sync::Arc::new(CatalogDb::open(temp.path(), &scope.parent).unwrap());
        let phase = db.phase().unwrap();
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        let display_only = access.admit();
        assert!(matches!(display_only, CatalogAdmission::DisplayOnly(_)));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            deletion.retire_connections();
            done_tx.send(deletion).unwrap();
        });
        started_rx.recv().unwrap();
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_millis(20))
                .is_err()
        );
        drop(phase);
        let deletion = done_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        assert!(db.is_retired());
        assert!(db.load_all().is_err());
        assert_eq!(delete_all_cache_under_delete(temp.path()).deleted, 1);
        drop(deletion);
        handle.join().unwrap();
        let stamp = AudioArtSourceStamp {
            mtime_secs: 1,
            file_size: 2,
        };
        let cancel = AtomicBool::new(false);
        assert!(
            save_audio_art_absence(temp.path(), &scope, &key, stamp, admitted, &cancel).is_err()
        );
        assert!(
            save_audio_art_absence(temp.path(), &scope, &key, stamp, display_only, &cancel)
                .is_err()
        );
        assert!(!db_path_for(temp.path(), &scope.parent).exists());
        let new = access.admit();
        assert_ne!(new, admitted);
        save_audio_art_absence(temp.path(), &scope, &key, stamp, new, &cancel).unwrap();
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, new).unwrap(),
            AudioArtCached::NoArt
        ));
    }

    #[test]
    fn catalog_expiry_retires_handles_but_preserves_unselected_cache_and_read_continuation() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("music");
        let db = CatalogDb::open(temp.path(), &parent).unwrap();
        db.save(
            "photo.jpg",
            1,
            2,
            1,
            1,
            None,
            b"released",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        assert_eq!(delete_old_cache(temp.path(), 365), 0);
        assert!(db.is_retired());
        let entry = db
            .resume_cache_only_after_maintenance("photo.jpg", &|| false)
            .unwrap()
            .unwrap();
        assert_eq!(entry.jpeg_data, b"released");
        assert!(db.is_retired());
        assert!(db.load_one("photo.jpg").is_err());
        assert_eq!(delete_old_cache(temp.path(), 0), 1);
        assert!(
            CatalogDb::open_existing_read_only(temp.path(), &parent)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn catalog_folder_delete_preserves_other_drive_audio_scope() {
        let temp = tempfile::tempdir().unwrap();
        let c = AudioArtCatalogScope::new(Path::new(r"C:\Music"));
        let d = AudioArtCatalogScope::new(Path::new(r"D:\Music"));
        let access = CatalogAccess::for_cache_dir(temp.path());
        let admitted = access.admit();
        let cancel = AtomicBool::new(false);
        let stamp = AudioArtSourceStamp {
            mtime_secs: 1,
            file_size: 2,
        };
        let ck = c.key_for(&c.parent.join("song.mp3"));
        let dk = d.key_for(&d.parent.join("song.mp3"));
        save_audio_art_absence(temp.path(), &c, &ck, stamp, admitted, &cancel).unwrap();
        save_audio_art_absence(temp.path(), &d, &dk, stamp, admitted, &cancel).unwrap();
        let db = CatalogDb::open(temp.path(), &c.parent).unwrap();
        db.save_page_dims("page_0000", 1, 2, Some((1600, 900)), None)
            .unwrap();
        drop(db);
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        deletion.retire_connections();
        assert!(delete_folder_cache_under_delete(temp.path(), &c.parent).unwrap());
        drop(deletion);
        let new = access.admit();
        assert!(matches!(
            lookup_audio_art(temp.path(), &c, &ck, stamp, new).unwrap(),
            AudioArtCached::Miss
        ));
        assert!(matches!(
            lookup_audio_art(temp.path(), &d, &dk, stamp, new).unwrap(),
            AudioArtCached::NoArt
        ));
        let db = CatalogDb::open_existing_read_only(temp.path(), &d.parent)
            .unwrap()
            .unwrap();
        assert!(db.load_source_dims().unwrap().is_empty());
        assert_eq!(
            db.conn
                .lock()
                .unwrap()
                .query_row("SELECT count(*) FROM page_dims", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn catalog_maintenance_drop_reopens_admission_and_cancel_exits_read_wait() {
        let temp = tempfile::tempdir().unwrap();
        let access = CatalogAccess::for_cache_dir(temp.path());
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        assert!(access.wait_read_admission(&AtomicBool::new(true)).is_none());
        drop(deletion);
        assert!(matches!(access.admit(), CatalogAdmission::Admitted(_)));
        assert!(
            access
                .wait_read_admission(&AtomicBool::new(false))
                .is_some()
        );
    }

    #[test]
    fn catalog_maintenance_read_wait_cancels_and_unwind_restores_admission() {
        let temp = tempfile::tempdir().unwrap();
        let access = CatalogAccess::for_cache_dir(temp.path());
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker_access = access.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            worker_access.wait_read_admission(&worker_cancel)
        });
        started_rx.recv().unwrap();
        cancel.store(true, Ordering::Relaxed);
        assert!(worker.join().unwrap().is_none());
        assert!(
            std::panic::catch_unwind(move || {
                let _deletion = deletion;
                panic!("synthetic worker unwind");
            })
            .is_err()
        );
        assert!(matches!(access.admit(), CatalogAdmission::Admitted(_)));
    }

    #[cfg(windows)]
    #[test]
    fn catalog_delete_reports_external_lock_and_keeps_actual_remaining_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("music");
        drop(CatalogDb::open(temp.path(), &parent).unwrap());
        let db_path = db_path_for(temp.path(), &parent);
        let external = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&db_path)
            .unwrap();
        let access = CatalogAccess::for_cache_dir(temp.path());
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        deletion.retire_connections();
        let report = delete_all_cache_under_delete(temp.path());
        assert_eq!(report.deleted, 0);
        assert_eq!(report.failures.len(), 1);
        assert!(report.error_message().is_some());
        assert!(db_path.exists());
        drop(deletion);
        drop(external);
        assert_eq!(delete_all_cache(temp.path()), 1);
    }

    #[test]
    fn catalog_retirement_waits_for_last_handle_close_started_after_initial_drain() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("music");
        let db = CatalogDb::open(temp.path(), &parent).unwrap();
        let access = CatalogAccess::for_cache_dir(temp.path());
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        let (drained_tx, drained_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            deletion.retire_connections_after_drain(|| {
                drained_tx.send(()).unwrap();
                go_rx.recv().unwrap();
            });
            done_tx.send(deletion).unwrap();
        });
        drained_rx.recv().unwrap();
        // Precisely reproduce the normal final-Arc close boundary, before the
        // worker sees the already-Retired connection in its weak registry.
        let close = access.close_lease();
        let connection = std::mem::replace(
            &mut *db.conn.state.lock().unwrap(),
            CatalogConnectionState::Retired,
        );
        go_tx.send(()).unwrap();
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_millis(20))
                .is_err()
        );
        drop(connection);
        drop(close);
        let deletion = done_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        assert_eq!(delete_all_cache_under_delete(temp.path()).deleted, 1);
        drop(deletion);
        worker.join().unwrap();
    }

    #[test]
    fn audio_art_cancel_callback_rolls_back_negative_and_positive_replacement_at_commit() {
        let temp = tempfile::tempdir().unwrap();
        let scope = AudioArtCatalogScope::new(&temp.path().join("music"));
        let key = scope.key_for(&scope.parent.join("song.mp3"));
        let admission = CatalogAccess::for_cache_dir(temp.path()).admit();
        let stamp = AudioArtSourceStamp {
            mtime_secs: 1,
            file_size: 2,
        };
        let cancel = AtomicBool::new(false);
        let entry = CacheEntry {
            mtime: 1,
            file_size: 2,
            jpeg_data: encode_thumb_webp(&image::DynamicImage::new_rgb8(2, 2), 2, 80.0)
                .unwrap()
                .0,
            source_dims: Some((2, 2)),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
            cover: CoverIdentity::Legacy,
            auto_material: AutoMaterial::NotAutomatic,
        };
        save_audio_art_pixels(temp.path(), &scope, &key, &entry, admission, &cancel).unwrap();
        let calls = std::cell::Cell::new(0);
        let check = || {
            let count = calls.get() + 1;
            calls.set(count);
            count > 1
        };
        assert!(
            !save_audio_art_absence_with_cancel_check(
                temp.path(),
                &scope,
                &key,
                stamp,
                admission,
                &check
            )
            .unwrap()
        );
        assert_eq!(calls.get(), 2);
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::Pixels(_)
        ));
        save_audio_art_absence(temp.path(), &scope, &key, stamp, admission, &cancel).unwrap();
        calls.set(0);
        assert!(
            !save_audio_art_pixels_with_cancel_check(
                temp.path(),
                &scope,
                &key,
                &entry,
                admission,
                &check
            )
            .unwrap()
        );
        assert_eq!(calls.get(), 2);
        assert!(matches!(
            lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap(),
            AudioArtCached::NoArt
        ));
    }

    #[test]
    fn audio_art_cache_notice_has_one_shared_owner_and_does_not_reset_on_delete() {
        let temp = tempfile::tempdir().unwrap();
        let local = CatalogAccess::for_cache_dir(temp.path());
        let remote = CatalogAccess::for_cache_dir(temp.path());
        let old = local.admit();
        assert!(std::sync::Arc::ptr_eq(&local, &remote));
        assert!(local.take_cache_notice().is_none());
        local.record_cache_error("local save failed");
        remote.record_cache_error("remote lookup failed");
        assert_eq!(
            remote.take_cache_notice().as_deref(),
            Some("local save failed")
        );
        assert!(local.take_cache_notice().is_none());
        let deletion = local.begin_delete(CatalogDeleteOperation::All).unwrap();
        assert!(!local.is_admitted(old));
        deletion.retire_connections();
        drop(deletion);
        local.record_cache_error("later failure");
        assert!(local.take_cache_notice().is_none());
        let other = tempfile::tempdir().unwrap();
        let separate = CatalogAccess::for_cache_dir(other.path());
        separate.record_cache_error("different cache");
        assert_eq!(
            separate.take_cache_notice().as_deref(),
            Some("different cache")
        );
    }

    #[test]
    fn catalog_cache_only_continuation_cancels_during_delete_and_whole_clear_is_miss() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("music");
        let db = std::sync::Arc::new(CatalogDb::open(temp.path(), &parent).unwrap());
        db.save(
            "photo.jpg",
            1,
            2,
            1,
            1,
            None,
            b"released",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        let access = CatalogAccess::for_cache_dir(temp.path());
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        deletion.retire_connections();
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let worker_db = db.clone();
        let worker_cancel = cancel.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            worker_db.resume_cache_only_after_maintenance("photo.jpg", &|| {
                worker_cancel.load(Ordering::Relaxed)
            })
        });
        started_rx.recv().unwrap();
        cancel.store(true, Ordering::Relaxed);
        assert!(worker.join().unwrap().unwrap().is_none());
        assert_eq!(delete_all_cache_under_delete(temp.path()).deleted, 1);
        drop(deletion);
        assert!(
            db.resume_cache_only_after_maintenance("photo.jpg", &|| false)
                .unwrap()
                .is_none()
        );
        assert!(!db_path_for(temp.path(), &parent).exists());
        assert!(db.is_retired());
        assert!(db.load_one("photo.jpg").is_err());
        let in_memory = open_in_memory();
        in_memory
            .save(
                "photo.jpg",
                1,
                2,
                1,
                1,
                None,
                b"pixels",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
        assert!(
            in_memory
                .resume_cache_only_after_maintenance("photo.jpg", &|| false)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn catalog_open_and_schema() {
        let db = open_in_memory();
        let conn = db.conn.lock().unwrap();
        // meta テーブルにバージョンが記録されているか
        let version: String = conn
            .query_row("SELECT value FROM meta WHERE key = 'version'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(version, CATALOG_VERSION);
        let columns = conn
            .prepare("SELECT name FROM pragma_table_info('thumbnails')")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .flatten()
            .collect::<HashSet<_>>();
        assert!(columns.contains("source_width"));
        assert!(columns.contains("source_height"));
        assert!(columns.contains("layout_width"));
        assert!(columns.contains("layout_height"));
        assert!(columns.contains("cover_key"));
    }

    #[test]
    fn cover_identity_additive_migration_preserves_legacy_rows_and_version() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("photos");
        let path = db_path_for(temp.path(), &folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO meta VALUES ('version', '2');
             CREATE TABLE thumbnails (
                 filename TEXT PRIMARY KEY, mtime INTEGER, file_size INTEGER,
                 width INTEGER, height INTEGER, thumb_data BLOB,
                 source_width INTEGER, source_height INTEGER,
                 layout_width INTEGER, layout_height INTEGER,
                 folder_provenance TEXT, selection_proof TEXT
             );
             INSERT INTO thumbnails VALUES
                 ('image.jpg', 1, 2, 3, 4, X'0102', 30, 40, NULL, NULL, NULL, NULL);",
        )
        .unwrap();
        drop(conn);

        // The lazy reader must accept the pre-cover schema without migrating it.
        let work = CatalogWork::capture(temp.path());
        let reader = work
            .open_existing_collection_parent(&folder)
            .unwrap()
            .unwrap();
        assert_eq!(
            reader.load_all().unwrap()["image.jpg"].cover,
            CoverIdentity::Legacy
        );
        assert_eq!(
            reader.load_one("image.jpg").unwrap().unwrap().cover,
            CoverIdentity::Legacy
        );
        assert_eq!(
            reader
                .load_latest_with_prefix("image")
                .unwrap()
                .unwrap()
                .1
                .cover,
            CoverIdentity::Legacy
        );
        assert!(!thumbnail_column_exists(&reader.phase().unwrap(), "cover_key").unwrap());
        drop(reader);

        let db = CatalogDb::open(temp.path(), &folder).unwrap();
        let entry = db.load_one("image.jpg").unwrap().unwrap();
        assert_eq!(entry.jpeg_data, [1, 2]);
        assert_eq!(entry.cover, CoverIdentity::Legacy);
        let conn = db.phase().unwrap();
        assert!(thumbnail_column_exists(&conn, "cover_key").unwrap());
        let version: String = conn
            .query_row("SELECT value FROM meta WHERE key='version'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(version, "2");
        assert_eq!(CATALOG_VERSION, "2");
    }

    #[test]
    fn cover_identity_round_trips_all_catalog_readers() {
        let temp = tempfile::tempdir().unwrap();
        let folder = PathBuf::from(r"C:\photos");
        let db = CatalogDb::open(temp.path(), &folder).unwrap();
        let covers = [
            CoverIdentity::Legacy,
            CoverIdentity::Unknown,
            CoverIdentity::Unrotatable,
            CoverIdentity::Page("c:/book.zip::nested/001.png".into()),
        ];
        for (index, cover) in covers.iter().enumerate() {
            db.save(
                &format!("row{index}"),
                1,
                2,
                3,
                4,
                None,
                b"pixels",
                cover,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
        }
        drop(db);
        let db = CatalogDb::open_existing_read_only(temp.path(), &folder)
            .unwrap()
            .unwrap();
        let all = db.load_all().unwrap();
        for (index, cover) in covers.iter().enumerate() {
            let key = format!("row{index}");
            assert_eq!(&all[&key].cover, cover);
            assert_eq!(&db.load_one(&key).unwrap().unwrap().cover, cover);
            assert_eq!(
                &db.load_latest_with_prefix_matching(&key, Some((1, 2)))
                    .unwrap()
                    .unwrap()
                    .1
                    .cover,
                cover
            );
        }
    }

    #[test]
    fn cover_identity_audio_art_reads_legacy_schema_with_and_without_absence_table() {
        let temp = tempfile::tempdir().unwrap();
        let scope = AudioArtCatalogScope::new(&temp.path().join("music"));
        let key = scope.key_for(&scope.parent.join("song.mp3"));
        let path = db_path_for(temp.path(), &scope.parent);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (
                filename TEXT PRIMARY KEY, mtime INTEGER, file_size INTEGER,
                thumb_data BLOB, source_width INTEGER, source_height INTEGER
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO thumbnails VALUES (?1, 1, 2, X'0102', 30, 40)",
            [&key],
        )
        .unwrap();
        let stamp = AudioArtSourceStamp {
            mtime_secs: 1,
            file_size: 2,
        };
        let admission = CatalogAccess::for_cache_dir(temp.path()).admit();
        for has_absence in [false, true] {
            if has_absence {
                ensure_audio_art_schema(&conn).unwrap();
            }
            let AudioArtCached::Pixels(entry) =
                lookup_audio_art(temp.path(), &scope, &key, stamp, admission).unwrap()
            else {
                panic!("legacy audio thumbnail must remain readable");
            };
            assert_eq!(entry.cover, CoverIdentity::Legacy);
            assert_eq!(entry.jpeg_data, [1, 2]);
            assert_eq!(entry.source_dims, Some((30, 40)));
        }
        assert!(!thumbnail_column_exists(&conn, "cover_key").unwrap());
    }

    #[test]
    fn cover_identity_is_written_by_every_thumbnail_save_boundary() {
        let temp = tempfile::tempdir().unwrap();
        let folder = Path::new(r"D:\books");
        let db = CatalogDb::open(temp.path(), folder).unwrap();
        for (cover, encoded_cover, moved_cover) in [
            (
                CoverIdentity::Page("d:/book.zip::001.png".into()),
                "q:/book.zip::001.png",
                CoverIdentity::Page("e:/book.zip::001.png".into()),
            ),
            (
                CoverIdentity::Page("c:/cache/book.zip::001.png".into()),
                "p:c:/cache/book.zip::001.png",
                CoverIdentity::Page("c:/cache/book.zip::001.png".into()),
            ),
        ] {
            let data = encode_thumb_webp(&image::DynamicImage::new_rgb8(2, 3), 3, 80.0)
                .unwrap()
                .0;
            db.save(
                "save",
                1,
                2,
                2,
                3,
                None,
                &data,
                &cover,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            db.save_with_layout_dims(
                "layout",
                1,
                2,
                2,
                3,
                None,
                None,
                &data,
                &cover,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            db.save_with_folder_proof(
                "proof",
                1,
                2,
                2,
                3,
                None,
                None,
                &data,
                None,
                None,
                &cover,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            assert!(
                db.save_thumb_bytes(
                    "bytes",
                    1,
                    2,
                    None,
                    &data,
                    &cover,
                    AutoMaterial::NotAutomatic
                )
                .unwrap()
            );
            assert!(
                db.save_thumb_bytes_with_layout_dims(
                    "bytes_layout",
                    1,
                    2,
                    None,
                    None,
                    &data,
                    &cover,
                    AutoMaterial::NotAutomatic
                )
                .unwrap()
            );
            assert!(
                db.save_auto_folder_bytes(
                    "auto",
                    1,
                    2,
                    None,
                    None,
                    &data,
                    None,
                    &cover,
                    AutoMaterial::NotAutomatic
                )
                .unwrap()
            );
            assert!(
                db.save_seeded_folder_bytes(
                    "seed",
                    1,
                    2,
                    None,
                    &data,
                    &cover,
                    AutoMaterial::NotAutomatic
                )
                .unwrap()
            );
            let entry = CacheEntry {
                mtime: 1,
                file_size: 2,
                jpeg_data: data,
                cover: cover.clone(),
                auto_material: AutoMaterial::NotAutomatic,
                source_dims: None,
                layout_dims: None,
                folder_provenance: None,
                selection_proof: None,
            };
            assert!(
                db.commit_pin_materializations(
                    &[],
                    &[("pin".into(), entry)],
                    &AtomicBool::new(false)
                )
                .unwrap()
            );
            let rows = db.load_all().unwrap();
            assert_eq!(rows.len(), 8);
            for entry in rows.values() {
                assert_eq!(entry.cover, cover);
            }
            let encoded: Vec<String> = db
                .phase()
                .unwrap()
                .prepare("SELECT cover_key FROM thumbnails")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert_eq!(encoded, vec![encoded_cover; 8]);
            let moved = CatalogDb::open_existing_read_only(temp.path(), Path::new(r"E:\books"))
                .unwrap()
                .unwrap();
            for entry in moved.load_all().unwrap().values() {
                assert_eq!(entry.cover, moved_cover);
            }
        }
    }

    #[test]
    fn cover_identity_shared_drive_catalog_rebases_every_reader_and_maintenance_successor() {
        let temp = tempfile::tempdir().unwrap();
        let original = Path::new(r"D:\books");
        let moved = Path::new(r"E:\books");
        assert_eq!(
            db_path_for(temp.path(), original),
            db_path_for(temp.path(), moved)
        );
        let source_cover = CoverIdentity::Page("d:/books/book.zip::nested/001.png".into());
        let writer = CatalogDb::open(temp.path(), original).unwrap();
        writer
            .save(
                "cover",
                1,
                2,
                3,
                4,
                None,
                b"pixels",
                &source_cover,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let expected = CoverIdentity::Page("e:/books/book.zip::nested/001.png".into());
        let work = CatalogWork::capture(temp.path());
        let readers = [
            CatalogDb::open(temp.path(), moved).unwrap(),
            CatalogDb::open_existing_read_only(temp.path(), moved)
                .unwrap()
                .unwrap(),
            CatalogDb::open_for_folder_selection(temp.path(), moved)
                .unwrap()
                .unwrap(),
            work.open_existing_collection_parent(moved)
                .unwrap()
                .unwrap(),
        ];
        for reader in &readers {
            assert_eq!(reader.load_all().unwrap()["cover"].cover, expected);
            assert_eq!(reader.load_one("cover").unwrap().unwrap().cover, expected);
            assert_eq!(
                reader
                    .load_latest_with_prefix("cov")
                    .unwrap()
                    .unwrap()
                    .1
                    .cover,
                expected
            );
            assert_eq!(
                reader
                    .load_latest_with_prefix_matching("cov", Some((1, 2)))
                    .unwrap()
                    .unwrap()
                    .1
                    .cover,
                expected
            );
        }
        assert_eq!(
            writer.load_one("cover").unwrap().unwrap().cover,
            source_cover
        );
        let access = CatalogAccess::for_cache_dir(temp.path());
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        deletion.retire_connections();
        drop(deletion);
        for reader in &readers {
            assert_eq!(
                reader
                    .resume_cache_only_after_maintenance("cover", &|| false)
                    .unwrap()
                    .unwrap()
                    .cover,
                expected
            );
        }
        let reverse = CatalogDb::open(temp.path(), moved).unwrap();
        reverse
            .save(
                "cover",
                1,
                2,
                3,
                4,
                None,
                b"pixels",
                &expected,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let original_reader = CatalogDb::open_existing_read_only(temp.path(), original)
            .unwrap()
            .unwrap();
        assert_eq!(
            original_reader.load_one("cover").unwrap().unwrap().cover,
            source_cover
        );
    }

    #[test]
    fn cover_identity_drive_less_reader_does_not_refresh_current_drive_relative_rows() {
        let db = open_in_memory().with_cover_source_folder(Path::new(r"D:\books"));
        let drive_cover = CoverIdentity::Page("d:/books/book.zip::001.png".into());
        db.save(
            "drive",
            1,
            2,
            3,
            4,
            None,
            b"pixels",
            &drive_cover,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        let db = db.with_cover_source_folder(Path::new("__synthetic__"));
        db.save(
            "absolute",
            1,
            2,
            3,
            4,
            None,
            b"pixels",
            &drive_cover,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        let unc_cover = CoverIdentity::Page("//server/share/book.zip::001.png".into());
        db.save(
            "unc",
            1,
            2,
            3,
            4,
            None,
            b"pixels",
            &unc_cover,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        assert_eq!(
            db.load_one("drive").unwrap().unwrap().cover,
            CoverIdentity::Unknown
        );
        assert_eq!(
            db.load_all().unwrap()["drive"].cover,
            CoverIdentity::Unknown
        );
        assert_eq!(
            db.load_latest_with_prefix("drive")
                .unwrap()
                .unwrap()
                .1
                .cover,
            CoverIdentity::Unknown
        );
        assert_eq!(db.load_one("absolute").unwrap().unwrap().cover, drive_cover);
        assert_eq!(db.load_one("unc").unwrap().unwrap().cover, unc_cover);
    }

    #[test]
    fn cover_identity_converted_archive_read_location_round_trips_same_and_other_drive() {
        let temp = tempfile::tempdir().unwrap();
        let library = Path::new(r"D:\library");
        let db = CatalogDb::open(temp.path(), library).unwrap();
        for (key, archive, encoded) in [
            (
                "other",
                r"C:\cache\converted.zip",
                "p:c:/cache/converted.zip::normalized/cover.png",
            ),
            (
                "same",
                r"D:\cache\converted.zip",
                "q:/cache/converted.zip::normalized/cover.png",
            ),
        ] {
            // A converted book stores the actual cache ZIP page, not its original RAR path.
            let location = crate::thumb_loader::ReadLocation::ArchiveEntry {
                archive: PathBuf::from(archive),
                entry: "normalized/cover.png".into(),
            };
            let cover = crate::thumb_loader::cover_identity_for_location(
                &location,
                Some(Path::new(r"D:\unused-books")),
            );
            assert_eq!(
                cover,
                CoverIdentity::Page(crate::adjustment_db::zip_entry_key(
                    Path::new(archive),
                    "normalized/cover.png"
                ))
            );
            db.save(
                key,
                1,
                2,
                3,
                4,
                None,
                b"pixels",
                &cover,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            let stored: String = db
                .phase()
                .unwrap()
                .query_row(
                    "SELECT cover_key FROM thumbnails WHERE filename=?1",
                    [key],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(stored, encoded);
            assert_eq!(db.load_one(key).unwrap().unwrap().cover, cover);
            let reader = CatalogDb::open_existing_read_only(temp.path(), library)
                .unwrap()
                .unwrap();
            assert_eq!(reader.load_all().unwrap()[key].cover, cover);
            assert_eq!(reader.load_one(key).unwrap().unwrap().cover, cover);
            assert_eq!(
                reader
                    .load_latest_with_prefix(key)
                    .unwrap()
                    .unwrap()
                    .1
                    .cover,
                cover
            );
        }
        // The other-drive source is external to the catalog and remains absolute even
        // when its original library's shared catalog is reopened under a new drive.
        let moved = CatalogDb::open_existing_read_only(temp.path(), Path::new(r"E:\library"))
            .unwrap()
            .unwrap();
        assert_eq!(
            moved.load_one("other").unwrap().unwrap().cover,
            CoverIdentity::Page("c:/cache/converted.zip::normalized/cover.png".into())
        );
    }

    #[test]
    fn cover_identity_audio_lookup_uses_opened_scope_drive() {
        let temp = tempfile::tempdir().unwrap();
        let scope = AudioArtCatalogScope::new(Path::new(r"E:\music"));
        let key = scope.key_for(&scope.parent.join("song.mp3"));
        let db = CatalogDb::open(temp.path(), &scope.parent).unwrap();
        // Audio's dedicated writer always writes Unrotatable. Exercise its custom
        // SQL reader too, with a drive-relative current row at the shared boundary.
        db.save(
            &key,
            1,
            2,
            3,
            4,
            None,
            b"pixels",
            &CoverIdentity::Page("e:/music/cover.jpg".into()),
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        let AudioArtCached::Pixels(entry) = lookup_audio_art(
            temp.path(),
            &scope,
            &key,
            AudioArtSourceStamp {
                mtime_secs: 1,
                file_size: 2,
            },
            CatalogAccess::for_cache_dir(temp.path()).admit(),
        )
        .unwrap() else {
            panic!("expected current audio row")
        };
        assert_eq!(
            entry.cover,
            CoverIdentity::Page("e:/music/cover.jpg".into())
        );
    }

    #[test]
    fn pdf_layout_migration_rebuilds_development_v1_page_rows_once() {
        let tmp = tempfile::tempdir().unwrap();
        let cache_dir = tmp.path().join("cache");
        let pdf_path = tmp.path().join("book.pdf");
        let db = CatalogDb::open(&cache_dir, &pdf_path).unwrap();
        db.save(
            "page_0000",
            1,
            10,
            327,
            473,
            Some((595_276, 841_890)),
            b"development-v1",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, '1')",
                [PDF_LAYOUT_DIMS_META_KEY],
            )
            .unwrap();
        drop(db);

        let migrated = CatalogDb::open(&cache_dir, &pdf_path).unwrap();
        assert!(migrated.load_all().unwrap().is_empty());
        migrated
            .save_with_layout_dims(
                "page_0000",
                1,
                10,
                327,
                473,
                Some((327, 473)),
                Some((595_276, 841_890)),
                b"fixed",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
        drop(migrated);

        let reopened = CatalogDb::open(&cache_dir, &pdf_path).unwrap();
        assert_eq!(
            reopened.load_all().unwrap()["page_0000"].source_dims,
            Some((327, 473)),
            "the migration marker must preserve regenerated rows on later opens"
        );
        assert_eq!(
            reopened.load_all().unwrap()["page_0000"].layout_dims,
            Some((595_276, 841_890))
        );
    }

    #[test]
    fn pdf_layout_migration_keeps_non_pdf_rows_in_folder_catalogs() {
        let tmp = tempfile::tempdir().unwrap();
        let cache_dir = tmp.path().join("cache");
        let folder = tmp.path().join("photos");
        let db = CatalogDb::open(&cache_dir, &folder).unwrap();
        db.save(
            "image.jpg",
            1,
            10,
            8,
            8,
            Some((4000, 3000)),
            b"image",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "pdfthumb:book.pdf",
            1,
            10,
            8,
            8,
            Some((327, 473)),
            b"legacy-pdf",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute(
                "DELETE FROM meta WHERE key = ?1",
                [PDF_LAYOUT_DIMS_META_KEY],
            )
            .unwrap();
        drop(db);

        let migrated = CatalogDb::open(&cache_dir, &folder).unwrap();
        let rows = migrated.load_all().unwrap();
        assert!(rows.contains_key("image.jpg"));
        assert!(!rows.contains_key("pdfthumb:book.pdf"));
    }

    // -- CatalogDb CRUD --

    #[test]
    fn catalog_save_and_load_all() {
        let db = open_in_memory();
        db.save(
            "test.jpg",
            1000,
            2048,
            256,
            192,
            Some((4000, 3000)),
            b"fake_webp",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();

        let map = db.load_all().unwrap();
        assert_eq!(map.len(), 1);
        let entry = &map["test.jpg"];
        assert_eq!(entry.mtime, 1000);
        assert_eq!(entry.file_size, 2048);
        assert_eq!(entry.jpeg_data, b"fake_webp");
        assert_eq!(entry.source_dims, Some((4000, 3000)));
        assert_eq!(entry.layout_dims, None);
    }

    #[test]
    fn catalog_keeps_pdf_raster_pixels_separate_from_page_layout() {
        let db = open_in_memory();
        db.save_with_layout_dims(
            "page_0000",
            1000,
            2048,
            273,
            416,
            Some((273, 416)),
            Some((468_600, 714_360)),
            b"fake_webp",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();

        let entry = db.load_one("page_0000").unwrap().unwrap();
        assert_eq!(entry.source_dims, Some((273, 416)));
        assert_eq!(entry.layout_dims, Some((468_600, 714_360)));
    }

    /// 一覧を開いた瞬間、リモートはサムネイル worker 12 本から同じカタログを同時に開く。
    /// 2026-08-13 の実害はここで、2 要求が `database is locked` で 1.1ms 失敗し、再要求もされず
    /// 一覧のその 2 枚だけが記号のまま残った。`busy_timeout` は既定 5 秒入っているのに効かない。
    #[test]
    fn opening_one_catalog_from_many_threads_at_once_never_reports_it_locked() {
        let tmp = tempfile::tempdir().unwrap();
        let cache_dir = tmp.path().to_path_buf();
        let folder = tmp.path().join("folder");
        std::fs::create_dir_all(&folder).unwrap();

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(12));
        let mut handles = Vec::new();
        for _ in 0..12 {
            let barrier = std::sync::Arc::clone(&barrier);
            let cache_dir = cache_dir.clone();
            let folder = folder.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                CatalogDb::open(&cache_dir, &folder)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }));
        }
        let failures: Vec<String> = handles
            .into_iter()
            .filter_map(|handle| handle.join().unwrap().err())
            .collect();
        assert!(failures.is_empty(), "{failures:?}");
    }

    #[test]
    fn read_only_legacy_catalog_treats_missing_layout_columns_as_none() {
        let tmp = tempfile::tempdir().unwrap();
        let cache_dir = tmp.path().join("cache");
        let folder = tmp.path().join("photos");
        let db_path = db_path_for(&cache_dir, &folder);
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (
                 filename TEXT NOT NULL PRIMARY KEY,
                 mtime INTEGER NOT NULL,
                 file_size INTEGER NOT NULL,
                 width INTEGER NOT NULL,
                 height INTEGER NOT NULL,
                 thumb_data BLOB NOT NULL,
                 source_width INTEGER,
                 source_height INTEGER
             );
             INSERT INTO thumbnails VALUES
                 ('image.jpg', 1, 10, 8, 8, X'0102', 4000, 3000);",
        )
        .unwrap();
        drop(conn);

        let db = CatalogDb::open_existing_read_only(&cache_dir, &folder)
            .unwrap()
            .unwrap();
        let all = db.load_all().unwrap();
        assert_eq!(all["image.jpg"].source_dims, Some((4000, 3000)));
        assert_eq!(all["image.jpg"].layout_dims, None);
        assert_eq!(all["image.jpg"].cover, CoverIdentity::Legacy);
        assert_eq!(db.load_one("image.jpg").unwrap().unwrap().layout_dims, None);
        assert_eq!(
            db.load_one("image.jpg").unwrap().unwrap().cover,
            CoverIdentity::Legacy
        );
        assert_eq!(
            db.load_latest_with_prefix("image")
                .unwrap()
                .unwrap()
                .1
                .layout_dims,
            None
        );
        assert_eq!(
            db.load_latest_with_prefix("image")
                .unwrap()
                .unwrap()
                .1
                .cover,
            CoverIdentity::Legacy
        );
        assert!(!thumbnail_column_exists(&db.phase().unwrap(), "cover_key").unwrap());
    }

    #[test]
    fn catalog_save_overwrites() {
        let db = open_in_memory();
        db.save(
            "img.jpg",
            100,
            500,
            128,
            96,
            None,
            b"data1",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "img.jpg",
            200,
            600,
            128,
            96,
            None,
            b"data2",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();

        let map = db.load_all().unwrap();
        assert_eq!(map.len(), 1);
        assert_eq!(map["img.jpg"].mtime, 200);
        assert_eq!(map["img.jpg"].jpeg_data, b"data2");
    }

    #[test]
    fn catalog_source_dims_none() {
        let db = open_in_memory();
        db.save(
            "no_dims.jpg",
            100,
            500,
            128,
            96,
            None,
            b"data",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();

        let map = db.load_all().unwrap();
        assert_eq!(map["no_dims.jpg"].source_dims, None);
    }

    #[test]
    fn source_dims_query_separates_a_missing_row_from_a_row_without_dimensions() {
        // Callers use the difference to decide whether reading a thumbnail is worth it:
        // a missing row has nothing to recover, an empty one predates the columns.
        let db = open_in_memory();
        db.save(
            "wide.jpg",
            1,
            10,
            128,
            96,
            Some((4000, 3000)),
            b"thumb",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "legacy.jpg",
            2,
            20,
            128,
            96,
            None,
            b"thumb",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();

        let dims = db.load_source_dims().unwrap();
        assert_eq!(dims.get("wide.jpg"), Some(&Some((4000, 3000))));
        assert_eq!(dims.get("legacy.jpg"), Some(&None));
        assert_eq!(dims.get("absent.jpg"), None);
        assert_eq!(dims.len(), 2);
    }

    #[test]
    fn source_dims_query_agrees_with_the_full_load_it_replaces() {
        let db = open_in_memory();
        db.save(
            "a.jpg",
            1,
            10,
            128,
            96,
            Some((1200, 1800)),
            b"a",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "b.jpg",
            2,
            20,
            128,
            96,
            Some((1800, 1200)),
            b"b",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "c.jpg",
            3,
            30,
            128,
            96,
            None,
            b"c",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();

        let full = db.load_all().unwrap();
        let dims = db.load_source_dims().unwrap();
        assert_eq!(full.len(), dims.len());
        for (filename, entry) in &full {
            assert_eq!(dims.get(filename), Some(&entry.source_dims), "{filename}");
        }
    }

    #[test]
    fn page_dims_preserves_old_webp_and_returns_new_dimensions() {
        let db = open_in_memory();
        db.save(
            "page_0000",
            1,
            10,
            8,
            12,
            Some((800, 1200)),
            b"old_webp",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save_page_dims(
            "page_0000",
            2,
            20,
            Some((1600, 900)),
            Some((800_000, 450_000)),
        )
        .unwrap();
        let webp = db.load_one("page_0000").unwrap().unwrap();
        assert_eq!((webp.mtime, webp.file_size), (1, 10));
        assert_eq!(webp.jpeg_data, b"old_webp");
        assert_eq!(webp.source_dims, Some((800, 1200)));
        assert_eq!(db.load_all().unwrap().len(), 1);
        assert_eq!(
            db.load_source_dims().unwrap()["page_0000"],
            Some((1600, 900))
        );
        let stored: (i64, i64, u32, u32) = db.conn.lock().unwrap().query_row(
            "SELECT mtime, file_size, layout_width, layout_height FROM page_dims WHERE filename='page_0000'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        ).unwrap();
        assert_eq!(stored, (2, 20, 800_000, 450_000));
    }

    #[test]
    fn page_dims_updates_legacy_null_dimensions_without_replacing_webp() {
        let db = open_in_memory();
        db.save(
            "page.jpg",
            1,
            10,
            8,
            12,
            None,
            b"legacy_webp",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save_page_dims("page.jpg", 1, 10, Some((1200, 800)), None)
            .unwrap();
        assert_eq!(
            db.load_source_dims().unwrap()["page.jpg"],
            Some((1200, 800))
        );
        assert_eq!(
            db.load_source_dims_matching(1, 10).unwrap()["page.jpg"],
            Some((1200, 800))
        );
        let webp = db.load_one("page.jpg").unwrap().unwrap();
        assert_eq!(webp.jpeg_data, b"legacy_webp");
        assert_eq!(webp.source_dims, None);
    }

    #[test]
    fn page_dims_matching_filters_each_epub_generation_before_merging() {
        let db = open_in_memory();
        db.save(
            "page_0000",
            1,
            10,
            8,
            12,
            Some((800, 1200)),
            b"old",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save_page_dims("page_0000", 2, 20, Some((1600, 900)), None)
            .unwrap();
        db.save_page_dims("page_0001", 2, 20, Some((900, 1600)), None)
            .unwrap();
        let old = db.load_source_dims_matching(1, 10).unwrap();
        assert_eq!(old.len(), 1);
        assert_eq!(old["page_0000"], Some((800, 1200)));
        let new = db.load_source_dims_matching(2, 20).unwrap();
        assert_eq!(new.len(), 2);
        assert_eq!(new["page_0000"], Some((1600, 900)));
        assert_eq!(new["page_0001"], Some((900, 1600)));
        assert!(db.load_source_dims_matching(1, 20).unwrap().is_empty());
        assert!(db.load_source_dims_matching(2, 10).unwrap().is_empty());
        // No WebP is synthesized for dimensions-only pages.
        assert!(db.load_one("page_0001").unwrap().is_none());
    }

    #[test]
    fn webp_save_entry_points_replace_page_dims_atomically() {
        let db = open_in_memory();
        let bytes = encode_thumb_webp(&image::DynamicImage::new_rgb8(2, 3), 3, 80.0)
            .unwrap()
            .0;
        let keys = [
            "save",
            "layout",
            "bytes",
            "bytes_layout",
            "auto",
            "seed",
            "pin",
        ];
        for key in keys {
            db.save_page_dims(key, 1, 10, Some((900, 1600)), None)
                .unwrap();
        }
        db.save(
            "save",
            2,
            20,
            2,
            3,
            Some((1600, 900)),
            &bytes,
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save_with_layout_dims(
            "layout",
            2,
            20,
            2,
            3,
            Some((1600, 900)),
            Some((160_000, 90_000)),
            &bytes,
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        assert!(
            db.save_thumb_bytes(
                "bytes",
                2,
                20,
                Some((1600, 900)),
                &bytes,
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic
            )
            .unwrap()
        );
        assert!(
            db.save_thumb_bytes_with_layout_dims(
                "bytes_layout",
                2,
                20,
                Some((1600, 900)),
                None,
                &bytes,
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic
            )
            .unwrap()
        );
        assert!(
            db.save_auto_folder_bytes(
                "auto",
                2,
                20,
                Some((1600, 900)),
                None,
                &bytes,
                None,
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic
            )
            .unwrap()
        );
        assert!(
            db.save_seeded_folder_bytes(
                "seed",
                2,
                20,
                Some((1600, 900)),
                &bytes,
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic
            )
            .unwrap()
        );
        let entry = CacheEntry {
            mtime: 2,
            file_size: 20,
            jpeg_data: bytes,
            cover: CoverIdentity::Legacy,
            auto_material: AutoMaterial::NotAutomatic,
            source_dims: None,
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
        };
        assert!(
            db.commit_pin_materializations(&[], &[("pin".into(), entry)], &AtomicBool::new(false))
                .unwrap()
        );
        assert_eq!(
            db.conn
                .lock()
                .unwrap()
                .query_row("SELECT count(*) FROM page_dims", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        for key in keys {
            let dims = db.load_source_dims().unwrap();
            assert_eq!(
                dims[key],
                if key == "pin" {
                    None
                } else {
                    Some((1600, 900))
                },
                "{key}"
            );
        }

        db.save_page_dims("save", 3, 30, Some((100, 200)), None)
            .unwrap();
        db.conn.lock().unwrap().execute_batch("CREATE TRIGGER reject_dims_delete BEFORE DELETE ON page_dims BEGIN SELECT RAISE(ABORT, 'reject deletion'); END;").unwrap();
        assert!(
            db.save(
                "save",
                4,
                40,
                1,
                1,
                Some((1, 1)),
                b"rejected",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic
            )
            .is_err()
        );
        assert_eq!(db.load_one("save").unwrap().unwrap().mtime, 2);
        assert_eq!(db.load_source_dims().unwrap()["save"], Some((100, 200)));
    }

    #[test]
    fn audio_art_webp_insert_also_replaces_same_key_page_dims() {
        let temp = tempfile::tempdir().unwrap();
        let scope = AudioArtCatalogScope::new(&temp.path().join("music"));
        let key = scope.key_for(&scope.parent.join("song.mp3"));
        let db = CatalogDb::open(temp.path(), &scope.parent).unwrap();
        db.save_page_dims(&key, 1, 10, Some((1, 2)), None).unwrap();
        let entry = CacheEntry {
            mtime: 2,
            file_size: 20,
            jpeg_data: encode_thumb_webp(&image::DynamicImage::new_rgb8(2, 3), 3, 80.0)
                .unwrap()
                .0,
            source_dims: Some((2, 3)),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
            cover: CoverIdentity::Legacy,
            auto_material: AutoMaterial::NotAutomatic,
        };
        assert!(
            save_audio_art_pixels(
                temp.path(),
                &scope,
                &key,
                &entry,
                CatalogAccess::for_cache_dir(temp.path()).admit(),
                &AtomicBool::new(false)
            )
            .unwrap()
        );
        assert_eq!(
            db.conn
                .lock()
                .unwrap()
                .query_row("SELECT count(*) FROM page_dims", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn page_dims_read_only_and_collection_readers_allow_missing_table() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("pages");
        for with_page_dims in [true, false] {
            let db = CatalogDb::open(temp.path(), &folder).unwrap();
            db.save(
                "page_0000",
                1,
                10,
                1,
                1,
                Some((800, 1200)),
                b"old",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            db.save_page_dims("page_0000", 2, 20, Some((1600, 900)), None)
                .unwrap();
            if !with_page_dims {
                db.conn
                    .lock()
                    .unwrap()
                    .execute_batch(
                        "DROP TRIGGER thumbnail_replaces_page_dims; DROP TABLE page_dims;",
                    )
                    .unwrap();
            }
            drop(db);
            let access = CatalogWork::capture(temp.path());
            let ordinary = CatalogDb::open_existing_read_only(temp.path(), &folder)
                .unwrap()
                .unwrap();
            let collection = access
                .open_existing_collection_parent(&folder)
                .unwrap()
                .unwrap();
            for reader in [&ordinary, &collection] {
                assert!(reader.is_read_only());
                let expected = if with_page_dims {
                    Some((1600, 900))
                } else {
                    Some((800, 1200))
                };
                assert_eq!(reader.load_source_dims().unwrap()["page_0000"], expected);
                assert_eq!(
                    reader.load_source_dims_matching(1, 10).unwrap()["page_0000"],
                    Some((800, 1200))
                );
                assert_eq!(
                    reader
                        .load_source_dims_matching(2, 20)
                        .unwrap()
                        .contains_key("page_0000"),
                    with_page_dims
                );
                let has_table: bool = reader
                    .conn
                    .lock()
                    .unwrap()
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='page_dims')",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(has_table, with_page_dims);
            }
        }
    }

    #[test]
    fn page_dims_delete_missing_preserves_present_keys_and_webp() {
        let db = open_in_memory();
        db.save(
            "keep",
            1,
            10,
            1,
            1,
            Some((800, 1200)),
            b"old",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        for key in ["keep", "dims_only", "remove"] {
            db.save_page_dims(key, 2, 20, Some((1600, 900)), None)
                .unwrap();
        }
        db.delete_missing(&HashSet::from(["keep".into(), "dims_only".into()]))
            .unwrap();
        let dims = db.load_source_dims().unwrap();
        assert_eq!(dims.len(), 2);
        assert_eq!(dims["keep"], Some((1600, 900)));
        assert_eq!(dims["dims_only"], Some((1600, 900)));
        assert_eq!(db.load_one("keep").unwrap().unwrap().jpeg_data, b"old");
        db.delete_missing(&HashSet::new()).unwrap();
        assert!(db.load_source_dims().unwrap().is_empty());
    }

    #[test]
    fn catalog_delete_missing() {
        let db = open_in_memory();
        db.save(
            "keep.jpg",
            100,
            500,
            128,
            96,
            None,
            b"a",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "remove.jpg",
            200,
            600,
            128,
            96,
            None,
            b"b",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "also_remove.jpg",
            300,
            700,
            128,
            96,
            None,
            b"c",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();

        let existing: HashSet<String> = ["keep.jpg".to_string()].into_iter().collect();
        db.delete_missing(&existing).unwrap();

        let map = db.load_all().unwrap();
        assert_eq!(map.len(), 1);
        assert!(map.contains_key("keep.jpg"));
    }

    #[test]
    fn catalog_delete_missing_retains_epub_pin_generations_in_both_tables() {
        let db = open_in_memory();
        let pending = "folderthumb:auto-v2:numeric:d3:child#pin:pdfpage|book.epub|-|2|generation-pending|generation-pending";
        let first = format!("{pending}|generation:17:4096");
        let second = format!("{pending}|generation:18:8192");
        let changed_pin = first.replace("|-|2|", "|-|3|");
        let zip_stem = "zipdir:dir/#pin:pdfpage|literal|generation-pending|generation-pending";
        let zip_mimic = format!("{zip_stem}|generation:17:4096");
        let audio = "audioart:scope:v1:album.mp3";
        for key in [
            first.as_str(),
            second.as_str(),
            changed_pin.as_str(),
            zip_mimic.as_str(),
            "sibling.jpg",
            audio,
        ] {
            db.save(
                key,
                1,
                2,
                8,
                12,
                Some((800, 1200)),
                b"opaque pixels",
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
            db.save_page_dims(key, 1, 2, Some((1600, 2400)), None)
                .unwrap();
        }
        db.delete_missing(&HashSet::from([
            pending.into(),
            zip_stem.into(),
            "sibling.jpg".into(),
        ]))
        .unwrap();
        for table in ["thumbnails", "page_dims"] {
            let names = |db: &CatalogDb| -> HashSet<String> {
                let conn = db.conn.lock().unwrap();
                let mut stmt = conn
                    .prepare(&format!("SELECT filename FROM {table}"))
                    .unwrap();
                let names = stmt
                    .query_map([], |row| row.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect();
                names
            };
            assert_eq!(
                names(&db),
                HashSet::from([
                    first.clone(),
                    second.clone(),
                    "sibling.jpg".into(),
                    audio.into()
                ]),
                "{table} must use the same retention rule and leave audio scope alone"
            );
        }
        db.delete_missing(&HashSet::new()).unwrap();
        for table in ["thumbnails", "page_dims"] {
            let count: i64 = db
                .conn
                .lock()
                .unwrap()
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(
                count, 1,
                "empty inventory must leave only audio-art in {table}"
            );
        }
    }

    #[test]
    fn retained_epub_pin_generations_still_require_exact_lookup_and_stamp() {
        let db = open_in_memory();
        let pending = "pdfthumb:book.epub#pin:pdfpage||-|2|generation-pending|generation-pending";
        let first = format!("{pending}|generation:17:4096");
        let second = format!("{pending}|generation:18:8192");
        for (key, mtime, size, pixels) in [
            (&first, 17, 4096, b"first".as_slice()),
            (&second, 18, 8192, b"second".as_slice()),
        ] {
            db.save(
                key,
                mtime,
                size,
                8,
                12,
                Some((800, 1200)),
                pixels,
                &CoverIdentity::Legacy,
                AutoMaterial::NotAutomatic,
            )
            .unwrap();
        }
        db.delete_missing(&HashSet::from([pending.into()])).unwrap();
        assert_eq!(db.load_one(&first).unwrap().unwrap().jpeg_data, b"first");
        assert_eq!(db.load_one(&second).unwrap().unwrap().jpeg_data, b"second");
        assert!(db.load_one(pending).unwrap().is_none());
        assert!(
            db.load_one(&format!("{pending}|generation:19:16384"))
                .unwrap()
                .is_none()
        );
        let first_dims = db.load_source_dims_matching(17, 4096).unwrap();
        assert!(first_dims.contains_key(&first));
        assert!(!first_dims.contains_key(&second));
        assert!(db.load_source_dims_matching(17, 8192).unwrap().is_empty());
    }

    #[test]
    fn catalog_delete_one_removes_only_target() {
        let db = open_in_memory();
        db.save(
            "a.jpg",
            1,
            10,
            8,
            8,
            None,
            b"a",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "b.jpg",
            1,
            10,
            8,
            8,
            None,
            b"b",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.delete_one("a.jpg").unwrap();
        let map = db.load_all().unwrap();
        assert_eq!(map.len(), 1);
        assert!(map.contains_key("b.jpg"));
        assert!(!map.contains_key("a.jpg"));
        // 二度目の delete (存在しないキー) もエラーにしない
        db.delete_one("a.jpg").unwrap();
        db.delete_one("never_existed.jpg").unwrap();
    }

    #[test]
    fn catalog_load_latest_with_prefix_picks_newest_matching_pin_entry() {
        let db = open_in_memory();
        db.save(
            "folderthumb:child",
            10,
            1,
            8,
            8,
            None,
            b"base",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "folderthumb:child#pin:image|cover|-|-|20|2",
            20,
            2,
            8,
            8,
            None,
            b"pin",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        db.save(
            "folderthumb:child-other",
            99,
            9,
            8,
            8,
            None,
            b"other",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();

        let (filename, entry) = db
            .load_latest_with_prefix("folderthumb:child#pin:")
            .unwrap()
            .expect("narrow prefix hit");
        assert_eq!(filename, "folderthumb:child#pin:image|cover|-|-|20|2");
        assert_eq!(entry.jpeg_data, b"pin");
        assert!(db.load_latest_with_prefix("missing:").unwrap().is_none());
    }

    #[test]
    fn catalog_column_migration_runs_once_and_is_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (
                filename TEXT NOT NULL PRIMARY KEY,
                mtime INTEGER NOT NULL,
                file_size INTEGER NOT NULL,
                width INTEGER NOT NULL,
                height INTEGER NOT NULL,
                thumb_data BLOB NOT NULL
            );",
        )
        .unwrap();

        init_schema(&conn).unwrap();
        init_schema(&conn).unwrap();
        let migrated: i64 = conn
            .query_row(
                "SELECT count(*) FROM pragma_table_info('thumbnails')
                 WHERE name IN ('source_width', 'source_height')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(migrated, 2);
    }

    #[test]
    fn catalog_version_mismatch_clears() {
        // 1) DB を作成してデータを保存
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO thumbnails (filename, mtime, file_size, width, height, thumb_data) \
             VALUES ('old.jpg', 1, 1, 1, 1, X'00')",
            [],
        )
        .unwrap();
        // データが存在することを確認
        let count: i64 = conn
            .query_row("SELECT count(*) FROM thumbnails", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);

        // 2) バージョンを不正な値に書き換え
        conn.execute(
            "UPDATE meta SET value = 'old_version' WHERE key = 'version'",
            [],
        )
        .unwrap();

        // 3) init_schema を再度呼ぶとバージョン不一致で全削除されるはず
        init_schema(&conn).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM thumbnails", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    fn write_video_meta_source(path: &Path, mtime: i64, size: i64) {
        std::fs::write(path, vec![0; size as usize]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new().set_modified(
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime as u64),
                ),
            )
            .unwrap();
        assert_eq!(media_source_identity(path), Some((mtime, size)));
    }

    #[test]
    fn video_meta_stalled_source_stat_does_not_block_catalog_or_ui_pin_writes() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("movie.mp4");
        let cache = temp.path().join("cache");
        let writer = CatalogDb::open(&cache, temp.path()).unwrap();
        let ui = CatalogDb::open(&cache, temp.path()).unwrap();
        let pin_key = "folderthumb:auto-v3:numeric:d3:child#pin:video";
        ui.save(
            pin_key,
            1,
            2,
            1,
            1,
            None,
            b"pin",
            &CoverIdentity::Legacy,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
        ui.conn
            .lock()
            .unwrap()
            .busy_timeout(std::time::Duration::ZERO)
            .unwrap();
        write_video_meta_source(&source, 100, 2048);
        let cancel = AtomicBool::new(false);
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel();
        let (mutex_available, pin_write, saved) = std::thread::scope(|scope| {
            let writer_ref = &writer;
            let source_ref = &source;
            let cancel_ref = &cancel;
            let worker = scope.spawn(move || {
                writer_ref.set_video_meta_with_source_check(
                    "movie.mp4",
                    100,
                    2048,
                    &VideoMeta::Unreadable,
                    cancel_ref,
                    || {
                        entered_tx.send(()).unwrap();
                        resume_rx
                            .recv_timeout(std::time::Duration::from_secs(10))
                            .unwrap();
                        media_source_identity(source_ref)
                    },
                )
            });
            entered_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            let mutex_available = writer.conn.try_lock().is_ok();
            // This is the same write used by UI metadata pin refresh. A zero
            // busy timeout makes holding an IMMEDIATE lock fail deterministically.
            let pin_write = ui.delete_one(pin_key);
            resume_tx.send(()).unwrap();
            (mutex_available, pin_write, worker.join().unwrap())
        });
        assert!(mutex_available, "source stat held the catalog mutex");
        pin_write.expect("source stat held a SQLite write lock against the UI");
        assert!(saved.unwrap());
        assert_eq!(
            ui.get_video_meta("movie.mp4", 100, 2048).unwrap(),
            Some(VideoMeta::Unreadable)
        );
    }

    #[test]
    fn video_meta_cancel_before_or_during_source_stat_prevents_writes() {
        let db = open_in_memory();
        let cancel = AtomicBool::new(true);
        let mut stat_called = false;
        assert!(
            !db.set_video_meta_with_source_check(
                "movie.mp4",
                100,
                2048,
                &VideoMeta::Unreadable,
                &cancel,
                || {
                    stat_called = true;
                    Some((100, 2048))
                },
            )
            .unwrap()
        );
        assert!(!stat_called, "already canceled work must not start a stat");

        cancel.store(false, Ordering::Relaxed);
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel();
        let saved = std::thread::scope(|scope| {
            let db_ref = &db;
            let cancel_ref = &cancel;
            let worker = scope.spawn(move || {
                db_ref.set_video_meta_with_source_check(
                    "movie.mp4",
                    100,
                    2048,
                    &VideoMeta::Unreadable,
                    cancel_ref,
                    || {
                        entered_tx.send(()).unwrap();
                        resume_rx
                            .recv_timeout(std::time::Duration::from_secs(10))
                            .unwrap();
                        Some((100, 2048))
                    },
                )
            });
            entered_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            cancel.store(true, Ordering::Relaxed);
            resume_tx.send(()).unwrap();
            worker.join().unwrap()
        });
        assert!(!saved.unwrap());
        assert_eq!(db.get_video_meta("movie.mp4", 100, 2048).unwrap(), None);
    }

    #[test]
    fn video_meta_source_change_after_stat_makes_delayed_row_a_current_identity_miss() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("movie.mp4");
        let cache = temp.path().join("cache");
        let old_worker = CatalogDb::open(&cache, temp.path()).unwrap();
        let new_worker = CatalogDb::open(&cache, temp.path()).unwrap();
        write_video_meta_source(&source, 100, 2048);
        let cancel = AtomicBool::new(false);
        let (checked_tx, checked_rx) = std::sync::mpsc::channel();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel();
        let current = VideoMeta::Read {
            duration_secs: Some(42.0),
            dims: Some((1280, 720)),
            codec: Some("h264".into()),
        };
        let (new_saved, old_saved) = std::thread::scope(|scope| {
            let old_ref = &old_worker;
            let source_ref = &source;
            let cancel_ref = &cancel;
            let worker = scope.spawn(move || {
                old_ref.set_video_meta_with_source_check(
                    "movie.mp4",
                    100,
                    2048,
                    &VideoMeta::Unreadable,
                    cancel_ref,
                    || {
                        let identity = media_source_identity(source_ref);
                        checked_tx.send(()).unwrap();
                        resume_rx
                            .recv_timeout(std::time::Duration::from_secs(10))
                            .unwrap();
                        identity
                    },
                )
            });
            checked_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            write_video_meta_source(&source, 50, 4096);
            let new_saved =
                new_worker.set_video_meta(&source, "movie.mp4", 50, 4096, &current, &cancel);
            resume_tx.send(()).unwrap();
            (new_saved, worker.join().unwrap())
        });
        assert!(new_saved.unwrap());
        assert!(old_saved.unwrap());
        assert_eq!(media_source_identity(&source), Some((50, 4096)));
        assert_eq!(
            new_worker.get_video_meta("movie.mp4", 50, 4096).unwrap(),
            None
        );
        assert_eq!(
            old_worker.get_video_meta("movie.mp4", 100, 2048).unwrap(),
            Some(VideoMeta::Unreadable)
        );
    }

    #[test]
    fn video_meta_changed_source_is_rejected_in_both_completion_orders() {
        // A file identity is not ordered by mtime: replacements can be backdated
        // or keep the same timestamp while changing size.
        for new_identity in [(200, 4096), (50, 4096), (100, 4096)] {
            for old_finishes_first in [false, true] {
                let temp = tempfile::TempDir::new().unwrap();
                let source = temp.path().join("movie.mp4");
                let cache = temp.path().join("cache");
                let old_worker = CatalogDb::open(&cache, temp.path()).unwrap();
                let new_worker = CatalogDb::open(&cache, temp.path()).unwrap();
                write_video_meta_source(&source, 100, 2048);
                // Both workers captured their identities before completing;
                // either completion order must reject the obsolete result.
                write_video_meta_source(&source, new_identity.0, new_identity.1);
                if old_finishes_first {
                    assert!(
                        !old_worker
                            .set_video_meta(
                                &source,
                                "movie.mp4",
                                100,
                                2048,
                                &VideoMeta::Unreadable,
                                &AtomicBool::new(false)
                            )
                            .unwrap()
                    );
                }
                let current = VideoMeta::Read {
                    duration_secs: Some(42.0),
                    dims: Some((1280, 720)),
                    codec: Some("h264".into()),
                };
                assert!(
                    new_worker
                        .set_video_meta(
                            &source,
                            "movie.mp4",
                            new_identity.0,
                            new_identity.1,
                            &current,
                            &AtomicBool::new(false),
                        )
                        .unwrap()
                );
                if !old_finishes_first {
                    assert!(
                        !old_worker
                            .set_video_meta(
                                &source,
                                "movie.mp4",
                                100,
                                2048,
                                &VideoMeta::Unreadable,
                                &AtomicBool::new(false)
                            )
                            .unwrap()
                    );
                }
                assert_eq!(
                    old_worker
                        .get_video_meta("movie.mp4", new_identity.0, new_identity.1)
                        .unwrap(),
                    Some(current)
                );
                assert_eq!(
                    new_worker.get_video_meta("movie.mp4", 100, 2048).unwrap(),
                    None
                );
            }
        }
    }

    #[test]
    fn video_meta_publication_rejects_missing_source_and_accepts_known_zero_size() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("empty.mp4");
        let db = open_in_memory();
        assert!(
            !db.set_video_meta(
                &source,
                "empty.mp4",
                0,
                0,
                &VideoMeta::Unreadable,
                &AtomicBool::new(false)
            )
            .unwrap()
        );
        write_video_meta_source(&source, 0, 0);
        assert!(
            db.set_video_meta(
                &source,
                "empty.mp4",
                0,
                0,
                &VideoMeta::Unreadable,
                &AtomicBool::new(false)
            )
            .unwrap()
        );
        assert_eq!(
            db.get_video_meta("empty.mp4", 0, 0).unwrap(),
            Some(VideoMeta::Unreadable)
        );
    }

    #[test]
    fn video_meta_roundtrip_identity_and_negative_cache() {
        let db = open_in_memory();
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("movie.mp4");
        write_video_meta_source(&source, 100, 2048);
        let value = VideoMeta::Read {
            duration_secs: Some(123.456789),
            dims: Some((1920, 1080)),
            codec: Some("h264".into()),
        };
        assert!(
            db.set_video_meta(
                &source,
                "movie.mp4",
                100,
                2048,
                &value,
                &AtomicBool::new(false)
            )
            .unwrap()
        );
        assert_eq!(
            db.get_video_meta("movie.mp4", 100, 2048).unwrap(),
            Some(value)
        );
        assert_eq!(db.get_video_meta("movie.mp4", 101, 2048).unwrap(), None);
        assert_eq!(db.get_video_meta("movie.mp4", 100, 4096).unwrap(), None);
        write_video_meta_source(&source, 101, 4096);
        assert!(
            db.set_video_meta(
                &source,
                "movie.mp4",
                101,
                4096,
                &VideoMeta::Unreadable,
                &AtomicBool::new(false)
            )
            .unwrap()
        );
        assert_eq!(
            db.get_video_meta("movie.mp4", 101, 4096).unwrap(),
            Some(VideoMeta::Unreadable)
        );
        assert_eq!(db.get_video_meta("movie.mp4", 102, 4096).unwrap(), None);
        assert_eq!(db.get_video_meta("movie.mp4", 101, 4097).unwrap(), None);
        let conn = db.conn.lock().unwrap();
        let values: (Option<f64>, Option<u32>, Option<u32>, Option<String>) = conn.query_row(
            "SELECT duration_secs, width, height, codec FROM video_meta WHERE filename='movie.mp4'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).unwrap();
        assert_eq!(values, (None, None, None, None));
    }

    #[test]
    fn video_meta_audio_preserves_null_dimensions_and_unknown_duration() {
        let db = open_in_memory();
        let temp = tempfile::TempDir::new().unwrap();
        for (name, duration_secs) in [("music.flac", Some(65.25)), ("stream.mp3", None)] {
            let value = VideoMeta::Read {
                duration_secs,
                dims: None,
                codec: Some("flac".into()),
            };
            let source = temp.path().join(name);
            write_video_meta_source(&source, 100, 1024);
            assert!(
                db.set_video_meta(&source, name, 100, 1024, &value, &AtomicBool::new(false))
                    .unwrap()
            );
            assert_eq!(db.get_video_meta(name, 100, 1024).unwrap(), Some(value));
            let dims: (Option<u32>, Option<u32>) = db
                .conn
                .lock()
                .unwrap()
                .query_row(
                    "SELECT width, height FROM video_meta WHERE filename=?1",
                    [name],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(dims, (None, None));
        }
    }

    #[test]
    fn media_tags_additive_schema_preserves_existing_rows() {
        let db = open_in_memory();
        db.set_pdf_meta("book.pdf", 1, 2, 3, false).unwrap();
        let conn = db.conn.lock().unwrap();
        conn.execute("INSERT INTO video_meta(filename,mtime,file_size,readable,codec) VALUES ('a.mp4',1,2,1,'h264')", []).unwrap();
        conn.execute("DROP TABLE media_tags", []).unwrap();
        init_schema(&conn).unwrap();
        drop(conn);
        assert_eq!(db.get_pdf_meta("book.pdf", 1, 2).unwrap(), Some((3, false)));
        assert_eq!(
            db.get_video_meta("a.mp4", 1, 2).unwrap(),
            Some(VideoMeta::Read {
                duration_secs: None,
                dims: None,
                codec: Some("h264".into())
            })
        );
        assert!(
            db.get_media_tags(Path::new(r"C:\x\a.mp4"), 1, 2, 1)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn media_tags_roundtrip_exact_identity_version_and_drive() {
        let db = open_in_memory();
        let cancel = AtomicBool::new(false);
        let c = Path::new(r"C:\x\a.mp4");
        let d = Path::new(r"D:\x\a.mp4");
        let value = MediaTagsCache {
            readable: true,
            payload: Some("c-value".into()),
        };
        assert!(
            db.set_media_tags_with_source_check(c, 1, 2, 1, &value, &cancel, || Some((1, 2)))
                .unwrap()
        );
        let other = MediaTagsCache {
            readable: true,
            payload: Some("d-value".into()),
        };
        assert!(
            db.set_media_tags_with_source_check(d, 1, 2, 1, &other, &cancel, || Some((1, 2)))
                .unwrap()
        );
        assert_eq!(db.get_media_tags(c, 1, 2, 1).unwrap(), Some(value));
        assert_eq!(db.get_media_tags(d, 1, 2, 1).unwrap(), Some(other));
        for (mtime, size, version) in [(2, 2, 1), (1, 3, 1), (1, 2, 2)] {
            assert!(
                db.get_media_tags(c, mtime, size, version)
                    .unwrap()
                    .is_none()
            );
        }
        db.delete_missing(&HashSet::new()).unwrap();
        assert!(db.get_media_tags(c, 1, 2, 1).unwrap().is_some());
        let negative = MediaTagsCache {
            readable: false,
            payload: Some("must not persist".into()),
        };
        db.set_media_tags_with_source_check(c, 1, 2, 1, &negative, &cancel, || Some((1, 2)))
            .unwrap();
        assert_eq!(
            db.get_media_tags(c, 1, 2, 1).unwrap(),
            Some(MediaTagsCache {
                readable: false,
                payload: None
            })
        );
    }

    #[test]
    fn media_tags_cancel_or_source_change_prevents_writes() {
        let db = open_in_memory();
        let source = Path::new(r"C:\x\a.mp4");
        let value = MediaTagsCache {
            readable: true,
            payload: Some("value".into()),
        };
        let cancel = AtomicBool::new(true);
        assert!(
            !db.set_media_tags_with_source_check(source, 1, 2, 1, &value, &cancel, || panic!(
                "stat after cancellation"
            ))
            .unwrap()
        );
        cancel.store(false, Ordering::Relaxed);
        assert!(
            !db.set_media_tags_with_source_check(source, 1, 2, 1, &value, &cancel, || Some((2, 2)))
                .unwrap()
        );
        assert!(
            !db.set_media_tags_with_source_check(source, 1, 2, 1, &value, &cancel, || {
                cancel.store(true, Ordering::Relaxed);
                Some((1, 2))
            })
            .unwrap()
        );
        assert!(db.get_media_tags(source, 1, 2, 1).unwrap().is_none());
    }

    #[test]
    fn media_tags_deadline_during_stat_is_not_saved_and_stat_holds_no_catalog_lock() {
        let db = open_in_memory();
        let source = Path::new(r"C:\x\a.mp4");
        let value = MediaTagsCache {
            readable: true,
            payload: Some("value".into()),
        };
        let expired = std::cell::Cell::new(false);
        assert!(
            !db.set_media_tags_with_checks(source, 1, 2, 1, &value, &|| expired.get(), || {
                assert!(
                    db.conn.state.try_lock().is_ok(),
                    "source stat must not hold catalog mutex"
                );
                expired.set(true);
                Some((1, 2))
            })
            .unwrap()
        );
        assert!(db.get_media_tags(source, 1, 2, 1).unwrap().is_none());
    }

    #[test]
    fn media_tags_and_video_deadline_before_commit_roll_back_sql() {
        let db = open_in_memory();
        let source = Path::new(r"C:\x\a.mp4");
        let value = MediaTagsCache {
            readable: true,
            payload: Some("value".into()),
        };
        let checks = std::cell::Cell::new(0);
        assert!(
            !db.set_media_tags_with_checks(
                source,
                1,
                2,
                1,
                &value,
                &|| {
                    checks.set(checks.get() + 1);
                    checks.get() == 5
                },
                || Some((1, 2))
            )
            .unwrap()
        );
        assert!(db.get_media_tags(source, 1, 2, 1).unwrap().is_none());
        checks.set(0);
        assert!(
            !db.set_video_meta_with_checks(
                "a.mp4",
                1,
                2,
                &VideoMeta::Unreadable,
                &|| {
                    checks.set(checks.get() + 1);
                    checks.get() == 5
                },
                || Some((1, 2))
            )
            .unwrap()
        );
        assert!(db.get_video_meta("a.mp4", 1, 2).unwrap().is_none());
    }

    #[test]
    fn media_tags_folder_delete_preserves_other_drive_and_nested_rows_and_db() {
        let temp = tempfile::tempdir().unwrap();
        let parent = Path::new(r"C:\映像\movies");
        let db = CatalogDb::open(temp.path(), parent).unwrap();
        let cancel = AtomicBool::new(false);
        let value = MediaTagsCache {
            readable: true,
            payload: Some("{}".into()),
        };
        for path in [
            r"C:\映像\movies\a.mp4",
            r"D:\映像\movies\a.mp4",
            r"C:\映像\movies\child\a.mp4",
        ] {
            db.set_media_tags_with_source_check(Path::new(path), 1, 2, 1, &value, &cancel, || {
                Some((1, 2))
            })
            .unwrap();
        }
        let db_path = db_path_for(temp.path(), parent);
        drop(db);
        delete_legacy_folder_cache_under_delete(temp.path(), parent).unwrap();
        assert!(
            db_path.exists(),
            "other-drive-only metadata must retain catalog"
        );
        let conn = Connection::open(&db_path).unwrap();
        let keys: Vec<String> = conn
            .prepare("SELECT source_key FROM media_tags ORDER BY source_key")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            keys,
            vec!["c:/映像/movies/child/a.mp4", "d:/映像/movies/a.mp4"]
        );
        conn.execute("DELETE FROM media_tags WHERE source_key LIKE 'c:%'", [])
            .unwrap();
        drop(conn);
        delete_legacy_folder_cache_under_delete(temp.path(), parent).unwrap();
        assert!(db_path.exists(), "only another drive remains");
    }

    #[test]
    fn media_tags_retired_admission_cannot_publish_or_open_new_catalog() {
        let temp = tempfile::tempdir().unwrap();
        let access = CatalogAccess::for_cache_dir(temp.path());
        let admitted = access.admit();
        let db = CatalogDb::open_admitted(temp.path(), Path::new(r"C:\media"), admitted).unwrap();
        let deletion = access.begin_delete(CatalogDeleteOperation::All).unwrap();
        deletion.retire_connections();
        drop(deletion);
        let value = MediaTagsCache {
            readable: true,
            payload: Some("{}".into()),
        };
        assert!(
            !db.set_media_tags_with_source_check(
                Path::new(r"C:\media\a.mp4"),
                1,
                2,
                1,
                &value,
                &AtomicBool::new(false),
                || panic!("retired stat")
            )
            .unwrap()
        );
        assert!(CatalogDb::open_admitted(temp.path(), Path::new(r"C:\next"), admitted).is_err());
        let current =
            CatalogDb::open_admitted(temp.path(), Path::new(r"C:\next"), access.admit()).unwrap();
        assert!(
            current
                .set_media_tags_with_source_check(
                    Path::new(r"C:\next\a.mp4"),
                    1,
                    2,
                    1,
                    &value,
                    &AtomicBool::new(false),
                    || Some((1, 2))
                )
                .unwrap()
        );
    }

    #[test]
    fn video_meta_schema_addition_preserves_existing_metadata() {
        let db = open_in_memory();
        db.set_pdf_meta("book.pdf", 100, 1024, 42, true).unwrap();
        db.set_container_page_meta("book.zip", ContainerPageKind::Zip, 100, 2048, 0, Some(30))
            .unwrap();
        {
            let conn = db.conn.lock().unwrap();
            conn.execute("DROP TABLE video_meta", []).unwrap();
            init_schema(&conn).unwrap();
        }
        assert_eq!(
            db.get_pdf_meta("book.pdf", 100, 1024).unwrap(),
            Some((42, true))
        );
        assert_eq!(
            db.get_container_page_meta("book.zip", ContainerPageKind::Zip, 100, 2048, 0)
                .unwrap(),
            Some(ContainerPageMeta {
                page_count: Some(30)
            })
        );
        assert_eq!(db.get_video_meta("new.mp4", 100, 1024).unwrap(), None);
    }

    #[test]
    fn container_page_meta_roundtrip_and_identity_invalidation() {
        let db = open_in_memory();
        db.set_container_page_meta("book.zip", ContainerPageKind::Zip, 100, 2_048, 0, Some(123))
            .unwrap();
        db.set_container_page_meta(
            "book.rar",
            ContainerPageKind::Archive,
            300,
            4_096,
            77,
            Some(45),
        )
        .unwrap();

        assert_eq!(
            db.get_container_page_meta("book.zip", ContainerPageKind::Zip, 100, 2_048, 0)
                .unwrap(),
            Some(ContainerPageMeta {
                page_count: Some(123)
            })
        );
        assert_eq!(
            db.get_container_page_meta("book.zip", ContainerPageKind::Zip, 101, 2_048, 0)
                .unwrap(),
            None,
            "mtime が変われば再走査する"
        );
        assert_eq!(
            db.get_container_page_meta("book.zip", ContainerPageKind::Zip, 100, 4_096, 0)
                .unwrap(),
            None,
            "サイズが変われば再走査する"
        );
        assert_eq!(
            db.get_container_page_meta("book.zip", ContainerPageKind::Folder, 100, 2_048, 0)
                .unwrap(),
            None,
            "同名でもコンテナ種別を混同しない"
        );
        assert_eq!(
            db.get_container_page_meta("book.rar", ContainerPageKind::Archive, 300, 4_096, 77,)
                .unwrap(),
            Some(ContainerPageMeta {
                page_count: Some(45)
            }),
            "変換対象アーカイブのページ数を独立して保存する"
        );
    }

    #[test]
    fn container_page_meta_preserves_non_book_and_fingerprint() {
        let db = open_in_memory();
        db.set_container_page_meta("pictures", ContainerPageKind::Folder, 200, 0, 77, None)
            .unwrap();

        assert_eq!(
            db.get_container_page_meta("pictures", ContainerPageKind::Folder, 200, 0, 77)
                .unwrap(),
            Some(ContainerPageMeta { page_count: None }),
            "走査済みの対象外フォルダは NULL として区別する"
        );
        assert_eq!(
            db.get_container_page_meta("pictures", ContainerPageKind::Folder, 200, 0, 78)
                .unwrap(),
            None,
            "判定設定が変われば再走査する"
        );
    }

    // -- WebP encode/decode --

    #[test]
    fn encode_thumb_webp_basic() {
        // 小さな 4x4 テスト画像を生成
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(4, 4, |x, y| {
            image::Rgb([(x * 60) as u8, (y * 60) as u8, 128])
        }));
        let result = encode_thumb_webp(&img, 4, 75.0);
        assert!(result.is_some());
        let (data, w, h) = result.unwrap();
        assert!(!data.is_empty());
        assert!(w <= 4 && h <= 4);
    }

    /// `collect_db_paths` が `cache_dir/<sub>/*.db` を網羅すること。
    /// `cache_dir/file.db` (top-level) は subdir でないので **無視**、
    /// 非 .db ファイル / 余計なフォルダの中の非 .db も無視。
    /// docs/ui-responsiveness.md §4 (file_type 経由) との整合を機能面から保証する。
    #[test]
    fn collect_db_paths_enumerates_only_subdir_db_files() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        // sub1: foo.db + readme.txt
        let sub1 = cache_dir.join("sub1");
        std::fs::create_dir_all(&sub1).unwrap();
        std::fs::write(sub1.join("foo.db"), b"x").unwrap();
        std::fs::write(sub1.join("readme.txt"), b"x").unwrap();
        // sub2: bar.db
        let sub2 = cache_dir.join("sub2");
        std::fs::create_dir_all(&sub2).unwrap();
        std::fs::write(sub2.join("bar.db"), b"x").unwrap();
        // top-level の loose db (subdir に居ない) は拾わない
        std::fs::write(cache_dir.join("loose.db"), b"x").unwrap();
        // 空サブフォルダは無害
        std::fs::create_dir_all(cache_dir.join("empty_sub")).unwrap();

        let mut found: Vec<String> = Vec::new();
        super::collect_db_paths(&cache_dir, &mut |p, _meta| {
            found.push(
                p.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string(),
            );
        });
        found.sort();
        assert_eq!(
            found,
            vec!["bar.db".to_string(), "foo.db".to_string()],
            "subdir 配下の .db のみ列挙、top-level loose.db は無視"
        );
    }

    /// `collect_db_paths` は cache_dir 自体が存在しない場合に panic せず、
    /// 単にコールバックを呼ばずに return する (`std::fs::read_dir` Err 時の規約)。
    #[test]
    fn collect_db_paths_handles_missing_cache_dir() {
        let temp = tempfile::TempDir::new().unwrap();
        let nonexistent = temp.path().join("does_not_exist");
        let mut count = 0usize;
        super::collect_db_paths(&nonexistent, &mut |_, _| count += 1);
        assert_eq!(count, 0, "missing cache_dir なら空列挙");
    }

    /// 大量サブフォルダ (200 件) でも全 .db ファイルを取りこぼさず列挙する。
    /// 実時間 assert は flaky になるので、件数だけ厳密に確認 (file_type 経路で
    /// per-entry syscall が発生していないことの間接担保)。
    #[test]
    fn collect_db_paths_handles_many_subfolders() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        for i in 0..200 {
            let sub = cache_dir.join(format!("s{i:03}"));
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(sub.join("a.db"), b"x").unwrap();
        }
        let mut count = 0usize;
        super::collect_db_paths(&cache_dir, &mut |_, _| count += 1);
        assert_eq!(count, 200, "200 件全部列挙");
    }

    /// 0.8.2 で `decode_thumb_dims` を WebP 固定から `with_guessed_format()` auto-detect
    /// に変更した回帰ガード。ここで JPEG が読めなくなると、旧バージョンが JPEG で書いた
    /// 親 catalog エントリから seed/writeback できなくなる (= 仮想フォルダの初回 thumb
    /// が永続的に失われる)。
    #[test]
    fn decode_thumb_dims_reads_webp_jpeg_and_rejects_garbage() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(8, 6, |x, y| {
            image::Rgb([(x * 30) as u8, (y * 40) as u8, 200])
        }));

        // WebP (現行フォーマット): 寸法を返す
        let (webp_bytes, _, _) = encode_thumb_webp(&img, 8, 75.0).expect("webp encode ok");
        assert_eq!(decode_thumb_dims(&webp_bytes), Some((8, 6)));

        // JPEG (旧バージョンが書いていた形式): 寸法を返す
        let mut jpeg_bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut jpeg_bytes),
            image::ImageFormat::Jpeg,
        )
        .expect("jpeg encode");
        assert_eq!(decode_thumb_dims(&jpeg_bytes), Some((8, 6)));

        // 破損データ: None。空バイト列・テキスト・WebP magic だけ・短縮 JPEG いずれも reject。
        assert_eq!(decode_thumb_dims(&[]), None);
        assert_eq!(decode_thumb_dims(b"NOT-AN-IMAGE-AT-ALL"), None);
        // RIFF/WEBP magic の手前 12 バイトだけ (本体なし)
        assert_eq!(
            decode_thumb_dims(b"RIFF\x00\x00\x00\x00WEBP"),
            None,
            "header だけで本体なし → None"
        );
        // JPEG SOI のみ (SOF0 まで届かない)
        assert_eq!(decode_thumb_dims(b"\xFF\xD8\xFF\xE0"), None);
    }

    // -- pdf_meta --

    #[test]
    fn pdf_meta_set_and_get_roundtrip() {
        let db = open_in_memory();
        db.set_pdf_meta("foo.pdf", 1000, 2048, 32, false).unwrap();

        let result = db.get_pdf_meta("foo.pdf", 1000, 2048).unwrap();
        assert_eq!(result, Some((32, false)));
    }

    #[test]
    fn pdf_meta_mtime_mismatch_returns_none() {
        let db = open_in_memory();
        db.set_pdf_meta("foo.pdf", 1000, 2048, 32, false).unwrap();

        // mtime が変わったら cache miss
        let result = db.get_pdf_meta("foo.pdf", 1001, 2048).unwrap();
        assert_eq!(result, None, "mtime 変化で cache miss");
    }

    #[test]
    fn pdf_meta_file_size_mismatch_returns_none() {
        let db = open_in_memory();
        db.set_pdf_meta("foo.pdf", 1000, 2048, 32, false).unwrap();

        // file_size が変わったら cache miss
        let result = db.get_pdf_meta("foo.pdf", 1000, 4096).unwrap();
        assert_eq!(result, None, "file_size 変化で cache miss");
    }

    #[test]
    fn pdf_meta_password_required_flag_preserved() {
        let db = open_in_memory();
        db.set_pdf_meta("locked.pdf", 100, 500, 8, true).unwrap();

        let result = db.get_pdf_meta("locked.pdf", 100, 500).unwrap();
        assert_eq!(result, Some((8, true)));
    }

    #[test]
    fn pdf_meta_insert_or_replace() {
        let db = open_in_memory();
        // 同じ filename で 2 回 set → 2 回目で上書き
        db.set_pdf_meta("foo.pdf", 1000, 2048, 32, false).unwrap();
        db.set_pdf_meta("foo.pdf", 1000, 2048, 100, true).unwrap();

        let result = db.get_pdf_meta("foo.pdf", 1000, 2048).unwrap();
        assert_eq!(result, Some((100, true)), "2 回目の値が残る");
    }

    #[test]
    fn pdf_meta_get_missing_returns_none() {
        let db = open_in_memory();
        let result = db.get_pdf_meta("nonexistent.pdf", 1000, 2048).unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn pdf_meta_does_not_affect_thumbnails_table() {
        // pdf_meta テーブルと thumbnails テーブルが独立していることを確認
        let db = open_in_memory();
        db.set_pdf_meta("foo.pdf", 1000, 2048, 32, false).unwrap();

        let all = db.load_all().unwrap();
        assert!(all.is_empty(), "thumbnails は空のまま");
    }

    #[test]
    fn pdf_meta_thumb_preserves_password_required_flag() {
        // unknown 経路 (session-only pw など) の verify update が password_required を
        // 消さないこと (mtime/size 一致の場合のみ page_count update が走る)
        let db = open_in_memory();
        // 既存: パスワード必須として記録済み
        db.set_pdf_meta("locked.pdf", 1000, 2048, 32, true).unwrap();
        // 同じ mtime/size での unknown 経路 update (page_count もたまたま同じ)
        db.set_pdf_meta_thumb("locked.pdf", 1000, 2048, 32).unwrap();

        let result = db.get_pdf_meta("locked.pdf", 1000, 2048).unwrap();
        assert_eq!(
            result,
            Some((32, true)),
            "password_required=true が保持される"
        );
    }

    #[test]
    fn pdf_meta_thumb_does_not_insert_new_row() {
        // **Codex P1 round 2 対応**: 新規 PDF (= まだ pdf_meta 行が無い) で
        // unknown 経路 (set_pdf_meta_thumb) を呼んでも、false-default 行を作らない。
        // 保護 PDF を「パスワード入力したが保存しない」で開いたケースで、永続的に
        // 「非保護」と記録されてしまう bypass を防ぐ。
        let db = open_in_memory();
        db.set_pdf_meta_thumb("new.pdf", 500, 1024, 16).unwrap();

        let result = db.get_pdf_meta("new.pdf", 500, 1024).unwrap();
        assert_eq!(result, None, "新規行は作られない (UPDATE only)");
    }

    #[test]
    fn pdf_meta_thumb_does_not_promote_stale_row() {
        // **Codex P1 round 3 対応**: 旧 stale 行 (例: 非暗号化として cache 済み) を、
        // ファイル置換後 (暗号化版、新 mtime/size) の unknown 経路 update で
        // 新 mtime/size に上書きすると password_required=0 のまま昇格してしまう。
        // mtime/file_size 一致条件で no-op にする実装で防止する。
        let db = open_in_memory();
        // 旧: 非暗号化として記録 (mtime=1000, size=2000)
        db.set_pdf_meta("foo.pdf", 1000, 2000, 10, false).unwrap();
        // ファイル更新後、ユーザーが新版を session pw で開いて unknown 経路 update が来た
        // (新 mtime=2000, size=3000) — 旧 stale 行を promote しようとする
        db.set_pdf_meta_thumb("foo.pdf", 2000, 3000, 20).unwrap();

        // 新 mtime/size での lookup は cache miss (stale 行は古いまま、新値で promote されない)
        let new_lookup = db.get_pdf_meta("foo.pdf", 2000, 3000).unwrap();
        assert_eq!(
            new_lookup, None,
            "新 mtime/size の cache hit が起こらない (stale 行 promote されず)"
        );
        // 旧 mtime/size の行はそのまま (page_count=10, password_required=false)
        let old_lookup = db.get_pdf_meta("foo.pdf", 1000, 2000).unwrap();
        assert_eq!(
            old_lookup,
            Some((10, false)),
            "旧 mtime/size の行は元のまま変更されない"
        );
    }

    #[test]
    fn pdf_meta_thumb_updates_page_count_when_mtime_size_match() {
        // mtime/file_size が既存行と一致するときは page_count を更新する (verify update)。
        // password_required 列は保持。
        let db = open_in_memory();
        db.set_pdf_meta("foo.pdf", 1000, 2048, 32, true).unwrap();
        // 同じ mtime/size で page_count だけ違う update (例: 別経路でカウントを再計測)
        db.set_pdf_meta_thumb("foo.pdf", 1000, 2048, 35).unwrap();

        let result = db.get_pdf_meta("foo.pdf", 1000, 2048).unwrap();
        assert_eq!(
            result,
            Some((35, true)),
            "page_count 更新、password_required は保持"
        );
    }

    #[test]
    fn pdf_meta_thumb_noop_when_only_mtime_differs() {
        // **Codex P3 round 4 対応**: mtime だけが異なる stale 状況でも promote しない。
        let db = open_in_memory();
        db.set_pdf_meta("foo.pdf", 1000, 2048, 32, true).unwrap();
        // 新 mtime=2000 (size 同じ) で update が来た → 一致条件外
        db.set_pdf_meta_thumb("foo.pdf", 2000, 2048, 50).unwrap();

        // 新 mtime での lookup は cache miss (stale 行は古いまま)
        let new_lookup = db.get_pdf_meta("foo.pdf", 2000, 2048).unwrap();
        assert_eq!(new_lookup, None);
        // 旧 mtime での行は不変
        let old_lookup = db.get_pdf_meta("foo.pdf", 1000, 2048).unwrap();
        assert_eq!(old_lookup, Some((32, true)));
    }

    #[test]
    fn pdf_meta_thumb_noop_when_only_file_size_differs() {
        // **Codex P3 round 4 対応**: file_size だけが異なる stale 状況でも promote しない。
        let db = open_in_memory();
        db.set_pdf_meta("foo.pdf", 1000, 2048, 32, true).unwrap();
        // 新 size=4096 (mtime 同じ) で update が来た → 一致条件外
        db.set_pdf_meta_thumb("foo.pdf", 1000, 4096, 50).unwrap();

        // 新 size での lookup は cache miss
        let new_lookup = db.get_pdf_meta("foo.pdf", 1000, 4096).unwrap();
        assert_eq!(new_lookup, None);
        // 旧 size での行は不変
        let old_lookup = db.get_pdf_meta("foo.pdf", 1000, 2048).unwrap();
        assert_eq!(old_lookup, Some((32, true)));
    }

    #[test]
    fn pdf_meta_safe_inserts_new_row_with_false() {
        // password=None 確定経路: 新規行を password_required=false で挿入する
        let db = open_in_memory();
        db.set_pdf_meta_safe("new.pdf", 500, 1024, 16).unwrap();

        let result = db.get_pdf_meta("new.pdf", 500, 1024).unwrap();
        assert_eq!(result, Some((16, false)), "新規行は false で挿入");
    }

    #[test]
    fn pdf_meta_safe_overrides_password_required_on_existing_row() {
        // **review #1 対応**: 既存行に password_required=true があっても、safe 経路
        // (= None password で render 成功 = 非保護確信あり) は上書きで 0 にする。
        // 保護版を非保護版に同名差し替えしたとき、stale な「保護」フラグを
        // 永続化しないため。
        let db = open_in_memory();
        db.set_pdf_meta("locked.pdf", 100, 500, 8, true).unwrap();
        db.set_pdf_meta_safe("locked.pdf", 200, 600, 10).unwrap();

        let result = db.get_pdf_meta("locked.pdf", 200, 600).unwrap();
        assert_eq!(
            result,
            Some((10, false)),
            "safe 経路の確信 (password_required=false) で上書きされる"
        );
    }
}

#[cfg(test)]
mod s1_writeback_order_tests {
    use super::*;
    use crate::thumb_loader::*;
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, RwLock, mpsc};

    #[test]
    fn virtual_parent_publication_precedes_finalized_at_the_worker_boundary() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("book.zip");
        std::fs::write(&path, b"already developed RAW page").unwrap();
        let cache = temp.path().join("catalogs");
        let page = Arc::new(CatalogDb::open(&cache, &path).unwrap());
        let parent = Arc::new(CatalogDb::open(&cache, temp.path()).unwrap());
        let meta = std::fs::metadata(&path).unwrap();
        let stamp = (crate::ui_helpers::mtime_secs(&meta), meta.len() as i64);
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        parent
            .phase()
            .unwrap()
            .authorizer(Some(move |auth: AuthContext<'_>| {
                if matches!(
                    auth.action,
                    AuthAction::Insert {
                        table_name: "thumbnails"
                    }
                ) {
                    entered_tx.send(()).unwrap();
                    release_rx.lock().unwrap().recv().unwrap();
                }
                Authorization::Allow
            }));
        let mut req = LoadRequest {
            path: path.clone(),
            zip_entry: Some("first.cr2".into()),
            mtime: stamp.0,
            file_size: stamp.1,
            raw_source: LoadRequestSource::RawHalfDeveloped {
                image: image::DynamicImage::new_rgb8(8, 12),
                developed_dims: [16, 24],
                decode_ms: 40.0,
                folder_selection_proof: None,
            },
            virtual_folder_parent: Some(Box::new(crate::thumb_loader::VirtualFolderParent {
                source_path: path,
                parent_catalog: parent.clone(),
                parent_key: "zipthumb:book.zip".into(),
                target_key: "first.cr2".into(),
                target_idx: 0,
                items_gen: 0,
                parent_entry_mtime: stamp.0,
                parent_entry_size: stamp.1,
            })),
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let done = Arc::new(AtomicUsize::new(0));
            process_load_request(
                &mut req,
                &RwLock::new(std::collections::HashMap::new()),
                &tx,
                Some(&page),
                64,
                75,
                64,
                CacheDecision {
                    policy: crate::settings::CachePolicy::Always,
                    threshold_ms: 0,
                    size_threshold: 0,
                    webp_always: true,
                    zip_always: true,
                    pdf_always: true,
                    cache_book_cover_only: false,
                },
                &done,
                &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
                None,
                &Arc::new(AtomicUsize::new(0)),
                &Arc::new(AtomicUsize::new(1)),
                None,
                None,
                None,
                None,
                None,
            );
            assert_eq!(done.load(Ordering::Relaxed), 1);
        });
        // The authorizer holds the actual parent INSERT, without timing sleeps.
        // Even when pixels are already delivered, Finalized must still be withheld.
        let entered = entered_rx.recv_timeout(std::time::Duration::from_secs(10));
        let before_save: Vec<_> = rx.try_iter().collect();
        let _ = release_tx.send(());
        worker.join().unwrap();
        assert!(
            entered.is_ok(),
            "worker must reach parent publication: {entered:?}"
        );
        assert!(before_save.iter().any(|msg| msg.pixels().is_some()));
        assert!(before_save.iter().all(|msg| !msg.is_finalized()));
        assert!(rx.try_iter().any(|msg| msg.is_finalized()));
        assert!(parent.load_one("zipthumb:book.zip").unwrap().is_some());
    }
}
