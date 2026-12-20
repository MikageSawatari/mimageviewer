//! App owner to exact root command handoff; native adapter cleanup is tested in eframe.
use super::*;

fn register(app: &mut App, ctx: &egui::Context, ids: &[u64]) -> Vec<egui::ViewportRegistration> {
    ctx.set_embed_viewports(false);
    let output = ctx.run_ui(Default::default(), |ui| {
        for &id in ids {
            ctx.show_viewport_deferred(
                App::detached_image_window_viewport_id(id),
                egui::ViewportBuilder::default(),
                |_, _| {},
            );
            app.capture_detached_viewport_registration(ui.ctx(), id);
        }
    });
    output.drop_without_applying_deltas();
    ids.iter()
        .map(|id| {
            ctx.viewport_registration(App::detached_image_window_viewport_id(*id))
                .unwrap()
        })
        .collect()
}

fn approvals(output: &egui::FullOutput) -> Vec<egui::ViewportRegistration> {
    output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .into_iter()
        .flat_map(|root| &root.commands)
        .filter_map(|command| match command {
            egui::ViewportCommand::RetireApproved(approval) => Some(approval.registrations()),
            _ => None,
        })
        .flatten()
        .copied()
        .collect()
}

fn assert_close_mode_ownership(active: bool, maximized: bool, native_close: bool) {
    use super::detached_placement::{
        set_host_geometry_for_test, with_host_geometry_for_test, with_host_normal_outer_for_test,
    };
    use crate::detached_window_geometry::{PhysicalRect, PhysicalWindowPlacement};

    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let window_id = 93010;
    if active {
        app.build_active_context_for_test(Some(window_id), DetachedSource::Image, |_| {});
    } else {
        app.push_window_context_for_test(&ctx, window_id, |_| {});
    }
    app.update_detached_window_runtime_flags(window_id, false, "close_mode_test");
    let registration = register(&mut app, &ctx, &[window_id])[0];
    let placement = PhysicalWindowPlacement {
        maximized,
        ..app.default_detached_viewer_window_placement()
    };
    app.set_detached_window_runtime_placement(window_id, placement, "close_mode_test");
    app.set_detached_window_host_for_test(window_id, 0x93010);
    let claim = app
        .detached_window_manager
        .host_claim_alive(window_id)
        .unwrap();
    app.detached_window_manager.mark_host_placed(
        claim,
        super::detached_window_manager::PlacementOutcome::Exact,
    );
    // The delivery is host-scoped; a sibling may still own a different output's command.
    app.set_detached_window_runtime_placement(93011, placement, "sibling_mode_test");
    app.detached_window_manager
        .note_mode_command(93011, !maximized);
    let sibling = app.detached_window_manager.host_placement(93011);
    let moved = PhysicalRect {
        left: placement.outer.left + 120,
        right: placement.outer.right + 120,
        ..placement.outer
    };
    let zoomed_outer = crate::detached_window_geometry::borderless_target_for(moved).unwrap();
    let actual_outer = if maximized { moved } else { zoomed_outer };
    with_host_geometry_for_test(window_id, actual_outer, !maximized, || {
        with_host_normal_outer_for_test(window_id, moved, || {
            ctx.begin_pass(Default::default());
            ctx.show_viewport_deferred(registration.viewport_id(), Default::default(), |_, _| {});
            app.send_detached_viewport_mode_command(&ctx, registration.viewport_id(), maximized);
            if native_close {
                // Deliver this complete output to the fake HWND. Do not call the
                // root input hook or observe the intermediate matching OS mode.
                let output = ctx.end_pass();
                let commands = output.viewport_output[&registration.viewport_id()]
                    .commands
                    .clone();
                output.drop_without_applying_deltas();
                let modes = commands
                    .iter()
                    .filter_map(|command| match command {
                        egui::ViewportCommand::Maximized(value) => Some(*value),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(modes, [maximized]);
                for mode in modes {
                    set_host_geometry_for_test(
                        window_id,
                        if mode { zoomed_outer } else { moved },
                        mode,
                    );
                }
                // The user reverses the processed command, then closes before
                // another root input. The lifecycle hook must retire stale pending.
                set_host_geometry_for_test(window_id, actual_outer, !maximized);
            }
            assert_eq!(
                app.detached_window_manager.pending_mode(window_id),
                Some(maximized)
            );
            let root_frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
            if native_close {
                assert_eq!(
                    eframe::App::on_viewport_close_requested(
                        &mut app.app,
                        &ctx,
                        registration.viewport_id()
                    ),
                    eframe::ViewportCloseResponse::RetirementTransferred
                );
            } else {
                // The app closes within the very output carrying the mode command.
                assert!(app.request_detached_image_window_close_by_ids(
                    &ctx,
                    &[window_id],
                    "same_output_close",
                    None,
                ));
            }
            assert_eq!(
                ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT),
                root_frame
            );
            if !native_close {
                ctx.end_pass().drop_without_applying_deltas();
            }
        });
    });
    assert!(app.detached_window_manager.runtime(window_id).is_none());
    assert_eq!(app.detached_window_manager.host_placement(93011), sibling);
    assert_eq!(
        app.settings.detached_viewer_window_physical_placement,
        Some(PhysicalWindowPlacement {
            outer: moved,
            maximized: if native_close { !maximized } else { maximized },
        })
    );
}

#[test]
fn native_close_after_delivered_mode_and_os_reverse_uses_hwnd_before_root_input() {
    for active in [false, true] {
        for maximized in [false, true] {
            assert_close_mode_ownership(active, maximized, true);
        }
    }
}

#[test]
fn app_close_in_same_output_preserves_pending_mode() {
    for active in [false, true] {
        for maximized in [false, true] {
            assert_close_mode_ownership(active, maximized, false);
        }
    }
}

#[test]
fn viewport_retirement_mode_change_transfers_active_parked_and_passive_exact_lifetimes() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    app.build_active_context_for_test(Some(93001), DetachedSource::Image, |_| {});
    app.push_window_context_for_test(&ctx, 93002, |_| {});
    app.push_window_context_for_test(&ctx, 93003, |_| {});
    for id in [93001, 93002, 93003] {
        app.update_detached_window_runtime_flags(id, false, "retirement_test");
    }
    let registered = register(&mut app, &ctx, &[93001, 93002, 93003]);
    assert!(
        app.close_all_detached_viewers_for_mode_change(&ctx)
            .unwrap()
    );
    assert!(app.detached_window_manager.is_empty());
    assert!(app.active_detached_session.is_none());
    assert!(ctx.has_pending_viewport_retirements());
    assert_eq!(
        app.local_viewer_close_state(&ctx, None),
        LocalViewerCloseState::InProgress
    );
    let output = ctx.run_ui(Default::default(), |_| {});
    let transferred = approvals(&output);
    let synthetic = output.viewport_output.values().any(|viewport| {
        viewport.commands.iter().any(|command| {
            matches!(
                command,
                egui::ViewportCommand::Close | egui::ViewportCommand::Visible(false)
            )
        })
    });
    output.drop_without_applying_deltas();
    for registration in registered {
        assert!(transferred.contains(&registration));
    }
    assert!(!synthetic);
}

