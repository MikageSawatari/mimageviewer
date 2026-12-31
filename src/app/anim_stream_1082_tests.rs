//! App ownership and service boundaries for progressive animation uploads (§1.1082).
use super::*;
use crate::canonical_image_loader::CanonicalAnimatedFormat;
use crate::fs_animation::{AnimationStream, AnimationStreamMessage, StaticAnimationState};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

const FORMAT: CanonicalAnimatedFormat = CanonicalAnimatedFormat::WebP;

fn seed_pages(app: &mut App, count: usize) {
    app.items = (0..count)
        .map(|idx| GridItem::Image(PathBuf::from(format!("C:/missing/anim-1082-{idx}.webp"))))
        .collect();
    app.thumbnails = vec![ThumbnailState::Pending; count];
    app.image_metas = vec![None; count];
    app.visible_indices = (0..count).collect();
    app.details_order = (0..count).collect();
    app.viewer_navigation_caches.invalidate();
    app.settings.prefetch_back = 0;
    app.settings.prefetch_forward = 0;
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.reading_flow = crate::settings::ReadingFlow::Paged;
    app.fullscreen_idx = Some(0);
    for idx in 0..count {
        app.fs_cache.insert(idx, FsCacheEntry::Failed);
    }
}

fn image(color: egui::Color32) -> egui::ColorImage {
    egui::ColorImage::filled([2, 2], color)
}

fn ticket(idx: usize) -> FsPageLoadTicket {
    FsPageLoadScheduler::new().request(
        0,
        idx,
        FsPageLoadPriority::High,
        FsPageLoadContract::Sequential,
        None,
        0,
    )
}

fn head() -> (FsLoadResult, Sender<AnimationStreamMessage>) {
    let (tx, rx) = mpsc::channel();
    (
        FsLoadResult::AnimatedStream {
            first_frame: (image(egui::Color32::RED), 0.1),
            rx,
            format: FORMAT,
            source_dims: [200, 300],
            total_frames: Some(4),
        },
        tx,
    )
}

fn backlog_head(
    app: &mut App,
    idx: usize,
    purpose: FsLoadPurpose,
    started_at: Option<Instant>,
) -> (Sender<AnimationStreamMessage>, Arc<AtomicBool>) {
    let (result, tx) = head();
    let ticket = ticket(idx);
    let cancel = ticket.cancel_token();
    let mut upload = FsUploadResult::new(idx, result, 1082, purpose);
    upload.animation_ticket = Some(ticket);
    upload.animation_expansion_started_at = started_at;
    app.fs_upload_backlog.push(upload);
    (tx, cancel)
}

struct ResidentStream {
    tx: Sender<AnimationStreamMessage>,
    cancel: Arc<AtomicBool>,
    pixels: Arc<egui::ColorImage>,
    texture: egui::TextureId,
}

fn resident_stream(app: &mut App, ctx: &egui::Context, idx: usize) -> ResidentStream {
    let (tx, rx) = mpsc::channel();
    let ticket = ticket(idx);
    let cancel = ticket.cancel_token();
    let pixels = Arc::new(image(egui::Color32::RED));
    let texture = ctx.load_texture(
        format!("anim-1082-{idx}"),
        Arc::clone(&pixels),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    let texture_id = texture.id();
    app.fs_cache.insert(
        idx,
        FsCacheEntry::Animated {
            frames: vec![(texture, 0.1)],
            frame_pixels: vec![Arc::clone(&pixels)],
            current_frame: 0,
            playback: crate::fs_animation::AnimationPlayback::Playing {
                next_frame_at: 10.0,
            },
            stream: Some(AnimationStream {
                rx,
                ticket,
                format: FORMAT,
                playable: false,
                total_frames: Some(4),
                expansion_started_at: Some(Instant::now()),
                head_created_at: Instant::now(),
            }),
            source_dims: Some([200, 300]),
            load_seq: 1082,
        },
    );
    ResidentStream {
        tx,
        cancel,
        pixels,
        texture: texture_id,
    }
}

fn frame_count(app: &App, idx: usize) -> usize {
    match app.fs_cache.get(&idx) {
        Some(FsCacheEntry::Animated {
            frames,
            frame_pixels,
            ..
        }) => {
            assert_eq!(frames.len(), frame_pixels.len());
            frames.len()
        }
        _ => panic!("expected resident animation at {idx}"),
    }
}

fn assert_first_frame(app: &App, idx: usize, original: &ResidentStream) {
    assert!(original.cancel.load(Ordering::Relaxed));
    assert!(matches!(
        app.fs_cache.get(&idx),
        Some(FsCacheEntry::Static {
            tex, pixels, source_dims: Some([200, 300]), load_seq: 1082,
            animation: StaticAnimationState::FirstFrameOnly(FORMAT), ..
        }) if tex.id() == original.texture && Arc::ptr_eq(pixels, &original.pixels)
    ));
}

fn send_frames(tx: &Sender<AnimationStreamMessage>, count: usize) {
    for _ in 0..count {
        tx.send(AnimationStreamMessage::Frame(
            image(egui::Color32::BLUE),
            0.2,
        ))
        .unwrap();
    }
}

fn rendition_sequence(app: &mut App, phase: FsNavigationTargetPhase) {
    let anchor_idx = app.fullscreen_idx.unwrap();
    app.fs_nav_locked_gen = Some(app.items_generation);
    app.fs_holdover_tex = Some(Box::new(FsHoldover::NavigationSequence(
        FsNavigationSequence {
            previous: None,
            chrome: FsNavigationChromeContinuation::None,
            purpose: FsNavigationPurpose::Ordinary,
            opened_at: Instant::now(),
            target: FsNavigationSequenceTarget::Display(FsNavigationDisplayTarget {
                items_generation: app.items_generation,
                anchor_idx,
                accept_rendition: true,
                phase,
            }),
        },
    )));
}

fn first_frame_only(
    app: &mut App,
    ctx: &egui::Context,
    idx: usize,
    format: CanonicalAnimatedFormat,
) {
    let pixels = Arc::new(image(egui::Color32::RED));
    let tex = ctx.load_texture(
        format!("first-{idx}"),
        Arc::clone(&pixels),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    app.fs_cache.insert(
        idx,
        FsCacheEntry::Static {
            pdf_metadata: None,
            preview: None,
            pdf_rerender_failures: Vec::new(),
            tex,
            pixels,
            source_dims: Some([200, 300]),
            load_seq: 1082,
            animation: StaticAnimationState::FirstFrameOnly(format),
        },
    );
}

fn prepare_overview(app: &mut App) {
    app.page_identity_index = Arc::new(file_type_resume::PreparedPageIdentityIndex::prepare(
        &app.items,
        None,
        app.settings.file_type_visibility.clone(),
    ));
}

#[test]
fn anim_stream_1082_overview_cancels_pre_head_promotions_and_reopens_via_display_owner() {
    use crate::app::page_overview::PageOverviewCommand;
    use crate::page_overview::PageOverviewDirection;
    for (extension, format) in [("gif", CanonicalAnimatedFormat::Gif), ("webp", FORMAT)] {
        for target_idx in [0, 1] {
            let mut env = tests::phase_c_support::setup_app();
            let app = &mut env.app;
            let ctx = egui::Context::default();
            let probe = fs_load_test_probe::Probe::start();
            seed_pages(app, 2);
            for idx in 0..2 {
                if let GridItem::Image(path) = &mut app.items[idx] {
                    path.set_extension(extension);
                }
                first_frame_only(app, &ctx, idx, format);
            }
            prepare_overview(app);
            assert!(app.ensure_fs_display_page_load(0).is_display_ready());
            let pending = app.fs_pending.get(&0).unwrap();
            assert!(pending.purpose.promotion_started_at_for(0).is_some());
            let cancel = pending.ticket.cancel_token();
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 660.0));
            let direction = PageOverviewDirection::LeftToRight;
            assert!(app.open_page_overview(viewport, direction));
            // No stream head exists: GIF is still collecting, or WebP has not
            // delivered its second frame. Both polls must retire the same owner.
            for origin in [
                PollPrefetchOrigin::FullscreenViewport,
                PollPrefetchOrigin::TopLevel,
                PollPrefetchOrigin::FullscreenViewport,
            ] {
                app.poll_prefetch(&ctx, origin);
                assert!(cancel.load(Ordering::Relaxed));
                assert!(!app.fs_pending.contains_key(&0));
                assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Static {
                    animation: StaticAnimationState::FirstFrameOnly(found), ..
                }) if *found == format));
            }
            let view = app.page_overview_view().unwrap();
            let command = if target_idx == 0 {
                PageOverviewCommand::Cancel { stamp: view.stamp }
            } else {
                PageOverviewCommand::Select(view.capture_select(target_idx).unwrap())
            };
            let active_context = app.page_overview_active_context_serial();
            assert!(app.handle_page_overview_command(
                &ctx,
                &command,
                viewport,
                direction,
                active_context
            ));
            assert_eq!(app.fullscreen_idx, Some(target_idx));
            assert!(
                app.ensure_fs_display_page_load(target_idx)
                    .is_display_ready()
            );
            let pending = app.fs_pending.get(&target_idx).unwrap();
            assert!(
                pending
                    .purpose
                    .promotion_started_at_for(target_idx)
                    .is_some()
            );
            let restarted = pending.ticket.cancel_token();
            assert!(!Arc::ptr_eq(&cancel, &restarted));
            assert!(!restarted.load(Ordering::Relaxed));
            assert!(
                probe
                    .take_requests()
                    .iter()
                    .any(|request| request.idx == target_idx)
            );
            drop(env);
            ctx.tex_manager().write().take_delta().clear();
        }
    }
}

