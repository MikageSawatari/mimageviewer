use super::*;
use std::cell::{Cell, RefCell};

fn frame(index: usize) -> image::Frame {
    image::Frame::from_parts(
        image::RgbaImage::from_pixel(1, 1, image::Rgba([index as u8, 0, 0, 255])),
        0,
        0,
        image::Delay::from_numer_denom_ms(40, 1),
    )
}

#[test]
fn anim_stream_1082_head_is_sent_at_second_decode_and_messages_are_ordered() {
    let decoded = Cell::new(0);
    let head = RefCell::new(None);
    let started = RefCell::new(Vec::new());
    let send_head = |result| {
        assert_eq!(decoded.get(), 2);
        *head.borrow_mut() = Some(result);
        true
    };
    let on_start = |count| started.borrow_mut().push(count);
    let frames = (0..2).map(|index| {
        decoded.set(decoded.get() + 1);
        Ok(frame(index))
    });
    let result = decode_animation_frames(
        frames,
        CanonicalAnimatedFormat::WebP,
        Some(2),
        None,
        None,
        AnimationFrameTarget::Stream(AnimationStreamCallbacks {
            send_head: &send_head,
            on_start: Some(&on_start),
        }),
    );
    let AnimationDecodeResult::Streamed { stats } = result else {
        panic!("known total must stream");
    };
    assert_eq!(stats.frames, 2);
    assert_eq!(started.into_inner(), vec![2]);
    let Some(FsLoadResult::AnimatedStream {
        first_frame,
        rx,
        source_dims,
        total_frames,
        format,
    }) = head.into_inner()
    else {
        panic!("expected stream head");
    };
    assert_eq!(first_frame.0.pixels()[0].r(), 0);
    assert_eq!(source_dims, [1, 1]);
    assert_eq!(total_frames, Some(2));
    assert_eq!(format, CanonicalAnimatedFormat::WebP);
    assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::Start)));
    let Ok(AnimationStreamMessage::Frame(second, delay)) = rx.try_recv() else {
        panic!("second frame follows Start");
    };
    assert_eq!(second.pixels()[0].r(), 1);
    assert_eq!(delay, 0.04);
    assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::End)));
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
}

#[test]
fn anim_stream_1082_head_callback_already_contains_start_and_second_frame() {
    for format in [CanonicalAnimatedFormat::WebP, CanonicalAnimatedFormat::Apng] {
        let decoded = Cell::new(0);
        let accepted = Cell::new(false);
        let head = RefCell::new(None);
        let on_start_count = Cell::new(0);
        let send_head = |result| {
            assert_eq!(decoded.get(), 2);
            let FsLoadResult::AnimatedStream { rx, .. } = result else {
                panic!("expected stream head");
            };
            assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::Start)));
            let Ok(AnimationStreamMessage::Frame(second, delay)) = rx.try_recv() else {
                panic!("the second frame must already follow Start before publishing the head");
            };
            assert_eq!(second.pixels()[0].r(), 1);
            assert_eq!(delay, 0.04);
            assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
            *head.borrow_mut() = Some(rx);
            accepted.set(true);
            true
        };
        let on_start = |n| {
            assert!(accepted.get(), "on_start follows successful head delivery");
            assert_eq!(n, 2);
            on_start_count.set(on_start_count.get() + 1);
        };
        let result = decode_animation_frames(
            (0..4).map(|idx| {
                decoded.set(decoded.get() + 1);
                Ok(frame(idx))
            }),
            format,
            Some(4),
            None,
            None,
            AnimationFrameTarget::Stream(AnimationStreamCallbacks {
                send_head: &send_head,
                on_start: Some(&on_start),
            }),
        );
        assert!(matches!(result, AnimationDecodeResult::Streamed { stats } if stats.frames == 4));
        assert_eq!(on_start_count.get(), 1);
        let rx = head.into_inner().unwrap();
        for index in [2, 3] {
            let Ok(AnimationStreamMessage::Frame(image, delay)) = rx.try_recv() else {
                panic!("remaining frames must follow the prequeued pair");
            };
            assert_eq!(image.pixels()[0].r(), index);
            assert_eq!(delay, 0.04);
        }
        assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::End)));
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
    }
}

