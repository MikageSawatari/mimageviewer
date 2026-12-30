//! Worker-side invalidation after successful video file mutations.
//!
//! Callers supply the union of old and new full paths before publishing the
//! mutation completion. Rebuildable facts are
//! deleted, never migrated: equal size and timestamps do not identify content.
//! User-authored video bookmarks, pins, tags and adjustments are not caches.

use std::path::{Path, PathBuf};

use crate::audio_normalize_db::AudioNormalizeDb;
use crate::catalog::CatalogWork;
use crate::video::tile_thumb_cache::TileThumbCache;
use crate::video_chapter_thumbs::VideoChapterThumbDb;

/// Performs SQLite and filesystem I/O; only call from the mutation worker.
/// Failures are returned for the existing mutation warning/log path. They never
/// roll back a successful file operation or destroy an entire cache database.
pub(super) fn invalidate_changed_video_paths(data_dir: &Path, paths: &[PathBuf]) -> Vec<String> {
    if paths.is_empty() {
        return Vec::new();
    }
    let mut errors = Vec::new();
    let tile_path = data_dir.join("video_tile_thumbs.db");
    let tile = if tile_path.exists() {
        match TileThumbCache::open_at(&tile_path) {
            Ok(db) => Some(db),
            Err(error) => {
                errors.push(format!("video thumbnail cache: {error}"));
                None
            }
        }
    } else {
        None
    };
    let normalize_path = data_dir.join("audio_normalize.db");
    let normalize = if normalize_path.exists() {
        match AudioNormalizeDb::open_at(&normalize_path) {
            Ok(db) => Some(db),
            Err(error) => {
                errors.push(format!("video loudness cache: {error}"));
                None
            }
        }
    } else {
        None
    };
    let chapter_path = data_dir.join("video_chapter_thumbs.db");
    let chapters = if chapter_path.exists() {
        match VideoChapterThumbDb::open_at(&chapter_path) {
            Ok(db) => Some(db),
            Err(error) => {
                errors.push(format!("video chapter thumbnail cache: {error}"));
                None
            }
        }
    } else {
        None
    };
    errors.extend(invalidate_with(
        paths,
        &CatalogWork::capture(&data_dir.join("cache")),
        tile.as_ref(),
        normalize.as_ref(),
        chapters.as_ref(),
    ));
    errors
}

