use super::super::tests::{Fixture, row};
use super::*;
use std::sync::atomic::AtomicUsize;

fn cached() -> CachedMedia {
    CachedMedia {
        tags: ContainerTags {
            title: Some("title".into()),
            artist: Some("artist".into()),
            original_url: Some("https://example.com/source".into()),
            description: Some("description".into()),
            chapters: (0..32).map(|i| Some(format!("chapter {i}"))).collect(),
            chapter_count: 32,
            gps: Some(crate::media_tags::MediaGps {
                latitude: 35.0,
                longitude: 139.0,
                altitude: Some(20.0),
            }),
            ..Default::default()
        },
        duration_secs: Some(12.5),
        dims: Some((320, 240)),
        codec: Some("h264".into()),
        post: Some(crate::xmp_reader::XmpTweetInfo {
            tweet_id: Some("123".into()),
            tweet_url: Some("https://example.com/post/123".into()),
            description: Some("post text".into()),
            ..Default::default()
        }),
    }
}

struct TestSource<F>(F);
impl<F: Fn(&Path, bool, &dyn Fn() -> bool) -> ProbeResult> MediaSource for TestSource<F> {
    fn probe(&self, path: &Path, audio: bool, stop: &dyn Fn() -> bool) -> ProbeResult {
        (self.0)(path, audio, stop)
    }
}

fn context(f: &Fixture) -> ReadContext {
    ReadContext::new(
        &f.handlers,
        (
            PermissionSnapshot {
                level: AgentLevel::ReadOnly,
                ..Default::default()
            },
            0,
        ),
        Arc::new(AtomicBool::new(false)),
    )
}

fn source(f: &Fixture, name: &str) -> PathBuf {
    let path = f._dir.path().join(name);
    std::fs::write(&path, b"fake media").unwrap();
    path
}

fn clocked_item_context(f: &mut Fixture, elapsed_ms: usize) -> (ReadContext, Arc<AtomicUsize>) {
    let base = Instant::now();
    let millis = Arc::new(AtomicUsize::new(0));
    let clock = millis.clone();
    Arc::get_mut(&mut f.handlers).unwrap().read_hooks = Some(Arc::new(super::super::ReadHooks {
        now: Arc::new(move || base + Duration::from_millis(clock.load(Ordering::Acquire) as u64)),
        execute: Box::new(|_, _| unreachable!("direct item handler test")),
    }));
    let ctx = context(f);
    millis.store(elapsed_ms, Ordering::Release);
    (ctx, millis)
}

fn assert_item_info_cursor(page: &InfoPage, inputs: &[ItemRef], ctx: &ReadContext, offset: usize) {
    let normalized = inputs
        .iter()
        .map(|item| {
            serde_json::json!([
                super::super::input_path::cursor_key(&item.path).unwrap(),
                item.subresource.as_ref().map(|s| s.replace('\\', "/"))
            ])
        })
        .collect::<Vec<_>>();
    assert_eq!(
        super::super::decode_cursor(
            page.cursor.as_deref(),
            "get_item_info",
            &serde_json::json!([normalized, "input_order"]),
            ctx.granted.1,
        )
        .unwrap(),
        offset
    );
}

#[test]
fn item_info_media_budget_reserves_time_for_publishing() {
    for elapsed_ms in [10_500, 12_000] {
        let mut f = Fixture::new();
        let path = source(&f, "short-info.mp4");
        let inputs = vec![ItemRef {
            path: path.to_string_lossy().into_owned(),
            subresource: None,
        }];
        let (ctx, millis) = clocked_item_context(&mut f, elapsed_ms);
        assert!(ctx.remaining() < Duration::from_secs(10));
        let opens = Arc::new(AtomicUsize::new(0));
        let reads = opens.clone();
        let page = f
            .handlers
            .item_info_with_media_reader(inputs.clone(), None, None, &ctx, |ctx| {
                let mut request = MediaRequest::new(ctx)?;
                request.io = Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1));
                request.source =
                    Box::new(TestSource(move |_: &Path, _, stop: &dyn Fn() -> bool| {
                        reads.fetch_add(1, Ordering::AcqRel);
                        assert!(!stop());
                        millis.store(18_999, Ordering::Release);
                        assert!(!stop());
                        // Both initial remaining times must leave exactly one
                        // second after their shortened media-read deadline.
                        millis.store(19_000, Ordering::Release);
                        assert!(stop());
                        ProbeResult::Interrupted
                    }));
                Ok(request)
            })
            .unwrap();
        assert_eq!(opens.load(Ordering::Acquire), 1);
        assert_eq!(ctx.remaining(), Duration::from_secs(1));
        assert!(!ctx.expired());
        assert_eq!(page.items.len(), 1);
        let info = row(&page.items[0]);
        assert_eq!(info.item, inputs[0]);
        assert!(matches!(info.media, InfoField::Unavailable));
        assert!(matches!(info.dimensions, InfoField::Unavailable));
        assert_eq!(info.post, PostField::Unavailable);
        assert_eq!(info.transcript, TranscriptField::NotPermitted);
        assert!(!page.truncated && page.cursor.is_none());
        let Payload::Info(published) = ctx.published_for_test().unwrap() else {
            panic!("the completed item must be published before the outer deadline")
        };
        assert_eq!(published.items, page.items);
    }
}

