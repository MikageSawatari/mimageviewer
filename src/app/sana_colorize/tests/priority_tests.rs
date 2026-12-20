//! Subscription ownership crosses the App/worker boundary without changing identity.
use super::*;
use crate::ai::sana_colorize::service::{SubscriptionPriority, gated_service_for_test};

fn pending_priority(app: &App, key: FinalCompositeKey) -> &SubscriptionPriority {
    app.final_effect_pending[&key]
        .ai_colorize_priority
        .as_ref()
        .expect("the final job owns its Sana subscription before an entry exists")
}

fn entry_ticket(app: &App, key: FinalCompositeKey) -> &AiColorizeTicket {
    let EntryAiColorize::Pending { ticket, .. } = &app.final_composite_cache[&key].ai_colorize
    else {
        panic!("entry must retain its Sana subscription");
    };
    ticket
}

fn display_started_at(app: &App, key: FinalCompositeKey) -> Option<Instant> {
    let EntryAiColorize::Pending {
        display_requested_at,
        ..
    } = &app.final_composite_cache[&key].ai_colorize
    else {
        panic!("entry must retain its display interval");
    };
    display_requested_at.get()
}

fn set_display(app: &mut App, idx: usize, now: Instant) {
    app.fullscreen_idx = Some(idx);
    app.prepare_final_demand_topologies();
    app.reconcile_ai_colorize_priorities_at(now);
}

#[test]
fn ai_colorize_spread_reading_rank_survives_job_creation_and_prefetch_promotion() {
    use crate::ai::sana_colorize::key::AiColorizeKey;
    use crate::settings::SpreadMode;

    for mode in [SpreadMode::Rtl, SpreadMode::Ltr] {
        for prefetched in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, previous, _) = fixture(&ctx, TicketState::Waiting);
            let (service, entered, resume) = gated_service_for_test();
            service.set_admission(previous.admission());
            app.sana_colorize.service.take();
            assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
            app.spread_mode = mode;
            app.settings.page_turn_animation_enabled = false;
            let params = app.settings.global_preset.clone();
            app.adjustment_page_params.insert(1, params);

            // Keep the real service occupied until both pages have subscribed.
            let input = Arc::new(SanaInput {
                kind: crate::ai::sana_colorize::input::AiColorizeInputKind::Sana,
                w: 32,
                h: 32,
                luma: vec![231; 32 * 32],
                digest: [231; 32],
            });
            let running_key = AiColorizeKey::new(
                &input,
                Default::default(),
                crate::sana_colorize_addon::MODEL_ID,
            );
            let running = service.submit(
                running_key,
                input,
                Default::default(),
                Priority::Background,
                None,
            );
            entered
                .recv_timeout(Duration::from_secs(10))
                .expect("running gate");
            app.fullscreen_idx = Some(if prefetched { 2 } else { 0 });
            app.prepare_final_demand_topologies();
            let anchor = app.fullscreen_idx.unwrap();
            app.spread_display_composition_for_anchor(anchor);
            app.commit_ai_colorize_display_unit_for_pages(if prefetched {
                &[2, 3]
            } else {
                &[0, 1]
            });
            if !prefetched {
                assert_eq!(app.ai_colorize_display_unit_pages(), vec![0, 1]);
            }
            let mut pages = Vec::new();
            // Always publish the later page first, opposite to the expected
            // service order, including the real job-creation path.
            for idx in [1, 0] {
                let (key, source, size, plan, stages) =
                    app.final_prepare_plan_from_resident(idx).unwrap();
                let AiColorizeStage::Run { tags, .. } = &plan.ai_colorize else {
                    panic!("Sana enabled");
                };
                let sana_key = AiColorizeKey::new(
                    &SanaInput::from_edit_result(&source),
                    *tags,
                    crate::sana_colorize_addon::MODEL_ID,
                );
                assert!(
                    app.spawn_final_effect_job(&ctx, key, source, size, plan, true, false, stages)
                );
                let owner = pending_priority(&app, key).clone();
                receive_finish(&mut app, key);
                let FinalEffectState::CpuReady(FinalEffectReady::Legacy(
                    FinalCompositeResult::Ready {
                        ai_colorize: AiColorizeOutcome::Pending { ticket, .. },
                        ..
                    },
                )) = &app.final_effect_pending[&key].state
                else {
                    panic!("real producer must return a live subscription");
                };
                pages.push((idx, owner, ticket.clone(), sana_key));
            }
            if prefetched {
                assert!(
                    pages
                        .iter()
                        .all(|(_, owner, _, _)| owner.get() == Priority::Background)
                );
                app.poll_final_effects(&ctx);
                app.fullscreen_idx = Some(0);
                app.prepare_final_demand_topologies();
                app.spread_display_composition_for_anchor(0);
                assert_eq!(app.ai_colorize_display_unit_pages(), vec![0, 1]);
                app.take_ai_colorize_priority_full_scans_for_test();
                app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
                assert_eq!(app.take_ai_colorize_priority_full_scans_for_test(), 1);
            }
            pages.sort_by_key(|(idx, _, _, _)| *idx);
            let first = pages[0].1.display_priority().unwrap();
            let second = pages[1].1.display_priority().unwrap();
            assert_eq!(
                first.generation, second.generation,
                "mode={mode:?}, prefetched={prefetched}"
            );
            assert_eq!((first.rank, second.rank), (0, 1));
            // An overlapping unit and return must refresh both subscriptions,
            // including the page that never stopped being Display.
            app.commit_ai_colorize_display_unit_for_pages(&[1, 2]);
            app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
            let returned_first = pages[0].1.display_priority().unwrap();
            let returned_second = pages[1].1.display_priority().unwrap();
            assert!(returned_first.generation > first.generation);
            assert_eq!(returned_first.generation, returned_second.generation);
            assert_eq!((returned_first.rank, returned_second.rank), (0, 1));
            // Reuse/another frame keeps the exact scheduling values.
            app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
            assert_eq!(pages[0].1.display_priority(), Some(returned_first));
            assert_eq!(pages[1].1.display_priority(), Some(returned_second));
            resume.send(()).unwrap();
            assert!(matches!(
                running.wait_blocking(&AtomicBool::new(false)),
                Ok(TicketState::Ready(_))
            ));
            for (_, _, ticket, sana_key) in &pages {
                entered
                    .recv_timeout(Duration::from_secs(10))
                    .expect("page gate");
                assert_eq!(service.active_key_for_test(), Some(*sana_key));
                resume.send(()).unwrap();
                assert!(matches!(
                    ticket.wait_blocking(&AtomicBool::new(false)),
                    Ok(TicketState::Ready(_))
                ));
            }
        }
    }
}

