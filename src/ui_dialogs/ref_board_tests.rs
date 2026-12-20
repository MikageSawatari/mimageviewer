use super::*;
use crate::grid_item::GridItem;
use crate::ref_board::{
    board_state::{Notification, RuntimeDisplayState, ShownPhase},
    model::{OperationMode, Workspace},
    service::RefBoardNotification,
};
use egui_kittest::kittest::{NodeT, Queryable};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, atomic::AtomicBool, mpsc},
};

fn queue_manager_request(service: &RefBoardService, ctx: &egui::Context) {
    service.register_main_window(crate::ref_board::service::MainWindowTarget {
        hwnd: 1,
        placement: crate::tray::new_placement_slot(),
        context: ctx.clone(),
    });
    service.request_open_main_with(crate::ref_board::service::OpenMain::Manager, |_| true);
}

#[test]
fn first_added_hint_is_app_owned_once_and_preferences_ok_cannot_roll_back_the_mark() {
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    let candidate = app.settings.preferences_snapshot();
    app.install_headless_preferences_state(candidate);
    app.show_preferences = true;
    assert!(app.common_modal_dialog_open());
    app.feedback_toasts_for_test.clear();
    for _ in 0..3 {
        app.ref_board_service.item_added_for_test();
    }
    app.poll_ref_board_notifications(&ctx, true);
    assert!(app.settings.ref_board_hotkey_hint_shown);
    assert_eq!(app.feedback_toasts_for_test.len(), 1);
    assert!(
        !crate::settings::Settings::load().ref_board_hotkey_hint_shown,
        "poll must not synchronously save settings"
    );
    app.apply_preferences_dialog(&ctx);
    assert!(app.settings.ref_board_hotkey_hint_shown);
    app.ref_board_service.item_added_for_test();
    app.poll_ref_board_notifications(&ctx, true);
    assert_eq!(app.feedback_toasts_for_test.len(), 1);
    // Existing normal/exit persistence writes the RAM mark, with no save in poll.
    app.settings.save();
    let saved = crate::settings::Settings::load();
    assert!(saved.ref_board_hotkey_hint_shown);
}

#[test]
fn open_main_both_kinds_share_visibility_hide_modal_remote_and_fullscreen_rules() {
    use crate::ref_board::service::OpenMain;
    let _guard = crate::key_input::lock_test_input();
    for kind in [OpenMain::Manager, OpenMain::Settings] {
        for route in 0..7 {
            let ctx = egui::Context::default();
            let mut app = unprepared_spread_app();
            app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
            if route == 1 {
                app.show_preferences = true;
            }
            if route == 2 {
                let handle = crate::remote_ipc::session::SessionHandle::new();
                app.set_remote_session_handle(handle.clone());
                handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
                    client_id: "board-open-main".into(),
                    peer: mimageviewer_ipc::SessionPeerInfo {
                        connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                        device_name: None,
                    },
                });
            }
            let service = app.ref_board_service.clone();
            service.register_main_window(crate::ref_board::service::MainWindowTarget {
                hwnd: 1,
                placement: crate::tray::new_placement_slot(),
                context: ctx.clone(),
            });
            let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                service.request_open_main_with(kind, |_| {
                    if route == 3 {
                        app.tray_controller =
                            Some(crate::tray::TrayController::controller_for_test());
                        app.hide_to_tray(ctx);
                    }
                    route != 4
                });
                app.poll_ref_board_main_request_with_visibility(ctx, false);
                assert_eq!(service.open_main_requested(), !matches!(route, 3 | 4));
                if route == 5 {
                    #[cfg(windows)]
                    app.sync_native_video_main_cloak_with(true, Some(1), |_, _| Ok(()));
                    assert!(
                        service.open_main_requested(),
                        "technical cloak is not user hide"
                    );
                }
                if route == 6 {
                    service.retire();
                }
                app.poll_ref_board_main_request_with_visibility(ctx, true);
            });
            let requested_focus = output.viewport_output.values().any(|viewport| {
                viewport
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::ViewportCommand::Focus))
            });
            // Dispose before assertions so a failed assertion cannot double
            // panic while dropping epaint's unapplied texture deltas.
            output.drop_without_applying_deltas();
            let accepted = matches!(route, 0 | 5);
            assert_eq!(
                app.ref_board_manager_visible(),
                accepted && kind == OpenMain::Manager
            );
            assert_eq!(
                app.ref_board_settings.is_some(),
                accepted && kind == OpenMain::Settings
            );
            // Explicit tray hide closes a plain still fullscreen by its own
            // existing contract, regardless of the cancelled OpenMain request.
            assert_eq!(
                app.fullscreen_idx,
                if accepted || route == 3 {
                    None
                } else {
                    Some(0)
                },
                "kind={kind:?}, route={route}"
            );
            assert!(!service.open_main_requested());
            assert!(!requested_focus);
        }
    }
}

fn retained_media_modal_app() -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    let path = app.tmp.path().join("retained.mp4");
    app.items.push(GridItem::Video(path.clone()));
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
    app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
        owner: app.projected_viewer_context_id_for_test(),
        generation: app.fs_viewport_generation,
        recreate_after_hide: false,
    });
    app.fs_cache.insert(
        0,
        crate::fs_animation::FsCacheEntry::Video {
            player: Box::new(crate::video::VideoPlayer::disconnected_for_test(path, 12.0)),
            load_seq: 0,
        },
    );
    app.show_preferences = true;
    app
}

