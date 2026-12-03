//! Everything sidecars prepared on the shared Search worker. UI capture and
//! freshness checks only clone initialized resources or read publication stamps.

use crate::app::ConvertedArchiveSourceState;
use crate::folder_thumb_pins::{FolderPin, FolderPinMutationStamp, FolderThumbPinDb};
use crate::grid_item::GridItem;
use crate::page_edit_write_epoch::{EditWriteEpoch, WriteStamp};
use crate::tags_db::{TAG_WRITES, TagsDb};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Search-owned thumbnail memory and optional persistence, captured for each view request.
#[derive(Clone)]
pub(crate) struct FolderThumbnailResources {
    pub(crate) cache: Arc<std::sync::RwLock<HashMap<String, crate::catalog::CacheEntry>>>,
    pub(crate) catalog: Option<Arc<crate::catalog::CatalogDb>>,
    pub(crate) catalog_work: crate::catalog::CatalogWork,
    pub(crate) sort: crate::settings::SortOrder,
    pub(crate) depth: u32,
    pub(crate) layout: crate::settings::FolderThumbLayout,
}

impl FolderThumbnailResources {
    pub(crate) fn identity(
        &self,
    ) -> (
        usize,
        Option<usize>,
        crate::settings::SortOrder,
        u32,
        crate::settings::FolderThumbLayout,
    ) {
        (
            Arc::as_ptr(&self.cache) as usize,
            self.catalog
                .as_ref()
                .map(|catalog| Arc::as_ptr(catalog) as usize),
            self.sort,
            self.depth,
            self.layout,
        )
    }

    fn is_admitted(&self) -> bool {
        self.catalog_work
            .access()
            .is_admitted(self.catalog_work.identity().1)
            && self
                .catalog
                .as_ref()
                .is_none_or(|catalog| !catalog.is_retired())
    }
}

#[derive(Clone, Default)]
pub(crate) struct SearchMetadataResources {
    pub(crate) thumbnail_owner: super::super::SearchThumbnailOwner,
    pub(crate) archive_cache_db: Option<Arc<crate::archive_cache::ArchiveCacheDb>>,
    pub(crate) pin_db: Option<Arc<FolderThumbPinDb>>,
    pub(crate) tags_db_path: Option<PathBuf>,
    pub(crate) video_pins: Option<crate::video_pins::VideoPinReadSource>,
}

pub(crate) enum SearchMetadataInstall {
    /// Preserve the Metadata search producer's existing install helpers.
    Existing,
    Prepared(EverythingMetadata),
}

pub(crate) struct EverythingMetadata {
    pub(crate) pins: HashMap<String, FolderPin>,
    pub(crate) converted: crate::app::ConvertedArchiveSources,
    pub(crate) tags: HashMap<String, Vec<String>>,
    pub(crate) video_pin_blobs: Arc<HashMap<PathBuf, Vec<u8>>>,
    pub(crate) tag_stamp: WriteStamp,
    pin_stamp: Option<FolderPinMutationStamp>,
    tags_db_path: Option<PathBuf>,
    video_pin_stamp: Option<crate::video_pins::VideoPinMutationStamp>,
    thumbnail_owner: super::super::SearchThumbnailOwner,
}

impl SearchMetadataInstall {
    /// A stale ordinary write asks the caller to prepare again before adoption.
    /// This method does no SQLite, filesystem, or archive work on the UI thread.
    pub(crate) fn is_current(&self, resources: &SearchMetadataResources) -> bool {
        match self {
            Self::Existing => true,
            Self::Prepared(prepared) => prepared.is_current(resources),
        }
    }
}

impl EverythingMetadata {
    pub(crate) fn is_current(&self, resources: &SearchMetadataResources) -> bool {
        self.tags_db_path == resources.tags_db_path
            && self.thumbnail_owner.is_current(&resources.thumbnail_owner)
            && self.pin_stamp == resources.pin_db.as_ref().map(|db| db.mutation_stamp())
            && TAG_WRITES.accepts(self.tag_stamp)
            && self.video_pin_stamp
                == resources
                    .video_pins
                    .as_ref()
                    .map(|source| source.mutation_stamp())
    }
}

