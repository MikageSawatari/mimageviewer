//! Read-only, keyset-paged access to the shared inventory. A connection never
//! survives one unit because startup may replace an unreadable inventory.
use super::decision::Failure;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::path::{Path, PathBuf};

pub(crate) const PAGE: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub folder_id: i64,
    pub rowid: i64,
    pub key: String,
    pub real_folder: Option<String>,
    pub real_name: Option<String>,
    pub sig_mtime: i64,
    pub sig_size: i64,
    pub body_mtime_ms: Option<i64>,
    pub body_size: Option<i64>,
}

impl Row {
    /// The normalized parent is for inventory comparisons only.
    pub fn folder(&self) -> &Path {
        Path::new(&self.key)
            .parent()
            .expect("inventory file has a parent")
    }
    pub fn source_path(&self) -> PathBuf {
        match (&self.real_folder, &self.real_name) {
            // The DB strips trailing separators, including drive roots (C:).
            // Reinsert the separator explicitly, never create a drive-relative path.
            (Some(folder), Some(name)) => PathBuf::from(format!("{folder}/{name}")),
            _ => PathBuf::from(&self.key),
        }
    }
    pub(super) fn folder_key(&self) -> &str {
        self.key.rsplit_once('/').expect("inventory key").0
    }
    pub fn name(&self) -> &str {
        self.key.rsplit_once('/').expect("inventory key").1
    }
    pub fn body_stamp(&self) -> Option<(i64, i64)> {
        Some((self.body_mtime_ms?, self.body_size?))
    }
    pub fn newest_cursor(&self) -> (i64, i64) {
        (self.sig_mtime, self.rowid)
    }
}

#[derive(Clone)]
pub(crate) struct Reader {
    path: PathBuf,
}

const SELECT: &str = "SELECT l.folder_id,l.rowid,f.path || '/' || l.name,f.real_path,l.real_name,l.sig_mtime,l.sig_size,l.body_mtime_ms,l.body_size FROM list_files l";
const JOIN: &str = " JOIN folders f ON f.id=l.folder_id";

fn decode(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        folder_id: row.get(0)?,
        rowid: row.get(1)?,
        key: row.get(2)?,
        real_folder: row.get(3)?,
        real_name: row.get(4)?,
        sig_mtime: row.get(5)?,
        sig_size: row.get(6)?,
        body_mtime_ms: row.get(7)?,
        body_size: row.get(8)?,
    })
}