#[test]
fn anim_stream_1082_overview_keeps_display_pending_across_both_poll_origins() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 1);
    prepare_overview(app);
    let ticket = ticket(0);
    let cancel = ticket.cancel_token();
    let (_tx, rx) = mpsc::channel();
    app.fs_pending.insert(
        0,
        FsPendingValue::scheduled(ticket, rx, 1082, FsLoadPurpose::Display),
    );
    assert!(app.open_page_overview(
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 660.0)),
        crate::page_overview::PageOverviewDirection::LeftToRight,
    ));
    for origin in [
        PollPrefetchOrigin::TopLevel,
        PollPrefetchOrigin::FullscreenViewport,
        PollPrefetchOrigin::TopLevel,
    ] {
        app.poll_prefetch(&ctx, origin);
        assert!(app.fs_pending.contains_key(&0));
        assert!(!cancel.load(Ordering::Relaxed));
    }
    drop(env);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_idle_lifetime_check_skips_display_set_resolution() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 2);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    for idx in 0..2 {
        first_frame_only(app, &ctx, idx, FORMAT);
        if let Some(FsCacheEntry::Static { animation, .. }) = app.fs_cache.get_mut(&idx) {
            *animation = StaticAnimationState::Still;
        }
    }
    crate::ui_fullscreen::reset_spread_display_units_build_count_for_test();
    app.reconcile_animation_stream_lifetimes();
    app.reconcile_animation_stream_lifetimes();
    assert_eq!(
        crate::ui_fullscreen::spread_display_units_build_count_for_test(),
        0
    );
    assert_eq!(app.animation_display_set(), HashSet::from([0, 1]));
    assert_eq!(
        crate::ui_fullscreen::spread_display_units_build_count_for_test(),
        1,
        "without the early return, resolving this uncached display set would build its units"
    );
    drop(env);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_page_turn_landing_keeps_target_promotion_during_presentation() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    let _probe = fs_load_test_probe::Probe::start();
    seed_pages(app, 2);
    for idx in 0..2 {
        first_frame_only(app, &ctx, idx, FORMAT);
    }
    // The old anchor is still published immediately after deferral, but that
    // boundary has retired every pending load. No future promotion exists yet.
    app.defer_page_turn_full_resolution_work(1);
    assert_eq!(app.fullscreen_idx, Some(0));
    assert!(app.fs_pending.is_empty());
    app.reconcile_animation_stream_lifetimes();
    // Use the real navigation owner to publish the destination before any of
    // its promotion admission paths run, rather than assigning fullscreen_idx.
    app.land_still_page_navigation_target(&ctx, 0, 1, FsPageLoadContract::Sequential, &mut None);
    assert_eq!(app.fullscreen_idx, Some(1));
    assert!(app.ensure_fs_display_page_load(1).is_display_ready());
    let pending = app.fs_pending.get(&1).unwrap();
    assert!(pending.purpose.promotion_started_at_for(1).is_some());
    let cancel = pending.ticket.cancel_token();
    rendition_sequence(
        app,
        FsNavigationTargetPhase::presenting_navigation(
            1,
            vec![1],
            FsNavigationPresentation::Rendition,
        ),
    );
    ctx.run_pass(Default::default(), |_| {})
        .drop_without_applying_deltas();
    assert!(
        !app.fs_page_turn_decision_for_frame(&ctx, 1)
            .admits_backlog_upload(true)
    );
    for origin in [
        PollPrefetchOrigin::FullscreenViewport,
        PollPrefetchOrigin::TopLevel,
        PollPrefetchOrigin::FullscreenViewport,
    ] {
        app.poll_prefetch(&ctx, origin);
        let pending = app
            .fs_pending
            .get(&1)
            .expect("the unpainted target still owns its promotion");
        assert!(Arc::ptr_eq(&pending.ticket.cancel_token(), &cancel));
        assert!(!cancel.load(Ordering::Relaxed));
    }
    drop(env);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_overview_open_demotes_and_close_reenables_promotion() {
    use crate::app::page_overview::PageOverviewCommand;
    use crate::page_overview::PageOverviewDirection;

    for target_idx in [0, 1] {
        let mut env = tests::phase_c_support::setup_app();
        let app = &mut env.app;
        let ctx = egui::Context::default();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 660.0));
        let direction = PageOverviewDirection::LeftToRight;
        seed_pages(app, 2);
        app.page_identity_index = Arc::new(file_type_resume::PreparedPageIdentityIndex::prepare(
            &app.items,
            None,
            app.settings.file_type_visibility.clone(),
        ));
        let streams = [resident_stream(app, &ctx, 0), resident_stream(app, &ctx, 1)];
        assert!(app.open_page_overview(viewport, direction));
        assert_eq!(
            app.fullscreen_idx,
            Some(0),
            "overview keeps the navigation anchor"
        );
        assert!(app.animation_display_set().is_empty());
        app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
        for (idx, stream) in streams.iter().enumerate() {
            assert_first_frame(app, idx, stream);
        }
        // Use the ordinary display-load owner while overview admission is closed.
        assert!(app.ensure_fs_display_page_load(0).is_display_ready());
        assert!(
            app.fs_pending.is_empty(),
            "overview must not admit promotion"
        );
        assert!(
            app.current_animation_expansion_progress(Instant::now(), 0.0)
                .is_none()
        );

        let view = app.page_overview_view().unwrap();
        let command = if target_idx == 0 {
            PageOverviewCommand::Cancel { stamp: view.stamp }
        } else {
            // The same stamped selection handler used by the live overview must
            // close it and land the selected page through ordinary navigation.
            PageOverviewCommand::Select(view.capture_select(target_idx).unwrap())
        };
        let active_context = app.page_overview_active_context_serial();
        assert!(app.handle_page_overview_command(
            &ctx,
            &command,
            viewport,
            direction,
            active_context,
        ));
        assert!(app.page_overview.session().is_none());
        assert_eq!(app.fullscreen_idx, Some(target_idx));
        assert_eq!(app.animation_display_set(), HashSet::from([target_idx]));
        // Fullscreen frame preparation calls ensure_fs_page_turn_target_load ->
        // ensure_fs_display_page_load -> ensure_fs_page_load_with_priority. The
        // latter must start promotion even when FirstFrameOnly is already ready.
        assert!(
            app.ensure_fs_display_page_load(target_idx)
                .is_display_ready()
        );
        assert!(
            app.fs_pending
                .get(&target_idx)
                .unwrap()
                .purpose
                .promotion_started_at_for(target_idx)
                .is_some(),
            "target_idx={target_idx}"
        );
        assert!(
            matches!(
                app.fs_cache.get(&target_idx),
                Some(FsCacheEntry::Static {
                    animation: StaticAnimationState::FirstFrameOnly(FORMAT),
                    ..
                })
            ),
            "the retained first frame remains visible while promotion is pending"
        );
    }
}

