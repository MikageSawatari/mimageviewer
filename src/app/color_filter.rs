use super::*;

struct ColorScanWorkItem {
    key: crate::color_search::ColorPaletteKey,
    req: LoadRequest,
    pin_source: Option<crate::folder_thumb_pins::FolderPin>,
}

/// The main grid owns replay, independently of the swapped viewer payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorFilterScopeRefresh {
    Fresh(VisibleSelectionPolicy),
    AwaitingListCache(VisibleSelectionPolicy),
}

#[cfg(test)]
thread_local! {
    static COLOR_CANDIDATE_SCAN_COUNT: std::cell::Cell<Option<usize>> = const {
        std::cell::Cell::new(None)
    };
}

/// A thread-local, scoped counter keeps concurrent tests and production state separate.
#[cfg(test)]
pub(super) struct ColorCandidateScanCounter;

#[cfg(test)]
impl ColorCandidateScanCounter {
    pub(super) fn start() -> Self {
        COLOR_CANDIDATE_SCAN_COUNT.with(|count| {
            assert!(count.replace(Some(0)).is_none());
        });
        Self
    }

    pub(super) fn count(&self) -> usize {
        COLOR_CANDIDATE_SCAN_COUNT.with(|count| count.get().unwrap())
    }
}

#[cfg(test)]
impl Drop for ColorCandidateScanCounter {
    fn drop(&mut self) {
        COLOR_CANDIDATE_SCAN_COUNT.with(|count| count.set(None));
    }
}

const COLOR_SCAN_CONFIRM_MISSING_THRESHOLD: usize = 2_000;
const MAX_COLOR_SCAN_MESSAGES_PER_FRAME: usize = 256;

fn color_filter_item_supported(item: &crate::grid_item::GridItem) -> bool {
    item.has_page_data()
        || matches!(item, crate::grid_item::GridItem::Stack { .. })
        || color_filter_representative_supported(item)
}

pub(super) fn color_filter_representative_supported(item: &GridItem) -> bool {
    match item {
        GridItem::ZipFile(_) => true,
        // PdfFile also represents converted EPUBs; do not expand the requested scope.
        GridItem::PdfFile(path) => path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")),
        _ => false,
    }
}

fn color_representative_key(
    item: &GridItem,
    storage_key: &str,
    pin: Option<&crate::folder_thumb_pins::FolderPin>,
    pin_stamp: Option<crate::folder_thumb_pins::FolderPinMutationStamp>,
    depth: u32,
    revision: u64,
) -> String {
    // The root selection plus DB revision identifies cascade selections without UI-thread
    // stat/DB lookups. The worker resolves the canonical #pin: storage suffix as usual.
    // Keep the released Option<FolderPinSource> spelling exactly when no crop
    // exists; wrapping it in FolderPin would invalidate existing pinned palettes.
    let source = pin.map(|pin| &pin.source);
    let mut key = format!(
        "{}|representative:{storage_key:?}#pin:{source:?}|cascade:{:?}:{depth}|thumb:{revision}",
        item.perf_key(),
        pin.and(pin_stamp)
    );
    if let Some(crop) = pin.and_then(|pin| pin.cover_crop) {
        let [x0, y0, x1, y1] = crop.values();
        key.push_str(&format!("|crop:{x0},{y0},{x1},{y1}"));
    }
    key
}

fn color_scan_cache_decision(req: &LoadRequest, cache_decision: CacheDecision) -> CacheDecision {
    if req.pdf_page.is_none() || color_representative_request(req) {
        return cache_decision;
    }
    CacheDecision {
        policy: crate::settings::CachePolicy::Off,
        threshold_ms: cache_decision.threshold_ms,
        size_threshold: cache_decision.size_threshold,
        webp_always: false,
        pdf_always: false,
        zip_always: false,
        cache_book_cover_only: cache_decision.cache_book_cover_only,
    }
}

fn color_representative_request(req: &LoadRequest) -> bool {
    req.cache_key_override
        .as_deref()
        .is_some_and(|key| key.starts_with(CACHE_KEY_ZIP) || key.starts_with(CACHE_KEY_PDF))
}

/// Only parent ZIP/PDF representatives consult catalog on a fresh memory-cache miss.
/// Use a private one-row map so a delayed DB read cannot overwrite a newer grid cache row.
fn color_representative_catalog_cache(
    req: &LoadRequest,
    cache_map: &std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    catalog: Option<&Arc<crate::catalog::CatalogDb>>,
) -> Option<Arc<std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>>> {
    if !color_representative_request(req) || req.catalog_target.is_retired() {
        return None;
    }
    let key = crate::thumb_loader::cache_key_for_request(req)?;
    let fresh = |entry: &crate::catalog::CacheEntry| {
        entry.mtime == req.mtime && entry.file_size == req.file_size
    };
    if cache_map
        .read()
        .ok()
        .is_some_and(|map| map.get(key.as_ref()).is_some_and(fresh))
    {
        return None;
    }
    let entry = match catalog?.load_one(key.as_ref()) {
        Ok(entry) => entry.filter(fresh)?,
        Err(error) => {
            crate::logger::log(format!(
                "color_scan: representative catalog read failed: {error}"
            ));
            return None;
        }
    };
    Some(Arc::new(std::sync::RwLock::new(
        std::collections::HashMap::from([(key.into_owned(), entry)]),
    )))
}

impl App {
    pub(crate) fn invalidate_color_representative(&mut self, idx: usize) {
        // Color filtering belongs to the main grid, outside the swapped viewer payload.
        // A thumbnail completion/reload in another owner must not mutate that grid's scan.
        if self.projected_viewer_context_id() != self.viewer_context_main() {
            return;
        }
        let Some(item) = self
            .items
            .get(idx)
            .filter(|item| color_filter_representative_supported(item))
        else {
            return;
        };
        let revision = self
            .color_filter
            .palettes
            .representative_revisions
            .entry(item.perf_key())
            .or_default();
        *revision = revision.wrapping_add(1);
        self.mark_color_filter_scope_dirty();
    }

    pub(crate) fn color_filter_available_in_current_view(&self) -> bool {
        !self.items_are_drive_list
            && !self.items_are_reading_history_view
            && !self.items_are_global_search_view
            && !self.items_are_tag_view
            && !self.items_are_rating_view
            && !self.favsearch.on_results_grid()
            && !self.tag_view.on_results_grid()
    }

    pub(crate) fn clear_color_filter_for_new_items(&mut self) {
        self.color_filter.clear_for_new_items();
        self.color_filter_scope_refresh_pending = None;
    }

    pub(crate) fn refresh_color_filter_for_scope_change(&mut self, ctx: &egui::Context) {
        self.refresh_color_filter_for_scope_change_with_selection(
            ctx,
            VisibleSelectionPolicy::General,
        );
    }

    pub(crate) fn refresh_color_filter_for_scope_change_with_selection(
        &mut self,
        ctx: &egui::Context,
        selection_policy: VisibleSelectionPolicy,
    ) {
        self.color_filter_scope_refresh_pending = None;
        if self.color_filter.enabled {
            self.color_filter.applied_scope_signature = None;
            self.color_filter.confirmation = None;
            self.color_filter.confirmed_large_scan_scope = None;
            self.ensure_color_scan_for_current_scope_with_selection(ctx, selection_policy);
        }
    }

    pub(crate) fn mark_color_filter_scope_dirty(&mut self) {
        self.mark_color_filter_scope_dirty_with_selection(VisibleSelectionPolicy::General);
    }

    /// Passive metadata publication can leave the candidate scope unchanged.
    /// Keep its applied filter and confirmation until reconciliation checks it.
    pub(crate) fn mark_color_filter_scope_dirty_for_metadata_publication(&mut self) {
        if self.color_filter.enabled {
            self.color_filter_scope_refresh_pending = Some(ColorFilterScopeRefresh::Fresh(
                VisibleSelectionPolicy::MetadataPublication,
            ));
        }
    }

    pub(crate) fn mark_color_filter_scope_dirty_with_selection(
        &mut self,
        selection_policy: VisibleSelectionPolicy,
    ) {
        if !self.color_filter.enabled {
            return;
        }
        self.color_filter.applied_scope_signature = None;
        self.color_filter.confirmation = None;
        self.color_filter.confirmed_large_scan_scope = None;
        self.color_filter_scope_refresh_pending =
            Some(ColorFilterScopeRefresh::Fresh(selection_policy));
    }

    pub(crate) fn confirm_large_color_scan(&mut self, ctx: &egui::Context) {
        let Some(confirmation) = self.color_filter.confirmation.take() else {
            return;
        };
        self.color_filter.confirmed_large_scan_scope = Some(confirmation.scope_signature);
        self.ensure_color_scan_for_current_scope_with_selection(ctx, confirmation.selection_policy);
    }

    pub(crate) fn cancel_large_color_scan_confirmation(&mut self) {
        self.color_filter.confirmation = None;
        self.color_filter.confirmed_large_scan_scope = None;
        self.color_filter.enabled = false;
        self.color_filter.applied_scope_signature = None;
        self.color_filter_scope_refresh_pending = None;
        self.rebuild_visible_indices();
    }

    pub(crate) fn apply_image_color_filter_from_swatch(
        &mut self,
        rgb: [u8; 3],
        ctx: &egui::Context,
    ) {
        // 集約ビュー (タグ / 全文検索 / お気に入り検索 / 閲覧履歴 / レーティング一覧 /
        // ドライブ一覧) では
        // 画像色フィルタは未対応。スウォッチから有効化しても何も絞れず、不活性な
        // チップだけ残るので、案内トーストを出して有効化しない。
        if !self.color_filter_available_in_current_view() {
            self.show_feedback_warning(
                "このビューでは画像色フィルタを使えません (通常フォルダ / サブ展開 / ZIP / PDF で利用できます)"
                    .to_string(),
            );
            return;
        }
        self.color_filter.set_query_rgb(rgb);
        self.color_filter.enabled = true;
        self.color_filter.applied_scope_signature = None;
        self.color_filter_scope_refresh_pending = None;
        self.ensure_color_scan_for_current_scope(ctx);
        self.show_feedback_toast(format!("[画像色 {}]", crate::color_search::hex_rgb(rgb)));
    }

