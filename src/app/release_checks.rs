//! Read-only witnesses and normal producers for the isolated release-check recipe.
use super::{App, GridItem, ThumbnailState, container_cache_base_key};
use crate::test_script::release_checks::{
    self as protocol, CatalogProbeTarget, Observation, Operation,
};
use serde_json::{Value, json};

impl App {
    fn release_check_catalog_target(&self, item: &GridItem) -> CatalogProbeTarget {
        match self.thumb_storage_scope() {
            super::ThumbStorageScope::MultiParent => {
                let source = match item {
                    GridItem::Image(path) => path,
                    GridItem::ZipFile(path) | GridItem::PdfFile(path) => {
                        // Resolving pin fallback can stat/open sources. The diagnostic
                        // fixture has no container pins; never guess its actual route.
                        if self
                            .folder_pin_map
                            .contains_key(&crate::path_key::normalize_keep_drive(path))
                        {
                            return CatalogProbeTarget::Unsupported(
                                "multi-parent ZIP/PDF pin resolution",
                            );
                        }
                        path
                    }
                    _ => return CatalogProbeTarget::Fixed,
                };
                match super::parent_row_for_item(
                    item,
                    source,
                    Some(self.settings.folder_thumb_sort),
                    self.settings.folder_thumb_depth,
                ) {
                    Some(row) => CatalogProbeTarget::Parent {
                        row,
                        work: crate::catalog::CatalogWork::default(),
                    },
                    None => CatalogProbeTarget::Fixed,
                }
            }
            super::ThumbStorageScope::CollectionRoot => {
                CatalogProbeTarget::Unsupported("collection root is outside release fixtures")
            }
            _ => CatalogProbeTarget::Fixed,
        }
    }

    // Persistence is not navigation readiness: normal pin consumers can still
    // start a same-folder reload whose sidecar restore refuses the next open.
    // Project the existing owners; never drain them or bypass their UI paths.
    fn release_check_interaction_ready(&self) -> bool {
        !self.clipboard_capture_navigation_preparing()
            && !self.sidecar_restore_active()
            && !self.document_open_modal_admission_blocked()
            && self.folder_refresh_pending.is_none()
            && self.folder_thumb_pin_dirty.is_empty()
            && self.video_thumb_overrides_dirty_paths.is_empty()
            && !self
                .current_view_pin_refreshes
                .contains_key(&self.projected_viewer_context_id())
    }

    // Called before receive; emitted only after the canonical owner accepts the
    // receipt. Finalized must observe the real queued image, before its terminal
    // transition removes/settles that reservation.
    pub(super) fn release_check_receipt(
        &self,
        msg: &crate::thumb_loader::ThumbMsg,
    ) -> Option<(&'static str, Value)> {
        use crate::thumb_loader::{ThumbLoadOrigin, ThumbMsgPayload, ThumbnailRequestId};
        if !protocol::is_active() {
            return None;
        }
        let ThumbnailRequestId::Registered(id) = msg.request_id else {
            return None;
        };
        let projection =
            self.requested
                .diagnostic_projection(msg.idx, msg.request_id, msg.items_gen)?;
        let item = self.items.get(msg.idx)?;
        let mut proof = json!({"request_id":id,"key":item.perf_key(),"idx":projection.idx,
            "items_gen":projection.items_gen,"input_seq":msg.input_seq,
            "worker_pending":projection.worker_pending,
            "image_backlog_contains_request":projection.image_backlog_contains_request,
            "window_visible":self.window_visible});
        if matches!(msg.payload, ThumbMsgPayload::Finalized) {
            proof["close_sequence"] = protocol::session()
                .lock()
                .ok()
                .and_then(|s| s.as_ref().map(|s| json!(s.close_sequence)))
                .unwrap_or(Value::Null);
            return Some(("finalized", proof));
        }
        let origin = msg.pixels()?.origin;
        let name = match origin {
            ThumbLoadOrigin::UpgradeableCache => "upgradeable_cache",
            ThumbLoadOrigin::FinalCache => "final_cache",
            ThumbLoadOrigin::DriveListChildSeed => "drive_list_child_seed",
            ThumbLoadOrigin::EditPreviewCache { .. } => "edit_preview_cache",
            _ => return None,
        };
        proof["origin"] = json!(name);
        proof["from_cache"] = json!(true);
        Some(("cache_read", proof))
    }

