//! Automatic-tag storage codec. IDs are local to a single tags.db.
//!
//! Writers run inside their caller's transaction. The only canonical ordering
//! is descending score followed by the English name's UTF-8 byte order.
use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};

use crate::tag_dictionary::AutoTagCategory;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StoredTag {
    pub tag: String,
    pub category: AutoTagCategory,
    pub score: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct Term {
    pub tag: String,
    pub category: AutoTagCategory,
}

fn invalid(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Blob,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            message.into(),
        )),
    )
}

/// Schema names are fixed internal constants, never paths or imported input.
pub(crate) fn ensure_schema(conn: &Connection, schema: &str) -> rusqlite::Result<()> {
    conn.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {schema}.auto_tag_terms (
            term_id INTEGER PRIMARY KEY,
            tag TEXT NOT NULL,
            category TEXT NOT NULL CHECK (category IN ('general','character','copyright')),
            UNIQUE(tag, category)
        );"
    ))?;
    let has_terms = conn
        .prepare(&format!("PRAGMA {schema}.table_info(auto_tag_items)"))?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .iter()
        .any(|name| name == "terms");
    if !has_terms {
        conn.execute_batch(&format!(
            "ALTER TABLE {schema}.auto_tag_items ADD COLUMN terms BLOB NOT NULL DEFAULT x''"
        ))?;
    }
    Ok(())
}

pub(crate) fn decode(blob: &[u8]) -> rusqlite::Result<Vec<(u32, f64)>> {
    Ok(borrow_entries(blob)?.collect())
}

/// Borrow SQLite's BLOB for the duration of its row; never allocate per entry.
pub(crate) fn borrow_entries(
    blob: &[u8],
) -> rusqlite::Result<impl ExactSizeIterator<Item = (u32, f64)> + Clone + '_> {
    if blob.len() % 12 != 0 {
        return Err(invalid(
            "automatic tag terms length is not a multiple of 12",
        ));
    }
    Ok(blob.chunks_exact(12).map(|chunk| {
        (
            u32::from_le_bytes(chunk[..4].try_into().expect("four-byte ID")),
            f64::from_le_bytes(chunk[4..].try_into().expect("eight-byte score")),
        )
    }))
}

pub(crate) fn encode_entries(entries: impl IntoIterator<Item = (u32, f64)>) -> Vec<u8> {
    let entries = entries.into_iter();
    let mut blob = Vec::with_capacity(entries.size_hint().0.saturating_mul(12));
    for (id, score) in entries {
        blob.extend_from_slice(&id.to_le_bytes());
        blob.extend_from_slice(&score.to_le_bytes());
    }
    blob
}

/// A cutoff skips names/scores, never storage errors. Validate remaining IDs
/// with bounded primary-key probes without loading the vocabulary's strings.
pub(crate) fn validate_ids(
    conn: &Connection,
    schema: &str,
    entries: &[(u32, f64)],
) -> rusqlite::Result<()> {
    let ids: HashSet<u32> = entries.iter().map(|&(id, _)| id).collect();
    let ids: Vec<u32> = ids.into_iter().collect();
    for chunk in ids.chunks(400) {
        let sql = format!(
            "SELECT COUNT(*) FROM {schema}.auto_tag_terms WHERE term_id IN ({})",
            vec!["?"; chunk.len()].join(",")
        );
        let found: usize =
            conn.query_row(&sql, rusqlite::params_from_iter(chunk.iter()), |row| {
                row.get(0)
            })?;
        if found != chunk.len() {
            return Err(invalid(
                "unknown automatic tag term ID after display cutoff",
            ));
        }
    }
    Ok(())
}

pub(crate) fn read_term(conn: &Connection, schema: &str, id: u32) -> rusqlite::Result<Term> {
    conn.prepare_cached(&format!(
        "SELECT tag, category FROM {schema}.auto_tag_terms WHERE term_id=?1"
    ))?
    .query_row([id], term_from_row)
    .optional()?
    .ok_or_else(|| invalid(format!("unknown automatic tag term ID: {id}")))
}

fn term_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Term> {
    let category: String = row.get(1)?;
    Ok(Term {
        tag: row.get(0)?,
        category: AutoTagCategory::parse(&category)
            .ok_or_else(|| invalid(format!("unknown automatic tag category: {category}")))?,
    })
}

pub(crate) fn load_terms(conn: &Connection, schema: &str) -> rusqlite::Result<HashMap<u32, Term>> {
    let mut statement = conn.prepare(&format!(
        "SELECT tag, category, term_id FROM {schema}.auto_tag_terms"
    ))?;
    statement
        .query_map([], |row| Ok((row.get(2)?, term_from_row(row)?)))?
        .collect()
}

pub(crate) fn missing_term(id: u32) -> rusqlite::Error {
    invalid(format!("unknown automatic tag term ID: {id}"))
}

pub(crate) fn read(
    conn: &Connection,
    schema: &str,
    blob: &[u8],
) -> rusqlite::Result<Vec<StoredTag>> {
    decode(blob)?
        .into_iter()
        .map(|(id, score)| {
            let term = read_term(conn, schema, id)?;
            Ok(StoredTag {
                tag: term.tag,
                category: term.category,
                score,
            })
        })
        .collect()
}

