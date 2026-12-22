use super::*;

#[test]
fn slideshow_fix1_list_begin_keeps_caller_timing_and_general_schedule_resets_reanchor() {
    let ctx = egui::Context::default();
    let mut app = super::page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
    app.settings.slideshow_order = crate::settings::SlideshowOrder::List;
    let deadline = std::time::Instant::now() - std::time::Duration::from_secs(1);
    app.slideshow_next_at = deadline;
    app.slideshow_anchor_idx = Some(3);
    app.continuous_reading_scroll_transition = Some(
        crate::app::ContinuousReadingScrollTransition::AwaitingReanchor {
            history_trigger: crate::app::HistoryTrigger::UserChosen,
        },
    );
    let revision = app.slideshow_sequence_revision;
    assert!(!app.begin_slideshow_playback());
    assert_eq!(app.slideshow_next_at, deadline);
    assert_eq!(app.slideshow_anchor_idx, Some(3));
    assert!(app.continuous_reading_scroll_transition.is_some());
    assert_eq!(app.slideshow_sequence_revision, revision);
    app.schedule_next_slideshow_after_begin(false);
    assert!(app.slideshow_next_at > deadline);
    assert_eq!(app.slideshow_anchor_idx, app.fullscreen_idx);
    assert!(app.continuous_reading_scroll_transition.is_none());
    app.retire_slideshow_playback();
    assert!(!app.slideshow_playing);
    assert_eq!(app.slideshow_sequence_revision, revision);
    assert!(app.slideshow_anchor_idx.is_none());
}

#[test]
fn slideshow_fix1_proposed_round_demand_does_not_replace_visible_units() {
    let ctx = egui::Context::default();
    let mut app = super::page_turn_submission_tests::ready_app(&ctx, SpreadMode::Ltr);
    app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
    app.begin_slideshow_playback();
    let current = app.fullscreen_idx.unwrap();
    app.spread_display_composition_for_anchor(current);
    let units = app.spread_display_units_cache.units.clone();
    let nav = app
        .spread_display_units_cache
        .token
        .as_ref()
        .unwrap()
        .nav
        .clone();
    let round = app.next_slideshow_round().unwrap();
    let order = app.slideshow_order_for_round(round);
    app.book_target_presentation_demand_for_round(order[0], round);
    assert!(Arc::ptr_eq(&units, &app.spread_display_units_cache.units));
    assert!(Arc::ptr_eq(
        &nav,
        &app.spread_display_units_cache.token.as_ref().unwrap().nav
    ));
    assert_eq!(
        app.slideshow_shuffle.as_ref().unwrap().seed,
        round.from_seed
    );
}
