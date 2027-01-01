//! ZIP ファイルを仮想フォルダとして扱うヘルパー (タスク 3 / v0.7.0)。
//!
//! ZIP 内の画像エントリを列挙し、必要に応じてエントリのバイト列を取り出す。
//! v0.7.0 からネスト ZIP (ZIP in ZIP) に対応。外側 ZIP のエントリに `.zip`
//! ファイルがあると再帰的に中身を列挙し、フラットに画像を並べる。
//!
//! # 内側 ZIP バイト列のキャッシュ
//!
//! ネスト ZIP の読み取り (`read_entry_bytes` を通じた個別エントリ取得) では、
//! 親 ZIP から同じ子 ZIP を何度も抽出するコストを避けるためバイト列をキャッシュする。
//! これは単なる「ファイル一覧」ではなく、**子 ZIP の圧縮バイト列そのもの**で、
//! 任意のエントリを読むたびに必要になる。
//!
//! - **容量上限**: 物理 RAM の 25%。ただし 4GB で頭打ち (安全弁)。搭載 RAM が
//!   32GB あれば 4GB、8GB なら 2GB 確保する。
//! - **ヒット率最大化**: 上限内では LRU eviction を行わない
//!   (すなわち、典型的な 200MB〜1GB 程度の漫画アーカイブは全て常駐する)。
//! - **identity 検証**: 外側 ZIP の path + mtime + len と内部パスで照合する。
//! - **ナビゲーション時クリア**: 別フォルダ/ZIP を開いたら全破棄してメモリを解放する。
//!
//! 外側 ZIP は位置指定 reader の `ZipArchive` template をプロセスで共有し、request ごとの clone
//! で読む。clone は独立した論理位置を持つため、同じ書庫の並列読みでも file position は競合しない。
//! template は `(path, mtime, len)` で検証する 8 書庫 LRU であり、別 context の移動では消さない。
//! 内側 bytes と復号名 index のキーは、この読み取りに使う template / reader と一緒に取得する。
//! 別途 stat して異なる世代の目次と bytes を組み合わせない。

use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

// ── 外側 ZIP の中央目次キャッシュ ─────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArchiveCacheKey {
    path: PathBuf,
    mtime: Option<std::time::SystemTime>,
    len: u64,
}

impl ArchiveCacheKey {
    fn from_path(path: &Path) -> std::io::Result<Self> {
        let metadata = std::fs::metadata(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            mtime: metadata.modified().ok(),
            len: metadata.len(),
        })
    }
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn is_cancelled(cancel: Option<&Arc<AtomicBool>>) -> bool {
    cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed))
}

fn interrupted_error() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::Interrupted,
        "ZIP source read was cancelled",
    )
}

/// 取消を `Read` / `Seek` の実装から返すときの error。
///
/// **`ErrorKind::Interrupted` を使ってはならない。** `Read::read` の契約では
/// `Interrupted` は「中断した」ではなく **「やり直してよい」** を意味し、
/// `std::io::default_read_to_end` は `is_interrupted()` を見て `continue` する。
/// 実際にこれで 6 本すべての worker が `read_to_end` の中で永久にリトライし続け、
/// 実行枠を返さないまま CPU を焼いた (2026-09-04 の実機ハング、cdb で全スレッドの
/// スタックを採取して確定)。関数の戻り値としての `interrupted_error` は、
/// リトライループに載らないのでこれまでどおり使ってよい。
fn cancelled_read_error() -> std::io::Error {
    std::io::Error::other("ZIP source read was cancelled")
}

fn zip_error_to_io(error: zip::result::ZipError, cancel: Option<&AtomicBool>) -> std::io::Error {
    if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
        interrupted_error()
    } else {
        match error {
            zip::result::ZipError::Io(error) => error,
            error => std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string()),
        }
    }
}

/// `ZipArchive::clone` の次の reader clone に付ける request 固有 cancel。
/// template 自身には cancel を保持しない。
#[derive(Debug)]
enum ReaderCloneCancel {
    Disabled,
    Cancellable(Arc<AtomicBool>),
}

type ReaderCloneControl = Arc<Mutex<Option<ReaderCloneCancel>>>;

/// zip 2.4.2 constructs each central-directory record through `central_header_to_zip_file`, whose
/// `find_data_start` reads the matching local header and then restores the central-directory
/// position. Two tiny windows combine adjacent reads on both sides of that alternating access
/// without changing which headers or entries zip validates.
// 2,048-entry disposable ZIP comparison (2026-09-11): two 256-byte windows removed 58% of OS
// read calls while limiting read amplification to 3.38x; the second window removed 37.5% of the
// calls and bytes remaining with one window. Larger windows saved only another 8 percentage
// points of calls but raised amplification to 6.1x/11.5x/43.8x, a poor trade on UNC.
const POSITIONED_READ_WINDOW_BYTES: usize = 256;
const POSITIONED_READ_WINDOW_COUNT: usize = 2;

#[derive(Debug, Default)]
struct PositionedReadWindow {
    start: u64,
    bytes: Vec<u8>,
    last_used: u64,
}

#[derive(Debug)]
struct PositionedReadCache {
    window_bytes: usize,
    window_count: usize,
    windows: [PositionedReadWindow; POSITIONED_READ_WINDOW_COUNT],
    use_serial: u64,
    #[cfg(test)]
    buffer_allocations: u64,
}

impl PositionedReadCache {
    fn new(window_bytes: usize, window_count: usize) -> Self {
        Self {
            window_bytes,
            window_count: if window_bytes == 0 {
                0
            } else {
                window_count.clamp(1, POSITIONED_READ_WINDOW_COUNT)
            },
            windows: std::array::from_fn(|_| PositionedReadWindow::default()),
            use_serial: 0,
            #[cfg(test)]
            buffer_allocations: 0,
        }
    }

    fn copy_at(&mut self, position: u64, target: &mut [u8]) -> Option<usize> {
        let index = self.windows[..self.window_count]
            .iter()
            .position(|window| {
                position >= window.start
                    && !window.bytes.is_empty()
                    && position.saturating_sub(window.start) < window.bytes.len() as u64
            })?;
        let window = &mut self.windows[index];
        let offset = usize::try_from(position.saturating_sub(window.start)).ok()?;
        let count = target.len().min(window.bytes.len().saturating_sub(offset));
        target[..count].copy_from_slice(&window.bytes[offset..offset + count]);
        self.use_serial = self.use_serial.wrapping_add(1).max(1);
        window.last_used = self.use_serial;
        Some(count)
    }

    fn take_fill_buffer(&mut self) -> (usize, Vec<u8>) {
        let index = self.windows[..self.window_count]
            .iter()
            .position(|window| window.bytes.is_empty())
            .or_else(|| {
                self.windows[..self.window_count]
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, window)| window.last_used)
                    .map(|(index, _)| index)
            })
            .expect("a non-zero read window count has a fill slot");
        let window = &mut self.windows[index];
        window.start = 0;
        window.last_used = 0;
        let mut bytes = std::mem::take(&mut window.bytes);
        bytes.clear();
        if bytes.capacity() < self.window_bytes {
            #[cfg(test)]
            {
                self.buffer_allocations = self.buffer_allocations.saturating_add(1);
            }
            bytes.reserve_exact(self.window_bytes);
        }
        bytes.resize(self.window_bytes, 0);
        (index, bytes)
    }

    fn recycle_failed_fill(&mut self, index: usize, mut bytes: Vec<u8>) {
        bytes.clear();
        self.windows[index] = PositionedReadWindow {
            bytes,
            ..PositionedReadWindow::default()
        };
    }

    fn finish_fill(&mut self, index: usize, start: u64, bytes: Vec<u8>) {
        self.use_serial = self.use_serial.wrapping_add(1).max(1);
        self.windows[index] = PositionedReadWindow {
            start,
            bytes,
            last_used: self.use_serial,
        };
    }
}

#[cfg(test)]
#[derive(Debug, Default)]
struct PositionedIoProbe {
    requested_bytes: AtomicU64,
    os_read_calls: AtomicU64,
    os_read_bytes: AtomicU64,
    cache_hits: AtomicU64,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
struct PositionedIoSnapshot {
    requested_bytes: u64,
    os_read_calls: u64,
    os_read_bytes: u64,
    cache_hits: u64,
}

#[cfg(test)]
impl PositionedIoProbe {
    fn snapshot(&self) -> PositionedIoSnapshot {
        PositionedIoSnapshot {
            requested_bytes: self.requested_bytes.load(Ordering::Relaxed),
            os_read_calls: self.os_read_calls.load(Ordering::Relaxed),
            os_read_bytes: self.os_read_bytes.load(Ordering::Relaxed),
            cache_hits: self.cache_hits.load(Ordering::Relaxed),
        }
    }
}

/// 1 つの `File` を共有しつつ、clone ごとに論理位置を持つ位置指定 reader。
#[derive(Debug)]
pub struct PositionedFileReader {
    file: Arc<File>,
    position: u64,
    cancel: Option<Arc<AtomicBool>>,
    clone_control: ReaderCloneControl,
    read_cache: PositionedReadCache,
    #[cfg(test)]
    io_probe: Option<Arc<PositionedIoProbe>>,
}

impl PositionedFileReader {
    fn new(file: Arc<File>, cancel: Option<Arc<AtomicBool>>) -> (Self, ReaderCloneControl) {
        let clone_control = Arc::new(Mutex::new(None));
        (
            Self {
                file,
                position: 0,
                cancel,
                clone_control: Arc::clone(&clone_control),
                read_cache: PositionedReadCache::new(
                    POSITIONED_READ_WINDOW_BYTES,
                    POSITIONED_READ_WINDOW_COUNT,
                ),
                #[cfg(test)]
                io_probe: None,
            },
            clone_control,
        )
    }

    #[cfg(test)]
    fn new_with_read_window(
        file: Arc<File>,
        cancel: Option<Arc<AtomicBool>>,
        window_bytes: usize,
        window_count: usize,
        io_probe: Arc<PositionedIoProbe>,
    ) -> (Self, ReaderCloneControl) {
        let (mut reader, clone_control) = Self::new(file, cancel);
        reader.read_cache = PositionedReadCache::new(window_bytes, window_count);
        reader.io_probe = Some(io_probe);
        (reader, clone_control)
    }

    /// `Read` / `Seek` から返るので `cancelled_read_error` を使う (retry 契約を踏まない)。
    fn check_cancel(&self) -> std::io::Result<()> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
        {
            Err(cancelled_read_error())
        } else {
            Ok(())
        }
    }

    fn advance_position(&mut self, read: usize) -> std::io::Result<()> {
        self.position = self.position.checked_add(read as u64).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "ZIP reader position overflow",
            )
        })?;
        Ok(())
    }

    fn read_from_file(&self, buffer: &mut [u8], position: u64) -> std::io::Result<usize> {
        #[cfg(test)]
        if let Some(probe) = &self.io_probe {
            probe.os_read_calls.fetch_add(1, Ordering::Relaxed);
        }
        #[cfg(windows)]
        let read = std::os::windows::fs::FileExt::seek_read(self.file.as_ref(), buffer, position)
            .map_err(crate::cover_auto_sample::source_read_error)?;
        #[cfg(not(windows))]
        let read = std::os::unix::fs::FileExt::read_at(self.file.as_ref(), buffer, position)
            .map_err(crate::cover_auto_sample::source_read_error)?;
        #[cfg(test)]
        if let Some(probe) = &self.io_probe {
            probe
                .os_read_bytes
                .fetch_add(read as u64, Ordering::Relaxed);
        }
        Ok(read)
    }
}

impl Clone for PositionedFileReader {
    fn clone(&self) -> Self {
        let next_cancel = lock_unpoisoned(&self.clone_control).take();
        let cancel = match next_cancel {
            Some(ReaderCloneCancel::Disabled) => None,
            Some(ReaderCloneCancel::Cancellable(cancel)) => Some(cancel),
            None => self.cancel.clone(),
        };
        Self {
            file: Arc::clone(&self.file),
            position: self.position,
            cancel,
            clone_control: Arc::clone(&self.clone_control),
            // A clone is a new request owner. It shares the immutable zip directory through
            // `ZipArchive`, but never shares mutable read-ahead state or cached bytes.
            read_cache: PositionedReadCache::new(
                self.read_cache.window_bytes,
                self.read_cache.window_count,
            ),
            #[cfg(test)]
            io_probe: self.io_probe.clone(),
        }
    }
}

impl Read for PositionedFileReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.check_cancel()?;
        if buffer.is_empty() {
            return Ok(0);
        }
        #[cfg(test)]
        if let Some(probe) = &self.io_probe {
            probe
                .requested_bytes
                .fetch_add(buffer.len() as u64, Ordering::Relaxed);
        }
        if let Some(read) = self.read_cache.copy_at(self.position, buffer) {
            // Cancellation was checked before consulting cached bytes. A cancelled request can
            // therefore never observe data merely because another read populated a window.
            #[cfg(test)]
            if let Some(probe) = &self.io_probe {
                probe.cache_hits.fetch_add(1, Ordering::Relaxed);
            }
            self.advance_position(read)?;
            return Ok(read);
        }
        let window_bytes = self.read_cache.window_bytes;
        if window_bytes == 0 || buffer.len() >= window_bytes {
            let read = self.read_from_file(buffer, self.position)?;
            self.advance_position(read)?;
            return Ok(read);
        }

        let start = self.position;
        let (slot, mut window) = self.read_cache.take_fill_buffer();
        let read = match self.read_from_file(&mut window, start) {
            Ok(read) => read,
            Err(error) => {
                // Keep the reusable allocation, but invalidate the selected slot: a failed fill
                // must not leave unrelated bytes addressable under its previous range.
                self.read_cache.recycle_failed_fill(slot, window);
                return Err(error);
            }
        };
        window.truncate(read);
        let copied = buffer.len().min(window.len());
        buffer[..copied].copy_from_slice(&window[..copied]);
        self.read_cache.finish_fill(slot, start, window);
        self.advance_position(copied)?;
        Ok(copied)
    }
}

impl Seek for PositionedFileReader {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.check_cancel()?;
        let next = match position {
            SeekFrom::Start(position) => position as i128,
            SeekFrom::Current(offset) => self.position as i128 + offset as i128,
            SeekFrom::End(offset) => {
                self.file
                    .metadata()
                    .map_err(crate::cover_auto_sample::source_read_error)?
                    .len() as i128
                    + offset as i128
            }
        };
        if !(0..=u64::MAX as i128).contains(&next) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid ZIP reader seek",
            ));
        }
        self.position = next as u64;
        Ok(self.position)
    }
}

/// メモリ上の入れ子 ZIP にも同じ I/O 境界で cancel を適用する。
struct CancellableReader<R> {
    inner: R,
    cancel: Option<Arc<AtomicBool>>,
}

impl<R> CancellableReader<R> {
    fn new(inner: R, cancel: Option<Arc<AtomicBool>>) -> Self {
        Self { inner, cancel }
    }

    /// `Read` / `Seek` から返るので `cancelled_read_error` を使う (retry 契約を踏まない)。
    fn check_cancel(&self) -> std::io::Result<()> {
        if is_cancelled(self.cancel.as_ref()) {
            Err(cancelled_read_error())
        } else {
            Ok(())
        }
    }
}

impl<R: Read> Read for CancellableReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.check_cancel()?;
        self.inner.read(buffer)
    }
}

impl<R: Seek> Seek for CancellableReader<R> {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.check_cancel()?;
        self.inner.seek(position)
    }
}

type DiskZipArchive = zip::ZipArchive<PositionedFileReader>;

/// Request reader and the identity of its selected directory slot are one acquisition.
/// Nested bytes and decoded-name indices must use this key, without another path stat.
/// This does not make the directory cache's existing stat/file-open interval atomic.
pub struct OpenedArchive {
    pub(crate) archive: DiskZipArchive,
    key: ArchiveCacheKey,
}

struct CachedArchiveTemplate {
    archive: DiskZipArchive,
    clone_control: ReaderCloneControl,
}

impl CachedArchiveTemplate {
    fn clone_for_request(
        &self,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> std::io::Result<DiskZipArchive> {
        clone_archive_with_cancel(&self.archive, &self.clone_control, cancel.cloned())
    }
}

#[derive(Clone)]
struct CachedIoError {
    kind: std::io::ErrorKind,
    message: String,
    cancelled: bool,
}

impl CachedIoError {
    fn from_error(error: &std::io::Error, cancelled: bool) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
            cancelled,
        }
    }

    fn to_error(&self) -> std::io::Error {
        std::io::Error::new(self.kind, self.message.clone())
    }
}

enum ArchiveTemplateState {
    Loading,
    Ready(CachedArchiveTemplate),
    Failed(CachedIoError),
}

struct ArchiveTemplateSlot {
    state: Mutex<ArchiveTemplateState>,
    ready: Condvar,
}

struct ArchiveDirectoryCacheEntry {
    key: ArchiveCacheKey,
    slot: Arc<ArchiveTemplateSlot>,
    last_used: Instant,
}

struct ArchiveDirectoryCacheInner {
    entries: Vec<ArchiveDirectoryCacheEntry>,
}

/// 外側 ZIP の解析済み中央目次を、書庫数上限つきで所有する。
///
/// global lock は metadata key の照合と slot 取得だけに使う。初回解析は lock 外、同じ
/// key の二重解析は per-key `Condvar` で single-flight にする。ready 後は template の
/// clone の一瞬だけ slot lock を握り、エントリ I/O 中はどの cache lock も保持しない。
struct ArchiveDirectoryCache {
    inner: Mutex<ArchiveDirectoryCacheInner>,
    max_archives: usize,
    parse_count: AtomicUsize,
}

const ARCHIVE_DIRECTORY_CACHE_MAX_ARCHIVES: usize = 8;
const ARCHIVE_DIRECTORY_WAIT_POLL: Duration = Duration::from_millis(5);

impl ArchiveDirectoryCache {
    fn new(max_archives: usize) -> Self {
        Self {
            inner: Mutex::new(ArchiveDirectoryCacheInner {
                entries: Vec::new(),
            }),
            max_archives: max_archives.max(1),
            parse_count: AtomicUsize::new(0),
        }
    }

    fn open_archive(
        &self,
        path: &Path,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> std::io::Result<DiskZipArchive> {
        self.open_archive_with_key(path, cancel)
            .map(|opened| opened.archive)
    }

    fn open_archive_with_key(
        &self,
        path: &Path,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> std::io::Result<OpenedArchive> {
        'lookup: loop {
            if is_cancelled(cancel) {
                return Err(interrupted_error());
            }
            // 取得のたびに metadata を取り、同じ path の古い identity を失効させる。
            let key = ArchiveCacheKey::from_path(path)?;
            let (slot, is_builder) = self.slot_for_key(key.clone());
            if is_builder {
                let built = self.build_archive(path, cancel);
                match built {
                    Ok((request_archive, template)) => {
                        *lock_unpoisoned(&slot.state) = ArchiveTemplateState::Ready(template);
                        slot.ready.notify_all();
                        return Ok(OpenedArchive {
                            archive: request_archive,
                            key,
                        });
                    }
                    Err(error) => {
                        let failure = CachedIoError::from_error(&error, is_cancelled(cancel));
                        *lock_unpoisoned(&slot.state) = ArchiveTemplateState::Failed(failure);
                        slot.ready.notify_all();
                        self.remove_slot(&key, &slot);
                        return Err(error);
                    }
                }
            }

            let mut state = lock_unpoisoned(&slot.state);
            loop {
                match &*state {
                    ArchiveTemplateState::Ready(template) => {
                        return Ok(OpenedArchive {
                            archive: template.clone_for_request(cancel)?,
                            key,
                        });
                    }
                    ArchiveTemplateState::Loading => {
                        if is_cancelled(cancel) {
                            return Err(interrupted_error());
                        }
                        state = match slot.ready.wait_timeout(state, ARCHIVE_DIRECTORY_WAIT_POLL) {
                            Ok((state, _)) => state,
                            Err(poisoned) => poisoned.into_inner().0,
                        };
                    }
                    ArchiveTemplateState::Failed(failure) => {
                        let retry = failure.cancelled && !is_cancelled(cancel);
                        let error = failure.to_error();
                        drop(state);
                        self.remove_slot(&key, &slot);
                        if retry {
                            continue 'lookup;
                        }
                        return Err(error);
                    }
                }
            }
        }
    }

    fn slot_for_key(&self, key: ArchiveCacheKey) -> (Arc<ArchiveTemplateSlot>, bool) {
        self.slot_for_key_with(key, || {})
    }

    fn slot_for_key_with(
        &self,
        key: ArchiveCacheKey,
        before_insert: impl FnOnce(),
    ) -> (Arc<ArchiveTemplateSlot>, bool) {
        let mut inner = lock_unpoisoned(&self.inner);
        inner
            .entries
            .retain(|entry| entry.key.path != key.path || entry.key == key);
        if let Some(entry) = inner.entries.iter_mut().find(|entry| entry.key == key) {
            entry.last_used = Instant::now();
            return (Arc::clone(&entry.slot), false);
        }
        let slot = Arc::new(ArchiveTemplateSlot {
            state: Mutex::new(ArchiveTemplateState::Loading),
            ready: Condvar::new(),
        });
        // Cache lock -> fence check -> insert; covers normalizes physical spelling.
        if crate::mutation_fence::covers(&key.path) {
            return (slot, true);
        }
        before_insert();
        if inner.entries.len() >= self.max_archives {
            let oldest = inner
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(index, _)| index)
                .unwrap_or(0);
            inner.entries.swap_remove(oldest);
        }
        inner.entries.push(ArchiveDirectoryCacheEntry {
            key,
            slot: Arc::clone(&slot),
            last_used: Instant::now(),
        });
        (slot, true)
    }

    fn build_archive(
        &self,
        path: &Path,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> std::io::Result<(DiskZipArchive, CachedArchiveTemplate)> {
        if is_cancelled(cancel) {
            return Err(interrupted_error());
        }
        let file = Arc::new(File::open(path)?);
        let (reader, clone_control) = PositionedFileReader::new(file, cancel.cloned());
        self.parse_count.fetch_add(1, Ordering::Relaxed);
        let archive = zip::ZipArchive::new(reader)
            .map_err(|error| zip_error_to_io(error, cancel.map(Arc::as_ref)))?;
        // 保存する clone だけ cancel を外す。現在要求は元 archive を使い続ける。
        let template_archive = clone_archive_with_cancel(&archive, &clone_control, None)?;
        let template = CachedArchiveTemplate {
            archive: template_archive,
            clone_control,
        };
        Ok((archive, template))
    }

    fn remove_slot(&self, key: &ArchiveCacheKey, slot: &Arc<ArchiveTemplateSlot>) {
        lock_unpoisoned(&self.inner)
            .entries
            .retain(|entry| entry.key != *key || !Arc::ptr_eq(&entry.slot, slot));
    }

    fn retire_mutated_path(&self, path: &Path) {
        lock_unpoisoned(&self.inner)
            .entries
            .retain(|entry| !crate::path_key::eq_keep_drive(&entry.key.path, path));
    }

    fn retire_subtree(&self) {
        // Fence registration precedes this lock; retired slots are never reinserted.
        lock_unpoisoned(&self.inner)
            .entries
            .retain(|entry| !crate::mutation_fence::covers(&entry.key.path));
    }

    #[cfg(feature = "dev-tools")]
    fn clear(&self) {
        lock_unpoisoned(&self.inner).entries.clear();
    }

    #[cfg(test)]
    fn parse_count(&self) -> usize {
        self.parse_count.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        lock_unpoisoned(&self.inner).entries.len()
    }

    #[cfg(test)]
    fn slot_for_path_for_test(&self, path: &Path) -> Option<Arc<ArchiveTemplateSlot>> {
        let key = ArchiveCacheKey::from_path(path).ok()?;
        lock_unpoisoned(&self.inner)
            .entries
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| Arc::clone(&entry.slot))
    }
}

fn clone_archive_with_cancel(
    archive: &DiskZipArchive,
    clone_control: &ReaderCloneControl,
    cancel: Option<Arc<AtomicBool>>,
) -> std::io::Result<DiskZipArchive> {
    let mut control = lock_unpoisoned(clone_control);
    if control.is_some() {
        return Err(std::io::Error::other(
            "ZIP archive clone control was already in use",
        ));
    }
    *control = Some(match cancel {
        Some(cancel) => ReaderCloneCancel::Cancellable(cancel),
        None => ReaderCloneCancel::Disabled,
    });
    drop(control);
    Ok(archive.clone())
}

static ARCHIVE_DIRECTORY_CACHE: LazyLock<ArchiveDirectoryCache> =
    LazyLock::new(|| ArchiveDirectoryCache::new(ARCHIVE_DIRECTORY_CACHE_MAX_ARCHIVES));

#[cfg(any(test, feature = "dev-tools"))]
pub fn archive_directory_parse_count() -> usize {
    ARCHIVE_DIRECTORY_CACHE.parse_count.load(Ordering::Relaxed)
}

// ── 内側 ZIP バイト列キャッシュ ──────────────────────────────────