impl Reader {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("file_list.db"),
        }
    }

    fn read_error(&self, error: rusqlite::Error) -> Failure {
        crate::file_list_db::mark_for_rebuild(&self.path, &error);
        error.into()
    }

    pub(super) fn open(&self) -> Result<Option<Connection>, Failure> {
        let exists = || {
            self.path
                .try_exists()
                .map_err(|e| Failure::Database(e.to_string()))
        };
        if !exists()? {
            return Ok(None);
        }
        let conn = match Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY) {
            Ok(conn) => conn,
            Err(_) if !exists()? => return Ok(None),
            Err(error) => return Err(self.read_error(error)),
        };
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| self.read_error(e))?;
        match version {
            0 => Ok(None),
            1 => Ok(Some(conn)),
            _ => Err(Failure::Database(format!(
                "unsupported file_list schema {version}"
            ))),
        }
    }

    /// A bounded page of folder keys, in folder ID order.
    pub fn folder_page(&self, cursor: i64) -> Result<Option<Vec<i64>>, Failure> {
        let Some(c) = self.open()? else {
            return Ok(None);
        };
        // Keep the unit bounded even where none of the folders have eligible
        // images. Per-folder filtering is done by visit_folder.
        let mut stmt = c
            .prepare("SELECT id FROM folders WHERE id>?1 ORDER BY id LIMIT ?2")
            .map_err(|e| self.read_error(e))?;
        let rows = stmt
            .query_map(params![cursor, PAGE as i64], |r| r.get(0))
            .map_err(|e| self.read_error(e))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| self.read_error(e))?;
        Ok(Some(rows))
    }

    /// A catalog unit streams its folder rows instead of buffering the entire
    /// folder, even when one directory contains hundreds of thousands of images.
    /// None means not ready; Some(false) means the visitor stopped early.
    pub fn visit_folder(
        &self,
        folder: i64,
        cutoff: i64,
        visit: impl FnMut(Row, bool) -> Result<bool, Failure>,
    ) -> Result<Option<bool>, Failure> {
        self.visit_folder_with_id(cutoff, |_| Ok(Some(folder)), visit)
    }

    pub(super) fn visit_folder_by_key(
        &self,
        folder: &str,
        cutoff: i64,
        visit: impl FnMut(Row, bool) -> Result<bool, Failure>,
    ) -> Result<Option<bool>, Failure> {
        self.visit_folder_with_id(
            cutoff,
            |tx| {
                tx.query_row("SELECT id FROM folders WHERE path=?1", [folder], |r| {
                    r.get(0)
                })
                .optional()
            },
            visit,
        )
    }

    fn visit_folder_with_id(
        &self,
        cutoff: i64,
        folder_id: impl FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<Option<i64>>,
        mut visit: impl FnMut(Row, bool) -> Result<bool, Failure>,
    ) -> Result<Option<bool>, Failure> {
        let Some(c) = self.open()? else {
            return Ok(None);
        };
        let tx = c.unchecked_transaction().map_err(|e| self.read_error(e))?;
        let Some(folder) = folder_id(&tx).map_err(|e| self.read_error(e))? else {
            return Ok(Some(true));
        };
        // The implicit (folder_id,name) primary-key index keeps each query
        // local to this folder, independently of the global mtime index.
        let unknown: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM list_files INDEXED BY sqlite_autoindex_list_files_1 WHERE folder_id=?1 AND kind=1 AND sig_mtime>=?2 AND real_name IS NULL)",
            params![folder, cutoff],
            |r| r.get(0),
        ).map_err(|e| self.read_error(e))?;
        let sql = format!(
            "{SELECT} INDEXED BY sqlite_autoindex_list_files_1{JOIN} WHERE l.folder_id=?1 AND l.kind=1 AND l.sig_mtime>=?2"
        );
        let mut stmt = tx.prepare(&sql).map_err(|e| self.read_error(e))?;
        let mut rows = stmt
            .query(params![folder, cutoff])
            .map_err(|e| self.read_error(e))?;
        while let Some(row) = rows.next().map_err(|e| self.read_error(e))? {
            // The visitor also accesses catalogs and idle_prepare.db. Only
            // errors from the inventory connection can mark this database.
            let row = decode(row).map_err(|e| self.read_error(e))?;
            if !visit(row, unknown)? {
                return Ok(Some(false));
            }
        }
        Ok(Some(true))
    }

    pub fn newest_page(
        &self,
        cursor: Option<(i64, i64)>,
        cutoff: i64,
    ) -> Result<Option<Vec<Row>>, Failure> {
        let Some(c) = self.open()? else {
            return Ok(None);
        };
        let (time, rowid) = cursor.unwrap_or((i64::MAX, i64::MAX));
        let sql = format!(
            "{SELECT} INDEXED BY list_files_kind_mtime{JOIN} WHERE l.kind=1 AND l.sig_mtime>=?1 AND (l.sig_mtime,l.rowid)<(?2,?3) ORDER BY l.sig_mtime DESC,l.rowid DESC LIMIT ?4"
        );
        let mut stmt = c.prepare(&sql).map_err(|e| self.read_error(e))?;
        let rows = stmt
            .query_map(params![cutoff, time, rowid, PAGE as i64], decode)
            .map_err(|e| self.read_error(e))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| self.read_error(e))?;
        Ok(Some(rows))
    }

    pub(super) fn prepare_by_key<'a>(
        &self,
        connection: &'a Connection,
    ) -> Result<rusqlite::Statement<'a>, Failure> {
        let sql = format!("{SELECT}{JOIN} WHERE f.path=?1 AND l.name=?2 AND l.kind=1");
        connection.prepare(&sql).map_err(|e| self.read_error(e))
    }

    pub(super) fn query_by_key(
        &self,
        stmt: &mut rusqlite::Statement<'_>,
        key: &str,
    ) -> Result<Option<Row>, Failure> {
        let Some((folder, name)) = key.rsplit_once('/') else {
            return Ok(None);
        };
        stmt.query_row(params![folder, name], decode)
            .optional()
            .map_err(|e| self.read_error(e))
    }

    #[cfg(test)]
    pub fn by_key(&self, key: &str) -> Result<Option<Row>, Failure> {
        if !key.contains('/') {
            return Ok(None);
        }
        let Some(c) = self.open()? else {
            return Ok(None);
        };
        self.query_by_key(&mut self.prepare_by_key(&c)?, key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_list_db::{FileListDb, ListFile};
    use crate::fts_index::IndexKind;
    use std::io::{Seek, SeekFrom, Write};

    fn image() -> ListFile {
        ListFile {
            path: "q:/fiction/photo.jpg".into(),
            real_path: None,
            kind: IndexKind::Image,
            sig_mtime: 7,
            sig_size: 8,
            body_mtime_ms: Some(7000),
            body_size: Some(8),
        }
    }

    #[test]
    fn source_path_preserves_real_drive_root_and_falls_back_for_unknown_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let db = FileListDb::open_at(&dir.path().join("file_list.db")).unwrap();
        let image = ListFile {
            path: "q:/photo.jpg".into(),
            real_path: Some("Q:/Photo.jpg".into()),
            ..image()
        };
        db.upsert_file(&image).unwrap();
        let reader = Reader::new(dir.path());
        let mut row = reader.by_key(&image.path).unwrap().unwrap();
        assert_eq!(row.real_folder.as_deref(), Some("Q:"));
        assert_eq!(row.source_path(), PathBuf::from("Q:/Photo.jpg"));
        row.real_name = None;
        assert_eq!(row.source_path(), PathBuf::from(&image.path));
        row.real_name = Some("Photo.jpg".into());
        row.real_folder = None;
        assert_eq!(row.source_path(), PathBuf::from(&image.path));
    }

    #[test]
    fn inventory_page_corruption_marks_next_start_and_preserves_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file_list.db");
        let marker = dir.path().join("file_list.db.rebuild");
        let db = FileListDb::open_at(&path).unwrap();
        db.upsert_file(&image()).unwrap();
        db.set_state("migration", "done").unwrap();
        drop(db);
        let conn = Connection::open(&path).unwrap();
        let page_size: u64 = conn
            .pragma_query_value(None, "page_size", |r| r.get(0))
            .unwrap();
        let page: u64 = conn
            .query_row(
                "SELECT rootpage FROM sqlite_schema WHERE name='list_files_kind_mtime'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        drop(conn);
        assert!(page > 1);
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::Start((page - 1) * page_size)).unwrap();
        file.write_all(&[0]).unwrap(); // Invalid b-tree page type; schema is intact.
        file.sync_all().unwrap();
        drop(file);
        let original = std::fs::read(&path).unwrap();
        let reader = Reader::new(dir.path());
        assert_eq!(reader.folder_page(0).unwrap().unwrap().len(), 1);
        assert!(!marker.exists());
        assert!(reader.newest_page(None, i64::MIN).is_err());
        assert!(marker.exists());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let mut notices = 0;
        let db = FileListDb::open_recovering(&path, |_| notices += 1).unwrap();
        assert_eq!(notices, 1);
        assert!(!marker.exists());
        assert!(db.state("migration").unwrap().is_none());
        let saved: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("file_list.db.unreadable-")
            })
            .collect();
        assert_eq!(saved.len(), 1);
        assert_eq!(std::fs::read(&saved[0]).unwrap(), original);
    }

    #[test]
    fn inventory_visitor_failure_does_not_mark_another_database_as_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file_list.db");
        let db = FileListDb::open_at(&path).unwrap();
        db.upsert_file(&image()).unwrap();
        let reader = Reader::new(dir.path());
        let folder = reader.folder_page(0).unwrap().unwrap()[0];
        let result = reader.visit_folder(folder, i64::MIN, |_, _| {
            Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                None,
            )
            .into())
        });
        assert!(result.is_err());
        assert!(!dir.path().join("file_list.db.rebuild").exists());
    }
}
