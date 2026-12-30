//! Ordered wheel delivery through the production fullscreen merge/navigation owners.
use super::page_turn_submission_tests::ready_app;
use super::*;

fn wheel(y: f32, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, y),
        modifiers,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    }
}

fn frame(ctx: &egui::Context, events: Vec<egui::Event>, mut run: impl FnMut(&mut egui::Ui)) {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            events: std::iter::once(egui::Event::PointerMoved(egui::pos2(300.0, 200.0)))
                .chain(events)
                .collect(),
            ..Default::default()
        },
        |ui| run(ui),
    )
    .drop_without_applying_deltas();
}

pub(super) fn collect_actual_merge(
    app: &mut App,
    ui: &mut egui::Ui,
    suppress_navigation: bool,
) -> (FsWheelFrameResult, Option<ViewerOperationId>) {
    collect_actual_merge_with_foreground(app, ui, suppress_navigation, 0)
}

pub(super) fn collect_actual_merge_with_foreground(
    app: &mut App,
    ui: &mut egui::Ui,
    suppress_navigation: bool,
    previous_foreground: usize,
) -> (FsWheelFrameResult, Option<ViewerOperationId>) {
    let ctx = ui.ctx().clone();
    let cursor_active = ctx.input(fullscreen_cursor_active);
    // Exact operation identities are a contract of the enabled presentation
    // ingress. Mixed deliveries have several facts, so the existing one-input
    // animation budget declines an effect while navigation admission stays live.
    app.page_turn_pre_draw(&ctx);
    let idx = app.fullscreen_idx.unwrap();
    let state = app.prepare_fullscreen_state(&ctx, idx, FsPageTurnDecision::normal());
    let mut operation = None;
    let (overflow_pointer_input, overflow_touch_excluded) =
        app.capture_fs_front_pointer_input(&ctx, ui.max_rect());
    let primary_suppression =
        app.advance_viewer_primary_pointer_frame(&ctx, overflow_pointer_input.primary_owned);
    let result = app.handle_fs_wheel_and_click_frame(
        ui,
        &ctx,
        cursor_active,
        ui.max_rect(),
        &state,
        StillSeekGeometry::bar_only(),
        false,
        previous_foreground,
        &mut None,
        None,
        primary_suppression,
        false,
        &mut operation,
        suppress_navigation,
        true,
        overflow_pointer_input,
        &overflow_touch_excluded,
    );
    (result, operation)
}

pub(super) fn actual_merge(
    app: &mut App,
    ui: &mut egui::Ui,
    suppress_navigation: bool,
) -> (FsWheelFrameResult, Option<ViewerOperationId>) {
    let (mut result, mut operation) = collect_actual_merge(app, ui, suppress_navigation);
    if let Some(mut proposal) = result.deferred.take() {
        app.claim_fs_wheel_frame_after_ui(&mut proposal);
        result = app.apply_fs_wheel_frame_proposal(proposal, suppress_navigation, &mut operation);
    }
    (result, operation)
}

fn finish(
    app: &mut App,
    ui: &egui::Ui,
    result: &FsWheelFrameResult,
    operation: Option<ViewerOperationId>,
) {
    if let Some(idx) = app.fullscreen_idx {
        app.handle_fs_navigation_with_operation(
            ui.ctx(),
            result.close,
            false,
            None,
            None,
            None,
            result.page_nav,
            None,
            idx,
            operation,
        );
    }
}

fn install(ctx: &egui::Context) {
    page_turn::install(ctx);
    install_fs_navigator_input_tracking(ctx);
}

#[test]
fn section1840_lock_only_metadata_panel_wheel_stays_with_panel() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    for locked in [false, true] {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut app = ready_app(&ctx, SpreadMode::Single);
        app.settings.fullscreen_navigator_visible = false;
        app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::Hover;
        app.settings.fullscreen_chrome_suppression.info = false;
        app.fs_info_panel.open = crate::ui_helpers::MetadataPanelOpenState::Closed;
        app.fs_info_panel.hover_active = false;
        app.fs_info_panel.locked = locked;
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
        let pos = metadata_panel_rect(full).center();
        frame(
            &ctx,
            vec![
                egui::Event::PointerMoved(pos),
                wheel(-120.0, egui::Modifiers::NONE),
            ],
            |ui| {
                let (result, _) = actual_merge(&mut app, ui, false);
                assert!(!app.fs_info_panel.hover_active);
                assert_eq!(result.page_nav.is_none(), locked, "locked={locked}");
                assert_eq!(result.wheel_navigation_produced, !locked, "locked={locked}");
            },
        );
    }
}

#[test]
fn fullscreen_side_panel_mixed_ctrl_and_plain_line_wheel_preserves_scrollarea_tail() {
    use crate::wheel_input::tests::smoothing_input;
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.fullscreen_navigator_visible = false;
    app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
    app.fs_info_panel.open = crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle;
    let full_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
    let panel = metadata_panel_rect(full_rect);
    let mut previous = 0.0;
    for pass in 0..14 {
        let events = if pass == 0 {
            vec![egui::Event::PointerMoved(panel.center())]
        } else if pass == 10 {
            // Both routes must be delivered in this single pass. The last plain
            // event leaves egui's accumulated smoothing classified as scrolling.
            [egui::Modifiers::CTRL, egui::Modifiers::NONE]
                .into_iter()
                .map(|modifiers| egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, -1.0),
                    modifiers,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                })
                .collect()
        } else {
            vec![]
        };
        let output = ctx.run_ui(smoothing_input(pass, events), |ui| {
            if pass > 10 {
                assert!(ctx.input(|i| i.events.is_empty() && i.smooth_scroll_delta.y < 0.0));
            }
            let (result, _) = actual_merge(&mut app, ui, false);
            assert!(
                result.page_nav.is_none(),
                "plain wheel belongs to the side panel"
            );
            if pass == 10 {
                assert_ne!(app.fs_zoom, 1.0, "Ctrl wheel still zooms");
                let options = ctx.options(|o| o.input_options);
                let remaining =
                    ctx.input(|i| crate::wheel_input::remaining_wheel_inputs(i, options));
                assert_eq!(remaining.len(), 1);
                assert_eq!(remaining[0].modifiers, egui::Modifiers::NONE);
            }
            let mut offset = 0.0;
            egui::Area::new(egui::Id::unique("mixed_wheel_fullscreen_side_panel"))
                .fixed_pos(panel.min)
                .order(egui::Order::Foreground)
                .show(&ctx, |ui| {
                    ui.set_min_size(panel.size());
                    ui.set_max_size(panel.size());
                    let output = egui::ScrollArea::vertical()
                        .id_salt("mixed_wheel_fullscreen_side_panel_scroll")
                        .auto_shrink([false, false])
                        .max_height(panel.height())
                        .show(ui, |ui| {
                            ui.allocate_space(egui::vec2(panel.width() - 24.0, 2000.0));
                        });
                    offset = output.state.clamped_offset().y;
                });
            if pass > 10 {
                assert!(
                    offset > previous,
                    "remaining plain wheel keeps scrolling: pass={pass}"
                );
            }
            previous = offset;
        });
        output.drop_without_applying_deltas();
    }
}

