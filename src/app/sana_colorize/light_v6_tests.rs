//! Provider/admission/priority boundaries without ORT or GPU initialization.
use super::*;
use crate::ai::sana_colorize::service::test_ticket_for_kind_for_test;
use crate::settings::AiFeatureMode as M;
use std::sync::atomic::AtomicBool;

fn accepting() -> Admission {
    Admission::Accepting("v6-test-models".into())
}

fn fake_service() -> Arc<SanaColorizeService> {
    test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::LightV6).0
}

#[test]
fn light_v6_checking_probe_never_constructs_and_terminal_probe_fixes_target() {
    for (probe, expected) in [
        (
            AdapterDisplayState::Unavailable,
            LightV6ExecutionTarget::Cpu,
        ),
        (
            AdapterDisplayState::Ready(crate::ai::runtime::directml::AdapterDisplay {
                name: "fake GPU".into(),
                device_id: 0,
                dedicated_bytes: 0,
                shared_bytes: 0,
                kind: crate::ai::runtime::directml::AdapterKind::Unknown,
            }),
            LightV6ExecutionTarget::DirectMl,
        ),
    ] {
        let holder = LightV6Holder::default();
        holder.reconcile(
            accepting(),
            || AdapterDisplayState::Checking,
            |_| panic!("Checking cannot construct"),
        );
        assert!(holder.service.get().is_none());
        assert_eq!(
            holder.availability().kind,
            AiColorizeAvailabilityKind::Checking
        );
        holder.reconcile(
            accepting(),
            || probe,
            |target| {
                assert_eq!(target, expected);
                Ok(fake_service())
            },
        );
        assert_eq!(
            holder.availability().kind,
            AiColorizeAvailabilityKind::Ready
        );
        assert!(holder.availability().revision > 0);
        holder.reconcile(
            accepting(),
            || panic!("constructed provider is fixed"),
            |_| panic!("one construction"),
        );
        holder.service.get().unwrap().as_ref().unwrap().shutdown();
    }
}

#[test]
fn light_v6_uninstalled_mode_and_remote_states_do_not_probe_or_construct() {
    use crate::light_v6_colorize_addon::InstallationState as I;
    let holder = LightV6Holder::default();
    for (mode, installation, expected) in [
        (M::Light, I::Missing, ClosedReason::NotInstalled),
        (
            M::HighQuality,
            I::RemovalPending,
            ClosedReason::RemovalPending,
        ),
        (M::Disabled, I::Missing, ClosedReason::ModeRestricted),
        (M::HighQuality, I::Checking, ClosedReason::Checking),
    ] {
        let next = derive_light_v6_admission(mode, &installation, false, &accepting());
        assert_eq!(next, Admission::Closed(expected));
        holder.reconcile(
            next,
            || panic!("closed admission cannot probe"),
            |_| panic!("closed admission cannot construct"),
        );
        assert!(holder.service.get().is_none());
    }
    holder.reconcile(
        Admission::Suspended(SuspensionReason::Remote),
        || panic!("remote cannot probe"),
        |_| panic!("remote cannot construct"),
    );
    assert!(holder.service.get().is_none());
    for mode in [M::Light, M::HighQuality] {
        assert_eq!(
            derive_light_v6_admission(mode, &I::Missing, false, &accepting()),
            Admission::Closed(ClosedReason::NotInstalled)
        );
    }
    let sana_installed = crate::sana_colorize_addon::Snapshot::installed_for_test(1);
    for mode in [M::Light, M::Disabled] {
        assert_eq!(
            derive_admission(mode, &sana_installed.state, false, false, &accepting()),
            Admission::Closed(ClosedReason::ModeRestricted)
        );
    }
    assert!(matches!(
        derive_admission(
            M::HighQuality,
            &sana_installed.state,
            false,
            false,
            &accepting()
        ),
        Admission::Accepting(_)
    ));
}