#[test]
fn ref_board_hotkey_manager_waits_for_native_visibility_during_activation_without_media_focus() {
    let _guard = crate::key_input::lock_test_input();
    // Also cover becoming visible between the frame poll and reconciliation.
    for visible_at_reconciliation in [false, true] {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let mut app = retained_media_modal_app();
        app.window_visible = false;
        let (controller, events) = crate::tray::TrayController::controller_with_events_for_test();
        app.tray_controller = Some(controller);
        let service = app.ref_board_service.clone();
        service.register_main_window(crate::ref_board::service::MainWindowTarget {
            hwnd: 1,
            placement: crate::tray::new_placement_slot(),
            context: ctx.clone(),
        });
        let visible = std::cell::Cell::new(false);
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.show_viewport_deferred(
                app.fullscreen_viewport_id(),
                egui::ViewportBuilder::default(),
                |_, _| {},
            );
            service.request_open_main_with(crate::ref_board::service::OpenMain::Manager, |_| {
                assert!(service.open_main_requested(), "published before activate");
                // App runs before ShowWindow inside the substituted activate.
                app.poll_ref_board_main_request_with_visibility(ctx, visible.get());
                app.reconcile_main_window_visibility(ctx, visible.get());
                assert!(!app.window_visible, "a hidden HWND is not restored");
                assert!(
                    service.open_main_requested(),
                    "hidden poll must not consume"
                );
                events.send(crate::tray::TrayEvent::OpenRequested).unwrap();
                app.poll_tray_events(ctx);
                assert!(
                    !app.window_visible,
                    "pending manager owns restore synchronization"
                );

                visible.set(true);
                if visible_at_reconciliation {
                    // Reconciliation must adopt the request before its ordinary
                    // external-ShowWindow sync can focus the retained media.
                    app.reconcile_main_window_visibility(ctx, visible.get());
                } else {
                    app.poll_ref_board_main_request_with_visibility(ctx, visible.get());
                    app.reconcile_main_window_visibility(ctx, visible.get());
                }
                assert!(app.window_visible);
                assert!(!service.open_main_requested());
                visible.get()
            });
            // The post-activation ROOT wake may poll again; the modal rejection
            // is consumed and must neither reopen nor activate the media.
            app.poll_ref_board_main_request_with_visibility(ctx, visible.get());
            app.reconcile_main_window_visibility(ctx, visible.get());
        });
        assert!(!app.ref_board_manager_visible());
        assert!(app.show_preferences);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.fs_cache.contains_key(&0));
        assert!(service.drain_notices().is_empty());
        assert!(output.viewport_output.values().all(|viewport| {
            !viewport
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Focus))
        }));
        output.drop_without_applying_deltas();
    }
}

#[test]
fn ref_board_hotkey_manager_explicit_hide_cancels_request_before_normal_tray_restore() {
    let _guard = crate::key_input::lock_test_input();
    // An explicit hide must also cancel when App already considers itself hidden.
    for already_hidden in [false, true] {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        let (controller, events) = crate::tray::TrayController::controller_with_events_for_test();
        app.tray_controller = Some(controller);
        app.window_visible = !already_hidden;
        queue_manager_request(&app.ref_board_service, &ctx);
        assert!(app.ref_board_service.open_main_requested());
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.hide_to_tray(ctx);
            assert!(!app.window_visible);
            assert!(!app.ref_board_service.open_main_requested());
            app.poll_ref_board_main_request_with_visibility(ctx, false);
            app.reconcile_main_window_visibility(ctx, false);
            assert!(!app.ref_board_manager_visible());

            events.send(crate::tray::TrayEvent::OpenRequested).unwrap();
            app.poll_tray_events(ctx);
            app.reconcile_main_window_visibility(ctx, true);
            app.poll_ref_board_main_request_with_visibility(ctx, true);
            assert!(
                app.window_visible,
                "normal tray restore is no longer suppressed"
            );
            assert!(
                !app.ref_board_manager_visible(),
                "old request must not reopen manager"
            );

            queue_manager_request(&app.ref_board_service, ctx);
            app.poll_ref_board_main_request_with_visibility(ctx, true);
            assert!(
                app.ref_board_manager_visible(),
                "a fresh request is still accepted"
            );
        });
        output.drop_without_applying_deltas();
    }
}

#[cfg(windows)]
#[test]
fn ref_board_hotkey_manager_technical_video_cloak_preserves_request_and_opens_manager() {
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = unprepared_spread_app();
    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
    queue_manager_request(&app.ref_board_service, &ctx);
    assert!(app.ref_board_service.open_main_requested());
    let calls = std::cell::Cell::new(0);
    // Drive the production cloak success path without changing a real HWND.
    app.sync_native_video_main_cloak_with(true, Some(1), |hwnd, cloaked| {
        assert_eq!(hwnd, 1);
        assert!(cloaked);
        calls.set(calls.get() + 1);
        Ok(())
    });
    assert_eq!(calls.get(), 1);
    assert!(app.ref_board_service.open_main_requested());
    assert!(!app.ref_board_manager_visible());
    assert_eq!(app.fullscreen_idx, Some(0));
    app.poll_ref_board_main_request_with_visibility(&ctx, true);
    assert!(app.ref_board_manager_visible());
    assert_eq!(
        app.fullscreen_idx, None,
        "existing fullscreen close path ran"
    );
    assert!(!app.ref_board_service.open_main_requested());
}

#[test]
fn ref_board_hotkey_manager_consumes_requests_and_preserves_name_and_delete() {
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    queue_manager_request(&app.ref_board_service, &ctx);
    app.poll_ref_board_main_request_with_visibility(&ctx, true);
    assert!(matches!(app.ref_board_manager, ManagerState::List));
    assert!(!app.ref_board_service.take_open_main_request().is_some());
    app.ref_board_manager = ManagerState::Name {
        workspace: Some(WorkspaceId(7)),
        text: "editing".into(),
        focus: false,
    };
    queue_manager_request(&app.ref_board_service, &ctx);
    app.poll_ref_board_main_request_with_visibility(&ctx, true);
    assert!(
        matches!(&app.ref_board_manager, ManagerState::Name { text, focus: false, .. } if text == "editing")
    );
    app.ref_board_manager = ManagerState::Delete(WorkspaceId(7));
    queue_manager_request(&app.ref_board_service, &ctx);
    app.poll_ref_board_main_request_with_visibility(&ctx, true);
    assert!(matches!(
        app.ref_board_manager,
        ManagerState::Delete(WorkspaceId(7))
    ));
}

