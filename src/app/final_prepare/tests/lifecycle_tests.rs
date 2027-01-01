//! Windows context transitions with real D3 workers and their existing owners.
use super::super::resident_edited_tests::stage as edited_stage;
use super::*;
use crate::ui_fullscreen::page_turn_submission_tests::{
    draw_current_without_sources, frame, install_presentation,
};

fn seed_owner(owner: &mut App, ctx: &egui::Context, generation: u64) {
    owner.items = (0..4)
        .map(|idx| {
            GridItem::Image(PathBuf::from(format!(
                "C:/d3-lifecycle/{generation}/{idx}.png"
            )))
        })
        .collect();
    owner.items_generation = generation;
    owner.visible_indices = vec![0, 1, 2, 3];
    owner.details_order = owner.visible_indices.clone();
    owner.thumbnails = vec![ThumbnailState::Pending; 4];
    owner.image_metas = vec![None; 4];
    owner.fullscreen_idx = Some(0);
    owner.spread_mode = crate::settings::SpreadMode::Single;
    owner.reading_flow = crate::settings::ReadingFlow::Paged;
    for idx in 0..4 {
        let pixels = Arc::new(egui::ColorImage::filled(
            [80, 120],
            egui::Color32::LIGHT_BLUE,
        ));
        let tex = ctx.load_texture(
            format!("d3-lifecycle-{generation}-{idx}"),
            pixels.clone(),
            DISPLAY_IMAGE_TEXTURE_OPTIONS,
        );
        owner.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels,
                source_dims: Some([80, 120]),
                load_seq: 1,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        owner.record_page_dims_for_spread(idx, (80, 120));
        if idx != 0 {
            let mut params = crate::adjustment::AdjustParams::default();
            params.brightness = 15.0;
            owner.adjustment_page_params.insert(idx, params);
        }
    }
    let _ = owner.page_turn_prefetch_targets(0, 2, 2);
}

fn active_owner(app: &mut App, ctx: &egui::Context, window: u64) -> ViewerContextId {
    let id = app.build_active_context_for_test(Some(window), DetachedSource::Image, |owner| {
        seed_owner(owner, ctx, 71);
        owner.viewer_presentation = ViewerPresentation::DetachedWindow;
        owner.detached_viewer_independent_active = true;
        owner.set_detached_window_binding_for_test(Some(window));
    });
    app.with_active_viewer_context(|owner| {
        owner.activate_mounted_as_independent_detached(window);
        frame(ctx, |ui, ctx| {
            draw_current_without_sources(owner, ui, ctx);
        });
        assert!(owner.page_turn_current_unit_presented());
    })
    .unwrap();
    id
}

fn pending_key(app: &App, idx: usize) -> FinalCompositeKey {
    *app.final_effect_pending
        .keys()
        .find(|key| key.edit_key.idx == idx)
        .expect("pending owner")
}

fn reservation_ptr(pending: &FinalEffectPending) -> usize {
    match &pending.state {
        FinalEffectState::Computing(FinalEffectReceiver::Prepared { _reservation, .. }) => {
            Arc::as_ptr(_reservation) as usize
        }
        FinalEffectState::CpuReady(FinalEffectReady::Prepared(ready)) => {
            Arc::as_ptr(&ready.reservation) as usize
        }
        _ => panic!("D3 reservation required"),
    }
}

#[test]
fn e3_edited_input_owner_survives_transfer_park_and_sibling_invalidation() {
    for ready in [false, true] {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let mut app = app(&ctx);
        let window = 96_301;
        let id = active_owner(&mut app, &ctx, window);
        let hold = (!ready).then(WorkerHold::new);
        let (key, cancel, reservation) = app
            .with_active_viewer_context(|owner| {
                edited_stage(owner, &ctx, 1, "erase");
                assert!(start(owner, &ctx, 1));
                let key = if ready {
                    wait_ready(owner, 1)
                } else {
                    pending_key(owner, 1)
                };
                let cancel = owner.final_effect_pending[&key].cancel.clone();
                let reservation = reservation_ptr(&owner.final_effect_pending[&key]);
                (key, cancel, reservation)
            })
            .unwrap();
        if let Some(hold) = &hold {
            hold.entered();
        }
        let budget = app.final_prepare_cpu.snapshot();
        assert!(app.pause_current_active_viewer_context(&ctx));
        assert_eq!(
            app.detached_window_state(window),
            Some(DetachedWindowState::Parked)
        );
        // The mounted main sibling has the same page index, but none of the
        // edited owner's resources or cancellation authority.
        app.bump_input_generation(1);
        begin_registration_frame(&mut app, 201);
        app.with_viewer_context(id, |owner| owner.observe_live_paged_for_final_prepare())
            .unwrap();
        app.finalize_speculative_gpu_output(&ctx, 201, 1);
        assert_eq!(
            app.final_prepare_cpu.snapshot(),
            budget,
            "park starts no additional job"
        );
        app.with_viewer_context(id, |owner| {
            assert_eq!(owner.final_effect_pending.len(), 1);
            assert!(Arc::ptr_eq(
                &owner.final_effect_pending[&key].cancel,
                &cancel
            ));
            assert_eq!(
                reservation_ptr(&owner.final_effect_pending[&key]),
                reservation
            );
            assert!(
                owner.edit_result_cache.keys().all(|key| key.idx != 1),
                "the displayed page 0 may own an edit entry; D3 must not materialize target 1"
            );
        })
        .unwrap();
        assert!(!cancel.load(Ordering::Relaxed));
        if let Some(hold) = &hold {
            hold.release();
        }
        wait_idle(&app);
        assert!(app.activate_detached_image_window_snapshot(&ctx, window));
        app.with_active_viewer_context(|owner| {
            assert_eq!(
                reservation_ptr(&owner.final_effect_pending[&key]),
                reservation
            );
            assert!(owner.ensure_final_composite_texture(&ctx, 1).is_some());
            assert!(owner.final_composite_cache.contains_key(&key));
            assert!(
                owner.edit_result_cache.keys().all(|key| key.idx != 1),
                "adoption consumes the prepared target before edit-input ensure"
            );
            assert_eq!(owner.projected_viewer_context_id(), id);
        })
        .unwrap();
        assert!(app.final_effect_pending.is_empty());
        assert!(
            app.final_composite_cache
                .keys()
                .all(|key| key.edit_key.idx != 1)
        );
        assert_eq!(app.final_prepare_cpu.snapshot().bytes, 0);
    }
}