#[test]
fn light_v6_installed_mode_remote_and_terminal_admission_table() {
    let installed = crate::light_v6_colorize_addon::Snapshot::installed_for_test(7);
    let crate::light_v6_colorize_addon::InstallationState::Installed(models) = &installed.state
    else {
        unreachable!()
    };
    let ready = Admission::Accepting(models.root().to_owned());
    for (mode, remote, expected) in [
        (M::Light, false, ready.clone()),
        (M::HighQuality, false, ready.clone()),
        (
            M::Disabled,
            false,
            Admission::Closed(ClosedReason::ModeRestricted),
        ),
        (
            M::Light,
            true,
            Admission::Suspended(SuspensionReason::Remote),
        ),
        (
            M::HighQuality,
            true,
            Admission::Suspended(SuspensionReason::Remote),
        ),
        (
            M::Disabled,
            true,
            Admission::Closed(ClosedReason::ModeRestricted),
        ),
    ] {
        assert_eq!(
            derive_light_v6_admission(mode, &installed.state, remote, &ready),
            expected
        );
    }
    for reason in [
        ClosedReason::WorkerStopped,
        ClosedReason::DirectMlUnavailable("device lost".into()),
        ClosedReason::Shutdown,
    ] {
        let stopped = Admission::Closed(reason);
        let holder = LightV6Holder::default();
        let service = fake_service();
        service.set_admission(stopped.clone());
        assert!(holder.service.set(Ok(service.clone())).is_ok());
        for mode in [M::Disabled, M::Light, M::HighQuality] {
            for remote in [false, true] {
                let next =
                    derive_light_v6_admission(mode, &installed.state, remote, &service.admission());
                assert_eq!(next, stopped);
                holder.reconcile(
                    next,
                    || panic!("terminal service cannot re-probe"),
                    |_| panic!("terminal GPU failure cannot fall back to CPU"),
                );
                assert_eq!(service.admission(), stopped);
            }
        }
        service.shutdown();
    }
}

#[test]
fn ai_colorize_v6_remote_closes_both_admissions_before_counting_active_work() {
    use crate::ai::sana_colorize::service::gated_service_for_kind_for_test;
    let holders = SanaColorizeApp::default();
    let mut gates = Vec::new();
    let mut tickets = Vec::new();
    for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
        let (service, entered, resume) = gated_service_for_kind_for_test(kind);
        service.set_admission(accepting());
        let input = Arc::new(SanaInput::from_edit_result_with_kind(
            &egui::ColorImage::filled([1, 1], egui::Color32::GRAY),
            kind,
        ));
        tickets.push(service.submit(
            service.key_for(&input, Default::default()),
            input,
            Default::default(),
            Priority::Background,
            None,
        ));
        entered
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let installed = match kind {
            AiColorizeInputKind::Sana => holders.service.set(Ok(service)),
            AiColorizeInputKind::LightV6 => holders.light_v6.service.set(Ok(service)),
        };
        assert!(installed.is_ok());
        gates.push(resume);
    }
    for service in holders.services() {
        service.set_admission(Admission::Suspended(SuspensionReason::Remote));
    }
    assert!(holders.services().all(|service| matches!(
        service.admission(),
        Admission::Suspended(SuspensionReason::Remote)
    )));
    assert_eq!(
        holders
            .services()
            .map(|service| service.pending_count())
            .sum::<usize>(),
        2
    );
    for resume in gates {
        resume.send(()).unwrap();
    }
    holders.shutdown();
    drop(tickets);
}

