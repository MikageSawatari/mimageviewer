use super::*;
use crate::canonical_image_loader::CanonicalAnimatedFormat;
use crate::fs_animation::{AnimationStream, AnimationStreamMessage, AnimationStreamPoll};
use crate::fs_page_load_scheduler::{FsPageLoadContract, FsPageLoadPriority, FsPageLoadScheduler};
use std::sync::{Arc, mpsc};
use std::time::Instant;

fn fixture(
    ctx: &egui::Context,
    current_frame: usize,
    playback: AnimationPlayback,
    playable: bool,
) -> (
    crate::app::AppTestEnvForTest,
    mpsc::Sender<AnimationStreamMessage>,
) {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![GridItem::Image(app.tmp.path().join("animation.webp"))];
    app.fullscreen_idx = Some(0);
    let ticket = FsPageLoadScheduler::new().request(
        1,
        0,
        FsPageLoadPriority::High,
        FsPageLoadContract::Sequential,
        None,
        0,
    );
    let (tx, rx) = mpsc::channel();
    let frame_pixels: Vec<_> = [egui::Color32::RED, egui::Color32::GREEN]
        .into_iter()
        .map(|color| Arc::new(egui::ColorImage::filled([1, 1], color)))
        .collect();
    let frames = frame_pixels
        .iter()
        .zip([0.04, 0.08])
        .enumerate()
        .map(|(index, (pixels, delay))| {
            (
                ctx.load_texture(
                    format!("fs_0_f{index}"),
                    Arc::clone(pixels),
                    egui::TextureOptions::LINEAR,
                ),
                delay,
            )
        })
        .collect();
    app.fs_cache.insert(
        0,
        FsCacheEntry::Animated {
            frames,
            frame_pixels,
            current_frame,
            playback,
            stream: Some(AnimationStream {
                rx,
                ticket,
                format: CanonicalAnimatedFormat::WebP,
                playable,
                total_frames: Some(3),
                expansion_started_at: Some(Instant::now()),
                head_created_at: Instant::now(),
            }),
            source_dims: Some([1, 1]),
            load_seq: 0,
        },
    );
    (app, tx)
}

fn advance_at(app: &mut App, ctx: &egui::Context, now: f64) {
    ctx.run_pass(
        egui::RawInput {
            time: Some(now),
            ..Default::default()
        },
        |ctx| app.advance_animation(ctx, 0),
    )
    .drop_without_applying_deltas();
}

fn position_and_deadline(app: &App) -> (usize, Option<f64>, usize) {
    let Some(FsCacheEntry::Animated {
        frames,
        current_frame,
        playback,
        ..
    }) = app.fs_cache.get(&0)
    else {
        panic!("expected animation cache entry");
    };
    let deadline = match playback {
        AnimationPlayback::Playing { next_frame_at } => Some(*next_frame_at),
        AnimationPlayback::Paused => None,
    };
    (*current_frame, deadline, frames.len())
}

fn poll(app: &mut App, ctx: &egui::Context, now: f64) -> AnimationStreamPoll {
    app.fs_cache
        .get_mut(&0)
        .unwrap()
        .poll_animation_stream(ctx, 0, now)
}

