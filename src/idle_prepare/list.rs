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
    pub real_name: Option<String>,
    pub sig_mtime: i64,
    pub sig_size: i64,
    pub body_mtime_ms: Option<i64>,
    pub body_size: Option<i64>,
}

impl Row {
    pub fn folder(&self) -> &Path {
        Path::new(&self.key)
            .parent()
            .expect("inventory file has a parent")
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

const SELECT: &str = "SELECT l.folder_id,l.rowid,f.path || '/' || l.name,l.real_name,l.sig_mtime,l.sig_size,l.body_mtime_ms,l.body_size FROM list_files l";
const JOIN: &str = " JOIN folders f ON f.id=l.folder_id";

fn decode(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        folder_id: row.get(0)?,
        rowid: row.get(1)?,
        key: row.get(2)?,
        real_name: row.get(3)?,
        sig_mtime: row.get(4)?,
        sig_size: row.get(5)?,
        body_mtime_ms: row.get(6)?,
        body_size: row.get(7)?,
    })
}

impl Reader {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("file_list.db"),
        }
    }

    fn open(&self) -> Result<Option<Connection>, Failure> {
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
            Err(error) => return Err(error.into()),
        };
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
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
        let mut stmt = c.prepare("SELECT id FROM folders WHERE id>?1 ORDER BY id LIMIT ?2")?;
        let rows = stmt
            .query_map(params![cursor, PAGE as i64], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some(rows))
    }

    /// A catalog unit streams its folder rows instead of buffering the entire
    /// folder, even when one directory contains hundreds of thousands of images.
    /// None means not ready; Some(false) means the visitor stopped early.
    pub fn visit_folder(
        &self,
        folder: i64,
        cutoff: i64,
        mut visit: impl FnMut(Row, bool) -> Result<bool, Failure>,
    ) -> Result<Option<bool>, Failure> {
        let Some(c) = self.open()? else {
            return Ok(None);
        };
        let tx = c.unchecked_transaction()?;
        // The implicit (folder_id,name) primary-key index keeps each query
        // local to this folder, independently of the global mtime index.
        let unknown:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM list_files INDEXED BY sqlite_autoindex_list_files_1 WHERE folder_id=?1 AND kind=1 AND sig_mtime>=?2 AND real_name IS NULL)",params![folder,cutoff],|r|r.get(0))?;
        let sql = format!(
            "{SELECT} INDEXED BY sqlite_autoindex_list_files_1{JOIN} WHERE l.folder_id=?1 AND l.kind=1 AND l.sig_mtime>=?2"
        );
        let mut stmt = tx.prepare(&sql)?;
        let mut rows = stmt.query(params![folder, cutoff])?;
        while let Some(row) = rows.next()? {
            if !visit(decode(row)?, unknown)? {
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
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt
            .query_map(params![cutoff, time, rowid, PAGE as i64], decode)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some(rows))
    }

    pub fn by_key(&self, key: &str) -> Result<Option<Row>, Failure> {
        let Some((folder, name)) = key.rsplit_once('/') else {
            return Ok(None);
        };
        let Some(c) = self.open()? else {
            return Ok(None);
        };
        let sql = format!("{SELECT}{JOIN} WHERE f.path=?1 AND l.name=?2 AND l.kind=1");
        Ok(c.query_row(&sql, params![folder, name], decode)
            .optional()?)
    }
}