#[test]
fn e3_edited_input_fork_starts_with_empty_owner_and_preserves_main_job() {
    for ready in [false, true] {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        edited_stage(&mut app, &ctx, 1, "erase");
        let main = app.projected_viewer_context_id();
        let hold = (!ready).then(WorkerHold::new);
        assert!(start(&mut app, &ctx, 1));
        let key = if let Some(hold) = &hold {
            hold.entered();
            pending_key(&app, 1)
        } else {
            wait_ready(&mut app, 1)
        };
        let cancel = app.final_effect_pending[&key].cancel.clone();
        let reservation = reservation_ptr(&app.final_effect_pending[&key]);
        let before = app.final_prepare_cpu.snapshot();
        // Physical materialization forks from the main/grid origin. Detached
        // active-to-park transfer is exercised separately above.
        let physical = app.tmp.path().join("e3-fork-physical");
        let fork = app.fork_materialized_still_context(&physical, 0);
        assert_ne!(fork, main);
        assert_eq!(app.projected_viewer_context_id(), main);
        app.with_viewer_context(fork, |owner| {
            assert!(owner.final_effect_pending.is_empty());
            assert!(owner.final_composite_cache.is_empty());
        })
        .unwrap();
        app.retire_context(fork, "e3-fork-test", |_| ()).unwrap();
        assert!(Arc::ptr_eq(&app.final_effect_pending[&key].cancel, &cancel));
        assert_eq!(
            reservation_ptr(&app.final_effect_pending[&key]),
            reservation
        );
        assert_eq!(app.final_prepare_cpu.snapshot(), before);
        assert!(!cancel.load(Ordering::Relaxed));
        if let Some(hold) = &hold {
            hold.release();
        }
        wait_ready(&mut app, 1);
        app.cancel_final_effects_for_idx(1);
        assert_eq!(app.final_prepare_cpu.snapshot().bytes, 0);
    }
}

#[test]
fn d3_2_worker_finishes_while_really_parked_and_resume_adopts_before_lookup() {
    let ctx = egui::Context::default();
    install_presentation(&ctx);
    let mut app = app(&ctx);
    let id = active_owner(&mut app, &ctx, 94_101);
    let hold = WorkerHold::new();
    let (key, cancel, reservation) = app
        .with_active_viewer_context(|owner| {
            assert!(start(owner, &ctx, 1));
            let key = pending_key(owner, 1);
            (
                key,
                owner.final_effect_pending[&key].cancel.clone(),
                reservation_ptr(&owner.final_effect_pending[&key]),
            )
        })
        .unwrap();
    hold.entered();
    let before = app.final_prepare_cpu.snapshot();
    assert_eq!(before.running, 1);
    assert!(app.pause_current_active_viewer_context(&ctx));
    assert!(app.active_viewer_context_id().is_none());
    assert_eq!(app.viewer_context_residence(id), ContextResidence::AtRest);
    assert_eq!(
        app.detached_window_state(94_101),
        Some(DetachedWindowState::Parked)
    );
    assert_eq!(app.final_prepare_cpu.snapshot(), before);
    assert!(!cancel.load(Ordering::Relaxed));

    hold.release();
    wait_idle(&app); // Completion happens while no owner is mounted or serviced.
    let ready_budget = app.final_prepare_cpu.snapshot();
    assert_eq!(ready_budget.running, 0);
    assert_eq!(ready_budget.units, before.units);
    assert_eq!(ready_budget.bytes, before.bytes);
    for _ in 0..2 {
        app.with_viewer_context(id, |owner| {
            let pending = &owner.final_effect_pending[&key];
            assert!(Arc::ptr_eq(&pending.cancel, &cancel));
            assert_eq!(reservation_ptr(pending), reservation);
            assert!(
                matches!(
                    pending.state,
                    FinalEffectState::Computing(FinalEffectReceiver::Prepared { .. })
                ),
                "mount must leave the channel unread"
            );
            assert_eq!(
                owner.final_effect_pending.len(),
                1,
                "mount cannot start the next stage/job"
            );
            assert!(!owner.final_composite_cache.contains_key(&key));
        })
        .unwrap();
    }
    assert_eq!(app.final_prepare_cpu.snapshot(), ready_budget);
    begin_registration_frame(&mut app, 100);
    assert!(app.activate_detached_image_window_snapshot(&ctx, 94_101));
    app.with_active_viewer_context(|owner| {
        // Resume receives CpuReady, but D3-4(a) reserves new speculative
        // allocation for finalized output. A display request still takes it now.
        assert!(owner.final_effect_pending.contains_key(&key));
        assert!(owner.ensure_final_composite_texture(&ctx, 1).is_some());
        assert!(owner.final_composite_cache.contains_key(&key));
        crate::app::final_prepare_tests::expect_adopted_before_lookup(key, || {
            assert!(owner.resolve_fs_display_tex(1, false).is_some());
        });
        assert!(owner.exact_complete_final_composite_texture(2).is_none());
    })
    .unwrap();
    assert!(!cancel.load(Ordering::Relaxed));
    assert_eq!(app.final_prepare_cpu.snapshot().units, 0);
    assert_eq!(app.final_prepare_cpu.snapshot().bytes, 0);
    assert!(
        app.final_effect_pending.is_empty(),
        "main receives no sibling result"
    );
}

