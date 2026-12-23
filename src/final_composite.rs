//! 静止画の最終合成で App / remote adapter が共有する解決・worker 実行層。
//!
//! source の選択・編集結果の materialize・final AI・cache / worker ownership・GPU upload は
//! adapter 側の責務とする。この module は解決済みの CPU 段と Sana サービスへの受付を
//! worker 上で実行し、推論自体とセッションの所有は Sana サービスに任せる。

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use eframe::egui;

#[path = "colorize_statistics.rs"]
mod colorize_statistics;
pub(crate) use colorize_statistics::{
    ColorizeAiState, ColorizeStatistics, should_suggest_tone_conversion,
};

use crate::ai::sana_colorize::{
    AiColorizeResult,
    compose::{AiCompose, compose_ai},
    input::SanaInput,
    service::{
        Admission, AiColorizeTicket, ClosedReason, Priority, SanaColorizeService,
        SubscriptionPriority, TicketState, Waker,
    },
    tags::AiColorizeTags,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AiColorizeAvailability {
    pub(crate) kind: AiColorizeAvailabilityKind,
    pub(crate) revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub(crate) enum AiColorizeAvailabilityKind {
    Ready,
    Checking,
    NotInstalled,
    RemovalPending,
    DirectMlUnavailable(String),
    ModeRestricted,
    Suspended,
    WorkerStopped,
    Remote,
}

impl AiColorizeAvailability {
    pub(crate) fn from_admission(admission: &Admission, revision: u64) -> Self {
        let kind = match admission {
            Admission::Accepting(_) => AiColorizeAvailabilityKind::Ready,
            Admission::Suspended(_) => AiColorizeAvailabilityKind::Suspended,
            Admission::Closed(reason) => match reason {
                ClosedReason::Checking => AiColorizeAvailabilityKind::Checking,
                ClosedReason::NotInstalled => AiColorizeAvailabilityKind::NotInstalled,
                ClosedReason::RemovalPending => AiColorizeAvailabilityKind::RemovalPending,
                ClosedReason::ModeRestricted => AiColorizeAvailabilityKind::ModeRestricted,
                ClosedReason::DirectMlUnavailable(reason) => {
                    AiColorizeAvailabilityKind::DirectMlUnavailable(reason.clone())
                }
                ClosedReason::WorkerStopped | ClosedReason::Shutdown => {
                    AiColorizeAvailabilityKind::WorkerStopped
                }
            },
        };
        Self { kind, revision }
    }
}

/// Input is always derived from pixels before tone correction and final AI.
#[derive(Clone)]
pub(crate) enum SanaInputSource {
    Ready(Arc<SanaInput>),
    FromEdit(Arc<egui::ColorImage>),
    FromEditInWorker,
}

#[derive(Clone)]
pub(crate) enum AiColorizeWait {
    NonBlocking {
        priority: SubscriptionPriority,
        waker: Option<Waker>,
    },
    // Exported/copied pixels wait on the worker with their operation's cancellation token.
    Blocking {
        cancel: Arc<AtomicBool>,
    },
}

#[derive(Clone)]
pub(crate) enum AiColorizeStage {
    NotApplicable,
    Run {
        input: SanaInputSource,
        tags: AiColorizeTags,
        mix: u8,
        compose: AiCompose,
        service: Arc<SanaColorizeService>,
        wait: AiColorizeWait,
    },
    Skipped(AiColorizeAvailability),
    /// A cached inference input, still subject to this plan's applicability.
    Reuse {
        result: Arc<AiColorizeResult>,
        mix: u8,
        compose: AiCompose,
    },
    /// Finishing reuses the normal final-effect worker and never resubmits.
    Finish {
        result: Arc<AiColorizeResult>,
        mix: u8,
        compose: AiCompose,
    },
}

#[derive(Clone)]
pub(crate) enum AiColorizeOutcome {
    NotApplicable,
    Applied(Arc<AiColorizeResult>),
    Pending {
        ticket: AiColorizeTicket,
        base: Arc<egui::ColorImage>,
    },
    Skipped(AiColorizeAvailability),
    Failed(String),
}

/// ページ個別、現在地の標準、global の順で有効パラメータを解決する。
///
/// App の index・お気に入り探索・DB には依存せず、各 adapter が取得済みの値だけを渡す。
///
/// 現在地の標準は closure で受ける。ページ個別があるときに祖先お気に入りを探索しないのは
/// 呼び出し側の性能契約であり、この関数が毎フレーム呼ばれる経路にいる以上ここで守る。
pub(crate) fn resolve_effective_params<'a>(
    page: Option<&'a crate::adjustment::AdjustParams>,
    location_default: impl FnOnce() -> Option<&'a crate::adjustment::AdjustParams>,
    global_default: &'a crate::adjustment::AdjustParams,
) -> &'a crate::adjustment::AdjustParams {
    page.or_else(location_default).unwrap_or(global_default)
}

/// Select the deepest ancestor favorite that owns adjustment defaults.
///
/// App supplies an index-derived path; remote supplies the request path.
/// `has_default` keeps storage ownership in each adapter.
pub(crate) fn active_favorite_default_id_for_path(
    path: &std::path::Path,
    favorites: &[crate::settings::FavoriteEntry],
    excluded_id: Option<uuid::Uuid>,
    has_default: impl Fn(uuid::Uuid) -> bool,
) -> Option<uuid::Uuid> {
    let mut best: Option<uuid::Uuid> = None;
    let mut best_len = 0usize;
    for favorite in favorites {
        if excluded_id == Some(favorite.id)
            || !has_default(favorite.id)
            || !crate::search_index_db::is_under(path, &favorite.path)
        {
            continue;
        }
        let len = favorite.path.as_os_str().len();
        if best.is_none() || len > best_len {
            best = Some(favorite.id);
            best_len = len;
        }
    }
    best
}
/// 選択・materialize 済み source に残っている最終 CPU 段の実行計画。
///
/// 適用順は `tone -> smart sharpen -> colorize -> Creative LUT -> post_filter`。
/// final AI は tone と smart sharpen の間にある独立 worker/cache 層なので含めない。
/// source が raw か edit result かという選択も adapter が executor 呼び出し前に確定する。
#[derive(Clone)]
pub(crate) struct FinalCompositePlan {
    /// AI を使わない先読みなど、source がまだ色調補正前の経路だけ `Some`。
    pub(crate) adjust_before_effect: Option<crate::adjustment::AdjustParams>,
    /// AI の実行結果 (`used_upscale`) まで解決した有効強度。
    pub(crate) smart_sharpen: u8,
    pub(crate) colorize: crate::colorize::ColorizeParams,
    pub(crate) ai_colorize: AiColorizeStage,
    /// 直前の rendition が出した適用可否。`MonochromeOnly` の判定は走査が重いので、
    /// 同じ画像で答えが出ているときは再計算しない (master の final effect と同じ規則)。
    pub(crate) colorize_applicable_override: Option<ColorizeApplicability>,
    /// 選択 id ではなく、adapter が解決済みの immutable LUT と強度。
    pub(crate) creative_lut: Option<(crate::creative_lut::SharedCreativeLut, f32)>,
    pub(crate) post_filter: crate::adjustment::PostFilter,
}

