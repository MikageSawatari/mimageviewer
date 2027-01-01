//! Context/state regressions; no native window or interactive input.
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
fn slideshow_random_to_list_without_pending_move_keeps_existing_deadline() {
    let ctx = egui::Context::default();
    let mut app = ready_pages(&ctx, 4);
    app.begin_slideshow_playback(0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    app.slideshow_next_at = deadline;
    app.settings.slideshow_order = SlideshowOrder::List;
    app.refresh_slideshow_sequence();
    assert!(app.slideshow_playing);
    assert!(!app.slideshow_shuffle_active());
    assert_eq!(app.slideshow_next_at, deadline);
    assert_eq!(app.viewer_sequence_order(), app.current_reader_order());
}

#[test]
fn slideshow_random_empty_filtered_folder_has_no_fallback_but_explicit_and_list_keep_it() {
    let ctx = egui::Context::default();
    let mut app = ready_pages(&ctx, 3);
    app.visible_indices.clear();
    app.rebuild_details_order();
    assert_eq!(
        app.slideshow_folder_entry_candidate(Some(0), true, false),
        None
    );
    assert_eq!(
        app.slideshow_folder_entry_candidate(Some(0), true, true),
        Some(0)
    );
    app.settings.slideshow_order = SlideshowOrder::List;
    assert_eq!(
        app.slideshow_folder_entry_candidate(Some(0), true, false),
        Some(0)
    );
}

#[test]
fn slideshow_shuffle_retire_and_user_stop_preserve_folder_repeats() {
    for order in [SlideshowOrder::Random, SlideshowOrder::List] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx);
        app.settings.slideshow_order = order;
        let start = app.fullscreen_idx.unwrap();
        app.begin_slideshow_playback(start);
        app.pending_folder_nav_steps = 3;
        app.retire_slideshow_playback();
        assert_eq!(app.fullscreen_idx, Some(start));
        assert_eq!(app.pending_folder_nav_steps, 3);
        app.begin_slideshow_playback(start);
        app.toggle_fullscreen_slideshow(start);
        assert_eq!(app.pending_folder_nav_steps, 3);
        assert_eq!(app.fullscreen_idx, Some(start));
    }
}

fn ready_pages(ctx: &egui::Context, count: usize) -> AppTestEnvForTest {
    let mut app = ready(ctx);
    app.settings.page_turn_animation_enabled = false;
    app.items = (0..count)
        .map(|idx| GridItem::Image(PathBuf::from(format!("c:/page-turn/{idx}.png"))))
        .collect();
    app.visible_indices = (0..count).collect();
    app.bump_items_generation();
    app.page_identity_index =
        Arc::new(super::file_type_resume::PreparedPageIdentityIndex::prepare(
            &app.items,
            None,
            Default::default(),
        ));
    app.thumbnails = vec![ThumbnailState::Pending; count];
    app.image_metas = vec![None; count];
    for idx in 0..count {
        let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::WHITE));
        let tex = ctx.load_texture(
            format!("shuffle-page-{idx}"),
            (*pixels).clone(),
            Default::default(),
        );
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                pdf_metadata: None,
                preview: None,
                pdf_rerender_failures: Vec::new(),
                tex,
                pixels,
                source_dims: Some([80, 120]),
                load_seq: 1,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        app.record_page_dims_for_spread(idx, (80, 120));
    }
    app
}