#[test]
fn ref_board_hotkey_manager_discards_requests_during_other_modal_or_remote() {
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    for remote in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        if remote {
            let handle = crate::remote_ipc::session::SessionHandle::new();
            app.set_remote_session_handle(handle.clone());
            handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
                client_id: "ref-board-manager-test".into(),
                peer: mimageviewer_ipc::SessionPeerInfo {
                    connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                    device_name: None,
                },
            });
            assert!(app.remote_session_blocks_local_control());
        } else {
            app.show_preferences = true;
            assert!(app.common_modal_dialog_open());
        }
        queue_manager_request(&app.ref_board_service, &ctx);
        app.poll_ref_board_main_request_with_visibility(&ctx, true);
        assert!(!app.ref_board_manager_visible());
        assert!(!app.ref_board_service.take_open_main_request().is_some());
        assert!(app.ref_board_service.drain_notices().is_empty());
        app.show_preferences = false;
        app.poll_ref_board_main_request_with_visibility(&ctx, true);
        assert!(
            !app.ref_board_manager_visible(),
            "request must not be deferred"
        );
    }
}

#[test]
fn ref_board_hotkey_manager_closes_main_fullscreen_and_preserves_f12() {
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    for presentation in [
        crate::app::ViewerPresentation::MainWindow,
        crate::app::ViewerPresentation::Fullscreen,
        crate::app::ViewerPresentation::DetachedWindow,
    ] {
        let mut app = unprepared_spread_app();
        let detached = presentation == crate::app::ViewerPresentation::DetachedWindow;
        app.viewer_presentation = presentation;
        queue_manager_request(&app.ref_board_service, &ctx);
        app.poll_ref_board_main_request_with_visibility(&ctx, true);
        assert!(app.ref_board_manager_visible());
        assert_eq!(app.fullscreen_idx, if detached { Some(0) } else { None });
        if detached {
            assert_eq!(
                app.viewer_presentation,
                crate::app::ViewerPresentation::DetachedWindow
            );
        }
    }
}

#[test]
fn ref_board_hotkey_manager_restore_precedes_and_survives_tray_open_postprocessing() {
    let _guard = crate::key_input::lock_test_input();
    for retained_media_modal in [false, true] {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let mut app = if retained_media_modal {
            // A modal keeps the fullscreen media alive. An Activate restore
            // would focus this viewport before rejecting the manager request.
            retained_media_modal_app()
        } else {
            crate::app::setup_app_for_test()
        };
        let (controller, events) = crate::tray::TrayController::controller_with_events_for_test();
        app.tray_controller = Some(controller);
        app.window_visible = false;
        events.send(crate::tray::TrayEvent::OpenRequested).unwrap();
        queue_manager_request(&app.ref_board_service, &ctx);
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            if retained_media_modal {
                ctx.show_viewport_deferred(
                    app.fullscreen_viewport_id(),
                    egui::ViewportBuilder::default(),
                    |_, _| {},
                );
            }
            app.poll_ref_board_main_request_with_visibility(ctx, true);
            app.poll_tray_events(ctx);
        });
        assert!(app.window_visible);
        assert_eq!(app.ref_board_manager_visible(), !retained_media_modal);
        if retained_media_modal {
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(app.fs_cache.contains_key(&0));
        }
        assert!(output.viewport_output.values().all(|viewport| {
            !viewport
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Focus))
        }));
        output.drop_without_applying_deltas();
    }
    let source = include_str!("../app/logic_service.rs");
    assert!(
        source
            .find("self.poll_ref_board_main_request(ctx)")
            .unwrap()
            < source.find("self.service_tray_requests(ctx)").unwrap()
    );
    let source = include_str!("../app.rs");
    let reconcile = source
        .split("pub(crate) fn reconcile_main_window_visibility")
        .nth(1)
        .unwrap();
    assert!(
        reconcile
            .find("self.poll_ref_board_main_request_with_visibility(ctx, is_visible_now)")
            .unwrap()
            < reconcile.find("self.sync_after_restore(ctx)").unwrap()
    );
}

fn edited_material(
    material: crate::ref_board::prepare_worker::PlacementMaterial,
) -> crate::ref_board::prepare_worker::EditedPlacementMaterial {
    let crate::ref_board::prepare_worker::PlacementMaterial::Edited(material) = material else {
        panic!("expected App edited material")
    };
    material
}

fn snapshot() -> RefBoardSnapshot {
    RefBoardSnapshot {
        availability: Availability::Available,
        workspaces: vec![Workspace {
            id: WorkspaceId(7),
            name: "資料 A".into(),
            sort_order: 0,
            topmost: false,
        }],
        display: Some(RuntimeDisplayState::Hidden(WorkspaceId(7))),
        ..Default::default()
    }
}