#[test]
fn egui037_wheel_frame_plain_ctrl_plain_preserves_order_and_existing_target_admission() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    frame(
        &ctx,
        vec![
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE),
        ],
        |ui| {
            let (result, operation) = actual_merge(&mut app, ui, false);
            assert_eq!(
                app.fullscreen_idx,
                Some(1),
                "first plain interval is accepted before zoom"
            );
            assert!(app.fs_zoom > 1.0, "Ctrl zoom belongs to page one");
            assert_eq!(result.page_nav, FsPageNav::Delta(1));
            assert!(result.wheel_navigation_produced);
            assert!(matches!(
                operation,
                Some(ViewerOperationId::Pointer { ordinal: 3, .. })
            ));
            finish(&mut app, ui, &result, operation);
            assert_eq!(
                app.fullscreen_idx,
                Some(1),
                "the existing unpainted Display sequence rejects the second target"
            );
            assert!(
                app.fs_zoom > 1.0,
                "a rejected target must retain page one's zoom"
            );
        },
    );
}

#[test]
fn egui037_wheel_frame_trailing_zoom_does_not_restore_superseded_key_navigation() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    frame(
        &ctx,
        vec![
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
        ],
        |ui| {
            let (result, operation) = actual_merge(&mut app, ui, false);
            assert_eq!(app.fullscreen_idx, Some(1));
            assert!(app.fs_zoom > 1.0);
            assert!(result.page_nav.is_none());
            assert!(
                result.wheel_navigation_produced,
                "frame merge must supersede the key even with no final nav"
            );
            finish(&mut app, ui, &result, operation);
            assert_eq!(app.fullscreen_idx, Some(1));
        },
    );
}

#[test]
fn egui037_wheel_frame_close_and_context_priority_do_not_commit_intermediate_pages() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    frame(
        &ctx,
        vec![
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE),
        ],
        |ui| {
            let (result, _) = actual_merge(&mut app, ui, true);
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(
                app.fs_zoom > 1.0,
                "released zoom side effect remains on the old page"
            );
            assert_eq!(result.page_nav, FsPageNav::Delta(1));
            assert!(result.wheel_navigation_produced);
        },
    );
}

#[test]
fn egui037_wheel_frame_spread_targets_and_boundary_are_resolved_after_prior_acceptance() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    for mode in [SpreadMode::Ltr, SpreadMode::Rtl] {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut app = ready_app(&ctx, mode);
        app.settings.page_turn_animation_enabled = true;
        frame(
            &ctx,
            vec![
                wheel(-120.0, egui::Modifiers::NONE),
                wheel(120.0, egui::Modifiers::CTRL),
                wheel(-120.0, egui::Modifiers::NONE),
            ],
            |ui| {
                let (result, operation) = actual_merge(&mut app, ui, false);
                assert_eq!(app.fullscreen_idx, Some(2));
                assert!(app.fs_zoom > 1.0);
                assert_eq!(result.page_nav, FsPageNav::Boundary { at_end: true });
                finish(&mut app, ui, &result, operation);
                assert_eq!(app.fullscreen_idx, Some(2));
                assert!(app.fs_boundary_hint.is_some());
            },
        );
    }
}

#[test]
fn egui037_wheel_frame_homogeneous_notches_keep_one_legacy_navigation() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    frame(
        &ctx,
        vec![
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(-120.0, egui::Modifiers::NONE),
        ],
        |ui| {
            let (result, operation) = actual_merge(&mut app, ui, false);
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(result.page_nav, FsPageNav::Delta(1));
            assert!(matches!(
                operation,
                Some(ViewerOperationId::Pointer { ordinal: 2, .. })
            ));
            finish(&mut app, ui, &result, operation);
            assert_eq!(app.fullscreen_idx, Some(1));
        },
    );
}

#[test]
fn egui037_wheel_frame_real_discard_does_not_dispatch_consumed_intervals_again() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    let mut passes = 0;
    frame(
        &ctx,
        vec![
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE),
        ],
        |ui| {
            let (result, operation) = actual_merge(&mut app, ui, false);
            finish(&mut app, ui, &result, operation);
            assert_eq!(app.fullscreen_idx, Some(1));
            passes += 1;
            if passes == 1 {
                ui.ctx()
                    .request_discard("replay the consumed mixed wheel frame");
            } else {
                assert!(!result.wheel_navigation_produced);
            }
        },
    );
    assert!(passes >= 2);
}

