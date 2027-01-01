//! Production composition service with scanned physical folders and keyboard navigation.
use super::*;
use crate::app::tests::plain_folder_spread::{configure, make_folder};
use crate::book_composition::{
    BookCompositionProcessOwner, BookCompositionService, PresentationDecision,
};
use crate::ui_fullscreen::page_turn_submission_tests::draw_current;

fn folder_fixture(
    ctx: &egui::Context,
    mode: SpreadMode,
    enabled: bool,
    as_book: bool,
    count: usize,
) -> (crate::app::AppTestEnvForTest, BookCompositionProcessOwner) {
    folder_fixture_with_dims(ctx, mode, enabled, as_book, count, [80, 120])
}

fn folder_fixture_with_dims(
    ctx: &egui::Context,
    mode: SpreadMode,
    enabled: bool,
    as_book: bool,
    count: usize,
    dims: [u32; 2],
) -> (crate::app::AppTestEnvForTest, BookCompositionProcessOwner) {
    let mut app = crate::app::tests::phase_c_support::setup_app();
    configure(&mut app, true, as_book);
    app.settings.default_spread_mode = mode;
    app.settings.default_reading_flow = ReadingFlow::Paged;
    let folder = make_folder(app.tmp.path(), "keyboard-folder");
    for n in 1..=count {
        image::RgbImage::new(dims[0], dims[1])
            .save(folder.join(format!("{n:03}.jpg")))
            .unwrap();
    }
    let (service, owner) =
        BookCompositionService::spawn_at(app.tmp.path().join("composition-data"), None).unwrap();
    app.install_book_composition_runtime(service);
    app.load_folder_and_finish_for_test(folder.clone());
    app.finish_page_identity_preparation_for_test();
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert_eq!(app.items.len(), count);
    assert!(
        app.items
            .iter()
            .all(|item| matches!(item, GridItem::Image(_)))
    );
    assert_eq!(app.spread_mode, mode);
    app.reading_flow = ReadingFlow::Paged;
    app.fullscreen_idx = Some(0);
    app.settings.page_turn_animation_enabled = enabled;
    app.settings.page_turn_animation_duration_ms = 600;
    app.settings.final_cover_spread_enabled = false;
    for idx in 0..count {
        let pixels = Arc::new(egui::ColorImage::filled(
            [dims[0] as usize, dims[1] as usize],
            egui::Color32::GREEN,
        ));
        let tex = ctx.load_texture(
            format!("folder-source-{idx}"),
            pixels.clone(),
            egui::TextureOptions::LINEAR,
        );
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels,
                source_dims: Some(dims.map(|value| value as usize)),
                load_seq: 1,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        app.record_page_dims_for_spread(idx, (dims[0], dims[1]));
        app.record_page_layout_dims_for_spread(idx, (dims[0], dims[1]));
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
    }
    app.thumbnails = vec![ThumbnailState::Pending; count];
    install(ctx);
    install_fs_navigator_input_tracking(ctx);
    (app, owner)
}

fn frame(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    mut run: impl FnMut(&mut egui::Ui, &egui::Context),
) {
    frame_with_size(ctx, events, egui::vec2(600.0, 400.0), &mut run);
}

fn frame_with_size(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    size: egui::Vec2,
    mut run: impl FnMut(&mut egui::Ui, &egui::Context),
) {
    let _ = ctx
        .run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                focused: true,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| run(ui, ctx));
                })
            },
        )
        .drop_without_applying_deltas();
}

