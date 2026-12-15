//! Book tiles keep unrotated pixels and obtain their source page angle at draw time.

use super::{App, GridItem, ThumbnailState};
use crate::cover_source_scope::LoadedCoverIdentity;
use crate::rotation_db::Rotation;

impl App {
    pub(super) fn composite_rotation_is_current(
        &self,
        snapshot: Option<&crate::catalog::CompositeRotationSnapshot>,
    ) -> bool {
        composite_rotation_snapshot_is_current(
            snapshot,
            &self.settings.book_root,
            &self.rotation_page_keys,
        )
    }

    /// A retained list skips worker adoption. Recheck old materials once when that list
    /// becomes live, using the same predicate and reload path as a rotation change.
    /// Synchronous reuse of the current live list must not call this restore boundary.
    pub(crate) fn reconcile_restored_cover_thumbnails(&mut self) -> bool {
        let matching = self
            .items
            .iter()
            .zip(&self.thumbnails)
            .enumerate()
            .filter_map(|(idx, (item, thumbnail))| {
                (self.converted_thumbnail_is_stale(thumbnail)
                    || cover_thumbnail_needs_rotation_reload(
                        item,
                        thumbnail,
                        &self.settings.book_root,
                        &self.rotation_page_keys,
                    )
                    || matches!(thumbnail, ThumbnailState::Loaded {
                        auto_material: crate::cover_auto_material::AutoMaterial::Automatic(_),
                        cover_cache_stamp, ..
                    } if !self.cover_rotation_cache.is_current(cover_cache_stamp)))
                .then_some(idx)
            })
            .collect::<Vec<_>>();
        let changed = !matching.is_empty();
        let rotation_stale = matching
            .iter()
            .copied()
            .filter(|&idx| {
                let thumbnail = &self.thumbnails[idx];
                legacy_book_cover_needs_reload(
                    &self.items[idx],
                    thumbnail,
                    &self.rotation_page_keys,
                ) || matches!(thumbnail, ThumbnailState::Loaded {
                    auto_material: crate::cover_auto_material::AutoMaterial::Automatic(_),
                    cover_cache_stamp, ..
                } if !self.cover_rotation_cache.is_current(cover_cache_stamp))
            })
            .collect::<Vec<_>>();
        self.remove_stale_automatic_cover_memory(&rotation_stale);
        for idx in matching {
            self.evict_thumbnail_for_reload(idx);
        }
        if changed {
            self.rebuild_auto_aspect_samples_from_loaded();
            self.auto_aspect.streak = None;
            self.auto_aspect.cached_sample_gate = None;
        }
        changed
    }

    /// Ordinary page tiles retain their existing cache/DB lookup semantics.
    pub(crate) fn grid_tile_rotation(&mut self, idx: usize) -> Rotation {
        if self.items.get(idx).is_some_and(|item| {
            matches!(
                item,
                GridItem::Image(_)
                    | GridItem::ZipImage { .. }
                    | GridItem::PdfPage { .. }
                    | GridItem::Video(_)
            )
        }) {
            self.get_rotation(idx)
        } else {
            self.grid_tile_rotation_memory(idx)
        }
    }

    /// Hover and cover drawing never read the DB or resolve the configured books root.
    pub(crate) fn grid_tile_rotation_memory(&self, idx: usize) -> Rotation {
        let Some(item) = self.items.get(idx) else {
            return Rotation::None;
        };
        let key = match item {
            GridItem::Image(_)
            | GridItem::ZipImage { .. }
            | GridItem::PdfPage { .. }
            | GridItem::Video(_) => self.rotation_key_for_idx(idx),
            GridItem::Stack { representative, .. } => {
                Some(crate::adjustment_db::normalize_path(representative))
            }
            GridItem::SearchContainer {
                representative: Some(rep),
                ..
            } => Some(match (&rep.zip_entry, rep.pdf_page) {
                (Some(entry), _) => crate::adjustment_db::zip_entry_key(&rep.path, entry),
                (None, Some(page)) => crate::edit_source::page_key_for_pdf(&rep.path, page),
                (None, None) => crate::adjustment_db::normalize_path(&rep.path),
            }),
            GridItem::Folder(_)
            | GridItem::ZipFile(_)
            | GridItem::PdfFile(_)
            | GridItem::ConvertibleArchive { .. }
            | GridItem::ZipDir { .. } => match self.thumbnails.get(idx) {
                Some(ThumbnailState::Loaded {
                    cover: LoadedCoverIdentity::Page(key),
                    ..
                }) => Some(key.clone()),
                _ => None,
            },
            _ => None,
        };
        key.as_deref()
            .map(|key| self.rotation_for_page_key(key))
            .unwrap_or_default()
    }
}

fn composite_rotation_snapshot_is_current(
    snapshot: Option<&crate::catalog::CompositeRotationSnapshot>,
    book_root_setting: &Option<std::path::PathBuf>,
    rotations: &std::collections::BTreeMap<String, Rotation>,
) -> bool {
    snapshot.is_none_or(|snapshot| {
        crate::catalog::composite_rotations_current(snapshot, book_root_setting, |key| {
            Some(rotations.get(key).copied().unwrap_or_default().degrees())
        })
    })
}

