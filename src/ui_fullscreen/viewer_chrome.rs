//! Shared physical-input and guide boundaries for ordinary viewer and page overview.
use super::*;

#[cfg(test)]
mod release_tests;

impl App {
    pub(super) fn dispatch_viewer_middle_short_click(
        &mut self,
        ctx: &egui::Context,
    ) -> (Option<FsScriptRequest>, crate::app::ViewerCloseResults) {
        let result = self.dispatch_mouse_button(
            ctx,
            crate::ring_shortcut::MouseButtonSlot::Middle,
            crate::app::ActionSurface::Viewer,
            "fullscreen-middle-mouse",
        );
        if let Some(nav) = result.navigation {
            self.mouse_ring_nav = Some(Box::new(nav));
        }
        (result.script_slot, result.close_results)
    }
    pub(super) fn advance_viewer_primary_pointer_frame(
        &mut self,
        ctx: &egui::Context,
        front_primary_owned: bool,
    ) -> FullscreenPrimarySuppressionDecision {
        const FOCUS_RESTORE_GRACE: std::time::Duration = std::time::Duration::from_millis(300);
        let (primary_pressed, pointer_primary_down, primary_released) = ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
            )
        });
        // Retire the previous flow before arming any new press in this pass.
        // A release followed by a press must not retire the new flow's owner.
        let mut primary_suppression =
            self.fs_primary_suppression
                .apply(FullscreenPrimarySuppressionEvent::PointerFrame {
                    released: primary_released,
                });
        if self.cancel_mouse_right_drag_on_primary_press(
            crate::ring_shortcut::RightDragOwner::Root,
            primary_pressed && !front_primary_owned,
        ) {
            primary_suppression = primary_suppression.overridden_by(
                self.arm_fs_primary_suppression(ctx, FullscreenPrimarySuppressionReason::Other),
            );
        }
        if let Some(t) = self.fs_focus_regained_at {
            if t.elapsed() >= FOCUS_RESTORE_GRACE {
                self.fs_focus_regained_at = None;
            } else if !self.fs_primary_suppression.is_active() && pointer_primary_down {
                primary_suppression =
                    primary_suppression.overridden_by(self.arm_fs_primary_suppression(
                        ctx,
                        FullscreenPrimarySuppressionReason::FocusRestore,
                    ));
                self.fs_focus_regained_at = None;
            }
        }
        primary_suppression
    }

    pub(super) fn recognize_viewer_right_drag_frame(
        &mut self,
        ctx: &egui::Context,
        full_rect: egui::Rect,
        is_video: bool,
        secondary_in_overlay_chrome: bool,
        prev_foreground_hwnd: usize,
        overflow_pointer_input: FsFrontPointerFrameInput,
    ) -> FsSecondaryAction {
        let dialog_open_for_right_drag = self.any_dialog_open();
        if dialog_open_for_right_drag {
            self.cancel_mouse_ring_flick();
            self.cancel_mouse_gesture();
            self.fs_secondary_press.cancel();
        }
        let video_in_audio_mode = is_video
            && self
                .fullscreen_idx
                .is_some_and(|idx| self.fs_music_view_active(idx));
        let right_drag_context = self.current_right_drag_context();
        let right_drag_mode = self
            .settings
            .ring_shortcuts
            .right_drag_mode(right_drag_context);
        let secondary_down = ctx.input(|i| i.pointer.secondary_down());
        let secondary_pressed = ctx.input(|i| i.pointer.secondary_pressed());
        let secondary_released = !overflow_pointer_input
            .owns_release(egui::PointerButton::Secondary)
            && ctx.input(|i| i.pointer.secondary_released());
        let secondary_events: Vec<_> = ctx.input(|i| {
            let mut releases = i.pointer.released_buttons_with_click_counts();
            i.pointer
                .button_events()
                .map(|event| {
                    // Both iterators follow the same canonical release order.
                    // Pair before filtering buttons/owners: a frame-wide click
                    // flag could belong to another tap, even at the same point.
                    let egui_click = match event {
                        egui::PointerButtonEvent::Released { .. } => {
                            releases.next().is_some_and(|(_, click)| click.is_some())
                        }
                        egui::PointerButtonEvent::Pressed { .. } => false,
                    };
                    (event, egui_click)
                })
                .filter(|(event, _)| match event {
                    egui::PointerButtonEvent::Pressed { button, .. } => {
                        *button == egui::PointerButton::Secondary
                    }
                    egui::PointerButtonEvent::Released { button, .. } => {
                        *button == egui::PointerButton::Secondary
                            && !overflow_pointer_input.owns_release(*button)
                    }
                })
                .collect()
        });
        let press_owner = overflow_pointer_input.secondary_owner;
        if overflow_pointer_input.secondary_owned {
            self.cancel_mouse_ring_flick();
            self.cancel_mouse_gesture();
            return FsSecondaryAction::None;
        }
        let secondary_pos = fullscreen_pointer_pos_or(ctx, full_rect, full_rect.center());
        // 旧 egui HUD は撤去済 (native presenter overlay が右クリックも独自処理)。
        // egui main window 側に右クリックを吸収すべき HUD 矩形は無い。
        let popup_open = self.spread_popup_open
            || self.fit_popup_open
            || self.panorama_projection_popup_open
            || fs_rotation_popup_open(ctx)
            || fs_still_seek_strip_popup_open(ctx);
        let right_drag_gate_reject = if is_video && !video_in_audio_mode {
            Some("native_video")
        } else if self.analysis_mode {
            Some("analysis")
        } else if dialog_open_for_right_drag {
            Some("dialog")
        } else if self.fs_context_menu_idx.is_some() {
            Some("context_menu")
        } else if popup_open {
            Some("popup")
        } else {
            None
        };
        let passive_press_owner = fullscreen_secondary_press_owner_for_frame(
            press_owner,
            &right_drag_mode,
            right_drag_context,
            right_drag_gate_reject.is_some(),
            secondary_in_overlay_chrome,
        );
        let now = std::time::Instant::now();
        let mut passive_press_outcome = FullscreenSecondaryPressOutcome::None;
        let mut passive_egui_click = false;
        // Process the canonical button edges in order. A positionless terminal
        // cancels the old hold, while a later real press can own a new hold in
        // this same frame. Neither fallback nor later motion supplies an Up point.
        for (event, egui_click) in &secondary_events {
            let (pressed, released, pos) = match *event {
                egui::PointerButtonEvent::Pressed { pos, .. } => (true, false, pos),
                egui::PointerButtonEvent::Released { pos: Some(pos), .. } => (false, true, pos),
                egui::PointerButtonEvent::Released { pos: None, .. } => {
                    self.fs_secondary_press.cancel();
                    continue;
                }
            };
            let outcome = self.fs_secondary_press.advance(
                passive_press_owner,
                FullscreenSecondaryPressSample {
                    pressed,
                    down: pressed,
                    released,
                    pos,
                    now,
                },
            );
            if matches!(
                outcome,
                FullscreenSecondaryPressOutcome::ShortTap(_)
                    | FullscreenSecondaryPressOutcome::LongPress(_)
            ) {
                passive_press_outcome = outcome;
                passive_egui_click = *egui_click;
            }
        }
        let passive_secondary_pos = fullscreen_pointer_pos_or(
            ctx,
            full_rect,
            self.fs_secondary_press
                .start_pos()
                .unwrap_or(full_rect.center()),
        );
        let passive_level_outcome = self.fs_secondary_press.advance(
            passive_press_owner,
            FullscreenSecondaryPressSample {
                pressed: false,
                down: secondary_down,
                released: false,
                pos: passive_secondary_pos,
                now,
            },
        );
        // Cancellation concerns the currently held sequence. It cannot revoke
        // an earlier position-qualified action completed in this same frame.
        if matches!(
            passive_level_outcome,
            FullscreenSecondaryPressOutcome::ShortTap(_)
                | FullscreenSecondaryPressOutcome::LongPress(_)
        ) {
            passive_press_outcome = passive_level_outcome;
        }
        #[cfg(windows)]
        if self.viewer_session_is_detached_or_switching()
            && Self::detached_image_window_debug_enabled()
        {
            let (
                focused,
                event_count,
                key_pressed_count,
                wheel_event_count,
                secondary_button_events,
            ) = ctx.input(|i| {
                let key_pressed_count = i
                    .events
                    .iter()
                    .filter(|event| matches!(event, egui::Event::Key { pressed: true, .. }))
                    .count();
                let wheel_event_count = i
                    .events
                    .iter()
                    .filter(|event| matches!(event, egui::Event::MouseWheel { .. }))
                    .count();
                let secondary_button_events = i
                    .events
                    .iter()
                    .filter(|event| {
                        matches!(
                            event,
                            egui::Event::PointerButton {
                                button: egui::PointerButton::Secondary,
                                ..
                            }
                        )
                    })
                    .count();
                (
                    i.viewport().focused.unwrap_or(false),
                    i.events.len(),
                    key_pressed_count,
                    wheel_event_count,
                    secondary_button_events,
                )
            });
            let right_drag_probe_event_frame =
                secondary_pressed || secondary_released || secondary_button_events > 0;
            if right_drag_probe_event_frame {
                let foreground = current_foreground_hwnd();
                let active_hwnd = self.detached_viewer_host_hwnd_raw() as usize;
                self.log_detached_image_window_debug(crate::safe_format!(
                    "right_drag_probe fs_idx={:?} window_id={:?} window_state={:?} \
                 session={:?} is_video={} video_audio_mode={} analysis={} \
                 dialog={} popup={} context_menu={} focused={} \
                 foreground=0x{foreground:x} active_hwnd=0x{active_hwnd:x} \
                 foreground_matches={} prev_foreground=0x{:x} \
                 secondary_down={} secondary_pressed={} secondary_released={} \
                 secondary_pos=({:.1},{:.1}) secondary_in_overlay_chrome={} \
                 right_drag_context={right_drag_context:?} right_drag_mode={right_drag_mode:?} \
                 gate={} events={} key_pressed={} wheel_events={} secondary_button_events={} \
                 frame={}",
                    self.fullscreen_idx,
                    self.active_detached_window_id(),
                    self.active_detached_window_state(),
                    self.active_detached_session,
                    is_video,
                    video_in_audio_mode,
                    self.analysis_mode,
                    dialog_open_for_right_drag,
                    popup_open,
                    self.fs_context_menu_idx.is_some(),
                    focused,
                    foreground != 0 && foreground == active_hwnd,
                    prev_foreground_hwnd,
                    secondary_down,
                    secondary_pressed,
                    secondary_released,
                    secondary_pos.x,
                    secondary_pos.y,
                    secondary_in_overlay_chrome,
                    right_drag_gate_reject.unwrap_or("ok"),
                    event_count,
                    key_pressed_count,
                    wheel_event_count,
                    secondary_button_events,
                    self.frame_counter
                ));
            }
        }
        if (!is_video || video_in_audio_mode)
            && !self.analysis_mode
            && !dialog_open_for_right_drag
            && self.fs_context_menu_idx.is_none()
            && !self.spread_popup_open
            && !self.fit_popup_open
            && !self.panorama_projection_popup_open
            && !fs_rotation_popup_open(ctx)
            && !fs_still_seek_strip_popup_open(ctx)
        {
            match right_drag_mode {
                crate::ring_shortcut::RightDragMode::RingShortcut => {
                    let Some(ring_context) = right_drag_context.ring_context() else {
                        return FsSecondaryAction::None;
                    };
                    if secondary_in_overlay_chrome {
                        self.cancel_mouse_ring_flick();
                        return FsSecondaryAction::None;
                    }
                    let mut action = FsSecondaryAction::None;
                    for (event, egui_click) in &secondary_events {
                        match *event {
                            egui::PointerButtonEvent::Pressed { pos, .. } => {
                                self.start_mouse_ring_flick(
                                    ctx,
                                    crate::ring_shortcut::RightDragOwner::Root,
                                    ring_context,
                                    pos,
                                    None,
                                );
                            }
                            egui::PointerButtonEvent::Released { pos: Some(pos), .. } => {
                                let recognition = self.recognize_mouse_ring_flick_with_pos(
                                    ctx,
                                    crate::ring_shortcut::RightDragOwner::Root,
                                    ring_context,
                                    pos,
                                    false,
                                    true,
                                );
                                if recognition.command.is_some()
                                    || recognition.outcome
                                        == crate::ring_shortcut::MouseFlickOutcome::ShortTap
                                {
                                    action = FsSecondaryAction::Recognized {
                                        context: right_drag_context,
                                        pos,
                                        egui_click: *egui_click,
                                        recognition,
                                    };
                                }
                            }
                            egui::PointerButtonEvent::Released { pos: None, .. } => {
                                self.cancel_right_drag_for_owner(
                                    crate::ring_shortcut::RightDragOwner::Root,
                                );
                                self.clear_native_video_ring_guide_overlay(ctx);
                            }
                        }
                    }
                    self.recognize_mouse_ring_flick_with_pos(
                        ctx,
                        crate::ring_shortcut::RightDragOwner::Root,
                        ring_context,
                        secondary_pos,
                        secondary_down,
                        false,
                    );
                    return action;
                }
                crate::ring_shortcut::RightDragMode::MouseGesture => {
                    if secondary_in_overlay_chrome {
                        self.cancel_mouse_gesture();
                        return FsSecondaryAction::None;
                    }
                    let mut action = FsSecondaryAction::None;
                    for (event, egui_click) in &secondary_events {
                        match *event {
                            egui::PointerButtonEvent::Pressed { pos, .. } => {
                                self.start_mouse_gesture(
                                    ctx,
                                    crate::ring_shortcut::RightDragOwner::Root,
                                    right_drag_context,
                                    pos,
                                    None,
                                );
                            }
                            egui::PointerButtonEvent::Released { pos: Some(pos), .. } => {
                                let recognition = self.recognize_mouse_gesture_with_pos(
                                    ctx,
                                    crate::ring_shortcut::RightDragOwner::Root,
                                    right_drag_context,
                                    pos,
                                    false,
                                    true,
                                );
                                if recognition.command.is_some()
                                    || recognition.outcome
                                        == crate::ring_shortcut::MouseFlickOutcome::ShortTap
                                {
                                    action = FsSecondaryAction::Recognized {
                                        context: right_drag_context,
                                        pos,
                                        egui_click: *egui_click,
                                        recognition,
                                    };
                                }
                            }
                            egui::PointerButtonEvent::Released { pos: None, .. } => {
                                self.cancel_right_drag_for_owner(
                                    crate::ring_shortcut::RightDragOwner::Root,
                                );
                                if right_drag_context
                                    == crate::ring_shortcut::RightDragContext::VideoFullscreen
                                {
                                    self.clear_native_video_mouse_gesture_overlay(ctx);
                                }
                            }
                        }
                    }
                    self.recognize_mouse_gesture_with_pos(
                        ctx,
                        crate::ring_shortcut::RightDragOwner::Root,
                        right_drag_context,
                        secondary_pos,
                        secondary_down,
                        false,
                    );
                    return action;
                }
                crate::ring_shortcut::RightDragMode::Disabled
                | crate::ring_shortcut::RightDragMode::Unknown(_) => {
                    if right_drag_context == crate::ring_shortcut::RightDragContext::EditMode {
                        return FsSecondaryAction::None;
                    }
                    match passive_press_outcome {
                        FullscreenSecondaryPressOutcome::ShortTap(pos) => {
                            return FsSecondaryAction::ShortTap {
                                context: right_drag_context,
                                pos,
                                egui_click: passive_egui_click,
                            };
                        }
                        FullscreenSecondaryPressOutcome::LongPress(pos) => {
                            return FsSecondaryAction::LongPress(pos);
                        }
                        FullscreenSecondaryPressOutcome::Cancelled
                        | FullscreenSecondaryPressOutcome::None => {}
                    }
                }
            }
        }

        FsSecondaryAction::None
    }

    pub(super) fn handle_viewer_right_drag_frame(
        &mut self,
        ctx: &egui::Context,
        full_rect: egui::Rect,
        is_video: bool,
        secondary_in_overlay_chrome: bool,
        prev_foreground_hwnd: usize,
        front: FsFrontPointerFrameInput,
    ) -> (bool, crate::app::ViewerCloseResults) {
        let action = self.recognize_viewer_right_drag_frame(
            ctx,
            full_rect,
            is_video,
            secondary_in_overlay_chrome,
            prev_foreground_hwnd,
            front,
        );
        // Page overview has no ordinary fullscreen side-panel chrome.
        match self.apply_fs_secondary_input(ctx, action, FullscreenSidePanelClickChrome::default())
        {
            FsSecondaryInputOutcome::CloseRequested => (true, Default::default()),
            FsSecondaryInputOutcome::CompletedClose(results) => (false, results),
            _ => (false, Default::default()),
        }
    }

    pub(super) fn paint_viewer_presentation_interlude(
        &mut self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        ctx: &egui::Context,
        detached: bool,
        canvas_color: egui::Color32,
    ) -> bool {
        #[cfg(windows)]
        let blocked = detached && self.step_detached_viewer_borderless_transition(ctx);
        #[cfg(not(windows))]
        let blocked = {
            let _ = (ctx, detached);
            false
        };
        if blocked {
            ui.painter().rect_filled(full_rect, 0.0, canvas_color);
        }
        blocked
    }

    pub(super) fn draw_viewer_shared_overlays(
        &mut self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        ctx: &egui::Context,
        presentation: FsProgressStyle,
        line: &mut FsProgressLine,
        top_bar: Option<egui::Rect>,
    ) {
        // ── 右上フィードバックトースト ──
        let ring_surface_context =
            self.ring_shortcut_context_for_surface(crate::app::ActionSurface::Viewer);
        if self.mouse_ring_flick.is_some()
            && ring_surface_context == crate::ring_shortcut::RingShortcutContext::VideoFullscreen
        {
            self.sync_native_video_ring_guide_overlay_for_context(ctx, ring_surface_context);
        }
        let mut passive_ui = viewer_passive_overlay_ui(
            ui,
            full_rect,
            self.fullscreen_idx
                .is_some_and(|idx| self.fs_music_view_active(idx)),
        );
        let passive = passive_ui.as_mut().unwrap_or(&mut *ui);
        self.draw_mouse_ring_flick_overlay(passive, full_rect, ring_surface_context);
        self.draw_mouse_gesture_overlay(passive, full_rect, self.current_right_drag_context());
        self.draw_gamepad_ring_overlay(passive, full_rect, crate::app::ActionSurface::Viewer);
        self.draw_gamepad_picker_overlay(ui, full_rect, crate::app::ActionSurface::Viewer);
        self.draw_gamepad_favorite_picker_overlay(ui, full_rect, crate::app::ActionSurface::Viewer);
        self.draw_gamepad_video_marker_picker_overlay(
            ui,
            full_rect,
            crate::app::ActionSurface::Viewer,
        );
        self.draw_feedback_toast_progress(
            ui,
            full_rect,
            ctx,
            crate::app::ActionSurface::Viewer,
            presentation,
            line,
            top_bar,
        );

        self.draw_colorize_wait_overlay_progress(ui, full_rect, ctx, presentation, line);

        // ── スタンプ埋め込み worker の進行表示 (中央「読み込み中」) ──
        self.draw_stamp_embed_overlay_progress(ui, full_rect, ctx, presentation, line);

        // ── 注釈ベイク worker の進行表示 (中央「テキスト処理中…」) ──
        self.draw_comic_bake_overlay_progress(ui, full_rect, ctx, presentation, line);

        // 動画ブックマーク名編集ダイアログは native presenter overlay の
        // 中で描画される (= `native_presenter/overlay_draw.rs::draw_native_*`)。
        // eframe ビューポートからは描画しない。

        // ── 中央の先頭 / 末尾ヒント ──
        self.draw_boundary_hint(passive_ui.as_mut().unwrap_or(&mut *ui), full_rect, ctx);
    }

    pub(super) fn draw_viewer_shared_dialogs(&mut self, ctx: &egui::Context) {
        // ── スロット保存ダイアログ ──
        self.draw_slot_save_dialog(ctx);
        self.draw_favorite_default_clear_confirm_dialog(ctx);
        self.draw_export_dialog(ctx);
        self.draw_export_progress_dialog(ctx);
        if self.depth_export_dialog_in_mounted_viewer() {
            self.draw_depth_export_dialog(ctx);
        }
    }
}