#[test]
fn viewport_retirement_context_gc_preserves_app_binding_authority() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    app.update_detached_window_runtime_flags(93004, false, "retirement_test");
    let registered = register(&mut app, &ctx, &[93004])[0];
    // A real end_pass GC removes the Context child before the App owner ends.
    ctx.run_ui(Default::default(), |_| {})
        .drop_without_applying_deltas();
    assert!(
        ctx.viewport_registration(registered.viewport_id())
            .is_none()
    );
    app.retire_terminal_detached_viewport_identity(93004, "retirement_after_gc");
    let output = ctx.run_ui(Default::default(), |_| {});
    let transferred = approvals(&output);
    output.drop_without_applying_deltas();
    assert!(transferred.contains(&registered));
    assert!(
        ctx.viewport_registration(registered.viewport_id())
            .is_none()
    );
}

#[test]
fn viewport_retirement_unregistered_owner_does_not_create_a_viewport() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    app.update_detached_window_runtime_flags(93005, false, "retirement_test");
    app.retire_terminal_detached_viewport_identity(93005, "retirement_before_show");
    assert!(!ctx.has_pending_viewport_retirements());
    assert!(
        ctx.viewport_registration(App::detached_image_window_viewport_id(93005))
            .is_none()
    );
    assert!(app.detached_window_manager.is_empty());
}