#[test]
fn tools_menu_uses_shared_rows_for_availability_loading_modes_and_literal_ampersands() {
    use crate::ref_board::board_menu::{BoardMenuKind, board_menu_items};
    for availability in [
        Availability::Unloaded,
        Availability::Unavailable,
        Availability::Available,
        Availability::ChangesStopped,
    ] {
        for phase in [0, 1, 2] {
            let mut state = snapshot();
            state.availability = availability;
            state.workspaces[0].name = "資料 & A".into();
            state.display = Some(match phase {
                0 => RuntimeDisplayState::Hidden(WorkspaceId(7)),
                1 => RuntimeDisplayState::Shown {
                    workspace: WorkspaceId(7),
                    phase: ShownPhase::Loading(crate::ref_board::board_state::Ticket(1)),
                },
                _ => RuntimeDisplayState::Shown {
                    workspace: WorkspaceId(7),
                    phase: ShownPhase::Ready,
                },
            });
            state.mode = if phase == 2 {
                OperationMode::ViewOnly
            } else {
                OperationMode::Movable
            };
            state.shown_item_count = 3;
            state.offscreen_item_count = 1;
            let rows = board_menu_items(&state, state.capture_available);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui(move |ui| {
                    draw_board_menu(ui, &state, |_| {});
                });
            harness.run_steps(2);
            let mut previous: Option<egui::Rect> = None;
            for row in rows {
                if matches!(row.kind, BoardMenuKind::Header | BoardMenuKind::Separator) {
                    continue;
                }
                let node = harness.get_by_label(&row.label);
                assert_eq!(
                    node.accesskit_node().is_disabled(),
                    matches!(row.kind, BoardMenuKind::Disabled)
                );
                if let Some(above) = previous {
                    assert!(above.bottom() <= node.rect().top());
                }
                previous = Some(node.rect());
            }
            assert!(harness.query_by_label("mImageViewer 付箋ボード").is_none());
        }
    }
}

fn monitor() -> Result<Monitor, String> {
    Ok(Monitor {
        device: "fake monitor".into(),
        work_rect: [-1200, 10, 0, 900],
        dpi: 144,
    })
}

#[test]
fn ref_board_capture_uses_clipboard_stage_without_ui_database_payload_reads() {
    use crate::{
        bake_stage::BakeStage,
        materializer::{MaterializePageEdits, MaterializeSource},
    };
    let mut app = crate::app::setup_app_for_test();
    let image = app.tmp.path().join("one.png");
    let pdf = app.tmp.path().join("book.pdf");
    app.install_new_items(
        vec![
            GridItem::Image(image),
            GridItem::PdfPage {
                pdf_path: pdf.clone(),
                page_num: 3,
                content_type: None,
            },
        ],
        vec![Some((8, 6)); 2],
    );
    app.pdf_current_password = Some("captured-password".into());
    // UI caches deliberately advertise payloads whose UI-side DBs are absent.
    // Clipboard's snapshot path rejects this; the worker capture must not read them.
    let key = app.page_path_key(0).unwrap();
    app.conceal_page_keys.insert(key.clone());
    app.conceal_db = None;
    app.mask_page_keys.insert(key.clone());
    app.mask_db = None;
    app.local_adjust_page_keys.insert(key.clone());
    app.local_adjust_db = None;
    app.comic_page_keys.insert(key);
    app.comic_db = None;
    app.settings.bake_stage_external_tool = BakeStage::DisplayAdjust;
    for stage in BakeStage::ALL {
        app.settings.bake_stage_clipboard = stage;
        let reads = crate::rotation_db::read_operations_for_test();
        let material = edited_material(app.prepare_ref_board_material(0, false).unwrap());
        assert_eq!(reads, crate::rotation_db::read_operations_for_test());
        let Some(MaterializePageEdits::Single(edits)) = material.page_edits else {
            panic!("single edits")
        };
        assert_eq!(edits.stage, stage);
        assert_eq!(edits.ai_materials.is_some(), stage.includes_ai());
        assert!(!edits.load_page_params_from_db);
        assert_eq!(material.raw_brightness, app.settings.raw_brightness);
    }
    let material = edited_material(app.prepare_ref_board_material(1, false).unwrap());
    assert!(
        matches!(material.source, MaterializeSource::PdfPage { pdf_path, page_num: 3, password: Some(password) } if pdf_path == pdf && password == "captured-password")
    );
}

fn pending_erase(app: &mut crate::app::App, idx: usize, kind: crate::ui_erase::EraseInpaintKind) {
    use crate::ui_erase::*;
    let (_, rx) = mpsc::channel();
    let (_, progress_rx) = mpsc::channel();
    app.erase_inpaint_pending.insert(
        EraseInpaintPendingKey { idx, kind },
        EraseInpaintPending {
            display_basis: crate::material_display_basis::MaterialDisplayBasis::unavailable(
                crate::material_display_basis::MaterialBasisUnavailable::ProducerUnavailable,
            ),
            idx,
            items_generation: app.items_generation,
            path_key: app.page_path_key(idx),
            rx,
            progress_rx,
            progress: EraseInpaintProgress::Preparing,
            cancel: Arc::new(AtomicBool::new(false)),
            started_at: std::time::Instant::now(),
            input_generation: 0,
            mask_generation: 0,
            purpose: EraseInpaintPurpose::Commit {
                origin: "ref-board-test",
            },
        },
    );
}

fn unprepared_spread_app() -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    let folder = app.tmp.path().to_path_buf();
    app.install_new_items(
        (0..3)
            .map(|idx| GridItem::Image(folder.join(format!("{idx}.png"))))
            .collect(),
        vec![Some((6, 8)); 3],
    );
    app.current_folder = Some(folder.clone());
    app.visible_indices = vec![0, 1, 2];
    app.details_order = vec![0, 1, 2];
    app.fullscreen_idx = Some(0);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.rotation_db =
        Some(crate::rotation_db::RotationDb::open_at(&folder.join("rotation.db")).unwrap());
    app.rotation_cache.clear();
    app.fullscreen_page_layout.clear();
    app.viewer_navigation_caches.invalidate();
    app.spread_display_units_cache = Default::default();
    app
}

