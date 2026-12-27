//! `fts_meta.db` — 全文メタ検索のファイル単位 **管理メタ** 専用 DB (INDEX_VERSION=12)。
//!
//! docs/search-architecture.md に準拠する。
//!
//! Tantivy インデックス (`fts_index/`) とは別 DB で、以下を担う:
//! - お気に入り単位の登録ファイル追跡 (差分検出の基準: path / mtime / size)
//! - `status=Ok / Failed` の 2 値 (Ok=Tantivy commit + reload 済み)
//! - ingest 世代カウンタ (`index_generation`) — 将来のスナップショット用
//!
//! **正規化済み原文 (`*_norm` 列) は持たない**。原文は Tantivy 側 (`*_text` フィールド
//! に STORED) に集約されており、検索 post-filter は `fts_index::doc_text_for_target` で
//! Tantivy snapshot から取り出す。
//!
//! **書き込み順序 (Tantivy First)**: ingest / delete どちらも Tantivy commit + reader reload
//! 成功後に SQLite を更新する。walker は FS↔SQLite の added/changed/deleted を判定し、
//! reconciliation は Failed 行を掃除する。Ok 行の全文欠落を全件照合する保証はない。
//! 書込失敗は共通 reporter が通知と次回起動の再構築予約に接続する。
//!
//! **スレッド安全性**: `Mutex<Connection>` で包む (既存 catalog.rs と同じパターン)。
//! 頻繁な UPSERT は Ingest Worker から呼ばれるため、ロックは短く保つ。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::fts_index::IndexKind;
use crate::search_index_db::normalize_path;

/// スキーマ変更時に bump することで、次回起動時に全再インデックスをトリガする定数。
/// 全文検索インデックスのスキーマ / キー形式のバージョン。
///
/// ## bump 履歴
/// - 2: 多ソーステキスト (exif / xmp / png_prompt / pdf_meta に分割)
/// - 3: tags (XMP dc:subject) フィールド追加
/// - 4: ZIP 内エントリのキー separator を `!` から U+001F に変更
/// - 5: post-filter 用の正規化済み原文を Tantivy 側 (`*_text` フィールドに STORED)
///      へ集約。fts_meta.db の `*_norm` 列を撤去 (本ファイルから DDL も削除)。
/// - 6: status を Ok / Failed の 2 値に縮小。Pending / Tombstone を廃止し、検索
///      post-filter の SQLite SELECT も削除。
/// - 7: 動画メタデータ検索 (IndexKind::Video + video_meta_text) を追加。
/// - 8: 外部メタデータサイドカー検索 (SourceKind::Sidecar + sidecar_text) を追加。
/// - 9: AI 生成メタデータの対応形式拡充と EXIF UserComment の Negative 除外。
/// - 10: ComfyUI prompt provenance を分離し、未解決 template / Negative の索引混入を防止。
/// - 11: AI 説明文検索 (SourceKind::AiCaption + ai_caption_text) を追加。
/// - 12: 文字起こし検索 (SourceKind::Transcript + transcript_text) を追加。
pub const INDEX_VERSION: i64 = 12;

const TANTIVY_REBUILD_PENDING_KEY: &str = "tantivy_rebuild_pending";
#[derive(Clone, Debug)]
pub struct RangeFileStamp {
    pub path: String,
    pub favorite_id: String,
    pub favorite_root: String,
    pub mtime: i64,
    pub file_size: i64,
    pub status: i64,
    pub kind: IndexKind,
}

