//! Stage 2 decoder-to-App boundaries, without workers, timers, or a live window.
use super::*;
use crate::canonical_image_loader::CanonicalAnimatedFormat;
use crate::fs_animation::{AnimationStreamCallbacks, AnimationStreamMessage};
use std::cell::{Cell, RefCell};

const FORMAT: CanonicalAnimatedFormat = CanonicalAnimatedFormat::Apng;
const COLORS: [[u8; 4]; 3] = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];

fn apng_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 2, 3);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_animated(3, 0).unwrap();
        let mut writer = encoder.write_header().unwrap();
        for color in COLORS {
            writer.set_frame_delay(40, 1000).unwrap();
            writer.write_image_data(&color.repeat(6)).unwrap();
        }
        writer.finish().unwrap();
    }
    bytes
}

fn resolved_apng(bytes: &[u8]) -> CanonicalResolvedSource<'_> {
    resolve_canonical_source(
        CanonicalImageSource::File {
            path: Path::new("stage2-1082.png"),
            verified_bytes: Some(bytes),
        },
        None,
    )
    .unwrap()
}

fn request(scheduler: &FsPageLoadScheduler) -> FsPageLoadTicket {
    scheduler.request(
        0,
        0,
        FsPageLoadPriority::High,
        FsPageLoadContract::Sequential,
        None,
        1082,
    )
}