#[test]
fn ref_board_fullscreen_capture_refuses_unprepared_spread_without_database_reads() {
    let mut app = unprepared_spread_app();
    let reads = crate::rotation_db::read_operations_for_test();
    assert_eq!(
        app.prepare_ref_board_material(0, true).err().as_deref(),
        Some("表示の準備ができてから付箋にしてください")
    );
    app.request_ref_board_place_with_monitor(0, true, || {
        panic!("unprepared request reached placement")
    });
    assert!(app.ref_board_service.take_commands_for_test().is_empty());
    // A Grid request must also avoid the fullscreen snapshot's lazy resolver.
    assert!(app.prepare_ref_board_material(1, false).is_ok());
    assert_eq!(reads, crate::rotation_db::read_operations_for_test());

    // Prove the fixture is cold enough to exercise the reported DB path. The
    // existing capture/external-tool resolver keeps its original fallback.
    assert!(matches!(
        app.resolve_visible_spread_output_pair(0),
        crate::ui_fullscreen::SpreadPair::Double { left: 0, right: 1 }
    ));
    assert!(crate::rotation_db::read_operations_for_test() > reads);
}

fn assert_spread_material(
    material: crate::ref_board::prepare_worker::PlacementMaterial,
    left: &std::path::Path,
    right: &std::path::Path,
) {
    use crate::materializer::{MaterializePageEdits, MaterializeSource};
    let material = edited_material(material);
    let MaterializeSource::MergedSpread {
        left: actual_left,
        right: actual_right,
        ..
    } = material.source
    else {
        panic!("expected a merged spread")
    };
    assert!(
        matches!(*actual_left, MaterializeSource::File { path, image_page: true } if path == left)
    );
    assert!(
        matches!(*actual_right, MaterializeSource::File { path, image_page: true } if path == right)
    );
    assert!(matches!(
        material.page_edits,
        Some(MaterializePageEdits::Spread { .. })
    ));
}

#[test]
fn ref_board_fullscreen_capture_uses_prepared_spread_without_database_reads() {
    use crate::settings::{ReadingFlow, SpreadMode};
    for flow in [ReadingFlow::Paged, ReadingFlow::Vertical] {
        for mode in [SpreadMode::Ltr, SpreadMode::Rtl] {
            let mut app = unprepared_spread_app();
            app.reading_flow = flow;
            app.spread_mode = mode;
            // Display preparation may read metadata. Admission below may not.
            app.spread_display_composition_for_anchor(0);
            let reads = crate::rotation_db::read_operations_for_test();
            app.request_ref_board_place_with_monitor(0, true, monitor);
            assert_eq!(reads, crate::rotation_db::read_operations_for_test());
            let mut commands = app.ref_board_service.take_commands_for_test();
            assert_eq!(commands.len(), 1, "{flow:?}/{mode:?}");
            let ServiceCommand::Place { material, .. } = commands.remove(0) else {
                panic!("expected placement")
            };
            let folder = app.tmp.path();
            let order = if mode.is_rtl() { [1, 0] } else { [0, 1] };
            assert_spread_material(
                material,
                &folder.join(format!("{}.png", order[0])),
                &folder.join(format!("{}.png", order[1])),
            );
        }
    }
}

fn painted_page(idx: usize) -> crate::displayed_image_transform::DisplayedImageTransform {
    use crate::displayed_image_transform::*;
    DisplayedImageTransform::resolve(DisplayedImageTransformInput {
        mirror_x: false,
        page_idx: idx,
        viewport_rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 800.0)),
        source_size: egui::vec2(6.0, 8.0),
        texture_size: egui::vec2(6.0, 8.0),
        rotation: crate::rotation_db::Rotation::None,
        free_rotation_rad: 0.0,
        content_bbox: None,
        fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
            crate::settings::FullscreenFitMode::Page,
        ),
        fit_scale_limits: FullscreenFitScaleLimits::default(),
        pixels_per_point: 1.0,
        placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
        pixel_fit: RectPixelFit::Texels,
    })
    .unwrap()
}

#[test]
fn ref_board_fullscreen_capture_uses_painted_pair_and_excludes_cover_supplement() {
    use crate::{
        displayed_image_transform::FullscreenPageLayoutKind, ui_fullscreen::SpreadPageOccurrence,
    };
    for supplement in [false, true] {
        let mut app = unprepared_spread_app();
        // The painted pair differs from the ordinary 0/1 topology. It must win
        // even when no navigation/rotation cache has been prepared.
        app.fullscreen_page_layout
            .begin(FullscreenPageLayoutKind::Spread);
        app.fullscreen_page_layout.push_occurrence(
            painted_page(2),
            if supplement {
                SpreadPageOccurrence::final_cover_supplement(2, 0)
            } else {
                SpreadPageOccurrence::navigation(2, 0)
            },
        );
        app.fullscreen_page_layout
            .push_occurrence(painted_page(0), SpreadPageOccurrence::navigation(0, 0));
        let reads = crate::rotation_db::read_operations_for_test();
        let material = app.prepare_ref_board_material(0, true).unwrap();
        assert_eq!(reads, crate::rotation_db::read_operations_for_test());
        if supplement {
            let material = edited_material(material);
            assert!(
                matches!(material.source, crate::materializer::MaterializeSource::File { path, image_page: true } if path == app.tmp.path().join("0.png"))
            );
        } else {
            assert_spread_material(
                material,
                &app.tmp.path().join("2.png"),
                &app.tmp.path().join("0.png"),
            );
        }
    }
}

