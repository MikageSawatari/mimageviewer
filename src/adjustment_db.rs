//! 画像補正のページ個別設定を永続管理する。
//!
//! `%APPDATA%/mimageviewer/adjustment.db` に `page_params` テーブルとして保存する。
//! 旧 (v0.6.0 開発版) の `presets` テーブル / preset_idx 方式は廃止。
//! 表示時の有効パラメータは `page_params.get(page) ?? settings.global_preset`。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::adjustment::AdjustParams;
use crate::settings::FavoriteViewState;

/// 補正設定 DB ハンドル。
pub struct AdjustmentDb {
    conn: rusqlite::Connection,
}

/// 同じトランザクションで確定した、ページキーごとの保存値の前後。
#[derive(Clone, Debug, PartialEq)]
pub struct PageParamStoreChange {
    pub page_key: String,
    pub before: Option<AdjustParams>,
    pub after: Option<AdjustParams>,
}

#[derive(Debug)]
pub enum PageParamWriteError {
    Sqlite(rusqlite::Error),
    /// Undo に必要な原本を読めない場合は、書き込み全体を行わない。
    Unreadable {
        page_key: String,
        source: serde_json::Error,
    },
}

impl std::fmt::Display for PageParamWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(error) => write!(f, "{error}"),
            Self::Unreadable { page_key, source } => {
                write!(f, "page_params JSON is invalid for {page_key}: {source}")
            }
        }
    }
}

impl std::error::Error for PageParamWriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(error) => Some(error),
            Self::Unreadable { source, .. } => Some(source),
        }
    }
}