#[test]
fn anim_stream_1082_fullscreen_exit_reconciles_stream_even_without_prefetch_window_update() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 1);
    let stream = resident_stream(app, &ctx, 0);
    app.fullscreen_idx = None;
    assert!(app.animation_display_set().is_empty());
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_first_frame(app, 0, &stream);
}

#[test]
fn anim_stream_1082_deferred_turn_blocks_target_head_and_append_until_presentation() {
    for head_waiting in [false, true] {
        let mut env = tests::phase_c_support::setup_app();
        let app = &mut env.app;
        let ctx = egui::Context::default();
        seed_pages(app, 1);
        let (tx, cancel) = if head_waiting {
            app.fs_cache.remove(&0);
            backlog_head(app, 0, FsLoadPurpose::Display, None)
        } else {
            let stream = resident_stream(app, &ctx, 0);
            (stream.tx, stream.cancel)
        };
        send_frames(&tx, 3);
        rendition_sequence(
            app,
            FsNavigationTargetPhase::presenting_navigation(
                0,
                vec![0],
                FsNavigationPresentation::Rendition,
            ),
        );
        let decision = app.fs_page_turn_decision_for_frame(&ctx, 0);
        assert!(
            !decision.admits_backlog_upload(true),
            "the Deferred branch blocks even its target"
        );
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        if head_waiting {
            assert!(app.fs_upload_backlog_contains(0));
            assert!(!app.fs_cache.contains_key(&0));
        } else {
            assert_eq!(frame_count(app, 0), 1);
        }
        assert!(!cancel.load(Ordering::Relaxed));
        // The existing presentation receipt retires the sequence; a later pass gets All admission.
        app.observe_fs_navigation_pages_for_test(&[0]);
        assert!(app.fs_holdover_tex.is_none());
        let _ = ctx
            .run_pass(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        assert_eq!(frame_count(app, 0), 2, "head_waiting={head_waiting}");
        assert!(!cancel.load(Ordering::Relaxed));
    }
}

#[test]
fn anim_stream_1082_materializing_turn_admits_target_streams_and_retains_non_target_head() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 3);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    let stream = resident_stream(app, &ctx, 0);
    app.fs_cache.remove(&1);
    let (target_tx, target_cancel) = backlog_head(app, 1, FsLoadPurpose::Display, None);
    let (_, other_cancel) = backlog_head(app, 2, FsLoadPurpose::Display, None);
    send_frames(&stream.tx, 2);
    send_frames(&target_tx, 2);
    rendition_sequence(
        app,
        FsNavigationTargetPhase::awaiting_navigation(0, vec![0, 1]),
    );
    let decision = app.fs_page_turn_decision_for_frame(&ctx, 0);
    assert!(decision.defers_non_target_full_resolution_work());
    assert!(decision.admits_backlog_upload(true));
    assert!(!decision.admits_backlog_upload(false));
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!((frame_count(app, 0), frame_count(app, 1)), (2, 2));
    assert!(!stream.cancel.load(Ordering::Relaxed));
    assert!(!target_cancel.load(Ordering::Relaxed));
    assert!(app.fs_upload_backlog_contains(2));
    assert!(!other_cancel.load(Ordering::Relaxed));
}

#[test]
fn anim_stream_1082_pending_head_transfers_ticket_through_backlog_into_cache() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 3);
    let (result, stream_tx) = head();
    let (load_tx, load_rx) = mpsc::channel();
    let ticket = ticket(2);
    let cancel = ticket.cancel_token();
    app.fs_pending.insert(
        2,
        FsPendingValue::scheduled(ticket, load_rx, 1082, FsLoadPurpose::Display),
    );
    // The single non-current upload slot is consumed before the newly drained head.
    app.fs_upload_backlog.push(FsUploadResult::new(
        1,
        FsLoadResult::Failed,
        0,
        FsLoadPurpose::Prefetch,
    ));
    load_tx.send(result).unwrap();
    app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
    assert!(!app.fs_pending.contains_key(&2));
    assert!(app.fs_upload_backlog_contains(2));
    assert!(
        !cancel.load(Ordering::Relaxed),
        "draining pending must transfer its armed ticket"
    );
    app.fullscreen_idx = Some(2);
    app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
    assert!(!app.fs_upload_backlog_contains(2));
    assert_eq!(frame_count(app, 2), 1);
    assert!(
        !cancel.load(Ordering::Relaxed),
        "adopting the head must keep the stream alive"
    );
    send_frames(&stream_tx, 1);
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!(frame_count(app, 2), 2);
    app.fs_cache.remove(&2);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(stream_tx.send(AnimationStreamMessage::Start).is_err());
}

#[test]
fn anim_stream_1082_background_pass_consumes_one_message_and_viewport_consumes_none() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 1);
    let stream = resident_stream(app, &ctx, 0);
    if let Some(FsCacheEntry::Animated { playback, .. }) = app.fs_cache.get_mut(&0) {
        *playback = crate::fs_animation::AnimationPlayback::Paused;
    }
    stream.tx.send(AnimationStreamMessage::Start).unwrap();
    send_frames(&stream.tx, 3);
    stream.tx.send(AnimationStreamMessage::End).unwrap();
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!(frame_count(app, 0), 1, "Start is its own message budget");
    app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
    assert_eq!(frame_count(app, 0), 1);
    for expected in 2..=4 {
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        assert_eq!(frame_count(app, 0), expected);
        app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
        assert_eq!(frame_count(app, 0), expected);
    }
    assert!(matches!(
        app.fs_cache.get(&0),
        Some(FsCacheEntry::Animated {
            stream: Some(_),
            ..
        })
    ));
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert!(matches!(
        app.fs_cache.get(&0),
        Some(FsCacheEntry::Animated {
            stream: None,
            playback: crate::fs_animation::AnimationPlayback::Paused,
            ..
        })
    ));
    assert!(
        !stream.cancel.load(Ordering::Relaxed),
        "End disarms successful completion"
    );
}

#[test]
fn anim_stream_1082_head_adoption_uploads_at_most_one_additional_frame() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 1);
    let (tx, cancel) = backlog_head(app, 0, FsLoadPurpose::Display, None);
    send_frames(&tx, 3);
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!(frame_count(app, 0), 2);
    assert!(!cancel.load(Ordering::Relaxed));
}

