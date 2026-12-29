//! Rebuildable bookkeeping, owned exclusively by the idle worker.

use super::decision::{Failure, Kind};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::path::Path;
use uuid::Uuid;

const FILE_NAME: &str = "idle_prepare.db";
const VERSION: i64 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ItemStamp {
    pub(crate) item_key: String,
    pub(crate) body_mtime_ms: i64,
    pub(crate) body_size: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub(crate) enum SkipReason {
    UnreadableImage = 1,
    InterruptedTwice = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) target: i64,
    pub(crate) completed: i64,
    pub(crate) counted_at_ms: i64,
}

#[derive(Debug, PartialEq, Eq)]
struct Interrupted {
    kind: i64,
    item: ItemStamp,
    attempts: i64,
}

pub(crate) struct IdlePrepareDb {
    conn: Connection,
    // The previous process's first interruption, if any. This is historical
    // evidence; the singleton DB row belongs to the current read only.
    previous: Option<Interrupted>,
}

impl IdlePrepareDb {
    pub(crate) fn open(data_dir: &Path) -> Result<Self, Failure> {
        let path = data_dir.join(FILE_NAME);
        let exists = path
            .try_exists()
            .map_err(|e| Failure::Database(e.to_string()))?;
        let mut create = !exists;
        if exists {
            let read = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .and_then(|conn| validate(&conn));
            if let Err(error) = read {
                crate::logger::log(format!("idle_prepare: unreadable DB, rebuilding: {error}"));
                // Only these files belong to this rebuildable store. Keep the
                // unreadable bytes for diagnosis, as file_list.db does.
                let suffix = format!(".unreadable-{}", Uuid::new_v4());
                for tail in ["", "-wal", "-shm", "-journal"] {
                    let name = format!("{FILE_NAME}{tail}");
                    let source = data_dir.join(&name);
                    if source
                        .try_exists()
                        .map_err(|e| Failure::Database(e.to_string()))?
                    {
                        std::fs::rename(&source, data_dir.join(format!("{name}{suffix}")))
                            .map_err(|e| Failure::Database(e.to_string()))?;
                    }
                }
                create = true;
            }
        }
        // A failure from this point is a write/open-for-write failure. Return
        // it to the owner; do not try to recover by replacing the database.
        let conn = Connection::open(&path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        if create {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(
                "CREATE TABLE skipped(
                    kind INTEGER NOT NULL, item_key TEXT NOT NULL,
                    body_mtime_ms INTEGER NOT NULL, body_size INTEGER NOT NULL,
                    reason INTEGER NOT NULL CHECK(reason IN (1,2)),
                    PRIMARY KEY(kind,item_key));
                 CREATE TABLE reading(
                    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                    kind INTEGER NOT NULL, item_key TEXT NOT NULL,
                    body_mtime_ms INTEGER NOT NULL, body_size INTEGER NOT NULL,
                    attempts INTEGER NOT NULL CHECK(attempts IN (1,2)));
                 CREATE TABLE counts(
                    favorite_id TEXT NOT NULL, kind INTEGER NOT NULL,
                    target INTEGER NOT NULL CHECK(target>=0),
                    completed INTEGER NOT NULL CHECK(completed>=0 AND completed<=target),
                    counted_at_ms INTEGER NOT NULL, PRIMARY KEY(favorite_id,kind));
                 CREATE TABLE counts_scope(kind INTEGER PRIMARY KEY, signature TEXT NOT NULL);",
            )?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
        }
        let mut db = Self {
            conn,
            previous: None,
        };
        db.recover_interruption()?;
        Ok(db)
    }