/// Worker-only. Never create/migrate a DB, inspect an archive, or discover a
/// default profile path. Cancellation remains owned by the surrounding worker.
pub(crate) fn prepare(
    items: &[GridItem],
    metas: &[Option<(i64, i64)>],
    resources: &SearchMetadataResources,
    folder_thumbnails: Option<&FolderThumbnailResources>,
    cancel: &AtomicBool,
    visibility: &crate::file_type_visibility::FileTypeVisibility,
) -> Result<SearchMetadataInstall, String> {
    if items.len() != metas.len() {
        return Err("検索結果のメタデータ件数が一致しません。".to_owned());
    }
    // A fresh table acknowledges only changes preceding its source work.
    // Changes while preparing remain visible to adoption's ordinary catch-up.
    let mut converted = crate::app::ConvertedArchiveSources::new(
        resources
            .archive_cache_db
            .as_ref()
            .map_or(0, |db| db.revision()),
    );
    #[cfg(test)]
    tests::before_source_work();
    let mut tag_stamp = TAG_WRITES.sample();
    let pin_stamp = resources.pin_db.as_ref().map(|db| db.mutation_stamp());
    let video_pin_stamp = resources
        .video_pins
        .as_ref()
        .map(|source| source.mutation_stamp());
    let video_paths = items
        .iter()
        .filter_map(|item| match item {
            GridItem::Video(path) => Some(path),
            _ => None,
        })
        .collect::<Vec<_>>();
    let pins = resources.pin_db.as_ref().map_or_else(HashMap::new, |db| {
        db.lookup_many(items.iter().filter_map(GridItem::container_path))
    });
    let video_db = if !video_paths.is_empty() || !pins.is_empty() {
        resources
            .video_pins
            .as_ref()
            .map(|source| {
                crate::video_pins::VideoPinDb::open_readonly(&source.path)
                    .map_err(|_| "検索結果の動画ピンを読み取れませんでした。".to_owned())
            })
            .transpose()?
    } else {
        None
    };
    let video_pin_blobs = video_db
        .as_ref()
        .map_or_else(HashMap::new, |db| db.lookup_webps_many(video_paths));
    if let Some(owner) = folder_thumbnails {
        let seeds = crate::app::smart_folder::prepare_video_folder_pin_seeds(
            items,
            &pins,
            resources.pin_db.as_deref(),
            owner.sort,
            owner.depth,
            video_db.as_ref(),
            cancel,
        );
        let mut deletes = Vec::new();
        let mut entries = Vec::new();
        for (seed, webp) in seeds {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let cache_key = crate::thumb_loader::representative_cache_key_for_policy(
                &seed.cache_key,
                visibility,
            );
            if let Some(webp) =
                webp.filter(|bytes| crate::catalog::decode_thumb_dims(bytes).is_some())
            {
                entries.push((
                    cache_key,
                    crate::catalog::CacheEntry {
                        auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                        cover: crate::cover_identity::CoverIdentity::Page(
                            crate::adjustment_db::normalize_path(&seed.video_path),
                        ),
                        mtime: seed.mtime,
                        file_size: seed.file_size,
                        jpeg_data: webp,
                        source_dims: None,
                        layout_dims: None,
                        folder_provenance: Some(crate::catalog::FolderThumbProvenance::Seeded),
                        selection_proof: None,
                    },
                ));
            } else {
                deletes.push(cache_key);
            }
        }
        // Cache-only publication to the captured thumbnail owner, on this worker.
        // Never reset a sibling's rows, generation, queues or cancellation token.
        if (!entries.is_empty() || !deletes.is_empty())
            && !cancel.load(Ordering::Relaxed)
            && owner.is_admitted()
            && pin_stamp == resources.pin_db.as_ref().map(|db| db.mutation_stamp())
            && video_pin_stamp
                == resources
                    .video_pins
                    .as_ref()
                    .map(|source| source.mutation_stamp())
        {
            let publish_memory = match owner.catalog.as_ref() {
                Some(catalog) => {
                    match catalog.commit_pin_materializations(&deletes, &entries, cancel) {
                        Ok(committed) => committed,
                        Err(error) => {
                            catalog.record_cache_error(format!("search folder pin seed: {error}"));
                            crate::logger::log(format!(
                                "search: folder pin seed catalog write failed: {error}"
                            ));
                            owner.is_admitted()
                        }
                    }
                }
                None => true,
            };
            if publish_memory
                && !cancel.load(Ordering::Relaxed)
                && owner.is_admitted()
                && pin_stamp == resources.pin_db.as_ref().map(|db| db.mutation_stamp())
                && video_pin_stamp
                    == resources
                        .video_pins
                        .as_ref()
                        .map(|source| source.mutation_stamp())
                && let Ok(mut cache) = owner.cache.write()
            {
                for key in deletes {
                    cache.remove(&key);
                }
                cache.extend(entries);
            }
        }
    }
    for (item, meta) in items.iter().zip(metas) {
        if let GridItem::ConvertibleArchive { path, .. } = item {
            let state = if meta.is_some() {
                ConvertedArchiveSourceState::Pending
            } else {
                ConvertedArchiveSourceState::Unavailable {
                    logical_source: None,
                }
            };
            converted
                .entry(crate::path_key::normalize_keep_drive(path))
                .and_modify(|current| {
                    if matches!(state, ConvertedArchiveSourceState::Pending) {
                        *current = ConvertedArchiveSourceState::Pending;
                    }
                })
                .or_insert(state);
        }
    }
    let mut keys = items
        .iter()
        .filter_map(crate::app::tag_item_path)
        .map(crate::tags_db::item_key_for_path)
        .collect::<Vec<_>>();
    keys.sort_unstable();
    keys.dedup();
    let mut tags = if let Some(path) = &resources.tags_db_path {
        let db = TagsDb::open_readonly(path)
            .map_err(|_| "検索結果のタグを読み取れませんでした。".to_owned())?;
        db.get_many_display_tags(&keys)
    } else {
        HashMap::new()
    };
    // An explicit empty value means this row was prepared, not lazily unread.
    for key in keys {
        tags.entry(key).or_default();
    }
    let after = TAG_WRITES.sample();
    if !EditWriteEpoch::read_is_stable(tag_stamp, after) {
        // Keep a permanently invalid immutable reply when a write overlapped.
        // The caller's ordinary freshness branch retries; no recovery state here.
        tag_stamp.active_writers = 1;
    }
    Ok(SearchMetadataInstall::Prepared(EverythingMetadata {
        pins,
        converted,
        tags,
        video_pin_blobs: Arc::new(video_pin_blobs),
        tag_stamp,
        pin_stamp,
        tags_db_path: resources.tags_db_path.clone(),
        video_pin_stamp,
        thumbnail_owner: resources.thumbnail_owner.clone(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive_converter::ArchiveFormat;
    use crate::folder_thumb_pins::FolderPinSource;
    use crate::page_edit_write_epoch::TestEpochScope;

    thread_local! {
        static BEFORE_SOURCE_WORK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
            const { std::cell::RefCell::new(None) };
    }

    pub(super) fn before_source_work() {
        let callback = BEFORE_SOURCE_WORK.with(|slot| slot.borrow_mut().take());
        if let Some(callback) = callback {
            callback();
        }
    }

    fn prepare(
        items: &[GridItem],
        metas: &[Option<(i64, i64)>],
        resources: &SearchMetadataResources,
    ) -> Result<SearchMetadataInstall, String> {
        super::prepare(
            items,
            metas,
            resources,
            resources.thumbnail_owner.folder_resources(),
            &AtomicBool::new(false),
            &Default::default(),
        )
    }

    fn unpack(install: SearchMetadataInstall) -> EverythingMetadata {
        match install {
            SearchMetadataInstall::Prepared(metadata) => metadata,
            SearchMetadataInstall::Existing => panic!("Everything metadata must be prepared"),
        }
    }

    fn record_converted_source(
        db: &crate::archive_cache::ArchiveCacheDb,
        source: &std::path::Path,
    ) {
        db.record(
            source,
            1,
            2,
            ArchiveFormat::Rar,
            &source.with_extension("zip"),
            3,
            1,
            false,
        )
        .unwrap();
    }

    #[test]
    fn converted_source_fresh_everything_revision_skips_preexisting_history_on_adoption() {
        let _epochs = TestEpochScope::fresh();
        let data = crate::data_dir::TestDataDirGuard::new();
        let db = Arc::new(crate::archive_cache::ArchiveCacheDb::open().unwrap());
        let pending = data.path().join("pending.rar");
        let unavailable = data.path().join("unavailable.rar");
        for source in [&pending, &unavailable, &data.path().join("unrelated.rar")] {
            record_converted_source(&db, source);
        }
        let prepared_at = db.revision();
        assert!(prepared_at > 0);
        let resources = SearchMetadataResources {
            archive_cache_db: Some(Arc::clone(&db)),
            ..Default::default()
        };
        let items = [
            GridItem::ConvertibleArchive {
                path: pending.clone(),
                format: ArchiveFormat::Rar,
            },
            GridItem::ConvertibleArchive {
                path: unavailable.clone(),
                format: ArchiveFormat::Rar,
            },
        ];
        let mut payload = unpack(prepare(&items, &[Some((1, 2)), None], &resources).unwrap());
        let pending_key = crate::path_key::normalize_keep_drive(&pending);
        let unavailable_key = crate::path_key::normalize_keep_drive(&unavailable);
        let states_before = (*payload.converted).clone();
        assert_eq!(
            states_before[&pending_key],
            ConvertedArchiveSourceState::Pending
        );
        assert_eq!(
            states_before[&unavailable_key],
            ConvertedArchiveSourceState::Unavailable {
                logical_source: None,
            }
        );
        // Adoption must not replay history which predates this new source table:
        // doing so would turn the deliberately unavailable row into Pending.
        assert!(!payload.converted.catch_up(Some(&db)));
        assert_eq!(payload.converted.synced_revision(), prepared_at);
        assert_eq!(*payload.converted, states_before);
    }

    #[test]
    fn converted_source_fresh_everything_revision_leaves_during_prepare_changes_for_catch_up() {
        let _epochs = TestEpochScope::fresh();
        let data = crate::data_dir::TestDataDirGuard::new();
        let db = Arc::new(crate::archive_cache::ArchiveCacheDb::open().unwrap());
        record_converted_source(&db, &data.path().join("earlier.rar"));
        let source = data.path().join("newly-converted.rar");
        let resources = SearchMetadataResources {
            archive_cache_db: Some(Arc::clone(&db)),
            ..Default::default()
        };
        let items = [GridItem::ConvertibleArchive {
            path: source.clone(),
            format: ArchiveFormat::Rar,
        }];
        let prepared_at = db.revision();
        let changed_db = Arc::clone(&db);
        let changed_source = source.clone();
        BEFORE_SOURCE_WORK.with(|slot| {
            assert!(
                slot.borrow_mut()
                    .replace(Box::new(move || {
                        record_converted_source(&changed_db, &changed_source);
                    }))
                    .is_none()
            );
        });
        let mut payload = unpack(prepare(&items, &[None], &resources).unwrap());
        assert!(db.revision() > prepared_at);
        assert_eq!(payload.converted.synced_revision(), prepared_at);
        assert!(payload.converted.catch_up(Some(&db)));
        assert_eq!(payload.converted.synced_revision(), db.revision());
        assert_eq!(
            payload.converted[&crate::path_key::normalize_keep_drive(&source)],
            ConvertedArchiveSourceState::Pending
        );
        assert!(!payload.converted.catch_up(Some(&db)));
    }

    #[test]
    fn video_pin_payload_uses_readonly_worker_connection_and_rejects_changed_source() {
        let _epochs = TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pins.db");
        let db = crate::video_pins::VideoPinDb::open_at(&path).unwrap();
        let video = temp.path().join("movie.mp4");
        db.set_pin(&video, 1.0, &[1, 2, 3]).unwrap();
        let resources = SearchMetadataResources {
            video_pins: db.read_source(),
            ..Default::default()
        };
        let items = [GridItem::Video(video.clone())];
        let payload = unpack(prepare(&items, &[Some((0, 1))], &resources).unwrap());
        assert_eq!(payload.video_pin_blobs[&video], [1, 2, 3]);
        assert_eq!(db.bulk_lookup_calls_for_test(), 0);
        assert!(payload.is_current(&resources));
        db.set_pin(&video, 2.0, &[4, 5]).unwrap();
        assert!(!payload.is_current(&resources));
        let updated = unpack(prepare(&items, &[Some((0, 1))], &resources).unwrap());
        assert_eq!(updated.video_pin_blobs[&video], [4, 5]);
        assert!(updated.is_current(&resources));
        let replacement = crate::video_pins::VideoPinDb::open_at(&path).unwrap();
        assert!(!updated.is_current(&SearchMetadataResources {
            video_pins: replacement.read_source(),
            ..Default::default()
        }));
        db.remove(&video).unwrap();
        assert!(!updated.is_current(&resources));
        let removed = unpack(prepare(&items, &[Some((0, 1))], &resources).unwrap());
        assert!(removed.video_pin_blobs.is_empty());
        assert!(removed.is_current(&resources));
        assert!(
            unpack(prepare(&items, &[Some((0, 1))], &Default::default()).unwrap())
                .video_pin_blobs
                .is_empty()
        );
    }

    #[test]
    fn prepared_without_initialized_resources_is_pure_and_registers_real_stamps_only() {
        let _epochs = TestEpochScope::fresh();
        let resources = SearchMetadataResources::default();
        let items = vec![
            GridItem::Image("C:/missing/image.jpg".into()),
            GridItem::ConvertibleArchive {
                path: "C:/missing/real.rar".into(),
                format: ArchiveFormat::Rar,
            },
            GridItem::ConvertibleArchive {
                path: "C:/missing/unknown.rar".into(),
                format: ArchiveFormat::Rar,
            },
        ];
        let payload =
            unpack(prepare(&items, &[Some((0, 7)), Some((0, 8)), None], &resources).unwrap());
        assert!(payload.is_current(&resources));
        assert!(payload.pins.is_empty());
        assert_eq!(payload.tags.len(), 3);
        assert!(payload.tags.values().all(Vec::is_empty));
        assert_eq!(
            payload.converted[&crate::path_key::normalize_keep_drive(std::path::Path::new(
                "C:/missing/real.rar"
            ))],
            ConvertedArchiveSourceState::Pending
        );
        assert_eq!(
            payload.converted[&crate::path_key::normalize_keep_drive(std::path::Path::new(
                "C:/missing/unknown.rar"
            ))],
            ConvertedArchiveSourceState::Unavailable {
                logical_source: None
            }
        );
        assert!(prepare(&items, &[], &resources).is_err());
    }

    #[test]
    fn worker_reads_only_supplied_initialized_stores_and_tracks_edits() {
        let _epochs = TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let pin_db = Arc::new(FolderThumbPinDb::open_at(&temp.path().join("pins.db")).unwrap());
        let tag_path = temp.path().join("tags.db");
        let mut tag_db = TagsDb::open_at(&tag_path).unwrap();
        let zip = PathBuf::from("C:/books/book.zip");
        let image = PathBuf::from("C:/images/photo.jpg");
        let pin = FolderPinSource::ZipEntry {
            zip_rel: String::new(),
            entry: "cover.jpg".to_owned(),
        };
        pin_db.set(&zip, &pin).unwrap();
        let key = crate::tags_db::item_key_for_path(&image);
        tag_db
            .set_item_tags(&key, ["日本語"], crate::tags_db::source::EDIT)
            .unwrap();
        let resources = SearchMetadataResources {
            pin_db: Some(Arc::clone(&pin_db)),
            tags_db_path: Some(tag_path.clone()),
            ..Default::default()
        };
        let items = [GridItem::ZipFile(zip.clone()), GridItem::Image(image)];
        let payload = unpack(prepare(&items, &[Some((0, 1)); 2], &resources).unwrap());
        assert!(payload.is_current(&resources));
        assert_eq!(payload.pins.len(), 1);
        assert_eq!(
            payload.pins[&crate::path_key::normalize_keep_drive(&zip)].source,
            pin
        );
        assert_eq!(
            payload.pins[&crate::path_key::normalize_keep_drive(&zip)].cover_crop,
            None
        );
        assert_eq!(payload.tags[&key], vec!["#日本語"]);
        assert_eq!(payload.tags.len(), 2);
        tag_db
            .set_item_tags(&key, ["changed"], crate::tags_db::source::EDIT)
            .unwrap();
        assert!(!payload.is_current(&resources));
        let refreshed = unpack(prepare(&items, &[Some((0, 1)); 2], &resources).unwrap());
        assert!(refreshed.is_current(&resources));
        pin_db.remove(&zip).unwrap();
        assert!(!refreshed.is_current(&resources));
        let final_payload = unpack(prepare(&items, &[Some((0, 1)); 2], &resources).unwrap());
        assert!(final_payload.pins.is_empty());
        let replacement = SearchMetadataResources {
            pin_db: Some(Arc::new(
                FolderThumbPinDb::open_at(&temp.path().join("other-pins.db")).unwrap(),
            )),
            tags_db_path: Some(tag_path),
            ..Default::default()
        };
        assert!(!final_payload.is_current(&replacement));
    }

    #[test]
    fn missing_or_uninitialized_tag_store_is_never_created_or_migrated() {
        let _epochs = TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("does-not-exist/tags.db");
        let resources = SearchMetadataResources {
            pin_db: None,
            tags_db_path: Some(missing.clone()),
            ..Default::default()
        };
        let items = [GridItem::Image("C:/photo.jpg".into())];
        assert!(prepare(&items, &[Some((0, 1))], &resources).is_err());
        assert!(!missing.exists());
        assert!(!missing.parent().unwrap().exists());
        let empty = temp.path().join("empty.db");
        let conn = rusqlite::Connection::open(&empty).unwrap();
        let resources = SearchMetadataResources {
            pin_db: None,
            tags_db_path: Some(empty),
            ..Default::default()
        };
        let _ = prepare(&items, &[Some((0, 1))], &resources);
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn in_flight_tag_write_rejects_payload_even_after_writer_finishes() {
        let _epochs = TestEpochScope::fresh();
        let resources = SearchMetadataResources::default();
        let writer = TAG_WRITES.begin();
        let payload = unpack(prepare(&[], &[], &resources).unwrap());
        assert!(!payload.is_current(&resources));
        drop(writer);
        assert!(!payload.is_current(&resources));
        assert!(
            prepare(&[], &[], &resources)
                .unwrap()
                .is_current(&resources)
        );
        assert!(SearchMetadataInstall::Existing.is_current(&resources));
    }
}
