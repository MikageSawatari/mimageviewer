//! 画像レーティング (★1〜★5) の永続管理。
//!
//! `%APPDATA%/mimageviewer/rating.db` に保存する。
//! 通常画像 / 動画 / ZIP 内画像 / PDF ページ / コンテナに対して
//! 0 (未評価) 〜 5 の星数を記録する。キーは `App::rating_path_key` が返す
//! 正規化キーを使う (`adjustment_db::normalize_path` と同じ規則で統一)。

#[cfg(test)]
thread_local! {
    static READ_OPERATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static POINT_READ_OPERATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(test)]
pub(crate) fn point_read_operations_for_test() -> usize {
    POINT_READ_OPERATIONS.with(std::cell::Cell::get)
}

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::OptionalExtension;

#[cfg(test)]
pub(crate) fn read_operations_for_test() -> usize {
    READ_OPERATIONS.with(std::cell::Cell::get)
}
#[cfg(test)]
fn count_reads_for_test(count: usize) {
    READ_OPERATIONS.with(|calls| calls.set(calls.get() + count));
}

/// ratings.kind に保存する GridItem 種別。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatingItemKind {
    Image,
    Video,
    Folder,
    ZipFile,
    PdfFile,
    ConvertibleArchive,
    ZipImage,
    PdfPage,
    ZipDir,
    Audio,
}

impl RatingItemKind {
    pub fn to_db(self) -> i64 {
        match self {
            Self::Image => 0,
            Self::Video => 1,
            Self::Folder => 2,
            Self::ZipFile => 3,
            Self::PdfFile => 4,
            Self::ConvertibleArchive => 5,
            Self::ZipImage => 6,
            Self::PdfPage => 7,
            Self::ZipDir => 8,
            // Audio は Inc 5 (音楽ビュー) で追加。既存 0..=8 の後ろに足すだけなので、
            // 既存行の判別子は不変 (未リリース機能だが後方互換で安全)。
            Self::Audio => 9,
        }
    }

    pub fn from_db(raw: i64) -> Option<Self> {
        match raw {
            0 => Some(Self::Image),
            1 => Some(Self::Video),
            2 => Some(Self::Folder),
            3 => Some(Self::ZipFile),
            4 => Some(Self::PdfFile),
            5 => Some(Self::ConvertibleArchive),
            6 => Some(Self::ZipImage),
            7 => Some(Self::PdfPage),
            8 => Some(Self::ZipDir),
            9 => Some(Self::Audio),
            _ => None,
        }
    }
}

/// ratings に保存する復元用メタデータ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatingMeta {
    pub kind: RatingItemKind,
    pub source_path: Option<String>,
    pub entry_name: Option<String>,
    pub page_num: Option<u32>,
    pub dir_prefix: Option<String>,
    pub archive_format: Option<String>,
    pub zipdir_is_archive: Option<bool>,
    pub zipdir_representative: Option<String>,
}

impl RatingMeta {
    pub fn new(kind: RatingItemKind) -> Self {
        Self {
            kind,
            source_path: None,
            entry_name: None,
            page_num: None,
            dir_prefix: None,
            archive_format: None,
            zipdir_is_archive: None,
            zipdir_representative: None,
        }
    }

    pub fn with_source_path(mut self, path: impl AsRef<Path>) -> Self {
        self.source_path = Some(path.as_ref().to_string_lossy().to_string());
        self
    }
}

/// レーティング一覧ビュー構築用の DB 行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatingRow {
    pub key: String,
    pub stars: u8,
    pub rated_at_ms: Option<i64>,
    pub source_path: Option<String>,
    pub kind: Option<RatingItemKind>,
    pub entry_name: Option<String>,
    pub page_num: Option<u32>,
    pub dir_prefix: Option<String>,
    pub archive_format: Option<String>,
    pub zipdir_is_archive: Option<bool>,
    pub zipdir_representative: Option<String>,
}

/// レーティング DB ハンドル。
pub struct RatingDb {
    conn: rusqlite::Connection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CanonicalRatingWrite {
    pub(crate) before: u8,
    pub(crate) changed: bool,
    pub(crate) legacy_removed: bool,
}

/// Complete coverage for exactly the requested keys, even though different
/// chunks may reflect different committed moments. An absent rating row means
/// zero stars only when the key belongs to this requested set.
#[derive(Debug)]
pub(crate) struct CompleteRatingFacts {
    requested_keys: HashSet<String>,
    rated_values: HashMap<String, u8>,
    write_generation: u64,
}

impl CompleteRatingFacts {
    pub(crate) fn value_for_requested(&self, key: &str) -> u8 {
        assert!(
            self.requested_keys.contains(key),
            "rating key was not requested: {key}"
        );
        self.rated_values.get(key).copied().unwrap_or(0)
    }

    /// Only call this for a ratable row whose key was included in the request.
    /// A missing request is a producer bug, not an unsupported item.
    pub(crate) fn key_for_requested(&self, key: &str) -> crate::rating_sort::RatingSortKey {
        assert!(
            self.requested_keys.contains(key),
            "rating sort key was not requested: {key}"
        );
        crate::rating_sort::RatingSortKey::supported(
            self.rated_values.get(key).copied().unwrap_or(0),
        )
        .expect("database ratings are clamped to 0..=5")
    }

    /// Populate a display cache for every requested key, including confirmed
    /// zero-star rows that have no record in the database.
    pub(crate) fn iter_requested_ratings(&self) -> impl Iterator<Item = (&str, u8)> {
        self.requested_keys.iter().map(|key| {
            (
                key.as_str(),
                self.rated_values.get(key).copied().unwrap_or(0),
            )
        })
    }

