//! ユーザーが開いた本・動画・音声の閲覧履歴 DB。
//!
//! `%APPDATA%/mimageviewer/reading_history.db` に、本コンテナまたはメディアファイルを
//! MRU として保存する。閲覧中に UI スレッドで同期 SQLite I/O を
//! 行わないよう、書き込みは [`ReadingHistoryWriter`] の専用スレッドへ送る。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::OptionalExtension;

use crate::archive_converter::ArchiveFormat;

/// 閲覧履歴の保存件数上限。
pub const READING_HISTORY_LIMIT_MAX: usize = 1_000;

/// 閲覧履歴の保存件数デフォルト。
pub const READING_HISTORY_LIMIT_DEFAULT: usize = READING_HISTORY_LIMIT_MAX;

/// 同じ本を読み続けている間の MRU touch 間隔。ローカル表示と remote 表示で共有する。
pub const READING_HISTORY_TOUCH_THROTTLE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingHistoryKind {
    Folder,
    Zip,
    Pdf,
    Archive,
    Video,
    Audio,
}

impl ReadingHistoryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Zip => "zip",
            Self::Pdf => "pdf",
            Self::Archive => "archive",
            Self::Video => "video",
            Self::Audio => "audio",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "folder" => Some(Self::Folder),
            "zip" => Some(Self::Zip),
            "pdf" => Some(Self::Pdf),
            "archive" => Some(Self::Archive),
            "video" => Some(Self::Video),
            "audio" => Some(Self::Audio),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingHistoryEntry {
    pub key: String,
    pub path: PathBuf,
    pub kind: ReadingHistoryKind,
    pub archive_format: Option<ArchiveFormat>,
    pub title: String,
    pub last_read_at_ms: i64,
    pub last_page: Option<i64>,
    pub page_count: Option<i64>,
    /// 動画・音声の最終再生位置。ページ位置とは別のミリ秒単位。
    pub media_position_ms: Option<i64>,
    /// 動画・音声の尺。ページ数とは別のミリ秒単位。
    pub media_duration_ms: Option<i64>,
    pub file_size: Option<i64>,
    pub mtime_ms: Option<i64>,
}

impl ReadingHistoryEntry {
    pub fn new(
        path: PathBuf,
        kind: ReadingHistoryKind,
        archive_format: Option<ArchiveFormat>,
        title: String,
        last_page: Option<i64>,
        page_count: Option<i64>,
    ) -> Self {
        let key = normalize_path_keep_drive(&path);
        Self {
            key,
            path,
            kind,
            archive_format,
            title,
            last_read_at_ms: now_ms(),
            last_page,
            page_count,
            media_position_ms: None,
            media_duration_ms: None,
            file_size: None,
            mtime_ms: None,
        }
    }
}

/// 閲覧履歴 DB ハンドル。
pub struct ReadingHistoryDb {
    conn: rusqlite::Connection,
}

impl ReadingHistoryDb {
    /// DB を開く (なければ作成)。
    pub fn open() -> Result<Self, rusqlite::Error> {
        Self::open_at(Self::db_path())
    }

    /// 集約ビューなどの読み出し専用 worker 用。DB を作成・更新しない。
    pub fn open_readonly() -> Result<Self, rusqlite::Error> {
        let conn = rusqlite::Connection::open_with_flags(
            Self::db_path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )?;
        conn.busy_timeout(Duration::from_secs(3))?;
        conn.pragma_update(None, "query_only", true)?;
        Ok(Self { conn })
    }