#[test]
fn egui037_wheel_frame_split_changes_slice_before_resolving_the_next_interval() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    for mode in [SpreadMode::SplitLtr, SpreadMode::SplitRtl] {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut app = ready_app(&ctx, mode);
        app.settings.page_turn_animation_enabled = true;
        if let Some(FsCacheEntry::Static { source_dims, .. }) = app.fs_cache.get_mut(&0) {
            *source_dims = Some([240, 120]);
        }
        app.record_page_dims_for_spread(0, (240, 120));
        let order = crate::page_split::SplitDirection::from_spread_mode(mode).unwrap();
        app.fullscreen_page_slice = order.first();
        frame(
            &ctx,
            vec![
                wheel(-120.0, egui::Modifiers::NONE),
                wheel(120.0, egui::Modifiers::CTRL),
                wheel(-120.0, egui::Modifiers::NONE),
            ],
            |ui| {
                let (result, operation) = actual_merge(&mut app, ui, false);
                assert_eq!(app.fullscreen_idx, Some(0));
                assert_eq!(app.fullscreen_page_slice, order.second());
                assert!(app.fs_zoom > 1.0);
                assert_eq!(
                    result.page_nav,
                    FsPageNav::Split(crate::page_split::PresentationStep::whole(1))
                );
                finish(&mut app, ui, &result, operation);
                assert_eq!(app.fullscreen_idx, Some(1));
                assert_eq!(
                    app.fullscreen_page_slice,
                    crate::page_split::PageSlice::Full
                );
            },
        );
    }
}

#[test]
fn egui037_wheel_frame_click_classification_uses_released_zoom_before_click_order() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    // Register the production canvas before the real press/release input.
    frame(&ctx, Vec::new(), |ui| {
        let _ = actual_merge(&mut app, ui, false);
    });
    let click = |pressed| egui::Event::PointerButton {
        pos: egui::pos2(450.0, 200.0),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &ctx,
        vec![
            egui::Event::PointerMoved(egui::pos2(450.0, 200.0)),
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE),
            click(true),
            click(false),
        ],
        |ui| {
            let (result, operation) = actual_merge(&mut app, ui, false);
            assert_eq!(
                app.fullscreen_idx,
                Some(1),
                "zoomed click must not supersede both wheel intervals"
            );
            assert_eq!(result.page_nav, FsPageNav::Delta(1));
            assert!(
                matches!(
                    operation,
                    Some(ViewerOperationId::Pointer { ordinal: 4, .. })
                ),
                "the final wheel, rather than the non-navigating click, owns the command"
            );
            finish(&mut app, ui, &result, operation);
            assert_eq!(app.fullscreen_idx, Some(1));
        },
    );
}

#[test]
fn egui037_wheel_frame_final_bar_close_priority_is_known_before_any_navigation_dispatch() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    frame(
        &ctx,
        vec![
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE),
        ],
        |ui| {
            let (mut result, mut operation) = collect_actual_merge(&mut app, ui, false);
            assert_eq!(
                app.fullscreen_idx,
                Some(0),
                "collecting a proposal cannot navigate before the bar is drawn"
            );
            assert_eq!(app.fs_zoom, 1.0);
            let mut proposal = result
                .deferred
                .take()
                .expect("mixed navigation belongs to the final frame merge");
            app.claim_fs_wheel_frame_after_ui(&mut proposal);
            let result = app.apply_fs_wheel_frame_proposal(proposal, true, &mut operation);
            assert_eq!(
                app.fullscreen_idx,
                Some(0),
                "the bar's Close supersedes every wheel target"
            );
            assert!(
                app.fs_zoom > 1.0,
                "released non-navigation zoom effects remain intact"
            );
            assert_eq!(result.page_nav, FsPageNav::Delta(1));
        },
    );
}

#[test]
fn egui037_wheel_frame_front_owner_consumption_before_final_merge_cannot_revive_motion() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    frame(
        &ctx,
        vec![
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE),
        ],
        |ui| {
            let (mut result, mut operation) = collect_actual_merge(&mut app, ui, false);
            crate::wheel_input::consume_popup_wheel_input(ui.ctx());
            let mut proposal = result.deferred.take().unwrap();
            app.claim_fs_wheel_frame_after_ui(&mut proposal);
            let result = app.apply_fs_wheel_frame_proposal(proposal, false, &mut operation);
            assert!(!result.wheel_navigation_produced);
            assert!(result.page_nav.is_none());
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.fs_zoom, 1.0);
        },
    );
}

#[test]
fn egui037_wheel_frame_child_discard_preserves_owned_intervals_until_final_frame_merge() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    let mut owned = None;
    let mut operation = None;
    let mut passes = 0;
    frame(
        &ctx,
        vec![
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE),
        ],
        |ui| {
            let (mut result, current_operation) = collect_actual_merge(&mut app, ui, false);
            if let Some(proposal) = result.deferred.take() {
                owned = Some(proposal);
            }
            if current_operation.is_some() {
                operation = current_operation;
            }
            if let Some(proposal) = owned.as_mut() {
                app.claim_fs_wheel_frame_after_ui(proposal);
            }
            assert_eq!(app.fullscreen_idx, Some(0));
            passes += 1;
            if passes == 1 {
                ui.ctx()
                    .request_discard("exercise child replay before final frame navigation");
            }
        },
    );
    assert!(passes >= 2);
    let result = app.apply_fs_wheel_frame_proposal(owned.unwrap(), false, &mut operation);
    assert_eq!(app.fullscreen_idx, Some(1));
    assert!(app.fs_zoom > 1.0);
    assert_eq!(result.page_nav, FsPageNav::Delta(1));
    assert!(matches!(
        operation,
        Some(ViewerOperationId::Pointer { ordinal: 3, .. })
    ));
}

#[cfg(windows)]
#[test]
fn egui037_wheel_frame_intermediate_audio_ctrl_uses_timeline_owner_once() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    let audio = app.tmp.path().join("ordered-wheel.flac");
    app.items[1] = GridItem::Audio(audio.clone());
    app.fs_cache.insert(
        1,
        FsCacheEntry::Video {
            player: Box::new(crate::video::VideoPlayer::stream_ready_disconnected_for_test(audio)),
            load_seq: 1,
        },
    );
    let before = app.settings.music_timeline_row_secs();
    frame(
        &ctx,
        vec![
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE),
        ],
        |ui| {
            let (mut result, mut operation) = collect_actual_merge(&mut app, ui, false);
            let mut proposal = result.deferred.take().unwrap();
            proposal.music_ctrl_wheel_gate_reached = true;
            app.claim_fs_wheel_frame_after_ui(&mut proposal);
            let result = app.apply_fs_wheel_frame_proposal(proposal, false, &mut operation);
            assert_eq!(
                app.fullscreen_idx,
                Some(1),
                "the first interval adopted the cached audio page"
            );
            assert_ne!(
                app.settings.music_timeline_row_secs(),
                before,
                "Ctrl belongs to the intermediate timeline"
            );
            assert_eq!(
                app.fs_zoom, 1.0,
                "timeline wheel cannot change hidden image zoom"
            );
            assert_eq!(result.page_nav, FsPageNav::Delta(1));
            let after = app.settings.music_timeline_row_secs();
            app.handle_music_timeline_ctrl_wheel_after_hud(ui.ctx(), 1, true);
            assert_eq!(
                app.settings.music_timeline_row_secs(),
                after,
                "the ordinary after-HUD owner cannot replay claimed input"
            );
        },
    );
}

