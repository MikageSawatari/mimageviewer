//! Raw automatic-layer transfer. Display policy/dictionaries never filter these rows.
use super::*;
use rusqlite::OptionalExtension;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct PortableAutoTags {
    // Hidden rows can outlive an inference record; never discard that user data.
    item: Option<PortableAutoTagItem>,
    tags: Vec<PortableAutoTag>,
    hidden: Vec<PortableHiddenTag>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PortableAutoTagItem {
    run_id: i64,
    model_id: String,
    vocab_version: String,
    score_floor: f64,
    mtime: Option<i64>,
    size: Option<i64>,
    cover_ref: Option<String>,
    rotation: Option<i64>,
    rating_general: f64,
    rating_sensitive: f64,
    rating_questionable: f64,
    rating_explicit: f64,
    created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PortableAutoTag {
    tag: String,
    category: String,
    score: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PortableHiddenTag {
    tag: String,
    hidden_at: i64,
}

pub(super) fn deserialize_presence<'de, D>(
    deserializer: D,
) -> Result<Option<Option<PortableAutoTags>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<PortableAutoTags>::deserialize(deserializer).map(Some)
}

pub(super) fn validate(value: &PortableAutoTags) -> Result<(), TransferError> {
    let valid_score = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
    if let Some(item) = &value.item {
        if !valid_score(item.score_floor)
            || ![
                item.rating_general,
                item.rating_sensitive,
                item.rating_questionable,
                item.rating_explicit,
            ]
            .into_iter()
            .all(valid_score)
            || item.size.is_some_and(|size| size < 0)
            || item
                .rotation
                .is_some_and(|angle| !matches!(angle, 0 | 90 | 180 | 270))
        {
            return Err(TransferError::Invalid("AIタグの作成記録が不正です".into()));
        }
    }
    let mut seen = HashSet::new();
    for tag in &value.tags {
        if tag.tag.is_empty()
            || !seen.insert(&tag.tag)
            || !valid_score(tag.score)
            || crate::tag_dictionary::AutoTagCategory::parse(&tag.category).is_none()
        {
            return Err(TransferError::Invalid("AIタグの語が不正です".into()));
        }
    }
    seen.clear();
    for hidden in &value.hidden {
        if hidden.tag.is_empty() || !seen.insert(&hidden.tag) {
            return Err(TransferError::Invalid("外したAIタグが不正です".into()));
        }
    }
    Ok(())
}

/// `schema` is one of two fixed, internal names, never bundle input.
fn read(
    conn: &Connection,
    schema: &str,
    key: &str,
) -> Result<Option<PortableAutoTags>, TransferError> {
    let stored = conn
        .prepare_cached(&format!(
            "SELECT run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,
        rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at,terms
        FROM {schema}.auto_tag_items WHERE item_key=?1"
        ))
        .map_err(db_error)?
        .query_row([key], |row| {
            Ok((
                PortableAutoTagItem {
                    run_id: row.get(0)?,
                    model_id: row.get(1)?,
                    vocab_version: row.get(2)?,
                    score_floor: row.get(3)?,
                    mtime: row.get(4)?,
                    size: row.get(5)?,
                    cover_ref: row.get(6)?,
                    rotation: row.get(7)?,
                    rating_general: row.get(8)?,
                    rating_sensitive: row.get(9)?,
                    rating_questionable: row.get(10)?,
                    rating_explicit: row.get(11)?,
                    created_at: row.get(12)?,
                },
                row.get::<_, Vec<u8>>(13)?,
            ))
        })
        .optional()
        .map_err(db_error)?;
    let (item, mut tags) = if let Some((item, terms)) = stored {
        let tags = crate::auto_tag_store::read(conn, schema, &terms)
            .map_err(db_error)?
            .into_iter()
            .map(|tag| PortableAutoTag {
                tag: tag.tag,
                category: tag.category.as_str().to_owned(),
                score: tag.score,
            })
            .collect::<Vec<_>>();
        (Some(item), tags)
    } else {
        (None, Vec::new())
    };
    // The portable format keeps its released English-name ordering and f64 scores.
    tags.sort_by(|a, b| a.tag.cmp(&b.tag));
    let mut stmt = conn
        .prepare_cached(&format!(
            "SELECT tag,hidden_at FROM {schema}.auto_tag_hidden WHERE item_key=?1 ORDER BY tag"
        ))
        .map_err(db_error)?;
    let hidden = stmt
        .query_map([key], |row| {
            Ok(PortableHiddenTag {
                tag: row.get(0)?,
                hidden_at: row.get(1)?,
            })
        })
        .map_err(db_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error)?;
    if item.is_none() && tags.is_empty() && hidden.is_empty() {
        return Ok(None);
    }
    let value = PortableAutoTags { item, tags, hidden };
    validate(&value)?;
    Ok(Some(value))
}

pub(super) fn attach_metadata<F: FnMut(TransferProgress)>(
    data_dir: &Path,
    entries: &mut [EnumeratedEntry],
    index: &HashMap<String, usize>,
    cancel: &AtomicBool,
    metadata_rows: &mut usize,
    progress: &mut F,
) -> Result<(), TransferError> {
    let path = data_dir.join("tags.db");
    if !path.is_file() {
        return Ok(());
    }
    let conn = open_readonly(&path)?;
    let tables: usize = conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('auto_tag_items','auto_tag_terms','auto_tag_hidden')", [], |row| row.get(0)).map_err(db_error)?;
    // Schemas from before AI tagging have no automatic tables. A partial schema must fail,
    // preserving the previous bundle rather than silently dropping hidden rows.
    if tables == 0 {
        return Ok(());
    }
    if tables != 3 {
        return Err(TransferError::Invalid("AIタグの保存先が不完全です".into()));
    }
    // Export is allowed during generation. Keep the three tables in one read
    // snapshot so a concurrent save cannot mix different inference runs.
    let snapshot = conn.unchecked_transaction().map_err(db_error)?;
    for (key, &entry_index) in index {
        check_cancel(cancel)?;
        let value = read(&snapshot, "main", key)?;
        if let Some(value) = &value {
            let rows = usize::from(value.item.is_some()) + value.tags.len() + value.hidden.len();
            for _ in 0..rows {
                report_metadata_progress(metadata_rows, key, progress);
            }
        }
        entries[entry_index].portable.auto_tags = Some(value);
    }
    Ok(())
}

pub(super) fn apply(
    conn: &Connection,
    key: &str,
    value: Option<&PortableAutoTags>,
) -> Result<bool, TransferError> {
    if let Some(value) = value {
        validate(value)?;
    }
    let before = read(conn, "tags", key)?;
    // Ignore row order when comparing a bundle with canonical database order.
    let mut normalized = value.cloned();
    if let Some(value) = &mut normalized {
        // Orphan terms were never visible and have no owning item row to store them.
        if value.item.is_none() {
            value.tags.clear();
        }
        value.tags.sort_by(|a, b| a.tag.cmp(&b.tag));
        value.hidden.sort_by(|a, b| a.tag.cmp(&b.tag));
        if value.item.is_none() && value.tags.is_empty() && value.hidden.is_empty() {
            normalized = None;
        }
    }
    if before == normalized {
        return Ok(false);
    }
    for table in ["auto_tag_items", "auto_tag_hidden"] {
        conn.prepare_cached(&format!("DELETE FROM tags.{table} WHERE item_key=?1"))
            .map_err(db_error)?
            .execute([key])
            .map_err(db_error)?;
    }
    let Some(value) = normalized.as_ref() else {
        return Ok(true);
    };
    if let Some(item) = &value.item {
        let tags = value
            .tags
            .iter()
            .map(|tag| crate::auto_tag_store::StoredTag {
                tag: tag.tag.clone(),
                // Validation above accepts exactly the same three categories.
                category: crate::tag_dictionary::AutoTagCategory::parse(&tag.category).unwrap(),
                score: tag.score,
            })
            .collect::<Vec<_>>();
        let terms = crate::auto_tag_store::encode(conn, "tags", &tags).map_err(db_error)?;
        conn.prepare_cached("INSERT INTO tags.auto_tag_items (item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,
            rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at,terms)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)").map_err(db_error)?
            .execute(params![key,item.run_id,item.model_id,item.vocab_version,item.score_floor,item.mtime,item.size,item.cover_ref,item.rotation,
                item.rating_general,item.rating_sensitive,item.rating_questionable,item.rating_explicit,item.created_at,terms]).map_err(db_error)?;
    }
    for hidden in &value.hidden {
        conn.prepare_cached(
            "INSERT INTO tags.auto_tag_hidden (item_key,tag,hidden_at) VALUES (?1,?2,?3)",
        )
        .map_err(db_error)?
        .execute(params![key, hidden.tag, hidden.hidden_at])
        .map_err(db_error)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