    /// Opaque caller stamp captured before the read, for replaying later writes
    /// over display caches without changing the installed order.
    pub(crate) fn write_generation(&self) -> u64 {
        self.write_generation
    }
}

/// All connections, including worker and migration connections, publish through this epoch.
pub(crate) static RATING_WRITES: crate::page_edit_write_epoch::EditWriteEpoch =
    crate::page_edit_write_epoch::EditWriteEpoch::new();

impl RatingDb {
    /// DB を開く (なければ作成)。
    pub fn open() -> Result<Self, rusqlite::Error> {
        Self::open_at(Self::db_path())
    }

    /// 指定パスの DB を開く。worker / test 用。
    pub fn open_at(path: impl AsRef<Path>) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.as_ref().parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = rusqlite::Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_millis(750))?;
        Self::ensure_schema(&conn)?;
        Ok(Self { conn })
    }

    /// 既存 DB を読み取り専用で開く (一覧ビュー worker 用)。`ensure_schema` を呼ばないので
    /// マイグレーション DDL を再実行しない。main 接続が起動時に移行済みである前提
    /// (= read-only の worker 接続が ALTER TABLE を再発行して main 接続と競合しない)。
    /// ファイルが無い / 開けない場合は呼び出し側が `open_at` へフォールバックする。
    pub fn open_readonly(path: impl AsRef<Path>) -> Result<Self, rusqlite::Error> {
        let conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_URI
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(750))?;
        Ok(Self { conn })
    }

    /// 起動時 migration 済みの既存 DB を worker から更新用に開く。
    /// delete worker が main 接続と並行して schema DDL を再発行しないための経路。
    pub fn open_existing_for_write(path: impl AsRef<Path>) -> Result<Self, rusqlite::Error> {
        let conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Self { conn })
    }

    pub fn db_path() -> PathBuf {
        crate::data_dir::get().join("rating.db")
    }

    /// The already-open connection's filename; this does not access the filesystem.
    pub(crate) fn connection_path(&self) -> Option<PathBuf> {
        self.conn
            .path()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }

    /// Acquire SQLite's writer reservation before checking the request ticket.
    /// A user write invalidates its ticket before entering SQLite, so a clear
    /// cannot be resurrected by an import that was waiting for that write.
    pub(crate) fn import_xmp_rating_if_unrated(
        &self,
        key: &str,
        stars: u8,
        source_path: &Path,
        is_current: impl FnOnce() -> bool,
    ) -> Result<bool, rusqlite::Error> {
        let transaction = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if !is_current() || stars == 0 {
            return Ok(false);
        }
        let rated: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM ratings WHERE path = ?1 AND stars <> 0)",
            [key],
            |row| row.get(0),
        )?;
        if rated {
            return Ok(false);
        }
        let _rating_write = RATING_WRITES.begin();
        let changed = transaction.execute(
            "INSERT INTO ratings (path, stars, rated_at_ms, source_path, kind)
             VALUES (?1, ?2, NULL, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET
                 stars = excluded.stars, rated_at_ms = NULL,
                 source_path = excluded.source_path, kind = excluded.kind,
                 entry_name = NULL, page_num = NULL, dir_prefix = NULL,
                 archive_format = NULL, zipdir_is_archive = NULL, zipdir_representative = NULL
             WHERE ratings.stars = 0",
            rusqlite::params![
                key,
                stars.min(5) as i64,
                source_path.to_string_lossy(),
                RatingItemKind::Image.to_db(),
            ],
        )?;
        transaction.commit()?;
        Ok(changed > 0)
    }

    fn ensure_schema(conn: &rusqlite::Connection) -> Result<(), rusqlite::Error> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS ratings (
                path TEXT PRIMARY KEY,
                stars INTEGER NOT NULL
            )",
        )?;
        Self::add_column_if_missing(conn, "rated_at_ms", "INTEGER")?;
        Self::add_column_if_missing(conn, "source_path", "TEXT")?;
        Self::add_column_if_missing(conn, "kind", "INTEGER")?;
        Self::add_column_if_missing(conn, "entry_name", "TEXT")?;
        Self::add_column_if_missing(conn, "page_num", "INTEGER")?;
        Self::add_column_if_missing(conn, "dir_prefix", "TEXT")?;
        Self::add_column_if_missing(conn, "archive_format", "TEXT")?;
        Self::add_column_if_missing(conn, "zipdir_is_archive", "INTEGER")?;
        Self::add_column_if_missing(conn, "zipdir_representative", "TEXT")?;
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_ratings_stars_rated_at
                ON ratings(stars, rated_at_ms DESC)",
        )?;
        Ok(())
    }

    fn add_column_if_missing(
        conn: &rusqlite::Connection,
        name: &str,
        decl: &str,
    ) -> Result<(), rusqlite::Error> {
        let exists = conn
            .prepare("PRAGMA table_info(ratings)")?
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(Result::ok)
            .any(|col| col == name);
        if !exists {
            conn.execute(&format!("ALTER TABLE ratings ADD COLUMN {name} {decl}"), [])?;
        }
        Ok(())
    }

    /// 指定キーのレーティングを取得。未登録なら 0。
    pub fn get(&self, key: &str) -> u8 {
        #[cfg(test)]
        count_reads_for_test(1);
        #[cfg(test)]
        POINT_READ_OPERATIONS.with(|calls| calls.set(calls.get() + 1));
        let mut stmt = match self
            .conn
            .prepare_cached("SELECT stars FROM ratings WHERE path = ?1")
        {
            Ok(s) => s,
            Err(_) => return 0,
        };
        stmt.query_row([key], |row| {
            let v: i32 = row.get(0)?;
            Ok(v.clamp(0, 5) as u8)
        })
        .unwrap_or(0)
    }

    /// 未登録と DB エラーを区別する、読み取り worker 用の1件取得。
    pub(crate) fn get_result(&self, key: &str) -> Result<u8, rusqlite::Error> {
        #[cfg(test)]
        count_reads_for_test(1);
        let mut stmt = self
            .conn
            .prepare_cached("SELECT stars FROM ratings WHERE path = ?1")?;
        stmt.query_row([key], |row| {
            let stars: i32 = row.get(0)?;
            Ok(stars.clamp(0, 5) as u8)
        })
        .optional()
        .map(|stars| stars.unwrap_or(0))
    }

    /// 複数キーをまとめて取得する。フォルダ読み込み直後のキャッシュプリウォーム用。
    /// 結果に含まれないキーは未登録 (=0) を意味する。
    pub fn get_many(&self, keys: &[String]) -> std::collections::HashMap<String, u8> {
        #[cfg(test)]
        count_reads_for_test(keys.len().div_ceil(500));
        let mut out = std::collections::HashMap::new();
        if keys.is_empty() {
            return out;
        }
        // SQLite の式ツリー上限を避けるため 500 件ずつ分割
        for chunk in keys.chunks(500) {
            let placeholders = (0..chunk.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT path, stars FROM ratings WHERE path IN ({})",
                placeholders
            );
            let mut stmt = match self.conn.prepare(&sql) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let params: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|k| k as &dyn rusqlite::ToSql).collect();
            let rows = stmt.query_map(rusqlite::params_from_iter(params.iter()), |row| {
                let path: String = row.get(0)?;
                let stars: i32 = row.get(1)?;
                Ok((path, stars.clamp(0, 5) as u8))
            });
            if let Ok(rows) = rows {
                for r in rows.flatten() {
                    out.insert(r.0, r.1);
                }
            }
        }
        out
    }

    /// Reads all requested keys in short chunks. Unlike `get_many`, no failed
    /// chunk or row can be mistaken for an unrated item. The caller must capture
    /// `write_generation` before starting this read.
    pub(crate) fn get_many_complete(
        &self,
        keys: &[String],
        write_generation: u64,
    ) -> Result<CompleteRatingFacts, rusqlite::Error> {
        #[cfg(test)]
        count_reads_for_test(keys.len().div_ceil(500));
        #[cfg(test)]
        {
            self.read_complete_chunks(keys, write_generation, None, None)
        }
        #[cfg(not(test))]
        {
            self.read_complete_chunks(keys, write_generation)
        }
    }

    #[cfg(test)]
    fn get_many_complete_with_hook(
        &self,
        keys: &[String],
        write_generation: u64,
        mut after_chunk: impl FnMut(usize),
    ) -> Result<CompleteRatingFacts, rusqlite::Error> {
        self.read_complete_chunks(keys, write_generation, Some(&mut after_chunk), None)
    }

    #[cfg(test)]
    fn get_many_complete_with_row_hook(
        &self,
        keys: &[String],
        write_generation: u64,
        mut on_row: impl FnMut(usize, usize),
    ) -> Result<CompleteRatingFacts, rusqlite::Error> {
        self.read_complete_chunks(keys, write_generation, None, Some(&mut on_row))
    }

    fn read_complete_chunks(
        &self,
        keys: &[String],
        write_generation: u64,
        #[cfg(test)] mut after_chunk: Option<&mut dyn FnMut(usize)>,
        #[cfg(test)] mut on_row: Option<&mut dyn FnMut(usize, usize)>,
    ) -> Result<CompleteRatingFacts, rusqlite::Error> {
        let requested_keys = keys.iter().cloned().collect();
        let mut rated_values = HashMap::new();
        if keys.is_empty() {
            return Ok(CompleteRatingFacts {
                requested_keys,
                rated_values,
                write_generation,
            });
        }

        #[cfg(test)]
        let mut chunk_index = 0;
        for chunk in keys.chunks(500) {
            let placeholders = (0..chunk.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT path, stars FROM ratings WHERE path IN ({})",
                placeholders
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |row| {
                let path: String = row.get(0)?;
                let stars: i32 = row.get(1)?;
                Ok((path, stars.clamp(0, 5) as u8))
            })?;
            #[cfg(test)]
            let mut row_index = 0;
            for row in rows {
                let (path, stars) = row?;
                rated_values.insert(path, stars);
                #[cfg(test)]
                {
                    if let Some(hook) = on_row.as_mut() {
                        hook(chunk_index, row_index);
                    }
                    row_index += 1;
                }
            }
            drop(stmt);
            #[cfg(test)]
            {
                if let Some(hook) = after_chunk.as_mut() {
                    hook(chunk_index);
                }
                chunk_index += 1;
            }
        }
        Ok(CompleteRatingFacts {
            requested_keys,
            rated_values,
            write_generation,
        })
    }

    /// 互換 API。ユーザー操作として扱い、非ゼロ値には rated_at_ms を入れる。
    pub fn set(&self, key: &str, stars: u8) -> Result<(), rusqlite::Error> {
        self.set_user_rating(key, stars, None)
    }

    /// ユーザーが明示的にレーティングを設定する。非ゼロ値には現在時刻を入れる。
    pub fn set_user_rating(
        &self,
        key: &str,
        stars: u8,
        meta: Option<&RatingMeta>,
    ) -> Result<(), rusqlite::Error> {
        self.set_with_timestamp(key, stars, meta, Some(now_ms()))
    }

    /// Normalize only this ZIP entry, never the archive-wide migration marker
    /// or any other edit store. Reading the before-value and removing the old
    /// row belong to the same transaction as writing the canonical row.
    pub(crate) fn set_user_rating_canonical(
        &self,
        key: &str,
        legacy_key: Option<&str>,
        stars: u8,
        meta: &RatingMeta,
    ) -> Result<CanonicalRatingWrite, rusqlite::Error> {
        let stars = stars.min(5);
        let transaction = self.conn.unchecked_transaction()?;
        let read = |key: &str| -> Result<Option<u8>, rusqlite::Error> {
            transaction
                .query_row("SELECT stars FROM ratings WHERE path = ?1", [key], |row| {
                    row.get(0)
                })
                .optional()
        };
        let canonical = read(key)?;
        let legacy_key = legacy_key.filter(|legacy| *legacy != key);
        let legacy = legacy_key.map(read).transpose()?.flatten();
        let before = canonical.or(legacy).unwrap_or(0);
        let changed = before != stars;
        let legacy_removed = legacy.is_some();
        if !changed && !legacy_removed {
            return Ok(CanonicalRatingWrite {
                before,
                changed,
                legacy_removed,
            });
        }
        let _rating_write = RATING_WRITES.begin();
        if let Some(legacy_key) = legacy_key {
            transaction.execute("DELETE FROM ratings WHERE path = ?1", [legacy_key])?;
        }
        // Canonical rows already holding the requested nonzero value retain
        // their timestamp when only a redundant legacy row needed cleanup.
        if canonical != Some(stars) || stars == 0 {
            Self::set_with_timestamp_on(&transaction, key, stars, Some(meta), Some(now_ms()))?;
        }
        transaction.commit()?;
        Ok(CanonicalRatingWrite {
            before,
            changed,
            legacy_removed,
        })
    }

    /// Apply one user operation atomically. Undo/Redo and other multi-item
    /// boundaries must not expose a partially-applied group when a later row
    /// fails.
    pub fn set_user_ratings(
        &self,
        writes: &[(&str, u8, Option<&RatingMeta>)],
    ) -> Result<(), rusqlite::Error> {
        if writes.is_empty() {
            return Ok(());
        }
        let _rating_write = RATING_WRITES.begin();
        let transaction = self.conn.unchecked_transaction()?;
        let timestamp = now_ms();
        for &(key, stars, meta) in writes {
            Self::set_with_timestamp_on(&transaction, key, stars, meta, Some(timestamp))?;
        }
        transaction.commit()
    }

    /// XMP hydration など外部由来の取り込み。非ゼロ値でも rated_at_ms は NULL。
    pub fn set_imported_rating(
        &self,
        key: &str,
        stars: u8,
        meta: Option<&RatingMeta>,
    ) -> Result<(), rusqlite::Error> {
        self.set_with_timestamp(key, stars, meta, None)
    }

    fn set_with_timestamp(
        &self,
        key: &str,
        stars: u8,
        meta: Option<&RatingMeta>,
        rated_at_ms: Option<i64>,
    ) -> Result<(), rusqlite::Error> {
        let _rating_write = RATING_WRITES.begin();
        Self::set_with_timestamp_on(&self.conn, key, stars, meta, rated_at_ms)
    }

    fn set_with_timestamp_on(
        conn: &rusqlite::Connection,
        key: &str,
        stars: u8,
        meta: Option<&RatingMeta>,
        rated_at_ms: Option<i64>,
    ) -> Result<(), rusqlite::Error> {
        let stars = stars.min(5);
        if stars == 0 {
            conn.execute("DELETE FROM ratings WHERE path = ?1", [key])?;
            return Ok(());
        }

        let kind = meta.map(|m| m.kind.to_db());
        let source_path = meta.and_then(|m| m.source_path.as_deref());
        let entry_name = meta.and_then(|m| m.entry_name.as_deref());
        let page_num = meta.and_then(|m| m.page_num.map(i64::from));
        let dir_prefix = meta.and_then(|m| m.dir_prefix.as_deref());
        let archive_format = meta.and_then(|m| m.archive_format.as_deref());
        let zipdir_is_archive =
            meta.and_then(|m| m.zipdir_is_archive.map(|v| if v { 1_i64 } else { 0_i64 }));
        let zipdir_representative = meta.and_then(|m| m.zipdir_representative.as_deref());

        conn.execute(
            "INSERT INTO ratings (
                path, stars, rated_at_ms, source_path, kind, entry_name, page_num,
                dir_prefix, archive_format, zipdir_is_archive, zipdir_representative
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            ON CONFLICT(path) DO UPDATE SET
                stars = excluded.stars,
                rated_at_ms = excluded.rated_at_ms,
                source_path = excluded.source_path,
                kind = excluded.kind,
                entry_name = excluded.entry_name,
                page_num = excluded.page_num,
                dir_prefix = excluded.dir_prefix,
                archive_format = excluded.archive_format,
                zipdir_is_archive = excluded.zipdir_is_archive,
                zipdir_representative = excluded.zipdir_representative",
            rusqlite::params![
                key,
                stars as i64,
                rated_at_ms,
                source_path,
                kind,
                entry_name,
                page_num,
                dir_prefix,
                archive_format,
                zipdir_is_archive,
                zipdir_representative,
            ],
        )?;
        Ok(())
    }

    pub fn copy_entry_key(&self, from_key: &str, to_key: &str) -> Result<(), rusqlite::Error> {
        if from_key == to_key {
            return Ok(());
        }
        let _rating_write = RATING_WRITES.begin();
        let to_source_path = source_path_from_rating_key(to_key);
        self.conn.execute(
            "INSERT INTO ratings (
                path, stars, rated_at_ms, source_path, kind, entry_name, page_num,
                dir_prefix, archive_format, zipdir_is_archive, zipdir_representative
            )
            SELECT
                ?2, stars, rated_at_ms, COALESCE(?3, source_path), kind, entry_name, page_num,
                dir_prefix, archive_format, zipdir_is_archive, zipdir_representative
            FROM ratings WHERE path = ?1
            ON CONFLICT(path) DO UPDATE SET
                stars = excluded.stars,
                rated_at_ms = excluded.rated_at_ms,
                source_path = excluded.source_path,
                kind = excluded.kind,
                entry_name = excluded.entry_name,
                page_num = excluded.page_num,
                dir_prefix = excluded.dir_prefix,
                archive_format = excluded.archive_format,
                zipdir_is_archive = excluded.zipdir_is_archive,
                zipdir_representative = excluded.zipdir_representative",
            rusqlite::params![from_key, to_key, to_source_path],
        )?;
        Ok(())
    }

    pub fn move_entry_key(&self, from_key: &str, to_key: &str) -> Result<(), rusqlite::Error> {
        if from_key == to_key {
            return Ok(());
        }
        let _rating_write = RATING_WRITES.begin();
        self.copy_entry_key(from_key, to_key)?;
        self.conn
            .execute("DELETE FROM ratings WHERE path = ?1", [from_key])?;
        Ok(())
    }

    /// 指定★の行を一覧用に取得する。
    pub fn list_by_stars(&self, stars: u8) -> Result<Vec<RatingRow>, rusqlite::Error> {
        #[cfg(test)]
        count_reads_for_test(1);
        let stars = stars.clamp(1, 5);
        let mut stmt = self.conn.prepare(
            "SELECT path, stars, rated_at_ms, source_path, kind, entry_name, page_num,
                    dir_prefix, archive_format, zipdir_is_archive, zipdir_representative
             FROM ratings
             WHERE stars = ?1
             ORDER BY COALESCE(rated_at_ms, -1) DESC, path",
        )?;
        let rows = stmt.query_map([stars as i64], row_from_sql)?;
        rows.collect()
    }

    /// Agent listing uses a threshold, with deterministic rating/time/path order.
    pub(crate) fn list_at_least_stars(
        &self,
        stars: u8,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<RatingRow>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT path, stars, rated_at_ms, source_path, kind, entry_name, page_num,
                    dir_prefix, archive_format, zipdir_is_archive, zipdir_representative
             FROM ratings WHERE stars >= ?1
             ORDER BY stars DESC, COALESCE(rated_at_ms, -1) DESC, path",
        )?;
        let mut result = Vec::new();
        for row in stmt.query_map([stars.clamp(1, 5) as i64], row_from_sql)? {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                break;
            }
            result.push(row?);
        }
        Ok(result)
    }

    /// ★0〜★5 の件数。index 0 は未評価ではなく常に 0 (DB 行が無いため)。
    pub fn count_by_stars(&self) -> Result<[usize; 6], rusqlite::Error> {
        #[cfg(test)]
        count_reads_for_test(1);
        let mut out = [0usize; 6];
        let mut stmt = self
            .conn
            .prepare("SELECT stars, COUNT(*) FROM ratings GROUP BY stars")?;
        let rows = stmt.query_map([], |row| {
            let stars: i64 = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((stars, count))
        })?;
        for row in rows.flatten() {
            let (stars, count) = row;
            if (1..=5).contains(&stars) {
                out[stars as usize] = count.max(0) as usize;
            }
        }
        Ok(out)
    }

    /// 指定キーの 1 行を一覧復元用に取得する。
    pub fn row_for_key(&self, key: &str) -> Result<Option<RatingRow>, rusqlite::Error> {
        #[cfg(test)]
        count_reads_for_test(1);
        self.conn
            .query_row(
                "SELECT path, stars, rated_at_ms, source_path, kind, entry_name, page_num,
                        dir_prefix, archive_format, zipdir_is_archive, zipdir_representative
                 FROM ratings
                 WHERE path = ?1",
                [key],
                row_from_sql,
            )
            .optional()
    }

    /// 全レコードを削除 (リセット)。
    pub fn clear_all(&self) -> Result<usize, rusqlite::Error> {
        let _rating_write = RATING_WRITES.begin();
        self.conn.execute("DELETE FROM ratings", [])
    }

    /// 登録件数。
    pub fn count(&self) -> usize {
        #[cfg(test)]
        count_reads_for_test(1);
        self.conn
            .query_row("SELECT COUNT(*) FROM ratings", [], |row| row.get(0))
            .unwrap_or(0)
    }
}

