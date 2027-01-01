//! HUD reads job identity and the provenance of completed displayed material.
use super::tests::phase_c_support::{AppTestEnv, setup_app};
use super::*;

fn fixture(ctx: &egui::Context) -> AppTestEnv {
    fixture_with_source_size(ctx, [4, 6])
}

fn fixture_with_source_size(ctx: &egui::Context, source_size: [usize; 2]) -> AppTestEnv {
    let mut app = setup_app();
    app.items = vec![GridItem::Image(PathBuf::from("C:/hud/page.png"))];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.visible_indices = vec![0];
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.settings.global_preset.upscale_model = Some("realesr_general_v3".into());
    let pixels = Arc::new(egui::ColorImage::filled(source_size, egui::Color32::WHITE));
    let tex = ctx.load_texture(
        "hud-source",
        (*pixels).clone(),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    app.fs_cache.insert(
        0,
        FsCacheEntry::Static {
            preview: None,
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex,
            pixels,
            source_dims: Some(source_size),
            load_seq: 0,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
    app
}

fn ai_key(app: &App) -> FinalAiKey {
    app.final_ai_key_for_pixels(
        app.current_edit_result_key(0),
        [4, 6],
        app.effective_params(0),
    )
    .unwrap()
}

fn pending() -> FinalAiPending {
    FinalAiPending {
        feedback_request: Default::default(),
        job_id: 1,
        cancel: Arc::new(AtomicBool::new(false)),
        retained_key: None,
        retained_source_stamp: crate::app::RetainedSourceStamp(None),
        retained_epoch: 0,
        allow_retained_orphan: false,
        cancel_on_drop: true,
    }
}

fn ai_entry() -> FinalAiEntry {
    FinalAiEntry {
        sana_input: None,
        info: Default::default(),
        diagnostic_metadata: None,
        canonical_dims: None,
        source_size: [4, 6],
        pixels: Arc::new(egui::ColorImage::filled([8, 12], egui::Color32::WHITE)),
        used_upscale: true,
    }
}

fn completed_stages(
    app: &mut App,
    ctx: &egui::Context,
    stages: FinalAiStages,
) -> FinalCompositeKey {
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(0),
        [4, 6],
        app.effective_params(0),
    );
    let pixels = Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::WHITE));
    let texture = ctx.load_texture(
        "hud-completed-stages",
        pixels.clone(),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    app.bind_display_texture_identity(&texture, key.edit_key.item_id);
    let mut entry = FinalCompositeEntry::raster(
        None,
        [4, 6],
        pixels,
        texture,
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
        true,
    );
    entry.ai_applied = Some(stages);
    app.final_composite_cache.insert(key, entry);
    key
}

#[test]
fn final_ai_status_unselected_completion_is_not_applied_and_keeps_annotations() {
    use crate::ai::upscale_slots::UnselectedReason as U;
    use DisplayedFinalAiState as D;
    for reason in [
        U::NotDownloaded,
        U::ModelUnavailable,
        U::ModeRestricted,
        U::NoUpscale,
        U::EmptySlot,
        U::ScriptFailed,
    ] {
        for manga_unavailable in [
            None,
            Some(crate::ai::upscale_selection::MangaUnavailable::NotInstalled),
        ] {
            let ctx = egui::Context::default();
            let mut app = fixture(&ctx);
            let stages = FinalAiStages {
                upscale: false,
                denoise: false,
                info: crate::ai::upscale_selection::AiResultInfo {
                    upscale_unselected: Some(reason),
                    manga_unavailable,
                    ..Default::default()
                },
            };
            assert_eq!(
                app.displayed_final_ai_state(0, crate::ui_fullscreen::FsDisplayStage::Final),
                D::Waiting
            );
            let key = completed_stages(&mut app, &ctx, stages);
            let displayed =
                app.displayed_final_ai_state(0, crate::ui_fullscreen::FsDisplayStage::Final);
            assert_eq!(
                displayed,
                D::NotApplied(NotAppliedReason::Unselected(reason))
            );
            assert_eq!(app.displayed_final_ai_stages(0, displayed), Some(stages));
            assert_eq!(stages.info.note().as_deref(), Some(reason.note()));
            app.notify_displayed_manga_note(&ctx, 0, displayed);
            assert_eq!(
                app.fs_feedback_toast.as_ref().map(|toast| &toast.0),
                stages.info.toast_note().as_ref()
            );
            app.fs_feedback_toast = None;
            app.notify_displayed_manga_note(&ctx, 0, displayed);
            assert!(app.fs_feedback_toast.is_none());
            let original =
                app.displayed_final_ai_state(0, crate::ui_fullscreen::FsDisplayStage::Original);
            assert_eq!(original, D::NotApplied(NotAppliedReason::OriginalShown));
            assert!(app.displayed_final_ai_stages(0, original).is_none());
            app.final_composite_cache.get_mut(&key).unwrap().complete = false;
            let pending =
                app.displayed_final_ai_state(0, crate::ui_fullscreen::FsDisplayStage::Final);
            assert_eq!(pending, D::Waiting);
            assert!(app.displayed_final_ai_stages(0, pending).is_none());
        }
    }
}

#[test]
fn final_ai_status_unselected_upscale_with_denoise_remains_applied() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.global_preset.denoise_model =
        Some(crate::ai::ModelKind::DenoiseRealplksr.as_str().into());
    let stages = FinalAiStages {
        upscale: false,
        denoise: true,
        info: crate::ai::upscale_selection::AiResultInfo {
            upscale_unselected: Some(crate::ai::upscale_slots::UnselectedReason::NotDownloaded),
            ..Default::default()
        },
    };
    completed_stages(&mut app, &ctx, stages);
    assert_eq!(
        app.displayed_final_ai_state(0, crate::ui_fullscreen::FsDisplayStage::Final),
        DisplayedFinalAiState::Applied {
            width: 4,
            height: 6,
            stages
        }
    );
}

#[test]
fn final_ai_status_completed_size_limit_precedes_unselected_reason() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    for reason in [
        None,
        Some(crate::ai::upscale_slots::UnselectedReason::NotDownloaded),
    ] {
        completed_stages(
            &mut app,
            &ctx,
            FinalAiStages {
                upscale: false,
                denoise: false,
                info: crate::ai::upscale_selection::AiResultInfo {
                    upscale_size_limited: true,
                    upscale_unselected: reason,
                    ..Default::default()
                },
            },
        );
        assert_eq!(
            app.displayed_final_ai_state(0, crate::ui_fullscreen::FsDisplayStage::Final),
            DisplayedFinalAiState::NotApplied(NotAppliedReason::SizeLimit)
        );
    }
}

#[test]
fn final_ai_status_manga_only_unavailable_keeps_legacy_completed_provenance() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.global_preset.upscale_model = None;
    app.settings.global_preset.manga_upscale = Some("all:2x".into());
    let stages = FinalAiStages {
        upscale: false,
        denoise: false,
        info: crate::ai::upscale_selection::AiResultInfo {
            manga_unavailable: Some(crate::ai::upscale_selection::MangaUnavailable::NotInstalled),
            ..Default::default()
        },
    };
    completed_stages(&mut app, &ctx, stages);
    let displayed = app.displayed_final_ai_state(0, crate::ui_fullscreen::FsDisplayStage::Final);
    assert_eq!(
        displayed,
        DisplayedFinalAiState::Applied {
            width: 4,
            height: 6,
            stages
        }
    );
    assert_eq!(app.displayed_final_ai_stages(0, displayed), Some(stages));
}