fn invalidate_with(
    paths: &[PathBuf],
    catalog: &CatalogWork,
    tile: Option<&TileThumbCache>,
    normalize: Option<&AudioNormalizeDb>,
    chapters: Option<&VideoChapterThumbDb>,
) -> Vec<String> {
    let mut errors = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        if !seen.insert(path.clone()) {
            continue;
        }
        if let Some(parent) = path.parent() {
            let result = catalog.open_existing_for_update(parent).and_then(|db| {
                if let Some(db) = db {
                    db.invalidate_video_file(path)?;
                }
                Ok(())
            });
            if let Err(error) = result {
                errors.push(format!("video catalog {}: {error}", path.display()));
            }
        }
        if let Some(tile) = tile
            && let Err(error) = tile.clear_for(path)
        {
            errors.push(format!("video thumbnail cache {}: {error}", path.display()));
        }
        if let Some(normalize) = normalize
            && let Err(error) = normalize.clear_for(path)
        {
            errors.push(format!("video loudness cache {}: {error}", path.display()));
        }
        if let Some(chapters) = chapters
            && let Err(error) = chapters.clear_for(path)
        {
            errors.push(format!(
                "video chapter thumbnail cache {}: {error}",
                path.display()
            ));
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successive_real_reorders_clear_exact_case_catalog_rows() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let book = temp.path().join("book");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir(&book).unwrap();
        let modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        for (name, bytes) in [
            ("0001_x.mp4", b"AAAA"),
            ("0002_x.mp4", b"BBBB"),
            ("0003_X.mp4", b"CCCC"),
        ] {
            let path = book.join(name);
            std::fs::write(&path, bytes).unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(modified))
                .unwrap();
        }
        let catalog = CatalogWork::capture(&data.join("cache"));
        let db = catalog.open(&book).unwrap();
        for (before, order, stale) in [
            (
                ["0001_x.mp4", "0002_x.mp4", "0003_X.mp4"],
                ["0001_x.mp4", "0003_X.mp4", "0002_x.mp4"],
                ["0002_x.mp4", "0002_X.mp4", "0003_x.mp4", "0003_X.mp4"],
            ),
            (
                ["0001_x.mp4", "0002_X.mp4", "0003_x.mp4"],
                ["0002_X.mp4", "0001_x.mp4", "0003_x.mp4"],
                ["0001_x.mp4", "0001_X.mp4", "0002_x.mp4", "0002_X.mp4"],
            ),
        ] {
            for name in before {
                let path = book.join(name);
                let (mtime, size) = crate::catalog::file_stamp(&std::fs::metadata(&path).unwrap());
                db.save(
                    name,
                    mtime,
                    size,
                    1,
                    1,
                    Some((1, 1)),
                    &std::fs::read(&path).unwrap(),
                    &crate::cover_identity::CoverIdentity::Unrotatable,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap();
                assert!(
                    db.set_video_meta(
                        &path,
                        name,
                        mtime,
                        size,
                        &crate::catalog::VideoMeta::Unreadable,
                        &std::sync::atomic::AtomicBool::new(false)
                    )
                    .unwrap()
                );
            }
            let result = crate::books::flush_reorder_at(
                &data,
                book.clone(),
                order.iter().map(|name| book.join(name)).collect(),
            )
            .unwrap();
            let crate::books::BookOpResult::Reordered { metadata, .. } = result else {
                panic!("expected reorder");
            };
            assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
            for name in stale {
                assert!(
                    db.load_one(name).unwrap().is_none(),
                    "stale thumbnail: {name}"
                );
                assert!(
                    db.get_video_meta(name, 1_700_000_000, 4).unwrap().is_none(),
                    "stale metadata: {name}"
                );
            }
        }
        for (name, bytes) in [
            ("0001_X.mp4", b"CCCC"),
            ("0002_x.mp4", b"AAAA"),
            ("0003_x.mp4", b"BBBB"),
        ] {
            let path = book.join(name);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            let metadata = std::fs::metadata(path).unwrap();
            assert_eq!(metadata.len(), 4);
            assert_eq!(metadata.modified().unwrap(), modified);
        }
        assert!(
            db.load_one("0003_x.mp4").unwrap().is_some(),
            "unchanged video retains its cache"
        );
    }

    #[test]
    fn legacy_thumbnail_only_catalog_is_invalidated_without_schema_migration() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("old.mp4");
        let db_path = crate::catalog::db_path_for(&dir.path().join("cache"), dir.path());
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (filename TEXT PRIMARY KEY);
             INSERT INTO thumbnails VALUES ('old.mp4'), ('sibling.mp4');",
        )
        .unwrap();
        assert!(invalidate_changed_video_paths(dir.path(), &[video]).is_empty());
        let remaining: Vec<String> = conn
            .prepare("SELECT filename FROM thumbnails")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(remaining, vec!["sibling.mp4"]);
        let table_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            table_count, 1,
            "invalidation must not migrate the legacy schema"
        );
        for name in [
            "video_tile_thumbs.db",
            "audio_normalize.db",
            "video_chapter_thumbs.db",
        ] {
            assert!(!dir.path().join(name).exists());
        }
    }

    #[test]
    fn norm_range_1377_invalidation_removes_range_rows() {
        use crate::video::normalize_types::{
            NormalizeMeasurement, NormalizeRange, NormalizeResult,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("changed.mp4");
        let sibling = dir.path().join("untouched.mp4");
        let db_path = dir.path().join("audio_normalize.db");
        let db = AudioNormalizeDb::open_at(&db_path).unwrap();
        let measured = NormalizeMeasurement {
            result: NormalizeResult {
                gain_db: 1.0,
                integrated_lufs: -15.0,
                true_peak_db: -1.0,
                target_lufs_milli: -14000,
            },
            range: Some(NormalizeRange {
                lra_lu: 10.0,
                audio_duration_secs: 70.0,
            }),
        };
        for source in [&path, &sibling] {
            std::fs::write(source, b"audio").unwrap();
            db.upsert(source, 0, &measured).unwrap();
        }
        assert!(invalidate_changed_video_paths(dir.path(), &[path.clone()]).is_empty());
        assert!(db.lookup(&path, -14000, 0, Some(0)).is_none());
        assert_eq!(
            db.lookup(&sibling, -14000, 0, Some(0)).unwrap().range,
            measured.range
        );
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM audio_normalize_range", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn equal_size_equal_mtime_real_file_swap_discards_old_and_new_path_caches() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("00001.mp4");
        let second = dir.path().join("00002.mp4");
        let unaffected = dir.path().join("00003.mp4");
        let modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        for (path, bytes) in [
            (&first, b"AAAA"),
            (&second, b"BBBB"),
            (&unaffected, b"CCCC"),
        ] {
            std::fs::write(path, bytes).unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(modified))
                .unwrap();
        }
        let catalog = CatalogWork::capture(&dir.path().join("cache"));
        let db = catalog.open(dir.path()).unwrap();
        let tile = TileThumbCache::open_at(&dir.path().join("video_tile_thumbs.db")).unwrap();
        let normalize = AudioNormalizeDb::open_at(&dir.path().join("audio_normalize.db")).unwrap();
        let chapters =
            VideoChapterThumbDb::open_at(&dir.path().join("video_chapter_thumbs.db")).unwrap();
        let result = crate::video::normalize_types::NormalizeResult {
            gain_db: 1.0,
            integrated_lufs: -15.0,
            true_peak_db: -1.0,
            target_lufs_milli: -14000,
        };
        for path in [&first, &second, &unaffected] {
            let meta = std::fs::metadata(path).unwrap();
            let (mtime, size) = crate::catalog::file_stamp(&meta);
            let name = path.file_name().unwrap().to_str().unwrap();
            db.save(
                name,
                mtime,
                size,
                1,
                1,
                Some((1, 1)),
                b"list thumbnail",
                &crate::cover_identity::CoverIdentity::Unrotatable,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
            db.save_page_dims(name, mtime, size, Some((1, 1)), None)
                .unwrap();
            assert!(
                db.set_media_tags(
                    path,
                    mtime,
                    size,
                    1,
                    &crate::catalog::MediaTagsCache {
                        readable: true,
                        payload: Some("old tags".into())
                    },
                    &std::sync::atomic::AtomicBool::new(false)
                )
                .unwrap()
            );
            assert!(
                db.set_video_meta(
                    path,
                    name,
                    mtime,
                    size,
                    &crate::catalog::VideoMeta::Unreadable,
                    &std::sync::atomic::AtomicBool::new(false)
                )
                .unwrap()
            );
            tile.store_webp(path, 320, 5000, mtime, 180, b"cached")
                .unwrap();
            tile.store_resume_webp(path, 320, 5000, mtime, 180, b"resume")
                .unwrap();
            tile.store_wave_chunk(path, 0, mtime, size, 100, 1, 0, b"wave")
                .unwrap();
            normalize
                .upsert(
                    path,
                    0,
                    &crate::video::normalize_types::NormalizeMeasurement::without_range(result),
                )
                .unwrap();
            chapters.set(path, 5.0, b"chapter").unwrap();
        }
        let tmp = dir.path().join("swap.tmp");
        std::fs::rename(&first, &tmp).unwrap();
        std::fs::rename(&second, &first).unwrap();
        std::fs::rename(&tmp, &second).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"BBBB");
        assert_eq!(std::fs::read(&second).unwrap(), b"AAAA");
        // All metadata keys still match: the old cache really would be reused.
        for path in [&first, &second] {
            let meta = std::fs::metadata(path).unwrap();
            assert_eq!(meta.modified().unwrap(), modified);
            assert_eq!(meta.len(), 4);
            assert!(tile.lookup_webp(path, 5000, 1_700_000_000, 320).is_some());
            assert!(normalize.lookup(path, -14000, 0, Some(0)).is_some());
            assert_eq!(chapters.list(path).len(), 1);
        }
        assert!(
            invalidate_changed_video_paths(dir.path(), &[first.clone(), second.clone()]).is_empty()
        );
        for (path, retained) in [(&first, false), (&second, false), (&unaffected, true)] {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert_eq!(db.load_one(name).unwrap().is_some(), retained);
            assert_eq!(db.load_source_dims().unwrap().contains_key(name), retained);
            assert_eq!(
                db.get_media_tags(path, 1_700_000_000, 4, 1)
                    .unwrap()
                    .is_some(),
                retained
            );
            assert_eq!(
                db.get_video_meta(name, 1_700_000_000, 4).unwrap().is_some(),
                retained
            );
            assert_eq!(
                tile.lookup_webp(path, 5000, 1_700_000_000, 320).is_some(),
                retained
            );
            assert_eq!(
                tile.lookup_resume_webp(path, 1_700_000_000, 320).is_some(),
                retained
            );
            assert_eq!(
                !tile
                    .lookup_wave_chunks(path, 0, Some(0), 1_700_000_000, 4, 100, 1)
                    .is_empty(),
                retained
            );
            assert_eq!(
                normalize.lookup(path, -14000, 0, Some(0)).is_some(),
                retained
            );
            assert_eq!(!chapters.list(path).is_empty(), retained);
        }
    }
}