fn key(key: egui::Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn keyboard_next(app: &mut App, ctx: &egui::Context, from: usize) -> Option<ViewerOperationId> {
    app.begin_page_turn_viewer_frame(ctx, false);
    let mut operation = None;
    let is_spread = app.spread_mode.is_spread();
    let action = app.handle_fs_key_input_with_operation(ctx, from, is_spread, &mut operation);
    assert!(!action.page_nav.is_none());
    app.handle_fs_navigation_with_operation(
        ctx,
        action.close,
        action.close_to_page_list,
        action.ctrl_nav,
        action.sibling_nav(),
        action.mouse_nav,
        action.page_nav,
        action.jump_to,
        from,
        operation,
    );
    operation
}

#[test]
fn plain_folder_service_keyboard_turn_accepts_starts_and_finishes_single_and_spread() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    for as_book in [false, true] {
        for mode in [SpreadMode::Single, SpreadMode::Ltr, SpreadMode::Rtl] {
            #[cfg(windows)]
            crate::key_input::clear_test_frame();
            let ctx = egui::Context::default();
            let (mut app, owner) = folder_fixture(&ctx, mode, true, as_book, 8);
            let next_key = if mode.is_rtl() {
                egui::Key::ArrowLeft
            } else {
                egui::Key::ArrowRight
            };
            let target = if mode.is_spread() { 2 } else { 1 };
            // Resident sources are sufficient; ordinary paint prepares exact
            // finals before the input and retains only the outgoing episode.
            for anchor in [target, 0] {
                app.fullscreen_idx = Some(anchor);
                let demand = app.book_target_presentation_demand(anchor);
                app.retain_book_presentation_demand(&demand);
                frame(&ctx, Vec::new(), |ui, ctx| {
                    draw_current(&mut app, ui, ctx);
                });
            }
            let target_demand = app.book_target_presentation_demand(target);
            assert_eq!(
                app.book_presentation_current(&target_demand),
                PresentationDecision::Checking
            );
            take_test_events();
            let mut operation = None;
            let mut first_receipt = None;
            frame(
                &ctx,
                vec![key(next_key, true), key(next_key, false)],
                |ui, ctx| {
                    operation = keyboard_next(&mut app, ctx, 0);
                    assert_eq!(app.fullscreen_idx, Some(target));
                    let before_paint = take_test_events();
                    assert!(
                        before_paint.iter().any(|(_, kind, _)| *kind == "offered"),
                        "service-backed physical folder must accept the turn: {before_paint:?}"
                    );
                    assert!(!before_paint.iter().any(|(_, kind, reason)| *kind == "skip"
                        && *reason == "book_presentation_not_fully_allowed"));
                    let (_, sources) = draw_current(&mut app, ui, ctx);
                    let FsDisplayUnitSubmission::Paged(receipt) = sources.submission else {
                        panic!("paged output")
                    };
                    assert!(receipt.curl);
                    first_receipt = Some(receipt);
                },
            );
            assert!(first_receipt.unwrap().was_accepted());
            let PresentationState::Turning { offer, clock, .. } =
                &mut app.page_turn_presentation.state
            else {
                panic!("keyboard turn started")
            };
            assert_eq!(Some(offer.fact.operation_id), operation);
            assert_eq!(offer.submission.status(), SubmissionStatus::Started);
            let tracker = offer.submission.clone();
            *clock = MotionClock::Running {
                start_at: Instant::now() - offer.duration - Duration::from_millis(1),
            };
            for _ in 0..2 {
                frame(&ctx, Vec::new(), |ui, ctx| {
                    app.begin_page_turn_viewer_frame(ctx, false);
                    draw_current(&mut app, ui, ctx);
                });
            }
            assert_eq!(tracker.status(), SubmissionStatus::Finished);
            let events = take_test_events();
            for expected in ["start", "finish"] {
                assert!(
                    events
                        .iter()
                        .any(|(fact, kind, _)| Some(fact.operation_id) == operation
                            && *kind == expected),
                    "{events:?}"
                );
            }
            assert!(
                !events
                    .iter()
                    .any(|(_, kind, _)| matches!(*kind, "skip" | "cancel")),
                "{events:?}"
            );
            owner.shutdown_and_join();
        }
    }
}