#[test]
fn user_registry_loading_app_defers_user_keys_without_stalling_builtin_requests() {
    use crate::ai::model_catalog::{UpscaleModelRef, UserModelId};
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    let user = UpscaleModelRef::User(UserModelId([1; 16])).as_saved();
    app.upscale_selection.begin_user_loading();
    app.settings.global_preset.upscale_model = Some(user.clone());
    assert!(app.upscale_selection_pending(0, app.effective_params(0)));
    assert!(
        app.final_ai_key_for_pixels(
            app.current_edit_result_key(0),
            [4, 6],
            app.effective_params(0)
        )
        .is_none()
    );
    assert_eq!(app.final_ai_job_state(0), FinalAiJobState::Waiting);
    for builtin in ["realesr_general_v3", "realesrgan_x4plus"] {
        app.settings.global_preset.upscale_model = Some(builtin.into());
        assert!(!app.upscale_selection_pending(0, app.effective_params(0)));
        assert!(
            app.final_ai_key_for_pixels(
                app.current_edit_result_key(0),
                [4, 6],
                app.effective_params(0)
            )
            .is_some()
        );
    }
    app.settings.global_preset.upscale_model = Some(user);
    app.accept_user_registry_update(
        Arc::new(crate::ai::user_upscale_registry::snapshot_for_test(
            "Ready model",
        )),
        vec![],
    );
    assert!(!app.upscale_selection_pending(0, app.effective_params(0)));
    assert!(
        app.final_ai_key_for_pixels(
            app.current_edit_result_key(0),
            [4, 6],
            app.effective_params(0)
        )
        .is_some()
    );
    assert_eq!(app.final_ai_job_state(0), FinalAiJobState::Waiting);
    assert!(app.final_ai_pending.is_empty());
}

#[cfg(windows)]
#[test]
fn user_registry_handler_preserves_add_rename_and_invalidates_deleted_results_in_all_contexts() {
    use crate::ai::model_catalog::{UpscaleModelRef, UserModelId};
    use crate::ai::user_upscale_registry::{RegistryEvent, snapshot_for_test};
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    let model = UpscaleModelRef::User(UserModelId([1; 16]));
    app.settings.global_preset.upscale_model = Some(model.as_saved());
    app.settings.retained_final_ai_cache_max_entries = 8;
    app.settings.retained_final_ai_cache_max_mib = 8;
    app.accept_user_registry_update(Arc::new(snapshot_for_test("Original")), vec![]);

    fn seed(
        owner: &mut App,
        ctx: &egui::Context,
        model: UpscaleModelRef,
    ) -> (
        FinalAiKey,
        FinalCompositeKey,
        Arc<AtomicBool>,
        Arc<egui::ColorImage>,
        u64,
    ) {
        let key = ai_key(owner);
        let mut result = ai_entry();
        result.info.upscale_model = Some(model);
        let pixels = result.pixels.clone();
        owner.final_ai_cache.insert(key, result);
        assert!(owner.insert_retained_final_ai(0, key, [4, 6], pixels.clone()));
        let mut request = pending();
        request.retained_key = owner.retained_final_ai_key_for(0, key, [4, 6]);
        request.retained_epoch = owner.retained_final_ai_epoch;
        let cancel = request.cancel.clone();
        owner.final_ai_pending.insert(key, request);
        let composite_key = owner.final_composite_key_for_pixels(
            owner.current_edit_result_key(0),
            [4, 6],
            owner.effective_params(0),
        );
        let texture = ctx.load_texture(
            "user-registry-final",
            (*pixels).clone(),
            DISPLAY_IMAGE_TEXTURE_OPTIONS,
        );
        let mut composite = FinalCompositeEntry::raster(
            None,
            [4, 6],
            pixels.clone(),
            texture,
            DISPLAY_IMAGE_TEXTURE_OPTIONS,
            true,
        );
        composite.ai_applied = Some(FinalAiStages {
            denoise: false,
            upscale: true,
            info: crate::ai::upscale_selection::AiResultInfo {
                upscale_model: Some(model),
                ..Default::default()
            },
        });
        owner.final_composite_cache.insert(composite_key, composite);
        assert!(owner.current_final_composite_is_complete(0));
        (
            key,
            composite_key,
            cancel,
            pixels,
            owner.retained_final_ai_epoch,
        )
    }
    let main = seed(&mut app, &ctx, model);
    let sibling = app.build_window_context_for_test(1073, |owner| {
        owner.items = vec![GridItem::Image(PathBuf::from("C:/hud/user-sibling.png"))];
        owner.thumbnails = vec![ThumbnailState::Pending];
        owner.visible_indices = vec![0];
        let pixels = Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::WHITE));
        let tex = ctx.load_texture(
            "user-registry-sibling",
            (*pixels).clone(),
            DISPLAY_IMAGE_TEXTURE_OPTIONS,
        );
        owner.fs_cache.insert(
            0,
            FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels,
                source_dims: Some([4, 6]),
                load_seq: 0,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
    });
    let other = app
        .with_viewer_context(sibling, |owner| seed(owner, &ctx, model))
        .unwrap();
    for revision in [2, 3] {
        let mut snapshot = snapshot_for_test(if revision == 2 { "Original" } else { "Renamed" });
        snapshot.revision = revision;
        let mut added = snapshot.items[0].clone();
        added.id = UserModelId([2; 16]);
        snapshot.items.push(added);
        app.accept_user_registry_update(
            Arc::new(snapshot),
            vec![RegistryEvent::Published { deleted: None }],
        );
        assert_eq!(ai_key(&app), main.0);
        assert!(Arc::ptr_eq(&app.final_ai_cache[&main.0].pixels, &main.3));
        assert!(app.current_final_composite_is_complete(0));
        assert!(Arc::ptr_eq(&app.final_ai_pending[&main.0].cancel, &main.2));
        assert!(!main.2.load(Ordering::Acquire));
        app.with_viewer_context(sibling, |owner| {
            assert_eq!(ai_key(owner), other.0);
            assert!(Arc::ptr_eq(
                &owner.final_ai_cache[&other.0].pixels,
                &other.3
            ));
            assert!(owner.current_final_composite_is_complete(0));
            assert!(Arc::ptr_eq(
                &owner.final_ai_pending[&other.0].cancel,
                &other.2
            ));
            assert!(!other.2.load(Ordering::Acquire));
        })
        .unwrap();
    }
    let mut deleted = snapshot_for_test("Deleted");
    deleted.revision = 4;
    deleted.items.clear();
    app.accept_user_registry_update(
        Arc::new(deleted),
        vec![RegistryEvent::Published {
            deleted: Some(UserModelId([1; 16])),
        }],
    );
    fn reject_late(
        owner: &mut App,
        ctx: &egui::Context,
        old: &(
            FinalAiKey,
            FinalCompositeKey,
            Arc<AtomicBool>,
            Arc<egui::ColorImage>,
            u64,
        ),
    ) {
        assert!(old.2.load(Ordering::Acquire));
        assert!(!owner.current_final_composite_is_complete(0));
        assert!(!owner.is_idx_final_ai_done_or_skipped(0));
        assert!(!owner.final_ai_cache.contains_key(&old.0));
        assert!(!owner.final_composite_cache.contains_key(&old.1));
        assert!(!owner.final_ai_pending.contains_key(&old.0));
        assert!(!owner.has_retained_final_ai(0, old.0, [4, 6]));
        owner.final_ai_result_backlog.push(FinalAiResult::Ready {
            sana_input: None,
            diagnostic: None,
            job_id: 1,
            key: old.0,
            canonical_dims: None,
            retained_key: None,
            retained_source_stamp: crate::app::RetainedSourceStamp(None),
            retained_epoch: old.4,
            source_size: [4, 6],
            image: (*old.3).clone(),
            used_upscale: true,
            info: Default::default(),
        });
        owner.poll_final_ai(ctx);
        assert!(!owner.final_ai_cache.contains_key(&old.0));
        assert!(!owner.current_final_composite_is_complete(0));
        assert!(!owner.is_idx_final_ai_done_or_skipped(0));
    }
    reject_late(&mut app, &ctx, &main);
    app.with_viewer_context(sibling, |owner| reject_late(owner, &ctx, &other))
        .unwrap();
}

fn assert_job(app: &App, expected: FinalAiJobState, done: bool) {
    assert_eq!(app.final_ai_job_state(0), expected);
    assert_eq!(app.is_idx_final_ai_done_or_skipped(0), done);
}

