//! Read only the shared file list for estimates and deletion notices.
use super::{
    decision::{Failure, Kind},
    list::Reader,
    thumbnails::{SettingsSnapshot, cutoff},
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) fn wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub(crate) fn tagger_model_index_present(data: &Path) -> bool {
    data.join("addons/tagger/active.json").is_file()
}

pub(crate) fn caption_model_index_present(data: &Path) -> bool {
    data.join("addons/vlm/active.json").is_file()
}

fn visit_targets(
    data: &Path,
    snapshot: &SettingsSnapshot,
    cancelled: impl Fn() -> bool,
    mut visit: impl FnMut(Uuid, &Path) -> bool,
) -> Result<bool, Failure> {
    if snapshot.targets.is_empty() {
        return Ok(true);
    }
    let at = wall_ms();
    let cutoff = snapshot
        .targets
        .iter()
        .map(|t| cutoff(at, t.range))
        .min()
        .unwrap_or(i64::MIN);
    let reader = Reader::new(data);
    let mut cursor = None;
    loop {
        if cancelled() {
            return Ok(false);
        }
        let Some(rows) = reader.newest_page(cursor, cutoff)? else {
            return Ok(false);
        };
        if rows.is_empty() {
            return Ok(true);
        }
        for row in &rows {
            if let Some(target) = snapshot.target(Kind::Thumbnail, row, at) {
                if !visit(target.id, row.folder()) {
                    return Ok(true);
                }
            }
        }
        cursor = rows.last().map(|r| r.newest_cursor());
    }
}

/// The tag-removal worker supplies the same drive-preserving keys it will pass
/// to the FIFO writer, including expanded folder children.
pub(crate) fn ai_deletion_matches(
    data: &Path,
    snapshot: &SettingsSnapshot,
    kind: Kind,
    keys: &[String],
    cancelled: impl Fn() -> bool,
) -> Result<bool, Failure> {
    if snapshot.targets_for(kind).is_empty() || cancelled() {
        return Ok(false);
    }
    let reader = Reader::new(data);
    let Some(connection) = reader.open()? else {
        return Err(Failure::Database("file list is not available".into()));
    };
    let mut stmt = reader.prepare_by_key(&connection)?;
    let at = wall_ms();
    for key in keys {
        if cancelled() {
            return Ok(false);
        }
        if snapshot.covers(kind, Path::new(key))
            && let Some(row) = reader.query_by_key(&mut stmt, key)?
            && snapshot.target(kind, &row, at).is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn estimates(
    data: &Path,
    snapshot: &SettingsSnapshot,
    cancelled: impl Fn() -> bool,
) -> Result<BTreeMap<Uuid, u64>, Failure> {
    let mut counts = snapshot
        .targets
        .iter()
        .map(|t| (t.id, 0))
        .collect::<BTreeMap<_, _>>();
    let read = visit_targets(data, snapshot, &cancelled, |id, _| {
        *counts.entry(id).or_default() += 1;
        true
    })?;
    if !read && !cancelled() {
        return Err(Failure::Database("file list is not available".into()));
    }
    Ok(counts)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeleteMatches {
    pub any: bool,
    pub folder: bool,
}

pub(crate) fn deletion_matches(
    data: &Path,
    snapshot: &SettingsSnapshot,
    folder: Option<PathBuf>,
) -> Result<DeleteMatches, Failure> {
    let folder = folder.as_deref().map(crate::metadata_ownership::root_key);
    let mut result = DeleteMatches::default();
    visit_targets(
        data,
        snapshot,
        || false,
        |_, parent| {
            result.any = true;
            result.folder |= folder
                .as_ref()
                .is_some_and(|key| *key == crate::metadata_ownership::root_key(parent));
            folder.is_some() && !result.folder
        },
    )?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        file_list_db::{FileListDb, ListFile},
        fts_index::IndexKind,
        settings::{FavoriteEntry, IdlePrepareRange, Settings},
    };

    #[test]
    fn idle_ui_estimates_and_deletion_use_range_and_deepest_enabled_favorite() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("fiction");
        let inner = root.join("inner");
        let old = root.join("old");
        let mut outer = FavoriteEntry::new("outer".into(), root.clone());
        outer.id = Uuid::from_u128(1);
        outer.auto_index_thumbs = true;
        outer.idle_prepare_range = IdlePrepareRange::Days30;
        let mut child = FavoriteEntry::new("inner".into(), inner.clone());
        child.id = Uuid::from_u128(2);
        child.idle_prepare_range = IdlePrepareRange::Days7;
        let settings = Settings {
            favorites: vec![outer, child],
            ..Default::default()
        };
        let db = FileListDb::open_at(&tmp.path().join("file_list.db")).unwrap();
        let now = wall_ms() / 1000;
        for (parent, name, mtime) in [
            (&inner, "recent.png", now),
            (&inner, "middle.png", now - 15 * 86400),
            (&old, "old.png", now - 60 * 86400),
        ] {
            let path = parent.join(name);
            db.upsert_file(&ListFile {
                path: crate::metadata_ownership::root_key(&path),
                real_path: Some(path.to_string_lossy().into_owned()),
                kind: IndexKind::Image,
                sig_mtime: mtime,
                sig_size: 100,
                body_mtime_ms: Some(mtime * 1000),
                body_size: Some(100),
            })
            .unwrap();
        }
        let snapshot =
            SettingsSnapshot::with_enabled(&settings, Path::new(""), &[Uuid::from_u128(2)]);
        let counts = estimates(tmp.path(), &snapshot, || false).unwrap();
        assert_eq!(counts[&Uuid::from_u128(1)], 0);
        assert_eq!(counts[&Uuid::from_u128(2)], 1);
        assert_eq!(
            deletion_matches(tmp.path(), &snapshot, Some(old)).unwrap(),
            DeleteMatches {
                any: true,
                folder: false
            }
        );
        assert_eq!(
            deletion_matches(tmp.path(), &snapshot, Some(inner)).unwrap(),
            DeleteMatches {
                any: true,
                folder: true
            }
        );
        let mut only_old = FavoriteEntry::new("old".into(), root.join("old"));
        only_old.auto_index_thumbs = true;
        only_old.idle_prepare_range = IdlePrepareRange::Days7;
        let settings = Settings {
            favorites: vec![only_old],
            ..Default::default()
        };
        let only_old = SettingsSnapshot::from_settings(&settings, Path::new(""));
        assert_eq!(
            deletion_matches(tmp.path(), &only_old, None).unwrap(),
            DeleteMatches::default()
        );
        assert!(!root.exists());
    }
}
