use super::*;
use crate::app::{
    FsNavigationChromeContinuation, FsNavigationDisplayDemand, FsNavigationDisplayTarget,
    FsNavigationPurpose, FsNavigationSequence, FsNavigationSequenceTarget, FsNavigationTargetPhase,
};

fn fixture(ctx: &egui::Context) -> crate::app::AppTestEnvForTest {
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

fn step(app: &mut App, ctx: &egui::Context, idx: usize, delta: i32) {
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

fn sequence(target: FsNavigationSequenceTarget, purpose: FsNavigationPurpose) -> Box<FsHoldover> {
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
                FsNavigationPurpose::ListOrderNavigation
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