#[test]
fn final_ai_status_job_states_preserve_done_or_skipped_and_exact_identity() {
    use FinalAiJobState as J;
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    assert_job(&app, J::Waiting, false);
    let key = ai_key(&app);
    let mut old_key = key;
    old_key.edit_key.source_gen = old_key.edit_key.source_gen.wrapping_add(1);
    app.final_ai_cache.insert(old_key, ai_entry());
    app.final_ai_pending.insert(old_key, pending());
    assert_job(&app, J::Waiting, false);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        DisplayedFinalAiState::Waiting
    );
    app.final_ai_pending.insert(key, pending());
    assert_job(&app, J::Running, false);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        DisplayedFinalAiState::Processing
    );
    app.final_ai_pending[&key]
        .cancel
        .store(true, Ordering::Relaxed);
    assert_job(&app, J::Waiting, false);
    app.final_ai_failed.insert(key);
    assert_job(&app, J::Failed, true);
    app.final_ai_cache.insert(key, ai_entry());
    assert_job(&app, J::Ready, true);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        DisplayedFinalAiState::Processing
    );
    app.final_ai_cache.remove(&key);
    assert!(app.insert_retained_final_ai(0, key, [4, 6], ai_entry().pixels));
    assert_job(&app, J::Ready, true);
    app.settings.global_preset.upscale_model = None;
    assert_job(&app, J::NotRequested, true);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        DisplayedFinalAiState::NotRequested
    );
    app.fs_cache.remove(&0);
    assert_job(&app, J::SourcePending, false);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        DisplayedFinalAiState::NotRequested
    );
}

#[test]
fn final_ai_status_displayed_uses_completed_provenance_and_actual_texture_dimensions() {
    use DisplayedFinalAiState as D;
    use NotAppliedReason as R;
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    let final_key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(0),
        [4, 6],
        app.effective_params(0),
    );
    let pixels = Arc::new(egui::ColorImage::filled([16, 24], egui::Color32::WHITE));
    let tex = ctx.load_texture(
        "hud-clamped-final",
        egui::ColorImage::filled([7, 9], egui::Color32::WHITE),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    app.bind_display_texture_identity(&tex, final_key.edit_key.item_id);
    let mut entry = FinalCompositeEntry::raster(
        None,
        [4, 6],
        pixels,
        tex,
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
        true,
    );
    entry.ai_applied = Some(FinalAiStages {
        info: Default::default(),
        denoise: false,
        upscale: true,
    });
    app.final_composite_cache.insert(final_key, entry);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::Applied {
            width: 7,
            height: 9,
            stages: FinalAiStages {
                info: Default::default(),
                denoise: false,
                upscale: true
            }
        }
    );
    let source = app.fs_cache.remove(&0).unwrap();
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::Applied {
            width: 7,
            height: 9,
            stages: FinalAiStages {
                info: Default::default(),
                denoise: false,
                upscale: true
            }
        }
    );
    app.final_composite_cache
        .get_mut(&final_key)
        .unwrap()
        .complete = false;
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::Waiting
    );
    let mut entry = app.final_composite_cache.remove(&final_key).unwrap();
    entry.complete = true;
    let mut stale_key = final_key;
    stale_key.params_hash ^= 1;
    app.final_composite_cache.insert(stale_key, entry);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::Waiting
    );
    let entry = app.final_composite_cache.remove(&stale_key).unwrap();
    app.final_composite_cache.insert(final_key, entry);
    app.final_composite_cache
        .get_mut(&final_key)
        .unwrap()
        .ai_applied = None;
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::NotApplied(R::Unavailable)
    );
    // Restore the source to let the existing failed-key owner be consulted.
    app.fs_cache.insert(0, source);
    let key = ai_key(&app);
    app.final_ai_failed.insert(key);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::NotApplied(R::Failed)
    );
    app.final_composite_cache.clear();
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::NotApplied(R::Failed)
    );
}

#[test]
fn final_ai_status_size_limit_animation_and_source_waiting() {
    use DisplayedFinalAiState as D;
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.ai_upscale_size_limit = Some(crate::ai::upscale::AiProcessSizeLimit::square(1));
    assert_job(&app, FinalAiJobState::OutOfRange, true);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::NotApplied(NotAppliedReason::SizeLimit)
    );
    app.fs_cache.insert(
        0,
        FsCacheEntry::Animated {
            stream: None,
            source_dims: None,
            frames: Vec::new(),
            current_frame: 0,
            frame_pixels: Vec::new(),
            playback: crate::fs_animation::AnimationPlayback::Paused,
            load_seq: 0,
        },
    );
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::NotApplied(NotAppliedReason::Animated)
    );
    app.settings.global_preset.upscale_model = None;
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::NotRequested
    );
    app.settings.global_preset.upscale_model = Some("realesr_general_v3".into());
    app.fs_cache.remove(&0);
    assert_job(&app, FinalAiJobState::SourcePending, false);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::Waiting
    );
}

#[test]
fn final_ai_status_original_display_overrides_ready_and_completed_ai() {
    use DisplayedFinalAiState as D;
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    let key = ai_key(&app);
    app.final_ai_cache.insert(key, ai_entry());
    assert_eq!(app.final_ai_job_state(0), FinalAiJobState::Ready);
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::Processing
    );
    app.analysis_mode = true;
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, true)),
        D::NotApplied(NotAppliedReason::OriginalShown)
    );
    app.analysis_mode = false;
    let _ = app.ensure_final_composite_texture(&ctx, 0).unwrap();
    assert!(matches!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
        D::Applied { .. }
    ));
    // Original comparison has the same display bypass, with no real key input.
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, true)),
        D::NotApplied(NotAppliedReason::OriginalShown)
    );
    app.settings.global_preset.upscale_model = None;
    assert_eq!(
        app.displayed_final_ai_state(0, app.fs_display_stage(0, true)),
        D::NotRequested
    );
}

#[test]
fn final_ai_status_stage_admission_is_shared_with_key_and_worker_selection() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.global_preset.denoise_model =
        Some(crate::ai::ModelKind::DenoiseRealplksr.as_str().into());
    app.settings.ai_upscale_size_limit = Some(crate::ai::upscale::AiProcessSizeLimit::square(1024));
    app.settings.ai_denoise_size_limit = Some(crate::ai::upscale::AiProcessSizeLimit::square(4096));
    let params = app.effective_params(0);
    for (size, expected) in [
        (
            // Limits are exclusive (`should_process_rect`), so stay below 1024.
            [1000, 1000],
            FinalAiStages {
                info: Default::default(),
                denoise: true,
                upscale: true,
            },
        ),
        (
            [1200, 1600],
            FinalAiStages {
                info: Default::default(),
                denoise: true,
                upscale: false,
            },
        ),
        (
            [5000, 5000],
            FinalAiStages {
                info: Default::default(),
                denoise: false,
                upscale: false,
            },
        ),
    ] {
        assert_eq!(app.final_ai_stages_in_range(params, size), expected);
        assert_eq!(
            app.final_ai_key_for_pixels(app.current_edit_result_key(0), size, params)
                .is_some(),
            expected.denoise || expected.upscale
        );
    }
    let source = egui::ColorImage::filled([1200, 1600], egui::Color32::WHITE);
    let selected = crate::ai::final_pipeline::select_final_ai_models(
        &source,
        params,
        app.settings.ai_feature_mode,
        app.settings.ai_upscale_limit(),
        app.settings.manga_upscale_size_limit,
        app.settings.ai_denoise_limit(),
        None,
        app.mangajanai_addon.snapshot(),
        crate::ai::upscale_slots::AdmittedUpscaleSelection::builtin(params.upscale_request()),
    )
    .unwrap();
    assert_eq!(
        selected.denoise,
        Some(crate::ai::ModelKind::DenoiseRealplksr)
    );
    assert_eq!(selected.upscale, None);
    // A result that did not upscale cannot acquire an upscale label later.
    assert_eq!(
        app.final_ai_result_stages(params, [1200, 1600], false, Default::default(),),
        FinalAiStages {
            info: Default::default(),
            denoise: true,
            upscale: false
        }
    );
    assert_eq!(
        app.final_ai_result_stages(params, [4, 6], false, Default::default(),),
        FinalAiStages {
            info: Default::default(),
            denoise: true,
            upscale: false
        }
    );
}

