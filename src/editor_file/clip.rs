use super::*;
use rusqlite::{Connection, DatabaseName, config::DbConfig, limits::Limit, serialize::OwnedData};
use std::ptr::NonNull;

const MAX_SQLITE: u64 = 256 * 1024 * 1024;
const MAX_SQL_VALUE: i32 = 64 * 1024 * 1024;
const MAX_SQL_LENGTH: i32 = 64 * 1024;
const MAX_SQL_COLUMNS: i32 = 256;
const MAX_SQL_DEPTH: i32 = 64;
const SQL_PROGRESS_INTERVAL: i32 = 1000;
const SQL_PROGRESS_CALLS: u32 = 10_000;

fn sql_chunk(r: &mut (impl Read + Seek), cancel: Option<&AtomicBool>) -> Result<(u64, u64)> {
    let len = file_len(r)?;
    if read_array::<8>(r)? != *b"CSFCHUNK" {
        return Err(Error::NotFormat);
    }
    if be64(r)? != len || be64(r)? != 24 {
        return Err(Error::Corrupt);
    }
    let mut pos = 24;
    while pos < len {
        checkpoint(cancel)?;
        end_at(pos, 16, len)?;
        r.seek(SeekFrom::Start(pos))?;
        let tag = read_array::<8>(r)?;
        let size = be64(r)?;
        let body = pos + 16;
        let end = end_at(body, size, len)?;
        if tag == *b"CHNKSQLi" {
            return check_chunk(body, size);
        }
        if tag == *b"CHNKHead" && size == 40 {
            skip(r, 8, end)?;
            let linked = be64(r)?;
            if end_at(linked, 16, len).is_ok() {
                r.seek(SeekFrom::Start(linked))?;
                if read_array::<8>(r)? == *b"CHNKSQLi" {
                    let n = be64(r)?;
                    if end_at(linked + 16, n, len).is_ok() {
                        return check_chunk(linked + 16, n);
                    }
                }
            }
        }
        pos = end;
    }
    Err(Error::NoComposite)
}
fn check_chunk(body: u64, size: u64) -> Result<(u64, u64)> {
    if size > MAX_SQLITE {
        return Err(Error::TooLarge);
    }
    if size < 100 {
        return Err(Error::Corrupt);
    }
    Ok((body, size))
}
fn owned_data(r: &mut impl Read, size: u64, cancel: Option<&AtomicBool>) -> Result<OwnedData> {
    let size = usize::try_from(size).map_err(|_| Error::TooLarge)?;
    if size < 100 || size as u64 > MAX_SQLITE {
        return Err(Error::TooLarge);
    }
    // SAFETY: SQLite allocates this region; it is initialized before the slice
    // is read, and OwnedData frees it on every early return or transfers it to SQLite.
    unsafe {
        let ptr = NonNull::new(rusqlite::ffi::sqlite3_malloc64(size as u64).cast::<u8>())
            .ok_or(Error::TooLarge)?;
        let owned = OwnedData::from_raw_nonnull(ptr, size);
        ptr.as_ptr().write_bytes(0, size);
        let bytes = std::slice::from_raw_parts_mut(ptr.as_ptr(), size);
        for chunk in bytes.chunks_mut(64 * 1024) {
            checkpoint(cancel)?;
            r.read_exact(chunk)?;
        }
        checkpoint(cancel)?;
        if !bytes.starts_with(b"SQLite format 3\0") {
            return Err(Error::Corrupt);
        }
        if bytes[18] == 2 && bytes[19] == 2 {
            bytes[18] = 1;
            bytes[19] = 1;
        }
        Ok(owned)
    }
}
fn db(
    r: &mut (impl Read + Seek),
    pos: u64,
    size: u64,
    cancel: Option<&AtomicBool>,
) -> Result<Connection> {
    r.seek(SeekFrom::Start(pos))?;
    let mut db = Connection::open_in_memory()?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_SQL_VALUE);
    db.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, MAX_SQL_LENGTH);
    db.set_limit(Limit::SQLITE_LIMIT_COLUMN, MAX_SQL_COLUMNS);
    db.set_limit(Limit::SQLITE_LIMIT_EXPR_DEPTH, MAX_SQL_DEPTH);
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.execute_batch("PRAGMA cell_size_check=ON")?;
    let mut calls = 0;
    db.progress_handler(
        SQL_PROGRESS_INTERVAL,
        Some(move || {
            calls += 1;
            calls >= SQL_PROGRESS_CALLS
        }),
    );
    db.deserialize(DatabaseName::Main, owned_data(r, size, cancel)?, true)?;
    Ok(db)
}
fn columns(db: &Connection, table: &str) -> Result<Vec<String>> {
    // The only table names supplied here are fixed literals.
    let mut list = db.prepare("PRAGMA main.table_list")?;
    let mut rows = list.query([])?;
    let mut found = false;
    while let Some(row) = rows.next()? {
        if row.get_ref(0)?.as_str().map_err(|_| Error::Corrupt)? == "main"
            && row
                .get_ref(1)?
                .as_str()
                .map_err(|_| Error::Corrupt)?
                .eq_ignore_ascii_case(table)
        {
            if row.get_ref(2)?.as_str().map_err(|_| Error::Corrupt)? != "table" {
                return Err(Error::Corrupt);
            }
            found = true;
            break;
        }
    }
    if !found {
        return Err(Error::NoComposite);
    }
    let mut stmt = db.prepare(if table == "Canvas" {
        "PRAGMA main.table_xinfo('Canvas')"
    } else {
        "PRAGMA main.table_xinfo('CanvasPreview')"
    })?;
    let mut rows = stmt.query([])?;
    let mut names = Vec::new();
    names
        .try_reserve_exact(MAX_SQL_COLUMNS as usize)
        .map_err(|_| Error::TooLarge)?;
    while let Some(row) = rows.next()? {
        if row.get::<_, i32>(6)? == 0 {
            let name: String = row.get(1)?;
            if name.len() > MAX_SQL_LENGTH as usize || names.len() >= MAX_SQL_COLUMNS as usize {
                return Err(Error::Corrupt);
            }
            names.push(name);
        }
    }
    if names.is_empty() {
        return Err(Error::NoComposite);
    }
    Ok(names)
}
fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
fn original(db: &Connection) -> Option<[u32; 2]> {
    let names = columns(db, "Canvas").ok()?;
    let fields = [
        "CanvasWidth",
        "CanvasHeight",
        "CanvasUnit",
        "CanvasResolution",
    ];
    let mut sql = String::from("SELECT ");
    for (i, field) in fields.iter().enumerate() {
        let name = names.iter().find(|name| name.eq_ignore_ascii_case(field))?;
        if i != 0 {
            sql.push(',');
        }
        sql.push_str(&quote(name));
    }
    sql.push_str(" FROM main.Canvas LIMIT 1");
    let (w, h, unit, dpi): (f64, f64, i32, f64) = db
        .query_row(&sql, [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .ok()?;
    if !w.is_finite()
        || !h.is_finite()
        || w <= 0.
        || h <= 0.
        || unit != 0 && (!dpi.is_finite() || dpi <= 0.)
    {
        return None;
    }
    let factor = match unit {
        0 => 1.,
        1 => dpi / 2.54,
        2 => dpi / 25.4,
        3 => dpi,
        5 => dpi / 72.,
        _ => return None,
    };
    let dims = [(w * factor).round(), (h * factor).round()];
    dims.iter()
        .all(|n| n.is_finite() && *n > 0. && *n <= 300_000.)
        .then(|| dims.map(|n| n as u32))
}
/// Development survey only: canvas width, height, unit, resolution and the
/// size of the embedded database.
#[cfg(feature = "dev-tools")]
pub(super) fn canvas_fields(r: &mut (impl Read + Seek)) -> Result<((f64, f64, i32, f64), u64)> {
    r.rewind()?;
    let (pos, size) = sql_chunk(r, None)?;
    let db = db(r, pos, size, None)?;
    let fields = db.query_row(
        "SELECT CanvasWidth, CanvasHeight, CanvasUnit, CanvasResolution FROM main.Canvas LIMIT 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    Ok((fields, size))
}
fn with_preview<T>(db: &Connection, run: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
    let names = columns(db, "CanvasPreview")?;
    let mut sql = String::from("SELECT ");
    for (i, name) in names.iter().enumerate() {
        if i != 0 {
            sql.push(',');
        }
        sql.push_str(&quote(name));
        if sql.len() > MAX_SQL_LENGTH as usize {
            return Err(Error::Corrupt);
        }
    }
    sql.push_str(" FROM main.CanvasPreview LIMIT 1");
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    let row = rows.next()?.ok_or(Error::NoComposite)?;
    for i in 0..names.len() {
        if let Ok(bytes) = row.get_ref(i)?.as_blob() {
            if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                return run(bytes);
            }
        }
    }
    Err(Error::NoComposite)
}
pub(super) fn plan(
    r: &mut (impl Read + Seek),
    limits: Limits,
    ticket: &mut Ticket<'_>,
) -> Result<[u32; 2]> {
    let cancel = ticket.cancel;
    let (pos, size) = sql_chunk(r, cancel)?;
    ticket.ensure([0, 0], size)?;
    let db = db(r, pos, size, cancel)?;
    let dims = with_preview(&db, |b| png_dims(b, limits))?;
    ticket.ensure(dims, 0)?;
    Ok(dims)
}
pub(super) fn decode(
    r: &mut (impl Read + Seek),
    limits: Limits,
    ticket: &mut Ticket<'_>,
) -> Result<Raster> {
    let cancel = ticket.cancel;
    let (pos, size) = sql_chunk(r, cancel)?;
    ticket.ensure([0, 0], size)?;
    let db = db(r, pos, size, cancel)?;
    let dims = with_preview(&db, |b| png_dims(b, limits))?;
    let original = original(&db);
    ticket.ensure(dims, 0)?;
    let image = with_preview(&db, |b| png_admitted(b, limits, cancel))?;
    let preview = original
        .filter(|[w, h]| *w > image.width() || *h > image.height())
        .map(|dims| EmbeddedPreview {
            original: Some(dims),
        });
    Ok(Raster { image, preview })
}