/// ネスト ZIP の展開済みバイト列を保持するキャッシュ。
///
/// 上限は起動時に `sys_memory::nested_zip_cache_budget()` (物理 RAM の 25%,
/// 最大 4GB) で決定する。上限を超過したときのみ LRU eviction を行う
/// (通常のユースケースでは evict は起きない)。
///
/// 外側 ZIP の identity を毎回検証し、更新前のバイト列にはヒットさせない。
/// identity は外側 reader の取得結果に付属する slot key を全階層で使う。
/// mtime と長さが両方同じ差し替えは、目次キャッシュと同様に検出できない。
/// 外側 ZIP / PDF / フォルダを切り替えた際の全破棄はメモリ解放のために残す。
struct NestedZipCache {
    inner: Mutex<NestedZipCacheInner>,
    max_bytes: usize,
}

struct NestedZipCacheInner {
    entries: Vec<NestedCacheEntry>,
    current_bytes: usize,
}

struct NestedCacheEntry {
    key: NestedCacheKey,
    bytes: Arc<Vec<u8>>,
    last_used: Instant,
}

#[derive(Clone, PartialEq, Eq)]
struct NestedCacheKey {
    archive: ArchiveCacheKey,
    path: NestedCachePath,
}

#[derive(Clone, PartialEq, Eq)]
enum NestedCachePath {
    Named(String),
    RemoteIndices {
        indices: Vec<usize>,
        display_name: String,
    },
}

impl NestedZipCache {
    fn new(max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(NestedZipCacheInner {
                entries: Vec::new(),
                current_bytes: 0,
            }),
            max_bytes,
        }
    }

    fn get(&self, key: &NestedCacheKey) -> Option<Arc<Vec<u8>>> {
        let mut inner = self.inner.lock().ok()?;
        for e in inner.entries.iter_mut() {
            if &e.key == key {
                e.last_used = Instant::now();
                return Some(e.bytes.clone());
            }
        }
        None
    }

    fn insert(&self, key: NestedCacheKey, bytes: Arc<Vec<u8>>) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        if let Some(pos) = inner.entries.iter().position(|e| e.key == key) {
            let removed = inner.entries.swap_remove(pos);
            inner.current_bytes = inner.current_bytes.saturating_sub(removed.bytes.len());
        }
        let add_size = bytes.len();
        if add_size > self.max_bytes {
            // 単一の内側 ZIP が予算を上回る場合はキャッシュしない (呼び出し側は都度展開)。
            // 典型的に 4GB を超える単一子 ZIP は想定外だが、安全弁として残す。
            return;
        }
        // 予算超過時のみ LRU eviction。通常ユースケース (200MB〜1GB) ではこのループは回らない。
        while inner.current_bytes + add_size > self.max_bytes && !inner.entries.is_empty() {
            let oldest_idx = inner
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(i, _)| i)
                .unwrap();
            let removed = inner.entries.swap_remove(oldest_idx);
            inner.current_bytes = inner.current_bytes.saturating_sub(removed.bytes.len());
        }
        inner.current_bytes += add_size;
        inner.entries.push(NestedCacheEntry {
            key,
            bytes,
            last_used: Instant::now(),
        });
    }

    fn clear(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.entries.clear();
            inner.current_bytes = 0;
        }
    }
}

static NESTED_CACHE: LazyLock<NestedZipCache> =
    LazyLock::new(|| NestedZipCache::new(crate::sys_memory::nested_zip_cache_budget()));

// ── CP932 デコード名 → entry index のキャッシュ ─────────────────────
//
// 非 UTF-8 名 ZIP (CP932) では zip crate の `by_name` (CP437/UTF-8 デコード名 keyed)
// が**必ず**ミスし、デコード名による線形走査へ落ちる。読み戻しはエントリ単位で
// アーカイブを開き直すため、素朴な走査だと 1 冊のページ送り/サムネ一括生成が
// O(N²) になる (2,000 ページで ~4M 回の SHIFT_JIS デコード)。
// 「正規化デコード名 → index」はアーカイブが変わらない限り不変なので、
// (path, len, mtime) keyed で 1 回だけ構築し、以後は O(1) で引く。
const DECODED_NAME_CACHE_MAX_ARCHIVES: usize = 8;

static DECODED_NAME_INDEX_CACHE: LazyLock<
    Mutex<
        Vec<(
            ArchiveCacheKey,
            Arc<std::collections::HashMap<String, usize>>,
        )>,
    >,
> = LazyLock::new(|| Mutex::new(Vec::new()));

fn decoded_name_cache_get(
    key: &ArchiveCacheKey,
) -> Option<Arc<std::collections::HashMap<String, usize>>> {
    let cache = DECODED_NAME_INDEX_CACHE.lock().ok()?;
    cache
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, map)| Arc::clone(map))
}

fn decoded_name_cache_put(
    key: ArchiveCacheKey,
    map: Arc<std::collections::HashMap<String, usize>>,
) {
    let Ok(mut cache) = DECODED_NAME_INDEX_CACHE.lock() else {
        return;
    };
    cache.retain(|(k, _)| k.path != key.path);
    if cache.len() >= DECODED_NAME_CACHE_MAX_ARCHIVES {
        cache.remove(0); // 最古を捨てる (典型は同時 1〜2 冊なので十分)
    }
    cache.push((key, map));
}

/// 外側のフォルダ/ZIP/PDF を切り替えたとき、内側 ZIP bytes だけを破棄する。
/// これはメモリ解放のためであり、bytes の更新検証は外側 ZIP の identity が担う。
///
/// 解析済み目次はプロセス共有であり、別 context の移動では失効させない。
/// `ArchiveCacheKey` の path + mtime + len が変われば次の lookup で自動的に外れ、
/// 変わらない書庫は 8 書庫上限の LRU 内で再利用する。
pub fn clear_nested_cache() {
    NESTED_CACHE.clear();
}

/// Only a writer replacing this file may retire its shared parsed directory and decoded
/// name index. Read-only navigation keeps templates alive across contexts; on Windows
/// their retained file handles otherwise prevent atomic replacement even with delete
/// sharing enabled. The name index must also be rebuilt for same-size, same-mtime replacements.
pub(crate) fn retire_archive_directory_for_mutation(path: &Path) {
    ARCHIVE_DIRECTORY_CACHE.retire_mutated_path(path);
    if let Ok(mut cache) = DECODED_NAME_INDEX_CACHE.lock() {
        cache.retain(|(key, _)| !crate::path_key::eq_keep_drive(&key.path, path));
    }
}

/// Release retained ZIP handles after registering the mutation fence.
pub(crate) fn retire_fenced_subtrees() {
    ARCHIVE_DIRECTORY_CACHE.retire_subtree();
}

#[cfg(test)]
pub(crate) fn fence_858b_cache_zip(path: &Path) {
    use std::io::Write;

    let mut writer = zip::ZipWriter::new(File::create(path).unwrap());
    writer
        .start_file("page.jpg", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"PAGE").unwrap();
    writer.finish().unwrap();
    drop(ARCHIVE_DIRECTORY_CACHE.open_archive(path, None).unwrap());
}

/// ベンチマークで cold miss を再現するためだけに、共有目次 cache を明示的に破棄する。
/// 通常の navigation / reload から呼んではならない。
#[cfg(feature = "dev-tools")]
pub fn clear_archive_directory_cache_for_benchmark() {
    ARCHIVE_DIRECTORY_CACHE.clear();
}

// ── 共通ヘルパー ────────────────────────────────────────────────

/// エントリ名を無視すべきか判定 (macOS メタデータ・ドットファイル)。
fn should_ignore(name: &str) -> bool {
    name.contains("__MACOSX/") || name.starts_with('.')
}

fn has_japanese_or_fullwidth_chars(s: &str) -> bool {
    s.chars().any(|ch| {
        matches!(
            ch as u32,
            0x3040..=0x30ff | 0x3400..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xffef
        )
    })
}

/// 非 UTF-8 フラグの ZIP エントリ名を Shift-JIS (CP932) として解釈する。
/// zip crate の既定は CP437 で、日本語名が mojibake になる。
/// **このデコードは ZIP 名を扱う全経路で共有すること** (列挙・読み戻し・
/// archive_converter の変換出力)。経路ごとに生 `entry.name()` を使うと、
/// 直接閲覧と変換キャッシュでエントリ名がずれて per-page キーが割れる。
pub(crate) fn decode_zip_entry_name(raw: &[u8], fallback_name: &str) -> String {
    #[cfg(test)]
    ZIP_NAME_DECODE_COUNT.with(|count| count.set(count.get() + 1));
    let mut decoded = if let Ok(s) = std::str::from_utf8(raw) {
        s.to_owned()
    } else {
        let (decoded, _, had_errors) = encoding_rs::SHIFT_JIS.decode(raw);
        if !had_errors && has_japanese_or_fullwidth_chars(&decoded) {
            decoded.into_owned()
        } else {
            fallback_name.to_owned()
        }
    };
    // Length-delimited names may contain terminators. Preserve embedded NULs;
    // only the trailing run is outside the interpreted ZIP name.
    decoded.truncate(zip_name_without_terminators(&decoded).len());
    decoded
}

pub(crate) fn zip_entry_name(entry: &zip::read::ZipFile<'_>) -> String {
    decode_zip_entry_name(entry.name_raw(), entry.name())
}

pub(crate) fn normalized_zip_entry_name(entry: &zip::read::ZipFile<'_>) -> String {
    zip_entry_name(entry).replace('\\', "/")
}

/// Interpret file/directory status after ZIP name decoding. Empty (including
/// all-NUL) names are invalid; both supported separators mark directories.
pub(crate) fn zip_name_is_file(name: &str) -> bool {
    !name.is_empty() && !name.ends_with('/') && !name.ends_with('\\')
}

/// Preserve zip crate's normal-file restriction while interpreting the name
/// through our decoder rather than its raw final character.
pub(crate) fn zip_entry_is_file(entry: &zip::read::ZipFile<'_>, name: &str) -> bool {
    zip_name_is_file(name) && !entry.is_symlink()
}

/// Old per-page spellings differ only by CP932 decoding, never NUL trimming:
/// trailing-NUL entries were never images, so there are no old keys to migrate.
pub(crate) fn legacy_zip_entry_name(entry: &zip::read::ZipFile<'_>) -> String {
    zip_name_without_terminators(entry.name()).replace('\\', "/")
}

fn zip_name_without_terminators(name: &str) -> &str {
    name.trim_end_matches('\0')
}

/// エントリ名から拡張子を小文字で取り出す。
/// ファイル名部分に '.' がない場合は None。
fn lowercase_ext(name: &str) -> Option<String> {
    let dot = name.rfind('.')?;
    let base_start = name.rfind('/').map(|s| s + 1).unwrap_or(0);
    if dot < base_start {
        return None;
    }
    Some(name[dot + 1..].to_ascii_lowercase())
}

/// ZIP 内エントリが画像として扱える拡張子か判定する。
///
/// 通常フォルダ・RAR/7z/LZH 変換と同じ [`crate::folder_tree::is_member_image_ext`]
/// に委譲することで、ネイティブ (image クレート) ・WIC (HEIC / AVIF / JXL / TIFF /
/// RAW) ・ロード済み Susie プラグイン (PI / MAG / Q0 等) の対応拡張子が
/// すべて ZIP 内でも同じように認識される。
///
/// 以前はここに独自のハードコードリスト (jpg/jpeg/png/webp/bmp/gif) を持っていて、
/// ZIP 内の HEIC や MAG が本体では開けるのにサムネイル一覧に出てこないという
/// 不整合があった (v0.7.0 で修正)。
fn is_image_ext(ext_lower: &str) -> bool {
    crate::folder_tree::is_member_image_ext(ext_lower)
}

/// エントリ名に ".zip/" / ".cbz/" 境界があれば境界位置 (境界 '/' の絶対 byte 位置) を列挙。
/// 大文字小文字を区別しない。CBZ は実体が ZIP なので、列挙 (`enumerate_image_entries`)
/// 側でネスト .cbz も再帰展開する。それと一致させ、読み戻し (`read_entry_bytes`) でも
/// .cbz 境界で分割できるようにする (両者がずれると「列挙されるが読めない」不整合になる)。
/// `.zip/` と `.cbz/` はどちらも 5 byte で対称。
fn find_nested_zip_boundaries(entry_name: &str) -> Vec<usize> {
    let lower = entry_name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut boundaries = Vec::new();
    let mut i = 0;
    while i + 5 <= bytes.len() {
        let seg = &bytes[i..i + 5];
        if seg == b".zip/" || seg == b".cbz/" {
            boundaries.push(i + 4); // '/' の絶対位置
            i += 5;
        } else {
            i += 1;
        }
    }
    boundaries
}

/// エントリ名をネスト ZIP 境界で分割する。
/// 戻り値: 各セグメント。先頭 n-1 個が nested zip パス (末尾 ".zip")、最後が葉。
/// 境界がなければ長さ 1 の単一セグメントを返す。
pub(crate) fn split_nested_zip_path(entry_name: &str) -> Vec<&str> {
    let boundaries = find_nested_zip_boundaries(entry_name);
    if boundaries.is_empty() {
        return vec![entry_name];
    }
    let mut parts = Vec::with_capacity(boundaries.len() + 1);
    let mut start = 0;
    for b in boundaries {
        parts.push(&entry_name[start..b]);
        start = b + 1;
    }
    parts.push(&entry_name[start..]);
    parts
}

// ── 公開 API ────────────────────────────────────────────────────

/// ZIP エントリの情報 (画像のみ)
#[derive(Debug, Clone)]
pub struct ZipImageEntry {
    /// ZIP 内の相対パス (例: "work1/img01.jpg"、区切りは常に '/')
    /// ネスト ZIP 内の画像は "chapters/ch01.zip/page01.jpg" 形式。
    pub entry_name: String,
    /// 非圧縮サイズ (bytes)
    pub uncompressed_size: u64,
    /// エントリの最終更新時刻 (UNIX 秒)。取得できない場合は ZIP ファイル自身の mtime
    pub mtime: i64,
    pub container_ancestry: Vec<crate::archive_origin::ArchiveContainerOrigin>,
}

/// `enumerate_image_entries_detailed` の結果 (エントリ + 付帯情報)。
#[derive(Debug)]
pub struct ZipEnumeration {
    pub entries: Vec<ZipImageEntry>,
    /// ZIP 内 (ネスト ZIP 内含む) に、変換対応の**非 ZIP** アーカイブ
    /// (RAR/CBR/7z/CB7/LZH/LHA) のファイルエントリが存在したか。それらの中身は
    /// この列挙には**含まれない** (ZIP ネイティブ経路では読めないため)。true の場合、
    /// 呼び出し側が「入れ子を展開した閲覧用キャッシュへの変換」を提案する (v1.3.0)。
    pub has_foreign_archives: bool,
    /// CP932 デコード対応 (v1.4.0) で **v1.3.x までと entry_name が変わったエントリ**の
    /// `(旧名, 新名)` ペア。旧名 = zip crate の既定 (CP437) デコード結果で、リリース済みの
    /// per-page DB キー (★/補正/注釈等) はこの旧名から導出されている。呼び出し側は
    /// このペアで旧キー → 新キーの一度きり移行を行う (`zip_key_migration`)。
    /// UTF-8 名 ZIP では常に空。
    pub legacy_renames: Vec<(String, String)>,
}

/// Worker-prepared display projection, retaining the original enumeration for metadata
/// migration and cleanup. Reuse requires exactly the captured visibility policy.
#[derive(Debug)]
pub(crate) struct PreparedZipEnumeration {
    pub(crate) raw: ZipEnumeration,
    pub(crate) tree: Arc<crate::zip_tree::ZipTree>,
    pub(crate) policy: crate::file_type_visibility::FileTypeVisibility,
}

impl PreparedZipEnumeration {
    pub(crate) fn prepare(
        path: PathBuf,
        raw: ZipEnumeration,
        policy: crate::file_type_visibility::FileTypeVisibility,
    ) -> Self {
        let tree = crate::zip_tree::ZipTree::build(path, raw.entries.clone()).project(&policy);
        Self {
            raw,
            tree: Arc::new(tree),
            policy,
        }
    }
}

impl std::ops::Deref for PreparedZipEnumeration {
    type Target = ZipEnumeration;
    fn deref(&self) -> &Self::Target {
        &self.raw
    }
}

/// ZIP ファイル内の画像エントリをすべて列挙する。
///
/// 戻り値はディレクトリ構造を保持した相対パスの順序 (ZIP 内出現順)。
/// ネスト ZIP は再帰展開され、パスに親 ZIP 名が含まれる
/// (例: "outer/ch01.zip/page01.jpg")。
/// 呼び出し側でサブディレクトリグループ化とソートを行う。
pub fn enumerate_image_entries(zip_path: &Path) -> std::io::Result<Vec<ZipImageEntry>> {
    enumerate_image_entries_detailed(zip_path).map(|d| d.entries)
}

/// `enumerate_image_entries` + 付帯情報 (非 ZIP アーカイブの有無)。
pub fn enumerate_image_entries_detailed(zip_path: &Path) -> std::io::Result<ZipEnumeration> {
    enumerate_image_entries_detailed_with_cancel(zip_path, None)
}

pub fn enumerate_image_entries_detailed_with_cancel(
    zip_path: &Path,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<ZipEnumeration> {
    enumerate_image_entries_detailed_with_cancels(zip_path, cancel, None)
}

pub fn enumerate_image_entries_detailed_with_cancels(
    zip_path: &Path,
    cancel: Option<&AtomicBool>,
    stop: Option<&AtomicBool>,
) -> std::io::Result<ZipEnumeration> {
    enumerate_image_entries_detailed_inner(zip_path, cancel, stop, false, false)
}

/// Aggregate read-only consumers must not mutate cache mappings on a missing manifest.
pub(crate) fn enumerate_image_entries_detailed_readonly_with_cancel(
    zip_path: &Path,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<ZipEnumeration> {
    enumerate_image_entries_detailed_inner(zip_path, cancel, None, true, false)
}

/// Optional request-local limits. Ordinary UI/Remote enumeration keeps its
/// released unlimited behavior; the agent explicitly opts into bounded nesting.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NestedZipLimits {
    pub(crate) max_archive_bytes: u64,
    pub(crate) max_total_bytes: u64,
}

#[derive(Debug)]
struct NestedZipLimitExceeded;

impl std::fmt::Display for NestedZipLimitExceeded {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("nested ZIP exceeds request memory limit")
    }
}

impl std::error::Error for NestedZipLimitExceeded {}

pub(crate) fn is_nested_zip_limit_error(error: &std::io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|cause| cause.is::<NestedZipLimitExceeded>())
}

fn check_nested_zip_size(
    limits: Option<NestedZipLimits>,
    held: u64,
    size: u64,
) -> std::io::Result<()> {
    if limits.is_some_and(|limits| {
        size > limits.max_archive_bytes
            || held
                .checked_add(size)
                .is_none_or(|total| total > limits.max_total_bytes)
    }) {
        return Err(std::io::Error::other(NestedZipLimitExceeded));
    }
    Ok(())
}

pub(crate) fn enumerate_image_entries_detailed_readonly_with_cancel_and_limits(
    zip_path: &Path,
    cancel: Option<&AtomicBool>,
    limits: Option<NestedZipLimits>,
) -> std::io::Result<ZipEnumeration> {
    enumerate_image_entries_detailed_inner_with_limits(zip_path, cancel, None, true, false, limits)
}

/// DB-confirmed converted caches may live outside the current cache root. Their literal
/// member names require the same cancellable manifest read as ordinary converted caches.
pub(crate) fn enumerate_converted_image_entries_detailed_readonly_with_cancel(
    zip_path: &Path,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<ZipEnumeration> {
    enumerate_image_entries_detailed_inner(zip_path, cancel, None, true, true)
}

fn enumerate_image_entries_detailed_inner(
    zip_path: &Path,
    cancel: Option<&AtomicBool>,
    stop: Option<&AtomicBool>,
    readonly: bool,
    require_origins: bool,
) -> std::io::Result<ZipEnumeration> {
    enumerate_image_entries_detailed_inner_with_limits(
        zip_path,
        cancel,
        stop,
        readonly,
        require_origins,
        None,
    )
}

fn enumerate_image_entries_detailed_inner_with_limits(
    zip_path: &Path,
    cancel: Option<&AtomicBool>,
    stop: Option<&AtomicBool>,
    readonly: bool,
    require_origins: bool,
    limits: Option<NestedZipLimits>,
) -> std::io::Result<ZipEnumeration> {
    if cancelled_by(cancel, stop) {
        return Err(interrupted_error());
    }
    if crate::rar_loader::is_rar_path(zip_path) {
        return crate::rar_loader::enumerate_image_entries_detailed_with_cancel(zip_path, cancel);
    }
    let OpenedArchive {
        mut archive,
        key: archive_key,
    } = ARCHIVE_DIRECTORY_CACHE.open_archive_with_key(zip_path, None)?;

    // ZIP 自身の mtime も、この reader と同じ slot の identity を使う。
    let zip_mtime = archive_key
        .mtime
        .and_then(|mtime| mtime.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |mtime| mtime.as_secs() as i64);

    let mut out: Vec<ZipImageEntry> = Vec::new();
    let mut has_foreign = false;
    let mut legacy_renames: Vec<(String, String)> = Vec::new();
    enumerate_recursive_with_limits(
        &mut archive,
        Some(&archive_key),
        "",
        "",
        zip_mtime,
        &mut out,
        &mut has_foreign,
        &mut legacy_renames,
        cancel,
        stop,
        &[],
        limits,
        0,
    )?;
    // Converted caches have literal names; only their manifest recovers real boundaries.
    if require_origins || crate::archive_cache::is_under_cache_root(zip_path) {
        let manifest = read_archive_origin_manifest_with_cancel(&mut archive, cancel)?;
        if manifest.is_none()
            && (readonly
                || crate::archive_cache::mark_missing_origin_manifest_for_reconversion(zip_path))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "converted cache origin manifest is missing; reopen to reconvert",
            ));
        }
        if let Some(manifest) = manifest {
            for image in &mut out {
                image.container_ancestry = manifest
                    .images
                    .get(&image.entry_name)
                    .cloned()
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "archive origin manifest misses image",
                        )
                    })?;
            }
        }
    }
    Ok(ZipEnumeration {
        entries: out,
        has_foreign_archives: has_foreign,
        legacy_renames,
    })
}

fn read_archive_origin_manifest<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
) -> std::io::Result<Option<crate::archive_origin::ArchiveOriginManifest>> {
    read_archive_origin_manifest_with_cancel(archive, None)
}

fn read_archive_origin_manifest_with_cancel<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<Option<crate::archive_origin::ArchiveOriginManifest>> {
    if cancelled_by(cancel, None) {
        return Err(interrupted_error());
    }
    let mut member = match archive.by_name(crate::archive_origin::MANIFEST_ENTRY) {
        Ok(member) => member,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(std::io::Error::other(error)),
    };
    let mut bytes = Vec::new();
    read_to_end_with_cancel(&mut member, &mut bytes, cancel, None)?;
    let manifest: crate::archive_origin::ArchiveOriginManifest = serde_json::from_slice(&bytes)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    if manifest.version != 1 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "unsupported archive origin manifest",
        ));
    }
    Ok(Some(manifest))
}

#[cfg(test)]
pub(crate) fn nested_cache_contains(zip_path: &Path, nested_name: &str) -> bool {
    let Ok(archive) = ArchiveCacheKey::from_path(zip_path) else {
        return false;
    };
    let Ok(inner) = NESTED_CACHE.inner.lock() else {
        return false;
    };
    inner.entries.iter().any(|entry| {
        entry.key.archive == archive
            && match &entry.key.path {
                NestedCachePath::Named(name) => name == nested_name,
                NestedCachePath::RemoteIndices { display_name, .. } => display_name == nested_name,
            }
    })
}

#[cfg(test)]
static RAW_PAYLOAD_READS: LazyLock<Mutex<std::collections::HashMap<(PathBuf, String), usize>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// Count attempts to read an image RAW leaf, excluding the enclosing nested ZIP bytes.
#[cfg(test)]
pub(crate) fn raw_payload_read_count(zip_path: &Path, entry_name: &str) -> usize {
    lock_unpoisoned(&RAW_PAYLOAD_READS)
        .get(&(zip_path.to_path_buf(), entry_name.to_owned()))
        .copied()
        .unwrap_or(0)
}