#[test]
fn item_info_media_reserve_returns_unavailable_without_opening() {
    for elapsed_ms in [19_000, 19_500] {
        for (name, audio) in [("reserve-info.mp4", false), ("reserve-info.wav", true)] {
            let mut f = Fixture::new();
            let path = source(&f, name);
            let (ctx, _) = clocked_item_context(&mut f, elapsed_ms);
            let measurement = Measurement::start();
            let page = f
                .handlers
                .item_info(
                    vec![ItemRef {
                        path: path.to_string_lossy().into_owned(),
                        subresource: None,
                    }],
                    None,
                    None,
                    &ctx,
                )
                .unwrap();
            assert_eq!(page.items.len(), 1);
            let info = row(&page.items[0]);
            assert!(matches!(info.media, InfoField::Unavailable));
            if audio {
                assert!(matches!(info.dimensions, InfoField::NotApplicable));
                assert_eq!(info.post, PostField::NotApplicable);
            } else {
                assert!(matches!(info.dimensions, InfoField::Unavailable));
                assert_eq!(info.post, PostField::Unavailable);
            }
            let Payload::Info(published) = ctx.published_for_test().unwrap() else {
                panic!("the first unavailable item must still advance the page")
            };
            assert_eq!(published.items, page.items);
            assert!(!page.truncated && page.cursor.is_none());
            let counts = measurement.counts.borrow();
            assert_eq!(counts.ffmpeg_opens, 0);
            assert_eq!(counts.max_catalogs, 0);
        }
    }
}

#[test]
fn item_info_media_reserve_returns_prefix_without_starting_next_item() {
    let mut f = Fixture::new();
    let path = source(&f, "prefix-info.mp4");
    let inputs = vec![
        ItemRef {
            path: path.to_string_lossy().into_owned(),
            subresource: None,
        },
        ItemRef {
            path: path.to_string_lossy().into_owned(),
            // Reading this invalid media subresource would fail the request.
            subresource: Some("must-not-start".into()),
        },
    ];
    let (mut ctx, millis) = clocked_item_context(&mut f, 0);
    let base = ctx.now();
    millis.store(12_000, Ordering::Release);
    let progress = ctx.clone();
    ctx.set_clock_for_test(Arc::new(move || {
        // Advance time at the observable publication boundary, without a
        // timing-dependent sleep or assumptions about clock-call counts.
        base + Duration::from_secs(if progress.published_for_test().is_some() {
            19
        } else {
            12
        })
    }));
    let page = f
        .handlers
        .item_info_with_media_reader(inputs.clone(), None, None, &ctx, |ctx| {
            let mut request = MediaRequest::new(ctx)?;
            request.io = Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1));
            request.source = Box::new(TestSource(|_: &Path, _, _: &dyn Fn() -> bool| {
                ProbeResult::Read(cached(), true)
            }));
            Ok(request)
        })
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(row(&page.items[0]).item, inputs[0]);
    assert!(matches!(row(&page.items[0]).media, InfoField::Present(_)));
    assert!(page.truncated);
    assert_item_info_cursor(&page, &inputs, &ctx, 1);
    let Payload::Info(published) = ctx.published_for_test().unwrap() else {
        panic!("the prefix must remain published")
    };
    assert_eq!(published, page);
}

#[test]
fn item_info_media_budget_expires_while_waiting_for_io_permit() {
    let mut f = Fixture::new();
    let path = source(&f, "waiting-info.mp4");
    let inputs = vec![ItemRef {
        path: path.to_string_lossy().into_owned(),
        subresource: None,
    }];
    let (ctx, millis) = clocked_item_context(&mut f, 12_000);
    let io = Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1));
    let _held = io.acquire(crate::io_semaphore::IoPriority::High);
    let handlers = f.handlers.clone();
    let (finished, result) = crossbeam_channel::bounded(1);
    let page = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let page =
                handlers.item_info_with_media_reader(inputs.clone(), None, None, &ctx, |ctx| {
                    let mut request = MediaRequest::new(ctx)?;
                    request.io = io.clone();
                    request.source = Box::new(TestSource(|_: &Path, _, _: &dyn Fn() -> bool| {
                        panic!("an expired permit wait must not reach the media open")
                    }));
                    Ok(request)
                });
            let _ = finished.send(page);
        });
        let started = Instant::now();
        while io.waiting_for_test(crate::io_semaphore::IoPriority::Normal) == 0 {
            if started.elapsed() >= Duration::from_secs(10) {
                ctx.cancel.store(true, Ordering::Release);
                panic!("item handler never queued for I/O");
            }
            std::thread::yield_now();
        }
        // Keep the permit held: only the per-item deadline can end this wait.
        millis.store(19_000, Ordering::Release);
        let page = result.recv_timeout(Duration::from_secs(10));
        if page.is_err() {
            // Also terminate a broken implementation so this regression fails
            // with a useful message instead of leaving a scoped worker stuck.
            ctx.cancel.store(true, Ordering::Release);
        }
        worker.join().unwrap();
        page.expect("item handler must leave the permit queue with one second remaining")
            .unwrap()
    });
    assert_eq!(io.stats(), (0, 1));
    assert_eq!(ctx.remaining(), Duration::from_secs(1));
    assert!(!ctx.cancel.load(Ordering::Acquire));
    assert_eq!(page.items.len(), 1);
    assert!(matches!(row(&page.items[0]).media, InfoField::Unavailable));
    assert!(!page.truncated && page.cursor.is_none());
    let Payload::Info(published) = ctx.published_for_test().unwrap() else {
        panic!("the permit timeout must still yield a completed item")
    };
    assert_eq!(published.items, page.items);
}

