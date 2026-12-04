//! 「別バージョン」検索用の不変 base / delta snapshot。
//!
//! SQLite が正本であり、このファイルと全メモリ構造は派生物である。公開済みの値は
//! 一切変更せず、更新は新しい [`SearchSnapshot`] の差し替えだけで公開する。

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use sha2::{Digest, Sha256};

use crate::dupe;
use crate::similar_db::{
    BaseSearchRow, BookReadSnapshot, ItemChangeBatch, ItemChangeOp, SimilarDb, current_hash_version,
};

const BASE_FILE: &str = "similar.base";

// Path-scoped replacement barrier. Never compiled into the product.
#[cfg(test)]
pub(crate) mod startup_investigation_probe {
    use super::*;
    use std::sync::Mutex;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Phase {
        BeforeReplace,
        AfterReplace,
    }
    type Probe = Arc<dyn Fn(Phase) + Send + Sync>;
    static PROBE: Mutex<BTreeMap<PathBuf, Probe>> = Mutex::new(BTreeMap::new());

    pub(crate) struct Guard(PathBuf);
    impl Drop for Guard {
        fn drop(&mut self) {
            PROBE.lock().unwrap().remove(&self.0);
        }
    }
    pub(crate) fn install(path: PathBuf, probe: Probe) -> Guard {
        assert!(PROBE.lock().unwrap().insert(path.clone(), probe).is_none());
        Guard(path)
    }
    pub(super) fn hit(path: &Path, phase: Phase) {
        let probe = PROBE.lock().unwrap().get(path).map(Arc::clone);
        if let Some(probe) = probe {
            probe(phase);
        }
    }
}
const LEGACY_SIDECAR_FILE: &str = "similar.compact";
const BASE_MAGIC: [u8; 8] = *b"MIVSIMB1";
const BASE_FORMAT_VERSION: u32 = 1;
const BASE_HEADER_LEN: usize = 96;
const BASE_RECORD_LEN: usize = 48;
const IO_RECORDS: usize = 16 * 1024;
const CONVERT_CANCEL_INTERVAL: usize = 1 << 10;
const MAX_CHANGES_BEFORE_COMPACTION: usize = 65_536;
const MIN_CHANGES_BEFORE_COMPACTION: usize = 1_024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) type SearchRecord = BaseSearchRow;

/// Immutable SoA base, also returned by SQLite as `similar_db::BaseSearchRows`.
#[derive(Debug)]
pub struct BaseArray {
    // Only this owner stores signatures; MIH keeps row indices, never a copy.
    signatures: Box<[[u8; 32]]>,
    metadata: Box<[SearchRecordMeta]>,
    pub store_id: [u8; 16],
    pub applied_seq: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct SearchRecordMeta {
    pub(crate) item_id: u64,
    pub(crate) revision: u32,
    pub(crate) quality: u8,
}

// 32-byte signature + 16-byte metadata, including padding, replaces each
// 48-byte record. The additional Box header is a fixed cost per BaseArray.
const _: () =
    assert!(size_of::<[u8; 32]>() + size_of::<SearchRecordMeta>() <= size_of::<SearchRecord>());

impl BaseArray {
    pub(crate) fn from_records(
        records: impl IntoIterator<Item = SearchRecord>,
        store_id: [u8; 16],
        applied_seq: u64,
    ) -> Self {
        match Self::from_records_checked(
            records,
            store_id,
            applied_seq,
            || Ok::<(), Infallible>(()),
        ) {
            Ok(base) => base,
            Err(error) => match error {},
        }
    }

    fn from_records_checked<E>(
        records: impl IntoIterator<Item = SearchRecord>,
        store_id: [u8; 16],
        applied_seq: u64,
        mut check: impl FnMut() -> Result<(), E>,
    ) -> Result<Self, E> {
        let records = records.into_iter();
        let mut builder = BaseArrayBuilder::with_capacity(records.size_hint().0);
        for (row, record) in records.enumerate() {
            if row % CONVERT_CANCEL_INTERVAL == 0 {
                check()?;
            }
            builder.push(record);
        }
        check()?;
        Ok(builder.finish(store_id, applied_seq))
    }

    pub fn len(&self) -> usize {
        self.signatures.len()
    }

    pub fn is_empty(&self) -> bool {
        self.signatures.is_empty()
    }

    pub(crate) fn signatures(&self) -> &[[u8; 32]] {
        &self.signatures
    }

    pub(crate) fn signature(&self, row: usize) -> Option<&[u8; 32]> {
        self.signatures.get(row)
    }

    pub(crate) fn meta(&self, row: usize) -> Option<&SearchRecordMeta> {
        self.metadata.get(row)
    }

    pub fn record(&self, row: usize) -> Option<BaseSearchRow> {
        Some(Self::join_record(*self.signature(row)?, *self.meta(row)?))
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = BaseSearchRow> + DoubleEndedIterator + '_ {
        self.signatures
            .iter()
            .zip(self.metadata.iter())
            .map(|(&signature, &meta)| Self::join_record(signature, meta))
    }

    pub(crate) fn binary_search_item_id(&self, item_id: u64) -> Result<usize, usize> {
        self.metadata
            .binary_search_by_key(&item_id, |meta| meta.item_id)
    }

    fn join_record(signature: [u8; 32], meta: SearchRecordMeta) -> SearchRecord {
        SearchRecord {
            signature,
            item_id: meta.item_id,
            revision: meta.revision,
            quality: meta.quality,
        }
    }
}

pub(crate) struct BaseArrayBuilder {
    signatures: Vec<[u8; 32]>,
    metadata: Vec<SearchRecordMeta>,
}

impl BaseArrayBuilder {
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self {
            signatures: Vec::with_capacity(capacity),
            metadata: Vec::with_capacity(capacity),
        }
    }

    pub(crate) fn push(&mut self, record: SearchRecord) {
        self.signatures.push(record.signature);
        self.metadata.push(SearchRecordMeta {
            item_id: record.item_id,
            revision: record.revision,
            quality: record.quality,
        });
    }