#[test]
fn egui037_wheel_frame_zoom_only_applies_before_paint_without_a_deferred_navigation() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    frame(&ctx, vec![wheel(120.0, egui::Modifiers::CTRL)], |ui| {
        let (result, _) = collect_actual_merge(&mut app, ui, false);
        assert!(result.deferred.is_none());
        assert!(!result.wheel_navigation_produced);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.fs_zoom > 1.0);
    });
}

fn recognized_command(
    action: crate::ring_shortcut::RingActionId,
    gesture: bool,
) -> FsSecondaryAction {
    use crate::ring_shortcut::*;
    let command = if gesture {
        RightDragCommand::MouseGesture {
            origin: crate::assigned_route::AssignmentOrigin::Legacy(
                crate::assigned_route::screen_for_right_drag(RightDragContext::ImageFullscreen),
            ),
            context: RightDragContext::ImageFullscreen,
            action,
            pattern_label: "R".into(),
            show_result_toast: false,
        }
    } else {
        RightDragCommand::RingShortcut {
            origin: crate::assigned_route::AssignmentOrigin::Legacy(
                crate::assigned_route::screen_for_context(RingShortcutContext::ImageFullscreen),
            ),
            context: RingShortcutContext::ImageFullscreen,
            action,
            direction: RingDirection::Right,
            source: "ordered-wheel-regression",
        }
    };
    FsSecondaryAction::Recognized {
        context: RightDragContext::ImageFullscreen,
        pos: egui::pos2(300.0, 200.0),
        egui_click: false,
        recognition: RightDragRecognition::command(command),
    }
}

#[test]
fn egui037_wheel_frame_recognized_home_end_keep_command_admission_before_final_wheel() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    use crate::ring_shortcut::RingActionId;
    for gesture in [false, true] {
        for (action, target, final_target) in [
            (RingActionId::ImageHome, 0, 1),
            (RingActionId::ImageEnd, 3, 3),
        ] {
            let ctx = egui::Context::default();
            install(&ctx);
            let mut app = ready_app(&ctx, SpreadMode::Single);
            app.settings.page_turn_animation_enabled = true;
            app.fullscreen_idx = Some(1);
            frame(
                &ctx,
                vec![
                    wheel(-120.0, egui::Modifiers::NONE),
                    wheel(120.0, egui::Modifiers::CTRL),
                    wheel(-120.0, egui::Modifiers::NONE),
                ],
                |ui| {
                    let (mut result, mut operation) = collect_actual_merge(&mut app, ui, false);
                    let mut proposal = result.deferred.take().unwrap();
                    proposal.secondary_action = recognized_command(action.clone(), gesture);
                    app.claim_fs_wheel_frame_after_ui(&mut proposal);
                    let result = app.apply_fs_wheel_frame_proposal(proposal, false, &mut operation);
                    assert_eq!(
                        app.fullscreen_idx,
                        Some(target),
                        "the real command owner must accept Home/End before a wheel Display sequence exists"
                    );
                    // Home/End use the existing nonsequential jump owner. That
                    // owner lands without opening a Display sequence, so the
                    // released sole final wheel remains eligible after it.
                    assert!(!app.fs_navigation_sequence_blocks_new_target());
                    assert_eq!(result.page_nav, FsPageNav::Delta(1));
                    assert!(result.wheel_navigation_produced);
                    assert!(matches!(
                        operation,
                        Some(ViewerOperationId::Pointer { ordinal: 3, .. })
                    ));
                    finish(&mut app, ui, &result, operation);
                    assert_eq!(
                        app.fullscreen_idx,
                        Some(final_target),
                        "the sole final wheel follows the accepted command using existing navigation/boundary admission"
                    );
                },
            );
        }
    }
}

#[test]
fn egui037_wheel_frame_recognized_tree_sibling_own_folder_admission_before_final_wheel() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    use crate::ring_shortcut::RingActionId;
    for gesture in [false, true] {
        for action in [
            RingActionId::TreeFolderNext,
            RingActionId::SiblingFolderNext,
        ] {
            let ctx = egui::Context::default();
            install(&ctx);
            let mut app = ready_app(&ctx, SpreadMode::Single);
            app.settings.page_turn_animation_enabled = true;
            app.fullscreen_idx = Some(1);
            let current = app.tmp.path().join("a-current");
            std::fs::create_dir(&current).unwrap();
            std::fs::create_dir(app.tmp.path().join("b-next")).unwrap();
            app.current_folder = Some(current);
            frame(
                &ctx,
                vec![
                    wheel(-120.0, egui::Modifiers::NONE),
                    wheel(120.0, egui::Modifiers::CTRL),
                    wheel(-120.0, egui::Modifiers::NONE),
                ],
                |ui| {
                    let (mut result, mut operation) = collect_actual_merge(&mut app, ui, false);
                    let mut proposal = result.deferred.take().unwrap();
                    proposal.secondary_action = recognized_command(action.clone(), gesture);
                    app.claim_fs_wheel_frame_after_ui(&mut proposal);
                    let result = app.apply_fs_wheel_frame_proposal(proposal, false, &mut operation);
                    assert_eq!(app.fullscreen_idx, Some(1));
                    assert!(
                        matches!(
                            app.fs_holdover_tex
                                .as_deref()
                                .and_then(FsHoldover::navigation_sequence)
                                .map(|sequence| &sequence.target),
                            Some(crate::app::FsNavigationSequenceTarget::FolderItems { .. })
                        ),
                        "the real tree/sibling command must own folder admission, not a wheel Display sequence"
                    );
                    finish(&mut app, ui, &result, operation);
                    assert_eq!(app.fullscreen_idx, Some(1));
                },
            );
        }
    }
}

