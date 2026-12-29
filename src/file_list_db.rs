//! Worker-owned file inventory. No settings/profile access and no FTS invalidation.
use crate::fts_index::IndexKind;
use crate::idle_prepare::inventory::{Changes, Scope};
use crate::metadata_ownership::{OwnedRange, root_key};
use crate::search_index_db::normalize_path;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListFile {
    pub path: String,
    pub real_path: Option<String>,
    pub kind: IndexKind,
    pub sig_mtime: i64,
    pub sig_size: i64,
    pub body_mtime_ms: Option<i64>,
    pub body_size: Option<i64>,
}

/// Only the values used by the index comparison; no body or spelling columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListStamp {
    pub path: String,
    pub kind: IndexKind,
    pub sig_mtime: i64,
    pub sig_size: i64,
}

// Point lookup and descendant lookup are disjoint. Drive/UNC roots use the
// same normalized string bounds as OwnedRange. Drive roots have no point.
const POINT_FROM: &str = " FROM folders f CROSS JOIN list_files l INDEXED BY sqlite_autoindex_list_files_1 ON l.folder_id=f.id WHERE f.path=?1 AND l.name=?2";
const DESCENDANTS_FROM: &str = " FROM folders f CROSS JOIN list_files l INDEXED BY sqlite_autoindex_list_files_1 ON l.folder_id=f.id WHERE (f.path=?1 OR (f.path>=?2 AND f.path<?3))";
const DELETE_POINT: &str =
    "DELETE FROM list_files WHERE folder_id=(SELECT id FROM folders WHERE path=?1) AND name=?2";
const INCLUDED_RANGES: &str = "WITH included_ranges AS MATERIALIZED (SELECT json_extract(value,'$[0]') AS lo,json_extract(value,'$[1]') AS hi FROM json_each(?4)) ";
fn included(path: &str) -> String {
    format!("EXISTS(SELECT 1 FROM included_ranges WHERE {path}>=lo AND {path}<hi)")
}
fn delete_descendants_sql() -> String {
    // rowid is the storage key of this table (also used by newest-first
    // paging). The subquery finds only the matching folder's rows by its PK.
    format!(
        "{INCLUDED_RANGES}DELETE FROM list_files WHERE rowid IN (SELECT l.rowid{DESCENDANTS_FROM} AND {})",
        included("f.path || '/' || l.name")
    )
}

/// No ORDER BY: visitation order is unspecified, with no sorting or row buffer.
fn visit_rows<T>(
    conn: &Connection,
    scope: &OwnedRange,
    columns: &str,
    decode: impl Fn(&rusqlite::Row<'_>, String) -> rusqlite::Result<T>,
    mut visit: impl FnMut(T) -> std::ops::ControlFlow<()>,
) -> rusqlite::Result<()> {
    if !scope.contains(&scope.root) {
        return Ok(());
    }
    let mut read = |predicate: &str, values: &[&dyn rusqlite::ToSql]| -> rusqlite::Result<bool> {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT f.path || '/' || l.name,{columns}{predicate}"
        ))?;
        let mut rows = stmt.query(values)?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            if scope.contains(&path) && visit(decode(row, path)?).is_break() {
                return Ok(false);
            }
        }
        Ok(true)
    };
    if let Ok((parent, name)) = split_key(&scope.root) {
        if !read(POINT_FROM, &[&parent, &name])? {
            return Ok(());
        }
    }
    read(
        DESCENDANTS_FROM,
        &[
            &scope.root,
            &format!("{}/", scope.root),
            &format!("{}0", scope.root),
        ],
    )?;
    Ok(())
}

pub(crate) struct FileListDb {
    conn: Connection,
}

pub(crate) fn sqlite_corrupt(error: &rusqlite::Error) -> bool {
    matches!(error, rusqlite::Error::SqliteFailure(e, _) if matches!(e.code, rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase))
}

fn rebuild_marker(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".rebuild");
    PathBuf::from(name)
}

/// Only an actual SQLite corruption error requests replacement at startup.
pub(crate) fn mark_for_rebuild(path: &Path, error: &rusqlite::Error) {
    if !sqlite_corrupt(error) {
        return;
    }
    let marker = rebuild_marker(path);
    crate::logger::log(format!("file_list corruption {}: {error}", path.display()));
    if let Err(error) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
    {
        if error.kind() != std::io::ErrorKind::AlreadyExists {
            crate::logger::log(format!(
                "file_list rebuild marker {}: {error}",
                marker.display()
            ));
        }
    }
}

// Split the normalized string, never Path::parent: Windows roots must round-trip
// byte-for-byte (including the slash after a drive or UNC share).
fn split_key(path: &str) -> rusqlite::Result<(&str, &str)> {
    path.rsplit_once('/')
        .filter(|(_, n)| !n.is_empty())
        .ok_or(rusqlite::Error::InvalidQuery)
}

impl FileListDb {
    pub(crate) fn open_at(path: &Path) -> rusqlite::Result<Self> {
        Self::from_connection(Connection::open(path)?)
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        self.conn
            .path()
            .filter(|path| !path.is_empty())
            .map(Path::new)
    }

    /// Preserve an unreadable inventory and its WAL before one fresh creation.
    /// The worker supplies a notification sink; never use FailureReporter (FTS).
    pub(crate) fn open_recovering(
        path: &Path,
        mut notify: impl FnMut(&str),
    ) -> Result<Self, String> {
        let marker = rebuild_marker(path);
        if marker.exists() {
            crate::logger::log(format!(
                "file_list: rebuild marker found: {}",
                marker.display()
            ));
        } else {
            match Self::open_at(path) {
                Ok(db) => return Ok(db),
                Err(error) => {
                    crate::logger::log(format!("file_list: open failed: {error}"));
                    mark_for_rebuild(path, &error);
                }
            }
        }
        notify("ファイル一覧を開けませんでした。一覧を作り直します。");
        let recreate = || -> Result<Self, String> {
            let suffix = format!(".unreadable-{}", uuid::Uuid::new_v4());
            for tail in ["", "-wal", "-shm"] {
                let source = path.with_file_name(format!(
                    "{}{tail}",
                    path.file_name().ok_or("missing DB name")?.to_string_lossy()
                ));
                if source.try_exists().map_err(|e| e.to_string())? {
                    let destination = source.with_file_name(format!(
                        "{}{suffix}",
                        source
                            .file_name()
                            .ok_or("missing DB name")?
                            .to_string_lossy()
                    ));
                    std::fs::rename(&source, destination).map_err(|e| e.to_string())?;
                }
            }
            Self::open_at(path).map_err(|e| e.to_string())
        };
        let db = recreate().inspect_err(|e| {
            crate::logger::log(format!("file_list: recreation failed: {e}"));
            notify("ファイル一覧を作成できませんでした。次回の起動時に確認し直します。");
        })?;
        if let Err(error) = std::fs::remove_file(&marker) {
            if error.kind() != std::io::ErrorKind::NotFound {
                crate::logger::log(format!(
                    "file_list remove rebuild marker {}: {error}",
                    marker.display()
                ));
            }
        }
        Ok(db)
    }