#[test]
fn ref_board_capture_refuses_edits_and_commit_but_not_grid_or_preview() {
    let mut app = crate::app::setup_app_for_test();
    let path = app.tmp.path().join("one.png");
    app.install_new_items(vec![GridItem::Image(path)], vec![Some((8, 6))]);
    app.analysis_mode = true;
    assert!(app.prepare_ref_board_material(0, true).is_err());
    assert!(app.prepare_ref_board_material(0, false).is_ok());
    app.analysis_mode = false;
    app.erase_mode = true;
    assert!(app.prepare_ref_board_material(0, true).is_err());
    app.erase_mode = false;
    pending_erase(&mut app, 0, crate::ui_erase::EraseInpaintKind::Commit);
    for fullscreen in [true, false] {
        assert!(app.prepare_ref_board_material(0, fullscreen).is_err());
    }
    app.erase_inpaint_pending.clear();
    pending_erase(&mut app, 0, crate::ui_erase::EraseInpaintKind::Preview);
    assert!(app.prepare_ref_board_material(0, true).is_ok());
}

#[test]
fn ref_board_place_sends_unique_requests_with_captured_monitor_and_material() {
    let mut app = crate::app::setup_app_for_test();
    let path = app.tmp.path().join("one.png");
    app.install_new_items(vec![GridItem::Image(path.clone())], vec![Some((8, 6))]);
    app.request_ref_board_place_with_monitor(0, false, monitor);
    app.request_ref_board_place_with_monitor(0, false, monitor);
    let commands = app.ref_board_service.take_commands_for_test();
    let mut ids = Vec::new();
    for command in commands {
        let ServiceCommand::Place {
            request,
            material,
            budget_bytes,
        } = command
        else {
            panic!("place")
        };
        assert_eq!(request.source, PlaceSource::Main);
        assert_eq!(
            request.position,
            PlacePosition::CursorMonitor(monitor().unwrap())
        );
        assert_eq!(budget_bytes, DISPLAY_BUDGET_BYTES);
        let material = edited_material(material);
        assert!(
            matches!(material.source, crate::materializer::MaterializeSource::File { path: source, image_page: true } if source == path)
        );
        ids.push(request.id);
    }
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    app.request_ref_board_place_with_monitor(0, false, || Err("no monitor".into()));
    assert!(app.ref_board_service.take_commands_for_test().is_empty());
}

#[test]
fn ref_board_operation_origin_prevents_board_notices_from_becoming_main_toasts() {
    use crate::ref_board::notices::NoticeSource;
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    for visible in [true, false] {
        for (notice, source, main) in [
            (
                RefBoardNotification::DropFilesSkipped,
                NoticeSource::Board,
                false,
            ),
            (
                RefBoardNotification::PreparationFailed("no image".into()),
                NoticeSource::Item(crate::ref_board::model::ItemId(1)),
                false,
            ),
            (
                RefBoardNotification::Board(Notification::InputRejected),
                NoticeSource::Board,
                false,
            ),
            (
                RefBoardNotification::Board(Notification::WorkspaceMissing),
                NoticeSource::MainWindow,
                true,
            ),
        ] {
            app.feedback_toasts_for_test.clear();
            app.ref_board_service.notify_from_for_test(notice, source);
            app.poll_ref_board_notifications(&ctx, visible);
            assert_eq!(
                app.feedback_toasts_for_test.len(),
                usize::from(visible && main)
            );
        }
    }
}

#[test]
fn ref_board_notifications_only_reach_visible_main_and_skip_offscreen() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    for visible in [false, true] {
        app.feedback_toasts_for_test.clear();
        app.ref_board_service
            .notify_for_test(RefBoardNotification::PreparationFailed("failure".into()));
        app.ref_board_service
            .notify_for_test(RefBoardNotification::OffscreenItems { count: 2 });
        app.ref_board_service
            .notify_for_test(RefBoardNotification::ViewOnly);
        app.poll_ref_board_notifications(&ctx, visible);
        assert_eq!(app.ref_board_service.main_visible_for_test(), visible);
        assert_eq!(app.feedback_toasts_for_test.len(), usize::from(visible));
        if visible {
            assert_eq!(
                app.fs_feedback_toast_surface,
                Some(crate::app::ActionSurface::MainWindow)
            );
        }
    }
    let mut input = egui::RawInput::default();
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .minimized = Some(true);
    let mut output = ctx.run_ui(input, |ui| app.poll_ref_board_notifications(ui.ctx(), true));
    output.textures_delta.clear(); // This test has no renderer to apply texture deltas.
    assert!(!app.ref_board_service.main_visible_for_test());
    for notice in [
        RefBoardNotification::Board(Notification::WorkspaceMissing),
        RefBoardNotification::Board(Notification::OverBudget),
        RefBoardNotification::Board(Notification::InputRejected),
        RefBoardNotification::Board(Notification::CreationFailed),
        RefBoardNotification::Board(Notification::ChangesStopped),
        RefBoardNotification::HotkeyFailed {
            action: crate::ref_board::service::HotkeyAction::Menu,
            key: "F13".parse().unwrap(),
        },
        RefBoardNotification::Unavailable,
        RefBoardNotification::ChangesStopped,
        RefBoardNotification::PlacementFailed,
        RefBoardNotification::MenuFailed,
    ] {
        assert!(notice.app_message().is_some());
    }
}

