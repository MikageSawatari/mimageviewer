//! §1.949: remembered and requested locations have independent lifetimes.

use super::phase_c_folder_nav_history_tests::finish_staged_physical_history_for_test;
use super::phase_c_support::{AppTestEnv, setup_app};
use super::*;
use egui_kittest::kittest::Queryable;

fn fixture() -> (AppTestEnv, PathBuf, PathBuf, PathBuf) {
    let mut app = setup_app();
    app.settings.sidecar_backup_enabled = false;
    app.settings.auto_fullscreen_image_folders = false;
    let source = app.tmp.path().join("visible");
    let parent = app.tmp.path().join("remembered-parent");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&parent).unwrap();
    let remembered = parent.join("removed-child");
    app.current_folder = Some(source.clone());
    app.set_quick_folder_slot_target(QuickFolderSlotId::A, source.clone());
    app.set_quick_folder_slot_target(QuickFolderSlotId::B, remembered.clone());
    app.active_quick_folder_slot = Some(QuickFolderSlotId::A);
    for slot in QuickFolderSlotId::ALL {
        // Include a missing history entry: confirmation must not prune either stack.
        app.quick_folder_workspaces[slot.index()].history = FolderNavHistoryState {
            back_stack: vec![FolderNavHistoryTarget::path(&remembered).into()],
            forward_stack: vec![FolderNavHistoryTarget::path(&source).into()],
            suppress_record_once: false,
        };
    }
    (app, source, remembered, parent)
}

fn click_missing(app: &mut App, remembered: &Path, parent: &Path) {
    assert!(
        app.quick_folder_button_navigation(QuickFolderSlotId::B)
            .is_none()
    );
    let prompt = app
        .quick_folder_missing_prompt
        .as_ref()
        .expect("button opens confirmation");
    assert_eq!(prompt.remembered, remembered);
    assert_eq!(prompt.parent, parent);
}

fn assert_unchanged(app: &App, source: &Path, remembered: &Path) {
    assert_eq!(app.current_folder.as_deref(), Some(source));
    assert_eq!(app.active_quick_folder_slot, Some(QuickFolderSlotId::A));
    assert_eq!(
        app.quick_folder_target(QuickFolderSlotId::B)
            .map(PathBuf::as_path),
        Some(remembered)
    );
}

#[test]
fn quick_folder_missing_949_prompt_retires_prior_request_once_without_navigation() {
    let (mut app, source, remembered, parent) = fixture();
    assert!(app.start_quick_folder_slot_switch(QuickFolderSlotId::A, source.clone()));
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_some()
    );
    let before = app.quick_folder_switch_sequence;
    let workspaces = app.quick_folder_workspaces.clone();
    click_missing(&mut app, &remembered, &parent);
    assert_eq!(app.quick_folder_switch_sequence, before.wrapping_add(1));
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_none()
    );
    assert!(app.folder_nav_pending.is_none());
    assert_unchanged(&app, &source, &remembered);
    assert_eq!(app.quick_folder_workspaces, workspaces);
    let prompt = app.quick_folder_missing_prompt.as_ref().unwrap();
    assert_eq!(prompt.slot, QuickFolderSlotId::B);
    assert_eq!(prompt.remembered, remembered);
    assert_eq!(prompt.parent, parent);
    app.discard_stale_quick_folder_missing_prompt();
    assert!(app.quick_folder_missing_prompt.is_some());
}