    pub(crate) fn fullscreen_color_palette_for_idx(
        &mut self,
        idx: usize,
    ) -> Option<crate::color_search::Palette> {
        let (key, mtime, file_size) = self.color_identity_for_idx(idx)?;
        if let Some(entry) = self
            .color_filter
            .palettes
            .fresh_entry(&key, mtime, file_size)
        {
            return Some(entry.palette.clone());
        }

        let pixels = match self.fs_cache.get(&idx) {
            Some(crate::fs_animation::FsCacheEntry::Static { pixels, .. }) => Arc::clone(pixels),
            _ => return None,
        };

        let t0 = std::time::Instant::now();
        let palette = crate::color_search::extract_palette_from_color_image(&pixels);
        if crate::perf::is_enabled() {
            crate::perf::event(
                "color",
                "fullscreen_palette",
                Some(&key),
                0,
                &[
                    (
                        "ms",
                        serde_json::Value::from(t0.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("colors", serde_json::Value::from(palette.colors.len())),
                    (
                        "pixels",
                        serde_json::Value::from(
                            pixels.resolution()[0].saturating_mul(pixels.resolution()[1]) as u64,
                        ),
                    ),
                ],
            );
        }
        self.color_filter.palettes.insert(
            key,
            crate::color_search::PaletteEntry {
                mtime,
                file_size,
                palette: palette.clone(),
            },
        );
        Some(palette)
    }

    pub(crate) fn poll_color_scan(&mut self, ctx: &egui::Context) {
        if !self.color_filter.enabled {
            self.color_filter_scope_refresh_pending = None;
        } else if matches!(
            self.color_filter_scope_refresh_pending,
            Some(ColorFilterScopeRefresh::AwaitingListCache(_))
        ) && self.current_color_cache_map.is_none()
            && self.sidecar_restore_active()
        {
            // Missing palettes were already established. Hydration owns the wakeup;
            // do not enumerate candidates or construct requests again while waiting.
            return;
        } else if let Some(refresh) = self.color_filter_scope_refresh_pending.take() {
            let (ColorFilterScopeRefresh::Fresh(selection_policy)
            | ColorFilterScopeRefresh::AwaitingListCache(selection_policy)) = refresh;
            self.ensure_color_scan_for_current_scope_with_selection(ctx, selection_policy);
        }

        let Some(mut pending) = self.color_filter.pending.take() else {
            return;
        };
        let selection_policy = pending.selection_policy;

        let mut finished = None;
        let mut disconnected = false;
        let mut reached_frame_limit = true;
        for _ in 0..MAX_COLOR_SCAN_MESSAGES_PER_FRAME {
            match pending.rx.try_recv() {
                Ok(crate::color_search::ColorScanMessage::Item(item)) => {
                    pending.done = pending.done.saturating_add(1);
                    self.color_filter.palettes.insert(
                        item.key,
                        crate::color_search::PaletteEntry {
                            mtime: item.mtime,
                            file_size: item.file_size,
                            palette: item.palette,
                        },
                    );
                }
                Ok(crate::color_search::ColorScanMessage::Done {
                    scan_id,
                    scope_signature,
                    cancelled,
                }) => {
                    finished = Some((scan_id, scope_signature, cancelled));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    reached_frame_limit = false;
                    break;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    reached_frame_limit = false;
                    break;
                }
            }
        }
        let hit_frame_limit = reached_frame_limit && finished.is_none() && !disconnected;

        if let Some((scan_id, scope_signature, cancelled)) = finished {
            let elapsed_ms = pending.started_at.elapsed().as_secs_f64() * 1000.0;
            // current_scope は Drop 以外でのみ必要 (O(N) なので Drop 時は算出しない)。
            let current_scope = if cancelled || !self.color_filter.enabled {
                None
            } else {
                self.color_current_scope_signature()
            };
            let disposition = crate::color_search::scan_result_disposition(
                cancelled,
                self.color_filter.enabled,
                scan_id,
                self.color_filter.palettes.active_scan_id,
                scope_signature,
                current_scope,
            );
            match disposition {
                crate::color_search::ScanDisposition::Drop => {
                    self.color_filter.applied_scope_signature = None;
                    self.rebuild_visible_indices_with_selection(selection_policy);
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "color",
                            "scan_cancelled",
                            None,
                            0,
                            &[
                                ("scan_id", serde_json::Value::from(scan_id)),
                                ("done", serde_json::Value::from(pending.done)),
                                ("total", serde_json::Value::from(pending.total)),
                                ("ms", serde_json::Value::from(elapsed_ms)),
                            ],
                        );
                    }
                    return;
                }
                crate::color_search::ScanDisposition::Apply => {
                    self.color_filter.applied_scope_signature = Some(scope_signature);
                    self.color_filter.palettes.last_scope_signature = Some(scope_signature);
                    self.rebuild_visible_indices_with_selection(selection_policy);
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "color",
                            "scan_applied",
                            None,
                            0,
                            &[
                                ("scan_id", serde_json::Value::from(scan_id)),
                                ("done", serde_json::Value::from(pending.done)),
                                ("total", serde_json::Value::from(pending.total)),
                                ("ms", serde_json::Value::from(elapsed_ms)),
                            ],
                        );
                    }
                }
                crate::color_search::ScanDisposition::Restart => {
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "color",
                            "scan_stale_scope",
                            None,
                            0,
                            &[
                                ("scan_id", serde_json::Value::from(scan_id)),
                                ("done", serde_json::Value::from(pending.done)),
                                ("total", serde_json::Value::from(pending.total)),
                                ("ms", serde_json::Value::from(elapsed_ms)),
                            ],
                        );
                    }
                    self.ensure_color_scan_for_current_scope_with_selection(ctx, selection_policy);
                }
            }
            ctx.request_repaint();
        } else if disconnected {
            self.color_filter.applied_scope_signature = None;
            self.rebuild_visible_indices_with_selection(selection_policy);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "color",
                    "scan_disconnected",
                    None,
                    0,
                    &[
                        ("done", serde_json::Value::from(pending.done)),
                        ("total", serde_json::Value::from(pending.total)),
                        (
                            "ms",
                            serde_json::Value::from(
                                pending.started_at.elapsed().as_secs_f64() * 1000.0,
                            ),
                        ),
                    ],
                );
            }
        } else if hit_frame_limit {
            ctx.request_repaint();
            self.color_filter.pending = Some(pending);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            self.color_filter.pending = Some(pending);
        }
    }

    pub(crate) fn ensure_color_scan_for_current_scope(&mut self, ctx: &egui::Context) {
        self.ensure_color_scan_for_current_scope_with_selection(
            ctx,
            VisibleSelectionPolicy::General,
        );
    }

    pub(crate) fn ensure_color_scan_for_current_scope_with_selection(
        &mut self,
        ctx: &egui::Context,
        selection_policy: VisibleSelectionPolicy,
    ) {
        if !self.color_filter.enabled {
            return;
        }
        if !self.color_filter_available_in_current_view() {
            self.color_filter.cancel_pending();
            self.color_filter.confirmation = None;
            self.color_filter.confirmed_large_scan_scope = None;
            self.color_filter.applied_scope_signature = None;
            self.rebuild_visible_indices_with_selection(selection_policy);
            return;
        }
        let Some(scope_signature) = self.color_current_scope_signature() else {
            self.color_filter.confirmation = None;
            self.color_filter.confirmed_large_scan_scope = None;
            self.color_filter.applied_scope_signature = None;
            self.rebuild_visible_indices_with_selection(selection_policy);
            return;
        };

        if let Some(pending) = self.color_filter.pending.as_mut()
            && pending.scope_signature == scope_signature
        {
            // Palette extraction is query-independent. A newer request for the
            // same scope owns how its eventual visibility publication selects.
            pending.selection_policy = selection_policy;
            return;
        }

        self.color_filter.cancel_pending();
        let work_items = self.color_missing_work_items();
        if work_items.is_empty() {
            self.color_filter.confirmation = None;
            self.color_filter.confirmed_large_scan_scope = None;
            self.color_filter.applied_scope_signature = Some(scope_signature);
            self.color_filter.palettes.last_scope_signature = Some(scope_signature);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "color",
                    "scan_reuse_all",
                    None,
                    0,
                    &[("scope", serde_json::Value::from(scope_signature))],
                );
            }
            self.rebuild_visible_indices_with_selection(selection_policy);
            return;
        }
        if work_items.len() >= COLOR_SCAN_CONFIRM_MISSING_THRESHOLD
            && self.color_filter.confirmed_large_scan_scope != Some(scope_signature)
        {
            let same_confirmation =
                self.color_filter
                    .confirmation
                    .as_ref()
                    .is_some_and(|confirmation| {
                        confirmation.scope_signature == scope_signature
                            && confirmation.missing == work_items.len()
                    });
            self.color_filter.confirmation = Some(crate::color_search::ColorScanConfirmation {
                scope_signature,
                missing: work_items.len(),
                selection_policy,
            });
            self.color_filter.applied_scope_signature = None;
            self.rebuild_visible_indices_with_selection(selection_policy);
            if !same_confirmation {
                self.show_feedback_warning(format!(
                    "画像色: {} 件のスキャン確認が必要です (画像色メニュー)",
                    work_items.len()
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "color",
                        "scan_confirmation",
                        None,
                        0,
                        &[
                            ("missing", serde_json::Value::from(work_items.len())),
                            ("scope", serde_json::Value::from(scope_signature)),
                        ],
                    );
                }
            }
            ctx.request_repaint();
            return;
        }
        self.color_filter.confirmation = None;
        self.color_filter.confirmed_large_scan_scope = None;

        let Some(cache_map) = self.current_color_cache_map.as_ref().cloned() else {
            self.color_filter.applied_scope_signature = None;
            if self.sidecar_restore_active() {
                // List adoption clears the old cache before its hydration continuation
                // installs the new one. Keep this scope's replay until a later poll
                // can start its missing work; rebuilding here every frame would also
                // repeatedly publish an unfiltered list. Fresh palettes already took
                // the synchronous reuse path above, so they never wait for hydration.
                self.color_filter_scope_refresh_pending =
                    Some(ColorFilterScopeRefresh::AwaitingListCache(selection_policy));
                return;
            }
            // A cacheless settled/unsupported listing has no continuation to wait for.
            self.color_filter_scope_refresh_pending = None;
            self.rebuild_visible_indices_with_selection(selection_policy);
            return;
        };

        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let scan_id = self.color_filter.palettes.active_scan_id.wrapping_add(1);
        self.color_filter.palettes.active_scan_id = scan_id;
        let pending = Box::new(crate::color_search::ColorScanPending {
            scan_id,
            scope_signature,
            total: work_items.len(),
            done: 0,
            cancel: Arc::clone(&cancel),
            rx,
            started_at: std::time::Instant::now(),
            selection_policy,
        });
        let catalog = self.current_color_catalog.clone();
        let thumb_px = self.settings.thumb_px;
        let thumb_quality = self.settings.thumb_quality;
        let cache_decision = CacheDecision::from_settings(&self.settings);
        let stats = Arc::clone(&self.stats);
        let pin_db = self.folder_thumb_pin_db.clone();
        let raw_executor = Arc::clone(&self.raw_develop_executor);
        // サムネ生成と同じ並列度設定に従う (Auto = cores/2)。デコードを並列化しつつ
        // I/O 競合を抑える。
        let threads = self.settings.parallelism.thread_count();
        let total = pending.total;

        if crate::perf::is_enabled() {
            crate::perf::event(
                "color",
                "scan_start",
                None,
                0,
                &[
                    ("scan_id", serde_json::Value::from(scan_id)),
                    ("total", serde_json::Value::from(total)),
                    ("scope", serde_json::Value::from(scope_signature)),
                ],
            );
        }

        match std::thread::Builder::new()
            .name("color-scan".to_string())
            .spawn(move || {
                run_color_scan_worker(
                    scan_id,
                    scope_signature,
                    work_items,
                    cache_map,
                    catalog,
                    thumb_px,
                    thumb_quality,
                    cache_decision,
                    stats,
                    pin_db,
                    raw_executor,
                    threads,
                    cancel,
                    tx,
                );
            }) {
            Ok(_) => {
                self.color_filter.pending = Some(pending);
                ctx.request_repaint();
            }
            Err(e) => {
                crate::logger::log(format!("color_scan: failed to spawn worker: {e}"));
                self.color_filter.applied_scope_signature = None;
                self.rebuild_visible_indices_with_selection(selection_policy);
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "color",
                        "scan_spawn_failed",
                        None,
                        0,
                        &[("total", serde_json::Value::from(total))],
                    );
                }
            }
        }
    }

    pub(crate) fn passes_color_filter_for_scope(
        &self,
        idx: usize,
        scope_signature: Option<crate::color_search::ScanScopeSignature>,
        crop_scope: &crate::cover_auto_crop::CoverAutoCropScope,
    ) -> bool {
        if !self.color_filter.enabled {
            return true;
        }
        let Some(scope_signature) = scope_signature else {
            return true;
        };
        if self.color_filter.applied_scope_signature != Some(scope_signature) {
            return true;
        }
        let Some((key, mtime, file_size)) =
            self.color_identity_for_idx_with_crop_scope(idx, crop_scope)
        else {
            return false;
        };
        let Some(entry) = self
            .color_filter
            .palettes
            .fresh_entry(&key, mtime, file_size)
        else {
            return false;
        };
        crate::color_search::palette_matches(
            &entry.palette,
            self.color_filter.query_lab(),
            self.color_filter.tolerance,
        )
    }

    pub(crate) fn color_current_scope_signature(
        &mut self,
    ) -> Option<crate::color_search::ScanScopeSignature> {
        let indices = self.color_scan_candidate_indices();
        let crop_scope = self.thumbnail_auto_crop_scope();
        if indices.is_empty() {
            return None;
        }
        let mut parts = Vec::with_capacity(indices.len());
        for idx in indices {
            let item = self.items.get(idx)?;
            let key = self
                .color_identity_for_idx_with_crop_scope(idx, &crop_scope)
                .map(|identity| identity.0)
                .unwrap_or_else(|| item.perf_key());
            let (mtime, file_size) = self
                .image_metas
                .get(idx)
                .copied()
                .flatten()
                .unwrap_or((0, 0));
            parts.push((key, mtime, file_size));
        }
        Some(crate::color_search::scan_scope_signature(
            self.color_view_kind(),
            parts
                .iter()
                .map(|(key, mtime, file_size)| (key.as_str(), *mtime, *file_size)),
        ))
    }

    fn color_scan_candidate_indices(&mut self) -> Vec<usize> {
        #[cfg(test)]
        COLOR_CANDIDATE_SCAN_COUNT.with(|count| {
            if let Some(scans) = count.get() {
                count.set(Some(scans + 1));
            }
        });
        let search_filter = self.search_filter.clone();
        let rating_filter = self.effective_rating_filter();
        let rating_filter_active = !self.items_are_drive_list
            && !self.items_are_reading_history_view
            && !rating_filter.iter().all(|&b| b);
        let mut out = Vec::new();
        let content_category_books_root = std::cell::OnceCell::new();
        for i in 0..self.items.len() {
            if !self.smart_folder_rule_qualifies_index(i) {
                continue;
            }
            if !self.items.get(i).is_some_and(color_filter_item_supported) {
                continue;
            }
            if let Some(ref f) = search_filter
                && !f.contains(&i)
            {
                continue;
            }
            if rating_filter_active {
                let stars = self.get_rating(i);
                if let Some(item) = self.items.get(i)
                    && !passes_rating_filter(item, stars, &rating_filter)
                {
                    continue;
                }
            }
            if !self.passes_content_category_filter_with(i, &content_category_books_root) {
                continue;
            }
            if !self.items_are_reading_history_view && !self.passes_facet_filter(i, None) {
                continue;
            }
            out.push(i);
        }
        out
    }

    #[cfg(test)]
    pub(super) fn content_category_color_candidates_for_test(&mut self) -> Vec<usize> {
        self.color_scan_candidate_indices()
    }

    fn color_missing_work_items(&mut self) -> Vec<ColorScanWorkItem> {
        let indices = self.color_scan_candidate_indices();
        let crop_scope = self.thumbnail_auto_crop_scope();
        let mut work = Vec::new();
        for idx in indices {
            let Some((key, req)) =
                self.color_work_identity_for_idx_with_crop_scope(idx, &crop_scope)
            else {
                continue;
            };
            if self
                .color_filter
                .palettes
                .fresh_entry(&key, req.mtime, req.file_size)
                .is_some()
            {
                continue;
            }
            let pin_source = self
                .items
                .get(idx)
                .filter(|item| color_filter_representative_supported(item))
                .and_then(GridItem::container_path)
                .and_then(|path| {
                    self.folder_pin_map
                        .get(&crate::path_key::normalize_keep_drive(path))
                })
                .cloned();
            work.push(ColorScanWorkItem {
                key,
                req,
                pin_source,
            });
        }
        work
    }

    fn color_identity_for_idx(
        &self,
        idx: usize,
    ) -> Option<(crate::color_search::ColorPaletteKey, i64, i64)> {
        self.color_identity_for_idx_with_crop_scope(idx, &self.thumbnail_auto_crop_scope())
    }

    #[cfg(test)]
    fn color_work_identity_for_idx(
        &self,
        idx: usize,
    ) -> Option<(crate::color_search::ColorPaletteKey, LoadRequest)> {
        self.color_work_identity_for_idx_with_crop_scope(idx, &self.thumbnail_auto_crop_scope())
    }

    fn color_identity_for_idx_with_crop_scope(
        &self,
        idx: usize,
        crop_scope: &crate::cover_auto_crop::CoverAutoCropScope,
    ) -> Option<(crate::color_search::ColorPaletteKey, i64, i64)> {
        let item = self.items.get(idx)?;
        if !color_filter_item_supported(item) {
            return None;
        }
        let (mtime, file_size) = self.image_metas.get(idx).copied().flatten()?;
        let key = if color_filter_representative_supported(item) {
            let storage_key = container_cache_base_key(
                item,
                self.use_full_path_cache_keys(),
                Some(self.settings.folder_thumb_sort),
                self.settings.folder_thumb_depth,
            )?;
            let pin = item.container_path().and_then(|path| {
                self.folder_pin_map
                    .get(&crate::path_key::normalize_keep_drive(path))
            });
            let auto = cover_auto_crop_for_item(
                crop_scope,
                item,
                self.archive_source_override.as_deref(),
                self.current_folder.as_deref(),
            )
            .filter(|_| {
                pin.is_none_or(|pin| {
                    let mut probe = LoadRequest {
                        cover_crop: pin.cover_crop,
                        ..Default::default()
                    };
                    match &pin.source {
                        crate::folder_thumb_pins::FolderPinSource::ZipEntry { entry, .. } => {
                            probe.zip_entry = Some(entry.clone())
                        }
                        crate::folder_thumb_pins::FolderPinSource::File { rel, .. } => {
                            probe.path = PathBuf::from(rel)
                        }
                        _ => {}
                    }
                    auto_crop_leaf_allowed(&probe)
                })
            });
            let storage_key = crate::thumb_loader::representative_cache_key_for_policy_with_auto(
                &storage_key,
                self.listing_file_type_visibility(),
                auto,
            );
            color_representative_key(
                item,
                &storage_key,
                pin,
                self.folder_thumb_pin_db
                    .as_ref()
                    .map(|db| db.mutation_stamp()),
                self.settings.folder_thumb_depth,
                self.color_filter
                    .palettes
                    .representative_revisions
                    .get(&item.perf_key())
                    .copied()
                    .unwrap_or(0),
            )
        } else {
            item.perf_key()
        };
        Some((key, mtime, file_size))
    }

    pub(super) fn color_work_identity_for_idx_with_crop_scope(
        &self,
        idx: usize,
        crop_scope: &crate::cover_auto_crop::CoverAutoCropScope,
    ) -> Option<(crate::color_search::ColorPaletteKey, LoadRequest)> {
        let item = self.items.get(idx)?;
        if !color_filter_item_supported(item) {
            return None;
        }
        let (mtime, file_size) = self.image_metas.get(idx).copied().flatten()?;
        let empty_pins = std::collections::HashMap::new();
        let mut req = make_load_request_with_layout(
            item,
            idx,
            mtime,
            file_size,
            false,
            Some(self.pdf_credential_scope()),
            Some(self.settings.folder_thumb_sort),
            self.settings.folder_thumb_depth,
            if color_filter_representative_supported(item) {
                &empty_pins
            } else {
                &self.folder_pin_map
            },
            &self.converted_archive_cache_paths,
            self.archive_source_override.as_deref(),
            self.current_folder.as_deref(),
            self.folder_thumb_pin_db.as_deref(),
            self.video_pin_db.as_ref(),
            self.use_full_path_cache_keys(),
            self.listing_file_type_visibility(),
            crop_scope,
            self.settings.folder_thumb_layout,
            self.items_are_drive_list,
        )?;
        req.relative_page_provenance = self.relative_page_provenance_for_idx(idx);
        self.attach_viewer_thumbnail_context(&mut req);
        Some((
            self.color_identity_for_idx_with_crop_scope(idx, crop_scope)?
                .0,
            req,
        ))
    }

    fn color_view_kind(&self) -> &'static str {
        if self.items_are_global_search_view {
            "global_search"
        } else if self.items_are_tag_view {
            "tag"
        } else if self.items_are_subfolder_expansion_view {
            "subfolder_expansion"
        } else if self.favsearch.on_results_grid() {
            "favsearch"
        } else if self.items_are_reading_history_view {
            "reading_history"
        } else {
            "folder"
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_color_scan_worker(
    scan_id: u64,
    scope_signature: crate::color_search::ScanScopeSignature,
    work_items: Vec<ColorScanWorkItem>,
    cache_map: Arc<
        std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    >,
    catalog: Option<Arc<crate::catalog::CatalogDb>>,
    thumb_px: u32,
    thumb_quality: u8,
    cache_decision: CacheDecision,
    stats: Arc<Mutex<crate::stats::ThumbStats>>,
    pin_db: Option<Arc<crate::folder_thumb_pins::FolderThumbPinDb>>,
    raw_executor: Arc<crate::raw::RawDevelopExecutor>,
    threads: usize,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<crate::color_search::ColorScanMessage>,
) {
    let done = Arc::new(AtomicUsize::new(0));
    let keep_start = Arc::new(AtomicUsize::new(0));
    let keep_end = Arc::new(AtomicUsize::new(usize::MAX));
    let raw_handoff = crate::thumb_loader::RawThumbHandoff::DedicatedWorker(raw_executor);

    // 1 件ぶんの処理。`cache_map` / `catalog` (Mutex<Connection>) / `stats` はいずれも
    // 内部同期されているので複数スレッドから安全に共有できる。`tx` は for_each_with の
    // per-thread clone で渡す (Sender は !Sync のため)。
    let process = |tx: &mut mpsc::Sender<crate::color_search::ColorScanMessage>,
                   mut item: ColorScanWorkItem| {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let mtime = item.req.mtime;
        let file_size = item.req.file_size;
        if let Some(source) = item.pin_source {
            let auto = item.req.auto_cover_crop;
            let container = item.req.path.clone();
            let base_key = item
                .req
                .cache_key_override
                .clone()
                .expect("representative cache key");
            let kind = if base_key.starts_with(CACHE_KEY_PDF) {
                ContainerKindForPin::PdfFile
            } else {
                ContainerKindForPin::ZipFile
            };
            let pins = std::collections::HashMap::from([(
                crate::path_key::normalize_keep_drive(&container),
                source,
            )]);
            let credential = item.req.pdf_credential.clone();
            item.req = apply_folder_thumb_pin(
                item.req,
                &container,
                &base_key,
                false,
                kind,
                &pins,
                &std::collections::HashMap::new(),
                pin_db.as_deref(),
                None,
                None,
            );
            // PdfFile pins read a page of the same PDF. Keep the captured credential.
            if item.req.pdf_page.is_some() {
                item.req.pdf_credential = credential;
            }
            item.req
                .set_auto_cover_crop(auto.filter(|_| auto_crop_leaf_allowed(&item.req)));
        }
        let palette = load_palette_for_request(
            item.req,
            &cache_map,
            catalog.as_ref(),
            thumb_px,
            thumb_quality,
            cache_decision,
            &done,
            &stats,
            &cancel,
            &keep_start,
            &keep_end,
            pin_db.as_deref(),
            &raw_handoff,
        )
        .unwrap_or_default();
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let _ = tx.send(crate::color_search::ColorScanMessage::Item(
            crate::color_search::ColorScanItemResult {
                key: item.key,
                mtime,
                file_size,
                palette,
            },
        ));
    };

    let pool = (threads > 1)
        .then(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .ok()
        })
        .flatten();

    match pool {
        Some(pool) => {
            use rayon::prelude::*;
            // Sender は !Sync なので install クロージャ内で clone せず、事前に clone して move で渡す。
            let tx_pool = tx.clone();
            // pool.install で par_iter を専用プール上で動かす (グローバル rayon プールを
            // 占有してサムネ/補正処理を止めないため)。install は全タスク完了まで block するので、
            // 抜けた時点で Item は全て tx に積まれている (= Done より前)。
            pool.install(move || {
                work_items
                    .into_par_iter()
                    .for_each_with(tx_pool, |tx, item| process(tx, item));
            });
        }
        None => {
            // 並列度 1 / プール生成失敗時は逐次実行にフォールバック。
            let mut tx_seq = tx.clone();
            for item in work_items {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                process(&mut tx_seq, item);
            }
        }
    }

    let _ = tx.send(crate::color_search::ColorScanMessage::Done {
        scan_id,
        scope_signature,
        cancelled: cancel.load(Ordering::Relaxed),
    });
}