#[cfg(test)]
fn note_raw_payload_read(zip_path: &Path, entry_name: &str) {
    if crate::raw_format::is_raw_path(Path::new(entry_name)) {
        *lock_unpoisoned(&RAW_PAYLOAD_READS)
            .entry((zip_path.to_path_buf(), entry_name.to_owned()))
            .or_default() += 1;
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum TestZipUnreadableMetadata {
    Encrypted,
    UnsupportedCompression,
}

/// Mark a synthetic ZIP entry unreadable without damaging its central directory.
#[cfg(test)]
pub(crate) fn mark_zip_entry_unreadable_for_test(
    bytes: &mut [u8],
    entry_name: &str,
    failure: TestZipUnreadableMetadata,
) {
    let offset = bytes
        .windows(4)
        .enumerate()
        .find_map(|(offset, magic)| {
            if magic != b"PK\x01\x02" || offset + 46 > bytes.len() {
                return None;
            }
            let name_len = u16::from_le_bytes([bytes[offset + 28], bytes[offset + 29]]) as usize;
            (bytes.get(offset + 46..offset + 46 + name_len) == Some(entry_name.as_bytes()))
                .then_some(offset)
        })
        .expect("fixture has the named central-directory entry");
    match failure {
        TestZipUnreadableMetadata::Encrypted => bytes[offset + 8] |= 1,
        // Bzip2 is valid ZIP metadata but unsupported by this build.
        TestZipUnreadableMetadata::UnsupportedCompression => {
            bytes[offset + 10..offset + 12].copy_from_slice(&12_u16.to_le_bytes());
        }
    }
}

/// Physical location of one archive entry. ZIP indices include each nested
/// container followed by the leaf index, so duplicate decoded names stay distinct.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RemoteArchiveCandidateCursor {
    Zip(Vec<usize>),
    Rar(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteImageCandidate {
    pub entry_name: String,
    pub cursor: RemoteArchiveCandidateCursor,
}

#[cfg(test)]
static REMOTE_CANDIDATE_PAYLOAD_READS: LazyLock<
    Mutex<std::collections::HashMap<(PathBuf, RemoteArchiveCandidateCursor), usize>>,
> = LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

#[cfg(test)]
pub(crate) fn candidate_payload_read_count(
    zip_path: &Path,
    cursor: &RemoteArchiveCandidateCursor,
) -> usize {
    lock_unpoisoned(&REMOTE_CANDIDATE_PAYLOAD_READS)
        .get(&(zip_path.to_path_buf(), cursor.clone()))
        .copied()
        .unwrap_or(0)
}

fn remote_readable_zip_metadata(entry: &zip::read::ZipFile<'_>) -> bool {
    !entry.encrypted()
        && matches!(
            entry.compression(),
            zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
        )
}

/// Return the next Remote archive image in reading order using directory metadata.
/// Image payloads are never read here. A nested ZIP container may be expanded via
/// the bounded cache, and is visited only when it precedes the requested candidate.
/// Pass the last unreadable candidate's cursor as `after` to continue in the
/// same request. Decoded names are display labels and are never used as cursors.
pub fn next_remote_image_candidate(
    zip_path: &Path,
    directory_prefix: Option<&str>,
    after: Option<&RemoteArchiveCandidateCursor>,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
) -> std::io::Result<Option<RemoteImageCandidate>> {
    next_remote_image_candidate_with_visibility(
        zip_path,
        directory_prefix,
        after,
        cancel,
        stop,
        &crate::file_type_visibility::FileTypeVisibility::default(),
    )
}

pub fn next_remote_image_candidate_with_visibility(
    zip_path: &Path,
    directory_prefix: Option<&str>,
    after: Option<&RemoteArchiveCandidateCursor>,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> std::io::Result<Option<RemoteImageCandidate>> {
    if cancelled_by(Some(cancel), stop) {
        return Err(interrupted_error());
    }
    if crate::rar_loader::is_rar_path(zip_path) {
        let entries = crate::rar_loader::enumerate_image_entries_detailed_with_cancel(
            zip_path,
            Some(cancel),
        )?
        .entries;
        let candidates: Vec<_> = entries
            .into_iter()
            .enumerate()
            .filter(|(_, entry)| policy.allows_physical_file(Path::new(&entry.entry_name)))
            .map(|(index, entry)| RemoteImageCandidate {
                entry_name: entry.entry_name,
                cursor: RemoteArchiveCandidateCursor::Rar(index),
            })
            .collect();
        if let Some(prefix) = directory_prefix {
            return Ok(next_after_cursor(
                ordered_remote_directory_candidates(candidates, prefix),
                after,
            ));
        }
        return Ok(next_after_cursor(candidates, after));
    }
    let OpenedArchive {
        mut archive,
        key: archive_key,
    } = ARCHIVE_DIRECTORY_CACHE.open_archive_with_key(zip_path, Some(cancel))?;
    let manifest = if policy.requires_archive_origins()
        && crate::archive_cache::is_under_cache_root(zip_path)
    {
        let manifest = read_archive_origin_manifest(&mut archive)?;
        if manifest.is_none() {
            crate::archive_cache::mark_missing_origin_manifest_for_reconversion(zip_path);
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "converted cache origin manifest is missing; reopen to reconvert",
            ));
        }
        manifest
    } else {
        None
    };
    if let Some(prefix) = directory_prefix {
        return next_remote_directory_candidate(
            &mut archive,
            Some(&archive_key),
            prefix,
            after,
            cancel,
            stop,
            policy,
            manifest.as_ref(),
        );
    }
    let mut passed_after = after.is_none();
    find_next_remote_file_candidate(
        &mut archive,
        Some(&archive_key),
        "",
        &[],
        after,
        &mut passed_after,
        cancel,
        stop,
        policy,
        manifest.as_ref(),
    )
}

fn remote_name_compare(a: &str, b: &str) -> std::cmp::Ordering {
    let sort = crate::app::BOOK_READING_PAGE_ORDER;
    sort.compare_name_keys(&sort.name_key(a), 0, &sort.name_key(b), 0)
}

fn next_after_cursor(
    candidates: impl IntoIterator<Item = RemoteImageCandidate>,
    after: Option<&RemoteArchiveCandidateCursor>,
) -> Option<RemoteImageCandidate> {
    let mut passed_after = after.is_none();
    for candidate in candidates {
        if passed_after {
            return Some(candidate);
        }
        if Some(&candidate.cursor) == after {
            passed_after = true;
        }
    }
    None
}

fn remote_metadata_indices<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
    prefix: &str,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    manifest: Option<&crate::archive_origin::ArchiveOriginManifest>,
) -> std::io::Result<Vec<(usize, String, bool)>> {
    let mut entries = Vec::new();
    for index in 0..archive.len() {
        if cancelled_by(Some(cancel), stop) {
            return Err(interrupted_error());
        }
        let Ok(entry) = archive.by_index_raw(index) else {
            continue;
        };
        let name = normalized_zip_entry_name(&entry);
        if !zip_entry_is_file(&entry, &name) || !remote_readable_zip_metadata(&entry) {
            continue;
        }
        if should_ignore(&name) {
            continue;
        }
        let Some(ext) = lowercase_ext(&name) else {
            continue;
        };
        let image = is_image_ext(&ext);
        if !policy.allows_physical_file(Path::new(&name)) {
            continue;
        }
        if image && let Some(manifest) = manifest {
            let full_name = format!("{prefix}{name}");
            let ancestry = manifest.images.get(&full_name).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "archive origin manifest misses image",
                )
            })?;
            if !ancestry.iter().all(|origin| origin.allows(policy)) {
                continue;
            }
        }
        if image || crate::folder_tree::is_zip_extension(&ext) {
            entries.push((index, name, image));
        }
    }
    Ok(entries)
}

fn remote_nested_bytes<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    index: usize,
    archive_key: Option<&ArchiveCacheKey>,
    full_name: &str,
    index_chain: &[usize],
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
) -> std::io::Result<Option<Arc<Vec<u8>>>> {
    let cache_key = archive_key.map(|archive| NestedCacheKey {
        archive: archive.clone(),
        path: NestedCachePath::RemoteIndices {
            indices: index_chain.to_vec(),
            display_name: full_name.to_owned(),
        },
    });
    if let Some(bytes) = cache_key.as_ref().and_then(|key| NESTED_CACHE.get(key)) {
        return Ok(Some(bytes));
    }
    let Ok(mut entry) = archive.by_index(index) else {
        return Ok(None);
    };
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    if read_to_end_with_cancel(&mut entry, &mut bytes, Some(cancel), stop).is_err() {
        if cancelled_by(Some(cancel), stop) {
            return Err(interrupted_error());
        }
        return Ok(None);
    }
    if cancelled_by(Some(cancel), stop) {
        return Err(interrupted_error());
    }
    let bytes = Arc::new(bytes);
    if let Some(key) = cache_key {
        NESTED_CACHE.insert(key, bytes.clone());
    }
    Ok(Some(bytes))
}

#[allow(clippy::too_many_arguments)]
fn find_next_remote_file_candidate<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    archive_key: Option<&ArchiveCacheKey>,
    prefix: &str,
    parent_indices: &[usize],
    after: Option<&RemoteArchiveCandidateCursor>,
    passed_after: &mut bool,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    manifest: Option<&crate::archive_origin::ArchiveOriginManifest>,
) -> std::io::Result<Option<RemoteImageCandidate>> {
    for (index, name, is_image) in
        remote_metadata_indices(archive, cancel, stop, prefix, policy, manifest)?
    {
        if cancelled_by(Some(cancel), stop) {
            return Err(interrupted_error());
        }
        let full_name = format!("{prefix}{name}");
        let mut indices = parent_indices.to_vec();
        indices.push(index);
        if is_image {
            let candidate = RemoteImageCandidate {
                entry_name: full_name,
                cursor: RemoteArchiveCandidateCursor::Zip(indices),
            };
            if *passed_after {
                return Ok(Some(candidate));
            }
            if Some(&candidate.cursor) == after {
                *passed_after = true;
            }
            continue;
        }
        let Some(bytes) = remote_nested_bytes(
            archive,
            index,
            archive_key,
            &full_name,
            &indices,
            cancel,
            stop,
        )?
        else {
            continue;
        };
        let Ok(mut inner) = zip::ZipArchive::new(Cursor::new(bytes.as_slice())) else {
            continue;
        };
        if let Some(found) = find_next_remote_file_candidate(
            &mut inner,
            archive_key,
            &format!("{full_name}/"),
            &indices,
            after,
            passed_after,
            cancel,
            stop,
            policy,
            manifest,
        )? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn next_remote_directory_candidate<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    archive_key: Option<&ArchiveCacheKey>,
    prefix: &str,
    after: Option<&RemoteArchiveCandidateCursor>,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    manifest: Option<&crate::archive_origin::ArchiveOriginManifest>,
) -> std::io::Result<Option<RemoteImageCandidate>> {
    let directory = prefix.trim_end_matches('/');
    let mut direct: Vec<_> = remote_metadata_indices(archive, cancel, stop, "", policy, manifest)?
        .into_iter()
        .filter_map(|(index, name, image)| {
            (image && name.rsplit_once('/').map_or("", |(parent, _)| parent) == directory)
                .then_some(RemoteImageCandidate {
                    entry_name: name,
                    cursor: RemoteArchiveCandidateCursor::Zip(vec![index]),
                })
        })
        .collect();
    sort_remote_direct_images(&mut direct);
    if (after.is_none()
        || after.is_some_and(|cursor| direct.iter().any(|entry| &entry.cursor == cursor)))
        && let Some(candidate) = next_after_cursor(direct, after)
    {
        return Ok(Some(candidate));
    }
    // No direct image remains. Collect only eligible central-directory entries,
    // expanding nested ZIP containers without preparing an image decompressor.
    let mut entries = Vec::new();
    collect_remote_metadata_candidates(
        archive,
        archive_key,
        "",
        &[],
        &mut entries,
        cancel,
        stop,
        policy,
        manifest,
    )?;
    Ok(next_after_cursor(
        ordered_remote_directory_candidates(entries, prefix),
        after,
    ))
}

fn collect_remote_metadata_candidates<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    archive_key: Option<&ArchiveCacheKey>,
    prefix: &str,
    parent_indices: &[usize],
    out: &mut Vec<RemoteImageCandidate>,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    manifest: Option<&crate::archive_origin::ArchiveOriginManifest>,
) -> std::io::Result<()> {
    for (index, name, is_image) in
        remote_metadata_indices(archive, cancel, stop, prefix, policy, manifest)?
    {
        if cancelled_by(Some(cancel), stop) {
            return Err(interrupted_error());
        }
        let full_name = format!("{prefix}{name}");
        let mut indices = parent_indices.to_vec();
        indices.push(index);
        if is_image {
            out.push(RemoteImageCandidate {
                entry_name: full_name,
                cursor: RemoteArchiveCandidateCursor::Zip(indices),
            });
            continue;
        }
        let Some(bytes) = remote_nested_bytes(
            archive,
            index,
            archive_key,
            &full_name,
            &indices,
            cancel,
            stop,
        )?
        else {
            continue;
        };
        let Ok(mut inner) = zip::ZipArchive::new(Cursor::new(bytes.as_slice())) else {
            continue;
        };
        collect_remote_metadata_candidates(
            &mut inner,
            archive_key,
            &format!("{full_name}/"),
            &indices,
            out,
            cancel,
            stop,
            policy,
            manifest,
        )?;
    }
    Ok(())
}

#[derive(Default)]
struct RemoteCandidateNode {
    images: Vec<RemoteImageCandidate>,
    dirs: std::collections::BTreeMap<String, RemoteCandidateNode>,
}

fn sort_remote_direct_images(images: &mut [RemoteImageCandidate]) {
    images.sort_by(|a, b| {
        remote_name_compare(entry_basename(&a.entry_name), entry_basename(&b.entry_name))
    });
}

fn ordered_remote_directory_candidates(
    entries: Vec<RemoteImageCandidate>,
    directory_prefix: &str,
) -> Vec<RemoteImageCandidate> {
    let mut root = RemoteCandidateNode::default();
    for entry in entries {
        let directory = entry_dir(&entry.entry_name).to_owned();
        let mut node = &mut root;
        for segment in directory.split('/').filter(|segment| !segment.is_empty()) {
            node = node.dirs.entry(segment.to_owned()).or_default();
        }
        node.images.push(entry);
    }
    let mut node = &root;
    for segment in directory_prefix
        .split('/')
        .filter(|segment| !segment.is_empty())
    {
        let Some(child) = node.dirs.get(segment) else {
            return Vec::new();
        };
        node = child;
    }
    let mut ordered = Vec::new();
    collect_remote_tree_order(node, &mut ordered);
    ordered
}

fn collect_remote_tree_order(node: &RemoteCandidateNode, out: &mut Vec<RemoteImageCandidate>) {
    let mut images = node.images.clone();
    sort_remote_direct_images(&mut images);
    out.extend(images);
    let mut dirs: Vec<_> = node.dirs.iter().collect();
    dirs.sort_by(|a, b| remote_name_compare(a.0, b.0));
    for (_, child) in dirs {
        collect_remote_tree_order(child, out);
    }
}

/// Resolve an explicit ZIP entry through the normal exact/legacy/decoded-name
/// lookup, retaining each physical index for later payload reads and RAW identity.
pub fn resolve_remote_image_candidate(
    zip_path: &Path,
    entry_name: &str,
    cancel: &Arc<AtomicBool>,
) -> std::io::Result<RemoteImageCandidate> {
    if is_cancelled(Some(cancel)) {
        return Err(interrupted_error());
    }
    if crate::rar_loader::is_rar_path(zip_path) {
        let entries = crate::rar_loader::enumerate_image_entries_detailed_with_cancel(
            zip_path,
            Some(cancel),
        )?
        .entries;
        return entries
            .into_iter()
            .enumerate()
            .find(|(_, entry)| entry.entry_name == entry_name)
            .map(|(index, entry)| RemoteImageCandidate {
                entry_name: entry.entry_name,
                cursor: RemoteArchiveCandidateCursor::Rar(index),
            })
            .ok_or_else(|| entry_not_found(entry_name));
    }
    let OpenedArchive {
        mut archive,
        key: archive_key,
    } = ARCHIVE_DIRECTORY_CACHE.open_archive_with_key(zip_path, Some(cancel))?;
    let parts = split_nested_zip_path(entry_name);
    match resolve_entry_index(
        &mut archive,
        entry_name,
        Some(archive_key.clone()),
        Some(cancel),
    ) {
        Ok(index) => {
            let entry = archive
                .by_index_raw(index)
                .map_err(|error| zip_error_to_io(error, Some(cancel)))?;
            let name = normalized_zip_entry_name(&entry);
            if zip_entry_is_file(&entry, &name) && remote_readable_zip_metadata(&entry) {
                return Ok(RemoteImageCandidate {
                    entry_name: name,
                    cursor: RemoteArchiveCandidateCursor::Zip(vec![index]),
                });
            }
            if parts.len() < 2 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "ZIP entry is not readable",
                ));
            }
            // The named loader falls through after a literal read failure.
            // Metadata already proves this literal cannot be read; resolve
            // the nested path without reading either image payload here.
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    if parts.len() < 2 {
        return Err(entry_not_found(entry_name));
    }
    let mut indices = Vec::new();
    resolve_remote_nested_candidate(
        &mut archive,
        Some(&archive_key),
        &parts,
        "",
        &mut indices,
        cancel,
    )
}

/// S2c identification never resolves a nested path or reads image payloads.
/// Literal entries containing `.zip/` are still direct physical entries.
pub(crate) fn resolve_direct_raw_prefetch_candidate(
    zip_path: &Path,
    entry_name: &str,
    cancel: &Arc<AtomicBool>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> std::io::Result<Option<(RemoteImageCandidate, u64)>> {
    if is_cancelled(Some(cancel)) {
        return Err(interrupted_error());
    }
    if crate::rar_loader::is_rar_path(zip_path) {
        return Ok(None);
    }
    let OpenedArchive { mut archive, key } =
        ARCHIVE_DIRECTORY_CACHE.open_archive_with_key(zip_path, Some(cancel))?;
    let index = match resolve_entry_index(&mut archive, entry_name, Some(key), Some(cancel)) {
        Ok(index) => index,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let entry = archive
        .by_index_raw(index)
        .map_err(|error| zip_error_to_io(error, Some(cancel)))?;
    let name = normalized_zip_entry_name(&entry);
    let size = entry.size();
    if !zip_entry_is_file(&entry, &name)
        || !remote_readable_zip_metadata(&entry)
        || !crate::raw_format::is_raw_path(Path::new(&name))
        || size > 256 * 1024 * 1024
        || !policy.allows_physical_file(Path::new(&name))
    {
        return Ok(None);
    }
    drop(entry);
    // A direct literal name proves there are no physical nested boundaries. A
    // converted cache instead carries those boundaries in its origin manifest.
    if policy.requires_archive_origins() && crate::archive_cache::is_under_cache_root(zip_path) {
        let Some(manifest) = read_archive_origin_manifest_with_cancel(&mut archive, Some(cancel))?
        else {
            return Ok(None);
        };
        let Some(ancestry) = manifest.images.get(&name) else {
            return Ok(None);
        };
        if !ancestry.iter().all(|origin| origin.allows(policy)) {
            return Ok(None);
        }
    }
    if is_cancelled(Some(cancel)) {
        return Err(interrupted_error());
    }
    Ok(Some((
        RemoteImageCandidate {
            entry_name: name,
            cursor: RemoteArchiveCandidateCursor::Zip(vec![index]),
        },
        size,
    )))
}

pub(crate) fn read_direct_raw_prefetch_candidate(
    zip_path: &Path,
    candidate: &RemoteImageCandidate,
    size_limit: u64,
    cancel: &Arc<AtomicBool>,
) -> std::io::Result<Vec<u8>> {
    let RemoteArchiveCandidateCursor::Zip(indices) = &candidate.cursor else {
        return Err(std::io::Error::other("prefetch requires ZIP"));
    };
    if indices.len() != 1 || size_limit > 256 * 1024 * 1024 {
        return Err(std::io::Error::other(
            "prefetch requires a bounded direct entry",
        ));
    }
    let mut archive = ARCHIVE_DIRECTORY_CACHE.open_archive(zip_path, Some(cancel))?;
    let mut entry = archive
        .by_index(indices[0])
        .map_err(|error| zip_error_to_io(error, Some(cancel)))?;
    if normalized_zip_entry_name(&entry) != candidate.entry_name || entry.size() != size_limit {
        return Err(std::io::Error::other("prefetch entry changed"));
    }
    read_raw_prefetch_bounded(&mut entry, size_limit, cancel)
}

fn read_raw_prefetch_bounded(
    reader: &mut impl Read,
    size_limit: u64,
    cancel: &AtomicBool,
) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    read_to_end_with_cancel(
        &mut reader.take(size_limit + 1),
        &mut bytes,
        Some(cancel),
        None,
    )?;
    if bytes.len() as u64 > size_limit {
        return Err(std::io::Error::other(
            "prefetch entry exceeds central-directory size",
        ));
    }
    Ok(bytes)
}

fn resolve_remote_nested_candidate<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    archive_key: Option<&ArchiveCacheKey>,
    parts: &[&str],
    prefix: &str,
    indices: &mut Vec<usize>,
    cancel: &Arc<AtomicBool>,
) -> std::io::Result<RemoteImageCandidate> {
    if is_cancelled(Some(cancel)) {
        return Err(interrupted_error());
    }
    let index = resolve_entry_index(archive, parts[0], None, Some(cancel))?;
    let entry = archive
        .by_index_raw(index)
        .map_err(|error| zip_error_to_io(error, Some(cancel)))?;
    let name = normalized_zip_entry_name(&entry);
    if !zip_entry_is_file(&entry, &name) || !remote_readable_zip_metadata(&entry) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "ZIP entry is not readable",
        ));
    }
    let full_name = format!("{prefix}{name}");
    indices.push(index);
    drop(entry);
    if parts.len() == 1 {
        return Ok(RemoteImageCandidate {
            entry_name: full_name,
            cursor: RemoteArchiveCandidateCursor::Zip(indices.clone()),
        });
    }
    let bytes = remote_nested_bytes(
        archive,
        index,
        archive_key,
        &full_name,
        indices,
        cancel,
        None,
    )?
    .ok_or_else(|| std::io::Error::other("nested ZIP entry is unreadable"))?;
    let reader = CancellableReader::new(Cursor::new(bytes.as_slice()), Some(cancel.clone()));
    let mut inner =
        zip::ZipArchive::new(reader).map_err(|error| zip_error_to_io(error, Some(cancel)))?;
    resolve_remote_nested_candidate(
        &mut inner,
        archive_key,
        &parts[1..],
        &format!("{full_name}/"),
        indices,
        cancel,
    )
}

/// Read exactly the physical leaf selected by the metadata cursor. Nested ZIP
/// cache lookups use the index chain, so equal decoded names never alias.
pub fn read_remote_image_candidate_bytes_cancellable(
    zip_path: &Path,
    candidate: &RemoteImageCandidate,
    cancel: &Arc<AtomicBool>,
) -> std::io::Result<Vec<u8>> {
    if is_cancelled(Some(cancel)) {
        return Err(interrupted_error());
    }
    match &candidate.cursor {
        RemoteArchiveCandidateCursor::Rar(_) => {
            #[cfg(test)]
            note_remote_candidate_payload_read(zip_path, candidate);
            crate::rar_loader::read_entry_bytes(zip_path, &candidate.entry_name)
        }
        RemoteArchiveCandidateCursor::Zip(indices) if !indices.is_empty() => {
            let OpenedArchive {
                mut archive,
                key: archive_key,
            } = ARCHIVE_DIRECTORY_CACHE.open_archive_with_key(zip_path, Some(cancel))?;
            read_remote_zip_candidate_recursive(
                &mut archive,
                zip_path,
                Some(&archive_key),
                &candidate.entry_name,
                indices,
                &[],
                "",
                cancel,
            )
        }
        RemoteArchiveCandidateCursor::Zip(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "empty ZIP entry cursor",
        )),
    }
}

#[cfg(test)]
fn note_remote_candidate_payload_read(zip_path: &Path, candidate: &RemoteImageCandidate) {
    *lock_unpoisoned(&REMOTE_CANDIDATE_PAYLOAD_READS)
        .entry((zip_path.to_path_buf(), candidate.cursor.clone()))
        .or_default() += 1;
    note_raw_payload_read(zip_path, &candidate.entry_name);
}

#[allow(clippy::too_many_arguments)]
fn read_remote_zip_candidate_recursive<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    outer_zip_path: &Path,
    archive_key: Option<&ArchiveCacheKey>,
    candidate_name: &str,
    indices: &[usize],
    parent_indices: &[usize],
    prefix: &str,
    cancel: &Arc<AtomicBool>,
) -> std::io::Result<Vec<u8>> {
    if is_cancelled(Some(cancel)) {
        return Err(interrupted_error());
    }
    let index = indices[0];
    if indices.len() == 1 {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| zip_error_to_io(error, Some(cancel)))?;
        #[cfg(test)]
        note_remote_candidate_payload_read(
            outer_zip_path,
            &RemoteImageCandidate {
                entry_name: candidate_name.to_owned(),
                cursor: RemoteArchiveCandidateCursor::Zip(
                    parent_indices.iter().copied().chain([index]).collect(),
                ),
            },
        );
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        read_to_end_with_cancel(&mut entry, &mut bytes, Some(cancel), None)?;
        return Ok(bytes);
    }
    let entry = archive
        .by_index_raw(index)
        .map_err(|error| zip_error_to_io(error, Some(cancel)))?;
    let full_name = format!("{prefix}{}", normalized_zip_entry_name(&entry));
    drop(entry);
    let mut chain = parent_indices.to_vec();
    chain.push(index);
    let bytes = remote_nested_bytes(
        archive,
        index,
        archive_key,
        &full_name,
        &chain,
        cancel,
        None,
    )?
    .ok_or_else(|| std::io::Error::other("nested ZIP entry is unreadable"))?;
    let reader = CancellableReader::new(Cursor::new(bytes.as_slice()), Some(cancel.clone()));
    let mut inner =
        zip::ZipArchive::new(reader).map_err(|error| zip_error_to_io(error, Some(cancel)))?;
    read_remote_zip_candidate_recursive(
        &mut inner,
        outer_zip_path,
        archive_key,
        candidate_name,
        &indices[1..],
        &chain,
        &format!("{full_name}/"),
        cancel,
    )
}