#[test]
fn item_info_image_reserve_resumes_for_v3_v9_v10() {
    for version in [3, 9, 10] {
        let mut f = Fixture::new();
        let inputs = (0..3)
            .map(|index| {
                let path = f._dir.path().join(format!("image-{index}.png"));
                image::RgbImage::new(index + 2, index + 3)
                    .save(&path)
                    .unwrap();
                ItemRef {
                    path: path.to_string_lossy().into_owned(),
                    subresource: None,
                }
            })
            .collect::<Vec<_>>();
        let (initial_ctx, millis) = clocked_item_context(&mut f, 0);
        let mut ctx = ReadContext::for_adapter(
            &f.handlers,
            initial_ctx.granted,
            Arc::new(AtomicBool::new(false)),
            version,
        );
        let base = ctx.now();
        millis.store(12_000, Ordering::Release);
        let progress = ctx.clone();
        ctx.set_clock_for_test(Arc::new(move || {
            base + Duration::from_secs(if progress.published_for_test().is_some() {
                19
            } else {
                12
            })
        }));
        let reader_creations = AtomicUsize::new(0);
        let first = f
            .handlers
            .item_info_with_media_reader(inputs.clone(), Some(3), None, &ctx, |ctx| {
                assert_eq!(
                    version, 10,
                    "legacy adapters must not create a media reader"
                );
                reader_creations.fetch_add(1, Ordering::AcqRel);
                MediaRequest::new(ctx)
            })
            .unwrap();
        assert_eq!(ctx.remaining(), Duration::from_secs(1), "adapter {version}");
        assert_eq!(
            first.items.len(),
            1,
            "adapter {version}: read beyond the first image"
        );
        assert_eq!(row(&first.items[0]).item, inputs[0]);
        assert!(first.truncated);
        assert_item_info_cursor(&first, &inputs, &ctx, 1);
        let Payload::Info(published) = ctx.published_for_test().unwrap() else {
            panic!("the completed image must be published")
        };
        assert_eq!(published, first);
        if version < 10 {
            assert_eq!(reader_creations.load(Ordering::Acquire), 0);
        }

        // A fresh request has its own progress and deadline. Pass the actual
        // returned cursor and the same inputs, rather than slicing them in the test.
        let resumed_ctx = ReadContext::for_adapter(
            &f.handlers,
            ctx.granted,
            Arc::new(AtomicBool::new(false)),
            version,
        );
        assert_eq!(resumed_ctx.remaining(), Duration::from_secs(20));
        let resumed = f
            .handlers
            .item_info_with_media_reader(
                inputs.clone(),
                Some(3),
                first.cursor.clone(),
                &resumed_ctx,
                |ctx| {
                    assert_eq!(
                        version, 10,
                        "legacy adapters must not create a media reader"
                    );
                    reader_creations.fetch_add(1, Ordering::AcqRel);
                    MediaRequest::new(ctx)
                },
            )
            .unwrap();
        assert_eq!(resumed.items.len(), 2, "adapter {version}");
        assert!(!resumed.truncated && resumed.cursor.is_none());
        let delivered = first
            .items
            .iter()
            .chain(&resumed.items)
            .map(row)
            .collect::<Vec<_>>();
        assert_eq!(
            delivered
                .iter()
                .map(|info| info.item.clone())
                .collect::<Vec<_>>(),
            inputs,
            "adapter {version}: missing, duplicated or reordered images"
        );
        for (index, info) in delivered.iter().enumerate() {
            assert_eq!(info.kind, ItemKind::Image);
            assert_eq!(
                info.dimensions,
                InfoField::Present(Dimensions {
                    width: index as u32 + 2,
                    height: index as u32 + 3,
                    unit: DimensionUnit::Pixels,
                })
            );
        }
        if version < 10 {
            assert_eq!(reader_creations.load(Ordering::Acquire), 0);
        }
    }
}