    pub(super) fn release_check_record_early_tail(&self, ctx: &egui::Context) {
        if !crate::test_script::release_checks::is_active() {
            return;
        }
        let delay = ctx.miv_requested_repaint_delay();
        let action = match delay {
            Some(delay) if delay.is_zero() => "request_repaint",
            Some(_) => "request_repaint_after_observed",
            None => "none",
        };
        crate::perf::event(
            "ui",
            "tail_repaint",
            None,
            0,
            &[
                ("n", json!(self.frame_counter)),
                ("action", json!(action)),
                ("delay_ms", json!(delay.map(|d| d.as_secs_f64() * 1000.0))),
                ("early_return", json!(true)),
            ],
        );
    }

    fn release_check_observation(&self, ctx: &egui::Context) -> Observation {
        let snapshot = self.test_script_snapshot(ctx);
        let mut keep: Vec<_> = self.keep_set.iter().copied().collect();
        keep.sort_unstable();
        let loaded = keep
            .iter()
            .filter(|&&i| {
                self.thumbnails
                    .get(i)
                    .is_some_and(ThumbnailState::is_terminal)
            })
            .count();
        let mut catalog_targets = std::collections::HashMap::new();
        let targets: Vec<_> = keep.iter().filter_map(|&i| {
            let item=self.items.get(i)?;
            let base=match item {
                GridItem::Folder(path) if self.folder_pin_map.contains_key(&crate::path_key::normalize_keep_drive(path)) =>
                    crate::thumb_loader::folder_thumb_cache_key_for_path(path,self.use_full_path_cache_keys(),self.settings.folder_thumb_sort,self.settings.folder_thumb_depth,crate::catalog::FolderThumbProvenance::Seeded),
                _=>container_cache_base_key(item,self.use_full_path_cache_keys(),Some(self.settings.folder_thumb_sort),self.settings.folder_thumb_depth),
            }
                .or_else(|| match item {
                    GridItem::Image(p) if self.use_full_path_cache_keys() => Some(super::image_full_path_cache_key(p)),
                    GridItem::Image(p)|GridItem::Video(p) => p.file_name().map(|p|p.to_string_lossy().into_owned()), _=>None })?;
            catalog_targets.insert(i, self.release_check_catalog_target(item));
            Some(json!({"key":item.perf_key(),"idx":i,"items_gen":self.items_generation,"cache_base_key":base}))
        }).collect();
        // Match the grid's ordinary-work projection: video waits are accounted for
        // by keep thumbnails, and archive-judgement demand is not worker activity.
        let complete = !keep.is_empty()
            && loaded == keep.len()
            && !self.requested.blocks_idle_upgrade()
            && !snapshot.startup_open_pending;
        let requests = self.requested.diagnostic_requests();
        let worker_pending_count = requests.iter().filter(|r| r.worker_pending).count();
        let request_projections: Vec<_> = requests.iter().filter_map(|r| {
            let crate::thumb_loader::ThumbnailRequestId::Registered(id) = r.request_id else { return None; };
            Some(json!({"request_id":id,"idx":r.idx,"items_gen":r.items_gen,
                "worker_pending":r.worker_pending,"image_backlog_contains_request":r.image_backlog_contains_request}))
        }).collect();
        Observation {
            value: json!({"pid":std::process::id(),"root_hwnd":self.main_hwnd.map(|h|h as u64),"perf_t":crate::perf::program_start().map(|s|s.elapsed().as_secs_f64()),
                "window_visible":self.window_visible,"focused":snapshot.focused,
                "current_folder_path":snapshot.current_folder_path,"items_generation":self.items_generation,
                "items_len":self.items.len(),"requested_count":self.requested.legacy_len(),
                "worker_pending_count":worker_pending_count,"request_projections":request_projections,
                "keep_count":keep.len(),"loaded_keep_count":loaded,
                "requested_px":self.display_px_shared.load(std::sync::atomic::Ordering::Relaxed),
                "loading_complete":complete,"index_settled":!self.initial_scan_settled_pending,
                "interaction_ready":self.release_check_interaction_ready() && !snapshot.startup_open_pending,
                "search_active":self.global_search.active,"search_focused":self.global_search.has_focus,
                "search_query":self.global_search.draft(),"search_done":self.global_search.done,
                "search_searching":self.global_search.is_searching(),
                "search_results_settled":self.global_search.metadata_results_settled(),
                "search_hits":self.global_search.all_hits.iter().map(|h|h.path.clone()).collect::<Vec<_>>(),
                "is_fullscreen":snapshot.is_fullscreen,"cache_policy_off":matches!(self.settings.cache_policy,crate::settings::CachePolicy::Off),
                "ai_pending":self.ai_upscale_pending.len()+self.final_ai_pending.len(),"ai_ready":self.ai_upscale_cache.len()+self.final_ai_cache.len(),
                "ai_backend":self.ai_runtime_init.ready_runtime().map(|r|r.active_backend().effective.as_str()),
                "tray_available":self.tray_residency_available(),"targets":targets}),
            catalog: self.current_color_catalog.clone(),
            catalog_targets,
            cache: self.current_color_cache_map.clone(),
            pins: self.folder_thumb_pin_db.clone(),
        }
    }
    pub(super) fn poll_release_check_commands(&mut self, ctx: &egui::Context) {
        while let Some(request) = protocol::take_request() {
            let result = (|| {
                if std::time::Instant::now() >= request.deadline {
                    return Err("environment: expired release UI command".into());
                }
                crate::test_script::validate_release_owner(&request.owner)?;
                if self.main_hwnd.map(|h| h as u64) != Some(request.owner.hwnd()) {
                    return Err("environment: release root HWND changed".into());
                }
                match request.operation {
                    Operation::Observe => (),
                    Operation::Open(path) => {
                        if !self.release_check_interaction_ready() {
                            return Err("environment: release open attempted before list interaction readiness".into());
                        }
                        if !matches!(self.load_folder_or_convert_archive_with_auto_fullscreen_owned_at_scan_route(
                            path, false, super::OpenRequestOwner::Navigation,
                            super::StartupListIntent::ExplicitList,
                            super::DirectoryScanRoute::UiThread(super::UiThreadScanReason::ReleaseCheck),
                        ), super::FolderOpenOutcome::Loaded) {
                            return Err(
                                "environment: normal release folder open was not admitted".into()
                            );
                        }
                    }
                    Operation::Text(text) => {
                        if !self.release_check_observation(ctx).value["focused"]
                            .as_bool()
                            .unwrap_or(false)
                            || !self.global_search.active
                            || !self.global_search.has_focus
                            || self.ime_input_active(ctx)
                        {
                            return Err(
                                "environment: exact root search editor must own text input".into(),
                            );
                        }
                        // The normal TextEdit consumes a real text event; never assign query or
                        // call a search handler. This diagnostic doesn't claim IME coverage.
                        ctx.input_mut(|input| input.events.push(egui::Event::Text(text.clone())));
                        protocol::trace(
                            "text",
                            json!({"text":text,"root_hwnd":request.owner.hwnd()}),
                        );
                    }
                    Operation::Pin(path) => {
                        if self.current_folder.as_deref() != path.parent() {
                            return Err(
                                "environment: video pin requires its generated physical folder"
                                    .into(),
                            );
                        }
                        let idx = self
                            .items
                            .iter()
                            .position(|item| matches!(item,GridItem::Video(p) if *p==path))
                            .ok_or("environment: generated video item missing")?;
                        self.toggle_folder_pin_for_idx(idx);
                    }
                }
                Ok(self.release_check_observation(ctx))
            })();
            let _ = request.reply.send(result);
        }
    }
}