impl From<rusqlite::Error> for PageParamWriteError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl AdjustmentDb {
    pub(crate) fn favorite_view_for_copy(
        &self,
        id: Uuid,
    ) -> Result<Option<FavoriteViewState>, String> {
        use rusqlite::OptionalExtension;
        self.conn
            .query_row(
                "SELECT state_json FROM favorite_view_states WHERE favorite_id=?1",
                [id.to_string()],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .map(|json| serde_json::from_str(&json).map_err(|e| e.to_string()))
            .transpose()
    }
    pub(crate) fn copy_favorite_view_for_zip(
        &self,
        old: Uuid,
        new: Uuid,
        phase: crate::image_folder_zip_metadata::CopyPhase,
    ) -> crate::image_folder_zip_metadata::CopyReply {
        self.favorite_view_for_copy(old)?;
        self.favorite_view_for_copy(new)?;
        crate::image_folder_zip_metadata::copy_rows_on(
            &self.conn,
            "favorite_view_states",
            "favorite_id",
            &old.to_string(),
            &new.to_string(),
            phase,
            |_, _| Ok(()),
        )
    }
    /// DB を開く (なければ作成)。旧スキーマが残っていれば破棄して作り直す。
    pub fn open() -> Result<Self, rusqlite::Error> {
        Self::open_at(&Self::db_path())
    }

    pub fn open_readonly() -> Result<Self, rusqlite::Error> {
        let conn = rusqlite::Connection::open_with_flags(
            Self::db_path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )?;
        conn.pragma_update(None, "query_only", true)?;
        Ok(Self { conn })
    }

    /// 任意のパスで DB を開く。テスト・統合テスト用。
    /// 通常のランタイムパス (`%APPDATA%/mimageviewer/adjustment.db`) を使いたい場合は
    /// 引数なしの [`open`] を使うこと。
    pub fn open_at(path: &Path) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = rusqlite::Connection::open(path)?;
        // 未リリース機能なのでマイグレーションは行わず旧テーブルを破棄する。
        //
        // `sidecar_sync`: サイドカー (mimageviewer.dat) を最後に import した時の
        // ファイル mtime を folder_key ごとに記録する。フォルダ切替の度に
        // `fs::metadata(sidecar)` で取った mtime と突き合わせ、一致するなら
        // `read_to_string` + parse + import をまるごとスキップするための fast-path。
        // フォルダ移動・外部ツールでサイドカーを更新したケースだけ slow-path に落ちる。
        // 未リリース機能なので旧 `presets` / `page_presets` は無条件に捨てる。
        conn.execute_batch(
            "DROP TABLE IF EXISTS presets;
             DROP TABLE IF EXISTS page_presets;
             CREATE TABLE IF NOT EXISTS page_params (
                page_path TEXT PRIMARY KEY,
                params_json TEXT NOT NULL
             );",
        )?;

        // sidecar_sync は「旧スキーマ (`synced_at INTEGER NOT NULL` あり) のとき
        // **だけ** 捨てて作り直す」。毎回 DROP すると再起動ごとに mtime キャッシュが
        // 吹っ飛び、各フォルダ初回訪問でサイドカー import が再実行されてしまう
        // (Codex P3)。旧 schema 判定は PRAGMA table_info で列の有無を見る。
        let has_legacy_synced_at = {
            let mut stmt = conn.prepare("PRAGMA table_info(sidecar_sync)")?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .filter_map(Result::ok)
                .collect();
            cols.iter().any(|c| c == "synced_at")
        };
        if has_legacy_synced_at {
            conn.execute_batch("DROP TABLE IF EXISTS sidecar_sync;")?;
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sidecar_sync (
                folder_key    TEXT PRIMARY KEY,
                sidecar_mtime INTEGER NOT NULL
             );",
        )?;

        // お気に入り単位の標準パラメータ。
        // 削除済みお気に入りの行は残っても解決で `find_nearest_favorite` が None を返すため
        // 無害。起動時に `prune_favorite_params` で掃除する。
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS favorite_params (
                favorite_id TEXT PRIMARY KEY,
                params_json TEXT NOT NULL
             );",
        )?;
        // 出荷済みテーブルには触れず、新規テーブルだけを足す。行の存在が独自状態を表す。
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS favorite_view_states (
                favorite_id TEXT PRIMARY KEY,
                state_json TEXT NOT NULL
             );",
        )?;
        Ok(Self { conn })
    }

    pub fn db_path() -> PathBuf {
        crate::data_dir::get().join("adjustment.db")
    }

    #[cfg(test)]
    pub(crate) fn total_changes_for_test(&self) -> i64 {
        self.conn
            .query_row("SELECT total_changes()", [], |row| row.get(0))
            .unwrap()
    }

    /// ページのパラメータを取得する。未登録なら None。
    pub fn get_page_params(&self, page_key: &str) -> Option<AdjustParams> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT params_json FROM page_params WHERE page_path = ?1")
            .ok()?;
        let json: String = stmt.query_row([page_key], |row| row.get(0)).ok()?;
        serde_json::from_str(&json).ok()
    }

    /// Strict page read used by request/response adapters that must surface DB failures.
    pub(crate) fn get_page_params_checked(
        &self,
        page_key: &str,
    ) -> Result<Option<AdjustParams>, String> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT params_json FROM page_params WHERE page_path = ?1")
            .map_err(|error| format!("page_params query prepare failed: {error}"))?;
        let raw = match stmt.query_row([page_key], |row| row.get::<_, String>(0)) {
            Ok(raw) => raw,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(error) => return Err(format!("page_params query failed: {error}")),
        };
        serde_json::from_str(&raw)
            .map(Some)
            .map_err(|error| format!("page_params JSON is invalid: {error}"))
    }

    /// ページのパラメータを書き込む。
    ///
    /// 削除判定 (個別保存する意味があるか) は呼び出し側の責務。
    /// 旧バージョンでは `params.is_removable()` で内部的に削除に振り分けていたが、
    /// グローバルが非デフォルトのとき「個別で AI を OFF にする」上書きを保存したい
    /// ケースを取り逃すため、is_removable 判定を呼び出し側 (`App::set_page_params`) に
    /// 移した。明示的に削除したいときは `remove_page_params` を呼ぶこと。
    pub fn set_page_params(
        &self,
        page_key: &str,
        params: &AdjustParams,
    ) -> Result<(), rusqlite::Error> {
        let _page_edit_write =
            crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin_for_key(page_key);
        let json = serde_json::to_string(params).unwrap_or_default();
        self.conn.execute(
            "INSERT INTO page_params (page_path, params_json) VALUES (?1, ?2)
             ON CONFLICT(page_path) DO UPDATE SET params_json = ?2",
            rusqlite::params![page_key, json],
        )?;
        Ok(())
    }

    /// ページのパラメータ個別設定を削除する。
    pub fn remove_page_params(&self, page_key: &str) -> Result<(), rusqlite::Error> {
        let _page_edit_write =
            crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin_for_key(page_key);
        self.conn
            .execute("DELETE FROM page_params WHERE page_path = ?1", [page_key])?;
        Ok(())
    }

    pub fn copy_page_params_key(
        &self,
        from_key: &str,
        to_key: &str,
    ) -> Result<(), rusqlite::Error> {
        let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
        if from_key == to_key {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO page_params (page_path, params_json)
             SELECT ?2, params_json FROM page_params WHERE page_path = ?1
             ON CONFLICT(page_path) DO UPDATE SET params_json = excluded.params_json",
            rusqlite::params![from_key, to_key],
        )?;
        Ok(())
    }

    pub fn move_page_params_key(
        &self,
        from_key: &str,
        to_key: &str,
    ) -> Result<(), rusqlite::Error> {
        if from_key == to_key {
            return Ok(());
        }
        self.copy_page_params_key(from_key, to_key)?;
        self.remove_page_params(from_key)
    }

    /// 書き込みと削除を同じトランザクションで確定し、対象キーだけを失効させる。
    /// `capture_before` の場合だけ前値を復号し、同値・未登録を含む全対象キーの前後を返す。
    /// 同じキーが複数回現れる場合も、操作前と最後の書き込みの値を 1 件にまとめる。
    /// 通常の編集では従来どおり書き込みだけを行い、空の Vec を返す。
    pub fn apply_page_param_writes(
        &mut self,
        writes: &[(String, Option<AdjustParams>)],
        capture_before: bool,
    ) -> Result<Vec<PageParamStoreChange>, PageParamWriteError> {
        let keys: Vec<_> = writes.iter().map(|(key, _)| key.clone()).collect();
        let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin_for_keys(&keys);
        let tx = self.conn.transaction()?;
        let mut before = HashMap::new();
        if capture_before {
            // 上書き対象は、書く前に集合として 1 文で読む。削除だけのキーは
            // DELETE RETURNING が原本を返すので、ここでは読まない。
            for (key, params) in writes {
                if params.is_some() {
                    before.insert(key.clone(), None);
                }
            }
            if !before.is_empty() {
                let set_keys: Vec<_> = before.keys().collect();
                let key_json = serde_json::to_string(&set_keys).expect("page keys are strings");
                let mut read = tx.prepare(
                    "SELECT page_path, params_json FROM page_params
                     WHERE page_path IN (SELECT value FROM json_each(?1))",
                )?;
                let rows = read.query_map([key_json], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (key, json) = row?;
                    let params = serde_json::from_str(&json).map_err(|source| {
                        PageParamWriteError::Unreadable {
                            page_key: key.clone(),
                            source,
                        }
                    })?;
                    before.insert(key, Some(params));
                }
            }
        }
        let mut changes: Vec<PageParamStoreChange> = Vec::new();
        let mut change_indices: HashMap<String, usize> = HashMap::new();
        {
            let mut set = tx.prepare(
                "INSERT INTO page_params (page_path, params_json) VALUES (?1, ?2)
                 ON CONFLICT(page_path) DO UPDATE SET params_json = ?2",
            )?;
            let mut remove = if capture_before && !writes.iter().any(|(_, params)| params.is_none())
            {
                None
            } else {
                Some(tx.prepare(if capture_before {
                    "DELETE FROM page_params WHERE page_path = ?1 RETURNING params_json"
                } else {
                    "DELETE FROM page_params WHERE page_path = ?1"
                })?)
            };
            for (key, params) in writes {
                match params {
                    Some(params) => {
                        let json = serde_json::to_string(params).unwrap_or_default();
                        set.execute(rusqlite::params![key, json])?;
                    }
                    None => {
                        let remove = remove
                            .as_mut()
                            .expect("delete statement prepared for delete writes");
                        if capture_before {
                            use rusqlite::OptionalExtension;
                            let json = remove
                                .query_row([key], |row| row.get::<_, String>(0))
                                .optional()?;
                            // 同じキーの先行 set/delete は原本ではない。
                            if !change_indices.contains_key(key) && !before.contains_key(key) {
                                let previous = json
                                    .map(|json| {
                                        serde_json::from_str(&json).map_err(|source| {
                                            PageParamWriteError::Unreadable {
                                                page_key: key.clone(),
                                                source,
                                            }
                                        })
                                    })
                                    .transpose()?;
                                before.insert(key.clone(), previous);
                            }
                        } else {
                            remove.execute([key])?;
                        }
                    }
                }
                if capture_before {
                    if let Some(&idx) = change_indices.get(key) {
                        changes[idx].after = params.clone();
                    } else {
                        change_indices.insert(key.clone(), changes.len());
                        changes.push(PageParamStoreChange {
                            page_key: key.clone(),
                            before: before.remove(key).unwrap_or(None),
                            after: params.clone(),
                        });
                    }
                }
            }
        }
        tx.commit()?;
        Ok(changes)
    }

    /// 複数ページに同じパラメータを一括書込する (「全画像に適用」ボタン用)。
    /// 削除判定は呼び出し側の責務。
    pub fn set_page_params_bulk(
        &mut self,
        page_keys: &[String],
        params: &AdjustParams,
    ) -> Result<(), rusqlite::Error> {
        let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
        let tx = self.conn.transaction()?;
        let json = serde_json::to_string(params).unwrap_or_default();
        let mut stmt = tx.prepare(
            "INSERT INTO page_params (page_path, params_json) VALUES (?1, ?2)
             ON CONFLICT(page_path) DO UPDATE SET params_json = ?2",
        )?;
        for key in page_keys {
            stmt.execute(rusqlite::params![key, json])?;
        }
        drop(stmt);
        tx.commit()?;
        Ok(())
    }

    /// 複数ページの個別パラメータを一括削除する (「全画像から削除」ボタン用)。
    pub fn remove_page_params_bulk(&mut self, page_keys: &[String]) -> Result<(), rusqlite::Error> {
        let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
        let tx = self.conn.transaction()?;
        let mut stmt = tx.prepare("DELETE FROM page_params WHERE page_path = ?1")?;
        for key in page_keys {
            stmt.execute([key])?;
        }
        drop(stmt);
        tx.commit()?;
        Ok(())
    }

    // ── サイドカー同期状態 (fast-path 用) ─────────────────────────────

    /// このフォルダについて最後に import したサイドカーの mtime (UNIX 秒) を返す。
    /// 未登録なら None。
    pub fn sidecar_sync_get(&self, folder_key: &str) -> Option<i64> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT sidecar_mtime FROM sidecar_sync WHERE folder_key = ?1")
            .ok()?;
        stmt.query_row([folder_key], |row| row.get::<_, i64>(0))
            .ok()
    }

    /// サイドカー同期状態を upsert。import 成功時に最新 mtime を残す。
    pub fn sidecar_sync_upsert(
        &self,
        folder_key: &str,
        sidecar_mtime: i64,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO sidecar_sync (folder_key, sidecar_mtime) VALUES (?1, ?2)
             ON CONFLICT(folder_key) DO UPDATE SET sidecar_mtime = ?2",
            rusqlite::params![folder_key, sidecar_mtime],
        )?;
        Ok(())
    }

    /// サイドカー同期状態を削除 (サイドカーが削除されたフォルダに追従する用)。
    pub fn sidecar_sync_clear(&self, folder_key: &str) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "DELETE FROM sidecar_sync WHERE folder_key = ?1",
            [folder_key],
        )?;
        Ok(())
    }

    // ── お気に入り単位の標準パラメータ ─────────────────────────────
    //
    // `favorite_params` 行の存在自体が、そのお気に入りで独自標準を使う ON フラグ。
    // 内容が無補正または global と同一でも「冗長」として間引いてはならない。

    /// 全お気に入りの標準パラメータを読み込む (起動時に 1 回)。
    pub fn load_all_favorite_params(&self) -> HashMap<Uuid, AdjustParams> {
        let mut map = HashMap::new();
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT favorite_id, params_json FROM favorite_params")
        else {
            return map;
        };
        let Ok(rows) = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let json: String = row.get(1)?;
            Ok((id, json))
        }) else {
            return map;
        };
        for row in rows.flatten() {
            if let (Ok(id), Ok(params)) = (
                Uuid::parse_str(&row.0),
                serde_json::from_str::<AdjustParams>(&row.1),
            ) {
                map.insert(id, params);
            }
        }
        map
    }

    /// Strict favorite-default read used by remote rendering.
    pub(crate) fn load_all_favorite_params_checked(
        &self,
    ) -> Result<HashMap<Uuid, AdjustParams>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT favorite_id, params_json FROM favorite_params")
            .map_err(|error| format!("favorite_params query prepare failed: {error}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| format!("favorite_params query failed: {error}"))?;
        let mut map = HashMap::new();
        for row in rows {
            let (id, raw) = row.map_err(|error| format!("favorite_params row failed: {error}"))?;
            let id = Uuid::parse_str(&id)
                .map_err(|error| format!("favorite_params UUID is invalid: {error}"))?;
            let params = serde_json::from_str(&raw)
                .map_err(|error| format!("favorite_params JSON is invalid: {error}"))?;
            map.insert(id, params);
        }
        Ok(map)
    }

    /// お気に入りの標準パラメータを書き込む。
    pub fn set_favorite_params(
        &self,
        favorite_id: Uuid,
        params: &AdjustParams,
    ) -> Result<(), rusqlite::Error> {
        let json = serde_json::to_string(params).unwrap_or_default();
        self.conn.execute(
            "INSERT INTO favorite_params (favorite_id, params_json) VALUES (?1, ?2)
             ON CONFLICT(favorite_id) DO UPDATE SET params_json = ?2",
            rusqlite::params![favorite_id.to_string(), json],
        )?;
        Ok(())
    }

    /// お気に入りの標準パラメータを削除する。
    pub fn remove_favorite_params(&self, favorite_id: Uuid) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "DELETE FROM favorite_params WHERE favorite_id = ?1",
            [favorite_id.to_string()],
        )?;
        Ok(())
    }

    /// `keep` に含まれない favorite_id の行を削除する (起動時 orphan cleanup)。
    /// お気に入りが削除された後の orphan だけが対象。パラメータ内容による間引きを
    /// 追加してはならない (`favorite_params` 行の存在自体が独自標準 ON を表すため)。
    pub fn prune_favorite_params(&self, keep: &HashSet<Uuid>) -> Result<usize, rusqlite::Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT favorite_id FROM favorite_params")?;
        let rows: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);
        let mut removed = 0usize;
        for id_str in rows {
            let remove = match Uuid::parse_str(&id_str) {
                Ok(id) => !keep.contains(&id),
                Err(_) => true, // 破損した ID は掃除する
            };
            if remove {
                self.conn.execute(
                    "DELETE FROM favorite_params WHERE favorite_id = ?1",
                    [&id_str],
                )?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    // ── お気に入り単位の表示状態 ─────────────────────────────────

    /// 全お気に入りの表示状態を読み込む (起動時に 1 回)。
    pub fn load_all_favorite_view_states(&self) -> HashMap<Uuid, FavoriteViewState> {
        let mut map = HashMap::new();
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT favorite_id, state_json FROM favorite_view_states")
        else {
            return map;
        };
        let Ok(rows) = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) else {
            return map;
        };
        for row in rows.flatten() {
            if let (Ok(id), Ok(state)) = (
                Uuid::parse_str(&row.0),
                serde_json::from_str::<FavoriteViewState>(&row.1),
            ) {
                map.insert(id, state);
            }
        }
        map
    }

    pub fn set_favorite_view_state(
        &self,
        favorite_id: Uuid,
        state: &FavoriteViewState,
    ) -> Result<(), rusqlite::Error> {
        let json = serde_json::to_string(state).unwrap_or_default();
        self.conn.execute(
            "INSERT INTO favorite_view_states (favorite_id, state_json) VALUES (?1, ?2)
             ON CONFLICT(favorite_id) DO UPDATE SET state_json = ?2",
            rusqlite::params![favorite_id.to_string(), json],
        )?;
        Ok(())
    }

    pub fn remove_favorite_view_state(&self, favorite_id: Uuid) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "DELETE FROM favorite_view_states WHERE favorite_id = ?1",
            [favorite_id.to_string()],
        )?;
        Ok(())
    }

    pub fn clear_favorite_view_states(&self) -> Result<usize, rusqlite::Error> {
        self.conn.execute("DELETE FROM favorite_view_states", [])
    }

    /// `keep` に含まれない favorite_id の行を削除する (起動時 orphan cleanup)。
    pub fn prune_favorite_view_states(
        &self,
        keep: &HashSet<Uuid>,
    ) -> Result<usize, rusqlite::Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT favorite_id FROM favorite_view_states")?;
        let rows: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);
        let mut removed = 0usize;
        for id_str in rows {
            let remove = match Uuid::parse_str(&id_str) {
                Ok(id) => !keep.contains(&id),
                Err(_) => true,
            };
            if remove {
                self.conn.execute(
                    "DELETE FROM favorite_view_states WHERE favorite_id = ?1",
                    [&id_str],
                )?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// コンテナ配下の全ページ個別パラメータを一括読込する。
    /// `prefix` はコンテナパスの正規化文字列。
    pub fn load_page_params(&self, prefix: &str) -> HashMap<String, AdjustParams> {
        let mut map = HashMap::new();
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT page_path, params_json FROM page_params WHERE page_path LIKE ?1 ESCAPE '\\'",
        ) else {
            return map;
        };
        let pattern = format!("{}%", escape_like_pattern(prefix));
        let Ok(rows) = stmt.query_map([&pattern], |row| {
            let path: String = row.get(0)?;
            let json: String = row.get(1)?;
            Ok((path, json))
        }) else {
            return map;
        };
        for row in rows.flatten() {
            if let Ok(params) = serde_json::from_str::<AdjustParams>(&row.1) {
                map.insert(row.0, params);
            }
        }
        map
    }

    /// 指定したページキーだけを一括読込する。
    ///
    /// 複数ルートを横断する合成ビューでは共通 prefix が無いため、空 prefix で DB 全体を
    /// 複製せず、表示候補の exact key を 500 件ずつ問い合わせる。
    pub fn load_page_params_many(&self, page_keys: &[&str]) -> HashMap<String, AdjustParams> {
        let mut map = HashMap::new();
        for chunk in page_keys.chunks(500) {
            if chunk.is_empty() {
                continue;
            }
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT page_path, params_json FROM page_params WHERE page_path IN ({placeholders})"
            );
            let Ok(mut stmt) = self.conn.prepare(&sql) else {
                continue;
            };
            let Ok(rows) = stmt
                .query_map(rusqlite::params_from_iter(chunk.iter().copied()), |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
            else {
                continue;
            };
            for (key, json) in rows.flatten() {
                if let Ok(params) = serde_json::from_str::<AdjustParams>(&json) {
                    map.insert(key, params);
                }
            }
        }
        map
    }

    /// ページ個別パラメータが保存されているページキーを全件読み込む。
    ///
    /// スマートフィルタの状態ロールアップはファイルシステムや書庫を走査せず、
    /// このキー集合を exact/prefix 判定することでコンテナ内の補正済みページを検出する。
    /// `favorite_params` / グローバル標準はページ個別ではないため含めない。
    pub fn load_page_param_keys(&self) -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        let Ok(mut stmt) = self.conn.prepare("SELECT page_path FROM page_params") else {
            return keys;
        };
        let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
            return keys;
        };
        for row in rows.flatten() {
            keys.insert(row);
        }
        keys
    }
}