#[test]
fn d3_2_legacy_colorize_and_lut_computing_channel_survives_real_park() {
    for lut in [false, true] {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let mut app = app(&ctx);
        let id = active_owner(&mut app, &ctx, 94_102);
        let (tx, rx) = mpsc::channel();
        let (key, cancel) = app
            .with_active_viewer_context(|owner| {
                let mut params = owner.effective_params(1).clone();
                if lut {
                    params.creative_lut.id =
                        Some(crate::creative_lut::BuiltinCreativeLut::WarmFilm.id());
                    params.creative_lut.strength = 1.0;
                    owner.creative_lut_library =
                        crate::creative_lut::CreativeLutLibrary::from_builtin_for_test(
                            crate::creative_lut::BuiltinCreativeLut::WarmFilm,
                        );
                    assert!(owner.resolved_creative_lut(&params).is_some());
                    assert!(owner.creative_lut_requires_final_effect(&params));
                } else {
                    params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
                }
                owner.adjustment_page_params.insert(1, params);
                let key = owner.final_composite_key_for_pixels(
                    owner.current_edit_result_key(1),
                    [80, 120],
                    owner.effective_params(1),
                );
                let cancel = Arc::new(AtomicBool::new(false));
                owner.final_effect_pending.insert(
                    key,
                    FinalEffectPending {
                        ai_colorize_finish: None,
                        ai_colorize_priority: None,
                        diagnostic: None,
                        pdf_metadata: None,
                        canonical_dims: None,
                        source_size: [80, 120],
                        cancel: cancel.clone(),
                        state: FinalEffectState::Computing(FinalEffectReceiver::Legacy(rx)),
                        items_generation: owner.items_generation,
                        output_complete: true,
                        ai_applied: None,
                        nearest_sampler: false,
                        origin: FinalEffectOrigin::LegacyDisplay,
                        gpu_diagnostics: Default::default(),
                    },
                );
                (key, cancel)
            })
            .unwrap();
        assert!(app.pause_current_active_viewer_context(&ctx));
        app.with_viewer_context(id, |owner| {
            let pending = &owner.final_effect_pending[&key];
            assert!(matches!(pending.origin, FinalEffectOrigin::LegacyDisplay));
            assert!(matches!(
                pending.state,
                FinalEffectState::Computing(FinalEffectReceiver::Legacy(_))
            ));
            assert!(Arc::ptr_eq(&pending.cancel, &cancel));
            assert!(!pending.cancel.load(Ordering::Relaxed));
            assert!(!owner.final_composite_cache.contains_key(&key));
        })
        .unwrap();
        // The sender identifies this exact pre-park job/channel. A replacement
        // receiver or cancellation would break this completion handoff.
        let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GOLD));
        tx.send(FinalCompositeResult::Ready {
            ai_colorize: crate::final_composite::AiColorizeOutcome::NotApplicable,
            pixels: pixels.clone(),
            elapsed_ms: 0.0,
            timing: FinalCompositeTiming::default(),
        })
        .expect("the original legacy receiver survives park");
        app.with_viewer_context(id, |owner| {
            assert!(
                matches!(
                    owner.final_effect_pending[&key].state,
                    FinalEffectState::Computing(FinalEffectReceiver::Legacy(_))
                ),
                "plain mount never consumes the completed channel"
            );
            assert!(Arc::ptr_eq(
                &owner.final_effect_pending[&key].cancel,
                &cancel
            ));
        })
        .unwrap();
        begin_registration_frame(&mut app, 101);
        assert!(app.activate_detached_image_window_snapshot(&ctx, 94_102));
        app.with_active_viewer_context(|owner| {
            assert!(!owner.final_effect_pending.contains_key(&key));
            assert!(Arc::ptr_eq(
                &owner.final_composite_cache.get(&key).unwrap().pixels,
                &pixels
            ));
            crate::app::final_prepare_tests::expect_adopted_before_lookup(key, || {
                assert!(owner.resolve_fs_display_tex(1, false).is_some());
            });
        })
        .unwrap();
        assert!(!cancel.load(Ordering::Relaxed));
        assert_eq!(
            app.final_prepare_cpu.snapshot().units,
            0,
            "legacy display is not a D3 reservation"
        );
    }
}

#[test]
fn d3_2_fork_does_not_share_computing_or_cpu_ready_pending_and_its_lease() {
    for ready in [false, true] {
        for live in [false, true] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            let main = app.viewer_context_main();
            let hold = (!ready).then(WorkerHold::new);
            assert!(start(&mut app, &ctx, 1));
            let key = if let Some(hold) = &hold {
                hold.entered();
                pending_key(&app, 1)
            } else {
                wait_ready(&mut app, 1)
            };
            let cancel = app.final_effect_pending[&key].cancel.clone();
            let reservation = reservation_ptr(&app.final_effect_pending[&key]);
            let before = app.final_prepare_cpu.snapshot();
            let physical = app.tmp.path().join("fork-physical");
            let fork = if live {
                app.bind_window(main, 94_103).unwrap();
                app.fork_mounted_live_media_context(94_103)
            } else {
                app.fork_materialized_still_context(&physical, 0)
            };
            assert_ne!(fork, main);
            assert_eq!(app.final_prepare_cpu.snapshot(), before);
            assert!(Arc::ptr_eq(&app.final_effect_pending[&key].cancel, &cancel));
            assert_eq!(
                reservation_ptr(&app.final_effect_pending[&key]),
                reservation
            );
            app.with_viewer_context(fork, |owner| {
                assert!(
                    owner.final_effect_pending.is_empty(),
                    "fork owns no source receiver/cancel/ready lease"
                );
                assert!(owner.final_composite_cache.is_empty());
            })
            .unwrap();
            app.retire_context(fork, "d3-2-fork-test", |_| ()).unwrap();
            assert!(!cancel.load(Ordering::Relaxed));
            assert_eq!(app.final_prepare_cpu.snapshot(), before);
            if let Some(hold) = &hold {
                hold.release();
            }
            wait_ready(&mut app, 1);
            app.cancel_final_effects_for_idx(1);
            assert_eq!(app.final_prepare_cpu.snapshot().bytes, 0);
        }
    }
}

