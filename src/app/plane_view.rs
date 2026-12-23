//! PlaneView adapters at existing viewer, material and output ownership boundaries.
use super::*;
use crate::fs_exclusive_view::FsExclusiveView;
use crate::plane_view::*;
use crate::plane_view_wgpu::*;

impl App {
    /// Capture the picture the user saw, before paint clears last_drawn.
    pub(crate) fn plane_fill_lock_candidate(
        &mut self,
    ) -> Option<crate::ui_fullscreen::PlaneFillLockCandidate> {
        if !self.fs_exclusive_view.is_plane_view() {
            return None;
        }
        let idx = self.fullscreen_idx?;
        let anchor = self.plane_view_anchor(idx);
        let FsExclusiveView::PlaneView(state) = &self.fs_exclusive_view else {
            return None;
        };
        let context = self.edit_request_owner_context();
        let frame = state.last_drawn.as_ref()?;
        (state.pose.anchor == anchor && frame.anchor == anchor && frame.context == context)
            .then_some(crate::ui_fullscreen::PlaneFillLockCandidate {
                context,
                anchor,
                k_fill: frame.k_fill,
            })
    }

    pub(crate) fn plane_fill_lock_candidate_matches(
        &mut self,
        candidate: crate::ui_fullscreen::PlaneFillLockCandidate,
    ) -> bool {
        self.edit_request_owner_context() == candidate.context
            && self
                .fullscreen_idx
                .is_some_and(|idx| self.plane_view_anchor(idx) == candidate.anchor)
            && matches!(&self.fs_exclusive_view, FsExclusiveView::PlaneView(state) if state.pose.anchor == candidate.anchor)
    }

    /// Every ordinary zoom writer freezes the displayed fill only when magnification changed.
    pub(crate) fn lock_plane_fill_for_zoom(
        &mut self,
        old_zoom: f32,
        new_zoom: f32,
        candidate: Option<crate::ui_fullscreen::PlaneFillLockCandidate>,
    ) {
        if old_zoom == new_zoom {
            return;
        }
        let Some(candidate) =
            candidate.filter(|candidate| self.plane_fill_lock_candidate_matches(*candidate))
        else {
            return;
        };
        if let FsExclusiveView::PlaneView(state) = &mut self.fs_exclusive_view
            && state.fill_mode == PlaneFillMode::Auto
        {
            state.fill_mode = PlaneFillMode::Locked(candidate.k_fill);
        }
    }

    fn mark_plane_drag_used(&self, ctx: &egui::Context) {
        let key = egui::Id::unique(("plane_drag_used", self.edit_request_owner_context()));
        let frame = ctx.cumulative_frame_nr();
        ctx.data_mut(|data| data.insert_temp(key, frame));
    }

    fn finish_plane_drag(&mut self, released: bool) {
        let tilt_owned = self.fs_canvas_drag.is_tilt();
        self.fs_canvas_drag.retire_plane_drag();
        if tilt_owned && let FsExclusiveView::PlaneView(state) = &mut self.fs_exclusive_view {
            if released {
                state.tilt.snap_identity();
            }
            if state.pose.strength == 0. && state.tilt.is_identity() {
                self.set_fs_exclusive_view(FsExclusiveView::None, "plane_tilt_finished");
            }
        }
    }

    pub(crate) fn cancel_plane_drag(&mut self, ctx: &egui::Context) {
        if self.fs_canvas_drag.is_plane_drag() {
            self.mark_plane_drag_used(ctx);
            self.finish_plane_drag(false);
        }
    }

    pub(crate) fn reset_plane_tilt(&mut self, ctx: &egui::Context) {
        if !self.fs_exclusive_view.is_plane_view() {
            return;
        }
        if self.fs_canvas_drag.is_plane_drag() {
            self.mark_plane_drag_used(ctx);
        }
        self.fs_canvas_drag.retire_plane_drag();
        if let FsExclusiveView::PlaneView(state) = &mut self.fs_exclusive_view {
            state.tilt = PlaneTilt::default();
            if state.pose.strength == 0. {
                self.set_fs_exclusive_view(FsExclusiveView::None, "plane_tilt_reset");
            }
        }
    }