#[test]
fn egui037_wheel_frame_recognized_close_terminates_final_wheel_without_reopening() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    use crate::ring_shortcut::*;
    for variant in 0..3 {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut app = ready_app(&ctx, SpreadMode::Single);
        app.settings.ring_shortcuts.short_right_click_image =
            ViewerShortRightClickAction::CloseFullscreen;
        app.settings.page_turn_animation_enabled = true;
        app.fullscreen_idx = Some(1);
        frame(
            &ctx,
            vec![
                wheel(-120.0, egui::Modifiers::NONE),
                wheel(120.0, egui::Modifiers::CTRL),
                wheel(-120.0, egui::Modifiers::NONE),
            ],
            |ui| {
                let (mut result, mut operation) = collect_actual_merge(&mut app, ui, false);
                let mut proposal = result.deferred.take().unwrap();
                proposal.secondary_action = if variant == 2 {
                    FsSecondaryAction::Recognized {
                        context: RightDragContext::ImageFullscreen,
                        pos: egui::pos2(300.0, 200.0),
                        egui_click: false,
                        recognition: RightDragRecognition::command(
                            RightDragCommand::ViewerShortRightClick {
                                context: RightDragContext::ImageFullscreen,
                                pos: egui::pos2(300.0, 200.0),
                            },
                        ),
                    }
                } else {
                    recognized_command(RingActionId::CloseFullscreen, variant == 1)
                };
                app.claim_fs_wheel_frame_after_ui(&mut proposal);
                let result = app.apply_fs_wheel_frame_proposal(proposal, false, &mut operation);
                assert!(app.fullscreen_idx.is_none());
                assert!(result.page_nav.is_none());
                assert!(
                    result.wheel_navigation_produced,
                    "the terminal command must keep superseded key navigation from returning"
                );
                assert!(operation.is_none());
                app.handle_fs_navigation_with_operation(
                    ui.ctx(),
                    false,
                    false,
                    None,
                    None,
                    None,
                    result.page_nav,
                    None,
                    1,
                    operation,
                );
                assert!(
                    app.fullscreen_idx.is_none(),
                    "the final frame owner cannot reopen the closed viewer"
                );
            },
        );
    }
}

#[test]
fn egui037_wheel_frame_recognition_without_command_does_not_block_ordered_delivery() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    use crate::ring_shortcut::*;
    for outcome in [MouseFlickOutcome::None, MouseFlickOutcome::Cancelled] {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut app = ready_app(&ctx, SpreadMode::Single);
        app.settings.page_turn_animation_enabled = true;
        frame(
            &ctx,
            vec![
                wheel(-120.0, egui::Modifiers::NONE),
                wheel(120.0, egui::Modifiers::CTRL),
                wheel(-120.0, egui::Modifiers::NONE),
            ],
            |ui| {
                let (mut result, mut operation) = collect_actual_merge(&mut app, ui, false);
                let mut proposal = result.deferred.take().unwrap();
                proposal.secondary_action = FsSecondaryAction::Recognized {
                    context: RightDragContext::ImageFullscreen,
                    pos: egui::pos2(300.0, 200.0),
                    egui_click: false,
                    recognition: RightDragRecognition::outcome(outcome),
                };
                app.claim_fs_wheel_frame_after_ui(&mut proposal);
                let result = app.apply_fs_wheel_frame_proposal(proposal, false, &mut operation);
                assert_eq!(app.fullscreen_idx, Some(1));
                assert!(app.fs_zoom > 1.0);
                assert_eq!(result.page_nav, FsPageNav::Delta(1));
            },
        );
    }
}