pub(crate) fn encode(
    conn: &Connection,
    schema: &str,
    tags: &[StoredTag],
) -> rusqlite::Result<Vec<u8>> {
    let mut ordered: Vec<_> = tags.iter().collect();
    // SQLite's REAL ordering puts infinities at either end; NaN cannot be
    // written into its old NOT NULL REAL column. Keep nonfinite values in the
    // codec so display readers can reject them through the common policy.
    ordered.sort_by(|a, b| {
        let score_order = match (a.score.is_nan(), b.score.is_nan()) {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            (false, false) => b.score.partial_cmp(&a.score).expect("non-NaN scores"),
        };
        score_order.then_with(|| a.tag.cmp(&b.tag))
    });
    let mut seen = HashSet::new();
    let mut blob = Vec::with_capacity(tags.len() * 12);
    let mut insert = conn.prepare_cached(&format!(
        "INSERT OR IGNORE INTO {schema}.auto_tag_terms(tag, category) VALUES (?1, ?2)"
    ))?;
    let mut find = conn.prepare_cached(&format!(
        "SELECT term_id FROM {schema}.auto_tag_terms WHERE tag=?1 AND category=?2"
    ))?;
    for tag in ordered {
        if !seen.insert(&tag.tag) {
            return Err(invalid(format!("duplicate automatic tag: {}", tag.tag)));
        }
        insert.execute(params![tag.tag, tag.category.as_str()])?;
        let id: u32 = find.query_row(params![tag.tag, tag.category.as_str()], |row| row.get(0))?;
        blob.extend_from_slice(&id.to_le_bytes());
        blob.extend_from_slice(&tag.score.to_le_bytes());
    }
    Ok(blob)
}

/// Existing tests seed an inference record separately, then insert one term at
/// a time. Keep that convenience without exposing the retired row schema.
#[cfg(test)]
pub(crate) fn test_insert_tag(
    conn: &Connection,
    key: &str,
    tag: &str,
    category: &str,
    score: f64,
) -> rusqlite::Result<()> {
    let blob: Vec<u8> = conn.query_row(
        "SELECT terms FROM auto_tag_items WHERE item_key=?1",
        [key],
        |row| row.get(0),
    )?;
    let mut tags = read(conn, "main", &blob)?;
    tags.retain(|old| old.tag != tag);
    tags.push(StoredTag {
        tag: tag.into(),
        category: AutoTagCategory::parse(category)
            .ok_or_else(|| invalid(format!("unknown automatic tag category: {category}")))?,
        score,
    });
    let blob = encode(conn, "main", &tags)?;
    if conn.execute(
        "UPDATE auto_tag_items SET terms=?2 WHERE item_key=?1",
        params![key, blob],
    )? != 1
    {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_set_tags(
    conn: &Connection,
    key: &str,
    tags: &[(&str, &str, f64)],
) -> rusqlite::Result<()> {
    let tags = tags
        .iter()
        .map(|&(tag, category, score)| {
            Ok(StoredTag {
                tag: tag.into(),
                category: AutoTagCategory::parse(category).ok_or_else(|| {
                    invalid(format!("unknown automatic tag category: {category}"))
                })?,
                score,
            })
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let blob = encode(conn, "main", &tags)?;
    if conn.execute(
        "UPDATE auto_tag_items SET terms=?2 WHERE item_key=?1",
        params![key, blob],
    )? != 1
    {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_read_tags(conn: &Connection, key: &str) -> rusqlite::Result<Vec<StoredTag>> {
    let blob: Vec<u8> = conn.query_row(
        "SELECT terms FROM auto_tag_items WHERE item_key=?1",
        [key],
        |row| row.get(0),
    )?;
    read(conn, "main", &blob)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_store_1028_codec_preserves_f64_and_score_name_order() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        let tags = [
            StoredTag {
                tag: "z".into(),
                category: AutoTagCategory::General,
                score: 0.80000002,
            },
            StoredTag {
                tag: "b".into(),
                category: AutoTagCategory::Character,
                score: 0.8,
            },
            StoredTag {
                tag: "a".into(),
                category: AutoTagCategory::Copyright,
                score: 0.8,
            },
        ];
        let blob = encode(db.connection(), "main", &tags).unwrap();
        assert_eq!(blob.len(), 36);
        let read = read(db.connection(), "main", &blob).unwrap();
        assert_eq!(
            read.iter().map(|tag| tag.tag.as_str()).collect::<Vec<_>>(),
            ["z", "a", "b"]
        );
        assert_eq!(read[0].score.to_bits(), tags[0].score.to_bits());
    }

    #[test]
    fn tag_store_1028_codec_rejects_broken_lengths_ids_and_duplicate_names() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        assert!(decode(&[0; 11]).is_err());
        assert!(read(db.connection(), "main", &[0; 12]).is_err());
        let tag = StoredTag {
            tag: "same".into(),
            category: AutoTagCategory::General,
            score: 0.8,
        };
        assert!(encode(db.connection(), "main", &[tag.clone(), tag]).is_err());
    }
}
