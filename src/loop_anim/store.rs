//! Worker-only central persistence. Disk JSON always crosses the model boundary.
use super::model::{LoopAnimDoc, LoopAnimRecipe, LoopAnimSource};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Two UI dispositions: an unusable document offers ChooseDraft; I/O closes.
#[derive(Debug)]
pub(crate) enum DraftReadError {
    Invalid(String),
    Storage(String),
}
impl std::fmt::Display for DraftReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(reason) | Self::Storage(reason) => f.write_str(reason),
        }
    }
}

pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS loop_anim_recipes (
 output_key TEXT PRIMARY KEY, recipe TEXT NOT NULL, updated_at INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS loop_anim_drafts (
 source_key TEXT PRIMARY KEY, doc TEXT NOT NULL, updated_at INTEGER NOT NULL);";

/// Use the actual schema, including each primary key's BINARY leading index.
#[cfg(test)]
pub(crate) fn initialize_database_at(path: &Path) -> Result<(), String> {
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    conn.execute_batch(SCHEMA).map_err(|e| e.to_string())
}

fn connection(data: &Path, write: bool) -> Result<Option<Connection>, String> {
    let path = data.join("loop_animation.db");
    if !write {
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
            Ok(_) => {}
        }
    } else {
        std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
    }
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let conn = Connection::open_with_flags(path, flags).map_err(|e| e.to_string())?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    if write {
        conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    }
    Ok(Some(conn))
}
fn now() -> Result<i64, String> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis()
        .min(i64::MAX as u128) as i64)
}