#[test]
fn viewport_retirement_repeat_terminal_owner_transfers_once() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    app.update_detached_window_runtime_flags(93006, false, "retirement_test");
    let registration = register(&mut app, &ctx, &[93006])[0];
    app.retire_terminal_detached_viewport_identity(93006, "first");
    app.retire_terminal_detached_viewport_identity(93006, "repeat");
    let output = ctx.run_ui(Default::default(), |_| {});
    let transferred = approvals(&output);
    output.drop_without_applying_deltas();
    assert_eq!(
        transferred
            .iter()
            .filter(|&&value| value == registration)
            .count(),
        1
    );
}

#[test]
fn viewport_retirement_parking_keeps_registration_and_worker_owner() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    app.update_detached_window_runtime_flags(93007, false, "retirement_test");
    let registration = register(&mut app, &ctx, &[93007])[0];
    app.transition_detached_window_state(93007, DetachedWindowState::Parked, "parking");
    assert!(!ctx.has_pending_viewport_retirements());
    assert_eq!(
        ctx.viewport_registration(registration.viewport_id()),
        Some(registration)
    );
    assert_eq!(
        app.detached_window_state(93007),
        Some(DetachedWindowState::Parked)
    );
}

#[test]
fn viewport_retirement_managed_hook_consumes_modal_reject_then_accepts_new_close() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    app.build_active_context_for_test(Some(93008), DetachedSource::Image, |_| {});
    app.update_detached_window_runtime_flags(93008, false, "retirement_test");
    let registration = register(&mut app, &ctx, &[93008])[0];
    let folder = app.tmp.path().join("book");
    app.with_window_viewer_context_state(93008, |owner| {
        owner.activate_sidecar_restore_modal_for_test(folder);
    })
    .unwrap();
    assert_eq!(app.sidecar_restore_target_window_id(), Some(93008));
    assert_eq!(
        eframe::App::on_viewport_close_requested(&mut app.app, &ctx, registration.viewport_id()),
        eframe::ViewportCloseResponse::Cancel
    );
    assert!(!ctx.has_pending_viewport_retirements());
    assert!(app.locate_window_context(93008).is_some());
    let unknown = egui::ViewportId::from_hash_of("non-managed-tool");
    assert_eq!(
        eframe::App::on_viewport_close_requested(&mut app.app, &ctx, unknown),
        eframe::ViewportCloseResponse::DelegateToUi
    );
    // End the unrelated modal through its existing test owner before terminal close.
    assert!(app.service_discarded_sidecar_restore(&ctx));
    assert_eq!(
        eframe::App::on_viewport_close_requested(&mut app.app, &ctx, registration.viewport_id()),
        eframe::ViewportCloseResponse::RetirementTransferred
    );
    assert!(ctx.has_pending_viewport_retirements());
    assert!(app.detached_window_manager.is_empty());
    assert!(app.locate_window_context(93008).is_none());
}

#[test]
fn egui037_continuation_viewport_retirement_remote_close_retains_pin_dirty_for_grid_ui() {
    use crate::remote_ipc::session::{RemoteControlPhase, SessionHandle};
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let video = app.tmp.path().join("dirty-video.mp4");
    let folder = app.tmp.path().join("dirty-folder");
    app.items = vec![GridItem::Video(video.clone())];
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
    app.image_metas = vec![None];
    app.visible_indices = vec![0];
    app.selected = Some(0);
    app.fullscreen_idx = Some(0);
    app.current_folder = Some(app.tmp.path().to_path_buf());
    app.folder_thumb_pin_dirty.insert(folder.clone());
    app.video_thumb_overrides_dirty_paths.insert(video.clone());
    let frame = app.frame_counter;
    let sequence = app.input_seq;
    let session = SessionHandle::new();
    app.set_remote_session_handle(session.clone());
    crate::app::tests::wait_startup_book_io_settled_for_test(&app);
    session.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "retirement-pin-dirty".to_owned(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx);
    for _ in 0..2 {
        let (_output, _) = backend.update_logic_only(&mut app.app, Default::default());
        assert_eq!(session.snapshot().phase, RemoteControlPhase::RemoteActive);
        assert!(app.fullscreen_idx.is_none());
        assert_eq!(app.folder_thumb_pin_dirty.len(), 1);
        assert!(app.folder_thumb_pin_dirty.contains(&folder));
        assert_eq!(app.video_thumb_overrides_dirty_paths.len(), 1);
        assert!(app.video_thumb_overrides_dirty_paths.contains(&video));
        assert!(matches!(app.items.as_slice(), [GridItem::Video(path)] if path == &video));
        assert_eq!(app.frame_counter, frame);
        assert_eq!(app.input_seq, sequence);
    }
}