#[cfg(test)]
pub(crate) fn assert_prepared_viewer_frame_idx(ctx: &egui::Context, idx: usize) {
    let viewport = ctx.viewport_id();
    let sample = ctx
        .data(|data| {
            data.get_temp::<FsOriginalPreviewFrameSample>(egui::Id::unique((
                "fs_original_preview_active",
                viewport,
            )))
        })
        .expect("production frame preparation must record its existing observation");
    assert_eq!(
        sample.idx, idx,
        "post-overview consumers must use the landed page frame"
    );
}

// The music panel is a Foreground Area. Put passive guides above it;
// keep pickers on their original layer so their backdrop stays below their Area.
fn viewer_passive_overlay_ui(
    ui: &mut egui::Ui,
    full_rect: egui::Rect,
    music: bool,
) -> Option<egui::Ui> {
    music.then(|| {
        ui.new_child(
            egui::UiBuilder::new()
                .layer_id(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::unique("music_passive_viewer_overlays"),
                ))
                .max_rect(full_rect),
        )
    })
}

#[cfg(test)]
mod favorite_default_confirm_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn viewer_shared_favorite_confirmation_owns_enter_before_fullscreen_close() {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("viewer-standard-fixture");
        app.items = vec![crate::grid_item::GridItem::Image(root.join("page.png"))];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.fullscreen_idx = Some(0);
        app.keymap = crate::keymap::Keymap::from_ini_str("[FsCommon]\nFsClose = Enter\n");
        let favorite = crate::settings::FavoriteEntry::new("viewer fixture".into(), root);
        let id = favorite.id;
        app.settings.favorites.push(favorite);
        app.set_favorite_default(
            id,
            crate::adjustment::AdjustParams {
                brightness: 23.0,
                ..Default::default()
            },
        );
        let fallback = app.settings.global_preset.clone();
        app.request_favorite_specific_default_clear(&[id], fallback);
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    let ctx = ui.ctx().clone();
                    if app.favorite_default_clear_confirm.is_some() {
                        let enter = ctx.input(|input| input.key_pressed(egui::Key::Enter));
                        // Same order as the viewer: shortcut dispatch precedes shared dialogs.
                        assert!(app.handle_fullscreen_root_key_input(&ctx));
                        if enter {
                            assert!(matches!(
                                app.resolve_fs_key_prefix_route(&ctx, 0).disposition,
                                FsKeyDisposition::Terminal(FsKeyPrefixOwner::Modal)
                            ));
                        }
                        let action = app.handle_fs_key_input(&ctx, 0, false);
                        assert!(matches!(
                            action.page_transition,
                            FsKeyPageTransition::Unchanged
                        ));
                        assert!(!action.close && !action.close_to_page_list);
                        assert!(action.page_nav.is_none());
                        assert!(
                            action.ctrl_nav.is_none()
                                && action.book_nav.is_none()
                                && action.jump_to.is_none()
                        );
                        if enter {
                            assert!(ctx.input(|input| input.key_pressed(egui::Key::Enter)));
                        }
                        app.draw_viewer_shared_dialogs(&ctx);
                        if enter {
                            assert!(!ctx.input(|input| input.key_pressed(egui::Key::Enter)));
                        }
                    }
                },
                app,
            );
        h.run_steps(3);
        h.get_by_label("OK");
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert!(h.state().favorite_default_clear_confirm.is_none());
        assert!(!h.state().adjustment_favorite_params.contains_key(&id));
        assert_eq!(h.state().fullscreen_idx, Some(0));
    }
}