#[test]
fn plain_folder_service_continuous_single_keeps_cold_metadata_bounded_to_admission() {
    let ctx = egui::Context::default();
    let (mut app, owner) = folder_fixture(&ctx, SpreadMode::Single, true, false, 40);
    app.reading_flow = ReadingFlow::Vertical;
    app.rotation_cache.clear();
    let (base, current) = app.continuous_reading_units_and_pos(0).unwrap();
    assert!(app.rotation_cache.is_empty());
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
    for _ in 0..2 {
        app.permitted_continuous_reading_layout(&ctx, rect, &base, current, false)
            .unwrap();
    }
    let admitted = app.book_presentation_demand_snapshot();
    assert!(!admitted.is_empty());
    assert!(admitted.len() < app.items.len());
    assert!(
        !app.rotation_cache.is_empty(),
        "admitted real pages resolve metadata"
    );
    // Geometry can shrink the final demand after the estimated first pass;
    // metadata for an earlier admitted neighbor may remain cached legitimately.
    assert!(app.rotation_cache.len() <= VERTICAL_READING_MAX_VISIBLE_PAGES);
    let unadmitted = base
        .iter()
        .rev()
        .flat_map(|unit| unit.presentation_demand())
        .find(|occurrence| !admitted.contains(occurrence))
        .unwrap();
    assert!(!app.rotation_cache.contains_key(&unadmitted.item_index));
    assert_eq!(
        app.book_presentation_allowed(&[unadmitted]),
        PresentationDecision::Checking
    );
    assert_eq!(
        app.book_presentation_target_allowed(&[unadmitted]),
        PresentationDecision::Allowed(vec![true])
    );
    owner.shutdown_and_join();
}

fn target_phase(app: &App) -> FsNavigationTargetPhase {
    let sequence = app
        .fs_holdover_tex
        .as_deref()
        .and_then(FsHoldover::navigation_sequence)
        .unwrap();
    let FsNavigationSequenceTarget::Display(target) = &sequence.target else {
        panic!("display target")
    };
    target.phase.clone()
}

fn configure_continuous(app: &mut App, flow: ReadingFlow, fit: FullscreenFitMode) {
    app.reading_flow = flow;
    app.settings.fullscreen_fit_mode = fit;
    app.settings.fullscreen_fit_no_upscale = false;
    app.settings.fullscreen_fit_no_downscale = false;
    app.settings.continuous_reading_gap_px = 20;
    app.settings.spread_page_gap_px = 0;
    app.settings.singleton_spread_first_enabled = false;
    app.fs_zoom = 1.0;
    app.fs_vertical_scroll = 0.0;
}

fn continuous_keyboard(app: &mut App, ctx: &egui::Context) {
    let from = app.fullscreen_idx.unwrap();
    app.begin_page_turn_viewer_frame(ctx, false);
    let mut operation = None;
    let action = app.handle_fs_key_input_with_operation(
        ctx,
        from,
        app.spread_mode.is_spread(),
        &mut operation,
    );
    assert!(
        action.page_nav.is_none(),
        "continuous keys scroll instead of paging"
    );
    app.handle_fs_navigation_with_operation(
        ctx,
        action.close,
        action.close_to_page_list,
        action.ctrl_nav,
        action.sibling_nav(),
        action.mouse_nav,
        action.page_nav,
        action.jump_to,
        from,
        operation,
    );
}

// Independent equal-size book model: physical extents, 20px inter-unit gaps,
// centered first unit, then a viewport sliding along the complete real book.
// No production layout/visibility helper supplies the expected set.
fn expected_continuous_pages(
    count: usize,
    per_unit: usize,
    extent: f32,
    viewport: f32,
    absolute_scroll: f32,
) -> Vec<usize> {
    let units = count / per_unit;
    (0..units)
        .filter(|&unit| {
            let center = viewport * 0.5 + unit as f32 * (extent + 20.0) - absolute_scroll;
            center + extent * 0.5 >= 0.0 && center - extent * 0.5 <= viewport
        })
        .flat_map(|unit| unit * per_unit..(unit + 1) * per_unit)
        .collect()
}

fn install_continuous_thumbnails(app: &mut App, ctx: &egui::Context, dims: [u32; 2]) {
    let mut a = dims[0];
    let mut b = dims[1];
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let size = [(dims[0] / a) as usize, (dims[1] / a) as usize];
    let pixels = Arc::new(egui::ColorImage::filled(size, egui::Color32::GREEN));
    for idx in 0..app.items.len() {
        let tex = ctx.load_texture(
            format!("continuous-thumbnail-{idx}"),
            pixels.clone(),
            egui::TextureOptions::LINEAR,
        );

        app.thumbnails[idx] = ThumbnailState::loaded_raster(
            tex,
            crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
            false,
            size[0].max(size[1]) as u32,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((dims[0], dims[1])),
            None,
        );
        app.thumb_pixels.insert(idx, pixels.clone());
    }
}

