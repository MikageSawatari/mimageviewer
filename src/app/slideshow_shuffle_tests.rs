//! Context/state regressions; no native window, disk images, or interactive input.
use super::*;
use crate::settings::{ReadingFlow, SlideshowOrder, SpreadMode};
use crate::ui_fullscreen::SlideshowNextTarget;

fn ready(ctx: &egui::Context) -> AppTestEnvForTest {
    let mut app =
        crate::ui_fullscreen::page_turn_submission_tests::ready_app(ctx, SpreadMode::Single);
    app.settings.slideshow_order = SlideshowOrder::Random;
    app
}

fn sequence_items(app: &App) -> Vec<GridItem> {
    app.viewer_sequence_order()
        .iter()
        .map(|&idx| app.items[idx].clone())
        .collect()
}

#[test]
fn slideshow_shuffle_folder_entry_preserves_discovery_explicit_leaf_and_book_order() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.items
        .push(GridItem::Video("c:/folder/video.mp4".into()));
    app.visible_indices.push(4);
    let base = app.current_reader_order().to_vec();
    assert_eq!(
        app.slideshow_folder_entry_candidate(None, true, false),
        None
    );
    assert_eq!(
        app.slideshow_folder_entry_candidate(Some(2), false, false),
        Some(2)
    );
    assert_eq!(
        app.slideshow_folder_entry_candidate(Some(2), true, true),
        Some(2)
    );
    for _ in 0..8 {
        let selected = app
            .slideshow_folder_entry_candidate(Some(0), true, false)
            .unwrap();
        assert!(selected < 4);
        assert_eq!(app.current_reader_order(), base);
        assert!(!app.slideshow_playing);
    }
    app.projection_recipe = book_materialization::ProjectionRecipe::Book(
        book_materialization::BookScope::Document("c:/book.pdf".into()),
    );
    assert_eq!(
        app.slideshow_folder_entry_candidate(Some(2), true, false),
        Some(2)
    );
}

#[test]
fn slideshow_shuffle_shift_getters_and_edits_preserve_original_shift() {
    use super::spread_shift_owner::ViewerShift;
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.spread_shift.state = ViewerShift::Ordinary(2);
    app.begin_slideshow_playback();
    let original = app.spread_shift.clone();
    assert_eq!(app.spread_shift_anchor_idx(), None);
    app.get_nav_indices();
    app.get_still_image_indices();
    assert!(!app.set_live_spread_shift(1));
    assert!(!app.reset_live_spread_shift(true));
    assert_eq!(app.spread_shift, original);
    app.retire_slideshow_playback();
    assert_eq!(app.spread_shift_anchor_idx(), Some(2));
}

#[test]
fn slideshow_shuffle_spreads_keep_navigation_pages_at_start_for_two_three_and_cover() {
    use crate::ui_fullscreen::SpreadPageRole;
    for count in [2, 3] {
        for mode in [
            SpreadMode::Ltr,
            SpreadMode::Rtl,
            SpreadMode::LtrCover,
            SpreadMode::RtlCover,
        ] {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx);
            app.items.truncate(count);
            app.visible_indices = (0..count).collect();
            app.items_generation += 1;
            app.spread_mode = mode;
            app.settings.final_cover_spread_enabled = true;
            let start = app.fullscreen_idx.unwrap();
            let navigation = app
                .resolve_visible_spread_presentation_in_reading_order(start)
                .map(|pages| {
                    pages
                        .into_iter()
                        .filter(|page| page.role == SpreadPageRole::Navigation)
                        .map(|page| page.idx)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_else(|| vec![start]);
            app.begin_slideshow_playback();
            assert_eq!(&app.viewer_sequence_order()[..navigation.len()], navigation);
            assert_eq!(app.fullscreen_idx, Some(start));
            let mut sorted = app.viewer_sequence_order().to_vec();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..count).collect::<Vec<_>>());
            app.retire_slideshow_playback();
            assert_eq!(app.fullscreen_idx, Some(start));
            assert_eq!(app.viewer_sequence_order(), app.current_reader_order());
        }
    }
}

