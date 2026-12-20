//! Read-only App adapters for the opt-in UI smoke-test protocol.
//!
//! This module observes the existing viewer-context registry and detached host
//! claims. It does not mount a context, allocate a window identity, or advance a
//! lifecycle transition.

use super::raw_page_store::RawPageLoadState;
use super::{App, ContextResidence, DetachedWindowState, FsCacheEntry, GridItem};
use crate::test_script::TestScriptWindowPresentation;

mod stability;

fn test_script_window_presentation(
    window_id: Option<u64>,
    state: Option<DetachedWindowState>,
    residence: ContextResidence,
    has_frozen_view: bool,
) -> TestScriptWindowPresentation {
    match (window_id, state) {
        (None, _) => TestScriptWindowPresentation::Root,
        (Some(_), Some(DetachedWindowState::Parked))
            if residence == ContextResidence::AtRest && has_frozen_view =>
        {
            TestScriptWindowPresentation::PassiveDeferredFrozen
        }
        (Some(_), Some(DetachedWindowState::ParkedLive)) => {
            TestScriptWindowPresentation::ParkedLiveImmediate
        }
        (Some(_), Some(DetachedWindowState::Active)) => {
            TestScriptWindowPresentation::ActiveImmediate
        }
        (Some(_), _) => TestScriptWindowPresentation::Other,
    }
}

fn test_script_native_host_style(
    role: &str,
    viewport: String,
    hwnd: u64,
    backend_token: Option<u64>,
) -> Option<crate::test_script::TestScriptHostStyle> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongPtrW, IsIconic,
        IsWindow, IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
    };

    if hwnd == 0 || !unsafe { IsWindow(Some(HWND(hwnd as usize as *mut _))) }.as_bool() {
        return None;
    }
    let native = HWND(hwnd as usize as *mut _);
    let ex_style = unsafe { GetWindowLongPtrW(native, GWL_EXSTYLE) } as u32;
    let owner = unsafe { GetWindow(native, GW_OWNER) }.unwrap_or_default();
    let foreground = unsafe { GetForegroundWindow() };
    Some(crate::test_script::TestScriptHostStyle {
        role: role.to_owned(),
        window_id: None,
        presentation: TestScriptWindowPresentation::Other,
        viewport,
        viewport_id: None,
        hwnd,
        backend_token,
        topmost: ex_style & WS_EX_TOPMOST.0 != 0,
        noactivate: ex_style & WS_EX_NOACTIVATE.0 != 0,
        minimized: unsafe { IsIconic(native) }.as_bool(),
        visible: unsafe { IsWindowVisible(native) }.as_bool(),
        owner_hwnd: owner.0 as usize as u64,
        foreground_hwnd: foreground.0 as usize as u64,
    })
}

fn test_script_egui_host_style(
    role: &str,
    viewport_id: egui::ViewportId,
) -> Option<crate::test_script::TestScriptHostStyle> {
    let witness = eframe::miv_test_script_window_witness::latest(viewport_id)?;
    let current = eframe::miv_test_script_window_witness::is_current(
        viewport_id,
        witness.hwnd(),
        witness.token(),
    )
    .ok()?;
    if !current {
        return None;
    }
    let mut style = test_script_native_host_style(
        role,
        format!("{viewport_id:?}"),
        witness.hwnd(),
        Some(witness.token()),
    )?;
    style.viewport_id = Some(viewport_id);
    Some(style)
}