    pub(crate) fn finish(self, store_id: [u8; 16], applied_seq: u64) -> BaseArray {
        BaseArray {
            signatures: self.signatures.into_boxed_slice(),
            metadata: self.metadata.into_boxed_slice(),
            store_id,
            applied_seq,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeltaEntry {
    pub(crate) item_id: u64,
    pub(crate) seq: u64,
    pub(crate) record: Option<SearchRecord>,
}

#[derive(Debug)]
pub(crate) struct SearchSnapshot {
    pub(crate) base: Arc<BaseArray>,
    pub(crate) delta: Arc<[DeltaEntry]>,
    pub(crate) superseded: Arc<[u64]>,
    pub(crate) applied_seq: u64,
}

// Observe the actual final Arc drop, without adding ownership to the tested snapshot.
#[cfg(test)]
pub(crate) mod snapshot_drop_probe {
    use super::*;
    use std::sync::{Mutex, Weak, mpsc};
    use std::thread::Thread;

    static PROBES: Mutex<BTreeMap<usize, mpsc::Sender<Thread>>> = Mutex::new(BTreeMap::new());

    pub(crate) struct Guard(Weak<SearchSnapshot>);

    impl Drop for Guard {
        fn drop(&mut self) {
            PROBES.lock().unwrap().remove(&(self.0.as_ptr() as usize));
        }
    }

    pub(crate) fn observe(snapshot: &Arc<SearchSnapshot>) -> (Guard, mpsc::Receiver<Thread>) {
        let (sender, receiver) = mpsc::channel();
        assert!(
            PROBES
                .lock()
                .unwrap()
                .insert(Arc::as_ptr(snapshot) as usize, sender)
                .is_none()
        );
        // Keep the allocation address unique until this registration is removed.
        (Guard(Arc::downgrade(snapshot)), receiver)
    }

    pub(super) fn hit(snapshot: &SearchSnapshot) {
        let sender = PROBES
            .lock()
            .unwrap()
            .remove(&(std::ptr::from_ref(snapshot) as usize));
        if let Some(sender) = sender {
            let _ = sender.send(std::thread::current());
        }
    }
}

#[cfg(test)]
impl Drop for SearchSnapshot {
    fn drop(&mut self) {
        snapshot_drop_probe::hit(self);
    }
}

impl SearchSnapshot {
    pub(crate) fn from_base(base: BaseArray) -> Self {
        let words = base.len().div_ceil(64);
        let applied_seq = base.applied_seq;
        Self {
            base: Arc::new(base),
            delta: Arc::from([]),
            superseded: vec![0; words].into(),
            applied_seq,
        }
    }

    pub(crate) fn base_record_is_superseded(&self, index: usize) -> bool {
        self.superseded
            .get(index / 64)
            .is_some_and(|word| word & (1u64 << (index % 64)) != 0)
    }

    pub(crate) fn record_count(&self) -> usize {
        self.base.len()
            + self
                .delta
                .iter()
                .filter(|entry| entry.record.is_some())
                .count()
    }

    pub(crate) fn should_compact(&self) -> bool {
        let adaptive = self.compaction_threshold();
        self.delta.len() >= adaptive
            || self.applied_seq.saturating_sub(self.base.applied_seq) >= adaptive as u64
    }

    pub(crate) fn compaction_threshold(&self) -> usize {
        (self.base.len() / 20).clamp(MIN_CHANGES_BEFORE_COMPACTION, MAX_CHANGES_BEFORE_COMPACTION)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadSource {
    BaseFile,
    Sqlite,
}

pub(crate) struct LoadedSnapshot {
    pub(crate) snapshot: SearchSnapshot,
    pub(crate) source: LoadSource,
    pub(crate) rejected: Option<BaseRejectReason>,
    pub(crate) persistence: BasePersistence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BasePersistence {
    Reused,
    Written(crate::similar_db::StoreWatermark),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BaseRejectReason {
    Missing,
    Open(String),
    HeaderShort,
    Magic,
    FormatVersion,
    HeaderLength,
    HashVersion,
    ProxyVersion,
    RecordLength,
    StoreId,
    RecordCount,
    BodyShort,
    RecordOrder,
    Checksum,
}

impl fmt::Display for BaseRejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => write!(f, "base file is missing"),
            Self::Open(error) => write!(f, "base file open failed: {error}"),
            Self::HeaderShort => write!(f, "base header is short"),
            Self::Magic => write!(f, "base magic mismatch"),
            Self::FormatVersion => write!(f, "base format version mismatch"),
            Self::HeaderLength => write!(f, "base header length mismatch"),
            Self::HashVersion => write!(f, "base hash_version mismatch"),
            Self::ProxyVersion => write!(f, "base PROXY_VERSION mismatch"),
            Self::RecordLength => write!(f, "base record length mismatch"),
            Self::StoreId => write!(f, "base store_id mismatch"),
            Self::RecordCount => write!(f, "base record_count or file length mismatch"),
            Self::BodyShort => write!(f, "base body is short"),
            Self::RecordOrder => write!(f, "base record order is invalid"),
            Self::Checksum => write!(f, "base checksum mismatch"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MissingHistory;

pub(crate) fn base_path(data_dir: &Path) -> PathBuf {
    data_dir.join(BASE_FILE)
}

/// Step 4 の rowid ベース sidecar は新形式とは独立した派生物で、再利用しない。
pub(crate) fn retire_legacy_sidecar(data_dir: &Path) -> Result<bool, String> {
    let path = data_dir.join(LEGACY_SIDECAR_FILE);
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("legacy similar sidecar removal failed: {error}")),
    }
}

/// Disposable fixture / standalone benchmark only; product callers must use the store owner.
#[cfg(any(test, feature = "dev-tools"))]
pub(crate) fn load_or_rebuild(db: &SimilarDb, path: &Path) -> Result<LoadedSnapshot, String> {
    let loaded = load_for_owner(&crate::similar_array_owner::BaseAccess::fixture(), db, path)?;
    if let BasePersistence::Written(cutoff) = loaded.persistence {
        db.prune_array_history(cutoff).map_err(db_error)?;
    }
    Ok(loaded)
}

pub(crate) fn load_for_owner(
    _access: &crate::similar_array_owner::BaseAccess,
    db: &SimilarDb,
    path: &Path,
) -> Result<LoadedSnapshot, String> {
    let store_id = db.search_store_id().map_err(db_error)?;
    match read_base(path, store_id) {
        Ok(base) => Ok(LoadedSnapshot {
            snapshot: SearchSnapshot::from_base(base),
            source: LoadSource::BaseFile,
            rejected: None,
            persistence: BasePersistence::Reused,
        }),
        Err(reason) => {
            let base = db
                .load_base_search_rows(current_hash_version())
                .map_err(db_error)?;
            write_base(path, &base)?;
            let cutoff = crate::similar_db::StoreWatermark {
                store_id: base.store_id,
                through_change_seq: base.applied_seq,
            };
            Ok(LoadedSnapshot {
                snapshot: SearchSnapshot::from_base(base),
                source: LoadSource::Sqlite,
                rejected: Some(reason),
                persistence: BasePersistence::Written(cutoff),
            })
        }
    }
}

#[cfg(any(test, feature = "dev-tools"))]
pub(crate) fn rebuild_from_sqlite(db: &SimilarDb, path: &Path) -> Result<SearchSnapshot, String> {
    rebuild_for_owner(&crate::similar_array_owner::BaseAccess::fixture(), db, path)
}

pub(crate) fn rebuild_for_owner(
    _access: &crate::similar_array_owner::BaseAccess,
    db: &SimilarDb,
    path: &Path,
) -> Result<SearchSnapshot, String> {
    let base = db
        .load_base_search_rows(current_hash_version())
        .map_err(db_error)?;
    write_base(path, &base)?;
    Ok(SearchSnapshot::from_base(base))
}

pub(crate) fn apply_change_batch(
    snapshot: &SearchSnapshot,
    batch: ItemChangeBatch,
) -> Result<Option<SearchSnapshot>, MissingHistory> {
    match apply_change_batch_checked(snapshot, batch, || Ok::<(), Infallible>(())) {
        Ok(snapshot) => Ok(snapshot),
        Err(ApplyChangeError::MissingHistory) => Err(MissingHistory),
        Err(ApplyChangeError::Check(error)) => match error {},
    }
}

enum ApplyChangeError<CheckError> {
    MissingHistory,
    Check(CheckError),
}

impl<CheckError> From<MissingHistory> for ApplyChangeError<CheckError> {
    fn from(_: MissingHistory) -> Self {
        Self::MissingHistory
    }
}

fn apply_change_batch_checked<CheckError>(
    snapshot: &SearchSnapshot,
    batch: ItemChangeBatch,
    mut check: impl FnMut() -> Result<(), CheckError>,
) -> Result<Option<SearchSnapshot>, ApplyChangeError<CheckError>> {
    check().map_err(ApplyChangeError::Check)?;
    if batch.latest_seq == snapshot.applied_seq {
        return Ok(None);
    }
    if batch.latest_seq < snapshot.applied_seq {
        return Err(ApplyChangeError::MissingHistory);
    }
    let expected_first = snapshot.applied_seq.checked_add(1).ok_or(MissingHistory)?;
    if batch.changes.first().map(|change| change.seq) != Some(expected_first) {
        return Err(ApplyChangeError::MissingHistory);
    }
    let mut expected = expected_first;
    for change in &batch.changes {
        check().map_err(ApplyChangeError::Check)?;
        if change.seq != expected {
            return Err(ApplyChangeError::MissingHistory);
        }
        expected = expected.checked_add(1).ok_or(MissingHistory)?;
    }
    if batch.changes.last().map(|change| change.seq) != Some(batch.latest_seq) {
        return Err(ApplyChangeError::MissingHistory);
    }

    let mut delta = BTreeMap::new();
    for entry in snapshot.delta.iter().copied() {
        check().map_err(ApplyChangeError::Check)?;
        delta.insert(entry.item_id, entry);
    }
    let mut superseded = Vec::with_capacity(snapshot.superseded.len());
    for word in snapshot.superseded.iter().copied() {
        check().map_err(ApplyChangeError::Check)?;
        superseded.push(word);
    }
    for change in batch.changes {
        check().map_err(ApplyChangeError::Check)?;
        if let Ok(index) = snapshot.base.binary_search_item_id(change.item_id) {
            superseded[index / 64] |= 1u64 << (index % 64);
        }
        let record = match change.op {
            ItemChangeOp::Add | ItemChangeOp::Update => Some(SearchRecord {
                item_id: change.item_id,
                signature: change.signature.ok_or(MissingHistory)?,
                quality: change.quality.ok_or(MissingHistory)?,
                revision: change.revision.ok_or(MissingHistory)?,
            }),
            ItemChangeOp::Delete => None,
        };
        delta.insert(
            change.item_id,
            DeltaEntry {
                item_id: change.item_id,
                seq: change.seq,
                record,
            },
        );
    }
    let mut delta_entries = Vec::with_capacity(delta.len());
    for entry in delta.into_values() {
        check().map_err(ApplyChangeError::Check)?;
        delta_entries.push(entry);
    }
    check().map_err(ApplyChangeError::Check)?;
    Ok(Some(SearchSnapshot {
        base: Arc::clone(&snapshot.base),
        delta: delta_entries.into(),
        superseded: superseded.into(),
        applied_seq: batch.latest_seq,
    }))
}

/// Selects the freshest usable in-memory array for this transaction and follows its change log.
///
/// A fallback is built only in memory from the same SQLite snapshot. It never writes the sidecar or
/// prunes history. Once the highest-ranked candidate is selected, missing history falls straight
/// back to that private base rather than choosing an older candidate with a different derivation.
pub(crate) fn snapshot_for_book_read(
    read: &BookReadSnapshot<'_>,
    candidates: &[Arc<SearchSnapshot>],
    preferred_mih_base: Option<&Arc<BaseArray>>,
) -> rusqlite::Result<Arc<SearchSnapshot>> {
    let metadata = read.metadata();
    let mut selected: Option<&Arc<SearchSnapshot>> = None;
    for candidate in candidates {
        read.check_cancelled()?;
        if candidate.base.store_id != metadata.store_id
            || candidate.base.applied_seq > candidate.applied_seq
            || candidate.applied_seq > metadata.read_seq
        {
            continue;
        }
        let candidate_rank = (candidate.base.applied_seq, candidate.applied_seq);
        let replace = selected.is_none_or(|current| {
            let current_rank = (current.base.applied_seq, current.applied_seq);
            candidate_rank > current_rank
                || (candidate_rank == current_rank
                    && preferred_mih_base.is_some_and(|preferred| {
                        Arc::ptr_eq(&candidate.base, preferred)
                            && !Arc::ptr_eq(&current.base, preferred)
                    }))
        });
        if replace {
            selected = Some(candidate);
        }
    }
    read.check_cancelled()?;

    let Some(selected) = selected else {
        return private_snapshot_for_book_read(read);
    };
    if selected.applied_seq == metadata.read_seq {
        return Ok(Arc::clone(selected));
    }

    let batch = read.load_item_changes_after(selected.applied_seq)?;
    match apply_change_batch_checked(selected, batch, || read.check_cancelled()) {
        Ok(Some(snapshot)) => Ok(Arc::new(snapshot)),
        Ok(None) => Ok(Arc::clone(selected)),
        Err(ApplyChangeError::MissingHistory) => private_snapshot_for_book_read(read),
        Err(ApplyChangeError::Check(error)) => Err(error),
    }
}

fn private_snapshot_for_book_read(
    read: &BookReadSnapshot<'_>,
) -> rusqlite::Result<Arc<SearchSnapshot>> {
    read.check_cancelled()?;
    let base = read.load_base_search_rows(current_hash_version())?;
    read.check_cancelled()?;
    Ok(Arc::new(SearchSnapshot::from_base(base)))
}

pub(crate) fn compacted_base(snapshot: &SearchSnapshot) -> BaseArray {
    let mut records = BaseArrayBuilder::with_capacity(snapshot.record_count());
    let mut base_index = 0usize;
    let mut delta_index = 0usize;
    while base_index < snapshot.base.len() || delta_index < snapshot.delta.len() {
        let base = snapshot.base.record(base_index);
        let delta = snapshot.delta.get(delta_index);
        match (base, delta) {
            (Some(base), Some(delta)) if base.item_id < delta.item_id => {
                if !snapshot.base_record_is_superseded(base_index) {
                    records.push(base);
                }
                base_index += 1;
            }
            (Some(base), Some(delta)) if base.item_id == delta.item_id => {
                if let Some(record) = delta.record {
                    records.push(record);
                }
                base_index += 1;
                delta_index += 1;
            }
            (_, Some(delta)) => {
                if let Some(record) = delta.record {
                    records.push(record);
                }
                delta_index += 1;
            }
            (Some(base), None) => {
                if !snapshot.base_record_is_superseded(base_index) {
                    records.push(base);
                }
                base_index += 1;
            }
            (None, None) => break,
        }
    }
    records.finish(snapshot.base.store_id, snapshot.applied_seq)
}

#[cfg(any(test, feature = "dev-tools"))]
pub(crate) fn write_compacted_base(path: &Path, base: &BaseArray) -> Result<(), String> {
    write_compacted_for_owner(
        &crate::similar_array_owner::BaseAccess::fixture(),
        path,
        base,
    )
}

pub(crate) fn write_compacted_for_owner(
    _access: &crate::similar_array_owner::BaseAccess,
    path: &Path,
    base: &BaseArray,
) -> Result<(), String> {
    write_base(path, base)
}

pub(crate) fn snapshot_on_new_base(
    current: &SearchSnapshot,
    base: Arc<BaseArray>,
) -> Result<SearchSnapshot, MissingHistory> {
    if current.base.store_id != base.store_id || current.base.applied_seq > base.applied_seq {
        // 別の復旧処理が、統合対象より新しい base を既に公開している。
        return Err(MissingHistory);
    }
    let retained = current
        .delta
        .iter()
        .filter(|entry| entry.seq > base.applied_seq)
        .copied()
        .collect::<Vec<_>>();
    let mut superseded = vec![0u64; base.len().div_ceil(64)];
    for entry in &retained {
        if let Ok(index) = base.binary_search_item_id(entry.item_id) {
            superseded[index / 64] |= 1u64 << (index % 64);
        }
    }
    if current.applied_seq < base.applied_seq {
        return Err(MissingHistory);
    }
    Ok(SearchSnapshot {
        base,
        delta: retained.into(),
        superseded: superseded.into(),
        applied_seq: current.applied_seq,
    })
}

#[derive(Clone, Copy)]
struct BaseHeader {
    hash_version: i64,
    proxy_version: u32,
    record_count: u64,
    applied_seq: u64,
    store_id: [u8; 16],
    body_sha256: [u8; 32],
}

impl BaseHeader {
    fn encode(self) -> [u8; BASE_HEADER_LEN] {
        let mut bytes = [0u8; BASE_HEADER_LEN];
        bytes[0..8].copy_from_slice(&BASE_MAGIC);
        bytes[8..12].copy_from_slice(&BASE_FORMAT_VERSION.to_le_bytes());
        bytes[12..16].copy_from_slice(&(BASE_HEADER_LEN as u32).to_le_bytes());
        bytes[16..24].copy_from_slice(&self.hash_version.to_le_bytes());
        bytes[24..28].copy_from_slice(&self.proxy_version.to_le_bytes());
        bytes[28..32].copy_from_slice(&(BASE_RECORD_LEN as u32).to_le_bytes());
        bytes[32..40].copy_from_slice(&self.record_count.to_le_bytes());
        bytes[40..48].copy_from_slice(&self.applied_seq.to_le_bytes());
        bytes[48..64].copy_from_slice(&self.store_id);
        bytes[64..96].copy_from_slice(&self.body_sha256);
        bytes
    }
}

fn read_base(path: &Path, expected_store_id: [u8; 16]) -> Result<BaseArray, BaseRejectReason> {
    let file = File::open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            BaseRejectReason::Missing
        } else {
            BaseRejectReason::Open(error.to_string())
        }
    })?;
    let file_len = file
        .metadata()
        .map_err(|error| BaseRejectReason::Open(error.to_string()))?
        .len();
    let mut reader = BufReader::new(file);
    let mut header = [0u8; BASE_HEADER_LEN];
    reader
        .read_exact(&mut header)
        .map_err(|_| BaseRejectReason::HeaderShort)?;
    if header[0..8] != BASE_MAGIC {
        return Err(BaseRejectReason::Magic);
    }
    if u32::from_le_bytes(header[8..12].try_into().unwrap()) != BASE_FORMAT_VERSION {
        return Err(BaseRejectReason::FormatVersion);
    }
    if u32::from_le_bytes(header[12..16].try_into().unwrap()) != BASE_HEADER_LEN as u32 {
        return Err(BaseRejectReason::HeaderLength);
    }
    if i64::from_le_bytes(header[16..24].try_into().unwrap()) != current_hash_version() {
        return Err(BaseRejectReason::HashVersion);
    }
    if u32::from_le_bytes(header[24..28].try_into().unwrap()) != dupe::PROXY_VERSION {
        return Err(BaseRejectReason::ProxyVersion);
    }
    if u32::from_le_bytes(header[28..32].try_into().unwrap()) != BASE_RECORD_LEN as u32 {
        return Err(BaseRejectReason::RecordLength);
    }
    let record_count = u64::from_le_bytes(header[32..40].try_into().unwrap());
    let applied_seq = u64::from_le_bytes(header[40..48].try_into().unwrap());
    let mut store_id = [0u8; 16];
    store_id.copy_from_slice(&header[48..64]);
    if store_id != expected_store_id {
        return Err(BaseRejectReason::StoreId);
    }
    let expected_len = (BASE_HEADER_LEN as u64)
        .checked_add(
            record_count
                .checked_mul(BASE_RECORD_LEN as u64)
                .ok_or(BaseRejectReason::RecordCount)?,
        )
        .ok_or(BaseRejectReason::RecordCount)?;
    if expected_len != file_len {
        return Err(BaseRejectReason::RecordCount);
    }
    let count = usize::try_from(record_count).map_err(|_| BaseRejectReason::RecordCount)?;
    let mut records = BaseArrayBuilder::with_capacity(count);
    let mut digest = Sha256::new();
    let mut buffer = Vec::with_capacity(IO_RECORDS * BASE_RECORD_LEN);
    let mut previous = 0u64;
    let mut remaining = count;
    while remaining > 0 {
        let chunk = remaining.min(IO_RECORDS);
        buffer.resize(chunk * BASE_RECORD_LEN, 0);
        reader
            .read_exact(&mut buffer)
            .map_err(|_| BaseRejectReason::BodyShort)?;
        digest.update(&buffer);
        for bytes in buffer.chunks_exact(BASE_RECORD_LEN) {
            let item_id = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
            if item_id == 0 || item_id <= previous {
                return Err(BaseRejectReason::RecordOrder);
            }
            previous = item_id;
            let mut signature = [0u8; 32];
            signature.copy_from_slice(&bytes[8..40]);
            records.push(SearchRecord {
                item_id,
                signature,
                quality: bytes[40],
                revision: u32::from_le_bytes(bytes[44..48].try_into().unwrap()),
            });
        }
        remaining -= chunk;
    }
    let expected_checksum: [u8; 32] = header[64..96].try_into().unwrap();
    let actual_checksum: [u8; 32] = digest.finalize().into();
    if actual_checksum != expected_checksum {
        return Err(BaseRejectReason::Checksum);
    }
    Ok(records.finish(store_id, applied_seq))
}

#[cfg(feature = "dev-tools")]
pub(crate) fn read_book_query_benchmark_base(
    path: &Path,
    expected_store_id: [u8; 16],
) -> Result<Arc<SearchSnapshot>, BaseRejectReason> {
    read_base(path, expected_store_id)
        .map(SearchSnapshot::from_base)
        .map(Arc::new)
}

fn write_base(path: &Path, base: &BaseArray) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "similar base has no parent".to_owned())?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("base directory create failed: {error}"))?;
    let temp = parent.join(format!(
        ".{BASE_FILE}.{}.{}.tmp",
        std::process::id(),
        TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| format!("base temp create failed: {error}"))?;
        let mut writer = BufWriter::new(file);
        writer
            .write_all(&[0; BASE_HEADER_LEN])
            .map_err(|error| format!("base header reserve failed: {error}"))?;
        let mut digest = Sha256::new();
        let mut buffer = Vec::with_capacity(IO_RECORDS * BASE_RECORD_LEN);
        let mut records = base.iter();
        while records.len() > 0 {
            buffer.clear();
            for record in records.by_ref().take(IO_RECORDS) {
                buffer.extend_from_slice(&encode_record(record));
            }
            writer
                .write_all(&buffer)
                .map_err(|error| format!("base body write failed: {error}"))?;
            digest.update(&buffer);
        }
        let header = BaseHeader {
            hash_version: current_hash_version(),
            proxy_version: dupe::PROXY_VERSION,
            record_count: base.len() as u64,
            applied_seq: base.applied_seq,
            store_id: base.store_id,
            body_sha256: digest.finalize().into(),
        };
        writer
            .seek(SeekFrom::Start(0))
            .and_then(|_| writer.write_all(&header.encode()))
            .and_then(|_| writer.flush())
            .map_err(|error| format!("base header write failed: {error}"))?;
        writer
            .get_ref()
            .sync_all()
            .map_err(|error| format!("base sync failed: {error}"))?;
        // No reader/writer handle may survive replacement or escape to the next owner operation.
        drop(writer);
        #[cfg(test)]
        startup_investigation_probe::hit(path, startup_investigation_probe::Phase::BeforeReplace);
        let result = replace_file_atomic(&temp, path)
            .map_err(|error| format!("base publish failed: {error}"));
        #[cfg(test)]
        startup_investigation_probe::hit(path, startup_investigation_probe::Phase::AfterReplace);
        result
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn encode_record(record: SearchRecord) -> [u8; BASE_RECORD_LEN] {
    let mut bytes = [0u8; BASE_RECORD_LEN];
    bytes[0..8].copy_from_slice(&record.item_id.to_le_bytes());
    bytes[8..40].copy_from_slice(&record.signature);
    bytes[40] = record.quality;
    bytes[44..48].copy_from_slice(&record.revision.to_le_bytes());
    bytes
}

#[cfg(windows)]
fn replace_file_atomic(temp: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::PCWSTR;
    let temp = temp
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let destination = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    unsafe {
        MoveFileExW(
            PCWSTR(temp.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| std::io::Error::other(error.to_string()))
}

#[cfg(not(windows))]
fn replace_file_atomic(temp: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::rename(temp, destination)
}

fn db_error(error: rusqlite::Error) -> String {
    format!("similar.db: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::similar_db::{ItemKind, SimilarBookReader, StoredItem};
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    fn record(item_id: u64, marker: u8, revision: u32) -> SearchRecord {
        SearchRecord {
            item_id,
            signature: [marker; 32],
            quality: 50,
            revision,
        }
    }

    fn db_item(key: &str, marker: u8) -> StoredItem {
        StoredItem {
            item_key: key.to_owned(),
            kind: ItemKind::Image,
            container_key: None,
            page_index: None,
            mtime: 10,
            file_size: 20,
            hash_version: current_hash_version(),
            pdq256: [marker; 32],
            quality: 50,
            width: 100,
            height: 80,
            format: 1,
        }
    }

    fn empty_snapshot(base_seq: u64, applied_seq: u64, store_id: [u8; 16]) -> SearchSnapshot {
        SearchSnapshot {
            base: Arc::new(BaseArray::from_records([], store_id, base_seq)),
            delta: Arc::from([]),
            superseded: Arc::from([]),
            applied_seq,
        }
    }

    #[test]
    fn book_read_snapshot_prefers_the_existing_mih_base_on_an_exact_rank_tie() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("similar.db");
        let db = SimilarDb::open_at(&path).unwrap();
        db.upsert_loose_item(&db_item("one", 1)).unwrap();
        let store_id = db.search_store_id().unwrap();
        let read_seq = db.load_item_changes_after(0).unwrap().latest_seq;
        drop(db);

        let first = Arc::new(empty_snapshot(read_seq, read_seq, store_id));
        let preferred = Arc::new(empty_snapshot(read_seq, read_seq, store_id));
        let mut reader = SimilarBookReader::open_at(&path).unwrap().unwrap();
        let selected = reader
            .with_snapshot(Arc::new(AtomicBool::new(false)), |read| {
                snapshot_for_book_read(
                    read,
                    &[Arc::clone(&first), Arc::clone(&preferred)],
                    Some(&preferred.base),
                )
            })
            .unwrap();
        assert!(Arc::ptr_eq(&selected, &preferred));
    }

    #[test]
    fn book_read_snapshot_follows_the_selected_base_to_the_transaction_sequence() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("similar.db");
        let db = SimilarDb::open_at(&path).unwrap();
        db.upsert_loose_item(&db_item("one", 1)).unwrap();
        let base_rows = db.load_base_search_rows(current_hash_version()).unwrap();
        let base = Arc::new(base_rows);
        let candidate = Arc::new(SearchSnapshot {
            base: Arc::clone(&base),
            delta: Arc::from([]),
            superseded: vec![0; base.len().div_ceil(64)].into(),
            applied_seq: base.applied_seq,
        });
        db.upsert_loose_item(&db_item("two", 2)).unwrap();
        let read_seq = db.load_item_changes_after(0).unwrap().latest_seq;
        drop(db);

        let mut reader = SimilarBookReader::open_at(&path).unwrap().unwrap();
        let selected = reader
            .with_snapshot(Arc::new(AtomicBool::new(false)), |read| {
                snapshot_for_book_read(read, &[Arc::clone(&candidate)], Some(&base))
            })
            .unwrap();
        assert_eq!(selected.applied_seq, read_seq);
        assert!(Arc::ptr_eq(&selected.base, &base));
        assert_eq!(selected.record_count(), 2);
        assert_eq!(selected.delta.len(), 1);
    }

    #[test]
    fn highest_rank_history_gap_builds_the_current_private_base() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("similar.db");
        let db = SimilarDb::open_at(&path).unwrap();
        db.upsert_loose_item(&db_item("one", 1)).unwrap();
        db.upsert_loose_item(&db_item("two", 2)).unwrap();
        let store_id = db.search_store_id().unwrap();
        db.upsert_loose_item(&db_item("three", 3)).unwrap();
        db.prune_item_changes_through(2).unwrap();
        let before_seq = db.load_item_changes_after(0).unwrap().latest_seq;
        let expected = db
            .load_base_search_rows(current_hash_version())
            .unwrap()
            .iter()
            .collect::<Vec<_>>();
        assert_eq!(before_seq, 3);

        // Highest rank (base 1, snapshot 1) needs pruned seq 2. The lower-ranked candidate could
        // follow seq 2 -> 3, but choosing it would move back to an older base derivation.
        let highest = Arc::new(empty_snapshot(1, 1, store_id));
        let lower_followable = Arc::new(empty_snapshot(0, 2, store_id));
        let mut reader = SimilarBookReader::open_at(&path).unwrap().unwrap();
        let selected = reader
            .with_snapshot(Arc::new(AtomicBool::new(false)), |read| {
                snapshot_for_book_read(
                    read,
                    &[Arc::clone(&lower_followable), Arc::clone(&highest)],
                    Some(&lower_followable.base),
                )
            })
            .unwrap();

        assert_eq!(selected.base.applied_seq, before_seq);
        assert_eq!(selected.applied_seq, before_seq);
        assert_eq!(selected.base.iter().collect::<Vec<_>>(), expected);
        assert!(!Arc::ptr_eq(&selected.base, &highest.base));
        assert!(!Arc::ptr_eq(&selected.base, &lower_followable.base));
        assert!(!base_path(temp.path()).exists());
        assert_eq!(
            db.load_item_changes_after(0).unwrap().latest_seq,
            before_seq
        );
    }

    #[test]
    fn invalid_book_read_candidates_use_a_same_transaction_private_base() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("similar.db");
        let db = SimilarDb::open_at(&path).unwrap();
        db.upsert_loose_item(&db_item("one", 1)).unwrap();
        let store_id = db.search_store_id().unwrap();
        let read_seq = db.load_item_changes_after(0).unwrap().latest_seq;
        let wrong_store = Arc::new(empty_snapshot(read_seq, read_seq, [9; 16]));
        let future = Arc::new(empty_snapshot(read_seq + 1, read_seq + 1, store_id));
        drop(db);

        let mut reader = SimilarBookReader::open_at(&path).unwrap().unwrap();
        let selected = reader
            .with_snapshot(Arc::new(AtomicBool::new(false)), |read| {
                snapshot_for_book_read(read, &[wrong_store, future], None)
            })
            .unwrap();
        assert_eq!(selected.base.store_id, store_id);
        assert_eq!(selected.applied_seq, read_seq);
        assert_eq!(selected.record_count(), 1);
        assert!(!base_path(temp.path()).exists());
    }

    #[test]
    fn checked_delta_application_propagates_cancellation_instead_of_history_loss() {
        let mut snapshot = empty_snapshot(0, 0, [2; 16]);
        snapshot.delta = (0..8)
            .map(|index| DeltaEntry {
                item_id: 1_000 + index,
                seq: 0,
                record: None,
            })
            .collect::<Vec<_>>()
            .into();
        snapshot.superseded = vec![0; 2].into();
        let changes = (1..=128)
            .map(|seq| crate::similar_db::ItemChange {
                seq,
                item_id: seq,
                op: ItemChangeOp::Add,
                revision: Some(1),
                signature: Some([seq as u8; 32]),
                quality: Some(50),
            })
            .collect::<Vec<_>>();
        let checks = AtomicUsize::new(0);
        let result = apply_change_batch_checked(
            &snapshot,
            ItemChangeBatch {
                latest_seq: 128,
                first_available_seq: Some(1),
                changes,
            },
            || {
                if checks.fetch_add(1, Ordering::Relaxed) >= 145 {
                    Err("cancelled")
                } else {
                    Ok(())
                }
            },
        );
        assert!(matches!(result, Err(ApplyChangeError::Check("cancelled"))));
        assert_eq!(checks.load(Ordering::Relaxed), 146);
    }

    #[test]
    fn published_parts_are_replaced_without_mutation() {
        let base = BaseArray::from_records(vec![record(1, 1, 1)], [2; 16], 1);
        let first = Arc::new(SearchSnapshot::from_base(base));
        let batch = ItemChangeBatch {
            latest_seq: 2,
            first_available_seq: Some(2),
            changes: vec![crate::similar_db::ItemChange {
                seq: 2,
                item_id: 1,
                op: ItemChangeOp::Update,
                revision: Some(2),
                signature: Some([9; 32]),
                quality: Some(50),
            }],
        };
        let second = apply_change_batch(&first, batch).unwrap().unwrap();
        assert_eq!(first.base.record(0), Some(record(1, 1, 1)));
        assert!(first.delta.is_empty());
        assert!(!first.base_record_is_superseded(0));
        assert_eq!(second.delta[0].record.unwrap(), record(1, 9, 2));
        assert!(second.base_record_is_superseded(0));
    }

    #[test]
    fn delete_hides_base_record() {
        let base = BaseArray::from_records(vec![record(1, 1, 1)], [2; 16], 1);
        let snapshot = SearchSnapshot::from_base(base);
        let batch = ItemChangeBatch {
            latest_seq: 2,
            first_available_seq: Some(2),
            changes: vec![crate::similar_db::ItemChange {
                seq: 2,
                item_id: 1,
                op: ItemChangeOp::Delete,
                revision: None,
                signature: None,
                quality: None,
            }],
        };
        let updated = apply_change_batch(&snapshot, batch).unwrap().unwrap();
        assert!(updated.base_record_is_superseded(0));
        assert!(updated.delta[0].record.is_none());
        assert!(compacted_base(&updated).is_empty());
    }

    #[test]
    fn missing_history_is_detected() {
        let base = BaseArray::from_records(Vec::new(), [2; 16], 3);
        let snapshot = SearchSnapshot::from_base(base);
        let batch = ItemChangeBatch {
            latest_seq: 5,
            first_available_seq: Some(5),
            changes: vec![crate::similar_db::ItemChange {
                seq: 5,
                item_id: 1,
                op: ItemChangeOp::Add,
                revision: Some(1),
                signature: Some([1; 32]),
                quality: Some(1),
            }],
        };
        assert!(matches!(
            apply_change_batch(&snapshot, batch),
            Err(MissingHistory)
        ));
    }

    #[test]
    fn base_round_trips_and_stale_content_is_still_accepted() {
        let temp = tempfile::tempdir().unwrap();
        let path = base_path(temp.path());
        let base = BaseArray::from_records(vec![record(1, 3, 4), record(8, 9, 2)], [7; 16], 12);
        write_base(&path, &base).unwrap();

        let loaded = read_base(&path, [7; 16]).unwrap();
        assert_eq!(
            loaded.iter().collect::<Vec<_>>(),
            base.iter().collect::<Vec<_>>()
        );
        assert_eq!(loaded.applied_seq, 12);
        assert_eq!(loaded.store_id, [7; 16]);
    }

    #[test]
    fn book_query_base_soa_preserves_legacy_bytes_across_io_chunks() {
        let temp = tempfile::tempdir().unwrap();
        let path = base_path(temp.path());
        let records = (0..IO_RECORDS + 3)
            .map(|row| SearchRecord {
                item_id: (1u64 << 40) + row as u64 * 3,
                signature: std::array::from_fn(|byte| (row + byte * 17) as u8),
                quality: if row % 2 == 0 { 0 } else { u8::MAX },
                revision: u32::MAX - row as u32,
            })
            .collect::<Vec<_>>();
        let base =
            BaseArray::from_records(records.iter().copied(), [0xa5; 16], 0x1234_5678_9abc_def0);

        // Independent encoding of the pre-SoA v1 layout: 96-byte header,
        // followed by 48-byte AoS records, including the three reserved zeros.
        let mut body = Vec::new();
        for record in &records {
            body.extend_from_slice(&record.item_id.to_le_bytes());
            body.extend_from_slice(&record.signature);
            body.push(record.quality);
            body.extend_from_slice(&[0; 3]);
            body.extend_from_slice(&record.revision.to_le_bytes());
        }
        let mut expected = Vec::new();
        expected.extend_from_slice(b"MIVSIMB1");
        expected.extend_from_slice(&1u32.to_le_bytes());
        expected.extend_from_slice(&96u32.to_le_bytes());
        expected.extend_from_slice(&current_hash_version().to_le_bytes());
        expected.extend_from_slice(&dupe::PROXY_VERSION.to_le_bytes());
        expected.extend_from_slice(&48u32.to_le_bytes());
        expected.extend_from_slice(&(records.len() as u64).to_le_bytes());
        expected.extend_from_slice(&base.applied_seq.to_le_bytes());
        expected.extend_from_slice(&base.store_id);
        expected.extend_from_slice(&Sha256::digest(&body));
        expected.extend_from_slice(&body);

        write_base(&path, &base).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        let loaded = read_base(&path, base.store_id).unwrap();
        assert_eq!(loaded.iter().collect::<Vec<_>>(), records);
        assert_eq!(loaded.store_id, base.store_id);
        assert_eq!(loaded.applied_seq, base.applied_seq);
        write_base(&path, &loaded).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected);
    }