#[test]
fn slideshow_shuffle_continuous_sequence_change_reanchors_and_retires_old_motion() {
    for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx);
        app.reading_flow = flow;
        app.fullscreen_idx = Some(2);
        app.fs_vertical_scroll = 137.0;
        let now = std::time::Instant::now();
        app.continuous_reading_scroll_transition =
            Some(ContinuousReadingScrollTransition::Animating {
                start_at: now,
                end_at: now + std::time::Duration::from_secs(1),
                start_scroll: 137.0,
                target_scroll: 500.0,
                history_trigger: HistoryTrigger::UserChosen,
            });
        app.slideshow_scroll_range_cache = Some((2, 100.0, 500.0));
        app.begin_slideshow_playback();
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(app.fs_vertical_scroll, 0.0);
        assert!(app.slideshow_scroll_range_cache.is_none());
        assert!(matches!(
            app.continuous_reading_scroll_transition,
            Some(ContinuousReadingScrollTransition::AwaitingReanchor { .. })
        ));
        app.fs_vertical_scroll = 88.0;
        app.slideshow_scroll_range_cache = Some((2, 0.0, 300.0));
        app.retire_slideshow_playback();
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(app.fs_vertical_scroll, 0.0);
        assert!(app.slideshow_scroll_range_cache.is_none());
        assert!(matches!(
            app.continuous_reading_scroll_transition,
            Some(ContinuousReadingScrollTransition::AwaitingReanchor { .. })
        ));
    }
}

#[test]
fn slideshow_shuffle_resume_and_history_keep_list_ordinal_while_hud_uses_random() {
    use crate::book_resume_db::ReadingMeterValue;
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.current_folder = Some(app.tmp.path().join("image-folder"));
    app.projection_recipe = book_materialization::ProjectionRecipe::Book(
        book_materialization::BookScope::ImageFolder(app.current_folder.clone().unwrap()),
    );
    app.fullscreen_idx = Some(2);
    app.begin_slideshow_playback();
    assert_eq!(app.fullscreen_page_number_label(2), Some("1 / 4".into()));
    assert_eq!(app.current_reading_history_page_position(2), Some((3, 4)));
    app.record_book_resume(2);
    let (_, raw_idx, meter, _) = app
        .last_book_resume
        .as_ref()
        .expect("fixture writer admitted resume");
    assert_eq!(*raw_idx, 2);
    assert_eq!(*meter, ReadingMeterValue::new(3, 4));
    app.retire_slideshow_playback();
    assert_eq!(app.fullscreen_page_number_label(2), Some("3 / 4".into()));
}

#[test]
fn slideshow_shuffle_remove_current_chooses_old_random_next_or_previous_identity() {
    // This only removes rows from memory; no filesystem deletion is requested.
    for remove_tail in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx);
        app.begin_slideshow_playback();
        let old = app.viewer_sequence_order().to_vec();
        let position = if remove_tail { old.len() - 1 } else { 1 };
        let current = old[position];
        let neighbor = if remove_tail {
            old[position - 1]
        } else {
            old[position + 1]
        };
        let expected = app.items[neighbor].clone();
        let removed = app.items[current].clone();
        app.fullscreen_idx = Some(current);
        app.remove_items_batch(&[current]);
        let selected = app.fullscreen_idx.expect("surviving random neighbor");
        assert_eq!(app.items[selected], expected, "tail={remove_tail}");
        assert!(!app.items.contains(&removed));
        assert!(app.slideshow_playing && app.slideshow_shuffle_active());
        assert_eq!(app.viewer_sequence_order().len(), 3);
    }
}

#[test]
fn slideshow_shuffle_refresh_reindex_preserves_surviving_identity_order() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.fullscreen_idx = Some(2);
    app.begin_slideshow_playback();
    let before = sequence_items(&app);
    let seed = app.slideshow_shuffle.as_ref().unwrap().seed;
    let anchor = app.items[2].clone();
    app.items.rotate_left(1);
    app.fullscreen_idx = app.items.iter().position(|item| *item == anchor);
    app.visible_indices = (0..app.items.len()).collect();
    app.items_generation += 1;
    app.refresh_slideshow_sequence();
    assert_eq!(sequence_items(&app), before);
    assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, seed);
    app.items
        .push(GridItem::Image("c:/page-turn/new.png".into()));
    app.visible_indices.push(4);
    app.items_generation += 1;
    app.refresh_slideshow_sequence();
    let survivors = sequence_items(&app)
        .into_iter()
        .filter(|item| before.contains(item))
        .collect::<Vec<_>>();
    assert_eq!(survivors, before);
}