#[test]
fn egui037_wheel_frame_recognized_live_return_keeps_original_page_and_return_owner() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    use crate::app::{BookmarkViewReturnGridState, BookmarkViewState, FullscreenCloseState};
    use crate::bookmark_browser::BookmarkViewReturnTarget;
    use crate::ring_shortcut::*;
    for kind in ["book-opening", "effective-folder", "auto-open-zip"] {
        for variant in 0..3 {
            let ctx = egui::Context::default();
            install(&ctx);
            let mut app = ready_app(&ctx, SpreadMode::Single);
            app.settings.ring_shortcuts.short_right_click_image =
                ViewerShortRightClickAction::CloseFullscreen;
            app.settings.page_turn_animation_enabled = true;
            app.settings.auto_fullscreen_zip_pdf = kind == "auto-open-zip";
            app.settings.auto_fullscreen_image_folders = false;
            app.fullscreen_idx = Some(1);
            app.selected = Some(1);
            app.grid_scroll.set_position(73.0);
            app.slideshow_playing = true;
            app.slideshow_anchor_idx = app.fullscreen_idx;
            app.slideshow_next_at = std::time::Instant::now() - std::time::Duration::from_secs(1);
            let logical = app.tmp.path().join("books").join(match kind {
                "book-opening" => "volume",
                "effective-folder" => "volume.7z",
                _ => "volume.zip",
            });
            app.current_folder = Some(if kind == "effective-folder" {
                app.tmp.path().join("cache").join("internal.zip")
            } else {
                logical.clone()
            });
            app.archive_source_override = (kind == "effective-folder").then(|| logical.clone());
            if kind != "auto-open-zip" {
                app.bookmark_view_state = Some(BookmarkViewState::Opening {
                    target: BookmarkViewReturnTarget::Book(logical.clone()),
                    grid: BookmarkViewReturnGridState {
                        row_keys: vec![(0, 1), (0, 2)],
                        selected_key: Some((0, 2)),
                        opened_key: Some((0, 2)),
                        scroll_offset_y: 73.0,
                    },
                });
                assert_eq!(app.effective_folder(), Some(logical));
                assert!(app.bookmark_view_back_nav().is_some());
            } else {
                assert!(app.auto_open_for_current_container());
            }
            let bookmark_owner = app.bookmark_view_state.clone();
            let folder_owner = app.current_folder.clone();
            let history_before = app.last_reading_history_touch.clone();
            let destination = app.page_turn_destination();
            let items = app.items_generation;
            frame(
                &ctx,
                vec![
                    wheel(-120.0, egui::Modifiers::NONE),
                    wheel(120.0, egui::Modifiers::CTRL),
                    wheel(-120.0, egui::Modifiers::NONE),
                ],
                |ui| {
                    let (mut result, mut operation) = collect_actual_merge(&mut app, ui, false);
                    let mut proposal = result.deferred.take().unwrap();
                    proposal.secondary_action = if variant == 2 {
                        FsSecondaryAction::Recognized {
                            context: RightDragContext::ImageFullscreen,
                            pos: egui::pos2(300.0, 200.0),
                            egui_click: false,
                            recognition: RightDragRecognition::command(
                                RightDragCommand::ViewerShortRightClick {
                                    context: RightDragContext::ImageFullscreen,
                                    pos: egui::pos2(300.0, 200.0),
                                },
                            ),
                        }
                    } else {
                        recognized_command(RingActionId::CloseFullscreen, variant == 1)
                    };
                    app.claim_fs_wheel_frame_after_ui(&mut proposal);
                    assert!(app.slideshow_playing);
                    assert_eq!(app.slideshow_anchor_idx, Some(1));
                    assert!(app.slideshow_next_at <= std::time::Instant::now());
                    let result = app.apply_fs_wheel_frame_proposal(proposal, false, &mut operation);
                    assert!(
                        matches!(
                            app.pending_return_to_parent.state,
                            FullscreenCloseState::Live
                                | FullscreenCloseState::LiveWithPresentation(_)
                        ),
                        "{kind}: command {variant} must leave its accepted return pending"
                    );
                    assert!(app.pending_return_to_parent.is_pending());
                    assert!(!app.slideshow_playing);
                    assert!(app.slideshow_anchor_idx.is_none());
                    assert_eq!(app.fullscreen_idx, Some(1));
                    assert_eq!(app.page_turn_destination(), destination);
                    assert_eq!(app.items_generation, items);
                    assert!(result.page_nav.is_none());
                    assert!(operation.is_none());
                    assert!(result.wheel_navigation_produced);
                    finish(&mut app, ui, &result, operation);
                    assert!(matches!(
                        app.pending_return_to_parent.state,
                        FullscreenCloseState::Live | FullscreenCloseState::LiveWithPresentation(_)
                    ));
                    assert_eq!(
                        app.fullscreen_idx,
                        Some(1),
                        "old wheel must not advance before return consumption"
                    );
                    assert!(!app.slideshow_playing);
                    assert!(app.slideshow_anchor_idx.is_none());
                    assert_eq!(app.page_turn_destination(), destination);
                    assert_eq!(app.items_generation, items);
                    assert_eq!(app.selected, Some(1));
                    assert_eq!(app.grid_scroll.offset(), 73.0);
                    assert_eq!(app.bookmark_view_state, bookmark_owner);
                    assert_eq!(app.current_folder, folder_owner);
                    assert_eq!(app.last_reading_history_touch, history_before);
                },
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn egui037_wheel_frame_true_close_stops_only_projected_timer_and_manual_stop_keeps_settings() {
    let _serial = crate::key_input::lock_test_input();
    use crate::app::{ContinuousReadingScrollTransition, HistoryTrigger};

    let ctx = egui::Context::default();
    let mut app = ready_app(&ctx, SpreadMode::Single);
    let closing = app.build_window_context_for_test(46019, |viewer| {
        viewer.fullscreen_idx = Some(0);
        viewer.slideshow_playing = true;
        viewer.slideshow_anchor_idx = Some(0);
        viewer.continuous_reading_scroll_transition =
            Some(ContinuousReadingScrollTransition::AwaitingReanchor {
                history_trigger: HistoryTrigger::UserChosen,
            });
        viewer.slideshow_scroll_range_cache = Some((0, 10.0, 20.0));
    });
    app.fullscreen_idx = Some(1);
    app.slideshow_playing = true;
    app.slideshow_anchor_idx = Some(1);
    app.continuous_reading_scroll_transition =
        Some(ContinuousReadingScrollTransition::AwaitingReanchor {
            history_trigger: HistoryTrigger::UserChosen,
        });
    app.slideshow_scroll_range_cache = Some((1, 30.0, 40.0));
    let main_deadline = app.slideshow_next_at;
    app.fs_overflow_panel_state = FsOverflowPanelState::Slideshow;

    app.with_window_context_for_test(closing, |viewer| {
        assert_eq!(
            viewer.fs_overflow_panel_state,
            FsOverflowPanelState::Slideshow
        );
        viewer.finish_fullscreen_navigation_for_true_close();
        assert!(!viewer.slideshow_playing);
        assert!(viewer.slideshow_anchor_idx.is_none());
        assert!(viewer.continuous_reading_scroll_transition.is_none());
        assert!(viewer.slideshow_scroll_range_cache.is_none());
        assert_eq!(
            viewer.fs_overflow_panel_state,
            FsOverflowPanelState::Slideshow
        );
        assert_eq!(viewer.fullscreen_idx, Some(0));
    });
    assert_eq!(app.fullscreen_idx, Some(1));
    assert!(app.slideshow_playing);
    assert_eq!(app.slideshow_anchor_idx, Some(1));
    assert_eq!(app.slideshow_next_at, main_deadline);
    assert!(matches!(
        app.continuous_reading_scroll_transition,
        Some(ContinuousReadingScrollTransition::AwaitingReanchor { .. })
    ));
    assert_eq!(app.slideshow_scroll_range_cache, Some((1, 30.0, 40.0)));
    assert_eq!(app.fs_overflow_panel_state, FsOverflowPanelState::Slideshow);

    assert!(app.stop_slideshow_playback());
    assert!(!app.slideshow_playing);
    assert!(app.slideshow_anchor_idx.is_none());
    assert!(app.continuous_reading_scroll_transition.is_none());
    assert!(app.slideshow_scroll_range_cache.is_none());
    assert_eq!(app.fs_overflow_panel_state, FsOverflowPanelState::Slideshow);
    app.fs_overflow_panel_state = FsOverflowPanelState::Slideshow;
    assert!(!app.stop_slideshow_playback());
    assert_eq!(app.fs_overflow_panel_state, FsOverflowPanelState::Slideshow);
}

/// Real nested immediate passes: returning from the child switches this same
/// Context back to root before the production merge applies its owned proposal.
fn install_immediate_child_input(ctx: &egui::Context, focused: bool, events: Vec<egui::Event>) {
    ctx.set_embed_viewports(false);
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("wheel_immediate_child_input"),
            (focused, events),
        )
    });
    egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
        let (focused, events) = ctx.data(|data| {
            data.get_temp::<(bool, Vec<egui::Event>)>(egui::Id::unique(
                "wheel_immediate_child_input",
            ))
            .unwrap()
        });
        let mut raw = egui::RawInput {
            viewport_id: viewport.ids.this,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            focused,
            events,
            ..Default::default()
        };
        raw.viewports.insert(
            viewport.ids.this,
            egui::ViewportInfo {
                parent: Some(viewport.ids.parent),
                focused: Some(focused),
                ..Default::default()
            },
        );
        ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui))
            .drop_without_applying_deltas();
    });
}