    pub(crate) fn handle_plane_drag(
        &mut self,
        ctx: &egui::Context,
        canvas: egui::Rect,
        can_start: bool,
    ) -> bool {
        let Some(idx) = self.fullscreen_idx else {
            self.cancel_plane_drag(ctx);
            return false;
        };
        let anchor = self.plane_view_anchor(idx);
        let mut used = self.fs_canvas_drag.is_plane_drag();
        if self
            .fs_canvas_drag
            .plane_anchor()
            .is_some_and(|owner| owner != anchor)
            || (self.fs_canvas_drag.is_lens() && self.plane_view_pose().is_none())
            || (self.fs_canvas_drag.is_tilt() && self.plane_view_entry_allowed(idx).is_err())
        {
            self.cancel_plane_drag(ctx);
        }
        let flows = ctx.input(|input| {
            let mut edges = input
                .pointer
                .button_events()
                .filter(|edge| match edge {
                    egui::PointerButtonEvent::Pressed { button, .. }
                    | egui::PointerButtonEvent::Released { button, .. } => {
                        *button == egui::PointerButton::Primary
                    }
                })
                .peekable();
            let mut flows = Vec::new();
            while let Some(edge) = edges.next() {
                match edge {
                    egui::PointerButtonEvent::Pressed { pos, .. } => {
                        let release = match edges.peek() {
                            Some(egui::PointerButtonEvent::Released { pos, .. }) => Some(*pos),
                            _ => None,
                        };
                        if let Some(end) = release {
                            edges.next();
                            flows.push((true, true, end.or(Some(pos)), Some(pos)));
                        } else {
                            flows.push((
                                true,
                                false,
                                input.pointer.interact_pos().or(Some(pos)),
                                Some(pos),
                            ));
                        }
                    }
                    egui::PointerButtonEvent::Released { pos, .. } => {
                        flows.push((false, true, pos, None))
                    }
                }
            }
            if flows.is_empty() {
                flows.push((
                    false,
                    !input.pointer.primary_down(),
                    input.pointer.interact_pos(),
                    None,
                ));
            }
            flows
        });
        #[cfg(windows)]
        let (shift, ctrl) =
            crate::keyboard_input::focused_key_state_permit(ctx).map_or((false, false), |permit| {
                (
                    crate::keymap::modifier_held_via_os(permit, crate::keymap::ModKind::Shift),
                    crate::keymap::modifier_held_via_os(permit, crate::keymap::ModKind::Ctrl),
                )
            });
        #[cfg(not(windows))]
        let (shift, ctrl) = ctx.input(|input| (input.modifiers.shift, input.modifiers.ctrl));
        for (pressed, released, pos, press_origin) in flows {
            if pressed
                && can_start
                && shift
                && let Some(start) = press_origin.filter(|p| canvas.contains(*p))
            {
                if ctrl {
                    if self.plane_view_entry_allowed(idx).is_ok()
                        && self.plane_tilt_record_matches(anchor)
                    {
                        self.fs_canvas_drag = FsCanvasDrag::PlaneTilt {
                            anchor,
                            start,
                            previous: start,
                        };
                    }
                } else if let Some(pose) = self.plane_view_pose() {
                    self.fs_canvas_drag = FsCanvasDrag::PlaneLens {
                        anchor,
                        start,
                        center: pose.lens_center,
                    };
                }
            }
            if !self.fs_canvas_drag.is_plane_drag() {
                continue;
            }
            used = true;
            self.mark_plane_drag_used(ctx);
            if let Some(pos) = pos {
                match self.fs_canvas_drag {
                    FsCanvasDrag::PlaneLens { .. } => {
                        if let Some(center) = self.fs_canvas_drag.lens_center(anchor, pos, canvas)
                            && let FsExclusiveView::PlaneView(state) = &mut self.fs_exclusive_view
                        {
                            state.pose.lens_center = center;
                        }
                    }
                    FsCanvasDrag::PlaneTilt {
                        start, previous, ..
                    } => {
                        let ppp = ctx.pixels_per_point();
                        let delta = (pos - previous) * ppp;
                        let radius = 0.5 * canvas.size().min_elem() * ppp;
                        let mut tilt = match &self.fs_exclusive_view {
                            FsExclusiveView::PlaneView(state) => state.tilt,
                            _ => PlaneTilt::default(),
                        };
                        if tilt.apply_drag(delta, radius) {
                            if let FsExclusiveView::PlaneView(state) = &mut self.fs_exclusive_view {
                                state.tilt = tilt;
                            } else {
                                let pose = PlaneViewPose {
                                    anchor,
                                    strength: 0.,
                                    lens_center: (start - canvas.min) / canvas.size(),
                                };
                                let mut state = PlaneViewState::new(pose);
                                state.tilt = tilt;
                                self.set_fs_exclusive_view(
                                    FsExclusiveView::PlaneView(state),
                                    "plane_tilt_enter",
                                );
                            }
                        }
                        if let FsCanvasDrag::PlaneTilt { previous, .. } = &mut self.fs_canvas_drag {
                            *previous = pos;
                        }
                    }
                    FsCanvasDrag::Image { .. } => unreachable!(),
                }
            }
            if released {
                self.finish_plane_drag(true);
            }
        }
        let key = egui::Id::unique(("plane_drag_used", self.edit_request_owner_context()));
        let frame = ctx.cumulative_frame_nr();
        used || ctx.data(|data| data.get_temp::<u64>(key)) == Some(frame)
    }
    pub(crate) fn plane_view_anchor(&mut self, idx: usize) -> PlaneViewAnchor {
        let composition = self.current_permitted_paged_composition(idx);
        self.plane_view_anchor_for_composition(idx, composition.as_ref())
    }
    pub(crate) fn plane_view_anchor_for_composition(
        &self,
        idx: usize,
        composition: Option<&crate::ui_fullscreen::SpreadDisplayComposition>,
    ) -> PlaneViewAnchor {
        let pages = composition
            .map(|composition| composition.pages_in_screen_order(self.spread_mode))
            .unwrap_or_default();
        let unit = match pages.as_slice() {
            [left, right] => {
                PlaneUnitIdentity::Spread([*left, *right].map(|page| PlaneSpreadSlotIdentity {
                    idx: page.idx,
                    item: self.item_id(page.idx),
                    role: page.role,
                }))
            }
            [page] => PlaneUnitIdentity::Single {
                item: self.item_id(page.idx),
                slice: self.fullscreen_page_slice,
            },
            _ => PlaneUnitIdentity::Unavailable,
        };
        PlaneViewAnchor {
            fs_idx: idx,
            items_generation: self.items_generation,
            unit,
        }
    }
    pub(crate) fn plane_single_page_is_current(&mut self, page_idx: usize) -> bool {
        self.fullscreen_idx
            .and_then(|idx| self.current_permitted_paged_composition(idx))
            .is_some_and(|composition| {
                matches!(composition.pages_in_screen_order(self.spread_mode).as_slice(),
                    [page] if page.idx == page_idx)
            })
    }
    fn plane_tilt_record_matches(&self, anchor: PlaneViewAnchor) -> bool {
        match anchor.unit {
            PlaneUnitIdentity::Unavailable => false,
            PlaneUnitIdentity::Single { .. } => true,
            PlaneUnitIdentity::Spread(_) => self
                .fullscreen_page_layout
                .plane_cover
                .as_ref()
                .is_some_and(|record| matches!(record.as_ref(), crate::displayed_image_transform::PlaneCoverRecord::Spread(spread) if spread.anchor == anchor)),
        }
    }
    pub(crate) fn plane_view_pose(&self) -> Option<PlaneViewPose> {
        match &self.fs_exclusive_view {
            FsExclusiveView::PlaneView(state) => Some(state.pose),
            _ => None,
        }
    }
    pub(crate) fn plane_view_entry_allowed(
        &mut self,
        idx: usize,
    ) -> Result<(), PlaneViewEntryBlock> {
        use PlaneViewEntryBlock::*;
        if self.fullscreen_idx != Some(idx) {
            return Err(NotImage);
        }
        let composition = self
            .current_permitted_paged_composition(idx)
            .ok_or(NotImage)?;
        let projected_idx = composition.navigation_anchor_idx();
        let pages = composition.pages_in_screen_order(self.spread_mode);
        let spread = pages.len() == 2;
        for page in pages {
            let page = page.idx;
            if !self.items.get(page).is_some_and(GridItem::has_page_data)
                || matches!(
                    self.items.get(page),
                    Some(GridItem::Video(_) | GridItem::Audio(_))
                )
            {
                return Err(if spread { SpreadNotImage } else { NotImage });
            }
            if self.fs_entry_is_animated(page) {
                return Err(if spread { SpreadAnimation } else { Animation });
            }
        }
        if !self.reading_flow.is_paged() {
            return Err(Continuous);
        }
        #[cfg(windows)]
        if self.wgpu_render_state.is_none() {
            return Err(NoGpu);
        }
        #[cfg(not(windows))]
        {
            return Err(NoGpu);
        }
        #[allow(unreachable_code)]
        {
            if self.is_overlay_edit_mode_active() {
                return Err(Editing);
            }
            if self.view_trim_mode {
                return Err(Trim);
            }
            if self.still_adjustment_blocks_actions() {
                return Err(Adjustment);
            }
            if self.analysis_mode {
                return Err(Analysis);
            }
            if !matches!(self.compare_view_mode, CompareViewMode::Off) {
                return Err(Compare);
            }
            if self.fs_zoom_mode_engaged() {
                return Err(ZoomMode);
            }
            if self.page_turn_barrier_active() || self.page_turn_completion_active() {
                return Err(PageTurn);
            }
            if self.fs_exclusive_view.is_depth() || self.is_panorama_mode_active(projected_idx) {
                return Err(OtherProjection);
            }
            Ok(())
        }
    }
    pub(crate) fn plane_view_may_continue(&mut self, idx: usize) -> bool {
        let Some(pose) = self.plane_view_pose() else {
            return false;
        };
        if self.fullscreen_idx != Some(idx) || pose.anchor != self.plane_view_anchor(idx) {
            self.set_fs_exclusive_view(FsExclusiveView::None, "plane_page_changed");
            return false;
        }
        if let Err(reason) = self.plane_view_entry_allowed(idx) {
            self.set_fs_exclusive_view(FsExclusiveView::None, "plane_continuation_rejected");
            self.show_feedback_toast(format!("魚眼を終了しました: {}", reason.message()));
            return false;
        }
        true
    }
    pub(crate) fn plane_wheel_end_input(&mut self) -> crate::ui_fullscreen::PlaneWheelEndInput {
        let anchor = self.fullscreen_idx.map(|idx| self.plane_view_anchor(idx));
        crate::ui_fullscreen::PlaneWheelEndInput {
            tilt_is_identity: match &self.fs_exclusive_view {
                FsExclusiveView::PlaneView(state) => state.tilt.is_identity(),
                _ => true,
            },
            tilt_drag_owned: self.fs_canvas_drag.is_tilt()
                && self.fs_canvas_drag.plane_anchor() == anchor,
        }
    }