fn test_script_detached_host_ids(
    parked_or_live: impl IntoIterator<Item = u64>,
    active: Option<u64>,
) -> Vec<u64> {
    let mut ids = parked_or_live.into_iter().collect::<Vec<_>>();
    ids.extend(active);
    ids.sort_unstable();
    ids.dedup();
    ids
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TestScriptActivePaintOwner {
    Root,
    Detached {
        window_id: u64,
        viewport_id: egui::ViewportId,
    },
}

fn test_script_active_detached_target_matches(
    app: &App,
    window_id: u64,
    viewport_id: egui::ViewportId,
    owner: &crate::test_script::TestScriptWindowIdentity,
) -> bool {
    app.active_detached_window_id() == Some(window_id)
        && app
            .test_script_window_identity(window_id, viewport_id)
            .as_ref()
            == Some(owner)
}

fn test_script_active_paint_owner(
    active_window_id: Option<u64>,
    expected_viewport_id: egui::ViewportId,
    painted_viewport_id: egui::ViewportId,
) -> Option<TestScriptActivePaintOwner> {
    match active_window_id {
        None if painted_viewport_id == egui::ViewportId::ROOT => {
            Some(TestScriptActivePaintOwner::Root)
        }
        Some(window_id) if painted_viewport_id == expected_viewport_id => {
            Some(TestScriptActivePaintOwner::Detached {
                window_id,
                viewport_id: painted_viewport_id,
            })
        }
        None | Some(_) => None,
    }
}

impl App {
    pub(crate) fn test_script_host_styles(&self) -> Vec<crate::test_script::TestScriptHostStyle> {
        let mut styles = Vec::new();
        if let Some(root) = test_script_egui_host_style("root", egui::ViewportId::ROOT) {
            styles.push(root);
        }
        let detached_ids = test_script_detached_host_ids(
            self.detached_image_windows.iter().map(|window| window.id),
            self.active_detached_window_id(),
        );
        for window_id in detached_ids {
            let viewport_id = Self::detached_image_window_viewport_id(window_id);
            if let Some(mut style) = test_script_egui_host_style("detached", viewport_id) {
                style.window_id = Some(window_id);
                style.presentation = match self.detached_window_state(window_id) {
                    Some(DetachedWindowState::Parked)
                        if self
                            .detached_image_windows
                            .iter()
                            .any(|w| w.id == window_id) =>
                    {
                        TestScriptWindowPresentation::PassiveDeferredFrozen
                    }
                    Some(DetachedWindowState::ParkedLive) => {
                        TestScriptWindowPresentation::ParkedLiveImmediate
                    }
                    Some(DetachedWindowState::Active) => {
                        TestScriptWindowPresentation::ActiveImmediate
                    }
                    _ => TestScriptWindowPresentation::Other,
                };
                styles.push(style);
            }
        }
        let fullscreen_id = self
            .fs_viewport_output
            .map(|output| output.viewport_id())
            .unwrap_or_else(|| self.fullscreen_viewport_id());
        if self.fs_viewport_output.is_some()
            && !styles
                .iter()
                .any(|style| style.viewport == format!("{fullscreen_id:?}"))
            && let Some(style) = test_script_egui_host_style("fullscreen", fullscreen_id)
        {
            styles.push(style);
        }
        let preview_id = egui::ViewportId::from_hash_of("details_thumbnail_tooltip");
        if self.details_hover_thumb_viewport_open
            && let Some(style) = test_script_egui_host_style("preview", preview_id)
        {
            styles.push(style);
        }
        if let Some(FsCacheEntry::Video { player, .. }) =
            self.fullscreen_idx.and_then(|idx| self.fs_cache.get(&idx))
        {
            if let Some(style) = test_script_native_host_style(
                "presenter",
                String::new(),
                player.native_presenter_hwnd(),
                None,
            ) {
                styles.push(style);
            }
            if let Some(style) =
                test_script_native_host_style("hud", String::new(), player.native_hud_hwnd(), None)
            {
                styles.push(style);
            }
        }
        styles
    }

    pub(crate) fn test_script_pointer_show_owner(
        &self,
        window_id: u64,
        viewport_id: egui::ViewportId,
    ) -> Option<crate::test_script::pointer_input::ShowOwner> {
        let mounted_context = self.mounted_viewer_context_id()?;
        if self.active_detached_window_id() != Some(window_id) {
            return None;
        }
        let identity = self.test_script_window_identity(window_id, viewport_id)?;
        if identity.context_serial() != mounted_context.serial() {
            return None;
        }
        let items_generation =
            self.with_viewer_context_ref(mounted_context, |context| context.items_generation())?;
        Some(crate::test_script::pointer_input::ShowOwner {
            identity,
            items_generation,
        })
    }

    pub(crate) fn test_script_finish_pointer_show(
        &self,
        ctx: &egui::Context,
        window_id: u64,
        viewport_id: egui::ViewportId,
        output: crate::test_script::pointer_input::ShowOutput,
    ) {
        // The immediate viewport registers/refreshes its HWND only after the callback. Join the
        // callback-carried witness to that authoritative host before publishing geometry or
        // acknowledging its delivered step.
        self.test_script_publish_window_snapshots();
        let current = self
            .test_script_window_identity(window_id, viewport_id)
            .and_then(|identity| {
                let context_id = self.locate_window_context(window_id)?.0;
                (identity.context_serial() == context_id.serial()).then_some((identity, context_id))
            })
            .and_then(|(identity, context_id)| {
                self.with_viewer_context_ref(context_id, |context| {
                    Some((
                        identity,
                        context.items_generation(),
                        context.fullscreen_idx()?,
                    ))
                })?
            });
        match current {
            Some((identity, items_generation, page_after_navigation)) => {
                crate::test_script::publish_pointer_show(
                    ctx,
                    output,
                    identity,
                    items_generation,
                    page_after_navigation,
                );
            }
            None => crate::test_script::reject_pointer_show(
                ctx,
                output,
                format!(
                    "pointer show host is no longer current: window={window_id} viewport={viewport_id:?}"
                ),
            ),
        }
    }

    pub(crate) fn test_script_window_snapshots(
        &self,
    ) -> Vec<crate::test_script::TestScriptWindowSnapshot> {
        let root_context = self.viewer_context_main();
        let mut windows = self
            .viewer_context_ids()
            .into_iter()
            .filter_map(|context_id| {
                let window_id = self.viewer_context_window(context_id)?;
                let viewport_id = Self::detached_image_window_viewport_id(window_id);
                let identity = self.test_script_window_identity(window_id, viewport_id);
                self.test_script_context_window_snapshot(
                    context_id,
                    "detached",
                    Some(window_id),
                    viewport_id,
                    identity,
                )
            })
            .collect::<Vec<_>>();
        if let Some(root) = self.test_script_context_window_snapshot(
            root_context,
            "root",
            None,
            egui::ViewportId::ROOT,
            self.test_script_root_window_identity(egui::ViewportId::ROOT),
        ) {
            windows.push(root);
        }
        if let Some(identity) = self.test_script_main_fullscreen_identity()
            && let Some(mut fullscreen) = self.test_script_context_window_snapshot(
                root_context,
                "fullscreen",
                None,
                identity.viewport_id(),
                Some(identity),
            )
        {
            fullscreen.presentation = TestScriptWindowPresentation::ActiveImmediate;
            windows.push(fullscreen);
        }
        windows.sort_by_key(|window| window.window_id);
        windows
    }

    fn test_script_context_window_snapshot(
        &self,
        context_id: super::ViewerContextId,
        role: &'static str,
        window_id: Option<u64>,
        viewport_id: egui::ViewportId,
        identity: Option<crate::test_script::TestScriptWindowIdentity>,
    ) -> Option<crate::test_script::TestScriptWindowSnapshot> {
        let residence = self.viewer_context_residence(context_id);
        let presentation = test_script_window_presentation(
            window_id,
            window_id.and_then(|id| self.detached_window_state(id)),
            residence,
            window_id.is_some_and(|id| {
                self.detached_image_windows
                    .iter()
                    .any(|window| window.id == id)
            }),
        );
        self.with_viewer_context_ref(context_id, |context| {
            let page_index = context.fullscreen_idx();
            let item = page_index.and_then(|idx| context.items().get(idx));
            let item_identity = item.map(GridItem::perf_key).unwrap_or_default();
            let selected_item_identity = context
                .selected()
                .and_then(|idx| context.items().get(idx))
                .map(GridItem::perf_key)
                .unwrap_or_default();
            let media_kind = item.map(test_script_media_kind).unwrap_or("none");
            let raw_state = page_index
                .filter(|&idx| match context.items().get(idx) {
                    Some(GridItem::Image(path)) => crate::raw_format::is_raw_path(path),
                    Some(GridItem::ZipImage { entry_name, .. }) => {
                        crate::raw_format::is_raw_path(std::path::Path::new(entry_name))
                    }
                    _ => false,
                })
                .map(|idx| context.raw_pages().classify(idx));
            let edit_ready = page_index.is_some_and(|idx| match raw_state {
                Some(state) => state == RawPageLoadState::Developed,
                None => matches!(
                    context.fs_cache().get(&idx),
                    Some(FsCacheEntry::Static { .. } | FsCacheEntry::Animated { .. })
                ),
            });
            let page_ready = raw_state.map_or(edit_ready, |state| {
                matches!(
                    state,
                    RawPageLoadState::PreviewShown | RawPageLoadState::Developed
                )
            });
            crate::test_script::TestScriptWindowSnapshot {
                observation: context.test_script_stability(),
                host_incarnation: identity
                    .as_ref()
                    .and_then(|identity| identity.host_incarnation()),
                hwnd: identity.as_ref().map(|identity| identity.hwnd()),
                backend_token: identity.as_ref().map(|identity| identity.backend_token()),
                identity,
                role: role.to_string(),
                window_id,
                context_serial: context_id.serial(),
                viewport_id,
                residence: test_script_residence(residence).to_string(),
                presentation,
                media_kind: media_kind.to_string(),
                page_index,
                items_generation: context.items_generation(),
                item_identity,
                selected_item_identity,
                page_ready,
                edit_ready,
                viewport_rendered: false,
                viewport_revision: 0,
                paint_matches_current_page: false,
                full_texture_painted: false,
                paint_source: String::new(),
                paint_source_texture: String::new(),
                painted_page_index: None,
                paint_revision: 0,
                paints: Vec::new(),
                sidecar_imported: false,
                sidecar_loaded: false,
                seek_strip: context.video_seek_strip_test_script_snapshot(),
                audio_track: page_index
                    .and_then(|idx| context.fs_cache().get(&idx).map(|entry| (idx, entry)))
                    .and_then(|(idx, entry)| match entry {
                        FsCacheEntry::Video { player, .. } => Some(
                            crate::test_script::TestScriptAudioTrackSnapshot::from_player(
                                player,
                                context.video_audio_mode() == Some(idx),
                            ),
                        ),
                        _ => None,
                    })
                    .unwrap_or_else(crate::test_script::TestScriptAudioTrackSnapshot::absent),
            }
        })
    }

    pub(crate) fn test_script_root_window_identity(
        &self,
        viewport_id: egui::ViewportId,
    ) -> Option<crate::test_script::TestScriptWindowIdentity> {
        if viewport_id != egui::ViewportId::ROOT {
            return None;
        }
        let context_id = self.viewer_context_main();
        if !matches!(
            self.viewer_context_residence(context_id),
            ContextResidence::Mounted | ContextResidence::AtRest
        ) {
            return None;
        }
        let hwnd = self.main_hwnd? as u64;
        if hwnd == 0 {
            return None;
        }
        let witness = eframe::miv_test_script_window_witness::latest(viewport_id)?;
        if witness.hwnd() != hwnd {
            return None;
        }
        Some(crate::test_script::TestScriptWindowIdentity::Root {
            context_serial: context_id.serial(),
            hwnd,
            backend_token: witness.token(),
        })
    }

    /// The dedicated main fullscreen host is an input owner distinct from ROOT.
    /// Do not reinterpret an active/switching detached host as this owner.
    fn test_script_main_fullscreen_identity(
        &self,
    ) -> Option<crate::test_script::TestScriptWindowIdentity> {
        let context = self.viewer_context_main();
        if self.mounted_viewer_context_id() != Some(context)
            || self
                .fs_viewport_output
                .and_then(|output| output.owner_context(self))
                != Some(context)
            || self.fullscreen_idx.is_none()
            || !self.fs_viewport_output.is_some()
            || self.viewer_presentation != super::ViewerPresentation::Fullscreen
            || self.fs_viewport_output.map(|output| output.presentation())
                != Some(super::ViewerPresentation::Fullscreen)
            || self.active_detached_window_id().is_some()
            || self.viewer_session_is_detached_or_switching()
        {
            return None;
        }
        let viewport_id = self.fs_viewport_output?.viewport_id();
        let witness = eframe::miv_test_script_window_witness::latest(viewport_id)?;
        if !eframe::miv_test_script_window_witness::is_current(
            viewport_id,
            witness.hwnd(),
            witness.token(),
        )
        .ok()?
        {
            return None;
        }
        Some(
            crate::test_script::TestScriptWindowIdentity::MainFullscreen {
                context_serial: context.serial(),
                viewport_id,
                hwnd: witness.hwnd(),
                backend_token: witness.token(),
            },
        )
    }

    pub(crate) fn test_script_window_identity(
        &self,
        window_id: u64,
        viewport_id: egui::ViewportId,
    ) -> Option<crate::test_script::TestScriptWindowIdentity> {
        if viewport_id != Self::detached_image_window_viewport_id(window_id) {
            return None;
        }
        let (context_id, residence) = self.locate_window_context(window_id)?;
        if !matches!(
            residence,
            ContextResidence::Mounted | ContextResidence::AtRest
        ) {
            return None;
        }
        let claim = self.detached_window_manager.host_claim_alive(window_id)?;
        let witness = eframe::miv_test_script_window_witness::latest(viewport_id)?;
        if witness.hwnd() != claim.hwnd {
            return None;
        }
        Some(crate::test_script::TestScriptWindowIdentity::Detached {
            window_id,
            context_serial: context_id.serial(),
            viewport_id,
            host_incarnation: claim.incarnation,
            hwnd: claim.hwnd,
            backend_token: witness.token(),
        })
    }

    pub(crate) fn test_script_action_owner_for_pass(
        &self,
        ctx: &egui::Context,
    ) -> Option<crate::test_script::TestScriptWindowIdentity> {
        let viewport_id = ctx.viewport_id();
        let mounted_context = self.mounted_viewer_context_id()?;
        let identity = if viewport_id == egui::ViewportId::ROOT {
            let identity = self.test_script_root_window_identity(viewport_id)?;
            (identity.context_serial() == mounted_context.serial()).then_some(identity)
        } else if let Some(identity) = self.test_script_main_fullscreen_identity()
            && identity.viewport_id() == viewport_id
        {
            Some(identity)
        } else {
            let window_id = self.active_detached_window_id()?;
            let identity = self.test_script_window_identity(window_id, viewport_id)?;
            (identity.context_serial() == mounted_context.serial()).then_some(identity)
        }?;
        eframe::miv_test_script_window_witness::active()
            .is_some_and(|witness| identity.matches_backend_witness(witness))
            .then_some(identity)
    }

    /// Join a targeted smoke action to the ordinary detached activation queue.
    ///
    /// The script does not own a manager intent. It waits until every production
    /// intent is absent, validates the exact host identity, queues one ordinary
    /// activation, and commits that queue immediately so a lower window id cannot
    /// be selected in between those steps.
    pub(crate) fn test_script_drive_targeted_activation(&mut self, ctx: &egui::Context) -> bool {
        let Some(target) = crate::test_script::pending_targeted_detached_action() else {
            return false;
        };
        let owner = target.owner.clone();
        let crate::test_script::TestScriptWindowIdentity::Detached {
            window_id,
            viewport_id,
            ..
        } = &owner
        else {
            crate::test_script::finish_targeted_detached_action(
                &target,
                Err("only a detached target may require activation".to_string()),
            );
            return false;
        };

        let window_id = *window_id;
        let viewport_id = *viewport_id;

        if self.detached_window_manager.has_activation_intent() {
            return false;
        }

        if self.active_detached_window_id() == Some(window_id) {
            if test_script_active_detached_target_matches(self, window_id, viewport_id, &owner) {
                crate::test_script::finish_targeted_detached_action(&target, Ok(()));
                if !crate::test_script::action_target_is_focused(ctx, &owner) && target.is_live() {
                    crate::test_script::request_action_target_focus(
                        ctx,
                        &owner,
                        self.test_script_window_identity(window_id, viewport_id)
                            .as_ref(),
                    );
                }
                ctx.request_repaint_of(viewport_id);
            } else {
                crate::test_script::finish_targeted_detached_action(
                    &target,
                    Err(format!(
                        "run_action active target host changed: {}",
                        owner.describe()
                    )),
                );
            }
            return false;
        }

        let Some((_, residence)) = self.locate_window_context(window_id) else {
            crate::test_script::finish_targeted_detached_action(
                &target,
                Err(format!(
                    "run_action target has no current viewer context: {}",
                    owner.describe()
                )),
            );
            return false;
        };
        if self.test_script_window_identity(window_id, viewport_id) != Some(owner.clone()) {
            crate::test_script::finish_targeted_detached_action(
                &target,
                Err(format!(
                    "run_action target host changed before activation: {}",
                    owner.describe()
                )),
            );
            return false;
        }

        if residence != ContextResidence::AtRest || !self.detached_window_can_activate(window_id) {
            crate::test_script::finish_targeted_detached_action(
                &target,
                Err(format!(
                    "run_action target cannot be activated: {} residence={residence:?}",
                    owner.describe()
                )),
            );
            return false;
        }

        // This exact request admits acquisition immediately before it starts.
        // The queue+commit may finish later; it does not acknowledge delivery.
        if !target.is_live() {
            return false;
        }
        self.queue_deferred_detached_window_activation(window_id, "test_script_targeted_action");
        let committed = self.commit_pending_deferred_detached_window_activation(ctx);
        let actual_owner = self
            .active_detached_window_id()
            .filter(|active| *active == window_id)
            .and_then(|_| self.test_script_window_identity(window_id, viewport_id));
        if committed && actual_owner.as_ref() == Some(&owner) {
            crate::test_script::finish_targeted_detached_action(&target, Ok(()));
            if !crate::test_script::action_target_is_focused(ctx, &owner) && target.is_live() {
                crate::test_script::request_action_target_focus(ctx, &owner, actual_owner.as_ref());
            }
            ctx.request_repaint_of(viewport_id);
        } else {
            crate::test_script::finish_targeted_detached_action(
                &target,
                Err(format!(
                    "run_action target activation did not establish the selected owner: expected={} actual={actual_owner:?}",
                    owner.describe()
                )),
            );
        }
        true
    }

    pub(crate) fn test_script_paint_source_kind(
        &self,
        page_index: usize,
        texture: &egui::TextureHandle,
    ) -> crate::test_script::TestScriptPaintSourceKind {
        let thumbnail = self.thumbnails.get(page_index).is_some_and(|thumbnail| {
            matches!(thumbnail, crate::grid_item::ThumbnailState::Loaded { tex, .. }
                if tex.id() == texture.id())
        });
        if thumbnail {
            crate::test_script::TestScriptPaintSourceKind::CatalogThumbnail
        } else {
            crate::test_script::TestScriptPaintSourceKind::FullOrProcessed
        }
    }

    pub(crate) fn test_script_content_proof(
        &self,
        page_index: usize,
        texture: &egui::TextureHandle,
        source_kind: crate::test_script::TestScriptPaintSourceKind,
    ) -> Option<crate::test_script::TestScriptContentProof> {
        let context_id = self.mounted_viewer_context_id()?;
        let current =
            self.with_viewer_context_ref(context_id, |context| context.fullscreen_idx())?;
        if current != Some(page_index) {
            return None;
        }
        self.test_script_resource_content_proof(page_index, texture, source_kind)
    }

    /// Called only when an indexed page resource is selected. Unlike the
    /// single-page legacy evidence, a spread may submit another visible page.
    pub(crate) fn test_script_resource_content_proof(
        &self,
        page_index: usize,
        texture: &egui::TextureHandle,
        source_kind: crate::test_script::TestScriptPaintSourceKind,
    ) -> Option<crate::test_script::TestScriptContentProof> {
        let context_id = self.mounted_viewer_context_id()?;
        let context = self.with_viewer_context_ref(context_id, |context| {
            let item = context.items().get(page_index)?;
            Some((context.items_generation(), item.perf_key()))
        })??;
        Some(crate::test_script::TestScriptContentProof {
            context_serial: context_id.serial(),
            items_generation: context.0,
            page_index,
            item_identity: context.1,
            source_texture_id: texture.id(),
            source_kind,
            final_composite_complete: self.final_composite_texture_is_complete(page_index, texture),
        })
    }

    pub(crate) fn test_script_publish_window_snapshots(&self) {
        crate::test_script::publish_window_snapshots(self.test_script_window_snapshots());
    }

    pub(crate) fn test_script_publish_detached_frame(
        &self,
        window_id: u64,
        viewport_id: egui::ViewportId,
        witness: eframe::miv_test_script_window_witness::WindowWitness,
        content: Option<crate::test_script::TestScriptContentProof>,
    ) {
        // An immediate viewport obtains its first HWND only after its paint callback.
        // Refresh the read-only table after registration, then associate the local
        // proof with that manager-issued host incarnation.
        self.test_script_publish_window_snapshots();
        let Some(owner) = self.test_script_window_identity(window_id, viewport_id) else {
            crate::test_script::discard_drawn_paint(viewport_id);
            return;
        };
        if !owner.matches_backend_witness(witness) {
            crate::test_script::discard_drawn_paint(viewport_id);
            return;
        }
        crate::test_script::publish_window_frame(owner, content);
    }

    pub(crate) fn test_script_publish_root_frame(
        &self,
        viewport_id: egui::ViewportId,
        witness: eframe::miv_test_script_window_witness::WindowWitness,
        content: Option<crate::test_script::TestScriptContentProof>,
    ) {
        self.test_script_publish_window_snapshots();
        let Some(owner) = self.test_script_root_window_identity(viewport_id) else {
            crate::test_script::discard_drawn_paint(viewport_id);
            return;
        };
        if !owner.matches_backend_witness(witness) {
            crate::test_script::discard_drawn_paint(viewport_id);
            return;
        }
        crate::test_script::publish_window_frame(owner, content);
    }

    pub(crate) fn test_script_publish_active_frame(
        &self,
        active_window_id: Option<u64>,
        expected_viewport_id: egui::ViewportId,
        painted: Option<(
            egui::ViewportId,
            eframe::miv_test_script_window_witness::WindowWitness,
            Option<crate::test_script::TestScriptContentProof>,
        )>,
    ) {
        let Some((painted_viewport_id, witness, content)) = painted else {
            crate::test_script::discard_drawn_paint(expected_viewport_id);
            return;
        };
        match test_script_active_paint_owner(
            active_window_id,
            expected_viewport_id,
            painted_viewport_id,
        ) {
            Some(TestScriptActivePaintOwner::Root) => {
                self.test_script_publish_root_frame(painted_viewport_id, witness, content);
            }
            Some(TestScriptActivePaintOwner::Detached {
                window_id,
                viewport_id,
            }) => {
                self.test_script_publish_detached_frame(window_id, viewport_id, witness, content);
            }
            None => crate::test_script::discard_drawn_paint(painted_viewport_id),
        }
    }
}

fn test_script_residence(residence: ContextResidence) -> &'static str {
    match residence {
        ContextResidence::Mounted => "mounted",
        ContextResidence::AtRest => "at_rest",
        ContextResidence::Building => "building",
        ContextResidence::Retiring => "retiring",
        ContextResidence::Retired => "retired",
        ContextResidence::Unknown => "unknown",
    }
}