#[test]
fn slideshow_shuffle_folder_handoff_keeps_single_painted_holdover_through_close() {
    for automatic in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready_pages(&ctx, 4);
        let root = app.tmp.path().join("folder-handoff");
        std::fs::create_dir_all(&root).unwrap();
        app.current_folder = Some(root);
        app.spread_mode = SpreadMode::LtrCover;
        app.settings.detached_viewer_open_images_in_window = false;
        app.fullscreen_idx = Some(0);
        app.begin_slideshow_playback(0);
        if automatic {
            assert!(app.try_start_slideshow_next_folder(&ctx, 0));
        } else {
            app.handle_fullscreen_ctrl_nav_context_at(
                &ctx,
                0,
                true,
                false,
                FolderNavLanding::Configured,
            );
        }
        assert!(!app.slideshow_playing);
        assert!(app.fs_nav_is_locked());
        let holdover = app.fs_holdover_tex.as_deref().unwrap();
        let previous = match holdover {
            FsHoldover::FolderNavigation(previous, _) => previous.as_ref(),
            FsHoldover::NavigationSequence(sequence) => sequence.previous.as_ref(),
            _ => panic!("folder navigation owns the painted page"),
        }
        .expect("painted singleton");
        assert_eq!(previous.pages.len(), 1);
        let owner = holdover as *const FsHoldover;
        // The scan completion takes its request before closing internally; a close while
        // the request is still pending is the reader leaving fullscreen.
        assert!(app.folder_nav_pending.take().is_some());
        app.close_fullscreen_content();
        assert!(app.fs_nav_is_locked());
        assert_eq!(
            app.fs_holdover_tex.as_deref().unwrap() as *const FsHoldover,
            owner
        );
    }
}

#[cfg(windows)]
#[test]
fn slideshow_shuffle_space_stop_keeps_other_folder_owner() {
    let _input = crate::key_input::lock_test_input();
    crate::key_input::clear_test_frame();
    let ctx = egui::Context::default();
    let mut app = ready_pages(&ctx, 4);
    app.begin_slideshow_playback(0);
    app.begin_fs_folder_navigation_sequence(&ctx, 0);
    let owner = app.fs_holdover_tex.as_deref().unwrap() as *const FsHoldover;
    ctx.run_pass(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ctx| {
            crate::keyboard_input::cache_keyboard_owner(
                ctx,
                crate::keyboard_input::KeyboardOwner::ApplicationShortcut {
                    scope: crate::keyboard_input::ShortcutScope::new(
                        ctx.viewport_id(),
                        crate::keyboard_input::ShortcutSurface::Fullscreen,
                    ),
                },
            );
            app.handle_fs_key_input(ctx, 0, false);
        },
    )
    .drop_without_applying_deltas();
    assert!(!app.slideshow_playing);
    assert!(app.fs_nav_is_locked());
    assert_eq!(
        app.fs_holdover_tex.as_deref().unwrap() as *const FsHoldover,
        owner
    );
}

fn current_displayed_pages(app: &mut App) -> Vec<usize> {
    let current = app.fullscreen_idx.expect("current slideshow page");
    app.resolve_visible_spread_presentation_in_reading_order(current)
        .map(|pages| pages.into_iter().map(|page| page.idx).collect())
        .unwrap_or_else(|| vec![current])
}

#[test]
fn slideshow_shuffle_actual_spread_advance_from_every_position_visits_all_pages_once() {
    for count in [2, 3, 5] {
        for mode in [
            SpreadMode::Ltr,
            SpreadMode::Rtl,
            SpreadMode::LtrCover,
            SpreadMode::RtlCover,
        ] {
            for final_cover in [false, true] {
                for start in 0..count {
                    let ctx = egui::Context::default();
                    let mut app = ready_pages(&ctx, count);
                    app.spread_mode = mode;
                    app.settings.final_cover_spread_enabled = final_cover;
                    app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::Stop;
                    app.fullscreen_idx = Some(start);
                    let start_idx = app.fullscreen_idx.unwrap_or(0);
                    app.begin_slideshow_playback(start_idx);
                    assert_eq!(app.fullscreen_idx, Some(start));
                    let mut displayed = Vec::new();
                    for _ in 0..count + 1 {
                        if !app.slideshow_playing {
                            break;
                        }
                        let pages = current_displayed_pages(&mut app);
                        assert_eq!(pages, vec![app.fullscreen_idx.unwrap()]);
                        displayed.extend(pages);
                        let current = app.fullscreen_idx.unwrap();
                        app.advance_slideshow(&ctx, current);
                    }
                    assert!(
                        !app.slideshow_playing,
                        "count={count} mode={mode:?} start={start} final_cover={final_cover}"
                    );
                    displayed.sort_unstable();
                    assert_eq!(
                        displayed,
                        (0..count).collect::<Vec<_>>(),
                        "mode={mode:?} start={start} final_cover={final_cover}"
                    );
                }
            }
        }
    }
}