fn finish_effect_worker(app: &mut App, ctx: &egui::Context, ai_applied: bool) {
    let final_key = *app.final_effect_pending.keys().next().unwrap();
    let pending = app.final_effect_pending.get_mut(&final_key).unwrap();
    assert_eq!(pending.ai_applied.is_some(), ai_applied);
    let FinalEffectState::Computing(FinalEffectReceiver::Legacy(rx)) = &pending.state else {
        panic!("legacy worker expected")
    };
    let result = rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
    pending.state = FinalEffectState::CpuReady(FinalEffectReady::Legacy(result));
    app.poll_final_effects(ctx);
}

#[test]
fn final_ai_status_composite_records_selected_ai_base_for_sync_and_worker_paths() {
    for worker in [false, true] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        if worker {
            app.settings.global_preset.colorize.mode = crate::colorize::ColorizeMode::AllImages;
        }
        let key = ai_key(&app);
        app.final_ai_cache.insert(key, ai_entry());
        app.ensure_final_composite_texture(&ctx, 0);
        if worker {
            finish_effect_worker(&mut app, &ctx, true);
        }
        assert!(
            app.exact_complete_final_composite_entry(0)
                .unwrap()
                .1
                .ai_applied
                .is_some()
        );
        assert!(matches!(
            app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
            DisplayedFinalAiState::Applied {
                width: 8,
                height: 12,
                stages: FinalAiStages {
                    info: _,
                    denoise: false,
                    upscale: true
                }
            }
        ));
    }
}

#[test]
fn final_ai_status_denoise_only_result_records_input_range_through_final_effect() {
    for worker in [false, true] {
        let ctx = egui::Context::default();
        let mut app = fixture_with_source_size(&ctx, [1200, 1600]);
        app.settings.global_preset.denoise_model =
            Some(crate::ai::ModelKind::DenoiseRealplksr.as_str().into());
        app.settings.ai_upscale_size_limit =
            Some(crate::ai::upscale::AiProcessSizeLimit::square(1024));
        app.settings.ai_denoise_size_limit =
            Some(crate::ai::upscale::AiProcessSizeLimit::square(4096));
        if worker {
            app.settings.global_preset.colorize.mode = crate::colorize::ColorizeMode::AllImages;
        }
        let key = app
            .final_ai_key_for_pixels(
                app.current_edit_result_key(0),
                [1200, 1600],
                app.effective_params(0),
            )
            .unwrap();
        let expected = Some(FinalAiStages {
            info: Default::default(),
            denoise: true,
            upscale: false,
        });
        app.final_ai_cache.insert(
            key,
            FinalAiEntry {
                sana_input: None,
                info: Default::default(),
                diagnostic_metadata: None,
                canonical_dims: None,
                source_size: [1200, 1600],
                pixels: ai_entry().pixels,
                used_upscale: false,
            },
        );
        app.ensure_final_composite_texture(&ctx, 0);
        if worker {
            let pending = app.final_effect_pending.values().next().unwrap();
            assert_eq!(pending.ai_applied, expected);
            finish_effect_worker(&mut app, &ctx, true);
        }
        assert_eq!(
            app.exact_complete_final_composite_entry(0)
                .unwrap()
                .1
                .ai_applied,
            expected
        );
        assert!(matches!(
            app.displayed_final_ai_state(0, app.fs_display_stage(0, false)),
            DisplayedFinalAiState::Applied {
                stages: FinalAiStages {
                    info: _,
                    denoise: true,
                    upscale: false
                },
                ..
            }
        ));
    }
}

#[test]
fn final_ai_status_composite_failed_and_no_key_bases_are_not_ai_applied() {
    for worker in [false, true] {
        for failed in [false, true] {
            let ctx = egui::Context::default();
            let mut app = fixture(&ctx);
            if worker {
                app.settings.global_preset.colorize.mode = crate::colorize::ColorizeMode::AllImages;
            }
            if failed {
                let key = ai_key(&app);
                app.final_ai_failed.insert(key);
            } else {
                app.settings.global_preset.upscale_model = None;
            }
            app.ensure_final_composite_texture(&ctx, 0);
            if worker {
                finish_effect_worker(&mut app, &ctx, false);
            }
            assert!(
                !app.exact_complete_final_composite_entry(0)
                    .unwrap()
                    .1
                    .ai_applied
                    .is_some()
            );
        }
    }
}

#[test]
fn mangajanai_hash_compatibility_and_availability_invalidation() {
    use crate::mangajanai_addon::{InstallationState, Snapshot};
    use std::hash::Hash;
    let snapshots = [
        Snapshot {
            generation: 0,
            state: InstallationState::Checking,
        },
        Snapshot::installed_for_test(1),
        Snapshot {
            generation: 2,
            state: InstallationState::Missing,
        },
        Snapshot {
            generation: 3,
            state: InstallationState::RemovalPending,
        },
    ];
    for mode in [
        crate::settings::AiFeatureMode::Disabled,
        crate::settings::AiFeatureMode::Light,
        crate::settings::AiFeatureMode::HighQuality,
    ] {
        let mut params = crate::adjustment::AdjustParams::default();
        for base in [None, Some("auto"), Some("realesr_general_v3")] {
            params.upscale_model = base.map(str::to_owned);
            // Shared runtime stream includes relevant limits, but no overlay state.
            let legacy = runtime_hash_with(|h| {
                params.brightness.to_bits().hash(h);
                params.contrast.to_bits().hash(h);
                params.gamma.to_bits().hash(h);
                params.saturation.to_bits().hash(h);
                params.temperature.to_bits().hash(h);
                params.black_point.hash(h);
                params.white_point.hash(h);
                params.midtone.to_bits().hash(h);
                params.auto_mode.map(|v| format!("{v:?}")).hash(h);
                params.upscale_model.hash(h);
                params.denoise_model.hash(h);
                mode.hash(h);
                test_size_limit_key(&params, mode, &snapshots[0]).hash(h);
            });
            for snapshot in &snapshots {
                assert_eq!(
                    hash_adjust_color_ai_params(
                        &params,
                        mode,
                        snapshot,
                        test_size_limit_key(&params, mode, snapshot)
                    ),
                    legacy
                );
            }
        }
        params.manga_upscale = Some("mono:auto".into());
        let keys: Vec<_> = snapshots
            .iter()
            .map(|state| {
                hash_adjust_color_ai_params(
                    &params,
                    mode,
                    state,
                    test_size_limit_key(&params, mode, state),
                )
            })
            .collect();
        assert_ne!(keys[0], keys[1]);
        assert_ne!(keys[1], keys[2]);
        assert_ne!(keys[0], keys[2]);
        assert_eq!(keys[2], keys[3]);
        let mut newer = snapshots[1].clone();
        newer.generation += 1;
        assert_eq!(
            hash_adjust_color_ai_params(
                &params,
                mode,
                &newer,
                test_size_limit_key(&params, mode, &newer)
            ),
            keys[1]
        );
    }
}

#[test]
fn mangajanai_checking_display_stays_provisional_until_scan_admission() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.global_preset.manga_upscale = Some("mono:auto".into());
    let params = app.effective_params(0).clone();
    let key = app
        .final_ai_key_for_pixels(app.current_edit_result_key(0), [4, 6], &params)
        .unwrap();
    assert_eq!(app.final_ai_job_state(0), FinalAiJobState::Waiting);
    assert!(app.maybe_start_final_ai(
        0,
        key,
        Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::WHITE)),
        params,
        true
    ));
    assert!(app.final_ai_pending.is_empty());
    assert!(!app.final_ai_failed.contains(&key));
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::InstallationState::Missing);
    let settled = app
        .final_ai_key_for_pixels(
            app.current_edit_result_key(0),
            [4, 6],
            app.effective_params(0),
        )
        .unwrap();
    assert_ne!(key, settled);
}