    #[test]
    fn book_query_base_soa_accessors_and_row_memory_match_records() {
        assert_eq!(size_of::<[u8; 32]>(), 32);
        assert_eq!(size_of::<SearchRecordMeta>(), 16);
        assert!(size_of::<[u8; 32]>() + size_of::<SearchRecordMeta>() <= 48);
        let records = [record(1, 0, u32::MAX), record(7, 255, 0)];
        let base = BaseArray::from_records(records, [4; 16], 9);
        assert_eq!(base.len(), records.len());
        assert!(!base.is_empty());
        assert_eq!(base.iter().collect::<Vec<_>>(), records);
        assert_eq!(
            base.iter().rev().collect::<Vec<_>>(),
            records.into_iter().rev().collect::<Vec<_>>()
        );
        for (row, record) in records.iter().enumerate() {
            assert_eq!(base.signature(row), Some(&record.signature));
            assert_eq!(&base.signatures()[row], &record.signature);
            assert_eq!(base.record(row), Some(*record));
            assert_eq!(base.meta(row).unwrap().item_id, record.item_id);
            assert_eq!(base.meta(row).unwrap().revision, record.revision);
            assert_eq!(base.meta(row).unwrap().quality, record.quality);
            assert_eq!(base.binary_search_item_id(record.item_id), Ok(row));
        }
        assert_eq!(base.signature(records.len()), None);
        assert_eq!(base.meta(records.len()), None);
        assert_eq!(base.record(records.len()), None);
        assert_eq!(base.binary_search_item_id(2), Err(1));
        let empty = BaseArray::from_records([], [0; 16], 0);
        assert!(empty.is_empty());
        assert_eq!(empty.iter().len(), 0);
        assert_eq!(empty.record(0), None);
    }