#[test]
fn slideshow_shuffle_actual_auto_advance_runs_three_single_page_rounds_with_cover() {
    for count in [2, 3, 5] {
        for mode in [
            SpreadMode::Single,
            SpreadMode::Ltr,
            SpreadMode::Rtl,
            SpreadMode::LtrCover,
            SpreadMode::RtlCover,
        ] {
            for final_cover in [false, true] {
                let ctx = egui::Context::default();
                let mut app = ready_pages(&ctx, count);
                app.spread_mode = mode;
                app.settings.final_cover_spread_enabled = final_cover;
                app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::LoopFolder;
                app.fullscreen_idx = Some(count - 1);
                app.begin_slideshow_playback(count - 1);
                let mut previous_last = None;
                for _ in 0..3 {
                    let seed = app.slideshow_shuffle.as_ref().unwrap().seed;
                    let order = app.viewer_sequence_order().to_vec();
                    assert_ne!(previous_last, order.first().copied());
                    let mut displayed = Vec::new();
                    for &expected in &order {
                        assert_eq!(app.fullscreen_idx, Some(expected));
                        assert_eq!(current_displayed_pages(&mut app), vec![expected]);
                        displayed.push(expected);
                        app.advance_slideshow(&ctx, expected);
                    }
                    displayed.sort_unstable();
                    assert_eq!(displayed, (0..count).collect::<Vec<_>>());
                    assert_ne!(app.slideshow_shuffle.as_ref().unwrap().seed, seed);
                    previous_last = order.last().copied();
                    assert!(app.slideshow_playing);
                }
            }
        }
    }
}

#[test]
fn slideshow_shuffle_toggle_then_immediate_arrow_uses_new_sequence_in_handler() {
    use crate::ui_fullscreen::FsPageNav;
    for mode in [SpreadMode::Single, SpreadMode::Ltr, SpreadMode::LtrCover] {
        let ctx = egui::Context::default();
        let mut app = ready_pages(&ctx, 5);
        app.spread_mode = mode;
        app.fullscreen_idx = Some(3);
        app.toggle_fullscreen_slideshow(3);
        let order = app.viewer_sequence_order().to_vec();
        let navigation = app.spread_page_nav_for_indices(&order, 3, 1);
        let expected = match navigation {
            FsPageNav::Target(idx) => idx,
            FsPageNav::Delta(delta) => {
                crate::ui_helpers::adjacent_idx_in_order(&order, 3, delta).unwrap()
            }
            other => panic!("unexpected immediate arrow: {other:?}"),
        };
        app.handle_fs_navigation(&ctx, false, false, None, None, None, navigation, None, 3);
        assert_eq!(app.fullscreen_idx, Some(expected));
        app.toggle_fullscreen_slideshow(expected);
        assert!(!app.slideshow_playing);
        assert_eq!(app.fullscreen_idx, Some(expected));
        assert_eq!(
            app.viewer_navigation_order(expected),
            app.current_reader_order()
        );
    }
}

#[test]
fn slideshow_shuffle_prepared_next_unit_and_depth_target_match_actual_advance() {
    let ctx = egui::Context::default();
    let mut app = ready_pages(&ctx, 5);
    app.fullscreen_idx = Some(3);
    let start_idx = app.fullscreen_idx.unwrap_or(0);
    app.begin_slideshow_playback(start_idx);
    let context = app.edit_request_owner_context();
    app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::Depth(Box::new(
        crate::depth_parallax::DepthViewState::new(context),
    ));
    assert!(app.depth_slideshow_prefetch_active());
    let order = app.viewer_sequence_order().to_vec();
    for (position, &current) in order.iter().enumerate() {
        app.paged_display_prefetch_targets(current, 1, 0)
            .expect("installed prefetch units");
        app.prepare_final_demand_topologies();
        let prefetched = app
            .next_final_prepare_occurrences(current)
            .map(|pages| pages.into_iter().map(|page| page.idx).collect::<Vec<_>>());
        if let Some(&next) = order.get(position + 1) {
            assert_eq!(prefetched, Some(vec![next]));
            assert_eq!(
                app.slideshow_next_target(current),
                SlideshowNextTarget::InItems { idx: next }
            );
            assert_eq!(app.depth_next_target(next).idx, next);
            app.advance_slideshow(&ctx, current);
            assert_eq!(app.fullscreen_idx, Some(next));
        } else {
            assert_eq!(prefetched, None);
            assert_eq!(
                app.slideshow_next_target(current),
                SlideshowNextTarget::Other
            );
        }
    }
}