#[test]
fn ai_colorize_pending_adoption_keeps_gated_pick_order_identical_with_perf_on_or_off() {
    use crate::ai::sana_colorize::key::AiColorizeKey;

    let mut orders = Vec::new();
    for enabled in [false, true] {
        orders.push(crate::perf::with_enabled_for_test(enabled, || {
            let ctx = egui::Context::default();
            let (mut app, previous_service, _unused_ticket) = fixture(&ctx, TicketState::Waiting);
            let (service, entered, resume) = gated_service_for_test();
            service.set_admission(previous_service.admission());
            app.sana_colorize.service.take();
            assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
            app.spread_mode = crate::settings::SpreadMode::Single;
            app.settings.page_turn_animation_enabled = false;
            app.fullscreen_idx = Some(0);
            let params = app.settings.global_preset.clone();
            app.adjustment_page_params.insert(1, params);
            let submit = |marker: u8, priority| {
                let input = Arc::new(SanaInput {
                    kind: crate::ai::sana_colorize::input::AiColorizeInputKind::Sana,
                    w: 32,
                    h: 32,
                    luma: vec![marker; 32 * 32],
                    digest: [marker; 32],
                });
                let key = AiColorizeKey::new(
                    &input,
                    Default::default(),
                    crate::sana_colorize_addon::MODEL_ID,
                );
                let ticket = service.submit(key, input, Default::default(), priority, None);
                (key, ticket)
            };
            let (running_key, running) = submit(200, Priority::Background);
            entered
                .recv_timeout(Duration::from_secs(10))
                .expect("running inference gated");

            // A real prefetch worker returns its live ticket, still unadopted.
            let (key, source, size, plan, stages) =
                app.final_prepare_plan_from_resident(1).unwrap();
            assert!(app.spawn_final_effect_job(&ctx, key, source, size, plan, true, true, stages));
            let owner = pending_priority(&app, key).clone();
            receive_finish(&mut app, key);
            assert_eq!(owner.get(), Priority::Background);
            let (competitor_key, competitor) = submit(201, Priority::Display);

            // Move the logical display before its lookup/full priority sync.
            // Poll adopts Pending pixels; diagnostics must not promote them.
            app.fullscreen_idx = Some(1);
            app.poll_final_effects(&ctx);
            assert!(!app.final_effect_pending.contains_key(&key));
            assert!(entry_ticket(&app, key).priority().ptr_eq(&owner));
            assert_eq!(
                owner.get(),
                Priority::Background,
                "perf={enabled} changed priority during Pending adoption"
            );
            let waiting = entry_ticket(&app, key).clone();

            resume.send(()).unwrap();
            assert!(matches!(
                running.wait_blocking(&AtomicBool::new(false)),
                Ok(TicketState::Ready(_))
            ));
            entered
                .recv_timeout(Duration::from_secs(10))
                .expect("next inference gated");
            let first = service.active_key_for_test().unwrap();
            assert_eq!(
                first, competitor_key,
                "existing Display request must win, perf={enabled}"
            );
            resume.send(()).unwrap();
            assert!(matches!(
                competitor.wait_blocking(&AtomicBool::new(false)),
                Ok(TicketState::Ready(_))
            ));
            entered
                .recv_timeout(Duration::from_secs(10))
                .expect("background inference gated");
            let second = service.active_key_for_test().unwrap();
            assert_ne!(second, running_key);
            assert_ne!(second, competitor_key);
            resume.send(()).unwrap();
            assert!(matches!(
                waiting.wait_blocking(&AtomicBool::new(false)),
                Ok(TicketState::Ready(_))
            ));
            vec![first, second]
        }));
    }
    assert_eq!(orders[0], orders[1]);
}

