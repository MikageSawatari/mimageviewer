use super::*;
use crate::app::{
    FsNavigationChromeContinuation, FsNavigationDisplayDemand, FsNavigationDisplayTarget,
    FsNavigationPurpose, FsNavigationSequence, FsNavigationSequenceTarget, FsNavigationTargetPhase,
};

impl App {
    /// Headless ingress shared with the RAR investigation tests. Keep this beside the
    /// private canvas handler so the tests need no production visibility changes.
    pub(crate) fn boundary_advance_rar_input_for_test(&mut self, ctx: &egui::Context, input: &str) {
        self.boundary_advance_rar_input_impl_for_test(ctx, input, true);
    }

    pub(crate) fn boundary_advance_rar_pending_input_for_test(
        &mut self,
        ctx: &egui::Context,
        input: &str,
    ) {
        self.boundary_advance_rar_input_impl_for_test(ctx, input, false);
    }

    fn boundary_advance_rar_input_impl_for_test(
        &mut self,
        ctx: &egui::Context,
        input: &str,
        expect_navigation: bool,
    ) {
        install_fs_navigator_input_tracking(ctx);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
        let pos = egui::pos2(
            if input == "left-side-click" {
                150.0
            } else {
                450.0
            },
            200.0,
        );
        let idx = self.fullscreen_idx.expect("RAR last display unit");
        let start_time = ctx.input(|input| input.time);
        for frame in 0..3 {
            let modifiers = if matches!(input, "ctrl-down" | "ctrl-up") {
                egui::Modifiers::CTRL
            } else {
                egui::Modifiers::NONE
            };
            let mut events = vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::PointerMoved(pos),
            ];
            match (input, frame) {
                ("wheel" | "wheel-back", 2) => events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, if input == "wheel-back" { 1.0 } else { -1.0 }),
                    modifiers,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                }),
                ("right-side-click" | "left-side-click", 1 | 2) => {
                    events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: frame == 1,
                        modifiers,
                    })
                }
                ("ctrl-down" | "ctrl-up", 2) => events.push(egui::Event::Key {
                    key: if input == "ctrl-up" {
                        egui::Key::ArrowUp
                    } else {
                        egui::Key::ArrowDown
                    },
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }),
                _ => {}
            }
            self.frame_counter += 1;
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(rect),
                    time: Some(start_time + (frame + 1) as f64 * 0.05),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    crate::keyboard_input::cache_keyboard_owner(
                        ctx,
                        crate::keyboard_input::KeyboardOwner::ApplicationShortcut {
                            scope: crate::keyboard_input::ShortcutScope::new(
                                ctx.viewport_id(),
                                crate::keyboard_input::ShortcutSurface::Fullscreen,
                            ),
                        },
                    );
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                            root_ui,
                            |ui| {
                                if matches!(input, "ctrl-down" | "ctrl-up") {
                                    let action = self.handle_fs_key_input(
                                        ctx,
                                        idx,
                                        self.spread_mode.is_spread(),
                                    );
                                    if expect_navigation {
                                        assert_eq!(
                                            action.ctrl_nav,
                                            (frame == 2).then_some(if input == "ctrl-up" {
                                                -1
                                            } else {
                                                1
                                            })
                                        );
                                    }
                                    self.handle_fs_navigation(
                                        ctx,
                                        action.close,
                                        action.close_to_page_list,
                                        action.ctrl_nav,
                                        action.sibling_nav(),
                                        action.mouse_nav,
                                        action.page_nav,
                                        action.jump_to,
                                        idx,
                                    );
                                } else {
                                    let state = self.prepare_fullscreen_state(
                                        ctx,
                                        idx,
                                        FsPageTurnDecision::normal(),
                                    );
                                    let (nav, close) = self
                                        .handle_fs_wheel_and_click_with_geometry(
                                            ui,
                                            ctx,
                                            rect,
                                            &state,
                                            StillSeekGeometry::bar_only(),
                                            self.spread_mode.is_spread(),
                                            0,
                                            &mut None,
                                            None,
                                            false,
                                        );
                                    assert!(!close);
                                    if expect_navigation {
                                        assert_eq!(
                                            !nav.is_none(),
                                            frame == 2,
                                            "{input}: frame {frame}"
                                        );
                                    }
                                    self.handle_fs_navigation(
                                        ctx, false, false, None, None, None, nav, None, idx,
                                    );
                                }
                            },
                        );
                    });
                },
            )
            .drop_without_applying_deltas();
        }
    }
}

pub(super) fn fixture(ctx: &egui::Context) -> crate::app::AppTestEnvForTest {
    let mut app = super::page_turn_submission_tests::ready_app(ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = false;
    app.settings.fullscreen_manual_nav_advance_folder = true;
    let root = app.tmp.path().join("boundary-advance");
    for name in ["a", "b"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("page.png"), b"navigation fixture").unwrap();
    }
    app.current_folder = Some(root.join("a"));
    app
}

pub(super) fn step(app: &mut App, ctx: &egui::Context, idx: usize, delta: i32) {
    app.fullscreen_idx = Some(idx);
    let nav = app.spread_page_nav(delta);
    app.handle_fs_navigation(ctx, false, false, None, None, None, nav, None, idx);
}