#[test]
fn slideshow_shuffle_cache_revision_changes_on_round_and_stop_without_item_generation() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.fullscreen_idx = Some(2);
    app.begin_slideshow_playback();
    let before = app.viewer_sequence_order().to_vec();
    let base = app.current_reader_order().to_vec();
    let generation = app.items_generation;
    let revision = app.slideshow_sequence_revision;
    let cached = app.get_nav_indices();
    app.refresh_slideshow_sequence();
    assert!(Arc::ptr_eq(&cached, &app.get_nav_indices()));
    assert_eq!(app.slideshow_sequence_revision, revision);
    let from_seed = app.slideshow_shuffle.as_ref().unwrap().seed;
    let round = (0..100)
        .map(|seed| crate::slideshow_shuffle::ShuffleRound {
            from_seed,
            seed,
            last: [None; 2],
        })
        .find(|round| {
            let order = app.slideshow_order_for_round(*round);
            order != before && order != base
        })
        .expect("deterministic different round");
    app.adopt_slideshow_round(round);
    assert_eq!(app.items_generation, generation);
    assert_eq!(app.slideshow_sequence_revision, revision + 1);
    let next_cache = app.get_nav_indices();
    assert!(!Arc::ptr_eq(&cached, &next_cache));
    assert_eq!(next_cache.as_slice(), app.viewer_sequence_order());
    app.retire_slideshow_playback();
    assert_eq!(app.items_generation, generation);
    assert_eq!(app.slideshow_sequence_revision, revision + 2);
    let stopped_cache = app.get_nav_indices();
    assert!(!Arc::ptr_eq(&next_cache, &stopped_cache));
    assert_eq!(stopped_cache.as_slice(), base);
}

#[test]
fn slideshow_shuffle_begin_retire_preserves_image_and_listing() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.fullscreen_idx = Some(2);
    let items = app.items.clone();
    let visible = app.visible_indices.clone();
    let base = app.current_reader_order().to_vec();
    app.begin_slideshow_playback();
    assert!(app.slideshow_playing && app.slideshow_shuffle_active());
    assert_eq!(app.viewer_sequence_order().first(), Some(&2));
    let mut actual = app.viewer_sequence_order().to_vec();
    actual.sort_unstable();
    assert_eq!(actual, vec![0, 1, 2, 3]);
    assert_eq!(app.items, items);
    assert_eq!(app.visible_indices, visible);
    assert_eq!(app.current_reader_order(), base);
    app.retire_slideshow_playback();
    assert!(!app.slideshow_playing);
    assert!(app.slideshow_shuffle.is_none());
    assert_eq!(app.fullscreen_idx, Some(2));
    assert_eq!(app.viewer_sequence_order(), base);
    assert_eq!(app.items, items);
    assert_eq!(app.visible_indices, visible);
}

#[test]
fn slideshow_shuffle_list_setting_and_book_scopes_preserve_reader_order() {
    use book_materialization::{BookScope, ExtractedSurface, ProjectionRecipe};
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.settings.slideshow_order = SlideshowOrder::List;
    app.begin_slideshow_playback();
    assert!(app.slideshow_shuffle.is_none());
    assert_eq!(app.viewer_sequence_order(), app.current_reader_order());
    for (recipe, eligible) in [
        (
            ProjectionRecipe::Book(BookScope::Document("c:/book.pdf".into())),
            false,
        ),
        (
            ProjectionRecipe::Book(BookScope::Archive {
                logical_root: "c:/book.zip".into(),
                prefix: vec![],
            }),
            false,
        ),
        (
            ProjectionRecipe::Book(BookScope::CompiledFolder("c:/book".into())),
            false,
        ),
        (
            ProjectionRecipe::Book(BookScope::ImageFolder("c:/images".into())),
            true,
        ),
        (
            ProjectionRecipe::ExtractedResult(ExtractedSurface::Rating),
            true,
        ),
    ] {
        app.retire_slideshow_playback();
        app.projection_recipe = recipe;
        app.settings.slideshow_order = SlideshowOrder::Random;
        app.begin_slideshow_playback();
        assert_eq!(app.slideshow_shuffle_active(), eligible);
        if !eligible {
            assert_eq!(app.viewer_sequence_order(), app.current_reader_order());
        }
    }
}