impl FinalCompositePlan {
    pub(crate) fn needs_nearest_sampler(&self) -> bool {
        self.post_filter.needs_nearest_sampler()
    }

    /// Called on the edit worker, before tone correction or final AI transforms.
    pub(crate) fn resolve_sana_input_from_edit(&mut self, edit: &Arc<egui::ColorImage>) {
        if let AiColorizeStage::Run { input, .. } = &mut self.ai_colorize
            && matches!(input, SanaInputSource::FromEditInWorker)
        {
            *input = SanaInputSource::Ready(Arc::new(SanaInput::from_edit_result_with_kind(
                edit,
                self.colorize
                    .method
                    .ai_model()
                    .expect("AI input requires an AI method"),
            )));
        }
    }
}

/// One classification, including the value that produced its decision.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ColorizeApplicability {
    pub(crate) applies: bool,
    /// The residual used by the classifier, absent when classification is unnecessary.
    pub(crate) p95_residual: Option<f32>,
}

impl ColorizeApplicability {
    pub(crate) fn monochrome(p95_residual: f32, tolerance: u8) -> Self {
        Self {
            applies: crate::colorize::is_near_monochrome_residual(p95_residual, tolerance),
            p95_residual: Some(p95_residual),
        }
    }
}

/// Reuse a prior rendition's decision only for MonochromeOnly, preserving its residual.
pub(crate) fn final_composite_colorize_applicability(
    colorize: &crate::colorize::ColorizeParams,
    applicable_override: Option<ColorizeApplicability>,
    source: &egui::ColorImage,
) -> ColorizeApplicability {
    match colorize.mode {
        crate::colorize::ColorizeMode::MonochromeOnly => applicable_override.unwrap_or_else(|| {
            ColorizeApplicability::monochrome(
                crate::colorize::near_monochrome_p95_residual(source),
                colorize.mono_tolerance,
            )
        }),
        _ => ColorizeApplicability {
            applies: crate::colorize::should_apply(source, colorize),
            p95_residual: None,
        },
    }
}

/// Build the final CPU plan when the adapter does not execute final AI.
/// App and Remote both use the effective smart-sharpen strength without upscale.
pub(crate) fn build_final_composite_plan_without_ai(
    params: &crate::adjustment::AdjustParams,
    creative_lut: Option<(crate::creative_lut::SharedCreativeLut, f32)>,
) -> FinalCompositePlan {
    FinalCompositePlan {
        adjust_before_effect: (!params.is_color_identity()).then(|| params.clone()),
        smart_sharpen: params.effective_smart_sharpen(false),
        colorize: params.colorize.clone(),
        ai_colorize: AiColorizeStage::NotApplicable,
        colorize_applicable_override: None,
        creative_lut,
        post_filter: params.post_filter,
    }
}

/// Build the remaining final CPU plan after final AI has consumed the tone stage.
/// `used_upscale` is part of smart-sharpen's effective-value rule and therefore must be
/// supplied from the actual executor result, not inferred again from requested settings.
pub(crate) fn build_final_composite_plan_after_ai(
    params: &crate::adjustment::AdjustParams,
    creative_lut: Option<(crate::creative_lut::SharedCreativeLut, f32)>,
    used_upscale: bool,
) -> FinalCompositePlan {
    FinalCompositePlan {
        adjust_before_effect: None,
        smart_sharpen: params.effective_smart_sharpen(used_upscale),
        colorize: params.colorize.clone(),
        ai_colorize: AiColorizeStage::NotApplicable,
        colorize_applicable_override: None,
        creative_lut,
        post_filter: params.post_filter,
    }
}