fn continuous_navigation_case(
    flow: ReadingFlow,
    direction: ReadingDirection,
    mode: SpreadMode,
    dims: [u32; 2],
    count: usize,
    fit: FullscreenFitMode,
    extent: f32,
) {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    let ctx = egui::Context::default();
    let (mut app, owner) = folder_fixture_with_dims(&ctx, mode, false, true, count, dims);
    configure_continuous(&mut app, flow, fit);
    install_continuous_thumbnails(&mut app, &ctx, dims);
    app.reading_direction = direction;
    let per_unit = if mode.is_spread() { 2 } else { 1 };
    let viewport = if flow.is_horizontal() { 1920.0 } else { 1200.0 };
    let last_center = (count / per_unit - 1) as f32 * (extent + 20.0);
    let min = (viewport - extent) * 0.5;
    let max = last_center - min;
    let mut scroll = min;
    let mut frame_number = 0;
    let mut check_frame = |app: &mut App, events: Vec<egui::Event>, scroll: f32| {
        frame_with_size(&ctx, events, egui::vec2(1920.0, 1200.0), |ui, ctx| {
            continuous_keyboard(app, ctx);
            let idx = app.fullscreen_idx.unwrap();
            let decision = app.fs_page_turn_decision_for_frame(ctx, idx);
            let painted =
                app.draw_fs_continuous_reading(ui, ctx, ui.max_rect(), idx, false, decision);
            let expected = expected_continuous_pages(count, per_unit, extent, viewport, scroll);
            let mut actual = app
                .fullscreen_page_layout
                .page_indices()
                .collect::<Vec<_>>();
            actual.sort_unstable();
            assert!(!actual.is_empty(), "black frame {frame_number}");
            assert_eq!(actual, expected, "frame {frame_number}, scroll={scroll}");
            let mut textured = painted
                .pages
                .iter()
                .map(|p| p.occurrence.idx)
                .collect::<Vec<_>>();
            textured.sort_unstable();
            assert_eq!(
                textured, expected,
                "all expected pages must have paint resources"
            );
            frame_number += 1;
        });
    };
    check_frame(&mut app, Vec::new(), scroll);
    for (key_name, forward) in [(egui::Key::PageDown, true), (egui::Key::PageUp, false)] {
        let mut reached = false;
        for press in 0..count * 3 {
            let previous = app.fullscreen_idx.unwrap();
            scroll = (scroll
                + if forward {
                    viewport * 0.85
                } else {
                    -viewport * 0.85
                })
            .clamp(min, max);
            check_frame(
                &mut app,
                vec![key(key_name, true), key(key_name, false)],
                scroll,
            );
            let current = app.fullscreen_idx.unwrap();
            assert!(if forward {
                current >= previous
            } else {
                current <= previous
            });
            // In particular, the third PageDown is checked in its own input pass.
            for _ in 0..3 {
                check_frame(&mut app, Vec::new(), scroll);
            }
            if scroll == if forward { max } else { min } {
                // The anchor is the nearest unit to the viewport center; a
                // short final page reaches the edge before its center does.
                let expected_anchor = (scroll / (extent + 20.0)).round() as usize * per_unit;
                assert_eq!(current, expected_anchor);
                let edge_page = if forward { count - 1 } else { 0 };
                assert!(
                    app.fullscreen_page_layout
                        .page_indices()
                        .any(|idx| idx == edge_page)
                );
                reached = true;
                break;
            }
            assert!(
                press + 1 < count * 3,
                "navigation must reach the book boundary"
            );
        }
        assert!(reached);
    }
    owner.shutdown_and_join();
}

#[test]
fn plain_folder_continuous_horizontal_page_keys_never_black_ltr() {
    continuous_navigation_case(
        ReadingFlow::Horizontal,
        ReadingDirection::Ltr,
        SpreadMode::Single,
        [800, 1130],
        9,
        FullscreenFitMode::Height,
        (800.0_f32 * 1200.0 / 1130.0).floor(),
    );
}