pub(crate) fn save_draft(data: &Path, key: &str, doc: &LoopAnimDoc) -> Result<(), String> {
    let json = doc.to_draft_json().map_err(|e| e.to_string())?;
    connection(data, true)?
        .unwrap()
        .execute(
            "INSERT INTO loop_anim_drafts(source_key,doc,updated_at) VALUES (?1,?2,?3)
 ON CONFLICT(source_key) DO UPDATE SET doc=excluded.doc,updated_at=excluded.updated_at",
            rusqlite::params![key, json, now()?],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub(crate) fn read_draft(
    data: &Path,
    key: &str,
    source: LoopAnimSource,
) -> Result<Option<LoopAnimDoc>, DraftReadError> {
    let Some(conn) = connection(data, false).map_err(DraftReadError::Storage)? else {
        return Ok(None);
    };
    let json: Option<String> = conn
        .query_row(
            "SELECT doc FROM loop_anim_drafts WHERE source_key=?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| DraftReadError::Storage(e.to_string()))?;
    json.map(|json| {
        LoopAnimDoc::from_draft_json(&json, source)
            .map_err(|e| DraftReadError::Invalid(e.to_string()))
    })
    .transpose()
}
pub(crate) fn delete_draft(data: &Path, key: &str) -> Result<(), String> {
    if let Some(conn) = connection(data, false)? {
        drop(conn);
        connection(data, true)?
            .unwrap()
            .execute("DELETE FROM loop_anim_drafts WHERE source_key=?1", [key])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
pub(crate) fn save_recipe(
    data: &Path,
    output: &Path,
    recipe: &LoopAnimRecipe,
) -> Result<(), String> {
    let output = std::path::absolute(output).map_err(|e| e.to_string())?;
    let json = recipe.to_json().map_err(|e| e.to_string())?;
    connection(data, true)?
        .unwrap()
        .execute(
            "INSERT INTO loop_anim_recipes(output_key,recipe,updated_at) VALUES (?1,?2,?3)
 ON CONFLICT(output_key) DO UPDATE SET recipe=excluded.recipe,updated_at=excluded.updated_at",
            rusqlite::params![crate::adjustment_db::normalize_path(&output), json, now()?],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub(crate) fn read_recipe(data: &Path, output: &Path) -> Result<Option<LoopAnimRecipe>, String> {
    let Some(conn) = connection(data, false)? else {
        return Ok(None);
    };
    let json: Option<String> = conn
        .query_row(
            "SELECT recipe FROM loop_anim_recipes WHERE output_key=?1",
            [crate::adjustment_db::normalize_path(output)],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    json.map(|json| LoopAnimRecipe::from_json(&json).map_err(|e| e.to_string()))
        .transpose()
}

/// Append owns one existing-store connection for all raw-file destinations.
/// Recipes follow copied output bytes; drafts remain attached to their source editor.
pub(crate) struct RecipeCopyWriter(Option<Connection>);

impl RecipeCopyWriter {
    pub(crate) fn open_existing(data: &Path) -> Result<Self, String> {
        let path = data.join("loop_animation.db");
        match std::fs::metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self(None)),
            Err(error) => return Err(error.to_string()),
            Ok(_) => {}
        }
        let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|error| error.to_string())?;
        connection
            .busy_timeout(Duration::from_secs(5))
            .map_err(|error| error.to_string())?;
        Ok(Self(Some(connection)))
    }

    /// Replace even a stale destination with no source recipe. Read before clear
    /// so one transaction also has well-defined behavior for an identical key.
    pub(crate) fn prepare_destination(
        &mut self,
        destination: &Path,
        source: Option<&Path>,
    ) -> Result<usize, String> {
        let Some(connection) = self.0.as_mut() else {
            return Ok(0);
        };
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let recipe: Option<(String, i64)> = match source {
            Some(source) => transaction
                .query_row(
                    "SELECT recipe, updated_at FROM loop_anim_recipes WHERE output_key=?1",
                    [crate::adjustment_db::normalize_path(source)],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|error| error.to_string())?,
            None => None,
        };
        let key = crate::adjustment_db::normalize_path(destination);
        let mut changed = transaction
            .execute("DELETE FROM loop_anim_recipes WHERE output_key=?1", [&key])
            .map_err(|error| error.to_string())?;
        if let Some((recipe, updated_at)) = recipe {
            changed += transaction
                .execute(
                    "INSERT INTO loop_anim_recipes(output_key,recipe,updated_at) VALUES (?1,?2,?3)",
                    rusqlite::params![key, recipe, updated_at],
                )
                .map_err(|error| error.to_string())?;
        }
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(changed)
    }
}

fn load_keys(data_dir: &Path) -> Result<HashSet<String>, String> {
    let Some(connection) = connection(data_dir, false)? else {
        return Ok(HashSet::new());
    };
    let mut statement = connection
        .prepare("SELECT output_key FROM loop_anim_recipes")
        .map_err(|e| e.to_string())?;
    let keys = statement
        .query_map([], |row| row.get(0))
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<_>>()
        .map_err(|e| e.to_string());
    keys
}

type IndexResult = (u64, Result<HashSet<String>, String>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum IndexReloadState {
    Stale,
    Loading,
    Complete,
}

pub(crate) struct LoopAnimIndex {
    keys: HashSet<String>,
    loaded: bool,
    generation: u64,
    reload: IndexReloadState,
    tx: mpsc::Sender<IndexResult>,
    rx: mpsc::Receiver<IndexResult>,
}

impl Default for LoopAnimIndex {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            keys: HashSet::new(),
            loaded: false,
            generation: 0,
            reload: IndexReloadState::Stale,
            tx,
            rx,
        }
    }
}

impl LoopAnimIndex {
    #[cfg(test)]
    pub(crate) fn generation_for_test(&self) -> u64 {
        self.generation
    }

    #[cfg(test)]
    pub(crate) fn set_keys_for_test(&mut self, keys: HashSet<String>) {
        self.generation = self.generation.wrapping_add(1);
        self.keys = keys;
        self.loaded = true;
        self.reload = IndexReloadState::Complete;
    }

    pub(crate) fn contains_or_unloaded(&self, normalized_key: &str) -> bool {
        !self.loaded || self.keys.contains(normalized_key)
    }

    pub(crate) fn request_reload(&mut self, data_dir: PathBuf, ctx: egui::Context) {
        self.request_reload_with(data_dir, ctx, |job| {
            std::thread::Builder::new()
                .name("loop-anim-index".into())
                .spawn(job)
                .map(|_| ())
        });
    }

    fn request_reload_with(
        &mut self,
        data_dir: PathBuf,
        ctx: egui::Context,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) {
        self.reload = IndexReloadState::Loading;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let tx = self.tx.clone();
        let worker_ctx = ctx.clone();
        if let Err(error) = spawn(Box::new(move || {
            let started = std::time::Instant::now();
            let result = load_keys(&data_dir);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "loop_anim",
                    "index",
                    None,
                    0,
                    &[("ms", (started.elapsed().as_secs_f64() * 1000.).into())],
                );
            }
            let _ = tx.send((generation, result));
            worker_ctx.request_repaint();
        })) {
            // Share adoption and notification with read failures, including generation checks.
            let _ = self
                .tx
                .send((generation, Err(format!("worker could not start: {error}"))));
            ctx.request_repaint();
        }
    }

    #[cfg(test)]
    pub(crate) fn fail_worker_start_for_test(&mut self, error: &str) {
        self.request_reload_with(PathBuf::new(), egui::Context::default(), |_| {
            Err(std::io::Error::other(error.to_owned()))
        });
    }

    /// UI-only: adoption performs no SQLite or filesystem calls. Errors preserve the last index.
    pub(crate) fn mark_stale(&mut self) {
        self.reload = IndexReloadState::Stale;
    }

    /// Returns a latest-generation failure once, for the App's feedback notification.
    pub(crate) fn poll(&mut self, data_dir: &Path, ctx: &egui::Context) -> Option<String> {
        if self.reload == IndexReloadState::Stale {
            self.request_reload(data_dir.to_owned(), ctx.clone());
        }
        let mut failure = None;
        while let Ok((generation, result)) = self.rx.try_recv() {
            if let Some(error) = self.apply(generation, result) {
                failure = Some(error);
            }
        }
        failure
    }

    fn apply(
        &mut self,
        generation: u64,
        result: Result<HashSet<String>, String>,
    ) -> Option<String> {
        if generation != self.generation || self.reload != IndexReloadState::Loading {
            return None;
        }
        self.reload = IndexReloadState::Complete;
        match result {
            Ok(keys) => {
                self.keys = keys;
                self.loaded = true;
                None
            }
            Err(error) => {
                crate::logger::log(format!("loop animation index load failed: {error}"));
                Some(error)
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn test_doc(path: &Path) -> LoopAnimDoc {
    LoopAnimDoc::new(
        LoopAnimSource {
            source: crate::image_combine::CombineSourceRef::File {
                path: path.to_owned(),
            },
            composition_identity: None,
            annotation_space: None,
        },
        super::model::SourceBasis {
            composed_size: [8, 8],
            composed_hash: 7,
        },
        [8, 8],
        [0; 3],
    )
}

#[cfg(test)]
pub(crate) fn test_recipe(doc: LoopAnimDoc) -> LoopAnimRecipe {
    use super::model::{AspectRatio, ExportFormat, LoopAnimExportOptions};
    let export = LoopAnimExportOptions::for_document(&doc, ExportFormat::Mp4, AspectRatio::Source);
    LoopAnimRecipe { v: 1, doc, export }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loop_anim_store_uses_checked_draft_and_recipe_boundaries_without_source_in_draft() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("source.png");
        let key = crate::adjustment_db::normalize_path(&path);
        let mut doc = test_doc(&path);
        assert!(
            read_draft(tmp.path(), &key, doc.source.clone())
                .unwrap()
                .is_none()
        );
        assert!(!tmp.path().join("loop_animation.db").exists());
        save_draft(tmp.path(), &key, &doc).unwrap();
        doc.period_s = 4.;
        save_draft(tmp.path(), &key, &doc).unwrap();
        let conn = connection(tmp.path(), true).unwrap().unwrap();
        let (count, json): (u32, String) = conn
            .query_row("SELECT count(*),doc FROM loop_anim_drafts", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(count, 1);
        assert!(!json.contains("source"));
        assert_eq!(
            read_draft(tmp.path(), &key, doc.source.clone()).unwrap(),
            Some(doc.clone())
        );
        let recipe = test_recipe(doc.clone());
        let output = tmp.path().join("out.mp4");
        save_recipe(tmp.path(), &output, &recipe).unwrap();
        assert_eq!(read_recipe(tmp.path(), &output).unwrap(), Some(recipe));
        conn.execute(
            "UPDATE loop_anim_drafts SET doc=?1",
            [json.replace("[8,8]", "[0,8]")],
        )
        .unwrap();
        assert!(read_draft(tmp.path(), &key, doc.source.clone()).is_err());
        conn.execute("UPDATE loop_anim_recipes SET recipe='{}'", [])
            .unwrap();
        assert!(read_recipe(tmp.path(), &output).is_err());
        assert_eq!(
            conn.query_row("SELECT count(*) FROM loop_anim_drafts", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            1
        );
    }
    #[test]
    fn loop_anim_store_failed_validation_preserves_the_previous_row() {
        let tmp = tempfile::tempdir().unwrap();
        let mut doc = test_doc(&tmp.path().join("a.png"));
        let key = crate::adjustment_db::normalize_path(&tmp.path().join("a.png"));
        save_draft(tmp.path(), &key, &doc).unwrap();
        doc.work_size = [0, 8];
        assert!(save_draft(tmp.path(), &key, &doc).is_err());
        assert_eq!(
            read_draft(tmp.path(), &key, doc.source.clone())
                .unwrap()
                .unwrap()
                .work_size,
            [8, 8]
        );
        delete_draft(tmp.path(), &key).unwrap();
        assert!(read_draft(tmp.path(), &key, doc.source).unwrap().is_none());
    }
}

#[cfg(test)]
mod index_tests;