#[test]
fn d3_2_promote_transfers_same_pending_lease_and_sibling_mutations_are_isolated() {
    for ready in [false, true] {
        for mutation in ["close", "book", "adjustment"] {
            let ctx = egui::Context::default();
            let mut app = app(&ctx);
            let main_id = app.ensure_final_composite_texture(&ctx, 0).unwrap().id();
            let original = app.viewer_context_main();
            let generation = app.items_generation;
            let edit = app.current_edit_result_key(1);
            let hold = (!ready).then(WorkerHold::new);
            assert!(start(&mut app, &ctx, 1));
            let key = if let Some(hold) = &hold {
                hold.entered();
                pending_key(&app, 1)
            } else {
                wait_ready(&mut app, 1)
            };
            let cancel = app.final_effect_pending[&key].cancel.clone();
            let reservation = reservation_ptr(&app.final_effect_pending[&key]);
            let before = app.final_prepare_cpu.snapshot();
            assert_eq!(app.stash_mounted_and_start_fresh("d3-2-promote"), original);
            assert_ne!(app.viewer_context_main(), original);
            assert!(app.final_effect_pending.is_empty());
            assert_eq!(app.final_prepare_cpu.snapshot(), before);
            seed_owner(&mut app, &ctx, 72);
            match mutation {
                "close" => app.close_fullscreen(),
                "book" => app.invalidate_idx_state_and_queues(),
                "adjustment" => app.bump_input_generation(1),
                _ => unreachable!(),
            }
            app.with_viewer_context(original, |owner| {
                assert_eq!(owner.projected_viewer_context_id(), original);
                assert_eq!(owner.items_generation, generation);
                assert_eq!(owner.current_edit_result_key(1), edit);
                assert_eq!(
                    owner
                        .final_composite_cache
                        .iter()
                        .find(|(key, _)| key.edit_key.idx == 0)
                        .unwrap()
                        .1
                        .texture
                        .id(),
                    main_id
                );
                let pending = &owner.final_effect_pending[&key];
                assert!(Arc::ptr_eq(&pending.cancel, &cancel));
                assert_eq!(reservation_ptr(pending), reservation);
                assert!(!pending.cancel.load(Ordering::Relaxed));
                assert_eq!(pending.origin.unit().unwrap().context, original);
                assert_eq!(owner.final_effect_pending.len(), 1);
                assert!(matches!(pending.state, FinalEffectState::CpuReady(_)) == ready);
            })
            .unwrap();
            assert_eq!(app.final_prepare_cpu.snapshot(), before);
            if let Some(hold) = &hold {
                hold.release();
            }
            app.with_viewer_context(original, |owner| {
                wait_ready(owner, 1);
                begin_registration_frame(owner, 102);
                owner.service_final_prepare_before_lookup(&ctx);
                assert!(owner.final_effect_pending.contains_key(&key));
                assert!(owner.ensure_final_composite_texture(&ctx, 1).is_some());
                assert!(owner.exact_complete_final_composite_texture(1).is_some());
                assert!(owner.final_effect_pending.is_empty());
            })
            .unwrap();
            assert_eq!(app.final_prepare_cpu.snapshot().bytes, 0);
            assert!(app.final_effect_pending.is_empty());
        }
    }
}

#[test]
fn d3_2_active_viewer_production_update_restarts_blocked_sibling_on_release_repaint() {
    let ctx = egui::Context::default();
    install_presentation(&ctx);
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    let mut app = app(&ctx);
    let main_hold = WorkerHold::new();
    assert!(start(&mut app, &ctx, 1));
    main_hold.entered();
    let main_key = pending_key(&app, 1);
    let id = active_owner(&mut app, &ctx, 94_104);
    begin_registration_frame(&mut app, 103);
    frame(&ctx, |ui, _| {
        assert!(app.update_active_viewer_context(ui, None).updated);
    });
    app.with_active_viewer_context(|owner| {
        assert!(
            owner.final_effect_pending.is_empty(),
            "B cannot start while A owns the global permit"
        );
        assert!(owner.exact_complete_final_composite_texture(1).is_none());
    })
    .unwrap();
    assert!(app.final_effect_pending.contains_key(&main_key));
    app.cancel_final_effects_for_idx(1);
    assert!(!app.final_effect_pending.contains_key(&main_key));
    assert_eq!(
        app.final_prepare_cpu.snapshot().running,
        1,
        "removing A does not release its real permit"
    );

    // Settle egui repaint coalescing, without invoking B's service, sending a
    // key, or running periodic producer work while A remains stopped.
    for _ in 0..3 {
        ctx.run_pass(Default::default(), |_| {})
            .drop_without_applying_deltas();
    }
    let (wake_tx, wake_rx) = mpsc::channel();
    ctx.set_request_repaint_callback(move |event| {
        let _ = wake_tx.send(event.viewport_id);
    });
    main_hold.release();
    let event = wake_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("actual A completion must wake B's existing service");
    assert_eq!(
        event,
        egui::ViewportId::ROOT,
        "ROOT repaint drives the active detached owner service"
    );
    wait_idle(&app);

    let hold = WorkerHold::new();
    // This call is the reaction to that release event; no additional input or
    // private spawn helper is used to make B start.
    begin_registration_frame(&mut app, 104);
    frame(&ctx, |ui, _| {
        assert!(app.update_active_viewer_context(ui, None).updated);
    });
    hold.entered(); // Only the actual mounted production work boundary starts this job.
    let key = app.with_active_viewer_context(|owner| {
        let key = pending_key(owner, 1);
        assert!(matches!(owner.final_effect_pending[&key].origin, FinalEffectOrigin::Speculative(ref unit) if unit.context == id));
        assert_eq!(owner.final_effect_pending.len(), 1);
        assert!(!owner.final_composite_cache.contains_key(&key));
        key
    }).unwrap();
    assert!(app.final_effect_pending.is_empty());
    assert_eq!(app.final_prepare_cpu.snapshot().running, 1);
    hold.release();
    app.with_active_viewer_context(|owner| {
        wait_ready(owner, 1);
    })
    .unwrap();
    begin_registration_frame(&mut app, 105);
    frame(&ctx, |ui, _| {
        assert!(app.update_active_viewer_context(ui, None).updated);
    });
    app.finalize_speculative_gpu_output(&ctx, 105, 1);
    app.with_active_viewer_context(|owner| {
        assert!(owner.final_composite_cache.contains_key(&key));
        assert!(owner.final_effect_pending.is_empty());
        assert!(owner.exact_complete_final_composite_texture(1).is_some());
    })
    .unwrap();
    assert!(app.final_effect_pending.is_empty());
    assert_eq!(app.final_prepare_cpu.snapshot().bytes, 0);
}