#[test]
fn child_raw_wheel_discard_preserves_roots_next_pass_smoothing_baseline() {
    use crate::wheel_input::tests::smoothing_input;
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut next = Vec::new();
    for with_child in [false, true] {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut app = ready_app(&ctx, SpreadMode::Single);
        let line = |modifiers| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -1.0),
            modifiers,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        };
        if with_child {
            install_immediate_child_input(&ctx, true, vec![line(egui::Modifiers::CTRL)]);
        }
        let output = ctx.run_ui(
            smoothing_input(0, vec![line(egui::Modifiers::NONE)]),
            |_| {
                if with_child {
                    ctx.show_viewport_immediate(
                        egui::ViewportId::from_hash_of("wheel-tail-child"),
                        egui::ViewportBuilder::default(),
                        |ui, _| {
                            actual_merge(&mut app, ui, false);
                            let options = ctx.options(|o| o.input_options);
                            assert!(ctx.input(|i| {
                                crate::wheel_input::remaining_wheel_inputs(i, options).is_empty()
                            }));
                        },
                    );
                }
            },
        );
        output.drop_without_applying_deltas();
        if with_child {
            install_immediate_child_input(&ctx, true, vec![]);
        }
        let output = ctx.run_ui(smoothing_input(1, vec![]), |_| {
            next.push(ctx.input(|i| (i.smooth_scroll_delta, i.zoom_delta())));
            if with_child {
                ctx.show_viewport_immediate(
                    egui::ViewportId::from_hash_of("wheel-tail-child"),
                    egui::ViewportBuilder::default(),
                    |_, _| {
                        ctx.input(|i| {
                            assert_eq!(i.smooth_scroll_delta, egui::Vec2::ZERO);
                            assert_eq!(i.zoom_delta(), 1.0);
                        })
                    },
                );
            }
        });
        output.drop_without_applying_deltas();
    }
    assert!(
        next[0].0.y < 0.0,
        "baseline must contain a pending root tail"
    );
    assert_eq!(next[1], next[0], "child discard is viewport-local");
}

#[test]
fn egui037_wheel_frame_actual_immediate_child_keeps_zoom_anchor_and_root_wheel() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    let child_pointer = egui::pos2(180.0, 160.0);
    install_immediate_child_input(
        &ctx,
        true,
        vec![
            egui::Event::PointerMoved(child_pointer),
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE),
        ],
    );
    frame(
        &ctx,
        vec![
            egui::Event::PointerMoved(egui::pos2(510.0, 310.0)),
            wheel(73.0, egui::Modifiers::CTRL),
            wheel(-41.0, egui::Modifiers::NONE),
        ],
        |root_ui| {
            let root_before = ctx.input(|input| {
                (
                    input.events.clone(),
                    input.raw.events.clone(),
                    input.smooth_scroll_delta,
                )
            });
            let mut proposal = None;
            let mut operation = None;
            let mut expected = (1.0, egui::Vec2::ZERO);
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of("wheel-child"),
                egui::ViewportBuilder::default(),
                |ui, class| {
                    assert!(class == egui::ViewportClass::Immediate);
                    let geometry = app.still_seek_geometry_for_idx(ctx.content_rect(), 1, false);
                    let image_rect = app.fullscreen_media_rect_with_geometry(
                        ctx.content_rect(),
                        1,
                        false,
                        geometry,
                    );
                    App::apply_wheel_zoom(
                        &mut expected.0,
                        &mut expected.1,
                        120.0,
                        crate::settings::FullscreenWheelZoomStep::Standard,
                        Some(child_pointer),
                        image_rect.center(),
                    );
                    let (mut result, current_operation) = collect_actual_merge(&mut app, ui, false);
                    let mut owned = result.deferred.take().expect("mixed child delivery");
                    app.claim_fs_wheel_frame_after_ui(&mut owned);
                    assert!(ctx.input(|input| {
                        !input
                            .events
                            .iter()
                            .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
                    }));
                    proposal = Some(owned);
                    operation = current_operation;
                },
            );
            assert_eq!(ctx.viewport_id(), egui::ViewportId::ROOT);
            let result =
                app.apply_fs_wheel_frame_proposal(proposal.take().unwrap(), false, &mut operation);
            assert_eq!(app.fullscreen_idx, Some(1));
            assert_eq!(app.fs_zoom, expected.0);
            assert!(
                (app.fs_pan - expected.1).length() < 0.001,
                "child pointer anchors zoom: actual={:?}, expected={:?}",
                app.fs_pan,
                expected.1
            );
            assert_eq!(result.page_nav, FsPageNav::Delta(1));
            assert_eq!(
                ctx.input(|input| (
                    input.events.clone(),
                    input.raw.events.clone(),
                    input.smooth_scroll_delta
                )),
                root_before,
                "child-owned ordinals cannot consume root events or deltas"
            );
            assert!(matches!(
                operation,
                Some(ViewerOperationId::Pointer { ordinal: 3, .. })
            ));
            finish(&mut app, root_ui, &result, operation);
            assert_eq!(
                app.fullscreen_idx,
                Some(1),
                "the existing unpainted Display sequence rejects the final target"
            );
            assert_eq!(app.fs_zoom, expected.0);
            assert!((app.fs_pan - expected.1).length() < 0.001);
        },
    );
}