#[test]
fn viewport_retirement_remote_logic_waits_for_command_delivery_and_existing_save_ack() {
    use crate::remote_ipc::session::{RemoteControlPhase, SessionHandle};
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    app.update_detached_window_runtime_flags(93009, false, "retirement_test");
    let registration = register(&mut app, &ctx, &[93009])[0];
    let complete = app.sent_composition_save_for_lifecycle_test();
    let session = SessionHandle::new();
    app.set_remote_session_handle(session.clone());
    crate::app::tests::wait_startup_book_io_settled_for_test(&app);
    session.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "retirement-logic".to_owned(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    let frame = app.frame_counter;
    let sequence = app.input_seq;
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
    let (output, _) = backend.update_logic_only(&mut app.app, Default::default());
    assert_eq!(
        session.snapshot().phase,
        RemoteControlPhase::AcquiringRemote
    );
    assert!(app.detached_window_manager.is_empty());
    let mut exact = Vec::new();
    // This headless consumer uses the production Context retirement API; the
    // native resources/renderer adapters are exercised by eframe's same filter.
    for command in output.viewport_commands.values().flatten() {
        if let egui::ViewportCommand::RetireApproved(approval) = command {
            exact.extend_from_slice(approval.registrations());
            ctx.retire_approved_viewports(approval);
        }
    }
    ctx.take_viewport_retirement_texture_delta().clear();
    assert!(exact.contains(&registration));
    assert!(
        ctx.viewport_registration(registration.viewport_id())
            .is_none()
    );
    let (_output, _) = backend.update_logic_only(&mut app.app, Default::default());
    assert_eq!(
        session.snapshot().phase,
        RemoteControlPhase::AcquiringRemote,
        "delivered retirement cannot bypass the existing sent-save owner"
    );
    complete(Ok(()));
    let (_output, _) = backend.update_logic_only(&mut app.app, Default::default());
    assert_eq!(session.snapshot().phase, RemoteControlPhase::RemoteActive);
    assert_eq!(app.frame_counter, frame);
    assert_eq!(app.input_seq, sequence);
}

#[test]
fn viewport_retirement_remote_standalone_fullscreen_keeps_exact_authority_after_context_gc() {
    assert_remote_standalone_fullscreen_acquire(false);
}

#[test]
fn section1165_child_standalone_remote_acquire_completes_with_and_without_gc() {
    assert_remote_standalone_fullscreen_acquire(true);
}

fn assert_remote_standalone_fullscreen_acquire(child_owner: bool) {
    use crate::remote_ipc::session::{RemoteControlPhase, SessionHandle};
    for gc_before_close in [false, true] {
        let mut app = setup_app_for_test();
        let owner = if child_owner {
            let child =
                app.build_active_context_for_test(Some(116516), DetachedSource::Image, |viewer| {
                    viewer.fullscreen_idx = Some(0);
                    viewer.viewer_presentation = ViewerPresentation::Fullscreen;
                    viewer.items = vec![crate::grid_item::GridItem::Image(
                        std::path::PathBuf::from("child.png"),
                    )];
                });
            app.active_detached_session = None;
            app.last_active_detached_window_id = Some(116516);
            child
        } else {
            app.viewer_context_main()
        };
        app.fs_viewport_output = Some(ShownViewportOutput::Standalone {
            owner,
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let id = app.fullscreen_viewport_id();
        ctx.run_ui(Default::default(), |_| {
            ctx.show_viewport_deferred(id, egui::ViewportBuilder::default(), |_, _| {});
        })
        .drop_without_applying_deltas();
        let registration = ctx.viewport_registration(id).unwrap();
        ctx.run_ui(
            egui::RawInput {
                viewport_id: id,
                viewports: [
                    (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                    (
                        id,
                        egui::ViewportInfo {
                            parent: Some(egui::ViewportId::ROOT),
                            ..Default::default()
                        },
                    ),
                ]
                .into_iter()
                .collect(),
                ..Default::default()
            },
            |ui| {
                app.capture_current_detached_viewport_registration(ui.ctx());
            },
        )
        .drop_without_applying_deltas();
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner,
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        if gc_before_close {
            ctx.run_ui(Default::default(), |_| {})
                .drop_without_applying_deltas();
            assert!(ctx.viewport_registration(id).is_none());
        }
        // Establish the fixture's idle writer premise before Remote admission.
        // App construction queues a resume Read; its ACK is asynchronous too.
        let writer = app.book_resume_writer.as_ref().expect("resume writer");
        writer
            .read_all()
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while writer.is_busy() {
            assert!(
                std::time::Instant::now() < deadline,
                "startup resume read did not complete"
            );
            std::thread::yield_now();
        }
        let watermarks = writer.watermarks();
        assert_eq!(watermarks.admitted, watermarks.completed_through);
        let session = SessionHandle::new();
        app.set_remote_session_handle(session.clone());
        session.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "retirement-standalone".to_owned(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
        let (output, _) = backend.update_logic_only(&mut app.app, Default::default());
        assert_eq!(
            session.snapshot().phase,
            RemoteControlPhase::AcquiringRemote
        );
        assert!(!app.fs_viewport_output.is_some());
        let mut exact = Vec::new();
        for command in output.viewport_commands.values().flatten() {
            if let egui::ViewportCommand::RetireApproved(approval) = command {
                exact.extend_from_slice(approval.registrations());
                ctx.retire_approved_viewports(approval);
            }
        }
        ctx.take_viewport_retirement_texture_delta().clear();
        assert!(exact.contains(&registration));
        let (_output, _) = backend.update_logic_only(&mut app.app, Default::default());
        assert_eq!(session.snapshot().phase, RemoteControlPhase::RemoteActive);
    }
}

#[test]
fn viewport_retirement_remote_full_and_discard_wait_for_outer_delivery() {
    use crate::remote_ipc::session::{RemoteControlPhase, SessionHandle};
    struct FullProbe<'a> {
        app: &'a mut App,
        session: SessionHandle,
        discard: bool,
        passes: usize,
        phases: Vec<RemoteControlPhase>,
    }
    impl eframe::App for FullProbe<'_> {
        fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
            eframe::App::logic(self.app, ctx, frame);
            self.phases.push(self.session.snapshot().phase);
        }
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            self.passes += 1;
            assert_eq!(
                self.session.snapshot().phase,
                RemoteControlPhase::AcquiringRemote
            );
            assert!(ui.ctx().has_pending_viewport_retirements());
            if self.discard && self.passes == 1 {
                ui.ctx()
                    .request_discard("retirement actual Remote second pass");
            }
        }
    }
    for discard in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        app.update_detached_window_runtime_flags(93010, false, "retirement_test");
        let registration = register(&mut app, &ctx, &[93010])[0];
        let session = SessionHandle::new();
        app.set_remote_session_handle(session.clone());
        crate::app::tests::wait_startup_book_io_settled_for_test(&app);
        session.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "retirement-full".to_owned(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
        let mut probe = FullProbe {
            app: &mut app.app,
            session: session.clone(),
            discard,
            passes: 0,
            phases: Vec::new(),
        };
        let output = backend.update(&mut probe, Default::default());
        assert_eq!(probe.passes, if discard { 2 } else { 1 });
        assert!(
            probe
                .phases
                .iter()
                .all(|phase| *phase == RemoteControlPhase::AcquiringRemote)
        );
        assert!(probe.app.detached_window_manager.is_empty());
        let transferred = approvals(&output);
        for command in output
            .viewport_output
            .values()
            .flat_map(|viewport| &viewport.commands)
        {
            if let egui::ViewportCommand::RetireApproved(approval) = command {
                ctx.retire_approved_viewports(approval);
            }
        }
        output.drop_without_applying_deltas();
        ctx.take_viewport_retirement_texture_delta().clear();
        assert_eq!(
            transferred
                .iter()
                .filter(|&&value| value == registration)
                .count(),
            1
        );
        let (_output, _) = backend.update_logic_only(probe.app, Default::default());
        assert_eq!(session.snapshot().phase, RemoteControlPhase::RemoteActive);
    }
}

// T3: retirement owns the exact registration even after Context GC.
#[test]
fn section1165_t3_child_standalone_retirement_never_reacquires_binding() {
    for gc in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let child = app.build_active_context_for_test(Some(116503), DetachedSource::Image, |_| {});
        let output = ShownViewportOutput::Standalone {
            owner: child,
            generation: app.fs_viewport_generation,
            recreate_after_hide: true,
        };
        let id = output.viewport_id();
        ctx.run_ui(Default::default(), |_| {
            ctx.show_viewport_deferred(id, egui::ViewportBuilder::default(), |_, _| {});
        })
        .drop_without_applying_deltas();
        let registration = ctx.viewport_registration(id).unwrap();
        app.fullscreen_viewport_binding =
            viewport_retirement::ViewportCommandBinding::capture(&ctx, id);
        app.fs_viewport_output = Some(output);
        if gc {
            ctx.run_ui(Default::default(), |_| {})
                .drop_without_applying_deltas();
            assert!(ctx.viewport_registration(id).is_none());
        }
        let generation = app.fs_viewport_generation;
        app.retire_context(child, "section1165_retire", |_| ())
            .unwrap();
        assert!(app.fs_viewport_output.is_none());
        assert!(app.fullscreen_viewport_binding.is_none());
        assert_eq!(app.fs_viewport_generation, generation.wrapping_add(1));
        let frame = ctx.run_ui(Default::default(), |_| {});
        assert_eq!(
            approvals(&frame)
                .iter()
                .filter(|&&r| r == registration)
                .count(),
            1
        );
        frame.drop_without_applying_deltas();
        let frame = ctx.run_ui(Default::default(), |_| {});
        assert!(!approvals(&frame).contains(&registration));
        frame.drop_without_applying_deltas();
        assert!(app.fullscreen_viewport_binding.is_none());
    }
}

