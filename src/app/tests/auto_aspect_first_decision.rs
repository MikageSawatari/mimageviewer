//! §1.1004: first decisions are faster; settled geometry keeps its existing gates.
use super::*;
use crate::auto_aspect::AutoAspectState;
use crate::auto_aspect_cache::AutoAspectCacheEntry;
use crate::settings::ThumbAspect;

fn fixture(total: usize) -> AppTestEnvForTest {
    let mut env = setup_app_for_test();
    let app = &mut env.app;
    app.settings.thumb_aspect_auto = true;
    // No persistent folder value participates in these state-transition tests.
    app.current_folder = None;
    app.items = (0..total)
        .map(|idx| GridItem::Image(env.tmp.path().join(format!("{idx}.png"))))
        .collect();
    app.image_metas = vec![Some((1, 2)); total];
    app.thumbnails = vec![ThumbnailState::Pending; total];
    app.last_input_at = None;
    app.reset_auto_aspect_with_seed(None);
    env
}

fn add_samples(app: &mut App, indices: std::ops::Range<usize>, ratio: f32) {
    app.auto_aspect
        .samples
        .extend(indices.map(|idx| (idx, ratio)));
}

fn age_streak(app: &mut App, age: Duration) {
    let (candidate, _, count) = app.auto_aspect.streak.expect("active candidate streak");
    app.auto_aspect.streak = Some((candidate, Instant::now() - age, count));
}

fn first_decision_by_samples(app: &mut App) {
    assert_eq!(crate::auto_aspect::min_samples_for(app.items.len()), 24);
    add_samples(app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    let (candidate, _, count) = app.auto_aspect.streak.unwrap();
    assert_eq!((candidate, count), (ThumbAspect::Portrait2x3, 24));

    add_samples(app, 24..26, 1.5);
    // Keep the duration branch below threshold while testing sample growth.
    age_streak(app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None, "+2 is insufficient");
    assert_eq!(app.auto_aspect.streak.unwrap().2, 24);

    add_samples(app, 26..28, 1.5);
    age_streak(app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_pre_generation_input_all_samples_decide_on_first_call() {
    let mut app = fixture(10);
    let input = Instant::now();
    app.last_input_at = Some(input);
    app.reset_auto_aspect_with_seed(None);
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    add_samples(&mut app, 0..10, 1.5);

    // Pending thumbnails prove the sample-count branch alone suffices.
    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_post_generation_input_keeps_idle_guard_before_streak() {
    let mut app = fixture(10);
    add_samples(&mut app, 0..10, 1.5);
    let now = Instant::now();
    app.auto_aspect.generation_started_at = Some(now - Duration::from_millis(10));
    app.last_input_at = Some(now);

    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert_eq!(app.auto_aspect.switches_done, 0);
    assert!(app.auto_aspect.streak.is_none());

    app.auto_aspect.generation_started_at = Some(now - Duration::from_secs(2));
    app.last_input_at = Some(now - Duration::from_millis(510));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_input_at_generation_start_is_not_post_generation_input() {
    let mut app = fixture(10);
    app.last_input_at = app.auto_aspect.generation_started_at;
    add_samples(&mut app, 0..10, 1.5);

    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_nonterminal_first_decision_uses_four_added_samples() {
    let mut app = fixture(100);
    first_decision_by_samples(&mut app);
}

#[test]
fn auto_aspect_nonterminal_first_decision_uses_200ms_without_new_samples() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_some());

    age_streak(&mut app, Duration::from_millis(210));
    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.samples.len(), 24);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_settled_decision_keeps_cooldown_750ms_eight_samples_and_two_switch_limit() {
    // Exercise both alternatives of the settled streak requirement.
    for use_duration in [false, true] {
        let mut app = fixture(100);
        first_decision_by_samples(&mut app);
        add_samples(&mut app, 28..60, 9.0 / 16.0);

        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
        assert!(app.auto_aspect.streak.is_none(), "cooldown still blocks");

        app.auto_aspect.last_switch_at = Some(Instant::now() - Duration::from_millis(2010));
        app.maybe_apply_auto_aspect(false);
        let (candidate, _, count) = app.auto_aspect.streak.unwrap();
        assert_eq!((candidate, count), (ThumbAspect::Landscape16x9, 60));
        add_samples(&mut app, 60..64, 9.0 / 16.0);
        age_streak(&mut app, Duration::from_millis(300));
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
        assert_eq!(
            app.auto_aspect.switches_done, 1,
            "+4 and 300ms are insufficient"
        );

        if use_duration {
            age_streak(&mut app, Duration::from_millis(760));
        } else {
            add_samples(&mut app, 64..68, 9.0 / 16.0);
            age_streak(&mut app, Duration::ZERO);
        }
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Landscape16x9));
        assert_eq!(app.auto_aspect.switches_done, 2);
        assert!(app.auto_aspect.streak.is_none());

        app.auto_aspect.last_switch_at = Some(Instant::now() - Duration::from_secs(3));
        for ratio in app.auto_aspect.samples.values_mut() {
            *ratio = 1.5;
        }
        app.auto_aspect.streak = Some((
            ThumbAspect::Portrait2x3,
            Instant::now() - Duration::from_secs(1),
            24,
        ));
        // Even immediate cannot bypass the visible-switch budget.
        app.maybe_apply_auto_aspect(true);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Landscape16x9));
        assert_eq!(app.auto_aspect.switches_done, 2);
    }
}

