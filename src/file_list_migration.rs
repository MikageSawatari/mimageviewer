//! One-time streaming import from the released, read-only FTS inventory.
use crate::file_list_db::{FileListDb, ListFile, put_file};
use crate::file_list_places::Places;
use crate::metadata_ownership::{MetadataOwnership, contains};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::path::Path;

pub(crate) const MIGRATED: &str = "fts_inventory_migrated_v1";
const BATCH: usize = 256;

#[cfg(test)]
pub(crate) type CheckpointHook = std::sync::Arc<dyn Fn(usize) + Send + Sync>;
#[cfg(test)]
fn checkpoint_hooks() -> &'static std::sync::Mutex<std::collections::HashMap<String, CheckpointHook>>
{
    static HOOKS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, CheckpointHook>>,
    > = std::sync::OnceLock::new();
    HOOKS.get_or_init(Default::default)
}
#[cfg(test)]
pub(crate) fn set_checkpoint_hook(source: std::path::PathBuf, hook: CheckpointHook) {
    checkpoint_hooks()
        .lock()
        .unwrap()
        .insert(crate::search_index_db::normalize_path(&source), hook);
}
#[cfg(test)]
fn take_checkpoint_hook(source: &Connection) -> Option<CheckpointHook> {
    let path: String = source
        .query_row(
            "SELECT file FROM pragma_database_list WHERE name='main'",
            [],
            |r| r.get(0),
        )
        .ok()?;
    checkpoint_hooks()
        .lock()
        .unwrap()
        .remove(&crate::search_index_db::normalize_path(Path::new(&path)))
}

#[derive(Default, Debug)]
pub(crate) struct Migration {
    pub copied: usize,
    pub handoffs: Vec<(String, String)>,
}

#[cfg(test)]
pub(crate) type StageHook = std::sync::Arc<dyn Fn(&str) + Send + Sync>;
#[cfg(test)]
fn stage_hooks() -> &'static std::sync::Mutex<std::collections::HashMap<String, StageHook>> {
    static HOOKS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, StageHook>>,
    > = std::sync::OnceLock::new();
    HOOKS.get_or_init(Default::default)
}
#[cfg(test)]
pub(crate) fn set_stage_hook(path: &Path, hook: StageHook) {
    stage_hooks()
        .lock()
        .unwrap()
        .insert(crate::search_index_db::normalize_path(path), hook);
}
#[cfg(test)]
fn take_stage_hook(source: &Connection) -> Option<StageHook> {
    let path: String = source
        .query_row(
            "SELECT file FROM pragma_database_list WHERE name='main'",
            [],
            |r| r.get(0),
        )
        .ok()?;
    stage_hooks()
        .lock()
        .unwrap()
        .remove(&crate::search_index_db::normalize_path(Path::new(&path)))
}

fn shutdown_checkpoint(shutdown: &impl Fn() -> bool) -> rusqlite::Result<()> {
    if shutdown() {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_INTERRUPT),
            None,
        ));
    }
    Ok(())
}

pub(crate) fn migrate(
    db: &FileListDb,
    source: &Path,
    places: &Places,
    ownership: &MetadataOwnership,
    extensions: &[String],
    fingerprint: impl Fn(&str) -> String,
    shutdown: impl Fn() -> bool,
) -> rusqlite::Result<Migration> {
    migrate_inner(
        db,
        source,
        places,
        ownership,
        extensions,
        fingerprint,
        |_| shutdown_checkpoint(&shutdown),
    )
}

pub(crate) fn migrate_inner(
    db: &FileListDb,
    source: &Path,
    places: &Places,
    ownership: &MetadataOwnership,
    extensions: &[String],
    fingerprint: impl Fn(&str) -> String,
    checkpoint: impl FnMut(usize) -> rusqlite::Result<()>,
) -> rusqlite::Result<Migration> {
    let mark = |error: &rusqlite::Error| {
        if let Some(path) = db.path() {
            crate::file_list_db::mark_for_rebuild(path, error);
        }
    };
    if db.state(MIGRATED).inspect_err(&mark)?.is_some() {
        return Ok(Migration::default());
    }
    db.set_state(MIGRATED, "1").inspect_err(&mark)?;
    let source = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    migrate_from_connection_inner(
        db,
        &source,
        places,
        ownership,
        extensions,
        fingerprint,
        checkpoint,
    )
}