#[allow(clippy::too_many_arguments)]
fn load_palette_for_request(
    mut req: LoadRequest,
    cache_map: &Arc<
        std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    >,
    catalog: Option<&Arc<crate::catalog::CatalogDb>>,
    thumb_px: u32,
    thumb_quality: u8,
    cache_decision: CacheDecision,
    done: &Arc<AtomicUsize>,
    stats: &Arc<Mutex<crate::stats::ThumbStats>>,
    cancel: &Arc<AtomicBool>,
    keep_start: &Arc<AtomicUsize>,
    keep_end: &Arc<AtomicUsize>,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    raw_handoff: &crate::thumb_loader::RawThumbHandoff,
) -> Option<crate::color_search::Palette> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    req.priority = false;
    let cache_decision = color_scan_cache_decision(&req, cache_decision);
    if req.pdf_page.is_some() && cache_decision.policy == crate::settings::CachePolicy::Off {
        req.force_cache = false;
    }
    // Pin resolution has already supplied the canonical #pin: key. This lookup stays on
    // the color worker; ordinary images use the shared cache_map -> catalog -> source path.
    let catalog_cache = color_representative_catalog_cache(&req, cache_map, catalog);
    crate::thumb_loader::process_load_request(
        &mut req,
        catalog_cache.as_ref().unwrap_or(cache_map),
        &tx,
        catalog,
        thumb_px,
        thumb_quality,
        128,
        cache_decision,
        done,
        stats,
        Some(cancel),
        keep_start,
        keep_end,
        None,
        pin_db,
        None,
        None,
        Some(raw_handoff),
    );

    let mut image = None;
    while let Ok(msg) = rx.try_recv() {
        if msg.is_canceled() {
            // Transient unavailable pixels must not become an empty, final palette.
            cancel.store(true, Ordering::Release);
            return None;
        }
        if image.is_none() {
            image = msg.into_pixels().map(|pixels| pixels.image);
        }
    }
    image
        .as_ref()
        .map(crate::color_search::extract_palette_from_color_image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn always_cache_decision() -> CacheDecision {
        CacheDecision {
            policy: crate::settings::CachePolicy::Always,
            threshold_ms: 0,
            size_threshold: 0,
            webp_always: true,
            pdf_always: true,
            zip_always: true,
            cache_book_cover_only: false,
        }
    }

    fn representative_app() -> AppTestEnvForTest {
        let mut env = setup_app_for_test();
        let root = env.tmp.path().to_path_buf();
        env.items = vec![
            GridItem::ZipFile(root.join("book.zip")),
            GridItem::PdfFile(root.join("book.PDF")),
        ];
        env.image_metas = vec![Some((10, 20)); 2];
        env
    }

    #[test]
    fn color_representatives_keep_accepted_reader_policy_until_close() {
        let mut env = representative_app();
        let accepted = crate::file_type_visibility::FileTypeVisibility::default();
        env.page_identity_index = std::sync::Arc::new(
            crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
                &env.items,
                None,
                accepted.clone(),
            ),
        );
        let accepted_key = env.color_identity_for_idx(0).unwrap().0;
        env.settings
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Image);
        env.fullscreen_idx = Some(0);

        let (reader_key, reader_request) = env.color_work_identity_for_idx(0).unwrap();
        assert_eq!(reader_key, accepted_key);
        assert_eq!(reader_request.file_type_visibility, accepted);

        env.fullscreen_idx = None;
        let (grid_key, grid_request) = env.color_work_identity_for_idx(0).unwrap();
        assert_ne!(grid_key, accepted_key);
        assert_eq!(
            grid_request.file_type_visibility,
            env.settings.file_type_visibility
        );
    }

    #[test]
    fn color_representatives_share_missing_confirmation_and_pending_visibility() {
        let mut env = representative_app();
        let root = env.tmp.path().to_path_buf();
        env.items = (0..COLOR_SCAN_CONFIRM_MISSING_THRESHOLD)
            .map(|i| {
                if i % 2 == 0 {
                    GridItem::ZipFile(root.join(format!("{i}.zip")))
                } else {
                    GridItem::PdfFile(root.join(format!("{i}.pdf")))
                }
            })
            .collect();
        env.image_metas = vec![Some((10, 20)); env.items.len()];
        env.color_filter.enabled = true;
        let ctx = egui::Context::default();
        let scope = env.color_current_scope_signature();
        assert_eq!(
            env.color_missing_work_items().len(),
            COLOR_SCAN_CONFIRM_MISSING_THRESHOLD
        );
        env.ensure_color_scan_for_current_scope(&ctx);
        assert_eq!(
            env.color_filter.confirmation.as_ref().unwrap().missing,
            COLOR_SCAN_CONFIRM_MISSING_THRESHOLD
        );
        assert!(env.color_filter.pending.is_none());
        assert!(env.passes_color_filter_for_scope(0, scope, &env.thumbnail_auto_crop_scope()));
        assert!(env.passes_color_filter_for_scope(1, scope, &env.thumbnail_auto_crop_scope()));
        env.cancel_large_color_scan_confirmation();
        assert!(!env.color_filter.enabled);
    }

    #[test]
    fn color_representative_pin_reload_and_file_changes_reject_old_results() {
        let mut env = representative_app();
        let original_scope = env.color_current_scope_signature().unwrap();
        for idx in 0..2 {
            let (key, mtime, file_size) = env.color_identity_for_idx(idx).unwrap();
            env.color_filter.palettes.insert(
                key,
                crate::color_search::PaletteEntry {
                    mtime,
                    file_size,
                    palette: Default::default(),
                },
            );
        }
        assert!(env.color_missing_work_items().is_empty());
        env.invalidate_color_representative(0);
        assert_eq!(env.color_missing_work_items().len(), 1);
        let changed_scope = env.color_current_scope_signature().unwrap();
        assert_eq!(
            crate::color_search::scan_result_disposition(
                false,
                true,
                1,
                1,
                original_scope,
                Some(changed_scope)
            ),
            crate::color_search::ScanDisposition::Restart
        );
        let pdf_path = env.items[1].container_path().unwrap().to_path_buf();
        env.folder_pin_map.insert(
            crate::path_key::normalize_keep_drive(&pdf_path),
            crate::folder_thumb_pins::FolderPinSource::PdfPage {
                pdf_rel: String::new(),
                page: 3,
            }
            .into(),
        );
        assert_eq!(env.color_missing_work_items().len(), 2);
        // UI construction must not stat/open this nonexistent PDF, even when pinned.
        assert_eq!(
            env.color_work_identity_for_idx(1).unwrap().1.pdf_page,
            Some(0)
        );
        let pin_key = env.color_identity_for_idx(1).unwrap().0;
        assert!(pin_key.contains("#pin:"));
        env.folder_pin_map.clear();
        assert_ne!(env.color_identity_for_idx(1).unwrap().0, pin_key);
        assert_eq!(env.color_missing_work_items().len(), 1);
        env.image_metas[1] = Some((11, 20));
        assert_eq!(env.color_missing_work_items().len(), 2);
        env.image_metas[1] = Some((10, 21));
        assert_eq!(env.color_missing_work_items().len(), 2);
        env.clear_color_filter_for_new_items();
        assert!(
            env.color_filter
                .palettes
                .representative_revisions
                .is_empty()
        );
    }

    #[cfg(windows)]
    #[test]
    fn color_representative_invalidation_stays_with_main_grid_owner() {
        let mut env = representative_app();
        let items = env.items.clone();
        let sibling = env.build_window_context_for_test(29_010, |owner| {
            owner.items = items;
            owner.image_metas = vec![Some((10, 20)); 2];
        });
        env.color_filter.enabled = true;
        env.color_filter_scope_refresh_pending = None;
        let scope = env.color_current_scope_signature();
        env.with_viewer_context(sibling, |owner| {
            owner.invalidate_color_representative(0);
            assert!(
                owner
                    .color_filter
                    .palettes
                    .representative_revisions
                    .is_empty()
            );
            assert!(owner.color_filter_scope_refresh_pending.is_none());
        })
        .unwrap();
        assert_eq!(env.color_current_scope_signature(), scope);
        env.invalidate_color_representative(0);
        assert_eq!(env.color_filter.palettes.representative_revisions.len(), 1);
        assert!(env.color_filter_scope_refresh_pending.is_some());
    }

    #[test]
    fn cover_auto_color_identity_follows_binding_and_manual_range_without_source_io() {
        let mut app = representative_app();
        let off = app.color_identity_for_idx(0).unwrap().0;
        app.settings.thumb_cover_auto_crop_binding = crate::settings::ReadingDirection::Ltr;
        assert_eq!(app.color_identity_for_idx(0).unwrap().0, off);
        app.settings.thumb_cover_auto_crop = true;
        let ltr = app.color_identity_for_idx(0).unwrap().0;
        assert_ne!(ltr, off);
        assert!(ltr.contains("|autocrop:v4:ltr"));
        app.settings.default_reading_direction = crate::settings::ReadingDirection::Rtl;
        assert_eq!(app.color_identity_for_idx(0).unwrap().0, ltr);
        app.settings.default_reading_direction = crate::settings::ReadingDirection::Ltr;
        assert_eq!(app.color_identity_for_idx(0).unwrap().0, ltr);
        let (_, request) = app.color_work_identity_for_idx(0).unwrap();
        assert_eq!(
            request.auto_cover_crop,
            Some(crate::cover_auto_crop::AutoCropIdentity::new(
                crate::settings::ReadingDirection::Ltr
            ))
        );
        app.settings.thumb_cover_auto_crop_binding = crate::settings::ReadingDirection::Rtl;
        assert_ne!(app.color_identity_for_idx(0).unwrap().0, ltr);
        let path = app.items[0].container_path().unwrap().to_owned();
        app.folder_pin_map.insert(
            crate::path_key::normalize_keep_drive(&path),
            crate::folder_thumb_pins::FolderPin {
                source: crate::folder_thumb_pins::FolderPinSource::ZipEntry {
                    zip_rel: String::new(),
                    entry: "cover.jpg".into(),
                },
                cover_crop: crate::folder_thumb_pins::CoverCrop::new([0, 0, 500_000, 1_000_000])
                    .unwrap(),
            },
        );
        let manual = app.color_identity_for_idx(0).unwrap().0;
        assert!(!manual.contains("|autocrop:"));
        app.settings.thumb_cover_auto_crop_binding = crate::settings::ReadingDirection::Ltr;
        assert_eq!(app.color_identity_for_idx(0).unwrap().0, manual);
    }

    #[test]
    fn favorite_cover_auto_crop_color_keys_and_work_resolve_item_locations() {
        use crate::settings::{FavoriteCoverAutoCropPreference, FavoriteEntry};
        let mut app = setup_app_for_test();
        let root = app.tmp.path().join("photos");
        let mut favorite = FavoriteEntry::new("photos".into(), root.clone());
        favorite.cover_auto_crop = FavoriteCoverAutoCropPreference::Off;
        app.settings.favorites = vec![favorite];
        app.settings.thumb_cover_auto_crop = true;
        app.items = vec![
            GridItem::ZipFile(root.join("book.zip")),
            GridItem::ZipFile(app.tmp.path().join("book.zip")),
        ];
        app.image_metas = vec![Some((17, 23)); 2];
        let scope = app.thumbnail_auto_crop_scope();
        for idx in 0..2 {
            let palette = app
                .color_identity_for_idx_with_crop_scope(idx, &scope)
                .unwrap()
                .0;
            let (work_palette, request) = app
                .color_work_identity_for_idx_with_crop_scope(idx, &scope)
                .unwrap();
            assert_eq!(palette, work_palette);
            assert_eq!(palette.contains("|autocrop:"), idx == 1);
            assert_eq!(request.auto_cover_crop.is_some(), idx == 1);
        }
    }

    #[test]
    fn color_representative_cascade_pin_stamp_changes_identity_without_io() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
            .unwrap();
        let item = GridItem::ZipFile(tmp.path().join("book.zip"));
        let source = crate::folder_thumb_pins::FolderPinSource::ZipDir {
            zip_rel: String::new(),
            dir_prefix: "chapter/".into(),
        };
        let key = |pin: Option<&crate::folder_thumb_pins::FolderPinSource>, stamp| {
            let pin = pin.map(|source: &crate::folder_thumb_pins::FolderPinSource| {
                crate::folder_thumb_pins::FolderPin::from(source.clone())
            });
            color_representative_key(&item, "zipthumb:book.zip", pin.as_ref(), Some(stamp), 3, 0)
        };
        let before = db.mutation_stamp();
        let pinned = key(Some(&source), before);
        db.set(
            &tmp.path().join("book.zip/chapter"),
            &crate::folder_thumb_pins::FolderPinSource::ZipEntry {
                zip_rel: String::new(),
                entry: "chapter/b.png".into(),
            },
        )
        .unwrap();
        assert_ne!(pinned, key(Some(&source), db.mutation_stamp()));
        assert_eq!(key(None, before), key(None, db.mutation_stamp()));
    }

    fn scan_one(
        req: LoadRequest,
        pin_source: Option<crate::folder_thumb_pins::FolderPinSource>,
        entries: std::collections::HashMap<String, crate::catalog::CacheEntry>,
        catalog: Option<Arc<crate::catalog::CatalogDb>>,
    ) -> crate::color_search::Palette {
        let (tx, rx) = mpsc::channel();
        run_test_scan(
            req,
            pin_source,
            Arc::new(std::sync::RwLock::new(entries)),
            catalog,
            always_cache_decision(),
            Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
            Arc::new(AtomicBool::new(false)),
            tx,
        );
        let crate::color_search::ColorScanMessage::Item(result) = rx.recv().unwrap() else {
            panic!("item before done")
        };
        assert!(matches!(
            rx.recv().unwrap(),
            crate::color_search::ColorScanMessage::Done {
                cancelled: false,
                ..
            }
        ));
        result.palette
    }

    #[allow(clippy::too_many_arguments)]
    fn run_test_scan(
        req: LoadRequest,
        pin_source: Option<crate::folder_thumb_pins::FolderPinSource>,
        cache_map: Arc<
            std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
        >,
        catalog: Option<Arc<crate::catalog::CatalogDb>>,
        decision: CacheDecision,
        executor: Arc<crate::raw::RawDevelopExecutor>,
        cancel: Arc<AtomicBool>,
        tx: mpsc::Sender<crate::color_search::ColorScanMessage>,
    ) {
        run_color_scan_worker(
            1,
            2,
            vec![ColorScanWorkItem {
                key: "test".into(),
                req,
                pin_source: pin_source.map(Into::into),
            }],
            cache_map,
            catalog,
            128,
            75,
            decision,
            Arc::new(Mutex::new(crate::stats::ThumbStats::new())),
            None,
            executor,
            1,
            cancel,
            tx,
        );
    }

    #[cfg(windows)]
    fn raw_without_preview() -> PathBuf {
        let path = PathBuf::from("vendor/raw-samples/3196.mos");
        assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        assert!(matches!(
            crate::raw::raw_decoder::preview(crate::raw::RawSource::Path(&path)),
            Err(crate::raw::RawError::NoUsablePreview(_))
        ));
        path
    }

    #[cfg(windows)]
    #[test]
    fn color_raw_zip_representatives_without_preview_develop_with_cache_on_and_off() {
        use std::io::Write;
        let source = raw_without_preview();
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("raw.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file("cover.mos", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&std::fs::read(&source).unwrap()).unwrap();
        zip.finish().unwrap();

        let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
        let raster = crate::thumb_loader::decode_raw_thumbnail_on_worker(
            crate::raw::RawOwnedSource::Path(source.clone()),
            128,
            &executor,
        )
        .unwrap();
        let expected = crate::color_search::extract_palette_from_color_image(
            &crate::thumb_loader::resize_to_display_color_image(
                &raster.image,
                128,
                Some(raster.developed_dims),
            ),
        );
        assert!(!expected.colors.is_empty());

        let request = |path: &Path, zip_entry, cache_key_override| {
            let meta = std::fs::metadata(path).unwrap();
            LoadRequest {
                path: path.to_owned(),
                zip_entry,
                cache_key_override,
                mtime: crate::ui_helpers::mtime_secs(&meta),
                file_size: meta.len() as i64,
                ..Default::default()
            }
        };
        let ordinary = request(&source, None, None);
        let leaf = request(&zip_path, Some("cover.mos".into()), None);
        let parent = request(&zip_path, None, Some("zipthumb:raw.zip".into()));
        let pin = crate::folder_thumb_pins::FolderPinSource::ZipEntry {
            zip_rel: String::new(),
            entry: "cover.mos".into(),
        };
        for policy in [
            crate::settings::CachePolicy::Always,
            crate::settings::CachePolicy::Off,
        ] {
            for (req, pin_source) in [
                (ordinary.clone(), None),
                (leaf.clone(), None),
                (parent.clone(), None),
                (parent.clone(), Some(pin.clone())),
            ] {
                let cache_dir = tempfile::tempdir().unwrap();
                let db = Arc::new(
                    crate::catalog::CatalogDb::open(cache_dir.path(), tmp.path()).unwrap(),
                );
                let cache_map = Arc::new(std::sync::RwLock::new(std::collections::HashMap::<
                    String,
                    crate::catalog::CacheEntry,
                >::new()));
                // A stale parent cache must not supply substitute colors.
                if req.cache_key_override.is_some() && pin_source.is_none() {
                    let stale = cache_entry([0, 255, 0], req.mtime - 1, req.file_size);
                    cache_map
                        .write()
                        .unwrap()
                        .insert("zipthumb:raw.zip".into(), stale.clone());
                    db.save_thumb_bytes(
                        "zipthumb:raw.zip",
                        stale.mtime,
                        stale.file_size,
                        stale.source_dims,
                        &stale.jpeg_data,
                        &stale.cover,
                        stale.auto_material,
                    )
                    .unwrap();
                }
                let mut decision = always_cache_decision();
                decision.policy = policy;
                decision.zip_always = false;
                let (tx, rx) = mpsc::channel();
                run_test_scan(
                    req,
                    pin_source,
                    Arc::clone(&cache_map),
                    Some(Arc::clone(&db)),
                    decision,
                    Arc::clone(&executor),
                    Arc::new(AtomicBool::new(false)),
                    tx,
                );
                let crate::color_search::ColorScanMessage::Item(result) = rx.recv().unwrap() else {
                    panic!("developed palette before Done")
                };
                assert_eq!(result.palette.colors.len(), expected.colors.len());
                for (actual, expected) in result.palette.colors.iter().zip(&expected.colors) {
                    assert_eq!(actual.rgb, expected.rgb);
                    assert_eq!(actual.ratio, expected.ratio);
                }
                assert!(matches!(
                    rx.recv().unwrap(),
                    crate::color_search::ColorScanMessage::Done {
                        cancelled: false,
                        ..
                    }
                ));
                if policy == crate::settings::CachePolicy::Off {
                    assert!(
                        cache_map
                            .read()
                            .unwrap()
                            .values()
                            .all(|entry| entry.mtime != result.mtime)
                    );
                    assert!(
                        db.load_all()
                            .unwrap()
                            .values()
                            .all(|entry| entry.mtime != result.mtime)
                    );
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn color_raw_cancel_retires_queued_develop_without_waiting_for_other_owner() {
        let source = raw_without_preview();
        let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (_other_ticket, other_result) =
            executor.block_one_slot_with_result_for_test(started_tx, release_rx);
        started_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let worker_executor = Arc::clone(&executor);
        let worker_cancel = Arc::clone(&cancel);
        let worker = std::thread::spawn(move || {
            run_test_scan(
                LoadRequest {
                    path: source,
                    ..Default::default()
                },
                None,
                Arc::new(std::sync::RwLock::new(Default::default())),
                None,
                always_cache_decision(),
                worker_executor,
                worker_cancel,
                tx,
            );
        });
        executor.wait_for_queued_job_for_test();
        cancel.store(true, Ordering::Release);
        let done = rx.recv_timeout(std::time::Duration::from_secs(5));
        let running = executor.running_jobs_for_test();
        let waiting = executor.waiting_jobs_for_test();
        release_tx.send(()).unwrap();
        worker.join().unwrap();
        assert!(
            matches!(
                done.unwrap(),
                crate::color_search::ColorScanMessage::Done {
                    cancelled: true,
                    ..
                }
            ),
            "cancellation must send no empty Item, and finish before the unrelated job"
        );
        assert_eq!(
            running, 1,
            "scan cancellation must leave the other owner running"
        );
        assert_eq!(waiting, 0, "canceled scan must retire its queued job");
        assert!(
            other_result
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .is_ok()
        );
        assert!(rx.try_recv().is_err());
    }

    #[cfg(windows)]
    #[test]
    fn color_raw_executor_rejection_never_publishes_empty_final_palette() {
        let source = raw_without_preview();
        let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
        executor.shutdown();
        let (tx, rx) = mpsc::channel();
        run_test_scan(
            LoadRequest {
                path: source,
                ..Default::default()
            },
            None,
            Arc::new(std::sync::RwLock::new(Default::default())),
            None,
            always_cache_decision(),
            executor,
            Arc::new(AtomicBool::new(false)),
            tx,
        );
        assert!(matches!(
            rx.recv().unwrap(),
            crate::color_search::ColorScanMessage::Done {
                cancelled: true,
                ..
            }
        ));
        assert!(rx.try_recv().is_err());
    }

    fn cache_entry(rgb: [u8; 3], mtime: i64, file_size: i64) -> crate::catalog::CacheEntry {
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([rgb[0], rgb[1], rgb[2], 255]),
        ));
        let (jpeg_data, _, _) = crate::catalog::encode_thumb_webp(&image, 8, 100.0).unwrap();
        crate::catalog::CacheEntry {
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: crate::cover_identity::CoverIdentity::Legacy,
            mtime,
            file_size,
            jpeg_data,
            source_dims: Some((8, 8)),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
        }
    }

    #[test]
    fn color_fixed_catalog_hit_with_sparse_memory_and_source_only_preserves_source_pixels() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("image.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255u8, 0, 0, 255]))
            .save(&path)
            .unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let req = LoadRequest {
            path,
            mtime: crate::ui_helpers::mtime_secs(&metadata),
            file_size: metadata.len() as i64,
            ..Default::default()
        };
        let db = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
        let green = cache_entry([0, 255, 0], req.mtime, req.file_size);
        db.save_thumb_bytes(
            "image.png",
            req.mtime,
            req.file_size,
            green.source_dims,
            &green.jpeg_data,
            &crate::cover_identity::CoverIdentity::Legacy,
            green.auto_material,
        )
        .unwrap();
        let palette = scan_one(req.clone(), None, Default::default(), Some(db.clone()));
        assert!(crate::color_search::palette_matches(
            &palette,
            crate::color_search::srgb_to_lab([0, 255, 0]),
            6.0
        ));
        assert!(!crate::color_search::palette_matches(
            &palette,
            crate::color_search::srgb_to_lab([255, 0, 0]),
            6.0
        ));
        assert_eq!(
            db.load_one("image.png").unwrap().unwrap().jpeg_data,
            green.jpeg_data
        );
        let mut source = req;
        source.source_policy = crate::thumb_loader::LoadSourcePolicy::SourceOnly;
        let palette = scan_one(source, None, Default::default(), Some(db));
        assert!(crate::color_search::palette_matches(
            &palette,
            crate::color_search::srgb_to_lab([255, 0, 0]),
            6.0
        ));
        assert!(!crate::color_search::palette_matches(
            &palette,
            crate::color_search::srgb_to_lab([0, 255, 0]),
            6.0
        ));
    }

    #[test]
    fn color_pdf_pinned_representative_reuses_exact_catalog_key_and_memory_wins() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("book.pdf");
        // Source contents must never be read: only the pinned page's cached thumbnail exists.
        std::fs::write(&path, b"not a PDF").unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let req = LoadRequest {
            path: path.clone(),
            pdf_page: Some(0),
            cache_key_override: Some("pdfthumb:book.pdf".into()),
            mtime: crate::ui_helpers::mtime_secs(&metadata),
            file_size: metadata.len() as i64,
            ..Default::default()
        };
        let source = crate::folder_thumb_pins::FolderPinSource::PdfPage {
            pdf_rel: String::new(),
            page: 3,
        };
        let pins = std::collections::HashMap::from([(
            crate::path_key::normalize_keep_drive(&path),
            crate::folder_thumb_pins::FolderPin::from(source.clone()),
        )]);
        let pinned = apply_folder_thumb_pin(
            req.clone(),
            &path,
            "pdfthumb:book.pdf",
            false,
            ContainerKindForPin::PdfFile,
            &pins,
            &Default::default(),
            None,
            None,
            None,
        );
        assert_eq!(pinned.pdf_page, Some(3));
        let key = crate::thumb_loader::cache_key_for_request(&pinned)
            .unwrap()
            .into_owned();
        assert!(key.contains("#pin:"));
        let db = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
        db.set_pdf_meta("book.pdf", req.mtime, req.file_size, 4, false)
            .unwrap();
        let blue = cache_entry([0, 0, 255], pinned.mtime, pinned.file_size);
        db.save_thumb_bytes(
            &key,
            pinned.mtime,
            pinned.file_size,
            blue.source_dims,
            &blue.jpeg_data,
            &crate::cover_identity::CoverIdentity::Legacy,
            blue.auto_material,
        )
        .unwrap();
        let palette = scan_one(
            req.clone(),
            Some(source.clone()),
            Default::default(),
            Some(Arc::clone(&db)),
        );
        assert!(crate::color_search::palette_matches(
            &palette,
            crate::color_search::srgb_to_lab([0, 0, 255]),
            6.0
        ));
        let red = cache_entry([255, 0, 0], pinned.mtime, pinned.file_size);
        let memory = scan_one(
            req,
            Some(source),
            std::collections::HashMap::from([(key, red)]),
            Some(db),
        );
        assert!(crate::color_search::palette_matches(
            &memory,
            crate::color_search::srgb_to_lab([255, 0, 0]),
            6.0
        ));
        assert!(!crate::color_search::palette_matches(
            &memory,
            crate::color_search::srgb_to_lab([0, 0, 255]),
            6.0
        ));
    }

    #[test]
    fn color_pdf_representative_reads_memory_and_catalog_cache_and_preserves_failure_behavior() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("nonexistent.pdf");
        let req = LoadRequest {
            path,
            pdf_page: Some(0),
            cache_key_override: Some("pdfthumb:nonexistent.pdf".into()),
            mtime: 10,
            file_size: 20,
            ..Default::default()
        };
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([128, 24, 40, 255]),
        ));
        let (bytes, _, _) = crate::catalog::encode_thumb_webp(&image, 8, 100.0).unwrap();
        let entry = crate::catalog::CacheEntry {
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: crate::cover_identity::CoverIdentity::Legacy,
            mtime: 10,
            file_size: 20,
            jpeg_data: bytes.clone(),
            source_dims: Some((8, 8)),
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
        };
        let memory = scan_one(
            req.clone(),
            None,
            std::collections::HashMap::from([("pdfthumb:nonexistent.pdf".into(), entry)]),
            None,
        );
        assert!(crate::color_search::palette_matches(
            &memory,
            crate::color_search::srgb_to_lab([128, 24, 40]),
            6.0
        ));
        let db = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
        // Keep this headless cache test out of the PDF metadata catch-up queue.
        db.set_pdf_meta("nonexistent.pdf", 10, 20, 1, false)
            .unwrap();
        assert!(
            db.save_thumb_bytes(
                "pdfthumb:nonexistent.pdf",
                10,
                20,
                Some((8, 8)),
                &bytes,
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic
            )
            .unwrap()
        );
        let catalog = scan_one(req, None, Default::default(), Some(db));
        assert!(crate::color_search::palette_matches(
            &catalog,
            crate::color_search::srgb_to_lab([128, 24, 40]),
            6.0
        ));
        let failed = scan_one(
            LoadRequest {
                path: tmp.path().join("missing.zip"),
                cache_key_override: Some("zipthumb:missing.zip".into()),
                ..Default::default()
            },
            None,
            Default::default(),
            None,
        );
        assert!(failed.colors.is_empty());
        assert!(!crate::color_search::palette_matches(
            &failed, [0.0; 3], 60.0
        ));
    }

    #[test]
    fn color_zip_representative_decodes_only_selected_cover_and_rejects_stale_cache() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("book.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (name, rgb) in [("a.png", [255, 0, 0]), ("b.png", [0, 0, 255])] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                8,
                8,
                image::Rgba([rgb[0], rgb[1], rgb[2], 255]),
            ));
            let mut png = std::io::Cursor::new(Vec::new());
            image.write_to(&mut png, image::ImageFormat::Png).unwrap();
            zip.write_all(png.get_ref()).unwrap();
        }
        zip.finish().unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        let req = LoadRequest {
            path,
            cache_key_override: Some("zipthumb:book.zip".into()),
            mtime: crate::ui_helpers::mtime_secs(&meta),
            file_size: meta.len() as i64,
            ..Default::default()
        };
        let green = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([0, 255, 0, 255]),
        ));
        let (bytes, _, _) = crate::catalog::encode_thumb_webp(&green, 8, 100.0).unwrap();
        let entry = crate::catalog::CacheEntry {
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: crate::cover_identity::CoverIdentity::Legacy,
            mtime: req.mtime - 1,
            file_size: req.file_size,
            jpeg_data: bytes,
            source_dims: None,
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
        };
        let db = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
        db.save_thumb_bytes(
            "zipthumb:book.zip",
            entry.mtime,
            entry.file_size,
            entry.source_dims,
            &entry.jpeg_data,
            &crate::cover_identity::CoverIdentity::Legacy,
            entry.auto_material,
        )
        .unwrap();
        let cover = scan_one(
            req.clone(),
            None,
            std::collections::HashMap::from([("zipthumb:book.zip".into(), entry)]),
            Some(db),
        );
        let matches = |palette: &crate::color_search::Palette, rgb| {
            crate::color_search::palette_matches(
                palette,
                crate::color_search::srgb_to_lab(rgb),
                6.0,
            )
        };
        assert!(matches(&cover, [255, 0, 0]));
        assert!(!matches(&cover, [0, 0, 255]));
        let pinned = scan_one(
            req,
            Some(crate::folder_thumb_pins::FolderPinSource::ZipEntry {
                zip_rel: String::new(),
                entry: "b.png".into(),
            }),
            Default::default(),
            None,
        );
        assert!(matches(&pinned, [0, 0, 255]));
        assert!(!matches(&pinned, [255, 0, 0]));
    }

    #[test]
    fn color_filter_targets_images_stacks_and_zip_pdf_representatives() {
        assert!(color_filter_item_supported(
            &crate::grid_item::GridItem::Image(PathBuf::from("a.jpg"))
        ));
        assert!(color_filter_item_supported(
            &crate::grid_item::GridItem::ZipImage {
                zip_path: PathBuf::from("book.zip"),
                entry_name: "page.jpg".to_string(),
            }
        ));
        assert!(color_filter_item_supported(
            &crate::grid_item::GridItem::PdfPage {
                pdf_path: PathBuf::from("book.pdf"),
                page_num: 0,
                content_type: None,
            }
        ));
        assert!(color_filter_item_supported(
            &crate::grid_item::GridItem::Stack {
                key: "a".to_string(),
                representative: PathBuf::from("a001.jpg"),
                count: 2,
            }
        ));

        assert!(!color_filter_item_supported(
            &crate::grid_item::GridItem::Folder(PathBuf::from("dir"))
        ));
        assert!(!color_filter_item_supported(
            &crate::grid_item::GridItem::Video(PathBuf::from("clip.mp4"))
        ));
        assert!(color_filter_item_supported(
            &crate::grid_item::GridItem::ZipFile(PathBuf::from("book.zip"))
        ));
        assert!(color_filter_item_supported(
            &crate::grid_item::GridItem::PdfFile(PathBuf::from("book.pdf"))
        ));
        for item in [
            GridItem::PdfFile(PathBuf::from("book.epub")),
            GridItem::ConvertibleArchive {
                path: PathBuf::from("book.rar"),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::Audio(PathBuf::from("song.mp3")),
        ] {
            assert!(!color_filter_item_supported(&item));
        }
    }

    #[test]
    fn pdf_color_scan_miss_does_not_write_thumbnail_cache() {
        let decision = always_cache_decision();
        let pdf_req = LoadRequest {
            pdf_page: Some(0),
            ..Default::default()
        };
        let image_req = LoadRequest::default();
        let representative = LoadRequest {
            cache_key_override: Some("pdfthumb:book.pdf#pin:page3".into()),
            ..pdf_req.clone()
        };
        assert!(
            color_scan_cache_decision(&representative, decision).should_cache(
                Path::new("book.pdf"),
                1,
                0.0,
                0.0
            )
        );

        assert!(decision.should_cache(Path::new("book.pdf"), 1, 0.0, 0.0));
        assert!(!color_scan_cache_decision(&pdf_req, decision).should_cache(
            Path::new("book.pdf"),
            1,
            0.0,
            0.0,
        ));
        assert!(
            color_scan_cache_decision(&image_req, decision).should_cache(
                Path::new("image.jpg"),
                1,
                0.0,
                0.0,
            )
        );
    }

    #[test]
    fn section1741_color_late_pin_catalog_read_keeps_captured_admission() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let work = crate::catalog::CatalogWork::capture(&cache);
        let req = LoadRequest {
            catalog_target: crate::thumb_loader::RequestCatalog::Parent {
                row: crate::thumb_loader::ParentRow {
                    source: temp.path().join("book.zip"),
                    folder: temp.path().to_owned(),
                    row_key: "zipthumb:book.zip".into(),
                },
                work: work.clone(),
            }
            .for_pinned(),
            cache_key_override: Some("zipthumb:book.zip#pin:entry".into()),
            mtime: 1,
            file_size: 2,
            ..Default::default()
        };
        crate::catalog::delete_all_cache(&cache);
        let fixed = Arc::new(
            crate::catalog::CatalogDb::open(&cache, Path::new("__search_results__")).unwrap(),
        );
        let entry = cache_entry([0, 255, 0], 1, 2);
        fixed
            .save_thumb_bytes(
                req.cache_key_override.as_deref().unwrap(),
                1,
                2,
                entry.source_dims,
                &entry.jpeg_data,
                &crate::cover_identity::CoverIdentity::Legacy,
                entry.auto_material,
            )
            .unwrap();
        assert!(req.catalog_target.is_retired());
        assert!(
            color_representative_catalog_cache(&req, &Default::default(), Some(&fixed)).is_none()
        );
    }

    #[test]
    fn section1741_color_pinned_zip_ignores_existing_unpinned_parent_row() {
        late_pin_color_scan_uses_fixed(false, true);
    }

    #[test]
    fn section1741_color_pinned_zip_saves_fixed_without_unpinned_parent_row() {
        late_pin_color_scan_uses_fixed(false, false);
    }

    #[test]
    fn section1741_color_pinned_pdf_ignores_existing_unpinned_parent_row() {
        late_pin_color_scan_uses_fixed(true, true);
    }

    #[test]
    fn section1741_color_pinned_pdf_saves_fixed_without_unpinned_parent_row() {
        late_pin_color_scan_uses_fixed(true, false);
    }

    fn late_pin_color_scan_uses_fixed(pdf: bool, seed_unpinned: bool) {
        use crate::thumb_loader::RequestCatalog;
        use std::io::Write;

        // Both released MultiParent color-filter entry points admit without resolving pins.
        for smart in [false, true] {
            let mut app = setup_app_for_test();
            let parent = app.tmp.path().join("F01");
            std::fs::create_dir(&parent).unwrap();
            let path = parent.join(if pdf { "book.pdf" } else { "book.zip" });
            if pdf {
                // Rendering is supplied at the normal worker boundary below.
                std::fs::write(&path, b"fake PDF backend source").unwrap();
            } else {
                let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
                for (name, rgb) in [("cover.png", [255, 0, 0]), ("pinned.png", [0, 0, 255])] {
                    zip.start_file(name, zip::write::SimpleFileOptions::default())
                        .unwrap();
                    let mut png = std::io::Cursor::new(Vec::new());
                    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                        16,
                        12,
                        image::Rgb(rgb),
                    ))
                    .write_to(&mut png, image::ImageFormat::Png)
                    .unwrap();
                    zip.write_all(png.get_ref()).unwrap();
                }
                zip.finish().unwrap();
            }
            let stamp = crate::catalog::file_stamp(&std::fs::metadata(&path).unwrap());
            app.current_folder = Some(if smart {
                super::super::smart_folder::smart_folder_synthetic_path(uuid::Uuid::new_v4())
            } else {
                subfolder_expansion_synthetic_path()
            });
            app.items_are_subfolder_expansion_view = !smart;
            app.items = vec![if pdf {
                GridItem::PdfFile(path.clone())
            } else {
                GridItem::ZipFile(path.clone())
            }];
            app.image_metas = vec![Some(stamp)];
            let pin = if pdf {
                crate::folder_thumb_pins::FolderPinSource::PdfPage {
                    pdf_rel: String::new(),
                    page: 2,
                }
            } else {
                crate::folder_thumb_pins::FolderPinSource::ZipEntry {
                    zip_rel: String::new(),
                    entry: "pinned.png".into(),
                }
            };
            app.folder_pin_map.insert(
                crate::path_key::normalize_keep_drive(&path),
                pin.clone().into(),
            );
            assert_eq!(app.thumb_storage_scope(), ThumbStorageScope::MultiParent);
            let (_, req) = app.color_work_identity_for_idx(0).unwrap();
            let RequestCatalog::Parent { row, work } = &req.catalog_target else {
                panic!("color admission must defer pin resolution");
            };
            let row_key = row.row_key.clone();
            let work = work.clone();
            let original_key = crate::thumb_loader::cache_key_for_request(&req)
                .unwrap()
                .into_owned();
            assert_eq!(
                req.parent_request_key.as_deref(),
                Some(original_key.as_str())
            );
            let parent_db = seed_unpinned.then(|| work.open(&parent).unwrap());
            let green = cache_entry([0, 255, 0], stamp.0, stamp.1);
            if let Some(db) = &parent_db {
                db.save_thumb_bytes(
                    &row_key,
                    stamp.0,
                    stamp.1,
                    green.source_dims,
                    &green.jpeg_data,
                    &crate::cover_identity::CoverIdentity::Legacy,
                    green.auto_material,
                )
                .unwrap();
            }
            let fixed = Arc::new(work.open(app.current_folder.as_deref().unwrap()).unwrap());
            let pinned = apply_folder_thumb_pin(
                req.clone(),
                &path,
                &original_key,
                false,
                if pdf {
                    ContainerKindForPin::PdfFile
                } else {
                    ContainerKindForPin::ZipFile
                },
                &app.folder_pin_map,
                &Default::default(),
                None,
                None,
                None,
            );
            let RequestCatalog::Fixed {
                work: Some(pin_work),
            } = &pinned.catalog_target
            else {
                panic!("resolved pin must use the list's Fixed catalog");
            };
            assert_eq!(pin_work.identity(), work.identity());
            assert!(pinned.parent_row.is_none());
            assert_eq!(pinned.parent_request_key, req.parent_request_key);
            let pinned_key = crate::thumb_loader::cache_key_for_request(&pinned)
                .unwrap()
                .into_owned();
            assert!(pinned_key.contains("#pin:"));
            let scan = || scan_one(req, Some(pin), Default::default(), Some(fixed.clone()));
            let palette = if pdf {
                crate::thumb_loader::with_test_pdf_render_result(
                    crate::pdf_loader::RenderResult {
                        image: image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                            16,
                            12,
                            image::Rgb([0, 0, 255]),
                        )),
                        content_type: crate::pdf_loader::PdfPageContentType::Vector,
                        page_count: 3,
                        page_size_points: crate::pdf_loader::PdfPageSizePoints {
                            width: 160.0,
                            height: 120.0,
                        },
                    },
                    scan,
                )
            } else {
                scan()
            };
            assert!(crate::color_search::palette_matches(
                &palette,
                crate::color_search::srgb_to_lab([0, 0, 255]),
                6.0
            ));
            assert!(!crate::color_search::palette_matches(
                &palette,
                crate::color_search::srgb_to_lab([0, 255, 0]),
                6.0
            ));
            assert!(!crate::color_search::palette_matches(
                &palette,
                crate::color_search::srgb_to_lab([255, 0, 0]),
                6.0
            ));
            let saved = fixed
                .load_one(&pinned_key)
                .unwrap()
                .expect("pinned row saved to Fixed");
            assert_eq!((saved.mtime, saved.file_size), stamp);
            assert!(fixed.load_one(&row_key).unwrap().is_none());
            assert!(fixed.load_one(&original_key).unwrap().is_none());
            if let Some(db) = &parent_db {
                let rows = db.load_all().unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[&row_key].jpeg_data, green.jpeg_data);
                assert_eq!((rows[&row_key].mtime, rows[&row_key].file_size), stamp);
            } else {
                assert!(!crate::catalog::db_path_for(work.identity().0, &parent).exists());
            }
        }
    }

    #[test]
    fn color_request_admission_keeps_projected_viewer_ticket() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.items = vec![GridItem::PdfPage {
            pdf_path: PathBuf::from(r"C:\books\shared.pdf"),
            page_num: 0,
            content_type: None,
        }];
        app.image_metas = vec![Some((10, 20))];
        let (_, request) = app.color_work_identity_for_idx(0).unwrap();
        assert!(request.pdf_render_validity.same_request(
            &crate::pdf_loader::PdfRenderValidity::Viewer(app.pdf_render_epoch.snapshot())
        ));
        assert_eq!(request.items_gen, app.items_generation);
        app.bump_render_epoch_only();
        assert!(request.pdf_render_validity.is_stale());
    }
}

