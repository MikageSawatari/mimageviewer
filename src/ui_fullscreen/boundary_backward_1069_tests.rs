use super::boundary_advance_1023_tests::{fixture, sequence, step};
use super::*;
use crate::app::{
    BookNavigationAdmission, FolderNavLanding, FolderNavMode, FsFolderNavigationOrigin,
    FsNavigationPurpose, FsNavigationSequenceTarget,
};

impl App {
    pub(crate) fn section1069_reconcile_split_for_test(&mut self, idx: usize) {
        self.reconcile_fullscreen_page_slice(idx);
    }
}

#[test]
fn section1069_router_previous_carries_last_and_next_keeps_configured() {
    for backward in [false, true] {
        for forward in [false, true] {
            let ctx = egui::Context::default();
            let mut app = fixture(&ctx);
            app.settings.fullscreen_manual_nav_advance_backward = backward;
            step(
                &mut app,
                &ctx,
                if forward { 3 } else { 0 },
                if forward { 1 } else { -1 },
            );
            if forward || backward {
                assert!(app.folder_nav_in_flight());
                let expected = if forward {
                    FolderNavLanding::Configured
                } else {
                    FolderNavLanding::Last
                };
                assert!(
                    matches!(app.pending_folder_nav_mode_for_test(), FolderNavMode::Fullscreen { landing } if *landing == expected)
                );
                assert!(app.fs_boundary_hint.is_none());
                if !forward {
                    assert_eq!(
                        app.fs_holdover_tex
                            .as_deref()
                            .unwrap()
                            .folder_navigation_origin(),
                        FsFolderNavigationOrigin::Single(BookNavigationAdmission::ExplicitLast)
                    );
                    assert!(app.inflight_fullscreen_folder_nav_mode(false).is_none());
                }
                app.cancel_pending_folder_nav();
            } else {
                assert!(!app.folder_nav_in_flight());
                assert!(matches!(
                    app.fs_boundary_hint,
                    Some(FsBoundaryHint::Edge { at_end: false, .. })
                ));
            }
        }
    }
}

#[test]
fn section1069_wheel_and_click_previous_reach_router() {
    for input in ["wheel-back", "left-side-click"] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        app.settings.fullscreen_manual_nav_advance_backward = true;
        app.fullscreen_idx = Some(0);
        app.boundary_advance_rar_input_for_test(&ctx, input);
        assert!(app.folder_nav_in_flight(), "{input}");
        assert!(matches!(
            app.pending_folder_nav_mode_for_test(),
            FolderNavMode::Fullscreen {
                landing: FolderNavLanding::Last
            }
        ));
        app.cancel_pending_folder_nav();
    }
}

#[test]
fn section1069_last_drops_pending_sequence_and_display_lock_without_accumulating() {
    for locked in [false, true] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        app.settings.fullscreen_manual_nav_advance_backward = true;
        if locked {
            app.fs_nav_locked_gen = Some(app.items_generation);
        } else {
            app.fs_holdover_tex = Some(sequence(
                FsNavigationSequenceTarget::FolderItems {
                    accepted_generation: app.items_generation,
                },
                FsNavigationPurpose::Ordinary,
            ));
        }
        app.handle_fullscreen_ctrl_nav_context_at(&ctx, 0, false, false, FolderNavLanding::Last);
        assert!(!app.folder_nav_in_flight());
        assert_eq!(app.pending_folder_nav_steps_for_test(), 0);
        assert!(app.fs_boundary_hint.is_none());
    }
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.fullscreen_manual_nav_advance_backward = true;
    step(&mut app, &ctx, 0, -1);
    assert!(app.folder_nav_in_flight());
    step(&mut app, &ctx, 0, -1);
    assert_eq!(app.pending_folder_nav_steps_for_test(), 0);
    assert!(matches!(
        app.pending_folder_nav_mode_for_test(),
        FolderNavMode::Fullscreen {
            landing: FolderNavLanding::Last
        }
    ));
    app.cancel_pending_folder_nav();
}

#[test]
fn section1069_unsupported_origins_show_noop_without_requests() {
    use crate::app::top_level_grid_view::{
        CollectionGridIdentity, SmartFolderViewState, TopLevelGridSurface,
    };
    for origin in [
        "collection",
        "smart-root",
        "smart-child",
        "snapshot",
        "fav",
        "filter",
        "expansion",
        "global",
        "global-drill",
    ] {
        let ctx = egui::Context::default();
        let mut app = super::book_navigation_1040_tests::ready(&ctx);
        app.settings.fullscreen_manual_nav_advance_folder = true;
        app.settings.fullscreen_manual_nav_advance_backward = true;
        let folder = app.current_folder.clone().unwrap();
        match origin {
            "collection" => {
                app.top_level_grid_view.begin(
                    TopLevelGridSurface::Collection(CollectionGridIdentity {
                        collection_id: crate::collection_store::CollectionId::new(),
                    }),
                    None,
                );
            }
            "smart-root" | "smart-child" => {
                let mut state =
                    SmartFolderViewState::root(uuid::Uuid::new_v4(), vec![folder.clone()]);
                if origin == "smart-child" {
                    assert!(state.enter_containing_path(&folder));
                }
                app.top_level_grid_view
                    .begin(TopLevelGridSurface::SmartFolder(state), None);
            }
            "snapshot" => {
                app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
            }
            "fav" => {
                app.favsearch.active = true;
                app.favsearch.nav_stack = vec![folder];
            }
            "filter" => app.show_search_bar = true,
            "expansion" => app.items_are_subfolder_expansion_view = true,
            "global" => app.global_search.active = true,
            "global-drill" => {
                app.global_search.active = true;
                app.global_search.drill = Some(crate::global_search_ui::DrillState {
                    container_root: folder.clone(),
                    current_path: folder,
                    is_zip: false,
                });
            }
            _ => unreachable!(),
        }
        step(&mut app, &ctx, 0, -1);
        assert!(!app.folder_nav_in_flight(), "{origin}");
        assert_eq!(app.pending_folder_nav_steps_for_test(), 0);
        let expected = match origin {
            "filter" => FsNavNoOpReason::LocalFilterActive,
            "expansion" => FsNavNoOpReason::SubfolderExpansion,
            "global" => FsNavNoOpReason::SearchResultList,
            _ => FsNavNoOpReason::PreviousBookLastUnavailable,
        };
        assert!(
            matches!(app.fs_boundary_hint, Some(FsBoundaryHint::NavNoOp { reason, .. }) if reason == expected),
            "{origin}"
        );
    }
    assert_eq!(
        App::nav_noop_title(
            &crate::keymap::Keymap::default(),
            FsNavNoOpReason::PreviousBookLastUnavailable
        ),
        "この場所では前の本の末尾へ戻れません"
    );
}