/// パスを正規化 (小文字化 + バックスラッシュ→スラッシュ)。
pub fn normalize_path(path: &Path) -> String {
    path.to_string_lossy().to_lowercase().replace('\\', "/")
}

/// ZIP/PDF コンテナ内のページ単位キーを構築する。
///
/// `<normalize(container_path)>::<lower(entry_or_page_label)>` という形は
/// `App::page_path_key` (ZipImage / PdfPage 分岐) と `global_search_ui::hit_rating_key`
/// の両方で同じ rating_db / adjustment_db キーを生み出す必要があるため、
/// フォーマットドリフト (= 書き込み側と読み出し側でキーがずれて rating が消える)
/// を防ぐ目的で 1 箇所に集約している。
pub fn zip_entry_key(container_path: &Path, entry: &str) -> String {
    format!(
        "{}::{}",
        normalize_path(container_path),
        entry.to_lowercase()
    )
}

/// SQL `LIKE` の特殊文字 (`\`, `%`, `_`, `[`) を `\` でエスケープする。
/// 呼び出し側は `ESCAPE '\'` 指定の prepared statement で使う。
/// 末尾の `%` は呼び出し側で付与する想定 (prefix 一致なのか完全一致なのかは用途依存)。
pub fn escape_like_pattern(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
        .replace('[', "\\[")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params_with_brightness(brightness: f32) -> AdjustParams {
        AdjustParams {
            brightness,
            ..Default::default()
        }
    }

    fn raw_page_rows(db: &AdjustmentDb) -> Vec<(String, String)> {
        db.conn
            .prepare("SELECT page_path, params_json FROM page_params ORDER BY page_path")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn db_page_param_writes_capture_committed_before_and_after_for_all_keys() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = AdjustmentDb::open_at(&temp.path().join("adjustment.db")).unwrap();
        let old = params_with_brightness(12.0);
        let new = params_with_brightness(24.0);
        for key in ["replace", "delete", "unchanged", "untouched"] {
            db.set_page_params(key, &old).unwrap();
        }
        db.conn
            .execute(
                "INSERT INTO page_params VALUES ('unrelated-broken', 'not JSON')",
                [],
            )
            .unwrap();
        let writes = vec![
            ("replace".into(), Some(new.clone())),
            ("delete".into(), None),
            ("new".into(), Some(new.clone())),
            ("absent".into(), None),
            ("unchanged".into(), Some(old.clone())),
        ];
        let changes = db.apply_page_param_writes(&writes, true).unwrap();
        assert_eq!(changes.len(), writes.len());
        for ((key, after), change) in writes.iter().zip(&changes) {
            assert_eq!(&change.page_key, key);
            assert_eq!(&change.after, after);
            let before = match key.as_str() {
                "replace" | "delete" | "unchanged" => Some(old.clone()),
                _ => None,
            };
            assert_eq!(change.before, before);
            assert_eq!(db.get_page_params(key), *after);
        }
        assert_eq!(db.get_page_params("untouched"), Some(old));
        assert!(raw_page_rows(&db).contains(&("unrelated-broken".into(), "not JSON".into())));
    }

    #[test]
    fn db_page_param_writes_capture_duplicate_keys_once_with_original_before() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = AdjustmentDb::open_at(&temp.path().join("adjustment.db")).unwrap();
        let old = params_with_brightness(12.0);
        let new = params_with_brightness(24.0);
        db.set_page_params("mixed", &old).unwrap();
        db.set_page_params("delete", &old).unwrap();
        let changes = db
            .apply_page_param_writes(
                &[
                    ("mixed".into(), None),
                    ("mixed".into(), Some(new.clone())),
                    ("mixed".into(), None),
                    ("new".into(), Some(new)),
                    ("new".into(), None),
                    ("delete".into(), None),
                    ("delete".into(), None),
                ],
                true,
            )
            .unwrap();
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[0].before, Some(old.clone()));
        assert_eq!(changes[1].before, None);
        assert_eq!(changes[2].before, Some(old));
        assert!(changes.iter().all(|change| change.after.is_none()));
        assert!(raw_page_rows(&db).is_empty());
    }

    #[test]
    fn db_page_param_writes_unreadable_set_preserves_all_original_rows() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = AdjustmentDb::open_at(&temp.path().join("adjustment.db")).unwrap();
        let params = params_with_brightness(12.0);
        db.set_page_params("valid", &params).unwrap();
        db.conn
            .execute(
                "INSERT INTO page_params VALUES (?1, ?2)",
                ["broken", "{invalid JSON"],
            )
            .unwrap();
        let original = raw_page_rows(&db);
        let error = db
            .apply_page_param_writes(
                &[
                    ("valid".into(), None),
                    ("new".into(), Some(params.clone())),
                    ("broken".into(), Some(params)),
                ],
                true,
            )
            .unwrap_err();
        assert!(matches!(
            error,
            PageParamWriteError::Unreadable { page_key, .. } if page_key == "broken"
        ));
        assert_eq!(raw_page_rows(&db), original);
        assert!(db.conn.is_autocommit());
    }

    #[test]
    fn db_page_param_writes_unreadable_delete_rolls_back_earlier_set_and_delete() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = AdjustmentDb::open_at(&temp.path().join("adjustment.db")).unwrap();
        let params = params_with_brightness(12.0);
        db.set_page_params("valid", &params).unwrap();
        db.conn
            .execute(
                "INSERT INTO page_params VALUES (?1, ?2)",
                ["broken", "not JSON"],
            )
            .unwrap();
        let original = raw_page_rows(&db);
        let error = db
            .apply_page_param_writes(
                &[
                    ("valid".into(), None),
                    ("new".into(), Some(params)),
                    ("broken".into(), None),
                ],
                true,
            )
            .unwrap_err();
        assert!(matches!(
            error,
            PageParamWriteError::Unreadable { page_key, .. } if page_key == "broken"
        ));
        assert_eq!(raw_page_rows(&db), original);
        assert!(db.conn.is_autocommit());
    }

    #[test]
    fn db_page_param_writes_sqlite_rejection_rolls_back_without_committed_changes() {
        for capture_before in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let mut db = AdjustmentDb::open_at(&temp.path().join("adjustment.db")).unwrap();
            let params = params_with_brightness(12.0);
            db.set_page_params("delete", &params).unwrap();
            db.conn
                .execute_batch(
                    "CREATE TEMP TRIGGER reject_page_param BEFORE INSERT ON page_params
                     WHEN NEW.page_path = 'reject'
                     BEGIN SELECT RAISE(ABORT, 'test write rejected'); END;",
                )
                .unwrap();
            let original = raw_page_rows(&db);
            let error = db
                .apply_page_param_writes(
                    &[
                        ("delete".into(), None),
                        ("new".into(), Some(params.clone())),
                        ("reject".into(), Some(params)),
                    ],
                    capture_before,
                )
                .unwrap_err();
            assert!(matches!(error, PageParamWriteError::Sqlite(_)));
            assert_eq!(raw_page_rows(&db), original);
            assert!(db.conn.is_autocommit());
        }
    }

    #[test]
    fn db_page_param_writes_without_capture_never_reads_or_decodes_previous_params() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

        let temp = tempfile::tempdir().unwrap();
        let mut db = AdjustmentDb::open_at(&temp.path().join("adjustment.db")).unwrap();
        for key in ["replace", "delete"] {
            db.conn
                .execute("INSERT INTO page_params VALUES (?1, 'not JSON')", [key])
                .unwrap();
        }
        // 通常の編集/スロットは旧値の SELECT も RETURNING も許可しない条件で成功する。
        db.conn
            .authorizer(Some(|context: AuthContext<'_>| match context.action {
                AuthAction::Read {
                    table_name: "page_params",
                    column_name: "params_json",
                } => Authorization::Deny,
                _ => Authorization::Allow,
            }));
        let params = params_with_brightness(24.0);
        let changes = db
            .apply_page_param_writes(
                &[("replace".into(), Some(params)), ("delete".into(), None)],
                false,
            )
            .unwrap();
        assert!(changes.is_empty());
        // 読みを要する指定だけが拒否されるので、authorizer が効くことも確かめる。
        assert!(matches!(
            db.apply_page_param_writes(&[("replace".into(), None)], true),
            Err(PageParamWriteError::Sqlite(_))
        ));
    }

    #[test]
    fn db_page_param_writes_capture_reads_set_keys_in_one_statement() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let temp = tempfile::tempdir().unwrap();
        let mut db = AdjustmentDb::open_at(&temp.path().join("adjustment.db")).unwrap();
        let params = params_with_brightness(12.0);
        let writes: Vec<_> = (0..200)
            .map(|idx| (format!("page-{idx}"), Some(params.clone())))
            .collect();
        db.apply_page_param_writes(&writes, false).unwrap();
        let reads = Arc::new(AtomicUsize::new(0));
        let observed_reads = reads.clone();
        // authorizer は SQL prepare ごとの列 read を数える。鍵数によらず 1 回。
        db.conn.authorizer(Some(move |context: AuthContext<'_>| {
            if matches!(
                context.action,
                AuthAction::Read {
                    table_name: "page_params",
                    column_name: "params_json",
                }
            ) {
                observed_reads.fetch_add(1, Ordering::Relaxed);
            }
            Authorization::Allow
        }));
        let changes = db.apply_page_param_writes(&writes, true).unwrap();
        assert_eq!(changes.len(), writes.len());
        assert!(changes.iter().all(|change| change.before == change.after));
        assert_eq!(reads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn db_page_param_writes_capture_delete_uses_returning_without_select() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

        let temp = tempfile::tempdir().unwrap();
        let mut db = AdjustmentDb::open_at(&temp.path().join("adjustment.db")).unwrap();
        let params = params_with_brightness(12.0);
        db.set_page_params("delete", &params).unwrap();
        db.conn
            .authorizer(Some(|context: AuthContext<'_>| match context.action {
                AuthAction::Select => Authorization::Deny,
                _ => Authorization::Allow,
            }));
        let changes = db
            .apply_page_param_writes(&[("delete".into(), None), ("absent".into(), None)], true)
            .unwrap();
        assert_eq!(changes[0].before, Some(params));
        assert_eq!(changes[1].before, None);
        assert!(changes.iter().all(|change| change.after.is_none()));
    }

    #[test]
    fn db_page_params_roundtrip() {
        // プロセス共有の既定 sandbox に依存せず、テストが所有する DB を明示的に開く。
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path().join("test.db");
        let db = AdjustmentDb::open_at(&tmp).unwrap();
        let page = "c:/test/folder/page001.jpg";
        // クリーンな状態を保証
        db.remove_page_params(page).unwrap();
        assert!(db.get_page_params(page).is_none());

        let mut params = AdjustParams::default();
        params.brightness = 30.0;
        db.set_page_params(page, &params).unwrap();
        let loaded = db.get_page_params(page).unwrap();
        assert_eq!(loaded.brightness, 30.0);

        // identity でも DB は保存する (削除判定は呼び出し側 App::set_page_params に移った)
        // 個別を「グローバルが AI ON のとき AI OFF として上書き」したいケースを保存できるように。
        db.set_page_params(page, &AdjustParams::default()).unwrap();
        let loaded_identity = db.get_page_params(page).unwrap();
        assert!(loaded_identity.is_identity());

        // 明示削除すれば消える
        db.remove_page_params(page).unwrap();
        assert!(db.get_page_params(page).is_none());
    }

    #[test]
    fn db_load_page_param_keys_returns_all_page_params() {
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path().join("test.db");
        let db = AdjustmentDb::open_at(&tmp).unwrap();

        let plain = "c:/test/plain.jpg";
        let ai = "c:/test/ai.jpg";
        let mut ai_params = AdjustParams::default();
        ai_params.upscale_model = Some("auto".to_string());

        db.set_page_params(plain, &AdjustParams::default()).unwrap();
        db.set_page_params(ai, &ai_params).unwrap();

        let keys = db.load_page_param_keys();
        assert!(keys.contains(ai));
        assert!(keys.contains(plain));
    }

    #[test]
    fn db_load_page_params_many_returns_only_requested_exact_keys() {
        let temp = tempfile::tempdir().unwrap();
        let db = AdjustmentDb::open_at(&temp.path().join("adjustment.db")).unwrap();
        for (key, brightness) in [("c:/a.jpg", 10.0), ("c:/b.jpg", 20.0)] {
            let mut params = AdjustParams::default();
            params.brightness = brightness;
            db.set_page_params(key, &params).unwrap();
        }
        let loaded = db.load_page_params_many(&["c:/b.jpg", "c:/missing.jpg"]);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded["c:/b.jpg"].brightness, 20.0);
    }

    #[test]
    fn db_favorite_params_roundtrip_and_prune() {
        let temp = tempfile::tempdir().unwrap();
        let tmp = temp.path().join("test.db");
        let db = AdjustmentDb::open_at(&tmp).unwrap();

        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let mut pa = AdjustParams::default();
        pa.brightness = 10.0;
        let mut pb = AdjustParams::default();
        pb.saturation = 20.0;

        db.set_favorite_params(a, &pa).unwrap();
        db.set_favorite_params(b, &pb).unwrap();
        let loaded = db.load_all_favorite_params();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded.get(&a).unwrap().brightness, 10.0);
        assert_eq!(loaded.get(&b).unwrap().saturation, 20.0);

        // b だけ残す → a は prune 対象
        let mut keep = HashSet::new();
        keep.insert(b);
        let removed = db.prune_favorite_params(&keep).unwrap();
        assert_eq!(removed, 1);
        let loaded = db.load_all_favorite_params();
        assert_eq!(loaded.len(), 1);
        assert!(loaded.contains_key(&b));
        assert!(!loaded.contains_key(&a));

        // 明示削除
        db.remove_favorite_params(b).unwrap();
        assert!(db.load_all_favorite_params().is_empty());
    }

    #[test]
    fn db_favorite_view_states_roundtrip_reset_clear_and_prune() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("adjustment.db");
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let mut a_state = FavoriteViewState::from_settings(&crate::settings::Settings::default());
        a_state.grid_cols = 4;
        a_state.sort_order = crate::settings::SortOrder::SizeDesc;
        let mut b_state = a_state.clone();
        b_state.grid_cols = 20;

        {
            let db = AdjustmentDb::open_at(&path).unwrap();
            db.set_favorite_view_state(a, &a_state).unwrap();
            db.set_favorite_view_state(b, &b_state).unwrap();
            let loaded = db.load_all_favorite_view_states();
            assert_eq!(loaded.get(&a), Some(&a_state));
            assert_eq!(loaded.get(&b), Some(&b_state));

            let keep = HashSet::from([b]);
            assert_eq!(db.prune_favorite_view_states(&keep).unwrap(), 1);
            assert_eq!(db.load_all_favorite_view_states().len(), 1);
            db.remove_favorite_view_state(b).unwrap();
            assert!(db.load_all_favorite_view_states().is_empty());

            db.set_favorite_view_state(a, &a_state).unwrap();
            db.set_favorite_view_state(b, &b_state).unwrap();
            assert_eq!(db.clear_favorite_view_states().unwrap(), 2);
        }

        // 新テーブル追加後に開き直しても、出荷済み favorite_params 行を作り直さない。
        let mut params = AdjustParams::default();
        params.brightness = 17.0;
        {
            let db = AdjustmentDb::open_at(&path).unwrap();
            db.set_favorite_params(a, &params).unwrap();
        }
        let reopened = AdjustmentDb::open_at(&path).unwrap();
        assert_eq!(
            reopened.load_all_favorite_params()[&a].brightness,
            params.brightness
        );
    }
}