#[test]
fn slideshow_shuffle_shift_getters_and_edits_preserve_original_shift() {
    use super::spread_shift_owner::ViewerShift;
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.spread_shift.state = ViewerShift::Ordinary(2);
    let start_idx = app.fullscreen_idx.unwrap_or(0);
    app.begin_slideshow_playback(start_idx);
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
fn slideshow_shuffle_start_stop_preserves_settings_and_restores_spread() {
    for mode in [
        SpreadMode::Ltr,
        SpreadMode::Rtl,
        SpreadMode::LtrCover,
        SpreadMode::RtlCover,
        SpreadMode::SplitLtr,
        SpreadMode::SplitRtl,
    ] {
        let ctx = egui::Context::default();
        let mut app = ready_pages(&ctx, 5);
        app.spread_mode = mode;
        app.settings.final_cover_spread_enabled = true;
        app.fullscreen_idx = Some(2);
        app.fullscreen_page_slice = crate::page_split::PageSlice::Left;
        let before = current_displayed_pages(&mut app);
        let settings = serde_json::to_value(&app.settings).unwrap();
        app.begin_slideshow_playback(2);
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(current_displayed_pages(&mut app), vec![2]);
        assert!(
            app.fs_page_content_bbox(2, crate::rotation_db::Rotation::None, None)
                .is_none()
        );
        assert_eq!(app.spread_mode, mode);
        assert_eq!(serde_json::to_value(&app.settings).unwrap(), settings);
        app.retire_slideshow_playback();
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(current_displayed_pages(&mut app), before);
        assert_eq!(app.spread_mode, mode);
        assert_eq!(serde_json::to_value(&app.settings).unwrap(), settings);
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
        let start_idx = app.fullscreen_idx.unwrap_or(0);
        app.begin_slideshow_playback(start_idx);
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
    let start_idx = app.fullscreen_idx.unwrap_or(0);
    app.begin_slideshow_playback(start_idx);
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
fn compiled_book_random_folder_overview_uses_playback_order_and_meter_uses_list() {
    let ctx = egui::Context::default();
    let mut app = ready_pages(&ctx, 4);
    let folder = app.tmp.path().join("images");
    app.current_folder = Some(folder.clone());
    app.projection_recipe = book_materialization::ProjectionRecipe::Book(
        book_materialization::BookScope::ImageFolder(folder),
    );
    app.fullscreen_idx = Some(2);
    app.begin_slideshow_playback(2);
    let projection = app.prepared_page_overview_projection().unwrap();
    assert_eq!(
        projection.reader_order().as_slice(),
        app.viewer_sequence_order()
    );
    assert_eq!(projection.page_number_for_item(2), Some(1));
    assert_eq!(app.fullscreen_page_number_label(2), Some("1 / 4".into()));
    app.record_book_resume(2);
    assert_eq!(
        app.last_book_resume.as_ref().unwrap().2,
        crate::book_resume_db::ReadingMeterValue::new(3, 4)
    );
    app.retire_slideshow_playback();
    let stopped = app.prepared_page_overview_projection().unwrap();
    assert_eq!(stopped.page_number_for_item(2), Some(3));
}

#[test]
fn section1416_mixed_shuffle_uses_playback_numbers_and_original_resume_meter() {
    let ctx = egui::Context::default();
    let mut app = ready_pages(&ctx, 4);
    let folder = app.tmp.path().join("mixed");
    app.current_folder = Some(folder.clone());
    app.projection_recipe = book_materialization::ProjectionRecipe::OrdinaryList;
    app.items[1] = GridItem::Video(folder.join("clip.mp4"));
    app.bump_items_generation();
    app.rebuild_page_identities_for_test();
    app.fullscreen_idx = Some(2);
    app.begin_slideshow_playback(2);
    assert!(app.slideshow_shuffle_active());
    let playback = app.viewer_sequence_order().to_vec();
    assert_eq!(playback.len(), 3);
    assert_eq!(playback[0], 2);
    let projection = app.prepared_page_overview_projection().unwrap();
    assert_eq!(projection.reader_order().as_slice(), playback.as_slice());
    assert_eq!(projection.page_total(), playback.len());
    for (ordinal, &idx) in playback.iter().enumerate() {
        assert_eq!(projection.page_number_for_item(idx), Some(ordinal + 1));
        assert_eq!(
            app.fullscreen_page_number_label(idx),
            Some(format!("{} / {}", ordinal + 1, playback.len()))
        );
    }
    app.record_book_resume(2);
    assert_eq!(
        app.last_book_resume.as_ref().unwrap().2,
        crate::book_resume_db::ReadingMeterValue::new(3, 4)
    );
    app.retire_slideshow_playback();
    assert_eq!(app.fullscreen_page_number_label(2), Some("3 / 4".into()));
}

#[test]
fn slideshow_shuffle_remove_current_chooses_old_random_next_or_previous_identity() {
    // This only removes rows from memory; no filesystem deletion is requested.
    for remove_tail in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx);
        let start_idx = app.fullscreen_idx.unwrap_or(0);
        app.begin_slideshow_playback(start_idx);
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
    let start_idx = app.fullscreen_idx.unwrap_or(0);
    app.begin_slideshow_playback(start_idx);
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
    let start_idx = app.fullscreen_idx.unwrap_or(0);
    app.begin_slideshow_playback(start_idx);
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
            last: None,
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
fn slideshow_shuffle_list_setting_and_book_scopes_preserve_reader_order() {
    use book_materialization::{BookScope, ExtractedSurface, ProjectionRecipe};
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.settings.slideshow_order = SlideshowOrder::List;
    let start_idx = app.fullscreen_idx.unwrap_or(0);
    app.begin_slideshow_playback(start_idx);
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
        let start_idx = app.fullscreen_idx.unwrap_or(0);
        app.begin_slideshow_playback(start_idx);
        assert_eq!(app.slideshow_shuffle_active(), eligible);
        if !eligible {
            assert_eq!(app.viewer_sequence_order(), app.current_reader_order());
        }
    }
}

#[cfg(all(windows, feature = "test-script"))]
#[test]
fn slideshow_shuffle_script_media_boundaries_follow_manual_listing_navigation() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.items
        .push(GridItem::Video("c:/page-turn/video.mp4".into()));
    app.items
        .push(GridItem::Audio("c:/page-turn/audio.mp3".into()));
    app.visible_indices.extend([4, 5]);
    app.items_generation += 1;
    let start_idx = app.fullscreen_idx.unwrap_or(0);
    app.begin_slideshow_playback(start_idx);
    for (media, has_next) in [(4, true), (5, false)] {
        app.fullscreen_idx = Some(media);
        let snapshot = app.test_script_snapshot(&ctx);
        assert!(snapshot.has_previous_page, "media={media}");
        assert_eq!(snapshot.has_next_page, has_next, "media={media}");
        assert_eq!(
            app.viewer_navigation_order(media),
            app.current_reader_order()
        );
    }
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
        let start_idx = app.fullscreen_idx.unwrap_or(0);
        app.begin_slideshow_playback(start_idx);
    };
    let a = app.build_window_context_for_test(11981, |app| configure(app, 0));
    let b = app.build_window_context_for_test(11982, |app| configure(app, 2));
    let (seed, order, revision, generation, navigation) =
        app.with_window_context_for_test(b, |app| {
            (
                app.slideshow_shuffle.as_ref().unwrap().seed,
                app.viewer_sequence_order().to_vec(),
                app.slideshow_sequence_revision,
                app.items_generation,
                app.get_nav_indices(),
            )
        });
    app.with_window_context_for_test(a, |app| {
        let round = app.next_slideshow_round().unwrap();
        app.adopt_slideshow_round(round);
        let current = app.fullscreen_idx;
        app.pause_mounted_background_work_keep_current_frame();
        assert!(!app.slideshow_playing);
        assert!(app.slideshow_shuffle.is_none());
        assert_eq!(app.fullscreen_idx, current);
    });
    app.with_window_context_for_test(b, |app| {
        assert!(app.slideshow_playing);
        assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, seed);
        assert_eq!(app.viewer_sequence_order(), order);
        assert_eq!(app.slideshow_sequence_revision, revision);
        assert_eq!(app.items_generation, generation);
        assert!(Arc::ptr_eq(&navigation, &app.get_nav_indices()));
    });
}