#[test]
fn plain_folder_continuous_horizontal_page_keys_never_black_rtl() {
    continuous_navigation_case(
        ReadingFlow::Horizontal,
        ReadingDirection::Rtl,
        SpreadMode::Single,
        [800, 1130],
        9,
        FullscreenFitMode::Height,
        (800.0_f32 * 1200.0 / 1130.0).floor(),
    );
}

#[test]
fn plain_folder_continuous_short_vertical_page_keys_never_black() {
    continuous_navigation_case(
        ReadingFlow::Vertical,
        ReadingDirection::Ltr,
        SpreadMode::Single,
        [1600, 500],
        9,
        FullscreenFitMode::Width,
        600.0,
    );
}

#[test]
fn plain_folder_continuous_narrow_spreads_page_keys_never_black() {
    continuous_navigation_case(
        ReadingFlow::Horizontal,
        ReadingDirection::Ltr,
        SpreadMode::Ltr,
        [200, 1200],
        18,
        FullscreenFitMode::Height,
        400.0,
    );
}

#[path = "plain_folder_continuous_measurement_tests.rs"]
mod plain_folder_continuous_measurement_tests;

fn unavailable_current_page_case(failed: bool) {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    let ctx = egui::Context::default();
    let (mut app, owner) =
        folder_fixture_with_dims(&ctx, SpreadMode::Single, false, true, 9, [800, 1130]);
    configure_continuous(&mut app, ReadingFlow::Horizontal, FullscreenFitMode::Height);
    install_continuous_thumbnails(&mut app, &ctx, [800, 1130]);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1200.0));
    let extent = (800.0_f32 * 1200.0 / 1130.0).floor();
    // Keep the middle page as the current anchor until the input. It has no material
    // during the initial visible admission either, so no old basis can mask it.
    app.fullscreen_idx = Some(4);
    app.fs_cache.remove(&4);
    app.thumbnails[4] = if failed {
        ThumbnailState::Failed
    } else {
        ThumbnailState::Pending
    };
    app.thumb_pixels.remove(&4);
    if failed {
        app.fs_cache.insert(4, FsCacheEntry::Failed);
    }
    let (base, pos) = app.continuous_reading_units_and_pos(4).unwrap();
    app.permitted_continuous_reading_layout(&ctx, rect, &base, pos, false)
        .unwrap();
    let mut expected_scroll = 4.0 * (extent + 20.0);
    let end_scroll = 8.0 * (extent + 20.0) - (1920.0 - extent) * 0.5;
    for press in 1..=3 {
        expected_scroll = (expected_scroll + 1920.0 * 0.85).min(end_scroll);
        let expected = expected_continuous_pages(9, 1, extent, 1920.0, expected_scroll);
        for idle in 0..=1 {
            let events = if idle == 0 {
                vec![
                    key(egui::Key::PageDown, true),
                    key(egui::Key::PageDown, false),
                ]
            } else {
                Vec::new()
            };
            frame_with_size(&ctx, events, rect.size(), |ui, ctx| {
                continuous_keyboard(&mut app, ctx);
                let idx = app.fullscreen_idx.unwrap();
                let (base, pos) = app.continuous_reading_units_and_pos(idx).unwrap();
                let (_, _, visible, _, _) = app
                    .permitted_continuous_reading_layout(ctx, rect, &base, pos, false)
                    .expect("input frame must converge without a resident current page");
                let actual = visible
                    .iter()
                    .flat_map(|&position| base[position].source_indices())
                    .collect::<Vec<_>>();
                assert_eq!(actual, expected, "press={press}, idle={idle}");
                app.draw_fs_continuous_reading(
                    ui,
                    ctx,
                    rect,
                    idx,
                    false,
                    FsPageTurnDecision::normal(),
                );
                assert!(
                    expected
                        .iter()
                        .all(|idx| app.fs_vertical_cache_keep_set.contains(idx)),
                    "prefetch owner must advance"
                );
            });
        }
    }
    owner.shutdown_and_join();
}

#[test]
fn plain_folder_continuous_known_dims_loading_converges_on_input_frame() {
    unavailable_current_page_case(false);
}