#[test]
fn anim_stream_1082_advance_waits_for_start_and_preserves_first_frame_delay() {
    let ctx = egui::Context::default();
    let (mut app, tx) = fixture(
        &ctx,
        0,
        AnimationPlayback::Playing { next_frame_at: 0.0 },
        false,
    );
    advance_at(&mut app, &ctx, 10.0);
    assert_eq!(position_and_deadline(&app), (0, Some(0.0), 2));

    tx.send(AnimationStreamMessage::Start).unwrap();
    assert_eq!(poll(&mut app, &ctx, 10.0), AnimationStreamPoll::Started);
    advance_at(&mut app, &ctx, 10.0);
    assert_eq!(position_and_deadline(&app), (0, Some(10.04), 2));
    advance_at(&mut app, &ctx, 10.03);
    assert_eq!(position_and_deadline(&app), (0, Some(10.04), 2));
    advance_at(&mut app, &ctx, 10.05);
    let (frame, deadline, _) = position_and_deadline(&app);
    assert_eq!(frame, 1);
    assert!((deadline.unwrap() - 10.13).abs() < 1e-9);
    drop(app);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_paused_start_waits_for_resume_before_advancing() {
    let ctx = egui::Context::default();
    let (mut app, tx) = fixture(&ctx, 0, AnimationPlayback::Paused, false);
    tx.send(AnimationStreamMessage::Start).unwrap();
    assert_eq!(poll(&mut app, &ctx, 10.0), AnimationStreamPoll::Started);
    advance_at(&mut app, &ctx, 12.0);
    assert_eq!(position_and_deadline(&app), (0, None, 2));

    assert!(app.fs_cache.get_mut(&0).unwrap().toggle_animation(20.0));
    advance_at(&mut app, &ctx, 20.0);
    assert_eq!(position_and_deadline(&app), (0, Some(20.04), 2));
    advance_at(&mut app, &ctx, 20.05);
    assert_eq!(position_and_deadline(&app).0, 1);
    drop(app);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_tail_wait_keeps_deadline_then_appends_and_loops_after_end() {
    let ctx = egui::Context::default();
    let (mut app, tx) = fixture(
        &ctx,
        1,
        AnimationPlayback::Playing { next_frame_at: 1.0 },
        true,
    );
    advance_at(&mut app, &ctx, 2.0);
    advance_at(&mut app, &ctx, 3.0);
    assert_eq!(position_and_deadline(&app), (1, Some(1.0), 2));

    tx.send(AnimationStreamMessage::Frame(
        egui::ColorImage::filled([1, 1], egui::Color32::BLUE),
        0.12,
    ))
    .unwrap();
    tx.send(AnimationStreamMessage::End).unwrap();
    assert_eq!(poll(&mut app, &ctx, 3.0), AnimationStreamPoll::Frame);
    advance_at(&mut app, &ctx, 3.0);
    assert_eq!(position_and_deadline(&app), (2, Some(3.12), 3));
    assert!(matches!(
        poll(&mut app, &ctx, 3.01),
        AnimationStreamPoll::Completed { frames: 3, .. }
    ));
    assert_eq!(position_and_deadline(&app), (2, Some(3.12), 3));
    advance_at(&mut app, &ctx, 3.2);
    assert_eq!(position_and_deadline(&app), (0, Some(3.24), 3));
    drop(app);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_s_slow_first_loop_waits_without_skipping_then_obeys_second_loop_delays() {
    for format in [CanonicalAnimatedFormat::WebP, CanonicalAnimatedFormat::Apng] {
        let ctx = egui::Context::default();
        let (mut app, tx) = fixture(
            &ctx,
            0,
            AnimationPlayback::Playing { next_frame_at: 0.0 },
            false,
        );
        if let Some(FsCacheEntry::Animated {
            frames,
            frame_pixels,
            stream: Some(stream),
            ..
        }) = app.fs_cache.get_mut(&0)
        {
            frames.truncate(1);
            frame_pixels.truncate(1);
            stream.format = format;
        }
        let service_and_draw = |app: &mut App, now| {
            ctx.run_pass(
                egui::RawInput {
                    time: Some(now),
                    ..Default::default()
                },
                |ctx| {
                    app.poll_prefetch(ctx, PollPrefetchOrigin::TopLevel);
                    app.poll_prefetch(ctx, PollPrefetchOrigin::FullscreenViewport);
                    app.advance_animation(ctx, 0);
                },
            )
            .drop_without_applying_deltas();
        };
        let assert_position = |app: &App, frame, deadline: f64, count| {
            let actual = position_and_deadline(app);
            assert_eq!((actual.0, actual.2), (frame, count));
            assert!(
                (actual.1.unwrap() - deadline).abs() < 1e-9,
                "deadline={actual:?}, expected={deadline}"
            );
        };
        tx.send(AnimationStreamMessage::Start).unwrap();
        service_and_draw(&mut app, 10.0);
        assert_position(&app, 0, 10.04, 1);
        assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Animated {
            stream: Some(stream), ..
        }) if stream.playable));
        service_and_draw(&mut app, 10.1);
        service_and_draw(&mut app, 10.5);
        assert_position(&app, 0, 10.04, 1);
        for (color, delay) in [(egui::Color32::GREEN, 0.08), (egui::Color32::BLUE, 0.12)] {
            tx.send(AnimationStreamMessage::Frame(
                egui::ColorImage::filled([1, 1], color),
                delay,
            ))
            .unwrap();
        }
        service_and_draw(&mut app, 11.0);
        assert_position(&app, 1, 11.08, 2);
        service_and_draw(&mut app, 12.0);
        assert_position(&app, 2, 12.12, 3);
        service_and_draw(&mut app, 13.0);
        assert_position(&app, 2, 12.12, 3);
        tx.send(AnimationStreamMessage::End).unwrap();
        service_and_draw(&mut app, 13.1);
        assert_position(&app, 0, 13.14, 3);
        assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Animated {
            stream: None, frames, frame_pixels, ..
        }) if frames.iter().map(|(_, delay)| *delay).collect::<Vec<_>>() == vec![0.04, 0.08, 0.12]
            && frame_pixels.iter().map(|pixels| pixels.pixels()[0]).collect::<Vec<_>>()
                == vec![egui::Color32::RED, egui::Color32::GREEN, egui::Color32::BLUE]));
        // The complete second loop uses each frame's delay, without decoder stalls.
        service_and_draw(&mut app, 13.13);
        assert_eq!(position_and_deadline(&app).0, 0);
        service_and_draw(&mut app, 13.15);
        assert_position(&app, 1, 13.23, 3);
        service_and_draw(&mut app, 13.22);
        assert_eq!(position_and_deadline(&app).0, 1);
        service_and_draw(&mut app, 13.24);
        assert_position(&app, 2, 13.36, 3);
        service_and_draw(&mut app, 13.35);
        assert_eq!(position_and_deadline(&app).0, 2);
        service_and_draw(&mut app, 13.37);
        assert_position(&app, 0, 13.41, 3);
        drop(app);
        ctx.tex_manager().write().take_delta().clear();
    }
}