#[test]
fn media_projection_bounds_urls_audio_gps_and_chapters() {
    let path = Path::new("C:/fixture/a.mp4");
    let mut raw = cached();
    raw.tags.title = Some("😀".repeat(501));
    raw.tags.description = Some("\"\\😀".repeat(2_000));
    raw.tags.original_url = Some("file:///secret".into());
    let projected = project(raw, path, false, false, true);
    let InfoField::Present(info) = projected.media else {
        panic!()
    };
    assert_eq!(info.title.unwrap().chars().count(), 500);
    assert_eq!(info.truncated_fields, ["title"]);
    assert_eq!(
        info.description.as_ref().unwrap().text.chars().count(),
        4_000
    );
    assert!(info.description.unwrap().truncated);
    assert!(info.gps.is_none());
    assert!(info.original_url.is_none());
    assert_eq!(info.chapters.len(), 30);
    assert_eq!(info.chapter_count, 32);
    assert!(matches!(
        projected.dimensions,
        InfoField::Present(Dimensions {
            width: 320,
            height: 240,
            ..
        })
    ));
    let projected = project(cached(), path, true, true, true);
    let InfoField::Present(info) = projected.media else {
        panic!()
    };
    assert_eq!((info.width, info.height), (None, None));
    assert!(info.gps.is_some());
    assert!(matches!(projected.dimensions, InfoField::NotApplicable));
    assert!(matches!(projected.post, PostField::NotApplicable));
    let mut tagless = cached();
    tagless.tags = ContainerTags::default();
    let InfoField::Present(info) = project(tagless, path, false, false, true).media else {
        panic!()
    };
    assert!(info.title.is_none() && info.artist.is_none() && info.description.is_none());
    assert_eq!(info.duration_secs, Some(12.5));
}

#[test]
fn compact_media_strings_use_two_hundred_characters_and_report_cuts() {
    let mut raw = cached();
    raw.tags.date = Some("d".repeat(201));
    raw.tags.original_url = Some(format!("https://example.com/{}", "a".repeat(300)));
    let FolderMediaField::Present(info) = folder_value(project_with_date_limit(
        raw,
        Path::new("C:/a.mp4"),
        false,
        false,
        true,
        200,
    )) else {
        panic!()
    };
    assert_eq!(info.date.unwrap().chars().count(), 200);
    assert_eq!(info.original_url.unwrap().chars().count(), 200);
    assert_eq!(info.truncated_fields, ["date", "original_url"]);
}

#[test]
fn recursive_folder_handler_enriches_only_physical_video_and_audio_rows() {
    let f = Fixture::new();
    let root = f._dir.path().join("recursive-media");
    let child = root.join("child");
    std::fs::create_dir_all(&child).unwrap();
    let video = root.join("video.mp4");
    let audio = child.join("sound.wav");
    std::fs::write(&video, b"video fixture").unwrap();
    std::fs::write(&audio, b"audio fixture").unwrap();
    std::fs::write(child.join("image.png"), b"image fixture").unwrap();
    let ctx = context(&f);
    {
        let mut seed = MediaRequest::new(&ctx).unwrap();
        seed.source = Box::new(TestSource(|_: &Path, audio, _: &dyn Fn() -> bool| {
            let mut value = cached();
            if audio {
                value.dims = None;
            }
            ProbeResult::Read(value, true)
        }));
        seed.read(&video, false, Duration::from_secs(10));
        seed.read(&audio, true, Duration::from_secs(10));
    }
    let measurement = Measurement::start();
    let Payload::Folder(page) = f
        .handlers
        .list_folder_with_options(
            root.to_string_lossy().into_owned(),
            None,
            None,
            None,
            None,
            super::super::folder::FolderOptions {
                media: true,
                recursive: true,
                ..Default::default()
            },
            None,
            None,
            &ctx,
        )
        .unwrap()
    else {
        panic!()
    };
    let mut media_kinds = Vec::new();
    for value in &page.items {
        let item = row(value);
        if matches!(item.kind, FolderKind::Video | FolderKind::Audio) {
            let Some(FolderMediaField::Present(info)) = &item.media else {
                panic!("cached media must be present")
            };
            media_kinds.push(item.kind);
            if item.kind == FolderKind::Audio {
                assert!(info.width.is_none() && info.height.is_none());
            }
        } else {
            assert!(item.media.is_none());
        }
    }
    assert!(media_kinds.contains(&FolderKind::Video) && media_kinds.contains(&FolderKind::Audio));
    let counts = measurement.counts.borrow();
    assert_eq!(counts.ffmpeg_opens, 0);
    assert!(counts.max_catalogs <= 1);
    assert_eq!(counts.open_catalogs, 0);
}