#[test]
fn anim_stream_1082_spread_services_both_source_streams_once_per_pass() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 2);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    let left = resident_stream(app, &ctx, 0);
    let right = resident_stream(app, &ctx, 1);
    assert_eq!(app.animation_display_set(), HashSet::from([0, 1]));
    send_frames(&left.tx, 3);
    send_frames(&right.tx, 3);
    for expected in [2, 3] {
        // A second pass in the same frame is allowed a fresh, bounded service budget.
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        assert_eq!(
            (frame_count(app, 0), frame_count(app, 1)),
            (expected, expected)
        );
    }
}

#[test]
fn anim_stream_1082_single_navigation_demotes_only_departed_stream_and_can_repromote() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 2);
    let departed = resident_stream(app, &ctx, 0);
    let current = resident_stream(app, &ctx, 1);
    app.fullscreen_idx = Some(1);
    app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
    assert_first_frame(app, 0, &departed);
    assert!(!current.cancel.load(Ordering::Relaxed));
    app.reconcile_animation_stream_lifetimes();
    assert_first_frame(app, 0, &departed);
    app.fullscreen_idx = Some(0);
    assert!(app.start_animation_promotion_if_needed(0));
    assert!(
        app.fs_pending
            .get(&0)
            .unwrap()
            .purpose
            .promotion_started_at_for(0)
            .is_some()
    );
}

#[test]
fn anim_stream_1082_spread_normalization_early_return_still_reconciles_next_poll() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 2);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    let left = resident_stream(app, &ctx, 0);
    let right = resident_stream(app, &ctx, 1);
    assert_eq!(app.animation_display_set(), HashSet::from([0, 1]));
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.normalize_spread_position(&ctx);
    assert_eq!(app.fullscreen_idx, Some(0));
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_first_frame(app, 1, &right);
    assert!(!left.cancel.load(Ordering::Relaxed));
}

#[test]
fn anim_stream_1082_continuous_reanchor_uses_still_source_units_and_cancels_old_unit() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 4);
    app.items[1] = GridItem::Video(PathBuf::from("C:/missing/anim-1082.mp4"));
    app.reading_flow = crate::settings::ReadingFlow::Vertical;
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    let old = resident_stream(app, &ctx, 0);
    let partner = resident_stream(app, &ctx, 2);
    assert_eq!(app.animation_display_set(), HashSet::from([0, 2]));
    app.fullscreen_idx = Some(3);
    app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
    assert_first_frame(app, 0, &old);
    assert_first_frame(app, 2, &partner);
}

#[test]
fn anim_stream_1082_continuous_split_halves_share_one_source_upload_budget() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 1);
    app.reading_flow = crate::settings::ReadingFlow::Vertical;
    app.spread_mode = crate::settings::SpreadMode::SplitLtr;
    let generation = app.items_generation;
    app.page_dims_cache.record(
        generation,
        0,
        crate::page_dims::PagePixelDimensions::Canonical(
            crate::page_dims::CanonicalPageDimensions::new(1600, 900),
        ),
    );
    let stream = resident_stream(app, &ctx, 0);
    send_frames(&stream.tx, 3);
    assert_eq!(app.animation_display_set(), HashSet::from([0]));
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!(frame_count(app, 0), 2);
    // Viewport preparation for both visible halves must not service the source again.
    for _ in 0..2 {
        app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
        assert_eq!(frame_count(app, 0), 2);
    }
}

#[test]
fn anim_stream_1082_late_display_head_is_adopted_then_demoted_in_viewport_poll() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 2);
    let pixels = Arc::new(image(egui::Color32::GREEN));
    let tex = ctx.load_texture(
        "ready-b",
        Arc::clone(&pixels),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    app.fs_cache.insert(
        1,
        FsCacheEntry::Static {
            pdf_metadata: None,
            preview: None,
            pdf_rerender_failures: Vec::new(),
            tex,
            pixels,
            source_dims: Some([2, 2]),
            load_seq: 0,
            animation: StaticAnimationState::Still,
        },
    );
    let (result, tx) = head();
    let ticket = ticket(0);
    let cancel = ticket.cancel_token();
    let (load_tx, load_rx) = mpsc::channel();
    app.fs_pending.insert(
        0,
        FsPendingValue::scheduled(ticket, load_rx, 1082, FsLoadPurpose::Display),
    );
    app.fullscreen_idx = Some(1);
    assert!(matches!(
        app.fs_page_load_state(1),
        FsPageLoadState::DisplayReady(_)
    ));
    load_tx.send(result).unwrap();
    send_frames(&tx, 2);
    app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(tx.send(AnimationStreamMessage::Start).is_err());
    assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Static {
        pixels, animation: StaticAnimationState::FirstFrameOnly(FORMAT), ..
    }) if pixels.pixels()[0] == egui::Color32::RED));
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert!(matches!(
        app.fs_cache.get(&0),
        Some(FsCacheEntry::Static {
            animation: StaticAnimationState::FirstFrameOnly(FORMAT),
            ..
        })
    ));
}

#[test]
fn anim_stream_1082_late_promotion_head_is_discarded_without_overwriting_first_frame() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 2);
    let original = resident_stream(app, &ctx, 0);
    app.stop_animation_streams_outside(&HashSet::new());
    app.fullscreen_idx = Some(1);
    let (_, cancel) = backlog_head(
        app,
        0,
        FsLoadPurpose::AnimationPromotion {
            target_idx: 0,
            started_at: Instant::now(),
        },
        None,
    );
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert!(app.fs_upload_backlog.is_empty());
    assert!(cancel.load(Ordering::Relaxed));
    assert_first_frame(app, 0, &original);
}

#[test]
fn anim_stream_1082_page_turn_preserves_target_stream_and_head_but_cancels_others() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 3);
    let old = resident_stream(app, &ctx, 0);
    let target = resident_stream(app, &ctx, 1);
    let (target_tx, target_head_cancel) = backlog_head(app, 1, FsLoadPurpose::Display, None);
    let (_, old_head_cancel) = backlog_head(app, 2, FsLoadPurpose::Display, None);
    app.fs_upload_backlog.push(FsUploadResult::new(
        2,
        FsLoadResult::Failed,
        0,
        FsLoadPurpose::Prefetch,
    ));
    app.defer_page_turn_full_resolution_work(1);
    assert_first_frame(app, 0, &old);
    assert!(!target.cancel.load(Ordering::Relaxed));
    assert!(!target_head_cancel.load(Ordering::Relaxed));
    assert!(old_head_cancel.load(Ordering::Relaxed));
    assert_eq!(
        app.fs_upload_backlog.len(),
        2,
        "ordinary completed results remain retained"
    );
    assert!(app.fs_upload_backlog.iter().any(|entry| entry.idx == 1));
    send_frames(&target_tx, 2);
    app.fullscreen_idx = Some(1);
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!(
        frame_count(app, 1),
        2,
        "target keeps appending after the turn settles"
    );
    assert!(
        target.cancel.load(Ordering::Relaxed),
        "replacement retires the former target entry"
    );
    assert!(!target_head_cancel.load(Ordering::Relaxed));
}

#[test]
fn anim_stream_1082_page_turn_preserves_both_target_spread_sources() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 4);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    let old = resident_stream(app, &ctx, 0);
    let left = resident_stream(app, &ctx, 2);
    let right = resident_stream(app, &ctx, 3);
    assert_eq!(app.animation_display_set_at(2), HashSet::from([2, 3]));
    app.defer_page_turn_full_resolution_work(2);
    assert_first_frame(app, 0, &old);
    assert!(!left.cancel.load(Ordering::Relaxed));
    assert!(!right.cancel.load(Ordering::Relaxed));
    send_frames(&left.tx, 2);
    send_frames(&right.tx, 2);
    app.fullscreen_idx = Some(2);
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!((frame_count(app, 2), frame_count(app, 3)), (2, 2));
    assert!(!left.cancel.load(Ordering::Relaxed));
    assert!(!right.cancel.load(Ordering::Relaxed));
}

