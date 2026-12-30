//! 動画音量ノーマライズの per-file 測定値キャッシュ。
//!
//! `%APPDATA%/mimageviewer/audio_normalize.db` に integrated LUFS / true peak / 算出ゲインを
//! 音声 stream 単位で保存する。同じ動画を再オープンしたとき、グローバルノーマライズが
//! 有効ならスキャンを省略して即時適用するため。
//!
//! ## 主キー
//! 新規保存先 `audio_normalize_track` は
//! `(path_lower, file_size, mtime_ms, target_lufs_milli, stream_index)` の 5 列複合。
//! 旧 `audio_normalize` の 4 列主キーは維持し、既定トラックの互換読みだけに使う。
//! `audio_normalize_range` は同じ 5 列主キーで LRA と復号音声長を保持する。
//! 基礎の測定行と `scanned_at` が同じ場合だけ組にして返す。
//! - `path_lower`: パス正規化 (大小文字統一 + スラッシュ統一、`adjustment_db::normalize_path` 流用)
//! - `file_size` + `mtime_ms`: 内容変化の検出 (mtime はミリ秒精度、同一秒更新の取りこぼし対策)
//! - `target_lufs_milli`: 整数 (例 -14000 = -14.000 LUFS)。float equality を避けるため整数化
//!
//! ## ON/OFF 状態は保存しない
//! 「グローバル ON/OFF」は `Settings::audio_normalize_enabled`、本 DB は測定値だけを持つ。
//! 動画再オープン時、Norm ON なら開いたトラックの lookup 完了まで pump が raw frame を保持する。
//! 未測定なら scan 条件を評価してから unity gain に解決する。

use rusqlite::OptionalExtension;
use std::path::{Path, PathBuf};

use crate::video::normalize_types::{NormalizeMeasurement, NormalizeRange, NormalizeResult};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CachedNormalizeResult {
    pub result: NormalizeResult,
    pub range: Option<NormalizeRange>,
    pub scanned_at: i64,
    legacy: bool,
}