    #[test]
    fn book_query_base_soa_conversion_checks_cancellation_before_publication() {
        let checks = AtomicUsize::new(0);
        let result = BaseArray::from_records_checked(
            (1..=4000).map(|id| record(id, id as u8, 1)),
            [4; 16],
            9,
            || {
                if checks.fetch_add(1, Ordering::Relaxed) >= 2 {
                    Err("cancelled")
                } else {
                    Ok(())
                }
            },
        );
        assert!(matches!(result, Err("cancelled")));
        assert_eq!(checks.load(Ordering::Relaxed), 3);
        let retry =
            BaseArray::from_records((1..=4000).map(|id| record(id, id as u8, 1)), [4; 16], 9);
        assert_eq!(retry.len(), 4000);
        assert_eq!(retry.record(3999), Some(record(4000, 4000u64 as u8, 1)));
    }

    #[test]
    fn book_query_sqlite_soa_readers_mount_without_copying_rows() {
        fn mount(base: BaseArray) -> SearchSnapshot {
            let signatures = base.signatures().as_ptr();
            let metadata = base.meta(0).map(std::ptr::from_ref);
            let store_id = base.store_id;
            let applied_seq = base.applied_seq;
            let snapshot = SearchSnapshot::from_base(base);
            assert_eq!(snapshot.base.signatures().as_ptr(), signatures);
            assert_eq!(snapshot.base.meta(0).map(std::ptr::from_ref), metadata);
            assert_eq!(snapshot.base.store_id, store_id);
            assert_eq!(snapshot.applied_seq, applied_seq);
            snapshot
        }

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("similar.db");
        let db = SimilarDb::open_at(&path).unwrap();
        for index in 0..7 {
            let mut item = db_item(&format!("item-{index}"), index as u8);
            item.quality = if index == 0 { 0 } else { 50 };
            db.upsert_loose_item(&item).unwrap();
        }
        let rows = db.load_base_search_rows(current_hash_version()).unwrap();
        let expected = rows.iter().collect::<Vec<_>>(); // Small fixture oracle only.
        let direct = mount(rows);
        assert_eq!(direct.record_count(), 7);

        let mut reader = SimilarBookReader::open_at(&path).unwrap().unwrap();
        reader
            .with_snapshot(Arc::new(AtomicBool::new(false)), |read| {
                let rows = read.load_base_search_rows(current_hash_version())?;
                let mounted = mount(rows);
                assert_eq!(mounted.base.iter().collect::<Vec<_>>(), expected);
                assert_eq!(mounted.base.store_id, read.metadata().store_id);
                assert_eq!(mounted.applied_seq, read.metadata().read_seq);
                let private = private_snapshot_for_book_read(read)?;
                assert_eq!(private.base.iter().collect::<Vec<_>>(), expected);
                assert_eq!(private.base.store_id, mounted.base.store_id);
                assert_eq!(private.applied_seq, mounted.applied_seq);
                Ok(())
            })
            .unwrap();
        assert!(!base_path(temp.path()).exists());
    }