#[test]
fn auto_aspect_cached_restore_all_ready_still_needs_settled_streak() {
    let mut app = fixture(10);
    app.reset_auto_aspect_with_seed(Some(AutoAspectCacheEntry {
        aspect: ThumbAspect::Square,
        sample_count: 10,
        eligible_total: 10,
        updated_at: 0,
    }));
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    assert_eq!(app.auto_aspect.cached_sample_gate, Some(10));
    assert_eq!(app.auto_aspect.switches_done, 0);
    add_samples(&mut app, 0..9, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.cached_sample_gate, Some(10));
    assert!(app.auto_aspect.streak.is_none());

    add_samples(&mut app, 9..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.cached_sample_gate, None);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    assert!(
        app.auto_aspect.streak.is_some(),
        "all_ready does not bypass a restored decision"
    );

    age_streak(&mut app, Duration::from_millis(300));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    age_streak(&mut app, Duration::from_millis(760));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_cached_restore_nonterminal_still_needs_eight_added_samples() {
    let mut app = fixture(100);
    app.reset_auto_aspect_with_seed(Some(AutoAspectCacheEntry {
        aspect: ThumbAspect::Square,
        sample_count: 24,
        eligible_total: 100,
        updated_at: 0,
    }));
    add_samples(&mut app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.cached_sample_gate, None);
    assert_eq!(app.auto_aspect.streak.unwrap().2, 24);
    add_samples(&mut app, 24..28, 1.5);
    age_streak(&mut app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    add_samples(&mut app, 28..32, 1.5);
    age_streak(&mut app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_terminal_thumbnails_allow_first_decision_with_failed_items() {
    let mut app = fixture(10);
    let ctx = egui::Context::default();
    let loaded = ThumbnailState::loaded_raster(
        ctx.load_texture(
            "auto-aspect-terminal",
            egui::ColorImage::filled([2, 3], egui::Color32::WHITE),
            Default::default(),
        ),
        crate::thumb_loader::ThumbLoadOrigin::FinalCache,
        false,
        3,
        crate::source_coverage::SourceCoverage::FullSource,
        Some((2, 3)),
        None,
    );
    app.thumbnails = vec![loaded; 10];
    app.thumbnails[8] = ThumbnailState::Failed;
    app.thumbnails[9] = ThumbnailState::Pending;
    add_samples(&mut app, 0..8, 1.5);
    assert_eq!(app.auto_aspect_eligible_total(), 10);

    app.maybe_apply_auto_aspect(false);
    assert_eq!(
        app.auto_aspect.current, None,
        "one nonterminal item prevents all_ready"
    );
    assert!(app.auto_aspect.streak.is_some());

    app.thumbnails[9] = ThumbnailState::Failed;
    age_streak(&mut app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.samples.len(), 8);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_all_ready_keeps_minimum_sample_gate() {
    let mut app = fixture(10);
    app.thumbnails = vec![ThumbnailState::Failed; 10];
    add_samples(&mut app, 0..7, 1.5);

    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.current, None);
    assert_eq!(app.auto_aspect.switches_done, 0);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_without_generation_reset_keeps_recent_input_guard() {
    let mut app = fixture(10);
    app.auto_aspect = AutoAspectState::default();
    assert_eq!(app.auto_aspect.generation_started_at, None);
    app.last_input_at = Some(Instant::now());
    add_samples(&mut app, 0..10, 1.5);

    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());

    app.last_input_at = Some(Instant::now() - Duration::from_millis(510));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
}

#[test]
fn auto_aspect_immediate_bypasses_post_generation_input_and_first_streak() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.5);
    let now = Instant::now();
    app.auto_aspect.generation_started_at = Some(now - Duration::from_millis(10));
    app.last_input_at = Some(now);

    app.maybe_apply_auto_aspect(true);

    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_first_streak_restarts_for_new_candidate_and_clears_on_hold() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    age_streak(&mut app, Duration::from_secs(1));
    // A new winner cannot reuse an old candidate's elapsed time or sample delta.
    add_samples(&mut app, 24..50, 9.0 / 16.0);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    let (candidate, _, count) = app.auto_aspect.streak.unwrap();
    assert_eq!((candidate, count), (ThumbAspect::Landscape16x9, 50));

    app.auto_aspect.samples.clear();
    add_samples(&mut app, 0..7, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_no_visible_change_confirmation_keeps_settled_streak_afterward() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.0);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    assert_eq!(app.auto_aspect.switches_done, 0);
    assert_eq!(app.auto_aspect.last_switch_at, None);
    assert!(app.auto_aspect.streak.is_none());

    add_samples(&mut app, 24..50, 1.5);
    app.maybe_apply_auto_aspect(false);
    age_streak(&mut app, Duration::from_millis(300));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    age_streak(&mut app, Duration::from_millis(760));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_repaint_uses_first_streak_deadline_and_skips_pre_generation_input() {
    let mut app = fixture(100);
    let ctx = egui::Context::default();
    // Match the existing delayed-repaint tests: consume egui's startup repaints.
    for _ in 0..4 {
        let output =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |_| {}));
        output.drop_without_applying_deltas();
    }
    let now = Instant::now();
    app.last_input_at = Some(now - Duration::from_millis(10));
    app.auto_aspect.generation_started_at = Some(now);
    app.auto_aspect.streak = Some((ThumbAspect::Portrait2x3, now, 24));
    let output =
        crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.post_render_scroll_bookkeeping(ctx);
        }));
    let delay = output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .unwrap()
        .repaint_delay;
    assert!(
        delay > Duration::ZERO && delay <= Duration::from_millis(200),
        "delay={delay:?}"
    );
    output.drop_without_applying_deltas();

    // With no streak or cooldown, pre-generation input must not schedule a wake.
    let ctx = egui::Context::default();
    for _ in 0..4 {
        let output =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |_| {}));
        output.drop_without_applying_deltas();
    }
    app.auto_aspect.streak = None;
    let output =
        crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.post_render_scroll_bookkeeping(ctx);
        }));
    assert_eq!(
        output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .unwrap()
            .repaint_delay,
        Duration::MAX
    );
    output.drop_without_applying_deltas();
}