#[cfg(all(test, windows))]
impl CachedNormalizeResult {
    pub(crate) fn without_range_for_test(result: NormalizeResult) -> Self {
        Self {
            result,
            range: None,
            scanned_at: 1,
            legacy: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NormalizeDbKey {
    path_lower: String,
    file_size: u64,
    mtime_ms: u64,
    target_lufs_milli: i32,
    stream_index: usize,
}

impl NormalizeDbKey {
    pub(crate) fn for_path(
        path: &Path,
        target_lufs_milli: i32,
        stream_index: usize,
    ) -> Option<Self> {
        let (path_lower, file_size, mtime_ms) = file_key(path)?;
        Some(Self {
            path_lower,
            file_size,
            mtime_ms,
            target_lufs_milli,
            stream_index,
        })
    }
}

/// 音量ノーマライズ測定値 DB。
pub struct AudioNormalizeDb {
    conn: rusqlite::Connection,
}

impl AudioNormalizeDb {
    /// 既定のユーザー DB を開く (なければ作成)。`%APPDATA%/mimageviewer/audio_normalize.db`。
    pub fn open() -> Result<Self, rusqlite::Error> {
        Self::open_at(&Self::db_path())
    }

    /// 指定パスで DB を開く。テスト / 一時 DB 用。
    pub fn open_at(path: &Path) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = rusqlite::Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS audio_normalize (
                path_lower         TEXT    NOT NULL,
                file_size          INTEGER NOT NULL,
                mtime_ms           INTEGER NOT NULL,
                target_lufs_milli  INTEGER NOT NULL,
                gain_db            REAL    NOT NULL,
                integrated_lufs    REAL    NOT NULL,
                true_peak_db       REAL    NOT NULL,
                scanned_at         INTEGER NOT NULL,
                PRIMARY KEY (path_lower, file_size, mtime_ms, target_lufs_milli)
            );
             CREATE TABLE IF NOT EXISTS audio_normalize_track (
                path_lower         TEXT    NOT NULL,
                file_size          INTEGER NOT NULL,
                mtime_ms           INTEGER NOT NULL,
                target_lufs_milli  INTEGER NOT NULL,
                stream_index       INTEGER NOT NULL,
                gain_db            REAL    NOT NULL,
                integrated_lufs    REAL    NOT NULL,
                true_peak_db       REAL    NOT NULL,
                scanned_at         INTEGER NOT NULL,
                PRIMARY KEY (path_lower, file_size, mtime_ms, target_lufs_milli, stream_index)
            );
             CREATE TABLE IF NOT EXISTS audio_normalize_range (
                path_lower         TEXT    NOT NULL,
                file_size          INTEGER NOT NULL,
                mtime_ms           INTEGER NOT NULL,
                target_lufs_milli  INTEGER NOT NULL,
                stream_index       INTEGER NOT NULL,
                scanned_at         INTEGER NOT NULL,
                lra_lu             REAL    NOT NULL,
                audio_duration_secs REAL   NOT NULL,
                PRIMARY KEY (path_lower, file_size, mtime_ms, target_lufs_milli, stream_index)
            )",
        )?;
        Ok(Self { conn })
    }

    /// Remote generation / App lookup workers use their own read-only connection.
    pub(crate) fn open_read_only_at(path: &Path) -> rusqlite::Result<Self> {
        let conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        Ok(Self { conn })
    }

    pub(crate) fn db_path() -> PathBuf {
        crate::data_dir::get().join("audio_normalize.db")
    }

    /// 指定 stream の測定値を引く。旧版の行は open 時の既定 stream だけに適用する。
    pub fn lookup(
        &self,
        path: &Path,
        target_lufs_milli: i32,
        stream_index: usize,
        default_stream_index: Option<usize>,
    ) -> Option<CachedNormalizeResult> {
        self.lookup_checked(path, target_lufs_milli, stream_index, default_stream_index)
            .ok()
            .flatten()
    }

    pub(crate) fn lookup_checked(
        &self,
        path: &Path,
        target_lufs_milli: i32,
        stream_index: usize,
        default_stream_index: Option<usize>,
    ) -> Result<Option<CachedNormalizeResult>, String> {
        let key = NormalizeDbKey::for_path(path, target_lufs_milli, stream_index)
            .ok_or_else(|| format!("Norm source metadata unavailable: {}", path.display()))?;
        self.lookup_key(&key, default_stream_index)
            .map_err(|error| error.to_string())
    }

    fn has_table(&self, table: &str) -> rusqlite::Result<bool> {
        self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |row| row.get(0),
        )
    }