/// The same material validity boundary applies to mounted and parked owners.
/// No caller resolves a default books directory or reads the rotation DB here.
pub(super) fn cover_thumbnail_needs_rotation_reload(
    item: &GridItem,
    thumbnail: &ThumbnailState,
    book_root_setting: &Option<std::path::PathBuf>,
    rotations: &std::collections::BTreeMap<String, Rotation>,
) -> bool {
    legacy_book_cover_needs_reload(item, thumbnail, rotations)
        || matches!(thumbnail, ThumbnailState::Loaded { composite_rotation, .. }
            if !composite_rotation_snapshot_is_current(composite_rotation.as_ref(), book_root_setting, rotations))
}

pub(super) fn legacy_book_cover_needs_reload(
    item: &GridItem,
    thumbnail: &ThumbnailState,
    owner: &std::collections::BTreeMap<String, Rotation>,
) -> bool {
    matches!(
        item,
        GridItem::Folder(_)
            | GridItem::ZipFile(_)
            | GridItem::PdfFile(_)
            | GridItem::ConvertibleArchive { .. }
            | GridItem::ZipDir { .. }
    ) && matches!(thumbnail, ThumbnailState::Loaded {
            cover: LoadedCoverIdentity::Legacy { scope: Some(scope) }, ..
        } if scope.has_rotation(owner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cover_source_scope::CoverSourceScope;
    use std::path::PathBuf;

    fn grid_snapshot(
        key: &str,
        angle: i32,
        book_root_setting: Option<PathBuf>,
    ) -> crate::catalog::CompositeRotationSnapshot {
        crate::catalog::CompositeRotationSnapshot {
            book_root_setting,
            slots: vec![crate::catalog::CompositeSlotRotation {
                key: Some(key.into()),
                angle,
            }],
        }
    }

    fn grid_result(
        req: &crate::thumb_loader::LoadRequest,
        key: &str,
        angle: i32,
        source: bool,
    ) -> crate::thumb_loader::ThumbMsg {
        let mut result = legacy_result(req)
            .with_cover(crate::cover_identity::CoverIdentity::Unrotatable)
            .with_composite_rotation(Some(grid_snapshot(key, angle, req.books_root.clone())));
        if source {
            if let crate::thumb_loader::ThumbMsgPayload::Pixels(pixels) = &mut result.payload {
                pixels.origin = crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
                    evaluated_display_px: 64,
                };
            }
            result.source_pixels()
        } else {
            result
        }
    }

    fn finalize_grid(req: &crate::thumb_loader::LoadRequest) -> crate::thumb_loader::ThumbMsg {
        crate::thumb_loader::ThumbMsg {
            idx: req.idx,
            request_id: req.request_id,
            items_gen: req.items_gen,
            input_seq: req.input_seq,
            payload: crate::thumb_loader::ThumbMsgPayload::Finalized,
        }
    }

    #[test]
    fn folder_grid_adoption_rejects_stale_source_and_cpu_queue_without_releasing_save() {
        for cpu_queue in [false, true] {
            let mut app = super::super::setup_app_for_test();
            let ctx = egui::Context::default();
            prepare_adoption(&mut app);
            let req = begin_adoption_request(
                &mut app,
                Some(CoverSourceScope::folder(std::path::Path::new("c:/images"))),
                false,
            );
            let result = grid_result(&req, "c:/images/page.png", 0, true);
            assert!(
                app.composite_rotation_is_current(
                    result.pixels().unwrap().composite_rotation.as_ref()
                ),
                "the original result must match before rotation (cpu_queue={cpu_queue})"
            );
            if cpu_queue {
                app.queue_thumbnail_for_test(result);
            } else {
                app.tx.send(result).unwrap();
            }
            app.update_rotation_page_owner([("c:/images/page.png".into(), Rotation::Cw90)]);
            app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
            assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
            assert_eq!(
                app.requested.id(0),
                Some(req.request_id),
                "discard does not finish saving"
            );
            app.tx.send(finalize_grid(&req)).unwrap();
            app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
            assert_eq!(app.requested.id(0), None);
            let fresh = begin_adoption_request(
                &mut app,
                Some(CoverSourceScope::folder(std::path::Path::new("c:/images"))),
                false,
            );
            let fresh_result = grid_result(&fresh, "c:/images/page.png", 90, true);
            assert!(
                app.composite_rotation_is_current(
                    fresh_result.pixels().unwrap().composite_rotation.as_ref()
                ),
                "the replacement must match the current rotation and books root (cpu_queue={cpu_queue})"
            );
            app.tx.send(fresh_result).unwrap();
            app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
            assert!(
                matches!(&app.thumbnails[0], ThumbnailState::Loaded { composite_rotation: Some(snapshot), .. }
                if snapshot.slots[0].angle == 90),
                "the matching replacement must be adopted (cpu_queue={cpu_queue})"
            );
            assert_eq!(app.requested.id(0), Some(fresh.request_id));
            app.tx.send(finalize_grid(&fresh)).unwrap();
            app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
            assert_eq!(app.requested.id(0), None);
        }
    }

    #[test]
    fn folder_grid_adoption_rejects_stale_cache_and_books_root_settings() {
        for change_root in [false, true] {
            let mut app = super::super::setup_app_for_test();
            let ctx = egui::Context::default();
            prepare_adoption(&mut app);
            let req = begin_adoption_request(&mut app, None, false);
            app.queue_thumbnail_for_test(grid_result(&req, "c:/page.png", 0, false));
            if change_root {
                app.settings.book_root = Some("c:/new-books".into());
            } else {
                app.update_rotation_page_owner([("c:/page.png".into(), Rotation::Cw270)]);
            }
            app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
            assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
            assert_eq!(
                app.requested.id(0),
                None,
                "cache pixels are the worker terminal"
            );
        }
    }

    #[test]
    fn folder_grid_late_old_generation_does_not_release_replacement_request() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        prepare_adoption(&mut app);
        let old = begin_adoption_request(&mut app, None, false);
        app.requested.clear();
        app.items_generation += 1;
        let current = begin_adoption_request(&mut app, None, false);
        app.tx
            .send(grid_result(&old, "c:/page.png", 0, false))
            .unwrap();
        app.tx.send(finalize_grid(&old)).unwrap();
        app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
        assert_eq!(app.requested.id(0), Some(current.request_id));
        assert!(matches!(app.thumbnails[0], ThumbnailState::Pending));
    }

    #[test]
    fn folder_grid_restore_and_rotation_change_reload_only_changed_composites() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        app.settings.book_root = None;
        app.items = vec![
            GridItem::Folder("c:/one".into()),
            GridItem::Folder("c:/two".into()),
        ];
        app.thumbnails = ["c:/one/page.png", "c:/two/page.png"]
            .map(|key| {
                let mut state = loaded(&ctx, LoadedCoverIdentity::Unrotatable);
                if let ThumbnailState::Loaded {
                    composite_rotation, ..
                } = &mut state
                {
                    *composite_rotation = Some(grid_snapshot(key, 0, None));
                }
                state
            })
            .into();
        let retained = app.thumbnails.clone();
        assert!(!app.reconcile_restored_cover_thumbnails());
        app.update_rotation_page_owner([("c:/one/page.png".into(), Rotation::Cw90)]);
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        assert!(matches!(app.thumbnails[1], ThumbnailState::Loaded { .. }));
        // Smart/snapshot restoration returns the retained Loaded values to this
        // same reconciliation boundary after installing the destination state.
        app.thumbnails = retained;
        assert!(app.reconcile_restored_cover_thumbnails());
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        assert!(matches!(app.thumbnails[1], ThumbnailState::Loaded { .. }));
        app.settings.book_root = Some("c:/different-books".into());
        assert!(app.reconcile_restored_cover_thumbnails());
        assert!(matches!(app.thumbnails[1], ThumbnailState::Evicted));
    }

    #[test]
    fn folder_grid_source_and_cache_logical_dims_upgrade_then_converge_at_evaluated_target() {
        use std::sync::{Arc, Condvar, Mutex, atomic::Ordering};
        for cached in [false, true] {
            let mut app = super::super::setup_app_for_test();
            let ctx = egui::Context::default();
            let folder = app.tmp.path().join("grid-folder");
            std::fs::create_dir(&folder).unwrap();
            app.items = vec![GridItem::Folder(folder)];
            app.image_metas = vec![Some((17, 0))];
            app.keep_set.insert(0);
            app.keep_range = (0, 1);
            app.last_vis_range = (0, 1);
            app.visible_indices = vec![0];
            app.settings.book_root = None;
            app.settings.folder_thumb_layout = crate::settings::FolderThumbLayout::Grid4;
            app.settings.thumb_idle_upgrade = true;
            app.last_scroll_change_time =
                std::time::Instant::now() - std::time::Duration::from_secs(2);
            app.last_input_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(2));
            app.display_px_shared.store(1024, Ordering::Relaxed);
            app.reload_queue = Some(Arc::new((Mutex::new(Vec::new()), Condvar::new())));
            app.heavy_io_queue = Some(Arc::new((Mutex::new(Vec::new()), Condvar::new())));
            let tex = ctx.load_texture(
                "small-grid",
                egui::ColorImage::filled([32, 64], egui::Color32::WHITE),
                Default::default(),
            );
            let mut state = ThumbnailState::loaded_raster(
                tex,
                if cached {
                    crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache
                } else {
                    crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
                        evaluated_display_px: 64,
                    }
                },
                false,
                64,
                crate::source_coverage::SourceCoverage::FullSource,
                Some((1000, 2000)),
                None,
            );
            let snapshot = crate::catalog::CompositeRotationSnapshot {
                book_root_setting: None,
                slots: vec![crate::catalog::CompositeSlotRotation {
                    key: None,
                    angle: 0,
                }],
            };
            if let ThumbnailState::Loaded {
                composite_rotation, ..
            } = &mut state
            {
                *composite_rotation = Some(snapshot.clone());
            }
            app.thumbnails = vec![state];
            app.enqueue_idle_upgrades();
            let req = app
                .heavy_io_queue
                .as_ref()
                .unwrap()
                .0
                .lock()
                .unwrap()
                .pop()
                .expect("logical source exceeds small raster");
            assert!(req.folder_grid);
            assert!(req.source_policy.bypasses_cache());
            let mut msg = grid_result(&req, "unused", 0, true);
            if let crate::thumb_loader::ThumbMsgPayload::SourcePixels(pixels) = &mut msg.payload {
                pixels.composite_rotation = Some(snapshot);
                pixels.source_dims = Some((1000, 2000));
                pixels.origin = crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
                    evaluated_display_px: 1024,
                };
            }
            app.tx.send(msg).unwrap();
            app.tx.send(finalize_grid(&req)).unwrap();
            app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
            assert!(app.requested.is_empty());
            app.enqueue_idle_upgrades();
            assert!(
                app.heavy_io_queue
                    .as_ref()
                    .unwrap()
                    .0
                    .lock()
                    .unwrap()
                    .is_empty(),
                "same evaluated target converges even when raster remains small"
            );
        }
    }

    fn loaded(ctx: &egui::Context, cover: LoadedCoverIdentity) -> ThumbnailState {
        let tex = ctx.load_texture(
            "cover-rotation",
            egui::ColorImage::filled([2, 1], egui::Color32::WHITE),
            Default::default(),
        );
        let mut state = ThumbnailState::loaded_raster(
            tex,
            crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
                evaluated_display_px: 2,
            },
            false,
            2,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((2, 1)),
            None,
        );
        if let ThumbnailState::Loaded {
            cover: identity, ..
        } = &mut state
        {
            *identity = cover;
        }
        state
    }

    fn prepare_adoption(app: &mut App) {
        app.items = vec![GridItem::ZipFile(PathBuf::from("c:/adoption.zip"))];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![Some((1, 1))];
        app.visible_indices = vec![0];
        app.keep_set.insert(0);
        app.keep_range = (0, 1);
        app.settings.thumb_aspect_auto = false;
    }

    fn begin_adoption_request(
        app: &mut App,
        scope: Option<CoverSourceScope>,
        refresh_legacy_cover: bool,
    ) -> crate::thumb_loader::LoadRequest {
        let mut req = crate::thumb_loader::LoadRequest {
            idx: 0,
            path: PathBuf::from("c:/adoption.zip"),
            items_gen: app.items_generation,
            // §1.873: the fixture isolates books under a temporary root. Fake
            // worker pixels must carry the request's same setting snapshot.
            books_root: app.settings.book_root.clone(),
            source_policy: if scope.is_none() {
                crate::thumb_loader::LoadSourcePolicy::CacheOnly
            } else {
                crate::thumb_loader::LoadSourcePolicy::CacheOrSource
            },
            cover_scope: scope,
            refresh_legacy_cover,
            ..Default::default()
        };
        req.request_id = app
            .requested
            .begin_for_request(&req, super::super::ThumbnailRequestKind::Normal, None)
            .unwrap();
        req
    }

    fn legacy_result(req: &crate::thumb_loader::LoadRequest) -> crate::thumb_loader::ThumbMsg {
        crate::thumb_loader::ThumbMsg::from_legacy_parts(
            req.idx,
            Some(egui::ColorImage::filled([2, 1], egui::Color32::WHITE)),
            crate::thumb_loader::ThumbLoadOrigin::FinalCache,
            false,
            None,
            Some((2, 1)),
            None,
            false,
            false,
            0,
            req.items_gen,
        )
        .with_request_id(req.request_id)
        .with_cover(crate::cover_identity::CoverIdentity::Legacy)
    }

    fn adopt_failed_legacy_refresh(
        app: &mut App,
        ctx: &egui::Context,
        path: &std::path::Path,
        item: GridItem,
    ) -> (
        std::sync::Arc<crate::catalog::CatalogDb>,
        Vec<u8>,
        egui::TextureId,
    ) {
        use crate::cover_identity::CoverIdentity;
        use crate::thumb_loader::{LoadRequest, ThumbLoadOrigin};
        use std::sync::{Arc, Mutex, RwLock, atomic::AtomicUsize};

        assert!(!path.exists(), "the source must be unreadable");
        app.items = vec![item];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![Some((1, 2))];
        app.visible_indices = vec![0];
        app.keep_set.insert(0);
        app.keep_range = (0, 1);
        app.settings.thumb_aspect_auto = false;
        app.update_rotation_page_owner([(
            crate::adjustment_db::zip_entry_key(path, "book/cover.png"),
            Rotation::Cw90,
        )]);
        let mut req = LoadRequest {
            path: path.to_owned(),
            mtime: 1,
            file_size: 2,
            items_gen: app.items_generation,
            cache_key_override: Some("failed-legacy-cover".into()),
            cover_scope: Some(CoverSourceScope::archive(path)),
            refresh_legacy_cover: true,
            books_root: Some(path.parent().unwrap().join("unused-books")),
            ..Default::default()
        };
        req.request_id = app
            .requested
            .begin_for_request(&req, super::super::ThumbnailRequestKind::Normal, None)
            .unwrap();
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(
                &path.parent().unwrap().join("failed-legacy-cache"),
                path.parent().unwrap(),
            )
            .unwrap(),
        );
        let bytes =
            crate::catalog::encode_thumb_webp(&image::DynamicImage::new_rgb8(12, 8), 64, 80.0)
                .unwrap()
                .0;
        catalog
            .save_thumb_bytes(
                "failed-legacy-cover",
                1,
                2,
                Some((12, 8)),
                &bytes,
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let memory = RwLock::new(catalog.load_all().unwrap());
        let before = catalog.revision_state();
        let (tx, rx) = std::sync::mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        crate::thumb_loader::process_load_request(
            &mut req,
            &memory,
            &tx,
            Some(&catalog),
            64,
            80,
            64,
            crate::thumb_loader::CacheDecision::without_thumbnail(),
            &done,
            &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            None,
            None,
            None,
            None,
        );
        assert_eq!(done.load(std::sync::atomic::Ordering::Relaxed), 1);
        let messages: Vec<_> = rx.try_iter().collect();
        let pixels: Vec<_> = messages
            .iter()
            .filter_map(|message| message.pixels())
            .collect();
        assert!(!pixels.is_empty());
        assert!(pixels.iter().all(|pixels| {
            pixels.cover == CoverIdentity::Legacy && pixels.origin == ThumbLoadOrigin::FinalCache
        }));
        for message in messages {
            app.send_thumbnail_for_test(message).unwrap();
        }
        app.poll_thumbnails(ctx, super::super::ThumbnailConsumptionPolicy::Grid);
        assert_eq!(catalog.revision_state(), before);
        let ThumbnailState::Loaded {
            tex,
            cover: LoadedCoverIdentity::Legacy { scope: Some(_) },
            ..
        } = &app.thumbnails[0]
        else {
            panic!("failed regeneration must adopt the retained legacy pixels");
        };
        (catalog, bytes, tex.id())
    }

    fn assert_failed_legacy_still_loaded(
        app: &mut App,
        ctx: &egui::Context,
        idx: usize,
        texture: egui::TextureId,
    ) {
        // Rebuilding a listing starts its ordinary page-edit preparation. Observe
        // normal thumbnail admission only after that real continuation has settled.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.sidecar_restore_active() {
            app.poll_sidecar_restore(ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "listing preparation did not settle"
            );
            std::thread::yield_now();
        }
        assert!(matches!(&app.thumbnails[idx], ThumbnailState::Loaded {
            tex, cover: LoadedCoverIdentity::Legacy { scope: Some(_) },
            origin: crate::thumb_loader::ThumbLoadOrigin::FinalCache, ..
        } if tex.id() == texture && tex.resolution() == [12, 8]));
        assert!(
            legacy_book_cover_needs_reload(
                &app.items[idx],
                &app.thumbnails[idx],
                &app.rotation_page_keys,
            ),
            "the old restore recheck would evict this material"
        );
        assert_eq!(
            app.enqueue_priority_thumbnail(idx),
            super::super::PriorityThumbnailAdmission::Loaded
        );
        assert!(
            app.requested.is_empty(),
            "no extra decode request is admitted"
        );
        for queue in [&app.reload_queue, &app.heavy_io_queue]
            .into_iter()
            .flatten()
        {
            assert!(queue.0.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn cover_rotation_streaming_search_rebuild_preserves_failed_legacy_refresh() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("unreadable.zip");
        let book = GridItem::ZipFile(path.clone());
        let other = GridItem::Image(app.tmp.path().join("other.png"));
        let (catalog, bytes, texture) =
            adopt_failed_legacy_refresh(&mut app, &ctx, &path, book.clone());
        app.global_search.active = true;
        app.global_search.done = false;
        app.settings.thumb_idle_upgrade = false;
        let queue =
            std::sync::Arc::new((std::sync::Mutex::new(Vec::new()), std::sync::Condvar::new()));
        app.reload_queue = Some(queue.clone());
        app.heavy_io_queue = Some(queue);
        for pass in 0..4 {
            let (items, metas, idx) = if pass % 2 == 0 {
                (
                    vec![other.clone(), book.clone()],
                    vec![None, Some((1, 2))],
                    1,
                )
            } else {
                (
                    vec![book.clone(), other.clone()],
                    vec![Some((1, 2)), None],
                    0,
                )
            };
            app.replace_search_view_items(items, metas);
            assert_failed_legacy_still_loaded(&mut app, &ctx, idx, texture);
            assert_eq!(
                catalog
                    .load_one("failed-legacy-cover")
                    .unwrap()
                    .unwrap()
                    .jpeg_data,
                bytes
            );
        }
    }

    #[test]
    fn cover_rotation_zip_level_redisplay_preserves_failed_legacy_refresh() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("unreadable.zip");
        let item = GridItem::ZipDir {
            zip_path: path.clone(),
            dir_prefix: "book/".into(),
            is_archive: false,
            representative: Some("book/cover.png".into()),
        };
        let (catalog, bytes, texture) =
            adopt_failed_legacy_refresh(&mut app, &ctx, &path, item.clone());
        app.current_folder = Some(path.clone());
        app.settings.thumb_idle_upgrade = false;
        for _ in 0..4 {
            app.install_zip_current_level(
                vec![item.clone()],
                vec![Some((1, 2))],
                path.clone(),
                super::super::StartupListIntent::ExplicitList,
                Default::default(),
            );
            assert_failed_legacy_still_loaded(&mut app, &ctx, 0, texture);
            assert_eq!(
                catalog
                    .load_one("failed-legacy-cover")
                    .unwrap()
                    .unwrap()
                    .jpeg_data,
                bytes
            );
        }
    }

    #[test]
    fn cover_rotation_adoption_rejects_legacy_when_rotation_overtakes_worker_or_cpu_queue() {
        for cpu_queued in [false, true] {
            let mut app = super::super::setup_app_for_test();
            let ctx = egui::Context::default();
            prepare_adoption(&mut app);
            let scope = CoverSourceScope::archive(std::path::Path::new("c:/adoption.zip"));
            let req = begin_adoption_request(&mut app, Some(scope), false);
            let msg = legacy_result(&req);
            if cpu_queued {
                assert!(matches!(
                    app.requested.receive(msg),
                    super::super::ThumbnailReceipt::Queued
                ));
            } else {
                app.send_thumbnail_for_test(msg).unwrap();
            }
            app.update_rotation_page_owner([("c:/adoption.zip::cover.jpg".into(), Rotation::Cw90)]);
            assert!(
                app.requested.contains_key(&0),
                "pending material remains owned until its result is checked"
            );
            app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
            assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
            assert!(!app.requested.contains_key(&0));
            assert!(!app.thumb_pixels.contains_key(&0));
            assert!(app.requested.next_image().is_none());
        }
    }

    #[test]
    fn cover_rotation_adoption_retires_shown_provisional_and_ignores_its_late_result() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        prepare_adoption(&mut app);
        let scope = CoverSourceScope::archive(std::path::Path::new("c:/adoption.zip"));
        let req = begin_adoption_request(&mut app, Some(scope.clone()), false);
        app.send_thumbnail_for_test(legacy_result(&req).provisional_pixels())
            .unwrap();
        app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
        assert!(matches!(&app.thumbnails[0], ThumbnailState::Loaded {
            cover: LoadedCoverIdentity::Legacy { scope: Some(loaded_scope) }, ..
        } if loaded_scope == &scope));
        assert!(
            app.requested.contains_key(&0),
            "provisional display keeps its unfinished producer"
        );
        app.send_thumbnail_for_test(legacy_result(&req)).unwrap();
        app.update_rotation_page_owner([("c:/adoption.zip::cover.jpg".into(), Rotation::Cw90)]);
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        assert!(!app.requested.contains_key(&0));
        // The ordinary next-frame request has new immutable source facts and a new ID.
        let renewed = begin_adoption_request(&mut app, Some(scope), true);
        app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
        assert_eq!(
            app.requested.id(0),
            Some(renewed.request_id),
            "late old pixels cannot retire or replace the renewal"
        );
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
    }

    #[test]
    fn cover_rotation_adoption_accepts_unreadable_refreshed_legacy_without_requeueing() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        prepare_adoption(&mut app);
        app.update_rotation_page_owner([("c:/adoption.zip::cover.jpg".into(), Rotation::Cw90)]);
        let scope = CoverSourceScope::archive(std::path::Path::new("c:/adoption.zip"));
        let req = begin_adoption_request(&mut app, Some(scope.clone()), true);
        app.send_thumbnail_for_test(legacy_result(&req)).unwrap();
        for _ in 0..3 {
            app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
            assert!(matches!(&app.thumbnails[0], ThumbnailState::Loaded {
                cover: LoadedCoverIdentity::Legacy { scope: Some(loaded_scope) },
                origin: crate::thumb_loader::ThumbLoadOrigin::FinalCache, ..
            } if loaded_scope == &scope));
            assert!(app.requested.is_empty());
        }
        assert!(
            app.idle_upgrade_cache_bypass_ineligible.contains(&0),
            "offline fallback is a final cache material, avoiding idle source retries"
        );
    }

    #[test]
    fn cover_rotation_adoption_accepts_cache_only_legacy_without_source_scope() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        prepare_adoption(&mut app);
        app.update_rotation_page_owner([("c:/adoption.zip::cover.jpg".into(), Rotation::Cw90)]);
        let req = begin_adoption_request(&mut app, None, false);
        app.send_thumbnail_for_test(legacy_result(&req)).unwrap();
        app.poll_thumbnails(&ctx, super::super::ThumbnailConsumptionPolicy::Grid);
        assert!(matches!(
            app.thumbnails[0],
            ThumbnailState::Loaded {
                cover: LoadedCoverIdentity::Legacy { scope: None },
                ..
            }
        ));
        assert!(app.requested.is_empty());
        app.update_rotation_page_owner([("c:/adoption.zip::cover.jpg".into(), Rotation::Cw180)]);
        assert!(
            app.thumbnails[0].has_pixels(),
            "CacheOnly material has no decode path to refresh"
        );
    }

    #[test]
    fn cover_rotation_shared_catalog_keeps_other_drive_tile_independent() {
        let mut app = super::super::setup_app_for_test();
        let cache = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let original = PathBuf::from("D:/books/book.zip");
        let other = PathBuf::from("E:/books/book.zip");
        let original_key = crate::adjustment_db::zip_entry_key(&original, "cover.png");
        let other_key = crate::adjustment_db::zip_entry_key(&other, "cover.png");
        let writer =
            crate::catalog::CatalogDb::open(cache.path(), original.parent().unwrap()).unwrap();
        writer
            .save(
                "archivethumb:book.zip",
                1,
                2,
                2,
                1,
                None,
                b"same unrotated pixels",
                &crate::cover_identity::CoverIdentity::Page(original_key.clone()),
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let reader = crate::catalog::CatalogDb::open_existing_read_only(
            cache.path(),
            other.parent().unwrap(),
        )
        .unwrap()
        .unwrap();
        let original_cover = writer
            .load_one("archivethumb:book.zip")
            .unwrap()
            .unwrap()
            .cover;
        let other_cover = reader
            .load_one("archivethumb:book.zip")
            .unwrap()
            .unwrap()
            .cover;
        assert_eq!(
            original_cover,
            crate::cover_identity::CoverIdentity::Page(original_key)
        );
        assert_eq!(
            other_cover,
            crate::cover_identity::CoverIdentity::Page(other_key)
        );
        app.items = vec![
            GridItem::ZipFile(original.clone()),
            GridItem::ZipFile(other.clone()),
            GridItem::ZipImage {
                zip_path: original,
                entry_name: "cover.png".into(),
            },
            GridItem::ZipImage {
                zip_path: other,
                entry_name: "cover.png".into(),
            },
        ];
        app.thumbnails = vec![
            loaded(
                &ctx,
                LoadedCoverIdentity::from_material(original_cover, None),
            ),
            loaded(&ctx, LoadedCoverIdentity::from_material(other_cover, None)),
            ThumbnailState::Pending,
            ThumbnailState::Pending,
        ];
        app.set_image_rotation(2, Rotation::Cw90).unwrap();
        assert_eq!(app.grid_tile_rotation(0), Rotation::Cw90);
        assert_eq!(app.grid_tile_rotation(1), Rotation::None);
        assert_eq!(app.grid_tile_rotation(2), Rotation::Cw90);
        assert_eq!(app.grid_tile_rotation(3), Rotation::None);
    }

    #[test]
    fn cover_rotation_converted_archive_catalog_round_trip_matches_actual_page_drive() {
        for converted_drive in ['c', 'd'] {
            let mut app = super::super::setup_app_for_test();
            let cache = tempfile::tempdir().unwrap();
            let ctx = egui::Context::default();
            let library = PathBuf::from("D:/books");
            let original = library.join("book.rar");
            let converted =
                PathBuf::from(format!("{converted_drive}:/data/archive_cache/book.zip"));
            let cover = crate::thumb_loader::cover_identity_for_location(
                &crate::thumb_loader::ReadLocation::ArchiveEntry {
                    archive: converted.clone(),
                    entry: "cover.png".into(),
                },
                Some(std::path::Path::new("D:/compiled-books")),
            );
            let writer = crate::catalog::CatalogDb::open(cache.path(), &library).unwrap();
            writer
                .save(
                    "archivethumb:book.rar",
                    1,
                    2,
                    2,
                    1,
                    None,
                    b"pixels",
                    &cover,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap();
            drop(writer);
            let reader = crate::catalog::CatalogDb::open_existing_read_only(cache.path(), &library)
                .unwrap()
                .unwrap();
            let cached = reader.load_one("archivethumb:book.rar").unwrap().unwrap();
            assert_eq!(cached.cover, cover);
            app.items = vec![
                GridItem::ConvertibleArchive {
                    path: original,
                    format: crate::archive_converter::ArchiveFormat::Rar,
                },
                GridItem::ZipImage {
                    zip_path: converted,
                    entry_name: "cover.png".into(),
                },
            ];
            app.thumbnails = vec![
                loaded(&ctx, LoadedCoverIdentity::from_material(cached.cover, None)),
                ThumbnailState::Pending,
            ];
            app.set_image_rotation(1, Rotation::Cw90).unwrap();
            assert_eq!(app.grid_tile_rotation(0), Rotation::Cw90);
            assert_eq!(app.grid_tile_rotation(1), Rotation::Cw90);
        }
    }

    #[test]
    fn cover_rotation_uses_material_page_and_current_owner_for_pin_zero_and_clear() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let book = PathBuf::from("c:/books/comic.zip");
        let cover = crate::adjustment_db::zip_entry_key(&book, "cover.jpg");
        let second = crate::adjustment_db::zip_entry_key(&book, "second.jpg");
        app.items = vec![GridItem::ZipFile(book)];
        app.thumbnails = vec![loaded(&ctx, LoadedCoverIdentity::Page(cover.clone()))];
        app.update_rotation_page_owner([(second.clone(), Rotation::Cw270)]);
        assert_eq!(app.grid_tile_rotation(0), Rotation::None);
        assert!(
            app.thumbnails[0].has_pixels(),
            "known identity never evicts for another page"
        );
        app.update_rotation_page_owner([(cover.clone(), Rotation::Cw90)]);
        assert_eq!(app.grid_tile_rotation(0), Rotation::Cw90);
        app.thumbnails[0] = loaded(&ctx, LoadedCoverIdentity::Page(second.clone()));
        assert_eq!(
            app.grid_tile_rotation(0),
            Rotation::Cw270,
            "new pin follows its own page"
        );
        app.update_rotation_page_owner([(second, Rotation::None)]);
        assert_eq!(app.grid_tile_rotation(0), Rotation::None);
        app.thumbnails[0] = loaded(&ctx, LoadedCoverIdentity::Page(cover));
        app.replace_rotation_page_owner(Default::default());
        assert_eq!(app.grid_tile_rotation(0), Rotation::None);
        assert!(app.thumbnails[0].has_pixels());
    }

    #[test]
    fn cover_rotation_memory_uses_page_stack_and_search_keys_without_db_reads() {
        use crate::grid_item::{ContainerRepresentative, SearchContainerKind};
        let mut app = super::super::setup_app_for_test();
        let path = PathBuf::from("c:/photos/page.jpg");
        let zip = PathBuf::from("c:/books/book.zip");
        let pdf = PathBuf::from("c:/books/book.pdf");
        app.items = vec![
            GridItem::Image(path.clone()),
            GridItem::Video(path.clone()),
            GridItem::ZipImage {
                zip_path: zip.clone(),
                entry_name: "a.jpg".into(),
            },
            GridItem::PdfPage {
                pdf_path: pdf.clone(),
                page_num: 2,
                content_type: None,
            },
            GridItem::Stack {
                key: "page".into(),
                representative: path.clone(),
                count: 2,
            },
            GridItem::SearchContainer {
                path: zip.clone(),
                kind: SearchContainerKind::Zip,
                hit_count: 1,
                representative: Some(ContainerRepresentative {
                    path: zip.clone(),
                    zip_entry: Some("a.jpg".into()),
                    pdf_page: None,
                }),
            },
            GridItem::SearchContainer {
                path: pdf.clone(),
                kind: SearchContainerKind::Folder,
                hit_count: 1,
                representative: Some(ContainerRepresentative {
                    path: pdf.clone(),
                    zip_entry: None,
                    pdf_page: Some(2),
                }),
            },
        ];
        app.update_rotation_page_owner([
            (crate::adjustment_db::normalize_path(&path), Rotation::Cw90),
            (
                crate::adjustment_db::zip_entry_key(&zip, "a.jpg"),
                Rotation::Cw180,
            ),
            (
                crate::edit_source::page_key_for_pdf(&pdf, 2),
                Rotation::Cw270,
            ),
        ]);
        let reads = crate::rotation_db::read_operations_for_test();
        for (idx, expected) in [
            Rotation::Cw90,
            Rotation::Cw90,
            Rotation::Cw180,
            Rotation::Cw270,
            Rotation::Cw90,
            Rotation::Cw180,
            Rotation::Cw270,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(app.grid_tile_rotation_memory(idx), expected);
        }
        assert_eq!(crate::rotation_db::read_operations_for_test(), reads);
    }

    #[test]
    fn cover_rotation_preserves_ordinary_page_cache_semantics() {
        let mut app = super::super::setup_app_for_test();
        app.items = vec![GridItem::Image(PathBuf::from("c:/page.jpg"))];
        app.rotation_cache.insert(0, Rotation::Cw270);
        assert_eq!(app.grid_tile_rotation(0), Rotation::Cw270);
        assert_eq!(
            app.grid_tile_rotation_memory(0),
            Rotation::None,
            "hover reads only the angle owner, including the documented EPUB-copy limitation"
        );
    }

    #[test]
    fn cover_rotation_legacy_only_evicts_refreshable_book_rows_with_rotations() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        app.edit_preview_repaint_ctx = Some(ctx.clone());
        app.items = (0..5)
            .map(|idx| GridItem::ZipFile(PathBuf::from(format!("c:/book{idx}.zip"))))
            .collect();
        app.items
            .push(GridItem::Image(PathBuf::from("c:/page.jpg")));
        let matching = CoverSourceScope::archive(std::path::Path::new("c:/book0.zip"));
        app.thumbnails = vec![
            loaded(
                &ctx,
                LoadedCoverIdentity::Legacy {
                    scope: Some(matching.clone()),
                },
            ),
            loaded(
                &ctx,
                LoadedCoverIdentity::Legacy {
                    scope: Some(CoverSourceScope::archive(std::path::Path::new(
                        "c:/unrelated.zip",
                    ))),
                },
            ),
            loaded(&ctx, LoadedCoverIdentity::Legacy { scope: None }),
            loaded(&ctx, LoadedCoverIdentity::Unknown),
            loaded(&ctx, LoadedCoverIdentity::Unrotatable),
            loaded(
                &ctx,
                LoadedCoverIdentity::Legacy {
                    scope: Some(matching),
                },
            ),
        ];
        app.update_rotation_page_owner([("c:/book0.zip::cover.jpg".into(), Rotation::Cw90)]);
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        assert!(app.thumbnails[1..].iter().all(ThumbnailState::has_pixels));
        assert_eq!(app.grid_tile_rotation_memory(2), Rotation::None);
        assert_eq!(app.grid_tile_rotation_memory(3), Rotation::None);
        assert_eq!(app.grid_tile_rotation_memory(4), Rotation::None);
        app.evict_legacy_cover_thumbnails();
        assert!(app.thumbnails[1..].iter().all(ThumbnailState::has_pixels));
    }

    #[cfg(windows)]
    #[test]
    fn cover_rotation_change_evicts_matching_legacy_across_sibling_contexts_only() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let path = PathBuf::from("c:/book.zip");
        let scope = CoverSourceScope::archive(&path);
        app.items = vec![GridItem::ZipFile(path.clone())];
        app.thumbnails = vec![loaded(
            &ctx,
            LoadedCoverIdentity::Legacy {
                scope: Some(scope.clone()),
            },
        )];
        let sibling = app.build_window_context_for_test(171801, |owner| {
            owner.items = vec![
                GridItem::ZipFile(path.clone()),
                GridItem::ZipFile(PathBuf::from("c:/other.zip")),
            ];
            owner.thumbnails = vec![
                loaded(&ctx, LoadedCoverIdentity::Legacy { scope: Some(scope) }),
                loaded(
                    &ctx,
                    LoadedCoverIdentity::Legacy {
                        scope: Some(CoverSourceScope::archive(std::path::Path::new(
                            "c:/other.zip",
                        ))),
                    },
                ),
            ];
            owner.requested.extend([(0, false), (1, false)]);
            for idx in 0..2 {
                owner.thumb_pixels.insert(
                    idx,
                    std::sync::Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::WHITE)),
                );
            }
        });
        app.update_rotation_page_owner([(
            crate::adjustment_db::zip_entry_key(&path, "cover.jpg"),
            Rotation::Cw90,
        )]);
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        app.with_owner_viewer_context(sibling, |owner| {
            assert!(matches!(owner.thumbnails[0], ThumbnailState::Evicted));
            assert!(owner.thumbnails[1].has_pixels());
            assert!(!owner.requested.contains_key(&0));
            assert!(owner.requested.contains_key(&1));
            assert!(!owner.thumb_pixels.contains_key(&0));
            assert!(owner.thumb_pixels.contains_key(&1));
        })
        .unwrap();
    }
}