    #[test]
    fn legacy_rowid_sidecar_is_discarded() {
        let temp = tempfile::tempdir().unwrap();
        let legacy = temp.path().join(LEGACY_SIDECAR_FILE);
        std::fs::write(&legacy, b"old rowid format").unwrap();
        assert!(retire_legacy_sidecar(temp.path()).unwrap());
        assert!(!legacy.exists());
        assert!(!retire_legacy_sidecar(temp.path()).unwrap());
    }

    fn fallback_after_header_or_body_mutation(mutate: impl FnOnce(&mut [u8])) -> BaseRejectReason {
        let temp = tempfile::tempdir().unwrap();
        let path = base_path(temp.path());
        let db = SimilarDb::open_at(&SimilarDb::db_path_at(temp.path())).unwrap();
        let store_id = db.search_store_id().unwrap();
        let base = BaseArray::from_records(vec![record(1, 3, 4)], store_id, 12);
        write_base(&path, &base).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        mutate(&mut bytes);
        std::fs::write(&path, bytes).unwrap();
        let loaded = load_or_rebuild(&db, &path).unwrap();
        assert_eq!(loaded.source, LoadSource::Sqlite);
        assert!(loaded.snapshot.base.is_empty());
        loaded.rejected.unwrap()
    }

    #[test]
    fn base_rejection_reasons_are_distinct() {
        assert_eq!(
            fallback_after_header_or_body_mutation(|bytes| bytes[48] ^= 1),
            BaseRejectReason::StoreId
        );
        assert_eq!(
            fallback_after_header_or_body_mutation(|bytes| bytes[16] ^= 1),
            BaseRejectReason::HashVersion
        );
        assert_eq!(
            fallback_after_header_or_body_mutation(|bytes| bytes[24] ^= 1),
            BaseRejectReason::ProxyVersion
        );
        assert_eq!(
            fallback_after_header_or_body_mutation(|bytes| {
                bytes[32..40].copy_from_slice(&2u64.to_le_bytes());
            }),
            BaseRejectReason::RecordCount
        );
        assert_eq!(
            fallback_after_header_or_body_mutation(|bytes| bytes[BASE_HEADER_LEN + 8] ^= 1),
            BaseRejectReason::Checksum
        );
    }