#[test]
fn anim_stream_1082_cache_eviction_generation_and_replacement_cancel_owned_streams() {
    for boundary in ["prefetch", "generation", "replacement"] {
        let mut env = tests::phase_c_support::setup_app();
        let app = &mut env.app;
        let ctx = egui::Context::default();
        seed_pages(app, 5);
        let stream = resident_stream(app, &ctx, 0);
        match boundary {
            "prefetch" => {
                app.fullscreen_idx = Some(4);
                app.update_prefetch_window(4);
            }
            "generation" => app.bump_items_generation(),
            "replacement" => {
                app.fs_cache.insert(0, FsCacheEntry::Failed);
            }
            _ => unreachable!(),
        }
        assert!(stream.cancel.load(Ordering::Relaxed), "boundary={boundary}");
        assert!(
            stream.tx.send(AnimationStreamMessage::Start).is_err(),
            "boundary={boundary}"
        );
    }
}

#[test]
fn anim_stream_1082_backlog_replacement_and_generation_cancel_obsolete_heads() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    seed_pages(app, 1);
    let (_, old_cancel) = backlog_head(app, 0, FsLoadPurpose::Display, None);
    let (result, _tx) = head();
    let ticket = ticket(0);
    let new_cancel = ticket.cancel_token();
    let mut replacement = FsUploadResult::new(0, result, 1083, FsLoadPurpose::Display);
    replacement.animation_ticket = Some(ticket);
    assert!(app.enqueue_fs_upload_for_generation(app.items_generation, replacement));
    assert_eq!(app.fs_upload_backlog.len(), 1);
    assert!(old_cancel.load(Ordering::Relaxed));
    assert!(!new_cancel.load(Ordering::Relaxed));
    app.bump_items_generation();
    assert!(new_cancel.load(Ordering::Relaxed));
    assert!(app.fs_upload_backlog.is_empty());
}

#[test]
fn anim_stream_1082_known_total_recovers_origin_after_overview_discards_confirmation() {
    verify_known_total_origin_after_display_return(true, false);
}

#[test]
fn anim_stream_1082_known_total_recovers_origin_after_page_round_trip_discards_confirmation() {
    for notify_before_departure in [false, true] {
        verify_known_total_origin_after_display_return(false, notify_before_departure);
    }
}

fn verify_known_total_origin_after_display_return(overview: bool, notify_before_departure: bool) {
    use crate::app::page_overview::PageOverviewCommand;
    use crate::page_overview::PageOverviewDirection;
    for format in [CanonicalAnimatedFormat::WebP, CanonicalAnimatedFormat::Apng] {
        let mut env = tests::phase_c_support::setup_app();
        let app = &mut env.app;
        let ctx = egui::Context::default();
        let _probe = fs_load_test_probe::Probe::start();
        seed_pages(app, 2);
        app.settings.prefetch_back = 1;
        app.settings.prefetch_forward = 1;
        if let GridItem::Image(path) = &mut app.items[0] {
            path.set_extension(if format == CanonicalAnimatedFormat::Apng {
                "png"
            } else {
                "webp"
            });
        }
        app.fs_cache.remove(&0);
        prepare_overview(app);
        let (tx, rx) = mpsc::channel();
        let pending_ticket = ticket(0);
        let cancel = pending_ticket.cancel_token();
        app.fs_pending.insert(
            0,
            FsPendingValue::scheduled(pending_ticket, rx, 1082, FsLoadPurpose::Display),
        );
        let notification_origin = Instant::now() - Duration::from_secs(1);
        if notify_before_departure {
            tx.send(FsLoadResult::AnimationExpansionStarted {
                started_at: notification_origin,
            })
            .unwrap();
            app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
            assert_eq!(
                app.fs_pending
                    .get(&0)
                    .unwrap()
                    .animation_expansion_started_at,
                Some(notification_origin)
            );
        }
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 660.0));
        let direction = PageOverviewDirection::LeftToRight;
        if overview {
            assert!(app.open_page_overview(viewport, direction));
            assert!(app.animation_display_set().is_empty());
        } else {
            app.open_fullscreen(1, HistoryTrigger::UserChosen);
            assert_eq!(app.fullscreen_idx, Some(1));
            // The ordinary prefetch-window update discards the previous page's origin.
            app.update_prefetch_window(1);
        }
        if !notify_before_departure {
            tx.send(FsLoadResult::AnimationExpansionStarted {
                started_at: notification_origin,
            })
            .unwrap();
        }
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        assert_eq!(
            app.fs_pending
                .get(&0)
                .unwrap()
                .animation_expansion_started_at,
            None
        );
        assert!(
            !cancel.load(Ordering::Relaxed),
            "Display decoding stays alive outside display"
        );
        if overview {
            let view = app.page_overview_view().unwrap();
            let command = PageOverviewCommand::Cancel { stamp: view.stamp };
            let context = app.page_overview_active_context_serial();
            assert!(app.handle_page_overview_command(&ctx, &command, viewport, direction, context));
        } else {
            app.open_fullscreen(0, HistoryTrigger::UserChosen);
        }
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(Arc::ptr_eq(
            &cancel,
            &app.fs_pending.get(&0).unwrap().ticket.cancel_token()
        ));
        let (mut result, stream_tx) = head();
        if let FsLoadResult::AnimatedStream { format: found, .. } = &mut result {
            *found = format;
        }
        stream_tx.send(AnimationStreamMessage::Start).unwrap();
        tx.send(result).unwrap();
        let before_adoption = Instant::now();
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        let after_adoption = Instant::now();
        let origin = match app.fs_cache.get(&0).unwrap() {
            FsCacheEntry::Animated {
                stream: Some(stream),
                ..
            } => {
                assert_eq!(
                    stream.expansion_started_at, None,
                    "the discarded notification must not be restored"
                );
                assert!(stream.playable);
                assert!(
                    stream.head_created_at >= before_adoption
                        && stream.head_created_at <= after_adoption
                );
                stream.head_created_at
            }
            _ => panic!("returned page must adopt the known-total stream"),
        };
        for count in 1..=4 {
            for elapsed_ms in [149, 150, 500] {
                let now = origin + Duration::from_millis(elapsed_ms);
                let progress = app.current_animation_expansion_progress(now, 0.0).unwrap();
                assert_eq!(progress.started_at, origin);
                assert_eq!(
                    (progress.frames, progress.total_frames),
                    (Some(count), Some(4))
                );
                assert_eq!(
                    animation_expansion_progress_visible(Some(progress.started_at), now),
                    elapsed_ms >= 150
                );
            }
            if count < 4 {
                send_frames(&stream_tx, 1);
                app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
            }
        }
        stream_tx.send(AnimationStreamMessage::End).unwrap();
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        assert!(
            app.current_animation_expansion_progress(origin + Duration::from_secs(1), 20.0)
                .is_none()
        );
        assert!(!cancel.load(Ordering::Relaxed));
        drop(env);
        ctx.tex_manager().write().take_delta().clear();
    }
}