    pub(crate) fn lookup_key(
        &self,
        key: &NormalizeDbKey,
        default_stream_index: Option<usize>,
    ) -> rusqlite::Result<Option<CachedNormalizeResult>> {
        let read = |row: &rusqlite::Row<'_>| {
            Ok(CachedNormalizeResult {
                result: NormalizeResult {
                    gain_db: row.get::<_, f64>(0)? as f32,
                    integrated_lufs: row.get::<_, f64>(1)? as f32,
                    true_peak_db: row.get::<_, f64>(2)? as f32,
                    target_lufs_milli: key.target_lufs_milli,
                },
                scanned_at: row.get(3)?,
                range: None,
                legacy: false,
            })
        };
        let mut found = if self.has_table("audio_normalize_track")? {
            self.conn.prepare_cached(
                "SELECT gain_db, integrated_lufs, true_peak_db, scanned_at FROM audio_normalize_track
                 WHERE path_lower = ?1 AND file_size = ?2 AND mtime_ms = ?3
                   AND target_lufs_milli = ?4 AND stream_index = ?5",
            )?.query_row(rusqlite::params![key.path_lower, key.file_size as i64,
                key.mtime_ms as i64, key.target_lufs_milli, key.stream_index as i64], read)
                .optional()?
        } else {
            None
        };
        if found.is_none() && default_stream_index == Some(key.stream_index) {
            found = self
                .conn
                .query_row(
                    "SELECT gain_db, integrated_lufs, true_peak_db, scanned_at FROM audio_normalize
                 WHERE path_lower = ?1 AND file_size = ?2 AND mtime_ms = ?3
                   AND target_lufs_milli = ?4",
                    rusqlite::params![
                        key.path_lower,
                        key.file_size as i64,
                        key.mtime_ms as i64,
                        key.target_lufs_milli
                    ],
                    read,
                )
                .optional()?;
            if let Some(base) = found.as_mut() {
                base.legacy = true;
            }
        }
        if let Some(base) = found.as_mut() {
            // Old read-only databases have no range table.
            if self.has_table("audio_normalize_range")? {
                base.range = self
                    .conn
                    .query_row(
                        "SELECT lra_lu, audio_duration_secs FROM audio_normalize_range
                     WHERE path_lower = ?1 AND file_size = ?2 AND mtime_ms = ?3
                       AND target_lufs_milli = ?4 AND stream_index = ?5 AND scanned_at = ?6",
                        rusqlite::params![
                            key.path_lower,
                            key.file_size as i64,
                            key.mtime_ms as i64,
                            key.target_lufs_milli,
                            key.stream_index as i64,
                            base.scanned_at
                        ],
                        |row| {
                            Ok(NormalizeRange {
                                lra_lu: row.get::<_, f64>(0)?,
                                audio_duration_secs: row.get(1)?,
                            })
                        },
                    )
                    .optional()?
                    .filter(|range| {
                        range.lra_lu.is_finite() && range.audio_duration_secs.is_finite()
                    });
            }
        }
        Ok(found)
    }

    /// Write the base and its range atomically. Return the saved base timestamp.
    pub fn upsert(
        &self,
        path: &Path,
        stream_index: usize,
        measurement: &NormalizeMeasurement,
    ) -> Result<Option<i64>, rusqlite::Error> {
        let result = measurement.result;
        let Some(key) = NormalizeDbKey::for_path(path, result.target_lufs_milli, stream_index)
        else {
            return Ok(None);
        };
        let scanned_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO audio_normalize_track
                (path_lower, file_size, mtime_ms, target_lufs_milli, stream_index,
                 gain_db, integrated_lufs, true_peak_db, scanned_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (path_lower, file_size, mtime_ms, target_lufs_milli, stream_index)
             DO UPDATE SET
                gain_db = ?6,
                integrated_lufs = ?7,
                true_peak_db = ?8,
                scanned_at = ?9",
            rusqlite::params![
                key.path_lower,
                key.file_size as i64,
                key.mtime_ms as i64,
                key.target_lufs_milli,
                key.stream_index as i64,
                result.gain_db as f64,
                result.integrated_lufs as f64,
                result.true_peak_db as f64,
                scanned_at,
            ],
        )?;
        tx.execute(
            "DELETE FROM audio_normalize_range WHERE path_lower = ?1 AND file_size = ?2
             AND mtime_ms = ?3 AND target_lufs_milli = ?4 AND stream_index = ?5",
            rusqlite::params![
                key.path_lower,
                key.file_size as i64,
                key.mtime_ms as i64,
                key.target_lufs_milli,
                key.stream_index as i64
            ],
        )?;
        if let Some(range) = measurement.range {
            tx.execute(
                "INSERT INTO audio_normalize_range
                 (path_lower, file_size, mtime_ms, target_lufs_milli, stream_index,
                  scanned_at, lra_lu, audio_duration_secs)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![
                    key.path_lower,
                    key.file_size as i64,
                    key.mtime_ms as i64,
                    key.target_lufs_milli,
                    key.stream_index as i64,
                    scanned_at,
                    range.lra_lu,
                    range.audio_duration_secs
                ],
            )?;
        }
        tx.commit()?;
        Ok(Some(scanned_at))
    }

    /// A legacy default-track base may be superseded by a track row during the scan.
    /// Both the selected base and its timestamp must still match in this one statement.
    pub(crate) fn store_range_if_current(
        &self,
        key: &NormalizeDbKey,
        base: CachedNormalizeResult,
        range: NormalizeRange,
    ) -> rusqlite::Result<bool> {
        let changed = self.conn.execute(
            "INSERT INTO audio_normalize_range
             (path_lower, file_size, mtime_ms, target_lufs_milli, stream_index,
              scanned_at, lra_lu, audio_duration_secs)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8
             WHERE (NOT ?9 AND EXISTS (
                 SELECT 1 FROM audio_normalize_track
                 WHERE path_lower = ?1 AND file_size = ?2 AND mtime_ms = ?3
                   AND target_lufs_milli = ?4 AND stream_index = ?5 AND scanned_at = ?6
             )) OR (?9 AND NOT EXISTS (
                 SELECT 1 FROM audio_normalize_track
                 WHERE path_lower = ?1 AND file_size = ?2 AND mtime_ms = ?3
                   AND target_lufs_milli = ?4 AND stream_index = ?5
             ) AND EXISTS (
                 SELECT 1 FROM audio_normalize
                 WHERE path_lower = ?1 AND file_size = ?2 AND mtime_ms = ?3
                   AND target_lufs_milli = ?4 AND scanned_at = ?6
             ))
             ON CONFLICT (path_lower, file_size, mtime_ms, target_lufs_milli, stream_index)
             DO UPDATE SET scanned_at = excluded.scanned_at, lra_lu = excluded.lra_lu,
                           audio_duration_secs = excluded.audio_duration_secs",
            rusqlite::params![
                key.path_lower,
                key.file_size as i64,
                key.mtime_ms as i64,
                key.target_lufs_milli,
                key.stream_index as i64,
                base.scanned_at,
                range.lra_lu,
                range.audio_duration_secs,
                base.legacy
            ],
        )?;
        Ok(changed != 0)
    }

    /// Forget measurements after a worker changes a file's path or contents.
    /// Stat-derived keys alone cannot distinguish equal-size, equal-mtime swaps.
    pub(crate) fn clear_for(&self, path: &Path) -> rusqlite::Result<()> {
        let key = crate::adjustment_db::normalize_path(path);
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM audio_normalize WHERE path_lower = ?1", [&key])?;
        tx.execute(
            "DELETE FROM audio_normalize_track WHERE path_lower = ?1",
            [&key],
        )?;
        tx.execute(
            "DELETE FROM audio_normalize_range WHERE path_lower = ?1",
            [&key],
        )?;
        tx.commit()
    }

    /// 全レコードを削除 (リセット用)。
    pub fn clear_all(&self) -> Result<usize, rusqlite::Error> {
        let tx = self.conn.unchecked_transaction()?;
        let count = tx.execute("DELETE FROM audio_normalize", [])?
            + tx.execute("DELETE FROM audio_normalize_track", [])?;
        tx.execute("DELETE FROM audio_normalize_range", [])?;
        tx.commit()?;
        Ok(count)
    }

    /// 登録件数 (UI 表示用)。
    pub fn count(&self) -> usize {
        self.conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM audio_normalize)
                        + (SELECT COUNT(*) FROM audio_normalize_track)",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0)
    }
}