/// Conservative RAW possibility check for early cache lookups that precede
/// representative selection. Actual Remote prefetch resolves its representative.
/// A nested archive is opaque here, and an unreadable image may expose later RAW.
pub fn prefetch_may_select_raw_without_extraction(
    zip_path: &Path,
    directory_prefix: Option<&str>,
) -> std::io::Result<bool> {
    if crate::rar_loader::is_rar_path(zip_path) {
        let entries = crate::rar_loader::enumerate_image_entries_detailed(zip_path)?.entries;
        return Ok(entries.iter().any(|entry| {
            crate::raw_format::is_raw_path(Path::new(&entry.entry_name))
                && directory_prefix.is_none_or(|prefix| entry.entry_name.starts_with(prefix))
        }));
    }
    let mut archive = ARCHIVE_DIRECTORY_CACHE.open_archive(zip_path, None)?;
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index(index) else {
            continue;
        };
        let name = normalized_zip_entry_name(&entry);
        if !zip_entry_is_file(&entry, &name) {
            continue;
        }
        if should_ignore(&name) {
            continue;
        }
        let Some(ext) = lowercase_ext(&name) else {
            continue;
        };
        if crate::folder_tree::is_zip_extension(&ext) {
            let nested_prefix = format!("{name}/");
            if directory_prefix
                .is_none_or(|prefix| name.starts_with(prefix) || prefix.starts_with(&nested_prefix))
            {
                return Ok(true);
            }
        } else if crate::raw_format::is_raw_path(Path::new(&name))
            && directory_prefix.is_none_or(|prefix| name.starts_with(prefix))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn enumerate_recursive<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    archive_key: Option<&ArchiveCacheKey>,
    prefix: &str,
    legacy_prefix: &str,
    zip_mtime: i64,
    out: &mut Vec<ZipImageEntry>,
    has_foreign: &mut bool,
    legacy_renames: &mut Vec<(String, String)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    stop: Option<&AtomicBool>,
    ancestry: &[crate::archive_origin::ArchiveContainerOrigin],
) -> std::io::Result<()> {
    enumerate_recursive_with_limits(
        archive,
        archive_key,
        prefix,
        legacy_prefix,
        zip_mtime,
        out,
        has_foreign,
        legacy_renames,
        cancel,
        stop,
        ancestry,
        None,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn enumerate_recursive_with_limits<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    archive_key: Option<&ArchiveCacheKey>,
    prefix: &str,
    legacy_prefix: &str,
    zip_mtime: i64,
    out: &mut Vec<ZipImageEntry>,
    has_foreign: &mut bool,
    legacy_renames: &mut Vec<(String, String)>,
    cancel: Option<&AtomicBool>,
    stop: Option<&AtomicBool>,
    ancestry: &[crate::archive_origin::ArchiveContainerOrigin],
    limits: Option<NestedZipLimits>,
    held: u64,
) -> std::io::Result<()> {
    let len = archive.len();
    for i in 0..len {
        if cancelled_by(cancel, stop) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "ZIP enumeration cancelled",
            ));
        }
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        let name = normalized_zip_entry_name(&entry);
        if !zip_entry_is_file(&entry, &name) {
            continue;
        }
        if should_ignore(&name) {
            continue;
        }
        let Some(ext) = lowercase_ext(&name) else {
            continue;
        };
        let full_name = format!("{prefix}{name}");
        // v1.3.x までの entry_name (zip crate の CP437 デコード)。CP932 名 ZIP では
        // 新デコード名と異なり、その差分がリリース済み per-page キーの移行対象になる。
        let legacy_name = legacy_zip_entry_name(&entry);
        let legacy_full = format!("{legacy_prefix}{legacy_name}");
        if is_image_ext(&ext) {
            if legacy_full != full_name {
                legacy_renames.push((legacy_full, full_name.clone()));
            }
            out.push(ZipImageEntry {
                entry_name: full_name,
                uncompressed_size: entry.size(),
                mtime: zip_mtime,
                container_ancestry: ancestry.to_vec(),
            });
            continue;
        }
        // RAR/7z/LZH 等の非 ZIP アーカイブはこの経路では読めない (スキップされる)。
        // 検出だけして呼び出し側に伝え、「展開キャッシュへの変換」の提案につなげる (v1.3.0)。
        if crate::archive_converter::ArchiveFormat::from_extension(&ext).is_some() {
            *has_foreign = true;
            continue;
        }
        if crate::folder_tree::is_zip_extension(&ext) {
            let size = entry.size();
            // Check the declaration before allocating or consulting shared bytes.
            check_nested_zip_size(limits, held, size)?;
            let cache_key = archive_key.map(|archive| NestedCacheKey {
                archive: archive.clone(),
                path: NestedCachePath::Named(full_name.clone()),
            });
            let cached = cache_key.as_ref().and_then(|key| NESTED_CACHE.get(key));
            let bytes = match cached {
                Some(b) => {
                    check_nested_zip_size(limits, held, b.capacity() as u64)?;
                    drop(entry);
                    b
                }
                None => {
                    let mut buf = Vec::with_capacity(size as usize);
                    let read = match limits {
                        Some(limits) => read_nested_zip_bounded(
                            &mut entry, &mut buf, cancel, stop, limits, held,
                        ),
                        None => read_to_end_with_cancel(&mut entry, &mut buf, cancel, stop),
                    };
                    if let Err(error) = read {
                        if cancelled_by(cancel, stop) {
                            return Err(interrupted_error());
                        }
                        if is_nested_zip_limit_error(&error) {
                            return Err(error);
                        }
                        continue;
                    }
                    drop(entry);
                    let arc = Arc::new(buf);
                    if let Some(key) = cache_key {
                        NESTED_CACHE.insert(key, arc.clone());
                    }
                    arc
                }
            };
            let cursor = Cursor::new(bytes.as_slice());
            let Ok(mut inner) = zip::ZipArchive::new(cursor) else {
                continue;
            };
            let new_prefix = format!("{full_name}/");
            let new_legacy_prefix = format!("{legacy_full}/");
            let mut next_ancestry = ancestry.to_vec();
            let mut locators = ancestry
                .last()
                .map(|origin| origin.locators.clone())
                .unwrap_or_default();
            locators.push(crate::archive_origin::ArchiveEntryLocator {
                index: i,
                member_name: name,
            });
            next_ancestry.push(crate::archive_origin::ArchiveContainerOrigin {
                locators,
                category: crate::file_type_visibility::FileTypeCategory::Zip,
                navigation_prefix: new_prefix.clone(),
            });
            enumerate_recursive_with_limits(
                &mut inner,
                archive_key,
                &new_prefix,
                &new_legacy_prefix,
                zip_mtime,
                out,
                has_foreign,
                legacy_renames,
                cancel,
                stop,
                &next_ancestry,
                limits,
                held + bytes.capacity() as u64,
            )?;
        }
    }
    Ok(())
}