#[test]
fn light_v6_holder_revisions_survive_worker_creation_and_remote_reopen() {
    let holder = LightV6Holder::default();
    for reason in [
        ClosedReason::NotInstalled,
        ClosedReason::RemovalPending,
        ClosedReason::NotInstalled,
    ] {
        holder.reconcile(
            Admission::Closed(reason),
            || panic!("no probe"),
            |_| panic!("no construction"),
        );
    }
    let before = holder.availability().revision;
    holder.reconcile(
        accepting(),
        || AdapterDisplayState::Unavailable,
        |_| Ok(fake_service()),
    );
    assert!(holder.availability().revision > before);
    let service = holder.service.get().unwrap().as_ref().unwrap();
    holder.reconcile(
        Admission::Suspended(SuspensionReason::Remote),
        || panic!("no re-probe"),
        |_| panic!("no construction"),
    );
    assert_eq!(
        service.admission(),
        Admission::Suspended(SuspensionReason::Remote)
    );
    holder.reconcile(
        accepting(),
        || panic!("no re-probe"),
        |_| panic!("no construction"),
    );
    assert_eq!(service.admission(), accepting());
    service.shutdown();
}

#[test]
fn ai_colorize_v6_mixed_priority_owners_update_each_owning_service() {
    let holders = SanaColorizeApp::default();
    let sana = test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::Sana).0;
    let v6 = fake_service();
    assert!(holders.service.set(Ok(sana.clone())).is_ok());
    assert!(holders.light_v6.service.set(Ok(v6.clone())).is_ok());
    let a = sana.priority_owner(Priority::Background);
    let b = v6.priority_owner(Priority::Background);
    let diagnostic = SubscriptionPriority::diagnostic_owner();
    let display = DisplayPriority {
        generation: next_display_generation(),
        rank: 0,
    };
    assert_eq!(
        holders.set_priorities(&[
            (&a, Some(display)),
            (&b, Some(display)),
            (&diagnostic, Some(display))
        ]),
        2
    );
    assert!(sana.owns_priority(&a));
    assert!(!sana.owns_priority(&b));
    assert!(!v6.owns_priority(&diagnostic));
    assert_eq!(a.display_priority(), Some(display));
    assert_eq!(b.display_priority(), Some(display));
    assert_eq!(holders.set_priorities(&[(&a, None), (&b, None)]), 2);
    holders.shutdown();
}

#[test]
fn light_v6_export_source_checks_cancellation_and_shutdown_before_worker_exists() {
    let holders = SanaColorizeApp::default();
    let source = holders.service_source_for(AiColorizeInputKind::LightV6);
    assert!(source.wait_ready(&AtomicBool::new(true)).is_none());
    let waiter = std::thread::spawn(move || source.wait_ready(&AtomicBool::new(false)));
    holders.shutdown();
    let result = waiter.join().unwrap().unwrap();
    assert!(matches!(
        result,
        Err(AiColorizeAvailability {
            kind: AiColorizeAvailabilityKind::WorkerStopped,
            ..
        })
    ));
}

fn mixed_app(ctx: &egui::Context) -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::final_prepare::tests::app(ctx);
    app.settings.ai_feature_mode = M::HighQuality;
    app.settings.page_turn_animation_enabled = false;
    let sana = test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::Sana).0;
    assert!(app.sana_colorize.service.set(Ok(sana)).is_ok());
    assert!(
        app.sana_colorize
            .light_v6
            .service
            .set(Ok(fake_service()))
            .is_ok()
    );
    for idx in 0..4 {
        mixed_page_params(&mut app, idx);
    }
    app
}

fn mixed_page_params(app: &mut App, idx: usize) {
    let mut params = crate::adjustment::AdjustParams::default();
    params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
    params.colorize.method = if idx % 2 == 0 {
        crate::colorize::ColorizeMethod::Ai
    } else {
        crate::colorize::ColorizeMethod::LightV6Rgb
    };
    app.adjustment_page_params.insert(idx, params);
}