#[test]
fn anim_stream_1082_receiver_drop_stops_without_decoding_remaining_frames() {
    for drop_at in [2, 3] {
        let decoded = Cell::new(0);
        let head = RefCell::new(None);
        let send_head = |result| {
            if drop_at == 3 {
                *head.borrow_mut() = Some(result);
            }
            true
        };
        let frames = (0..100).map(|index| {
            decoded.set(decoded.get() + 1);
            if decoded.get() == 3 {
                head.borrow_mut().take();
            }
            Ok(frame(index))
        });
        let result = decode_animation_frames(
            frames,
            CanonicalAnimatedFormat::Apng,
            Some(100),
            None,
            None,
            AnimationFrameTarget::Stream(AnimationStreamCallbacks {
                send_head: &send_head,
                on_start: None,
            }),
        );
        assert!(matches!(result, AnimationDecodeResult::Cancelled));
        assert_eq!(
            decoded.get(),
            3,
            "the next Frame send detects the dropped receiver, then decoding stops"
        );
    }
}

#[test]
fn anim_stream_1082_rejected_head_stops_at_second_frame() {
    let decoded = Cell::new(0);
    let frames = (0..100).map(|index| {
        decoded.set(decoded.get() + 1);
        Ok(frame(index))
    });
    let result = decode_animation_frames(
        frames,
        CanonicalAnimatedFormat::WebP,
        Some(100),
        None,
        None,
        AnimationFrameTarget::Stream(AnimationStreamCallbacks {
            send_head: &|_| false,
            on_start: Some(&|_| panic!("a rejected head must not emit on_start")),
        }),
    );
    assert!(matches!(result, AnimationDecodeResult::Cancelled));
    assert_eq!(decoded.get(), 2);
}

#[test]
fn anim_stream_1082_start_is_sent_once_before_end_with_later_frames() {
    let head = RefCell::new(None);
    let starts = Cell::new(0);
    let send_head = |result| {
        *head.borrow_mut() = Some(result);
        true
    };
    let on_start = |n| {
        assert_eq!(n, 2);
        starts.set(starts.get() + 1);
    };
    let result = decode_animation_frames(
        (0..4).map(|index| Ok(frame(index))),
        CanonicalAnimatedFormat::WebP,
        Some(4),
        None,
        None,
        AnimationFrameTarget::Stream(AnimationStreamCallbacks {
            send_head: &send_head,
            on_start: Some(&on_start),
        }),
    );
    let AnimationDecodeResult::Streamed { stats } = result else {
        panic!("known total must stream");
    };
    assert_eq!(stats.frames, 4);
    assert_eq!(starts.get(), 1);
    let Some(FsLoadResult::AnimatedStream { rx, .. }) = head.into_inner() else {
        panic!("expected stream head");
    };
    let mut received_frames = 1;
    let mut received_starts = 0;
    let mut received_ends = 0;
    for message in rx {
        assert_eq!(received_ends, 0, "End must be the last message");
        match message {
            AnimationStreamMessage::Frame(ci, delay) => {
                assert_eq!(received_starts, 1, "Start precedes every Frame");
                assert_eq!(ci.pixels()[0].r(), received_frames as u8);
                assert_eq!(delay, 0.04);
                received_frames += 1;
            }
            AnimationStreamMessage::Start => {
                assert_eq!(received_frames, 1, "Start is the first message");
                received_starts += 1;
                assert_eq!(received_starts, 1);
            }
            AnimationStreamMessage::End => {
                assert_eq!(received_frames, 4);
                assert_eq!(received_starts, 1);
                received_ends += 1;
            }
            AnimationStreamMessage::Failed => panic!("successful iterator must not fail"),
        }
    }
    assert_eq!(received_frames, 4);
    assert_eq!(received_starts, 1);
    assert_eq!(received_ends, 1);
}