    fn recover_interruption(&mut self) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let previous = tx.query_row(
            "SELECT kind,item_key,body_mtime_ms,body_size,attempts FROM reading WHERE singleton=1",
            [],
            |row| Ok(Interrupted {
                kind: row.get(0)?,
                item: ItemStamp {
                    item_key: row.get(1)?,
                    body_mtime_ms: row.get(2)?,
                    body_size: row.get(3)?,
                },
                attempts: row.get(4)?,
            }),
        ).optional()?;
        if let Some(previous) = previous {
            if previous.attempts == 2 {
                put_skip(
                    &tx,
                    previous.kind,
                    &previous.item,
                    SkipReason::InterruptedTwice,
                )?;
            } else {
                self.previous = Some(previous);
            }
            tx.execute("DELETE FROM reading", [])?;
        }
        tx.commit()
    }

    pub(crate) fn is_skipped(&self, kind: Kind, item: &ItemStamp) -> rusqlite::Result<bool> {
        self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM skipped WHERE kind=?1 AND item_key=?2
             AND body_mtime_ms=?3 AND body_size=?4)",
            params![
                kind as i64,
                item.item_key,
                item.body_mtime_ms,
                item.body_size
            ],
            |row| row.get(0),
        )
    }

    pub(crate) fn skip(
        &self,
        kind: Kind,
        item: &ItemStamp,
        reason: SkipReason,
    ) -> rusqlite::Result<()> {
        put_skip(&self.conn, kind as i64, item, reason)
    }

    /// The caller requests a full review after clearing the skips. Forget the
    /// previous crash evidence too, so the explicit retry starts afresh.
    pub(crate) fn retry_skipped(&mut self) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM skipped", [])?;
        self.previous = None;
        Ok(())
    }

    pub(crate) fn skipped_count(&self) -> rusqlite::Result<usize> {
        self.conn
            .query_row("SELECT count(*) FROM skipped", [], |r| r.get(0))
    }

    /// Surround the actual image read, after the final signature/admission
    /// check. All normal returns, including cancellation and decode failure,
    /// clear the marker. A failed DB write propagates and stops the kind.
    pub(crate) fn with_read_marker<T>(
        &mut self,
        kind: Kind,
        item: &ItemStamp,
        read: impl FnOnce() -> T,
    ) -> rusqlite::Result<T> {
        self.begin_read(kind, item)?;
        let result = read();
        self.finish_read(kind, item)?;
        Ok(result)
    }

    fn begin_read(&self, kind: Kind, item: &ItemStamp) -> rusqlite::Result<()> {
        let attempts = if self.same_previous(kind, item) { 2 } else { 1 };
        self.conn.execute(
            "INSERT INTO reading(singleton,kind,item_key,body_mtime_ms,body_size,attempts)
             VALUES(1,?1,?2,?3,?4,?5)",
            params![
                kind as i64,
                item.item_key,
                item.body_mtime_ms,
                item.body_size,
                attempts
            ],
        )?;
        Ok(())
    }

    fn finish_read(&mut self, kind: Kind, item: &ItemStamp) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM reading", [])?;
        if self.same_previous(kind, item) {
            self.previous = None;
        }
        Ok(())
    }

    fn same_previous(&self, kind: Kind, item: &ItemStamp) -> bool {
        self.previous
            .as_ref()
            .is_some_and(|previous| previous.kind == kind as i64 && previous.item == *item)
    }

    /// The whole target set defines ownership across nested favorites. An old
    /// count is meaningless if any target/range changed, including changes
    /// committed immediately before exit.
    pub(crate) fn ensure_counts_scope(
        &self,
        kind: Kind,
        signature: &str,
    ) -> rusqlite::Result<bool> {
        let current = self
            .conn
            .query_row(
                "SELECT signature FROM counts_scope WHERE kind=?1",
                [kind as i64],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        if current.as_deref() == Some(signature) {
            return Ok(false);
        }
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM counts WHERE kind=?1", [kind as i64])?;
        tx.execute("INSERT INTO counts_scope(kind,signature) VALUES(?1,?2) ON CONFLICT(kind) DO UPDATE SET signature=excluded.signature",params![kind as i64, signature])?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn save_counts(
        &self,
        favorite_id: Uuid,
        kind: Kind,
        counts: Counts,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO counts(favorite_id,kind,target,completed,counted_at_ms) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(favorite_id,kind) DO UPDATE SET target=excluded.target,
             completed=excluded.completed,counted_at_ms=excluded.counted_at_ms",
            params![favorite_id.to_string(), kind as i64, counts.target, counts.completed, counts.counted_at_ms],
        )?;
        Ok(())
    }

    pub(crate) fn counts(&self, favorite_id: Uuid, kind: Kind) -> rusqlite::Result<Option<Counts>> {
        self.conn.query_row(
            "SELECT target,completed,counted_at_ms FROM counts WHERE favorite_id=?1 AND kind=?2",
            params![favorite_id.to_string(), kind as i64],
            |row| Ok(Counts { target: row.get(0)?, completed: row.get(1)?, counted_at_ms: row.get(2)? }),
        ).optional()
    }

    #[cfg(test)]
    pub(crate) fn clear_counts(&self, favorite_id: Uuid, kind: Kind) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM counts WHERE favorite_id=?1 AND kind=?2",
            params![favorite_id.to_string(), kind as i64],
        )?;
        Ok(())
    }
}