#[test]
fn post_projection_absence_allowlist_urls_and_exact_unicode_boundary() {
    assert_eq!(
        project_post(Some(crate::xmp_reader::XmpTweetInfo::default())),
        PostField::None
    );
    let value = crate::xmp_reader::XmpTweetInfo {
        tweet_id: Some("123".into()),
        tweet_url: Some("javascript:alert(1)".into()),
        author_url: Some("https://example.com/profile".into()),
        author_display_name: Some("😀".repeat(200)),
        author_screen_name: Some("名".repeat(201)),
        description: Some("字".repeat(4_000)),
        ..Default::default()
    };
    let PostField::Present(info) = project_post(Some(value)) else {
        panic!()
    };
    assert!(info.post_url.is_none());
    assert!(info.author_url.is_some());
    assert_eq!(info.truncated_fields, ["author_handle"]);
    assert!(!info.text.unwrap().truncated);
}

#[test]
fn sidecar_flatten_limits_txt_and_permission_before_detection() {
    let nested = serde_json::json!({"a":{"b":[{"c":"value"},null,""]},"flag":true});
    let SidecarField::Present(info) = project_sidecar(
        "a.json".into(),
        crate::external_metadata::SidecarDisplay::Json(nested),
    ) else {
        panic!()
    };
    assert_eq!(info.entries[0].key, "a.b[0].c");
    assert_eq!(info.entries.len(), 2);
    let values = (0..101)
        .map(|_| serde_json::Value::String("😀".repeat(501)))
        .collect();
    let SidecarField::Present(info) = project_sidecar(
        "a.json".into(),
        crate::external_metadata::SidecarDisplay::Json(serde_json::Value::Array(values)),
    ) else {
        panic!()
    };
    assert_eq!(info.entries.len(), 100);
    assert!(info.entries_truncated);
    assert!(
        info.entries
            .iter()
            .all(|entry| entry.value.text.chars().count() == 500 && entry.value.truncated)
    );
    let SidecarField::Present(info) = project_sidecar(
        "a.txt".into(),
        crate::external_metadata::SidecarDisplay::Text("字".repeat(4_001)),
    ) else {
        panic!()
    };
    assert!(info.text.unwrap().truncated);
    // A malformed/unopenable path must not reach any filesystem operation.
    let (value, probes) = crate::external_metadata::count_sidecar_probes(|| {
        sidecar(Path::new("\0"), false, &AtomicBool::new(false))
    });
    assert_eq!(value, SidecarField::NotPermitted);
    assert_eq!(probes, 0);
}

#[test]
fn media_cache_reuses_one_open_and_also_populates_video_meta() {
    let f = Fixture::new();
    let path = source(&f, "sample.mp4");
    let ctx = context(&f);
    let count = Arc::new(AtomicUsize::new(0));
    let reads = count.clone();
    let mut request = MediaRequest::new(&ctx).unwrap();
    request.source = Box::new(TestSource(move |_: &Path, _, _: &dyn Fn() -> bool| {
        reads.fetch_add(1, Ordering::AcqRel);
        ProbeResult::Read(cached(), true)
    }));
    assert!(matches!(
        request.read(&path, false, Duration::from_secs(10)).media,
        InfoField::Present(_)
    ));
    assert!(matches!(
        request.read(&path, false, Duration::from_secs(10)).media,
        InfoField::Present(_)
    ));
    assert_eq!(count.load(Ordering::Acquire), 1);
    assert_eq!(request.hits, 1);
    let identity = crate::catalog::media_source_identity(&path).unwrap();
    let CatalogState::Open(_, db) = &request.catalog else {
        panic!()
    };
    assert!(matches!(
        db.get_video_meta("sample.mp4", identity.0, identity.1)
            .unwrap(),
        Some(VideoMeta::Read {
            duration_secs: Some(12.5),
            ..
        })
    ));
}

#[test]
fn changed_media_rejects_all_fields_and_never_saves() {
    let f = Fixture::new();
    let path = source(&f, "changed.mp4");
    let ctx = context(&f);
    let mut request = MediaRequest::new(&ctx).unwrap();
    request.source = Box::new(TestSource(|path: &Path, _, _: &dyn Fn() -> bool| {
        std::fs::write(path, b"different-size").unwrap();
        ProbeResult::Read(cached(), true)
    }));
    let value = request.read(&path, false, Duration::from_secs(10));
    assert!(matches!(value.media, InfoField::Unavailable));
    assert!(matches!(value.post, PostField::Unavailable));
    assert!(matches!(value.dimensions, InfoField::Unavailable));
    let identity = crate::catalog::media_source_identity(&path).unwrap();
    let CatalogState::Open(_, db) = &request.catalog else {
        panic!()
    };
    assert!(
        db.get_media_tags(&path, identity.0, identity.1, MEDIA_TAGS_EXTRACTOR_VERSION)
            .unwrap()
            .is_none()
    );
}