// T6: the backend callback closes the captured owner, never the projected main.
#[test]
fn section1165_t6_child_standalone_callback_uses_owner_and_generation() {
    for gc in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let child = app.build_active_context_for_test(Some(116506), DetachedSource::Image, |app| {
            app.fullscreen_idx = Some(0);
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.items = vec![crate::grid_item::GridItem::Image(std::path::PathBuf::from(
                "child.png",
            ))];
        });
        app.fullscreen_idx = Some(7);
        let generation = app.fs_viewport_generation;
        let output = ShownViewportOutput::Standalone {
            owner: child,
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        };
        app.fs_viewport_output = Some(output);
        let old_id = output.viewport_id();
        ctx.run_ui(Default::default(), |_| {
            ctx.show_viewport_deferred(old_id, egui::ViewportBuilder::default(), |_, _| {});
        })
        .drop_without_applying_deltas();
        let exact = ctx.viewport_registration(old_id).unwrap();
        if gc {
            app.fullscreen_viewport_binding =
                viewport_retirement::ViewportCommandBinding::capture(&ctx, old_id);
            ctx.run_ui(Default::default(), |_| {})
                .drop_without_applying_deltas();
            assert!(ctx.viewport_registration(old_id).is_none());
        } else {
            assert!(
                app.fullscreen_viewport_binding.is_none(),
                "callback must capture first registration"
            );
        }
        assert!(matches!(
            app.accept_viewport_close_request(&ctx, old_id),
            eframe::ViewportCloseResponse::RetirementTransferred
        ));
        assert_eq!(app.fullscreen_idx, Some(7));
        assert_eq!(
            app.with_viewer_context_ref(child, |owner| owner.fullscreen_idx())
                .unwrap(),
            None
        );
        assert!(app.fs_viewport_output.is_none());
        assert_eq!(app.fs_viewport_generation, generation.wrapping_add(1));
        let frame = ctx.run_ui(Default::default(), |_| {});
        assert_eq!(approvals(&frame).iter().filter(|&&r| r == exact).count(), 1);
        frame.drop_without_applying_deltas();
        let frame = ctx.run_ui(Default::default(), |_| {});
        assert!(!approvals(&frame).contains(&exact));
        frame.drop_without_applying_deltas();
        // Re-enter the same owner, using the consumed recreate generation.
        app.with_viewer_context(child, |owner| owner.fullscreen_idx = Some(0))
            .unwrap();
        let next = ShownViewportOutput::Standalone {
            owner: child,
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        };
        app.fs_viewport_output = Some(next);
        assert_ne!(next.viewport_id(), old_id);
        assert!(matches!(
            app.accept_viewport_close_request(&ctx, old_id),
            eframe::ViewportCloseResponse::DelegateToUi
        ));
        assert!(app.fs_viewport_output.unwrap().same_output(&next));
        assert_eq!(
            app.with_viewer_context_ref(child, |owner| owner.fullscreen_idx())
                .unwrap(),
            Some(0)
        );
    }
}