    pub(crate) fn plane_view_wheel_input(
        &mut self,
        canvas: egui::Rect,
        pointer: Option<egui::Pos2>,
        notches: f32,
        zoom: f32,
        pan: egui::Vec2,
        current: Option<PlaneViewPose>,
        cover: Option<PlaneCoverInput>,
    ) -> Option<PlaneViewWheelInput> {
        let idx = self.fullscreen_idx?;
        let end = self.plane_wheel_end_input();
        Some(PlaneViewWheelInput {
            current,
            anchor: self.plane_view_anchor(idx),
            zoom,
            pan,
            pointer,
            canvas,
            notches,
            allowed: self.plane_view_entry_allowed(idx),
            step: self.settings.fullscreen_wheel_zoom_step,
            cover,
            tilt_is_identity: end.tilt_is_identity,
            tilt_drag_owned: end.tilt_drag_owned,
        })
    }
    /// Owner changes retire live projections together; panorama's intent stays on its old path.
    pub(crate) fn retire_exclusive_view_for_owner_change(&mut self, cause: &'static str) -> bool {
        let depth = self.fs_exclusive_view.is_depth();
        if self.fs_exclusive_view.retires_for_owner_change() {
            self.set_fs_exclusive_view(FsExclusiveView::None, cause);
        }
        depth
    }
    pub(crate) fn clear_plane_last_drawn(&mut self) {
        if let FsExclusiveView::PlaneView(state) = &mut self.fs_exclusive_view {
            state.last_drawn = None;
        }
    }
    pub(crate) fn plane_material_description(
        resource: &crate::gpu_lanczos::FullscreenPaintPayload,
        source_size: egui::Vec2,
        texture_size: egui::Vec2,
    ) -> Option<PlaneMaterialDescription> {
        Some(PlaneMaterialDescription {
            source_size: [source_size.x as usize, source_size.y as usize],
            texture_size,
            coverage: resource.source_coverage().source_uv_rect()?,
            sampler_roi: resource
                .visible_source_uv_rect()
                .unwrap_or(egui::Rect::from_min_max(
                    egui::Pos2::ZERO,
                    egui::pos2(1., 1.),
                )),
            display_basis: resource.display_basis(),
            material_kind: resource.page_material_kind(),
        })
    }
    pub(crate) fn select_plane_material(
        &mut self,
        ctx: &egui::Context,
        resource: &crate::gpu_lanczos::FullscreenPaintPayload,
        source_size: egui::Vec2,
        texture_size: egui::Vec2,
    ) -> Option<Arc<PlaneMaterial>> {
        match self.select_plane_materials(ctx, &[(resource, source_size, texture_size)])? {
            PlaneMaterials::Single(material) => Some(material),
            PlaneMaterials::Spread(_) => None,
        }
    }
    pub(crate) fn select_plane_spread_materials(
        &mut self,
        ctx: &egui::Context,
        pages: [(
            &crate::gpu_lanczos::FullscreenPaintPayload,
            egui::Vec2,
            egui::Vec2,
        ); 2],
    ) -> Option<[Arc<PlaneMaterial>; 2]> {
        match self.select_plane_materials(ctx, &pages)? {
            PlaneMaterials::Spread(materials) => Some(materials),
            PlaneMaterials::Single(_) => None,
        }
    }
    fn select_plane_materials(
        &mut self,
        ctx: &egui::Context,
        pages: &[(
            &crate::gpu_lanczos::FullscreenPaintPayload,
            egui::Vec2,
            egui::Vec2,
        )],
    ) -> Option<PlaneMaterials> {
        let FsExclusiveView::PlaneView(state) = &mut self.fs_exclusive_view else {
            return None;
        };
        state.last_drawn = None;
        let requested = pages
            .iter()
            .map(|(resource, source, texture)| {
                Some((
                    resource.source_texture()?,
                    Self::plane_material_description(resource, *source, *texture)?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        let previous = match &state.color {
            PlaneColorPhase::Ready(materials) => Some(materials.clone()),
            PlaneColorPhase::Pending { previous } => previous.clone(),
            PlaneColorPhase::Empty => None,
        }
        .filter(|materials| materials.pages().len() == requested.len());
        let retained = |index: usize| previous.as_ref().map(|group| &group.pages()[index]);
        #[cfg(windows)]
        if let Some(render) = self.wgpu_render_state.clone() {
            let mut renderer = render.renderer.write();
            // Registration is an atomic prerequisite: never copy one new page while
            // its companion is still absent from the renderer's texture registry.
            let sources = requested
                .iter()
                .enumerate()
                .map(|(index, (texture, _))| {
                    if retained(index)
                        .is_some_and(|material| material.copy.texture_id == texture.id())
                    {
                        Some(None)
                    } else {
                        renderer
                            .texture(&texture.id())
                            .and_then(|entry| entry.texture.clone())
                            .map(Some)
                    }
                })
                .collect::<Option<Vec<_>>>();
            if let Some(sources) = sources {
                if renderer
                    .callback_resources
                    .get::<PlaneRendererCache>()
                    .is_none()
                {
                    renderer
                        .callback_resources
                        .insert(PlaneRendererCache::default());
                }
                let cache = renderer
                    .callback_resources
                    .get_mut::<PlaneRendererCache>()
                    .expect("installed plane pipelines");
                let materials = requested
                    .iter()
                    .zip(sources)
                    .enumerate()
                    .map(|(index, ((texture, description), source))| {
                        if source.is_none()
                            && let Some(material) = retained(index)
                            && material.description == *description
                        {
                            return Ok(material.clone());
                        }
                        let copy = if let Some(source) = source {
                            cache.copy_slot(
                                &render.device,
                                &render.queue,
                                texture.id(),
                                &source,
                                render
                                    .adapter
                                    .get_downlevel_capabilities()
                                    .flags
                                    .contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING),
                                index,
                            )?
                        } else {
                            retained(index)
                                .expect("retained source was checked")
                                .copy
                                .clone()
                        };
                        Ok(PlaneMaterial::with_description(copy, *description))
                    })
                    .collect::<Result<Vec<_>, String>>();
                match materials {
                    Ok(materials) => {
                        let group = match materials.as_slice() {
                            [page] => PlaneMaterials::Single(page.clone()),
                            [left, right] => PlaneMaterials::Spread([left.clone(), right.clone()]),
                            _ => unreachable!("a plane display unit has one or two pages"),
                        };
                        state.color = PlaneColorPhase::Ready(group.clone());
                        return Some(group);
                    }
                    Err(error) => {
                        drop(renderer);
                        crate::logger::log(format!("[PlaneView] {error}"));
                        self.set_fs_exclusive_view(FsExclusiveView::None, "plane_copy_failed");
                        self.show_feedback_error(format!("魚眼を終了しました: {error}"));
                        return None;
                    }
                }
            }
            state.color = PlaneColorPhase::Pending {
                previous: previous.clone(),
            };
            // Managed texture registration occurs after UI; request its owning next pass.
            ctx.request_repaint_of(ctx.viewport_id());
        }
        #[cfg(not(windows))]
        let _ = ctx;
        previous
    }
    pub(crate) fn paint_plane_view(
        &mut self,
        painter: &egui::Painter,
        material: Arc<PlaneMaterial>,
        transform: &crate::displayed_image_transform::DisplayedImageTransform,
        canvas: egui::Rect,
        underlay: &crate::ui_fullscreen::FsBgStyle,
        white_companion: Option<egui::Rect>,
    ) -> bool {
        #[cfg(windows)]
        {
            let FsExclusiveView::PlaneView(state) = &self.fs_exclusive_view else {
                return false;
            };
            let rgb = self.settings.fullscreen_image_margin_color;
            let (mut params, k_fill) = PlaneRenderParams::screen_with_fill_mode(
                transform,
                canvas,
                state.pose.lens_center,
                state.pose.strength,
                self.settings.plane_view_lens,
                state.tilt,
                material.description,
                underlay,
                egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                state.fill_mode,
            );
            if let Some(white) = white_companion {
                params = params.with_white_companion(white * transform.pixels_per_point);
            }
            return self.paint_plane_snapshot(painter, material, None, params, k_fill, canvas);
        }
        #[cfg(not(windows))]
        false
    }
    pub(crate) fn paint_plane_spread_view(
        &mut self,
        painter: &egui::Painter,
        materials: [Arc<PlaneMaterial>; 2],
        transforms: &[crate::displayed_image_transform::DisplayedImageTransform; 2],
        spine: egui::Rect,
        effective_quad: Option<[egui::Pos2; 4]>,
        canvas: egui::Rect,
        underlay: &crate::ui_fullscreen::FsBgStyle,
    ) -> bool {
        #[cfg(windows)]
        {
            let FsExclusiveView::PlaneView(state) = &self.fs_exclusive_view else {
                return false;
            };
            let rgb = self.settings.fullscreen_image_margin_color;
            let page_params = [0, 1].map(|slot| {
                PlaneRenderParams::screen_with_fill_mode(
                    &transforms[slot],
                    canvas,
                    state.pose.lens_center,
                    state.pose.strength,
                    self.settings.plane_view_lens,
                    state.tilt,
                    materials[slot].description,
                    underlay,
                    egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                    PlaneFillMode::Locked(0.),
                )
                .0
            });
            let ppp = transforms[0].pixels_per_point;
            let (params, k_fill) = page_params[0]
                .with_second_page(&page_params[1], spine.min.x * ppp)
                .with_effective_quad(
                    effective_quad.map(|quad| quad.map(|point| point * ppp)),
                    state.fill_mode,
                );
            let [left, right] = materials;
            return self.paint_plane_snapshot(painter, left, Some(right), params, k_fill, canvas);
        }
        #[cfg(not(windows))]
        false
    }
    #[cfg(windows)]
    fn paint_plane_snapshot(
        &mut self,
        painter: &egui::Painter,
        material: Arc<PlaneMaterial>,
        second_material: Option<Arc<PlaneMaterial>>,
        params: PlaneRenderParams,
        k_fill: f32,
        canvas: egui::Rect,
    ) -> bool {
        let Some(render) = self.wgpu_render_state.clone() else {
            return false;
        };
        let context = self.edit_request_owner_context();
        let FsExclusiveView::PlaneView(state) = &mut self.fs_exclusive_view else {
            return false;
        };
        let pipeline = render
            .renderer
            .write()
            .callback_resources
            .get_mut::<PlaneRendererCache>()
            .expect("material installed the cache")
            .pipeline(&render.device, render.target_format);
        let snapshot = Arc::new(PlaneFrameSnapshot::new(
            &render.device,
            &pipeline,
            context,
            state.pose.anchor,
            material,
            second_material,
            params,
            k_fill,
        ));
        let clip = canvas.intersect(painter.clip_rect());
        if !clip.is_positive() {
            state.last_drawn = None;
            return false;
        }
        painter.add(egui::Shape::Callback(
            egui_wgpu::Callback::new_paint_callback(
                clip,
                PlaneShaderCallback::new(&render.device, pipeline, snapshot.clone()),
            ),
        ));
        state.last_drawn = Some(snapshot);
        return true;
    }
    pub(crate) fn plane_frame_request(
        &mut self,
        choice: PlaneOutputChoice,
    ) -> Result<PlaneFrameRequest, String> {
        let not_ready = || "魚眼の表示の準備中です".to_owned();
        let idx = self.fullscreen_idx.ok_or_else(not_ready)?;
        let context = self.edit_request_owner_context();
        let anchor = self.plane_view_anchor(idx);
        let FsExclusiveView::PlaneView(state) = &self.fs_exclusive_view else {
            return Err(not_ready());
        };
        let snapshot = state
            .last_drawn
            .as_ref()
            .filter(|frame| {
                frame.context == context && frame.anchor == anchor && state.pose.anchor == anchor
            })
            .cloned()
            .ok_or_else(not_ready)?;
        #[cfg(windows)]
        {
            let render = self.wgpu_render_state.as_ref().ok_or_else(not_ready)?;
            let size = resolve_plane_output_size(
                snapshot.params.canvas().size(),
                choice,
                &render.device.limits(),
            );
            let pipeline = render
                .renderer
                .write()
                .callback_resources
                .get_mut::<PlaneRendererCache>()
                .ok_or_else(not_ready)?
                .pipeline(&render.device, wgpu::TextureFormat::Rgba8Unorm);
            Ok(PlaneFrameRequest {
                snapshot,
                size,
                device: render.device.clone(),
                queue: render.queue.clone(),
                pipeline,
            })
        }
        #[cfg(not(windows))]
        Err(not_ready())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    fn install(app: &mut App) {
        app.items = vec![GridItem::Image("plane-owner.png".into())];
        app.fullscreen_idx = Some(0);
        let pose = PlaneViewPose {
            anchor: app.plane_view_anchor(0),
            strength: 0.5,
            lens_center: egui::Vec2::splat(0.5),
        };
        app.set_fs_exclusive_view(
            FsExclusiveView::PlaneView(PlaneViewState::new(pose)),
            "plane_owner_fixture",
        );
    }
    #[test]
    fn plane_tilt_publication_preserves_only_the_same_anchor_tilt_and_clears_on_exit() {
        let mut app = setup_app_for_test();
        install(&mut app);
        let pose = app.plane_view_pose().unwrap();
        app.set_fs_exclusive_view(FsExclusiveView::None, "plane_publication_before_entry");
        let start = egui::pos2(10., 20.);
        let previous = egui::pos2(30., 40.);
        for mismatch in 0..5 {
            let mut anchor = pose.anchor;
            match mismatch {
                1 => anchor.fs_idx += 1,
                2 => anchor.items_generation += 1,
                3 => {
                    anchor.unit = PlaneUnitIdentity::Single {
                        item: app.item_id(0),
                        slice: crate::page_split::PageSlice::Left,
                    }
                }
                _ => {}
            }
            app.fs_canvas_drag = if mismatch == 4 {
                FsCanvasDrag::PlaneLens {
                    anchor,
                    start,
                    center: egui::Vec2::splat(0.5),
                }
            } else {
                FsCanvasDrag::PlaneTilt {
                    anchor,
                    start,
                    previous,
                }
            };
            let owner = app.fs_canvas_drag;
            app.set_fs_exclusive_view(
                FsExclusiveView::PlaneView(PlaneViewState::new(pose)),
                "plane_publication_fixture",
            );
            assert_eq!(app.plane_view_pose(), Some(pose));
            assert_eq!(
                app.fs_canvas_drag,
                if mismatch == 0 {
                    owner
                } else {
                    FsCanvasDrag::default()
                },
                "only the matching Tilt owner survives publication: {mismatch}"
            );
            app.set_fs_exclusive_view(FsExclusiveView::None, "plane_publication_exit");
            assert_eq!(app.fs_canvas_drag, FsCanvasDrag::default());
        }
    }

    #[test]
    fn plane_actual_presentation_pause_and_terminal_close_leave_sibling_unchanged() {
        let _keys = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        let sibling = app.build_window_context_for_test(917_001, install);
        for from in [
            ViewerPresentation::MainWindow,
            ViewerPresentation::Fullscreen,
            ViewerPresentation::DetachedWindow,
        ] {
            for to in [
                ViewerPresentation::MainWindow,
                ViewerPresentation::Fullscreen,
                ViewerPresentation::DetachedWindow,
            ] {
                app.viewer_presentation = from;
                install(&mut app);
                let feedback = app.commit_viewer_session_deferred_feedback(
                    to,
                    false,
                    "plane_presentation_test",
                );
                assert_eq!(app.fs_exclusive_view.is_plane_view(), from == to);
                assert!(
                    feedback.is_none(),
                    "PlaneView does not publish Depth's reentry notification"
                );
                app.with_viewer_context(sibling, |owner| {
                    assert!(owner.fs_exclusive_view.is_plane_view())
                })
                .unwrap();
            }
        }
        install(&mut app);
        app.pause_mounted_background_work_keep_current_frame();
        assert!(!app.fs_exclusive_view.is_plane_view());
        app.with_viewer_context(sibling, |owner| {
            assert!(owner.fs_exclusive_view.is_plane_view())
        })
        .unwrap();
        app.close_and_retire_context(
            sibling,
            "plane_close_test",
            |owner| owner.close_fullscreen(),
            |owner| {
                assert!(
                    !owner
                        .as_ref()
                        .texture_caches()
                        .fs_exclusive_view
                        .is_plane_view()
                );
            },
        )
        .unwrap();
    }
    #[test]
    fn plane_actual_f11_f12_and_live_pass_handoff_use_existing_session_boundaries() {
        let _keys = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        for in_window in [true, false] {
            app.settings.detached_viewer_enabled = false;
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.video_in_window_mode = in_window;
            app.native_video_in_window_active = in_window;
            app.viewer_presentation = if in_window {
                ViewerPresentation::MainWindow
            } else {
                ViewerPresentation::Fullscreen
            };
            install(&mut app);
            app.toggle_still_window_mode();
            assert!(!app.fs_exclusive_view.is_plane_view());
            install(&mut app);
            app.toggle_detached_viewer_mode();
            assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
            assert!(!app.fs_exclusive_view.is_plane_view());
            assert!(!app.fs_feedback_toast.as_ref().unwrap().0.contains("3D"));
            install(&mut app);
            app.toggle_detached_viewer_mode();
            assert!(!app.fs_exclusive_view.is_plane_view());
        }
        for embedded in [false, true] {
            app.viewer_presentation = if embedded {
                ViewerPresentation::MainWindow
            } else {
                ViewerPresentation::Fullscreen
            };
            app.settings.video_in_window_mode = embedded;
            app.native_video_in_window_active = embedded;
            install(&mut app);
            let destination = app.build_window_context_for_test(917_004, install);
            app.retire_main_depth_for_independent_activation(destination);
            assert_eq!(app.fs_exclusive_view.is_plane_view(), embedded);
            app.with_viewer_context(destination, |owner| {
                assert!(owner.fs_exclusive_view.is_plane_view())
            })
            .unwrap();
            app.close_and_retire_context(
                destination,
                "plane_handoff_test_end",
                |owner| owner.close_fullscreen(),
                |_| (),
            )
            .unwrap();
        }
    }

    #[test]
    fn plane_actual_forks_retire_original_and_child_without_retiring_sibling() {
        let _keys = crate::key_input::lock_test_input();
        for live in [false, true] {
            let mut app = setup_app_for_test();
            install(&mut app);
            let folder = app.tmp.path().join("plane-fork");
            app.current_folder = Some(folder.clone());
            app.items[0] = GridItem::Image(folder.join("page.jpg"));
            let sibling = app.build_window_context_for_test(917_002, install);
            let main = app.viewer_context_main();
            let child = if live {
                app.bind_window(main, 917_003).unwrap();
                app.fork_mounted_live_media_context(917_003)
            } else {
                app.fork_materialized_still_context(&folder, 0)
            };
            assert!(!app.fs_exclusive_view.is_plane_view());
            app.with_viewer_context(child, |owner| {
                assert!(!owner.fs_exclusive_view.is_plane_view())
            })
            .unwrap();
            app.with_viewer_context(sibling, |owner| {
                assert!(owner.fs_exclusive_view.is_plane_view())
            })
            .unwrap();
        }
    }
}