#[test]
fn mangajanai_pdf_retained_restores_exact_result_info_and_actual_raster_size() {
    use crate::ai::upscale_selection::{AiResultInfo, MangaUnavailable};
    let ctx = egui::Context::default();
    let mut app = fixture_with_source_size(&ctx, [2, 1761]);
    app.items[0] = GridItem::PdfPage {
        pdf_path: app.tmp.path().join("manga.pdf"),
        page_num: 0,
        content_type: Some(crate::pdf_loader::PdfPageContentType::Raster { w: 2, h: 1760 }),
    };
    app.settings.retained_final_ai_cache_max_entries = 8;
    app.settings.retained_final_ai_cache_max_mib = 8;
    app.settings.global_preset.manga_upscale = Some("all:2x".into());
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::InstallationState::Missing);
    let params = app.effective_params(0).clone();
    let size = [2, 1761];
    let key = app
        .final_ai_key_for_pixels(app.current_edit_result_key(0), size, &params)
        .unwrap();
    let retained = app.retained_final_ai_key_for(0, key, size).unwrap();
    let info = AiResultInfo {
        ai_colorize_skipped: false,
        upscale_size_limited: false,
        upscale_model: Some(crate::ai::ModelKind::UpscaleRealEsrGeneralV3.into()),
        manga_unavailable: Some(MangaUnavailable::NotInstalled),
        ..Default::default()
    };
    let pixels = Arc::new(egui::ColorImage::filled([4, 3522], egui::Color32::WHITE));
    assert!(app.insert_retained_pdf_final_ai_with_dimensions(
        0,
        retained,
        pixels.clone(),
        true,
        None,
        info
    ));
    let (restored_key, result, edit_size) = app
        .lookup_retained_pdf_final_ai(0, "mangajanai_test")
        .unwrap();
    assert_eq!(restored_key, key);
    assert_eq!(edit_size, size);
    assert_eq!(result.info, info);
    assert!(Arc::ptr_eq(&result.pixels, &pixels));
    assert_eq!(result.source_size, [2, 1761]);
}

#[test]
fn mangajanai_948_actual_display_and_prefetch_enqueue_freeze_sources_through_execution() {
    use crate::ai::trt_model_source::TrtModelSource;
    use crate::mangajanai_trt_addon::TrtEngineSnapshot;
    for priority in [AiJobPriority::Display, AiJobPriority::Prefetch] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        let (runtime, observed) = crate::ai::runtime::AiRuntime::observed_trt_for_test();
        app.ai_runtime_init =
            crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(Arc::new(runtime));
        let models = crate::mangajanai_addon::Snapshot::installed_at_for_test(
            1,
            &app.tmp.path().join("models"),
        );
        app.mangajanai_addon.set_state_for_test(models.state);
        app.mangajanai_addon
            .set_engine_state_for_test(TrtEngineSnapshot::usable_for_test(1).state);
        app.settings.global_preset.upscale_model = None;
        app.settings.global_preset.manga_upscale = Some("all:2x".into());
        app.fullscreen_idx = (priority == AiJobPriority::Display).then_some(0);
        // Keep the real queue producer/priority logic, but leave its consumer
        // stopped until after a later installation snapshot is published.
        app.ai_job_queue = Some(AiJobQueue {
            inner: Arc::new((
                std::sync::Mutex::new(AiJobQueueState {
                    display: Default::default(),
                    prefetch: Default::default(),
                    shutdown: false,
                }),
                std::sync::Condvar::new(),
            )),
        });
        let admitted = app.mangajanai_addon.snapshot_source().admitted();
        let kind = crate::ai::ModelKind::UpscaleMangaJaNai2x1200p;
        let expected = TrtModelSource::from_admitted(kind, &admitted).unwrap();
        let params = app.effective_params(0).clone();
        let pixels = Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::WHITE));
        let key = app
            .final_ai_key_for_pixels(app.current_edit_result_key(0), pixels.resolution(), &params)
            .unwrap();
        assert!(app.maybe_start_final_ai(
            0,
            key,
            pixels,
            params,
            priority == AiJobPriority::Display
        ));
        app.mangajanai_addon
            .set_engine_state_for_test(TrtEngineSnapshot::missing().state);
        let live = app.mangajanai_addon.snapshot_source().admitted();
        assert!(TrtModelSource::from_admitted(kind, &live).is_none());
        assert!(Arc::ptr_eq(&admitted.models, &live.models));
        let job = app
            .ai_job_queue
            .as_ref()
            .unwrap()
            .inner
            .0
            .lock()
            .unwrap()
            .pop_next()
            .unwrap();
        assert_eq!(job.priority, priority);
        assert!(Arc::ptr_eq(
            &admitted.engines,
            &job.selection.snapshot.engines
        ));
        assert_eq!(
            TrtModelSource::from_admitted(kind, &job.selection.snapshot),
            Some(expected.clone())
        );
        match run_final_ai_job(&job) {
            FinalAiResult::Ready {
                image,
                used_upscale,
                ..
            } => {
                assert!(used_upscale);
                assert_eq!(image.resolution(), [8, 12]);
            }
            _ => panic!("queued admitted MangaJaNai must execute on its original worker source"),
        }
        let sources = observed.lock().unwrap();
        assert!(
            sources.len() >= 2,
            "observe both model load and tile inference"
        );
        assert!(sources.iter().all(|source| source == &expected));
    }
}

#[test]
fn first_request_950_retained_display_hit_does_not_start_or_wait_for_trt() {
    use crate::ai::trt_worker_lifecycle::{TrtWorkerPhase, test_support};
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.global_preset.upscale_model = Some(
        crate::ai::ModelKind::UpscaleRealEsrganAnime6B
            .as_str()
            .into(),
    );
    app.settings.retained_final_ai_cache_max_entries = 8;
    app.settings.retained_final_ai_cache_max_mib = 8;
    let test_support::FakePipeline {
        owner,
        fail: _fail,
        infer_calls: infers,
        starts,
    } = test_support::fake_pipeline();
    let runtime =
        Arc::new(crate::ai::runtime::AiRuntime::empty_with_lifecycle_for_test(owner.clone()));
    app.ai_runtime_init = crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(runtime.clone());
    let key = ai_key(&app);
    let pixels = ai_entry().pixels;
    assert!(app.insert_retained_final_ai(0, key, [4, 6], pixels.clone()));
    assert!(!app.final_ai_cache.contains_key(&key));
    assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);

    for _ in 0..2 {
        let _texture_181 = app.ensure_final_composite_texture(&ctx, 0).unwrap();
        assert!(app.exact_complete_final_composite_entry(0).is_some());
        assert!(Arc::ptr_eq(&app.final_ai_cache[&key].pixels, &pixels));
        assert!(app.final_ai_pending.is_empty());
        assert!(app.ai_job_queue.is_none());
        assert!(!runtime.is_loaded(crate::ai::ModelKind::UpscaleRealEsrganAnime6B));
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
        assert_eq!(starts.load(Ordering::Acquire), 0);
        assert_eq!(infers.load(Ordering::Acquire), 0);
    }
}