#[cfg(windows)]
#[test]
fn slideshow_shuffle_live_fork_owns_playback_and_main_restarts_independently() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    let start_idx = app.fullscreen_idx.unwrap_or(0);
    app.begin_slideshow_playback(start_idx);
    let seed = app.slideshow_shuffle.as_ref().unwrap().seed;
    let order = app.viewer_sequence_order().to_vec();
    let mut fork = app.split_current_context_preserving_main_grid();
    assert!(!app.slideshow_playing);
    assert!(app.slideshow_shuffle.is_none());
    let start_idx = app.fullscreen_idx.unwrap_or(0);
    app.begin_slideshow_playback(start_idx);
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

#[test]
fn slideshow_shuffle_begin_does_not_read_rotation_metadata() {
    let ctx = egui::Context::default();
    let mut app = ready_pages(&ctx, 5);
    app.spread_mode = SpreadMode::LtrCover;
    app.settings.final_cover_spread_enabled = true;
    app.rotation_cache.clear();
    crate::ui_fullscreen::canonical_demand::with_resident_metadata_only_for_test(|| {
        app.begin_slideshow_playback(3);
    });
    assert!(app.rotation_cache.is_empty());
    assert_eq!(app.viewer_sequence_order().first(), Some(&3));
}

#[test]
fn slideshow_shuffle_list_baseline_keeps_spread_and_timer_targets() {
    for mode in [SpreadMode::Single, SpreadMode::Ltr, SpreadMode::LtrCover] {
        let ctx = egui::Context::default();
        let mut app = ready_pages(&ctx, 5);
        app.spread_mode = mode;
        app.fullscreen_idx = Some(0);
        app.settings.slideshow_order = SlideshowOrder::List;
        let pages = current_displayed_pages(&mut app);
        let target = app.slideshow_next_target(0);
        app.begin_slideshow_playback(0);
        assert!(!app.slideshow_shuffle_active());
        assert_eq!(current_displayed_pages(&mut app), pages);
        assert_eq!(app.slideshow_next_target(0), target);
        app.retire_slideshow_playback();
        assert_eq!(current_displayed_pages(&mut app), pages);
    }
}