#[test]
fn source_change_after_cache_lookup_rejects_the_entire_cached_result() {
    struct ChangingCacheSource;
    impl MediaSource for ChangingCacheSource {
        fn probe(&self, _: &Path, _: bool, _: &dyn Fn() -> bool) -> ProbeResult {
            panic!("must hit cache")
        }
        fn before_accept(&self, path: &Path) {
            std::fs::write(path, b"changed after lookup").unwrap();
        }
    }
    let f = Fixture::new();
    let path = source(&f, "cached.mp4");
    let ctx = context(&f);
    let mut request = MediaRequest::new(&ctx).unwrap();
    request.source = Box::new(TestSource(|_: &Path, _, _: &dyn Fn() -> bool| {
        ProbeResult::Read(cached(), true)
    }));
    request.read(&path, false, Duration::from_secs(10));
    request.source = Box::new(ChangingCacheSource);
    let result = request.read(&path, false, Duration::from_secs(10));
    assert!(matches!(result.media, InfoField::Unavailable));
    assert!(matches!(result.post, PostField::Unavailable));
    assert!(matches!(result.dimensions, InfoField::Unavailable));
    assert_eq!(request.hits, 1);
}

#[test]
fn xmp_failure_is_unavailable_and_media_is_reopened_next_request() {
    let f = Fixture::new();
    let path = source(&f, "post.mp4");
    let ctx = context(&f);
    let mut request = MediaRequest::new(&ctx).unwrap();
    request.source = Box::new(TestSource(|_: &Path, _, _: &dyn Fn() -> bool| {
        ProbeResult::Read(cached(), false)
    }));
    for _ in 0..2 {
        let value = request.read(&path, false, Duration::from_secs(10));
        assert!(matches!(value.media, InfoField::Present(_)));
        assert!(matches!(value.post, PostField::Unavailable));
    }
    assert_eq!(request.opens, 2);
}

#[test]
fn retired_request_never_saves_later_folders_but_new_request_can() {
    let f = Fixture::new();
    let path = source(&f, "retired.mp4");
    let ctx = context(&f);
    let mut old = MediaRequest::new(&ctx).unwrap();
    old.source = Box::new(TestSource(|_: &Path, _, _: &dyn Fn() -> bool| {
        ProbeResult::Read(cached(), true)
    }));
    let deletion = old
        .access
        .begin_delete(crate::catalog::CatalogDeleteOperation::All)
        .unwrap();
    drop(deletion);
    assert!(matches!(
        old.read(&path, false, Duration::from_secs(10)).media,
        InfoField::Present(_)
    ));
    assert!(matches!(old.catalog, CatalogState::Disabled));
    assert!(old.access.take_cache_notice().is_none());
    let mut new = MediaRequest::new(&ctx).unwrap();
    new.source = Box::new(TestSource(|_: &Path, _, _: &dyn Fn() -> bool| {
        ProbeResult::Read(cached(), true)
    }));
    new.read(&path, false, Duration::from_secs(10));
    assert!(matches!(new.catalog, CatalogState::Open(_, _)));
}

#[test]
fn cache_failure_returns_values_and_records_one_notice() {
    let f = Fixture::new();
    let path = source(&f, "read.mp4");
    let ctx = context(&f);
    let blocked = f._dir.path().join("blocked-cache");
    std::fs::write(&blocked, b"file").unwrap();
    let mut request = MediaRequest::new(&ctx).unwrap();
    request.cache_dir = blocked;
    request.access = CatalogAccess::for_cache_dir(&request.cache_dir);
    request.admission = request.access.admit();
    request.source = Box::new(TestSource(|_: &Path, _, _: &dyn Fn() -> bool| {
        ProbeResult::Read(cached(), true)
    }));
    for _ in 0..2 {
        assert!(matches!(
            request.read(&path, false, Duration::from_secs(10)).media,
            InfoField::Present(_)
        ));
    }
    assert!(request.access.take_cache_notice().is_some());
    assert!(request.access.take_cache_notice().is_none());
}

fn folder_item(path: &Path) -> FolderItem {
    FolderItem {
        path: path.to_string_lossy().into_owned(),
        subresource: None,
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        kind: FolderKind::Video,
        size: None,
        modified: None,
        rating: Some(0),
        tags: Some(Vec::new()),
        media: None,
    }
}

#[test]
fn folder_media_reserve_advances_without_open_and_digest_rejects_changed_arguments() {
    let f = Fixture::new();
    let path = source(&f, "reserve.mp4");
    let mut ctx = context(&f);
    let base = ctx.now();
    ctx.set_clock_for_test(Arc::new(move || base + Duration::from_millis(19_500)));
    let mut request = MediaRequest::new(&ctx).unwrap();
    request.source = Box::new(TestSource(|_: &Path, _, _: &dyn Fn() -> bool| {
        panic!("reserve must not open")
    }));
    let items = vec![folder_item(&path), folder_item(&path)];
    let args = serde_json::json!(["fixture", true]);
    let page = super::super::folder::folder_media_page(
        items.clone(),
        false,
        None,
        None,
        &args,
        &ctx,
        &super::super::folder::FolderFilters::default(),
        &mut request,
    )
    .unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(matches!(
        row(&page.items[0]).media,
        Some(FolderMediaField::Unavailable)
    ));
    assert!(page.cursor.is_some());
    let error = super::super::folder::folder_media_page(
        items,
        false,
        None,
        page.cursor.as_deref(),
        &serde_json::json!(["fixture", false]),
        &ctx,
        &super::super::folder::FolderFilters::default(),
        &mut request,
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::BadRequest);
}