#[test]
fn ai_colorize_v6_terminal_notices_preserve_released_text_and_model_ownership() {
    use crate::colorize::ColorizeMethod;
    for method in [
        ColorizeMethod::Ai,
        ColorizeMethod::LightV6Chroma,
        ColorizeMethod::LightV6Rgb,
    ] {
        for (stop, expected) in [
            (
                None,
                "AI 着色に失敗しました。このページは AI 着色なしで表示します",
            ),
            (
                Some(ClosedReason::WorkerStopped),
                "AI 着色が停止しました。mIV を再起動すると再び使えます",
            ),
            (
                Some(ClosedReason::DirectMlUnavailable("test GPU".into())),
                "AI 着色を使えません: test GPU",
            ),
        ] {
            let ctx = egui::Context::default();
            let mut app = mixed_app(&ctx);
            app.adjustment_page_params
                .get_mut(&0)
                .unwrap()
                .colorize
                .method = method;
            app.spread_mode = crate::settings::SpreadMode::Single;
            app.fullscreen_idx = Some(0);
            app.prepare_final_demand_topologies();
            let (old_key, _) = mixed_entry(&mut app, &ctx, 0);
            let mut entry = app.final_composite_cache.remove(&old_key).unwrap();
            let model = method.ai_model().unwrap();
            let stopped = stop.is_some();
            entry.ai_colorize = if let Some(reason) = stop {
                app.sana_colorize
                    .service_for(model)
                    .unwrap()
                    .set_admission(Admission::Closed(reason));
                EntryAiColorize::Skipped(app.ai_colorize_availability_for(model))
            } else {
                AiColorizeOutcome::Failed("test inference".into()).into()
            };
            // Re-key after the admission transition, as the production planner does.
            let key = app.final_composite_key_for_pixels(
                app.current_edit_result_key(0),
                entry.source_size,
                app.effective_params(0),
            );
            app.final_composite_cache.insert(key, entry);
            app.feedback_toasts_for_test.clear();
            for _ in 0..3 {
                app.notify_ai_colorize_display_outcome(key);
            }
            assert_eq!(app.feedback_toasts_for_test.len(), 1, "{method:?}");
            assert_eq!(app.feedback_toasts_for_test[0].0, expected, "{method:?}");
            assert_eq!(
                app.feedback_toasts_for_test[0].1,
                crate::feedback::FeedbackKind::Warning
            );
            assert_eq!(
                app.sana_colorize.notified_stopped,
                stopped && model == AiColorizeInputKind::Sana
            );
            assert_eq!(
                app.sana_colorize.light_v6.notified_stopped,
                stopped && model == AiColorizeInputKind::LightV6
            );
            if !stopped {
                assert!(matches!(&app.final_composite_cache[&key].ai_colorize,
                    EntryAiColorize::Failed { notified, .. } if notified.get()));
            }
        }
    }
}

/// Build the real Run stage, retaining its bound owner in a mounted cache entry.
/// A memory hit supplies the ticket so no inference or GPU is needed.
fn mixed_entry(
    app: &mut App,
    ctx: &egui::Context,
    idx: usize,
) -> (FinalCompositeKey, SubscriptionPriority) {
    let base = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY));
    let params = app.effective_params(idx);
    let model = params.colorize.method.ai_model().unwrap();
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(idx),
        base.resolution(),
        params,
    );
    let input = Arc::new(SanaInput::from_edit_result_with_kind(&base, model));
    let AiColorizeStage::Run {
        service,
        wait: AiColorizeWait::NonBlocking { priority, .. },
        tags,
        ..
    } = app.ai_colorize_stage(
        params,
        SanaInputSource::Ready(input.clone()),
        Some(ctx),
        false,
    )
    else {
        panic!("installed model must run")
    };
    assert_eq!(service.input_kind(), model);
    assert!(
        service.owns_priority(&priority),
        "Run must bind before worker submission"
    );
    let inference_key = service.key_for(&input, tags);
    service.seed_memory_for_test(
        inference_key,
        Arc::new(AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![80, 120, 160],
        }),
    );
    let ticket = service.submit(inference_key, input, tags, priority.clone(), None);
    let texture = ctx.load_texture(
        "mixed_model_pending",
        base.clone(),
        egui::TextureOptions::LINEAR,
    );
    let mut entry = FinalCompositeEntry::raster(
        None,
        base.resolution(),
        base.clone(),
        texture,
        egui::TextureOptions::LINEAR,
        true,
    );
    entry.ai_colorize = AiColorizeOutcome::Pending { ticket, base }.into();
    app.final_composite_cache.insert(key, entry);
    (key, priority)
}