#[test]
fn slideshow_shuffle_random_zip_pdf_books_keep_spreads_but_extracted_pages_are_single() {
    use book_materialization::{BookScope, ExtractedSurface, ProjectionRecipe};
    for pdf in [false, true] {
        for extracted in [false, true] {
            let ctx = egui::Context::default();
            let mut app = ready_pages(&ctx, 5);
            app.items = (0..5)
                .map(|idx| {
                    if pdf {
                        GridItem::PdfPage {
                            pdf_path: "c:/book.pdf".into(),
                            page_num: idx,
                            content_type: None,
                        }
                    } else {
                        GridItem::ZipImage {
                            zip_path: "c:/book.zip".into(),
                            entry_name: format!("{idx}.png"),
                        }
                    }
                })
                .collect();
            app.projection_recipe = if extracted {
                ProjectionRecipe::ExtractedResult(ExtractedSurface::Rating)
            } else if pdf {
                ProjectionRecipe::Book(BookScope::Document("c:/book.pdf".into()))
            } else {
                ProjectionRecipe::Book(BookScope::Archive {
                    logical_root: "c:/book.zip".into(),
                    prefix: vec![],
                })
            };
            app.bump_items_generation();
            app.spread_mode = SpreadMode::Ltr;
            app.fullscreen_idx = Some(2);
            let pages = current_displayed_pages(&mut app);
            app.begin_slideshow_playback(2);
            assert_eq!(app.slideshow_shuffle_active(), extracted);
            if extracted {
                assert_eq!(current_displayed_pages(&mut app), vec![2]);
            } else {
                assert_eq!(current_displayed_pages(&mut app), pages);
                assert_eq!(app.viewer_sequence_order(), app.current_reader_order());
                let book = app.projection_recipe.clone();
                app.projection_recipe = ProjectionRecipe::ExtractedResult(ExtractedSurface::Rating);
                app.refresh_slideshow_sequence();
                assert!(app.slideshow_shuffle_active());
                assert_eq!(current_displayed_pages(&mut app), vec![2]);
                app.projection_recipe = book;
                app.refresh_slideshow_sequence();
                assert!(!app.slideshow_shuffle_active());
                assert_eq!(current_displayed_pages(&mut app), pages);
            }
        }
    }
}