#[test]
fn media_budget_includes_permit_wait_and_shortened_remaining_time() {
    let f = Fixture::new();
    let path = source(&f, "deadline.mp4");
    let mut ctx = context(&f);
    let base = ctx.now();
    let millis = Arc::new(AtomicUsize::new(0));
    let clock = millis.clone();
    ctx.set_clock_for_test(Arc::new(move || {
        base + Duration::from_millis(clock.fetch_add(1_000, Ordering::AcqRel) as u64)
    }));
    let mut request = MediaRequest::new(&ctx).unwrap();
    request.io = Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1));
    let _held = request.io.acquire(crate::io_semaphore::IoPriority::High);
    request.source = Box::new(TestSource(|_: &Path, _, _: &dyn Fn() -> bool| {
        panic!("expired queue must not open")
    }));
    assert!(matches!(
        request.read(&path, false, Duration::from_secs(3)).media,
        InfoField::Unavailable
    ));
    assert_eq!(request.opens, 0);
}

#[test]
fn item_handler_reads_image_and_zip_posts_without_sidecars_on_members() {
    use std::io::Write;
    let f = Fixture::new();
    let path = f._dir.path().join("post.jpg");
    let packet = crate::xmp_reader::post_packet_for_agent_test();
    let mut payload = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
    payload.extend_from_slice(&packet);
    let mut bytes = vec![0xff, 0xd8, 0xff, 0xe1];
    bytes.extend_from_slice(&u16::try_from(payload.len() + 2).unwrap().to_be_bytes());
    bytes.extend_from_slice(&payload);
    bytes.extend_from_slice(&[0xff, 0xd9]);
    std::fs::write(&path, &bytes).unwrap();
    std::fs::write(path.with_extension("jpg.txt"), "sidecar body").unwrap();
    let zip_path = f._dir.path().join("posts.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
    zip.start_file("post.jpg", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&bytes).unwrap();
    zip.finish().unwrap();
    let ctx = ReadContext::new(
        &f.handlers,
        (
            PermissionSnapshot {
                level: AgentLevel::ReadOnly,
                sidecars: true,
                ..Default::default()
            },
            0,
        ),
        Arc::new(AtomicBool::new(false)),
    );
    let page = f
        .handlers
        .item_info(
            vec![
                ItemRef {
                    path: path.to_string_lossy().into_owned(),
                    subresource: None,
                },
                ItemRef {
                    path: zip_path.to_string_lossy().into_owned(),
                    subresource: Some("post.jpg".into()),
                },
            ],
            None,
            None,
            &ctx,
        )
        .unwrap();
    assert_eq!(page.items.len(), 2);
    for item in &page.items {
        let PostField::Present(post) = &row(item).post else {
            panic!("image post must be projected")
        };
        assert_eq!(
            post.post_url.as_deref(),
            Some("https://example.com/post/123")
        );
        assert_eq!(post.author_name.as_deref(), Some("Author"));
    }
    assert!(matches!(
        row(&page.items[0]).sidecar,
        SidecarField::Present(_)
    ));
    assert!(matches!(
        row(&page.items[1]).sidecar,
        SidecarField::NotApplicable
    ));
}

#[test]
fn definitive_failures_are_cached_but_interruptions_and_cancellation_are_not() {
    let f = Fixture::new();
    for definitive in [false, true] {
        let path = source(
            &f,
            if definitive {
                "invalid.mp4"
            } else {
                "interrupted.mp4"
            },
        );
        let ctx = context(&f);
        let mut request = MediaRequest::new(&ctx).unwrap();
        request.source = Box::new(TestSource(move |_: &Path, _, _: &dyn Fn() -> bool| {
            if definitive {
                ProbeResult::Unreadable
            } else {
                ProbeResult::Interrupted
            }
        }));
        for _ in 0..2 {
            assert!(matches!(
                request.read(&path, false, Duration::from_secs(10)).media,
                InfoField::Unavailable
            ));
        }
        assert_eq!(request.opens, if definitive { 1 } else { 2 });
    }
    let path = source(&f, "cancel.mp4");
    let ctx = context(&f);
    let cancel = ctx.cancel.clone();
    let mut request = MediaRequest::new(&ctx).unwrap();
    request.source = Box::new(TestSource(move |_: &Path, _, _: &dyn Fn() -> bool| {
        cancel.store(true, Ordering::Release);
        ProbeResult::Read(cached(), true)
    }));
    assert!(matches!(
        request.read(&path, false, Duration::from_secs(10)).media,
        InfoField::Unavailable
    ));
    let identity = crate::catalog::media_source_identity(&path).unwrap();
    let CatalogState::Open(_, db) = &request.catalog else {
        panic!()
    };
    assert!(
        db.get_media_tags(&path, identity.0, identity.1, MEDIA_TAGS_EXTRACTOR_VERSION)
            .unwrap()
            .is_none()
    );
}

#[test]
fn folder_media_shortened_budget_completes_unavailable_and_publishes_cursor() {
    let mut f = Fixture::new();
    let base = Instant::now();
    let millis = Arc::new(AtomicUsize::new(0));
    let clock = millis.clone();
    Arc::get_mut(&mut f.handlers).unwrap().read_hooks = Some(Arc::new(super::super::ReadHooks {
        now: Arc::new(move || base + Duration::from_millis(clock.load(Ordering::Acquire) as u64)),
        execute: Box::new(|_, _| unreachable!("direct handler test")),
    }));
    let ctx = context(&f);
    let path = source(&f, "short.mp4");
    let mut request = MediaRequest::new(&ctx).unwrap();
    millis.store(12_000, Ordering::Release); // Remaining 8 seconds => 7 seconds per item.
    request.source = Box::new(TestSource(move |_: &Path, _, stop: &dyn Fn() -> bool| {
        assert!(!stop());
        millis.store(18_999, Ordering::Release);
        assert!(!stop());
        millis.store(19_000, Ordering::Release);
        assert!(stop());
        ProbeResult::Interrupted
    }));
    let page = super::super::folder::folder_media_page(
        vec![folder_item(&path), folder_item(&path)],
        false,
        None,
        None,
        &serde_json::json!(["short-budget", true]),
        &ctx,
        &super::super::folder::FolderFilters::default(),
        &mut request,
    )
    .unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(page.cursor.is_some());
    assert!(matches!(
        row(&page.items[0]).media,
        Some(FolderMediaField::Unavailable)
    ));
    let Payload::Folder(published) = ctx.published_for_test().unwrap() else {
        panic!()
    };
    assert_eq!(published, page);
}

#[test]
fn folder_media_deadline_returns_real_published_prefix_and_holds_worker_slot() {
    let mut f = Fixture::new();
    let first = source(&f, "first.mp4");
    let second = source(&f, "second.mp4");
    let base = Instant::now();
    let seconds = Arc::new(AtomicUsize::new(0));
    let clock = seconds.clone();
    let (started_send, started) = crossbeam_channel::bounded(1);
    let (release, gate) = crossbeam_channel::bounded(1);
    Arc::get_mut(&mut f.handlers).unwrap().read_hooks = Some(Arc::new(super::super::ReadHooks {
        now: Arc::new(move || base + Duration::from_secs(clock.load(Ordering::Acquire) as u64)),
        execute: Box::new(move |command, ctx| {
            match command {
                Command::Hello { version, .. } => return Ok(Payload::Hello { version }),
                Command::ListFolder { .. } => {}
                _ => panic!("unexpected command"),
            }
            let mut request = MediaRequest::new(ctx)?;
            let calls = AtomicUsize::new(0);
            let send = started_send.clone();
            let gate = gate.clone();
            request.source = Box::new(TestSource(move |_: &Path, _, _: &dyn Fn() -> bool| {
                if calls.fetch_add(1, Ordering::AcqRel) == 1 {
                    send.send(()).unwrap();
                    gate.recv_timeout(Duration::from_secs(10)).unwrap();
                }
                ProbeResult::Read(cached(), true)
            }));
            super::super::folder::folder_media_page(
                vec![folder_item(&first), folder_item(&second)],
                false,
                None,
                None,
                &serde_json::json!(["deadline", true]),
                ctx,
                &super::super::folder::FolderFilters::default(),
                &mut request,
            )
            .map(Payload::Folder)
        }),
    }));
    let connection = f.connection();
    let (send, recv) = crossbeam_channel::bounded(1);
    let worker = connection
        .request(
            Request {
                id: 10,
                command: Command::ListFolder {
                    path: f._dir.path().to_string_lossy().into_owned(),
                    subresource: None,
                    min_stars: None,
                    max_stars: None,
                    kinds: None,
                    recursive: false,
                    max_depth: None,
                    name_contains: None,
                    extensions: None,
                    tagged: None,
                    media: true,
                    limit: None,
                    cursor: None,
                },
            },
            send,
        )
        .unwrap();
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    seconds.store(20, Ordering::Release);
    let reply = recv.recv_timeout(Duration::from_secs(10)).unwrap().wire();
    let Payload::Folder(page) = reply.result.unwrap() else {
        panic!()
    };
    assert_eq!(page.items.len(), 1);
    assert_eq!(row(&page.items[0]).name, "first.mp4");
    assert!(page.truncated && page.cursor.is_some());
    let cursor = page.cursor.unwrap();
    let bytes = (0..cursor.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&cursor[index..index + 2], 16).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["returned"],
        1
    );
    assert_eq!(f.handlers.active.load(Ordering::Acquire), 1);
    release.send(()).unwrap();
    worker.join().unwrap();
    assert_eq!(f.handlers.active.load(Ordering::Acquire), 0);
}

#[path = "media_scale_tests.rs"]
mod scale;