// T3: a pre-session detached producer is released at its binding owner's retirement.
#[test]
fn section1165_t3_pre_session_detached_retirement_releases_only_its_output() {
    let mut app = setup_app_for_test();
    let child = app.build_active_context_for_test(Some(116513), DetachedSource::Video, |_| {});
    app.active_detached_session = None;
    app.fs_viewport_output = Some(ShownViewportOutput::Detached { window_id: 116513 });
    app.retire_context(child, "section1165_pre_session", |_| ())
        .unwrap();
    assert!(app.fs_viewport_output.is_none());
    assert_eq!(app.projected_viewer_context_id(), app.viewer_context_main());
}

#[test]
fn section1165_standalone_close_captures_only_target_registration() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    app.fullscreen_idx = Some(0);
    app.items = vec![crate::grid_item::GridItem::Image(std::path::PathBuf::from(
        "main.png",
    ))];
    let target = ShownViewportOutput::Standalone {
        owner: app.viewer_context_main(),
        generation: app.fs_viewport_generation,
        recreate_after_hide: false,
    };
    let unrelated_id = egui::ViewportId::from_hash_of("unrelated_standalone_binding");
    ctx.run_ui(Default::default(), |_| {
        ctx.show_viewport_deferred(
            target.viewport_id(),
            egui::ViewportBuilder::default(),
            |_, _| {},
        );
        ctx.show_viewport_deferred(unrelated_id, egui::ViewportBuilder::default(), |_, _| {});
    })
    .drop_without_applying_deltas();
    let exact = ctx.viewport_registration(target.viewport_id()).unwrap();
    let unrelated = ctx.viewport_registration(unrelated_id).unwrap();
    app.fullscreen_viewport_binding =
        viewport_retirement::ViewportCommandBinding::capture(&ctx, unrelated_id);
    app.fs_viewport_output = Some(target);
    assert!(matches!(
        app.accept_viewport_close_request(&ctx, target.viewport_id()),
        eframe::ViewportCloseResponse::RetirementTransferred
    ));
    assert_eq!(
        app.fullscreen_viewport_binding
            .as_ref()
            .unwrap()
            .registration(),
        unrelated
    );
    let frame = ctx.run_ui(Default::default(), |_| {});
    assert_eq!(approvals(&frame), vec![exact]);
    frame.drop_without_applying_deltas();
}

#[test]
fn section1165_unregistered_standalone_close_delegates_without_consuming_content() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    app.fullscreen_idx = Some(0);
    let target = ShownViewportOutput::Standalone {
        owner: app.viewer_context_main(),
        generation: app.fs_viewport_generation,
        recreate_after_hide: false,
    };
    app.fs_viewport_output = Some(target);
    assert!(matches!(
        app.accept_viewport_close_request(&ctx, target.viewport_id()),
        eframe::ViewportCloseResponse::DelegateToUi
    ));
    assert_eq!(app.fullscreen_idx, Some(0));
    assert!(app.fs_viewport_output.unwrap().same_output(&target));
    assert!(!ctx.has_pending_viewport_retirements());
}