#[test]
fn anim_stream_1082_stream_cancellation_stops_at_existing_frame_boundary() {
    let cancel = AtomicBool::new(false);
    let head = RefCell::new(None);
    let decoded = Cell::new(0);
    let send_head = |result| {
        *head.borrow_mut() = Some(result);
        true
    };
    let frames = (0..100).map(|index| {
        decoded.set(decoded.get() + 1);
        if decoded.get() == 3 {
            cancel.store(true, Ordering::Relaxed);
        }
        Ok(frame(index))
    });
    let result = decode_animation_frames(
        frames,
        CanonicalAnimatedFormat::WebP,
        Some(100),
        Some(&cancel),
        None,
        AnimationFrameTarget::Stream(AnimationStreamCallbacks {
            send_head: &send_head,
            on_start: None,
        }),
    );
    assert!(matches!(result, AnimationDecodeResult::Cancelled));
    assert_eq!(decoded.get(), 3);
    let Some(FsLoadResult::AnimatedStream { rx, .. }) = head.into_inner() else {
        panic!("head preceded cancellation");
    };
    assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::Start)));
    assert!(matches!(
        rx.try_recv(),
        Ok(AnimationStreamMessage::Frame(..))
    ));
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
}

#[test]
fn anim_stream_1082_unknown_total_collects_then_sends_start_first() {
    for format in [CanonicalAnimatedFormat::Gif, CanonicalAnimatedFormat::Apng] {
        let confirmations = Cell::new(0);
        let result = decode_animation_frames(
            (0..3).map(|index| Ok(frame(index))),
            format,
            None,
            None,
            Some(&|| confirmations.set(confirmations.get() + 1)),
            AnimationFrameTarget::Stream(AnimationStreamCallbacks {
                send_head: &|_| panic!("unknown total must remain buffered"),
                on_start: Some(&|_| panic!("buffered decode does not emit Start")),
            }),
        );
        let AnimationDecodeResult::Frames { frames, stats } = result else {
            panic!("unknown total must return collected frames");
        };
        assert_eq!(confirmations.get(), 1);
        assert_eq!(stats.frames, 3);
        let FsLoadResult::AnimatedStream { rx, .. } =
            FsLoadResult::from_animation_frames(frames, format, [1, 1], None)
        else {
            panic!("expected buffered stream head");
        };
        assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::Start)));
        assert!(matches!(
            rx.try_recv(),
            Ok(AnimationStreamMessage::Frame(..))
        ));
        assert!(matches!(
            rx.try_recv(),
            Ok(AnimationStreamMessage::Frame(..))
        ));
        assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::End)));
    }
}

#[test]
fn anim_stream_1082_error_before_head_keeps_static_fallback() {
    for count in [0, 1] {
        let result = decode_animation_frames(
            (0..count)
                .map(|index| Ok(frame(index)))
                .chain(std::iter::once(Err(image::ImageError::IoError(
                    std::io::Error::other("synthetic decode failure"),
                )))),
            CanonicalAnimatedFormat::Apng,
            Some(3),
            None,
            None,
            AnimationFrameTarget::Stream(AnimationStreamCallbacks {
                send_head: &|_| panic!("failure before second frame must not send a head"),
                on_start: None,
            }),
        );
        assert!(matches!(result, AnimationDecodeResult::NotAnimatedOrFailed));
    }
}

#[test]
fn anim_stream_1082_single_frame_keeps_static_fallback() {
    let result = decode_animation_frames(
        std::iter::once(Ok(frame(0))),
        CanonicalAnimatedFormat::WebP,
        Some(1),
        None,
        None,
        AnimationFrameTarget::Stream(AnimationStreamCallbacks {
            send_head: &|_| panic!("single frame must not send a head"),
            on_start: None,
        }),
    );
    assert!(matches!(result, AnimationDecodeResult::NotAnimatedOrFailed));
}