#[test]
fn quick_folder_missing_949_move_adopts_parent_and_preserves_both_histories() {
    let (mut app, source, remembered, parent) = fixture();
    click_missing(&mut app, &remembered, &parent);
    let histories = app.quick_folder_workspaces.clone().map(|slot| slot.history);
    let sequence = app.quick_folder_switch_sequence;
    assert!(app.resolve_quick_folder_missing_prompt(true));
    assert!(app.quick_folder_missing_prompt.is_none());
    assert_eq!(app.quick_folder_switch_sequence, sequence.wrapping_add(1));
    assert_unchanged(&app, &source, &remembered);
    match app.top_level_grid_view.history_navigation_transition() {
        Some(HistoryNavigationTransition::Physical(request)) => {
            assert_eq!(request.path, parent);
            assert_eq!(
                request.source_slot_switch_sequence,
                sequence.wrapping_add(1)
            );
            assert!(
                matches!(&request.intent, PhysicalHistoryIntent::QuickFolder {
                slot: QuickFolderSlotId::B, expected_remembered: Some(path),
            } if path == &remembered)
            );
            assert!(app.physical_history_source_is_current(request));
        }
        _ => panic!("confirmed parent has a physical QuickFolder request"),
    }
    finish_staged_physical_history_for_test(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&parent));
    assert_eq!(app.active_quick_folder_slot, Some(QuickFolderSlotId::B));
    assert_eq!(app.quick_folder_target(QuickFolderSlotId::B), Some(&parent));
    assert_eq!(app.quick_folder_target(QuickFolderSlotId::A), Some(&source));
    assert_eq!(
        app.quick_folder_workspaces.clone().map(|slot| slot.history),
        histories
    );
    assert_eq!(app.quick_folder_switch_sequence, sequence.wrapping_add(1));
}

#[test]
fn quick_folder_missing_949_cancel_preserves_state_and_can_prompt_again() {
    let (mut app, source, remembered, parent) = fixture();
    let workspaces = app.quick_folder_workspaces.clone();
    for _ in 0..2 {
        click_missing(&mut app, &remembered, &parent);
        let sequence = app.quick_folder_switch_sequence;
        assert!(!app.resolve_quick_folder_missing_prompt(false));
        assert!(app.quick_folder_missing_prompt.is_none());
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        assert_unchanged(&app, &source, &remembered);
        assert_eq!(app.quick_folder_workspaces, workspaces);
        assert_eq!(app.quick_folder_switch_sequence, sequence);
    }
}

#[test]
fn quick_folder_missing_949_unmounted_drive_warns_and_keeps_remembered_target() {
    let (mut app, _, _, _) = fixture();
    // Read-only probe of drive-letter availability, like the existing address-bar test.
    let missing_drive = std::iter::once(b'Q')
        .chain((b'A'..=b'Z').rev())
        .map(|letter| PathBuf::from(format!("{}:\\", letter as char)))
        .find(|path| !path.exists())
        .expect("one unmounted drive letter");
    app.set_quick_folder_slot_target(QuickFolderSlotId::B, missing_drive.clone());
    app.active_quick_folder_slot = Some(QuickFolderSlotId::A);
    let histories = app.quick_folder_workspaces.clone().map(|slot| slot.history);
    assert!(matches!(
        app.quick_folder_button_navigation(QuickFolderSlotId::B),
        Some(crate::ui_main::AddressBarNav::DriveList(None))
    ));
    assert!(app.quick_folder_missing_prompt.is_none());
    assert!(app.fs_feedback_toast.as_ref().is_some_and(|toast| {
        toast
            .0
            .contains("B の最後の場所が見つかりません。ドライブ一覧へ切り替えます")
    }));
    app.enter_drive_list_from_navigation(None);
    assert!(app.items_are_drive_list);
    assert_eq!(app.active_quick_folder_slot, Some(QuickFolderSlotId::B));
    assert_eq!(
        app.quick_folder_target(QuickFolderSlotId::B),
        Some(&missing_drive)
    );
    assert_eq!(
        app.quick_folder_workspaces.clone().map(|slot| slot.history),
        histories
    );
}

#[test]
fn quick_folder_missing_949_existing_and_current_deleted_folder_keep_old_routes() {
    let (mut app, source, remembered, _) = fixture();
    std::fs::create_dir(&remembered).unwrap();
    assert_eq!(
        app.activate_quick_folder_slot(QuickFolderSlotId::B),
        QuickFolderSwitchTarget::Folder(remembered.clone())
    );
    assert!(app.start_quick_folder_slot_switch(QuickFolderSlotId::B, remembered.clone()));
    finish_staged_physical_history_for_test(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&remembered));
    assert_eq!(app.active_quick_folder_slot, Some(QuickFolderSlotId::B));
    assert!(app.quick_folder_missing_prompt.is_none());
    std::fs::remove_dir(&remembered).unwrap();
    let sequence = app.quick_folder_switch_sequence;
    assert_eq!(
        app.activate_quick_folder_slot(QuickFolderSlotId::B),
        QuickFolderSwitchTarget::Current
    );
    assert_eq!(app.quick_folder_switch_sequence, sequence.wrapping_add(1));
    assert!(app.quick_folder_missing_prompt.is_none());
    assert_eq!(app.quick_folder_target(QuickFolderSlotId::A), Some(&source));
    assert_eq!(
        app.quick_folder_target(QuickFolderSlotId::B),
        Some(&remembered)
    );
}