#[test]
fn plain_folder_continuous_known_dims_failed_converges_on_input_frame() {
    unavailable_current_page_case(true);
}

#[test]
fn plain_folder_continuous_unknown_dims_spread_converges() {
    let ctx = egui::Context::default();
    let (mut app, owner) =
        folder_fixture_with_dims(&ctx, SpreadMode::Ltr, false, true, 20, [200, 1200]);
    configure_continuous(&mut app, ReadingFlow::Horizontal, FullscreenFitMode::Height);
    install_continuous_thumbnails(&mut app, &ctx, [200, 1200]);
    app.fs_cache.remove(&0);
    app.thumbnails[0] = ThumbnailState::Pending;
    app.thumb_pixels.remove(&0);
    app.page_dims_cache.clear();
    for idx in 1..20 {
        app.record_page_dims_for_spread(idx, (200, 1200));
        app.record_page_layout_dims_for_spread(idx, (200, 1200));
    }
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1200.0));
    let (units, pos) = app.continuous_reading_units_and_pos(0).unwrap();
    app.permitted_continuous_reading_layout(&ctx, rect, &units, pos, false)
        .unwrap();
    app.fs_vertical_scroll = 2780.0;
    let (_, _, visible, _, _) = app
        .permitted_continuous_reading_layout(&ctx, rect, &units, pos, false)
        .expect("unknown source keeps its two-slot fallback extent");
    let (_, _, next, _, _) = app
        .permitted_continuous_reading_layout(&ctx, rect, &units, pos, false)
        .unwrap();
    // Complete real book: first unit = 1920 fallback + 200 known,
    // later units = 400, gap = 20. At scroll 2780 units 2..=7 intersect.
    assert_eq!(visible, vec![2, 3, 4, 5, 6, 7]);
    assert_eq!(visible, next);
    owner.shutdown_and_join();
}

fn specified_reference_eviction_case(mode: SpreadMode) {
    let ctx = egui::Context::default();
    let spread = mode.is_spread();
    let dims = if spread { [424, 1200] } else { [849, 1200] };
    let count = if spread { 18 } else { 9 };
    let anchor = if spread { 8 } else { 4 };
    let (mut app, owner) = folder_fixture_with_dims(&ctx, mode, false, true, count, dims);
    configure_continuous(
        &mut app,
        ReadingFlow::Horizontal,
        FullscreenFitMode::SpecifiedScale,
    );
    app.settings.fullscreen_specified_scale = crate::settings::FullscreenSpecifiedScale {
        width: crate::settings::SpecifiedScaleAxisSetting::disabled(
            crate::settings::SpecifiedScaleAxis::PercentTenths(1000),
        ),
        height: crate::settings::SpecifiedScaleAxisSetting::enabled(
            crate::settings::SpecifiedScaleAxis::PercentTenths(1000),
        ),
    };
    app.fullscreen_idx = Some(anchor);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1200.0));
    let (units, current) = app.continuous_reading_units_and_pos(anchor).unwrap();
    assert_eq!(current, 4);
    for _ in 0..2 {
        app.permitted_continuous_reading_layout(&ctx, rect, &units, current, false)
            .unwrap();
    }
    assert!(matches!(
        app.fs_continuous_fit_reference,
        ContinuousSpecifiedFitReference::Specified { base: Some(_), .. }
    ));
    // Only the reference's first page loses its material. In Spread its
    // partner stays resident, so reference recomputation must retain the pair.
    app.fs_cache.remove(&anchor);
    app.thumbnails[anchor] = ThumbnailState::Pending;
    app.thumb_pixels.remove(&anchor);
    app.fs_vertical_scroll = 1632.0;
    for _ in 0..2 {
        let (_, _, visible, _, _) = app
            .permitted_continuous_reading_layout(&ctx, rect, &units, current, false)
            .expect("confirmed reference geometry must survive material eviction");
        assert_eq!(visible, vec![5, 6, 7]);
        assert_eq!(app.fs_vertical_scroll, 1632.0);
        assert_eq!(
            app.book_presentation_allowed(&units[current].presentation_demand()),
            PresentationDecision::Checking
        );
    }
    owner.shutdown_and_join();
}