#[test]
fn anim_stream_1082_midstream_failure_polls_to_promotion_failed() {
    let head = RefCell::new(None);
    let send_head = |result| {
        *head.borrow_mut() = Some(result);
        true
    };
    let result = decode_animation_frames(
        (0..2)
            .map(|index| Ok(frame(index)))
            .chain(std::iter::once(Err(image::ImageError::IoError(
                std::io::Error::other("synthetic decode failure"),
            )))),
        CanonicalAnimatedFormat::WebP,
        Some(3),
        None,
        None,
        AnimationFrameTarget::Stream(AnimationStreamCallbacks {
            send_head: &send_head,
            on_start: None,
        }),
    );
    assert!(matches!(result, AnimationDecodeResult::Streamed { .. }));
    let Some(FsLoadResult::AnimatedStream {
        first_frame,
        rx,
        format,
        source_dims,
        total_frames,
    }) = head.into_inner()
    else {
        panic!("head was already handed off");
    };
    use crate::fs_page_load_scheduler::{
        FsPageLoadContract, FsPageLoadPriority, FsPageLoadScheduler,
    };
    let ticket = FsPageLoadScheduler::new().request(
        1,
        42,
        FsPageLoadPriority::High,
        FsPageLoadContract::Sequential,
        None,
        0,
    );
    let cancel = ticket.cancel_token();
    let ctx = egui::Context::default();
    let mut pending = Some((first_frame, rx, ticket));
    let mut entry = None;
    ctx.run_pass(Default::default(), |ctx| {
        let (first_frame, rx, ticket) = pending.take().unwrap();
        let loaded = load_animation_textures(ctx, 42, vec![first_frame]);
        entry = Some(FsCacheEntry::Animated {
            frames: loaded.textures,
            frame_pixels: loaded.frame_pixels,
            current_frame: 0,
            playback: AnimationPlayback::Paused,
            stream: Some(AnimationStream {
                rx,
                ticket,
                format,
                playable: false,
                total_frames,
                expansion_started_at: None,
                head_created_at: Instant::now(),
            }),
            source_dims: Some(source_dims),
            load_seq: 123,
        });
    })
    .drop_without_applying_deltas();
    let mut entry = entry.unwrap();
    ctx.run_pass(Default::default(), |ctx| {
        assert_eq!(
            entry.poll_animation_stream(ctx, 42, 0.0),
            AnimationStreamPoll::Started
        );
        assert_eq!(
            entry.poll_animation_stream(ctx, 42, 0.0),
            AnimationStreamPoll::Frame
        );
        assert_eq!(
            entry.poll_animation_stream(ctx, 42, 0.0),
            AnimationStreamPoll::Failed
        );
        assert!(matches!(
            &entry,
            FsCacheEntry::Static {
                animation: StaticAnimationState::PromotionFailed(CanonicalAnimatedFormat::WebP),
                ..
            }
        ));
        assert!(cancel.load(Ordering::Relaxed));
    })
    .drop_without_applying_deltas();
    drop(entry);
    ctx.tex_manager().write().take_delta().clear();
}

fn animated_fixture(format: CanonicalAnimatedFormat) -> Vec<u8> {
    let mut bytes = Vec::new();
    match format {
        CanonicalAnimatedFormat::Gif => {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            encoder.encode_frames((0..2).map(frame)).unwrap();
        }
        CanonicalAnimatedFormat::Apng => {
            let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_animated(2, 0).unwrap();
            let mut writer = encoder.write_header().unwrap();
            for rgba in [[0, 0, 0, 255], [1, 0, 0, 255]] {
                writer.set_frame_delay(40, 1000).unwrap();
                writer.write_image_data(&rgba).unwrap();
            }
            writer.finish().unwrap();
        }
        CanonicalAnimatedFormat::WebP => {
            fn chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
                let mut output = kind.to_vec();
                output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
                output.extend_from_slice(payload);
                if payload.len() & 1 != 0 {
                    output.push(0);
                }
                output
            }
            let mut chunks = chunk(b"VP8X", &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            chunks.extend_from_slice(&chunk(b"ANIM", &[0; 6]));
            for index in 0..2 {
                let mut encoded = Vec::new();
                image::codecs::webp::WebPEncoder::new_lossless(&mut encoded)
                    .encode(&[index, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8)
                    .unwrap();
                let mut payload = vec![0; 12];
                payload.extend_from_slice(&[40, 0, 0, 0]);
                payload.extend_from_slice(&encoded[12..]);
                chunks.extend_from_slice(&chunk(b"ANMF", &payload));
            }
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&((4 + chunks.len()) as u32).to_le_bytes());
            bytes.extend_from_slice(b"WEBP");
            bytes.extend_from_slice(&chunks);
        }
    }
    bytes
}