#[cfg(test)]
mod cover_crop_identity_tests {
    use super::*;
    use crate::folder_thumb_pins::{CoverCrop, FolderPin, FolderPinSource};

    #[test]
    fn color_representative_no_crop_keys_preserve_released_literal_spelling() {
        // Literal output of color_representative_key at c4e92e5df, before FolderPin.
        // A relative filename keeps the production perf_key identical on every OS.
        let item = GridItem::PdfFile(PathBuf::from("book.pdf"));
        let pin = FolderPin::from(FolderPinSource::PdfPage {
            pdf_rel: String::new(),
            page: 1,
        });
        assert_eq!(
            color_representative_key(&item, "pdfthumb:book.pdf", Some(&pin), None, 3, 0),
            r##"pdffile::book.pdf|representative:"pdfthumb:book.pdf"#pin:Some(PdfPage { pdf_rel: "", page: 1 })|cascade:None:3|thumb:0"##
        );
        assert_eq!(
            color_representative_key(&item, "pdfthumb:book.pdf", None, None, 3, 0),
            r##"pdffile::book.pdf|representative:"pdfthumb:book.pdf"#pin:None|cascade:None:3|thumb:0"##
        );
    }

    #[test]
    fn cover_crop_color_filter_identity_tracks_range_changes_on_the_same_page() {
        let item = GridItem::PdfFile(PathBuf::from("C:/books/book.pdf"));
        let mut pin = FolderPin::from(FolderPinSource::PdfPage {
            pdf_rel: String::new(),
            page: 1,
        });
        let key = |pin: &FolderPin| {
            color_representative_key(&item, "pdfthumb:book.pdf", Some(pin), None, 3, 0)
        };
        let original = key(&pin);
        pin.cover_crop = CoverCrop::new([0, 0, 500_000, 1_000_000]).unwrap();
        let first = key(&pin);
        assert_ne!(first, original);
        pin.cover_crop = CoverCrop::new([500_000, 0, 1_000_000, 1_000_000]).unwrap();
        assert_ne!(key(&pin), first);
        pin.cover_crop = None;
        assert_eq!(key(&pin), original);
    }
}