#[test]
fn mangajanai_live_and_prefetch_jobs_resolve_after_the_same_color_adjustment() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::InstallationState::Missing);
    let params = crate::adjustment::AdjustParams {
        manga_upscale: Some("mono:auto".into()),
        saturation: -100.0,
        ..Default::default()
    };
    let raw = Arc::new(egui::ColorImage::filled([2, 1761], egui::Color32::RED));
    let adjusted = Arc::new(crate::adjustment::apply_adjustments_fast(&raw, &params));
    let key = app
        .final_ai_key_for_pixels(app.current_edit_result_key(0), raw.resolution(), &params)
        .unwrap();
    let mut outputs = Vec::new();
    for (priority, source, adjust_before_ai) in [
        (AiJobPriority::Display, adjusted.clone(), None),
        (AiJobPriority::Prefetch, raw, Some(params.clone())),
    ] {
        let job = AiJob {
            sana_source: None,
            diagnostic: None,
            canonical_dims: None,
            job_id: 925,
            key,
            priority,
            cancel: Arc::new(AtomicBool::new(false)),
            retained_key: None,
            retained_source_stamp: crate::app::RetainedSourceStamp(None),
            retained_epoch: 0,
            runtime: crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("no model is needed"),
            manager: app.ai_model_manager.clone(),
            source,
            adjust_before_ai,
            selection: crate::ai::upscale_selection::FinalAiSelection {
                upscale: crate::ai::upscale_slots::AdmittedUpscaleSelection::builtin(
                    params.upscale_request(),
                ),
                params: params.clone(),
                mode: app.settings.ai_feature_mode,
                upscale_limit: app.settings.ai_upscale_limit(),
                manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit {
                    long_edge_px: 4096,
                    short_edge_px: 2048,
                },
                denoise_limit: app.settings.ai_denoise_limit(),
                snapshot: app.mangajanai_addon.snapshot_source().admitted(),
            },
            _local_activity: app.local_ai_activity_lease(),
        };
        match run_final_ai_job(&job) {
            FinalAiResult::Ready {
                image,
                info,
                source_size,
                used_upscale,
                ..
            } => {
                assert_eq!(source_size, [2, 1761]);
                assert!(!used_upscale);
                assert!(info.note().is_some());
                outputs.push((image, info));
            }
            _ => panic!("valid completed fallback"),
        }
    }
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[0].0, *adjusted);
}

#[test]
fn final_ai_failed_runtime_admission_keeps_ordinary_fallback_complete_and_stable() {
    for overlay in [None, Some("future:8x")] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        app.settings.global_preset.manga_upscale = overlay.map(str::to_owned);
        app.ai_runtime_init =
            crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("known initialization failure");
        for _ in 0..2 {
            let _texture_182 = app.ensure_final_composite_texture(&ctx, 0).unwrap();
            let (_, entry) = app.exact_complete_final_composite_entry(0).unwrap();
            assert!(entry.ai_applied.is_none());
            assert!(app.final_ai_pending.is_empty());
            assert!(app.ai_job_queue.is_none());
        }
        let first = app
            .exact_complete_final_composite_entry(0)
            .unwrap()
            .1
            .texture
            .id();
        let _texture_183 = app.ensure_final_composite_texture(&ctx, 0).unwrap();
        assert_eq!(
            app.exact_complete_final_composite_entry(0)
                .unwrap()
                .1
                .texture
                .id(),
            first
        );
    }
}

#[test]
fn mangajanai_failed_runtime_admission_still_completes_an_overlay_only_note() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.global_preset.upscale_model = None;
    app.settings.global_preset.manga_upscale = Some("all:auto".into());
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::InstallationState::Missing);
    app.ai_runtime_init = crate::ai::runtime::AiRuntimeInitOwner::failed_for_test(
        "no runtime is needed for the unavailable overlay note",
    );
    let key = ai_key(&app);
    let _texture_184 = app.ensure_final_composite_texture(&ctx, 0).unwrap();
    assert!(app.final_ai_pending.contains_key(&key));
    let terminal = app
        .final_ai_rx
        .as_ref()
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("overlay-only worker terminal");
    assert!(
        matches!(&terminal, FinalAiResult::Ready { key: ready_key, used_upscale: false, info, .. }
        if *ready_key == key && info.upscale_model.is_none() && info.note().is_some())
    );
    app.final_ai_result_backlog.push(terminal);
    app.poll_final_ai(&ctx);
    assert!(app.final_ai_pending.is_empty());
    assert!(!app.final_ai_failed.contains(&key));
    assert!(app.final_ai_cache[&key].info.note().is_some());
    let _texture_185 = app.ensure_final_composite_texture(&ctx, 0).unwrap();
    assert!(
        app.exact_complete_final_composite_entry(0)
            .unwrap()
            .1
            .ai_applied
            .unwrap()
            .info
            .note()
            .is_some()
    );
}

#[test]
fn mangajanai_levels_display_prefetch_and_final_hashes_follow_both_scopes() {
    let snapshot = crate::mangajanai_addon::Snapshot::installed_for_test(1);
    let mode = crate::settings::AiFeatureMode::HighQuality;
    for overlay in [None, Some("all:2x"), Some("mono:2x"), Some("future:8x")] {
        let before = crate::adjustment::AdjustParams {
            manga_upscale: overlay.map(str::to_owned),
            ..Default::default()
        };
        let active = before.manga_overlay().is_some();
        let mut hashes = HashSet::new();
        for strength in [0, 1, 50, 100] {
            let after = crate::adjustment::AdjustParams {
                manga_levels_strength: strength,
                ..before.clone()
            };
            hashes.insert(hash_adjust_color_ai_params(
                &after,
                mode,
                &snapshot,
                test_size_limit_key(&after, mode, &snapshot),
            ));
            assert_eq!(
                hash_adjust_final_params(
                    &before,
                    mode,
                    false,
                    &snapshot,
                    test_size_limit_key(&before, mode, &snapshot)
                ) == hash_adjust_final_params(
                    &after,
                    mode,
                    false,
                    &snapshot,
                    test_size_limit_key(&after, mode, &snapshot)
                ),
                !active || strength == 100
            );
        }
        assert_eq!(hashes.len(), if active { 4 } else { 1 });
    }
}

#[test]
fn mangajanai_levels_retained_image_and_pdf_reject_stale_strength() {
    for pdf in [false, true] {
        for overlay in [None, Some("mono:2x"), Some("all:2x"), Some("future:8x")] {
            let ctx = egui::Context::default();
            let mut app = fixture(&ctx);
            if pdf {
                app.items[0] = GridItem::PdfPage {
                    pdf_path: app.tmp.path().join("levels.pdf"),
                    page_num: 0,
                    content_type: Some(crate::pdf_loader::PdfPageContentType::Raster {
                        w: 4,
                        h: 6,
                    }),
                };
            }
            app.settings.retained_final_ai_cache_max_entries = 8;
            app.settings.retained_final_ai_cache_max_mib = 8;
            app.settings.global_preset.manga_upscale = overlay.map(str::to_owned);
            let active = app.effective_params(0).manga_overlay().is_some();
            let old_key = ai_key(&app);
            let pixels = ai_entry().pixels;
            assert!(app.insert_retained_final_ai(0, old_key, [4, 6], pixels.clone()));
            let hit = app.lookup_retained_final_ai(0, old_key, [4, 6]).unwrap();
            assert!(Arc::ptr_eq(&hit.pixels, &pixels));
            app.settings.global_preset.manga_levels_strength = 0;
            let new_key = ai_key(&app);
            assert_eq!(old_key == new_key, !active);
            assert_eq!(
                app.lookup_retained_final_ai(0, new_key, [4, 6]).is_some(),
                !active
            );
            app.settings.global_preset.manga_levels_strength = 100;
            let restored_key = ai_key(&app);
            assert!(
                app.lookup_retained_final_ai(0, restored_key, [4, 6])
                    .is_some()
            );
        }
    }
}