#[test]
fn slideshow_shuffle_manual_and_timer_share_still_order_media_use_listing() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.items
        .push(GridItem::Video("c:/page-turn/video.mp4".into()));
    app.items
        .push(GridItem::Audio("c:/page-turn/audio.mp3".into()));
    app.visible_indices.extend([4, 5]);
    app.items_generation += 1;
    app.begin_slideshow_playback();
    let order = app.viewer_sequence_order().to_vec();
    assert_eq!(order.len(), 4);
    assert_eq!(app.get_nav_indices().as_slice(), order);
    for pair in order.windows(2) {
        assert_eq!(app.viewer_navigation_order(pair[0]), order);
        assert_eq!(
            app.slideshow_next_target(pair[0]),
            SlideshowNextTarget::InItems { idx: pair[1] }
        );
    }
    for media in [4, 5] {
        assert_eq!(
            app.viewer_navigation_order(media),
            app.current_reader_order()
        );
        assert_eq!(
            app.slideshow_next_target(media),
            SlideshowNextTarget::InItems { idx: order[0] }
        );
    }
}

#[test]
fn slideshow_shuffle_round_adopts_only_current_playback_seed() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.begin_slideshow_playback();
    let round = app.next_slideshow_round().unwrap();
    let before = app.viewer_sequence_order().to_vec();
    assert_eq!(
        app.slideshow_shuffle.as_ref().unwrap().seed,
        round.from_seed
    );
    assert_eq!(
        app.viewer_sequence_order(),
        before,
        "proposing a round must not adopt it"
    );
    app.adopt_slideshow_round(round);
    assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, round.seed);
    assert_eq!(
        app.viewer_sequence_order(),
        app.slideshow_order_for_round(round)
    );
    let stale = app.next_slideshow_round().unwrap();
    app.retire_slideshow_playback();
    app.begin_slideshow_playback();
    let seed = app.slideshow_shuffle.as_ref().unwrap().seed;
    let order = app.viewer_sequence_order().to_vec();
    app.adopt_slideshow_round(stale);
    assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, seed);
    assert_eq!(app.viewer_sequence_order(), order);
    app.retire_slideshow_playback();
    app.adopt_slideshow_round(stale);
    assert!(app.slideshow_shuffle.is_none());
}

#[cfg(windows)]
#[test]
fn slideshow_shuffle_context_mount_and_stop_do_not_invalidate_sibling() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    let configure = |app: &mut App, anchor| {
        app.items = (0..4)
            .map(|idx| GridItem::Image(PathBuf::from(format!("c:/context/{idx}.png"))))
            .collect();
        app.visible_indices = vec![0, 1, 2, 3];
        app.fullscreen_idx = Some(anchor);
        app.items_generation += 1;
        app.spread_mode = SpreadMode::Single;
        app.reading_flow = ReadingFlow::Paged;
        app.begin_slideshow_playback();
    };
    let a = app.build_window_context_for_test(11981, |app| configure(app, 0));
    let b = app.build_window_context_for_test(11982, |app| configure(app, 2));
    let (seed, order, revision) = app.with_window_context_for_test(b, |app| {
        (
            app.slideshow_shuffle.as_ref().unwrap().seed,
            app.viewer_sequence_order().to_vec(),
            app.slideshow_sequence_revision,
        )
    });
    app.with_window_context_for_test(a, |app| {
        let round = app.next_slideshow_round().unwrap();
        app.adopt_slideshow_round(round);
        app.retire_slideshow_playback();
    });
    app.with_window_context_for_test(b, |app| {
        assert!(app.slideshow_playing);
        assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, seed);
        assert_eq!(app.viewer_sequence_order(), order);
        assert_eq!(app.slideshow_sequence_revision, revision);
    });
}

#[cfg(windows)]
#[test]
fn slideshow_shuffle_live_fork_owns_playback_and_main_restarts_independently() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.begin_slideshow_playback();
    let seed = app.slideshow_shuffle.as_ref().unwrap().seed;
    let order = app.viewer_sequence_order().to_vec();
    let mut fork = app.split_current_context_preserving_main_grid();
    assert!(!app.slideshow_playing);
    assert!(app.slideshow_shuffle.is_none());
    app.begin_slideshow_playback();
    let main_seed = app.slideshow_shuffle.as_ref().unwrap().seed;
    app.swap_viewer_context_bundle(&mut fork);
    assert!(app.slideshow_playing);
    assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, seed);
    assert_eq!(app.viewer_sequence_order(), order);
    app.retire_slideshow_playback();
    app.swap_viewer_context_bundle(&mut fork);
    assert!(app.slideshow_playing);
    assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, main_seed);
}
