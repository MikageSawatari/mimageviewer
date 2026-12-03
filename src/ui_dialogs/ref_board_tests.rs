use super::*;
use crate::grid_item::GridItem;
use crate::ref_board::{board_state::ShownPhase, model::Workspace};
use egui_kittest::kittest::{NodeT, Queryable};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, atomic::AtomicBool, mpsc},
};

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
        let material = app.prepare_ref_board_material(0, false).unwrap();
        assert_eq!(reads, crate::rotation_db::read_operations_for_test());
        let Some(MaterializePageEdits::Single(edits)) = material.page_edits else {
            panic!("single edits")
        };
        assert_eq!(edits.stage, stage);
        assert_eq!(edits.ai_materials.is_some(), stage.includes_ai());
        assert!(!edits.load_page_params_from_db);
        assert_eq!(material.raw_brightness, app.settings.raw_brightness);
    }
    let material = app.prepare_ref_board_material(1, false).unwrap();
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
fn ref_board_notifications_only_reach_visible_main_and_skip_offscreen() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    for visible in [false, true] {
        app.feedback_toasts_for_test.clear();
        app.ref_board_service
            .notify_for_test(RefBoardNotification::PreparationFailed("failure".into()));
        app.ref_board_service
            .notify_for_test(RefBoardNotification::OffscreenItems { count: 2 });
        app.poll_ref_board_notifications(&ctx, visible);
        assert_eq!(app.feedback_toasts_for_test.len(), usize::from(visible));
        if visible {
            assert_eq!(
                app.fs_feedback_toast_surface,
                Some(crate::app::ActionSurface::MainWindow)
            );
        }
    }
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
        assert!(notification_text(&notice).is_some());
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
        assert!(matches!(&sent[0], ServiceCommand::Hide) == shown);
        assert!(
            matches!(&sent[1], ServiceCommand::SetMode(OperationMode::ViewOnly))
                == (mode == OperationMode::Movable)
        );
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