fn test_script_media_kind(item: &GridItem) -> &'static str {
    match item {
        GridItem::PdfPage { .. } | GridItem::PdfFile(_) => "pdf",
        GridItem::Image(_) | GridItem::ZipImage { .. } => "image",
        GridItem::Video(_) => "video",
        GridItem::Audio(_) => "audio",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn host_probe_keeps_unbound_parked_id_and_deduplicates_active_handoff() {
        assert_eq!(test_script_detached_host_ids([7, 9], Some(9)), vec![7, 9]);
        assert_eq!(
            test_script_detached_host_ids([7, 9], Some(11)),
            vec![7, 9, 11]
        );
    }

    #[test]
    fn registered_opening_detached_presentation_is_not_active() {
        for state in [
            DetachedWindowState::Opening,
            DetachedWindowState::Resuming,
            DetachedWindowState::Closing,
        ] {
            assert_eq!(
                test_script_window_presentation(
                    Some(3),
                    Some(state),
                    ContextResidence::Mounted,
                    false,
                ),
                TestScriptWindowPresentation::Other,
                "{state:?}",
            );
        }
        assert_eq!(
            test_script_window_presentation(
                Some(3),
                Some(DetachedWindowState::Active),
                ContextResidence::Mounted,
                false,
            ),
            TestScriptWindowPresentation::ActiveImmediate,
        );
    }

    #[test]
    fn frozen_capture_presentation_requires_parked_at_rest_passive_view() {
        let classify = |state, residence, has_frozen_view| {
            test_script_window_presentation(Some(1), state, residence, has_frozen_view)
        };
        assert_eq!(
            classify(
                Some(DetachedWindowState::Parked),
                ContextResidence::AtRest,
                true
            ),
            TestScriptWindowPresentation::PassiveDeferredFrozen
        );
        assert_eq!(
            classify(
                Some(DetachedWindowState::Parked),
                ContextResidence::AtRest,
                false
            ),
            TestScriptWindowPresentation::Other
        );
        assert_eq!(
            classify(
                Some(DetachedWindowState::Active),
                ContextResidence::AtRest,
                true
            ),
            TestScriptWindowPresentation::ActiveImmediate
        );
        assert_eq!(
            classify(
                Some(DetachedWindowState::ParkedLive),
                ContextResidence::AtRest,
                true
            ),
            TestScriptWindowPresentation::ParkedLiveImmediate
        );
    }

    #[test]
    fn window_snapshot_reads_an_at_rest_context_without_mounting_it() {
        let mut app = crate::app::setup_app_for_test();
        let context_id = app.build_window_context_for_test(701, |app| {
            app.items = vec![GridItem::PdfPage {
                pdf_path: PathBuf::from(r"C:\books\readonly.pdf"),
                page_num: 3,
                content_type: None,
            }];
            app.fullscreen_idx = Some(0);
        });
        assert_eq!(
            app.viewer_context_residence(context_id),
            ContextResidence::AtRest
        );

        let windows = app.test_script_window_snapshots();

        assert_eq!(
            app.viewer_context_residence(context_id),
            ContextResidence::AtRest
        );
        let window = windows
            .iter()
            .find(|window| window.window_id == Some(701))
            .expect("at-rest window snapshot");
        assert_eq!(window.context_serial, context_id.serial());
        assert_eq!(window.page_index, Some(0));
        assert_eq!(window.media_kind, "pdf");
        assert!(window.item_identity.contains("readonly.pdf#3"));
        assert!(
            window.identity.is_none(),
            "no host was created by observation"
        );
    }

    #[test]
    fn seek_strip_snapshot_reads_each_bundle_owner_without_mounting_or_mutating_it() {
        let mut app = crate::app::setup_app_for_test();
        let root_path = PathBuf::from(r"C:\videos\root.mp4");
        app.items = vec![GridItem::Video(root_path.clone())];
        app.fullscreen_idx = Some(0);
        let root_worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            root_path.clone(),
            Some(0),
            Some(0),
            None,
        );
        app.seed_video_seek_strip_context_for_test(root_path, root_worker, 101, 17, 102);
        let root_context = app.viewer_context_main();

        let detached_path = PathBuf::from(r"C:\videos\detached.mp4");
        let detached_context = app.build_window_context_for_test(706, |app| {
            app.items = vec![GridItem::Video(detached_path.clone())];
            app.fullscreen_idx = Some(0);
            let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
                detached_path.clone(),
                Some(0),
                Some(0),
                None,
            );
            app.seed_video_seek_strip_context_for_test(detached_path, worker, 201, 23, 202);
        });
        assert_eq!(
            app.viewer_context_residence(root_context),
            ContextResidence::Mounted
        );
        assert_eq!(
            app.viewer_context_residence(detached_context),
            ContextResidence::AtRest
        );

        let before_root = app
            .with_viewer_context_ref(root_context, |context| {
                context.video_seek_strip_test_script_snapshot()
            })
            .expect("root diagnostic");
        let before_detached = app
            .with_viewer_context_ref(detached_context, |context| {
                context.video_seek_strip_test_script_snapshot()
            })
            .expect("detached diagnostic");
        let windows = app.test_script_window_snapshots();
        let after_root = app
            .with_viewer_context_ref(root_context, |context| {
                context.video_seek_strip_test_script_snapshot()
            })
            .expect("root diagnostic after snapshot");
        let after_detached = app
            .with_viewer_context_ref(detached_context, |context| {
                context.video_seek_strip_test_script_snapshot()
            })
            .expect("detached diagnostic after snapshot");

        assert_eq!(
            before_root, after_root,
            "snapshot observation must be read-only"
        );
        assert_eq!(
            before_detached, after_detached,
            "at-rest observation must be read-only"
        );
        assert_eq!(before_root.session_id, Some(101));
        assert_eq!(before_root.visible_count, Some(17));
        assert_eq!(before_detached.session_id, Some(201));
        assert_eq!(before_detached.visible_count, Some(23));
        assert_ne!(before_root.session_id, before_detached.session_id);
        let detached = windows
            .iter()
            .find(|window| window.window_id == Some(706))
            .expect("detached window diagnostic");
        assert_eq!(detached.seek_strip, before_detached);
        assert_eq!(
            app.viewer_context_residence(detached_context),
            ContextResidence::AtRest,
            "diagnostic observation must not mount the detached owner"
        );
    }

    #[test]
    fn root_snapshot_uses_registry_main_while_a_detached_context_is_mounted() {
        let mut app = crate::app::setup_app_for_test();
        app.main_hwnd = Some(0x4a11);
        let backend_ctx = egui::Context::default();
        let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _backend_scope = backend.enter(&backend_ctx, egui::ViewportId::ROOT, 0x4a11);
        app.items = vec![GridItem::PdfPage {
            pdf_path: PathBuf::from(r"C:\books\root.pdf"),
            page_num: 1,
            content_type: None,
        }];
        app.fullscreen_idx = Some(0);
        let root_context = app.viewer_context_main();
        let detached_context = app.build_window_context_for_test(702, |app| {
            app.items = vec![GridItem::PdfPage {
                pdf_path: PathBuf::from(r"C:\books\detached.pdf"),
                page_num: 8,
                content_type: None,
            }];
            app.fullscreen_idx = Some(0);
        });

        app.with_viewer_context(detached_context, |app| {
            assert_eq!(app.mounted_viewer_context_id(), Some(detached_context));
            let windows = app.test_script_window_snapshots();
            let root = windows
                .iter()
                .find(|window| window.role == "root")
                .expect("root snapshot");
            assert_eq!(root.window_id, None);
            assert_eq!(root.context_serial, root_context.serial());
            assert_eq!(root.viewport_id, egui::ViewportId::ROOT);
            assert_eq!(root.residence, "at_rest");
            assert!(root.item_identity.contains("root.pdf#1"));
            assert!(matches!(
                root.identity,
                Some(crate::test_script::TestScriptWindowIdentity::Root {
                    context_serial,
                    hwnd: 0x4a11,
                    ..
                }) if context_serial == root_context.serial()
            ));
        })
        .expect("temporarily mount detached context");

        assert_eq!(app.mounted_viewer_context_id(), Some(root_context));
    }

    #[test]
    fn action_pass_owner_requires_the_identity_context_to_be_mounted() {
        let mut app = crate::app::setup_app_for_test();
        app.main_hwnd = Some(0x4a14);
        let detached_context = app.build_window_context_for_test(704, |_| {});
        let ctx = egui::Context::default();
        let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _backend_scope = backend.enter(&ctx, egui::ViewportId::ROOT, 0x4a14);

        assert!(matches!(
            app.test_script_action_owner_for_pass(&ctx),
            Some(crate::test_script::TestScriptWindowIdentity::Root { .. })
        ));
        app.with_viewer_context(detached_context, |app| {
            assert_eq!(
                app.test_script_action_owner_for_pass(&ctx),
                None,
                "a ROOT viewport must not claim the registry-main owner during a detached mount"
            );
        })
        .expect("temporarily mount detached context");
    }

    #[test]
    fn main_fullscreen_action_owner_is_published_only_for_its_own_pass() {
        let mut app = crate::app::setup_app_for_test();
        app.main_hwnd = Some(0x4830);
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = super::super::ViewerPresentation::Fullscreen;
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        let ctx = egui::Context::default();
        let root_backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _root_scope = root_backend.enter(&ctx, egui::ViewportId::ROOT, 0x4830);
        let root = app.test_script_action_owner_for_pass(&ctx).unwrap();
        let viewport = app.fullscreen_viewport_id();
        assert!(
            app.test_script_main_fullscreen_identity().is_none(),
            "wait for real host registration"
        );
        let fullscreen_backend =
            eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        {
            let _scope = fullscreen_backend.enter(&ctx, viewport, 0x4831);
            let mut input = egui::RawInput {
                viewport_id: viewport,
                ..Default::default()
            };
            input.viewports.insert(
                viewport,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
            ctx.begin_pass(input);
            let fullscreen = app.test_script_main_fullscreen_identity().unwrap();
            assert_eq!(fullscreen.context_serial(), root.context_serial());
            assert_ne!(fullscreen.viewport_id(), root.viewport_id());
            assert_eq!(
                app.test_script_action_owner_for_pass(&ctx),
                Some(fullscreen.clone())
            );
            let windows = app.test_script_window_snapshots();
            let published = windows
                .iter()
                .find(|window| window.identity.as_ref() == Some(&fullscreen))
                .unwrap();
            assert_eq!(published.role, "fullscreen");
            assert_eq!(
                published.presentation,
                TestScriptWindowPresentation::ActiveImmediate
            );
            assert_eq!(published.host_incarnation, None);
            assert!(
                !published.viewport_rendered,
                "no paint proof added by this input adapter"
            );
            ctx.end_pass().drop_without_applying_deltas();
        }
        ctx.begin_pass(Default::default());
        assert_eq!(app.test_script_action_owner_for_pass(&ctx), Some(root));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn main_fullscreen_identity_retires_on_close_recreate_and_backend_replacement() {
        let mut app = crate::app::setup_app_for_test();
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = super::super::ViewerPresentation::Fullscreen;
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        let ctx = egui::Context::default();
        let viewport = app.fullscreen_viewport_id();
        let first = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let first_scope = first.enter(&ctx, viewport, 0x4831);
        let original = app.test_script_main_fullscreen_identity().unwrap();
        app.fullscreen_idx = None;
        assert!(app.test_script_main_fullscreen_identity().is_none());
        assert!(
            !app.test_script_window_snapshots()
                .iter()
                .any(|window| window.role == "fullscreen")
        );
        app.fullscreen_idx = Some(0);
        app.fs_viewport_output = None;
        assert!(app.test_script_main_fullscreen_identity().is_none());
        assert!(eframe::miv_test_script_window_witness::latest(viewport).is_some());
        app.fs_viewport_generation += 1;
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        assert_ne!(app.fs_viewport_output.unwrap().viewport_id(), viewport);
        assert!(
            app.test_script_main_fullscreen_identity().is_none(),
            "old viewport witness cannot serve a new host"
        );
        assert!(eframe::miv_test_script_window_witness::latest(viewport).is_some());
        drop(first_scope);
        app.fs_viewport_generation -= 1;
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        let replacement = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _scope = replacement.enter(&ctx, viewport, original.hwnd());
        let current = app.test_script_main_fullscreen_identity().unwrap();
        assert_eq!(current.hwnd(), original.hwnd());
        assert_ne!(current.backend_token(), original.backend_token());
        assert!(
            !original
                .matches_backend_witness(eframe::miv_test_script_window_witness::active().unwrap())
        );
    }

    #[test]
    fn main_fullscreen_identity_excludes_detached_hosts_and_temporary_mounts() {
        let mut app = crate::app::setup_app_for_test();
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = super::super::ViewerPresentation::Fullscreen;
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        let ctx = egui::Context::default();
        let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _scope = backend.enter(&ctx, app.fullscreen_viewport_id(), 0x4831);
        assert!(app.test_script_main_fullscreen_identity().is_some());
        let detached = app.build_window_context_for_test(7483, |_| {});
        app.with_viewer_context(detached, |app| {
            assert!(app.test_script_main_fullscreen_identity().is_none());
        })
        .unwrap();
        assert!(app.test_script_main_fullscreen_identity().is_some());
        app.fs_viewport_output =
            Some(crate::app::ShownViewportOutput::Detached { window_id: 7483 });
        assert!(app.test_script_main_fullscreen_identity().is_none());
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        app.begin_active_detached_session(7483, crate::app::DetachedSource::Image);
        assert!(app.test_script_main_fullscreen_identity().is_none());
    }

    #[test]
    fn active_detached_target_is_recognized_while_its_context_is_at_rest() {
        let mut app = crate::app::setup_app_for_test();
        let window_id = 705;
        let context_id = app.build_window_context_for_test(window_id, |_| {});
        let viewport_id = App::detached_image_window_viewport_id(window_id);
        app.detached_window_hwnd_set(window_id, 0x7050);
        app.set_detached_window_live_hwnds_for_test([0x7050]);
        app.begin_active_detached_session(window_id, crate::app::DetachedSource::Image);
        let backend_ctx = egui::Context::default();
        let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _backend_scope = backend.enter(&backend_ctx, viewport_id, 0x7050);
        let owner = app
            .test_script_window_identity(window_id, viewport_id)
            .expect("active detached identity");

        assert_eq!(
            app.viewer_context_residence(context_id),
            ContextResidence::AtRest
        );
        assert!(test_script_active_detached_target_matches(
            &app,
            window_id,
            viewport_id,
            &owner
        ));
    }

    #[test]
    fn non_root_viewport_cannot_be_published_as_the_root_owner() {
        let mut app = crate::app::setup_app_for_test();
        app.main_hwnd = Some(0x4a12);
        let backend_ctx = egui::Context::default();
        let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _backend_scope = backend.enter(&backend_ctx, egui::ViewportId::ROOT, 0x4a12);
        assert!(
            app.test_script_root_window_identity(egui::ViewportId::from_hash_of(
                "dedicated-fullscreen"
            ))
            .is_none()
        );
        assert!(matches!(
            app.test_script_root_window_identity(egui::ViewportId::ROOT),
            Some(crate::test_script::TestScriptWindowIdentity::Root { hwnd: 0x4a12, .. })
        ));

        let dedicated = egui::ViewportId::from_hash_of("dedicated-fullscreen");
        assert_eq!(
            test_script_active_paint_owner(None, dedicated, dedicated),
            None,
            "a non-embedded fullscreen callback is not the root window"
        );
        assert_eq!(
            test_script_active_paint_owner(None, dedicated, egui::ViewportId::ROOT),
            Some(TestScriptActivePaintOwner::Root),
            "embedded fullscreen is identified by the viewport that actually painted"
        );
        let detached = egui::ViewportId::from_hash_of("detached-window");
        assert_eq!(
            test_script_active_paint_owner(Some(99), detached, detached),
            Some(TestScriptActivePaintOwner::Detached {
                window_id: 99,
                viewport_id: detached,
            })
        );
        assert_eq!(
            test_script_active_paint_owner(Some(99), detached, egui::ViewportId::ROOT),
            None,
            "a detached session must not publish a root observation"
        );
    }

    #[test]
    fn a_bound_main_context_is_listed_as_distinct_root_and_detached_owners() {
        let mut app = crate::app::setup_app_for_test();
        app.main_hwnd = Some(0x4a13);
        let main_context = app.viewer_context_main();
        app.bind_mounted_context_for_test(703);
        app.detached_window_hwnd_set(703, 0x7030);
        app.set_detached_window_live_hwnds_for_test([0x7030]);
        let backend_ctx = egui::Context::default();
        let root_backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _root_scope = root_backend.enter(&backend_ctx, egui::ViewportId::ROOT, 0x4a13);
        let detached_viewport = App::detached_image_window_viewport_id(703);
        let detached_backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _detached_scope = detached_backend.enter(&backend_ctx, detached_viewport, 0x7030);

        let windows = app.test_script_window_snapshots();
        let root = windows
            .iter()
            .find(|window| window.role == "root")
            .expect("root owner");
        let detached = windows
            .iter()
            .find(|window| window.window_id == Some(703))
            .expect("detached owner");
        assert_eq!(root.context_serial, main_context.serial());
        assert_eq!(detached.context_serial, main_context.serial());
        assert_ne!(root.identity, detached.identity);
        assert!(matches!(
            detached.identity,
            Some(crate::test_script::TestScriptWindowIdentity::Detached {
                window_id: 703,
                hwnd: 0x7030,
                ..
            })
        ));
    }

    #[test]
    fn same_hwnd_backend_replacement_changes_the_root_identity_token() {
        let mut app = crate::app::setup_app_for_test();
        app.main_hwnd = Some(0x4a15);
        let ctx = egui::Context::default();
        let first = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let (first_owner, first_witness) = {
            let _scope = first.enter(&ctx, egui::ViewportId::ROOT, 0x4a15);
            (
                app.test_script_root_window_identity(egui::ViewportId::ROOT)
                    .expect("first backend owner"),
                eframe::miv_test_script_window_witness::active().unwrap(),
            )
        };
        let replacement = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _replacement_scope = replacement.enter(&ctx, egui::ViewportId::ROOT, 0x4a15);
        let replacement_owner = app
            .test_script_root_window_identity(egui::ViewportId::ROOT)
            .expect("replacement backend owner");

        assert_eq!(first_owner.hwnd(), replacement_owner.hwnd());
        assert_ne!(
            first_owner.backend_token(),
            replacement_owner.backend_token()
        );
        assert!(first_owner.matches_backend_witness(first_witness));
        assert!(
            !replacement_owner.matches_backend_witness(first_witness),
            "paint evidence captured by the old callback must not be relabeled as replacement output"
        );
        assert!(
            !first_owner
                .matches_backend_witness(eframe::miv_test_script_window_witness::active().unwrap()),
            "the old selected owner must not match the replacement callback"
        );
    }
}