/// ファイル単位の DB キー (path_lower, file_size, mtime_ms) を取得する。
/// ファイルが存在しない / metadata 取得失敗で None。
fn file_key(path: &Path) -> Option<(String, u64, u64)> {
    let path_lower = crate::adjustment_db::normalize_path(path);
    let meta = std::fs::metadata(path).ok()?;
    let file_size = meta.len();
    let mtime_ms = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    Some((path_lower, file_size, mtime_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_result(target_milli: i32) -> NormalizeResult {
        NormalizeResult {
            gain_db: -5.14,
            integrated_lufs: -8.86,
            true_peak_db: -0.42,
            target_lufs_milli: target_milli,
        }
    }

    /// テスト用に temp 内 DB を開く (実ユーザー DB を触らない、Codex P3 反映)。
    fn temp_db() -> (AudioNormalizeDb, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = AudioNormalizeDb::open_at(&dir.path().join("test.db")).expect("open_at");
        (db, dir)
    }

    fn norm_range_1377_range() -> NormalizeRange {
        NormalizeRange {
            lra_lu: 12.5,
            audio_duration_secs: 63.125,
        }
    }

    fn norm_range_1377_measurement() -> NormalizeMeasurement {
        NormalizeMeasurement {
            result: sample_result(-14000),
            range: Some(norm_range_1377_range()),
        }
    }

    #[test]
    fn norm_boost_1377_range_db_preserves_metadata_precision() {
        let (db, dir) = temp_db();
        let path = dir.path().join("range.wav");
        std::fs::write(&path, b"audio").unwrap();
        let mut measured = norm_range_1377_measurement();
        for lra_lu in [5.050, 5.051] {
            measured.range.as_mut().unwrap().lra_lu = lra_lu;
            db.upsert(&path, 1, &measured).unwrap();
            assert_eq!(
                db.lookup(&path, -14000, 1, Some(1)).unwrap().range,
                measured.range
            );
        }
    }

    #[test]
    fn norm_range_1377_roundtrip_and_range_replacement() {
        let (db, dir) = temp_db();
        let path = dir.path().join("range.wav");
        std::fs::write(&path, b"audio").unwrap();
        let measured = norm_range_1377_measurement();
        let scanned_at = db.upsert(&path, 1, &measured).unwrap().unwrap();
        let cached = db.lookup(&path, -14000, 1, Some(1)).unwrap();
        assert_eq!(cached.result, measured.result);
        assert_eq!(cached.range, measured.range);
        assert_eq!(cached.scanned_at, scanned_at);
        db.conn
            .execute(
                "UPDATE audio_normalize_range SET scanned_at = scanned_at - 1",
                [],
            )
            .unwrap();
        assert_eq!(db.lookup(&path, -14000, 1, Some(1)).unwrap().range, None);
        db.upsert(
            &path,
            1,
            &NormalizeMeasurement::without_range(measured.result),
        )
        .unwrap();
        let count: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM audio_normalize_range", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
        assert_eq!(db.count(), 1);
    }

    #[test]
    fn norm_range_1377_legacy_database_read_only_and_writable() {
        let (db, dir) = temp_db();
        let path = dir.path().join("range.wav");
        let db_path = dir.path().join("test.db");
        std::fs::write(&path, b"audio").unwrap();
        let measured = norm_range_1377_measurement();
        db.upsert(&path, 1, &measured).unwrap();
        db.conn
            .execute("DROP TABLE audio_normalize_range", [])
            .unwrap();
        drop(db);
        let old = AudioNormalizeDb::open_read_only_at(&db_path).unwrap();
        assert_eq!(
            old.lookup_checked(&path, -14000, 1, Some(1))
                .unwrap()
                .unwrap()
                .range,
            None
        );
        assert!(!old.has_table("audio_normalize_range").unwrap());
        drop(old);
        let writable = AudioNormalizeDb::open_at(&db_path).unwrap();
        assert!(writable.has_table("audio_normalize_range").unwrap());
        assert_eq!(
            writable.lookup(&path, -14000, 1, Some(1)).unwrap().range,
            None
        );
        writable.upsert(&path, 1, &measured).unwrap();
        assert_eq!(
            writable.lookup(&path, -14000, 1, Some(1)).unwrap().range,
            measured.range
        );
    }

    #[test]
    fn norm_range_1377_conditional_save_and_clear_both_paths() {
        let (db, dir) = temp_db();
        let path = dir.path().join("first.wav");
        let sibling = dir.path().join("second.wav");
        for source in [&path, &sibling] {
            std::fs::write(source, b"audio").unwrap();
            db.upsert(source, 1, &norm_range_1377_measurement())
                .unwrap();
        }
        let worker = AudioNormalizeDb::open_at(&dir.path().join("test.db")).unwrap();
        let key = NormalizeDbKey::for_path(&path, -14000, 1).unwrap();
        let old = worker.lookup_key(&key, Some(1)).unwrap().unwrap();
        db.conn.execute("UPDATE audio_normalize_track SET scanned_at = scanned_at + 1 WHERE path_lower = ?1", [&key.path_lower]).unwrap();
        assert!(
            !worker
                .store_range_if_current(&key, old, norm_range_1377_range())
                .unwrap()
        );
        let new = worker.lookup_key(&key, Some(1)).unwrap().unwrap();
        assert!(
            worker
                .store_range_if_current(&key, new, norm_range_1377_range())
                .unwrap()
        );
        assert_eq!(
            worker.lookup_key(&key, Some(1)).unwrap().unwrap().range,
            Some(norm_range_1377_range())
        );
        db.clear_for(&path).unwrap();
        assert!(
            !worker
                .store_range_if_current(&key, new, norm_range_1377_range())
                .unwrap()
        );
        assert!(worker.lookup_key(&key, Some(1)).unwrap().is_none());
        assert_eq!(
            db.lookup(&sibling, -14000, 1, Some(1)).unwrap().range,
            Some(norm_range_1377_range())
        );
        let range_count = || {
            db.conn
                .query_row("SELECT COUNT(*) FROM audio_normalize_range", [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap()
        };
        assert_eq!(range_count(), 1);
        let sibling_key = NormalizeDbKey::for_path(&sibling, -14000, 1).unwrap();
        let sibling_base = worker.lookup_key(&sibling_key, Some(1)).unwrap().unwrap();
        assert_eq!(db.clear_all().unwrap(), 1);
        assert!(
            !worker
                .store_range_if_current(&sibling_key, sibling_base, norm_range_1377_range())
                .unwrap()
        );
        assert_eq!(range_count(), 0);
        assert_eq!(db.count(), 0);
    }

    #[test]
    fn norm_range_1377_legacy_default_base_can_be_filled_but_track_supersedes_it() {
        let (db, dir) = temp_db();
        let path = dir.path().join("legacy.wav");
        std::fs::write(&path, b"audio").unwrap();
        let key = NormalizeDbKey::for_path(&path, -14000, 1).unwrap();
        db.conn
            .execute(
                "INSERT INTO audio_normalize VALUES (?1, ?2, ?3, -14000, 1.0, -15.0, -2.0, 1)",
                rusqlite::params![key.path_lower, key.file_size as i64, key.mtime_ms as i64],
            )
            .unwrap();
        db.conn
            .execute_batch("DROP TABLE audio_normalize_track; DROP TABLE audio_normalize_range;")
            .unwrap();
        let read = AudioNormalizeDb::open_read_only_at(&dir.path().join("test.db")).unwrap();
        assert_eq!(
            read.lookup_checked(&path, -14000, 1, Some(1))
                .unwrap()
                .unwrap()
                .range,
            None
        );
        assert!(read.lookup(&path, -14000, 2, Some(1)).is_none());
        drop(read);
        let db = AudioNormalizeDb::open_at(&dir.path().join("test.db")).unwrap();
        let base = db.lookup_key(&key, Some(1)).unwrap().unwrap();
        assert!(
            db.store_range_if_current(&key, base, norm_range_1377_range())
                .unwrap()
        );
        assert_eq!(
            db.lookup_key(&key, Some(1)).unwrap().unwrap().range,
            Some(norm_range_1377_range())
        );
        db.upsert(
            &path,
            1,
            &NormalizeMeasurement::without_range(sample_result(-14000)),
        )
        .unwrap();
        assert!(
            !db.store_range_if_current(&key, base, norm_range_1377_range())
                .unwrap()
        );
        assert_eq!(db.lookup_key(&key, Some(1)).unwrap().unwrap().range, None);
    }

    #[test]
    fn lookup_returns_none_for_missing_file() {
        let (db, _dir) = temp_db();
        let p = Path::new("C:/this/path/should/not/exist.mp4");
        assert!(db.lookup(p, -14000, 1, Some(1)).is_none());
    }

    #[test]
    fn upsert_silently_skips_missing_file() {
        let (db, _dir) = temp_db();
        let p = Path::new("C:/this/path/should/not/exist.mp4");
        // metadata 取得失敗で何もしない (= panic / Err しない)。
        assert!(
            db.upsert(
                p,
                1,
                &NormalizeMeasurement::without_range(sample_result(-14000))
            )
            .is_ok()
        );
    }

    #[test]
    fn upsert_lookup_roundtrip() {
        let (db, dir) = temp_db();
        let path = dir.path().join("dummy.mp4");
        std::fs::write(&path, b"dummy content").expect("write dummy");
        let result = sample_result(-14000);
        db.upsert(&path, 1, &NormalizeMeasurement::without_range(result))
            .expect("upsert");
        let loaded = db.lookup(&path, -14000, 1, Some(1)).expect("lookup");
        assert!((loaded.result.gain_db - result.gain_db).abs() < 1.0e-3);
        assert!((loaded.result.integrated_lufs - result.integrated_lufs).abs() < 1.0e-3);
        assert!((loaded.result.true_peak_db - result.true_peak_db).abs() < 1.0e-3);
        assert_eq!(loaded.result.target_lufs_milli, result.target_lufs_milli);
        // 異なる target なら別エントリ扱い (DB 主キーに含まれるため)
        assert!(db.lookup(&path, -16000, 1, Some(1)).is_none());
    }

    #[test]
    fn clear_all_removes_cached_measurements() {
        let (db, dir) = temp_db();
        let first = dir.path().join("first.mp4");
        let second = dir.path().join("second.mp4");
        std::fs::write(&first, b"first").expect("write first");
        std::fs::write(&second, b"second").expect("write second");

        db.upsert(
            &first,
            1,
            &NormalizeMeasurement::without_range(sample_result(-14000)),
        )
        .expect("upsert first");
        db.upsert(
            &second,
            1,
            &NormalizeMeasurement::without_range(sample_result(-14000)),
        )
        .expect("upsert second");
        assert_eq!(db.count(), 2);

        assert_eq!(db.clear_all().expect("clear_all"), 2);
        assert_eq!(db.count(), 0);
        assert!(db.lookup(&first, -14000, 1, Some(1)).is_none());
        assert!(db.lookup(&second, -14000, 1, Some(1)).is_none());
    }

    #[test]
    fn clear_for_removes_legacy_and_all_tracks_without_touching_other_paths() {
        let (db, dir) = temp_db();
        let first = dir.path().join("first.mp4");
        let second = dir.path().join("second.mp4");
        for path in [&first, &second] {
            std::fs::write(path, b"same size").unwrap();
            for stream in [0, 1] {
                db.upsert(
                    path,
                    stream,
                    &NormalizeMeasurement::without_range(sample_result(-14000)),
                )
                .unwrap();
            }
            let (key, size, mtime) = file_key(path).unwrap();
            db.conn
                .execute(
                    "INSERT INTO audio_normalize
                 (path_lower, file_size, mtime_ms, target_lufs_milli,
                  gain_db, integrated_lufs, true_peak_db, scanned_at)
                 VALUES (?1, ?2, ?3, -14000, 1, -15, -1, 0)",
                    rusqlite::params![key, size as i64, mtime as i64],
                )
                .unwrap();
        }
        db.clear_for(&first).unwrap();
        assert_eq!(db.count(), 3);
        for stream in [0, 1] {
            assert!(db.lookup(&first, -14000, stream, Some(stream)).is_none());
            assert!(db.lookup(&second, -14000, stream, Some(stream)).is_some());
        }
    }

    #[test]
    fn track_rows_override_legacy_and_legacy_is_default_only() {
        let (db, dir) = temp_db();
        let path = dir.path().join("multi.mkv");
        std::fs::write(&path, b"two audio streams").unwrap();
        let (path_lower, size, mtime) = file_key(&path).unwrap();
        db.conn
            .execute(
                "INSERT INTO audio_normalize
             (path_lower, file_size, mtime_ms, target_lufs_milli, gain_db,
              integrated_lufs, true_peak_db, scanned_at)
             VALUES (?1, ?2, ?3, -14000, 3.0, -17.0, -2.0, 0)",
                rusqlite::params![path_lower, size as i64, mtime as i64],
            )
            .unwrap();
        assert_eq!(
            db.lookup(&path, -14000, 1, Some(1)).unwrap().result.gain_db,
            3.0
        );
        assert!(db.lookup(&path, -14000, 2, Some(1)).is_none());

        let mut second = sample_result(-14000);
        second.gain_db = -8.0;
        db.upsert(&path, 2, &NormalizeMeasurement::without_range(second))
            .unwrap();
        assert_eq!(
            db.lookup(&path, -14000, 2, Some(1)).unwrap().result.gain_db,
            -8.0
        );
        // Even default-track writes go to the new table; the old row remains unchanged.
        db.upsert(
            &path,
            1,
            &NormalizeMeasurement::without_range(sample_result(-14000)),
        )
        .unwrap();
        assert_eq!(
            db.lookup(&path, -14000, 1, Some(1)).unwrap().result.gain_db,
            -5.14
        );
        assert_eq!(
            db.conn
                .query_row("SELECT gain_db FROM audio_normalize", [], |row| row
                    .get::<_, f64>(0))
                .unwrap(),
            3.0
        );
        assert_eq!(db.count(), 3);
        assert_eq!(db.clear_all().unwrap(), 3);
        assert_eq!(db.count(), 0);
    }
}