#[test]
fn anim_stream_1082_stage2_callbacks_keep_decode_permit_through_completion() {
    let bytes = apng_bytes();
    let scheduler = FsPageLoadScheduler::new();
    let ticket = request(&scheduler);
    let mut permit = Some(ticket.waiter().acquire_cancellable().unwrap());
    let confirmed = Cell::new(false);
    let head = RefCell::new(None);
    let starts = RefCell::new(Vec::new());
    let on_confirmed = || {
        assert!(!confirmed.replace(true));
        assert_eq!(scheduler.stats().running, 1);
    };
    let send_head = |result| {
        assert!(
            confirmed.get(),
            "the second decoded frame confirms animation"
        );
        assert_eq!(scheduler.stats().running, 1);
        assert!(head.borrow().is_none(), "only one head may be published");
        let FsLoadResult::AnimatedStream {
            first_frame,
            rx,
            format,
            source_dims,
            total_frames,
        } = result
        else {
            panic!("the decoder must deliver an animation head");
        };
        assert_eq!(format, FORMAT);
        assert_eq!(source_dims, [2, 3]);
        assert_eq!(total_frames, Some(3));
        assert_eq!(first_frame.0.resolution(), [2, 3]);
        assert_eq!(first_frame.0.pixels()[0], egui::Color32::RED);
        assert_eq!(first_frame.1, 0.04);
        *head.borrow_mut() = Some(rx);
        true
    };
    let on_start = |frames| {
        assert!(head.borrow().is_some());
        assert_eq!(scheduler.stats().running, 1);
        assert_eq!(frames, 2);
        starts.borrow_mut().push(frames);
    };
    let completion = decode_fullscreen_resolved_with_permit(
        resolved_apng(&bytes),
        CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full)
            .with_animation_confirmation(&on_confirmed),
        &mut permit,
        AnimationStreamCallbacks {
            send_head: &send_head,
            on_start: Some(&on_start),
        },
    )
    .unwrap();
    let CanonicalDecodeCompletion::AnimationStreamed { format, stats } = completion else {
        panic!("known-total APNG must finish as an already delivered stream");
    };
    assert_eq!(format, FORMAT);
    assert_eq!(stats.frames, 3);
    assert_eq!(stats.total_frames, Some(3));
    assert_eq!(starts.borrow().len(), 1);
    assert!(permit.is_some());
    assert_eq!(scheduler.stats().running, 1);
    drop(permit.take());
    assert_eq!(scheduler.stats().running, 0);

    let rx = head.into_inner().unwrap();
    let mut colors = Vec::new();
    let mut start_count = 0;
    let mut ended = false;
    while let Ok(message) = rx.try_recv() {
        assert!(!ended, "End must be the final message");
        match message {
            AnimationStreamMessage::Frame(image, delay) => {
                assert_eq!(start_count, 1, "Start precedes the second frame");
                colors.push(image.pixels()[0]);
                assert_eq!(delay, 0.04);
            }
            AnimationStreamMessage::Start => {
                assert!(colors.is_empty(), "Start precedes the second frame");
                start_count += 1;
            }
            AnimationStreamMessage::End => ended = true,
            AnimationStreamMessage::Failed => panic!("valid APNG must not fail"),
        }
    }
    assert_eq!(colors, vec![egui::Color32::GREEN, egui::Color32::BLUE]);
    assert_eq!(start_count, 1);
    assert!(ended);
    assert!(matches!(
        rx.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
}

#[test]
fn anim_stream_1082_stage2_dropped_head_receiver_cancels_without_another_result() {
    let bytes = apng_bytes();
    let scheduler = FsPageLoadScheduler::new();
    let ticket = request(&scheduler);
    let mut permit = Some(ticket.waiter().acquire_cancellable().unwrap());
    let head_count = Cell::new(0);
    let start_count = Cell::new(0);
    let send_head = |result| {
        assert_eq!(scheduler.stats().running, 1);
        assert_eq!(head_count.replace(head_count.get() + 1), 0);
        let FsLoadResult::AnimatedStream { rx, .. } = result else {
            panic!("cancellation must not publish a static or failure replacement");
        };
        drop(rx);
        true
    };
    let on_start = |_| start_count.set(start_count.get() + 1);
    let completion = decode_fullscreen_resolved_with_permit(
        resolved_apng(&bytes),
        CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
        &mut permit,
        AnimationStreamCallbacks {
            send_head: &send_head,
            on_start: Some(&on_start),
        },
    );
    assert!(matches!(
        completion,
        Err(CanonicalDecodeError::Cancelled(_))
    ));
    assert_eq!(head_count.get(), 1);
    assert_eq!(
        start_count.get(),
        1,
        "the head was accepted after Start had been queued"
    );
    assert!(
        permit.is_some(),
        "cancellation does not release the worker's permit"
    );
    assert_eq!(scheduler.stats().running, 1);
    drop(permit.take());
    assert_eq!(scheduler.stats().running, 0);
}

fn poll(app: &mut App, ctx: &egui::Context, origin: PollPrefetchOrigin) {
    let _ = ctx
        .run_pass(egui::RawInput::default(), |ctx| {
            app.poll_prefetch(ctx, origin)
        })
        .drop_without_applying_deltas();
}

fn frame_count(app: &App) -> usize {
    let Some(FsCacheEntry::Animated {
        frames,
        frame_pixels,
        ..
    }) = app.fs_cache.get(&0)
    else {
        panic!("current page must retain the adopted animation");
    };
    assert_eq!(frames.len(), frame_pixels.len());
    frames.len()
}

#[test]
fn anim_stream_1082_stage2_live_head_adoption_allows_prefetch_before_decode_ends() {
    for adoption_origin in [
        PollPrefetchOrigin::TopLevel,
        PollPrefetchOrigin::FullscreenViewport,
    ] {
        verify_live_head_adoption_before_decode_ends(adoption_origin);
    }
}

fn verify_live_head_adoption_before_decode_ends(adoption_origin: PollPrefetchOrigin) {
    let env = RefCell::new(tests::phase_c_support::setup_app());
    let ctx = egui::Context::default();
    let probe = fs_load_test_probe::Probe::start();
    let scheduler = FsPageLoadScheduler::new();
    let ticket = request(&scheduler);
    let cancel = ticket.cancel_token();
    let mut permit = Some(ticket.waiter().acquire_cancellable().unwrap());
    let (tx, rx) = mpsc::channel();
    {
        let mut env = env.borrow_mut();
        let app = &mut env.app;
        app.items = vec![
            GridItem::Image(PathBuf::from("C:/missing/stage2-current.png")),
            GridItem::Image(PathBuf::from("C:/missing/stage2-neighbor.png")),
        ];
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.image_metas = vec![None; 2];
        app.visible_indices = vec![0, 1];
        app.details_order = vec![0, 1];
        app.viewer_navigation_caches.invalidate();
        app.settings.prefetch_back = 0;
        app.settings.prefetch_forward = 1;
        app.spread_mode = crate::settings::SpreadMode::Single;
        app.reading_flow = crate::settings::ReadingFlow::Paged;
        app.fullscreen_idx = Some(0);
        app.fs_pending.insert(
            0,
            FsPendingValue::scheduled(ticket, rx, 1082, FsLoadPurpose::Display),
        );
        assert!(app.fs_display_page_load_state(0).waiting_for_display());
        app.update_prefetch_window(0);
        assert!(probe.take_requests().is_empty());
        assert!(!app.fs_pending.contains_key(&1));
    }
    let head_count = Cell::new(0);
    let start_count = Cell::new(0);
    let send_head = |result| {
        head_count.set(head_count.get() + 1);
        assert_eq!(scheduler.stats().running, 1);
        tx.send(result).unwrap();
        let mut env = env.borrow_mut();
        let app = &mut env.app;
        poll(app, &ctx, adoption_origin);
        assert!(!app.fs_pending.contains_key(&0));
        assert_eq!(
            frame_count(app),
            1,
            "head adoption uploads only the first frame"
        );
        assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Animated {
            stream: Some(stream), source_dims: Some([2, 3]), load_seq: 1082, ..
        }) if stream.playable == (adoption_origin == PollPrefetchOrigin::TopLevel) && stream.total_frames == Some(3) && stream.format == FORMAT));
        assert!(!app.fs_display_page_load_state(0).waiting_for_display());
        assert!(!cancel.load(Ordering::Relaxed));
        // Head adoption calls this existing path too; calling it again must keep
        // the same neighbor request rather than starting a duplicate worker.
        app.update_prefetch_window(0);
        let requests = probe.take_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].idx, 1);
        let pending = app.fs_pending.get(&1).unwrap();
        assert!(matches!(pending.purpose, FsLoadPurpose::Prefetch));
        assert_eq!(
            pending.purpose.animation_policy(),
            AnimationPolicy::FirstFrameOnly
        );
        assert_eq!(scheduler.stats().running, 1);
        true
    };
    let on_start = |decoded_frames| {
        start_count.set(start_count.get() + 1);
        assert_eq!(scheduler.stats().running, 1);
        let mut env = env.borrow_mut();
        let app = &mut env.app;
        poll(app, &ctx, PollPrefetchOrigin::TopLevel);
        assert_eq!(decoded_frames, 2);
        assert_eq!(
            frame_count(app),
            if adoption_origin == PollPrefetchOrigin::TopLevel {
                2
            } else {
                1
            },
            "TopLevel adoption consumed Start; viewport adoption left Start for this service"
        );
        assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Animated {
            stream: Some(stream), ..
        }) if stream.playable));
        assert!(!cancel.load(Ordering::Relaxed));
    };
    let bytes = apng_bytes();
    let completion = decode_fullscreen_resolved_with_permit(
        resolved_apng(&bytes),
        CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
        &mut permit,
        AnimationStreamCallbacks {
            send_head: &send_head,
            on_start: Some(&on_start),
        },
    )
    .unwrap();
    assert!(
        matches!(completion, CanonicalDecodeCompletion::AnimationStreamed {
        format: FORMAT, stats,
    } if stats.frames == 3)
    );
    assert_eq!(head_count.get(), 1);
    assert_eq!(start_count.get(), 1);
    assert!(permit.is_some());
    assert_eq!(scheduler.stats().running, 1);
    drop(permit.take());
    assert_eq!(scheduler.stats().running, 0);
    {
        let mut env = env.borrow_mut();
        let app = &mut env.app;
        // The bounded queue contains at most two Frames, Start, and End.
        for _ in 0..4 {
            poll(app, &ctx, PollPrefetchOrigin::TopLevel);
        }
        assert_eq!(frame_count(app), 3);
        assert!(matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Animated {
            frame_pixels, frames, stream: None, ..
        }) if frame_pixels.iter().map(|image| image.pixels()[0]).collect::<Vec<_>>()
            == vec![egui::Color32::RED, egui::Color32::GREEN, egui::Color32::BLUE]
            && frames.iter().all(|(_, delay)| *delay == 0.04)));
        assert!(
            !cancel.load(Ordering::Relaxed),
            "End disarms the transferred ticket"
        );
        assert!(probe.take_requests().is_empty());
    }
    drop(env.into_inner());
    ctx.tex_manager().write().take_delta().clear();
}