#[test]
fn quick_folder_missing_949_modal_blocks_chrome_keyboard_and_location_jump() {
    let (mut app, source, remembered, parent) = fixture();
    click_missing(&mut app, &remembered, &parent);
    assert_eq!(
        app.modal_dialog_block_reason_filtered(false, false),
        Some("quick_folder_missing")
    );
    assert!(app.common_modal_dialog_open());
    assert!(app.main_chrome_pointer_blocked());
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput {
        events: vec![egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }],
        ..Default::default()
    });
    assert!(app.handle_keyboard(&ctx).is_none());
    ctx.end_pass().drop_without_applying_deltas();
    app.dispatch_location_jump(crate::ui_main::LocationJumpTarget::Physical(parent));
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_none()
    );
    assert_unchanged(&app, &source, &remembered);
}

#[cfg(windows)]
#[test]
fn quick_folder_missing_949_forwarded_open_invalidates_prompt_and_stale_confirmation() {
    let (mut app, _, remembered, parent) = fixture();
    click_missing(&mut app, &remembered, &parent);
    let stale = app.quick_folder_missing_prompt.clone();
    let external = app.tmp.path().join("forwarded-open");
    std::fs::create_dir(&external).unwrap();
    send_activation_open_path(&app, external.clone());
    app.poll_activation_open_paths(&egui::Context::default());
    assert!(
        app.startup_open_path_resolve_pending.is_some(),
        "forwarded Open bypasses this modal"
    );
    app.finish_startup_open_path_resolve_for_test();
    finish_staged_physical_history_for_test(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&external));
    app.discard_stale_quick_folder_missing_prompt();
    assert!(app.quick_folder_missing_prompt.is_none());
    let state = app.quick_folder_workspaces.clone();
    let sequence = app.quick_folder_switch_sequence;
    app.quick_folder_missing_prompt = stale;
    assert!(!app.resolve_quick_folder_missing_prompt(true));
    assert_eq!(app.quick_folder_workspaces, state);
    assert_eq!(
        app.quick_folder_target(QuickFolderSlotId::B),
        Some(&remembered)
    );
    assert_eq!(app.quick_folder_switch_sequence, sequence);
    assert_eq!(app.current_folder.as_ref(), Some(&external));
}

#[test]
fn quick_folder_missing_949_changed_remembered_rejects_preflight_and_load_owner() {
    let (mut app, source, remembered, parent) = fixture();
    click_missing(&mut app, &remembered, &parent);
    assert!(app.resolve_quick_folder_missing_prompt(true));
    let owner = QuickFolderSwitchLoadOwner {
        source_context: app.projected_viewer_context_id(),
        source_surface_generation: app.top_level_grid_view.generation(),
        source_slot: app.active_quick_folder_slot,
        source_slot_switch_sequence: app.quick_folder_switch_sequence,
        target_slot: QuickFolderSlotId::B,
        target_path: parent.clone(),
        expected_remembered: Some(remembered.clone()),
    };
    assert!(app.quick_folder_switch_owner_is_current(&owner, &parent));
    assert!(
        !app.quick_folder_switch_owner_is_current(&owner, &remembered),
        "open target is separate"
    );
    let changed = app.tmp.path().join("changed-memory");
    app.quick_folder_workspaces[QuickFolderSlotId::B.index()].target = Some(changed.clone());
    let Some(HistoryNavigationTransition::Physical(request)) =
        app.top_level_grid_view.history_navigation_transition()
    else {
        panic!("staged request")
    };
    assert!(!app.physical_history_source_is_current(request));
    assert!(!app.quick_folder_switch_owner_is_current(&owner, &parent));
    assert!(!app.adopt_collection_surface_for_physical_load(
        &parent,
        &OpenRequestOwner::QuickFolderSwitch(owner),
        None
    ));
    finish_staged_physical_history_for_test(&mut app);
    assert_unchanged(&app, &source, &changed);
}