#[test]
fn ref_board_manager_starts_once_blocks_modal_and_waits_for_snapshot() {
    let mut app = crate::app::setup_app_for_test();
    assert!(!app.ref_board_manager_visible());
    app.open_ref_board_manager();
    app.open_ref_board_manager();
    assert!(app.common_modal_dialog_open());
    assert!(matches!(
        app.ref_board_service.take_commands_for_test().as_slice(),
        [ServiceCommand::EnsureStarted]
    ));
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(1093.0, 614.0))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                app.update_ime_state(ui.ctx());
                app.show_ref_board_manager(ui.ctx());
            },
            app,
        );
    harness.run_steps(3);
    assert!(harness.query_by_label("読み込み中…").is_some());
    assert!(harness.query_by_label("ボードを作成…").is_none());
    assert!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .is_empty()
    );
    harness
        .state()
        .ref_board_service
        .publish_for_test(snapshot());
    harness.run_steps(3);
    for label in [
        "資料 A",
        "常に手前",
        "名前の変更…",
        "削除…",
        "ボードを作成…",
        "閉じる",
    ] {
        assert!(
            harness
                .ctx
                .content_rect()
                .contains_rect(harness.get_by_label(label).rect()),
            "{label}"
        );
    }
    harness.get_by_label("常に手前").click();
    harness.run();
    assert!(matches!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .as_slice(),
        [ServiceCommand::SetTopmost {
            workspace: WorkspaceId(7),
            topmost: true
        }]
    ));
    assert!(!harness.state().ref_board_service.snapshot().workspaces[0].topmost);
    harness.get_by_label("名前の変更…").click();
    harness.run_steps(2);
    if let ManagerState::Name { text, .. } = &mut harness.state_mut().ref_board_manager {
        *text = "変更後".to_owned();
    } else {
        panic!("name editor")
    }
    harness.get_by_label("保存").click();
    harness.run();
    assert!(
        matches!(harness.state().ref_board_service.take_commands_for_test().as_slice(), [ServiceCommand::RenameWorkspace { workspace: WorkspaceId(7), name }] if name == "変更後")
    );
    assert_eq!(
        harness.state().ref_board_service.snapshot().workspaces[0].name,
        "資料 A"
    );
    harness.get_by_label("削除…").click();
    harness.run_steps(2);
    assert!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .is_empty()
    );
    harness.get_by_label("削除する").click();
    harness.run();
    assert!(matches!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .as_slice(),
        [ServiceCommand::DeleteWorkspace(WorkspaceId(7))]
    ));
    harness.get_by_label("ボードを作成…").click();
    harness.run_steps(2);
    if let ManagerState::Name { text, .. } = &mut harness.state_mut().ref_board_manager {
        *text = "新規".to_owned();
    }
    harness.get_by_label("保存").click();
    harness.run();
    assert!(
        matches!(harness.state().ref_board_service.take_commands_for_test().as_slice(), [ServiceCommand::CreateWorkspace(name)] if name == "新規")
    );
    harness.get_by_label("閉じる").click();
    harness.run();
    assert!(!harness.state().ref_board_manager_visible());
    assert!(!harness.state().common_modal_dialog_open());
}

#[test]
fn ref_board_tools_submenu_starts_only_on_open_and_loading_has_no_operations() {
    let service = RefBoardService::inert();
    let observed = service.clone();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui(move |ui| {
            draw_tools_submenu(ui, "付箋ボード".into(), &observed);
        });
    harness.run_steps(2);
    assert!(service.take_commands_for_test().is_empty());
    harness.get_by_label("付箋ボード").click();
    harness.run_steps(4);
    assert!(matches!(
        service.take_commands_for_test().as_slice(),
        [ServiceCommand::EnsureStarted]
    ));
    assert!(
        harness
            .get_by_label("読み込み中…")
            .accesskit_node()
            .is_disabled()
    );
    assert!(harness.query_by_label("付箋を出す").is_none());
    harness.run_steps(3);
    assert!(service.take_commands_for_test().is_empty());
    service.publish_for_test(snapshot());
    harness.run_steps(3);
    assert!(harness.query_by_label("資料 A").is_some());
    harness.key_press(egui::Key::Escape);
    harness.run_steps(2);
    harness.get_by_label("付箋ボード").click();
    harness.run_steps(3);
    assert!(matches!(
        service.take_commands_for_test().as_slice(),
        [ServiceCommand::EnsureStarted]
    ));
}

#[test]
fn ref_board_bring_to_front_tools_entry_matches_snapshot_and_sends_service_intent() {
    for mode in [OperationMode::Movable, OperationMode::ViewOnly] {
        for (shown, topmost, count, ready) in [
            (true, false, 1, true),
            (true, false, 3, true),
            (false, false, 3, true),
            (true, true, 3, true),
            (true, false, 0, true),
            (true, false, 3, false),
        ] {
            let mut state = snapshot();
            state.mode = mode;
            state.workspaces[0].topmost = topmost;
            state.shown_item_count = count;
            state.display = Some(if shown {
                RuntimeDisplayState::Shown {
                    workspace: WorkspaceId(7),
                    phase: if ready {
                        ShownPhase::Ready
                    } else {
                        ShownPhase::Loading(crate::ref_board::board_state::Ticket(1))
                    },
                }
            } else {
                RuntimeDisplayState::Hidden(WorkspaceId(7))
            });
            let expected = state.can_bring_to_front();
            assert_eq!(expected, shown && !topmost && count > 0 && ready);
            let commands = Rc::new(RefCell::new(Vec::new()));
            let recorded = commands.clone();
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui(move |ui| {
                    draw_board_menu(ui, &state, |command| recorded.borrow_mut().push(command));
                });
            harness.run_steps(2);
            if expected {
                harness.get_by_label("付箋を手前に出す").click();
                harness.run();
                assert!(matches!(
                    commands.borrow().as_slice(),
                    [ServiceCommand::BringToFront]
                ));
            } else {
                assert!(harness.query_by_label("付箋を手前に出す").is_none());
                assert!(commands.borrow().is_empty());
            }
        }
    }
}