fn put_skip(
    conn: &Connection,
    kind: i64,
    item: &ItemStamp,
    reason: SkipReason,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO skipped(kind,item_key,body_mtime_ms,body_size,reason) VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(kind,item_key) DO UPDATE SET body_mtime_ms=excluded.body_mtime_ms,
         body_size=excluded.body_size,reason=excluded.reason",
        params![
            kind,
            item.item_key,
            item.body_mtime_ms,
            item.body_size,
            reason as i64
        ],
    )?;
    Ok(())
}

fn validate(conn: &Connection) -> rusqlite::Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version != VERSION {
        return Err(rusqlite::Error::InvalidQuery);
    }
    conn.prepare("SELECT kind,item_key,body_mtime_ms,body_size,reason FROM skipped")?;
    conn.prepare("SELECT singleton,kind,item_key,body_mtime_ms,body_size,attempts FROM reading")?;
    conn.prepare("SELECT favorite_id,kind,target,completed,counted_at_ms FROM counts")?;
    conn.prepare("SELECT kind,signature FROM counts_scope")?;
    let check: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if check != "ok" {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> ItemStamp {
        ItemStamp {
            item_key: "q:/fiction/one.jpg".into(),
            body_mtime_ms: 7001,
            body_size: 123,
        }
    }

    #[test]
    fn unreadable_and_wrong_version_are_rebuilt_in_the_supplied_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let neighbor = dir.path().join("other.db");
        std::fs::write(&neighbor, b"unrelated fixture").unwrap();
        std::fs::write(&path, b"invalid SQLite fixture").unwrap();
        let db = IdlePrepareDb::open(dir.path()).unwrap();
        assert!(!db.is_skipped(Kind::Thumbnail, &item()).unwrap());
        assert_eq!(
            db.conn
                .pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
                .unwrap(),
            VERSION
        );
        assert_eq!(
            db.conn
                .pragma_query_value::<String, _>(None, "journal_mode", |r| r.get(0))
                .unwrap(),
            "wal"
        );
        db.conn.pragma_update(None, "user_version", 99).unwrap();
        drop(db);
        let db = IdlePrepareDb::open(dir.path()).unwrap();
        assert_eq!(
            db.conn
                .pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
                .unwrap(),
            VERSION
        );
        assert_eq!(std::fs::read(neighbor).unwrap(), b"unrelated fixture");
    }

    #[test]
    fn two_interrupted_reads_skip_only_the_same_body() {
        let dir = tempfile::tempdir().unwrap();
        let item = item();
        let kind = Kind::Thumbnail;
        {
            let db = IdlePrepareDb::open(dir.path()).unwrap();
            db.begin_read(kind, &item).unwrap();
            // Simulate loss of the process before finish_read.
        }
        {
            let mut db = IdlePrepareDb::open(dir.path()).unwrap();
            assert!(!db.is_skipped(kind, &item).unwrap());
            let mut other = item.clone();
            other.item_key = "q:/fiction/other.jpg".into();
            db.with_read_marker(kind, &other, || ()).unwrap();
            db.begin_read(kind, &item).unwrap();
            assert_eq!(
                db.conn
                    .query_row("SELECT attempts FROM reading", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                2
            );
        }
        let mut db = IdlePrepareDb::open(dir.path()).unwrap();
        assert!(db.is_skipped(kind, &item).unwrap());
        assert_eq!(
            db.conn
                .query_row("SELECT reason FROM skipped", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            SkipReason::InterruptedTwice as i64
        );
        assert_eq!(
            db.conn
                .query_row("SELECT count(*) FROM reading", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        let mut newer = item.clone();
        newer.body_mtime_ms += 1;
        assert!(!db.is_skipped(kind, &newer).unwrap());
        let mut bigger = item.clone();
        bigger.body_size += 1;
        assert!(!db.is_skipped(kind, &bigger).unwrap());
        db.retry_skipped().unwrap();
        assert!(!db.is_skipped(kind, &item).unwrap());
    }

    #[test]
    fn ordinary_completion_cancellation_and_failure_clear_the_read_marker() {
        let dir = tempfile::tempdir().unwrap();
        let item = item();
        let kind = Kind::Thumbnail;
        {
            let db = IdlePrepareDb::open(dir.path()).unwrap();
            db.begin_read(kind, &item).unwrap();
        }
        {
            let mut db = IdlePrepareDb::open(dir.path()).unwrap();
            assert_eq!(
                db.with_read_marker(kind, &item, || Some(7)).unwrap(),
                Some(7)
            );
            // None for cancellation, Err for a normally returned read error.
            assert_eq!(
                db.with_read_marker(kind, &item, || None::<u8>).unwrap(),
                None
            );
            assert_eq!(
                db.with_read_marker(kind, &item, || Err::<(), _>("fictional read error"))
                    .unwrap(),
                Err("fictional read error")
            );
            assert_eq!(
                db.conn
                    .query_row("SELECT count(*) FROM reading", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                0
            );
            db.begin_read(kind, &item).unwrap();
            assert_eq!(
                db.conn
                    .query_row("SELECT attempts FROM reading", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                1
            );
        }
        let db = IdlePrepareDb::open(dir.path()).unwrap();
        assert!(!db.is_skipped(kind, &item).unwrap());
    }

    #[test]
    fn changed_body_or_explicit_retry_does_not_inherit_the_first_crash() {
        let dir = tempfile::tempdir().unwrap();
        let item = item();
        let kind = Kind::Thumbnail;
        let db = IdlePrepareDb::open(dir.path()).unwrap();
        db.begin_read(kind, &item).unwrap();
        drop(db);
        let mut db = IdlePrepareDb::open(dir.path()).unwrap();
        let mut changed = item.clone();
        changed.body_size += 1;
        db.with_read_marker(kind, &changed, || ()).unwrap();
        db.skip(kind, &changed, SkipReason::UnreadableImage)
            .unwrap();
        assert!(db.is_skipped(kind, &changed).unwrap());
        assert!(!db.is_skipped(kind, &item).unwrap());
        db.retry_skipped().unwrap();
        db.begin_read(kind, &item).unwrap();
        assert_eq!(
            db.conn
                .query_row("SELECT attempts FROM reading", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert!(!db.is_skipped(kind, &changed).unwrap());
    }

    #[test]
    fn counts_are_overwritten_per_favorite_and_kind_and_can_be_invalidated() {
        let dir = tempfile::tempdir().unwrap();
        let kind = Kind::Thumbnail;
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let first = Counts {
            target: 10,
            completed: 3,
            counted_at_ms: 100,
        };
        let second = Counts {
            target: 11,
            completed: 9,
            counted_at_ms: 200,
        };
        let db = IdlePrepareDb::open(dir.path()).unwrap();
        assert_eq!(db.counts(a, kind).unwrap(), None);
        db.save_counts(a, kind, first).unwrap();
        db.save_counts(b, kind, first).unwrap();
        db.save_counts(a, kind, second).unwrap();
        drop(db);
        let db = IdlePrepareDb::open(dir.path()).unwrap();
        assert_eq!(db.counts(a, kind).unwrap(), Some(second));
        assert_eq!(db.counts(b, kind).unwrap(), Some(first));
        db.clear_counts(a, kind).unwrap();
        assert_eq!(db.counts(a, kind).unwrap(), None);
        assert_eq!(db.counts(b, kind).unwrap(), Some(first));
    }
    #[test]
    fn persisted_counts_scope_clears_old_targets_after_restart_without_removing_skips() {
        let dir = tempfile::tempdir().unwrap();
        let kind = Kind::Thumbnail;
        let id = Uuid::from_u128(1);
        let count = Counts {
            target: 4,
            completed: 2,
            counted_at_ms: 123,
        };
        {
            let db = IdlePrepareDb::open(dir.path()).unwrap();
            assert!(db.ensure_counts_scope(kind, "fictional scope A").unwrap());
            db.save_counts(id, kind, count).unwrap();
            db.skip(kind, &item(), SkipReason::UnreadableImage).unwrap();
        }
        let db = IdlePrepareDb::open(dir.path()).unwrap();
        assert!(!db.ensure_counts_scope(kind, "fictional scope A").unwrap());
        assert_eq!(db.counts(id, kind).unwrap(), Some(count));
        assert!(db.ensure_counts_scope(kind, "fictional scope B").unwrap());
        assert_eq!(db.counts(id, kind).unwrap(), None);
        assert!(db.is_skipped(kind, &item()).unwrap());
    }
}