#[test]
fn plain_folder_continuous_specified_reference_evicted_converges() {
    specified_reference_eviction_case(SpreadMode::Single);
}

#[test]
fn plain_folder_continuous_specified_reference_spread_partner_evicted_converges() {
    specified_reference_eviction_case(SpreadMode::Ltr);
}

// Keep this benchmark independent of the fix and its test instrumentation, so
// the identical function can measure both sides of the production change.
#[test]
#[ignore = "manual timing: 100 layouts of a synthetic 10,000-page image folder"]
fn plain_folder_continuous_ten_thousand_layout_median() {
    let ctx = egui::Context::default();
    let mut app = crate::app::tests::phase_c_support::setup_app();
    let (service, owner) =
        BookCompositionService::spawn_at(app.tmp.path().join("composition-data"), None).unwrap();
    app.install_book_composition_runtime(service);
    app.items = (0..10_000).map(|idx| GridItem::Image(PathBuf::from(format!(
        "C:/計測用の画像フォルダ/長い日本語の作品名と作者名/横連結の測定寸法保持の検証/{idx:05}.jpg"
    )))).collect();
    app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
    app.visible_indices = (0..app.items.len()).collect();
    app.spread_mode = SpreadMode::Single;
    app.fullscreen_idx = Some(0);
    app.reading_flow = ReadingFlow::Horizontal;
    app.settings.fullscreen_fit_mode = FullscreenFitMode::Height;
    app.settings.fullscreen_fit_no_upscale = false;
    app.settings.fullscreen_fit_no_downscale = false;
    app.settings.continuous_reading_gap_px = 20;
    app.fs_zoom = 1.0;
    app.fs_vertical_scroll = 0.0;
    let pixels = Arc::new(egui::ColorImage::filled([80, 113], egui::Color32::GREEN));
    for idx in 0..40 {
        let tex = ctx.load_texture(
            format!("timing-source-{idx}"),
            pixels.clone(),
            egui::TextureOptions::LINEAR,
        );

        app.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels: pixels.clone(),
                source_dims: Some([80, 113]),
                load_seq: 1,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
    }
    let (units, current) = app.continuous_reading_units_and_pos(0).unwrap();
    assert_eq!(units.len(), 10_000);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1200.0));
    // Visit real layouts to fill the bounded memory through admission, then
    // return to the measured viewport. No artificial entries or new types.
    for position in 0..39 {
        app.fs_vertical_scroll = 0.0;
        for _ in 0..2 {
            std::hint::black_box(
                app.permitted_continuous_reading_layout(&ctx, rect, &units, position, false),
            );
        }
    }
    app.fs_vertical_scroll = 0.0;
    for _ in 0..4 {
        std::hint::black_box(
            app.permitted_continuous_reading_layout(&ctx, rect, &units, current, false),
        );
    }
    let demand = app.book_presentation_demand_snapshot();
    assert!(!demand.is_empty());
    assert!(demand.len() <= VERTICAL_READING_MAX_VISIBLE_PAGES);
    assert_eq!(
        app.book_presentation_allowed(&units.last().unwrap().presentation_demand()),
        PresentationDecision::Checking,
        "offscreen units must exercise retained measurement lookup"
    );
    let mut elapsed = Vec::with_capacity(100);
    let total = Instant::now();
    for _ in 0..100 {
        let started = Instant::now();
        std::hint::black_box(
            app.permitted_continuous_reading_layout(&ctx, rect, &units, current, false),
        );
        elapsed.push(started.elapsed());
        assert!(
            total.elapsed() < Duration::from_secs(60),
            "timing budget exceeded"
        );
    }
    elapsed.sort_unstable();
    eprintln!(
        "10,000 folder pages: median permitted layout = {:?} ({} samples)",
        elapsed[elapsed.len() / 2],
        elapsed.len()
    );
    owner.shutdown_and_join();
}