fn row_from_sql(row: &rusqlite::Row<'_>) -> Result<RatingRow, rusqlite::Error> {
    let stars: i32 = row.get(1)?;
    let kind_raw: Option<i64> = row.get(4)?;
    let page_num_raw: Option<i64> = row.get(6)?;
    let zipdir_is_archive_raw: Option<i64> = row.get(9)?;
    Ok(RatingRow {
        key: row.get(0)?,
        stars: stars.clamp(0, 5) as u8,
        rated_at_ms: row.get(2)?,
        source_path: row.get(3)?,
        kind: kind_raw.and_then(RatingItemKind::from_db),
        entry_name: row.get(5)?,
        page_num: page_num_raw.and_then(|v| u32::try_from(v).ok()),
        dir_prefix: row.get(7)?,
        archive_format: row.get(8)?,
        zipdir_is_archive: zipdir_is_archive_raw.map(|v| v != 0),
        zipdir_representative: row.get(10)?,
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn source_path_from_rating_key(key: &str) -> Option<&str> {
    let source = key.split_once("::").map(|(left, _)| left).unwrap_or(key);
    (!source.is_empty()).then_some(source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    struct WriteBusyObserver {
        first_busy_at: Option<Instant>,
        first_busy_tx: Option<mpsc::Sender<Instant>>,
    }

    thread_local! {
        static WRITE_BUSY_OBSERVER: RefCell<Option<WriteBusyObserver>> = RefCell::new(None);
    }

    /// Test-only observer for SQLite's actual SQLITE_BUSY callback. It retains
    /// the same 750 ms deadline as RatingDb's production busy timeout.
    fn measured_busy_handler(_previous_calls: i32) -> bool {
        WRITE_BUSY_OBSERVER.with(|slot| {
            let mut slot = slot.borrow_mut();
            let observer = slot
                .as_mut()
                .expect("busy observer installed on writer thread");
            let first_busy = *observer.first_busy_at.get_or_insert_with(Instant::now);
            if let Some(tx) = observer.first_busy_tx.take() {
                let _ = tx.send(first_busy);
            }
            let remaining = Duration::from_millis(750).saturating_sub(first_busy.elapsed());
            if remaining.is_zero() {
                return false;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(1)));
            true
        })
    }

    fn db_with_schema(schema: &str) -> RatingDb {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(schema).unwrap();
        RatingDb::ensure_schema(&conn).unwrap();
        RatingDb { conn }
    }

    fn empty_db() -> RatingDb {
        db_with_schema("")
    }

    #[test]
    fn canonical_rating_clears_two_legacy_zip_entries_without_resurrection() {
        let db = empty_db();
        let meta = RatingMeta::new(RatingItemKind::ZipImage);
        db.set_user_rating("book.zip::legacy-A", 4, None).unwrap();
        db.set_user_rating("book.zip::legacy-B", 5, None).unwrap();
        let first = db
            .set_user_rating_canonical("book.zip::A", Some("book.zip::legacy-A"), 0, &meta)
            .unwrap();
        let second = db
            .set_user_rating_canonical("book.zip::B", Some("book.zip::legacy-B"), 0, &meta)
            .unwrap();
        assert_eq!((first.before, second.before), (4, 5));
        assert!(first.changed && first.legacy_removed && second.changed && second.legacy_removed);
        // The later normal ZIP-open migration can no longer resurrect either
        // value: there is no legacy row for it to copy to the canonical key.
        for key in [
            "book.zip::A",
            "book.zip::B",
            "book.zip::legacy-A",
            "book.zip::legacy-B",
        ] {
            assert_eq!(db.get(key), 0);
        }
        assert_eq!(
            db.conn
                .query_row("SELECT COUNT(*) FROM ratings", [], |row| row
                    .get::<_, usize>(0))
                .unwrap(),
            0
        );
        let repeated = db
            .set_user_rating_canonical("book.zip::A", Some("book.zip::legacy-A"), 0, &meta)
            .unwrap();
        assert!(!repeated.changed && !repeated.legacy_removed);
    }

    #[test]
    fn canonical_rating_prioritizes_new_value_and_same_value_preserves_timestamp() {
        let db = empty_db();
        let meta = RatingMeta::new(RatingItemKind::ZipImage);
        db.set_user_rating("canonical", 3, Some(&meta)).unwrap();
        db.conn
            .execute(
                "UPDATE ratings SET rated_at_ms = 1234 WHERE path = 'canonical'",
                [],
            )
            .unwrap();
        db.set_user_rating("legacy", 5, Some(&meta)).unwrap();
        let cleanup = db
            .set_user_rating_canonical("canonical", Some("legacy"), 3, &meta)
            .unwrap();
        assert_eq!(
            cleanup,
            CanonicalRatingWrite {
                before: 3,
                changed: false,
                legacy_removed: true
            }
        );
        let repeated = db
            .set_user_rating_canonical("canonical", Some("legacy"), 3, &meta)
            .unwrap();
        assert!(!repeated.changed && !repeated.legacy_removed);
        let row = db.list_by_stars(3).unwrap().pop().unwrap();
        assert_eq!(row.rated_at_ms, Some(1234));
        assert_eq!(db.get("legacy"), 0);
    }

    #[test]
    fn canonical_rating_rolls_back_legacy_deletion_when_new_write_fails() {
        let db = empty_db();
        let meta = RatingMeta::new(RatingItemKind::ZipImage);
        db.set_user_rating("legacy", 4, None).unwrap();
        db.conn.execute_batch("CREATE TRIGGER reject_canonical BEFORE INSERT ON ratings WHEN NEW.path = 'canonical' BEGIN SELECT RAISE(FAIL, 'rejected'); END;").unwrap();
        assert!(
            db.set_user_rating_canonical("canonical", Some("legacy"), 2, &meta)
                .is_err()
        );
        assert_eq!(db.get("legacy"), 4);
        assert_eq!(db.get("canonical"), 0);
    }

    #[test]
    fn complete_facts_cover_chunk_boundaries_and_only_requested_keys() {
        for count in [0, 1, 500, 501, 1001] {
            let db = empty_db();
            let keys: Vec<String> = (0..count)
                .map(|index| format!("image-{index:04}"))
                .collect();
            let writes: Vec<_> = keys
                .iter()
                .enumerate()
                .map(|(index, key)| (key.as_str(), (index % 6) as u8, None))
                .collect();
            db.set_user_ratings(&writes).unwrap();

            let facts = db.get_many_complete(&keys, 123).unwrap();
            assert_eq!(facts.requested_keys.len(), count);
            assert_eq!(facts.write_generation(), 123);
            let display_cache: HashMap<_, _> = facts.iter_requested_ratings().collect();
            assert_eq!(display_cache.len(), count);
            for (index, key) in keys.iter().enumerate() {
                assert_eq!(
                    facts.key_for_requested(key),
                    crate::rating_sort::RatingSortKey::supported((index % 6) as u8).unwrap(),
                );
                assert_eq!(display_cache.get(key.as_str()), Some(&((index % 6) as u8)));
            }
            assert_eq!(
                display_cache.values().filter(|&&stars| stars > 0).count(),
                count - (count + 5) / 6
            );
        }
    }

    #[test]
    #[should_panic(expected = "rating sort key was not requested")]
    fn complete_facts_reject_unrequested_ratable_key() {
        let facts = empty_db().get_many_complete(&["known".into()], 0).unwrap();
        let _ = facts.key_for_requested("outside");
    }

    #[test]
    fn complete_facts_deduplicate_requested_keys_across_chunks() {
        let db = empty_db();
        db.set("same", 4).unwrap();
        let mut keys: Vec<String> = (0..500).map(|index| format!("missing-{index}")).collect();
        keys.extend([
            "same".to_string(),
            "missing-0".to_string(),
            "same".to_string(),
        ]);

        let facts = db.get_many_complete(&keys, 9).unwrap();
        assert_eq!(facts.requested_keys.len(), 501);
        let display_cache: HashMap<_, _> = facts.iter_requested_ratings().collect();
        assert_eq!(display_cache.len(), 501);
        assert_eq!(display_cache.get("same"), Some(&4));
        assert_eq!(display_cache.get("missing-0"), Some(&0));
        assert_eq!(
            facts.key_for_requested("same"),
            crate::rating_sort::RatingSortKey::supported(4).unwrap(),
        );
        assert_eq!(
            facts.key_for_requested("missing-0"),
            crate::rating_sort::RatingSortKey::supported(0).unwrap(),
        );
    }

    #[test]
    fn complete_facts_propagate_prepare_and_row_errors() {
        let db = empty_db();
        db.conn.execute_batch("DROP TABLE ratings").unwrap();
        assert!(db.get_many_complete(&["a".into()], 0).is_err());

        let db = empty_db();
        db.conn
            .execute(
                "INSERT INTO ratings (path, stars) VALUES ('bad', X'01')",
                [],
            )
            .unwrap();
        assert!(db.get_many_complete(&["bad".into()], 0).is_err());
    }

    #[test]
    fn complete_facts_reject_a_later_chunk_failure() {
        let db = empty_db();
        let keys: Vec<String> = (0..501).map(|index| format!("item-{index}")).collect();
        db.set("item-0", 3).unwrap();
        assert!(
            db.get_many_complete_with_hook(&keys, 0, |chunk_index| {
                if chunk_index == 0 {
                    db.conn.execute_batch("DROP TABLE ratings").unwrap();
                }
            })
            .is_err(),
        );
    }

    #[test]
    fn complete_facts_allow_a_write_between_chunks() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("rating.db");
        let reader = RatingDb::open_at(&path).unwrap();
        let writer = RatingDb::open_at(&path).unwrap();
        reader
            .set_user_ratings(&[("first", 1, None), ("last", 1, None)])
            .unwrap();
        let mut keys: Vec<String> = (0..501).map(|index| format!("missing-{index}")).collect();
        keys[0] = "first".to_string();
        keys[500] = "last".to_string();

        let facts = reader
            .get_many_complete_with_hook(&keys, 77, |chunk_index| {
                if chunk_index == 0 {
                    writer
                        .set_user_ratings(&[("first", 5, None), ("last", 5, None)])
                        .unwrap();
                }
            })
            .unwrap();
        assert_eq!(facts.write_generation(), 77);
        assert_eq!(
            facts.key_for_requested("first"),
            crate::rating_sort::RatingSortKey::supported(1).unwrap(),
        );
        assert_eq!(
            facts.key_for_requested("last"),
            crate::rating_sort::RatingSortKey::supported(5).unwrap(),
        );
        assert_eq!(reader.get("first"), 5);
        assert_eq!(reader.get("last"), 5);
    }

    /// Run with --ignored --nocapture. The regular suite must not have a
    /// scheduling-sensitive threshold; report this measurement to design.
    #[test]
    #[ignore]
    fn measure_rating_write_wait_during_50000_key_read() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("rating.db");
        let reader = RatingDb::open_at(&path).unwrap();
        let writer = RatingDb::open_at(&path).unwrap();
        let journal_mode: String = reader
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal_mode, "delete");
        let keys: Vec<String> = (0..50_000)
            .map(|index| format!("image-{index:05}"))
            .collect();
        let writes: Vec<_> = keys.iter().map(|key| (key.as_str(), 3, None)).collect();
        reader.set_user_ratings(&writes).unwrap();

        let plain_start = Instant::now();
        let plain_facts = reader.get_many_complete(&keys, 0).unwrap();
        let plain_elapsed = plain_start.elapsed();
        assert_eq!(plain_facts.requested_keys.len(), 50_000);

        let (start_tx, start_rx) = mpsc::channel();
        let (busy_tx, busy_rx) = mpsc::channel();
        let writer_thread = std::thread::spawn(move || {
            WRITE_BUSY_OBSERVER.with(|slot| {
                *slot.borrow_mut() = Some(WriteBusyObserver {
                    first_busy_at: None,
                    first_busy_tx: Some(busy_tx),
                });
            });
            writer
                .conn
                .busy_handler(Some(measured_busy_handler))
                .unwrap();
            start_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let start = Instant::now();
            let result = writer.set_user_ratings(&[("concurrent-user-write", 4, None)]);
            WRITE_BUSY_OBSERVER.with(|slot| {
                slot.borrow_mut().take();
            });
            (Instant::now(), start.elapsed(), result)
        });

        let mut first_busy = None;
        let concurrent_start = Instant::now();
        let facts = reader
            .get_many_complete_with_row_hook(&keys, 0, |chunk_index, row_index| {
                if chunk_index == 0 && row_index == 0 {
                    start_tx.send(()).unwrap();
                    // This callback fires only after SQLite has really hit the
                    // read cursor's lock. Keep that cursor open until then.
                    first_busy = Some(busy_rx.recv_timeout(Duration::from_secs(5)).unwrap());
                }
            })
            .unwrap();
        let concurrent_elapsed = concurrent_start.elapsed();
        let (write_end, write_elapsed, write_result) = writer_thread.join().unwrap();
        write_result.unwrap();
        assert_eq!(facts.requested_keys.len(), 50_000);
        let blocked_elapsed = write_end.duration_since(first_busy.unwrap());
        eprintln!(
            "rating 50000-key plain read: {:.3} ms; writer commit blocked: {:.3} ms; full write API: {:.3} ms; concurrent read: {:.3} ms",
            plain_elapsed.as_secs_f64() * 1000.0,
            blocked_elapsed.as_secs_f64() * 1000.0,
            write_elapsed.as_secs_f64() * 1000.0,
            concurrent_elapsed.as_secs_f64() * 1000.0,
        );
    }

    #[test]
    fn set_get_clear() {
        let db = empty_db();

        assert_eq!(db.get("a.jpg"), 0);
        db.set("a.jpg", 3).unwrap();
        assert_eq!(db.get("a.jpg"), 3);
        db.set("a.jpg", 5).unwrap();
        assert_eq!(db.get("a.jpg"), 5);
        db.set("a.jpg", 0).unwrap();
        assert_eq!(db.get("a.jpg"), 0);
    }

    #[test]
    fn clamp_to_5() {
        let db = empty_db();
        db.set("x", 99).unwrap();
        assert_eq!(db.get("x"), 5);
    }

    #[test]
    fn migrates_old_schema() {
        let db = db_with_schema(
            "CREATE TABLE ratings (
                path TEXT PRIMARY KEY,
                stars INTEGER NOT NULL
            );",
        );
        db.set("x", 4).unwrap();
        let row = db.row_for_key("x").unwrap().unwrap();
        assert_eq!(row.stars, 4);
        assert!(row.rated_at_ms.is_some());
    }

    #[test]
    fn user_rating_sets_time_and_meta() {
        let db = empty_db();
        let mut meta =
            RatingMeta::new(RatingItemKind::ZipImage).with_source_path(r"C:\Books\a.zip");
        meta.entry_name = Some("Dir/Page.JPG".to_string());

        db.set_user_rating("c:/books/a.zip::dir/page.jpg", 4, Some(&meta))
            .unwrap();

        let row = db
            .row_for_key("c:/books/a.zip::dir/page.jpg")
            .unwrap()
            .unwrap();
        assert_eq!(row.stars, 4);
        assert!(row.rated_at_ms.is_some());
        assert_eq!(row.kind, Some(RatingItemKind::ZipImage));
        assert_eq!(row.source_path.as_deref(), Some(r"C:\Books\a.zip"));
        assert_eq!(row.entry_name.as_deref(), Some("Dir/Page.JPG"));
    }

    #[test]
    fn imported_rating_leaves_time_null() {
        let db = empty_db();
        let meta = RatingMeta::new(RatingItemKind::Image).with_source_path(r"C:\img\a.jpg");

        db.set_imported_rating("c:/img/a.jpg", 3, Some(&meta))
            .unwrap();

        let row = db.row_for_key("c:/img/a.jpg").unwrap().unwrap();
        assert_eq!(row.stars, 3);
        assert_eq!(row.rated_at_ms, None);
        assert_eq!(row.kind, Some(RatingItemKind::Image));
    }

    #[test]
    fn user_rating_batch_rolls_back_all_rows_when_one_write_fails() {
        let db = empty_db();
        db.set_user_rating("a.jpg", 1, None).unwrap();
        db.conn
            .execute_batch(
                "CREATE TRIGGER reject_rating_insert
                 BEFORE INSERT ON ratings
                 WHEN NEW.path = 'fail.jpg'
                 BEGIN
                     SELECT RAISE(ABORT, 'injected batch failure');
                 END;",
            )
            .unwrap();

        let error = db
            .set_user_ratings(&[("a.jpg", 4, None), ("fail.jpg", 5, None)])
            .expect_err("the second row must abort the transaction");

        assert!(error.to_string().contains("injected batch failure"));
        assert_eq!(db.get("a.jpg"), 1, "the first update must roll back");
        assert_eq!(db.get("fail.jpg"), 0);
    }

    #[test]
    fn list_counts_and_copy_move_carry_metadata() {
        let db = empty_db();
        let mut meta = RatingMeta::new(RatingItemKind::PdfPage).with_source_path(r"C:\Books\a.pdf");
        meta.page_num = Some(12);
        db.set_user_rating("c:/books/a.pdf::page_12", 5, Some(&meta))
            .unwrap();

        let counts = db.count_by_stars().unwrap();
        assert_eq!(counts[5], 1);
        assert_eq!(db.list_by_stars(5).unwrap().len(), 1);

        db.copy_entry_key("c:/books/a.pdf::page_12", "c:/books/b.pdf::page_12")
            .unwrap();
        let copied = db.row_for_key("c:/books/b.pdf::page_12").unwrap().unwrap();
        assert_eq!(copied.kind, Some(RatingItemKind::PdfPage));
        assert_eq!(copied.page_num, Some(12));
        assert_eq!(copied.source_path.as_deref(), Some("c:/books/b.pdf"));
        assert!(copied.rated_at_ms.is_some());

        db.move_entry_key("c:/books/b.pdf::page_12", "c:/books/c.pdf::page_12")
            .unwrap();
        assert!(db.row_for_key("c:/books/b.pdf::page_12").unwrap().is_none());
        let moved = db.row_for_key("c:/books/c.pdf::page_12").unwrap().unwrap();
        assert_eq!(moved.kind, Some(RatingItemKind::PdfPage));
        assert_eq!(moved.page_num, Some(12));
        assert_eq!(moved.source_path.as_deref(), Some("c:/books/c.pdf"));
    }
}