    #[test]
    fn compaction_keeps_changes_that_arrived_after_its_cutoff() {
        let old_base = BaseArray::from_records(vec![record(1, 1, 1)], [2; 16], 1);
        let first = SearchSnapshot::from_base(old_base);
        let through_two = apply_change_batch(
            &first,
            ItemChangeBatch {
                latest_seq: 2,
                first_available_seq: Some(2),
                changes: vec![crate::similar_db::ItemChange {
                    seq: 2,
                    item_id: 2,
                    op: ItemChangeOp::Add,
                    revision: Some(1),
                    signature: Some([2; 32]),
                    quality: Some(50),
                }],
            },
        )
        .unwrap()
        .unwrap();
        let compacted_at_two = compacted_base(&through_two);
        let through_three = apply_change_batch(
            &through_two,
            ItemChangeBatch {
                latest_seq: 3,
                first_available_seq: Some(3),
                changes: vec![crate::similar_db::ItemChange {
                    seq: 3,
                    item_id: 3,
                    op: ItemChangeOp::Add,
                    revision: Some(1),
                    signature: Some([3; 32]),
                    quality: Some(50),
                }],
            },
        )
        .unwrap()
        .unwrap();

        let published = snapshot_on_new_base(&through_three, Arc::new(compacted_at_two)).unwrap();
        assert_eq!(published.base.applied_seq, 2);
        assert_eq!(published.applied_seq, 3);
        assert_eq!(published.delta.len(), 1);
        assert_eq!(published.delta[0].item_id, 3);
        assert_eq!(compacted_base(&published).len(), 3);
    }