#[test]
fn boundary_advance_1023_single_end_actions_and_previous_edge() {
    for (wrap, advance) in [(false, false), (true, false), (false, true), (true, true)] {
        for notices in [false, true] {
            let ctx = egui::Context::default();
            let mut app = fixture(&ctx);
            app.settings.fullscreen_manual_nav_wrap = wrap;
            app.settings.fullscreen_manual_nav_advance_folder = advance;
            app.settings.fullscreen_boundary_notice_visible = notices;
            assert_eq!(app.manual_nav_wrap_enabled(), wrap && !advance);
            step(&mut app, &ctx, 3, 1);
            if advance {
                assert!(app.folder_nav_in_flight());
                assert_eq!(
                    app.pending_folder_nav_mode_for_test().perf_tag(),
                    "fullscreen"
                );
                assert!(app.fs_boundary_hint.is_none());
                app.cancel_pending_folder_nav();
            } else if wrap {
                assert_eq!(app.fullscreen_idx, Some(0));
                assert!(app.fs_boundary_hint.is_none());
            } else {
                assert!(matches!(
                    app.fs_boundary_hint,
                    Some(FsBoundaryHint::Edge { at_end: true, .. })
                ));
            }
        }
    }
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    step(&mut app, &ctx, 0, -1);
    assert!(!app.folder_nav_in_flight());
    assert!(matches!(
        app.fs_boundary_hint,
        Some(FsBoundaryHint::Edge { at_end: false, .. })
    ));
}

#[test]
fn boundary_advance_1023_spread_split_and_continuous_manual_end() {
    for mode in [
        SpreadMode::Ltr,
        SpreadMode::Rtl,
        SpreadMode::SplitLtr,
        SpreadMode::SplitRtl,
    ] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        app.spread_mode = mode;
        if mode.is_split() {
            for idx in 0..4 {
                // The resident source dimensions, rather than only metadata, own split steps.
                if let Some(FsCacheEntry::Static { source_dims, .. }) = app.fs_cache.get_mut(&idx) {
                    *source_dims = Some([2000, 1000]);
                }
                app.record_page_dims_for_spread(idx, (2000, 1000));
            }
            app.fullscreen_page_slice = if mode == SpreadMode::SplitLtr {
                crate::page_split::PageSlice::Left
            } else {
                crate::page_split::PageSlice::Right
            };
            step(&mut app, &ctx, 3, 1);
            assert!(
                !app.folder_nav_in_flight(),
                "the second half is still readable"
            );
            assert_eq!(app.fullscreen_idx, Some(3));
            step(&mut app, &ctx, 3, 1);
        } else {
            step(&mut app, &ctx, 2, 1);
        }
        assert!(app.folder_nav_in_flight(), "{mode:?}");
        assert!(app.fs_boundary_hint.is_none());
        app.cancel_pending_folder_nav();
    }
    for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        app.reading_flow = flow;
        step(&mut app, &ctx, 3, 1);
        assert!(app.folder_nav_in_flight());
        assert!(app.fs_boundary_hint.is_none());
        app.cancel_pending_folder_nav();
    }
}

pub(super) fn sequence(
    target: FsNavigationSequenceTarget,
    purpose: FsNavigationPurpose,
) -> Box<FsHoldover> {
    Box::new(FsHoldover::NavigationSequence(FsNavigationSequence {
        previous: None,
        chrome: FsNavigationChromeContinuation::None,
        purpose,
        opened_at: std::time::Instant::now(),
        target,
    }))
}

#[test]
fn boundary_advance_1023_acceptance_distinguishes_page_wait_folder_wait_and_failed_rendition() {
    for kind in ["page", "folder", "password", "list", "lock", "failed"] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        let demand = FsNavigationDisplayDemand::navigation_only(3, vec![3]);
        let target = match kind {
            "folder" => FsNavigationSequenceTarget::FolderItems {
                accepted_generation: app.items_generation,
            },
            "password" => FsNavigationSequenceTarget::AwaitingPassword {
                accepted_generation: app.items_generation,
            },
            _ => FsNavigationSequenceTarget::Display(FsNavigationDisplayTarget {
                items_generation: app.items_generation,
                anchor_idx: 3,
                accept_rendition: false,
                phase: if kind == "failed" {
                    FsNavigationTargetPhase::RenditionFailed { demand }
                } else {
                    FsNavigationTargetPhase::Awaiting { demand }
                },
            }),
        };
        app.fs_holdover_tex = Some(sequence(
            target,
            if kind == "list" {
                FsNavigationPurpose::SingleBookNavigation(
                    crate::app::BookNavigationAdmission::ListOrder,
                )
            } else {
                FsNavigationPurpose::Ordinary
            },
        ));
        if kind == "lock" {
            app.fs_holdover_tex = None;
            app.fs_nav_locked_gen = Some(app.items_generation);
        }
        assert_eq!(
            app.fullscreen_context_navigation_in_progress(),
            kind != "failed",
            "{kind}"
        );
        assert_eq!(
            app.fullscreen_folder_navigation_in_progress(),
            !matches!(kind, "page" | "failed"),
            "{kind}"
        );
        step(&mut app, &ctx, 3, 1);
        assert_eq!(app.folder_nav_in_flight(), kind == "failed", "{kind}");
        assert!(app.fs_boundary_hint.is_none(), "{kind}");
        assert_eq!(app.pending_folder_nav_steps_for_test(), 0);
        app.cancel_pending_folder_nav();
    }
}

#[test]
fn boundary_advance_1023_local_filter_uses_ctrl_down_noop_and_end_jump_keeps_edge() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.show_search_bar = true;
    step(&mut app, &ctx, 3, 1);
    assert!(!app.folder_nav_in_flight());
    assert!(matches!(
        app.fs_boundary_hint,
        Some(FsBoundaryHint::NavNoOp {
            reason: FsNavNoOpReason::LocalFilterActive,
            ..
        })
    ));
    app.show_search_bar = false;
    app.fs_boundary_hint = None;
    assert_eq!(app.fullscreen_boundary_jump_target(3, true), None);
    assert!(!app.folder_nav_in_flight());
    assert!(matches!(
        app.fs_boundary_hint,
        Some(FsBoundaryHint::Edge { at_end: true, .. })
    ));
}