#[test]
fn plain_folder_service_on_off_target_readiness_requests_burst_and_load() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    for enabled in [false, true] {
        #[cfg(windows)]
        crate::key_input::clear_test_frame();
        let ctx = egui::Context::default();
        let (mut app, owner) = folder_fixture(&ctx, SpreadMode::Single, enabled, false, 8);
        let _ = app.ensure_final_composite_texture(&ctx, 1).unwrap();
        assert!(app.begin_fs_page_navigation_sequence(&ctx, 0, 1, false));
        app.fullscreen_idx = Some(1);
        assert!(matches!(
            target_phase(&app),
            FsNavigationTargetPhase::Awaiting { .. }
        ));
        frame(&ctx, Vec::new(), |_, ctx| {
            app.fs_page_turn_decision_for_frame(ctx, 1);
        });
        assert!(
            matches!(
                target_phase(&app),
                FsNavigationTargetPhase::Ready {
                    presentation: FsNavigationPresentation::Materialized,
                    ..
                }
            ),
            "ON={enabled}: resident target readiness must advance before visible admission"
        );

        // A source-less target still enters the existing thumbnail/rendition
        // request owner even while its visible occurrence is not retained.
        app.fs_holdover_tex = None;
        app.fs_cache.remove(&4);
        app.requested.remove(&4);
        app.keep_set.remove(&4);
        assert!(app.begin_fs_page_navigation_sequence(&ctx, 1, 4, true));
        app.fullscreen_idx = Some(4);
        frame(&ctx, Vec::new(), |_, ctx| {
            app.fs_page_turn_decision_for_frame(ctx, 4);
        });
        assert!(
            app.keep_set.contains(&4),
            "ON={enabled}: target thumbnail demand"
        );
        assert!(
            app.requested.contains_key(&4),
            "ON={enabled}: target thumbnail request"
        );
        assert!(
            app.passthrough_last_call.contains_key(&4),
            "ON={enabled}: rendition requested"
        );
        assert!(matches!(
            target_phase(&app),
            FsNavigationTargetPhase::Awaiting { .. }
        ));
        let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::WHITE));
        app.thumbnails[4] = ThumbnailState::loaded_raster(
            ctx.load_texture(
                "folder-rendition",
                pixels.clone(),
                egui::TextureOptions::LINEAR,
            ),
            crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
            false,
            120,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((80, 120)),
            None,
        );
        app.thumb_pixels.insert(4, pixels);
        frame(&ctx, Vec::new(), |_, ctx| {
            app.fs_page_turn_decision_for_frame(ctx, 4);
        });
        assert!(
            matches!(
                target_phase(&app),
                FsNavigationTargetPhase::Ready {
                    presentation: FsNavigationPresentation::Rendition,
                    ..
                }
            ),
            "ON={enabled}: target rendition readiness"
        );

        // The newly reachable input-level probe must retire a stale burst when
        // the key has been released. No real desktop input is sampled.
        #[cfg(windows)]
        {
            let viewport = app.fullscreen_viewport_id();
            let burst_id = egui::Id::unique(("fs_page_turn_burst", viewport));
            let burst = FsPageTurnBurstState::default()
                .advance(app.items_generation, 2, 3)
                .advance(app.items_generation, 3, 4);
            ctx.data_mut(|data| data.insert_temp(burst_id, burst));
            frame(&ctx, Vec::new(), |_, ctx| {
                app.fs_page_turn_decision_for_frame(ctx, 4);
            });
            assert_eq!(
                ctx.data(|data| data.get_temp::<FsPageTurnBurstState>(burst_id)),
                Some(FsPageTurnBurstState::Idle)
            );
        }

        app.fs_holdover_tex = None;
        app.fullscreen_idx = Some(6);
        app.fs_cache.remove(&6);
        app.fs_pending.remove(&6);
        assert_eq!(
            app.fs_page_load_state(6),
            crate::app::FsPageLoadState::NeedsLoad
        );
        let demand = app.book_target_presentation_demand(6);
        assert_eq!(
            app.book_presentation_current(&demand),
            PresentationDecision::Checking
        );
        frame(&ctx, Vec::new(), |_, ctx| {
            app.prepare_viewer_target_for_frame(ctx, 6, None);
        });
        assert_ne!(
            app.fs_page_load_state(6),
            crate::app::FsPageLoadState::NeedsLoad,
            "ON={enabled}: normal target load must run before visible admission"
        );
        owner.shutdown_and_join();
    }
}