#[test]
fn anim_stream_1082_spread_oldest_progress_survives_companion_promotion_until_end() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    let _probe = fs_load_test_probe::Probe::start();
    seed_pages(app, 2);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    let resident = resident_stream(app, &ctx, 0);
    first_frame_only(app, &ctx, 1, FORMAT);
    assert_eq!(app.animation_display_set(), HashSet::from([0, 1]));
    let a_origin = Instant::now() - Duration::from_secs(1);
    if let Some(FsCacheEntry::Animated {
        stream: Some(stream),
        ..
    }) = app.fs_cache.get_mut(&0)
    {
        stream.expansion_started_at = Some(a_origin);
    }
    resident.tx.send(AnimationStreamMessage::Start).unwrap();
    send_frames(&resident.tx, 1);
    for _ in 0..2 {
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    }
    let before_b = app
        .current_animation_expansion_progress(Instant::now(), 0.0)
        .unwrap();
    assert_eq!(before_b.started_at, a_origin);
    assert!(animation_expansion_progress_visible(
        Some(before_b.started_at),
        Instant::now()
    ));
    assert!(app.start_animation_promotion_if_needed(1));
    let b_origin = app
        .fs_pending
        .get(&1)
        .unwrap()
        .purpose
        .promotion_started_at_for(1)
        .unwrap();
    assert!(b_origin > a_origin);
    // A remains visible even though B's initial 150ms gate has not elapsed.
    let now = b_origin + Duration::from_millis(149);
    assert!(!animation_expansion_progress_visible(Some(b_origin), now));
    let a = app.current_animation_expansion_progress(now, 0.0).unwrap();
    assert_eq!(
        (a.started_at, a.frames, a.total_frames),
        (a_origin, Some(2), Some(4))
    );
    assert!(animation_expansion_progress_visible(
        Some(a.started_at),
        now
    ));
    resident.tx.send(AnimationStreamMessage::End).unwrap();
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    let b = app
        .current_animation_expansion_progress(b_origin + Duration::from_millis(150), 0.0)
        .unwrap();
    assert_eq!(
        (b.started_at, b.frames, b.total_frames),
        (b_origin, None, None)
    );
    assert!(animation_expansion_progress_visible(
        Some(b.started_at),
        b_origin + Duration::from_millis(150)
    ));
    assert!(!resident.cancel.load(Ordering::Relaxed));
    drop(env);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_oldest_progress_compares_backlog_stream_pending_and_gif_tail() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 2);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    assert_eq!(app.animation_display_set(), HashSet::from([0, 1]));
    let now = Instant::now();
    let old = now - Duration::from_secs(1);
    let new = now - Duration::from_millis(500);
    let (stream_tx, _) = backlog_head(app, 0, FsLoadPurpose::Display, Some(old));
    let (_pending_tx, rx) = mpsc::channel();
    app.fs_pending.insert(
        1,
        FsPendingValue::scheduled(
            ticket(1),
            rx,
            1082,
            FsLoadPurpose::AnimationPromotion {
                target_idx: 1,
                started_at: new,
            },
        ),
    );
    let backlog = app.current_animation_expansion_progress(now, 0.0).unwrap();
    assert_eq!((backlog.started_at, backlog.frames), (old, None));
    app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
    let stream = app.current_animation_expansion_progress(now, 0.0).unwrap();
    assert_eq!((stream.started_at, stream.frames), (old, Some(1)));
    // Equal origins retain current-page precedence even across candidate kinds.
    app.fs_pending.get_mut(&1).unwrap().purpose = FsLoadPurpose::AnimationPromotion {
        target_idx: 1,
        started_at: old,
    };
    let tied = app.current_animation_expansion_progress(now, 0.0).unwrap();
    assert_eq!((tied.started_at, tied.frames), (old, Some(1)));
    let oldest = old - Duration::from_secs(1);
    app.fs_pending.get_mut(&1).unwrap().purpose = FsLoadPurpose::AnimationPromotion {
        target_idx: 1,
        started_at: oldest,
    };
    let pending = app.current_animation_expansion_progress(now, 0.0).unwrap();
    assert_eq!((pending.started_at, pending.frames), (oldest, None));
    app.fs_pending.get_mut(&1).unwrap().purpose = FsLoadPurpose::AnimationPromotion {
        target_idx: 1,
        started_at: new,
    };
    stream_tx.send(AnimationStreamMessage::Start).unwrap();
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    let deadline = match app.fs_cache.get_mut(&0).unwrap() {
        FsCacheEntry::Animated {
            playback: crate::fs_animation::AnimationPlayback::Playing { next_frame_at },
            stream: Some(stream),
            ..
        } => {
            stream.format = CanonicalAnimatedFormat::Gif;
            stream.total_frames = None;
            *next_frame_at
        }
        _ => panic!("expected playable stream"),
    };
    let animation_now = deadline + 1.0;
    let gif_origin = now - Duration::from_secs_f64(animation_now - deadline);
    let gif = app
        .current_animation_expansion_progress(now, animation_now)
        .unwrap();
    assert_eq!(
        (gif.started_at, gif.frames, gif.total_frames),
        (gif_origin, None, None)
    );
    assert!(gif_origin < new);
    drop(env);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_s_head_start_is_consumed_only_by_background_service() {
    for origin in [
        PollPrefetchOrigin::TopLevel,
        PollPrefetchOrigin::FullscreenViewport,
    ] {
        let mut env = tests::phase_c_support::setup_app();
        let app = &mut env.app;
        let ctx = egui::Context::default();
        seed_pages(app, 1);
        let service = |app: &mut App, origin| {
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                app.poll_prefetch(ctx, origin)
            })
            .drop_without_applying_deltas();
        };
        let (tx, cancel) = backlog_head(app, 0, FsLoadPurpose::Display, None);
        tx.send(AnimationStreamMessage::Start).unwrap();
        send_frames(&tx, 2);
        service(app, origin);
        assert_eq!(frame_count(app, 0), 1);
        assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Animated {
            stream: Some(stream), ..
        }) if stream.playable == (origin == PollPrefetchOrigin::TopLevel)));
        if origin == PollPrefetchOrigin::FullscreenViewport {
            service(app, PollPrefetchOrigin::TopLevel);
            assert_eq!(
                frame_count(app, 0),
                1,
                "the next background service consumes Start only"
            );
            assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Animated {
                stream: Some(stream), ..
            }) if stream.playable));
        }
        service(app, PollPrefetchOrigin::TopLevel);
        assert_eq!(frame_count(app, 0), 2);
        service(app, PollPrefetchOrigin::FullscreenViewport);
        assert_eq!(
            frame_count(app, 0),
            2,
            "viewport polls never append another frame"
        );
        assert!(!cancel.load(Ordering::Relaxed));
        drop(env);
        ctx.tex_manager().write().take_delta().clear();
    }
}

#[test]
fn anim_stream_1082_s_known_total_progress_stays_until_end_while_playing_or_paused() {
    for format in [CanonicalAnimatedFormat::WebP, CanonicalAnimatedFormat::Apng] {
        let mut env = tests::phase_c_support::setup_app();
        let app = &mut env.app;
        let ctx = egui::Context::default();
        seed_pages(app, 1);
        let resident = resident_stream(app, &ctx, 0);
        let started_at = Instant::now();
        if let Some(FsCacheEntry::Animated {
            stream: Some(stream),
            ..
        }) = app.fs_cache.get_mut(&0)
        {
            stream.format = format;
            stream.expansion_started_at = Some(started_at);
        }
        resident.tx.send(AnimationStreamMessage::Start).unwrap();
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        for expected_frames in 1..=4 {
            for paused in [false, true] {
                for tail in [false, true] {
                    if let Some(FsCacheEntry::Animated {
                        playback,
                        current_frame,
                        ..
                    }) = app.fs_cache.get_mut(&0)
                    {
                        *playback = if paused {
                            crate::fs_animation::AnimationPlayback::Paused
                        } else {
                            crate::fs_animation::AnimationPlayback::Playing {
                                next_frame_at: 10.0,
                            }
                        };
                        *current_frame = if tail { expected_frames - 1 } else { 0 };
                    }
                    for lateness in [0.0, 0.149, 0.151, 5.0] {
                        for elapsed_ms in [149, 150, 300] {
                            let now = started_at + Duration::from_millis(elapsed_ms);
                            let progress = app
                                .current_animation_expansion_progress(now, 10.0 + lateness)
                                .unwrap();
                            assert_eq!(progress.started_at, started_at);
                            assert_eq!(
                                (progress.frames, progress.total_frames),
                                (Some(expected_frames), Some(4))
                            );
                            assert_eq!(
                                animation_expansion_progress_visible(
                                    Some(progress.started_at),
                                    now
                                ),
                                elapsed_ms >= 150
                            );
                        }
                    }
                }
            }
            if expected_frames < 4 {
                send_frames(&resident.tx, 1);
                app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
                assert_eq!(frame_count(app, 0), expected_frames + 1);
            }
        }
        resident.tx.send(AnimationStreamMessage::End).unwrap();
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        assert!(
            app.current_animation_expansion_progress(started_at + Duration::from_secs(1), 20.0)
                .is_none()
        );
        assert!(!resident.cancel.load(Ordering::Relaxed));
        drop(env);
        ctx.tex_manager().write().take_delta().clear();
    }
}