#[cfg(test)]
mod ownership_tests {
    use super::*;
    #[test]
    fn range_query_never_fetches_excluded_rows_and_includes_other_owners() {
        let tmp = tempfile::tempdir().unwrap();
        let db = FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        let id = Uuid::new_v4();
        for path in ["c:/a/x.jpg", "c:/a/inner/y.jpg", "c:/ab/z.jpg"] {
            db.upsert_meta_ok(path, id, Path::new("c:/a"), IndexKind::Image, 1, 1)
                .unwrap();
        }
        let scope = crate::metadata_ownership::OwnedRange {
            root: "c:/a".into(),
            exclusions: vec!["c:/a/inner".into()],
        };
        let rows = db.list_range_files(&scope).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].favorite_id, id.to_string());
        assert_eq!(
            db.list_paths_outside_range(id, Some(&scope)).unwrap().len(),
            2
        );
    }
    #[test]
    fn requested_rebuild_preserves_inventory_until_cross_store_owner_prepares_it() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("meta.db");
        let db = FtsMetaDb::open_at(&path).unwrap();
        db.upsert_meta_ok(
            "c:/x.jpg",
            Uuid::new_v4(),
            Path::new("c:/"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        db.request_item_index_rebuild().unwrap();
        assert!(db.get("c:/x.jpg").unwrap().is_some());
        drop(db);
        let db = FtsMetaDb::open_at(&path).unwrap();
        assert!(!db.rebuilt_on_open());
        assert!(db.tantivy_rebuild_pending().unwrap());
        assert!(db.get("c:/x.jpg").unwrap().is_some());
        db.prepare_tantivy_rebuild().unwrap();
        assert!(db.get("c:/x.jpg").unwrap().is_none());
    }
    #[test]
    fn cleanup_index_is_covering() {
        let tmp = tempfile::tempdir().unwrap();
        let db = FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        let conn = db.conn.lock().unwrap();
        let plan: String = conn.query_row("EXPLAIN QUERY PLAN SELECT path FROM files WHERE favorite_id = ?1 AND NOT(path >= ?2 AND path < ?3)",params!["id","c:/a/","c:/a0"],|r| r.get(3)).unwrap();
        assert!(plan.contains("COVERING INDEX idx_files_fav_path"), "{plan}");
    }

    #[test]
    fn rebuild_preparation_is_durable_and_atomic_before_tantivy_destruction() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("meta.db");
        let db = FtsMetaDb::open_at(&path).unwrap();
        db.upsert_meta_ok(
            "c:/kept.jpg",
            Uuid::new_v4(),
            Path::new("c:/"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        db.mark_scanned_once("c:/", "old-complete").unwrap();
        let observer = Connection::open(&path).unwrap();
        // An interrupted/failed transaction cannot publish only part of the reset.
        observer.execute_batch("CREATE TRIGGER deny_scan_reset BEFORE DELETE ON scanned_once BEGIN SELECT RAISE(FAIL, 'reset interruption'); END;").unwrap();
        assert!(db.prepare_tantivy_rebuild().is_err());
        assert!(db.get("c:/kept.jpg").unwrap().is_some());
        assert_eq!(
            db.scanned_once("c:/").unwrap().as_deref(),
            Some("old-complete")
        );
        assert!(!db.tantivy_rebuild_pending().unwrap());
        observer
            .execute_batch("DROP TRIGGER deny_scan_reset")
            .unwrap();
        observer.execute_batch("CREATE TRIGGER require_full_reset BEFORE DELETE ON files BEGIN SELECT CASE WHEN (SELECT synchronous FROM pragma_synchronous) != 2 THEN RAISE(FAIL, 'reset must be FULL') END; END;").unwrap();
        db.prepare_tantivy_rebuild().unwrap();
        assert_eq!(
            db.conn
                .lock()
                .unwrap()
                .pragma_query_value(None, "synchronous", |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        // A separate connection sees the completed transaction before the owner wipes.
        assert_eq!(
            observer
                .query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            observer
                .query_row("SELECT COUNT(*) FROM scanned_once", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            observer
                .query_row(
                    "SELECT value FROM index_state WHERE key='tantivy_rebuild_pending'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            1
        );
        drop(db);
        let reopened = FtsMetaDb::open_at(&path).unwrap();
        assert!(reopened.tantivy_rebuild_pending().unwrap());
        assert!(reopened.get("c:/kept.jpg").unwrap().is_none());
    }

    #[test]
    fn runtime_rebuild_marker_commit_uses_full_without_changing_ordinary_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let db = FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        db.conn.lock().unwrap().execute_batch("CREATE TRIGGER require_full_marker BEFORE INSERT ON index_state BEGIN SELECT CASE WHEN (SELECT synchronous FROM pragma_synchronous) != 2 THEN RAISE(FAIL, 'marker must be FULL') END; END;").unwrap();
        db.request_item_index_rebuild().unwrap();
        assert!(db.tantivy_rebuild_pending().unwrap());
        assert_eq!(
            db.conn
                .lock()
                .unwrap()
                .pragma_query_value(None, "synchronous", |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn integrity_failed_count_uses_partial_index_and_includes_orphans() {
        let tmp = tempfile::tempdir().unwrap();
        let db = FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        assert_eq!(db.count_not_ok().unwrap(), 0);
        let known = Uuid::new_v4();
        let orphan = Uuid::new_v4();
        for (path, id, failed) in [
            ("c:/ok.jpg", known, false),
            ("c:/failed.jpg", known, true),
            ("c:/orphan.jpg", orphan, true),
        ] {
            db.upsert_meta_ok(path, id, Path::new("c:/"), IndexKind::Image, 1, 1)
                .unwrap();
            if failed {
                db.mark_failed(path).unwrap();
            }
        }
        assert_eq!(db.for_each_path_owner(|_, _| {}).unwrap(), 3);
        assert_eq!(db.count_not_ok().unwrap(), 2);
        let conn = db.conn.lock().unwrap();
        let plan: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT COUNT(*) FROM files WHERE status != 0",
                [],
                |r| r.get(3),
            )
            .unwrap();
        assert!(plan.contains("COVERING INDEX idx_files_status"), "{plan}");
        let statuses = conn
            .prepare("SELECT DISTINCT status FROM files ORDER BY status")
            .unwrap()
            .query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            statuses,
            vec![FileStatus::Ok as i64, FileStatus::Failed as i64]
        );
        assert_eq!(FileStatus::from_i64(1), FileStatus::Failed);
        assert_eq!(FileStatus::from_i64(3), FileStatus::Failed);
    }

    #[test]
    fn startup_owner_query_is_covered_without_reading_favorite_root() {
        let tmp = tempfile::tempdir().unwrap();
        let db = FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        let id = Uuid::new_v4();
        db.upsert_meta_ok("c:/a/x.jpg", id, Path::new("c:/a"), IndexKind::Image, 1, 1)
            .unwrap();
        assert_eq!(
            db.list_path_owners().unwrap(),
            vec![("c:/a/x.jpg".into(), id.to_string())]
        );
        let conn = db.conn.lock().unwrap();
        let plan: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT path, favorite_id FROM files",
                [],
                |r| r.get(3),
            )
            .unwrap();
        assert!(plan.contains("COVERING INDEX idx_files_fav_path"), "{plan}");
    }

    #[test]
    fn path_range_cleanup_removes_root_and_descendants_without_prefix_neighbor() {
        let tmp = tempfile::tempdir().unwrap();
        let db = FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        let id = Uuid::new_v4();
        for path in [
            "c:/a/books",
            "c:/a/books/x.jpg",
            "c:/a/bookshelf/y.jpg",
            "c:/a/z.jpg",
        ] {
            db.upsert_meta_ok(path, id, Path::new("c:/a"), IndexKind::Image, 1, 1)
                .unwrap();
        }
        let ranges = crate::metadata_ownership::OwnedRange {
            root: "c:/a/books".into(),
            exclusions: Vec::new(),
        }
        .sql_ranges();
        assert_eq!(db.delete_path_ranges(&ranges).unwrap(), 2);
        assert!(db.get("c:/a/bookshelf/y.jpg").unwrap().is_some());
        assert!(db.get("c:/a/z.jpg").unwrap().is_some());
    }

    #[test]
    fn configuration_delete_invalidates_old_and_repair_roots_atomically_only() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("meta.db");
        let db = FtsMetaDb::open_at(&path).unwrap();
        let id = Uuid::new_v4();
        for root in ["c:/old", "c:/current", "c:/other"] {
            db.mark_scanned_once(root, "complete").unwrap();
        }
        db.upsert_meta_ok(
            "c:/current/a.jpg",
            id,
            Path::new("C:/Old/"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TRIGGER fail_delete BEFORE DELETE ON files BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();
        let paths = vec!["c:/current/a.jpg".to_owned()];
        let roots = vec!["c:/current".to_owned()];
        assert!(
            db.delete_paths_and_invalidate_scans(&paths, &roots)
                .is_err()
        );
        assert!(db.get(&paths[0]).unwrap().is_some());
        for root in ["c:/old", "c:/current", "c:/other"] {
            assert!(db.scanned_once(root).unwrap().is_some(), "rollback: {root}");
        }
        conn.execute_batch("DROP TRIGGER fail_delete").unwrap();
        assert_eq!(
            db.delete_paths_and_invalidate_scans(&paths, &roots)
                .unwrap(),
            1
        );
        assert_eq!(db.scanned_once("c:/old").unwrap(), None);
        assert_eq!(db.scanned_once("c:/current").unwrap(), None);
        assert!(db.scanned_once("c:/other").unwrap().is_some());

        db.mark_scanned_once("c:/current", "complete").unwrap();
        db.upsert_meta_ok(
            &paths[0],
            id,
            Path::new("c:/current"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        db.delete_paths(&paths).unwrap();
        db.delete_paths_and_invalidate_scans(&[], &roots).unwrap();
        let ranges = crate::metadata_ownership::OwnedRange {
            root: "c:/current".into(),
            exclusions: vec![],
        }
        .sql_ranges();
        assert_eq!(
            db.delete_path_ranges_and_invalidate_scans(&ranges, &roots)
                .unwrap(),
            0
        );
        assert!(
            db.scanned_once("c:/current").unwrap().is_some(),
            "watcher and unchanged tidy preserve markers"
        );
    }

    #[test]
    fn favorite_purge_invalidates_known_root_even_without_sqlite_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let db = FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        db.mark_scanned_once("c:/old", "complete").unwrap();
        assert_eq!(
            db.delete_all_for_favorite_and_invalidate_scans(Uuid::new_v4(), &["c:/old".into()])
                .unwrap(),
            0
        );
        assert_eq!(db.scanned_once("c:/old").unwrap(), None);
    }

    #[test]
    fn configuration_range_delete_preserves_unrelated_and_noop_scope_markers() {
        let tmp = tempfile::tempdir().unwrap();
        let db = FtsMetaDb::open_at(&tmp.path().join("meta.db")).unwrap();
        let roots = vec!["c:/a".to_owned(), "c:/b".to_owned(), "c:/c".to_owned()];
        for root in &roots {
            db.mark_scanned_once(root, "complete").unwrap();
        }
        db.upsert_meta_ok(
            "c:/b/new-exclusion/x.jpg",
            Uuid::new_v4(),
            Path::new("c:/b"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        let ranges = ["c:/b/new-exclusion", "c:/c/new-exclusion"]
            .into_iter()
            .flat_map(|root| {
                crate::metadata_ownership::OwnedRange {
                    root: root.into(),
                    exclusions: vec![],
                }
                .sql_ranges()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            db.delete_path_ranges_and_invalidate_scans(&ranges, &roots)
                .unwrap(),
            1
        );
        assert!(db.scanned_once("c:/a").unwrap().is_some());
        assert_eq!(db.scanned_once("c:/b").unwrap(), None);
        assert!(db.scanned_once("c:/c").unwrap().is_some());
    }
}

/// 後始末 (VACUUM 等) を要求するスキーマ世代。`PRAGMA application_id` に書き込み、
/// 既に最新なら再実行しない。INDEX_VERSION とは別管理で、データ移行を伴わない
/// 後始末だけバンプしたいケースに対応する。
///
/// ## bump 履歴
/// - 1: INDEX_VERSION=5 移行で `*_norm` 列を撤去した後の VACUUM (空きページ解放)
const HOUSEKEEPING_VERSION: i32 = 1;

/// 1 ファイル/ZIP エントリに対応する fts_meta.db の行。
///
/// INDEX_VERSION=5 以降は post-filter 用の原文 (`PerSourceText`) は Tantivy 側に
/// 持っており、ここでは管理メタ (status, mtime, generation 等) のみを保持する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMeta {
    /// 正規化済みパス (lowercase + `/`、ドライブレター保持、ZIP 内は
    /// `<zip>\u{1F}<entry>` 形式。separator は [`crate::search_norm::ZIP_ENTRY_SEP`])。
    pub path: String,
    pub favorite_id: Uuid,
    pub favorite_root: PathBuf,
    pub kind: IndexKind,
    pub mtime: i64,
    pub file_size: i64,
    pub indexed_at: i64,
    pub index_version: i64,
    pub index_generation: i64,
    pub status: FileStatus,
}

/// `from_i64` は不正値や旧 schema の Pending(1) / Tombstone(3) を `Failed` に倒す
/// (= reconciliation 経路で再 ingest 候補にする)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum FileStatus {
    Ok = 0,
    Failed = 2,
}

impl FileStatus {
    fn from_i64(v: i64) -> Self {
        match v {
            0 => Self::Ok,
            _ => Self::Failed,
        }
    }
}

/// fts_meta.db への接続。
pub struct FtsMetaDb {
    conn: Mutex<Connection>,
    /// この open で `files` テーブルが drop → 再作成された (スキーマ古い / INDEX_VERSION 不一致)。
    /// durable な wipe 判断は `index_state` の pending marker が正本。これは診断用に、
    /// files を今回の open で作り直した事実だけを保持する。
    rebuilt_on_open: bool,
}

impl FtsMetaDb {
    /// `%APPDATA%/mimageviewer/fts_meta.db` を開く (なければ作成)。
    pub fn open() -> rusqlite::Result<Self> {
        let db_path = crate::data_dir::get().join("fts_meta.db");
        Self::open_at(&db_path)
    }

    /// 任意パスに開く (テスト用)。
    pub fn open_at(db_path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        Self::open_at_with_tantivy_rebuild_requirement(db_path, false)
    }

    /// `fts_meta.db` が無い一方で `fts_index/` だけ残っている場合など、cross-store owner が
    /// Tantivy wipe を要求して開く。要求は files schema / user_version と同じ transaction で
    /// durable marker にするため、途中終了しても次回起動で再試行できる。
    pub(crate) fn open_at_with_tantivy_rebuild_requirement(
        db_path: &Path,
        force_tantivy_rebuild: bool,
    ) -> rusqlite::Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let mut conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA foreign_keys=ON;",
        )?;
        // §19.8 自動マイグレーション: 旧スキーマを検出したら files を drop して再作成する。
        // Tantivy 側の破棄は cross-store startup owner が後から行う。
        //
        // Codex startup 計装で fts_meta.db (~2GB) に対する `SELECT MIN(index_version)` が
        // cold cache で 10 秒超フルスキャンしていた。PRAGMA user_version でスキーマ最新
        // フラグを持ち、一致していればスキャンを完全に回避する。
        // - user_version == INDEX_VERSION: 最新 → rebuild 不要、MIN スキャンなし
        // - それ以外: 旧来の needs_rebuild() ロジックを実行 (初回起動 / 旧 DB)
        let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        // user_version が最新と一致すれば rebuild 不要 (MIN スキャン回避)。それ以外は
        // needs_rebuild が判断する。
        // 注 (docs §14-8): かつて `5 => false` で v5→v6 の in-place 移行 (status 値の運用変更だけ)
        // を許してテーブル drop を回避していたが、INDEX_VERSION=8 で Tantivy に新フィールド
        // (sidecar_text) を足し `schema_is_stale` が Tantivy を wipe するため、pre-8 の DB は
        // fts_meta も drop して walker に全再 ingest させる必要がある (fts_meta だけ残ると
        // 「FS=unchanged」と判定され空の Tantivy が埋まらず検索が壊れる)。そのため特例を撤去。
        // v9→v10 は SQLite 列構造ではなく Tantivy 本文の意味変更なので、files が空でも
        // wipe が必要。既知の旧 version は行の MIN に依存せず semantic rebuild とする。
        let version_requires_rebuild = user_version > 0 && user_version < INDEX_VERSION;
        init_index_state_schema(&conn)?;
        init_scanned_once_schema(&conn)?;
        let rebuild_needed = if user_version == INDEX_VERSION {
            false
        } else {
            version_requires_rebuild || needs_rebuild(&conn)?
        };
        if rebuild_needed {
            crate::logger::log(format!(
                "fts_meta: detected old schema (index_version < {INDEX_VERSION}) — dropping `files` table for rebuild"
            ));
        }

        // v5 → v6 データマイグレーション: status を Ok(0) と Failed(2) の 2 値に正規化。
        // Pending(1) と Tombstone(3) はどちらも Failed に倒す。
        // - Pending: クラッシュ等で「ingest 進行中」だったもの → 再 ingest 候補に。
        // - Tombstone: 削除予定だったもの → reconciliation で Tantivy delete + 物理削除
        //   される。物理 DELETE してしまうと Tantivy 側に対応 doc が残った場合に
        //   検索結果に出続ける regression になるので、Failed 経由で reconciliation に
        //   委ねる。
        // schema DROP / recreate、durable Tantivy pending、user_version bump を 1 transaction に
        // まとめる。DROP だけ済んで marker が無い crash state を作らない。
        // A destructive semantic migration must persist its marker before the owner
        // touches Tantivy; ordinary upserts retain the existing NORMAL policy.
        if rebuild_needed || force_tantivy_rebuild {
            conn.pragma_update(None, "synchronous", "FULL")?;
        }
        let tx = conn.transaction()?;
        if rebuild_needed {
            tx.execute_batch("DROP TABLE IF EXISTS files;")?;
        }
        init_schema(&tx)?;
        init_index_state_schema(&tx)?;
        if rebuild_needed || force_tantivy_rebuild {
            tx.execute("DELETE FROM scanned_once", [])?;
            tx.execute(
                "INSERT INTO index_state(key, value) VALUES (?1, 1)
                 ON CONFLICT(key) DO UPDATE SET value = 1",
                params![TANTIVY_REBUILD_PENDING_KEY],
            )?;
        }
        if user_version != INDEX_VERSION {
            if !rebuild_needed && user_version != 0 && user_version < INDEX_VERSION {
                let pending = tx.execute("UPDATE files SET status = 2 WHERE status = 1", [])?;
                let tombstones = tx.execute("UPDATE files SET status = 2 WHERE status = 3", [])?;
                if pending > 0 || tombstones > 0 {
                    crate::logger::log(format!(
                        "fts_meta: v{user_version}→v{INDEX_VERSION} migration: \
                         pending→failed={pending} rows, tombstone→failed={tombstones} rows"
                    ));
                }
            }
            tx.execute_batch(&format!("PRAGMA user_version = {INDEX_VERSION};"))?;
        }
        tx.commit()?;
        if rebuild_needed || force_tantivy_rebuild {
            conn.pragma_update(None, "synchronous", "NORMAL")?;
        }
        // 後始末 (VACUUM) は起動経路から外し、`maybe_run_housekeeping_async` で起動後に
        // バックグラウンド実行する。数 GB で数分かかりうるので起動 overlay を止めない方針。
        Ok(Self {
            conn: Mutex::new(conn),
            rebuilt_on_open: rebuild_needed,
        })
    }

    /// 直近の `open_at` で `files` テーブルが再作成されたか。
    /// wipe owner は再起動を跨ぐ `tantivy_rebuild_pending()` を使う。
    pub fn rebuilt_on_open(&self) -> bool {
        self.rebuilt_on_open
    }

    pub(crate) fn database_path(&self) -> rusqlite::Result<std::path::PathBuf> {
        self.conn
            .lock()
            .unwrap()
            .query_row("PRAGMA database_list", [], |row| {
                row.get::<_, String>(2).map(std::path::PathBuf::from)
            })
    }

    /// Tantivy wipe が成功するまで残る durable state。`rebuilt_on_open` は直近 open の診断値、
    /// manager の再構築判断はこちらを正本にする。
    pub(crate) fn tantivy_rebuild_pending(&self) -> rusqlite::Result<bool> {
        let conn = self.conn.lock().unwrap();
        let value = conn
            .query_row(
                "SELECT value FROM index_state WHERE key = ?1",
                params![TANTIVY_REBUILD_PENDING_KEY],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        Ok(value.is_some_and(|value| value != 0))
    }

    /// Next startup recreates both stores through the existing rebuild-pending path.
    pub fn request_item_index_rebuild(&self) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock().unwrap();
        durable_rebuild_transaction(&mut conn, |tx| {
            tx.execute("DELETE FROM scanned_once", [])?;
            tx.execute("INSERT INTO index_state(key, value) VALUES (?1, 1) ON CONFLICT(key) DO UPDATE SET value = 1", params![TANTIVY_REBUILD_PENDING_KEY])?;
            Ok(())
        })
    }

    /// root 単位の完全走査の印。root は metadata_ownership::root_key で正規化する。
    #[cfg(test)]
    pub(crate) fn scanned_once(&self, root: &str) -> rusqlite::Result<Option<String>> {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT fingerprint FROM scanned_once WHERE root = ?1",
                [root],
                |r| r.get(0),
            )
            .optional()
    }

    /// 別指紋の Full は旧索引を書き換える前に完走印を失効させる。
    /// 同一指紋の Full の取消・失敗は、以前の完走印を保持する。
    pub(crate) fn prepare_full_scan(&self, root: &str, fingerprint: &str) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM scanned_once WHERE root = ?1 AND fingerprint <> ?2",
            params![root, fingerprint],
        )?;
        tx.commit()
    }

    pub(crate) fn mark_scanned_once(&self, root: &str, fingerprint: &str) -> rusqlite::Result<()> {
        // rebuild pending と印の採用を同じ DB lock で判定し、再構築要求を追い越さない。
        self.conn.lock().unwrap().execute(
            "INSERT INTO scanned_once(root, fingerprint) SELECT ?1, ?2
             WHERE NOT EXISTS(SELECT 1 FROM index_state WHERE key = ?3 AND value != 0)
             ON CONFLICT(root) DO UPDATE SET fingerprint = excluded.fingerprint",
            params![root, fingerprint, TANTIVY_REBUILD_PENDING_KEY],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn clear_scanned_once_for_root(&self, root: &str) -> rusqlite::Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM scanned_once WHERE root = ?1", [root])?;
        Ok(())
    }

    /// Cross-store owner commits inventory reset, scan invalidation and durable pending
    /// together BEFORE wiping or creating Tantivy. Runtime requests only set the marker.
    pub(crate) fn prepare_tantivy_rebuild(&self) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock().unwrap();
        durable_rebuild_transaction(&mut conn, |tx| {
            tx.execute("DELETE FROM files", [])?;
            tx.execute("DELETE FROM scanned_once", [])?;
            tx.execute("INSERT INTO index_state(key, value) VALUES (?1, 1) ON CONFLICT(key) DO UPDATE SET value = 1", params![TANTIVY_REBUILD_PENDING_KEY])?;
            Ok(())
        })
    }

    /// Uses the existing partial Failed index, across every owner including orphans.
    /// No additional Ok/table scan is needed: the startup ownership visitor counted all rows.
    pub(crate) fn count_not_ok(&self) -> rusqlite::Result<u64> {
        self.conn.lock().unwrap().query_row(
            "SELECT COUNT(*) FROM files WHERE status != 0",
            [],
            |row| row.get(0),
        )
    }

    /// Cross-store owner (`open_stores_with_rebuild_sync`) だけが、旧 directory の wipe と
    /// 新 Tantivy index の open 成功後に呼ぶ。失敗時は marker を残して次回再試行する。
    pub(crate) fn complete_tantivy_rebuild(&self) -> rusqlite::Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM index_state WHERE key = ?1",
            params![TANTIVY_REBUILD_PENDING_KEY],
        )?;
        Ok(())
    }

    /// 起動後に呼ぶ housekeeping。`application_id != HOUSEKEEPING_VERSION` の場合のみ
    /// VACUUM を 1 回走らせる (数 GB で数分かかりうる)。失敗時は marker を書かないので
    /// 次回起動で再試行される。Mutex を取って実行するので、ingest との同時実行は
    /// 自動的に直列化される (write lock 取得待ち)。
    pub fn run_housekeeping_if_needed(&self, db_path: &Path) {
        let conn = self.conn.lock().unwrap();
        let app_id: i32 = conn
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .unwrap_or(0);
        if app_id == HOUSEKEEPING_VERSION {
            return;
        }
        let before = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
        crate::logger::log(format!(
            "fts_meta: running housekeeping VACUUM (housekeeping {HOUSEKEEPING_VERSION}, \
             file size {before} bytes)"
        ));
        let t = std::time::Instant::now();
        match conn.execute_batch("VACUUM;") {
            Ok(()) => {
                let elapsed = t.elapsed();
                let after = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
                if let Err(e) =
                    conn.execute_batch(&format!("PRAGMA application_id = {HOUSEKEEPING_VERSION};"))
                {
                    crate::logger::log(format!(
                        "fts_meta: housekeeping marker bump failed (will retry): {e}"
                    ));
                    return;
                }
                crate::logger::log(format!(
                    "fts_meta: VACUUM done in {:?} ({} → {} bytes, reclaimed {} bytes)",
                    elapsed,
                    before,
                    after,
                    before.saturating_sub(after)
                ));
            }
            Err(e) => {
                crate::logger::log(format!(
                    "fts_meta: VACUUM failed (non-fatal, will retry next launch): {e}"
                ));
            }
        }
    }

    /// status=Ok で UPSERT。既存 row の generation を増やす。Tantivy commit と
    /// 同じバッチで呼び、commit が失敗した場合の検出は起動時 reconciliation の
    /// 3-way diff (FS / Tantivy / SQLite) に任せる。
    pub fn upsert_meta_ok(
        &self,
        path: &str,
        favorite_id: Uuid,
        favorite_root: &Path,
        kind: IndexKind,
        mtime: i64,
        file_size: i64,
    ) -> rusqlite::Result<i64> {
        let conn = self.conn.lock().unwrap();
        let now = now_epoch();
        conn.execute(
            "INSERT INTO files (
                path, favorite_id, favorite_root, kind, mtime, file_size,
                indexed_at, index_version, index_generation, status
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9)
             ON CONFLICT(path) DO UPDATE SET
                favorite_id = excluded.favorite_id,
                favorite_root = excluded.favorite_root,
                kind = excluded.kind,
                mtime = excluded.mtime,
                file_size = excluded.file_size,
                indexed_at = excluded.indexed_at,
                index_version = excluded.index_version,
                index_generation = files.index_generation + 1,
                status = 0",
            params![
                path,
                favorite_id.to_string(),
                favorite_root.to_string_lossy().into_owned(),
                kind.to_i64(),
                mtime,
                file_size,
                now,
                INDEX_VERSION,
                FileStatus::Ok as i64,
            ],
        )?;
        let gen_val: i64 = conn.query_row(
            "SELECT index_generation FROM files WHERE path = ?1",
            params![path],
            |r| r.get(0),
        )?;
        Ok(gen_val)
    }

    /// ingest 失敗を記録。次回再試行 (retry 抑制は上位レイヤーで管理)。
    pub fn mark_failed(&self, path: &str) -> rusqlite::Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE files SET status = ?1 WHERE path = ?2",
            params![FileStatus::Failed as i64, path],
        )?;
        Ok(())
    }

    /// お気に入り配下の全行を物理削除する (favorite の「メタ」チェックを OFF にした時)。
    /// 返り値は削除した行数。Tantivy 側の delete は呼び出し側の責務。
    pub fn delete_all_for_favorite(&self, favorite_id: Uuid) -> rusqlite::Result<usize> {
        self.delete_all_for_favorite_and_invalidate_scans(favorite_id, &[])
    }

    pub(crate) fn delete_all_for_favorite_and_invalidate_scans(
        &self,
        favorite_id: Uuid,
        affected_roots: &[String],
    ) -> rusqlite::Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        invalidate_scan_roots_for_rows(
            &tx,
            "SELECT DISTINCT favorite_root FROM files WHERE favorite_id = ?1",
            [favorite_id.to_string()],
            affected_roots,
        )?;
        let deleted = tx.execute(
            "DELETE FROM files WHERE favorite_id = ?1",
            params![favorite_id.to_string()],
        )?;
        tx.commit()?;
        Ok(deleted)
    }

    /// A single indexed prefix probe also finds books absent from file_list.db.
    pub(crate) fn has_descendants(&self, key: &str) -> rusqlite::Result<bool> {
        let start = format!("{}/", key.trim_end_matches('/'));
        let end = format!("{}0", key.trim_end_matches('/'));
        self.conn.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path >= ?1 AND path < ?2 LIMIT 1)",
            params![start, end],
            |r| r.get(0),
        )
    }

    /// Read only the owned intervals; descendants excluded by SQL are never materialized.
    pub fn list_range_files(
        &self,
        scope: &crate::metadata_ownership::OwnedRange,
    ) -> rusqlite::Result<Vec<RangeFileStamp>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT path, favorite_id, favorite_root, mtime, file_size, status, kind FROM files WHERE path >= ?1 AND path < ?2")?;
        let mut out = Vec::new();
        for range in scope.sql_ranges() {
            let rows = stmt.query_map(params![range.start, range.end], |r| {
                Ok(RangeFileStamp {
                    path: r.get(0)?,
                    favorite_id: r.get(1)?,
                    favorite_root: r.get(2)?,
                    mtime: r.get(3)?,
                    file_size: r.get(4)?,
                    status: r.get(5)?,
                    kind: IndexKind::from_i64(r.get(6)?),
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn list_paths_outside_range(
        &self,
        id: Uuid,
        scope: Option<&crate::metadata_ownership::OwnedRange>,
    ) -> rusqlite::Result<Vec<String>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from("SELECT path FROM files WHERE favorite_id = ?1");
        let mut values = vec![id.to_string()];
        if let Some(scope) = scope {
            for r in scope.sql_ranges() {
                let pos = values.len() + 1;
                sql.push_str(&format!(
                    " AND NOT (path >= ?{pos} AND path < ?{})",
                    pos + 1
                ));
                values.extend([r.start, r.end]);
            }
        }
        let mut stmt = conn.prepare(&sql)?;
        stmt.query_map(rusqlite::params_from_iter(values), |r| r.get(0))?
            .collect()
    }

    /// Startup includes orphan/invalid UUIDs, not just IDs still present in settings.
    /// The callback borrows SQLite's current row and runs under the connection mutex;
    /// it must not re-enter this DB. Only callers that retain a row need to allocate strings.
    pub(crate) fn for_each_path_owner(
        &self,
        mut visit: impl FnMut(&str, &str),
    ) -> rusqlite::Result<usize> {
        let conn = self.conn.lock().unwrap();
        // EXPLAIN は idx_files_fav_path の COVERING INDEX scan (下の回帰テストで固定)。
        let mut stmt = conn.prepare("SELECT path, favorite_id FROM files")?;
        let mut rows = stmt.query([])?;
        let mut visited = 0;
        while let Some(row) = rows.next()? {
            let path = row.get_ref(0)?.as_str().map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?;
            let id = row.get_ref(1)?.as_str().map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?;
            visit(path, id);
            visited += 1;
        }
        Ok(visited)
    }

    /// Test-only collection; startup retains only the paths that need deletion.
    #[cfg(test)]
    pub fn list_path_owners(&self) -> rusqlite::Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        self.for_each_path_owner(|path, id| out.push((path.to_owned(), id.to_owned())))?;
        Ok(out)
    }

    /// Tantivy の範囲削除・commit・reload 成功後に、同じ半開区間の行を消す。
    pub fn delete_path_ranges(
        &self,
        ranges: &[crate::metadata_ownership::PathRange],
    ) -> rusqlite::Result<usize> {
        self.delete_path_ranges_inner(ranges, None)
    }

    pub(crate) fn delete_path_ranges_and_invalidate_scans(
        &self,
        ranges: &[crate::metadata_ownership::PathRange],
        affected_roots: &[String],
    ) -> rusqlite::Result<usize> {
        self.delete_path_ranges_inner(ranges, Some(affected_roots))
    }

    fn delete_path_ranges_inner(
        &self,
        ranges: &[crate::metadata_ownership::PathRange],
        affected_roots: Option<&[String]>,
    ) -> rusqlite::Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut deleted = 0;
        for range in ranges {
            if let Some(roots) = affected_roots {
                let has_rows: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM files WHERE path >= ?1 AND path < ?2)",
                    params![range.start, range.end],
                    |row| row.get(0),
                )?;
                if has_rows {
                    let roots = roots
                        .iter()
                        .filter(|root| {
                            crate::metadata_ownership::OwnedRange {
                                root: (*root).clone(),
                                exclusions: vec![],
                            }
                            .sql_ranges()
                            .iter()
                            .any(|scope| scope.start < range.end && range.start < scope.end)
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    invalidate_scan_roots_for_rows(
                        &tx,
                        "SELECT DISTINCT favorite_root FROM files WHERE path >= ?1 AND path < ?2",
                        params![range.start, range.end],
                        &roots,
                    )?;
                }
            }
            deleted += tx.execute(
                "DELETE FROM files WHERE path >= ?1 AND path < ?2",
                params![range.start, range.end],
            )?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// 指定 path 群の行を物理削除する。Tantivy 側 delete 完了後の cleanup として呼ぶ。
    pub fn delete_paths(&self, paths: &[String]) -> rusqlite::Result<usize> {
        self.delete_paths_inner(paths, None)
    }

    /// 構成変更・起動補修だけが使う。通常の watcher 削除は完走印を保持する。
    pub(crate) fn delete_paths_and_invalidate_scans(
        &self,
        paths: &[String],
        affected_roots: &[String],
    ) -> rusqlite::Result<usize> {
        self.delete_paths_inner(paths, Some(affected_roots))
    }

    fn delete_paths_inner(
        &self,
        paths: &[String],
        affected_roots: Option<&[String]>,
    ) -> rusqlite::Result<usize> {
        if paths.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut deleted = 0;
        for chunk in paths.chunks(500) {
            if let Some(roots) = affected_roots {
                let sql = format!(
                    "SELECT DISTINCT favorite_root FROM files WHERE path IN ({})",
                    sql_in_placeholders(chunk.len())
                );
                invalidate_scan_roots_for_rows(
                    &tx,
                    &sql,
                    rusqlite::params_from_iter(chunk),
                    roots,
                )?;
            }
            let sql = format!(
                "DELETE FROM files WHERE path IN ({})",
                sql_in_placeholders(chunk.len())
            );
            deleted += tx.execute(&sql, rusqlite::params_from_iter(chunk))?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// 指定 favorite_id 配下の全 path を返す (status 不問)。
    /// `purge_favorite_metadata` で Tantivy 側にも delete_term を投げるための列挙用。
    pub fn list_all_paths_for_favorite(&self, favorite_id: Uuid) -> rusqlite::Result<Vec<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT path FROM files WHERE favorite_id = ?1")?;
        let rows = stmt.query_map(params![favorite_id.to_string()], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// 起動時差分走査 (§7.4) で使用。favorite_id スコープ内の **status=Ok のファイルのみ**
    /// (path, mtime, file_size) を返す。
    ///
    /// Failed (= 前回 ingest 失敗 / legacy migration から降格された行) は除外する。
    /// 結果として walker の 3-way diff が「FS にあるけど DB に無い」と判定して再
    /// ingest に回し、Tantivy First の流れで status=Ok 直書きされる。
    pub fn list_favorite_files(
        &self,
        favorite_id: Uuid,
    ) -> rusqlite::Result<Vec<(String, i64, i64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT path, mtime, file_size FROM files \
             WHERE favorite_id = ?1 AND status = 0",
        )?;
        let rows = stmt.query_map(params![favorite_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 起動時 reconciliation 用: 指定お気に入りスコープで status=Failed の path 一覧を返す。
    /// 呼び出し側は Tantivy delete + SQLite delete_paths で行を片付け、walker が次回
    /// 「FS あり + DB 無し」として再 ingest 候補に拾う。
    /// (legacy v5 DB の Pending/Tombstone は migration で Failed に降格されてここに入る)
    pub fn list_not_ok_paths(
        &self,
        favorite_id: Uuid,
    ) -> rusqlite::Result<Vec<(String, FileStatus)>> {
        let conn = self.conn.lock().unwrap();
        // 集合版と同じく、favorite 側の全行検索より Failed の部分索引を使う。
        let mut stmt = conn.prepare(NOT_OK_PATHS_FOR_FAVORITE_SQL)?;
        let rows = stmt.query_map(params![favorite_id.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (p, s) = row?;
            out.push((p, FileStatus::from_i64(s)));
        }
        Ok(out)
    }

    /// 起動時 reconciliation 用の最適化版: 指定お気に入り集合内で status != Ok の
    /// (path, favorite_id, status) を 1 クエリで返す。
    ///
    /// favorite 側の索引が選ばれると status フィルタが post-filter 化し、配下の全行を読む。
    /// 以前の単一版では `idx_files_fav_kind` が選ばれ、65 万行で実測 1.1 秒だった。
    /// 部分インデックス `idx_files_status` (status != 0 の行だけを保持) なら同測定で 17ms。
    /// 1 クエリにまとめ、`+favorite_id IN (...)` の単項 + で favorite 側の索引候補を外す。
    /// `idx_files_fav_path` 追加後も全 favorite 行の検索へ戻らず、Failed の部分索引を使う。
    /// ID は TEXT の UUID として bind するので、単項 + による affinity 除去で比較は変わらない。
    ///
    /// `favorite_ids` が空なら空配列を返す (status != 0 行が他お気に入りに残って
    /// いても、auto_index_metadata=true でない限り触らない既存の reconciliation 規約に従う)。
    pub fn list_not_ok_paths_for_favorites(
        &self,
        favorite_ids: &[Uuid],
    ) -> rusqlite::Result<Vec<(String, Uuid, FileStatus)>> {
        if favorite_ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().unwrap();
        let sql = not_ok_paths_for_favorites_sql(favorite_ids.len());
        let mut stmt = conn.prepare(&sql)?;
        let params_vec: Vec<String> = favorite_ids.iter().map(|id| id.to_string()).collect();
        let params_refs: Vec<&dyn rusqlite::ToSql> = params_vec
            .iter()
            .map(|s| s as &dyn rusqlite::ToSql)
            .collect();
        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (p, fav_str, s) = row?;
            // favorite_id は uuid として保存されているはずだが、parse 失敗は skip して頑健に。
            let Ok(fav) = Uuid::parse_str(&fav_str) else {
                continue;
            };
            out.push((p, fav, FileStatus::from_i64(s)));
        }
        Ok(out)
    }

    /// 起動時 reconciliation (§5.6.3) 用。status != 0 の行を全部取る。
    pub fn list_not_ok(&self) -> rusqlite::Result<Vec<FileMeta>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(FILEMETA_SELECT_SQL_NOT_OK)?;
        let rows = stmt.query_map([], row_to_filemeta)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// テスト / デバッグ用: 単一 path の行を取得。
    pub fn get(&self, path: &str) -> rusqlite::Result<Option<FileMeta>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(FILEMETA_SELECT_SQL_BY_PATH, params![path], row_to_filemeta)
            .optional()
    }

    /// 全 favorite の `status=Ok` 件数を 1 クエリで返す (UI 表示の一括集計用)。
    ///
    /// 個別 `count_ok_for_favorite` を N 回呼ぶと毎回 connection mutex を取り
    /// background writer (ingest_worker の `upsert_meta_ok` / `delete_paths`) と
    /// 競合するため、まとめて 1 回で取得する。返却値は `favorite_id` (UUID parse 後)
    /// → 件数。Ok 件数 0 の favorite は含まれない。
    pub fn count_ok_grouped_by_favorite(&self) -> rusqlite::Result<HashMap<Uuid, u64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT favorite_id, COUNT(*) FROM files WHERE status = 0 GROUP BY favorite_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut out: HashMap<Uuid, u64> = HashMap::new();
        for r in rows {
            let (uuid_str, c) = r?;
            if let Ok(id) = Uuid::parse_str(&uuid_str) {
                out.insert(id, c as u64);
            }
        }
        Ok(out)
    }

    /// favorite 配下の `status=Ok` 件数だけ高速に返す。
    ///
    /// `count_by_status` と違い 4 status 全部をスキャンせず、`idx_files_fav` で
    /// favorite_id を絞ってから status=0 だけカウントする。
    pub fn count_ok_for_favorite(&self, favorite_id: Uuid) -> rusqlite::Result<u64> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM files WHERE favorite_id = ?1 AND status = 0",
            params![favorite_id.to_string()],
            |r| {
                let v: i64 = r.get(0)?;
                Ok(v as u64)
            },
        )
    }

    /// favorite_id でフィルタしつつ総数と status 別の件数を返す。
    /// インデックス管理ダイアログの進捗表示 (§8.4) で使用。
    pub fn count_by_status(&self, favorite_id: Uuid) -> rusqlite::Result<StatusCounts> {
        let conn = self.conn.lock().unwrap();
        let mut counts = StatusCounts::default();
        let mut stmt = conn
            .prepare("SELECT status, COUNT(*) FROM files WHERE favorite_id = ?1 GROUP BY status")?;
        let rows = stmt.query_map(params![favorite_id.to_string()], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (s, c) = row?;
            match FileStatus::from_i64(s) {
                FileStatus::Ok => counts.ok = c as usize,
                FileStatus::Failed => counts.failed = c as usize,
            }
        }
        Ok(counts)
    }

    /// テスト用: ファイル名キー (normalize_path(&PathBuf) 結果) の key 生成ヘルパー。
    pub fn path_key(p: &Path) -> String {
        normalize_path(p)
    }
}

/// The marker/reset commit must survive before any Tantivy replacement. Restore the
/// connection policy once; a failure returns to the existing log/notice exit, without retry.
fn durable_rebuild_transaction(
    conn: &mut Connection,
    apply: impl FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<()>,
) -> rusqlite::Result<()> {
    let previous: i64 = conn.pragma_query_value(None, "synchronous", |row| row.get(0))?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    let result = (|| {
        let tx = conn.transaction()?;
        apply(&tx)?;
        tx.commit()
    })();
    let restore = conn.pragma_update(None, "synchronous", previous);
    result.and(restore)
}

// `row_to_filemeta` が受け取るカラム順。2 つの SELECT で使い回す。
// concat! は literal しか受けないので、列リスト部分をマクロで共有する。
macro_rules! filemeta_select_cols {
    () => {
        "path, favorite_id, favorite_root, kind, mtime, file_size, \
         indexed_at, index_version, index_generation, status"
    };
}

const FILEMETA_SELECT_SQL_NOT_OK: &str = concat!(
    "SELECT ",
    filemeta_select_cols!(),
    " FROM files WHERE status != 0"
);

const FILEMETA_SELECT_SQL_BY_PATH: &str = concat!(
    "SELECT ",
    filemeta_select_cols!(),
    " FROM files WHERE path = ?1"
);

const NOT_OK_PATHS_FOR_FAVORITE_SQL: &str =
    "SELECT path, status FROM files WHERE +favorite_id = ?1 AND status != 0";

fn not_ok_paths_for_favorites_sql(favorite_count: usize) -> String {
    format!(
        "SELECT path, favorite_id, status FROM files \
         WHERE status != 0 AND +favorite_id IN ({})",
        sql_in_placeholders(favorite_count),
    )
}

fn row_to_filemeta(row: &rusqlite::Row) -> rusqlite::Result<FileMeta> {
    let uuid_str: String = row.get(1)?;
    let favorite_id = Uuid::parse_str(&uuid_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let favorite_root: String = row.get(2)?;
    let kind_i: i64 = row.get(3)?;
    let status_i: i64 = row.get(9)?;
    Ok(FileMeta {
        path: row.get(0)?,
        favorite_id,
        favorite_root: PathBuf::from(favorite_root),
        kind: IndexKind::from_i64(kind_i),
        mtime: row.get(4)?,
        file_size: row.get(5)?,
        indexed_at: row.get(6)?,
        index_version: row.get(7)?,
        index_generation: row.get(8)?,
        status: FileStatus::from_i64(status_i),
    })
}

/// 既存の `files` テーブルが旧スキーマかを判定する (§19.8)。
///
/// 判定方針: `files` が存在し、かつ以下のいずれかに該当すれば旧版:
/// - 旧版の本文列 (`*_norm` 系) が残っている (INDEX_VERSION<=4 から 5 への移行)
/// - 旧 v1 の `all_text_norm` 列が残っている
/// - `index_version` 列の MIN 値が `INDEX_VERSION` より小さい
///
/// テーブルが存在しなければ `false` (新規作成なので rebuild 不要)。
fn needs_rebuild(conn: &Connection) -> rusqlite::Result<bool> {
    let has_table: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='files'",
            [],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    if !has_table {
        return Ok(false);
    }
    // 旧 *_norm 系の列がいずれかでも残っていれば旧スキーマ → rebuild。
    // INDEX_VERSION=5 で原文を Tantivy に移したため、これらは新スキーマでは存在しない。
    let mut stmt = conn.prepare("PRAGMA table_info(files)")?;
    let mut has_legacy_text_col = false;
    let rows = stmt.query_map([], |row| {
        let name: String = row.get(1)?;
        Ok(name)
    })?;
    for r in rows {
        let name = r?;
        if matches!(
            name.as_str(),
            "all_text_norm"
                | "name_norm"
                | "exif_norm"
                | "xmp_tweet_norm"
                | "png_prompt_norm"
                | "pdf_meta_norm"
                | "tags_norm"
        ) {
            has_legacy_text_col = true;
            break;
        }
    }
    drop(stmt);
    if has_legacy_text_col {
        return Ok(true);
    }
    // index_version が古い行が残っているケース (将来的な v5 → v6 移行用)。
    let min_ver: Option<i64> =
        conn.query_row("SELECT MIN(index_version) FROM files", [], |row| {
            row.get::<_, Option<i64>>(0)
        })?;
    Ok(matches!(min_ver, Some(v) if v < INDEX_VERSION))
}

fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    // INDEX_VERSION=5 以降、原文 (`*_norm` 列) は Tantivy 側 (`*_text` STORED) へ
    // 移したので、このテーブルは管理メタ + status のみを保持する。
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS files (
            path              TEXT PRIMARY KEY,
            favorite_id       TEXT NOT NULL,
            favorite_root     TEXT NOT NULL,
            kind              INTEGER NOT NULL DEFAULT 1,
            mtime             INTEGER NOT NULL,
            file_size         INTEGER NOT NULL,
            indexed_at        INTEGER NOT NULL,
            index_version     INTEGER NOT NULL,
            index_generation  INTEGER NOT NULL,
            status            INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_files_fav       ON files(favorite_id);
         CREATE INDEX IF NOT EXISTS idx_files_fav_path ON files(favorite_id, path);
         CREATE INDEX IF NOT EXISTS idx_files_fav_mtime ON files(favorite_id, mtime);
         CREATE INDEX IF NOT EXISTS idx_files_fav_kind  ON files(favorite_id, kind);
         CREATE INDEX IF NOT EXISTS idx_files_status    ON files(status) WHERE status != 0;",
    )?;
    Ok(())
}

fn init_index_state_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS index_state (
            key   TEXT PRIMARY KEY,
            value INTEGER NOT NULL
         );",
    )?;
    Ok(())
}

/// 旧行の保存 root と現在の補修先を、行の変更と同じ transaction で失効させる。
fn invalidate_scan_roots_for_rows(
    conn: &Connection,
    select: &str,
    values: impl rusqlite::Params,
    affected_roots: &[String],
) -> rusqlite::Result<()> {
    let roots = conn
        .prepare(select)?
        .query_map(values, |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for root in roots
        .iter()
        .map(|root| crate::metadata_ownership::root_key(Path::new(root)))
        .chain(affected_roots.iter().cloned())
    {
        conn.execute("DELETE FROM scanned_once WHERE root = ?1", [root])?;
    }
    Ok(())
}

fn init_scanned_once_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS scanned_once (
        root TEXT PRIMARY KEY,
        fingerprint TEXT NOT NULL
    );",
    )
}

/// `IN (?1,?2,…?N)` 用の placeholder 文字列を生成する。
/// rusqlite には配列バインドが無いので各 IN 句で個別に組み立てる必要がある。
/// お気に入り / path 一括取得など小さい N (< 数百) 専用。
fn sql_in_placeholders(n: usize) -> String {
    (0..n)
        .map(|i| format!("?{}", i + 1))
        .collect::<Vec<_>>()
        .join(",")
}

fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// favorite 単位の status 別カウント (§8.4 の UI 表示で使用)。
#[derive(Default, Debug, Clone, Copy)]
pub struct StatusCounts {
    pub ok: usize,
    pub failed: usize,
}

impl StatusCounts {
    pub fn total(self) -> usize {
        self.ok + self.failed
    }
    /// インデックスされた有効件数 (検索結果に含まれうる)
    pub fn indexed(self) -> usize {
        self.ok
    }
}

// -----------------------------------------------------------------------
// tests
// -----------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn tmp_db() -> (TempDir, FtsMetaDb) {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("fts_meta.db");
        let db = FtsMetaDb::open_at(&db_path).unwrap();
        (dir, db)
    }

    #[test]
    fn create_and_list_empty() {
        let (_tmp, db) = tmp_db();
        let id = Uuid::new_v4();
        assert!(db.list_favorite_files(id).unwrap().is_empty());
        assert!(db.list_not_ok().unwrap().is_empty());
    }

    #[test]
    fn scanned_once_legacy_open_preserves_released_rows_without_a_marker() {
        let (tmp, db) = tmp_db();
        let id = Uuid::new_v4();
        db.upsert_meta_ok(
            "c:/images/a.jpg",
            id,
            Path::new("c:/images"),
            IndexKind::Image,
            1,
            2,
        )
        .unwrap();
        drop(db);
        let conn = Connection::open(tmp.path().join("fts_meta.db")).unwrap();
        conn.execute_batch("DROP TABLE scanned_once").unwrap();
        drop(conn);
        let reopened = FtsMetaDb::open_at(&tmp.path().join("fts_meta.db")).unwrap();
        assert!(!reopened.rebuilt_on_open());
        assert!(reopened.get("c:/images/a.jpg").unwrap().is_some());
        assert_eq!(reopened.scanned_once("c:/images").unwrap(), None);
        reopened
            .mark_scanned_once("c:/images", "fingerprint")
            .unwrap();
        assert_eq!(
            reopened.scanned_once("c:/images").unwrap().as_deref(),
            Some("fingerprint")
        );
    }

    #[test]
    fn scanned_once_rebuild_clears_immediately_and_blocks_late_complete() {
        let (tmp, db) = tmp_db();
        db.mark_scanned_once("c:/images", "fingerprint").unwrap();
        db.request_item_index_rebuild().unwrap();
        assert_eq!(db.scanned_once("c:/images").unwrap(), None);
        db.mark_scanned_once("c:/images", "late complete").unwrap();
        assert_eq!(db.scanned_once("c:/images").unwrap(), None);
        drop(db);
        let reopened = FtsMetaDb::open_at(&tmp.path().join("fts_meta.db")).unwrap();
        assert!(!reopened.rebuilt_on_open());
        assert_eq!(reopened.scanned_once("c:/images").unwrap(), None);
    }

    #[test]
    fn scanned_once_forced_store_recreation_clears_same_open() {
        let (tmp, db) = tmp_db();
        db.mark_scanned_once("c:/images", "fingerprint").unwrap();
        drop(db);
        let reopened = FtsMetaDb::open_at_with_tantivy_rebuild_requirement(
            &tmp.path().join("fts_meta.db"),
            true,
        )
        .unwrap();
        assert_eq!(reopened.scanned_once("c:/images").unwrap(), None);
        assert!(reopened.tantivy_rebuild_pending().unwrap());
    }

    #[test]
    fn full_scan_preparation_invalidates_only_other_fingerprints_in_this_root() {
        let (_tmp, db) = tmp_db();
        db.mark_scanned_once("c:/images", "original").unwrap();
        db.mark_scanned_once("c:/other", "original").unwrap();
        db.prepare_full_scan("c:/images", "original").unwrap();
        assert_eq!(
            db.scanned_once("c:/images").unwrap().as_deref(),
            Some("original")
        );
        db.prepare_full_scan("c:/missing", "changed").unwrap();
        assert_eq!(db.scanned_once("c:/missing").unwrap(), None);
        db.prepare_full_scan("c:/images", "changed").unwrap();
        assert_eq!(db.scanned_once("c:/images").unwrap(), None);
        assert_eq!(
            db.scanned_once("c:/other").unwrap().as_deref(),
            Some("original")
        );
    }

    /// 新規 DB 作成後に `PRAGMA user_version` が `INDEX_VERSION` と一致すること。
    /// これにより次回 open 時は needs_rebuild の MIN スキャンがスキップされる (起動高速化)。
    #[test]
    fn open_sets_user_version_to_index_version() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("fts_meta.db");
        {
            let _db = FtsMetaDb::open_at(&db_path).unwrap();
        } // close
        // 直接 SQLite を開いて user_version を読む
        let conn = Connection::open(&db_path).unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, INDEX_VERSION);
    }

    #[test]
    fn opening_v10_requires_caption_schema_rebuild_and_clears_scan_marker() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("fts_meta.db");
        let db = FtsMetaDb::open_at(&db_path).unwrap();
        db.upsert_meta_ok(
            "c:/fav/a.jpg",
            Uuid::new_v4(),
            Path::new("C:/fav"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        db.mark_scanned_once("c:/fav", "v10-fingerprint").unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute_batch("UPDATE files SET index_version=10; PRAGMA user_version=10;")
            .unwrap();
        drop(db);
        let reopened = FtsMetaDb::open_at(&db_path).unwrap();
        assert!(reopened.rebuilt_on_open);
        assert!(reopened.get("c:/fav/a.jpg").unwrap().is_none());
        assert!(reopened.scanned_once("c:/fav").unwrap().is_none());
        assert_eq!(
            reopened
                .conn
                .lock()
                .unwrap()
                .pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
                .unwrap(),
            INDEX_VERSION
        );
    }

    /// 初回 open で `application_id` が `HOUSEKEEPING_VERSION` に設定され、
    /// 2 回目以降の open では VACUUM がスキップされる。
    #[test]
    fn opening_v11_requires_transcript_schema_rebuild_and_clears_scan_marker() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("fts_meta.db");
        let db = FtsMetaDb::open_at(&db_path).unwrap();
        db.upsert_meta_ok(
            "c:/fav/a.jpg",
            Uuid::new_v4(),
            Path::new("C:/fav"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        db.mark_scanned_once("c:/fav", "v11-fingerprint").unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute_batch("UPDATE files SET index_version=11; PRAGMA user_version=11;")
            .unwrap();
        drop(db);
        let reopened = FtsMetaDb::open_at(&db_path).unwrap();
        assert!(reopened.rebuilt_on_open);
        assert!(reopened.get("c:/fav/a.jpg").unwrap().is_none());
        assert!(reopened.scanned_once("c:/fav").unwrap().is_none());
        assert_eq!(
            reopened
                .conn
                .lock()
                .unwrap()
                .pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0))
                .unwrap(),
            INDEX_VERSION
        );
    }

    /// 初回 open で `application_id` が `HOUSEKEEPING_VERSION` に設定され、
    /// 2 回目以降の open では VACUUM がスキップされる。
    #[test]
    fn housekeeping_marker_set_after_explicit_run() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("fts_meta.db");
        let db = FtsMetaDb::open_at(&db_path).unwrap();
        // 起動経路で自動実行されないことを確認
        {
            let conn = Connection::open(&db_path).unwrap();
            let app_id: i32 = conn
                .query_row("PRAGMA application_id", [], |r| r.get(0))
                .unwrap_or(0);
            assert_eq!(app_id, 0, "open_at だけでは housekeeping は走らない");
        }
        // 明示的に走らせると marker が立つ
        db.run_housekeeping_if_needed(&db_path);
        drop(db);
        let conn = Connection::open(&db_path).unwrap();
        let app_id: i32 = conn
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .unwrap();
        assert_eq!(app_id, HOUSEKEEPING_VERSION);
    }

    /// user_version が古ければ MIN スキャン経路が走り、rebuild 判定が機能すること。
    #[test]
    fn legacy_db_without_user_version_triggers_check() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("fts_meta.db");
        // 既存スキーマの DB を用意して user_version を古くしておく
        {
            let _db = FtsMetaDb::open_at(&db_path).unwrap();
        }
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch("PRAGMA user_version = 0;").unwrap();
        }
        // もう一度 open → user_version が古いので check 経路を通るが、
        // 実スキーマは最新なので rebuild はされず、最終的に user_version は INDEX_VERSION に戻る
        {
            let _db = FtsMetaDb::open_at(&db_path).unwrap();
        }
        let conn = Connection::open(&db_path).unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, INDEX_VERSION);
    }

    #[test]
    fn upsert_meta_ok_writes_status_ok() {
        let (_tmp, db) = tmp_db();
        let fav = Uuid::new_v4();
        let root = PathBuf::from("C:/photos");
        let gen1 = db
            .upsert_meta_ok("c:/photos/a.jpg", fav, &root, IndexKind::Image, 100, 2048)
            .unwrap();
        assert_eq!(gen1, 1, "初回 ingest の generation は 1");

        let got = db.get("c:/photos/a.jpg").unwrap().unwrap();
        assert_eq!(got.status, FileStatus::Ok);
        assert_eq!(got.kind, IndexKind::Image);
        assert_eq!(got.index_generation, 1);
        assert_eq!(got.favorite_id, fav);

        let gen2 = db
            .upsert_meta_ok("c:/photos/a.jpg", fav, &root, IndexKind::Image, 200, 2100)
            .unwrap();
        assert_eq!(gen2, 2, "再 ingest で generation が増える");
        let got = db.get("c:/photos/a.jpg").unwrap().unwrap();
        assert_eq!(got.status, FileStatus::Ok);
    }

    #[test]
    fn delete_paths_physically_removes_rows() {
        let (_tmp, db) = tmp_db();
        let fav = Uuid::new_v4();
        let root = PathBuf::from("C:/p");
        db.upsert_meta_ok("c:/p/1.jpg", fav, &root, IndexKind::Image, 1, 10)
            .unwrap();
        db.upsert_meta_ok("c:/p/2.jpg", fav, &root, IndexKind::Image, 2, 20)
            .unwrap();

        let deleted = db.delete_paths(&["c:/p/1.jpg".to_string()]).unwrap();
        assert_eq!(deleted, 1);
        assert!(db.get("c:/p/1.jpg").unwrap().is_none());
        assert!(db.get("c:/p/2.jpg").unwrap().is_some());
    }

    #[test]
    fn delete_all_for_favorite_clears_rows() {
        let (_tmp, db) = tmp_db();
        let fav_a = Uuid::new_v4();
        let fav_b = Uuid::new_v4();
        let root_a = PathBuf::from("C:/a");
        let root_b = PathBuf::from("C:/b");
        db.upsert_meta_ok("c:/a/1.jpg", fav_a, &root_a, IndexKind::Image, 1, 1)
            .unwrap();
        db.upsert_meta_ok("c:/a/2.jpg", fav_a, &root_a, IndexKind::Image, 2, 2)
            .unwrap();
        db.upsert_meta_ok("c:/b/1.jpg", fav_b, &root_b, IndexKind::Image, 3, 3)
            .unwrap();

        let removed = db.delete_all_for_favorite(fav_a).unwrap();
        assert_eq!(removed, 2);
        assert!(db.list_favorite_files(fav_a).unwrap().is_empty());
        assert_eq!(db.list_favorite_files(fav_b).unwrap().len(), 1);
    }

    #[test]
    fn list_favorite_files_returns_only_ok() {
        let (_tmp, db) = tmp_db();
        let fav = Uuid::new_v4();
        let root = PathBuf::from("C:/a");
        db.upsert_meta_ok("c:/a/1.jpg", fav, &root, IndexKind::Image, 1, 1)
            .unwrap();
        db.upsert_meta_ok("c:/a/2.jpg", fav, &root, IndexKind::Image, 2, 2)
            .unwrap();
        db.mark_failed("c:/a/2.jpg").unwrap();

        let ok = db.list_favorite_files(fav).unwrap();
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].0, "c:/a/1.jpg");
    }

    #[test]
    fn list_not_ok_returns_only_failed() {
        let (_tmp, db) = tmp_db();
        let fav = Uuid::new_v4();
        let root = PathBuf::from("C:/x");
        db.upsert_meta_ok("c:/x/1.jpg", fav, &root, IndexKind::Image, 1, 1)
            .unwrap();
        db.upsert_meta_ok("c:/x/2.jpg", fav, &root, IndexKind::Image, 2, 2)
            .unwrap();
        db.mark_failed("c:/x/2.jpg").unwrap();

        let not_ok = db.list_not_ok().unwrap();
        assert_eq!(not_ok.len(), 1);
        assert_eq!(not_ok[0].status, FileStatus::Failed);
        assert_eq!(not_ok[0].path, "c:/x/2.jpg");
    }

    #[test]
    fn count_ok_grouped_by_favorite_returns_only_ok() {
        let (_tmp, db) = tmp_db();
        let fav_a = Uuid::new_v4();
        let fav_b = Uuid::new_v4();
        let root_a = PathBuf::from("C:/a");
        let root_b = PathBuf::from("C:/b");
        for i in 1..=3 {
            db.upsert_meta_ok(
                &format!("c:/a/{i}.jpg"),
                fav_a,
                &root_a,
                IndexKind::Image,
                i,
                i,
            )
            .unwrap();
        }
        db.mark_failed("c:/a/3.jpg").unwrap();
        db.upsert_meta_ok("c:/b/1.jpg", fav_b, &root_b, IndexKind::Image, 1, 1)
            .unwrap();
        let fav_c = Uuid::new_v4();
        db.upsert_meta_ok(
            "c:/c/1.jpg",
            fav_c,
            &PathBuf::from("C:/c"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        db.mark_failed("c:/c/1.jpg").unwrap();

        let counts = db.count_ok_grouped_by_favorite().unwrap();
        assert_eq!(counts.get(&fav_a), Some(&2));
        assert_eq!(counts.get(&fav_b), Some(&1));
        assert!(
            !counts.contains_key(&fav_c),
            "fav_c は ok 0 件なのでキー出ない"
        );
    }

    #[test]
    fn list_not_ok_paths_for_favorites_filters_by_fav_and_status() {
        let (_tmp, db) = tmp_db();
        let fav_a = Uuid::new_v4();
        let fav_b = Uuid::new_v4();
        let fav_c = Uuid::new_v4();
        let root_a = PathBuf::from("C:/a");
        let root_b = PathBuf::from("C:/b");
        let root_c = PathBuf::from("C:/c");

        db.upsert_meta_ok("c:/a/1.jpg", fav_a, &root_a, IndexKind::Image, 1, 1)
            .unwrap();
        db.upsert_meta_ok("c:/a/2.jpg", fav_a, &root_a, IndexKind::Image, 2, 2)
            .unwrap();
        db.mark_failed("c:/a/2.jpg").unwrap();
        db.upsert_meta_ok("c:/b/1.jpg", fav_b, &root_b, IndexKind::Image, 1, 1)
            .unwrap();
        db.mark_failed("c:/b/1.jpg").unwrap();
        db.upsert_meta_ok("c:/c/1.jpg", fav_c, &root_c, IndexKind::Image, 1, 1)
            .unwrap();
        db.mark_failed("c:/c/1.jpg").unwrap();

        let rows = db.list_not_ok_paths_for_favorites(&[fav_a, fav_b]).unwrap();
        assert_eq!(rows.len(), 2);
        for (path, fav, _) in &rows {
            assert!(*fav == fav_a || *fav == fav_b, "unexpected fav for {path}");
        }

        let empty_in: Vec<Uuid> = Vec::new();
        let empty_out = db.list_not_ok_paths_for_favorites(&empty_in).unwrap();
        assert!(empty_out.is_empty());

        let paths: Vec<_> = rows.iter().map(|(p, _, _)| p.as_str()).collect();
        assert!(!paths.contains(&"c:/a/1.jpg"));
    }

    fn assert_not_ok_uses_status_index(favorite_count: usize, single: bool) {
        // 新規 DB と既存 DB への追加では、競合する索引の作成順が異なる。
        for appended in [false, true] {
            for analyzed in [false, true] {
                let (_tmp, db) = tmp_db();
                let conn = db.conn.lock().unwrap();
                conn.execute(
                    "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<1000)
                     INSERT INTO files(path,favorite_id,favorite_root,kind,mtime,file_size,indexed_at,index_version,index_generation,status)
                     SELECT 'c:/x/'||i||'.jpg',?1,'c:/x',0,1,1,1,?2,1,CASE WHEN i%100=0 THEN 2 ELSE 0 END FROM n",
                    params![Uuid::from_u128(1).to_string(), INDEX_VERSION],
                ).unwrap();
                if appended {
                    conn.execute_batch("DROP INDEX idx_files_fav_path; CREATE INDEX idx_files_fav_path ON files(favorite_id,path)").unwrap();
                }
                if analyzed {
                    conn.execute_batch("ANALYZE").unwrap();
                }
                let sql = if single {
                    NOT_OK_PATHS_FOR_FAVORITE_SQL.to_owned()
                } else {
                    not_ok_paths_for_favorites_sql(favorite_count)
                };
                let values: Vec<_> = (1..=favorite_count)
                    .map(|i| Uuid::from_u128(i as u128).to_string())
                    .collect();
                let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
                let plan = stmt
                    .query_map(rusqlite::params_from_iter(&values), |r| {
                        r.get::<_, String>(3)
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap()
                    .join("; ");
                assert!(
                    plan.contains("USING INDEX idx_files_status"),
                    "appended={appended}, analyzed={analyzed}: {plan}"
                );
                assert!(!plan.contains("idx_files_fav_path"), "{plan}");
                assert_eq!(
                    conn.query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE name='idx_files_fav_path'",
                        [],
                        |r| r.get::<_, i64>(0)
                    )
                    .unwrap(),
                    1
                );
            }
        }
    }

    #[test]
    fn list_not_ok_paths_for_favorites_uses_partial_status_index_with_fav_path_index() {
        for count in [1, 2, 12] {
            assert_not_ok_uses_status_index(count, false);
        }
    }

    #[test]
    fn list_not_ok_paths_uses_partial_status_index_with_fav_path_index() {
        assert_not_ok_uses_status_index(1, true);
    }

    #[test]
    fn streaming_path_owners_reports_invalid_text_without_changing_rows() {
        let (_tmp, db) = tmp_db();
        let id = Uuid::new_v4();
        db.upsert_meta_ok(
            "c:/x/valid.jpg",
            id,
            Path::new("c:/x"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        db.upsert_meta_ok(
            "c:/x/invalid.jpg",
            id,
            Path::new("c:/x"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        db.conn
            .lock()
            .unwrap()
            .execute(
                "UPDATE files SET favorite_id=x'ff' WHERE path='c:/x/invalid.jpg'",
                [],
            )
            .unwrap();
        let mut visited = 0;
        assert!(db.for_each_path_owner(|_, _| visited += 1).is_err());
        assert_eq!(visited, 1);
        assert!(db.get("c:/x/valid.jpg").unwrap().is_some());
        assert_eq!(
            db.conn
                .lock()
                .unwrap()
                .query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn count_by_status_groups() {
        let (_tmp, db) = tmp_db();
        let fav = Uuid::new_v4();
        let root = PathBuf::from("C:/y");
        for i in 0..5 {
            db.upsert_meta_ok(
                &format!("c:/y/{}.jpg", i),
                fav,
                &root,
                IndexKind::Image,
                i,
                1,
            )
            .unwrap();
        }
        db.mark_failed("c:/y/2.jpg").unwrap();
        db.mark_failed("c:/y/3.jpg").unwrap();

        let c = db.count_by_status(fav).unwrap();
        assert_eq!(c.ok, 3);
        assert_eq!(c.failed, 2);
        assert_eq!(c.total(), 5);
        assert_eq!(c.indexed(), 3);
    }

    #[test]
    fn opening_v5_db_full_rebuilds_at_v8() {
        // docs §14-8: かつて `5 => false` 特例で v5→v6 の in-place 移行 (status 値の降格) を
        // 許していたが、INDEX_VERSION=8 で Tantivy に新フィールド (sidecar_text) を足したため、
        // pre-8 の DB は fts_meta も drop + 全再構築させる (Tantivy だけ wipe されて fts_meta が
        // 残ると空索引が埋まらない)。よって v5 DB を開くと旧行は消える。
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("fts_meta.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            // v5 スキーマ (= 現スキーマと列構造同じ)。index_version=5 で seed。
            conn.execute_batch(
                "CREATE TABLE files (
                    path              TEXT PRIMARY KEY,
                    favorite_id       TEXT NOT NULL,
                    favorite_root     TEXT NOT NULL,
                    kind              INTEGER NOT NULL,
                    mtime             INTEGER NOT NULL,
                    file_size         INTEGER NOT NULL,
                    indexed_at        INTEGER NOT NULL,
                    index_version     INTEGER NOT NULL,
                    index_generation  INTEGER NOT NULL,
                    status            INTEGER NOT NULL
                 );
                 PRAGMA user_version = 5;",
            )
            .unwrap();
            let fav = Uuid::new_v4().to_string();
            for (path, status) in [
                ("c:/a/ok.jpg", 0),
                ("c:/a/pending.jpg", 1),
                ("c:/a/failed.jpg", 2),
                ("c:/a/tomb.jpg", 3),
            ] {
                conn.execute(
                    "INSERT INTO files VALUES (?1, ?2, 'C:/a', 1, 0, 0, 0, 5, 1, ?3)",
                    params![path, fav, status],
                )
                .unwrap();
            }
        }
        let db = FtsMetaDb::open_at(&db_path).unwrap();
        // 旧行は全 drop されている
        for p in [
            "c:/a/ok.jpg",
            "c:/a/pending.jpg",
            "c:/a/failed.jpg",
            "c:/a/tomb.jpg",
        ] {
            assert!(
                db.get(p).unwrap().is_none(),
                "v5 DB は全再構築で drop されるはず: {p}"
            );
        }
        // 新規 upsert は通る (再構築後のスキーマは健全)
        let fav = Uuid::new_v4();
        db.upsert_meta_ok(
            "c:/a/new.jpg",
            fav,
            std::path::Path::new("C:/a"),
            IndexKind::Image,
            0,
            0,
        )
        .unwrap();
        assert!(db.get("c:/a/new.jpg").unwrap().is_some());
    }

    #[test]
    fn opening_old_schema_db_drops_and_rebuilds() {
        // §19.8 マイグレーション回帰: 旧版の `*_norm` 列を持つ DB を開いたら自動で
        // drop → recreate する (INDEX_VERSION=5 で原文を Tantivy 側に移した移行)。
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("fts_meta.db");

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE files (
                    path TEXT PRIMARY KEY,
                    favorite_id TEXT NOT NULL,
                    favorite_root TEXT NOT NULL,
                    mtime INTEGER NOT NULL,
                    file_size INTEGER NOT NULL,
                    indexed_at INTEGER NOT NULL,
                    index_version INTEGER NOT NULL,
                    index_generation INTEGER NOT NULL,
                    status INTEGER NOT NULL,
                    all_text_norm TEXT NOT NULL DEFAULT ''
                 );",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO files (path, favorite_id, favorite_root, mtime, file_size,
                 indexed_at, index_version, index_generation, status, all_text_norm)
                 VALUES ('c:/old.jpg', ?1, 'C:/', 1, 1, 1, 1, 1, 0, 'legacy')",
                params![Uuid::new_v4().to_string()],
            )
            .unwrap();
        }

        let db = FtsMetaDb::open_at(&db_path).unwrap();
        assert!(db.get("c:/old.jpg").unwrap().is_none(), "旧データは消えた");

        // 新しい upsert_meta_ok が通る
        let fav = Uuid::new_v4();
        db.upsert_meta_ok(
            "c:/new.jpg",
            fav,
            std::path::Path::new("C:/"),
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        let row = db.get("c:/new.jpg").unwrap().unwrap();
        assert_eq!(row.path, "c:/new.jpg");
        assert_eq!(row.status, FileStatus::Ok);
    }

    #[test]
    fn opening_v4_schema_with_norm_columns_triggers_rebuild() {
        // INDEX_VERSION=4 → 5 移行: per-source `*_norm` 列を持つ DB を開くと rebuild される。
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("fts_meta.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE files (
                    path              TEXT PRIMARY KEY,
                    favorite_id       TEXT NOT NULL,
                    favorite_root     TEXT NOT NULL,
                    kind              INTEGER NOT NULL DEFAULT 1,
                    mtime             INTEGER NOT NULL,
                    file_size         INTEGER NOT NULL,
                    indexed_at        INTEGER NOT NULL,
                    index_version     INTEGER NOT NULL,
                    index_generation  INTEGER NOT NULL,
                    status            INTEGER NOT NULL,
                    name_norm         TEXT NOT NULL DEFAULT '',
                    exif_norm         TEXT NOT NULL DEFAULT '',
                    xmp_tweet_norm    TEXT NOT NULL DEFAULT '',
                    png_prompt_norm   TEXT NOT NULL DEFAULT '',
                    pdf_meta_norm     TEXT NOT NULL DEFAULT '',
                    tags_norm         TEXT NOT NULL DEFAULT ''
                 );",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO files VALUES ('c:/v4.jpg', ?1, 'C:/', 1, 1, 1, 1, 4, 1, 0, '', '', '', '', '', '')",
                params![Uuid::new_v4().to_string()],
            )
            .unwrap();
        }
        let db = FtsMetaDb::open_at(&db_path).unwrap();
        assert!(db.get("c:/v4.jpg").unwrap().is_none(), "v4 行は消えた");
        assert!(db.rebuilt_on_open(), "rebuilt フラグが true");
    }

    #[test]
    fn opening_fresh_db_does_not_trigger_rebuild() {
        let dir = TempDir::new().unwrap();
        let db = FtsMetaDb::open_at(&dir.path().join("fresh.db")).unwrap();
        assert!(db.list_not_ok().unwrap().is_empty());
        assert!(!db.rebuilt_on_open());
    }
}