    #[test]
    fn older_compaction_cannot_replace_a_newer_base() {
        let current =
            SearchSnapshot::from_base(BaseArray::from_records(vec![record(1, 1, 2)], [2; 16], 8));
        let stale = Arc::new(BaseArray::from_records(vec![record(1, 1, 1)], [2; 16], 7));
        assert!(matches!(
            snapshot_on_new_base(&current, stale),
            Err(MissingHistory)
        ));
    }

    fn scale_generation_copy_dir() -> PathBuf {
        use std::os::windows::fs::MetadataExt;

        let run = std::env::var_os("MIV_BOOK_QUERY_SCALE_RUN_DIR")
            .map(PathBuf::from)
            .expect("set MIV_BOOK_QUERY_SCALE_RUN_DIR to the prepared fresh run directory");
        let run = std::fs::canonicalize(&run).expect("scale run directory must already exist");
        let directory = std::fs::canonicalize(run.join("generation-compaction"))
            .expect("prepared generation-compaction copy is missing");
        assert_eq!(directory.parent(), Some(run.as_path()));
        for ancestor in directory.ancestors() {
            let metadata = std::fs::symlink_metadata(ancestor).unwrap();
            assert_eq!(
                metadata.file_attributes() & 0x400,
                0,
                "fixture ancestors must not be reparse points: {}",
                ancestor.display()
            );
            if ancestor == run {
                break;
            }
        }
        let names = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            ["copy-manifest.json", "similar.base", "similar.db"]
                .into_iter()
                .map(str::to_owned)
                .collect()
        );
        directory
    }

    fn file_sha256(path: &Path) -> String {
        let mut reader = BufReader::new(File::open(path).unwrap());
        let mut digest = Sha256::new();
        let mut buffer = vec![0u8; 1024 * 1024];
        loop {
            let read = reader.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
        }
        format!("{:x}", digest.finalize())
    }

    fn scale_fixture_input(role: &str, path: &Path) -> serde_json::Value {
        let metadata = std::fs::metadata(path).unwrap();
        assert!(metadata.is_file());
        serde_json::json!({
            "role": role,
            "file": path.file_name().unwrap().to_string_lossy(),
            "bytes": metadata.len(),
            "sha256": file_sha256(path),
        })
    }

    fn finish_scale_database(path: &Path) {
        let connection = rusqlite::Connection::open(path).unwrap();
        let journal: String = connection
            .query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal.to_ascii_lowercase(), "delete");
        let quick_check: String = connection
            .query_row("PRAGMA quick_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(quick_check, "ok");
        drop(connection);
        assert!(!path.with_file_name("similar.db-wal").exists());
        assert!(!path.with_file_name("similar.db-shm").exists());
        assert!(!path.with_file_name("similar.db-journal").exists());
    }

    fn write_scale_manifest(path: &Path, value: &serde_json::Value) {
        let manifest = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .unwrap();
        serde_json::to_writer_pretty(manifest, value).unwrap();
    }

    fn copy_file_create_new(source: &Path, destination: &Path) {
        let mut source = File::open(source).unwrap();
        let destination = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .unwrap();
        let mut destination = BufWriter::new(destination);
        std::io::copy(&mut source, &mut destination).unwrap();
        destination.flush().unwrap();
        destination.get_ref().sync_all().unwrap();
    }

    fn scale_loose_item(index: usize, record: SearchRecord) -> StoredItem {
        StoredItem {
            item_key: format!("c:/miv-scale-generation/loose-{index:05}.png"),
            kind: ItemKind::Image,
            container_key: None,
            page_index: None,
            mtime: 100 + index as i64,
            file_size: 1_000 + index as i64,
            hash_version: current_hash_version(),
            pdq256: record.signature,
            quality: record.quality,
            width: 100,
            height: 100,
            format: 1,
        }
    }

    #[test]
    #[ignore = "mutates only a guarded fresh copy to generate the 65,535/65,536 generation boundary"]
    fn generate_and_verify_compaction_generation_fixture() {
        let directory = scale_generation_copy_dir();
        let db_path = directory.join("similar.db");
        let base_path = directory.join("similar.base");
        let expected_db_sha = std::env::var("MIV_BOOK_QUERY_GENERATION_SOURCE_DB_SHA256")
            .expect("set expected source database SHA-256")
            .to_ascii_lowercase();
        let expected_base_sha = std::env::var("MIV_BOOK_QUERY_GENERATION_SOURCE_BASE_SHA256")
            .expect("set expected source base SHA-256")
            .to_ascii_lowercase();
        let expected_read_seq: u64 = std::env::var("MIV_BOOK_QUERY_GENERATION_EXPECTED_READ_SEQ")
            .expect("set expected read sequence")
            .parse()
            .unwrap();
        assert_eq!(expected_read_seq, 9_852);
        assert_eq!(file_sha256(&db_path), expected_db_sha);
        assert_eq!(file_sha256(&base_path), expected_base_sha);
        let copy_manifest: serde_json::Value =
            serde_json::from_reader(File::open(directory.join("copy-manifest.json")).unwrap())
                .unwrap();
        assert_eq!(
            copy_manifest["source_db_sha256"].as_str(),
            Some(expected_db_sha.as_str())
        );
        assert_eq!(
            copy_manifest["source_base_sha256"].as_str(),
            Some(expected_base_sha.as_str())
        );
        let mut header = [0u8; 20];
        File::open(&db_path)
            .unwrap()
            .read_exact(&mut header)
            .unwrap();
        assert_eq!((&header[18..20]), &[1, 1]);
        assert!(!directory.join("similar.db-wal").exists());
        assert!(!directory.join("similar.db-shm").exists());

        let db = SimilarDb::open_at(&db_path).unwrap();
        let store_id = db.search_store_id().unwrap();
        let original = read_base(&base_path, store_id).unwrap();
        assert_eq!(original.applied_seq, 0);
        let read_seq = db.load_item_changes_after(0).unwrap().latest_seq;
        assert_eq!(read_seq, expected_read_seq);
        let baseline = rebuild_from_sqlite(&db, &base_path).unwrap();
        assert_eq!(baseline.base.applied_seq, expected_read_seq);
        assert_eq!(baseline.applied_seq, expected_read_seq);
        assert!(baseline.delta.is_empty());
        assert_eq!(baseline.compaction_threshold(), 65_536);
        let retained_base_path = directory.join("similar.base.retained-seq9852");
        copy_file_create_new(&base_path, &retained_base_path);

        let mut unique = std::collections::BTreeSet::new();
        let mut seeds = Vec::with_capacity(4_096);
        for record in baseline.base.iter() {
            if record.quality > 0 && unique.insert(record.signature) {
                seeds.push(record);
                if seeds.len() == 4_096 {
                    break;
                }
            }
        }
        assert_eq!(
            seeds.len(),
            4_096,
            "real base must provide distributed eligible signatures"
        );
        for index in 0..65_535usize {
            assert!(
                db.upsert_loose_item(&scale_loose_item(index, seeds[index % seeds.len()]))
                    .unwrap()
            );
        }
        let batch = db.load_item_changes_after(expected_read_seq).unwrap();
        assert_eq!(batch.changes.len(), 65_535);
        assert_eq!(batch.latest_seq - expected_read_seq, 65_535);
        let after_65_535 = apply_change_batch(&baseline, batch).unwrap().unwrap();
        assert_eq!(after_65_535.delta.len(), 65_535);
        assert_eq!(after_65_535.compaction_threshold(), 65_536);
        assert!(!after_65_535.should_compact());

        drop(db);
        finish_scale_database(&db_path);
        let delta_65_535_dir = directory.join("delta-65535");
        std::fs::create_dir(&delta_65_535_dir).unwrap();
        let delta_65_535_db_path = delta_65_535_dir.join("similar.db");
        let delta_65_535_base_path = delta_65_535_dir.join("similar.base");
        let source_db_sha = file_sha256(&db_path);
        let source_base_sha = file_sha256(&base_path);
        let source_db_bytes = std::fs::metadata(&db_path).unwrap().len();
        let source_base_bytes = std::fs::metadata(&base_path).unwrap().len();
        copy_file_create_new(&db_path, &delta_65_535_db_path);
        copy_file_create_new(&base_path, &delta_65_535_base_path);
        let delta_65_535_db = scale_fixture_input("database", &delta_65_535_db_path);
        let delta_65_535_base = scale_fixture_input("base", &delta_65_535_base_path);
        assert_eq!(
            delta_65_535_db["sha256"].as_str(),
            Some(source_db_sha.as_str())
        );
        assert_eq!(
            delta_65_535_base["sha256"].as_str(),
            Some(source_base_sha.as_str())
        );
        assert_eq!(delta_65_535_db["bytes"].as_u64(), Some(source_db_bytes));
        assert_eq!(delta_65_535_base["bytes"].as_u64(), Some(source_base_bytes));
        write_scale_manifest(
            &delta_65_535_dir.join("fixture.json"),
            &serde_json::json!({
                "schema": 1,
                "fixture": "generation-delta-65535",
                "source_read_seq": expected_read_seq,
                "read_seq": after_65_535.applied_seq,
                "threshold": after_65_535.compaction_threshold(),
                "distinct_changes": after_65_535.delta.len(),
                "should_compact": after_65_535.should_compact(),
                "inputs": [delta_65_535_db, delta_65_535_base],
                "journal_mode": "delete",
            }),
        );

        let db = SimilarDb::open_at(&db_path).unwrap();
        assert_eq!(db.search_store_id().unwrap(), store_id);
        assert_eq!(
            db.load_item_changes_after(expected_read_seq)
                .unwrap()
                .latest_seq,
            after_65_535.applied_seq
        );

        assert!(
            db.upsert_loose_item(&scale_loose_item(65_535, seeds[65_535 % seeds.len()]))
                .unwrap()
        );
        let batch = db
            .load_item_changes_after(after_65_535.applied_seq)
            .unwrap();
        assert_eq!(batch.changes.len(), 1);
        let after_65_536 = apply_change_batch(&after_65_535, batch).unwrap().unwrap();
        assert_eq!(after_65_536.delta.len(), 65_536);
        assert_eq!(after_65_536.applied_seq - expected_read_seq, 65_536);
        assert_eq!(after_65_536.compaction_threshold(), 65_536);
        assert!(after_65_536.should_compact());

        let compacted = compacted_base(&after_65_536);
        assert_eq!(compacted.applied_seq, after_65_536.applied_seq);
        write_compacted_base(&base_path, &compacted).unwrap();
        let published = snapshot_on_new_base(&after_65_536, Arc::new(compacted)).unwrap();
        assert_eq!(published.base.applied_seq, after_65_536.applied_seq);
        assert_eq!(published.applied_seq, after_65_536.applied_seq);
        assert!(published.delta.is_empty());
        assert!(!published.should_compact());
        let final_seq = published.applied_seq;
        let final_records = published.base.len();
        drop(db);
        finish_scale_database(&db_path);
        let final_inputs = [
            scale_fixture_input("database", &db_path),
            scale_fixture_input("active_base", &base_path),
            scale_fixture_input("retained_base", &retained_base_path),
        ];

        write_scale_manifest(
            &directory.join("fixture.json"),
            &serde_json::json!({
                "schema": 1,
                "fixture": "generation-compaction-65535-65536",
                "source_read_seq": expected_read_seq,
                "threshold": 65_536,
                "first_distinct_changes": 65_535,
                "first_should_compact": false,
                "second_distinct_changes": 65_536,
                "second_should_compact": true,
                "signature_seed_count": seeds.len(),
                "signature_quality_min": seeds.iter().map(|record| record.quality).min(),
                "final_read_seq": final_seq,
                "final_records": final_records,
                "active_base": "similar.base",
                "retained_base": "similar.base.retained-seq9852",
                "delta_65535_manifest": "delta-65535/fixture.json",
                "inputs": final_inputs,
                "journal_mode": "delete",
            }),
        );
    }
}