#[test]
fn d3_5_real_parked_and_parked_live_resume_adopt_cold_valid_ready_demand() {
    for live in [false, true] {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let mut app = app(&ctx);
        let window = if live { 95_512 } else { 95_511 };
        let id = active_owner(&mut app, &ctx, window);
        let media_path = PathBuf::from("C:/d3-lifecycle/parked-media.mp4");
        let (key, cancel, reservation) = app
            .with_active_viewer_context(|owner| {
                if live {
                    // A retained media player makes this a real ParkedLive bundle;
                    // its shown page and the pending next unit remain still pages.
                    owner.items[3] = GridItem::Video(media_path.clone());
                    owner.viewer_navigation_caches.invalidate();
                    owner.spread_display_units_cache = Default::default();
                    owner.fs_cache.insert(
                        3,
                        FsCacheEntry::Video {
                            player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                                media_path.clone(),
                                3.0,
                            )),
                            load_seq: 1,
                        },
                    );
                    frame(&ctx, |ui, ctx| {
                        draw_current_without_sources(owner, ui, ctx);
                    });
                    assert!(owner.page_turn_current_unit_presented());
                }
                owner.prefetch_next_final_unit(&ctx, 0);
                let key = wait_ready(owner, 1);
                let cancel = owner.final_effect_pending[&key].cancel.clone();
                let reservation = reservation_ptr(&owner.final_effect_pending[&key]);
                owner.forget_final_demand_topologies_for_test();
                (key, cancel, reservation)
            })
            .unwrap();
        assert!(app.pause_current_active_viewer_context(&ctx));
        assert!(app.active_viewer_context_id().is_none());
        assert_eq!(app.viewer_context_residence(id), ContextResidence::AtRest);
        if live {
            app.with_viewer_context(id, |owner| {
                owner.fs_cache.insert(
                    3,
                    FsCacheEntry::Video {
                        player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                            media_path.clone(),
                            3.0,
                        )),
                        load_seq: 1,
                    },
                );
            })
            .unwrap();
            app.transition_detached_window_state(
                window,
                DetachedWindowState::ParkedLive,
                "d3-5-test",
            );
        }
        let expected = if live {
            DetachedWindowState::ParkedLive
        } else {
            DetachedWindowState::Parked
        };
        assert_eq!(app.detached_window_state(window), Some(expected));
        let budget = app.final_prepare_cpu.snapshot();
        for _ in 0..2 {
            app.with_viewer_context(id, |owner| {
                assert!(
                    !owner.has_final_demand_topologies_for_test(),
                    "mount/park never prepares metadata or polls the receiver"
                );
                assert!(owner.final_effect_pending.contains_key(&key));
                assert_eq!(
                    reservation_ptr(&owner.final_effect_pending[&key]),
                    reservation
                );
            })
            .unwrap();
        }
        assert_eq!(app.final_prepare_cpu.snapshot(), budget);
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(app.activate_detached_image_window_snapshot(&ctx, window));
        app.with_active_viewer_context(|owner| {
            assert!(
                owner.has_final_demand_topologies_for_test(),
                "the real resume adoption performs one cold pure derivation"
            );
            assert!(
                owner.final_effect_pending.contains_key(&key),
                "valid demand must not be mistaken for obsolete before Resuming"
            );
            assert_eq!(
                reservation_ptr(&owner.final_effect_pending[&key]),
                reservation
            );
            assert!(!cancel.load(Ordering::Relaxed));
            assert!(owner.ensure_final_composite_texture(&ctx, 1).is_some());
            assert!(owner.final_composite_cache.contains_key(&key));
            assert!(!owner.final_effect_pending.contains_key(&key));
        })
        .unwrap();
        assert!(
            app.final_effect_pending.is_empty(),
            "the main sibling receives no result"
        );
    }
}

#[test]
fn d3_5_real_computing_receipts_and_keep_reuse_warm_demand_without_restarting_work() {
    let ctx = egui::Context::default();
    install_presentation(&ctx);
    let mut app = app(&ctx);
    frame(&ctx, |ui, ctx| {
        draw_current_without_sources(&mut app, ui, ctx);
    });
    let hold = WorkerHold::new();
    app.prefetch_next_final_unit(&ctx, 0);
    hold.entered();
    let key = pending_key(&app, 1);
    let cancel = app.final_effect_pending[&key].cancel.clone();
    let reservation = reservation_ptr(&app.final_effect_pending[&key]);
    let budget = app.final_prepare_cpu.snapshot();
    crate::ui_fullscreen::reset_native_topology_work_counts_for_test();
    crate::ui_fullscreen::reset_nav_indices_build_count_for_test();
    for _ in 0..100 {
        app.prefetch_next_final_unit(&ctx, 0);
        assert!(app.final_demand_keep_for_test(0).unwrap().contains(&1));
        app.poll_final_effects(&ctx);
        assert!(matches!(
            app.final_effect_pending[&key].state,
            FinalEffectState::Computing(_)
        ));
        assert!(Arc::ptr_eq(&cancel, &app.final_effect_pending[&key].cancel));
        assert_eq!(
            reservation_ptr(&app.final_effect_pending[&key]),
            reservation
        );
    }
    assert_eq!(
        crate::ui_fullscreen::native_topology_work_counts_for_test(),
        [0; 5]
    );
    assert_eq!(crate::ui_fullscreen::nav_indices_build_count_for_test(), 0);
    assert_eq!(app.final_prepare_cpu.snapshot(), budget);
    hold.release();
    wait_ready(&mut app, 1);
}

fn parked_previous(
    app: &mut App,
    ctx: &egui::Context,
    window: u64,
    receive: bool,
) -> (ViewerContextId, FinalCompositeKey, String) {
    let id = active_owner(app, ctx, window);
    let key = app
        .with_active_viewer_context(|owner| {
            owner.fullscreen_idx = Some(2);
            let _texture_170 = owner.ensure_final_composite_texture(ctx, 2).unwrap();
            frame(ctx, |ui, ctx| draw_current_without_sources(owner, ui, ctx));
            let _ = owner.page_turn_prefetch_targets(2, 2, 2);
            owner.prepare_final_demand_topologies();
            assert!(start(owner, ctx, 1));
            if receive {
                wait_ready(owner, 1)
            } else {
                wait_idle(owner);
                pending_key(owner, 1)
            }
        })
        .unwrap();
    assert!(app.pause_current_active_viewer_context(ctx));
    let fingerprint = app
        .with_viewer_context_state(id, |owner| owner.page_turn_gpu_fingerprint_for_test())
        .unwrap();
    (id, key, fingerprint)
}