#[test]
fn slideshow_shuffle_deferred_open_uses_selected_idx_before_old_fullscreen_changes() {
    for (explicit, delayed) in [(false, false), (false, true), (true, false), (true, true)] {
        let ctx = egui::Context::default();
        let mut app = ready_pages(&ctx, 5);
        let folder = app.tmp.path().join("next-folder").join("child");
        std::fs::create_dir_all(&folder).unwrap();
        let pixels = image::RgbaImage::from_pixel(4, 4, image::Rgba([80, 90, 100, 255]));
        app.items = (0..5)
            .map(|idx| {
                let path = folder.join(format!("{idx}.png"));
                pixels.save(&path).unwrap();
                GridItem::Image(path)
            })
            .collect();
        app.bump_items_generation();
        app.current_folder = Some(folder.clone());
        app.page_identity_index =
            Arc::new(super::file_type_resume::PreparedPageIdentityIndex::prepare(
                &app.items,
                Some(&folder),
                Default::default(),
            ));
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::Stop;
        app.fullscreen_idx = if delayed { None } else { Some(0) };
        let _receiver = delayed.then(|| app.activate_live_sidecar_restore_for_test(folder.clone()));
        let target = if explicit {
            DeferredFsTarget::Preferred(crate::snapshot::SnapshotTarget::Fs(folder.join("3.png")))
        } else {
            DeferredFsTarget::First(ArchiveBookEntry::Activation)
        };
        let deferred = DeferredFsReopen {
            viewer_adoption: ViewerOpenAdoption::ContextContinuation,
            history_trigger: HistoryTrigger::UserChosen,
            resume_slideshow: true,
            target,
            position: (false).into(),
            from_explicit_open: false,
            preserve_after_password_prompt: false,
        };
        let (outcome, _) = app.open_deferred_fullscreen_after_enumerate(deferred);
        assert!(matches!(outcome, DeferredFsOpenOutcome::Opened));
        let selected = app.selected.expect("selected open target");
        if explicit {
            assert_eq!(selected, 3);
        }
        assert!(app.slideshow_shuffle_active());
        assert_eq!(app.viewer_sequence_order().first(), Some(&selected));
        if delayed {
            assert_eq!(app.fullscreen_idx, None);
            assert!(app.sidecar_restore_deferred_fullscreen_wait_active());
            app.finish_page_identity_preparation_for_test();
        }
        assert_eq!(app.fullscreen_idx, Some(selected));
        let mut displayed = Vec::new();
        for _ in 0..6 {
            if !app.slideshow_playing {
                break;
            }
            let current = app.fullscreen_idx.unwrap();
            displayed.push(current);
            app.advance_slideshow(&ctx, current);
        }
        assert!(!app.slideshow_playing);
        displayed.sort_unstable();
        assert_eq!(displayed, vec![0, 1, 2, 3, 4]);
    }
}