#[test]
fn quick_folder_missing_949_changed_source_proof_closes_without_side_effects() {
    for changed in ["switch", "active_slot", "location", "surface"] {
        let (mut app, _, remembered, parent) = fixture();
        click_missing(&mut app, &remembered, &parent);
        let stale = app.quick_folder_missing_prompt.clone();
        match changed {
            "switch" => {
                app.quick_folder_switch_sequence = app.quick_folder_switch_sequence.wrapping_add(1)
            }
            "active_slot" => app.active_quick_folder_slot = None,
            "location" => app.current_folder = Some(parent),
            "surface" => {
                app.top_level_grid_view
                    .replace_surface(top_level_grid_view::TopLevelGridSurface::Folder);
            }
            _ => unreachable!(),
        }
        let location = app.folder_nav_current_target();
        let workspaces = app.quick_folder_workspaces.clone();
        let sequence = app.quick_folder_switch_sequence;
        app.discard_stale_quick_folder_missing_prompt();
        assert!(app.quick_folder_missing_prompt.is_none(), "{changed}");
        app.quick_folder_missing_prompt = stale;
        assert!(!app.resolve_quick_folder_missing_prompt(true), "{changed}");
        assert_eq!(app.folder_nav_current_target(), location);
        assert_eq!(app.quick_folder_workspaces, workspaces);
        assert_eq!(app.quick_folder_switch_sequence, sequence);
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
    }
}

#[test]
fn quick_folder_missing_949_changed_memory_at_confirmation_does_not_start_request() {
    let (mut app, source, remembered, parent) = fixture();
    click_missing(&mut app, &remembered, &parent);
    let changed = app.tmp.path().join("new-memory");
    app.quick_folder_workspaces[QuickFolderSlotId::B.index()].target = Some(changed.clone());
    let sequence = app.quick_folder_switch_sequence;
    assert!(!app.resolve_quick_folder_missing_prompt(true));
    assert!(app.quick_folder_missing_prompt.is_none());
    assert_eq!(app.quick_folder_switch_sequence, sequence);
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_none()
    );
    assert_unchanged(&app, &source, &changed);
}

#[test]
fn quick_folder_missing_949_parent_disappearing_after_confirmation_keeps_memory() {
    let (mut app, source, remembered, parent) = fixture();
    click_missing(&mut app, &remembered, &parent);
    std::fs::remove_dir(&parent).unwrap();
    assert!(app.resolve_quick_folder_missing_prompt(true));
    finish_staged_physical_history_for_test(&mut app);
    assert_unchanged(&app, &source, &remembered);
    assert!(
        app.fs_feedback_toast
            .as_ref()
            .is_some_and(|toast| toast.0.contains("読み込めませんでした"))
    );
}

#[test]
fn quick_folder_missing_949_fullscreen_root_dialog_can_cancel_without_closing_viewer() {
    use std::{cell::RefCell, rc::Rc};
    for title_close in [false, true] {
        let (mut app, source, remembered, parent) = fixture();
        app.fullscreen_idx = Some(0);
        click_missing(&mut app, &remembered, &parent);
        let sequence = app.quick_folder_switch_sequence;
        let state = Rc::new(RefCell::new(app));
        let render = Rc::clone(&state);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui(move |ui| {
                let ctx = ui.ctx();
                let mut app = render.borrow_mut();
                app.update_ime_state(ctx);
                app.discard_stale_quick_folder_missing_prompt();
                app.show_quick_folder_missing_dialog(ctx);
            });
        harness.run();
        assert!(harness.query_by_label("上の階層へ移る").is_some());
        if title_close {
            harness.get_by_label("Close window").click();
        } else {
            harness.key_press(egui::Key::Escape);
        }
        harness.run();
        let app = state.borrow();
        assert!(app.quick_folder_missing_prompt.is_none());
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(app.quick_folder_switch_sequence, sequence);
        assert_unchanged(&app, &source, &remembered);
    }
}