/// Do not trust a central-directory size while expanding compressed content.
/// Probe one byte beyond the available budget without extending the allocation.
fn read_nested_zip_bounded(
    reader: &mut impl Read,
    bytes: &mut Vec<u8>,
    cancel: Option<&AtomicBool>,
    stop: Option<&AtomicBool>,
    limits: NestedZipLimits,
    held: u64,
) -> std::io::Result<()> {
    let mut buffer = [0u8; 64 * 1024];
    loop {
        if cancelled_by(cancel, stop) {
            return Err(interrupted_error());
        }
        let remaining = limits
            .max_archive_bytes
            .min(limits.max_total_bytes.saturating_sub(held))
            .saturating_sub(bytes.len() as u64);
        let read_len = (remaining.saturating_add(1)).min(buffer.len() as u64) as usize;
        let count = reader.read(&mut buffer[..read_len])?;
        if count == 0 {
            return Ok(());
        }
        check_nested_zip_size(Some(limits), held, bytes.len() as u64 + count as u64)?;
        // Avoid Vec's geometric capacity growth exceeding the admitted budget
        // when the actual payload is larger than its declared size.
        if bytes.len() + count > bytes.capacity() {
            bytes.reserve_exact(count);
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}

fn cancelled_by(cancel: Option<&AtomicBool>, stop: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|token| token.load(Ordering::Relaxed))
        || stop.is_some_and(|token| token.load(Ordering::Relaxed))
}

/// Shared policy-aware first page for navigation and representatives, on the caller's worker.
pub fn visible_image_entry(
    zip_path: &Path,
    entry_name: &str,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> std::io::Result<bool> {
    if !policy.allows_physical_file(Path::new(entry_name)) {
        return Ok(false);
    }
    if !policy.requires_archive_origins() {
        return Ok(true);
    }
    Ok(enumerate_image_entries_detailed(zip_path)?
        .entries
        .iter()
        .any(|entry| {
            entry.entry_name == entry_name
                && entry
                    .container_ancestry
                    .iter()
                    .all(|origin| origin.allows(policy))
        }))
}

pub fn first_visible_image_entry(
    path: &Path,
    cancel: Option<&AtomicBool>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> Option<String> {
    if policy.is_all_visible() {
        return first_image_entry(path, cancel);
    }
    enumerate_image_entries_detailed_with_cancel(path, cancel)
        .ok()?
        .entries
        .into_iter()
        .find(|entry| {
            policy.allows_physical_file(Path::new(&entry.entry_name))
                && entry
                    .container_ancestry
                    .iter()
                    .all(|origin| origin.allows(policy))
        })
        .map(|entry| entry.entry_name)
}

fn read_to_end_with_cancel(
    reader: &mut impl Read,
    output: &mut Vec<u8>,
    cancel: Option<&AtomicBool>,
    stop: Option<&AtomicBool>,
) -> std::io::Result<()> {
    let mut chunk = [0_u8; 64 * 1024];
    loop {
        if cancelled_by(cancel, stop) {
            return Err(interrupted_error());
        }
        match reader.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(read) => output.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

/// ZIP ファイルの最初の画像エントリ名を返す。
/// フォルダ一覧でのサムネイル表示用 (1枚目のみ高速取得) と、
/// `folder_should_stop` での画像有無判定に使う。ネスト ZIP 内にしか画像がない
/// 場合も追跡して返す。
///
/// `cancel` が指定されていれば各エントリ検査前にチェックし、セット時は
/// `None` を返して早期離脱する (巨大な非画像 ZIP のスキャン中に Ctrl+↑↓
/// 連打がきたとき DFS をすぐ畳めるようにするため)。
pub fn first_image_entry(zip_path: &Path, cancel: Option<&AtomicBool>) -> Option<String> {
    if crate::rar_loader::is_rar_path(zip_path) {
        return crate::rar_loader::first_image_entry(zip_path, cancel);
    }
    let OpenedArchive {
        mut archive,
        key: archive_key,
    } = ARCHIVE_DIRECTORY_CACHE
        .open_archive_with_key(zip_path, None)
        .ok()?;
    first_image_recursive(&mut archive, Some(&archive_key), "", cancel)
}

fn first_image_recursive<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    archive_key: Option<&ArchiveCacheKey>,
    prefix: &str,
    cancel: Option<&AtomicBool>,
) -> Option<String> {
    let len = archive.len();
    for i in 0..len {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return None;
        }
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        let name = normalized_zip_entry_name(&entry);
        if !zip_entry_is_file(&entry, &name) {
            continue;
        }
        if should_ignore(&name) {
            continue;
        }
        let Some(ext) = lowercase_ext(&name) else {
            continue;
        };
        let full_name = format!("{prefix}{name}");
        if is_image_ext(&ext) {
            return Some(full_name);
        }
        if crate::folder_tree::is_zip_extension(&ext) {
            let size = entry.size();
            let cache_key = archive_key.map(|archive| NestedCacheKey {
                archive: archive.clone(),
                path: NestedCachePath::Named(full_name.clone()),
            });
            let cached = cache_key.as_ref().and_then(|key| NESTED_CACHE.get(key));
            let bytes = match cached {
                Some(b) => {
                    drop(entry);
                    b
                }
                None => {
                    let mut buf = Vec::with_capacity(size as usize);
                    if entry.read_to_end(&mut buf).is_err() {
                        continue;
                    }
                    drop(entry);
                    let arc = Arc::new(buf);
                    if let Some(key) = cache_key {
                        NESTED_CACHE.insert(key, arc.clone());
                    }
                    arc
                }
            };
            let cursor = Cursor::new(bytes.as_slice());
            let Ok(mut inner) = zip::ZipArchive::new(cursor) else {
                continue;
            };
            let new_prefix = format!("{full_name}/");
            if let Some(found) = first_image_recursive(&mut inner, archive_key, &new_prefix, cancel)
            {
                return Some(found);
            }
        }
    }
    None
}

/// ZIP を 1 回だけ開き、最初の画像エントリを探してそのバイト列を読み取る。
///
/// ネットワークドライブでは ZIP の open が高コストなため、外側 ZIP については
/// 1 回 open を維持する。ネスト ZIP 展開時は内側を `Cursor` 経由で開くので
/// 追加の disk I/O は発生しない。
///
/// 戻り値: `Some((entry_name, bytes))` or `None` (画像エントリが無い場合)
pub fn read_first_image_bytes(zip_path: &Path) -> Option<(String, Vec<u8>)> {
    read_first_image_bytes_impl(zip_path, None, None)
        .ok()
        .flatten()
}

/// Remote page representative selection. The selected entry is the same one
/// the legacy first-image loader would return, but nested extraction and image
/// reads stop at the same cancellation boundaries as entry reads.
pub fn read_first_image_bytes_cancellable(
    zip_path: &Path,
    cancel: &Arc<AtomicBool>,
) -> std::io::Result<Option<(String, Vec<u8>)>> {
    read_first_image_bytes_cancellable_with_stop(zip_path, cancel, None)
}

pub fn read_first_image_bytes_cancellable_with_stop(
    zip_path: &Path,
    cancel: &Arc<AtomicBool>,
    stop: Option<&AtomicBool>,
) -> std::io::Result<Option<(String, Vec<u8>)>> {
    read_first_image_bytes_impl(zip_path, Some(cancel), stop)
}

fn read_first_image_bytes_impl(
    zip_path: &Path,
    cancel: Option<&Arc<AtomicBool>>,
    stop: Option<&AtomicBool>,
) -> std::io::Result<Option<(String, Vec<u8>)>> {
    if cancelled_by(cancel.map(Arc::as_ref), stop) {
        return Err(interrupted_error());
    }
    if crate::rar_loader::is_rar_path(zip_path) {
        let result = crate::rar_loader::read_first_image_bytes(zip_path);
        return if cancelled_by(cancel.map(Arc::as_ref), stop) {
            Err(interrupted_error())
        } else {
            Ok(result)
        };
    }
    let t0 = std::time::Instant::now();
    let OpenedArchive {
        mut archive,
        key: archive_key,
    } = ARCHIVE_DIRECTORY_CACHE.open_archive_with_key(zip_path, cancel)?;
    let file_size = archive_key.len;
    let result = read_first_image_recursive(
        &mut archive,
        zip_path,
        Some(&archive_key),
        "",
        cancel.map(Arc::as_ref),
        stop,
    )?;
    let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
    if total_ms > 50.0
        && let Some((ref name, ref bytes)) = result
    {
        crate::log!(
            "      [zip detail] zip_size={} bytes total={total_ms:.0}ms bytes={} {}  {}",
            mimageviewer_safe_log::RoundedBytes::new(file_size),
            mimageviewer_safe_log::RoundedBytes::new(bytes.len() as u64),
            name,
            zip_path.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
        );
    }
    Ok(result)
}

fn read_first_image_recursive<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    outer_zip_path: &Path,
    archive_key: Option<&ArchiveCacheKey>,
    prefix: &str,
    cancel: Option<&AtomicBool>,
    stop: Option<&AtomicBool>,
) -> std::io::Result<Option<(String, Vec<u8>)>> {
    let len = archive.len();
    for i in 0..len {
        if cancelled_by(cancel, stop) {
            return Err(interrupted_error());
        }
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        let name = normalized_zip_entry_name(&entry);
        if !zip_entry_is_file(&entry, &name) {
            continue;
        }
        if should_ignore(&name) {
            continue;
        }
        let Some(ext) = lowercase_ext(&name) else {
            continue;
        };
        let full_name = format!("{prefix}{name}");
        if is_image_ext(&ext) {
            #[cfg(test)]
            note_raw_payload_read(outer_zip_path, &full_name);
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            if read_to_end_with_cancel(&mut entry, &mut bytes, cancel, stop).is_err() {
                if cancelled_by(cancel, stop) {
                    return Err(interrupted_error());
                }
                continue;
            }
            return Ok(Some((full_name, bytes)));
        }
        if crate::folder_tree::is_zip_extension(&ext) {
            let size = entry.size();
            let cache_key = archive_key.map(|archive| NestedCacheKey {
                archive: archive.clone(),
                path: NestedCachePath::Named(full_name.clone()),
            });
            let cached = cache_key.as_ref().and_then(|key| NESTED_CACHE.get(key));
            let bytes = match cached {
                Some(b) => {
                    drop(entry);
                    b
                }
                None => {
                    let mut buf = Vec::with_capacity(size as usize);
                    if read_to_end_with_cancel(&mut entry, &mut buf, cancel, stop).is_err() {
                        if cancelled_by(cancel, stop) {
                            return Err(interrupted_error());
                        }
                        continue;
                    }
                    drop(entry);
                    let arc = Arc::new(buf);
                    if let Some(key) = cache_key {
                        NESTED_CACHE.insert(key, arc.clone());
                    }
                    arc
                }
            };
            let cursor = Cursor::new(bytes.as_slice());
            let Ok(mut inner) = zip::ZipArchive::new(cursor) else {
                continue;
            };
            let new_prefix = format!("{full_name}/");
            if let Some(found) = read_first_image_recursive(
                &mut inner,
                outer_zip_path,
                archive_key,
                &new_prefix,
                cancel,
                stop,
            )? {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

/// ZIP 内の特定エントリの生バイト列を取り出す。
///
/// `entry_name` がネスト ZIP パス (例: "chapters/ch01.zip/page01.jpg") の場合、
/// 途中の `.zip` ファイルを順に展開して読み取る。中間バイト列は LRU キャッシュに
/// 保持されるため、同じ内側 ZIP 内のエントリを連続で読む場合は再展開コストが
/// 発生しない。
pub fn read_entry_bytes(zip_path: &Path, entry_name: &str) -> std::io::Result<Vec<u8>> {
    read_entry_bytes_impl(zip_path, entry_name, None)
}

/// [`read_entry_bytes`] の cancel 対応版。外側・入れ子 ZIP の reader I/O 境界で停止する。
pub fn read_entry_bytes_cancellable(
    zip_path: &Path,
    entry_name: &str,
    cancel: &Arc<AtomicBool>,
) -> std::io::Result<Vec<u8>> {
    read_entry_bytes_impl(zip_path, entry_name, Some(cancel))
}

fn read_entry_bytes_impl(
    zip_path: &Path,
    entry_name: &str,
    cancel: Option<&Arc<AtomicBool>>,
) -> std::io::Result<Vec<u8>> {
    if is_cancelled(cancel) {
        return Err(interrupted_error());
    }
    #[cfg(test)]
    note_raw_payload_read(zip_path, entry_name);
    if crate::rar_loader::is_rar_path(zip_path) {
        return crate::rar_loader::read_entry_bytes(zip_path, entry_name);
    }
    let opened = ARCHIVE_DIRECTORY_CACHE.open_archive_with_key(zip_path, cancel)?;
    read_entry_bytes_from_opened_archive(opened, entry_name, cancel)
}

/// Resolve literal and nested entries against one outer reader/slot identity.
/// Acquire the directory even on a nested-byte hit; reopening midway could mix generations.
fn read_entry_bytes_from_opened_archive(
    opened: OpenedArchive,
    entry_name: &str,
    cancel: Option<&Arc<AtomicBool>>,
) -> std::io::Result<Vec<u8>> {
    let OpenedArchive {
        mut archive,
        key: archive_key,
    } = opened;
    let parts = split_nested_zip_path(entry_name);
    if parts.len() == 1 {
        return read_by_name(
            &mut archive,
            entry_name,
            Some(archive_key.clone()),
            cancel.map(Arc::as_ref),
        );
    }

    // 最深のキャッシュヒットを探す。キー = parts[0..level].join("/")
    let mut current_bytes: Option<Arc<Vec<u8>>> = None;
    let mut start_level: usize = 0;
    for level in (1..parts.len()).rev() {
        let key = NestedCacheKey {
            archive: archive_key.clone(),
            path: NestedCachePath::Named(parts[0..level].join("/")),
        };
        if let Some(b) = NESTED_CACHE.get(&key) {
            current_bytes = Some(b);
            start_level = level;
            break;
        }
    }

    // 変換キャッシュ ZIP (入れ子アーカイブ展開済み、v1.3.0) は "inner.zip/p01.jpg" の
    // ような **literal なフラットエントリ** を持つ (エントリ名自体に ".zip/" 区切りが
    // 含まれる)。ネスト境界として分割解決する前に、まずフルネーム一致を直接試す:
    // - 変換キャッシュ: 常にここで解決される (ネスト展開コストなし)。
    // - 実ネスト ZIP: フルネームのエントリは存在しないので 1 回 miss して従来経路へ。
    //   miss を払うのは NESTED_CACHE が冷えている初回だけ (ヒット後はこの分岐に来ない)。
    // - 病的ケース: 同一 ZIP が実エントリ "book.zip" と literal "book.zip/p.jpg" を
    //   **両方**持つ場合、cold 読みは literal 側を返す (列挙も両方を別エントリとして
    //   挙げており identity は元々曖昧。どちらかを決定的に選ぶ仕様とする、Codex P3)。
    if current_bytes.is_none() {
        if let Ok(bytes) = read_by_name(
            &mut archive,
            entry_name,
            Some(archive_key.clone()),
            cancel.map(Arc::as_ref),
        ) {
            return Ok(bytes);
        }
        if is_cancelled(cancel) {
            return Err(interrupted_error());
        }
    }

    // start_level から葉 (parts.len() - 1) までを順に展開しながら読む。
    // キャッシュヒットしなかった場合、start_level = 0 で外側 ZIP から開始する。
    let mut level = start_level;
    while level < parts.len() - 1 {
        // parts[level] は内側 ZIP のエントリ。中身は別の ZIP バイト列。
        let next_bytes: Vec<u8> = match &current_bytes {
            Some(b) => read_entry_from_bytes(b, parts[level], cancel)?,
            None => read_by_name(
                &mut archive,
                parts[level],
                Some(archive_key.clone()),
                cancel.map(Arc::as_ref),
            )?,
        };
        let arc = Arc::new(next_bytes);
        NESTED_CACHE.insert(
            NestedCacheKey {
                archive: archive_key.clone(),
                path: NestedCachePath::Named(parts[0..=level].join("/")),
            },
            arc.clone(),
        );
        current_bytes = Some(arc);
        level += 1;
    }

    // 葉の読み取り
    let leaf = parts[parts.len() - 1];
    match &current_bytes {
        Some(b) => read_entry_from_bytes(b, leaf, cancel),
        None => read_by_name(
            &mut archive,
            leaf,
            Some(archive_key.clone()),
            cancel.map(Arc::as_ref),
        ),
    }
}
fn read_entry_from_bytes(
    bytes: &Arc<Vec<u8>>,
    entry_name: &str,
    cancel: Option<&Arc<AtomicBool>>,
) -> std::io::Result<Vec<u8>> {
    let reader = CancellableReader::new(Cursor::new(bytes.as_slice()), cancel.cloned());
    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|error| zip_error_to_io(error, cancel.map(Arc::as_ref)))?;
    // メモリ上の子 ZIP は安定したキャッシュキーを持たないので index キャッシュなし
    // (走査は raw メタのみで解凍を伴わない)。
    read_by_name(&mut archive, entry_name, None, cancel.map(Arc::as_ref))
}

/// エントリ名から index を解く。**名前解決はここだけが持つ。**
///
/// 正確名 → 旧形式の `\` 区切り → 生メタから復号した名前、の順。日本語の書庫は
/// Shift-JIS の生名を持つことがあり、復号した名前では `index_for_name` が当たらない。
/// 部分読みを別経路で書いたときにこの段を丸ごと落とし、**その書庫では寸法が 1 件も
/// 取れなかった** (2026-08-26)。読み方が増えても、解決の順番は複製しないこと。
pub(crate) fn resolve_entry_index<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    entry_name: &str,
    cache_key: Option<ArchiveCacheKey>,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<usize> {
    if let Some(index) = archive.index_for_name(entry_name) {
        return Ok(index);
    }
    let legacy_name = entry_name.replace('/', "\\");
    if legacy_name != entry_name
        && let Some(index) = archive.index_for_name(&legacy_name)
    {
        return Ok(index);
    }
    decoded_name_index(archive, entry_name, cache_key, cancel)
}

fn read_by_name<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    entry_name: &str,
    cache_key: Option<ArchiveCacheKey>,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<Vec<u8>> {
    let index = resolve_entry_index(archive, entry_name, cache_key, cancel)?;
    read_by_index(archive, index, cancel)
}

/// エントリの先頭 `limit` バイトだけを読む。画像ヘッダから寸法を取るための限定 API。
fn read_prefix_by_name<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    entry_name: &str,
    cache_key: Option<ArchiveCacheKey>,
    limit: u64,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<Vec<u8>> {
    let index = resolve_entry_index(archive, entry_name, cache_key, cancel)?;
    let mut entry = archive
        .by_index(index)
        .map_err(|error| zip_error_to_io(error, cancel))?;
    let mut bytes = Vec::with_capacity(limit.min(entry.size()) as usize);
    entry.by_ref().take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Dimension-sampling input for auto covers. Inspect only this outer ZIP's
/// central directory and read bounded prefixes through the same open handle.
/// Compatibility projection. Saving callers use the typed sampler below.
#[cfg(test)]
pub(crate) fn read_cover_auto_page_prefixes(
    zip_path: &Path,
    leaf_entry: &str,
    prefix: Option<&str>,
) -> std::io::Result<Vec<(String, Option<Vec<u8>>)>> {
    use crate::cover_auto_sample::{SampleAbort, SampleMetrics};
    let mut metrics = SampleMetrics::default();
    let samples = if crate::rar_loader::is_rar_path(zip_path) {
        crate::rar_loader::read_cover_auto_page_samples(
            zip_path,
            leaf_entry,
            prefix,
            None,
            crate::cover_auto_sample::MAX_RAR_SAMPLE_ENTRY_BYTES,
            crate::cover_auto_sample::MAX_RAR_SAMPLE_TOTAL_BYTES,
            &mut metrics,
        )
    } else {
        read_cover_auto_page_samples(zip_path, leaf_entry, prefix, None, &mut metrics)
    };
    let to_io = |error| match error {
        SampleAbort::Cancelled => interrupted_error(),
        SampleAbort::ReadFailed(reason) => std::io::Error::other(reason),
    };
    samples
        .map_err(&to_io)?
        .into_iter()
        .map(|(name, read)| read.into_slot().map(|bytes| (name, bytes)).map_err(&to_io))
        .collect()
}

pub(crate) fn read_cover_auto_page_samples(
    zip_path: &Path,
    leaf_entry: &str,
    prefix: Option<&str>,
    cancel: Option<&AtomicBool>,
    metrics: &mut crate::cover_auto_sample::SampleMetrics,
) -> Result<
    Vec<(String, crate::cover_auto_sample::SampleRead)>,
    crate::cover_auto_sample::SampleAbort,
> {
    use crate::cover_auto_sample::{
        SampleAbort, SampleIoOrigin, SampleRead, check_cancel, select_archive_samples,
    };
    check_cancel(cancel)?;
    if split_nested_zip_path(leaf_entry).len() > 1 {
        return Ok(Vec::new());
    }
    let started = Instant::now();
    // A source/open failure is never a judged missing aspect, including a
    // damaged archive that cannot supply a central directory at all.
    let mut archive = ARCHIVE_DIRECTORY_CACHE
        .open_archive(zip_path, None)
        .map_err(|error| SampleAbort::ReadFailed(error.to_string()))?;
    let mut names = Vec::new();
    for index in 0..archive.len() {
        check_cancel(cancel)?;
        let entry = match archive.by_index_raw(index) {
            Ok(entry) => entry,
            Err(error) => match SampleRead::from_io_at(
                Err(zip_error_to_io(error, cancel)),
                cancel,
                SampleIoOrigin::ZipDecoder,
            ) {
                SampleRead::Unreadable => break,
                SampleRead::Cancelled => return Err(SampleAbort::Cancelled),
                SampleRead::ReadFailed(reason) => return Err(SampleAbort::ReadFailed(reason)),
                SampleRead::Read(_) => unreachable!("an error cannot contain sample bytes"),
            },
        };
        let name = normalized_zip_entry_name(&entry);
        if !zip_name_is_file(&name) {
            continue;
        }
        names.push((name, entry.size()));
    }
    let selected = select_archive_samples(names, leaf_entry, prefix);
    metrics.selected = selected.len();
    metrics.list_ms = started.elapsed().as_secs_f64() * 1000.0;
    let read_started = Instant::now();
    let mut prefixes = Vec::new();
    for (name, _) in selected {
        check_cancel(cancel)?;
        let read = SampleRead::from_io_at(
            read_prefix_by_name(
                &mut archive,
                &name,
                None,
                crate::cover_auto_sample::MAX_SAMPLE_PREFIX_BYTES,
                cancel,
            ),
            cancel,
            SampleIoOrigin::ZipDecoder,
        );
        if let SampleRead::Read(bytes) = &read {
            metrics.read += 1;
            metrics.bytes += bytes.len();
        }
        // Stop immediately on abort; do not turn a failing slot into a skip.
        match &read {
            SampleRead::Cancelled => return Err(SampleAbort::Cancelled),
            SampleRead::ReadFailed(reason) => return Err(SampleAbort::ReadFailed(reason.clone())),
            _ => {}
        }
        prefixes.push((name, read));
    }
    metrics.read_ms = read_started.elapsed().as_secs_f64() * 1000.0;
    Ok(prefixes)
}

/// Only synthetic PNGs; corrupt the Deflate block type, not merely its CRC.
#[cfg(test)]
pub(crate) fn cover_auto_deflate_corruption_fixture_for_test(path: &Path) {
    use std::io::Write;
    let mut cover = Cursor::new(Vec::new());
    crate::cover_auto_sample::rar_tests::fixture_jacket()
        .write_to(&mut cover, image::ImageFormat::Png)
        .unwrap();
    let mut body = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(70, 100)
        .write_to(&mut body, image::ImageFormat::Png)
        .unwrap();
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..9 {
        archive
            .start_file(
                format!("{index:03}.png"),
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        archive
            .write_all(if index == 0 {
                cover.get_ref()
            } else {
                body.get_ref()
            })
            .unwrap();
    }
    let mut bytes = archive.finish().unwrap().into_inner();
    let offset = {
        let mut reader = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let offset = reader.by_index_raw(1).unwrap().data_start() as usize;
        offset
    };
    bytes[offset] |= 0b110; // Reserved BTYPE=3; flate2 reports InvalidInput.
    std::fs::write(path, bytes).unwrap();
}

#[cfg(test)]
mod cover_sample_boundary_tests {
    use super::*;
    use crate::cover_auto_sample::{SampleAbort, SampleIoOrigin, SampleMetrics, SampleRead};
    use std::cell::Cell;
    use std::io::Write;
    use std::rc::Rc;

    fn sample_zip_bytes() -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(
                "001.png",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
        writer
            .write_all(b"synthetic image bytes with a CRC")
            .unwrap();
        writer.finish().unwrap().into_inner()
    }

    struct FailingReader {
        cursor: Cursor<Vec<u8>>,
        fail: Rc<Cell<bool>>,
    }

    impl Read for FailingReader {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            if self.fail.get() {
                Err(crate::cover_auto_sample::source_read_error(
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "injected source read failure",
                    ),
                ))
            } else {
                self.cursor.read(bytes)
            }
        }
    }

    impl Seek for FailingReader {
        fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
            self.cursor.seek(position)
        }
    }

    #[test]
    fn zip_sample_entry_io_retains_os_error_instead_of_unreadable_data() {
        let fail = Rc::new(Cell::new(false));
        let reader = FailingReader {
            cursor: Cursor::new(sample_zip_bytes()),
            fail: Rc::clone(&fail),
        };
        let mut archive = zip::ZipArchive::new(reader).unwrap();
        fail.set(true);
        let result = read_prefix_by_name(&mut archive, "001.png", None, 256 * 1024, None);
        assert_eq!(
            result.as_ref().unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
        assert!(matches!(
            SampleRead::from_io_at(result, None, SampleIoOrigin::ZipDecoder),
            SampleRead::ReadFailed(_)
        ));
    }

    #[test]
    fn zip_sample_crc_is_an_unknown_slot_and_cancel_stays_distinct() {
        let mut bytes = sample_zip_bytes();
        let offset = {
            let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
            let offset = archive.by_index_raw(0).unwrap().data_start() as usize;
            offset
        };
        bytes[offset] ^= 1;
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let result = read_prefix_by_name(&mut archive, "001.png", None, 256 * 1024, None);
        assert_eq!(
            result.as_ref().unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert!(matches!(
            SampleRead::from_io_at(result, None, SampleIoOrigin::ZipDecoder),
            SampleRead::Unreadable
        ));
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            SampleRead::from_io(Ok(vec![1]), Some(&cancel)),
            SampleRead::Cancelled
        ));
        let mut metrics = SampleMetrics::default();
        let result = read_cover_auto_page_samples(
            Path::new("missing.zip"),
            "000.png",
            None,
            Some(&cancel),
            &mut metrics,
        );
        assert!(matches!(result, Err(SampleAbort::Cancelled)));
    }

    #[test]
    fn zip_sample_source_open_failure_aborts_even_without_candidates() {
        let directory = tempfile::tempdir().unwrap();
        let mut metrics = SampleMetrics::default();
        let result = read_cover_auto_page_samples(
            &directory.path().join("missing.zip"),
            "000.png",
            None,
            None,
            &mut metrics,
        );
        assert!(matches!(result, Err(SampleAbort::ReadFailed(_))));
    }

    #[test]
    fn zip_sample_deflate_invalid_input_is_data_and_other_pages_remain_readable() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("broken-deflate.zip");
        cover_auto_deflate_corruption_fixture_for_test(&path);
        let mut archive = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
        let result = read_prefix_by_name(&mut archive, "001.png", None, 256 * 1024, None);
        let error = result.as_ref().unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(error.raw_os_error(), None);
        assert!(matches!(
            SampleRead::from_io_at(result, None, SampleIoOrigin::ZipDecoder),
            SampleRead::Unreadable
        ));
        let mut metrics = SampleMetrics::default();
        let slots =
            read_cover_auto_page_samples(&path, "000.png", None, None, &mut metrics).unwrap();
        assert_eq!((metrics.selected, metrics.read), (8, 7));
        assert!(matches!(slots[0].1, SampleRead::Unreadable));
        assert!(
            slots[1..]
                .iter()
                .all(|(_, read)| matches!(read, SampleRead::Read(_)))
        );
    }

    #[test]
    fn zip_sample_classification_uses_reader_origin_instead_of_error_kind() {
        use crate::cover_auto_sample::{
            SampleFailureKind, classify_io_error_at, source_read_error,
        };
        for kind in [
            std::io::ErrorKind::InvalidInput,
            std::io::ErrorKind::InvalidData,
            std::io::ErrorKind::Other,
        ] {
            let decoder = std::io::Error::new(kind, "decoder");
            assert_eq!(
                classify_io_error_at(&decoder, SampleIoOrigin::ZipDecoder),
                SampleFailureKind::Data
            );
            let source = source_read_error(std::io::Error::new(kind, "source"));
            assert_eq!(
                classify_io_error_at(&source, SampleIoOrigin::ZipDecoder),
                SampleFailureKind::ReadFailed
            );
        }
        assert_eq!(
            classify_io_error_at(
                &std::io::Error::from_raw_os_error(87),
                SampleIoOrigin::ZipDecoder
            ),
            SampleFailureKind::ReadFailed
        );
    }
}

fn decoded_name_index<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    entry_name: &str,
    cache_key: Option<ArchiveCacheKey>,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<usize> {
    let wanted = entry_name.replace('\\', "/");
    if let Some(key) = cache_key {
        let map = match decoded_name_cache_get(&key) {
            Some(map) => map,
            None => {
                let map = Arc::new(build_decoded_name_index_map(archive, cancel)?);
                decoded_name_cache_put(key, Arc::clone(&map));
                map
            }
        };
        return map
            .get(&wanted)
            .copied()
            .ok_or_else(|| entry_not_found(entry_name));
    }
    // キャッシュキーなし (メモリ上の子 ZIP): raw メタの 1 パス走査で index を探す。
    for i in 0..archive.len() {
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err(interrupted_error());
        }
        let entry = archive
            .by_index_raw(i)
            .map_err(|error| zip_error_to_io(error, cancel))?;
        if normalized_zip_entry_name(&entry) == wanted {
            return Ok(i);
        }
    }
    Err(entry_not_found(entry_name))
}

#[cfg(test)]
thread_local! {
    // Thread-local so unrelated tests cannot contribute to a lookup's work count.
    static ZIP_NAME_DECODE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DECODED_NAME_INDEX_BUILD_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn build_decoded_name_index_map<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<std::collections::HashMap<String, usize>> {
    #[cfg(test)]
    DECODED_NAME_INDEX_BUILD_COUNT.with(|count| count.set(count.get() + 1));
    let mut map = std::collections::HashMap::with_capacity(archive.len());
    for i in 0..archive.len() {
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err(interrupted_error());
        }
        // by_index_raw は伸長準備をしない (central directory メタ読みのみで安価)。
        let entry = archive
            .by_index_raw(i)
            .map_err(|error| zip_error_to_io(error, cancel))?;
        map.insert(normalized_zip_entry_name(&entry), i);
    }
    Ok(map)
}

fn read_by_index<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    index: usize,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<Vec<u8>> {
    let mut entry = archive
        .by_index(index)
        .map_err(|error| zip_error_to_io(error, cancel))?;
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn entry_not_found(entry_name: &str) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("ZIP entry not found: {entry_name}"),
    )
}

/// 複数エントリをまとめて読むときのアーカイブハンドル型。
/// `zip` クレートの型を隠蔽するため `zip_loader` 外から名前で参照できるようにする。
///
/// このハンドルは**外側 ZIP のみ**を保持する。ネストパスを読む場合は
/// `read_entry_bytes` を使い、関数側でネスト境界を解釈させること。
pub enum ZipArchiveHandle {
    Zip(OpenedArchive),
    Rar(PathBuf),
}

/// ZIP を開いて `ZipArchiveHandle` を返す。
/// ネットワークドライブなど open が高コストな場合、同じハンドルから複数エントリを
/// 順に読めるようにするためのバッチ処理用入り口。
pub fn open_archive(zip_path: &Path) -> std::io::Result<ZipArchiveHandle> {
    if crate::rar_loader::is_rar_path(zip_path) {
        return Ok(ZipArchiveHandle::Rar(zip_path.to_path_buf()));
    }
    ARCHIVE_DIRECTORY_CACHE
        .open_archive_with_key(zip_path, None)
        .map(ZipArchiveHandle::Zip)
}

/// すでに開いた `ZipArchiveHandle` から 1 エントリの生バイト列を読む。
/// **ネストパスには対応しない** (`.zip/` を含む entry_name は `read_entry_bytes` を使うこと)。
pub fn read_entry_from_archive(
    archive: &mut ZipArchiveHandle,
    entry_name: &str,
) -> std::io::Result<Vec<u8>> {
    match archive {
        ZipArchiveHandle::Zip(opened) => {
            // Keep the directory slot's identity across the entire batch. CP932
            // and trailing-NUL names miss the crate's raw-name fast path.
            read_by_name(
                &mut opened.archive,
                entry_name,
                Some(opened.key.clone()),
                None,
            )
        }
        ZipArchiveHandle::Rar(path) => crate::rar_loader::read_entry_bytes(path, entry_name),
    }
}

/// すでに開いた `ZipArchiveHandle` から 1 エントリの**先頭だけ**を読む。
///
/// 画像ヘッダから寸法を取るための限定 API。全体を展開すると、寸法を知るためだけに
/// 1 冊分の画像を伸長することになる (見開きの単独表示と横長分割は、ページが横長かを
/// 知る必要がある)。
///
/// **ネストパスには対応しない** (`.zip/` を含む entry_name は `read_entry_bytes` を使う)。
/// 解決できなければ `NotFound` を返すので、呼び出し側が従来経路へ落とせる。
pub fn read_entry_prefix_from_archive(
    archive: &mut ZipArchiveHandle,
    entry_name: &str,
    limit: u64,
) -> std::io::Result<Vec<u8>> {
    match archive {
        // 名前解決は `read_entry_from_archive` と同じ段を通す。
        ZipArchiveHandle::Zip(opened) => read_prefix_by_name(
            &mut opened.archive,
            entry_name,
            Some(opened.key.clone()),
            limit,
            None,
        ),
        // RAR は部分読みの経路を持たない。全体を読んで先頭だけ使う。
        ZipArchiveHandle::Rar(path) => crate::rar_loader::read_entry_bytes(path, entry_name),
    }
}

/// ZIP 内エントリ名からサブディレクトリ名 (親ディレクトリ) を取り出す。
/// ルート直下のエントリは空文字列を返す。
pub fn entry_dir(entry_name: &str) -> &str {
    match entry_name.rfind('/') {
        Some(pos) => &entry_name[..pos],
        None => "",
    }
}

/// ZIP 内エントリ名からファイル名だけを取り出す。
pub fn entry_basename(entry_name: &str) -> &str {
    match entry_name.rfind('/') {
        Some(pos) => &entry_name[pos + 1..],
        None => entry_name,
    }
}

#[cfg(test)]
#[path = "zip_loader/test_support.rs"]
pub(crate) mod test_support;

#[cfg(test)]
#[path = "zip_loader/nul_name_tests.rs"]
mod nul_name_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn nested_limits(archive: u64, total: u64) -> Option<NestedZipLimits> {
        Some(NestedZipLimits {
            max_archive_bytes: archive,
            max_total_bytes: total,
        })
    }

    #[test]
    fn agent_nested_zip_limits_reject_before_allocation_and_on_cached_payloads() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let leaf = dir.path().join("inner.zip");
        write_test_zip(&leaf, &[("page.png", b"image")]);
        let nested = std::fs::read(&leaf).unwrap();
        let outer = dir.path().join("outer.zip");
        write_test_zip(&outer, &[("inner.zip", &nested)]);
        let tiny = nested.len() as u64 - 1;
        let error = enumerate_image_entries_detailed_readonly_with_cancel_and_limits(
            &outer,
            None,
            nested_limits(tiny, u64::MAX),
        )
        .unwrap_err();
        assert!(is_nested_zip_limit_error(&error));
        assert!(!nested_cache_contains(&outer, "inner.zip"));

        // The unrestricted grid still enumerates the complete book, populating
        // the shared cache. An agent may not bypass limits through that hit.
        let grid = enumerate_image_entries_detailed(&outer).unwrap();
        assert_eq!(grid.entries[0].entry_name, "inner.zip/page.png");
        assert!(nested_cache_contains(&outer, "inner.zip"));
        let error = enumerate_image_entries_detailed_readonly_with_cancel_and_limits(
            &outer,
            None,
            nested_limits(tiny, u64::MAX),
        )
        .unwrap_err();
        assert!(is_nested_zip_limit_error(&error));

        // Even a cached vector whose capacity exceeds its length is charged
        // for the allocation kept alive by the request, not just visible bytes.
        let key = NestedCacheKey {
            archive: ArchiveCacheKey::from_path(&outer).unwrap(),
            path: NestedCachePath::Named("inner.zip".into()),
        };
        let mut oversized_allocation = Vec::with_capacity(nested.len() + 128);
        oversized_allocation.write_all(&nested).unwrap();
        NESTED_CACHE.insert(key, Arc::new(oversized_allocation));
        let error = enumerate_image_entries_detailed_readonly_with_cancel_and_limits(
            &outer,
            None,
            nested_limits(nested.len() as u64 + 1, u64::MAX),
        )
        .unwrap_err();
        assert!(is_nested_zip_limit_error(&error));
    }

    #[test]
    fn agent_nested_zip_total_limit_counts_live_ancestors_and_releases_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let leaf = dir.path().join("leaf.zip");
        write_test_zip(&leaf, &[("page.png", b"image")]);
        let leaf_bytes = std::fs::read(&leaf).unwrap();
        let parent = dir.path().join("parent.zip");
        write_test_zip(&parent, &[("leaf.zip", &leaf_bytes)]);
        let parent_bytes = std::fs::read(&parent).unwrap();
        let outer = dir.path().join("outer.zip");
        write_test_zip(&outer, &[("parent.zip", &parent_bytes)]);
        let total = (parent_bytes.len() + leaf_bytes.len()) as u64;
        let error = enumerate_image_entries_detailed_readonly_with_cancel_and_limits(
            &outer,
            None,
            nested_limits(u64::MAX, total - 1),
        )
        .unwrap_err();
        assert!(is_nested_zip_limit_error(&error));
        let complete = enumerate_image_entries_detailed_readonly_with_cancel_and_limits(
            &outer,
            None,
            nested_limits(u64::MAX, total),
        )
        .unwrap();
        assert_eq!(
            complete.entries[0].entry_name,
            "parent.zip/leaf.zip/page.png"
        );

        let siblings = dir.path().join("siblings.zip");
        write_test_zip(
            &siblings,
            &[("one.zip", &leaf_bytes), ("two.zip", &leaf_bytes)],
        );
        let complete = enumerate_image_entries_detailed_readonly_with_cancel_and_limits(
            &siblings,
            None,
            nested_limits(u64::MAX, leaf_bytes.len() as u64),
        )
        .unwrap();
        assert_eq!(complete.entries.len(), 2);
    }

    #[test]
    fn agent_nested_zip_read_limit_checks_actual_bytes_and_cancel_before_growth() {
        struct Chunked(Cursor<Vec<u8>>);
        impl Read for Chunked {
            fn read(&mut self, target: &mut [u8]) -> std::io::Result<usize> {
                let limit = target.len().min(7);
                self.0.read(&mut target[..limit])
            }
        }
        let limits = NestedZipLimits {
            max_archive_bytes: 17,
            max_total_bytes: 25,
        };
        let mut reader = Chunked(Cursor::new(vec![0; 18]));
        let mut bytes = Vec::with_capacity(1); // An understated central-directory size.
        let error =
            read_nested_zip_bounded(&mut reader, &mut bytes, None, None, limits, 0).unwrap_err();
        assert!(is_nested_zip_limit_error(&error));
        assert_eq!(bytes.len(), 14);
        assert!(bytes.len() <= 17);
        assert!(bytes.capacity() <= 17);

        let mut reader = Cursor::new(vec![0; 17]);
        let mut bytes = Vec::with_capacity(1);
        read_nested_zip_bounded(&mut reader, &mut bytes, None, None, limits, 0).unwrap();
        assert_eq!(bytes.len(), 17);
        assert!(bytes.capacity() <= 17);

        let mut reader = Cursor::new(vec![0; 17]);
        let mut bytes = Vec::new();
        let error =
            read_nested_zip_bounded(&mut reader, &mut bytes, None, None, limits, 9).unwrap_err();
        assert!(is_nested_zip_limit_error(&error));
        let cancel = AtomicBool::new(true);
        let error =
            read_nested_zip_bounded(&mut reader, &mut bytes, Some(&cancel), None, limits, 0)
                .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
        assert_eq!(reader.position(), 17);
    }

    struct CancelAfterRead<R> {
        inner: R,
        cancel: Arc<AtomicBool>,
        armed: Arc<AtomicBool>,
    }

    impl<R: Read> Read for CancelAfterRead<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let read = self.inner.read(buf)?;
            if read > 0 && self.armed.load(Ordering::Relaxed) {
                self.cancel.store(true, Ordering::Release);
            }
            Ok(read)
        }
    }

    impl<R: Seek> Seek for CancelAfterRead<R> {
        fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(position)
        }
    }

    #[test]
    fn cancelled_nested_selection_and_enumeration_stop_before_cache_publication() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("cancel-nested.zip");
        let inner_bytes = {
            let cursor = Cursor::new(Vec::new());
            let mut writer = zip::ZipWriter::new(cursor);
            writer
                .start_file("leaf.jpg", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&vec![7; 256 * 1024]).unwrap();
            writer.finish().unwrap().into_inner()
        };
        let outer_bytes = {
            let cursor = Cursor::new(Vec::new());
            let mut writer = zip::ZipWriter::new(cursor);
            writer
                .start_file(
                    "inner.zip",
                    zip::write::SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Stored),
                )
                .unwrap();
            writer.write_all(&inner_bytes).unwrap();
            writer.finish().unwrap().into_inner()
        };
        std::fs::write(&path, &outer_bytes).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let armed = Arc::new(AtomicBool::new(false));
        let reader = CancelAfterRead {
            inner: Cursor::new(outer_bytes.clone()),
            cancel: Arc::clone(&cancel),
            armed: Arc::clone(&armed),
        };
        let mut archive = zip::ZipArchive::new(reader).unwrap();
        armed.store(true, Ordering::Release);
        let result = read_first_image_recursive(
            &mut archive,
            &path,
            ArchiveCacheKey::from_path(&path).ok().as_ref(),
            "",
            Some(&cancel),
            None,
        );
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert!(cancel.load(Ordering::Acquire));
        assert!(!nested_cache_contains(&path, "inner.zip"));

        cancel.store(false, Ordering::Release);
        let reader = CancelAfterRead {
            inner: Cursor::new(outer_bytes),
            cancel: Arc::clone(&cancel),
            armed,
        };
        let mut archive = zip::ZipArchive::new(reader).unwrap();
        let mut entries = Vec::new();
        let mut has_foreign = false;
        let mut legacy_renames = Vec::new();
        let result = enumerate_recursive(
            &mut archive,
            ArchiveCacheKey::from_path(&path).ok().as_ref(),
            "",
            "",
            0,
            &mut entries,
            &mut has_foreign,
            &mut legacy_renames,
            Some(&cancel),
            None,
            &[],
        );
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        assert!(cancel.load(Ordering::Acquire));
        assert!(!nested_cache_contains(&path, "inner.zip"));
    }

    /// **先頭だけ読む経路も、全体を読む経路と同じ名前解決を通る。**
    ///
    /// 日本語の書庫は Shift-JIS の生名を持つことがあり、列挙側が返すのは復号後の名前。
    /// 部分読みを別経路で書いて `by_name` だけに頼ったとき、この種の書庫では 1 件も
    /// 解決できず、寸法が全く取れなかった (2026-08-26)。
    #[test]
    fn a_prefix_read_finds_an_entry_whose_stored_name_is_not_utf8() {
        use std::io::Write;

        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("cp932.zip");
        // "あ.txt" を CP932 で格納する。UTF-8 フラグは立てない。
        let raw_name = vec![0x82u8, 0xA0, b'.', b't', b'x', b't'];
        let stored_name = unsafe { String::from_utf8_unchecked(raw_name.clone()) };
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options: zip::write::FileOptions<'_, ()> = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer.start_file(stored_name, options).unwrap();
            writer.write_all(b"0123456789abcdef").unwrap();
            writer.finish().unwrap();
        }

        // 列挙側が返す名前 (= 復号後) で引く。生名とは別物。
        let mut archive = open_archive(&zip_path).unwrap();
        let listed = match &mut archive {
            ZipArchiveHandle::Zip(opened) => {
                normalized_zip_entry_name(&opened.archive.by_index(0).unwrap())
            }
            ZipArchiveHandle::Rar(_) => unreachable!(),
        };

        let whole = read_entry_from_archive(&mut archive, &listed).unwrap();
        assert_eq!(whole, b"0123456789abcdef");

        let head = read_entry_prefix_from_archive(&mut archive, &listed, 4).unwrap();
        assert_eq!(head, b"0123");
    }

    #[test]
    fn entry_dir_root_is_empty() {
        assert_eq!(entry_dir("img.jpg"), "");
        assert_eq!(entry_dir("file.png"), "");
    }

    #[test]
    fn entry_dir_one_level() {
        assert_eq!(entry_dir("work1/img.jpg"), "work1");
        assert_eq!(entry_dir("a/b.png"), "a");
    }

    #[test]
    fn entry_dir_nested() {
        assert_eq!(entry_dir("a/b/c.jpg"), "a/b");
        assert_eq!(entry_dir("dir/sub/img.png"), "dir/sub");
    }

    #[test]
    fn entry_basename_root() {
        assert_eq!(entry_basename("img.jpg"), "img.jpg");
    }

    #[test]
    fn entry_basename_one_level() {
        assert_eq!(entry_basename("work1/img.jpg"), "img.jpg");
    }

    #[test]
    fn entry_basename_nested() {
        assert_eq!(entry_basename("a/b/c.png"), "c.png");
    }

    #[test]
    fn entry_basename_empty_after_slash() {
        // 通常起こらないが防御
        assert_eq!(entry_basename("dir/"), "");
    }

    #[test]
    fn lowercase_ext_simple() {
        assert_eq!(lowercase_ext("img.JPG").as_deref(), Some("jpg"));
        assert_eq!(lowercase_ext("dir/a.PNG").as_deref(), Some("png"));
    }

    /// `is_image_ext` がネイティブ対応拡張子に加え WIC 対応拡張子 (HEIC/AVIF/JXL/
    /// TIFF/RAW) も ZIP 内で認識することを確認する回帰テスト。以前はハードコードの
    /// 6 種 (jpg/jpeg/png/webp/bmp/gif) だけを見ていて、ZIP 内の HEIC などが本体
    /// で開けるのにサムネイル一覧に出てこない不整合があった。
    ///
    /// Susie 対応拡張子 (PI / MAG 等) はテスト環境ではプール未初期化のため
    /// ここでは検証できないが、実行時は同じ `is_recognized_image_ext` を通るので
    /// ZIP でも認識される。
    #[test]
    fn is_image_ext_includes_native_and_wic_formats() {
        // ネイティブ (image クレート)
        assert!(is_image_ext("jpg"));
        assert!(is_image_ext("png"));
        assert!(is_image_ext("webp"));
        assert!(is_image_ext("bmp"));
        assert!(is_image_ext("gif"));
        // WIC
        assert!(is_image_ext("heic"));
        assert!(is_image_ext("avif"));
        assert!(is_image_ext("jxl"));
        assert!(is_image_ext("tiff"));
        assert!(is_image_ext("cr2"));
        assert!(is_image_ext("arw"));
        // 画像でないもの
        assert!(!is_image_ext("mp4"));
        assert!(!is_image_ext("txt"));
        assert!(!is_image_ext("zip"));
    }

    #[test]
    fn lowercase_ext_no_dot() {
        assert_eq!(lowercase_ext("nodotfile"), None);
    }

    #[test]
    fn lowercase_ext_dot_only_in_dir() {
        // "dir.with.dot/file" には拡張子はない
        assert_eq!(lowercase_ext("dir.with.dot/file"), None);
    }

    #[test]
    fn split_nested_flat() {
        let parts = split_nested_zip_path("work/img.jpg");
        assert_eq!(parts, vec!["work/img.jpg"]);
    }

    #[test]
    fn split_nested_one_level() {
        let parts = split_nested_zip_path("chapters/ch01.zip/page01.jpg");
        assert_eq!(parts, vec!["chapters/ch01.zip", "page01.jpg"]);
    }

    #[test]
    fn split_nested_two_levels() {
        let parts = split_nested_zip_path("a.zip/b.zip/img.png");
        assert_eq!(parts, vec!["a.zip", "b.zip", "img.png"]);
    }

    #[test]
    fn split_nested_case_insensitive() {
        let parts = split_nested_zip_path("CH01.ZIP/page.jpg");
        assert_eq!(parts, vec!["CH01.ZIP", "page.jpg"]);
    }

    #[test]
    fn split_nested_with_subdir_between() {
        let parts = split_nested_zip_path("pack.zip/sub/inner.zip/img.png");
        assert_eq!(parts, vec!["pack.zip", "sub/inner.zip", "img.png"]);
    }

    #[test]
    fn split_nested_cbz_boundary() {
        // CBZ は実体が ZIP。列挙側がネスト .cbz を再帰するので、読み戻し側も .cbz/ で
        // 分割できないと「列挙されるが読めない」不整合になる (Codex P1 回帰防止)。
        let parts = split_nested_zip_path("chapters/ch01.cbz/page01.jpg");
        assert_eq!(parts, vec!["chapters/ch01.cbz", "page01.jpg"]);
    }

    #[test]
    fn split_nested_mixed_zip_and_cbz() {
        assert_eq!(
            split_nested_zip_path("a.cbz/b.zip/img.png"),
            vec!["a.cbz", "b.zip", "img.png"]
        );
        assert_eq!(
            split_nested_zip_path("a.zip/b.cbz/img.png"),
            vec!["a.zip", "b.cbz", "img.png"]
        );
    }

    // ── v1.3.0: 変換キャッシュ (入れ子展開) との整合 ─────────────────

    /// テスト用 ZIP をディスクに作る。entries = (エントリ名, 中身)。
    fn write_test_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts: zip::write::FileOptions<'_, ()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            use std::io::Write as _;
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }

    #[test]
    fn visibility_missing_recorded_cache_manifest_fails_and_requests_reconversion() {
        let guard = crate::data_dir::TestDataDirGuard::new();
        let db = crate::archive_cache::ArchiveCacheDb::open().unwrap();
        let source = guard.path().join("book.7z");
        std::fs::write(&source, b"SOURCE").unwrap();
        let cached = db.reserve_cache_zip_path(&source).unwrap();
        write_test_zip(&cached, &[("nested.zip/1.jpg", b"IMAGE")]);
        let metadata = std::fs::metadata(&source).unwrap();
        let mtime = crate::ui_helpers::mtime_secs(&metadata);
        db.record(
            &source,
            mtime,
            metadata.len() as i64,
            crate::archive_converter::ArchiveFormat::SevenZ,
            &cached,
            std::fs::metadata(&cached).unwrap().len() as i64,
            1,
            false,
        )
        .unwrap();
        assert_eq!(
            enumerate_image_entries_detailed(&cached)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidData
        );
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("zip".into());
        assert!(
            db.lookup_with_visibility(&source, mtime, metadata.len() as i64, &policy)
                .is_none()
        );
        assert!(cached.exists());
        assert_eq!(db.list_all().unwrap().len(), 1);
    }

    #[test]
    fn ordinary_zip_auxiliary_manifest_name_does_not_control_provenance() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("ordinary.zip");
        write_test_zip(
            &path,
            &[
                ("1.jpg", b"IMAGE"),
                (crate::archive_origin::MANIFEST_ENTRY, b"not a manifest"),
            ],
        );
        assert_eq!(
            enumerate_image_entries_detailed(&path)
                .unwrap()
                .entries
                .len(),
            1
        );
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        assert_eq!(
            first_visible_image_entry(&path, None, &policy).as_deref(),
            Some("1.jpg")
        );
        policy.excluded_extensions.insert("zip".into());
        let cancel = Arc::new(AtomicBool::new(false));
        assert_eq!(
            next_remote_image_candidate_with_visibility(&path, None, None, &cancel, None, &policy)
                .unwrap()
                .unwrap()
                .entry_name,
            "1.jpg"
        );
    }

    #[test]
    fn visibility_uses_actual_nested_boundaries_and_keeps_suffixed_directories() {
        use crate::file_type_visibility::{FileTypeCategory, FileTypeVisibility};
        let temp = tempfile::tempdir().unwrap();
        let inner = temp.path().join("inner.zip");
        write_test_zip(&inner, &[("p.png", b"INNER")]);
        let inner_bytes = std::fs::read(&inner).unwrap();
        let middle = temp.path().join("middle.zip");
        write_test_zip(&middle, &[("deep.cbz", &inner_bytes)]);
        let middle_bytes = std::fs::read(&middle).unwrap();
        let outer = temp.path().join("outer.zip");
        write_test_zip(
            &outer,
            &[
                ("notes.zip/p.jpg", b"DIR"),
                ("book.zip", &middle_bytes),
                ("last.jpg", b"LAST"),
            ],
        );
        let enumeration = enumerate_image_entries_detailed(&outer).unwrap();
        let nested = enumeration
            .entries
            .iter()
            .find(|e| e.entry_name == "book.zip/deep.cbz/p.png")
            .unwrap();
        assert_eq!(nested.container_ancestry.len(), 2);
        assert_eq!(nested.container_ancestry[1].locators.len(), 2);
        assert!(enumeration.entries[0].container_ancestry.is_empty());
        let tree = crate::zip_tree::ZipTree::build(outer.clone(), enumeration.entries);
        let mut policy = FileTypeVisibility::default();
        policy.excluded_categories.insert(FileTypeCategory::Zip);
        let projected = tree.project(&policy);
        assert!(projected.root.dirs.contains_key("notes.zip"));
        assert!(!projected.root.dirs.contains_key("book.zip"));
        assert_eq!(projected.all_cache_keys(), tree.all_cache_keys());
        assert!(visible_image_entry(&outer, "notes.zip/p.jpg", &policy).unwrap());
        assert!(!visible_image_entry(&outer, "book.zip/deep.cbz/p.png", &policy).unwrap());
        let cancel = Arc::new(AtomicBool::new(false));
        let first =
            next_remote_image_candidate_with_visibility(&outer, None, None, &cancel, None, &policy)
                .unwrap()
                .unwrap();
        assert_eq!(first.entry_name, "notes.zip/p.jpg");
        let second = next_remote_image_candidate_with_visibility(
            &outer,
            None,
            Some(&first.cursor),
            &cancel,
            None,
            &policy,
        )
        .unwrap()
        .unwrap();
        assert_eq!(second.entry_name, "last.jpg");
        assert_eq!(candidate_payload_read_count(&outer, &first.cursor), 0);
        assert_eq!(candidate_payload_read_count(&outer, &second.cursor), 0);
    }

    #[test]
    fn raw_prefetch_identifies_only_direct_entries_without_payload_or_nested_reads() {
        let temp = tempfile::tempdir().unwrap();
        let inner = temp.path().join("inner.zip");
        write_test_zip(&inner, &[("nested.dng", b"RAW")]);
        let outer = temp.path().join("outer.zip");
        write_test_zip(
            &outer,
            &[
                ("direct.dng", b"RAW"),
                ("plain.jpg", b"JPEG"),
                ("inner.zip", &std::fs::read(&inner).unwrap()),
            ],
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let (candidate, size) = resolve_direct_raw_prefetch_candidate(
            &outer,
            "direct.dng",
            &cancel,
            &Default::default(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(candidate.cursor, RemoteArchiveCandidateCursor::Zip(vec![0]));
        assert_eq!(size, 3);
        assert!(
            resolve_direct_raw_prefetch_candidate(
                &outer,
                "plain.jpg",
                &cancel,
                &Default::default()
            )
            .unwrap()
            .is_none()
        );
        assert!(
            resolve_direct_raw_prefetch_candidate(
                &outer,
                "inner.zip/nested.dng",
                &cancel,
                &Default::default()
            )
            .unwrap()
            .is_none()
        );
        assert_eq!(raw_payload_read_count(&outer, "direct.dng"), 0);
        assert!(!nested_cache_contains(&outer, "inner.zip"));
        assert_eq!(
            read_direct_raw_prefetch_candidate(&outer, &candidate, size, &cancel).unwrap(),
            b"RAW"
        );
    }

    #[test]
    fn raw_prefetch_rejects_central_directory_size_above_256_mib() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("oversized.zip");
        write_test_zip(&path, &[("large.dng", b"RAW")]);
        let mut bytes = std::fs::read(&path).unwrap();
        let central = bytes
            .windows(4)
            .position(|bytes| bytes == b"PK\x01\x02")
            .unwrap();
        bytes[central + 24..central + 28]
            .copy_from_slice(&(256_u32 * 1024 * 1024 + 1).to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        assert!(
            resolve_direct_raw_prefetch_candidate(
                &path,
                "large.dng",
                &Arc::new(AtomicBool::new(false)),
                &Default::default()
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn raw_prefetch_actual_read_stops_when_payload_exceeds_declared_size() {
        struct Counting {
            bytes: std::io::Cursor<Vec<u8>>,
            count: usize,
        }
        impl Read for Counting {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let read = self.bytes.read(out)?;
                self.count += read;
                Ok(read)
            }
        }
        let mut reader = Counting {
            bytes: Cursor::new(vec![1; 1024]),
            count: 0,
        };
        let error = read_raw_prefetch_bounded(&mut reader, 4, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Other);
        assert_eq!(reader.count, 5);
        assert!(
            read_raw_prefetch_bounded(&mut Cursor::new(b"RAW"), 3, &AtomicBool::new(false)).is_ok()
        );
        assert_eq!(
            read_raw_prefetch_bounded(&mut Cursor::new(b"RAW"), 3, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::Interrupted
        );
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("understated.zip");
        write_test_zip(&path, &[("page.dng", b"REAL-PAYLOAD")]);
        let mut bytes = std::fs::read(&path).unwrap();
        let central = bytes
            .windows(4)
            .position(|bytes| bytes == b"PK\x01\x02")
            .unwrap();
        bytes[central + 24..central + 28].copy_from_slice(&4_u32.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let (candidate, size) =
            resolve_direct_raw_prefetch_candidate(&path, "page.dng", &cancel, &Default::default())
                .unwrap()
                .unwrap();
        assert_eq!(size, 4);
        let error =
            read_direct_raw_prefetch_candidate(&path, &candidate, size, &cancel).unwrap_err();
        assert!(
            error.to_string().contains("exceeds central-directory size"),
            "{error}"
        );
    }

    fn measure_zip_directory_reads(
        path: &Path,
        window_bytes: usize,
        window_count: usize,
    ) -> (
        Vec<(String, bool, u64)>,
        PositionedIoSnapshot,
        PositionedIoSnapshot,
        Duration,
    ) {
        let probe = Arc::new(PositionedIoProbe::default());
        let (reader, _) = PositionedFileReader::new_with_read_window(
            Arc::new(File::open(path).unwrap()),
            None,
            window_bytes,
            window_count,
            Arc::clone(&probe),
        );
        let started = Instant::now();
        let mut archive = zip::ZipArchive::new(reader).unwrap();
        let after_open = probe.snapshot();
        let entries = (0..archive.len())
            .map(|index| {
                let entry = archive.by_index(index).unwrap();
                (entry.name().to_owned(), entry.is_file(), entry.size())
            })
            .collect();
        (entries, after_open, probe.snapshot(), started.elapsed())
    }

    /// Drive zip 2.4's real central-directory parser against a disposable on-disk archive.
    /// The timing is diagnostic only; deterministic assertions use calls, bytes, and metadata.
    #[test]
    fn positioned_read_windows_reduce_zip_parser_reads_without_changing_entries() {
        const ENTRIES: usize = 2_048;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("directory-read-count.zip");
        let file = File::create(&path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options: zip::write::FileOptions<'_, ()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let payload = vec![0x5a_u8; 4 * 1024];
        for index in 0..ENTRIES {
            use std::io::Write as _;
            writer
                .start_file(format!("chapter/{index:06}.jpg"), options)
                .unwrap();
            writer.write_all(&payload).unwrap();
        }
        writer.finish().unwrap();

        let (baseline_entries, baseline_open, baseline, baseline_elapsed) =
            measure_zip_directory_reads(&path, 0, 0);
        assert_eq!(baseline_entries.len(), ENTRIES);
        let mut selected = None;
        let mut one_window = None;
        for (window_bytes, window_count) in [(256, 1), (256, 2), (512, 2), (1_024, 2), (4_096, 2)] {
            let (entries, after_open, measured, elapsed) =
                measure_zip_directory_reads(&path, window_bytes, window_count);
            assert_eq!(entries, baseline_entries);
            eprintln!(
                "zip_positioned_reader entries={ENTRIES} window_bytes={window_bytes} window_count={window_count} elapsed_ms={:.3} requested_bytes={} open_calls={} open_bytes={} entry_calls={} entry_bytes={} os_read_calls={} os_read_bytes={} cache_hits={} baseline_elapsed_ms={:.3} baseline_open_calls={} baseline_open_bytes={} baseline_calls={} baseline_bytes={}",
                elapsed.as_secs_f64() * 1000.0,
                measured.requested_bytes,
                after_open.os_read_calls,
                after_open.os_read_bytes,
                measured
                    .os_read_calls
                    .saturating_sub(after_open.os_read_calls),
                measured
                    .os_read_bytes
                    .saturating_sub(after_open.os_read_bytes),
                measured.os_read_calls,
                measured.os_read_bytes,
                measured.cache_hits,
                baseline_elapsed.as_secs_f64() * 1000.0,
                baseline_open.os_read_calls,
                baseline_open.os_read_bytes,
                baseline.os_read_calls,
                baseline.os_read_bytes,
            );
            if window_bytes == POSITIONED_READ_WINDOW_BYTES && window_count == 1 {
                one_window = Some(measured);
            }
            if window_bytes == POSITIONED_READ_WINDOW_BYTES
                && window_count == POSITIONED_READ_WINDOW_COUNT
            {
                selected = Some(measured);
            }
        }
        let selected = selected.expect("production read window must be one measured candidate");
        let one_window = one_window.expect("one-window comparison must be measured");
        assert!(
            selected.os_read_calls * 2 < baseline.os_read_calls,
            "the bounded production window must remove most tiny parser reads: baseline={} selected={}",
            baseline.os_read_calls,
            selected.os_read_calls,
        );
        assert!(
            selected.os_read_bytes <= baseline.os_read_bytes.saturating_mul(4),
            "read-ahead must remain bounded on network and rotating media: baseline={} selected={}",
            baseline.os_read_bytes,
            selected.os_read_bytes,
        );
        assert!(
            selected.os_read_calls.saturating_mul(4) <= one_window.os_read_calls.saturating_mul(3),
            "a second window must remove a material share of OS calls: one={} two={}",
            one_window.os_read_calls,
            selected.os_read_calls,
        );
    }

    #[test]
    fn positioned_read_window_keeps_seek_eof_large_read_and_clone_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reader-window.bin");
        let expected = (0..2_500).map(|value| value as u8).collect::<Vec<_>>();
        std::fs::write(&path, &expected).unwrap();
        let probe = Arc::new(PositionedIoProbe::default());
        let (mut reader, _) = PositionedFileReader::new_with_read_window(
            Arc::new(File::open(&path).unwrap()),
            None,
            512,
            2,
            Arc::clone(&probe),
        );

        let mut prefix = [0_u8; 40];
        reader.read_exact(&mut prefix).unwrap();
        assert_eq!(prefix.as_slice(), &expected[..40]);
        let calls_after_fill = probe.snapshot().os_read_calls;
        reader.seek(SeekFrom::Start(16)).unwrap();
        let mut cached = [0_u8; 32];
        reader.read_exact(&mut cached).unwrap();
        assert_eq!(cached.as_slice(), &expected[16..48]);
        assert_eq!(probe.snapshot().os_read_calls, calls_after_fill);

        let mut clone = reader.clone();
        assert!(
            clone
                .read_cache
                .windows
                .iter()
                .all(|window| window.bytes.capacity() == 0),
            "cloning a reader must not allocate or copy window storage"
        );
        clone.seek(SeekFrom::Start(16)).unwrap();
        clone.read_exact(&mut cached).unwrap();
        assert_eq!(cached.as_slice(), &expected[16..48]);
        assert_eq!(
            probe.snapshot().os_read_calls,
            calls_after_fill + 1,
            "a request clone must start with an empty mutable cache"
        );

        reader.seek(SeekFrom::Start(2_400)).unwrap();
        let mut tail = Vec::new();
        reader.read_to_end(&mut tail).unwrap();
        assert_eq!(tail, expected[2_400..]);
        let mut eof = [0_u8; 1];
        assert_eq!(reader.read(&mut eof).unwrap(), 0);

        let direct_probe = Arc::new(PositionedIoProbe::default());
        let (mut direct_reader, _) = PositionedFileReader::new_with_read_window(
            Arc::new(File::open(&path).unwrap()),
            None,
            512,
            2,
            Arc::clone(&direct_probe),
        );
        let mut large = [0_u8; 1_024];
        direct_reader.read_exact(&mut large).unwrap();
        assert_eq!(large.as_slice(), &expected[..1_024]);
        assert_eq!(
            direct_probe.snapshot().os_read_calls,
            1,
            "large reads bypass the read-ahead copy"
        );
        assert_eq!(direct_reader.read_cache.buffer_allocations, 0);
    }

    #[test]
    fn positioned_read_window_handles_partial_hits_and_two_window_eviction() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reader-window-eviction.bin");
        let expected = (0..256).map(|value| value as u8).collect::<Vec<_>>();
        std::fs::write(&path, &expected).unwrap();
        let probe = Arc::new(PositionedIoProbe::default());
        let (mut reader, _) = PositionedFileReader::new_with_read_window(
            Arc::new(File::open(path).unwrap()),
            None,
            16,
            2,
            Arc::clone(&probe),
        );

        let mut first = [0_u8; 4];
        reader.read_exact(&mut first).unwrap();
        reader.seek(SeekFrom::Start(64)).unwrap();
        reader.read_exact(&mut first).unwrap();
        assert_eq!(probe.snapshot().os_read_calls, 2);

        // Refresh the first window, then a third fill must evict the older second window.
        reader.seek(SeekFrom::Start(0)).unwrap();
        reader.read_exact(&mut first).unwrap();
        reader.seek(SeekFrom::Start(128)).unwrap();
        reader.read_exact(&mut first).unwrap();
        assert_eq!(probe.snapshot().os_read_calls, 3);
        reader.seek(SeekFrom::Start(64)).unwrap();
        reader.read_exact(&mut first).unwrap();
        assert_eq!(probe.snapshot().os_read_calls, 4);

        // A read crossing a cached window boundary may return the cached prefix first; ReadExact
        // must then continue at the exact logical position without a duplicate or missing byte.
        reader.seek(SeekFrom::Start(76)).unwrap();
        let mut crossing = [0_u8; 12];
        reader.read_exact(&mut crossing).unwrap();
        assert_eq!(crossing.as_slice(), &expected[76..88]);
        assert_eq!(
            reader.read_cache.buffer_allocations, 2,
            "repeated misses must reuse the two fixed slot buffers"
        );
    }

    #[test]
    fn positioned_read_window_checks_cancel_before_returning_cached_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reader-window-cancel.bin");
        std::fs::write(&path, b"cached bytes must stay behind cancellation").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let probe = Arc::new(PositionedIoProbe::default());
        let (mut reader, _) = PositionedFileReader::new_with_read_window(
            Arc::new(File::open(path).unwrap()),
            Some(Arc::clone(&cancel)),
            512,
            2,
            probe,
        );
        let mut first = [0_u8; 6];
        reader.read_exact(&mut first).unwrap();
        reader.seek(SeekFrom::Start(0)).unwrap();
        cancel.store(true, Ordering::Release);
        let error = reader.read(&mut first).unwrap_err();
        assert_ne!(error.kind(), std::io::ErrorKind::Interrupted);
    }

    fn read_with_directory_cache(
        cache: &ArchiveDirectoryCache,
        path: &Path,
        entry_name: &str,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> std::io::Result<Vec<u8>> {
        let mut archive = cache.open_archive(path, cancel)?;
        read_by_name(&mut archive, entry_name, None, cancel.map(Arc::as_ref))
    }

    /// A cancelled read must not report `Interrupted`.
    ///
    /// `Read::read` defines `Interrupted` as "nothing was read, try again", so returning it
    /// for cancellation tells every std adapter to retry forever. This test used to assert
    /// the opposite and so pinned the defect in place: on 2026-09-04 all six permits ended
    /// up spinning inside `read_to_end`, never returning and never releasing their slot.
    #[test]
    fn cancelled_reader_error_is_not_the_retry_signal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reader.bin");
        std::fs::write(&path, b"abcdef").unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        let (mut reader, _) =
            PositionedFileReader::new(Arc::new(File::open(path).unwrap()), Some(cancel));

        let mut byte = [0_u8; 1];
        let read_error = reader.read(&mut byte).unwrap_err();
        assert_ne!(read_error.kind(), std::io::ErrorKind::Interrupted);
        let seek_error = reader.seek(SeekFrom::Start(0)).unwrap_err();
        assert_ne!(seek_error.kind(), std::io::ErrorKind::Interrupted);
    }

    /// Drive the real consumer, not just `read` on its own.
    ///
    /// The reader is only ever used through the zip crate, which reads entries with
    /// `read_to_end`. Testing `read` directly cannot see a retry loop, which is why the
    /// hang reached a real machine. A regression fails this by timing out rather than
    /// hanging the suite.
    #[test]
    fn a_cancelled_read_to_end_returns_instead_of_retrying() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reader.bin");
        std::fs::write(&path, vec![7_u8; 64 * 1024]).unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        let (mut reader, _) =
            PositionedFileReader::new(Arc::new(File::open(path).unwrap()), Some(cancel));

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = tx.send(reader.read_to_end(&mut sink).is_err());
        });
        let errored = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("a cancelled read_to_end must return rather than retry forever");
        assert!(errored, "the cancelled read must surface as an error");
    }

    /// Cancelling after the archive is open stops the read and leaves the archive intact.
    ///
    /// This covers the classification, not the retry loop: the cancelled seek inside
    /// `by_index` fails before `read_to_end` is reached, so this test passes either way.
    /// The retry loop is covered by `a_cancelled_read_to_end_returns_instead_of_retrying`
    /// and `cancelled_reader_error_is_not_the_retry_signal`, both of which fail if the
    /// cancellation error goes back to `Interrupted`.
    #[test]
    fn cancelling_during_an_entry_read_stops_and_is_not_reported_as_damage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("midread.zip");
        write_test_zip(&path, &[("page.jpg", &vec![9_u8; 4 * 1024 * 1024])]);
        let cache = ArchiveDirectoryCache::new(2);
        // Warm the directory so the cancellation lands in the entry read, not the parse.
        read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let mut archive = cache.open_archive(&path, Some(&cancel)).unwrap();
        cancel.store(true, Ordering::Relaxed);

        let (tx, rx) = std::sync::mpsc::channel();
        let flag = Arc::clone(&cancel);
        std::thread::spawn(move || {
            let result = read_by_name(&mut archive, "page.jpg", None, Some(flag.as_ref()));
            let _ = tx.send(result.is_err());
        });
        let errored = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("a mid-read cancellation must return rather than retry forever");
        assert!(errored);

        // The archive is intact: with no cancellation the same entry still reads.
        assert_eq!(
            read_with_directory_cache(&cache, &path, "page.jpg", None)
                .unwrap()
                .len(),
            4 * 1024 * 1024
        );
    }

    #[test]
    fn nested_bytes_keep_the_selected_template_key_when_path_metadata_changes() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner.zip");
        let outer = dir.path().join("outer.zip");
        write_test_zip(&inner, &[("p.jpg", b"PAGE")]);
        write_test_zip(&outer, &[("b.zip", &std::fs::read(&inner).unwrap())]);
        write_test_zip(&inner, &[("a.zip", &std::fs::read(&outer).unwrap())]);
        let cache = ArchiveDirectoryCache::new(2);
        let cold = cache.open_archive_with_key(&inner, None).unwrap();
        let warm = cache.open_archive_with_key(&inner, None).unwrap();
        let mut remote = cache.open_archive_with_key(&inner, None).unwrap();
        let selected_key = lock_unpoisoned(&cache.inner).entries[0].key.clone();
        assert_eq!(cold.key, selected_key);
        assert_eq!(warm.key, selected_key);
        assert_eq!(remote.key, selected_key);
        assert_eq!(cache.parse_count(), 1);

        // No race hook: hold real request readers, then change only the path's metadata.
        // Consumers must keep the acquired slot key rather than stat the path again.
        File::options()
            .write(true)
            .open(&inner)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(selected_key.mtime.unwrap() + Duration::from_secs(1)),
            )
            .unwrap();
        let current_key = ArchiveCacheKey::from_path(&inner).unwrap();
        assert_ne!(selected_key, current_key);
        let page = "a.zip/b.zip/p.jpg";
        assert_eq!(
            read_entry_bytes_from_opened_archive(cold, page, None).unwrap(),
            b"PAGE"
        );
        let named_key = NestedCacheKey {
            archive: selected_key.clone(),
            path: NestedCachePath::Named("a.zip/b.zip".to_owned()),
        };
        let named_bytes = NESTED_CACHE.get(&named_key).unwrap();
        assert_eq!(
            read_entry_bytes_from_opened_archive(warm, page, None).unwrap(),
            b"PAGE"
        );
        assert!(Arc::ptr_eq(
            &named_bytes,
            &NESTED_CACHE.get(&named_key).unwrap()
        ));

        let cancel = Arc::new(AtomicBool::new(false));
        let read_remote = |opened: &mut OpenedArchive| {
            read_remote_zip_candidate_recursive(
                &mut opened.archive,
                &inner,
                Some(&opened.key),
                page,
                &[0, 0, 0],
                &[],
                "",
                &cancel,
            )
            .unwrap()
        };
        assert_eq!(read_remote(&mut remote), b"PAGE");
        let remote_key = NestedCacheKey {
            archive: selected_key.clone(),
            path: NestedCachePath::RemoteIndices {
                indices: vec![0, 0],
                display_name: "a.zip/b.zip".to_owned(),
            },
        };
        let remote_bytes = NESTED_CACHE.get(&remote_key).unwrap();
        assert_eq!(read_remote(&mut remote), b"PAGE");
        assert!(Arc::ptr_eq(
            &remote_bytes,
            &NESTED_CACHE.get(&remote_key).unwrap()
        ));
        let nested = lock_unpoisoned(&NESTED_CACHE.inner);
        let entries: Vec<_> = nested
            .entries
            .iter()
            .filter(|entry| entry.key.archive.path == inner)
            .collect();
        assert_eq!(
            entries.len(),
            4,
            "Named and Remote each cache both nested levels"
        );
        assert!(
            entries
                .iter()
                .all(|entry| entry.key.archive == selected_key)
        );
    }

    #[test]
    fn nested_byte_hit_reparses_only_an_evicted_outer_directory() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner.zip");
        let outer = dir.path().join("outer.zip");
        write_test_zip(&inner, &[("p.jpg", b"PAGE")]);
        write_test_zip(&outer, &[("a.zip", &std::fs::read(&inner).unwrap())]);
        let before = archive_directory_parse_count();
        assert_eq!(first_image_entry(&outer, None).unwrap(), "a.zip/p.jpg");
        assert_eq!(archive_directory_parse_count(), before + 1);
        let key = NestedCacheKey {
            archive: ArchiveCacheKey::from_path(&outer).unwrap(),
            path: NestedCachePath::Named("a.zip".to_owned()),
        };
        let bytes = NESTED_CACHE.get(&key).unwrap();
        assert_eq!(read_entry_bytes(&outer, "a.zip/p.jpg").unwrap(), b"PAGE");
        assert_eq!(archive_directory_parse_count(), before + 1);
        assert!(Arc::ptr_eq(&bytes, &NESTED_CACHE.get(&key).unwrap()));

        for index in 0..ARCHIVE_DIRECTORY_CACHE_MAX_ARCHIVES {
            let sibling = dir.path().join(format!("sibling{index}.zip"));
            write_test_zip(&sibling, &[("p.jpg", b"SIBLING")]);
            read_entry_bytes(&sibling, "p.jpg").unwrap();
        }
        assert!(
            ARCHIVE_DIRECTORY_CACHE
                .slot_for_path_for_test(&outer)
                .is_none()
        );
        let before_cold = archive_directory_parse_count();
        assert_eq!(read_entry_bytes(&outer, "a.zip/p.jpg").unwrap(), b"PAGE");
        assert_eq!(archive_directory_parse_count(), before_cold + 1);
        assert!(Arc::ptr_eq(&bytes, &NESTED_CACHE.get(&key).unwrap()));
    }

    #[test]
    fn directory_cache_reuses_one_central_directory_parse() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reuse.zip");
        write_test_zip(&path, &[("page.jpg", b"PAGE")]);
        let cache = ArchiveDirectoryCache::new(2);

        assert_eq!(
            read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap(),
            b"PAGE"
        );
        assert_eq!(
            read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap(),
            b"PAGE"
        );
        assert_eq!(cache.parse_count(), 1);
    }

    #[test]
    fn clearing_nested_bytes_keeps_the_shared_archive_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unrelated-folder-move.zip");
        let nested_name = "chapter.zip";
        write_test_zip(&path, &[("page.jpg", b"PAGE")]);

        assert_eq!(
            read_with_directory_cache(&ARCHIVE_DIRECTORY_CACHE, &path, "page.jpg", None,).unwrap(),
            b"PAGE"
        );
        let warmed_slot = ARCHIVE_DIRECTORY_CACHE
            .slot_for_path_for_test(&path)
            .expect("the parsed directory must be cached");
        let key = NestedCacheKey {
            archive: ArchiveCacheKey::from_path(&path).unwrap(),
            path: NestedCachePath::Named(nested_name.to_owned()),
        };
        NESTED_CACHE.insert(key.clone(), Arc::new(vec![1, 2, 3]));

        clear_nested_cache();

        assert!(NESTED_CACHE.get(&key).is_none());
        let retained_slot = ARCHIVE_DIRECTORY_CACHE
            .slot_for_path_for_test(&path)
            .expect("an unrelated context move must retain the ready directory template");
        assert!(Arc::ptr_eq(&retained_slot, &warmed_slot));
        assert_eq!(
            read_with_directory_cache(&ARCHIVE_DIRECTORY_CACHE, &path, "page.jpg", None,).unwrap(),
            b"PAGE"
        );
        let reused_slot = ARCHIVE_DIRECTORY_CACHE
            .slot_for_path_for_test(&path)
            .expect("the next read must retain the ready directory template");
        assert!(
            Arc::ptr_eq(&reused_slot, &warmed_slot),
            "the next read must reuse the same parsed directory"
        );
    }

    #[test]
    fn shared_directory_cache_reparses_when_the_archive_identity_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("changed-shared.zip");
        write_test_zip(&path, &[("page.jpg", b"OLD")]);
        assert_eq!(
            read_with_directory_cache(&ARCHIVE_DIRECTORY_CACHE, &path, "page.jpg", None,).unwrap(),
            b"OLD"
        );
        let old_slot = ARCHIVE_DIRECTORY_CACHE
            .slot_for_path_for_test(&path)
            .expect("the first archive identity must be cached");

        write_test_zip(&path, &[("page.jpg", b"NEW-LONGER")]);

        assert_eq!(
            read_with_directory_cache(&ARCHIVE_DIRECTORY_CACHE, &path, "page.jpg", None,).unwrap(),
            b"NEW-LONGER"
        );
        let new_slot = ARCHIVE_DIRECTORY_CACHE
            .slot_for_path_for_test(&path)
            .expect("the changed archive identity must be cached");
        assert!(
            !Arc::ptr_eq(&new_slot, &old_slot),
            "a size or mtime change must create and parse a new directory template"
        );
    }

    #[test]
    fn directory_cache_is_bounded_by_archive_count() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ArchiveDirectoryCache::new(2);
        for index in 0..3 {
            let path = dir.path().join(format!("book-{index}.zip"));
            write_test_zip(&path, &[("page.jpg", b"PAGE")]);
            assert_eq!(
                read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap(),
                b"PAGE"
            );
        }
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.parse_count(), 3);
    }

    #[test]
    fn visibility_directory_mutation_retirement_preserves_unrelated_parse_and_identity() {
        let dir = tempfile::tempdir().unwrap();
        let changed = dir.path().join("Changed.zip");
        let sibling = dir.path().join("Sibling.zip");
        write_test_zip(&changed, &[("page.jpg", b"CHANGED")]);
        write_test_zip(&sibling, &[("page.jpg", b"SIBLING")]);
        let cache = ArchiveDirectoryCache::new(2);
        read_with_directory_cache(&cache, &changed, "page.jpg", None).unwrap();
        read_with_directory_cache(&cache, &sibling, "page.jpg", None).unwrap();
        let sibling_slot = cache.slot_for_path_for_test(&sibling).unwrap();
        let sibling_parse_count = cache.parse_count();
        cache.retire_mutated_path(Path::new(&crate::path_key::normalize_keep_drive(&changed)));
        assert!(cache.slot_for_path_for_test(&changed).is_none());
        assert!(Arc::ptr_eq(
            &sibling_slot,
            &cache.slot_for_path_for_test(&sibling).unwrap()
        ));
        assert_eq!(
            read_with_directory_cache(&cache, &sibling, "page.jpg", None).unwrap(),
            b"SIBLING"
        );
        assert_eq!(cache.parse_count(), sibling_parse_count);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn mutation_retirement_discards_only_the_matching_decoded_name_index() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let changed = data.path().join("Changed.zip");
        let sibling = data.path().join("Sibling.zip");
        for path in [&changed, &sibling] {
            write_test_zip(path, &[("page.jpg", b"PAGE")]);
            let mut archive = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
            let key = ArchiveCacheKey::from_path(path).unwrap();
            assert_eq!(
                decoded_name_index(&mut archive, "page.jpg", Some(key), None).unwrap(),
                0
            );
        }
        let changed_key = ArchiveCacheKey::from_path(&changed).unwrap();
        let sibling_key = ArchiveCacheKey::from_path(&sibling).unwrap();
        assert!(decoded_name_cache_get(&changed_key).is_some());
        let sibling_index = decoded_name_cache_get(&sibling_key).unwrap();

        retire_archive_directory_for_mutation(Path::new(&crate::path_key::normalize_keep_drive(
            &changed,
        )));

        assert!(decoded_name_cache_get(&changed_key).is_none());
        assert!(Arc::ptr_eq(
            &sibling_index,
            &decoded_name_cache_get(&sibling_key).unwrap()
        ));
        retire_archive_directory_for_mutation(&sibling);
    }

    #[test]
    fn fence_858b_directory_retirement_preserves_uncovered_slots() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("covered");
        let sibling_folder = dir.path().join("covered-sibling");
        std::fs::create_dir_all(folder.join("nested")).unwrap();
        std::fs::create_dir(&sibling_folder).unwrap();
        let covered = folder.join("nested/book.zip");
        let sibling = sibling_folder.join("book.zip");
        let unrelated = dir.path().join("other.zip");
        let cache = ArchiveDirectoryCache::new(4);
        for path in [&covered, &sibling, &unrelated] {
            write_test_zip(path, &[("page.jpg", b"PAGE")]);
            read_with_directory_cache(&cache, path, "page.jpg", None).unwrap();
        }
        let request = cache.open_archive(&covered, None).unwrap();
        let covered_file = Arc::downgrade(&request.into_inner().file);
        assert!(covered_file.upgrade().is_some());
        let sibling_slot = cache.slot_for_path_for_test(&sibling).unwrap();
        let unrelated_slot = cache.slot_for_path_for_test(&unrelated).unwrap();

        let guard = crate::mutation_fence::begin_with_releases(&[folder], || {
            cache.retire_subtree();
        });

        assert!(cache.slot_for_path_for_test(&covered).is_none());
        assert!(covered_file.upgrade().is_none());
        assert!(Arc::ptr_eq(
            &sibling_slot,
            &cache.slot_for_path_for_test(&sibling).unwrap()
        ));
        assert!(Arc::ptr_eq(
            &unrelated_slot,
            &cache.slot_for_path_for_test(&unrelated).unwrap()
        ));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.parse_count(), 3);
        drop(guard);
    }

    #[test]
    fn fence_858b_directory_reads_skip_retention_until_guard_drop() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("covered");
        std::fs::create_dir(&folder).unwrap();
        let covered = folder.join("book.zip");
        let unrelated = dir.path().join("other.zip");
        write_test_zip(&covered, &[("page.jpg", b"COVERED")]);
        write_test_zip(&unrelated, &[("page.jpg", b"OTHER")]);
        let cache = ArchiveDirectoryCache::new(1);
        let guard = crate::mutation_fence::begin_with_releases(&[folder], || {
            cache.retire_subtree();
        });
        read_with_directory_cache(&cache, &unrelated, "page.jpg", None).unwrap();
        let unrelated_slot = cache.slot_for_path_for_test(&unrelated).unwrap();

        for _ in 0..2 {
            assert_eq!(
                read_with_directory_cache(&cache, &covered, "page.jpg", None).unwrap(),
                b"COVERED"
            );
            assert!(cache.slot_for_path_for_test(&covered).is_none());
            assert!(Arc::ptr_eq(
                &unrelated_slot,
                &cache.slot_for_path_for_test(&unrelated).unwrap()
            ));
        }
        assert_eq!(cache.parse_count(), 3);
        drop(guard);

        for _ in 0..2 {
            assert_eq!(
                read_with_directory_cache(&cache, &covered, "page.jpg", None).unwrap(),
                b"COVERED"
            );
        }
        assert!(cache.slot_for_path_for_test(&covered).is_some());
        assert_eq!(cache.parse_count(), 4);
    }

    #[test]
    fn fence_858b_directory_registration_between_check_and_insert_is_retired() {
        let dir = tempfile::tempdir().unwrap();
        let covered = dir.path().join("book.zip");
        write_test_zip(&covered, &[("page.jpg", b"PAGE")]);
        let cache = ArchiveDirectoryCache::new(1);
        let key = ArchiveCacheKey::from_path(&covered).unwrap();
        let mut guard = None;

        let (slot, is_builder) = cache.slot_for_key_with(key, || {
            guard = Some(crate::mutation_fence::begin_with_releases(
                &[dir.path().to_path_buf()],
                || {},
            ));
        });
        assert!(is_builder);
        assert!(crate::mutation_fence::covers(&covered));
        assert!(Arc::ptr_eq(
            &slot,
            &cache.slot_for_path_for_test(&covered).unwrap()
        ));

        cache.retire_subtree();
        assert_eq!(cache.len(), 0);
        let (request, template) = cache.build_archive(&covered, None).unwrap();
        *lock_unpoisoned(&slot.state) = ArchiveTemplateState::Ready(template);
        slot.ready.notify_all();
        assert_eq!(cache.len(), 0);
        drop(request);
        drop(slot);
        drop(guard);
    }

    #[cfg(windows)]
    #[test]
    fn fence_858b_directory_retirement_matches_verbatim_cache_path() {
        let dir = tempfile::tempdir().unwrap();
        let covered = dir.path().join("book.zip");
        write_test_zip(&covered, &[("page.jpg", b"PAGE")]);
        let verbatim = std::fs::canonicalize(&covered).unwrap();
        let cache = ArchiveDirectoryCache::new(1);
        read_with_directory_cache(&cache, &verbatim, "page.jpg", None).unwrap();

        let guard = crate::mutation_fence::begin_with_releases(&[dir.path().to_path_buf()], || {
            cache.retire_subtree()
        });

        assert!(cache.slot_for_path_for_test(&verbatim).is_none());
        assert_eq!(cache.len(), 0);
        drop(guard);
    }

    #[test]
    fn directory_cache_invalidates_when_size_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("size.zip");
        let cache = ArchiveDirectoryCache::new(2);
        write_test_zip(&path, &[("page.jpg", b"OLD")]);
        assert_eq!(
            read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap(),
            b"OLD"
        );

        write_test_zip(&path, &[("page.jpg", b"NEW-LONGER")]);
        assert_eq!(
            read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap(),
            b"NEW-LONGER"
        );
        assert_eq!(cache.parse_count(), 2);
    }

    #[test]
    fn directory_cache_invalidates_when_mtime_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mtime.zip");
        let cache = ArchiveDirectoryCache::new(2);
        write_test_zip(&path, &[("page.jpg", b"OLD")]);
        assert_eq!(
            read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap(),
            b"OLD"
        );
        let original_mtime = std::fs::metadata(&path).unwrap().modified().unwrap();

        let mut changed = false;
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(20));
            write_test_zip(&path, &[("page.jpg", b"NEW")]);
            if std::fs::metadata(&path).unwrap().modified().unwrap() != original_mtime {
                changed = true;
                break;
            }
        }
        assert!(changed, "test filesystem did not advance mtime");
        assert_eq!(
            read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap(),
            b"NEW"
        );
        assert_eq!(cache.parse_count(), 2);
    }

    #[test]
    fn request_cancel_does_not_poison_the_cached_template() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cancel.zip");
        write_test_zip(&path, &[("page.jpg", b"PAGE")]);
        let cache = ArchiveDirectoryCache::new(2);
        assert_eq!(
            read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap(),
            b"PAGE"
        );

        let cancel = Arc::new(AtomicBool::new(false));
        let mut cancelled_archive = cache.open_archive(&path, Some(&cancel)).unwrap();
        cancel.store(true, Ordering::Relaxed);
        let error = read_by_name(
            &mut cancelled_archive,
            "page.jpg",
            None,
            Some(cancel.as_ref()),
        )
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);

        assert_eq!(
            read_with_directory_cache(&cache, &path, "page.jpg", None).unwrap(),
            b"PAGE"
        );
        assert_eq!(cache.parse_count(), 1);
    }

    #[test]
    fn parallel_reads_share_the_directory_and_keep_positions_independent() {
        const WORKERS: usize = 8;
        const ENTRIES: [(&str, &[u8]); WORKERS] = [
            ("p0.bin", b"zero"),
            ("p1.bin", b"one-one"),
            ("p2.bin", b"two-two-two"),
            ("p3.bin", b"three"),
            ("p4.bin", b"four-four"),
            ("p5.bin", b"five-five-five"),
            ("p6.bin", b"six"),
            ("p7.bin", b"seven-seven"),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("parallel.zip");
        write_test_zip(&path, &ENTRIES);
        let cache = Arc::new(ArchiveDirectoryCache::new(2));
        let barrier = Arc::new(std::sync::Barrier::new(WORKERS));

        let workers: Vec<_> = ENTRIES
            .iter()
            .map(|(name, expected)| {
                let cache = Arc::clone(&cache);
                let barrier = Arc::clone(&barrier);
                let path = path.clone();
                let name = (*name).to_owned();
                let expected = expected.to_vec();
                std::thread::spawn(move || {
                    barrier.wait();
                    let actual = read_with_directory_cache(&cache, &path, &name, None).unwrap();
                    assert_eq!(actual, expected);
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(cache.parse_count(), 1);
    }

    fn write_raw_name_store_zip(path: &Path, raw_name: &[u8], data: &[u8]) {
        std::fs::write(
            path,
            test_support::raw_store_zip(&[(raw_name, data)], false),
        )
        .unwrap();
    }

    #[test]
    fn cp932_zip_entry_names_are_decoded_and_readable() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("cp932.zip");
        let display_name = "小さな天使のおしごとは_特典用/小さな天使のおしごとは_特典用_001.jpg";
        let (raw_name, _, had_errors) = encoding_rs::SHIFT_JIS.encode(display_name);
        assert!(!had_errors);
        write_raw_name_store_zip(&zip_path, raw_name.as_ref(), b"IMAGE");

        let entries = enumerate_image_entries(&zip_path).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry_name, display_name);
        assert_eq!(
            first_image_entry(&zip_path, None).as_deref(),
            Some(display_name)
        );
        let (first_name, first_bytes) = read_first_image_bytes(&zip_path).unwrap();
        assert_eq!(first_name, display_name);
        assert_eq!(first_bytes, b"IMAGE");
        assert_eq!(read_entry_bytes(&zip_path, display_name).unwrap(), b"IMAGE");
        // 2 回目は decoded-name → index キャッシュ経由 (O(1)) でも同じ結果になること。
        assert_eq!(read_entry_bytes(&zip_path, display_name).unwrap(), b"IMAGE");
        // キャッシュ構築後の不在名は NotFound (誤 index を引かない)。
        assert!(read_entry_bytes(&zip_path, "不在/missing.jpg").is_err());

        let mut archive = open_archive(&zip_path).unwrap();
        assert_eq!(
            read_entry_from_archive(&mut archive, display_name).unwrap(),
            b"IMAGE"
        );
    }

    #[test]
    fn read_entry_bytes_keeps_the_direct_rar_dispatch() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/rar-multipart-filename-regression/○×△□ Vol.2.rar");
        let entries = crate::rar_loader::enumerate_image_entries_detailed(&path).unwrap();
        let entry_name = &entries.entries[0].entry_name;
        let expected = crate::rar_loader::read_entry_bytes(&path, entry_name).unwrap();
        let actual = read_entry_bytes(&path, entry_name).unwrap();
        assert_eq!(actual, expected);
    }

    /// 変換キャッシュ ZIP は "inner.zip/p.jpg" のような literal なフラットエントリを
    /// 持つ (入れ子アーカイブ展開の出力)。".zip/" 境界の分割解決より先にフルネーム
    /// 一致で読めること (exact-name fallback)。
    #[test]
    fn read_entry_bytes_resolves_literal_flat_cache_entries() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("cache_like.zip");
        write_test_zip(
            &zip_path,
            &[
                ("inner.zip/p1.jpg", b"ZIPSEG"),
                ("books/inner.rar/p2.jpg", b"RARSEG"),
                ("plain.jpg", b"PLAIN"),
            ],
        );
        // ".zip/" を含む literal エントリ (旧実装ではネスト解決を試みて NotFound だった)。
        assert_eq!(
            read_entry_bytes(&zip_path, "inner.zip/p1.jpg").unwrap(),
            b"ZIPSEG"
        );
        // ".rar/" セグメントは元々分割対象外 → 直接読み (回帰確認)。
        assert_eq!(
            read_entry_bytes(&zip_path, "books/inner.rar/p2.jpg").unwrap(),
            b"RARSEG"
        );
        assert_eq!(read_entry_bytes(&zip_path, "plain.jpg").unwrap(), b"PLAIN");
    }

    /// 実ネスト ZIP (本物の .zip エントリ) は従来どおり境界分割で読める
    /// (exact-name fallback が先に走っても、フルネームのエントリは存在しないので
    /// miss して従来経路に落ちる)。
    #[test]
    fn read_entry_bytes_still_resolves_real_nested_zip() {
        let dir = tempfile::tempdir().unwrap();
        // 内側 ZIP バイト列を作る
        let inner_path = dir.path().join("inner_src.zip");
        write_test_zip(&inner_path, &[("page01.jpg", b"NESTED")]);
        let inner_bytes = std::fs::read(&inner_path).unwrap();
        let zip_path = dir.path().join("outer.zip");
        write_test_zip(&zip_path, &[("ch01.zip", &inner_bytes)]);
        assert_eq!(
            read_entry_bytes(&zip_path, "ch01.zip/page01.jpg").unwrap(),
            b"NESTED"
        );
    }

    #[test]
    fn remote_file_candidates_follow_central_index_order_without_reading_raw_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner-source.zip");
        write_test_zip(&inner, &[("page.jpg", b"INNER")]);
        let inner_bytes = std::fs::read(&inner).unwrap();
        let outer = dir.path().join("outer.zip");
        // The root File loader uses central-directory index order. A later
        // nested ZIP is not expanded while the first outer image is selected.
        write_test_zip(
            &outer,
            &[
                ("z.jpg", b"LAST"),
                ("later.zip", &inner_bytes),
                ("a.dng", b"RAW"),
                ("b.jpg", b"SECOND"),
            ],
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let first = next_remote_image_candidate(&outer, None, None, &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(first.entry_name, "z.jpg");
        assert_eq!(first.cursor, RemoteArchiveCandidateCursor::Zip(vec![0]));
        assert_eq!(
            read_remote_image_candidate_bytes_cancellable(&outer, &first, &cancel).unwrap(),
            b"LAST"
        );
        assert_eq!(raw_payload_read_count(&outer, "a.dng"), 0);
        assert!(!nested_cache_contains(&outer, "later.zip"));
        let nested = next_remote_image_candidate(&outer, None, Some(&first.cursor), &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(nested.entry_name, "later.zip/page.jpg");
        assert_eq!(nested.cursor, RemoteArchiveCandidateCursor::Zip(vec![1, 0]));
        assert!(nested_cache_contains(&outer, "later.zip"));
        let raw = next_remote_image_candidate(&outer, None, Some(&nested.cursor), &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(raw.entry_name, "a.dng");
        assert_eq!(raw.cursor, RemoteArchiveCandidateCursor::Zip(vec![2]));
        assert_eq!(raw_payload_read_count(&outer, "a.dng"), 0);
        let last = next_remote_image_candidate(&outer, None, Some(&raw.cursor), &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(last.entry_name, "b.jpg");
        assert_eq!(
            next_remote_image_candidate(&outer, None, Some(&last.cursor), &cancel, None).unwrap(),
            None
        );
    }

    #[test]
    fn remote_directory_candidates_defer_nested_expansion_until_direct_images_fail() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner-source.zip");
        write_test_zip(&inner, &[("page.cr2", b"RAW")]);
        let inner_bytes = std::fs::read(&inner).unwrap();
        let outer = dir.path().join("outer.zip");
        write_test_zip(
            &outer,
            &[
                ("book/inner.zip", &inner_bytes),
                ("book/b.jpg", b"SECOND"),
                ("book/a.jpg", b"FIRST"),
            ],
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let first = next_remote_image_candidate(&outer, Some("book/"), None, &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(first.entry_name, "book/a.jpg");
        assert!(!nested_cache_contains(&outer, "book/inner.zip"));
        let second =
            next_remote_image_candidate(&outer, Some("book/"), Some(&first.cursor), &cancel, None)
                .unwrap()
                .unwrap();
        assert_eq!(second.entry_name, "book/b.jpg");
        assert!(!nested_cache_contains(&outer, "book/inner.zip"));
        let nested =
            next_remote_image_candidate(&outer, Some("book/"), Some(&second.cursor), &cancel, None)
                .unwrap()
                .unwrap();
        assert_eq!(nested.entry_name, "book/inner.zip/page.cr2");
        assert_eq!(raw_payload_read_count(&outer, "book/inner.zip/page.cr2"), 0);
    }

    #[test]
    fn remote_candidate_cursor_advances_across_duplicate_normalized_names() {
        let dir = tempfile::tempdir().unwrap();
        let outer = dir.path().join("duplicate-names.zip");
        write_test_zip(
            &outer,
            &[
                ("a\\p.jpg", b"BADPAYLOAD"),
                ("a/p.jpg", b"GOODPAYLOAD"),
                ("z.jpg", b"LASTPAYLOAD"),
            ],
        );
        let mut bytes = std::fs::read(&outer).unwrap();
        let offset = bytes
            .windows(b"BADPAYLOAD".len())
            .position(|window| window == b"BADPAYLOAD")
            .unwrap();
        bytes[offset] ^= 1; // keep the central CRC, so only the payload read fails
        std::fs::write(&outer, bytes).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let first = next_remote_image_candidate(&outer, None, None, &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(first.entry_name, "a/p.jpg");
        assert_eq!(first.cursor, RemoteArchiveCandidateCursor::Zip(vec![0]));
        assert!(read_remote_image_candidate_bytes_cancellable(&outer, &first, &cancel).is_err());
        let second = next_remote_image_candidate(&outer, None, Some(&first.cursor), &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(second.entry_name, "a/p.jpg");
        assert_eq!(second.cursor, RemoteArchiveCandidateCursor::Zip(vec![1]));
        assert_eq!(
            read_remote_image_candidate_bytes_cancellable(&outer, &second, &cancel).unwrap(),
            b"GOODPAYLOAD"
        );
        let third = next_remote_image_candidate(&outer, None, Some(&second.cursor), &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(third.entry_name, "z.jpg");
        assert_eq!(third.cursor, RemoteArchiveCandidateCursor::Zip(vec![2]));
        assert_eq!(candidate_payload_read_count(&outer, &first.cursor), 1);
        assert_eq!(candidate_payload_read_count(&outer, &second.cursor), 1);
        assert_eq!(candidate_payload_read_count(&outer, &third.cursor), 0);
    }

    #[test]
    fn remote_nested_cache_distinguishes_duplicate_normalized_container_names() {
        let dir = tempfile::tempdir().unwrap();
        let first_inner = dir.path().join("first.zip");
        let second_inner = dir.path().join("second.zip");
        write_test_zip(&first_inner, &[("page.jpg", b"FIRST")]);
        write_test_zip(&second_inner, &[("page.jpg", b"OTHER")]);
        let first_bytes = std::fs::read(&first_inner).unwrap();
        let second_bytes = std::fs::read(&second_inner).unwrap();
        let outer = dir.path().join("outer.zip");
        write_test_zip(
            &outer,
            &[
                ("a\\inner.zip", &first_bytes),
                ("a/inner.zip", &second_bytes),
            ],
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let first = next_remote_image_candidate(&outer, None, None, &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(first.entry_name, "a/inner.zip/page.jpg");
        assert_eq!(first.cursor, RemoteArchiveCandidateCursor::Zip(vec![0, 0]));
        assert_eq!(
            read_remote_image_candidate_bytes_cancellable(&outer, &first, &cancel).unwrap(),
            b"FIRST"
        );
        let second = next_remote_image_candidate(&outer, None, Some(&first.cursor), &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(second.entry_name, first.entry_name);
        assert_eq!(second.cursor, RemoteArchiveCandidateCursor::Zip(vec![1, 0]));
        assert_eq!(
            read_remote_image_candidate_bytes_cancellable(&outer, &second, &cancel).unwrap(),
            b"OTHER"
        );
        assert_eq!(candidate_payload_read_count(&outer, &first.cursor), 1);
        assert_eq!(candidate_payload_read_count(&outer, &second.cursor), 1);
    }

    /// Exercise every local producer/consumer without navigation clearing the cache.
    fn check_local_nested_cache_revalidation(depth: usize, same_size: bool) {
        for route in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let outer = dir.path().join("outer.zip");
            let base = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
            let write_version = |leaf: &str, contents: &[u8], modified| {
                let inner = dir.path().join("inner.zip");
                write_test_zip(&inner, &[(leaf, contents)]);
                let mut bytes = std::fs::read(&inner).unwrap();
                if depth == 2 {
                    write_test_zip(&inner, &[("b.zip", &bytes)]);
                    bytes = std::fs::read(&inner).unwrap();
                }
                write_test_zip(&outer, &[("a.zip", &bytes)]);
                File::options()
                    .write(true)
                    .open(&outer)
                    .unwrap()
                    .set_times(std::fs::FileTimes::new().set_modified(modified))
                    .unwrap();
            };
            let prefix = if depth == 2 { "a.zip/b.zip" } else { "a.zip" };
            let check_read = |leaf: &str, contents: &[u8]| {
                let name = format!("{prefix}/{leaf}");
                let cancel = Arc::new(AtomicBool::new(false));
                match route {
                    0 => assert_eq!(read_entry_bytes(&outer, &name).unwrap(), contents),
                    1 => {
                        let entries = enumerate_image_entries(&outer).unwrap();
                        assert_eq!(entries.len(), 1);
                        assert_eq!(entries[0].entry_name, name);
                        assert_eq!(entries[0].uncompressed_size, contents.len() as u64);
                    }
                    2 => assert_eq!(first_image_entry(&outer, None).unwrap(), name),
                    3 => assert_eq!(
                        read_first_image_bytes(&outer).unwrap(),
                        (name, contents.to_vec())
                    ),
                    4 => assert_eq!(
                        read_first_image_bytes_cancellable(&outer, &cancel)
                            .unwrap()
                            .unwrap(),
                        (name, contents.to_vec())
                    ),
                    _ => unreachable!(),
                }
            };
            write_version("p.jpg", b"FIRST", base);
            let first_meta = std::fs::metadata(&outer).unwrap();
            check_read("p.jpg", b"FIRST");
            let key = NestedCacheKey {
                archive: ArchiveCacheKey::from_path(&outer).unwrap(),
                path: NestedCachePath::Named(prefix.to_owned()),
            };
            let cached = NESTED_CACHE.get(&key).unwrap();
            check_read("p.jpg", b"FIRST");
            // Retaining the same Arc proves the nested bytes were not extracted again.
            assert!(Arc::ptr_eq(&cached, &NESTED_CACHE.get(&key).unwrap()));

            let contents: &[u8] = if same_size { b"OTHER" } else { b"NEW-LONGER" };
            let modified = if same_size {
                base + Duration::from_millis(1)
            } else {
                base
            };
            let new_leaf = if route == 1 || route == 2 {
                "q.jpg"
            } else {
                "p.jpg"
            };
            write_version(new_leaf, contents, modified);
            let second_meta = std::fs::metadata(&outer).unwrap();
            if same_size {
                assert_eq!(first_meta.len(), second_meta.len());
                assert_ne!(
                    first_meta.modified().unwrap(),
                    second_meta.modified().unwrap()
                );
                assert_eq!(
                    crate::ui_helpers::mtime_secs(&first_meta),
                    crate::ui_helpers::mtime_secs(&second_meta)
                );
            } else {
                assert_ne!(first_meta.len(), second_meta.len());
                assert_eq!(
                    first_meta.modified().unwrap(),
                    second_meta.modified().unwrap()
                );
            }
            check_read(new_leaf, contents);
        }
    }

    #[test]
    fn local_nested_cache_revalidates_outer_size() {
        check_local_nested_cache_revalidation(1, false);
    }

    #[test]
    fn local_nested_cache_revalidates_precise_outer_mtime_at_same_size() {
        check_local_nested_cache_revalidation(1, true);
    }

    #[test]
    fn local_nested_cache_revalidates_multilevel_outer_size() {
        check_local_nested_cache_revalidation(2, false);
    }

    #[test]
    fn local_nested_cache_revalidates_multilevel_precise_outer_mtime_at_same_size() {
        check_local_nested_cache_revalidation(2, true);
    }

    #[test]
    fn local_nested_cache_does_not_serve_a_missing_outer_archive() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner.zip");
        let outer = dir.path().join("outer.zip");
        write_test_zip(&inner, &[("p.jpg", b"PAGE")]);
        write_test_zip(&outer, &[("a.zip", &std::fs::read(&inner).unwrap())]);
        assert_eq!(read_entry_bytes(&outer, "a.zip/p.jpg").unwrap(), b"PAGE");
        assert!(nested_cache_contains(&outer, "a.zip"));

        retire_archive_directory_for_mutation(&outer);
        std::fs::remove_file(&outer).unwrap();

        assert_eq!(
            read_entry_bytes(&outer, "a.zip/p.jpg").unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        assert!(!nested_cache_contains(&outer, "a.zip"));
    }

    #[test]
    fn remote_nested_cache_revalidates_precise_outer_mtime_at_same_size() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner.zip");
        let outer = dir.path().join("outer.zip");
        let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let write_version = |contents: &[u8], modified: std::time::SystemTime| {
            write_test_zip(&inner, &[("page.jpg", contents)]);
            let inner_bytes = std::fs::read(&inner).unwrap();
            write_test_zip(&outer, &[("nested.zip", &inner_bytes)]);
            File::options()
                .write(true)
                .open(&outer)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(modified))
                .unwrap();
        };
        write_version(b"FIRST", base);
        let first_meta = std::fs::metadata(&outer).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let first = next_remote_image_candidate(&outer, None, None, &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            read_remote_image_candidate_bytes_cancellable(&outer, &first, &cancel).unwrap(),
            b"FIRST"
        );
        write_version(b"OTHER", base + std::time::Duration::from_millis(1));
        let second_meta = std::fs::metadata(&outer).unwrap();
        assert_eq!(first_meta.len(), second_meta.len());
        assert_ne!(
            first_meta.modified().unwrap(),
            second_meta.modified().unwrap()
        );
        assert_eq!(
            crate::ui_helpers::mtime_secs(&first_meta),
            crate::ui_helpers::mtime_secs(&second_meta)
        );
        let second = next_remote_image_candidate(&outer, None, None, &cancel, None)
            .unwrap()
            .unwrap();
        assert_eq!(second.cursor, first.cursor);
        assert_eq!(
            read_remote_image_candidate_bytes_cancellable(&outer, &second, &cancel).unwrap(),
            b"OTHER"
        );
    }

    #[test]
    fn remote_explicit_candidate_keeps_literal_and_nested_entry_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner.zip");
        write_test_zip(&inner, &[("page.jpg", b"NESTED")]);
        let inner_bytes = std::fs::read(&inner).unwrap();
        let literal = dir.path().join("literal.zip");
        write_test_zip(
            &literal,
            &[
                ("inner.zip/page.jpg", b"LITERAL"),
                ("inner.zip", &inner_bytes),
            ],
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let selected =
            resolve_remote_image_candidate(&literal, "inner.zip/page.jpg", &cancel).unwrap();
        assert_eq!(selected.cursor, RemoteArchiveCandidateCursor::Zip(vec![0]));
        assert_eq!(
            read_remote_image_candidate_bytes_cancellable(&literal, &selected, &cancel).unwrap(),
            b"LITERAL"
        );
        let nested_only = dir.path().join("nested-only.zip");
        write_test_zip(&nested_only, &[("inner.zip", &inner_bytes)]);
        let selected =
            resolve_remote_image_candidate(&nested_only, "inner.zip/page.jpg", &cancel).unwrap();
        assert_eq!(
            selected.cursor,
            RemoteArchiveCandidateCursor::Zip(vec![0, 0])
        );
        assert_eq!(
            read_remote_image_candidate_bytes_cancellable(&nested_only, &selected, &cancel)
                .unwrap(),
            b"NESTED"
        );
    }

    #[test]
    fn remote_explicit_candidate_falls_through_metadata_unreadable_literal_without_leaf_reads() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        for failure in [
            TestZipUnreadableMetadata::Encrypted,
            TestZipUnreadableMetadata::UnsupportedCompression,
        ] {
            for leaf in ["page.jpg", "page.cr2"] {
                let inner = dir.path().join("inner.zip");
                write_test_zip(&inner, &[(leaf, b"NESTED")]);
                let inner_bytes = std::fs::read(&inner).unwrap();
                let outer = dir.path().join(format!("{failure:?}-{leaf}.zip"));
                let entry_name = format!("inner.zip/{leaf}");
                write_test_zip(
                    &outer,
                    &[(&entry_name, b"LITERAL"), ("inner.zip", &inner_bytes)],
                );
                let mut bytes = std::fs::read(&outer).unwrap();
                mark_zip_entry_unreadable_for_test(&mut bytes, &entry_name, failure);
                std::fs::write(&outer, bytes).unwrap();
                assert_eq!(read_entry_bytes(&outer, &entry_name).unwrap(), b"NESTED");
                let raw_reads_before = raw_payload_read_count(&outer, &entry_name);
                let selected =
                    resolve_remote_image_candidate(&outer, &entry_name, &cancel).unwrap();
                assert_eq!(
                    raw_payload_read_count(&outer, &entry_name),
                    raw_reads_before
                );
                assert_eq!(
                    selected.cursor,
                    RemoteArchiveCandidateCursor::Zip(vec![1, 0])
                );
                assert_eq!(candidate_payload_read_count(&outer, &selected.cursor), 0);
                assert_eq!(
                    candidate_payload_read_count(
                        &outer,
                        &RemoteArchiveCandidateCursor::Zip(vec![0])
                    ),
                    0
                );
                assert_eq!(
                    read_remote_image_candidate_bytes_cancellable(&outer, &selected, &cancel)
                        .unwrap(),
                    b"NESTED"
                );
            }
        }
    }

    #[test]
    fn remote_metadata_excludes_encrypted_and_unsupported_compression_entries() {
        let dir = tempfile::tempdir().unwrap();
        let outer = dir.path().join("eligibility.zip");
        write_test_zip(
            &outer,
            &[
                ("a.cr2", b"ENCRYPTED"),
                ("b.cr2", b"UNSUPPORTED"),
                ("c.jpg", b"USABLE"),
            ],
        );
        let mut bytes = std::fs::read(&outer).unwrap();
        let mut offset = 0;
        let mut patched = 0;
        while offset + 46 <= bytes.len() {
            if bytes[offset..offset + 4] != *b"PK\x01\x02" {
                offset += 1;
                continue;
            }
            let name_len = u16::from_le_bytes([bytes[offset + 28], bytes[offset + 29]]) as usize;
            let extra_len = u16::from_le_bytes([bytes[offset + 30], bytes[offset + 31]]) as usize;
            let comment_len = u16::from_le_bytes([bytes[offset + 32], bytes[offset + 33]]) as usize;
            if offset + 46 + name_len > bytes.len() {
                break;
            }
            match &bytes[offset + 46..offset + 46 + name_len] {
                b"a.cr2" => {
                    bytes[offset + 8] |= 1;
                    patched += 1;
                }
                b"b.cr2" => {
                    // Bzip2 is a valid ZIP method, but this build enables only
                    // Stored/Deflated. Method 99 requires AES extra metadata
                    // and would make this fixture an invalid archive instead.
                    bytes[offset + 10..offset + 12].copy_from_slice(&12_u16.to_le_bytes());
                    patched += 1;
                }
                _ => {}
            }
            offset += 46 + name_len + extra_len + comment_len;
        }
        assert_eq!(patched, 2);
        std::fs::write(&outer, bytes).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        assert_eq!(
            next_remote_image_candidate(&outer, None, None, &cancel, None)
                .unwrap()
                .unwrap()
                .entry_name,
            "c.jpg"
        );
        assert_eq!(raw_payload_read_count(&outer, "a.cr2"), 0);
        assert_eq!(raw_payload_read_count(&outer, "b.cr2"), 0);
    }

    /// 非 ZIP アーカイブ (RAR/7z/LZH) のファイルエントリ検出フラグ (v1.3.0)。
    /// ネスト ZIP の中にあっても検出される。
    #[test]
    fn enumerate_detects_foreign_archives() {
        let dir = tempfile::tempdir().unwrap();

        // 直下に rar (中身はゴミで OK、拡張子判定のみ)
        let z1 = dir.path().join("with_rar.zip");
        write_test_zip(&z1, &[("a.jpg", b"A"), ("b.rar", b"junk")]);
        let d1 = enumerate_image_entries_detailed(&z1).unwrap();
        assert!(d1.has_foreign_archives);
        assert_eq!(d1.entries.len(), 1);

        // ネスト ZIP の中に 7z
        let inner_path = dir.path().join("inner_src.zip");
        write_test_zip(&inner_path, &[("c.jpg", b"C"), ("deep.7z", b"junk7z")]);
        let inner_bytes = std::fs::read(&inner_path).unwrap();
        let z2 = dir.path().join("with_nested_7z.zip");
        write_test_zip(&z2, &[("inner.zip", &inner_bytes)]);
        let d2 = enumerate_image_entries_detailed(&z2).unwrap();
        assert!(d2.has_foreign_archives);
        assert_eq!(d2.entries.len(), 1); // inner.zip/c.jpg

        // 純 ZIP (フラグ無し)
        let z3 = dir.path().join("plain.zip");
        write_test_zip(&z3, &[("d.jpg", b"D")]);
        let d3 = enumerate_image_entries_detailed(&z3).unwrap();
        assert!(!d3.has_foreign_archives);
    }

    #[test]
    fn enumerate_detects_foreign_archives_deep_inside_nested_zip_tree() {
        let dir = tempfile::tempdir().unwrap();

        // outer.zip
        //   shelf/vol01.zip
        //     pages/p01.jpg
        //     extras/raw.rar      (中身はゴミでよい。検出は拡張子ベース)
        //     extras/deep.7z
        //   shelf/vol02.zip
        //     pages/p02.jpg
        let vol01_path = dir.path().join("vol01_src.zip");
        write_test_zip(
            &vol01_path,
            &[
                ("pages/p01.jpg", b"P1"),
                ("extras/raw.rar", b"not a rar"),
                ("extras/deep.7z", b"not a 7z"),
            ],
        );
        let vol02_path = dir.path().join("vol02_src.zip");
        write_test_zip(&vol02_path, &[("pages/p02.jpg", b"P2")]);
        let vol01_bytes = std::fs::read(&vol01_path).unwrap();
        let vol02_bytes = std::fs::read(&vol02_path).unwrap();
        let outer = dir.path().join("mixed_tree.zip");
        write_test_zip(
            &outer,
            &[
                ("shelf/vol01.zip", &vol01_bytes),
                ("shelf/vol02.zip", &vol02_bytes),
                ("cover.jpg", b"COVER"),
            ],
        );

        let d = enumerate_image_entries_detailed(&outer).unwrap();
        assert!(
            d.has_foreign_archives,
            "ネスト ZIP のさらに下にある RAR/7z でも変換提案フラグを立てる"
        );
        let names: Vec<_> = d.entries.iter().map(|e| e.entry_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "shelf/vol01.zip/pages/p01.jpg",
                "shelf/vol02.zip/pages/p02.jpg",
                "cover.jpg",
            ]
        );
    }
}

#[cfg(test)]
#[test]
fn editor_archive_zip_member_support() {
    for supported in [false, true] {
        crate::susie_loader::with_editor_test_support(supported, || {
            assert_eq!(is_image_ext("psd"), supported);
            assert!(is_image_ext("png"));
        });
    }
}