#[test]
fn ai_colorize_v6_app_mixed_spread_and_prefetch_priorities_are_perf_independent() {
    for enabled in [false, true] {
        crate::perf::with_enabled_for_test(enabled, || {
            for mode in [
                crate::settings::SpreadMode::Rtl,
                crate::settings::SpreadMode::Ltr,
            ] {
                let ctx = egui::Context::default();
                let mut app = mixed_app(&ctx);
                app.spread_mode = mode;
                let owners: Vec<_> = (0..4)
                    .map(|idx| mixed_entry(&mut app, &ctx, idx).1)
                    .collect();
                app.fullscreen_idx = Some(2);
                app.commit_ai_colorize_display_unit_for_pages(&[2, 3]);
                assert!(
                    owners[..2]
                        .iter()
                        .all(|owner| owner.get() == Priority::Background)
                );
                app.fullscreen_idx = Some(0);
                app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
                let a = owners[0].display_priority().unwrap();
                let b = owners[1].display_priority().unwrap();
                assert_eq!(a.generation, b.generation);
                assert_eq!((a.rank, b.rank), (0, 1));
                assert!(
                    owners[2..]
                        .iter()
                        .all(|owner| owner.get() == Priority::Background)
                );
                app.commit_ai_colorize_display_unit_for_pages(&[1, 2]);
                let retained = owners[1].display_priority().unwrap();
                let entering = owners[2].display_priority().unwrap();
                assert!(retained.generation > a.generation);
                assert_eq!(retained.generation, entering.generation);
                assert_eq!((retained.rank, entering.rank), (0, 1));
                assert_eq!(owners[0].get(), Priority::Background);
                app.commit_ai_colorize_display_unit_for_pages(&[1, 2]);
                assert_eq!(owners[1].display_priority(), Some(retained));
                assert_eq!(owners[2].display_priority(), Some(entering));
            }
        });
    }
}

#[cfg(windows)]
#[test]
fn ai_colorize_v6_app_mixed_context_priority_reconcile_preserves_parked_owners() {
    for enabled in [false, true] {
        crate::perf::with_enabled_for_test(enabled, || {
            let ctx = egui::Context::default();
            let mut app = mixed_app(&ctx);
            let a0 = mixed_entry(&mut app, &ctx, 0).1;
            let a1 = mixed_entry(&mut app, &ctx, 1).1;
            app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
            let initial = [a0.display_priority(), a1.display_priority()];
            let sibling = app.build_window_context_for_test(1156006, |owner| {
                owner.items = vec![
                    GridItem::Image("mixed_sana.png".into()),
                    GridItem::Image("mixed_v6.png".into()),
                ];
                owner.fullscreen_idx = Some(0);
                for idx in 0..2 {
                    mixed_page_params(owner, idx);
                }
            });
            let (b0, b1) = app
                .with_owner_viewer_context(sibling, |owner| {
                    let b0 = mixed_entry(owner, &ctx, 0).1;
                    let b1 = mixed_entry(owner, &ctx, 1).1;
                    owner.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
                    owner.pause_mounted_background_work_keep_current_frame();
                    (b0, b1)
                })
                .unwrap();
            let parked = [b0.display_priority(), b1.display_priority()];
            assert_eq!([a0.display_priority(), a1.display_priority()], initial);
            app.commit_ai_colorize_display_unit_for_pages(&[1]);
            assert_eq!(a0.get(), Priority::Background);
            assert_eq!(a1.get(), Priority::Display);
            assert_eq!([b0.display_priority(), b1.display_priority()], parked);
            app.with_owner_viewer_context(sibling, |owner| {
                owner.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
                assert_eq!([b0.display_priority(), b1.display_priority()], parked);
            })
            .unwrap();
        });
    }
}
