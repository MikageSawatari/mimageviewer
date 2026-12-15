//! Worker-only central persistence. Disk JSON always crosses the model boundary.
use super::model::{LoopAnimDoc, LoopAnimRecipe, LoopAnimSource};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{
    path::Path,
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
// C3 connects these worker APIs to successful publication; no export UI here.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "C2 provides the checked recipe store for C3")
)]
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
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "C2 provides the checked recipe store for C3")
)]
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