#[cfg(windows)]
#[test]
fn egui037_wheel_frame_actual_immediate_child_music_gate_uses_child_focus() {
    let _serial = crate::key_input::lock_test_input();
    crate::key_input::clear_test_frame();
    for child_focused in [false, true] {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut app = ready_app(&ctx, SpreadMode::Single);
        app.settings.page_turn_animation_enabled = true;
        let audio = app.tmp.path().join("immediate-wheel.flac");
        app.items[1] = GridItem::Audio(audio.clone());
        app.fs_cache.insert(
            1,
            FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(audio),
                ),
                load_seq: 1,
            },
        );
        install_immediate_child_input(
            &ctx,
            child_focused,
            vec![
                egui::Event::PointerMoved(egui::pos2(180.0, 160.0)),
                wheel(-120.0, egui::Modifiers::NONE),
                wheel(120.0, egui::Modifiers::CTRL),
            ],
        );
        let before = app.settings.music_timeline_row_secs();
        frame(&ctx, vec![wheel(73.0, egui::Modifiers::CTRL)], |_| {
            let root_before = ctx.input(|input| {
                (
                    input.events.clone(),
                    input.raw.events.clone(),
                    input.smooth_scroll_delta,
                )
            });
            let mut proposal = None;
            let mut operation = None;
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of("wheel-music-child"),
                egui::ViewportBuilder::default(),
                |ui, _| {
                    let (mut result, current_operation) = collect_actual_merge(&mut app, ui, false);
                    let mut owned = result.deferred.take().expect("mixed child delivery");
                    owned.music_ctrl_wheel_gate_reached = true;
                    app.claim_fs_wheel_frame_after_ui(&mut owned);
                    proposal = Some(owned);
                    operation = current_operation;
                },
            );
            // Root remains focused; child admission must not read this permit.
            assert!(
                crate::keyboard_input::keyboard_input_permits(&ctx)
                    .discrete
                    .is_some()
            );
            let _ =
                app.apply_fs_wheel_frame_proposal(proposal.take().unwrap(), false, &mut operation);
            assert_eq!(app.fullscreen_idx, Some(1));
            assert_eq!(
                app.settings.music_timeline_row_secs() != before,
                child_focused
            );
            assert_eq!(
                ctx.input(|input| (
                    input.events.clone(),
                    input.raw.events.clone(),
                    input.smooth_scroll_delta
                )),
                root_before
            );
        });
    }
}

#[test]
fn egui037_wheel_frame_actual_immediate_child_click_keeps_operation_identity() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install(&ctx);
    let mut app = ready_app(&ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = true;
    let child = egui::ViewportId::from_hash_of("wheel-click-child");
    let pos = egui::pos2(400.0, 200.0);
    // Establish the real child's canvas hit target before delivering a click.
    install_immediate_child_input(&ctx, true, vec![egui::Event::PointerMoved(pos)]);
    frame(&ctx, vec![], |_| {
        ctx.show_viewport_immediate(child, egui::ViewportBuilder::default(), |ui, _| {
            let (result, _) = actual_merge(&mut app, ui, false);
            assert!(result.page_nav.is_none());
        });
    });
    page_turn::take_test_events();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    install_immediate_child_input(
        &ctx,
        true,
        vec![
            egui::Event::PointerMoved(pos),
            wheel(-120.0, egui::Modifiers::NONE),
            wheel(120.0, egui::Modifiers::ALT),
            button(true),
            button(false),
        ],
    );
    frame(&ctx, vec![wheel(-41.0, egui::Modifiers::NONE)], |root_ui| {
        let root_before = ctx.input(|input| input.events.clone());
        let mut proposal = None;
        let mut operation = None;
        let mut click_operation = None;
        ctx.show_viewport_immediate(child, egui::ViewportBuilder::default(), |ui, _| {
            let (mut result, current_operation) = collect_actual_merge(&mut app, ui, false);
            let mut owned = result
                .deferred
                .take()
                .expect("mixed wheel plus child click");
            assert!(matches!(
                owned.canvas_click,
                FsCanvasClickAction::PageSide(_)
            ));
            click_operation = app.page_turn_pointer_navigation_operation(&ctx, "pointer");
            assert!(matches!(
                click_operation,
                Some(ViewerOperationId::Pointer { source, .. }) if source == child
            ));
            app.claim_fs_wheel_frame_after_ui(&mut owned);
            proposal = Some(owned);
            operation = current_operation;
        });
        assert_eq!(ctx.viewport_id(), egui::ViewportId::ROOT);
        assert!(
            app.page_turn_pointer_navigation_operation(&ctx, "pointer")
                .is_none()
        );
        let result =
            app.apply_fs_wheel_frame_proposal(proposal.take().unwrap(), false, &mut operation);
        assert!(!result.page_nav.is_none());
        assert_eq!(
            operation, click_operation,
            "PageSide retains the child's click identity"
        );
        finish(&mut app, root_ui, &result, operation);
        let events = page_turn::take_test_events();
        assert!(
            events.iter().any(|(fact, _, _)| {
                Some(fact.operation_id) == click_operation
                    && fact.source == child
                    && fact.cause == "pointer"
            }),
            "final navigation emits the child's click identity: {events:?}"
        );
        assert!(
            !events.iter().any(|(fact, _, _)| {
                matches!(
                    fact.operation_id,
                    ViewerOperationId::UnattributedNavigation(_)
                )
            }),
            "navigation diagnostics must retain the original child input fact"
        );
        assert_eq!(ctx.input(|input| input.events.clone()), root_before);
    });
}