#[test]
fn anim_stream_1082_real_decoders_cancel_on_all_file_and_bytes_routes() {
    let dir = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(true);
    let send_head = |_| panic!("cancelled decoder must not send a head");
    let targets = [
        AnimationFrameTarget::Collect,
        AnimationFrameTarget::Stream(AnimationStreamCallbacks {
            send_head: &send_head,
            on_start: None,
        }),
    ];
    for format in [
        CanonicalAnimatedFormat::Gif,
        CanonicalAnimatedFormat::Apng,
        CanonicalAnimatedFormat::WebP,
    ] {
        let bytes = animated_fixture(format);
        let path = dir.path().join("animation");
        std::fs::write(&path, &bytes).unwrap();
        for target in targets {
            let (file_result, bytes_result) = match format {
                CanonicalAnimatedFormat::Gif => (
                    decode_gif_frames_cancellable_to(&path, Some(&cancel), None, target),
                    decode_gif_frames_from_bytes_cancellable_to(
                        &bytes,
                        Some(&cancel),
                        None,
                        target,
                    ),
                ),
                CanonicalAnimatedFormat::Apng => (
                    decode_apng_frames_cancellable_to(&path, Some(&cancel), None, target),
                    decode_apng_frames_from_bytes_cancellable_to(
                        &bytes,
                        Some(&cancel),
                        None,
                        target,
                    ),
                ),
                CanonicalAnimatedFormat::WebP => (
                    decode_webp_frames_cancellable_to(&path, Some(&cancel), None, target),
                    decode_webp_frames_from_bytes_cancellable_to(
                        &bytes,
                        Some(&cancel),
                        None,
                        target,
                    ),
                ),
            };
            assert!(matches!(file_result, AnimationDecodeResult::Cancelled));
            assert!(matches!(bytes_result, AnimationDecodeResult::Cancelled));
        }
    }
}

#[test]
fn anim_stream_1082_real_decoders_preserve_collect_and_confirmation() {
    for format in [
        CanonicalAnimatedFormat::Gif,
        CanonicalAnimatedFormat::Apng,
        CanonicalAnimatedFormat::WebP,
    ] {
        let bytes = animated_fixture(format);
        let confirmed = Cell::new(0);
        let on_confirmed = || confirmed.set(confirmed.get() + 1);
        let result = match format {
            CanonicalAnimatedFormat::Gif => {
                decode_gif_frames_from_bytes_cancellable(&bytes, None, Some(&on_confirmed))
            }
            CanonicalAnimatedFormat::Apng => {
                decode_apng_frames_from_bytes_cancellable(&bytes, None, Some(&on_confirmed))
            }
            CanonicalAnimatedFormat::WebP => {
                decode_webp_frames_from_bytes_cancellable(&bytes, None, Some(&on_confirmed))
            }
        };
        let AnimationDecodeResult::Frames { frames, stats } = result else {
            panic!("collect route must return frames");
        };
        assert_eq!(confirmed.get(), 1);
        assert_eq!(frames.len(), 2);
        assert_eq!(stats.frames, 2);
        assert_eq!(stats.source_dims, Some([1, 1]));
        assert_eq!(stats.frame_dims, Some([1, 1]));
        assert_eq!(frames[0].0.pixels()[0].r(), 0);
        assert_eq!(frames[1].0.pixels()[0].r(), 1);
        assert_eq!(frames[0].1, 0.04);
        assert_eq!(frames[1].1, 0.04);
        assert_eq!(
            stats.total_frames,
            if format == CanonicalAnimatedFormat::Gif {
                None
            } else {
                Some(2)
            }
        );
    }
}