    pub(crate) fn open_at(path: PathBuf) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = rusqlite::Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(3))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS reading_history (
                key TEXT PRIMARY KEY,
                path TEXT NOT NULL,
                kind TEXT NOT NULL,
                archive_format TEXT,
                title TEXT NOT NULL,
                last_read_at_ms INTEGER NOT NULL,
                last_page INTEGER,
                page_count INTEGER,
                media_position_ms INTEGER,
                media_duration_ms INTEGER,
                file_size INTEGER,
                mtime_ms INTEGER
            );
            CREATE INDEX IF NOT EXISTS idx_reading_history_last_read
                ON reading_history(last_read_at_ms DESC);",
        )?;
        ensure_column(&conn, "media_position_ms", "INTEGER")?;
        ensure_column(&conn, "media_duration_ms", "INTEGER")?;
        Ok(Self { conn })
    }

    pub fn db_path() -> PathBuf {
        crate::data_dir::get().join("reading_history.db")
    }

    pub fn upsert(
        &self,
        mut entry: ReadingHistoryEntry,
        limit: usize,
    ) -> Result<(), rusqlite::Error> {
        let limit = clamp_limit(limit);
        if entry.key.is_empty() {
            entry.key = normalize_path_keep_drive(&entry.path);
        }
        if entry.file_size.is_none() || entry.mtime_ms.is_none() {
            let (file_size, mtime_ms) = path_metadata(&entry.path);
            if entry.file_size.is_none() {
                entry.file_size = file_size;
            }
            if entry.mtime_ms.is_none() {
                entry.mtime_ms = mtime_ms;
            }
        }
        let existed: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM reading_history WHERE key = ?1",
                [&entry.key],
                |row| row.get(0),
            )
            .optional()?;
        self.conn.execute(
            "INSERT INTO reading_history (
                key, path, kind, archive_format, title, last_read_at_ms,
                last_page, page_count, media_position_ms, media_duration_ms,
                file_size, mtime_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(key) DO UPDATE SET
                path = excluded.path,
                kind = excluded.kind,
                archive_format = excluded.archive_format,
                title = excluded.title,
                last_read_at_ms = excluded.last_read_at_ms,
                last_page = excluded.last_page,
                page_count = excluded.page_count,
                media_position_ms = CASE
                    WHEN excluded.kind IN ('video', 'audio')
                    THEN COALESCE(excluded.media_position_ms, reading_history.media_position_ms)
                    ELSE NULL
                END,
                media_duration_ms = CASE
                    WHEN excluded.kind IN ('video', 'audio')
                    THEN COALESCE(excluded.media_duration_ms, reading_history.media_duration_ms)
                    ELSE NULL
                END,
                file_size = excluded.file_size,
                mtime_ms = excluded.mtime_ms",
            rusqlite::params![
                entry.key,
                entry.path.to_string_lossy(),
                entry.kind.as_str(),
                archive_format_to_str(entry.archive_format),
                entry.title,
                entry.last_read_at_ms,
                entry.last_page,
                entry.page_count,
                entry.media_position_ms,
                entry.media_duration_ms,
                entry.file_size,
                entry.mtime_ms,
            ],
        )?;
        if existed.is_none() {
            self.prune(limit)?;
        }
        Ok(())
    }

    pub fn list_recent(&self, limit: usize) -> Result<Vec<ReadingHistoryEntry>, rusqlite::Error> {
        let limit = clamp_limit(limit);
        let mut stmt = self.conn.prepare_cached(
            "SELECT key, path, kind, archive_format, title, last_read_at_ms,
                    last_page, page_count, media_position_ms, media_duration_ms,
                    file_size, mtime_ms
             FROM reading_history
             WHERE kind IN ('folder', 'zip', 'pdf', 'archive', 'video', 'audio')
             ORDER BY last_read_at_ms DESC, key ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], read_entry_row)?;
        let mut out = Vec::new();
        for row in rows {
            if let Some(entry) = row? {
                out.push(entry);
            }
        }
        Ok(out)
    }

    /// 既存の動画・音声履歴行だけに再生進捗を保存する。
    ///
    /// 自動進行先に履歴行を作らず、最終閲覧順も変えないため UPSERT は行わない。
    pub fn update_media_progress(
        &self,
        key: &str,
        position_ms: i64,
        duration_ms: i64,
    ) -> Result<usize, rusqlite::Error> {
        self.conn.execute(
            "UPDATE reading_history
             SET media_position_ms = ?2, media_duration_ms = ?3
             WHERE key = ?1 AND kind IN ('video', 'audio')",
            rusqlite::params![key, position_ms, duration_ms],
        )
    }

    /// 本の既存行の位置だけを更新する。MRU・メタ情報・履歴件数は変えない。
    pub fn update_book_progress(
        &self,
        key: &str,
        last_page: i64,
        page_count: i64,
    ) -> Result<usize, rusqlite::Error> {
        self.conn.execute(
            "UPDATE reading_history
             SET last_page = ?2, page_count = ?3
             WHERE key = ?1 AND kind IN ('folder', 'zip', 'pdf', 'archive')
               AND (last_page IS NOT ?2 OR page_count IS NOT ?3)",
            rusqlite::params![key, last_page, page_count],
        )
    }

    pub fn remove_key(&self, key: &str) -> Result<(), rusqlite::Error> {
        self.conn
            .execute("DELETE FROM reading_history WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn remove_keys(&self, keys: &[String]) -> Result<usize, rusqlite::Error> {
        let tx = self.conn.unchecked_transaction()?;
        let mut removed = 0usize;
        {
            let mut stmt = tx.prepare_cached("DELETE FROM reading_history WHERE key = ?1")?;
            for key in keys {
                removed += stmt.execute([key])?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    pub fn clear_all(&self) -> Result<usize, rusqlite::Error> {
        self.conn.execute("DELETE FROM reading_history", [])
    }

    pub fn count(&self) -> usize {
        self.try_count().unwrap_or(0)
    }

    /// 件数取得の失敗と空の履歴を区別する操作向け。
    pub fn try_count(&self) -> Result<usize, rusqlite::Error> {
        self.conn
            .query_row("SELECT COUNT(*) FROM reading_history", [], |row| row.get(0))
    }

    pub fn prune(&self, limit: usize) -> Result<usize, rusqlite::Error> {
        let limit = clamp_limit(limit);
        self.conn.execute(
            "DELETE FROM reading_history
             WHERE key IN (
                SELECT key FROM reading_history
                ORDER BY last_read_at_ms DESC, key ASC
                LIMIT -1 OFFSET ?1
             )",
            [limit as i64],
        )
    }
}

/// 閲覧履歴の書き込みを UI スレッドから外す background writer。
pub struct ReadingHistoryWriter {
    pending: Arc<AtomicUsize>,
    tx: Option<mpsc::Sender<ReadingHistoryCommand>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

enum ReadingHistoryCommand {
    FolderZip(
        PathBuf,
        PathBuf,
        crate::image_folder_zip_metadata::CopyPhase,
        mpsc::Sender<crate::image_folder_zip_metadata::CopyReply>,
    ),
    Upsert(ReadingHistoryEntry, usize),
    UpdateMediaProgress(MediaProgressUpdate),
    UpdateBookProgress {
        key: String,
        last_page: i64,
        page_count: i64,
    },
    RemoveKeys(Vec<String>),
    Prune(usize),
    #[cfg(test)]
    ReadRecentForTest(mpsc::Sender<Result<Vec<ReadingHistoryEntry>, String>>),
}

/// DB と閲覧履歴ビューの in-memory 射影へ同じ値を配るための正規化済み更新。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MediaProgressUpdate {
    pub(crate) key: String,
    pub(crate) position_ms: i64,
    pub(crate) duration_ms: i64,
}

impl MediaProgressUpdate {
    pub(crate) fn from_seconds(
        path: &Path,
        position_secs: f64,
        duration_secs: f64,
    ) -> Option<Self> {
        if !position_secs.is_finite()
            || !duration_secs.is_finite()
            || position_secs < 0.0
            || duration_secs <= 0.0
        {
            return None;
        }
        Some(Self {
            key: normalize_path_keep_drive(path),
            position_ms: secs_to_ms(position_secs),
            duration_ms: secs_to_ms(duration_secs),
        })
    }
}

impl ReadingHistoryWriter {
    pub(crate) fn is_busy(&self) -> bool {
        self.pending.load(Ordering::Acquire) > 0
            && self
                .handle
                .as_ref()
                .is_some_and(|handle| !handle.is_finished())
    }

    pub fn spawn() -> Option<Self> {
        Self::spawn_at(ReadingHistoryDb::db_path())
    }

    #[cfg(test)]
    pub(crate) fn spawn_at_for_test(path: PathBuf) -> Option<Self> {
        Self::spawn_at(path)
    }

    fn spawn_at(path: PathBuf) -> Option<Self> {
        let (tx, rx) = mpsc::channel::<ReadingHistoryCommand>();
        let pending = Arc::new(AtomicUsize::new(0));
        let worker_pending = Arc::clone(&pending);
        let spawned = std::thread::Builder::new()
            .name("reading-history-writer".into())
            .spawn(move || {
                let db = match ReadingHistoryDb::open_at(path) {
                    Ok(db) => db,
                    Err(e) => {
                        crate::logger::log(format!("reading-history writer: DB open failed: {e}"));
                        return;
                    }
                };
                while let Ok(command) = rx.recv() {
                    let result = match command {
                        ReadingHistoryCommand::FolderZip(source, destination, phase, reply) => {
                            let result = crate::image_folder_zip_metadata::clone_history_on(
                                &db.conn,
                                &source,
                                &destination,
                                phase,
                            );
                            let _ = reply.send(result);
                            worker_pending.fetch_sub(1, Ordering::AcqRel);
                            continue;
                        }
                        ReadingHistoryCommand::Upsert(entry, limit) => db.upsert(entry, limit),
                        ReadingHistoryCommand::UpdateMediaProgress(update) => db
                            .update_media_progress(
                                &update.key,
                                update.position_ms,
                                update.duration_ms,
                            )
                            .map(|_| ()),
                        ReadingHistoryCommand::UpdateBookProgress {
                            key,
                            last_page,
                            page_count,
                        } => db
                            .update_book_progress(&key, last_page, page_count)
                            .map(|_| ()),
                        ReadingHistoryCommand::RemoveKeys(keys) => {
                            db.remove_keys(&keys).map(|_| ())
                        }
                        ReadingHistoryCommand::Prune(limit) => db.prune(limit).map(|_| ()),
                        #[cfg(test)]
                        ReadingHistoryCommand::ReadRecentForTest(reply) => {
                            let _ = reply.send(
                                db.list_recent(READING_HISTORY_LIMIT_MAX)
                                    .map_err(|error| error.to_string()),
                            );
                            Ok(())
                        }
                    };
                    if let Err(e) = result {
                        crate::logger::log(format!("reading-history writer: write failed: {e}"));
                    }
                    worker_pending.fetch_sub(1, Ordering::AcqRel);
                }
            });
        match spawned {
            Ok(handle) => Some(Self {
                pending,
                tx: Some(tx),
                handle: Some(handle),
            }),
            Err(e) => {
                crate::logger::log(format!("reading-history writer: thread spawn failed: {e}"));
                None
            }
        }
    }

    pub fn record(&self, entry: ReadingHistoryEntry, limit: usize) {
        if let Some(tx) = &self.tx {
            self.pending.fetch_add(1, Ordering::AcqRel);
            if tx
                .send(ReadingHistoryCommand::Upsert(entry, limit))
                .is_err()
            {
                self.pending.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    /// Read through the writer's own connection, proving its initialization succeeded.
    #[cfg(test)]
    pub(crate) fn read_recent_for_test(
        &self,
    ) -> mpsc::Receiver<Result<Vec<ReadingHistoryEntry>, String>> {
        let (reply, receiver) = mpsc::channel();
        if let Some(tx) = &self.tx {
            self.pending.fetch_add(1, Ordering::AcqRel);
            if tx
                .send(ReadingHistoryCommand::ReadRecentForTest(reply))
                .is_err()
            {
                self.pending.fetch_sub(1, Ordering::AcqRel);
            }
        }
        receiver
    }

    pub(crate) fn folder_zip_portal(
        &self,
        source: PathBuf,
        destination: PathBuf,
    ) -> crate::image_folder_zip_metadata::CopyPortal {
        let tx = self.tx.clone();
        let pending = Arc::clone(&self.pending);
        std::sync::Arc::new(move |_, phase| {
            let (reply, rx) = mpsc::channel();
            if let Some(tx) = &tx {
                pending.fetch_add(1, Ordering::AcqRel);
                if tx
                    .send(ReadingHistoryCommand::FolderZip(
                        source.clone(),
                        destination.clone(),
                        phase,
                        reply,
                    ))
                    .is_err()
                {
                    pending.fetch_sub(1, Ordering::AcqRel);
                }
            }
            rx
        })
    }

    pub fn prune(&self, limit: usize) {
        if let Some(tx) = &self.tx {
            self.pending.fetch_add(1, Ordering::AcqRel);
            if tx.send(ReadingHistoryCommand::Prune(limit)).is_err() {
                self.pending.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    pub(crate) fn update_media_progress(&self, update: MediaProgressUpdate) {
        if let Some(tx) = &self.tx {
            self.pending.fetch_add(1, Ordering::AcqRel);
            if tx
                .send(ReadingHistoryCommand::UpdateMediaProgress(update))
                .is_err()
            {
                self.pending.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    pub(crate) fn update_book_progress(&self, key: String, last_page: i64, page_count: i64) {
        if let Some(tx) = &self.tx {
            self.pending.fetch_add(1, Ordering::AcqRel);
            if tx
                .send(ReadingHistoryCommand::UpdateBookProgress {
                    key,
                    last_page,
                    page_count,
                })
                .is_err()
            {
                self.pending.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    pub fn remove_keys(&self, keys: Vec<String>) {
        if keys.is_empty() {
            return;
        }
        if let Some(tx) = &self.tx {
            self.pending.fetch_add(1, Ordering::AcqRel);
            if tx.send(ReadingHistoryCommand::RemoveKeys(keys)).is_err() {
                self.pending.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
}

impl Drop for ReadingHistoryWriter {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_entry_row(row: &rusqlite::Row<'_>) -> Result<Option<ReadingHistoryEntry>, rusqlite::Error> {
    let kind_raw: String = row.get(2)?;
    let Some(kind) = ReadingHistoryKind::from_str(&kind_raw) else {
        return Ok(None);
    };
    let format_raw: Option<String> = row.get(3)?;
    Ok(Some(ReadingHistoryEntry {
        key: row.get(0)?,
        path: PathBuf::from(row.get::<_, String>(1)?),
        kind,
        archive_format: format_raw.as_deref().and_then(archive_format_from_str),
        title: row.get(4)?,
        last_read_at_ms: row.get(5)?,
        last_page: row.get(6)?,
        page_count: row.get(7)?,
        media_position_ms: row.get(8)?,
        media_duration_ms: row.get(9)?,
        file_size: row.get(10)?,
        mtime_ms: row.get(11)?,
    }))
}

fn ensure_column(
    conn: &rusqlite::Connection,
    name: &str,
    sql_type: &str,
) -> Result<(), rusqlite::Error> {
    let mut stmt = conn.prepare("PRAGMA table_info(reading_history)")?;
    let columns = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for column in columns {
        if column? == name {
            return Ok(());
        }
    }
    conn.execute(
        &format!("ALTER TABLE reading_history ADD COLUMN {name} {sql_type}"),
        [],
    )?;
    Ok(())
}

fn secs_to_ms(secs: f64) -> i64 {
    (secs * 1000.0).round().clamp(0.0, i64::MAX as f64) as i64
}

fn normalize_path_keep_drive(path: &Path) -> String {
    crate::path_key::normalize_keep_drive(path)
}

fn clamp_limit(limit: usize) -> usize {
    limit.clamp(1, READING_HISTORY_LIMIT_MAX)
}

fn archive_format_to_str(format: Option<ArchiveFormat>) -> Option<&'static str> {
    match format? {
        ArchiveFormat::Rar => Some("rar"),
        ArchiveFormat::SevenZ => Some("7z"),
        ArchiveFormat::Lzh => Some("lzh"),
        ArchiveFormat::Zip => Some("zip"),
    }
}

pub fn archive_format_from_str(raw: &str) -> Option<ArchiveFormat> {
    match raw {
        "rar" => Some(ArchiveFormat::Rar),
        "7z" => Some(ArchiveFormat::SevenZ),
        "lzh" => Some(ArchiveFormat::Lzh),
        "zip" => Some(ArchiveFormat::Zip),
        _ => None,
    }
}

pub fn archive_format_for_path(path: &Path) -> Option<ArchiveFormat> {
    path.extension()
        .and_then(|e| e.to_str())
        .and_then(ArchiveFormat::nested_from_extension)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn path_metadata(path: &Path) -> (Option<i64>, Option<i64>) {
    let Ok(meta) = path.metadata() else {
        return (None, None);
    };
    let file_size = meta
        .is_file()
        .then_some(meta.len().min(i64::MAX as u64) as i64);
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64);
    (file_size, mtime_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_zip_history_fifo_keeps_read_time_and_source_without_touching_siblings() {
        use crate::image_folder_zip_metadata::CopyPhase;
        let data = crate::data_dir::TestDataDirGuard::new();
        let source = data.path().join("book");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("p1.jpg"), b"image bytes").unwrap();
        let manifest = crate::image_folder_zip::prepare_manifest(
            &source,
            None,
            &crate::image_folder_zip::ConversionControl::default(),
        )
        .unwrap();
        let writer = ReadingHistoryWriter::spawn().unwrap();
        let original = ReadingHistoryEntry {
            key: normalize_path_keep_drive(&source),
            path: source.clone(),
            kind: ReadingHistoryKind::Folder,
            archive_format: None,
            title: "saved title".into(),
            last_read_at_ms: 1234,
            last_page: Some(77),
            page_count: Some(100),
            media_position_ms: None,
            media_duration_ms: None,
            file_size: Some(987),
            mtime_ms: Some(456),
        };
        let sibling = entry("C:/Books/sibling.zip", 3);
        writer.record(original.clone(), 1000);
        writer.record(sibling.clone(), 1000);
        let portal = writer.folder_zip_portal(source.clone(), manifest.destination.clone());
        assert_eq!(
            portal(&manifest, CopyPhase::Check)
                .recv_timeout(Duration::from_secs(10))
                .unwrap(),
            Ok(1)
        );
        let db = ReadingHistoryDb::open_at(ReadingHistoryDb::db_path()).unwrap();
        assert_eq!(db.list_recent(1000).unwrap().len(), 2);
        assert_eq!(
            portal(&manifest, CopyPhase::Apply)
                .recv_timeout(Duration::from_secs(10))
                .unwrap(),
            Ok(1)
        );
        assert_eq!(
            portal(&manifest, CopyPhase::Apply)
                .recv_timeout(Duration::from_secs(10))
                .unwrap(),
            Ok(0)
        );
        let rows = db.list_recent(1000).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows.iter().find(|row| row.key == original.key),
            Some(&original)
        );
        assert_eq!(
            rows.iter().find(|row| row.key == sibling.key),
            Some(&sibling)
        );
        let expected = ReadingHistoryEntry {
            key: normalize_path_keep_drive(&manifest.destination),
            path: manifest.destination.clone(),
            kind: ReadingHistoryKind::Zip,
            file_size: None,
            mtime_ms: None,
            ..original
        };
        assert_eq!(
            rows.iter().find(|row| row.key == expected.key),
            Some(&expected)
        );
        // No source history means no new "read now" record at conversion time.
        let absent =
            writer.folder_zip_portal(data.path().join("unread"), data.path().join("unread.zip"));
        assert_eq!(
            absent(&manifest, CopyPhase::Apply)
                .recv_timeout(Duration::from_secs(10))
                .unwrap(),
            Ok(0)
        );
        assert_eq!(db.list_recent(1000).unwrap(), rows);
        drop(absent);
        drop(portal);
        drop(writer);
    }

    fn temp_db() -> (tempfile::TempDir, ReadingHistoryDb) {
        let dir = tempfile::tempdir().unwrap();
        let db = ReadingHistoryDb::open_at(dir.path().join("reading_history.db")).unwrap();
        (dir, db)
    }

    #[test]
    fn try_count_reports_errors_and_preserves_legacy_count_fallback() {
        let (_dir, db) = temp_db();
        assert_eq!(db.try_count().unwrap(), 0);
        db.upsert(entry("C:/Books/count.zip", 1), 1000).unwrap();
        assert_eq!(db.try_count().unwrap(), 1);
        db.conn.execute_batch("DROP TABLE reading_history").unwrap();
        assert!(db.try_count().is_err());
        assert_eq!(db.count(), 0);
    }

    #[test]
    fn history_busy_includes_queued_writes_and_folder_zip_portal() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("reading_history.db");
        let db = ReadingHistoryDb::open_at(path.clone()).unwrap();
        db.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        let writer = ReadingHistoryWriter::spawn_at(path).unwrap();
        writer.record(entry("C:/books/book.zip", 0), 10);
        writer.prune(10);
        assert!(writer.is_busy());
        let source = temp.path().join("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("page.jpg"), b"image").unwrap();
        let manifest = crate::image_folder_zip::prepare_manifest(
            &source,
            None,
            &crate::image_folder_zip::ConversionControl::default(),
        )
        .unwrap();
        let portal = writer.folder_zip_portal(source, manifest.destination.clone());
        let reply = portal(
            &manifest,
            crate::image_folder_zip_metadata::CopyPhase::Check,
        );
        assert!(writer.is_busy());
        db.conn.execute_batch("ROLLBACK").unwrap();
        let _ = reply.recv_timeout(Duration::from_secs(10)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while writer.is_busy() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(writer.pending.load(Ordering::Acquire), 0);
    }

    fn entry(path: &str, page: i64) -> ReadingHistoryEntry {
        ReadingHistoryEntry {
            key: normalize_path_keep_drive(Path::new(path)),
            path: PathBuf::from(path),
            kind: ReadingHistoryKind::Zip,
            archive_format: Some(ArchiveFormat::Zip),
            title: Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string()),
            last_read_at_ms: 1_000 + page,
            last_page: Some(page),
            page_count: Some(10),
            media_position_ms: None,
            media_duration_ms: None,
            file_size: None,
            mtime_ms: None,
        }
    }

    #[test]
    fn upsert_list_remove_clear() {
        let (_dir, db) = temp_db();
        let mut a = entry("C:/Books/a.zip", 1);
        let b = entry("C:/Books/b.pdf", 2);
        db.upsert(a.clone(), 1000).unwrap();
        db.upsert(b.clone(), 1000).unwrap();

        let rows = db.list_recent(1000).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].path, b.path);

        a.last_read_at_ms = 2_000;
        a.last_page = Some(5);
        db.upsert(a.clone(), 1000).unwrap();
        assert_eq!(db.count(), 2);
        let rows = db.list_recent(1000).unwrap();
        assert_eq!(rows[0].path, a.path);
        assert_eq!(rows[0].last_page, Some(5));

        db.remove_key(&a.key).unwrap();
        assert_eq!(db.count(), 1);
        let removed = db
            .remove_keys(&[b.key.clone(), "missing".to_string()])
            .unwrap();
        assert_eq!(removed, 1);
        assert_eq!(db.count(), 0);
        db.upsert(b.clone(), 1000).unwrap();
        assert_eq!(db.clear_all().unwrap(), 1);
        assert_eq!(db.count(), 0);
    }

    #[test]
    fn prune_keeps_recent_limit() {
        let (_dir, db) = temp_db();
        for i in 0..5 {
            db.upsert(entry(&format!("C:/Books/{i}.zip"), i), 3)
                .unwrap();
        }
        let rows = db.list_recent(1000).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].last_page, Some(4));
        assert_eq!(rows[2].last_page, Some(2));
    }
    #[test]
    fn released_schema_is_migrated_with_dedicated_media_columns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reading_history.db");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE reading_history (
                key TEXT PRIMARY KEY,
                path TEXT NOT NULL,
                kind TEXT NOT NULL,
                archive_format TEXT,
                title TEXT NOT NULL,
                last_read_at_ms INTEGER NOT NULL,
                last_page INTEGER,
                page_count INTEGER,
                file_size INTEGER,
                mtime_ms INTEGER
            );",
        )
        .unwrap();
        drop(conn);

        let db = ReadingHistoryDb::open_at(path).unwrap();
        let mut stmt = db
            .conn
            .prepare("PRAGMA table_info(reading_history)")
            .unwrap();
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(columns.iter().any(|column| column == "media_position_ms"));
        assert!(columns.iter().any(|column| column == "media_duration_ms"));
    }

    #[test]
    fn reading_history_book_progress_changes_only_position_without_touch_or_insert() {
        let (_dir, db) = temp_db();
        for (i, kind) in [
            ReadingHistoryKind::Folder,
            ReadingHistoryKind::Zip,
            ReadingHistoryKind::Pdf,
            ReadingHistoryKind::Archive,
            ReadingHistoryKind::Video,
            ReadingHistoryKind::Audio,
        ]
        .into_iter()
        .enumerate()
        {
            let mut row = entry(&format!("C:/Books/{i}"), i as i64);
            row.kind = kind;
            if kind == ReadingHistoryKind::Folder {
                row.last_page = None;
                row.page_count = None;
            }
            row.file_size = Some(123);
            row.mtime_ms = Some(456);
            db.upsert(row, 1000).unwrap();
        }
        let before = db.list_recent(1000).unwrap();
        for row in &before {
            let is_book = !matches!(
                row.kind,
                ReadingHistoryKind::Video | ReadingHistoryKind::Audio
            );
            assert_eq!(
                db.update_book_progress(&row.key, 64, 209).unwrap(),
                usize::from(is_book)
            );
            assert_eq!(db.update_book_progress(&row.key, 64, 209).unwrap(), 0);
        }
        assert_eq!(db.update_book_progress("missing", 64, 209).unwrap(), 0);
        let expected: Vec<_> = before
            .into_iter()
            .map(|mut row| {
                if !matches!(
                    row.kind,
                    ReadingHistoryKind::Video | ReadingHistoryKind::Audio
                ) {
                    row.last_page = Some(64);
                    row.page_count = Some(209);
                }
                row
            })
            .collect();
        assert_eq!(db.list_recent(1000).unwrap(), expected);
    }

    #[test]
    fn media_history_progress_is_owned_by_history_and_does_not_insert() {
        let (_dir, db) = temp_db();
        let path = PathBuf::from("C:/Media/movie.mp4");
        let mut media = ReadingHistoryEntry::new(
            path.clone(),
            ReadingHistoryKind::Video,
            None,
            "movie.mp4".to_string(),
            None,
            None,
        );
        media.last_read_at_ms = 1234;
        db.upsert(media, 1000).unwrap();

        let key = normalize_path_keep_drive(&path);
        assert_eq!(db.update_media_progress(&key, 95_000, 100_000).unwrap(), 1);
        let row = db.list_recent(1000).unwrap().pop().unwrap();
        assert_eq!(row.kind, ReadingHistoryKind::Video);
        assert_eq!(row.last_read_at_ms, 1234);
        assert_eq!(row.media_position_ms, Some(95_000));
        assert_eq!(row.media_duration_ms, Some(100_000));
        assert_eq!(row.last_page, None);
        assert_eq!(row.page_count, None);

        let mut reopened = ReadingHistoryEntry::new(
            path,
            ReadingHistoryKind::Video,
            None,
            "movie.mp4".to_string(),
            None,
            None,
        );
        reopened.last_read_at_ms = 5678;
        db.upsert(reopened, 1000).unwrap();
        let row = db.list_recent(1000).unwrap().pop().unwrap();
        assert_eq!(row.last_read_at_ms, 5678);
        assert_eq!(row.media_position_ms, Some(95_000));
        assert_eq!(row.media_duration_ms, Some(100_000));

        assert_eq!(
            db.update_media_progress("c:/media/automatic.mp4", 10_000, 20_000)
                .unwrap(),
            0
        );
        assert_eq!(db.count(), 1);
    }

    #[test]
    fn unknown_kind_rows_are_skipped_instead_of_opened_as_folders() {
        assert_eq!(ReadingHistoryKind::from_str("future_media"), None);
        let (_dir, db) = temp_db();
        db.conn
            .execute(
                "INSERT INTO reading_history
                    (key, path, kind, title, last_read_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![
                    "c:/future/item.bin",
                    "C:/Future/item.bin",
                    "future_media",
                    "item.bin",
                    10_i64,
                ],
            )
            .unwrap();

        assert_eq!(db.count(), 1);
        assert!(db.list_recent(1000).unwrap().is_empty());
    }

    #[test]
    fn maximum_retention_uses_the_shared_limit() {
        let (_dir, db) = temp_db();
        for i in 0..=READING_HISTORY_LIMIT_MAX {
            db.upsert(entry(&format!("C:/Books/{i}.zip"), i as i64), 5000)
                .unwrap();
        }
        assert_eq!(db.count(), READING_HISTORY_LIMIT_MAX);
        let rows = db.list_recent(5000).unwrap();
        assert_eq!(rows.len(), READING_HISTORY_LIMIT_MAX);
        assert_eq!(
            rows.first().and_then(|row| row.last_page),
            Some(READING_HISTORY_LIMIT_MAX as i64)
        );
        assert_eq!(rows.last().and_then(|row| row.last_page), Some(1));
    }

    #[test]
    fn retention_limit_default_matches_the_local_maximum() {
        assert_eq!(READING_HISTORY_LIMIT_DEFAULT, READING_HISTORY_LIMIT_MAX);
    }
}
