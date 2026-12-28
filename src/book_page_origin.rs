//! Worker-only book page provenance.
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{
    cell::OnceCell,
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PageOrigin {
    File(PathBuf),
    ArchiveEntry { archive: PathBuf, entry: String },
    DocumentPage { document: PathBuf, page: u32 },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BookPageOrigin {
    Recorded(PageOrigin),
    CopyFromBookPage(PathBuf),
    None,
}
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS book_page_origins (page_key TEXT PRIMARY KEY, container TEXT NOT NULL, kind TEXT NOT NULL, page TEXT);";
fn connect(data: &Path, create: bool, write: bool) -> Result<Option<Connection>, String> {
    let path = data.join("book_page_origin.db");
    if !create {
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
            Ok(_) => {}
        }
    } else {
        std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
    }
    let flags = if create {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let conn = Connection::open_with_flags(path, flags).map_err(|e| e.to_string())?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    if create {
        conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    }
    Ok(Some(conn))
}
#[cfg(test)]
pub(crate) fn initialize_database_at(path: &Path) -> Result<(), String> {
    Connection::open(path)
        .map_err(|e| e.to_string())?
        .execute_batch(SCHEMA)
        .map_err(|e| e.to_string())
}
fn has_table(conn: &Connection) -> Result<bool, String> {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='book_page_origins')", [], |r| r.get(0)).map_err(|e| e.to_string())
}
fn read_row(conn: &Connection, key: &str) -> Result<Option<PageOrigin>, String> {
    if !has_table(conn)? {
        return Ok(None);
    }
    let row: Option<(String, String, Option<String>)> = conn
        .query_row(
            "SELECT container,kind,page FROM book_page_origins WHERE page_key=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    row.map(|(container, kind, page)| match kind.as_str() {
        "file" if page.is_none() => Ok(PageOrigin::File(container.into())),
        "archive_entry" => Ok(PageOrigin::ArchiveEntry {
            archive: container.into(),
            entry: page.ok_or("missing entry")?,
        }),
        "document_page" => Ok(PageOrigin::DocumentPage {
            document: container.into(),
            page: page
                .ok_or("missing page")?
                .parse::<u32>()
                .map_err(|e| e.to_string())?,
        }),
        _ => Err("invalid book page origin".into()),
    })
    .transpose()
}
pub(crate) fn read(data: &Path, page: &Path) -> Result<Option<PageOrigin>, String> {
    let Some(conn) = connect(data, false, false)? else {
        return Ok(None);
    };
    read_row(&conn, &crate::adjustment_db::normalize_path(page))
}
pub(crate) struct OriginWriter {
    data: PathBuf,
    connection: Option<Connection>,
    archives: HashMap<String, Option<PathBuf>>,
    archive_db: OnceCell<Option<crate::archive_cache::ArchiveCacheDb>>,
}
impl OriginWriter {
    pub(crate) fn new(data: &Path) -> Self {
        Self {
            data: data.into(),
            connection: None,
            archives: HashMap::new(),
            archive_db: OnceCell::new(),
        }
    }
    fn resolve(&mut self, origin: PageOrigin) -> Option<PageOrigin> {
        let PageOrigin::ArchiveEntry { archive, entry } = origin else {
            return Some(origin);
        };
        let database = self
            .archive_db
            .get_or_init(|| crate::archive_cache::ArchiveCacheDb::open_readonly().ok());
        let resolved = self
            .archives
            .entry(crate::path_key::normalize_keep_drive(&archive))
            .or_insert_with(|| {
                let snapshot = database
                    .as_ref()
                    .and_then(|db| db.snapshot_for_cached_zip(&archive));
                match snapshot {
                    Some(snapshot) => snapshot.is_current().then_some(snapshot.source_path),
                    None if crate::archive_cache::is_under_cache_root(&archive) => None,
                    None => Some(archive.clone()),
                }
            });
        resolved
            .clone()
            .map(|archive| PageOrigin::ArchiveEntry { archive, entry })
    }
    pub(crate) fn prepare_destination(
        &mut self,
        destination: &Path,
        origin: BookPageOrigin,
    ) -> Result<(), String> {
        let (origin, copy_source) = match origin {
            BookPageOrigin::Recorded(origin) => (self.resolve(origin), None),
            BookPageOrigin::CopyFromBookPage(source) => (None, Some(source)),
            BookPageOrigin::None => (None, None),
        };
        if self.connection.is_none() {
            self.connection = connect(&self.data, origin.is_some(), true)?;
        }
        let Some(conn) = self.connection.as_mut() else {
            return Ok(());
        };
        if origin.is_some() {
            conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        } else if !has_table(conn)? {
            return Ok(());
        }
        let transaction = conn.transaction().map_err(|e| e.to_string())?;
        let origin = if let Some(source) = copy_source {
            read_row(&transaction, &crate::adjustment_db::normalize_path(&source))?
        } else {
            origin
        };
        let key = crate::adjustment_db::normalize_path(destination);
        transaction
            .execute("DELETE FROM book_page_origins WHERE page_key=?1", [&key])
            .map_err(|e| e.to_string())?;
        if let Some(origin) = origin {
            let (container, kind, page) = match origin {
                PageOrigin::File(path) => (path, "file", None),
                PageOrigin::ArchiveEntry { archive, entry } => {
                    (archive, "archive_entry", Some(entry))
                }
                PageOrigin::DocumentPage { document, page } => {
                    (document, "document_page", Some(page.to_string()))
                }
            };
            transaction.execute("INSERT INTO book_page_origins(page_key,container,kind,page) VALUES (?1,?2,?3,?4)", rusqlite::params![key, container.to_string_lossy(), kind, page]).map_err(|e| e.to_string())?;
        }
        transaction.commit().map_err(|e| e.to_string())
    }
}
#[cfg(test)]
#[path = "book_page_origin_tests.rs"]
mod tests;

/// Worker-only existence check shared by book and collection jumps.
pub(crate) fn probe_origin(origin: &PageOrigin) -> (bool, bool) {
    let path = origin.container();
    (
        std::fs::metadata(path)
            .is_ok_and(|metadata| matches!(origin, PageOrigin::File(_)) || metadata.is_file()),
        path.parent()
            .is_some_and(|parent| std::fs::metadata(parent).is_ok_and(|m| m.is_dir())),
    )
}
impl PageOrigin {
    pub(crate) fn container(&self) -> &Path {
        match self {
            Self::File(path) => path,
            Self::ArchiveEntry { archive, .. } => archive,
            Self::DocumentPage { document, .. } => document,
        }
    }
}