#[test]
fn back_next_pressure_reclaims_two_parked_ready_channel_and_mixed_without_resume() {
    for received in [[true, true], [false, false], [true, false]] {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let mut app = app(&ctx);
        let a = parked_previous(&mut app, &ctx, 94120, received[0]);
        let b = parked_previous(&mut app, &ctx, 94121, received[1]);
        let legacy = [a.0, b.0].map(|id| {
            let (key, cancel) = app
                .with_viewer_context_state(id, |owner| {
                    let key = crate::app::final_prepare_tests::queued_final(owner, 3);
                    let pending = owner.final_effect_pending.get_mut(&key).unwrap();
                    pending.origin = FinalEffectOrigin::LegacyPrefetch;
                    (key, pending.cancel.clone())
                })
                .unwrap();
            (id, key, cancel)
        });
        assert_eq!(app.final_prepare_cpu.snapshot().units, 2);
        // Main C has never visited the Previous results, and needs actual Next.
        frame(&ctx, |ui, ctx| {
            draw_current_without_sources(&mut app, ui, ctx)
        });
        let mounted = app.projected_viewer_context_id();
        app.prefetch_next_final_unit(&ctx, 0);
        assert_eq!(app.projected_viewer_context_id(), mounted);
        assert!(
            app.final_effect_pending
                .keys()
                .any(|key| key.edit_key.idx == 1)
        );
        wait_ready(&mut app, 1);
        assert_eq!(app.final_prepare_cpu.snapshot().units, 1);
        for (id, key, fingerprint) in [a, b] {
            app.with_viewer_context_state(id, |owner| {
                assert!(!owner.final_effect_pending.contains_key(&key));
                assert!(!owner.final_composite_cache.contains_key(&key));
                assert_eq!(owner.page_turn_gpu_fingerprint_for_test(), fingerprint);
            })
            .unwrap();
        }
        for (id, key, cancel) in legacy {
            app.with_viewer_context_state(id, |owner| {
                assert!(matches!(
                    owner.final_effect_pending[&key].state,
                    FinalEffectState::Computing(FinalEffectReceiver::Legacy(_))
                ));
            })
            .unwrap();
            assert!(!cancel.load(Ordering::Relaxed));
        }
        assert_eq!(
            app.detached_window_state(94120),
            Some(DetachedWindowState::Parked)
        );
        assert_eq!(
            app.detached_window_state(94121),
            Some(DetachedWindowState::Parked)
        );
    }
}

#[test]
fn back_pressure_protects_parked_current_next_display_and_real_computing() {
    let ctx = egui::Context::default();
    install_presentation(&ctx);
    let mut app = app(&ctx);
    let (id, key, _) = parked_previous(&mut app, &ctx, 94122, false);
    let units = app.final_prepare_cpu.reserved_units_for_test();
    // Unknown demand is never inferred to be a low-priority Previous.
    app.with_viewer_context_state(id, |owner| owner.fullscreen_idx = None)
        .unwrap();
    let requester = unit(&app, 1);
    app.reclaim_previous_final_results(&units, &requester);
    app.with_viewer_context_state(id, |owner| {
        assert!(owner.final_effect_pending.contains_key(&key))
    })
    .unwrap();
    // Current/Next and explicit display promotion are protected independently.
    for current in [1, 0, 2] {
        app.with_viewer_context_state(id, |owner| {
            owner.fullscreen_idx = Some(current);
            if current == 2 {
                owner
                    .final_effect_pending
                    .get_mut(&key)
                    .unwrap()
                    .origin
                    .promote();
            }
        })
        .unwrap();
        let requester = unit(&app, 1);
        app.reclaim_previous_final_results(&units, &requester);
        app.with_viewer_context_state(id, |owner| {
            assert!(owner.final_effect_pending.contains_key(&key))
        })
        .unwrap();
    }
    app.with_viewer_context_state(id, |owner| {
        owner.final_effect_pending.remove(&key);
        owner.fullscreen_idx = Some(2);
    })
    .unwrap();
    let hold = WorkerHold::new();
    app.with_viewer_context_state(id, |owner| assert!(start(owner, &ctx, 1)))
        .unwrap();
    hold.entered();
    let before = app.final_prepare_cpu.snapshot();
    let units = app.final_prepare_cpu.reserved_units_for_test();
    let requester = unit(&app, 1);
    app.reclaim_previous_final_results(&units, &requester);
    assert_eq!(app.final_prepare_cpu.snapshot(), before);
    assert_eq!(before.running, 1);
    hold.release();
    wait_idle(&app);
    let requester = unit(&app, 1);
    app.reclaim_previous_final_results(&units, &requester);
    assert_eq!(app.final_prepare_cpu.snapshot().units, 0);
}