pub(crate) enum FinalCompositeResult {
    Ready {
        pixels: Arc<egui::ColorImage>,
        elapsed_ms: f64,
        timing: FinalCompositeTiming,
        ai_colorize: AiColorizeOutcome,
    },
    Cancelled,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FinalCompositeTiming {
    pub(crate) adjust_ms: f64,
    pub(crate) sharpen_ms: f64,
    pub(crate) colorize_check_ms: f64,
    pub(crate) colorize_apply_ms: f64,
    pub(crate) creative_lut_ms: f64,
    pub(crate) post_filter_ms: f64,
    /// Computed once from the final worker output, never by the paint path.
    pub(crate) has_transparency: bool,
    pub(crate) colorize_applicability: ColorizeApplicability,
    /// Compatibility/performance observation of the decision above.
    pub(crate) colorize_applied: bool,
    /// Colorize-stage pixels only, before Creative LUT and post filters.
    pub(crate) colorize_stats: Option<ColorizeStatistics>,
    pub(crate) colorize_mode: crate::colorize::ColorizeMode,
    pub(crate) tone_method: crate::colorize::ToneDensityMethod,
    pub(crate) tone_radius: f32,
}

/// `FinalCompositePlan` を source pixels へ適用する共有 CPU executor。
///
/// この関数内の段順、cancel 境界、`should_apply` 判定は表示互換性の一部である。
pub(crate) fn execute_final_composite(
    source: Arc<egui::ColorImage>,
    plan: FinalCompositePlan,
    cancel: &AtomicBool,
) -> FinalCompositeResult {
    let started = std::time::Instant::now();
    let mut timing = FinalCompositeTiming {
        colorize_mode: plan.colorize.mode,
        tone_method: plan.colorize.tone_method,
        tone_radius: plan.colorize.tone_radius,
        ..FinalCompositeTiming::default()
    };
    if cancel.load(Ordering::Relaxed) {
        return FinalCompositeResult::Cancelled;
    }
    let stage_started = std::time::Instant::now();
    let adjusted = if let Some(params) = plan.adjust_before_effect.as_ref() {
        Arc::new(crate::adjustment::apply_adjustments_fast(&source, params))
    } else {
        source
    };
    timing.adjust_ms = stage_started.elapsed().as_secs_f64() * 1000.0;
    #[cfg(test)]
    crate::app::final_prepare::tests::worker_checkpoint(cancel);
    if cancel.load(Ordering::Relaxed) {
        return FinalCompositeResult::Cancelled;
    }
    let stage_started = std::time::Instant::now();
    let sharpened = if plan.smart_sharpen == 0 {
        adjusted
    } else {
        Arc::new(crate::adjustment::apply_final_smart_sharpen(
            &adjusted,
            plan.smart_sharpen,
        ))
    };
    timing.sharpen_ms = stage_started.elapsed().as_secs_f64() * 1000.0;
    if cancel.load(Ordering::Relaxed) {
        return FinalCompositeResult::Cancelled;
    }
    let stage_started = std::time::Instant::now();
    timing.colorize_applicability = final_composite_colorize_applicability(
        &plan.colorize,
        plan.colorize_applicable_override,
        &sharpened,
    );
    timing.colorize_applied = timing.colorize_applicability.applies;
    timing.colorize_check_ms = stage_started.elapsed().as_secs_f64() * 1000.0;
    let stage_started = std::time::Instant::now();
    let mut lut_applied = false;
    let reusing = matches!(&plan.ai_colorize, AiColorizeStage::Reuse { .. });
    let (colorized, ai_colorize) = if matches!(&plan.ai_colorize, AiColorizeStage::Finish { .. })
        || (timing.colorize_applicability.applies && plan.colorize.method.is_ai())
    {
        match execute_ai_colorize_stage(Arc::clone(&sharpened), plan.ai_colorize, cancel) {
            Some(result) => result,
            None => return FinalCompositeResult::Cancelled,
        }
    } else if timing.colorize_applicability.applies {
        let pixels =
            match crate::colorize::apply_applicable_with_cancel(&sharpened, &plan.colorize, cancel)
            {
                Some(image) => Arc::new(image),
                None => return FinalCompositeResult::Cancelled,
            };
        lut_applied = true;
        (pixels, AiColorizeOutcome::NotApplicable)
    } else {
        (Arc::clone(&sharpened), AiColorizeOutcome::NotApplicable)
    };
    timing.colorize_stats = Some(ColorizeStatistics::measure(
        &sharpened,
        &colorized,
        plan.colorize.method,
        ColorizeAiState::from(&ai_colorize),
        lut_applied,
    ));
    if reusing && crate::perf::is_enabled() {
        crate::perf::event(
            "ai_colorize",
            "reuse",
            None,
            0,
            &[
                ("applies", timing.colorize_applicability.applies.into()),
                ("pixels", colorized.pixels().len().into()),
            ],
        );
    }
    drop(sharpened);
    timing.colorize_apply_ms = stage_started.elapsed().as_secs_f64() * 1000.0;
    finish_composite_tail(
        colorized,
        plan.creative_lut,
        plan.post_filter,
        ai_colorize,
        started,
        timing,
        cancel,
    )
}

/// Returns None only for caller cancellation. Terminal service stops remain a
/// displayable white/black result with a terminal outcome, never a new request.
fn execute_ai_colorize_stage(
    base: Arc<egui::ColorImage>,
    stage: AiColorizeStage,
    cancel: &AtomicBool,
) -> Option<(Arc<egui::ColorImage>, AiColorizeOutcome)> {
    let (input, tags, mix, compose, service, wait) = match stage {
        AiColorizeStage::NotApplicable => return Some((base, AiColorizeOutcome::NotApplicable)),
        AiColorizeStage::Skipped(availability) => {
            return Some((base, AiColorizeOutcome::Skipped(availability)));
        }
        AiColorizeStage::Finish {
            result,
            mix,
            compose,
        }
        | AiColorizeStage::Reuse {
            result,
            mix,
            compose,
        } => {
            let pixels = Arc::new(compose_ai(compose, &base, &result, mix));
            return Some((pixels, AiColorizeOutcome::Applied(result)));
        }
        AiColorizeStage::Run {
            input,
            tags,
            mix,
            compose,
            service,
            wait,
        } => (input, tags, mix, compose, service, wait),
    };
    let input = match input {
        SanaInputSource::Ready(input) => {
            if input.kind != service.input_kind() {
                crate::logger::log(format!(
                    "[AI colorize] page input kind mismatch: input={:?}, plan={:?}",
                    input.kind,
                    service.input_kind()
                ));
                debug_assert_eq!(
                    input.kind,
                    service.input_kind(),
                    "AI input kind must match its plan"
                );
                return Some((base, AiColorizeOutcome::NotApplicable));
            }
            input
        }
        SanaInputSource::FromEdit(edit) => Arc::new(SanaInput::from_edit_result_with_kind(
            &edit,
            service.input_kind(),
        )),
        SanaInputSource::FromEditInWorker => {
            return Some((
                base,
                AiColorizeOutcome::Failed(
                    "AI colorize input was not resolved at the edit boundary".into(),
                ),
            ));
        }
    };
    if cancel.load(Ordering::Relaxed)
        || matches!(&wait, AiColorizeWait::Blocking { cancel } if cancel.load(Ordering::Acquire))
    {
        return None;
    }
    let key = service.key_for(&input, tags);
    let (admission, revision) = service.admission_snapshot();
    if !matches!(admission, Admission::Accepting(_)) {
        return Some((
            base,
            AiColorizeOutcome::Skipped(AiColorizeAvailability::from_admission(
                &admission, revision,
            )),
        ));
    }
    let trace_priority = match &wait {
        AiColorizeWait::NonBlocking { priority, .. } => Some(priority),
        AiColorizeWait::Blocking { .. } => None,
    };
    let cached = service
        .lookup_memory_with_priority(key, trace_priority)
        .or_else(|| service.lookup_disk_with_priority(key, trace_priority));
    let outcome = if let Some(result) = cached {
        AiColorizeOutcome::Applied(result)
    } else {
        let (priority, waker) = match &wait {
            AiColorizeWait::NonBlocking { priority, waker } => (priority.clone(), waker.clone()),
            AiColorizeWait::Blocking { .. } => (service.priority_owner(Priority::Background), None),
        };
        let ticket = service.submit(key, input, tags, priority, waker);
        // submit can synchronously publish Ready/Failed/Rejected. Only Waiting
        // owns a Pending base; otherwise compose or terminate on this worker.
        let state = match &wait {
            AiColorizeWait::NonBlocking { .. } => ticket.state(),
            AiColorizeWait::Blocking { cancel } => ticket.wait_blocking(cancel).ok()?,
        };
        match state {
            TicketState::Ready(result) => AiColorizeOutcome::Applied(result),
            TicketState::Waiting => AiColorizeOutcome::Pending {
                ticket,
                base: Arc::clone(&base),
            },
            TicketState::Failed(reason) => AiColorizeOutcome::Failed(reason),
            TicketState::Cancelled(admission) | TicketState::Rejected(admission) => {
                AiColorizeOutcome::Skipped(AiColorizeAvailability::from_admission(
                    &admission,
                    service.revision(),
                ))
            }
        }
    };
    let pixels = if let AiColorizeOutcome::Applied(result) = &outcome {
        Arc::new(compose_ai(compose, &base, result, mix))
    } else {
        base
    };
    Some((pixels, outcome))
}

fn finish_composite_tail(
    colorized: Arc<egui::ColorImage>,
    creative_lut: Option<(crate::creative_lut::SharedCreativeLut, f32)>,
    post_filter: crate::adjustment::PostFilter,
    ai_colorize: AiColorizeOutcome,
    started: std::time::Instant,
    mut timing: FinalCompositeTiming,
    cancel: &AtomicBool,
) -> FinalCompositeResult {
    if cancel.load(Ordering::Relaxed) {
        return FinalCompositeResult::Cancelled;
    }
    let stage_started = std::time::Instant::now();
    let lut_applied = if let Some((lut, strength)) = creative_lut {
        Arc::new(crate::creative_lut::apply_to_color_image(
            &colorized, &lut, strength,
        ))
    } else {
        colorized
    };
    timing.creative_lut_ms = stage_started.elapsed().as_secs_f64() * 1000.0;
    if cancel.load(Ordering::Relaxed) {
        return FinalCompositeResult::Cancelled;
    }
    let stage_started = std::time::Instant::now();
    let pixels = if post_filter != crate::adjustment::PostFilter::None {
        Arc::new(crate::post_filter::apply(&lut_applied, post_filter))
    } else {
        lut_applied
    };
    timing.post_filter_ms = stage_started.elapsed().as_secs_f64() * 1000.0;
    if cancel.load(Ordering::Relaxed) {
        FinalCompositeResult::Cancelled
    } else {
        timing.has_transparency = pixels.pixels().iter().any(|pixel| pixel.a() != 255);
        FinalCompositeResult::Ready {
            pixels,
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            timing,
            ai_colorize,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ai_colorize_plan() -> FinalCompositePlan {
        let mut params = crate::adjustment::AdjustParams::default();
        params.colorize.method = crate::colorize::ColorizeMethod::Ai;
        params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
        build_final_composite_plan_without_ai(&params, None)
    }

    #[test]
    fn ai_colorize_unconnected_or_skipped_stage_never_applies_lut() {
        let source = Arc::new(egui::ColorImage::filled(
            [2, 2],
            egui::Color32::from_gray(110),
        ));
        let availability = AiColorizeAvailability {
            kind: AiColorizeAvailabilityKind::Remote,
            revision: 4,
        };
        for stage in [
            AiColorizeStage::NotApplicable,
            AiColorizeStage::Skipped(availability.clone()),
        ] {
            let mut plan = ai_colorize_plan();
            plan.ai_colorize = stage;
            let FinalCompositeResult::Ready {
                pixels,
                ai_colorize,
                timing,
                ..
            } = execute_final_composite(Arc::clone(&source), plan, &AtomicBool::new(false))
            else {
                panic!("uncancelled skip");
            };
            assert!(Arc::ptr_eq(&pixels, &source));
            let stats = timing.colorize_stats.expect("skipped stages are measured");
            assert_eq!(stats.method, crate::colorize::ColorizeMethod::Ai);
            assert_eq!(stats.ai_state, ColorizeAiState::from(&ai_colorize));
            assert!(!stats.lut_applied);
            assert!(matches!(
                ai_colorize,
                AiColorizeOutcome::NotApplicable | AiColorizeOutcome::Skipped(_)
            ));
        }
    }

    #[test]
    fn ai_colorize_v6_immediate_finish_and_blocking_share_pixels_and_key() {
        use crate::ai::sana_colorize::input::AiColorizeInputKind;
        use crate::colorize::ColorizeMethod;
        let base = Arc::new(egui::ColorImage::new(
            [3, 2],
            vec![
                egui::Color32::BLACK,
                egui::Color32::WHITE,
                egui::Color32::from_gray(120),
                egui::Color32::from_rgba_unmultiplied(90, 90, 90, 128),
                egui::Color32::TRANSPARENT,
                egui::Color32::from_gray(200),
            ],
        ));
        let result = Arc::new(AiColorizeResult {
            w: 2,
            h: 1,
            rgb: vec![210, 40, 75, 60, 180, 95],
        });
        for method in [
            ColorizeMethod::Ai,
            ColorizeMethod::LightV6Chroma,
            ColorizeMethod::LightV6Rgb,
        ] {
            let kind = method.ai_model().unwrap();
            let compose = method.ai_compose().unwrap();
            let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
                TicketState::Waiting,
                kind,
            );
            let input = Arc::new(SanaInput::from_edit_result_with_kind(&base, kind));
            let tags = AiColorizeTags::default();
            let key = service.key_for(&input, tags);
            service.seed_memory_for_test(key, Arc::clone(&result));
            let other_tags = AiColorizeTags { mood: 1, ..tags };
            if kind == AiColorizeInputKind::LightV6 {
                assert_eq!(key, service.key_for(&input, other_tags));
            } else {
                assert_ne!(key, service.key_for(&input, other_tags));
            }
            let expected = compose_ai(compose, &base, &result, 63);
            for route in 0..3 {
                let mut plan = ai_colorize_plan();
                plan.colorize.method = method;
                plan.post_filter = crate::adjustment::PostFilter::WarmTone;
                plan.ai_colorize = if route == 2 {
                    AiColorizeStage::Finish {
                        result: Arc::clone(&result),
                        mix: 63,
                        compose,
                    }
                } else {
                    AiColorizeStage::Run {
                        input: if route == 0 {
                            SanaInputSource::Ready(Arc::clone(&input))
                        } else {
                            SanaInputSource::FromEdit(Arc::clone(&base))
                        },
                        tags,
                        mix: 63,
                        compose,
                        service: Arc::clone(&service),
                        wait: if route == 0 {
                            AiColorizeWait::NonBlocking {
                                priority: service.priority_owner(Priority::Background),
                                waker: None,
                            }
                        } else {
                            AiColorizeWait::Blocking {
                                cancel: Arc::new(AtomicBool::new(false)),
                            }
                        },
                    }
                };
                let FinalCompositeResult::Ready {
                    pixels,
                    ai_colorize,
                    ..
                } = execute_final_composite(Arc::clone(&base), plan, &AtomicBool::new(false))
                else {
                    panic!("uncancelled route must complete");
                };
                let AiColorizeOutcome::Applied(applied) = ai_colorize else {
                    panic!("cached result must apply");
                };
                assert!(Arc::ptr_eq(&result, &applied));
                assert_eq!(
                    *pixels,
                    crate::post_filter::apply(&expected, crate::adjustment::PostFilter::WarmTone),
                    "{method:?}, route={route}"
                );
            }
        }
    }

    #[test]
    fn light_v6_blocking_executor_waits_for_inference_and_uses_rgb() {
        use crate::ai::sana_colorize::input::AiColorizeInputKind;
        let (service, entered, resume) =
            crate::ai::sana_colorize::service::gated_service_for_kind_for_test(
                AiColorizeInputKind::LightV6,
            );
        service.set_admission(Admission::Accepting("light-v6-blocking-test".into()));
        let edit = Arc::new(egui::ColorImage::filled(
            [8, 6],
            egui::Color32::from_gray(80),
        ));
        let base = Arc::new(egui::ColorImage::filled(
            [8, 6],
            egui::Color32::from_gray(120),
        ));
        let mut plan = ai_colorize_plan();
        plan.colorize.method = crate::colorize::ColorizeMethod::LightV6Rgb;
        plan.ai_colorize = AiColorizeStage::Run {
            input: SanaInputSource::FromEdit(edit),
            tags: Default::default(),
            mix: 100,
            compose: AiCompose::Rgb,
            service,
            wait: AiColorizeWait::Blocking {
                cancel: Arc::new(AtomicBool::new(false)),
            },
        };
        let worker_base = Arc::clone(&base);
        let worker = std::thread::spawn(move || {
            execute_final_composite(worker_base, plan, &AtomicBool::new(false))
        });
        entered
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        resume.send(()).unwrap();
        let FinalCompositeResult::Ready {
            pixels,
            ai_colorize: AiColorizeOutcome::Applied(result),
            ..
        } = worker.join().unwrap()
        else {
            panic!("blocking executor completes with the inferred result");
        };
        assert_eq!(*pixels, compose_ai(AiCompose::Rgb, &base, &result, 100));
        assert_ne!(*pixels, compose_ai(AiCompose::Chroma, &base, &result, 100));
    }

    #[test]
    fn light_v6_edit_worker_uses_plan_input_kind() {
        use crate::ai::sana_colorize::input::AiColorizeInputKind;
        let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
            TicketState::Waiting,
            AiColorizeInputKind::LightV6,
        );
        let edit = Arc::new(egui::ColorImage::filled(
            [8, 6],
            egui::Color32::from_rgb(80, 120, 200),
        ));
        let mut plan = ai_colorize_plan();
        plan.colorize.method = crate::colorize::ColorizeMethod::LightV6Rgb;
        plan.ai_colorize = AiColorizeStage::Run {
            input: SanaInputSource::FromEditInWorker,
            tags: Default::default(),
            mix: 100,
            compose: AiCompose::Rgb,
            service,
            wait: AiColorizeWait::Blocking {
                cancel: Arc::new(AtomicBool::new(false)),
            },
        };
        plan.resolve_sana_input_from_edit(&edit);
        let AiColorizeStage::Run {
            input: SanaInputSource::Ready(input),
            ..
        } = plan.ai_colorize
        else {
            panic!("worker must resolve input");
        };
        assert_eq!(
            *input,
            SanaInput::from_edit_result_with_kind(&edit, AiColorizeInputKind::LightV6)
        );
    }

    #[test]
    fn light_v6_ready_input_kind_mismatch_is_terminal() {
        use crate::ai::sana_colorize::input::AiColorizeInputKind;
        for kind in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
            let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
                TicketState::Waiting,
                kind,
            );
            let base = Arc::new(egui::ColorImage::filled(
                [4, 4],
                egui::Color32::from_gray(120),
            ));
            let wrong_kind = match kind {
                AiColorizeInputKind::Sana => AiColorizeInputKind::LightV6,
                AiColorizeInputKind::LightV6 => AiColorizeInputKind::Sana,
            };
            let stage = AiColorizeStage::Run {
                input: SanaInputSource::Ready(Arc::new(SanaInput::from_edit_result_with_kind(
                    &base, wrong_kind,
                ))),
                tags: Default::default(),
                mix: 100,
                compose: AiCompose::Rgb,
                service: Arc::clone(&service),
                wait: AiColorizeWait::Blocking {
                    cancel: Arc::new(AtomicBool::new(false)),
                },
            };
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                execute_ai_colorize_stage(Arc::clone(&base), stage, &AtomicBool::new(false))
            }));
            if cfg!(debug_assertions) {
                let panic = outcome
                    .err()
                    .expect("debug builds assert the broken invariant");
                let message = panic
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| panic.downcast_ref::<&str>().copied())
                    .expect("assertion panic contains text");
                assert!(
                    message.starts_with(
                        "assertion `left == right` failed: AI input kind must match its plan"
                    ),
                    "unexpected panic: {message}"
                );
            } else {
                let (pixels, outcome) = outcome.unwrap().unwrap();
                assert!(Arc::ptr_eq(&pixels, &base));
                assert!(matches!(outcome, AiColorizeOutcome::NotApplicable));
            }
            assert!(
                service.active_key_for_test().is_none(),
                "mismatch must never submit or rebuild input"
            );
        }
    }

    #[test]
    fn ai_colorize_worker_input_is_resolved_only_from_edit_boundary() {
        let (service, _) =
            crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
        let edit = Arc::new(egui::ColorImage::filled(
            [32, 32],
            egui::Color32::from_gray(80),
        ));
        let different_source = Arc::new(egui::ColorImage::filled(
            [32, 32],
            egui::Color32::from_gray(210),
        ));
        let mut plan = ai_colorize_plan();
        plan.ai_colorize = AiColorizeStage::Run {
            input: SanaInputSource::FromEditInWorker,
            tags: AiColorizeTags::default(),
            mix: 100,
            compose: AiCompose::Chroma,
            service,
            wait: AiColorizeWait::NonBlocking {
                priority: Priority::Background.into(),
                waker: None,
            },
        };
        let FinalCompositeResult::Ready { ai_colorize, .. } =
            execute_final_composite(different_source, plan.clone(), &AtomicBool::new(false))
        else {
            panic!("missing input is a terminal failure");
        };
        assert!(matches!(ai_colorize, AiColorizeOutcome::Failed(_)));
        plan.resolve_sana_input_from_edit(&edit);
        let AiColorizeStage::Run {
            input: SanaInputSource::Ready(input),
            ..
        } = plan.ai_colorize
        else {
            panic!("worker resolves edit input");
        };
        assert_eq!(*input, SanaInput::from_edit_result(&edit));
    }

    #[test]
    fn ai_colorize_finish_stage_matches_shared_finish_and_tail() {
        let base = Arc::new(egui::ColorImage::filled(
            [3, 2],
            egui::Color32::from_gray(120),
        ));
        let result = Arc::new(AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![200, 30, 80],
        });
        let lut = Arc::new(
            local_adjust_core::parse_cube_lut(
                "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n",
                "ai-colorize-finish-invert",
            )
            .expect("valid test LUT"),
        );
        let mut plan = ai_colorize_plan();
        plan.colorize.mode = crate::colorize::ColorizeMode::MonochromeOnly;
        plan.colorize.tone_method = crate::colorize::ToneDensityMethod::Fast;
        plan.colorize.tone_radius = 2.0;
        plan.colorize_applicable_override = Some(ColorizeApplicability::monochrome(0.0, 12));
        plan.creative_lut = Some((Arc::clone(&lut), 0.65));
        plan.post_filter = crate::adjustment::PostFilter::WarmTone;
        plan.ai_colorize = AiColorizeStage::Finish {
            result: Arc::clone(&result),
            mix: 63,
            compose: AiCompose::Chroma,
        };
        // Independent oracle keeps composition and both tail stages covered
        // after removing the unused second finishing executor.
        let colorized = crate::ai::sana_colorize::compose::compose(&base, &result, 63);
        let expected_stats = ColorizeStatistics::measure(
            &base,
            &colorized,
            crate::colorize::ColorizeMethod::Ai,
            ColorizeAiState::Applied,
            false,
        );
        let lut_applied = crate::creative_lut::apply_to_color_image(&colorized, &lut, 0.65);
        let expected = crate::post_filter::apply(&lut_applied, plan.post_filter);
        let actual = execute_final_composite(base, plan, &AtomicBool::new(false));
        let FinalCompositeResult::Ready {
            pixels: actual,
            ai_colorize: AiColorizeOutcome::Applied(actual_result),
            timing,
            ..
        } = actual
        else {
            panic!("finish stage applies");
        };
        assert!(Arc::ptr_eq(&actual_result, &result));
        assert_eq!(actual.pixels(), expected.pixels());
        assert_eq!(timing.colorize_stats, Some(expected_stats));
        assert!(timing.colorize_applied);
        assert_eq!(
            timing.colorize_mode,
            crate::colorize::ColorizeMode::MonochromeOnly
        );
        assert_eq!(timing.tone_method, crate::colorize::ToneDensityMethod::Fast);
        assert_eq!(timing.tone_radius, 2.0);
        assert!(!timing.has_transparency);
    }

    #[test]
    fn ai_colorize_final_worker_output_reports_transparency_for_immediate_and_finish() {
        let result = Arc::new(AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![200, 30, 80],
        });
        for alpha in [255, 254, 0] {
            for finishing in [false, true] {
                for post_filter in [
                    crate::adjustment::PostFilter::None,
                    crate::adjustment::PostFilter::WarmTone,
                ] {
                    // Transparency is deliberately only in the last pixel.
                    let mut source =
                        egui::ColorImage::filled([3, 2], egui::Color32::from_gray(120));
                    source.pixels_mut()[5] =
                        egui::Color32::from_rgba_unmultiplied(120, 120, 120, alpha);
                    let mut plan = ai_colorize_plan();
                    plan.post_filter = post_filter;
                    if finishing {
                        plan.ai_colorize = AiColorizeStage::Finish {
                            result: Arc::clone(&result),
                            mix: 63,
                            compose: AiCompose::Chroma,
                        };
                    }
                    let FinalCompositeResult::Ready { pixels, timing, .. } =
                        execute_final_composite(Arc::new(source), plan, &AtomicBool::new(false))
                    else {
                        panic!("uncancelled worker must complete");
                    };
                    assert_eq!(pixels.pixels()[5].a(), alpha);
                    assert_eq!(
                        timing.has_transparency,
                        alpha != 255,
                        "alpha={alpha}, finishing={finishing}, filter={post_filter:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn ai_colorize_blocking_caller_cancel_returns_cancelled() {
        let (service, _) =
            crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
        let base = Arc::new(egui::ColorImage::filled(
            [32, 32],
            egui::Color32::from_gray(100),
        ));
        let mut plan = ai_colorize_plan();
        plan.ai_colorize = AiColorizeStage::Run {
            input: SanaInputSource::FromEdit(Arc::clone(&base)),
            tags: AiColorizeTags::default(),
            mix: 100,
            compose: AiCompose::Chroma,
            service,
            wait: AiColorizeWait::Blocking {
                cancel: Arc::new(AtomicBool::new(true)),
            },
        };
        assert!(matches!(
            execute_final_composite(base, plan, &AtomicBool::new(false)),
            FinalCompositeResult::Cancelled
        ));
    }

    #[test]
    fn colorize_statistics_are_computed_with_perf_disabled_and_before_post_filter() {
        crate::perf::with_enabled_for_test(false, || {
            assert!(!crate::perf::is_enabled());
            let source = Arc::new(egui::ColorImage::filled(
                [3, 2],
                egui::Color32::from_gray(128),
            ));
            let mut params = crate::adjustment::AdjustParams::default();
            params.post_filter = crate::adjustment::PostFilter::WarmTone;
            let plan = build_final_composite_plan_without_ai(&params, None);
            let FinalCompositeResult::Ready { pixels, timing, .. } =
                execute_final_composite(source, plan, &AtomicBool::new(false))
            else {
                panic!("uncancelled worker must complete");
            };
            let stats = timing.colorize_stats.expect("perf disabled still measures");
            assert_eq!(stats.valid_samples, 6);
            assert_eq!(stats.mean_saturation, Some(0.0));
            assert_eq!(stats.colored_fraction, Some(0.0));
            assert_eq!(stats.midtone_fraction, Some(1.0));
            assert_eq!(stats.ai_state, ColorizeAiState::NotApplicable);
            assert!(!stats.lut_applied);
            assert!(pixels.pixels().iter().any(|pixel| pixel.r() != pixel.b()));
        });
    }

    #[test]
    fn colorize_statistics_applied_ai_counts_new_color_on_pure_black() {
        let base = Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::BLACK));
        let mut plan = ai_colorize_plan();
        plan.ai_colorize = AiColorizeStage::Finish {
            result: Arc::new(AiColorizeResult {
                w: 1,
                h: 1,
                rgb: vec![255, 0, 0],
            }),
            mix: 100,
            compose: AiCompose::Chroma,
        };
        let FinalCompositeResult::Ready {
            pixels,
            timing,
            ai_colorize,
            ..
        } = execute_final_composite(base, plan, &AtomicBool::new(false))
        else {
            panic!("uncancelled black-page finish");
        };
        assert!(matches!(ai_colorize, AiColorizeOutcome::Applied(_)));
        assert!(
            pixels
                .pixels()
                .iter()
                .all(|pixel| pixel.r() > pixel.g() && pixel.r() > pixel.b())
        );
        let stats = timing.colorize_stats.expect("black-page color is measured");
        assert_eq!(stats.valid_samples, 4);
        assert_eq!(stats.ai_state, ColorizeAiState::Applied);
        assert_eq!(stats.method, crate::colorize::ColorizeMethod::Ai);
        assert_eq!(stats.midtone_fraction, Some(0.0));
        assert_eq!(stats.colored_fraction, Some(1.0));
        assert!(
            stats
                .mean_saturation
                .is_some_and(|saturation| saturation >= 8.0)
        );
        assert!(!stats.lut_applied);
    }

    #[test]
    fn colorize_statistics_distinguish_pending_and_failed_ai_without_lut_fallback() {
        let base = Arc::new(egui::ColorImage::filled(
            [32, 32],
            egui::Color32::from_gray(100),
        ));
        let (gated, entered, resume) = crate::ai::sana_colorize::service::gated_service_for_test();
        gated.set_admission(Admission::Accepting("colorize-statistics-fixture".into()));
        let mut plan = ai_colorize_plan();
        plan.ai_colorize = AiColorizeStage::Run {
            input: SanaInputSource::FromEditInWorker,
            tags: Default::default(),
            mix: 100,
            compose: AiCompose::Chroma,
            service: Arc::clone(&gated),
            wait: AiColorizeWait::NonBlocking {
                priority: Priority::Background.into(),
                waker: None,
            },
        };
        // Final-effect executors require the caller's pre-tone edit input to
        // be resolved, just as the real edit worker does before executing.
        plan.resolve_sana_input_from_edit(&base);
        assert!(matches!(
            &plan.ai_colorize,
            AiColorizeStage::Run {
                input: SanaInputSource::Ready(_),
                ..
            }
        ));
        let FinalCompositeResult::Ready {
            timing,
            ai_colorize,
            ..
        } = execute_final_composite(base.clone(), plan, &AtomicBool::new(false))
        else {
            panic!("uncancelled pending result");
        };
        let stats = timing.colorize_stats.unwrap();
        assert_eq!(stats.ai_state, ColorizeAiState::Pending);
        assert!(!stats.lut_applied);
        let AiColorizeOutcome::Pending { ticket, .. } = ai_colorize else {
            panic!("gated inference remains pending");
        };
        entered
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        resume.send(()).unwrap();
        assert!(matches!(
            ticket.wait_blocking(&AtomicBool::new(false)).unwrap(),
            TicketState::Ready(_)
        ));

        let (failing, _) =
            crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
        let mut plan = ai_colorize_plan();
        plan.ai_colorize = AiColorizeStage::Run {
            input: SanaInputSource::FromEditInWorker,
            tags: Default::default(),
            mix: 100,
            compose: AiCompose::Chroma,
            service: failing,
            // Wait for the fixture runner's failure; a racing nonblocking peek
            // could legitimately still return Pending instead of Failed.
            wait: AiColorizeWait::Blocking {
                cancel: Arc::new(AtomicBool::new(false)),
            },
        };
        // Final-effect executors require the caller's pre-tone edit input to
        // be resolved, just as the real edit worker does before executing.
        plan.resolve_sana_input_from_edit(&base);
        assert!(matches!(
            &plan.ai_colorize,
            AiColorizeStage::Run {
                input: SanaInputSource::Ready(_),
                ..
            }
        ));
        let FinalCompositeResult::Ready {
            timing,
            ai_colorize,
            ..
        } = execute_final_composite(base, plan, &AtomicBool::new(false))
        else {
            panic!("failed inference is a terminal output");
        };
        let stats = timing.colorize_stats.unwrap();
        assert_eq!(stats.ai_state, ColorizeAiState::Failed);
        assert!(
            matches!(ai_colorize, AiColorizeOutcome::Failed(reason)
            if reason == "state-transition fixture does not infer"),
            "Failed must come from the inference runner, not an unresolved input"
        );
        assert!(!stats.lut_applied);
    }

    fn params_with_brightness(brightness: f32) -> crate::adjustment::AdjustParams {
        crate::adjustment::AdjustParams {
            brightness,
            ..crate::adjustment::AdjustParams::default()
        }
    }

    #[test]
    fn resolver_prefers_page_then_location_then_global() {
        let global = params_with_brightness(5.0);
        let location = params_with_brightness(20.0);
        let page = params_with_brightness(50.0);

        assert!(std::ptr::eq(
            resolve_effective_params(None, || None, &global),
            &global
        ));
        assert!(std::ptr::eq(
            resolve_effective_params(None, || Some(&location), &global),
            &location
        ));
        assert!(std::ptr::eq(
            resolve_effective_params(Some(&page), || Some(&location), &global),
            &page
        ));
    }

    /// ページ個別がある idx では、現在地の標準を引く仕事そのものを起こさない。
    /// App 側の探索は `PathBuf` 確保と祖先お気に入り走査を伴い、毎フレーム走る。
    #[test]
    fn resolver_does_not_look_up_the_location_default_when_the_page_has_its_own() {
        let global = params_with_brightness(5.0);
        let page = params_with_brightness(50.0);
        let mut looked_up = false;

        let resolved = resolve_effective_params(
            Some(&page),
            || {
                looked_up = true;
                None
            },
            &global,
        );

        assert!(std::ptr::eq(resolved, &page));
        assert!(!looked_up);
    }

    #[test]
    fn plan_without_ai_matches_the_app_non_ai_formula() {
        let mut params = params_with_brightness(12.0);
        params.smart_sharpen = 63;
        params.post_filter = crate::adjustment::PostFilter::WarmTone;
        params.colorize = crate::colorize::ColorizeParams::legacy_all_images(
            crate::colorize::ColorizePalette::LegacySkin,
        );
        let lut = Arc::new(
            local_adjust_core::parse_cube_lut(
                "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
                "identity",
            )
            .expect("valid test LUT"),
        );

        let plan = build_final_composite_plan_without_ai(&params, Some((Arc::clone(&lut), 0.4)));

        assert_eq!(plan.adjust_before_effect.as_ref(), Some(&params));
        assert_eq!(
            plan.smart_sharpen,
            params.effective_smart_sharpen(false),
            "remote without AI must match App with used_upscale=false"
        );
        assert_eq!(plan.colorize, params.colorize);
        let (actual_lut, strength) = plan.creative_lut.expect("resolved LUT");
        assert!(Arc::ptr_eq(&actual_lut, &lut));
        assert_eq!(strength, 0.4);
        assert_eq!(plan.post_filter, params.post_filter);
    }

    #[test]
    fn executor_matches_the_pre_move_stage_order_pixel_for_pixel() {
        let source = Arc::new(egui::ColorImage::new(
            [4, 3],
            (0..12)
                .map(|i| {
                    egui::Color32::from_rgb(
                        (17 + i * 19) as u8,
                        (231 - i * 13) as u8,
                        (43 + i * 11) as u8,
                    )
                })
                .collect(),
        ));
        let adjust = crate::adjustment::AdjustParams {
            brightness: 11.0,
            contrast: 17.0,
            gamma: 0.85,
            saturation: 23.0,
            temperature: -9.0,
            black_point: 4,
            white_point: 244,
            midtone: 1.15,
            ..crate::adjustment::AdjustParams::default()
        };
        let colorize = crate::colorize::ColorizeParams::legacy_all_images(
            crate::colorize::ColorizePalette::LegacySkin,
        );
        let lut = Arc::new(
            local_adjust_core::parse_cube_lut(
                "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n",
                "stage-order-invert",
            )
            .expect("valid test LUT"),
        );
        let plan = FinalCompositePlan {
            adjust_before_effect: Some(adjust.clone()),
            smart_sharpen: 37,
            colorize: colorize.clone(),
            ai_colorize: AiColorizeStage::NotApplicable,
            colorize_applicable_override: None,
            creative_lut: Some((Arc::clone(&lut), 0.65)),
            post_filter: crate::adjustment::PostFilter::WarmTone,
        };
        // 移動前の `run_final_effect_job` と同じ逐次式を test oracle として固定する。
        let adjusted = Arc::new(crate::adjustment::apply_adjustments_fast(&source, &adjust));
        let sharpened = Arc::new(crate::adjustment::apply_final_smart_sharpen(&adjusted, 37));
        assert!(crate::colorize::should_apply(&sharpened, &colorize));
        let colorized = Arc::new(
            crate::colorize::apply_applicable_with_cancel(
                &sharpened,
                &colorize,
                &AtomicBool::new(false),
            )
            .expect("uncancelled colorize"),
        );
        let expected_stats = ColorizeStatistics::measure(
            &sharpened,
            &colorized,
            crate::colorize::ColorizeMethod::Lut,
            ColorizeAiState::NotApplicable,
            true,
        );
        let lut_applied = Arc::new(crate::creative_lut::apply_to_color_image(
            &colorized, &lut, 0.65,
        ));
        let expected =
            crate::post_filter::apply(&lut_applied, crate::adjustment::PostFilter::WarmTone);
        let result = execute_final_composite(source, plan, &AtomicBool::new(false));
        let FinalCompositeResult::Ready { pixels, timing, .. } = result else {
            panic!("uncancelled executor must complete");
        };
        assert!(timing.colorize_applied);
        assert_eq!(timing.colorize_stats, Some(expected_stats));
        assert_eq!(pixels.resolution(), expected.resolution());
        assert_eq!(pixels.pixels(), expected.pixels());
    }

    #[test]
    fn ai_colorize_reuse_matches_cached_run_across_applicability_changes() {
        use crate::colorize::{ColorizeMethod, ColorizeMode};
        let source = (1..=20)
            .find_map(|amplitude: i32| {
                let image = egui::ColorImage::new(
                    [32, 32],
                    (0..1024)
                        .map(|n| {
                            let y = 40 + n % 160;
                            let delta = if n % 2 == 0 { amplitude } else { -amplitude };
                            egui::Color32::from_rgb((y + delta) as u8, y as u8, (y - delta) as u8)
                        })
                        .collect(),
                );
                let residual = crate::colorize::near_monochrome_p95_residual(&image);
                (residual > 5.0 && residual <= 12.0).then(|| Arc::new(image))
            })
            .expect("fixture must cross the 5/12 tolerance boundary");
        let result = Arc::new(AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![220, 110, 50],
        });
        let (service, _) =
            crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
        let input = Arc::new(SanaInput::from_edit_result(&source));
        let tags = AiColorizeTags::default();
        service.seed_memory_for_test(service.key_for(&input, tags), result.clone());
        for (old_mode, old_tolerance, new_mode, new_tolerance, expected) in [
            (
                ColorizeMode::MonochromeOnly,
                12,
                ColorizeMode::MonochromeOnly,
                5,
                false,
            ),
            (
                ColorizeMode::MonochromeOnly,
                5,
                ColorizeMode::MonochromeOnly,
                12,
                true,
            ),
            (
                ColorizeMode::AllImages,
                12,
                ColorizeMode::MonochromeOnly,
                5,
                false,
            ),
        ] {
            let mut params = crate::adjustment::AdjustParams::default();
            params.colorize.method = ColorizeMethod::Ai;
            params.colorize.mode = old_mode;
            params.colorize.mono_tolerance = old_tolerance;
            assert_eq!(
                crate::colorize::should_apply(&source, &params.colorize),
                old_mode == ColorizeMode::AllImages || old_tolerance == 12
            );
            params.colorize.mode = new_mode;
            params.colorize.mono_tolerance = new_tolerance;
            for sharpen in [0, 50] {
                let mut run = build_final_composite_plan_without_ai(&params, None);
                run.smart_sharpen = sharpen;
                run.ai_colorize = AiColorizeStage::Run {
                    input: SanaInputSource::Ready(input.clone()),
                    tags,
                    mix: params.colorize.ai_mix,
                    compose: AiCompose::Chroma,
                    service: service.clone(),
                    wait: AiColorizeWait::NonBlocking {
                        priority: Priority::Background.into(),
                        waker: None,
                    },
                };
                let mut reuse = run.clone();
                reuse.ai_colorize = AiColorizeStage::Reuse {
                    result: result.clone(),
                    mix: params.colorize.ai_mix,
                    compose: AiCompose::Chroma,
                };
                let FinalCompositeResult::Ready {
                    pixels: left,
                    ai_colorize: left_state,
                    timing: left_timing,
                    ..
                } = execute_final_composite(source.clone(), run, &AtomicBool::new(false))
                else {
                    panic!("cached Run");
                };
                let FinalCompositeResult::Ready {
                    pixels: right,
                    ai_colorize: right_state,
                    timing: right_timing,
                    ..
                } = execute_final_composite(source.clone(), reuse, &AtomicBool::new(false))
                else {
                    panic!("Reuse");
                };
                assert_eq!(left, right);
                assert_eq!(
                    ColorizeAiState::from(&left_state),
                    ColorizeAiState::from(&right_state)
                );
                assert_eq!(
                    left_timing.colorize_applicability,
                    right_timing.colorize_applicability
                );
                assert_eq!(left_timing.colorize_stats, right_timing.colorize_stats);
                if sharpen == 0 {
                    assert_eq!(right_timing.colorize_applicability.applies, expected);
                }
                assert_eq!(
                    matches!(right_state, AiColorizeOutcome::Applied(_)),
                    right_timing.colorize_applicability.applies
                );
            }
        }
    }
}