#[test]
#[expect(
    deprecated,
    reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
)]
fn quick_folder_missing_949_dialog_keys_are_ime_safe_and_consumed_on_decision() {
    for composing in [false, true] {
        for key in [egui::Key::Enter, egui::Key::Escape] {
            let (mut app, source, remembered, parent) = fixture();
            click_missing(&mut app, &remembered, &parent);
            let sequence = app.quick_folder_switch_sequence;
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::ime_focus::install_ime_input_policy(&ctx);
            let input = || egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1093.0, 614.0),
                )),
                ..Default::default()
            };
            for _ in 0..3 {
                ctx.begin_pass(input());
                app.update_ime_state(&ctx);
                app.show_quick_folder_missing_dialog(&ctx);
                ctx.end_pass().drop_without_applying_deltas();
            }
            let mut raw = input();
            if composing {
                raw.events.extend([
                    egui::Event::Ime(egui::ImeEvent::Enabled),
                    egui::Event::Ime(egui::ImeEvent::Preedit {
                        text: "変換中".into(),
                        active_range_chars: None,
                    }),
                ]);
            }
            raw.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            ctx.begin_pass(raw);
            app.update_ime_state(&ctx);
            app.show_quick_folder_missing_dialog(&ctx);
            assert_eq!(
                ctx.input(|input| input.key_pressed(key)),
                composing,
                "decision owns its key"
            );
            ctx.end_pass().drop_without_applying_deltas();
            assert_eq!(app.quick_folder_missing_prompt.is_some(), composing);
            if !composing && key == egui::Key::Enter {
                assert_eq!(app.quick_folder_switch_sequence, sequence.wrapping_add(1));
                finish_staged_physical_history_for_test(&mut app);
                assert_eq!(app.current_folder.as_ref(), Some(&parent));
                assert_eq!(app.quick_folder_target(QuickFolderSlotId::B), Some(&parent));
            } else {
                assert_eq!(app.quick_folder_switch_sequence, sequence);
                assert_unchanged(&app, &source, &remembered);
            }
        }
    }
}

#[test]
fn quick_folder_missing_949_remote_acquisition_closes_prompt_and_late_enter_is_inert() {
    let (mut app, source, remembered, parent) = fixture();
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    click_missing(&mut app, &remembered, &parent);
    let sequence = app.quick_folder_switch_sequence;
    handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "quick-folder-test".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    // No poll_remote_session: the real session snapshot already owns the gate,
    // even though the list, active slot, context and switch epoch are unchanged.
    assert!(app.remote_session_blocks_local_control());
    assert_unchanged(&app, &source, &remembered);
    assert_eq!(app.quick_folder_switch_sequence, sequence);
    app.discard_stale_quick_folder_missing_prompt();
    assert!(app.quick_folder_missing_prompt.is_none());
    assert!(!app.resolve_quick_folder_missing_prompt(true));
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput {
        events: vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    });
    app.show_quick_folder_missing_dialog(&ctx);
    ctx.end_pass().drop_without_applying_deltas();
    assert_eq!(app.quick_folder_switch_sequence, sequence);
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_none()
    );
    assert_unchanged(&app, &source, &remembered);
}

#[test]
fn quick_folder_missing_949_remote_acquire_and_return_invalidates_captured_sequence() {
    let (mut app, source, remembered, parent) = fixture();
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    click_missing(&mut app, &remembered, &parent);
    handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "quick-folder-roundtrip".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    handle.local_disconnect();
    assert!(handle.complete_app_drain(handle.snapshot().generation));
    assert!(!app.remote_session_blocks_local_control());
    assert!(!app.resolve_quick_folder_missing_prompt(true));
    assert!(app.quick_folder_missing_prompt.is_none());
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_none()
    );
    assert_unchanged(&app, &source, &remembered);
}