#[test]
fn mangajanai_tolerance_display_and_prefetch_hash_changes_only_for_mono() {
    let snapshot = crate::mangajanai_addon::Snapshot::installed_for_test(1);
    let mode = crate::settings::AiFeatureMode::HighQuality;
    for overlay in [None, Some("all:2x"), Some("mono:2x")] {
        let before = crate::adjustment::AdjustParams {
            manga_upscale: overlay.map(str::to_owned),
            ..Default::default()
        };
        let mut after = before.clone();
        after.manga_mono_tolerance = 28;
        assert_eq!(
            hash_adjust_color_ai_params(
                &before,
                mode,
                &snapshot,
                test_size_limit_key(&before, mode, &snapshot)
            ) == hash_adjust_color_ai_params(
                &after,
                mode,
                &snapshot,
                test_size_limit_key(&after, mode, &snapshot)
            ),
            overlay != Some("mono:2x"),
        );
        assert_eq!(
            hash_adjust_final_params(
                &before,
                mode,
                false,
                &snapshot,
                test_size_limit_key(&before, mode, &snapshot)
            ) == hash_adjust_final_params(
                &after,
                mode,
                false,
                &snapshot,
                test_size_limit_key(&after, mode, &snapshot)
            ),
            overlay != Some("mono:2x"),
        );
    }
}

#[test]
fn manga_size_limit_checking_precedes_out_of_range_terminal() {
    use crate::ai::upscale::AiProcessSizeLimit;
    let ctx = egui::Context::default();
    let mut app = fixture_with_source_size(&ctx, [2, 6]);
    if let Some(FsCacheEntry::Static {
        pixels,
        source_dims,
        ..
    }) = app.fs_cache.get_mut(&0)
    {
        *pixels = Arc::new(egui::ColorImage::filled([2, 4096], egui::Color32::WHITE));
        *source_dims = Some([2, 4096]);
    }
    app.settings.global_preset.manga_upscale = Some("mono:2x".into());
    app.settings.manga_upscale_size_limit = AiProcessSizeLimit {
        long_edge_px: 4096,
        short_edge_px: 2048,
    };
    let params = app.effective_params(0).clone();
    let source = app.current_raw_source_pixels(0).unwrap();
    let key = app
        .final_ai_key_for_pixels(app.current_edit_result_key(0), source.resolution(), &params)
        .unwrap();
    assert_job(&app, FinalAiJobState::Waiting, false);
    assert!(app.maybe_start_final_ai(0, key, source, params, true));
    assert!(app.final_ai_pending.is_empty());
    assert!(app.ai_job_queue.is_none());
    assert!(app.exact_complete_final_composite_entry(0).is_none());
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::InstallationState::Missing);
    assert_job(&app, FinalAiJobState::OutOfRange, true);
}

#[test]
fn manga_size_limit_worker_rejection_is_ready_live_retained_and_stops_prefetch() {
    use crate::ai::upscale::AiProcessSizeLimit;
    use crate::ai::upscale_selection::FinalAiSelection;
    for pdf in [false, true] {
        let ctx = egui::Context::default();
        let mut app = fixture_with_source_size(&ctx, [2, 2048]);
        if pdf {
            app.items[0] = GridItem::PdfPage {
                pdf_path: PathBuf::from("C:/hud/limit.pdf"),
                page_num: 0,
                content_type: Some(crate::pdf_loader::PdfPageContentType::Raster { w: 2, h: 2048 }),
            };
        }
        app.settings.retained_final_ai_cache_max_entries = 8;
        app.settings.retained_final_ai_cache_max_mib = 8;
        app.settings.ai_upscale_size_limit = Some(AiProcessSizeLimit::square(2048));
        app.settings.manga_upscale_size_limit = AiProcessSizeLimit {
            long_edge_px: 4096,
            short_edge_px: 2048,
        };
        app.settings.global_preset.manga_upscale = Some("mono:2x".into());
        app.mangajanai_addon
            .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(1).state);
        let palette = [
            egui::Color32::RED,
            egui::Color32::GREEN,
            egui::Color32::BLUE,
            egui::Color32::WHITE,
            egui::Color32::BLACK,
        ];
        let source = Arc::new(egui::ColorImage::new(
            [2, 2048],
            (0..4096).map(|i| palette[i % palette.len()]).collect(),
        ));
        assert!(!crate::colorize::is_near_monochrome(&source, 12));
        // Replace the page with colored pixels admitted by its overlay candidate.
        if let Some(FsCacheEntry::Static { pixels, .. }) = app.fs_cache.get_mut(&0) {
            *pixels = source.clone();
        }
        let params = app.effective_params(0).clone();
        let key = app
            .final_ai_key_for_pixels(app.current_edit_result_key(0), source.resolution(), &params)
            .unwrap();
        let retained_key = app.retained_final_ai_key_for(0, key, source.resolution());
        let job = AiJob {
            sana_source: None,
            diagnostic: None,
            canonical_dims: None,
            job_id: 969,
            key,
            priority: AiJobPriority::Prefetch,
            cancel: Arc::new(AtomicBool::new(false)),
            retained_key,
            retained_source_stamp: crate::app::RetainedSourceStamp(None),
            retained_epoch: app.retained_final_ai_epoch,
            runtime: crate::ai::runtime::AiRuntimeInitOwner::failed_for_test(
                "rejected selection needs no runtime",
            ),
            manager: app.ai_model_manager.clone(),
            source: source.clone(),
            adjust_before_ai: None,
            selection: FinalAiSelection {
                upscale: crate::ai::upscale_slots::AdmittedUpscaleSelection::builtin(
                    params.upscale_request(),
                ),
                params: params.clone(),
                mode: app.settings.ai_feature_mode,
                upscale_limit: app.settings.ai_upscale_limit(),
                manga_upscale_limit: app.settings.manga_upscale_size_limit,
                denoise_limit: app.settings.ai_denoise_limit(),
                snapshot: app.mangajanai_addon.snapshot_source().admitted(),
            },
            _local_activity: app.local_ai_activity_lease(),
        };
        let result = run_final_ai_job(&job);
        assert!(
            matches!(&result,FinalAiResult::Ready {used_upscale:false,info,..} if info.upscale_size_limited)
        );
        let mut owner = pending();
        owner.job_id = 969;
        app.final_ai_pending.insert(key, owner);
        app.final_ai_result_backlog.push(result);
        app.poll_final_ai(&ctx);
        assert_job(&app, FinalAiJobState::Ready, true);
        assert!(app.final_ai_cache[&key].info.upscale_size_limited);
        assert!(!app.ai_will_apply_to(0));
        let _texture_186 = app.ensure_final_composite_texture(&ctx, 0).unwrap();
        assert_eq!(
            app.displayed_final_ai_state(0, crate::ui_fullscreen::FsDisplayStage::Final),
            DisplayedFinalAiState::NotApplied(NotAppliedReason::SizeLimit)
        );
        for _ in 0..2 {
            assert!(app.is_idx_final_ai_done_or_skipped(0));
            let _texture_187 = app.ensure_final_composite_texture(&ctx, 0).unwrap();
            assert!(app.final_ai_pending.is_empty());
            assert!(app.ai_job_queue.is_none());
        }
        app.final_ai_cache.clear();
        let restored = app
            .lookup_retained_final_ai(0, key, source.resolution())
            .unwrap();
        assert!(restored.info.upscale_size_limited);
        assert!(!restored.used_upscale);
        assert!(!app.ai_will_apply_to(0));
    }
}