#[test]
fn slideshow_deferred_empty_folder_notice_uses_completed_landing_and_survives_cleanup() {
    for (order, resume, visible_image) in [
        (SlideshowOrder::Random, true, false),
        (SlideshowOrder::List, true, false),
        (SlideshowOrder::Random, false, false),
        (SlideshowOrder::Random, true, true),
    ] {
        let ctx = egui::Context::default();
        let mut app = ready_pages(&ctx, 1);
        let folder = app.tmp.path().join("deferred-notice");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("page.png");
        image::RgbImage::new(2, 3).save(&path).unwrap();
        app.items = vec![GridItem::Image(path)];
        app.current_folder = Some(folder.clone());
        app.visible_indices = if visible_image { vec![0] } else { Vec::new() };
        app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
        app.bump_items_generation();
        app.page_identity_index =
            Arc::new(super::file_type_resume::PreparedPageIdentityIndex::prepare(
                &app.items,
                Some(&folder),
                Default::default(),
            ));
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.slideshow_order = order;
        // Enumeration has replaced the content; its navigation owner still awaits a landing.
        app.capture_fs_nav_holdover(0);
        app.fullscreen_idx = None;
        app.feedback_toasts_for_test.clear();
        app.complete_deferred_book_composition_open(DeferredFsReopen {
            viewer_adoption: ViewerOpenAdoption::ContextContinuation,
            history_trigger: HistoryTrigger::AutoAdvance,
            resume_slideshow: resume,
            target: DeferredFsTarget::First(ArchiveBookEntry::Activation),
            position: BookOpenPosition::First,
            from_explicit_open: false,
            preserve_after_password_prompt: false,
        });
        assert_eq!(
            app.feedback_toasts_for_test
                .iter()
                .filter(|(message, _)| message
                    == "表示できる画像が無いため、スライドショーを停止しました")
                .count(),
            usize::from(order == SlideshowOrder::Random && resume && !visible_image)
        );
        if visible_image {
            assert!(app.fullscreen_idx.is_some());
            assert!(app.slideshow_playing);
        } else {
            assert!(!app.slideshow_playing);
            assert_eq!(app.fullscreen_idx, None);
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            if order == SlideshowOrder::Random && resume {
                assert_eq!(
                    app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
                    Some("表示できる画像が無いため、スライドショーを停止しました")
                );
            }
        }
    }
}

#[test]
fn slideshow_deferred_container_open_emits_no_empty_folder_notice() {
    // The folder shows only an archive that needs converting. Its open is handed to the
    // conversion owner (or refused there); either way the folder is not "without images".
    let ctx = egui::Context::default();
    let mut app = ready_pages(&ctx, 1);
    let folder = app.tmp.path().join("container-only");
    std::fs::create_dir_all(&folder).unwrap();
    let archive = folder.join("book.7z");
    std::fs::write(&archive, b"not an archive").unwrap();
    app.items = vec![GridItem::ConvertibleArchive {
        path: archive,
        format: crate::archive_converter::ArchiveFormat::SevenZ,
    }];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.current_folder = Some(folder.clone());
    app.visible_indices = vec![0];
    app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
    app.bump_items_generation();
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.slideshow_order = SlideshowOrder::Random;
    app.capture_fs_nav_holdover(0);
    app.fullscreen_idx = None;
    app.feedback_toasts_for_test.clear();
    app.complete_deferred_book_composition_open(DeferredFsReopen {
        viewer_adoption: ViewerOpenAdoption::ContextContinuation,
        history_trigger: HistoryTrigger::AutoAdvance,
        resume_slideshow: true,
        target: DeferredFsTarget::First(ArchiveBookEntry::Activation),
        position: BookOpenPosition::First,
        from_explicit_open: false,
        preserve_after_password_prompt: false,
    });
    // Everything else the notice asks for holds, so only the container keeps it quiet.
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert!(app.slideshow_random_eligible());
    assert_eq!(app.fullscreen_idx, None);
    assert_eq!(
        app.feedback_toasts_for_test
            .iter()
            .filter(
                |(message, _)| message == "表示できる画像が無いため、スライドショーを停止しました"
            )
            .count(),
        0
    );
}
