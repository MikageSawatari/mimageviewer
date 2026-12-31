//! Serialized, lazy disk cache for completed stem separation results.
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use super::opus::{INITIAL_PADDING, OPUS_RATE, OpusPart, PACKET_FRAMES};
use super::{StemData, StemMode};

pub(crate) const FORMAT_VERSION: u32 = 1;
const MAGIC: &[u8; 8] = b"MIVSTEM\0";
const HEADER_SIZE: u64 = 8 + 4 + 8 + 8 + 4;
const MAX_FRAMES: usize = 2 * 60 * 60 * OPUS_RATE as usize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StemKey {
    pub path_key: String,
    /// Milliseconds.
    pub mtime: i64,
    pub source_size: u64,
    pub stream_index: usize,
    pub mode: StemMode,
    pub model_version: String,
    pub format_version: u32,
}

fn mode_id(mode: StemMode) -> u32 {
    match mode {
        StemMode::Vocals => 2,
        StemMode::Four => 4,
    }
}

impl StemKey {
    pub(super) fn capture(
        path: &Path,
        stream_index: usize,
        mode: StemMode,
        model_version: String,
    ) -> io::Result<Self> {
        let meta = fs::metadata(path)?;
        if !meta.is_file() {
            return Err(invalid());
        }
        Ok(Self {
            // The same path on two drives is two songs.
            path_key: crate::path_key::normalize_keep_drive(path),
            mtime: meta
                .modified()?
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_millis() as i64),
            source_size: meta.len(),
            stream_index,
            mode,
            model_version,
            format_version: FORMAT_VERSION,
        })
    }

    pub fn id(&self) -> String {
        let mut hash = Sha256::new();
        for bytes in [self.path_key.as_bytes(), self.model_version.as_bytes()] {
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
        hash.update(self.mtime.to_le_bytes());
        hash.update(self.source_size.to_le_bytes());
        hash.update((self.stream_index as u64).to_le_bytes());
        hash.update(mode_id(self.mode).to_le_bytes());
        hash.update(self.format_version.to_le_bytes());
        format!("{:x}", hash.finalize())
    }

    fn source_matches(&self, source: &Path) -> bool {
        Self::capture(
            source,
            self.stream_index,
            self.mode,
            self.model_version.clone(),
        )
        .is_ok_and(|key| key == *self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveOutcome {
    Saved,
    SourceChanged,
    TooLarge,
    Unavailable,
}

#[derive(Debug)]
pub(crate) struct StemCacheRow {
    pub id: String,
    pub source: PathBuf,
    pub bytes: u64,
    pub created_at: i64,
    pub last_used_at: i64,
    pub key: StemKey,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid stem cache")
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn packet_count(frames: usize) -> io::Result<usize> {
    if frames == 0 || frames > MAX_FRAMES {
        return Err(invalid());
    }
    Ok((frames + INITIAL_PADDING).div_ceil(PACKET_FRAMES))
}

fn encoded_size(data: &StemData) -> io::Result<u64> {
    let count = packet_count(data.frames_48k)?;
    if !data.origin_secs.is_finite() || data.parts.len() != mode_id(data.mode) as usize {
        return Err(invalid());
    }
    let mut size = HEADER_SIZE;
    for part in &data.parts {
        if part.packet_lengths.len() != count {
            return Err(invalid());
        }
        let sum = part.packet_lengths.iter().try_fold(0u64, |sum, &len| {
            if len == 0 {
                return Err(invalid());
            }
            sum.checked_add(u64::from(len)).ok_or_else(invalid)
        })?;
        if sum != part.data.len() as u64 {
            return Err(invalid());
        }
        size = size
            .checked_add(count as u64 * 2)
            .and_then(|v| v.checked_add(sum))
            .ok_or_else(invalid)?;
    }
    Ok(size)
}

fn write_data(mut writer: impl Write, data: &StemData) -> io::Result<()> {
    writer.write_all(MAGIC)?;
    writer.write_all(&FORMAT_VERSION.to_le_bytes())?;
    writer.write_all(&data.origin_secs.to_le_bytes())?;
    writer.write_all(&(data.frames_48k as u64).to_le_bytes())?;
    writer.write_all(&(data.parts.len() as u32).to_le_bytes())?;
    for part in &data.parts {
        for len in &part.packet_lengths {
            writer.write_all(&len.to_le_bytes())?;
        }
    }
    for part in &data.parts {
        writer.write_all(&part.data)?;
    }
    writer.flush()
}

fn read_bytes<const N: usize>(reader: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_data(file: File, mode: StemMode, expected_size: u64) -> io::Result<StemData> {
    let size = file.metadata()?.len();
    if size != expected_size {
        return Err(invalid());
    }
    let mut reader = BufReader::new(file);
    if &read_bytes::<8>(&mut reader)? != MAGIC
        || u32::from_le_bytes(read_bytes(&mut reader)?) != FORMAT_VERSION
    {
        return Err(invalid());
    }
    let origin_secs = f64::from_le_bytes(read_bytes(&mut reader)?);
    let frames_48k =
        usize::try_from(u64::from_le_bytes(read_bytes(&mut reader)?)).map_err(|_| invalid())?;
    let parts = u32::from_le_bytes(read_bytes(&mut reader)?) as usize;
    if !origin_secs.is_finite() || parts != mode_id(mode) as usize {
        return Err(invalid());
    }
    let count = packet_count(frames_48k)?;
    let table_bytes = (count as u64)
        .checked_mul(parts as u64)
        .and_then(|v| v.checked_mul(2))
        .ok_or_else(invalid)?;
    let mut total = HEADER_SIZE.checked_add(table_bytes).ok_or_else(invalid)?;
    // Every packet must have at least one byte. Check the file before allocating even the table.
    if total.checked_add(table_bytes / 2).ok_or_else(invalid)? > size {
        return Err(invalid());
    }
    let mut tables = Vec::with_capacity(parts);
    for _ in 0..parts {
        let mut lengths = Vec::with_capacity(count);
        let mut bytes = 0usize;
        for _ in 0..count {
            let len = u16::from_le_bytes(read_bytes(&mut reader)?);
            if len == 0 {
                return Err(invalid());
            }
            bytes = bytes.checked_add(len as usize).ok_or_else(invalid)?;
            lengths.push(len);
        }
        total = total.checked_add(bytes as u64).ok_or_else(invalid)?;
        if total > size {
            return Err(invalid());
        }
        tables.push((lengths, bytes));
    }
    if total != size {
        return Err(invalid());
    }
    let mut parts = Vec::with_capacity(parts);
    for (lengths, bytes) in tables {
        let mut payload = Vec::new();
        payload.try_reserve_exact(bytes).map_err(|_| invalid())?;
        payload.resize(bytes, 0);
        reader.read_exact(&mut payload)?;
        parts.push(OpusPart::from_packets(lengths, payload).map_err(|_| invalid())?);
    }
    if reader.read(&mut [0u8; 1])? != 0 {
        return Err(invalid());
    }
    Ok(StemData {
        mode,
        origin_secs,
        frames_48k,
        parts,
    })
}

struct Ledger {
    db: Connection,
    root: PathBuf,
}
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

impl Ledger {
    fn open(data_dir: &Path) -> Result<Self> {
        let root = data_dir.join("stem_cache");
        fs::create_dir_all(&root)?;
        let db = Connection::open(data_dir.join("stem_cache.db"))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
            CREATE TABLE IF NOT EXISTS stems (
                id TEXT PRIMARY KEY, path_key TEXT NOT NULL, mtime INTEGER NOT NULL,
                source_size INTEGER NOT NULL, stream_index INTEGER NOT NULL,
                mode INTEGER NOT NULL, model_version TEXT NOT NULL, format_version INTEGER NOT NULL,
                source TEXT NOT NULL, bytes INTEGER NOT NULL, created_at INTEGER NOT NULL,
                last_used_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS stems_source ON stems(path_key, stream_index, mode);
            CREATE INDEX IF NOT EXISTS stems_lru ON stems(last_used_at);",
        )?;
        Ok(Self { db, root })
    }

    fn payload(&self, id: &str) -> io::Result<PathBuf> {
        // Never use arbitrary path components from SQLite or management requests.
        if id.len() != 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid());
        }
        Ok(self.root.join(format!("{id}.stem")))
    }

    fn access_time(&self) -> Result<i64> {
        // A millisecond tie must not make the just-read row older than another row.
        let latest: i64 =
            self.db
                .query_row("SELECT COALESCE(MAX(last_used_at),0) FROM stems", [], |r| {
                    r.get(0)
                })?;
        Ok(now().max(latest.saturating_add(1)))
    }

    fn lookup(&self, key: &StemKey) -> Result<Option<Arc<StemData>>> {
        if key.format_version != FORMAT_VERSION {
            return Ok(None);
        }
        let id = key.id();
        let size: Option<u64> = self
            .db
            .query_row("SELECT bytes FROM stems WHERE id=?1 AND path_key=?2 AND mtime=?3 AND source_size=?4 AND stream_index=?5 AND mode=?6 AND model_version=?7 AND format_version=?8",
                params![id, key.path_key, key.mtime, key.source_size, key.stream_index, mode_id(key.mode), key.model_version, key.format_version], |r| r.get(0))
            .optional()?;
        let Some(size) = size else {
            return Ok(None);
        };
        let data = read_data(File::open(self.payload(&id)?)?, key.mode, size)?;
        self.db.execute(
            "UPDATE stems SET last_used_at=?2 WHERE id=?1",
            params![id, self.access_time()?],
        )?;
        Ok(Some(Arc::new(data)))
    }

    fn save(
        &self,
        key: &StemKey,
        source: &Path,
        data: &StemData,
        size: u64,
        limit: Option<u64>,
    ) -> Result<SaveOutcome> {
        let id = key.id();
        let mut temporary = tempfile::NamedTempFile::new_in(&self.root)?;
        write_data(BufWriter::new(temporary.as_file_mut()), data)?;
        let temporary = temporary.into_temp_path(); // close before rename
        let timestamp = now();
        let accessed = self.access_time()?;
        if !key.source_matches(source) {
            return Ok(SaveOutcome::SourceChanged);
        }
        // A file of this name without a row is a leftover of ours; replacing it is the repair.
        temporary.persist(self.payload(&id)?)?;
        let inserted = self.db.execute(
            "INSERT OR REPLACE INTO stems VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                id,
                key.path_key,
                key.mtime,
                key.source_size,
                key.stream_index,
                mode_id(key.mode),
                key.model_version,
                key.format_version,
                source.to_string_lossy(),
                size,
                timestamp,
                accessed
            ],
        );
        if let Err(error) = inserted {
            let _ = fs::remove_file(self.payload(&id)?);
            return Err(error.into());
        }
        let stale = {
            let mut stmt = self.db.prepare(
                "SELECT id FROM stems WHERE path_key=?1 AND stream_index=?2 AND mode=?3 AND id<>?4",
            )?;
            stmt.query_map(
                params![key.path_key, key.stream_index, mode_id(key.mode), id],
                |r| r.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        self.delete(&stale)?;
        if let Some(limit) = limit {
            let mut total = self.total()?.bytes;
            if total > limit {
                let older = {
                    let mut stmt = self.db.prepare(
                        "SELECT id, bytes FROM stems WHERE id<>?1 ORDER BY last_used_at, rowid",
                    )?;
                    stmt.query_map([&id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?)))?
                        .collect::<rusqlite::Result<Vec<_>>>()?
                };
                for (old, bytes) in older {
                    self.delete(&[old])?;
                    total = total.saturating_sub(bytes);
                    if total <= limit {
                        break;
                    }
                }
            }
        }
        Ok(SaveOutcome::Saved)
    }

    fn total(&self) -> Result<StemCacheTotal> {
        Ok(self.db.query_row(
            "SELECT COALESCE(SUM(bytes),0), COUNT(DISTINCT path_key) FROM stems",
            [],
            |r| {
                Ok(StemCacheTotal {
                    bytes: r.get(0)?,
                    songs: r.get(1)?,
                })
            },
        )?)
    }

    fn list(&self) -> Result<Vec<StemCacheRow>> {
        let mut stmt = self.db.prepare("SELECT id,path_key,mtime,source_size,stream_index,mode,model_version,format_version,source,bytes,created_at,last_used_at FROM stems ORDER BY last_used_at DESC, rowid DESC")?;
        let rows = stmt
            .query_map([], |r| {
                let source = PathBuf::from(r.get::<_, String>(8)?);
                let mode = match r.get::<_, u32>(5)? {
                    2 => StemMode::Vocals,
                    4 => StemMode::Four,
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                Ok(StemCacheRow {
                    id: r.get(0)?,
                    source,
                    bytes: r.get(9)?,
                    created_at: r.get(10)?,
                    last_used_at: r.get(11)?,
                    key: StemKey {
                        path_key: r.get(1)?,
                        mtime: r.get(2)?,
                        source_size: r.get(3)?,
                        stream_index: r.get(4)?,
                        mode,
                        model_version: r.get(6)?,
                        format_version: r.get(7)?,
                    },
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    fn delete(&self, ids: &[String]) -> Result<usize> {
        let mut count = 0;
        for id in ids {
            let exists: bool = self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM stems WHERE id=?1)",
                [id],
                |r| r.get(0),
            )?;
            if !exists {
                continue;
            }
            match fs::remove_file(self.payload(id)?) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            count += self.db.execute("DELETE FROM stems WHERE id=?1", [id])?;
        }
        Ok(count)
    }

    fn delete_all(&self) -> Result<usize> {
        let ids = {
            let mut stmt = self.db.prepare("SELECT id FROM stems")?;
            stmt.query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        self.delete(&ids)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StemCacheTotal {
    pub bytes: u64,
    pub songs: usize,
}

enum LedgerState {
    Empty(PathBuf),
    Open(Ledger),
    Unavailable,
}

impl LedgerState {
    fn existing(dir: PathBuf) -> Self {
        match fs::metadata(dir.join("stem_cache.db")) {
            Ok(_) => Self::open(&dir),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::Empty(dir),
            Err(_) => {
                log::warn!("[stem-store] cannot inspect cache");
                Self::Unavailable
            }
        }
    }

    fn open(dir: &Path) -> Self {
        match Ledger::open(dir) {
            Ok(ledger) => Self::Open(ledger),
            Err(_) => {
                log::warn!("[stem-store] cannot open cache");
                Self::Unavailable
            }
        }
    }

    fn read<T>(&self, empty: T, operation: impl FnOnce(&Ledger) -> Result<T>) -> Option<T> {
        match self {
            Self::Empty(_) => Some(empty),
            Self::Open(ledger) => report(operation(ledger)),
            Self::Unavailable => None,
        }
    }

    fn for_save(&mut self) -> Option<&Ledger> {
        if let Self::Empty(dir) = self {
            *self = Self::open(dir);
        }
        match self {
            Self::Open(ledger) => Some(ledger),
            _ => None,
        }
    }
}

type Job = Box<dyn FnOnce(&mut LedgerState) + Send>;
/// UI owner. Dropping the only sender closes the queue; the worker drains accepted jobs
/// before dropping the DB. As with the collection cache, only final owner
/// destruction joins the worker; ordinary requests never wait or touch disk.
pub(crate) struct StemStore {
    data_dir: PathBuf,
    wake: Arc<dyn Fn() + Send + Sync>,
    sender: Option<mpsc::Sender<Job>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl StemStore {
    pub fn new(data_dir: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            data_dir,
            wake: Arc::new(wake),
            sender: None,
            worker: None,
        }
    }

    fn request<T: Send + 'static>(
        &mut self,
        fallback: T,
        operation: impl FnOnce(&mut LedgerState) -> T + Send + 'static,
    ) -> mpsc::Receiver<T> {
        let (reply, receiver) = mpsc::channel();
        let wake = Arc::clone(&self.wake);
        if self.sender.is_none() {
            let (sender, jobs) = mpsc::channel::<Job>();
            let dir = self.data_dir.clone();
            match std::thread::Builder::new()
                .name("stem-store".into())
                .spawn(move || {
                    let mut ledger = LedgerState::existing(dir);
                    for job in jobs {
                        job(&mut ledger);
                    }
                }) {
                Ok(worker) => {
                    self.sender = Some(sender);
                    self.worker = Some(worker);
                }
                Err(_) => {
                    log::warn!("[stem-store] cannot start worker");
                    let _ = reply.send(fallback);
                    wake();
                    return receiver;
                }
            }
        }
        let worker_reply = reply.clone();
        let worker_wake = wake.clone();
        let job: Job = Box::new(move |ledger| {
            let result = operation(ledger);
            let _ = worker_reply.send(result);
            worker_wake();
        });
        if self.sender.as_ref().unwrap().send(job).is_err() {
            log::warn!("[stem-store] worker stopped");
            let _ = reply.send(fallback);
            wake();
        }
        receiver
    }

    pub fn capture_key(
        &mut self,
        source: PathBuf,
        stream: usize,
        mode: StemMode,
        version: String,
    ) -> mpsc::Receiver<Option<StemKey>> {
        self.request(None, move |_| {
            StemKey::capture(&source, stream, mode, version)
                .map_err(|_| log::warn!("[stem-store] source unavailable"))
                .ok()
        })
    }
    pub fn lookup(&mut self, key: StemKey) -> mpsc::Receiver<Option<Arc<StemData>>> {
        self.request(None, move |db| {
            db.read(None, |db| db.lookup(&key)).flatten()
        })
    }
    pub fn save(
        &mut self,
        key: StemKey,
        source: PathBuf,
        data: Arc<StemData>,
        limit: Option<u64>,
    ) -> mpsc::Receiver<SaveOutcome> {
        self.request(SaveOutcome::Unavailable, move |db| {
            // Even an unavailable ledger must not hide a source change from the caller.
            if !key.source_matches(&source) {
                return SaveOutcome::SourceChanged;
            }
            if matches!(db, LedgerState::Unavailable) {
                return SaveOutcome::Unavailable;
            }
            if key.format_version != FORMAT_VERSION || key.mode != data.mode {
                log::warn!("[stem-store] invalid cache data");
                return SaveOutcome::Unavailable;
            }
            let Ok(size) = encoded_size(&data) else {
                log::warn!("[stem-store] invalid cache data");
                return SaveOutcome::Unavailable;
            };
            // A result that cannot fit does not need an empty cache created for it.
            if limit.is_some_and(|limit| size > limit) {
                return SaveOutcome::TooLarge;
            }
            db.for_save()
                .and_then(|db| report(db.save(&key, &source, &data, size, limit)))
                .unwrap_or(SaveOutcome::Unavailable)
        })
    }
    /// Does not look for the source files: one on a drive that is off would hold up the lookup
    /// of the next song. The manager looks for them on a thread of its own.
    pub fn list(&mut self) -> mpsc::Receiver<Option<Vec<StemCacheRow>>> {
        self.request(None, |db| db.read(Vec::new(), Ledger::list))
    }
    pub fn total(&mut self) -> mpsc::Receiver<Option<StemCacheTotal>> {
        self.request(None, |db| db.read(StemCacheTotal::default(), Ledger::total))
    }
    pub fn delete(&mut self, ids: Vec<String>) -> mpsc::Receiver<Option<usize>> {
        self.request(None, move |db| db.read(0, |db| db.delete(&ids)))
    }
    pub fn delete_all(&mut self) -> mpsc::Receiver<Option<usize>> {
        self.request(None, |db| db.read(0, Ledger::delete_all))
    }
}

impl Drop for StemStore {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            if worker.join().is_err() {
                log::warn!("[stem-store] worker stopped unexpectedly");
            }
        }
    }
}

fn report<T>(result: Result<T>) -> Option<T> {
    result
        .map_err(|_| log::warn!("[stem-store] cache operation failed"))
        .ok()
}

#[cfg(test)]
mod tests;