#[test]
fn anim_stream_1082_progress_preserves_decode_and_promotion_start_through_head_adoption() {
    for promotion in [false, true] {
        let mut env = tests::phase_c_support::setup_app();
        let app = &mut env.app;
        let ctx = egui::Context::default();
        seed_pages(app, 1);
        let now = Instant::now();
        let started_at = now - Duration::from_millis(180);
        let purpose = if promotion {
            let original = resident_stream(app, &ctx, 0);
            app.stop_animation_streams_outside(&HashSet::new());
            assert_first_frame(app, 0, &original);
            FsLoadPurpose::AnimationPromotion {
                target_idx: 0,
                started_at,
            }
        } else {
            FsLoadPurpose::Display
        };
        let (tx, rx) = mpsc::channel();
        let mut pending = FsPendingValue::scheduled(ticket(0), rx, 1082, purpose);
        if !promotion {
            pending.animation_expansion_started_at = Some(started_at);
        }
        app.fs_pending.insert(0, pending);
        let before = app.current_animation_expansion_progress(now, 0.0).unwrap();
        assert_eq!(before.started_at, started_at);
        assert_eq!(before.frames, None);
        assert!(animation_expansion_progress_visible(
            Some(before.started_at),
            now
        ));
        let (result, stream_tx) = head();
        tx.send(result).unwrap();
        app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
        let after = app.current_animation_expansion_progress(now, 0.0).unwrap();
        assert_eq!(after.started_at, started_at, "promotion={promotion}");
        assert_eq!((after.frames, after.total_frames), (Some(1), Some(4)));
        assert!(animation_expansion_progress_visible(
            Some(after.started_at),
            now
        ));
        stream_tx.send(AnimationStreamMessage::Start).unwrap();
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        let playing = app.current_animation_expansion_progress(now, 0.0).unwrap();
        assert_eq!(playing.started_at, started_at);
        assert_eq!((playing.frames, playing.total_frames), (Some(1), Some(4)));
        stream_tx.send(AnimationStreamMessage::End).unwrap();
        app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
        assert!(app.current_animation_expansion_progress(now, 0.0).is_none());
        drop(env);
        ctx.tex_manager().write().take_delta().clear();
    }
}

#[test]
fn anim_stream_1082_progress_backlog_and_gif_keep_existing_origin_and_unknown_total() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 1);
    let now = Instant::now();
    let started_at = now - Duration::from_millis(150);
    let (_tx, _) = backlog_head(app, 0, FsLoadPurpose::Display, Some(started_at));
    let progress = app.current_animation_expansion_progress(now, 0.0).unwrap();
    assert_eq!(progress.started_at, started_at);
    assert!(animation_expansion_progress_visible(
        Some(progress.started_at),
        now
    ));
    app.poll_prefetch(&ctx, PollPrefetchOrigin::FullscreenViewport);
    if let Some(FsCacheEntry::Animated {
        stream: Some(stream),
        ..
    }) = app.fs_cache.get_mut(&0)
    {
        stream.format = CanonicalAnimatedFormat::Gif;
        stream.total_frames = None;
    } else {
        panic!("head not adopted");
    }
    let progress = app.current_animation_expansion_progress(now, 0.0).unwrap();
    assert_eq!((progress.frames, progress.total_frames), (Some(1), None));
    assert_eq!(progress.started_at, started_at);
    drop(env);
    ctx.tex_manager().write().take_delta().clear();
}

#[test]
fn anim_stream_1082_gif_collects_before_start_and_only_reports_playing_tail_stalls() {
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 1);
    app.items[0] = GridItem::Image(PathBuf::from("C:/missing/anim-1082.gif"));
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for color in [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]] {
            encoder
                .encode_frame(image::Frame::from_parts(
                    image::RgbaImage::from_pixel(1, 1, image::Rgba(color)),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(40, 1),
                ))
                .unwrap();
        }
    }
    let source = resolve_canonical_source(
        CanonicalImageSource::File {
            path: Path::new("animation.gif"),
            verified_bytes: Some(&bytes),
        },
        None,
    )
    .unwrap();
    let decoded = crate::canonical_image_loader::decode_canonical_resolved_streaming(
        source,
        CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
        crate::fs_animation::AnimationStreamCallbacks {
            send_head: &|_| panic!("GIF must collect every frame before publishing a head"),
            on_start: Some(&|_| panic!("GIF must keep its collected delivery")),
        },
    )
    .unwrap();
    let CanonicalDecodeCompletion::Image(CanonicalImageDecode::Animated {
        format,
        frames,
        stats,
    }) = decoded
    else {
        panic!("GIF must finish collecting before its head is made");
    };
    assert_eq!(format, CanonicalAnimatedFormat::Gif);
    assert_eq!(stats.frames, 3);
    assert_eq!(stats.total_frames, None);
    assert_eq!(frames.len(), 3);
    let mut upload = FsUploadResult::new(
        0,
        FsLoadResult::from_animation_frames(frames, format, [1, 1], None),
        1082,
        FsLoadPurpose::Display,
    );
    upload.animation_ticket = Some(ticket(0));
    upload.animation_expansion_started_at = Some(Instant::now() - Duration::from_secs(1));
    app.fs_upload_backlog.push(upload);
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!(
        frame_count(app, 0),
        1,
        "Start must precede all remaining GIF frames"
    );
    assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Animated {
        stream: Some(stream), ..
    }) if stream.playable && stream.total_frames.is_none()));
    let deadline = match app.fs_cache.get(&0).unwrap() {
        FsCacheEntry::Animated {
            playback: crate::fs_animation::AnimationPlayback::Playing { next_frame_at },
            ..
        } => *next_frame_at,
        _ => panic!("GIF must start playing"),
    };
    let now = Instant::now();
    for lateness in [0.0, 0.149, 0.151] {
        let progress = app.current_animation_expansion_progress(now, deadline + lateness);
        if let Some(progress) = &progress {
            assert_eq!(
                (progress.frames, progress.total_frames),
                (None, None),
                "GIF keeps its flowing band"
            );
        }
        let visible = progress.as_ref().is_some_and(|progress| {
            animation_expansion_progress_visible(Some(progress.started_at), now)
        });
        assert_eq!(visible, lateness > 0.150);
    }
    if let Some(FsCacheEntry::Animated { playback, .. }) = app.fs_cache.get_mut(&0) {
        *playback = crate::fs_animation::AnimationPlayback::Paused;
    }
    assert!(
        app.current_animation_expansion_progress(now, 20.0)
            .is_none()
    );
    if let Some(FsCacheEntry::Animated { playback, .. }) = app.fs_cache.get_mut(&0) {
        *playback = crate::fs_animation::AnimationPlayback::Playing {
            next_frame_at: 10.0,
        };
    }
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!(frame_count(app, 0), 2);
    assert!(
        app.current_animation_expansion_progress(now, 20.0)
            .is_none(),
        "next frame is already available"
    );
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert_eq!(frame_count(app, 0), 3);
    assert!(
        matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Animated { frame_pixels, .. })
        if frame_pixels.iter().map(|image| image.pixels()[0]).collect::<Vec<_>>()
            == vec![egui::Color32::RED, egui::Color32::GREEN, egui::Color32::BLUE])
    );
    app.poll_prefetch(&ctx, PollPrefetchOrigin::TopLevel);
    assert!(matches!(
        app.fs_cache.get(&0),
        Some(FsCacheEntry::Animated { stream: None, .. })
    ));
    drop(env);
    ctx.tex_manager().write().take_delta().clear();
}