#[test]
fn manga_size_limit_panorama_waits_for_resolution_and_keeps_denoise_stop() {
    use crate::ai::upscale::AiProcessSizeLimit;
    use crate::ai::upscale_selection::AiResultInfo;
    use crate::panorama::{
        PanoramaSettleDisabledReason as R, PanoramaSettlePolicy as P, SOURCE_KIND_FS,
    };
    for denoise in [false, true] {
        let ctx = egui::Context::default();
        let mut app = fixture_with_source_size(&ctx, [2, 2048]);
        app.settings.global_preset.manga_upscale = Some("mono:2x".into());
        app.settings.global_preset.denoise_model =
            denoise.then(|| crate::ai::ModelKind::DenoiseRealplksr.as_str().into());
        app.settings.ai_denoise_size_limit = Some(AiProcessSizeLimit::square(4096));
        app.mangajanai_addon
            .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(1).state);
        let key = app
            .final_ai_key_for_pixels(
                app.current_edit_result_key(0),
                [2, 2048],
                app.effective_params(0),
            )
            .unwrap();
        assert!(app.ai_will_apply_to(0));
        assert!(matches!(
            app.compute_settle_policy(0, SOURCE_KIND_FS),
            P::Disabled {
                reason: R::AiApplied
            }
        ));
        let pixels = app.current_raw_source_pixels(0).unwrap();
        app.final_ai_cache.insert(
            key,
            FinalAiEntry {
                sana_input: None,
                source_size: [2, 2048],
                pixels,
                used_upscale: false,
                info: AiResultInfo {
                    upscale_size_limited: true,
                    ..Default::default()
                },
                canonical_dims: None,
                diagnostic_metadata: None,
            },
        );
        assert_eq!(app.ai_will_apply_to(0), denoise);
        let policy = app.compute_settle_policy(0, SOURCE_KIND_FS);
        assert!(if denoise {
            matches!(
                policy,
                P::Disabled {
                    reason: R::AiApplied
                }
            )
        } else {
            matches!(policy, P::EnabledFromRaw)
        });
        if !denoise {
            // Other released stop reasons are independent of AI resolution.
            app.settings.global_preset.smart_sharpen = 50;
            assert!(matches!(
                app.compute_settle_policy(0, SOURCE_KIND_FS),
                P::Disabled {
                    reason: R::SmartSharpenApplied
                }
            ));
        }
    }
}

#[test]
fn manga_size_limit_pdf_native_redraw_zoom_and_convergence_keep_ordinary_limits() {
    use crate::ai::upscale::AiProcessSizeLimit;
    let ctx = egui::Context::default();
    let mut app = fixture_with_source_size(&ctx, [2, 1500]);
    app.fullscreen_idx = Some(0);
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(1).state);
    app.settings.ai_upscale_size_limit = Some(AiProcessSizeLimit::square(2048));
    app.settings.manga_upscale_size_limit = AiProcessSizeLimit {
        long_edge_px: 4096,
        short_edge_px: 2048,
    };
    let set_native = |app: &mut App, h| {
        app.items[0] = GridItem::PdfPage {
            pdf_path: PathBuf::from("C:/hud/native.pdf"),
            page_num: 0,
            content_type: Some(crate::pdf_loader::PdfPageContentType::Raster { w: 2, h }),
        };
    };
    set_native(&mut app, 3000);
    // All -> Mono must never leave a new native raster behind for a colored page.
    for overlay in [None, Some("all:2x"), Some("mono:2x")] {
        app.settings.global_preset.manga_upscale = overlay.map(str::to_owned);
        for zoom in [1.0, 2.0] {
            app.fs_zoom = zoom;
            assert_eq!(
                app.pdf_ai_native_render_long_edge(
                    0,
                    crate::pdf_loader::PdfPageContentType::Raster { w: 2, h: 3000 }
                ),
                None
            );
            assert!(!app.should_native_rerender_pdf_for_ai(0));
            assert!(!app.pdf_prefetch_should_defer_ai(0));
        }
    }
    set_native(&mut app, 2000);
    for overlay in [None, Some("all:2x"), Some("mono:2x")] {
        app.settings.global_preset.manga_upscale = overlay.map(str::to_owned);
        assert_eq!(
            app.pdf_ai_native_render_long_edge(
                0,
                crate::pdf_loader::PdfPageContentType::Raster { w: 2, h: 2000 }
            ),
            Some(2000)
        );
        for (height, pending) in [
            (1799, true),
            (1800, false),
            (2000, false),
            (2200, false),
            (2201, true),
        ] {
            if let Some(FsCacheEntry::Static {
                pixels,
                source_dims,
                ..
            }) = app.fs_cache.get_mut(&0)
            {
                *pixels = Arc::new(egui::ColorImage::filled([2, height], egui::Color32::WHITE));
                *source_dims = None;
            }
            app.fs_zoom = 1.0;
            assert_eq!(
                app.should_native_rerender_pdf_for_ai(0),
                pending,
                "{overlay:?} {height}"
            );
            assert_eq!(app.pdf_prefetch_should_defer_ai(0), pending);
            app.fs_zoom = 2.0;
            assert!(!app.should_native_rerender_pdf_for_ai(0));
            assert_eq!(app.pdf_prefetch_should_defer_ai(0), pending);
        }
    }
}

#[cfg(windows)]
#[test]
fn manga_size_limit_shared_keys_invalidate_sibling_ready_pending_failed_and_retained() {
    use crate::ai::upscale::AiProcessSizeLimit;
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx);
    app.settings.retained_final_ai_cache_max_entries = 8;
    app.settings.retained_final_ai_cache_max_mib = 8;
    app.settings.global_preset.manga_upscale = Some("mono:2x".into());
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(1).state);
    let sibling = app.build_window_context_for_test(969, |owner| {
        owner.items = vec![GridItem::Image(PathBuf::from("C:/hud/sibling.png"))];
        owner.thumbnails = vec![ThumbnailState::Pending];
        owner.visible_indices = vec![0];
    });
    let old = app
        .with_viewer_context(sibling, |owner| {
            let key = ai_key(owner);
            owner.final_ai_cache.insert(key, ai_entry());
            owner.final_ai_failed.insert(key);
            owner.final_ai_pending.insert(key, pending());
            assert!(owner.insert_retained_final_ai(0, key, [4, 6], ai_entry().pixels));
            let final_key = owner.final_composite_key_for_pixels(
                owner.current_edit_result_key(0),
                [4, 6],
                owner.effective_params(0),
            );
            (key, final_key)
        })
        .unwrap();
    app.settings.manga_upscale_size_limit = AiProcessSizeLimit::square(8192);
    app.with_viewer_context(sibling, |owner| {
        let new = ai_key(owner);
        assert_ne!(new, old.0);
        assert_ne!(
            owner.final_composite_key_for_pixels(
                owner.current_edit_result_key(0),
                [4, 6],
                owner.effective_params(0)
            ),
            old.1
        );
        assert!(!owner.final_ai_cache.contains_key(&new));
        assert!(!owner.final_ai_failed.contains(&new));
        assert!(!owner.final_ai_pending.contains_key(&new));
        assert!(!owner.has_retained_final_ai(0, new, [4, 6]));
        assert!(owner.final_ai_cache.contains_key(&old.0));
        assert!(owner.final_ai_pending.contains_key(&old.0));
        // A sibling without the overlay keeps its exact existing keys.
        owner.adjustment_page_params.insert(
            0,
            crate::adjustment::AdjustParams {
                upscale_model: Some("auto".into()),
                ..Default::default()
            },
        );
    })
    .expect("test viewer context must remain mounted");
    let unrelated = app
        .with_viewer_context(sibling, |owner| ai_key(owner))
        .unwrap();
    app.settings.manga_upscale_size_limit = AiProcessSizeLimit::square(4096);
    assert_eq!(
        app.with_viewer_context(sibling, |owner| ai_key(owner))
            .unwrap(),
        unrelated
    );
    // Ordinary and denoise limits also invalidate every context, fixing the old hole.
    app.settings.ai_upscale_size_limit = Some(AiProcessSizeLimit::square(4096));
    assert_ne!(
        app.with_viewer_context(sibling, |owner| ai_key(owner))
            .unwrap(),
        unrelated
    );
    app.with_viewer_context(sibling, |owner| {
        owner
            .adjustment_page_params
            .get_mut(&0)
            .unwrap()
            .denoise_model = Some(crate::ai::ModelKind::DenoiseRealplksr.as_str().into());
    })
    .expect("test viewer context must remain mounted");
    let before_denoise = app
        .with_viewer_context(sibling, |owner| ai_key(owner))
        .unwrap();
    app.settings.ai_denoise_size_limit = Some(AiProcessSizeLimit::square(4096));
    assert_ne!(
        app.with_viewer_context(sibling, |owner| ai_key(owner))
            .unwrap(),
        before_denoise
    );
}