#[test]
fn anim_stream_1082_split_source_repeated_advance_never_drains_or_uploads_frames() {
    let ctx = egui::Context::default();
    let (mut app, tx) = fixture(
        &ctx,
        0,
        AnimationPlayback::Playing {
            next_frame_at: 100.0,
        },
        true,
    );
    ctx.tex_manager().write().take_delta().clear();
    tx.send(AnimationStreamMessage::Frame(
        egui::ColorImage::filled([1, 1], egui::Color32::BLUE),
        0.12,
    ))
    .unwrap();
    tx.send(AnimationStreamMessage::End).unwrap();
    // Split continuous display draws the same source twice in a single pass.
    let output = ctx.run_pass(
        egui::RawInput {
            time: Some(1.0),
            ..Default::default()
        },
        |ctx| {
            app.advance_animation(ctx, 0);
            app.advance_animation(ctx, 0);
        },
    );
    assert_eq!(position_and_deadline(&app), (0, Some(100.0), 2));
    let mut delta = ctx.tex_manager().write().take_delta();
    assert!(
        delta
            .set
            .keys()
            .chain(output.textures_delta.set.keys())
            .all(|id| *id == egui::TextureId::Managed(0)),
        "the pass may initialize its font atlas, but must not upload animation frames"
    );
    delta.clear();
    output.drop_without_applying_deltas();
    assert_eq!(poll(&mut app, &ctx, 1.0), AnimationStreamPoll::Frame);
    assert_eq!(position_and_deadline(&app).2, 3);
    drop(app);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_display_set_matches_continuous_units_across_presentations() {
    use crate::page_split::PageSlice;
    use crate::settings::FinalCoverSpreadPreference;

    let ctx = egui::Context::default();
    for mixed_video in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        let book = app.tmp.path().join("parity.zip");
        app.current_folder = Some(book.clone());
        app.items = (0..if mixed_video { 5 } else { 4 })
            .map(|idx| {
                if mixed_video && idx == 1 {
                    GridItem::Video(app.tmp.path().join("between-pages.mp4"))
                } else {
                    GridItem::ZipImage {
                        zip_path: book.clone(),
                        entry_name: format!("{idx:03}.webp"),
                    }
                }
            })
            .collect();
        app.visible_indices = (0..app.items.len()).collect();
        app.details_order = app.visible_indices.clone();
        app.items_generation += 1;
        app.viewer_navigation_caches.invalidate();
        app.settings.final_cover_spread_enabled = true;
        app.final_cover_spread_preference = FinalCoverSpreadPreference::On;
        app.settings.singleton_spread_first_enabled = false;
        app.settings.singleton_spread_last_enabled = false;
        let image_indices: Vec<_> = (0..app.items.len())
            .filter(|idx| !mixed_video || *idx != 1)
            .collect();
        let wide_idx = image_indices[2];
        for &idx in &image_indices {
            let dims = if idx == wide_idx {
                (1800, 900)
            } else {
                (600, 900)
            };
            app.rotation_cache
                .insert(idx, crate::rotation_db::Rotation::None);
            app.record_page_dims_for_spread(idx, dims);
            let pixels = Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::WHITE));
            let tex = ctx.load_texture(
                format!("parity-{mixed_video}-{idx}"),
                Arc::clone(&pixels),
                egui::TextureOptions::LINEAR,
            );
            app.fs_cache.insert(
                idx,
                FsCacheEntry::Static {
                    pdf_metadata: None,
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    tex,
                    pixels,
                    source_dims: Some([dims.0 as usize, dims.1 as usize]),
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
        }
        for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
            app.reading_flow = flow;
            for mode in [
                SpreadMode::Single,
                SpreadMode::Ltr,
                SpreadMode::Rtl,
                SpreadMode::LtrCover,
                SpreadMode::RtlCover,
                SpreadMode::SplitLtr,
                SpreadMode::SplitRtl,
            ] {
                app.spread_mode = mode;
                app.reading_direction = mode
                    .reading_direction()
                    .unwrap_or(crate::settings::ReadingDirection::Ltr);
                for &idx in &image_indices {
                    let slices = if mode.is_split() && idx == wide_idx {
                        vec![PageSlice::Left, PageSlice::Right]
                    } else {
                        vec![PageSlice::Full]
                    };
                    for slice in slices {
                        app.fullscreen_idx = Some(idx);
                        app.fullscreen_page_slice = slice;
                        assert!(app.continuous_reading_active_for_idx(idx));
                        let (units, position) = app.continuous_reading_units_and_pos(idx).unwrap();
                        let expected: HashSet<_> = units[position].source_indices().collect();
                        let actual = app.animation_display_set_at(idx);
                        assert_eq!(
                            actual, expected,
                            "flow={flow:?} mode={mode:?} mixed_video={mixed_video} idx={idx} slice={slice:?}"
                        );
                        if mixed_video {
                            assert!(!actual.contains(&1), "video is outside continuous units");
                        }
                        if mode.is_split() {
                            assert_eq!(actual, HashSet::from([idx]));
                        }
                        if !mixed_video && mode.has_cover() && idx == *image_indices.last().unwrap()
                        {
                            assert!(
                                actual.contains(&0) && actual.contains(&idx),
                                "the final singleton includes the front-cover supplement"
                            );
                        }
                    }
                }
            }
        }
    }
}
