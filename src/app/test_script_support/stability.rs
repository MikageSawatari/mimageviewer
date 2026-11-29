//! Non-destructive projections for the single-root-context nightly vocabulary.
use crate::app::{App, FsPageLoadState};
use crate::test_script::observation::{self, PageIdentity, SurfaceIdentity, SurfaceSnapshot, View};

impl App {
    /// Preserve legacy input observations using the existing exact window identity. This is
    /// only a read adapter; the action owner and detached routing remain unchanged.
    pub(crate) fn test_script_input_surface(&self, ctx: &egui::Context) -> Option<SurfaceIdentity> {
        self.test_script_surface_identity(ctx.viewport_id())
            .or_else(|| {
                let owner = self.test_script_action_owner_for_pass(ctx)?;
                Some(SurfaceIdentity {
                    context_serial: owner.context_serial(),
                    viewport_id: owner.viewport_id(),
                    hwnd: owner.hwnd(),
                    backend_token: owner.backend_token(),
                })
            })
    }

    pub(crate) fn test_script_input_pages(&self) -> Vec<PageIdentity> {
        if self.mounted_viewer_context_id() == Some(self.viewer_context_main()) {
            self.test_script_surface_pages()
        } else {
            self.fullscreen_idx
                .and_then(|i| self.test_script_page_identity(i))
                .into_iter()
                .collect()
        }
    }
    #[cfg(test)]
    pub(crate) fn test_script_grid_handler_for_test(&mut self, ctx: &egui::Context) {
        let _ = self.handle_keyboard(ctx);
    }
    pub(crate) fn test_script_display_viewport(&self) -> egui::ViewportId {
        if self.fullscreen_idx.is_some() && !self.settings.video_in_window_mode {
            self.fullscreen_viewport_id()
        } else {
            egui::ViewportId::ROOT
        }
    }

    pub(crate) fn test_script_surface_identity(
        &self,
        viewport: egui::ViewportId,
    ) -> Option<SurfaceIdentity> {
        let context = self.viewer_context_main();
        if self.mounted_viewer_context_id() != Some(context)
            || viewport != self.test_script_display_viewport()
        {
            return None;
        }
        let witness = eframe::miv_test_script_window_witness::latest(viewport)?;
        Some(SurfaceIdentity {
            context_serial: context.serial(),
            viewport_id: viewport,
            hwnd: witness.hwnd(),
            backend_token: witness.token(),
        })
    }

    pub(crate) fn test_script_page_identity(&self, idx: usize) -> Option<PageIdentity> {
        Some(PageIdentity {
            context_serial: self.mounted_viewer_context_id()?.serial(),
            items_generation: self.items_generation,
            page_index: idx,
            item_identity: self.items.get(idx)?.perf_key(),
        })
    }

    pub(crate) fn test_script_demand_key(&self) -> String {
        format!(
            "{}:{:?}:{:?}:{:?}:{:?}",
            self.items_generation,
            self.fullscreen_idx,
            self.spread_mode,
            self.reading_flow,
            self.reading_direction
        )
    }

    pub(crate) fn test_script_surface_pages(&self) -> Vec<PageIdentity> {
        if self.mounted_viewer_context_id() != Some(self.viewer_context_main()) {
            return Vec::new();
        }
        let Some(idx) = self.fullscreen_idx else {
            return Vec::new();
        };
        if self.reading_flow != crate::settings::ReadingFlow::Paged {
            return Vec::new();
        }
        if let Some(surface) =
            self.test_script_surface_identity(self.test_script_display_viewport())
            && let Some(pages) = observation::demand_pages(&surface, &self.test_script_demand_key())
            && pages
                .iter()
                .all(|p| self.test_script_page_identity(p.page_index).as_ref() == Some(p))
        {
            return pages;
        }
        if !self.spread_mode.is_spread() {
            return self.test_script_page_identity(idx).into_iter().collect();
        }
        // Until the existing composition producer has selected the requested spread, there is
        // no complete page-set evidence. Never infer its missing half from old layout/cache.
        Vec::new()
    }