#[test]
fn back_pair_pressure_recovers_once_per_producer_and_keeps_second_page_admission() {
    for small_second_page in [false, true] {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let mut app = app(&ctx);
        app.final_prepare_cpu = final_prepare_cpu::FinalPrepareCpuBudget::with_limits(2, 60_000);
        let (owner, protected_key, fingerprint) = parked_previous(&mut app, &ctx, 94124, true);
        let reservation = app
            .with_viewer_context_state(owner, |parked| {
                // This result is now Current, so pressure must visit but retain it.
                parked.fullscreen_idx = Some(1);
                reservation_ptr(&parked.final_effect_pending[&protected_key])
            })
            .unwrap();
        let before = app.final_prepare_cpu.snapshot();
        assert_eq!(before.bytes, 38_400);
        app.spread_mode = crate::settings::SpreadMode::RtlCover;
        if small_second_page {
            let pixels = Arc::new(egui::ColorImage::filled([40, 60], egui::Color32::WHITE));
            let tex = ctx.load_texture(
                "small-pair-second",
                pixels.clone(),
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
            );
            app.fs_cache.insert(
                2,
                FsCacheEntry::Static {
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    tex,
                    pixels,
                    source_dims: Some([40, 60]),
                    load_seq: 1,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            app.record_page_dims_for_spread(2, (40, 60));
        }
        frame(&ctx, |ui, ctx| {
            draw_current_without_sources(&mut app, ui, ctx)
        });
        app.prepare_final_demand_topologies();
        let next = app.d3_final_prepare_unit(0).unwrap();
        assert_eq!(
            next.pages.iter().map(|page| page.idx).collect::<Vec<_>>(),
            vec![1, 2]
        );
        for page in &next.pages {
            assert!(app.final_prepare_plan_from_resident(page.idx).is_some());
        }
        let mounted = app.projected_viewer_context_id();
        PRESSURE_TRACE
            .with_borrow_mut(|trace| assert!(trace.replace(PressureTrace::default()).is_none()));
        app.prefetch_next_final_unit(&ctx, 0);
        let trace = PRESSURE_TRACE.with_borrow_mut(|trace| trace.take().unwrap());
        assert_eq!(
            trace.owner_visits,
            vec![owner],
            "one recovery across both Pair pages"
        );
        assert_eq!(
            trace.admission_pages,
            vec![1, 1, 2],
            "first page retries once; second still tries ordinary admission"
        );
        assert_eq!(app.projected_viewer_context_id(), mounted);
        assert_eq!(
            app.final_effect_pending.len(),
            usize::from(small_second_page)
        );
        if small_second_page {
            wait_ready(&mut app, 2);
        } else {
            assert_eq!(app.final_prepare_cpu.snapshot(), before);
        }
        app.with_viewer_context_state(owner, |parked| {
            assert_eq!(
                reservation_ptr(&parked.final_effect_pending[&protected_key]),
                reservation
            );
            assert_eq!(parked.page_turn_gpu_fingerprint_for_test(), fingerprint);
        })
        .unwrap();
    }
}

#[test]
fn back_real_next_bytes_pressure_reclaims_parked_result_but_oversize_does_not() {
    for oversized in [false, true] {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let mut app = app(&ctx);
        app.final_prepare_cpu = final_prepare_cpu::FinalPrepareCpuBudget::with_limits(2, 60_000);
        let (owner, key, _) = parked_previous(&mut app, &ctx, 94123, false);
        assert_eq!(app.final_prepare_cpu.snapshot().units, 1);
        assert_eq!(app.final_prepare_cpu.snapshot().bytes, 38_400);
        if oversized {
            let pixels = Arc::new(egui::ColorImage::filled([128, 128], egui::Color32::WHITE));
            let tex = ctx.load_texture(
                "oversized-next",
                pixels.clone(),
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
            );
            app.fs_cache.insert(
                1,
                FsCacheEntry::Static {
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    tex,
                    pixels,
                    source_dims: Some([128, 128]),
                    load_seq: 1,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
        }
        frame(&ctx, |ui, ctx| {
            draw_current_without_sources(&mut app, ui, ctx)
        });
        app.prefetch_next_final_unit(&ctx, 0);
        assert_eq!(app.final_effect_pending.is_empty(), oversized);
        app.with_viewer_context_state(owner, |owner| {
            assert_eq!(owner.final_effect_pending.contains_key(&key), oversized);
        })
        .unwrap();
        if !oversized {
            wait_ready(&mut app, 1);
        }
        assert_eq!(app.final_prepare_cpu.snapshot().units, 1);
    }
}

#[test]
fn back_pressure_protects_previous_unit_material_shared_with_current_cover() {
    let ctx = egui::Context::default();
    install_presentation(&ctx);
    let mut app = app(&ctx);
    app.items.truncate(2);
    app.visible_indices = vec![0, 1];
    app.details_order = app.visible_indices.clone();
    app.spread_mode = crate::settings::SpreadMode::RtlCover;
    app.settings.final_cover_spread_enabled = true;
    app.current_folder = Some(PathBuf::from("C:/back-cover"));
    app.fullscreen_idx = Some(1);
    app.viewer_navigation_caches.invalidate();
    app.spread_display_units_cache = Default::default();
    app.spread_display_composition_for_anchor(1);
    app.prepare_final_demand_topologies();
    let mut params = app.effective_params(0).clone();
    params.brightness = 15.0;
    app.adjustment_page_params.insert(0, params);
    let previous = app
        .d3_final_prepare_unit_at(1, FinalUnitPosition::Previous)
        .unwrap();
    assert_eq!(previous.pages.len(), 1);
    assert_eq!(previous.pages[0].idx, 0);
    let (key, pixels, size, plan, ai_applied) = app.final_prepare_plan_from_resident(0).unwrap();
    assert!(app.spawn_prepared_final_job(
        &ctx,
        key,
        pixels,
        size,
        plan,
        ai_applied,
        previous.clone(),
        &mut false
    ));
    wait_ready(&mut app, 0);
    assert_eq!(
        app.final_prepare_unit_position(&previous),
        Some(FinalUnitPosition::Previous)
    );
    assert_eq!(
        app.final_prepare_key_position(key),
        Some(FinalUnitPosition::Current)
    );
    let budget = app.final_prepare_cpu.snapshot();
    let reservation = reservation_ptr(&app.final_effect_pending[&key]);
    let units = app.final_prepare_cpu.reserved_units_for_test();
    app.reclaim_previous_final_results(&units, &previous);
    assert_eq!(app.final_prepare_cpu.snapshot(), budget);
    assert_eq!(
        reservation_ptr(&app.final_effect_pending[&key]),
        reservation
    );
}

#[test]
fn back_root_next_pending_cancels_previous_computing_without_releasing_real_permit() {
    for unknown in [false, true] {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let mut app = app(&ctx);
        app.fullscreen_idx = Some(2);
        app.settings.still_seek_strip_visible = false;
        app.settings.fullscreen_fit_mode = crate::settings::FullscreenFitMode::Page;
        app.settings.margin_fit_enabled = false;
        app.view_trim_book_preference = crate::view_trim::ViewTrimBookPreference::None;
        for idx in 0..4 {
            app.rotation_cache
                .insert(idx, crate::rotation_db::Rotation::None);
        }
        let _texture_171 = app.ensure_final_composite_texture(&ctx, 2).unwrap();
        frame(&ctx, |ui, ctx| {
            draw_current_without_sources(&mut app, ui, ctx)
        });
        app.prepare_canonical_chrome_for_test(2);
        app.prepare_final_demand_topologies();
        let hold = WorkerHold::new();
        assert!(start(&mut app, &ctx, 1));
        hold.entered();
        let key = pending_key(&app, 1);
        let cancel = app.final_effect_pending[&key].cancel.clone();
        if unknown {
            app.rotation_cache.remove(&3);
        }
        begin_registration_frame(&mut app, 95100);
        frame(&ctx, |ui, _| {
            app.observe_live_paged_for_final_prepare();
            app.record_next_canonical_native_demand(ui);
        });
        app.finalize_speculative_gpu_output(&ctx, 95100, 1);
        assert_eq!(app.final_effect_pending.contains_key(&key), unknown);
        assert_eq!(cancel.load(Ordering::Relaxed), !unknown);
        assert_eq!(app.final_prepare_cpu.snapshot().running, 1);
        assert!(app.final_prepare_cpu.snapshot().bytes > 0);
        if !unknown {
            app.prefetch_next_final_unit(&ctx, 2);
            assert!(
                app.final_effect_pending.is_empty(),
                "Next cannot overlap the canceled worker"
            );
        }
        hold.release();
        wait_idle(&app);
        if !unknown {
            assert_eq!(app.final_prepare_cpu.snapshot().units, 0);
            app.prefetch_next_final_unit(&ctx, 2);
            wait_ready(&mut app, 3);
        } else {
            wait_ready(&mut app, 1);
        }
    }
}

#[test]
fn ai_colorize_reuse_next_pressure_reclaims_previous_and_readmits_applied() {
    crate::app::sana_colorize::with_ai_colorize_directml_available_for_test(|| {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let mut app = app(&ctx);
        app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
        app.sana_colorize_addon
            .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
        let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_test(
            crate::ai::sana_colorize::service::TicketState::Waiting,
        );
        app.install_ai_colorize_service_for_draw_test(service);
        app.final_prepare_cpu = final_prepare_cpu::FinalPrepareCpuBudget::with_limits(2, 200_000);
        let a = parked_previous(&mut app, &ctx, 94130, true);
        let b = parked_previous(&mut app, &ctx, 94131, false);
        assert_eq!(app.final_prepare_cpu.snapshot().units, 2);
        assert_eq!(app.final_prepare_cpu.snapshot().running, 0);
        app.reconcile_sana_colorize_service(&ctx);
        let mut old = app.effective_params(1).clone();
        old.colorize.method = crate::colorize::ColorizeMethod::Ai;
        old.colorize.mode = crate::colorize::ColorizeMode::AllImages;
        old.colorize.ai_mix = 100;
        app.adjustment_page_params.insert(1, old.clone());
        let result = Arc::new(crate::ai::sana_colorize::AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![220, 110, 50],
        });
        let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::RED));
        let texture = ctx.load_texture(
            "pressure-reuse-old-color",
            pixels.clone(),
            DISPLAY_IMAGE_TEXTURE_OPTIONS,
        );
        app.bind_display_texture_identity(&texture, app.item_id(1));
        let old_key =
            app.final_composite_key_for_pixels(app.current_edit_result_key(1), [80, 120], &old);
        let mut entry = FinalCompositeEntry::raster(
            None,
            [80, 120],
            pixels,
            texture,
            DISPLAY_IMAGE_TEXTURE_OPTIONS,
            true,
        );
        entry.ai_colorize_conditions =
            crate::app::sana_colorize::AiColorizeConditions::from_params(&old);
        entry.ai_colorize = crate::app::sana_colorize::EntryAiColorize::Applied(result.clone());
        app.final_composite_cache.insert(old_key, entry);
        let mut new = old.clone();
        new.colorize.ai_mix = 60;
        app.adjustment_page_params.insert(1, new.clone());
        app.clear_caches_for_param_change(1, &old, &new);
        frame(&ctx, |ui, ctx| {
            draw_current_without_sources(&mut app, ui, ctx)
        });
        app.prepare_final_demand_topologies();
        let next = app.d3_final_prepare_unit(0).unwrap();
        assert_eq!(
            next.pages.iter().map(|page| page.idx).collect::<Vec<_>>(),
            vec![1]
        );
        let (key, source, _, _, _) = app.final_prepare_plan_from_resident(1).unwrap();
        assert_ne!(key, old_key);
        assert!(app.passthrough_ai_colorize_result(1).is_some());
        // If binding regresses to Finish, the retry branch's base_ptr check
        // below necessarily rejects it: only the old params' Applied exists.
        assert!(!app.ai_colorize_finish_matches(
            key,
            &crate::app::sana_colorize::FinishTag { base_ptr: source }
        ));
        let mounted = app.projected_viewer_context_id();
        PRESSURE_TRACE
            .with_borrow_mut(|trace| assert!(trace.replace(PressureTrace::default()).is_none()));
        app.prefetch_next_final_unit(&ctx, 0);
        let trace = PRESSURE_TRACE.with_borrow_mut(|trace| trace.take().unwrap());
        assert_eq!(
            trace.admission_pages,
            vec![1, 1],
            "reservation denial followed by actual readmission"
        );
        assert_eq!(trace.owner_visits.len(), 2);
        assert!(trace.owner_visits.contains(&a.0));
        assert!(trace.owner_visits.contains(&b.0));
        assert_eq!(app.projected_viewer_context_id(), mounted);
        assert_eq!(wait_ready(&mut app, 1), key);
        let FinalEffectState::CpuReady(FinalEffectReady::Prepared(ready)) =
            &app.final_effect_pending[&key].state
        else {
            panic!("Next must complete through its prepared result owner");
        };
        let crate::final_composite::AiColorizeOutcome::Applied(actual) = &ready.ai_colorize else {
            panic!("reclaimed Next must apply the retained inference result");
        };
        assert!(Arc::ptr_eq(actual, &result));
        assert!(
            ready
                .pixels
                .pixels()
                .iter()
                .any(|pixel| pixel.r() != pixel.g())
        );
        assert_eq!(app.final_prepare_cpu.snapshot().units, 1);
        for (id, previous, fingerprint) in [a, b] {
            app.with_viewer_context_state(id, |owner| {
                assert!(!owner.final_effect_pending.contains_key(&previous));
                assert!(!owner.final_composite_cache.contains_key(&previous));
                assert_eq!(owner.page_turn_gpu_fingerprint_for_test(), fingerprint);
            })
            .unwrap();
        }
        begin_registration_frame(&mut app, 201);
        assert!(app.ensure_final_composite_texture(&ctx, 1).is_some());
        assert!(matches!(&app.final_composite_cache[&key].ai_colorize,
            crate::app::sana_colorize::EntryAiColorize::Applied(actual) if Arc::ptr_eq(actual, &result)));
    });
}