#[cfg(windows)]
#[test]
fn anim_stream_1082_park_cancels_resident_and_backlog_heads_without_touching_sibling() {
    use super::viewer_context_registry::{ContextAsyncOwner, ContextRef};
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 2);
    let sibling = app.build_window_context_for_test(1082, |owner| seed_pages(owner, 2));
    let (sibling_stream, sibling_head_tx, sibling_head_cancel) =
        app.with_window_context_for_test(sibling, |owner| {
            let stream = resident_stream(owner, &ctx, 0);
            let (tx, cancel) = backlog_head(owner, 1, FsLoadPurpose::Display, None);
            (stream, tx, cancel)
        });
    assert!(
        app.with_viewer_context_ref(sibling, |owner| ContextAsyncOwner::FullscreenDecode
            .is_pending(owner))
            .unwrap()
    );
    let current = resident_stream(app, &ctx, 0);
    let (_, head_cancel) = backlog_head(
        app,
        1,
        FsLoadPurpose::AnimationPromotion {
            target_idx: 1,
            started_at: Instant::now(),
        },
        None,
    );
    assert!(ContextAsyncOwner::FullscreenDecode.is_pending(ContextRef::mounted(app)));
    // This is the production park boundary, including its all-owner debug_assert.
    app.pause_mounted_background_work_keep_current_frame();
    assert_first_frame(app, 0, &current);
    assert!(head_cancel.load(Ordering::Relaxed));
    assert!(app.fs_upload_backlog.is_empty());
    assert!(!ContextAsyncOwner::FullscreenDecode.is_pending(ContextRef::mounted(app)));
    assert!(!sibling_stream.cancel.load(Ordering::Relaxed));
    assert!(!sibling_head_cancel.load(Ordering::Relaxed));
    sibling_head_tx.send(AnimationStreamMessage::Start).unwrap();
    sibling_stream
        .tx
        .send(AnimationStreamMessage::Start)
        .unwrap();
    assert!(
        app.with_viewer_context_ref(sibling, |owner| ContextAsyncOwner::FullscreenDecode
            .is_pending(owner))
            .unwrap()
    );
    app.with_window_context_for_test(sibling, |owner| {
        assert_eq!(frame_count(owner, 0), 1);
        assert!(matches!(
            owner.fs_cache.get(&0),
            Some(FsCacheEntry::Animated {
                frames, frame_pixels, stream: Some(_),
                ..
            }) if frames[0].0.id() == sibling_stream.texture
                && Arc::ptr_eq(&frame_pixels[0], &sibling_stream.pixels)
        ));
        assert_eq!(owner.fs_upload_backlog.len(), 1);
        assert!(owner.fs_upload_backlog_contains(1));
    });
}

#[cfg(windows)]
#[test]
fn anim_stream_1082_backlog_head_counts_pending_at_rest_and_park_allows_repromotion() {
    use super::viewer_context_registry::{ContextAsyncOwner, ContextRef};
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 1);
    let parked = app.build_window_context_for_test(1083, |owner| seed_pages(owner, 1));
    let (original, cancel) = app.with_window_context_for_test(parked, |owner| {
        let original = resident_stream(owner, &ctx, 0);
        owner.stop_animation_streams_outside(&HashSet::new());
        let (_, cancel) = backlog_head(
            owner,
            0,
            FsLoadPurpose::AnimationPromotion {
                target_idx: 0,
                started_at: Instant::now(),
            },
            None,
        );
        assert!(ContextAsyncOwner::FullscreenDecode.is_pending(ContextRef::mounted(owner)));
        (original, cancel)
    });
    assert!(
        app.with_viewer_context_ref(parked, |owner| ContextAsyncOwner::FullscreenDecode
            .is_pending(owner))
            .unwrap()
    );
    app.with_window_context_for_test(parked, |owner| {
        owner.pause_mounted_background_work_keep_current_frame();
        assert!(cancel.load(Ordering::Relaxed));
        assert_first_frame(owner, 0, &original);
        assert!(!ContextAsyncOwner::FullscreenDecode.is_pending(ContextRef::mounted(owner)));
    });
    assert!(
        !app.with_viewer_context_ref(parked, |owner| ContextAsyncOwner::FullscreenDecode
            .is_pending(owner))
            .unwrap()
    );
    app.with_window_context_for_test(parked, |owner| {
        assert!(owner.start_animation_promotion_if_needed(0));
        assert!(
            owner
                .fs_pending
                .get(&0)
                .unwrap()
                .purpose
                .promotion_started_at_for(0)
                .is_some()
        );
    });
}

#[cfg(all(windows, feature = "test-script"))]
#[test]
fn anim_stream_1082_stability_observation_excludes_stream_and_head_async_owners() {
    use super::viewer_context_registry::ContextAsyncOwner;
    let mut env = tests::phase_c_support::setup_app();
    let app = &mut env.app;
    let ctx = egui::Context::default();
    seed_pages(app, 2);
    let sibling = app.build_window_context_for_test(1084, |owner| seed_pages(owner, 2));
    let (sibling_stream, sibling_head_cancel) =
        app.with_window_context_for_test(sibling, |owner| {
            let stream = resident_stream(owner, &ctx, 0);
            let (_tx, cancel) = backlog_head(owner, 1, FsLoadPurpose::Display, None);
            (stream, cancel)
        });
    let main_stream = resident_stream(app, &ctx, 0);
    let (_tx, main_head_cancel) = backlog_head(app, 1, FsLoadPurpose::Display, None);
    let root = app.viewer_context_main();
    ctx.begin_pass(Default::default());
    let observed = app.test_script_surface_observation(&ctx);
    assert!(
        !observed
            .blockers
            .iter()
            .any(|blocker| blocker.contains("FullscreenDecode"))
    );
    assert_eq!(observed.page_load.len(), 1);
    assert!(
        observed
            .page_load
            .iter()
            .all(|(_, state)| state == "DisplayReady")
    );
    app.with_viewer_context_ref(sibling, |owner| {
        assert!(
            owner
                .pending_context_async_owners()
                .contains(&ContextAsyncOwner::FullscreenDecode)
        );
        assert!(
            !owner
                .test_script_stability()
                .blockers
                .iter()
                .any(|blocker| blocker.contains("FullscreenDecode")
                    || blocker.starts_with("page_load:"))
        );
    })
    .unwrap();
    assert_eq!(app.mounted_viewer_context_id(), Some(root));
    assert_eq!(
        app.viewer_context_residence(sibling),
        ContextResidence::AtRest
    );
    assert!(!main_stream.cancel.load(Ordering::Relaxed));
    assert!(!main_head_cancel.load(Ordering::Relaxed));
    assert!(!sibling_stream.cancel.load(Ordering::Relaxed));
    assert!(!sibling_head_cancel.load(Ordering::Relaxed));
    assert_eq!(
        frame_count(app, 0),
        1,
        "observation does not service the stream"
    );
}