#[test]
fn ai_colorize_completion_metrics_discard_offscreen_interval_without_mutating_priority() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Ready(result()));
    app.spread_mode = crate::settings::SpreadMode::Single;
    let (key, _, _) = install_pending(&mut app, &ctx, ticket, true, 120);
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    app.promote_ai_colorize_for_display(key);
    assert!(
        display_started_at(&app, key).is_some(),
        "display wait started"
    );
    app.fullscreen_idx = Some(1);
    let mut events = Vec::new();
    app.ai_colorize_completion_events_at(key, Instant::now(), |kind, _| {
        events.push(kind.to_owned())
    });
    assert_eq!(events, vec!["ready_to_finish"]);
    assert_eq!(display_started_at(&app, key), None);
    assert_eq!(entry_ticket(&app, key).priority().get(), Priority::Display);
}

#[test]
fn ai_colorize_pending_without_entry_demotes_before_next_display() {
    let ctx = egui::Context::default();
    let (mut app, service, _ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let old = crate::app::final_prepare_tests::queued_final(&mut app, 0);
    let next = crate::app::final_prepare_tests::queued_final(&mut app, 1);
    let old_owner = service.priority_owner(Priority::Display);
    let next_owner = service.priority_owner(Priority::Background);
    app.final_effect_pending
        .get_mut(&old)
        .unwrap()
        .ai_colorize_priority = Some(old_owner.clone());
    app.final_effect_pending
        .get_mut(&next)
        .unwrap()
        .ai_colorize_priority = Some(next_owner.clone());
    let now = Instant::now();
    set_display(&mut app, 0, now);
    assert!(app.final_composite_cache.is_empty());
    assert_eq!(old_owner.get(), Priority::Display);
    assert_eq!(next_owner.get(), Priority::Background);

    set_display(&mut app, 1, now + Duration::from_secs(1));
    assert!(app.final_composite_cache.is_empty());
    assert_eq!(old_owner.get(), Priority::Background);
    assert_eq!(next_owner.get(), Priority::Display);
    assert!(pending_priority(&app, old).ptr_eq(&old_owner));
    assert!(pending_priority(&app, next).ptr_eq(&next_owner));
    assert!(matches!(
        app.final_effect_pending[&old].origin,
        FinalEffectOrigin::LegacyDisplay
    ));
}

#[test]
fn ai_colorize_prepared_worker_submits_demoted_owner_after_display_moves() {
    let ctx = egui::Context::default();
    let (mut app, old_service, _ticket) = fixture(&ctx, TicketState::Waiting);
    let (service, entered, resume) = gated_service_for_test();
    service.set_admission(old_service.admission());
    app.sana_colorize.service.take();
    assert!(app.sana_colorize.service.set(Ok(service)).is_ok());
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    let (key, source, size, plan, ai_applied) = app.final_prepare_plan_from_resident(0).unwrap();
    let AiColorizeStage::Run {
        wait: AiColorizeWait::NonBlocking { priority, .. },
        ..
    } = &plan.ai_colorize
    else {
        panic!("resident plan must carry its subscription owner");
    };
    let priority = priority.clone();
    let unit = crate::app::final_prepare::tests::unit(&app, 0);
    let hold = crate::app::final_prepare::tests::WorkerHold::new();
    assert!(
        app.spawn_prepared_final_job(&ctx, key, source, size, plan, ai_applied, unit, &mut false,)
    );
    hold.entered();
    assert!(matches!(
        entered.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    assert!(!app.final_composite_cache.contains_key(&key));
    assert!(pending_priority(&app, key).ptr_eq(&priority));
    assert_eq!(priority.get(), Priority::Display);
    set_display(&mut app, 1, Instant::now());
    assert_eq!(priority.get(), Priority::Background);
    hold.release();
    receive_finish(&mut app, key);
    let FinalEffectState::CpuReady(FinalEffectReady::Prepared(ready)) =
        &app.final_effect_pending[&key].state
    else {
        panic!("prepared worker result must retain its subscription");
    };
    let AiColorizeOutcome::Pending { ticket, .. } = &ready.ai_colorize else {
        panic!("gated inference must still be pending");
    };
    assert!(ticket.priority().ptr_eq(&priority));
    assert_eq!(ticket.priority().get(), Priority::Background);
    entered
        .recv_timeout(Duration::from_secs(10))
        .expect("demoted subscription submitted");
    resume.send(()).unwrap();
    assert!(matches!(
        ticket.wait_blocking(&AtomicBool::new(false)),
        Ok(TicketState::Ready(_))
    ));
    crate::app::final_prepare::tests::wait_idle(&app);
}

#[test]
fn ai_colorize_priority_owner_survives_real_submit_unadopted_result_snapshot_and_adoption() {
    let ctx = egui::Context::default();
    let (mut app, old_service, _ticket) = fixture(&ctx, TicketState::Waiting);
    let (service, entered, resume) = gated_service_for_test();
    service.set_admission(old_service.admission());
    app.sana_colorize.service.take();
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    let (key, source, size, plan, ai_applied) = app.final_prepare_plan_from_resident(0).unwrap();
    let AiColorizeStage::Run {
        wait: AiColorizeWait::NonBlocking { priority, .. },
        ..
    } = &plan.ai_colorize
    else {
        panic!("resident plan must carry a Sana subscription owner");
    };
    let owner = priority.clone();
    assert!(app.spawn_final_effect_job(&ctx, key, source, size, plan, true, false, ai_applied));
    assert!(pending_priority(&app, key).ptr_eq(&owner));
    receive_finish(&mut app, key);
    entered
        .recv_timeout(Duration::from_secs(10))
        .expect("fake inference started");
    let FinalEffectState::CpuReady(FinalEffectReady::Legacy(FinalCompositeResult::Ready {
        ai_colorize: AiColorizeOutcome::Pending { ticket, base },
        ..
    })) = &app.final_effect_pending[&key].state
    else {
        panic!("worker must return its live ticket before inference completes");
    };
    let ticket = ticket.clone();
    assert!(ticket.priority().ptr_eq(&owner));
    assert!(matches!(ticket.state(), TicketState::Waiting));
    let entry: EntryAiColorize = AiColorizeOutcome::Pending {
        ticket: ticket.clone(),
        base: base.clone(),
    }
    .into();
    let snapshot = entry.snapshot();
    let AiColorizeOutcome::Pending {
        ticket: snapshot_ticket,
        ..
    } = &snapshot.outcome
    else {
        panic!("snapshot must retain the live subscription");
    };
    assert!(snapshot_ticket.priority().ptr_eq(&owner));
    let restored = EntryAiColorize::from(snapshot);
    let EntryAiColorize::Pending {
        ticket: restored_ticket,
        ..
    } = restored
    else {
        unreachable!();
    };
    assert!(restored_ticket.priority().ptr_eq(&owner));

    assert!(!app.final_composite_cache.contains_key(&key));
    set_display(&mut app, 1, Instant::now());
    assert_eq!(owner.get(), Priority::Background);
    assert_eq!(ticket.priority().get(), Priority::Background);
    app.poll_final_effects(&ctx);
    assert!(!app.final_effect_pending.contains_key(&key));
    assert!(entry_ticket(&app, key).priority().ptr_eq(&owner));
    assert_eq!(
        entry_ticket(&app, key).priority().get(),
        Priority::Background
    );
    resume.send(()).unwrap();
    assert!(matches!(
        ticket.wait_blocking(&AtomicBool::new(false)),
        Ok(TicketState::Ready(_))
    ));
}

#[test]
fn ai_colorize_cache_and_pending_share_priority_and_restart_only_current_display_interval() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let owner = ticket.priority().clone();
    let (cache_key, _, _) = install_pending(&mut app, &ctx, ticket, true, 120);
    let pending_key = crate::app::final_prepare_tests::queued_final(&mut app, 0);
    app.final_effect_pending
        .get_mut(&pending_key)
        .unwrap()
        .ai_colorize_priority = Some(owner.clone());
    let first = Instant::now();
    set_display(&mut app, 0, first);
    assert_eq!(owner.get(), Priority::Display);
    assert_eq!(display_started_at(&app, cache_key), Some(first));
    set_display(&mut app, 0, first + Duration::from_secs(1));
    assert_eq!(display_started_at(&app, cache_key), Some(first));

    set_display(&mut app, 1, first + Duration::from_secs(2));
    assert_eq!(owner.get(), Priority::Background);
    assert_eq!(
        entry_ticket(&app, cache_key).priority().get(),
        Priority::Background
    );
    assert_eq!(
        pending_priority(&app, pending_key).get(),
        Priority::Background
    );
    assert_eq!(display_started_at(&app, cache_key), None);
    let returned = first + Duration::from_secs(5);
    set_display(&mut app, 0, returned);
    assert_eq!(pending_priority(&app, pending_key).get(), Priority::Display);
    assert!(
        entry_ticket(&app, cache_key)
            .priority()
            .ptr_eq(pending_priority(&app, pending_key))
    );
    assert_eq!(display_started_at(&app, cache_key), Some(returned));
}

fn install_unit_owners(
    app: &mut App,
    ctx: &egui::Context,
    service: &SanaColorizeService,
) -> Vec<SubscriptionPriority> {
    (0..3)
        .map(|idx| {
            let ticket = crate::ai::sana_colorize::service::test_ticket_in_service_for_test(
                service,
                TicketState::Waiting,
            );
            let owner = ticket.priority().clone();
            install_pending_for_idx(app, ctx, idx, ticket, true, 90 + idx as u8 * 30);
            let pending_key = crate::app::final_prepare_tests::queued_final(app, idx);
            app.final_effect_pending
                .get_mut(&pending_key)
                .unwrap()
                .ai_colorize_priority = Some(owner.clone());
            owner
        })
        .collect()
}

#[test]
fn ai_colorize_overlapping_display_units_refresh_every_member_generation_and_rank() {
    for mode in [
        crate::settings::SpreadMode::Rtl,
        crate::settings::SpreadMode::Ltr,
    ] {
        let ctx = egui::Context::default();
        let (mut app, service, _) = fixture(&ctx, TicketState::Waiting);
        app.spread_mode = mode;
        let owners = install_unit_owners(&mut app, &ctx, &service);
        app.commit_ai_colorize_display_unit_for_pages(&[0]);
        let single = owners[0].display_priority().unwrap();
        app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
        let first = owners[0].display_priority().unwrap();
        let second = owners[1].display_priority().unwrap();
        assert!(
            first.generation > single.generation,
            "[0] -> [0,1] refreshes retained page zero"
        );
        assert_eq!(first.generation, second.generation);
        assert_eq!((first.rank, second.rank), (0, 1));
        assert!(first > second);
        app.commit_ai_colorize_display_unit_for_pages(&[1, 2]);
        let retained = owners[1].display_priority().unwrap();
        let entering = owners[2].display_priority().unwrap();
        assert!(
            retained.generation > first.generation,
            "[0,1] -> [1,2] refreshes retained page one"
        );
        assert_eq!(retained.generation, entering.generation);
        assert_eq!((retained.rank, entering.rank), (0, 1));
        assert!(retained > entering, "one must precede two");
        assert_eq!(owners[0].get(), Priority::Background);
        app.commit_ai_colorize_display_unit_for_pages(&[1, 2]);
        assert_eq!(owners[1].display_priority(), Some(retained));
        assert_eq!(owners[2].display_priority(), Some(entering));
    }
}

#[test]
fn ai_colorize_individual_lookup_never_commits_partial_or_unknown_display_unit() {
    let ctx = egui::Context::default();
    let (mut app, service, _) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Rtl;
    let owners = install_unit_owners(&mut app, &ctx, &service);
    let uncommitted = app
        .final_composite_cache
        .ai_colorize_display_unit
        .borrow()
        .generation;
    assert_eq!(
        app.sync_ai_colorize_page_priority(0, &owners[0]),
        Priority::Background
    );
    assert_eq!(
        app.final_composite_cache
            .ai_colorize_display_unit
            .borrow()
            .generation,
        uncommitted
    );
    assert_eq!(owners[0].get(), Priority::Background);
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    let prior = owners[0].display_priority().unwrap();
    // Reading an as-yet incomplete composition must not allocate its own
    // generation or promote a left page before the complete unit is known.
    assert_eq!(
        app.sync_ai_colorize_page_priority(1, &owners[1]),
        Priority::Background
    );
    assert_eq!(owners[1].get(), Priority::Background);
    assert_eq!(owners[0].display_priority(), Some(prior));
    app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
    let complete = owners[0].display_priority().unwrap();
    assert!(complete.generation > prior.generation);
    assert_eq!(
        owners[1].display_priority().unwrap().generation,
        complete.generation
    );
    assert_eq!(
        app.sync_ai_colorize_page_priority(1, &owners[1]),
        Priority::Display
    );
    assert_eq!(owners[0].display_priority(), Some(complete));
}

#[test]
fn ai_colorize_display_generation_identifies_book_and_ends_with_display_session() {
    let ctx = egui::Context::default();
    let (mut app, _, _) = fixture(&ctx, TicketState::Waiting);
    app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
    let initial = app
        .final_composite_cache
        .ai_colorize_display_unit
        .borrow()
        .generation;
    app.items_generation = app.items_generation.wrapping_add(1);
    app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
    let replaced = app
        .final_composite_cache
        .ai_colorize_display_unit
        .borrow()
        .generation;
    assert!(
        replaced > initial,
        "same indices in a different book need a new unit"
    );
    app.clear_all_final_pipeline_caches_for_session_close();
    app.fullscreen_idx = None;
    app.fullscreen_idx = Some(0);
    app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
    let reopened = app
        .final_composite_cache
        .ai_colorize_display_unit
        .borrow()
        .generation;
    assert!(
        reopened > replaced,
        "same book reopening must not reuse its ended display generation"
    );
}

#[test]
fn ai_colorize_left_first_lookup_does_not_publish_a_single_display_page() {
    use crate::ai::sana_colorize::key::AiColorizeKey;
    for mode in [
        crate::settings::SpreadMode::Rtl,
        crate::settings::SpreadMode::Ltr,
    ] {
        let ctx = egui::Context::default();
        let (mut app, previous, _) = fixture(&ctx, TicketState::Waiting);
        let (service, entered, resume) = gated_service_for_test();
        service.set_admission(previous.admission());
        app.sana_colorize.service.take();
        assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
        app.spread_mode = mode;
        app.fullscreen_idx = Some(2);
        app.commit_ai_colorize_display_unit_for_pages(&[2, 3]);
        let submit = |marker: u8, owner: SubscriptionPriority| {
            let input = Arc::new(SanaInput {
                kind: crate::ai::sana_colorize::input::AiColorizeInputKind::Sana,
                w: 32,
                h: 32,
                luma: vec![marker; 32 * 32],
                digest: [marker; 32],
            });
            let key = AiColorizeKey::new(
                &input,
                Default::default(),
                crate::sana_colorize_addon::MODEL_ID,
            );
            (
                key,
                service.submit(key, input, Default::default(), owner, None),
            )
        };
        let (_, running) = submit(230, service.priority_owner(Priority::Background));
        entered
            .recv_timeout(Duration::from_secs(10))
            .expect("gate running inference");
        let (right_key, right) = submit(231, service.priority_owner(Priority::Background));
        let (left_key, left) = submit(232, service.priority_owner(Priority::Background));
        let (left_entry_key, _, _) =
            install_pending_for_idx(&mut app, &ctx, 1, left.clone(), true, 130);
        install_pending_for_idx(&mut app, &ctx, 0, right.clone(), true, 110);
        app.fullscreen_idx = Some(0);
        app.prepare_final_demand_topologies();
        app.spread_display_composition_for_anchor(0);
        app.promote_ai_colorize_for_display(left_entry_key);
        assert_eq!(
            left.priority().get(),
            Priority::Background,
            "left-first lookup cannot expose only rank one as Display"
        );
        app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
        let value = right.priority().display_priority().unwrap();
        assert_eq!(
            value.generation,
            left.priority().display_priority().unwrap().generation
        );
        assert_eq!(value.rank, 0);
        resume.send(()).unwrap();
        assert!(matches!(
            running.wait_blocking(&AtomicBool::new(false)),
            Ok(TicketState::Ready(_))
        ));
        for (key, ticket) in [(right_key, &right), (left_key, &left)] {
            entered
                .recv_timeout(Duration::from_secs(10))
                .expect("next gate");
            assert_eq!(service.active_key_for_test(), Some(key));
            resume.send(()).unwrap();
            assert!(matches!(
                ticket.wait_blocking(&AtomicBool::new(false)),
                Ok(TicketState::Ready(_))
            ));
        }
    }
}

#[cfg(windows)]
#[test]
fn ai_colorize_display_generation_survives_park_and_sibling_mount_without_splitting_unit() {
    let ctx = egui::Context::default();
    let (mut app, service, _) = fixture(&ctx, TicketState::Waiting);
    let owners = install_unit_owners(&mut app, &ctx, &service);
    app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
    let a_values = [
        owners[0].display_priority().unwrap(),
        owners[1].display_priority().unwrap(),
    ];
    let a_generation = a_values[0].generation;
    assert_eq!(a_values[1].generation, a_generation);
    let sibling = app.build_window_context_for_test(1020311, |owner| {
        owner.items = vec![GridItem::Image("ai_colorize_generation_sibling.png".into())];
        owner.fullscreen_idx = Some(0);
    });
    let b_generation = app
        .with_owner_viewer_context(sibling, |owner| {
            owner.commit_ai_colorize_display_unit_for_pages(&[0]);
            let before = owner
                .final_composite_cache
                .ai_colorize_display_unit
                .borrow()
                .generation;
            owner.pause_mounted_background_work_keep_current_frame();
            assert_eq!(
                owner
                    .final_composite_cache
                    .ai_colorize_display_unit
                    .borrow()
                    .generation,
                before
            );
            before
        })
        .unwrap();
    assert!(b_generation > a_generation);
    assert_eq!(
        app.final_composite_cache
            .ai_colorize_display_unit
            .borrow()
            .generation,
        a_generation
    );
    app.pause_mounted_background_work_keep_current_frame();
    assert_eq!(
        app.final_composite_cache
            .ai_colorize_display_unit
            .borrow()
            .generation,
        a_generation
    );
    app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
    assert_eq!(owners[0].display_priority(), Some(a_values[0]));
    assert_eq!(owners[1].display_priority(), Some(a_values[1]));
    app.with_owner_viewer_context(sibling, |owner| {
        owner.commit_ai_colorize_display_unit_for_pages(&[0]);
        assert_eq!(
            owner
                .final_composite_cache
                .ai_colorize_display_unit
                .borrow()
                .generation,
            b_generation
        );
    })
    .unwrap();
    // After the sibling's newer unit, an overlapping A unit must still have
    // one generation: B may not split retained page one from entering page two.
    app.commit_ai_colorize_display_unit_for_pages(&[1, 2]);
    let retained = owners[1].display_priority().unwrap();
    let entering = owners[2].display_priority().unwrap();
    assert!(retained.generation > b_generation);
    assert_eq!(retained.generation, entering.generation);
    assert_eq!((retained.rank, entering.rank), (0, 1));
}

#[cfg(windows)]
#[test]
fn ai_colorize_mounted_reconcile_preserves_sibling_cache_and_subscription_owner() {
    use crate::ai::sana_colorize::key::AiColorizeKey;
    let ctx = egui::Context::default();
    let (mut app, service, _ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let inference_key = AiColorizeKey([156; 32]);
    service.seed_memory_for_test(inference_key, result());
    let input = Arc::new(SanaInput {
        kind: crate::ai::sana_colorize::input::AiColorizeInputKind::Sana,
        w: 32,
        h: 32,
        luma: vec![120; 32 * 32],
        digest: [156; 32],
    });
    let a_owner = service.priority_owner(Priority::Display);
    let b_owner = service.priority_owner(Priority::Display);
    let a_ticket = service.submit(
        inference_key,
        input.clone(),
        Default::default(),
        a_owner.clone(),
        None,
    );
    let b_ticket = service.submit(
        inference_key,
        input,
        Default::default(),
        b_owner.clone(),
        None,
    );
    let (a_key, _, _) = install_pending(&mut app, &ctx, a_ticket, true, 120);
    let sibling = app.build_window_context_for_test(1020156, |owner| {
        owner.items = vec![GridItem::Image("ai_colorize_priority_sibling.png".into())];
        owner.fullscreen_idx = Some(0);
        owner.spread_mode = crate::settings::SpreadMode::Single;
        owner
            .adjustment_page_params
            .insert(0, owner.settings.global_preset.clone());
    });
    let started = Instant::now();
    let (b_key, b_pixels, b_texture, b_count, b_generation) = app
        .with_owner_viewer_context(sibling, |owner| {
            let (key, pixels, texture) = install_pending(owner, &ctx, b_ticket, true, 180);
            owner.reconcile_ai_colorize_priorities_at(started);
            let generation = owner
                .final_composite_cache
                .ai_colorize_display_unit
                .borrow()
                .generation;
            (
                key,
                pixels,
                texture,
                owner.final_composite_cache.len(),
                generation,
            )
        })
        .unwrap();
    assert_eq!(b_owner.get(), Priority::Display);
    set_display(&mut app, 1, started + Duration::from_secs(1));
    assert_eq!(
        entry_ticket(&app, a_key).priority().get(),
        Priority::Background
    );
    assert_eq!(a_owner.get(), Priority::Background);
    assert_eq!(b_owner.get(), Priority::Display);
    app.with_viewer_context_ref(sibling, |context| {
        let cache = &context.texture_caches().final_composite_cache;
        assert_eq!(cache.len(), b_count);
        assert_eq!(
            cache.ai_colorize_display_unit.borrow().generation,
            b_generation
        );
        let entry = &cache[&b_key];
        assert!(Arc::ptr_eq(&entry.pixels, &b_pixels));
        assert_eq!(entry.texture.id(), b_texture);
        let EntryAiColorize::Pending {
            ticket,
            display_requested_at,
            ..
        } = &entry.ai_colorize
        else {
            panic!("sibling entry changed during the mounted context's reconciliation");
        };
        assert!(ticket.priority().ptr_eq(&b_owner));
        assert_eq!(display_requested_at.get(), Some(started));
    })
    .unwrap();
}

#[test]
fn ai_colorize_cached_display_activity_is_sent_only_for_new_enabled_ready_units() {
    let ctx = egui::Context::default();
    let (mut app, service, ticket) = fixture(&ctx, TicketState::Waiting);
    let enabled = app.settings.global_preset.clone();
    app.adjustment_page_params.insert(1, enabled);
    // Complete material is already cached: there is no infer or finish producer.
    let (key, _, _) = install_pending(&mut app, &ctx, ticket, true, 120);
    app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
        EntryAiColorize::Applied(result());
    assert_eq!(service.display_activity_calls_for_test(), 0);
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    assert_eq!(service.display_activity_calls_for_test(), 1);
    for _ in 0..4 {
        app.commit_ai_colorize_display_unit_for_pages(&[0]);
    }
    assert_eq!(
        service.display_activity_calls_for_test(),
        1,
        "same-unit frames send zero messages"
    );
    app.commit_ai_colorize_display_unit_for_pages(&[1]);
    assert_eq!(service.display_activity_calls_for_test(), 2);
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    assert_eq!(service.display_activity_calls_for_test(), 3);

    let mut params = app.effective_params(0).clone();
    params.colorize.mode = ColorizeMode::Disabled;
    app.adjustment_page_params.insert(0, params.clone());
    app.commit_ai_colorize_display_unit_for_pages(&[0, 1]); // Page 1 still has enabled AI settings.
    assert_eq!(service.display_activity_calls_for_test(), 4);
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    assert_eq!(
        service.display_activity_calls_for_test(),
        4,
        "disabled page sends nothing"
    );
    params.colorize.mode = ColorizeMode::AllImages;
    params.colorize.method = ColorizeMethod::Lut;
    app.adjustment_page_params.insert(0, params.clone());
    app.items_generation = app.items_generation.wrapping_add(1);
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    assert_eq!(
        service.display_activity_calls_for_test(),
        4,
        "LUT sends nothing"
    );
    params.colorize.method = ColorizeMethod::Ai;
    app.adjustment_page_params.insert(0, params);
    for admission in [
        Admission::Suspended(SuspensionReason::Remote),
        Admission::Closed(ClosedReason::ModeRestricted),
    ] {
        service.set_admission(admission);
        app.items_generation = app.items_generation.wrapping_add(1);
        app.commit_ai_colorize_display_unit_for_pages(&[0]);
        assert_eq!(
            service.display_activity_calls_for_test(),
            4,
            "not Ready sends nothing"
        );
    }
}

#[test]
fn ai_colorize_display_activity_from_each_context_uses_shared_service() {
    use crate::app::viewer_context_registry::BuildOutcome;
    let ctx = egui::Context::default();
    let (mut app, service, _) = fixture(&ctx, TicketState::Waiting);
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    let original_generation = app
        .final_composite_cache
        .ai_colorize_display_unit
        .borrow()
        .generation;
    let initial_calls = service.display_activity_calls_for_test();
    let other = app
        .build_viewer_context("ai_colorize_display_activity", |owner, _| {
            owner.items = vec![GridItem::Image("ai_colorize_activity.png".into())];
            owner.fullscreen_idx = Some(0);
            let mut params = crate::adjustment::AdjustParams::default();
            params.colorize.method = ColorizeMethod::Ai;
            params.colorize.mode = ColorizeMode::AllImages;
            owner.adjustment_page_params.insert(0, params);
            assert!(Arc::ptr_eq(
                owner.sana_colorize.service().unwrap(),
                &service
            ));
            owner.commit_ai_colorize_display_unit_for_pages(&[0]);
            owner.commit_ai_colorize_display_unit_for_pages(&[0]);
            BuildOutcome::Commit
        })
        .unwrap();
    assert_eq!(service.display_activity_calls_for_test(), initial_calls + 1);
    assert_eq!(
        app.final_composite_cache
            .ai_colorize_display_unit
            .borrow()
            .generation,
        original_generation
    );
    app.commit_ai_colorize_display_unit_for_pages(&[0]);
    assert_eq!(service.display_activity_calls_for_test(), initial_calls + 1);
    app.with_viewer_context_state(other, |owner| {
        owner.items_generation = owner.items_generation.wrapping_add(1);
        owner.commit_ai_colorize_display_unit_for_pages(&[0]);
    })
    .unwrap();
    assert_eq!(service.display_activity_calls_for_test(), initial_calls + 2);
    assert_eq!(
        app.final_composite_cache
            .ai_colorize_display_unit
            .borrow()
            .generation,
        original_generation
    );
}