#[test]
fn section1069_page_key_and_continuous_item_step_route_previous() {
    for flow in [
        ReadingFlow::Paged,
        ReadingFlow::Vertical,
        ReadingFlow::Horizontal,
    ] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        app.settings.fullscreen_manual_nav_advance_backward = true;
        app.reading_flow = flow;
        let mut action = FsKeyAction::default();
        assert!(app.apply_fullscreen_shared_key_action(
            &ctx,
            0,
            KeyAction::FsPagePrev,
            &mut action
        ));
        app.finish_fullscreen_key_action(&ctx, 0, action);
        assert!(app.folder_nav_in_flight(), "{flow:?}");
        assert!(matches!(
            app.pending_folder_nav_mode_for_test(),
            FolderNavMode::Fullscreen {
                landing: FolderNavLanding::Last
            }
        ));
        app.cancel_pending_folder_nav();
    }
}

#[test]
fn section1069_tag_previous_passes_last_to_list_order() {
    use crate::app::top_level_grid_view::{TopLevelGridSurface, TopLevelSearchView};
    use crate::app::{ListOrderEntry, ListOrderEntryKind, ListOrderScope, ListOrderSnapshot};
    let ctx = egui::Context::default();
    let mut app = super::book_navigation_1040_tests::ready(&ctx);
    app.settings.fullscreen_manual_nav_advance_folder = true;
    app.settings.fullscreen_manual_nav_advance_backward = true;
    let current = app.current_folder.clone().unwrap();
    let previous = current.parent().unwrap().join("previous");
    std::fs::create_dir_all(&previous).unwrap();
    std::fs::write(previous.join("page.png"), b"fixture").unwrap();
    app.tag_view.active = true;
    app.tag_view.run = 7;
    app.tag_view.nav_stack = vec![current.clone()];
    app.top_level_grid_view
        .begin(TopLevelGridSurface::Search(TopLevelSearchView::Tag), None);
    app.list_order = Some(Arc::new(ListOrderSnapshot {
        owner: app.virtual_list_context_id(),
        scope: ListOrderScope::Tag { run: 7 },
        entries: vec![previous, current]
            .into_iter()
            .map(|path| ListOrderEntry {
                path,
                kind: ListOrderEntryKind::Folder,
            })
            .collect::<Vec<_>>()
            .into(),
    }));
    step(&mut app, &ctx, 0, -1);
    assert!(app.folder_nav_in_flight());
    assert!(matches!(
        app.pending_folder_nav_mode_for_test(),
        FolderNavMode::ListOrder {
            position: crate::app::BookOpenPosition::Last,
            ..
        }
    ));
    assert!(app.fs_boundary_hint.is_none());
    app.cancel_pending_folder_nav();
}

#[test]
fn section1069_home_and_end_still_use_boundary_hints() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.fullscreen_manual_nav_advance_backward = true;
    for (idx, at_end) in [(0, false), (3, true)] {
        assert_eq!(app.fullscreen_boundary_jump_target(idx, at_end), None);
        assert!(!app.folder_nav_in_flight());
        assert!(
            matches!(app.fs_boundary_hint, Some(FsBoundaryHint::Edge { at_end: actual, .. }) if actual == at_end)
        );
    }
}

#[test]
fn section1069_previous_last_noop_paints_effective_key_parts_or_no_body() {
    fn collect_text(shape: &egui::Shape, text: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(shape) => text.push(shape.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_text(shape, text);
                }
            }
            _ => {}
        }
    }
    for assigned in [true, false] {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.keymap = crate::keymap::Keymap::from_ini_str(if assigned {
            "[FsImage]\nFsCtrlNavPrev = F13\n"
        } else {
            "[FsImage]\nFsCtrlNavPrev = none\n"
        });
        app.settings.fullscreen_boundary_notice_visible = true;
        app.fs_boundary_hint = Some(FsBoundaryHint::NavNoOp {
            reason: FsNavNoOpReason::PreviousBookLastUnavailable,
            at: std::time::Instant::now(),
        });
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                let rect = ui.max_rect();
                app.draw_boundary_hint(ui, rect, &ctx);
            },
        );
        let mut lines = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut lines);
        }
        assert!(
            lines
                .iter()
                .any(|line| line == "この場所では前の本の末尾へ戻れません")
        );
        if assigned {
            assert!(lines.iter().any(|line| line == "[F13] 前のフォルダ・本へ"));
            assert!(!lines.iter().any(|line| line == "F13 前のフォルダ・本へ"));
        } else {
            assert_eq!(lines.len(), 1);
        }
        crate::egui_output::discard_headless_output(output);
    }
}