/// Pin the pre-cleanup WAL view without holding the FtsMetaDb mutex or buffering rows.
pub(crate) fn open_startup_snapshot(source: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.execute_batch("BEGIN DEFERRED")?;
    connection.query_row("SELECT COUNT(*) FROM sqlite_schema", [], |r| {
        r.get::<_, i64>(0)
    })?;
    Ok(connection)
}

pub(crate) fn migrate_from_connection(
    db: &FileListDb,
    source: &Connection,
    places: &Places,
    ownership: &MetadataOwnership,
    extensions: &[String],
    fingerprint: impl Fn(&str) -> String,
    shutdown: impl Fn() -> bool,
) -> rusqlite::Result<Migration> {
    let mark = |error: &rusqlite::Error| {
        if let Some(path) = db.path() {
            crate::file_list_db::mark_for_rebuild(path, error);
        }
    };
    if db.state(MIGRATED).inspect_err(&mark)?.is_some() {
        return Ok(Migration::default());
    }
    db.set_state(MIGRATED, "1").inspect_err(&mark)?;
    migrate_from_connection_inner(
        db,
        source,
        places,
        ownership,
        extensions,
        fingerprint,
        |_| shutdown_checkpoint(&shutdown),
    )
}

fn migrate_from_connection_inner(
    db: &FileListDb,
    source: &Connection,
    places: &Places,
    ownership: &MetadataOwnership,
    extensions: &[String],
    fingerprint: impl Fn(&str) -> String,
    mut checkpoint: impl FnMut(usize) -> rusqlite::Result<()>,
) -> rusqlite::Result<Migration> {
    #[cfg(test)]
    let checkpoint_hook = take_checkpoint_hook(source);
    #[cfg(test)]
    let stage_hook = take_stage_hook(source);
    #[cfg(test)]
    if let Some(h) = &stage_hook {
        h("before_copy");
    }
    let version: i64 = source.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let pending = if version == 12 {
        source
            .query_row(
                "SELECT value FROM index_state WHERE key='tantivy_rebuild_pending'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
            != 0
    } else {
        false
    };
    let result=db.write(|tx| {
        let mut copied = 0;
        let mut handoffs=Vec::new();
        let mut skipped = 0;
        if version == 12 && !pending {
            let mut cursor = String::new();
            loop {
                // Drop statement/reader lock before the next batch. Source FTS
                // writers and watcher collection remain independent of this import.
                let batch = {
                    let mut stmt = source.prepare_cached("SELECT path,kind,mtime,file_size FROM files WHERE path>?1 ORDER BY path LIMIT ?2")?;
                    let rows = stmt.query_map(params![cursor,BATCH as i64],|r| Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
                    rows
                };
                if batch.is_empty() { break; }
                for (path,kind,mtime,size) in &batch {
                    if crate::search_index_db::normalize_path(Path::new(path)) != *path || !path.rsplit_once('/').is_some_and(|(_,name)|!name.is_empty()) { skipped += 1; continue; }
                    if !matches!(kind, 1 | 3 | 4 | 5) || !places.list.iter().any(|p|contains(&p.root,path)) || places.common_excluded.iter().any(|e|contains(e,path)) { continue; }
                    put_file(tx, &ListFile { path: path.clone(), real_path: None, kind: crate::fts_index::IndexKind::from_i64(*kind), sig_mtime: *mtime, sig_size: *size, body_mtime_ms: None, body_size: None }).inspect_err(|error| {
                        if let Some(path) = db.path() {
                            crate::file_list_db::mark_for_rebuild(path, error);
                        }
                    })?;
                    copied += 1;
                }
                cursor = batch.last().expect("nonempty batch").0.clone();
                #[cfg(test)]
                if let Some(h)=&stage_hook {h("copying");}
                #[cfg(test)]
                if let Some(hook) = &checkpoint_hook { hook(copied); }
                checkpoint(copied)?;
            }
            for place in &places.list {
                let walks: Vec<_> = places.walks.iter().filter(|w| w.place == place.root).collect();
                let mut complete = !walks.is_empty();
                for walk in walks {
                    checkpoint(copied)?;
                    let Some(owner) = ownership.favorites.values().find(|o| o.effective_metadata && o.root == walk.range.root) else {
                        complete = false;
                        break;
                    };
                    let expected = crate::indexer_supervisor::fts_scan_fingerprint(Path::new(&owner.root),owner.id,&owner.excluded_roots,extensions);
                    let actual: Option<String> = source.query_row("SELECT fingerprint FROM scanned_once WHERE root=?1",[&owner.root],|r|r.get(0)).optional()?;
                    complete &= actual.as_deref() == Some(expected.as_str());
                }
                if complete { handoffs.push((place.root.clone(),fingerprint(&place.root))); }
            }
        }
        if skipped > 0 {crate::logger::log(format!("file_list migration: skipped {skipped} invalid path rows"));}
        Ok(Migration {copied,handoffs})
    });
    #[cfg(test)]
    if result.is_ok() {
        if let Some(h) = &stage_hook {
            h("copied");
        }
    }
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        file_list_places::{ListTarget, plan_places},
        metadata_ownership::{OwnedRange, metadata_ownership},
        settings::FavoriteEntry,
    };
    use uuid::Uuid;
    // Released v6.6.0 DDL; do not replace with today's FtsMetaDb::open_at.
    pub(crate) const RELEASED: &str = "CREATE TABLE files(path TEXT PRIMARY KEY,favorite_id TEXT NOT NULL,favorite_root TEXT NOT NULL,kind INTEGER NOT NULL DEFAULT 1,mtime INTEGER NOT NULL,file_size INTEGER NOT NULL,indexed_at INTEGER NOT NULL,index_version INTEGER NOT NULL,index_generation INTEGER NOT NULL,status INTEGER NOT NULL);
        CREATE INDEX idx_files_fav ON files(favorite_id);
        CREATE INDEX idx_files_fav_path ON files(favorite_id,path);
        CREATE INDEX idx_files_fav_mtime ON files(favorite_id,mtime);
        CREATE INDEX idx_files_fav_kind ON files(favorite_id,kind);
        CREATE INDEX idx_files_status ON files(status) WHERE status!=0;
        CREATE TABLE index_state(key TEXT PRIMARY KEY,value INTEGER NOT NULL);
        CREATE TABLE scanned_once(root TEXT PRIMARY KEY,fingerprint TEXT NOT NULL);
        PRAGMA user_version=12;";
    fn favorite(id: u128, root: &str) -> FavoriteEntry {
        FavoriteEntry {
            id: Uuid::from_u128(id),
            name: String::new(),
            path: root.into(),
            cover_auto_crop: Default::default(),
            auto_index_metadata: true,
            auto_index_structure: false,
            auto_index_similar: false,
            auto_index_thumbs: false,
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
        }
    }
    fn setup(
        favorites: &[FavoriteEntry],
        excluded: &[std::path::PathBuf],
    ) -> (Places, MetadataOwnership) {
        (
            plan_places(
                &favorites
                    .iter()
                    .map(|f| ListTarget {
                        favorite_id: f.id,
                        path: f.path.clone(),
                        wants_list: true,
                        wants_similar_watch: false,
                    })
                    .collect::<Vec<_>>(),
                excluded,
                |_| false,
            ),
            metadata_ownership(favorites, excluded),
        )
    }
    pub(crate) fn released_marker(
        conn: &Connection,
        o: &MetadataOwnership,
        id: Uuid,
        extensions: &[String],
    ) {
        let owner = &o.favorites[&id];
        let mut excluded: Vec<_> = owner
            .excluded_roots
            .iter()
            .map(|p| crate::metadata_ownership::root_key(p))
            .collect();
        excluded.sort();
        excluded.dedup();
        let mut extensions = extensions.to_vec();
        extensions.sort();
        extensions.dedup();
        let text = serde_json::to_string(&(
            owner.root.clone(),
            id.to_string(),
            excluded,
            12,
            extensions,
            "caption-books-v1",
        ))
        .unwrap();
        conn.execute(
            "INSERT INTO scanned_once VALUES(?1,?2)",
            params![owner.root, text],
        )
        .unwrap();
    }
    fn insert(conn: &Connection, path: &str, kind: i64, status: i64) {
        conn.execute(
            "INSERT INTO files VALUES(?1,?2,'c:/photos',?3,123,456,0,12,1,?4)",
            params![path, Uuid::from_u128(1).to_string(), kind, status],
        )
        .unwrap();
    }
    fn range(root: &str) -> OwnedRange {
        OwnedRange {
            root: root.into(),
            exclusions: vec![],
        }
    }
    #[test]
    fn malformed_keys_are_skipped_without_aborting_or_repeating_import() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("fts.db");
        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(RELEASED).unwrap();
        for path in [
            "c:/photos/good.jpg",
            "C:/photos/upper.jpg",
            "noslash",
            "c:/photos/",
        ] {
            insert(&conn, path, 1, 0);
        }
        let (places, owners) = setup(&[favorite(1, "c:/photos")], &[]);
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        assert_eq!(
            migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false)
                .unwrap()
                .copied,
            1
        );
        assert_eq!(
            migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false)
                .unwrap()
                .copied,
            0
        );
        assert_eq!(db.read_range(&range("c:/photos")).unwrap().len(), 1);
    }

    #[test]
    fn matching_legacy_completion_returns_a_handoff_without_publishing_walked() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("fts.db");
        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(RELEASED).unwrap();
        let favorites = [favorite(1, "c:/photos")];
        let (places, owners) = setup(&favorites, &[]);
        released_marker(&conn, &owners, favorites[0].id, &[]);
        insert(&conn, "c:/photos/a.jpg", 1, 0);
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let result = migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false).unwrap();
        assert_eq!(result.copied, 1);
        assert_eq!(result.handoffs, vec![("c:/photos".into(), "f".into())]);
        assert!(db.walked(Path::new("c:/photos")).unwrap().is_none());
        assert!(
            migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false)
                .unwrap()
                .handoffs
                .is_empty()
        );
    }

    #[test]
    fn released_rows_kinds_failed_status_sidecar_sig_and_source_compatibility() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("fts_meta.db");
        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(RELEASED).unwrap();
        let fs = [favorite(1, "c:/photos")];
        let (places, owners) = setup(&fs, &["c:/photos/excluded".into()]);
        let extensions = vec!["jpg".into(), "pdf".into()];
        released_marker(&conn, &owners, fs[0].id, &extensions);
        for (path, kind, status) in [
            ("c:/photos/a.jpg", 1, 0),
            ("c:/photos/b.pdf", 3, 1),
            ("c:/photos/c.epub", 3, 0),
            ("c:/photos/d.mp4", 4, 0),
            ("c:/photos/e.mp3", 5, 0),
            ("c:/photos/book.zip", 2, 0),
            ("c:/photos/book", 0, 0),
            ("c:/photos/excluded/x.jpg", 1, 0),
            ("c:/photos2/y.jpg", 1, 0),
        ] {
            insert(&conn, path, kind, status);
        }
        drop(conn);
        let before = std::fs::read(&src).unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        assert_eq!(
            migrate(
                &db,
                &src,
                &places,
                &owners,
                &extensions,
                |_| "inventory-v1".into(),
                || false,
            )
            .unwrap()
            .copied,
            5
        );
        let rows = db.read_range(&range("c:/photos")).unwrap();
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|r| r.sig_mtime == 123
            && r.sig_size == 456
            && r.real_path.is_none()
            && r.body_mtime_ms.is_none()
            && r.body_size.is_none()));
        assert_eq!(db.walked(Path::new("c:/photos")).unwrap().as_deref(), None);
        assert_eq!(std::fs::read(&src).unwrap(), before);
        let legacy = Connection::open_with_flags(&src, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(
            legacy
                .query_row("SELECT count(*) FROM files WHERE status=1", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            legacy
                .pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
                .unwrap(),
            12
        );
        db.delete_file(Path::new("c:/photos/a.jpg")).unwrap();
        assert_eq!(
            migrate(
                &db,
                &src,
                &places,
                &owners,
                &extensions,
                |_| "new".into(),
                || false
            )
            .unwrap()
            .copied,
            0
        );
        assert_eq!(db.read_range(&range("c:/photos")).unwrap().len(), 4);
    }

    #[test]
    fn nested_all_owners_required_and_fingerprint_changes_invalidate_only_their_place() {
        for mode in 0..4 {
            let temp = tempfile::tempdir().unwrap();
            let src = temp.path().join("fts_meta.db");
            let conn = Connection::open(&src).unwrap();
            conn.execute_batch(RELEASED).unwrap();
            let fs = [
                favorite(1, "c:/photos"),
                favorite(2, "c:/photos/inner"),
                favorite(3, "d:/other"),
            ];
            let (places, owners) = setup(&fs, &[]);
            let extensions = vec!["jpg".into()];
            for f in &fs {
                if mode != 1 || f.id != fs[1].id {
                    released_marker(&conn, &owners, f.id, &extensions);
                }
            }
            let changed = if mode == 2 {
                vec!["c:/photos/private".into()]
            } else {
                vec![]
            };
            let (new_places, new_owners) = setup(&fs, &changed);
            let new_extensions = if mode == 3 {
                vec!["png".into()]
            } else {
                extensions
            };
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            let result = migrate(
                &db,
                &src,
                &new_places,
                &new_owners,
                &new_extensions,
                |_| "f".into(),
                || false,
            )
            .unwrap();
            assert_eq!(
                result.handoffs.iter().any(|(p, _)| p == "c:/photos"),
                mode == 0
            );
            assert_eq!(
                result.handoffs.iter().any(|(p, _)| p == "d:/other"),
                mode < 2
            );
            assert_eq!(places.list.len(), 2);
        }
    }

    #[test]
    fn every_list_walk_root_requires_its_own_matching_metadata_owner_mark() {
        for outer_metadata in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("fts_meta.db");
            let conn = Connection::open(&source).unwrap();
            conn.execute_batch(RELEASED).unwrap();
            let mut fs = [favorite(1, "c:/photos"), favorite(2, "c:/photos/inner")];
            fs[0].auto_index_metadata = outer_metadata;
            fs[1].auto_index_metadata = !outer_metadata;
            // Both roots want the inventory (the other consumer is AI), while only
            // one has metadata ownership and an old completed item-index scan.
            let (places, owners) = setup(&fs, &[]);
            assert_eq!(places.walks.len(), 2);
            let owner = fs.iter().find(|f| f.auto_index_metadata).unwrap();
            released_marker(&conn, &owners, owner.id, &[]);
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            let migration = migrate(
                &db,
                &source,
                &places,
                &owners,
                &[],
                |_| "f".into(),
                || false,
            )
            .unwrap();
            assert!(migration.handoffs.is_empty());
            assert!(db.walked(Path::new("c:/photos")).unwrap().is_none());
            assert_eq!(db.state(MIGRATED).unwrap().as_deref(), Some("1"));
        }
    }

    #[test]
    fn bounded_batches_rollback_rows_but_keep_attempt_marker_and_never_retry() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("fts_meta.db");
        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(RELEASED).unwrap();
        let fs = [favorite(1, "c:/photos")];
        let (places, owners) = setup(&fs, &[]);
        released_marker(&conn, &owners, fs[0].id, &[]);
        for i in 0..(BATCH + 3) {
            insert(&conn, &format!("c:/photos/{i:04}.jpg"), 1, 0);
        }
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let mut checkpoints = Vec::new();
        assert!(
            migrate_inner(
                &db,
                &src,
                &places,
                &owners,
                &[],
                |_| "f".into(),
                |n| {
                    checkpoints.push(n);
                    conn.execute("UPDATE files SET status=1", [])?;
                    Err(rusqlite::Error::InvalidQuery)
                }
            )
            .is_err()
        );
        assert_eq!(checkpoints, vec![BATCH]);
        assert_eq!(db.state(MIGRATED).unwrap().as_deref(), Some("1"));
        assert!(db.walked(Path::new("c:/photos")).unwrap().is_none());
        assert!(db.read_range(&range("c:/photos")).unwrap().is_empty());
        assert_eq!(
            migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false)
                .unwrap()
                .copied,
            0
        );
        assert_eq!(db.walked(Path::new("c:/photos")).unwrap().as_deref(), None);
    }

    #[test]
    fn migration_shutdown_interrupts_both_source_paths() {
        for use_snapshot in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("fts_meta.db");
            let conn = Connection::open(&source).unwrap();
            conn.execute_batch(RELEASED).unwrap();
            let (places, owners) = setup(&[favorite(1, "c:/photos")], &[]);
            for i in 0..(BATCH + 3) {
                insert(&conn, &format!("c:/photos/{i:04}.jpg"), 1, 0);
            }
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            let (reached, checkpoints) = crossbeam_channel::unbounded();
            set_checkpoint_hook(
                source.clone(),
                std::sync::Arc::new(move |copied| {
                    reached.send(copied).unwrap();
                }),
            );
            let shutdown = || !checkpoints.is_empty();
            let result = if use_snapshot {
                let snapshot = open_startup_snapshot(&source).unwrap();
                migrate_from_connection(
                    &db,
                    &snapshot,
                    &places,
                    &owners,
                    &[],
                    |_| "f".into(),
                    shutdown,
                )
            } else {
                migrate(
                    &db,
                    &source,
                    &places,
                    &owners,
                    &[],
                    |_| "f".into(),
                    shutdown,
                )
            };
            assert!(matches!(
                result,
                Err(rusqlite::Error::SqliteFailure(code, _))
                    if code.code == rusqlite::ErrorCode::OperationInterrupted
            ));
            assert_eq!(checkpoints.try_iter().collect::<Vec<_>>(), vec![BATCH]);
            assert!(db.read_range(&range("c:/photos")).unwrap().is_empty());
            assert_eq!(db.state(MIGRATED).unwrap().as_deref(), Some("1"));
            assert!(!temp.path().join("list.db.rebuild").exists());
        }
    }

    #[test]
    fn migration_shutdown_interrupts_handoff_even_without_rows() {
        for use_snapshot in [false, true] {
            for row_count in [0, BATCH + 3] {
                let temp = tempfile::tempdir().unwrap();
                let source = temp.path().join("fts_meta.db");
                let conn = Connection::open(&source).unwrap();
                conn.execute_batch(RELEASED).unwrap();
                let (places, owners) = setup(&[favorite(1, "c:/photos")], &[]);
                released_marker(&conn, &owners, Uuid::from_u128(1), &[]);
                for i in 0..row_count {
                    insert(&conn, &format!("c:/photos/{i:04}.jpg"), 1, 0);
                }
                let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
                let checkpoints = std::cell::Cell::new(0);
                let stop_at = row_count.div_ceil(BATCH) + 1;
                let shutdown = || {
                    checkpoints.set(checkpoints.get() + 1);
                    checkpoints.get() == stop_at
                };
                let result = if use_snapshot {
                    let snapshot = open_startup_snapshot(&source).unwrap();
                    migrate_from_connection(
                        &db,
                        &snapshot,
                        &places,
                        &owners,
                        &[],
                        |_| "f".into(),
                        shutdown,
                    )
                } else {
                    migrate(
                        &db,
                        &source,
                        &places,
                        &owners,
                        &[],
                        |_| "f".into(),
                        shutdown,
                    )
                };
                assert!(matches!(
                    result,
                    Err(rusqlite::Error::SqliteFailure(code, _))
                        if code.code == rusqlite::ErrorCode::OperationInterrupted
                ));
                assert_eq!(checkpoints.get(), stop_at);
                assert!(db.read_range(&range("c:/photos")).unwrap().is_empty());
                assert_eq!(db.state(MIGRATED).unwrap().as_deref(), Some("1"));
                assert!(db.walked(Path::new("c:/photos")).unwrap().is_none());
                assert!(!temp.path().join("list.db.rebuild").exists());
            }
        }
    }

    #[test]
    fn migration_shutdown_between_walk_roots_in_same_place_rolls_back() {
        for use_snapshot in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("fts_meta.db");
            let conn = Connection::open(&source).unwrap();
            conn.execute_batch(RELEASED).unwrap();
            let favorites = [favorite(1, "c:/photos"), favorite(2, "c:/photos/inner")];
            let (places, owners) = setup(&favorites, &[]);
            assert_eq!(places.list.len(), 1);
            assert_eq!(places.walks.len(), 2);
            for favorite in &favorites {
                released_marker(&conn, &owners, favorite.id, &[]);
            }
            insert(&conn, "c:/photos/one.jpg", 1, 0);
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            let checkpoints = std::cell::Cell::new(0);
            let shutdown = || {
                checkpoints.set(checkpoints.get() + 1);
                // After one copy batch and the first root's fingerprint check,
                // shutdown must be observed before checking the second root.
                checkpoints.get() >= 3
            };
            let result = if use_snapshot {
                let snapshot = open_startup_snapshot(&source).unwrap();
                migrate_from_connection(
                    &db,
                    &snapshot,
                    &places,
                    &owners,
                    &[],
                    |_| "f".into(),
                    shutdown,
                )
            } else {
                migrate(
                    &db,
                    &source,
                    &places,
                    &owners,
                    &[],
                    |_| "f".into(),
                    shutdown,
                )
            };
            assert!(matches!(
                result,
                Err(rusqlite::Error::SqliteFailure(code, _))
                    if code.code == rusqlite::ErrorCode::OperationInterrupted
            ));
            assert_eq!(checkpoints.get(), 3);
            assert!(db.read_range(&range("c:/photos")).unwrap().is_empty());
            assert_eq!(db.state(MIGRATED).unwrap().as_deref(), Some("1"));
            assert!(db.walked(Path::new("c:/photos")).unwrap().is_none());
            assert!(!temp.path().join("list.db.rebuild").exists());
        }
    }

    #[test]
    fn publication_failure_and_old_or_pending_source_have_no_imported_marks() {
        for version in [10, 11, 12] {
            let temp = tempfile::tempdir().unwrap();
            let src = temp.path().join("fts_meta.db");
            let conn = Connection::open(&src).unwrap();
            conn.execute_batch(RELEASED).unwrap();
            conn.pragma_update(None, "user_version", version).unwrap();
            insert(&conn, "c:/photos/a.jpg", 1, 0);
            if version == 12 {
                conn.execute(
                    "INSERT INTO index_state VALUES('tantivy_rebuild_pending',1)",
                    [],
                )
                .unwrap();
            }
            let (places, owners) = setup(&[favorite(1, "c:/photos")], &[]);
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            assert_eq!(
                migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false)
                    .unwrap()
                    .copied,
                0
            );
            assert!(db.walked(Path::new("c:/photos")).unwrap().is_none());
        }
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("fts_meta.db");
        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(RELEASED).unwrap();
        insert(&conn, "c:/photos/a.jpg", 1, 0);
        let (places, owners) = setup(&[favorite(1, "c:/photos")], &[]);
        released_marker(&conn, &owners, Uuid::from_u128(1), &[]);
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        db.write(|tx|tx.execute_batch("CREATE TRIGGER fail_publish BEFORE INSERT ON state BEGIN SELECT RAISE(FAIL,'interrupted'); END;")).unwrap();
        assert!(migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false).is_err());
        assert!(db.read_range(&range("c:/photos")).unwrap().is_empty());
        assert!(db.walked(Path::new("c:/photos")).unwrap().is_none());
    }

    #[test]
    fn damaged_inventory_restarts_import_without_accessing_source_drives() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("fts_meta.db");
        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(RELEASED).unwrap();
        insert(&conn, "z:/unavailable/a.jpg", 1, 0);
        let fs = [favorite(1, "z:/unavailable")];
        let (places, owners) = setup(&fs, &[]);
        released_marker(&conn, &owners, fs[0].id, &[]);
        drop(conn);
        let before = std::fs::read(&src).unwrap();
        let path = temp.path().join("list.db");
        std::fs::write(&path, b"broken inventory").unwrap();
        let db = FileListDb::open_recovering(&path, |_| {}).unwrap();
        assert_eq!(
            migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false)
                .unwrap()
                .copied,
            1
        );
        assert_eq!(std::fs::read(&src).unwrap(), before);
        assert_eq!(
            db.walked(Path::new("z:/unavailable")).unwrap().as_deref(),
            None
        );
    }

    #[test]
    fn corrupt_migration_source_does_not_mark_inventory_for_rebuild() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("fts_meta.db");
        std::fs::write(&src, b"broken source fixture").unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let (places, owners) = setup(&[favorite(1, "q:/fiction")], &[]);
        let error =
            migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false).unwrap_err();
        assert!(crate::file_list_db::sqlite_corrupt(&error));
        assert!(!temp.path().join("list.db.rebuild").exists());
        assert_eq!(db.state(MIGRATED).unwrap().as_deref(), Some("1"));
    }
    #[test]
    fn migrated_signature_matches_walk_and_body_values_are_filled_once() {
        use crate::file_list_scan::{ScanSession, tests::CountingIo};
        use crate::search_walker::{self, WalkerIo};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("photos");
        std::fs::create_dir(&root).unwrap();
        let image = root.join("a.jpg");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(root.join("a.jpg.txt"), b"caption").unwrap();
        let io = CountingIo::default();
        let metadata = io.path_metadata(&image).unwrap();
        let (c, _) = search_walker::candidate_from_metadata(
            &image,
            search_walker::CandidateKind::Image,
            &metadata,
            true,
            &mut search_walker::ScanDiag::default(),
        );
        let src = temp.path().join("fts.db");
        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(RELEASED).unwrap();
        insert(&conn, &c.key, 1, 0);
        conn.execute(
            "UPDATE files SET mtime=?1,file_size=?2",
            params![c.diff_mtime, c.diff_size],
        )
        .unwrap();
        let fs = [favorite(1, root.to_str().unwrap())];
        let (places, owners) = setup(&fs, &[]);
        released_marker(&conn, &owners, fs[0].id, &[]);
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        migrate(&db, &src, &places, &owners, &[], |_| "f".into(), || false).unwrap();
        assert!(io.reads.borrow().is_empty());
        let before = db
            .read_range(&range(&crate::metadata_ownership::root_key(&root)))
            .unwrap()
            .pop()
            .unwrap();
        assert!(before.body_mtime_ms.is_none());
        let mut session = ScanSession::begin(&db, &root, places.walks, vec![]).unwrap();
        let sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        while session.step(&io, &sem, &cancel).unwrap().is_some() {}
        let after = db
            .read_range(&range(&crate::metadata_ownership::root_key(&root)))
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(
            (before.sig_mtime, before.sig_size),
            (after.sig_mtime, after.sig_size)
        );
        assert!(after.body_mtime_ms.is_some());
        assert!(after.real_path.is_some());
        assert_eq!(io.reads.borrow().len(), 1);
    }

    #[test]
    fn collected_changes_can_be_replayed_after_streaming_import() {
        use crate::file_list_scan::{ChangeResult, apply_change};
        use crate::search_walker::FsWalkerIo;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("photos");
        std::fs::create_dir(&root).unwrap();
        let old = root.join("old.jpg");
        std::fs::write(&old, b"image").unwrap();
        let added = root.join("new.jpg");
        let src = temp.path().join("fts.db");
        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(RELEASED).unwrap();
        insert(&conn, &crate::search_index_db::normalize_path(&old), 1, 0);
        let fs = [favorite(1, root.to_str().unwrap())];
        let (places, owners) = setup(&fs, &[]);
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let mut changed = false;
        migrate_inner(
            &db,
            &src,
            &places,
            &owners,
            &[],
            |_| "f".into(),
            |_| {
                if changed {
                    return Ok(());
                }
                changed = true;
                std::fs::remove_file(&old).unwrap();
                std::fs::write(&added, b"image").unwrap();
                send.send(old.clone()).unwrap();
                send.send(added.clone()).unwrap();
                Ok(())
            },
        )
        .unwrap();
        drop(send);
        for change in receive {
            assert!(matches!(
                apply_change(
                    &db,
                    &root,
                    &change,
                    false,
                    &[],
                    &FsWalkerIo,
                    &mut crate::path_key::ExistingPathCasingCache::default()
                )
                .unwrap(),
                ChangeResult::Removed(_) | ChangeResult::Changed(_)
            ));
        }
        let rows = db
            .read_range(&range(&crate::metadata_ownership::root_key(&root)))
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, crate::search_index_db::normalize_path(&added));
    }

    #[test]
    #[ignore = "200k-row import fixture; run only with coordinator approval"]
    fn released_two_hundred_thousand_rows_stream_in_bounded_batches() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("fts.db");
        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(RELEASED).unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        for i in 0..200_000 {
            insert(&tx, &format!("c:/photos/{i:06}.jpg"), 1, 0);
        }
        tx.commit().unwrap();
        let (places, owners) = setup(&[favorite(1, "c:/photos")], &[]);
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let mut previous = 0;
        assert_eq!(
            migrate_inner(
                &db,
                &src,
                &places,
                &owners,
                &[],
                |_| "f".into(),
                |n| {
                    assert!(n - previous <= BATCH);
                    previous = n;
                    Ok(())
                }
            )
            .unwrap()
            .copied,
            200_000
        );
        let mut count = 0;
        db.visit_range(&range("c:/photos"), |_| count += 1).unwrap();
        assert_eq!(count, 200_000);
    }
    #[test]
    fn precleanup_snapshot_preserves_failed_rows_and_markers_after_live_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("fts.db");
        let connection = Connection::open(&source).unwrap();
        connection.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        connection.execute_batch(RELEASED).unwrap();
        insert(&connection, "c:/photos/failed.jpg", 1, 1);
        let (places, owners) = setup(&[favorite(1, "c:/photos")], &[]);
        released_marker(&connection, &owners, Uuid::from_u128(1), &[]);
        let snapshot = open_startup_snapshot(&source).unwrap();
        connection
            .execute_batch("DELETE FROM files; DELETE FROM scanned_once")
            .unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let result = migrate_from_connection(
            &db,
            &snapshot,
            &places,
            &owners,
            &[],
            |_| "list".into(),
            || false,
        )
        .unwrap();
        assert_eq!(result.copied, 1);
        assert_eq!(
            result.handoffs,
            vec![("c:/photos".to_string(), "list".to_string())]
        );
        assert_eq!(db.read_range(&range("c:/photos")).unwrap().len(), 1);
        assert_eq!(db.walked(Path::new("c:/photos")).unwrap().as_deref(), None);
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}