#[test]
fn capture_tools_entry_uses_shared_admission_and_dispatches_service_intent() {
    for available in [false, true] {
        let mut state = snapshot();
        state.capture_available = available;
        let commands = Rc::new(RefCell::new(Vec::new()));
        let recorded = commands.clone();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(move |ui| {
                draw_board_menu(ui, &state, |command| recorded.borrow_mut().push(command));
            });
        harness.run_steps(2);
        assert_eq!(
            harness
                .get_by_label("範囲を取り込む")
                .accesskit_node()
                .is_disabled(),
            !available
        );
        harness.get_by_label("範囲を取り込む").click();
        harness.run();
        if available {
            assert!(matches!(
                commands.borrow().as_slice(),
                [ServiceCommand::CaptureRegion]
            ));
        } else {
            assert!(commands.borrow().is_empty());
        }
    }
}

#[test]
fn ref_board_menu_commands_and_counts_are_derived_from_snapshot() {
    for (mode, shown) in [
        (OperationMode::Movable, false),
        (OperationMode::ViewOnly, true),
    ] {
        let mut state = snapshot();
        state.mode = mode;
        if shown {
            state.display = Some(RuntimeDisplayState::Shown {
                workspace: WorkspaceId(7),
                phase: ShownPhase::Ready,
            });
            state.shown_item_count = 4;
            state.offscreen_item_count = 2;
        }
        let commands = Rc::new(RefCell::new(Vec::new()));
        let recorded = commands.clone();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(move |ui| {
                draw_board_menu(ui, &state, |cmd| recorded.borrow_mut().push(cmd));
            });
        harness.run_steps(2);
        for label in [
            if shown {
                "付箋を隠す"
            } else {
                "付箋を出す"
            },
            if mode == OperationMode::Movable {
                "見るだけにする"
            } else {
                "動かせるようにする"
            },
            "資料 A",
        ] {
            harness.get_by_label(label).click();
            harness.run();
        }
        let sent = commands.borrow();
        assert!(matches!(&sent[0], ServiceCommand::ToggleDisplay));
        assert!(matches!(&sent[1], ServiceCommand::ToggleMode));
        assert!(matches!(&sent[2], ServiceCommand::Switch(WorkspaceId(7))));
        drop(sent);
        if shown {
            harness
                .get_by_label("画面外の付箋を引き寄せる (2 枚)")
                .click();
            harness.run();
            harness
                .get_by_label("すべての付箋をこの画面に集める")
                .click();
            harness.run();
            assert!(matches!(
                commands.borrow().as_slice(),
                [
                    _,
                    _,
                    _,
                    ServiceCommand::RecallOffscreen,
                    ServiceCommand::GatherAll
                ]
            ));
        } else {
            assert!(
                harness
                    .query_by_label("すべての付箋をこの画面に集める")
                    .is_none()
            );
        }
    }
}

#[test]
fn ref_board_menu_recovery_actions_precede_display_mode_and_boards() {
    for mode in [OperationMode::Movable, OperationMode::ViewOnly] {
        for offscreen in [0, 2] {
            let mut state = snapshot();
            state.mode = mode;
            state.display = Some(RuntimeDisplayState::Shown {
                workspace: WorkspaceId(7),
                phase: ShownPhase::Ready,
            });
            state.shown_item_count = 4;
            state.offscreen_item_count = offscreen;
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui(move |ui| {
                    draw_board_menu(ui, &state, |_| {});
                });
            harness.run_steps(2);
            let mut labels = Vec::new();
            if offscreen > 0 {
                labels.push("画面外の付箋を引き寄せる (2 枚)");
            } else {
                assert!(
                    harness
                        .query_by_label("画面外の付箋を引き寄せる (0 枚)")
                        .is_none()
                );
            }
            labels.extend([
                "すべての付箋をこの画面に集める",
                "付箋を隠す",
                if mode == OperationMode::Movable {
                    "見るだけにする"
                } else {
                    "動かせるようにする"
                },
                "資料 A",
                "ボードの管理…",
            ]);
            for adjacent in labels.windows(2) {
                let above = harness.get_by_label(adjacent[0]).rect();
                let below = harness.get_by_label(adjacent[1]).rect();
                assert!(
                    above.bottom() <= below.top(),
                    "{} before {}",
                    adjacent[0],
                    adjacent[1]
                );
            }
        }
    }
}

#[test]
#[expect(
    deprecated,
    reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
)]
fn ref_board_manager_name_keeps_ime_enter_escape_inside_the_editor() {
    let mut app = crate::app::setup_app_for_test();
    app.ref_board_service.publish_for_test(snapshot());
    app.open_ref_board_manager();
    app.ref_board_service.take_commands_for_test();
    app.ref_board_manager = ManagerState::Name {
        workspace: None,
        text: "資料".into(),
        focus: true,
    };
    let mut harness = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                app.update_ime_state(ui.ctx());
                app.show_ref_board_manager(ui.ctx());
            },
            app,
        );
    harness.run_steps(3);
    harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "ボードの名前");
    harness.event(egui::Event::Ime(egui::ImeEvent::Enabled));
    harness.event(egui::Event::Ime(egui::ImeEvent::Preedit {
        text: "変換中".into(),
        active_range_chars: None,
    }));
    harness.run_steps(1);
    for key in [egui::Key::Enter, egui::Key::Escape] {
        harness.key_press(key);
        harness.run_steps(2);
        assert!(matches!(
            harness.state().ref_board_manager,
            ManagerState::Name { .. }
        ));
        assert!(
            harness
                .state()
                .ref_board_service
                .take_commands_for_test()
                .is_empty()
        );
    }
    harness.event(egui::Event::Ime(egui::ImeEvent::Commit("変換".into())));
    harness.run_steps(1);
    harness.get_by_label("保存").click();
    harness.run();
    assert!(matches!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .as_slice(),
        [ServiceCommand::CreateWorkspace(_)]
    ));
}
