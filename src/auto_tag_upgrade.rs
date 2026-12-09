//! One startup-only migration, before any tags.db consumer or IPC endpoint exists.
//! The worker owns all I/O; the startup thread only owns the optional native UI.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicU8, AtomicU64, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};

use crate::auto_tags::AutoTagCategory;

#[cfg(windows)]
#[path = "auto_tag_upgrade_window.rs"]
mod window;

pub(crate) const FAILURE_NOTICE: &str = "AI タグの保存形式を更新できませんでした。\n空き容量を確かめて、もう一度 mIV を起動してください (詳細はログ)。";
const BACKUP_COPY_TEMP: &str = "tags.db.upgrade-copy.tmp";

#[derive(Default)]
pub(crate) struct Progress {
    // 0 = inspection / no legacy rows; only a real conversion can show a window.
    phase: AtomicU8,
    completed: AtomicU64,
    total: AtomicU64,
}

impl Progress {
    /// Read-only observation for tests/benchmarks. The counters are sampled
    /// independently, not as one atomic state; phase uses the UI's ordering.
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> (u8, u64, u64) {
        (
            self.phase.load(Ordering::Acquire),
            self.completed.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }

    fn phase(&self, phase: u8) {
        self.phase.store(phase, Ordering::Release);
    }

    fn label(&self) -> String {
        match self.phase.load(Ordering::Acquire) {
            1 => "退避しています".to_owned(),
            2 => format!(
                "変換しています {} / {} 件",
                self.completed.load(Ordering::Relaxed),
                self.total.load(Ordering::Relaxed)
            ),
            _ => "整理しています".to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpgradeOutcome {
    Unchanged,
    EmptyLegacyRemoved,
    Converted,
}

/// The startup stage returns failure to lib.rs, whose only response is notice + exit.
pub(crate) fn run_startup(
    data_dir: &Path,
    old_version: Option<&str>,
) -> Result<UpgradeOutcome, String> {
    let data_dir = data_dir.to_owned();
    let old_version = old_version.map(str::to_owned);
    let progress = Arc::new(Progress::default());
    let worker_progress = progress.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    let worker = std::thread::Builder::new()
        .name("auto-tag-upgrade".to_owned())
        .spawn(move || {
            let result = upgrade(&data_dir, old_version.as_deref(), &worker_progress);
            let _ = tx.send(result);
        })
        .map_err(|error| format!("start migration thread: {error}"))?;
    let started = Instant::now();
    #[cfg(windows)]
    let mut native_window = None;
    #[cfg(windows)]
    let mut window_attempted = false;
    let result = loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(result) => break result,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break Err("migration thread disconnected".to_owned());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        #[cfg(windows)]
        {
            if !window_attempted
                && started.elapsed() >= Duration::from_secs(1)
                && progress.phase.load(Ordering::Acquire) != 0
            {
                window_attempted = true;
                match window::ProgressWindow::create(progress.clone()) {
                    Ok(value) => native_window = Some(value),
                    // No GUI is running yet; inability to create this informational
                    // window does not change migration ownership or correctness.
                    Err(error) => log(&format!("progress window: {error}")),
                }
            }
            window::pump();
        }
        #[cfg(not(windows))]
        let _ = (&started, &progress);
    };
    // The result is sent after every DB connection has closed. Joining can only
    // wait for the completed worker's return, never for its I/O on the UI thread.
    let joined = worker.join();
    #[cfg(windows)]
    drop(native_window);
    if joined.is_err() {
        return Err("migration thread panicked".to_owned());
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaultPoint {
    BackupCopy,
    BackupPublish,
    Schema,
    ItemWritten,
    BeforeCommit,
    CheckpointAfterCommit,
    Vacuum,
}

fn log(message: &str) {
    crate::logger::log(format!("auto_tag_upgrade: {message}"));
}

/// Direct, isolated-data entry point for migration tests; never resolves APPDATA.
pub(crate) fn upgrade(
    data_dir: &Path,
    old_version: Option<&str>,
    progress: &Progress,
) -> Result<UpgradeOutcome, String> {
    upgrade_with_fault(data_dir, old_version, progress, &mut |_| Ok(()))
}

fn open(path: &Path) -> Result<Connection, String> {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| error.to_string())
}

fn checkpoint(conn: &Connection, path: &Path) -> Result<(), String> {
    let (busy, pages, checkpointed): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|error| error.to_string())?;
    // SQLite returns -1 for the page counts if this DB is not in WAL mode.
    // In either mode no committed pages may remain in the WAL we do not copy.
    if busy != 0 || pages > 0 || checkpointed > 0 {
        return Err(format!(
            "incomplete checkpoint: busy={busy}, pages={pages}, checkpointed={checkpointed}"
        ));
    }
    let wal_path = path.with_file_name("tags.db-wal");
    match std::fs::metadata(&wal_path) {
        Ok(metadata) if metadata.len() != 0 => {
            Err(format!("WAL is not empty: {} bytes", metadata.len()))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

fn backup(
    path: &Path,
    data_dir: &Path,
    old_version: Option<&str>,
    fault: &mut impl FnMut(FaultPoint) -> Result<(), String>,
) -> Result<(), String> {
    let target = data_dir.join(format!(
        "tags.db.preupgrade-v{}",
        crate::settings::safe_version_label(old_version.unwrap_or("unknown"))
    ));
    match std::fs::metadata(&target) {
        Ok(_) => {
            log(&format!(
                "backup already exists; copy skipped: {}",
                target.display()
            ));
            return Ok(());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("inspect backup {}: {error}", target.display())),
    }
    // A stopped process may leave this scratch file. It is never a retained
    // backup and copy replaces it; only the completed copy receives the final name.
    let temporary = data_dir.join(BACKUP_COPY_TEMP);
    let copied = (|| {
        fault(FaultPoint::BackupCopy)?;
        std::fs::copy(path, &temporary)
            .map_err(|error| format!("copy backup {}: {error}", temporary.display()))?;
        fault(FaultPoint::BackupPublish)?;
        // This helper uses MoveFileExW without REPLACE_EXISTING on Windows.
        crate::archive_converter::replace_file_atomic(&temporary, &target, true)
            .map_err(|error| format!("publish backup {}: {error}", target.display()))?;
        Ok(())
    })();
    if let Err(error) = copied {
        if let Err(cleanup) = std::fs::remove_file(&temporary)
            && cleanup.kind() != std::io::ErrorKind::NotFound
        {
            log(&format!(
                "remove incomplete backup {}: {cleanup}",
                temporary.display()
            ));
        }
        return Err(error);
    }
    log(&format!("pre-upgrade snapshot saved: {}", target.display()));
    crate::db_backup::prune_backup_groups(
        data_dir,
        crate::db_backup::RETAINED_UNROTATED_BACKUPS,
        &log,
        &|name| crate::db_backup::preupgrade_group_of("tags.db", name),
    );
    Ok(())
}

fn upgrade_with_fault(
    data_dir: &Path,
    old_version: Option<&str>,
    progress: &Progress,
    fault: &mut impl FnMut(FaultPoint) -> Result<(), String>,
) -> Result<UpgradeOutcome, String> {
    let started = Instant::now();
    let path = data_dir.join("tags.db");
    let before_size = match std::fs::metadata(&path) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(UpgradeOutcome::Unchanged);
        }
        Err(error) => return Err(error.to_string()),
    };
    let conn = open(&path)?;
    let legacy_exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='auto_item_tags')", [], |row| row.get(0)).map_err(|error| error.to_string())?;
    if !legacy_exists {
        return Ok(UpgradeOutcome::Unchanged);
    }
    let has_rows: bool = conn
        .query_row("SELECT EXISTS(SELECT 1 FROM auto_item_tags)", [], |row| {
            row.get(0)
        })
        .map_err(|error| error.to_string())?;
    if !has_rows {
        conn.execute_batch("DROP TABLE auto_item_tags")
            .map_err(|error| error.to_string())?;
        return Ok(UpgradeOutcome::EmptyLegacyRemoved);
    }
    progress.phase(1);
    checkpoint(&conn, &path)?;
    conn.close()
        .map_err(|(_, error)| format!("close before backup: {error}"))?;
    backup(&path, data_dir, old_version, fault)?;
    let mut conn = open(&path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| error.to_string())?;
    let counts = convert(&tx, progress, fault).map_err(|error| format!("convert: {error}"))?;
    fault(FaultPoint::BeforeCommit)?;
    tx.commit().map_err(|error| error.to_string())?;
    progress.phase(3);
    // After commit the conversion is complete: maintenance errors are diagnostic
    // only, and must neither abort startup nor invent a retry state.
    if let Err(error) =
        fault(FaultPoint::CheckpointAfterCommit).and_then(|()| checkpoint(&conn, &path))
    {
        log(&format!("post-commit checkpoint: {error}"));
    }
    if let Err(error) = fault(FaultPoint::Vacuum).and_then(|()| {
        conn.execute_batch("VACUUM")
            .map_err(|error| error.to_string())
    }) {
        log(&format!("VACUUM: {error}"));
    }
    if let Err(error) = checkpoint(&conn, &path) {
        log(&format!("post-VACUUM checkpoint: {error}"));
    }
    drop(conn);
    let after_size = std::fs::metadata(&path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    log(&format!(
        "converted items={}, tags={}, terms={}, discarded orphan={}, unknown category={}, elapsed_ms={}, bytes={before_size}->{after_size}",
        counts.items,
        counts.tags,
        counts.terms,
        counts.orphans,
        counts.unknown,
        started.elapsed().as_millis()
    ));
    Ok(UpgradeOutcome::Converted)
}

#[derive(Default)]
struct Counts {
    items: u64,
    tags: u64,
    terms: usize,
    orphans: u64,
    unknown: u64,
}

fn convert(
    conn: &Connection,
    progress: &Progress,
    fault: &mut impl FnMut(FaultPoint) -> Result<(), String>,
) -> Result<Counts, String> {
    crate::auto_tag_store::ensure_schema(conn, "main").map_err(|error| error.to_string())?;
    fault(FaultPoint::Schema)?;
    let sql = || -> rusqlite::Result<Counts> {
        let mut terms = HashMap::new();
        let mut max_id = 0_u32;
        {
            let mut query = conn.prepare("SELECT term_id,tag,category FROM auto_tag_terms")?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let id: u32 = row.get(0)?;
                max_id = max_id.max(id);
                terms.insert((row.get::<_, String>(1)?, row.get::<_, String>(2)?), id);
            }
        }
        let mut counts = Counts {
            orphans: conn.query_row("SELECT COUNT(*) FROM auto_item_tags t WHERE NOT EXISTS (SELECT 1 FROM auto_tag_items i WHERE i.item_key=t.item_key)", [], |row| row.get(0))?,
            ..Default::default()
        };
        let total: u64 = conn.query_row("SELECT COUNT(*) FROM auto_tag_items i WHERE EXISTS (SELECT 1 FROM auto_item_tags t WHERE t.item_key=i.item_key)", [], |row| row.get(0))?;
        progress.total.store(total, Ordering::Relaxed);
        progress.phase(2);
        let mut query = conn.prepare("SELECT i.item_key,t.tag,t.category,t.score FROM auto_tag_items i JOIN auto_item_tags t ON t.item_key=i.item_key ORDER BY i.item_key,t.score DESC,t.tag ASC")?;
        let mut rows = query.query([])?;
        let mut update = conn.prepare("UPDATE auto_tag_items SET terms=?1 WHERE item_key=?2")?;
        let mut insert =
            conn.prepare("INSERT INTO auto_tag_terms(term_id,tag,category) VALUES(?1,?2,?3)")?;
        let mut key: Option<String> = None;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let row_key: String = row.get(0)?;
            if key.as_ref().is_some_and(|key| key != &row_key) {
                let blob = crate::auto_tag_store::encode_entries(entries.iter().copied());
                update.execute(params![blob, key])?;
                counts.items += 1;
                progress.completed.store(counts.items, Ordering::Relaxed);
                entries.clear();
            }
            key = Some(row_key);
            let tag: String = row.get(1)?;
            let category: String = row.get(2)?;
            if AutoTagCategory::parse(&category).is_none() {
                counts.unknown += 1;
                continue;
            }
            let term_key = (tag, category);
            let id = if let Some(id) = terms.get(&term_key) {
                *id
            } else {
                max_id = max_id.checked_add(1).ok_or(rusqlite::Error::InvalidQuery)?;
                insert.execute(params![max_id, term_key.0, term_key.1])?;
                terms.insert(term_key, max_id);
                max_id
            };
            // Already sorted by SQLite BINARY tag order, preserving the old API.
            // Writing this fixed representation avoids a term query per old row.
            entries.push((id, row.get::<_, f64>(3)?));
            counts.tags += 1;
        }
        if key.is_some() {
            let blob = crate::auto_tag_store::encode_entries(entries.iter().copied());
            update.execute(params![blob, key])?;
            counts.items += 1;
        }
        progress.completed.store(counts.items, Ordering::Relaxed);
        counts.terms = terms.len();
        Ok(counts)
    };
    // Faults are injected within the same transaction, including after schema or
    // item changes. Production supplies a no-op hook; no persistent fault flags.
    let counts = sql().map_err(|error| error.to_string())?;
    fault(FaultPoint::ItemWritten)?;
    conn.execute_batch("DROP TABLE auto_item_tags")
        .map_err(|error| error.to_string())?;
    Ok(counts)
}

/// Frozen old DDL and old save shape, shared only by compatibility tests.
/// Never call current TagsDb::init_schema to manufacture a legacy fixture.
#[cfg(test)]
pub(crate) mod legacy {
    use rusqlite::{Connection, params};

    pub(crate) fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS auto_tag_items (
                item_key TEXT PRIMARY KEY, run_id INTEGER NOT NULL,
                model_id TEXT NOT NULL, vocab_version TEXT NOT NULL,
                score_floor REAL NOT NULL, mtime INTEGER, size INTEGER,
                cover_ref TEXT, rotation INTEGER,
                rating_general REAL NOT NULL, rating_sensitive REAL NOT NULL,
                rating_questionable REAL NOT NULL, rating_explicit REAL NOT NULL,
                created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS auto_item_tags (
                item_key TEXT NOT NULL, tag TEXT NOT NULL, category TEXT NOT NULL,
                score REAL NOT NULL, PRIMARY KEY(item_key,tag)
             );
             CREATE INDEX IF NOT EXISTS auto_item_tags_tag ON auto_item_tags(tag);
             CREATE TABLE IF NOT EXISTS auto_tag_hidden (
                item_key TEXT NOT NULL, tag TEXT NOT NULL, hidden_at INTEGER NOT NULL,
                PRIMARY KEY(item_key,tag)
             );",
        )
    }

    pub(crate) fn save(
        conn: &Connection,
        key: &str,
        tags: &[(&str, &str, f64)],
    ) -> rusqlite::Result<()> {
        conn.execute("DELETE FROM auto_item_tags WHERE item_key=?1", [key])?;
        for (tag, category, score) in tags {
            conn.execute(
                "INSERT INTO auto_item_tags(item_key,tag,category,score) VALUES(?1,?2,?3,?4)",
                params![key, tag, category, score],
            )?;
        }
        // Deliberately omit terms: the old writer resets its default on REPLACE.
        conn.execute(
            "INSERT OR REPLACE INTO auto_tag_items
            (item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,
             rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
            VALUES(?1,7,'old-model','old-vocab',0.2,123,456,'cover',90,0.1,0.2,0.3,0.4,987)",
            [key],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(dir: &Path) -> Connection {
        let conn = Connection::open(dir.join("tags.db")).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        legacy::init_schema(&conn).unwrap();
        conn
    }

    fn migrate(dir: &Path) -> UpgradeOutcome {
        upgrade(dir, Some("5.16.0"), &Progress::default()).unwrap()
    }

    fn exists(conn: &Connection, table: &str) -> bool {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?1)",
            [table],
            |row| row.get(0),
        )
        .unwrap()
    }

    fn blob(conn: &Connection, key: &str) -> Vec<u8> {
        conn.query_row(
            "SELECT terms FROM auto_tag_items WHERE item_key=?1",
            [key],
            |row| row.get(0),
        )
        .unwrap()
    }

    fn tags(conn: &Connection, key: &str) -> Vec<(String, AutoTagCategory, f64)> {
        crate::auto_tag_store::read(conn, "main", &blob(conn, key))
            .unwrap()
            .into_iter()
            .map(|tag| (tag.tag, tag.category, tag.score))
            .collect()
    }

    #[test]
    fn auto_tag_upgrade_missing_db_and_missing_table_are_noops() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            run_startup(dir.path(), None).unwrap(),
            UpgradeOutcome::Unchanged
        );
        assert!(!dir.path().join("tags.db").exists());
        let conn = Connection::open(dir.path().join("tags.db")).unwrap();
        conn.execute_batch("CREATE TABLE unrelated(value); INSERT INTO unrelated VALUES(3)")
            .unwrap();
        drop(conn);
        let before = std::fs::read(dir.path().join("tags.db")).unwrap();
        assert_eq!(migrate(dir.path()), UpgradeOutcome::Unchanged);
        assert_eq!(std::fs::read(dir.path().join("tags.db")).unwrap(), before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn auto_tag_upgrade_empty_table_only_drops_legacy_schema() {
        let dir = tempfile::tempdir().unwrap();
        let conn = fixture(dir.path());
        legacy::save(&conn, "empty", &[]).unwrap();
        drop(conn);
        assert_eq!(migrate(dir.path()), UpgradeOutcome::EmptyLegacyRemoved);
        let conn = Connection::open(dir.path().join("tags.db")).unwrap();
        assert!(!exists(&conn, "auto_item_tags"));
        assert!(!exists(&conn, "auto_item_tags_tag"));
        assert!(!exists(&conn, "auto_tag_terms"));
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('auto_tag_items') WHERE name='terms'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        assert!(!dir.path().join("tags.db.preupgrade-v5.16.0").exists());
    }

    #[test]
    fn auto_tag_upgrade_preserves_f64_order_metadata_hidden_and_empty_records() {
        let dir = tempfile::tempdir().unwrap();
        let conn = fixture(dir.path());
        legacy::save(
            &conn,
            "image",
            &[
                ("z", "general", 0.80000002),
                ("a", "character", 0.8),
                ("b", "copyright", 0.8),
                ("below-floor", "general", 0.1),
            ],
        )
        .unwrap();
        legacy::save(&conn, "empty", &[]).unwrap();
        conn.execute_batch("INSERT INTO auto_tag_hidden VALUES('image','z',42);
            CREATE TABLE item_tags(item_key TEXT,tag TEXT); INSERT INTO item_tags VALUES('image','manual')").unwrap();
        drop(conn);
        assert_eq!(migrate(dir.path()), UpgradeOutcome::Converted);
        let conn = Connection::open(dir.path().join("tags.db")).unwrap();
        assert_eq!(
            tags(&conn, "image"),
            vec![
                ("z".into(), AutoTagCategory::General, 0.80000002),
                ("a".into(), AutoTagCategory::Character, 0.8),
                ("b".into(), AutoTagCategory::Copyright, 0.8),
                ("below-floor".into(), AutoTagCategory::General, 0.1)
            ]
        );
        assert!(blob(&conn, "empty").is_empty());
        let record: (i64, String, String, f64, i64, i64, String, i64) = conn.query_row("SELECT run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation FROM auto_tag_items WHERE item_key='image'", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?))).unwrap();
        assert_eq!(
            record,
            (
                7,
                "old-model".into(),
                "old-vocab".into(),
                0.2,
                123,
                456,
                "cover".into(),
                90
            )
        );
        let ratings: (f64, f64, f64, f64, i64) = conn.query_row("SELECT rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at FROM auto_tag_items WHERE item_key='image'", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap();
        assert_eq!(ratings, (0.1, 0.2, 0.3, 0.4, 987));
        assert_eq!(
            conn.query_row("SELECT hidden_at FROM auto_tag_hidden", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            42
        );
        assert_eq!(
            conn.query_row("SELECT tag FROM item_tags", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "manual"
        );
        assert!(!exists(&conn, "auto_item_tags"));
        assert_eq!(migrate(dir.path()), UpgradeOutcome::Unchanged);
    }

    #[test]
    fn auto_tag_upgrade_discards_orphans_and_unknown_categories_without_deleting_items() {
        let dir = tempfile::tempdir().unwrap();
        let conn = fixture(dir.path());
        legacy::save(&conn, "unknown", &[("bad", "future-category", 0.9)]).unwrap();
        conn.execute_batch("INSERT INTO auto_item_tags VALUES('orphan','alone','general',0.9)")
            .unwrap();
        drop(conn);
        assert_eq!(migrate(dir.path()), UpgradeOutcome::Converted);
        let conn = Connection::open(dir.path().join("tags.db")).unwrap();
        assert!(tags(&conn, "unknown").is_empty());
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM auto_tag_items", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM auto_tag_terms", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn auto_tag_upgrade_backup_is_standalone_and_existing_snapshot_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let conn = fixture(dir.path());
        legacy::save(&conn, "image", &[("old", "general", 0.9)]).unwrap();
        drop(conn);
        migrate(dir.path());
        let target = dir.path().join("tags.db.preupgrade-v5.16.0");
        let original = std::fs::read(&target).unwrap();
        let snapshot = Connection::open(&target).unwrap();
        assert!(exists(&snapshot, "auto_item_tags"));
        assert_eq!(
            snapshot
                .query_row("SELECT tag FROM auto_item_tags", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "old"
        );
        drop(snapshot);
        let conn = Connection::open(dir.path().join("tags.db")).unwrap();
        legacy::init_schema(&conn).unwrap();
        legacy::save(&conn, "image", &[("new", "general", 0.8)]).unwrap();
        drop(conn);
        migrate(dir.path());
        assert_eq!(std::fs::read(target).unwrap(), original);
    }

    #[test]
    fn auto_tag_upgrade_old_version_roundtrip_preserves_ids_siblings_and_all_column_copies() {
        let dir = tempfile::tempdir().unwrap();
        let conn = fixture(dir.path());
        legacy::save(&conn, "keep", &[("shared", "general", 0.9)]).unwrap();
        legacy::save(&conn, "replace", &[("original", "general", 0.8)]).unwrap();
        drop(conn);
        migrate(dir.path());
        let conn = Connection::open(dir.path().join("tags.db")).unwrap();
        let keep = blob(&conn, "keep");
        let old_id: i64 = conn
            .query_row(
                "SELECT term_id FROM auto_tag_terms WHERE tag='shared'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        legacy::init_schema(&conn).unwrap();
        // Old rename/copy enumerates every column, so terms travels with its row.
        let mut statement = conn.prepare("PRAGMA table_info(auto_tag_items)").unwrap();
        let columns = statement
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        drop(statement);
        let copied = columns
            .iter()
            .map(|name| {
                if name == "item_key" {
                    "'copy'".to_owned()
                } else {
                    format!("\"{name}\"")
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        let destinations = columns
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(",");
        conn.execute_batch(&format!("INSERT INTO auto_tag_items ({destinations}) SELECT {copied} FROM auto_tag_items WHERE item_key='keep'; UPDATE auto_tag_items SET item_key='renamed' WHERE item_key='keep'")).unwrap();
        legacy::save(
            &conn,
            "replace",
            &[("shared", "character", 0.7), ("fresh", "copyright", 0.6)],
        )
        .unwrap();
        assert!(blob(&conn, "replace").is_empty());
        drop(conn);
        migrate(dir.path());
        let conn = Connection::open(dir.path().join("tags.db")).unwrap();
        assert_eq!(blob(&conn, "renamed"), keep);
        assert_eq!(blob(&conn, "copy"), keep);
        assert_eq!(
            conn.query_row(
                "SELECT term_id FROM auto_tag_terms WHERE tag='shared' AND category='general'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            old_id
        );
        assert_eq!(
            tags(&conn, "replace"),
            vec![
                ("shared".into(), AutoTagCategory::Character, 0.7),
                ("fresh".into(), AutoTagCategory::Copyright, 0.6)
            ]
        );
        legacy::init_schema(&conn).unwrap();
        drop(conn);
        assert_eq!(migrate(dir.path()), UpgradeOutcome::EmptyLegacyRemoved);
        let conn = Connection::open(dir.path().join("tags.db")).unwrap();
        assert_eq!(blob(&conn, "renamed"), keep);
    }

    #[test]
    fn auto_tag_upgrade_backup_failure_removes_partial_copy_and_preserves_original() {
        let dir = tempfile::tempdir().unwrap();
        let conn = fixture(dir.path());
        legacy::save(&conn, "image", &[("tag", "general", 0.9)]).unwrap();
        drop(conn);
        let path = dir.path().join("tags.db");
        let before = std::fs::read(&path).unwrap();
        let target = dir.path().join("tags.db.preupgrade-v5.16.0");
        let temporary = dir.path().join(BACKUP_COPY_TEMP);
        let result = upgrade_with_fault(
            dir.path(),
            Some("5.16.0"),
            &Progress::default(),
            &mut |point| {
                if point == FaultPoint::BackupCopy {
                    std::fs::write(&temporary, b"partial").unwrap();
                    assert!(!target.exists(), "an incomplete copy has no backup name");
                    Err("injected copy failure".into())
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_err());
        assert!(!target.exists());
        assert!(!temporary.exists());
        assert_eq!(std::fs::read(path).unwrap(), before);
    }

    #[test]
    fn auto_tag_upgrade_backup_overwrites_interrupted_temp_and_publishes_only_complete_copy() {
        let dir = tempfile::tempdir().unwrap();
        let conn = fixture(dir.path());
        legacy::save(&conn, "image", &[("tag", "general", 0.9)]).unwrap();
        drop(conn);
        let path = dir.path().join("tags.db");
        let before = std::fs::read(&path).unwrap();
        let target = dir.path().join("tags.db.preupgrade-v5.16.0");
        let temporary = dir.path().join(BACKUP_COPY_TEMP);
        std::fs::write(&temporary, b"interrupted old copy").unwrap();
        assert!(crate::db_backup::preupgrade_group_of("tags.db", BACKUP_COPY_TEMP).is_none());
        let mut observed_complete_copy = false;
        let result = upgrade_with_fault(
            dir.path(),
            Some("5.16.0"),
            &Progress::default(),
            &mut |point| {
                if point == FaultPoint::BackupPublish {
                    assert!(!target.exists());
                    assert_eq!(std::fs::read(&temporary).unwrap(), before);
                    observed_complete_copy = true;
                }
                Ok(())
            },
        );
        assert_eq!(result.unwrap(), UpgradeOutcome::Converted);
        assert!(observed_complete_copy);
        assert_eq!(std::fs::read(target).unwrap(), before);
        assert!(!temporary.exists());
    }

    #[test]
    fn auto_tag_upgrade_backup_publish_failure_never_overwrites_snapshot_or_changes_database() {
        for competing_snapshot in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let conn = fixture(dir.path());
            legacy::save(&conn, "image", &[("tag", "general", 0.9)]).unwrap();
            drop(conn);
            let path = dir.path().join("tags.db");
            let before = std::fs::read(&path).unwrap();
            let target = dir.path().join("tags.db.preupgrade-v5.16.0");
            let temporary = dir.path().join(BACKUP_COPY_TEMP);
            let result = upgrade_with_fault(
                dir.path(),
                Some("5.16.0"),
                &Progress::default(),
                &mut |point| {
                    if point == FaultPoint::BackupPublish {
                        assert!(!target.exists());
                        assert_eq!(std::fs::read(&temporary).unwrap(), before);
                        if competing_snapshot {
                            // Exercise the real no-replace publish, even though
                            // startup has only one producer and cannot race normally.
                            std::fs::write(&target, b"first snapshot").unwrap();
                        } else {
                            return Err("injected publish failure".into());
                        }
                    }
                    Ok(())
                },
            );
            assert!(result.is_err());
            assert_eq!(std::fs::read(path).unwrap(), before);
            assert!(!temporary.exists());
            if competing_snapshot {
                assert_eq!(std::fs::read(target).unwrap(), b"first snapshot");
            } else {
                assert!(!target.exists());
            }
        }
    }

    #[test]
    fn auto_tag_upgrade_conversion_failures_roll_back_schema_rows_and_file_size() {
        for failure in [
            FaultPoint::Schema,
            FaultPoint::ItemWritten,
            FaultPoint::BeforeCommit,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let conn = fixture(dir.path());
            legacy::save(&conn, "image", &[("tag", "general", 0.9)]).unwrap();
            drop(conn);
            let before = std::fs::read(dir.path().join("tags.db")).unwrap();
            let result = upgrade_with_fault(
                dir.path(),
                Some("5.16.0"),
                &Progress::default(),
                &mut |point| {
                    if point == failure {
                        Err("injected transaction failure".into())
                    } else {
                        Ok(())
                    }
                },
            );
            assert!(result.is_err(), "{failure:?}");
            assert_eq!(
                std::fs::metadata(dir.path().join("tags.db")).unwrap().len(),
                before.len() as u64,
                "{failure:?}"
            );
            let conn = Connection::open(dir.path().join("tags.db")).unwrap();
            assert!(exists(&conn, "auto_item_tags"));
            assert!(!exists(&conn, "auto_tag_terms"));
            assert_eq!(
                conn.query_row("SELECT tag FROM auto_item_tags", [], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                "tag"
            );
        }
    }

    #[test]
    fn auto_tag_upgrade_postcommit_maintenance_failure_does_not_fail_startup() {
        let dir = tempfile::tempdir().unwrap();
        let conn = fixture(dir.path());
        legacy::save(&conn, "image", &[("tag", "general", 0.9)]).unwrap();
        drop(conn);
        let result = upgrade_with_fault(
            dir.path(),
            Some("5.16.0"),
            &Progress::default(),
            &mut |point| {
                if matches!(
                    point,
                    FaultPoint::CheckpointAfterCommit | FaultPoint::Vacuum
                ) {
                    Err("injected maintenance failure".into())
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(result.unwrap(), UpgradeOutcome::Converted);
        let conn = Connection::open(dir.path().join("tags.db")).unwrap();
        assert_eq!(tags(&conn, "image").len(), 1);
        assert!(!exists(&conn, "auto_item_tags"));
    }

    #[test]
    fn auto_tag_upgrade_stage_propagates_failure_for_startup_notice_and_exit() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tags.db"), b"invalid sqlite database").unwrap();
        assert!(run_startup(dir.path(), None).is_err());
        assert!(FAILURE_NOTICE.contains("もう一度 mIV を起動"));
    }

    #[test]
    fn auto_tag_upgrade_prunes_only_its_preupgrade_snapshots_after_new_backup() {
        let dir = tempfile::tempdir().unwrap();
        let retained = crate::db_backup::RETAINED_UNROTATED_BACKUPS;
        let previous_count = retained + 2;
        for generation in 0..previous_count {
            let path = dir
                .path()
                .join(format!("tags.db.preupgrade-vold-{generation}"));
            std::fs::write(&path, format!("old snapshot {generation}")).unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(
                    std::time::UNIX_EPOCH + Duration::from_secs(100 + generation as u64),
                ))
                .unwrap();
        }
        let unrelated = [
            "settings.db.preupgrade-vold-0",
            "settings.db.preupgrade-vold-1",
            "collection.db.preupgrade-vold-0",
            "tags.db.bak1",
            "tags.db.bak2",
            "settings.db.bak1",
        ];
        for name in unrelated {
            std::fs::write(dir.path().join(name), name.as_bytes()).unwrap();
        }
        let conn = fixture(dir.path());
        legacy::save(&conn, "image", &[("tag", "general", 0.9)]).unwrap();
        drop(conn);
        assert_eq!(migrate(dir.path()), UpgradeOutcome::Converted);
        let snapshots = crate::db_backup::collect_backup_groups(dir.path(), &|_| {}, &|name| {
            crate::db_backup::preupgrade_group_of("tags.db", name)
        });
        assert_eq!(snapshots.len(), retained);
        assert!(dir.path().join("tags.db.preupgrade-v5.16.0").exists());
        // The new backup plus the newest (retained - 1) old snapshots survive.
        for generation in 0..previous_count {
            let path = dir
                .path()
                .join(format!("tags.db.preupgrade-vold-{generation}"));
            assert_eq!(path.exists(), generation >= previous_count - (retained - 1));
        }
        for name in unrelated {
            assert_eq!(
                std::fs::read(dir.path().join(name)).unwrap(),
                name.as_bytes()
            );
        }
    }

    #[test]
    fn auto_tag_upgrade_does_not_publish_write_epochs_or_rotate_session_backups() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let dir = tempfile::tempdir().unwrap();
        let conn = fixture(dir.path());
        legacy::save(&conn, "image", &[("tag", "general", 0.9)]).unwrap();
        drop(conn);
        let automatic_before = crate::auto_tags::AUTO_TAG_WRITES.sample();
        let manual_before = crate::tags_db::TAG_WRITES.sample();
        assert_eq!(migrate(dir.path()), UpgradeOutcome::Converted);
        assert_eq!(crate::auto_tags::AUTO_TAG_WRITES.sample(), automatic_before);
        assert_eq!(crate::tags_db::TAG_WRITES.sample(), manual_before);
        // Drain any incorrectly started worker before inspecting the directory,
        // so an asynchronous session backup cannot evade this assertion.
        crate::tags_db::backup_test_support::wait(&dir.path().join("tags.db"));
        let names = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(
            names.iter().all(|name| !name.starts_with("tags.db.bak")),
            "unexpected session backup: {names:?}"
        );
        assert!(dir.path().join("tags.db.preupgrade-v5.16.0").exists());
    }
}