    pub(crate) fn test_script_surface_observation(&self, ctx: &egui::Context) -> SurfaceSnapshot {
        use crate::app::viewer_context_registry::ContextAsyncOwner as Owner;
        let context_id = self.viewer_context_main();
        let viewport = self.test_script_display_viewport();
        let surface = self.test_script_surface_identity(viewport);
        let pages = self.test_script_surface_pages();
        let mut observed = self
            .with_viewer_context_ref(context_id, |context| {
                let mut observed = context.test_script_stability();
                observed.blockers.extend(
                    context
                        .pending_context_async_owners()
                        .into_iter()
                        .filter(|o| {
                            !matches!(
                                o,
                                Owner::BookCompositionRead
                                    | Owner::FullscreenDecode
                                    | Owner::RawPages
                                    | Owner::FinalAi
                                    | Owner::LocalAdjustment
                                    | Owner::ComicBake
                                    | Owner::EraseInpaint
                                    | Owner::SimilarPreview
                            )
                        })
                        .map(|o| format!("{o:?}")),
                );
                observed
            })
            .unwrap_or_default();
        observed.surface = surface.clone();
        observed.pages = pages.clone();
        observed.input_idle = observation::input_idle();
        observed.foreground = surface.as_ref().is_some_and(|surface| {
            ctx.input_for(viewport, |i| i.viewport().focused) == Some(true)
                && eframe::miv_test_script_window_witness::is_current(
                    viewport,
                    surface.hwnd,
                    surface.backend_token,
                )
                .unwrap_or(false)
                && unsafe {
                    windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as usize as u64
                        == surface.hwnd
                }
        });
        if self.mounted_viewer_context_id() != Some(context_id) {
            return observed;
        }
        let mut block = |condition: bool, name: &str| {
            if condition {
                observed.blockers.push(name.into());
            }
        };
        block(
            !self.initialized
                || self.startup_open_path.is_some()
                || self.startup_open_path_resolve_pending.is_some(),
            "startup_open_pending",
        );
        block(self.indexer_init.overlay_active(), "indexer_overlay");
        if let Some(reason) = self.modal_dialog_block_reason() {
            block(true, reason);
        }
        block(
            viewport == egui::ViewportId::ROOT && self.show_vst3_manager,
            "vst3_manager",
        );
        block(
            self.sidecar_restore_blocks_projected_context(),
            "sidecar_restore",
        );
        block(self.smart_folder_busy(), "smart_folder");
        block(!self.grid_item_input_allowed(), "grid_item_admission");
        block(self.fs_nav_is_locked(), "navigation_lock");
        block(self.fs_nav_deferred_reopen_wait_active(), "deferred_reopen");
        block(
            self.fs_navigation_sequence_blocks_new_target(),
            "navigation_sequence",
        );
        block(
            self.page_turn_presentation_pending(),
            "page_turn_presentation",
        );
        block(self.is_overlay_edit_mode_active(), "overlay_edit_active");
        block(
            self.capture_region_selection.is_some(),
            "capture_region_selection",
        );
        block(self.fs_context_menu_idx.is_some(), "context_menu_open");
        block(self.page_overview.session().is_some(), "page_overview");
        block(self.fs_suppress_enter_close_until_release, "enter_release");
        block(self.compare_view_mode.is_overlay(), "compare_overlay");
        block(
            ctx.viewport_id() == viewport
                && self.fs_overflow_panel_state == crate::app::FsOverflowPanelState::Slideshow
                && ctx.memory(|m| m.focused().is_some()),
            "slideshow_panel_focus",
        );
        block(self.book_composition.is_pending(), "BookCompositionRead");
        let page_indices: Vec<_> = pages.iter().map(|p| p.page_index).collect();
        block(
            self.book_composition_permission
                .test_script_pending_for_pages(&page_indices),
            "book_permission",
        );
        if ctx.viewport_id() == viewport {
            let owner = crate::keyboard_input::cached_keyboard_owner(ctx);
            block(owner.is_none(), "keyboard_owner_unobserved");
            block(
                owner.is_some_and(|o| o.blocks_legacy_keymap_shortcuts()),
                "keyboard_owner",
            );
            block(
                crate::keyboard_input::keyboard_input_permits(ctx)
                    .discrete
                    .is_none(),
                "keyboard_permit",
            );
            block(self.ime_input_active(ctx), "ime_active");
            block(
                self.test_script_pending_text_input_focus(),
                "pending_text_input_focus",
            );
            block(
                self.fullscreen_idx.is_none() && self.folder_pane_blocks_grid_keyboard(),
                "folder_pane_focus",
            );
        }
        for page in &pages {
            let idx = page.page_index;
            let state = self.fs_page_load_state(idx);
            let name = match state {
                FsPageLoadState::NeedsLoad => "NeedsLoad",
                FsPageLoadState::LoadPending => "LoadPending",
                FsPageLoadState::UploadPending => "UploadPending",
                FsPageLoadState::DisplayReady(_) => "DisplayReady",
                FsPageLoadState::LoadFailed => "LoadFailed",
            };
            block(
                matches!(
                    state,
                    FsPageLoadState::NeedsLoad
                        | FsPageLoadState::LoadPending
                        | FsPageLoadState::UploadPending
                ),
                &format!("page_load:{idx}"),
            );
            observed.page_load.push((page.clone(), name.into()));
            block(
                self.final_ai_pending.iter().any(|(k, pending)| {
                    k.edit_key == self.current_edit_result_key(idx)
                        && k.color_ai_hash
                            == crate::app::hash_adjust_color_ai_params(
                                self.effective_params(idx),
                                self.settings.ai_feature_mode,
                                &self.mangajanai_addon.snapshot(),
                            )
                        && !pending.cancel.load(std::sync::atomic::Ordering::Relaxed)
                }),
                &format!("FinalAi:{idx}"),
            );
            block(
                self.final_effect_pending.iter().any(|(k, p)| {
                    !p.cancel.load(std::sync::atomic::Ordering::Relaxed)
                        && *k
                            == self.final_composite_key_for_pixels(
                                self.current_edit_result_key(idx),
                                p.source_size,
                                self.effective_params(idx),
                            )
                }),
                &format!("final_effect:{idx}"),
            );
            block(
                self.current_edit_stage_producer_pending(idx),
                &format!("LocalAdjustment:{idx}"),
            );
            block(
                self.comic_bake_pending.get(&idx).is_some_and(|p| {
                    p.items_gen == self.items_generation
                        && !p.cancel.load(std::sync::atomic::Ordering::Relaxed)
                }),
                &format!("ComicBake:{idx}"),
            );
            block(
                self.erase_inpaint_pending.iter().any(|(k, p)| {
                    k.idx == idx
                        && p.items_generation == self.items_generation
                        && p.path_key == self.page_path_key(idx)
                        && !p.cancel.load(std::sync::atomic::Ordering::Relaxed)
                }),
                &format!("EraseInpaint:{idx}"),
            );
        }
        observed.items_error = self
            .empty_items_reason()
            .map(|r| format!("{r:?}"))
            .unwrap_or_default();
        observed.view = View {
            spread_mode: format!("{:?}", self.spread_mode),
            reading_flow: format!("{:?}", self.reading_flow),
            reading_direction: format!("{:?}", self.reading_direction),
            fit_mode: format!(
                "{:?}",
                self.settings
                    .fullscreen_fit_mode
                    .effective_for_flow(self.reading_flow)
            ),
            specified_scale: self.settings.fullscreen_specified_scale,
            zoom: f64::from(self.fs_zoom),
            rotations: pages
                .into_iter()
                .map(|p| {
                    let rotation = self
                        .rotation_cache
                        .get(&p.page_index)
                        .copied()
                        .or_else(|| self.prepared_composed_rotation(p.page_index))
                        .unwrap_or_default()
                        .degrees();
                    (p, rotation)
                })
                .collect(),
        };
        observed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        ContextResidence, FsCacheEntry, GridItem, StartupListIntent, ZipEnumeratePending,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    #[test]
    fn test_script_stability_reads_root_and_at_rest_pending_without_mount_or_drain() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.video_in_window_mode = true;
        app.settings.edit_restore_prompt_enabled = false;
        app.items = vec![GridItem::Image("failed.png".into())];
        app.fullscreen_idx = Some(0);
        app.fs_cache.insert(0, FsCacheEntry::Failed);
        app.set_empty_items_reason(crate::empty_items_reason::EmptyItemsReason::ZipWorkerLost);
        app.test_script_folder_load_requests = 99;
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let sibling = app.build_window_context_for_test(707, |app| {
            app.pending_auto_fs_open = true;
            app.zip_enumerate_pending = Some(ZipEnumeratePending {
                zip_path: "pending.zip".into(),
                presentation: crate::app::ZipEnumerationPresentation::Existing(
                    StartupListIntent::ExplicitList,
                ),
                input_seq: 0,
                cancel: cancel.clone(),
                rx,
            });
        });
        tx.send(Err("queued terminal result".into())).unwrap();
        let root = app.viewer_context_main();
        let generation = app.items_generation;
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        let observed = app.test_script_surface_observation(&ctx);
        assert_eq!(observed.items_error, "ZipWorkerLost");
        assert_eq!(observed.page_load[0].1, "LoadFailed");
        assert!(
            !observed
                .blockers
                .iter()
                .any(|b| b.contains("ZipEnumeration")
                    || b.contains("auto_fs_open")
                    || b.contains("folder_load_requests")
                    || b.starts_with("page_load:"))
        );
        let sibling_observed = app
            .with_viewer_context_ref(sibling, |context| {
                assert!(context.pending_context_async_owners().contains(
                    &crate::app::viewer_context_registry::ContextAsyncOwner::ZipEnumeration
                ));
                context.test_script_stability()
            })
            .unwrap();
        assert!(
            sibling_observed
                .blockers
                .iter()
                .any(|b| b == "auto_fs_open")
        );
        assert_eq!(
            app.viewer_context_residence(sibling),
            ContextResidence::AtRest
        );
        assert_eq!(app.mounted_viewer_context_id(), Some(root));
        assert_eq!(app.items_generation, generation);
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(
            tx.send(Err("channel was not drained or retired".into()))
                .is_ok()
        );
        // The queued result is still present; observation did not poll or adopt it.
        app.with_viewer_context(sibling, |app| {
            assert_eq!(
                app.zip_enumerate_pending
                    .as_ref()
                    .unwrap()
                    .rx
                    .try_recv()
                    .unwrap()
                    .unwrap_err(),
                "queued terminal result"
            );
        })
        .unwrap();
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn test_script_effective_reading_flow_is_not_the_global_default() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.default_reading_flow = crate::settings::ReadingFlow::Paged;
        app.reading_flow = crate::settings::ReadingFlow::Horizontal;
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        assert_eq!(
            app.test_script_surface_observation(&ctx).view.reading_flow,
            "Horizontal"
        );
        ctx.end_pass().drop_without_applying_deltas();
    }
}