    fn from_connection(conn: Connection) -> rusqlite::Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let read_version =
            |c: &Connection| c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0));
        let mut version = read_version(&conn)?;
        if version == 0 {
            // Only an unpublished schema takes the write lock, and it looks again
            // inside it. An existing inventory opens while migration is writing.
            let tx = Transaction::new_unchecked(&conn, TransactionBehavior::Immediate)?;
            version = read_version(&tx)?;
            if version == 0 {
                tx.execute_batch("CREATE TABLE folders(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, real_path TEXT);
                CREATE TABLE list_files(folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
                    name TEXT NOT NULL, real_name TEXT, kind INTEGER NOT NULL CHECK(kind IN (1,3,4,5)),
                    sig_mtime INTEGER NOT NULL, sig_size INTEGER NOT NULL,
                    body_mtime_ms INTEGER, body_size INTEGER, PRIMARY KEY(folder_id,name));
                CREATE INDEX list_files_kind_mtime ON list_files(kind,sig_mtime);
                CREATE TABLE walked(place TEXT PRIMARY KEY NOT NULL, fingerprint TEXT NOT NULL);
                CREATE TABLE state(key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
                PRAGMA user_version=1;")?;
                version = 1;
            }
            tx.commit()?;
        }
        if version != 1 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        // Validate only the published version and column shape. Corruption of
        // data pages is detected by ordinary inventory reads and writes.
        conn.prepare_cached("SELECT f.path,f.real_path,l.name,l.real_name,l.kind,l.sig_mtime,l.sig_size,l.body_mtime_ms,l.body_size FROM folders f JOIN list_files l ON l.folder_id=f.id")?;
        conn.prepare_cached("SELECT place,fingerprint FROM walked")?;
        conn.prepare_cached("SELECT key,value FROM state")?;
        Ok(Self { conn })
    }

    /// One call, one transaction. Also serves the later atomic migration batch.
    pub(crate) fn write<T>(
        &self,
        apply: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let result = apply(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    fn read<T>(
        &self,
        apply: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        let tx = self.conn.unchecked_transaction()?;
        let result = apply(&tx)?;
        tx.commit()?;
        Ok(result)
    }
    #[cfg(test)]
    pub(crate) fn upsert_file(&self, file: &ListFile) -> rusqlite::Result<usize> {
        self.upsert_file_protected(file, &[])
    }
    /// Include the folder point and its subtree, even when migration omitted ancestors.
    pub(crate) fn has_descendants(&self, key: &str) -> rusqlite::Result<bool> {
        has_descendants(&self.conn, key)
    }
    /// Independent places remain untouched when a former directory becomes a file.
    pub(crate) fn upsert_file_protected(
        &self,
        file: &ListFile,
        protected: &[String],
    ) -> rusqlite::Result<usize> {
        self.write(|tx| {
            let removed = if has_descendants(tx, &file.path)? {
                delete_scope(
                    tx,
                    &OwnedRange {
                        root: file.path.clone(),
                        exclusions: protected.to_vec(),
                    },
                )?
            } else {
                0
            };
            Ok(removed + put_file(tx, file)?)
        })
    }

    /// Sidecar changes consult only images in this directory, never its subtree.
    pub(crate) fn directory_images(&self, directory: &Path) -> rusqlite::Result<Vec<ListFile>> {
        self.read(|tx| {
            let mut stmt=tx.prepare_cached("SELECT f.path || '/' || l.name,CASE WHEN f.real_path IS NOT NULL AND l.real_name IS NOT NULL THEN f.real_path || '/' || l.real_name END,l.sig_mtime,l.sig_size,l.body_mtime_ms,l.body_size FROM folders f JOIN list_files l ON l.folder_id=f.id WHERE f.path=?1 AND l.kind=1")?;
            let rows=stmt.query_map([root_key(directory)],|r|Ok(ListFile {path:r.get(0)?,real_path:r.get(1)?,kind:IndexKind::Image,sig_mtime:r.get(2)?,sig_size:r.get(3)?,body_mtime_ms:r.get(4)?,body_size:r.get(5)?}))?.collect();
            rows
        })
    }
    /// Reuse the traversal's sidecar observation when rebuilding its candidate.
    /// Migrated rows have unknown body values and retain conservative probing.
    pub(crate) fn observation_hint(&self, key: &str) -> rusqlite::Result<(Option<String>, bool)> {
        let (folder, name) = split_key(key)?;
        self.conn.prepare_cached("SELECT CASE WHEN f.real_path IS NOT NULL AND l.real_name IS NOT NULL THEN f.real_path || '/' || l.real_name END, CASE WHEN l.body_size IS NOT NULL AND l.body_mtime_ms IS NOT NULL AND l.sig_size=l.body_size AND l.sig_mtime=l.body_mtime_ms/1000 THEN 0 ELSE 1 END FROM folders f JOIN list_files l ON l.folder_id=f.id WHERE f.path=?1 AND l.name=?2")?
            .query_row(params![folder,name],|r|Ok((r.get(0)?,r.get(1)?))).optional().map(|v|v.unwrap_or((None,true)))
    }

    pub(crate) fn contains_file(&self, key: &str) -> rusqlite::Result<bool> {
        let Ok((folder, name)) = split_key(key) else {
            return Ok(false);
        };
        self.conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM list_files l JOIN folders f ON f.id=l.folder_id WHERE f.path=?1 AND l.name=?2)")?
            .query_row(params![folder,name],|r|r.get(0))
    }

    /// A recheck only needs to observe a migrated row with an unknown body.
    pub(crate) fn needs_body_recheck(&self, key: &str) -> rusqlite::Result<bool> {
        let Ok((folder, name)) = split_key(key) else {
            return Ok(false);
        };
        self.conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM list_files l JOIN folders f ON f.id=l.folder_id WHERE f.path=?1 AND l.name=?2 AND (l.body_mtime_ms IS NULL OR l.body_size IS NULL))")?
            .query_row(params![folder,name], |r| r.get(0))
    }

    pub(crate) fn delete_file(&self, path: &Path) -> rusqlite::Result<usize> {
        if path.parent().is_none() {
            return Ok(0);
        }
        let key = root_key(path);
        let Ok((folder, name)) = split_key(&key) else {
            return Ok(0);
        };
        self.write(|tx| tx.prepare_cached("DELETE FROM list_files WHERE folder_id=(SELECT id FROM folders WHERE path=?1) AND name=?2")?.execute( params![folder,name]))
    }

    /// Only call after a complete read of this directory. Children are direct
    /// folders, including empty ones. No disk I/O occurs inside the transaction.
    #[cfg(test)]
    pub(crate) fn reconcile_directory(
        &self,
        directory: &Path,
        children: &[String],
        files: &[ListFile],
    ) -> rusqlite::Result<usize> {
        self.reconcile_directory_protected(directory, children, files, &[])
    }
    #[cfg(test)]
    pub(crate) fn reconcile_directory_protected(
        &self,
        directory: &Path,
        children: &[String],
        files: &[ListFile],
        protected: &[String],
    ) -> rusqlite::Result<usize> {
        self.reconcile_directory_changes(directory, children, files, protected)
            .map(|(count, _)| count)
    }

    /// Return the exact committed changed file keys and changed directory
    /// scopes. Bound the result even for a very large single directory.
    pub(crate) fn reconcile_directory_changes(
        &self,
        directory: &Path,
        children: &[String],
        files: &[ListFile],
        protected: &[String],
    ) -> rusqlite::Result<(usize, Changes)> {
        let root = root_key(directory);
        let child_keys: BTreeSet<_> = children.iter().map(|p| root_key(Path::new(p))).collect();
        if child_keys
            .iter()
            .any(|p| split_key(p).map_or(true, |(parent, _)| parent != root))
            || files
                .iter()
                .any(|f| split_key(&f.path).map_or(true, |(parent, _)| parent != root))
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        self.write(|tx| {
            let mut changed = put_folder(tx, &root, Some(directory.to_string_lossy().trim_end_matches(['/', '\\'])))?;
            let mut notices = Changes::default();
            if changed > 0 { notices.record(root.clone(), Scope::Folder); }
            let old = {
                let mut stmt = tx.prepare_cached("SELECT path FROM folders WHERE path>=?1 AND path<?2")?;
                let rows = stmt.query_map(params![format!("{root}/"),format!("{root}0")], |r| r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            // Migration may have stored only a deep folder containing files,
            // without its empty ancestors. Infer the direct child in that case.
            let prefix = format!("{root}/");
            let old_children: BTreeSet<_> = old.iter().filter_map(|p| p.strip_prefix(prefix.as_str())).map(|rest| format!("{root}/{}", rest.split('/').next().unwrap_or(rest))).collect();
            for child in old_children {
                if !child_keys.contains(&child) {
                    let count = delete_scope(tx, &OwnedRange { root: child.clone(), exclusions: protected.to_vec() })?;
                    changed += count;
                    if count > 0 { notices.record(child, Scope::Folder); }
                }
            }
            for child in children {
                let key = root_key(Path::new(child));
                let count = put_folder(tx, &key, Some(child.trim_end_matches(['/', '\\'])))?;
                changed += count;
                if count > 0 { notices.record(key, Scope::Folder); }
            }
            let old_names = {
                let mut stmt = tx.prepare_cached("SELECT name FROM list_files WHERE folder_id=(SELECT id FROM folders WHERE path=?1)")?;
                let rows = stmt.query_map([&root], |r| r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            let names: BTreeSet<_> = files.iter().map(|f| split_key(&f.path).map(|(_,n)| n)).collect::<rusqlite::Result<_>>()?;
            for name in old_names { if !names.contains(name.as_str()) && !protected.iter().any(|p| crate::metadata_ownership::contains(p, &format!("{root}/{name}"))) {
                let count = tx.prepare_cached("DELETE FROM list_files WHERE folder_id=(SELECT id FROM folders WHERE path=?1) AND name=?2")?.execute( params![root,name])?;
                changed += count;
                if count > 0 { notices.record(format!("{root}/{name}"), Scope::File); }
            } }
            for file in files {
                let count = put_file(tx, file)?;
                changed += count;
                if count > 0 { notices.record(file.path.clone(), Scope::File); }
            }
            Ok((changed, notices))
        })
    }

    /// Remove rows and walked marks only within this range, preserving exclusions.
    pub(crate) fn delete_range(&self, scope: &OwnedRange) -> rusqlite::Result<usize> {
        self.write(|tx| delete_scope(tx, scope))
    }

    /// Stream comparison values once. Order is unspecified; no sorting is done.
    #[cfg(test)]
    pub(crate) fn visit_range(
        &self,
        scope: &OwnedRange,
        mut visit: impl FnMut(ListStamp),
    ) -> rusqlite::Result<()> {
        self.visit_range_until(scope, |row| {
            visit(row);
            std::ops::ControlFlow::Continue(())
        })
    }

    pub(crate) fn visit_range_until(
        &self,
        scope: &OwnedRange,
        visit: impl FnMut(ListStamp) -> std::ops::ControlFlow<()>,
    ) -> rusqlite::Result<()> {
        self.read(|tx| {
            visit_rows(
                tx,
                scope,
                "l.kind,l.sig_mtime,l.sig_size",
                |r, path| {
                    Ok(ListStamp {
                        path,
                        kind: IndexKind::from_i64(r.get(1)?),
                        sig_mtime: r.get(2)?,
                        sig_size: r.get(3)?,
                    })
                },
                visit,
            )
        })
    }

    /// All columns, using the same single-pass selection. Order is unspecified.
    #[cfg(test)]
    pub(crate) fn read_range(&self, scope: &OwnedRange) -> rusqlite::Result<Vec<ListFile>> {
        self.read(|tx| {
            let mut out = Vec::new();
            visit_rows(tx, scope, "CASE WHEN f.real_path IS NOT NULL AND l.real_name IS NOT NULL THEN f.real_path || '/' || l.real_name END,l.kind,l.sig_mtime,l.sig_size,l.body_mtime_ms,l.body_size", |r,path| Ok(ListFile {
                    path, real_path: r.get(1)?, kind: IndexKind::from_i64(r.get(2)?),
                    sig_mtime: r.get(3)?, sig_size: r.get(4)?, body_mtime_ms: r.get(5)?, body_size: r.get(6)?,
                }), |file| {out.push(file);std::ops::ControlFlow::Continue(())})?;
            Ok(out)
        })
    }

    pub(crate) fn walked(&self, place: &Path) -> rusqlite::Result<Option<String>> {
        self.read(|tx| {
            tx.prepare_cached("SELECT fingerprint FROM walked WHERE place=?1")?
                .query_row([root_key(place)], |r| r.get(0))
                .optional()
        })
    }
    pub(crate) fn mark_walked(&self, place: &Path, fingerprint: &str) -> rusqlite::Result<usize> {
        self.write(|tx| tx.prepare_cached("INSERT INTO walked VALUES(?1,?2) ON CONFLICT(place) DO UPDATE SET fingerprint=excluded.fingerprint WHERE fingerprint IS NOT excluded.fingerprint")?.execute( params![root_key(place),fingerprint]))
    }
    pub(crate) fn clear_walked(&self, place: &Path) -> rusqlite::Result<usize> {
        self.write(|tx| {
            tx.prepare_cached("DELETE FROM walked WHERE place=?1")?
                .execute([root_key(place)])
        })
    }
    pub(crate) fn state(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.read(|tx| {
            tx.prepare_cached("SELECT value FROM state WHERE key=?1")?
                .query_row([key], |r| r.get(0))
                .optional()
        })
    }
    pub(crate) fn set_state(&self, key: &str, value: &str) -> rusqlite::Result<usize> {
        self.write(|tx| tx.prepare_cached("INSERT INTO state VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value IS NOT excluded.value")?.execute( params![key,value]))
    }
}

fn has_descendants(conn: &Connection, key: &str) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM folders WHERE path=?1 OR (path>=?2 AND path<?3))",
    )?
    .query_row(params![key, format!("{key}/"), format!("{key}0")], |r| {
        r.get(0)
    })
}

fn put_folder(tx: &Transaction<'_>, path: &str, real: Option<&str>) -> rusqlite::Result<usize> {
    let real = real.map(|p| p.replace('\\', "/").trim_end_matches('/').to_owned());
    tx.prepare_cached("INSERT INTO folders(path,real_path) VALUES(?1,?2) ON CONFLICT(path) DO UPDATE SET real_path=excluded.real_path WHERE excluded.real_path IS NOT NULL AND real_path IS NOT excluded.real_path")?.execute( params![path,real])
}

pub(crate) fn put_file(tx: &Transaction<'_>, file: &ListFile) -> rusqlite::Result<usize> {
    if normalize_path(Path::new(&file.path)) != file.path {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let (folder, name) = split_key(&file.path)?;
    let real = file
        .real_path
        .as_deref()
        .map(|p| {
            p.rsplit_once(['/', '\\'])
                .ok_or(rusqlite::Error::InvalidQuery)
        })
        .transpose()?;
    if file
        .real_path
        .as_ref()
        .is_some_and(|p| normalize_path(Path::new(p)) != file.path)
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut changed = put_folder(tx, folder, real.map(|(p, _)| p))?;
    changed += tx.prepare_cached("INSERT INTO list_files VALUES((SELECT id FROM folders WHERE path=?1),?2,?3,?4,?5,?6,?7,?8)
        ON CONFLICT(folder_id,name) DO UPDATE SET real_name=excluded.real_name,kind=excluded.kind,sig_mtime=excluded.sig_mtime,sig_size=excluded.sig_size,body_mtime_ms=excluded.body_mtime_ms,body_size=excluded.body_size
        WHERE real_name IS NOT excluded.real_name OR kind IS NOT excluded.kind OR sig_mtime IS NOT excluded.sig_mtime OR sig_size IS NOT excluded.sig_size OR body_mtime_ms IS NOT excluded.body_mtime_ms OR body_size IS NOT excluded.body_size")?.execute(
        params![folder,name,real.map(|(_,n)| n),file.kind.to_i64(),file.sig_mtime,file.sig_size,file.body_mtime_ms,file.body_size])?;
    Ok(changed)
}

fn delete_scope(tx: &Transaction<'_>, scope: &OwnedRange) -> rusqlite::Result<usize> {
    if !scope.contains(&scope.root) {
        return Ok(0);
    }
    // Bind the small interval list once, rather than repeating the folder join
    // for each interval. JSON1 is included in the existing bundled SQLite (also
    // used by adjustment_db). No per-file key buffer or parameter-count limit.
    let ranges: Vec<_> = scope
        .sql_ranges()
        .into_iter()
        .map(|r| [r.start, r.end])
        .collect();
    let ranges = serde_json::to_string(&ranges)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    // Decode interval bounds once per statement, not once per candidate row.
    let prefix = format!("{}/", scope.root);
    let end = format!("{}0", scope.root);
    let values = params![scope.root, prefix, end, ranges];
    let mut changed = 0;
    if let Ok((parent, name)) = split_key(&scope.root) {
        changed += tx
            .prepare_cached(DELETE_POINT)?
            .execute(params![parent, name])?;
    }
    changed += tx
        .prepare_cached(&delete_descendants_sql())?
        .execute(values)?;
    const FOLDER_BOUNDS: &str = "(path=?1 OR (path>=?2 AND path<?3))";
    changed += tx.prepare_cached(&format!("{INCLUDED_RANGES}DELETE FROM folders WHERE {FOLDER_BOUNDS} AND {} AND NOT EXISTS(SELECT 1 FROM list_files WHERE folder_id=folders.id)", included("folders.path")))?.execute(values)?;
    changed += tx
        .prepare_cached(&format!(
            "{INCLUDED_RANGES}DELETE FROM walked WHERE (place=?1 OR (place>=?2 AND place<?3)) AND {}",
            included("walked.place")
        ))?
        .execute(values)?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn db() -> FileListDb {
        FileListDb::from_connection(Connection::open_in_memory().unwrap()).unwrap()
    }
    #[test]
    fn single_file_range_visit_and_delete_vm_work_is_independent_of_siblings() {
        use rusqlite::StatementStatus::VmStep;
        fn evidence(n: usize) -> [i32; 4] {
            let db = db();
            db.write(|tx| {
                for i in 0..n {
                    put_file(tx, &file(&format!("q:/fiction/{i:05}.jpg")))?;
                }
                Ok(())
            })
            .unwrap();
            let scope = OwnedRange {
                root: "q:/fiction/00000.jpg".into(),
                exclusions: vec![],
            };
            let point =
                format!("SELECT f.path || '/' || l.name,l.kind,l.sig_mtime,l.sig_size{POINT_FROM}");
            let descendants = format!(
                "SELECT f.path || '/' || l.name,l.kind,l.sig_mtime,l.sig_size{DESCENDANTS_FROM}"
            );
            let delete_descendants = delete_descendants_sql();
            let sql: [&str; 4] = [&point, &descendants, DELETE_POINT, &delete_descendants];
            for statement in sql {
                db.conn
                    .prepare_cached(statement)
                    .unwrap()
                    .reset_status(VmStep);
            }
            let mut visited = vec![];
            db.visit_range(&scope, |row| visited.push(row.path))
                .unwrap();
            assert_eq!(visited, vec![scope.root.clone()]);
            assert_eq!(db.delete_range(&scope).unwrap(), 1);
            assert!(!db.contains_file(&scope.root).unwrap());
            sql.map(|s| db.conn.prepare_cached(s).unwrap().get_status(VmStep))
        }
        let small = evidence(10);
        let large = evidence(10_000);
        for (s, l) in small.into_iter().zip(large) {
            assert!(
                s > 0 && l > 0 && l <= s + 32,
                "VM steps small={s}, large={l}"
            );
        }
    }

    #[test]
    fn point_and_descendants_are_disjoint_even_during_file_folder_replacement() {
        let db = db();
        let paths = [
            "q:/fiction/item.png",
            "q:/fiction/item.png/inside.png",
            "q:/fiction/item.png/excluded/keep.png",
            "q:/fiction/item.png-next.png",
        ];
        for path in paths {
            db.upsert_file(&file(path)).unwrap();
        }
        let scope = OwnedRange {
            root: paths[0].into(),
            exclusions: vec!["q:/fiction/item.png/excluded".into()],
        };
        let mut found = vec![];
        db.visit_range(&scope, |row| found.push(row.path)).unwrap();
        found.sort();
        assert_eq!(found, vec![paths[0].to_owned(), paths[1].to_owned()]);
        let mut first = vec![];
        db.visit_range_until(&scope, |row| {
            first.push(row.path);
            std::ops::ControlFlow::Break(())
        })
        .unwrap();
        assert_eq!(first.len(), 1);
        db.delete_range(&scope).unwrap();
        assert!(db.read_range(&scope).unwrap().is_empty());
        for path in &paths[2..] {
            assert!(db.contains_file(path).unwrap());
        }
    }
    #[test]
    fn root_deletion_is_empty_and_trailing_separators_use_the_same_key() {
        let db = db();
        db.upsert_file(&file("D:/photos/a.jpg")).unwrap();
        for root in [r"D:\", "d:", "/"] {
            assert_eq!(db.delete_file(Path::new(root)).unwrap(), 0);
        }
        assert_eq!(db.delete_file(Path::new("D:/photos/a.jpg/")).unwrap(), 1);
    }
    #[test]
    fn unchanged_directory_with_backslashes_has_no_second_write() {
        let db = db();
        let mut f = file("D:/Photos/Sub/A.JPG");
        f.real_path = Some(r"D:\Photos\Sub\A.JPG".into());
        let children = vec![r"D:\Photos\Sub\Empty".into()];
        assert!(
            db.reconcile_directory(Path::new(r"D:\Photos\Sub"), &children, &[f.clone()])
                .unwrap()
                > 0
        );
        assert_eq!(
            db.reconcile_directory(Path::new(r"D:\Photos\Sub"), &children, &[f])
                .unwrap(),
            0
        );
    }
    #[test]
    fn protected_independent_place_survives_reconcile_replacement_and_range_delete() {
        let db = db();
        let protected = vec!["c:/photos/link/inner".to_owned()];
        let keep = file("c:/photos/link/inner/deep/keep.jpg");
        let remove = file("c:/photos/link/ordinary/deep/remove.jpg");
        db.upsert_file(&keep).unwrap();
        db.upsert_file(&remove).unwrap();
        db.mark_walked(Path::new(&protected[0]), "inner").unwrap();
        db.reconcile_directory_protected(Path::new("c:/photos"), &[], &[], &protected)
            .unwrap();
        assert_eq!(
            db.read_range(&scope("c:/photos")).unwrap(),
            vec![keep.clone()]
        );
        assert_eq!(
            db.walked(Path::new(&protected[0])).unwrap().as_deref(),
            Some("inner")
        );
        db.upsert_file(&remove).unwrap();
        assert!(db.has_descendants("c:/photos/link").unwrap());
        db.upsert_file_protected(&file("c:/photos/link"), &protected)
            .unwrap();
        assert_eq!(
            db.read_range(&scope(&protected[0])).unwrap(),
            vec![keep.clone()]
        );
        db.delete_range(&OwnedRange {
            root: "c:/photos/link".into(),
            exclusions: protected.clone(),
        })
        .unwrap();
        assert_eq!(db.read_range(&scope("c:/photos")).unwrap(), vec![keep]);
        assert_eq!(
            db.walked(Path::new(&protected[0])).unwrap().as_deref(),
            Some("inner")
        );
        assert!(!db.has_descendants("c:/photos/lin").unwrap());
    }
    #[test]
    fn existing_database_opens_while_another_connection_holds_the_write_lock() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("list.db");
        let writer = FileListDb::open_at(&path).unwrap();
        writer
            .write(|_| {
                let conn = Connection::open(&path)?;
                conn.busy_timeout(std::time::Duration::ZERO)?;
                FileListDb::from_connection(conn).map(|_| ())
            })
            .unwrap();
    }
    #[test]
    fn fresh_database_initialization_is_serialized_between_connections() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("fresh.db");
        // Establish WAL only, leaving the schema unpublished. Both initializers
        // then meet at the same checkpoint before entering initialization.
        let setup = Connection::open(&path).unwrap();
        setup.pragma_update(None, "journal_mode", "WAL").unwrap();
        let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let path = path.clone();
                let ready = ready.clone();
                std::thread::spawn(move || {
                    let conn = Connection::open(&path).unwrap();
                    ready.wait();
                    let db = FileListDb::from_connection(conn).unwrap();
                    assert_eq!(db.state("migration").unwrap(), None);
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
    }
    #[test]
    fn independent_connections_alternate_immediate_writes_with_normal_wal_sync() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("list.db");
        let a = FileListDb::open_at(&path).unwrap();
        let b = FileListDb::open_at(&path).unwrap();
        assert_eq!(
            a.conn
                .pragma_query_value::<i64, _>(None, "synchronous", |r| r.get(0))
                .unwrap(),
            1
        );
        for n in 0..20 {
            let db = if n % 2 == 0 { &a } else { &b };
            db.write(|tx| {
                let _: i64 = tx.query_row("SELECT count(*) FROM state", [], |r| r.get(0))?;
                tx.prepare_cached("INSERT INTO state VALUES(?1,'v')")?
                    .execute([n.to_string()])?;
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(
            b.conn
                .query_row("SELECT count(*) FROM state", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            20
        );
    }
    fn scope(root: &str) -> OwnedRange {
        OwnedRange {
            root: root_key(Path::new(root)),
            exclusions: vec![],
        }
    }
    fn file(path: &str) -> ListFile {
        ListFile {
            path: normalize_path(Path::new(path)),
            real_path: Some(path.replace('\\', "/")),
            kind: IndexKind::Image,
            sig_mtime: 7,
            sig_size: 8,
            body_mtime_ms: Some(7001),
            body_size: Some(8),
        }
    }

    #[test]
    fn schema_wal_version_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file_list.db");
        let db = FileListDb::open_at(&path).unwrap();
        assert_eq!(
            db.conn
                .pragma_query_value::<String, _>(None, "journal_mode", |r| r.get(0))
                .unwrap(),
            "wal"
        );
        assert_eq!(
            db.conn
                .pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
                .unwrap(),
            1
        );
        let count: i64 = db
            .conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 4);
        db.upsert_file(&file("C:/Photos/A.jpg")).unwrap();
        db.set_state("migrated", "1").unwrap();
        drop(db);
        let reopened = FileListDb::open_at(&path).unwrap();
        assert_eq!(reopened.read_range(&scope("c:/photos")).unwrap().len(), 1);
        assert_eq!(reopened.state("migrated").unwrap().as_deref(), Some("1"));
    }

    #[test]
    fn keys_roundtrip_drive_unc_special_unicode_and_nullable_migration() {
        let db = db();
        for path in [
            r"C:\A.JPG",
            r"\\Server\Share\A.JPG",
            "C:/photos/%_!😀全角İ.JPG",
        ] {
            let f = file(path);
            let (folder, name) = split_key(&f.path).unwrap();
            assert_eq!(format!("{folder}/{name}"), normalize_path(Path::new(path)));
            assert!(db.upsert_file(&f).unwrap() > 0);
            assert_eq!(db.upsert_file(&f).unwrap(), 0);
            assert_eq!(db.read_range(&scope(folder)).unwrap(), vec![f]);
        }
        let mut migrated = file("c:/old/a.epub");
        migrated.kind = IndexKind::Pdf;
        migrated.real_path = None;
        migrated.body_mtime_ms = None;
        migrated.body_size = None;
        db.upsert_file(&migrated).unwrap();
        assert_eq!(db.read_range(&scope("c:/old")).unwrap(), vec![migrated]);
    }

    #[test]
    fn reconcile_direct_children_prunes_missing_subtrees_but_not_neighbors() {
        let db = db();
        let a = file("c:/photos/a.jpg");
        let b = file("c:/photos/b.jpg");
        db.reconcile_directory(
            Path::new("c:/photos"),
            &["c:/photos/sub".into(), "c:/photos/empty".into()],
            &[a.clone(), b],
        )
        .unwrap();
        db.upsert_file(&file("c:/photos/sub/deep/a.jpg")).unwrap();
        let neighbor = file("c:/photos2/a.jpg");
        db.upsert_file(&neighbor).unwrap();
        let mut changed = a.clone();
        changed.sig_size = 9;
        assert!(
            db.reconcile_directory(
                Path::new("c:/photos"),
                &["c:/photos/empty".into()],
                &[changed.clone()]
            )
            .unwrap()
                > 0
        );
        assert_eq!(
            db.read_range(&scope("c:/photos")).unwrap(),
            vec![changed.clone()]
        );
        assert_eq!(
            db.reconcile_directory(
                Path::new("c:/photos"),
                &["c:/photos/empty".into()],
                &[changed]
            )
            .unwrap(),
            0
        );
        let empty: i64 = db
            .conn
            .query_row(
                "SELECT count(*) FROM folders WHERE path='c:/photos/empty'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(empty, 1);
        assert_eq!(db.read_range(&scope("c:/photos2")).unwrap(), vec![neighbor]);
        assert!(db.delete_file(Path::new(&a.path)).unwrap() > 0);
        assert_eq!(db.delete_file(Path::new(&a.path)).unwrap(), 0);
    }

    #[test]
    fn reconcile_prunes_migrated_deep_folder_without_ancestors() {
        let db = db();
        db.upsert_file(&file("c:/photos/sub/deep/a.jpg")).unwrap();
        db.reconcile_directory(Path::new("c:/photos"), &[], &[])
            .unwrap();
        assert!(db.read_range(&scope("c:/photos")).unwrap().is_empty());
    }

    #[test]
    fn range_exclusions_signatures_kinds_and_marks_are_exact() {
        let db = db();
        for (i, path) in [
            "c:/photos/a.jpg",
            "c:/photos/sub/a.pdf",
            "c:/photos/sub2/a.mp4",
            "c:/photos/%_!/a.mp3",
            "c:/photos2/a.jpg",
        ]
        .iter()
        .enumerate()
        {
            let mut f = file(path);
            f.kind = [
                IndexKind::Image,
                IndexKind::Pdf,
                IndexKind::Video,
                IndexKind::Audio,
                IndexKind::Image,
            ][i];
            db.upsert_file(&f).unwrap();
        }
        let r = OwnedRange {
            root: "c:/photos".into(),
            exclusions: vec!["c:/photos/sub".into()],
        };
        let rows = db.read_range(&r).unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|f| f.sig_mtime == 7 && f.sig_size == 8));
        assert!(db.mark_walked(Path::new("C:/Photos/"), "v1").unwrap() > 0);
        assert_eq!(db.mark_walked(Path::new("c:/photos"), "v1").unwrap(), 0);
        assert_eq!(
            db.walked(Path::new("c:/photos")).unwrap().as_deref(),
            Some("v1")
        );
        db.mark_walked(Path::new("c:/photos/sub"), "v1").unwrap();
        db.mark_walked(Path::new("c:/photos2"), "v1").unwrap();
        assert!(db.delete_range(&r).unwrap() > 0);
        assert!(db.read_range(&r).unwrap().is_empty());
        assert_eq!(db.read_range(&scope("c:/photos/sub")).unwrap().len(), 1);
        assert_eq!(db.read_range(&scope("c:/photos2")).unwrap().len(), 1);
        assert!(db.walked(Path::new("c:/photos")).unwrap().is_none());
        assert!(db.walked(Path::new("c:/photos/sub")).unwrap().is_some());
        assert!(db.walked(Path::new("c:/photos2")).unwrap().is_some());
        assert_eq!(db.clear_walked(Path::new("c:/photos2")).unwrap(), 1);
        assert_eq!(db.clear_walked(Path::new("c:/photos2")).unwrap(), 0);
        assert_eq!(db.set_state("migration", "done").unwrap(), 1);
        assert_eq!(db.set_state("migration", "done").unwrap(), 0);
        assert_eq!(db.set_state("migration", "again").unwrap(), 1);
        assert_eq!(db.state("migration").unwrap().as_deref(), Some("again"));
    }

    #[test]
    fn mutations_and_schema_publication_rollback_atomically() {
        let db = db();
        let a = file("c:/photos/a.jpg");
        let result: rusqlite::Result<()> = db.write(|tx| {
            put_file(tx, &a)?;
            tx.prepare_cached("INSERT INTO state VALUES('migration','1')")?
                .execute([])?;
            Err(rusqlite::Error::InvalidQuery)
        });
        assert!(result.is_err());
        assert!(db.read_range(&scope("c:/photos")).unwrap().is_empty());
        assert!(db.state("migration").unwrap().is_none());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("interrupted.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE state(key TEXT);").unwrap();
        drop(conn);
        // Fail the real initializer after its first tables were created.
        assert!(FileListDb::open_at(&path).is_err());
        let conn = Connection::open(&path).unwrap();
        assert_eq!(
            conn.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
                .unwrap(),
            0
        );
        assert!(conn.prepare_cached("SELECT * FROM folders").is_err());
        let mut bad = a.clone();
        bad.kind = IndexKind::Zip;
        assert!(
            db.reconcile_directory(Path::new("c:/photos"), &[], &[a, bad])
                .is_err()
        );
        assert!(db.read_range(&scope("c:/photos")).unwrap().is_empty());
    }

    #[test]
    fn unreadable_inventory_preserved_and_recreated_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file_list.db");
        let bytes = b"broken sqlite inventory";
        std::fs::write(&path, bytes).unwrap();
        let mut notices = Vec::new();
        let db = FileListDb::open_recovering(&path, |n| notices.push(n.to_owned())).unwrap();
        assert_eq!(notices.len(), 1);
        assert!(db.state("migration").unwrap().is_none());
        let saved: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains(".unreadable-"))
            .collect();
        assert_eq!(saved.len(), 1);
        assert_eq!(std::fs::read(&saved[0]).unwrap(), bytes);
        drop(db);
        let missing = dir.path().join("missing").join("file_list.db");
        notices.clear();
        assert!(FileListDb::open_recovering(&missing, |n| notices.push(n.to_owned())).is_err());
        assert_eq!(notices.len(), 2);
    }

    #[test]
    fn file_updates_include_real_spelling_body_kind_and_special_range_boundaries() {
        let db = db();
        let mut f = file("C:/Photos/%_!/A.JPG");
        let neighbor = file("C:/Photos/%xx!/B.JPG");
        db.upsert_file(&f).unwrap();
        db.upsert_file(&neighbor).unwrap();
        f.real_path = Some("C:/Photos/%_!/a.jpg".into());
        f.body_mtime_ms = Some(8009);
        f.body_size = Some(100);
        f.kind = IndexKind::Video;
        assert_eq!(db.upsert_file(&f).unwrap(), 1);
        assert_eq!(
            db.read_range(&scope("c:/photos/%_!")).unwrap(),
            vec![f.clone()]
        );
        // A point range is supported as well as a directory range.
        assert_eq!(db.read_range(&scope(&f.path)).unwrap(), vec![f]);
        db.delete_range(&scope("c:/photos/%_!")).unwrap();
        assert_eq!(db.read_range(&scope("c:/photos")).unwrap(), vec![neighbor]);
    }

    #[test]
    fn published_but_unreadable_schema_is_preserved_without_touching_other_databases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file_list.db");
        let fts = dir.path().join("fts_meta.db");
        std::fs::write(&fts, b"untouched FTS fixture").unwrap();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE state(key TEXT); PRAGMA user_version=1;")
            .unwrap();
        drop(conn);
        let mut notifications = 0;
        let db = FileListDb::open_recovering(&path, |_| notifications += 1).unwrap();
        assert_eq!(notifications, 1);
        assert!(db.state("migration").unwrap().is_none());
        assert_eq!(std::fs::read(&fts).unwrap(), b"untouched FTS fixture");
        assert_eq!(
            std::fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().contains(".unreadable-"))
                .count(),
            1
        );
    }

    #[test]
    fn streaming_visit_and_delete_with_multiple_exclusions() {
        let db = db();
        let paths = [
            "c:/photos/a.jpg",
            "c:/photos/b/b.jpg",
            "c:/photos/b/deeper/c.jpg",
            "c:/photos/b2/d.jpg",
            "c:/photos/d/e.jpg",
            "c:/photos/%_!/f.jpg",
            "c:/photos/😀全角/g.jpg",
            "c:/photos2/h.jpg",
        ];
        for path in paths {
            db.upsert_file(&file(path)).unwrap();
            db.mark_walked(Path::new(split_key(path).unwrap().0), "done")
                .unwrap();
        }
        let range = OwnedRange {
            root: "c:/photos".into(),
            exclusions: vec![
                "c:/photos/b".into(),
                "c:/photos/b/deeper".into(),
                "c:/photos/d".into(),
                "c:/photos/%_!".into(),
            ],
        };
        let mut visited = Vec::new();
        db.visit_range(&range, |row| visited.push(row)).unwrap();
        // Order is explicitly unspecified; compare content as a set.
        let expected: BTreeSet<_> = [
            "c:/photos/a.jpg",
            "c:/photos/b2/d.jpg",
            "c:/photos/😀全角/g.jpg",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(
            visited
                .iter()
                .map(|s| s.path.clone())
                .collect::<BTreeSet<_>>(),
            expected
        );
        assert!(
            visited
                .iter()
                .all(|s| s.kind == IndexKind::Image && s.sig_mtime == 7 && s.sig_size == 8)
        );
        assert_eq!(
            db.read_range(&range)
                .unwrap()
                .into_iter()
                .map(|f| f.path)
                .collect::<BTreeSet<_>>(),
            expected
        );
        assert!(db.delete_range(&range).unwrap() > 0);
        assert_eq!(db.delete_range(&range).unwrap(), 0);
        let mut count = 0;
        db.visit_range(&range, |_| count += 1).unwrap();
        assert_eq!(count, 0);
        let remaining: BTreeSet<_> = db
            .read_range(&scope("c:"))
            .unwrap()
            .into_iter()
            .map(|f| f.path)
            .collect();
        assert_eq!(
            remaining,
            paths
                .into_iter()
                .filter(|p| !expected.contains(*p))
                .map(str::to_owned)
                .collect()
        );
        for excluded in [
            "c:/photos/b",
            "c:/photos/b/deeper",
            "c:/photos/d",
            "c:/photos/%_!",
            "c:/photos2",
        ] {
            assert_eq!(
                db.walked(Path::new(excluded)).unwrap().as_deref(),
                Some("done")
            );
        }
        assert!(db.walked(Path::new("c:/photos")).unwrap().is_none());
        let blocked = OwnedRange {
            root: "c:/photos".into(),
            exclusions: vec!["c:".into()],
        };
        db.visit_range(&blocked, |_| panic!("excluded root must not be delivered"))
            .unwrap();
        assert_eq!(db.delete_range(&blocked).unwrap(), 0);
    }

    #[test]
    fn open_recovering_checks_schema_without_checking_stored_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file_list.db");
        let db = FileListDb::open_at(&path).unwrap();
        db.upsert_file(&file("c:/photos/a.jpg")).unwrap();
        db.set_state("migration", "done").unwrap();
        // A CHECK violation has intact SQLite pages and valid column shape.
        // Startup no longer scans stored rows, so this is deliberately not
        // a reason to quarantine the inventory at open time.
        db.conn
            .execute_batch("PRAGMA ignore_check_constraints=ON; UPDATE list_files SET kind=2;")
            .unwrap();
        drop(db);
        let consumer = FileListDb::open_at(&path).unwrap();
        assert_eq!(
            consumer.state("migration").unwrap().as_deref(),
            Some("done")
        );
        drop(consumer);
        let mut notices = 0;
        let startup = FileListDb::open_recovering(&path, |_| notices += 1).unwrap();
        assert_eq!(notices, 0);
        assert_eq!(startup.state("migration").unwrap().as_deref(), Some("done"));
        assert!(!rebuild_marker(&path).exists());
        assert_eq!(
            std::fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().contains(".unreadable-"))
                .count(),
            0
        );
    }

    #[test]
    fn healthy_inventory_has_no_rebuild_marker_or_quarantine() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file_list.db");
        let db = FileListDb::open_recovering(&path, |_| panic!("healthy open")).unwrap();
        db.set_state("migration", "done").unwrap();
        drop(db);
        let db = FileListDb::open_recovering(&path, |_| panic!("healthy reopen")).unwrap();
        assert_eq!(db.state("migration").unwrap().as_deref(), Some("done"));
        assert!(!rebuild_marker(&path).exists());
        assert!(!std::fs::read_dir(dir.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".unreadable-")
        }));
    }

    #[test]
    fn busy_and_check_constraint_errors_do_not_request_inventory_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file_list.db");
        let db = FileListDb::open_at(&path).unwrap();
        db.upsert_file(&file("c:/fiction/a.jpg")).unwrap();
        db.conn.busy_timeout(std::time::Duration::ZERO).unwrap();
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let busy = db.set_state("fiction", "value").unwrap_err();
        assert!(matches!(
            &busy,
            rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::DatabaseBusy
        ));
        mark_for_rebuild(&path, &busy);
        assert!(!rebuild_marker(&path).exists());
        other.execute_batch("ROLLBACK").unwrap();
        let constraint = db
            .conn
            .execute("UPDATE list_files SET kind=2", [])
            .unwrap_err();
        assert!(matches!(
            &constraint,
            rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::ConstraintViolation
        ));
        mark_for_rebuild(&path, &constraint);
        assert!(!rebuild_marker(&path).exists());
    }
}