pub(crate) fn record_close_accept(app: &App) {
    let mut session = protocol::session().lock().unwrap();
    let Some(s) = session.as_mut() else { return };
    if s.close_mode.is_none() {
        return;
    }
    s.close_sequence += 1;
    let keep: Vec<_> = app.keep_set.iter().copied().collect();
    let complete = !keep.is_empty()
        && keep.iter().all(|&i| {
            app.thumbnails
                .get(i)
                .is_some_and(ThumbnailState::is_terminal)
        })
        && !app.requested.blocks_idle_upgrade();
    let mut targets = s.cache_proof["targets"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let same = s.cache_proof["items_gen"].as_u64() == Some(app.items_generation)
        && s.cache_proof["folder_path"].as_str()
            == app
                .current_folder
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .as_deref();
    for target in &mut targets {
        let base = target["cache_base_key"].as_str().unwrap_or("");
        let cache_absent = app
            .current_color_cache_map
            .as_ref()
            .and_then(|m| m.try_read().ok())
            .is_some_and(|m| !m.keys().any(|k| k.starts_with(base)));
        target["cache_map_absent"] = json!(same && cache_absent);
        target["catalog_absent"] = json!(same && target["catalog_absent"] == true);
    }
    s.close_proof = json!({"close_sequence":s.close_sequence,"folder_path":app.current_folder,
        "items_gen":app.items_generation,"loading_complete":complete,"targets":targets,
        "cache_check_unix_ms":s.cache_proof["cache_check_unix_ms"],"native_message":"WM_CLOSE"});
    let proof = s.close_proof.clone();
    drop(session);
    protocol::trace("close_accept", proof);
}
pub(crate) fn record_tray_hide(app: &App) {
    let proof = protocol::session().lock().ok().and_then(|s| {
        s.as_ref()
            .filter(|s| s.close_sequence > 0)
            .map(|s| s.close_proof.clone())
    });
    if let Some(mut proof) = proof {
        proof["window_visible"] = json!(app.window_visible);
        protocol::trace("tray_hide", proof);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_checks_search_observation_waits_for_rated_batch_adoption() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let paths: Vec<_> = (0..3)
            .map(|n| app.tmp.path().join(format!("search-hit-{n}.png")))
            .collect();
        let hits = paths
            .iter()
            .map(|path| crate::global_search::GlobalHit {
                kind: crate::fts_index::IndexKind::Image,
                path: path.to_string_lossy().into_owned(),
                score: 1.0,
                stars: 0,
                mtime: 0,
                file_size: Some(1),
            })
            .collect();
        app.items_are_global_search_view = false;
        app.global_search.active = true;
        app.global_search.metadata_draft = "needle".into();
        app.global_search.last_executed = "needle".into();
        app.global_search.metadata_run = crate::global_search_ui::MetadataAppliedSpec {
            query: app.global_search.last_executed.clone(),
            filters: app.global_search.filters.clone(),
        };
        app.global_search.hold_metadata_rated_batch_for_test(hits);
        app.global_search.done = true;
        let before = app.release_check_observation(&ctx).value;
        assert_eq!(before["search_done"], true);
        assert_eq!(before["search_searching"], false);
        assert_eq!(before["search_results_settled"], false);
        assert_eq!(before["search_hits"], json!([]));
        app.poll_search_page_edit_prepare(&ctx);
        assert_eq!(
            app.release_check_observation(&ctx).value["search_results_settled"],
            false
        );
        app.release_search_ready_for_test();
        app.poll_search_page_edit_prepare(&ctx);
        let after = app.release_check_observation(&ctx).value;
        assert_eq!(after["search_done"], true);
        assert_eq!(after["search_results_settled"], true);
        let expected: Vec<_> = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(after["search_hits"], json!(expected));
    }

    #[test]
    fn section1741_release_search_image_observation_captures_parent_and_request_keys() {
        let mut app = crate::app::setup_app_for_test();
        let origin = app.tmp.path().join("origin");
        let parent = app.tmp.path().join("search-hit-parent");
        let image = parent.join("cover.png");
        app.current_folder = Some(origin);
        app.items_are_global_search_view = true;
        app.items = vec![GridItem::Image(image.clone())];
        app.keep_set.insert(0);

        // The source and parent do not exist: observation must remain pure.
        let observation = app.release_check_observation(&egui::Context::default());
        assert_eq!(
            observation.value["targets"][0]["cache_base_key"],
            super::super::image_full_path_cache_key(&image)
        );
        match observation.catalog_targets.get(&0).unwrap() {
            CatalogProbeTarget::Parent { row, .. } => {
                assert_eq!(row.folder, parent);
                assert_eq!(row.source, image);
                assert_eq!(row.row_key, "cover.png");
            }
            _ => panic!("a search image must witness its physical parent catalog"),
        }
        assert!(!parent.exists());
    }

    #[test]
    fn section1741_release_container_pin_witness_is_explicitly_unsupported() {
        let mut app = crate::app::setup_app_for_test();
        app.items_are_global_search_view = true;
        let path = app.tmp.path().join("book.zip");
        let item = GridItem::ZipFile(path.clone());
        assert!(matches!(
            app.release_check_catalog_target(&item),
            CatalogProbeTarget::Parent { .. }
        ));
        app.folder_pin_map.insert(
            crate::path_key::normalize_keep_drive(&path),
            crate::folder_thumb_pins::FolderPinSource::ZipEntry {
                zip_rel: String::new(),
                entry: "cover.png".into(),
            }
            .into(),
        );
        assert!(matches!(
            app.release_check_catalog_target(&item),
            CatalogProbeTarget::Unsupported(_)
        ));
        for item in [GridItem::Folder(path.clone()), GridItem::Video(path)] {
            assert!(matches!(
                app.release_check_catalog_target(&item),
                CatalogProbeTarget::Fixed
            ));
        }
    }

    #[test]
    fn release_pin_refresh_must_finish_before_a_following_open() {
        let mut app = crate::app::setup_app_for_test();
        // The shared fixture opts out of automatic recovery for synchronous
        // navigation tests. This regression needs the production restore path.
        app.settings.sidecar_backup_enabled = true;
        app.settings.tag_sidecar_backup_enabled = true;
        let child = app.tmp.path().join("video-child");
        let parent = app.tmp.path().join("video-parent");
        std::fs::create_dir(&child).unwrap();
        std::fs::create_dir(&parent).unwrap();
        app.current_folder = Some(child.clone());
        assert!(app.release_check_interaction_ready());

        // This is the existing dirty owner published by a successful folder
        // pin, before update reaches its ordinary consumer. No native UI runs.
        app.folder_thumb_pin_dirty.insert(child.clone());
        assert!(!app.release_check_interaction_ready());
        app.consume_folder_thumb_pin_dirty();
        assert!(app.folder_thumb_pin_dirty.is_empty());
        assert!(!app.release_check_interaction_ready());
        // A real-directory refresh now uses staged preflight even without an
        // mtime. Adopt it without polling the newly started sidecar restore.
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        assert!(matches!(
            app.top_level_grid_view.history_navigation_transition(),
            Some(super::super::HistoryNavigationTransition::Physical(_))
        ));
        while app
            .top_level_grid_view
            .history_navigation_transition()
            .is_some()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "pin refresh preflight did not finish"
            );
            app.poll_collection_history_transition(&ctx);
            std::thread::yield_now();
        }
        // Reproduce the actual failure: the pin consumer starts sidecar
        // restoration, then the normal physical open refuses visible adoption.
        assert!(app.sidecar_restore_active());
        assert!(!app.release_check_interaction_ready());
        assert!(!app.load_folder_with_scan_owned(
            parent.clone(),
            None,
            super::super::OpenRequestOwner::Navigation,
            super::super::StartupListIntent::ExplicitList,
        ));
        assert!(!app.direct_navigation_scan_pending());
        assert_eq!(app.current_folder.as_ref(), Some(&child));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.sidecar_restore_active() {
            assert!(
                std::time::Instant::now() < deadline,
                "sidecar did not finish"
            );
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.current_folder.as_ref(), Some(&child));
        assert!(app.release_check_interaction_ready());
        assert!(app.load_folder_with_scan_owned(
            parent.clone(),
            None,
            super::super::OpenRequestOwner::Navigation,
            super::super::StartupListIntent::ExplicitList,
        ));
        app.finish_direct_navigation_scan_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&parent));
    }

    #[test]
    fn release_interaction_readiness_includes_deferred_video_and_folder_refresh() {
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("pin-source.mp4");
        assert!(app.release_check_interaction_ready());
        app.video_thumb_overrides_dirty_paths.insert(path.clone());
        assert!(!app.release_check_interaction_ready());
        app.video_thumb_overrides_dirty_paths.clear();
        app.folder_refresh_pending = Some(path.into());
        assert!(!app.release_check_interaction_ready());
        app.folder_refresh_pending = None;
        assert!(app.release_check_interaction_ready());
    }
}
