use super::*;
use crate::export_dialog::ExportScale;

#[test]
fn flipbook_export_shared_tokens_match_image_export_for_every_source_kind() {
    use crate::books::CompositeSource;
    use crate::flipbook::export_model::FrameExportMetadata;
    let sources = [
        (
            CompositeSource::File {
                path: "C:/images/page.PNG".into(),
            },
            "png",
        ),
        (
            CompositeSource::ZipEntry {
                zip_path: "C:/books/book.zip".into(),
                entry_name: "pages/page.JPEG".into(),
            },
            "jpeg",
        ),
        (
            CompositeSource::PdfPage {
                pdf_path: "C:/books/book.epub".into(),
                page_num: 2,
                password: None,
            },
            "pdf",
        ),
    ];
    for (source, extension) in sources {
        let frame = FrameExportMetadata::new(
            &source,
            source_path(&source).to_owned(),
            "page".into(),
            "books".into(),
        );
        let item = BatchExportItem::new(
            frame.filename.clone(),
            frame.dirname.clone(),
            &source_path(&source).to_owned(),
            source,
            item("", "").edits,
        );
        assert_eq!(frame.source_ext, extension);
        assert_eq!(frame.source_ext, item.source_ext);
        let datetime = ("20261206".into(), "123456".into());
        for template in [
            "<filename>_flipbook",
            "<dirname>_<filename>_<num>_<num:2>_<ext>.<ext>",
            "<date>_<time>_<filename>.<ext>",
        ] {
            assert_eq!(
                frame.source_naming().preview_stem(template),
                preview_item_stem(template, &item, 1)
            );
            assert_eq!(
                frame.item_stem(template, None),
                resolve_item_stem(template, &item, 1)
            );
            assert_eq!(
                frame.item_stem(template, Some(&datetime)),
                item_stem(template, &item, 1, Some(&datetime))
            );
        }
    }
}

#[test]
fn flipbook_export_visible_source_override_belongs_only_to_current_archive() {
    use crate::books::CompositeSource;
    let cache = Path::new("C:/cache/converted.zip");
    let original = Path::new("D:/books/original.rar");
    let zip = CompositeSource::ZipEntry {
        zip_path: cache.to_owned(),
        entry_name: "page.PNG".into(),
    };
    assert_eq!(
        visible_source_path(&zip, Some(cache), Some(original)),
        original
    );
    assert_eq!(visible_source_path(&zip, None, Some(original)), cache);
    assert_eq!(
        visible_source_path(&zip, Some(Path::new("C:/other.zip")), Some(original)),
        cache
    );
    assert_eq!(visible_source_path(&zip, Some(cache), None), cache);
    for source in [
        CompositeSource::File {
            path: "C:/images/page.png".into(),
        },
        CompositeSource::PdfPage {
            pdf_path: "D:/books/original.epub".into(),
            page_num: 0,
            password: None,
        },
    ] {
        assert_eq!(
            visible_source_path(&source, Some(cache), Some(original)),
            source_path(&source)
        );
    }
}

#[test]
fn idle_prepare_ai_batch_export_waits_and_cancel_skips_runner() {
    for cancelled in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = app.start_blocked_idle_prepare_for_test();
        let (started, receiver) = std::sync::mpsc::channel();
        let pending = spawn_batch_export_worker_with_runner(
            BatchExportRequest {
                ai_runtime_init: crate::ai::runtime::AiRuntimeInitOwner::failed_for_test(
                    "fictional runtime",
                ),
                options: options(&app.tmp.path().join("fictional-output")),
                items: vec![file_item(&app.tmp.path().join("fiction.png"), "fiction")],
                raw: None,
                local_ai_activity: app.local_ai_activity_lease(),
            },
            Some(app.idle_prepare.owner.hold()),
            move |_, _, tx| {
                started.send(()).unwrap();
                let _ = tx.send(ExportEvent::AllDone);
            },
        )
        .unwrap();
        app.idle_prepare.owner.wait_for_hold_waiter_for_test();
        assert!(receiver.try_recv().is_err());
        pending
            .cancel
            .store(cancelled, std::sync::atomic::Ordering::Release);
        app.idle_prepare.stop();
        release.send(()).unwrap();
        let event = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        if cancelled {
            assert!(matches!(event, ExportEvent::Cancelled));
            assert!(receiver.try_recv().is_err());
        } else {
            assert!(matches!(event, ExportEvent::AllDone));
            receiver
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
        }
        app.idle_prepare.owner.wait_for_hold_count_for_test(0);
        exit.recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
    }
}

fn file_item(path: &Path, filename: &str) -> BatchExportItem {
    let edits = item(filename, "source").edits;
    BatchExportItem::new(
        filename.into(),
        "source".into(),
        path,
        crate::books::CompositeSource::File {
            path: path.to_owned(),
        },
        edits,
    )
}

fn options(directory: &Path) -> BatchExportOptions {
    BatchExportOptions::from_legacy(
        directory.to_owned(),
        "<filename>".into(),
        crate::capture::CaptureFormat::Png,
        ExportScale::Full,
    )
}

fn run(options: BatchExportOptions, items: Vec<BatchExportItem>) -> Vec<ExportEvent> {
    let (tx, rx) = mpsc::channel();
    run_batch_export(
        BatchExportPlan {
            options,
            items,
            raw: None,
        },
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    rx.into_iter().collect()
}

fn completed_paths(events: &[ExportEvent]) -> Vec<PathBuf> {
    events
        .iter()
        .filter_map(|event| {
            if let ExportEvent::Completed(success) = event {
                Some(success.path.clone())
            } else {
                None
            }
        })
        .collect()
}

fn logo_options(directory: &Path, logo: &Path) -> BatchExportOptions {
    let mut options = options(directory);
    options.watermark = BatchWatermark {
        enabled: true,
        kind: WatermarkKind::Image,
        image_path: Some(logo.to_owned()),
        image_size: ImageWatermarkSize::Original,
        anchor: WatermarkAnchor::TopLeft,
        margin_percent: 0,
        opacity_percent: 100,
        ..Default::default()
    };
    options
}

#[test]
fn watermark_worker_png_roundtrip_keeps_low_alpha_color_after_resize() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source.png");
    image::RgbaImage::new(8, 8).save(&source).unwrap();
    let logo = tmp.path().join("logo.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([100, 0, 0, 16]))
        .save(&logo)
        .unwrap();
    let mut options = logo_options(&tmp.path().join("out"), &logo);
    options.resize.mode = BatchResizeMode::Percent(50);
    let events = run(options, vec![file_item(&source, "source")]);
    let paths = completed_paths(&events);
    assert_eq!(paths.len(), 1);
    let output = image::open(&paths[0]).unwrap().into_rgba8();
    assert_eq!(output.dimensions(), (4, 4));
    assert_eq!(*output.get_pixel(0, 0), image::Rgba([100, 0, 0, 16]));
    assert_eq!(*output.get_pixel(1, 0), image::Rgba([0; 4]));
}

#[test]
fn watermark_worker_zero_opacity_preserves_encoded_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source.png");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([45, 90, 135, 64]))
        .save(&source)
        .unwrap();
    let logo = tmp.path().join("logo.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([100, 0, 0, 16]))
        .save(&logo)
        .unwrap();
    for kind in [
        BatchFormatKind::Png,
        BatchFormatKind::Jpeg,
        BatchFormatKind::Webp,
    ] {
        let mut plain = options(&tmp.path().join("plain"));
        plain.format.kind = kind;
        let baseline = completed_paths(&run(plain.clone(), vec![file_item(&source, "source")]));
        for watermark_kind in [WatermarkKind::Image, WatermarkKind::Text] {
            let mut marked = plain.clone();
            marked.destination = BatchDestination::Folder {
                path: tmp.path().join(format!("{kind:?}_{watermark_kind:?}")),
                keep_structure: false,
            };
            marked.watermark = logo_options(tmp.path(), &logo).watermark;
            marked.watermark.kind = watermark_kind;
            marked.watermark.text = "作者".into();
            marked.watermark.opacity_percent = 0;
            let paths = completed_paths(&run(marked, vec![file_item(&source, "source")]));
            assert_eq!(paths.len(), 1);
            assert_eq!(
                std::fs::read(&baseline[0]).unwrap(),
                std::fs::read(&paths[0]).unwrap()
            );
        }
    }
}

#[test]
fn watermark_worker_missing_or_corrupt_logo_fails_all_before_decode_or_write() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source.png");
    for (name, contents) in [
        ("missing.png", None),
        ("broken.png", Some(b"broken".as_slice())),
        ("wrong.svg", Some(b"svg".as_slice())),
    ] {
        let logo = tmp.path().join(name);
        if let Some(contents) = contents {
            std::fs::write(&logo, contents).unwrap();
        }
        let directory = tmp.path().join(format!("out_{name}"));
        let (tx, rx) = mpsc::channel();
        let mut calls = 0;
        run_batch_export_with_decoder(
            BatchExportPlan {
                options: logo_options(&directory, &logo),
                items: vec![file_item(&source, "a"), file_item(&source, "b")],
                raw: None,
            },
            Arc::new(AtomicBool::new(false)),
            tx,
            &mut |_, _, _, _| {
                calls += 1;
                panic!("must fail before source decoding")
            },
        );
        assert_eq!(calls, 0);
        assert!(!directory.exists());
        let events: Vec<_> = rx.into_iter().collect();
        let messages: Vec<_> = events
            .iter()
            .filter_map(|event| {
                if let ExportEvent::Failed(failure) = event {
                    Some(&failure.message)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0], messages[1]);
        assert!(messages[0].starts_with("透かしの画像を読めません:"));
        assert!(matches!(events.last(), Some(ExportEvent::AllDone)));
    }
}

#[test]
fn watermark_worker_replace_protects_logo_case_and_path_alias() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source.png");
    image::RgbaImage::new(8, 8).save(&source).unwrap();
    let logo = tmp.path().join("Logo.PNG");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([100, 0, 0, 16]))
        .save(&logo)
        .unwrap();
    let before = std::fs::read(&logo).unwrap();
    let alias = tmp.path().join(".").join("lOgO.pNg");
    let mut options = logo_options(tmp.path(), &alias);
    options.overwrite = OverwritePolicy::Replace;
    options.template = "logo".into();
    let events = run(options, vec![file_item(&source, "source")]);
    assert!(completed_paths(&events).is_empty());
    assert!(events.iter().any(|event| matches!(event, ExportEvent::Failed(error) if error.message.contains("元ファイルは上書きしません"))));
    assert_eq!(std::fs::read(logo).unwrap(), before);
}

#[test]
fn legacy_all_format_scale_combinations_preserve_bytes_and_names() {
    use crate::capture::CaptureFormat;
    use sha2::Digest;

    // Fixed output hashes from books::write_composited_page at commit 2e8686a2d,
    // using the fixture below (Cw90, Black matte, default bake stage, no RAW).
    const BASELINES: [(CaptureFormat, ExportScale, &str); 20] = [
        (
            CaptureFormat::Png,
            ExportScale::Full,
            "0d9092e4f6333a59f6aca900d1492de812ddccb360cec9db0571a472cc7ff397",
        ),
        (
            CaptureFormat::Png,
            ExportScale::Half,
            "7b52b7d0e2d822d0582fc0c23601e796bc159d976889ada3fa08f111bc84a843",
        ),
        (
            CaptureFormat::Png,
            ExportScale::Quarter,
            "df03ef8e47d656b558db5c46e929f765c6d899e465e132a5261099c99274b0c3",
        ),
        (
            CaptureFormat::Png,
            ExportScale::LongEdge(256),
            "356f2e05fac8c82d1c772b94c5027355e6403e54177ab2382e471741f6782740",
        ),
        (
            CaptureFormat::Png,
            ExportScale::LongEdge(4096),
            "0d9092e4f6333a59f6aca900d1492de812ddccb360cec9db0571a472cc7ff397",
        ),
        (
            CaptureFormat::Jpeg95,
            ExportScale::Full,
            "d14af6871a8898cffc9bb187bfb4dc79cab0dc298ae1286e8cda84cafa1de49c",
        ),
        (
            CaptureFormat::Jpeg95,
            ExportScale::Half,
            "897a523d9b6787f0fca7524fe8755352278897af23d32175226403cbeefc4f2a",
        ),
        (
            CaptureFormat::Jpeg95,
            ExportScale::Quarter,
            "945da0d93a746f904bcb93ab384e8870d1afcd11784a2e1d6941446db104d2d3",
        ),
        (
            CaptureFormat::Jpeg95,
            ExportScale::LongEdge(256),
            "f547daf714d3f42db8f4beb3456e1593e0cb915b224149a4028e2a1fc3517ab9",
        ),
        (
            CaptureFormat::Jpeg95,
            ExportScale::LongEdge(4096),
            "d14af6871a8898cffc9bb187bfb4dc79cab0dc298ae1286e8cda84cafa1de49c",
        ),
        (
            CaptureFormat::Jpeg85,
            ExportScale::Full,
            "662abe560d9cb6a979e080309196a1b0e177f22eb1929b439b1e4d102db85a24",
        ),
        (
            CaptureFormat::Jpeg85,
            ExportScale::Half,
            "42fe2554a65d08aaea42fc55dc86452f800ff3768ace8ad79f709e3402177a9b",
        ),
        (
            CaptureFormat::Jpeg85,
            ExportScale::Quarter,
            "116f3891b3a762a9e32910d9305f4da8fbe36a4efaee37a707061f39b0a2556a",
        ),
        (
            CaptureFormat::Jpeg85,
            ExportScale::LongEdge(256),
            "eae2b99d6361b91b08e3eb654ea17219fc1a2878d6824cc212e2e0ff23f0f901",
        ),
        (
            CaptureFormat::Jpeg85,
            ExportScale::LongEdge(4096),
            "662abe560d9cb6a979e080309196a1b0e177f22eb1929b439b1e4d102db85a24",
        ),
        (
            CaptureFormat::Jpeg75,
            ExportScale::Full,
            "c23d03f1674f4b1aa314f4a131e2b82b77788035c38fa7d9a01d852aeaabdc6f",
        ),
        (
            CaptureFormat::Jpeg75,
            ExportScale::Half,
            "0c4c5892c87c61a875dad97b6dd1ade8b345d3ecbe17b0c23355b5e09f5cb357",
        ),
        (
            CaptureFormat::Jpeg75,
            ExportScale::Quarter,
            "877f56d2fa9b795635a3fb83d31d8e1d9e120e3706f2ae9c81cb6bd2ed40d15a",
        ),
        (
            CaptureFormat::Jpeg75,
            ExportScale::LongEdge(256),
            "660bd1c78da43553671becbfd4bf2f95c6b8a599354d3b13e70a85282ffe7b16",
        ),
        (
            CaptureFormat::Jpeg75,
            ExportScale::LongEdge(4096),
            "c23d03f1674f4b1aa314f4a131e2b82b77788035c38fa7d9a01d852aeaabdc6f",
        ),
    ];
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    let image = image::RgbaImage::from_fn(513, 261, |x, y| {
        image::Rgba([
            (x * 7) as u8,
            (y * 11) as u8,
            (x + y) as u8,
            if x % 5 == 0 { 96 } else { 255 },
        ])
    });
    image.save(&source).unwrap();
    for (format, scale, expected_sha256) in BASELINES {
        let out = tempfile::tempdir_in(temp.path()).unwrap();
        let legacy = tempfile::tempdir_in(temp.path()).unwrap();
        let mut entries = Vec::new();
        for _ in 0..2 {
            let mut entry = file_item(&source, "source");
            entry.edits.format = format;
            entry.edits.rotation = crate::rotation_db::Rotation::Cw90;
            entries.push(entry);
        }
        // Also preserve byte-for-byte agreement with the current books writer.
        for (index, entry) in entries.iter().enumerate() {
            let name = if index == 0 {
                format!("source_source.{}", format.extension())
            } else {
                format!("source_source_1.{}", format.extension())
            };
            crate::books::write_composited_page(
                &entry.source,
                &entry.edits,
                &legacy.path().join(name),
                scale,
                None,
            )
            .unwrap();
        }
        let events = run(
            BatchExportOptions::from_legacy(
                out.path().to_owned(),
                "<dirname>_<filename>".into(),
                format,
                scale,
            ),
            entries,
        );
        let paths = completed_paths(&events);
        assert_eq!(paths.len(), 2, "{format:?} {scale:?}");
        for path in paths {
            let expected = legacy.path().join(path.file_name().unwrap());
            assert!(expected.exists(), "filename changed: {}", path.display());
            let reference_bytes = std::fs::read(expected).unwrap();
            let output_bytes = std::fs::read(&path).unwrap();
            assert_eq!(
                format!("{:x}", sha2::Sha256::digest(&output_bytes)),
                expected_sha256,
                "baseline 2e8686a2d: {format:?} {scale:?} {}",
                path.display()
            );
            assert_eq!(output_bytes, reference_bytes, "{format:?} {scale:?}");
        }
    }
}

#[test]
fn unique_target_path_avoids_existing_files_and_names_claimed_in_this_run() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("out.png"), b"x").unwrap();
    let mut claimed = OutputReservation::default();
    let Target::Write { path: first, .. } = claimed
        .reserve(temp.path(), "out", "png", OverwritePolicy::Rename)
        .unwrap()
    else {
        panic!("write");
    };
    let Target::Write { path: second, .. } = claimed
        .reserve(temp.path(), "out", "png", OverwritePolicy::Rename)
        .unwrap()
    else {
        panic!("write");
    };
    assert_eq!(first, temp.path().join("out_1.png"));
    assert_eq!(second, temp.path().join("out_2.png"));
}

#[test]
fn two_items_that_expand_to_the_same_name_both_get_written() {
    let temp = tempfile::tempdir().unwrap();
    let mut claimed = OutputReservation::default();
    let a = resolve_item_stem("<dirname>", &item("one", "same"), 1);
    let b = resolve_item_stem("<dirname>", &item("two", "same"), 2);
    let Target::Write { path: a, .. } = claimed
        .reserve(temp.path(), &a, "png", OverwritePolicy::Rename)
        .unwrap()
    else {
        panic!("write");
    };
    let Target::Write { path: b, .. } = claimed
        .reserve(temp.path(), &b, "png", OverwritePolicy::Rename)
        .unwrap()
    else {
        panic!("write");
    };
    assert_ne!(a, b);
}

#[test]
fn resize_modes_cover_orientations_and_one_upscale_rule() {
    for source in [[1200, 600], [600, 1200], [600, 600]] {
        for mode in [
            BatchResizeMode::None,
            BatchResizeMode::Percent(50),
            BatchResizeMode::Percent(200),
            BatchResizeMode::LongEdge(256),
            BatchResizeMode::ShortEdge(1024),
            BatchResizeMode::Width(256),
            BatchResizeMode::Height(1024),
            BatchResizeMode::Fit {
                width: 800,
                height: 700,
            },
        ] {
            let allow = BatchResize {
                mode,
                allow_upscale: true,
                ..Default::default()
            }
            .scaled_size(source);
            let disallow = BatchResize {
                mode,
                allow_upscale: false,
                ..Default::default()
            }
            .scaled_size(source);
            assert_eq!(
                disallow,
                if allow[0] > source[0] || allow[1] > source[1] {
                    source
                } else {
                    allow
                }
            );
            assert!(allow.iter().all(|v| *v > 0));
            if let BatchResizeMode::Fit { width, height } = mode {
                assert!(allow[0] <= width as usize && allow[1] <= height as usize);
            }
        }
    }
    assert_eq!(
        BatchResize {
            mode: BatchResizeMode::ShortEdge(256),
            ..Default::default()
        }
        .scaled_size([600, 1200]),
        [256, 512]
    );
    assert_eq!(
        BatchResize {
            mode: BatchResizeMode::Width(256),
            ..Default::default()
        }
        .scaled_size([1200, 600]),
        [256, 128]
    );
    assert_eq!(
        BatchResize {
            mode: BatchResizeMode::Height(256),
            ..Default::default()
        }
        .scaled_size([600, 1200]),
        [128, 256]
    );
}

#[test]
fn legacy_dimensions_match_for_odd_landscape_portrait_and_square() {
    for size in [[513, 261], [261, 513], [513, 513], [1, 1], [11, 3]] {
        for scale in [
            ExportScale::Full,
            ExportScale::Half,
            ExportScale::Quarter,
            ExportScale::LongEdge(256),
            ExportScale::LongEdge(16384),
        ] {
            let opts = BatchExportOptions::from_legacy(
                PathBuf::new(),
                String::new(),
                crate::capture::CaptureFormat::Png,
                scale,
            );
            assert_eq!(opts.resize.scaled_size(size), scale.scaled_size(size));
        }
    }
}

#[test]
fn same_format_uses_extension_table_and_independent_quality() {
    let mut format = BatchFormat {
        kind: BatchFormatKind::SameAsSource,
        jpeg_quality: 41,
        webp_quality: 73,
        ..Default::default()
    };
    for ext in ["jpg", "JPEG", "jfif"] {
        assert_eq!(format.resolve(ext), SrcFormat::Jpeg);
    }
    assert_eq!(format.resolve("PNG"), SrcFormat::Png);
    assert_eq!(format.resolve("WEBP"), SrcFormat::Webp);
    for ext in ["pdf", "gif", "bmp", "tiff", "avif", "jxl", "raw", "psd", ""] {
        assert_eq!(format.resolve(ext), SrcFormat::Jpeg);
    }
    format.same_fallback = SameFallback::Png;
    assert_eq!(format.resolve("pdf"), SrcFormat::Png);
    assert_eq!((format.jpeg_quality, format.webp_quality), (41, 73));
}

#[test]
fn template_ext_padding_datetime_and_unknown_tokens() {
    let date = ("20261125".into(), "123456".into());
    assert_eq!(
        expand_template(
            "<filename>_<ext>_<num>_<num:1>_<num:9>_<date>_<time>_<num:0>_<num:10>_<unknown>",
            "photo",
            "folder",
            "png",
            7,
            Some(&date)
        ),
        "photo_png_0007_7_000000007_20261125_123456_<num:0>_<num:10>_<unknown>"
    );
    assert_eq!(
        expand_template("<date>_<time>", "", "", "", 1, None),
        "<date>_<time>"
    );
    assert_eq!(
        expand_template("<filename>", "<num>", "", "", 1, None),
        "<num>"
    );
}

#[test]
fn filename_preview_trailing_ext_uses_output_format_once() {
    let path = Path::new("src/01_exif_ifd1.jpg");
    let mut source = file_item(path, &crate::capture::basename_for_path(path));
    source.dirname = "src".into();
    for (kind, expected) in [
        (BatchFormatKind::SameAsSource, "src_01_exif_ifd1_001.jpg"),
        (BatchFormatKind::Png, "src_01_exif_ifd1_001.png"),
    ] {
        let format = BatchFormat {
            kind,
            ..Default::default()
        };
        let name = format!(
            "{}.{}",
            preview_item_stem("<dirname>_<filename>_<num:3>.<ext>", &source, 1),
            format.resolve(&source.source_ext).extension()
        );
        assert_eq!(name, expected);
    }
}

#[test]
fn worker_trailing_ext_writes_single_output_extension() {
    let temp = tempfile::tempdir().unwrap();
    let source_dir = temp.path().join("src");
    std::fs::create_dir(&source_dir).unwrap();
    let path = source_dir.join("01_exif_ifd1.jpg");
    image::RgbImage::from_pixel(2, 2, image::Rgb([30, 60, 90]))
        .save(&path)
        .unwrap();
    let mut source = file_item(&path, &crate::capture::basename_for_path(&path));
    source.dirname = "src".into();
    let directory = temp.path().join("out");
    let mut options = options(&directory);
    options.template = "<dirname>_<filename>_<num:3>.<ext>".into();
    options.format.kind = BatchFormatKind::SameAsSource;
    let events = run(options, vec![source]);
    assert_eq!(
        completed_paths(&events),
        vec![directory.join("src_01_exif_ifd1_001.jpg")]
    );
    let names: Vec<_> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        names,
        vec![std::ffi::OsString::from("src_01_exif_ifd1_001.jpg")]
    );
    assert!(!directory.join("src_01_exif_ifd1_001.jpg.jpg").exists());
}

#[test]
fn template_only_strips_literal_trailing_dot_ext_before_expansion() {
    for (template, expected) in [
        ("<filename>.<ext>", "photo"),
        ("<filename>.<EXT>", "photo.<EXT>"),
        ("<filename>.<ext> ", "photo.jpg "),
        ("<filename>.jpg", "photo.jpg"),
    ] {
        assert_eq!(
            expand_template(template, "photo", "src", "jpg", 1, None),
            expected
        );
    }
    assert_eq!(
        expand_filename_template("<dirname>_<filename>_<num:3>.<ext>", "photo", "src", 1),
        "src_photo_001"
    );
    assert_eq!(
        expand_template("<filename>", "photo.<ext>", "src", "jpg", 1, None),
        "photo.<ext>"
    );
}

#[test]
fn filename_preview_nontrailing_ext_keeps_source_extension() {
    let source = file_item(Path::new("src/photo.jpg"), "photo");
    let format = BatchFormat {
        kind: BatchFormatKind::Png,
        ..Default::default()
    };
    assert_eq!(
        format!(
            "{}.{}",
            preview_item_stem("<filename>_<ext>", &source, 1),
            format.resolve(&source.source_ext).extension()
        ),
        "photo_jpg.png"
    );
}

#[test]
fn filename_preview_keeps_deferred_dates_without_source_io_or_marker_collisions() {
    let mut source = item("shot", "trip");
    source.source_ext = "jpg".into();
    assert_eq!(
        preview_item_stem("<filename>/<num:2>_<ext>_<date>_<time>", &source, 7),
        "shot_07_jpg_<date>_<time>"
    );
    source.filename = "__miv_export_deferred__date".into();
    assert_eq!(
        preview_item_stem("<filename>_<date>", &source, 1),
        "__miv_export_deferred__date_<date>"
    );
}

#[test]
fn item_source_locations_are_pure_and_archive_extension_is_entry_extension() {
    let zip = BatchExportItem::new(
        "z".into(),
        "archive".into(),
        Path::new(r"C:\images\archive.zip"),
        crate::books::CompositeSource::ZipEntry {
            zip_path: PathBuf::from(r"C:\images\archive.zip"),
            entry_name: "nested/page.JPEG".into(),
        },
        item("z", "").edits,
    );
    assert_eq!(zip.source_dir, PathBuf::from(r"C:\images"));
    assert_eq!(zip.source_ext, "jpeg");
    let pdf = BatchExportItem::new(
        "p".into(),
        "book".into(),
        Path::new(r"C:\images\book.pdf"),
        crate::books::CompositeSource::PdfPage {
            pdf_path: PathBuf::from(r"C:\images\book.pdf"),
            page_num: 0,
            password: None,
        },
        item("p", "").edits,
    );
    assert_eq!(pdf.source_dir, zip.source_dir);
    assert_eq!(pdf.source_ext, "pdf");
}

#[test]
fn batch_item_uses_visible_archive_location_and_keeps_decode_source_and_entry_extension() {
    let source = crate::books::CompositeSource::ZipEntry {
        zip_path: r"C:\cache\ab\hash\book.zip".into(),
        entry_name: "nested/page.JPEG".into(),
    };
    let original = Path::new(r"D:\library\book.rar");
    let entry = BatchExportItem::new(
        "book_page".into(),
        "library".into(),
        original,
        source,
        item("", "").edits,
    );
    assert_eq!(entry.source_dir, Path::new(r"D:\library"));
    assert_eq!(entry.source_ext, "jpeg");
    assert_eq!(
        source_path(&entry.source),
        Path::new(r"C:\cache\ab\hash\book.zip")
    );
    let destination = BatchDestination::SameAsSource {
        subfolder: String::new(),
    };
    assert_eq!(
        paths::output_directory(&destination, &entry, None),
        Path::new(r"D:\library")
    );
}

#[test]
fn batch_bookshelf_validation_checks_all_actual_worker_destinations_without_io() {
    let root = Path::new(r"C:\Books");
    for dir in [
        r"C:\Books",
        r"C:\Books\book",
        r"c:\books\book\output",
        r"C:\Books2\..\Books\new",
    ] {
        let destination = BatchDestination::Folder {
            path: dir.into(),
            keep_structure: false,
        };
        assert_eq!(
            batch_destination_error(&destination, &[item("page", "")], root),
            Some(BOOKSHELF_DESTINATION_ERROR)
        );
    }
    let mixed = [
        file_item(Path::new(r"C:\Pictures\outside.png"), "outside"),
        file_item(Path::new(r"C:\Books\book\0001.png"), "page"),
    ];
    for subfolder in ["", "export", "../outside"] {
        let destination = BatchDestination::SameAsSource {
            subfolder: subfolder.into(),
        };
        assert_eq!(
            batch_destination_error(&destination, &mixed, root),
            Some(BOOKSHELF_DESTINATION_ERROR)
        );
    }
    // The selected root is outside the bookshelf, but structure preservation
    // routes the second item into it. Reuse the worker's common ancestor.
    let structured = [
        file_item(Path::new(r"D:\source\Pictures\a.png"), "a"),
        file_item(Path::new(r"D:\source\Books\b.png"), "b"),
    ];
    let destination = BatchDestination::Folder {
        path: PathBuf::from(r"C:\"),
        keep_structure: true,
    };
    assert_eq!(
        batch_destination_error(&destination, &structured, root),
        Some(BOOKSHELF_DESTINATION_ERROR)
    );
    for dir in [r"C:\Pictures", r"C:\Books2", r"C:\Books\..\Pictures"] {
        for keep_structure in [false, true] {
            let destination = BatchDestination::Folder {
                path: dir.into(),
                keep_structure,
            };
            assert_eq!(batch_destination_error(&destination, &mixed, root), None);
        }
    }
}

#[test]
fn destination_structure_and_subfolder_are_normalized_without_io() {
    let first = file_item(Path::new(r"C:\Images\Trip\a.png"), "a");
    let second = file_item(Path::new(r"c:\images\Other\b.png"), "b");
    let items = vec![first, second];
    let base = paths::common_ancestor(&items).unwrap();
    assert_eq!(base, PathBuf::from(r"C:\Images"));
    let dest = BatchDestination::Folder {
        path: PathBuf::from(r"D:\out"),
        keep_structure: true,
    };
    assert_eq!(
        paths::output_directory(&dest, &items[0], Some(&base)),
        PathBuf::from(r"D:\out\Trip")
    );
    assert_eq!(
        paths::output_directory(
            &BatchDestination::SameAsSource {
                subfolder: "../out".into()
            },
            &items[0],
            None
        ),
        items[0].source_dir.join("_out")
    );
    assert_eq!(
        paths::output_directory(
            &BatchDestination::SameAsSource {
                subfolder: String::new()
            },
            &items[0],
            None
        ),
        items[0].source_dir
    );
    let a = file_item(Path::new(r"C:\one\a.png"), "a");
    let b = file_item(Path::new(r"D:\two\b.png"), "b");
    let items = vec![a, b];
    assert!(paths::common_ancestor(&items).is_none());
    assert_eq!(
        paths::output_directory(&dest, &items[0], None),
        PathBuf::from(r"D:\out\C\one")
    );
    let unc = file_item(Path::new(r"\\server\share\folder\a.png"), "a");
    assert_eq!(
        paths::output_directory(&dest, &unc, None),
        PathBuf::from(r"D:\out\server_share\folder")
    );
    let parent_path = file_item(Path::new(r"C:\..\..\folder\a.png"), "a");
    assert_eq!(
        paths::output_directory(&dest, &parent_path, Some(Path::new(r"C:\"))),
        PathBuf::from(r"D:\out\folder")
    );
}

#[test]
fn options_missing_fields_take_defaults_and_roundtrip() {
    let options: BatchExportOptions = serde_json::from_str("{}").unwrap();
    assert_eq!(options, BatchExportOptions::default());
    assert_eq!(
        serde_json::from_str::<BatchExportOptions>(&serde_json::to_string(&options).unwrap())
            .unwrap(),
        options
    );
}

#[test]
fn skip_existing_never_calls_decoder_and_duplicate_gets_number() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("same.png"), b"existing").unwrap();
    let mut opts = options(temp.path());
    opts.overwrite = OverwritePolicy::Skip;
    let (tx, rx) = mpsc::channel();
    let mut decoded = 0;
    run_batch_export_with_decoder(
        BatchExportPlan {
            options: opts,
            items: vec![item("same", ""), item("same", "")],
            raw: None,
        },
        Arc::new(AtomicBool::new(false)),
        tx,
        &mut |_, _, _, _| {
            decoded += 1;
            Ok((
                eframe::egui::ColorImage::new([1, 1], vec![eframe::egui::Color32::RED]),
                None,
            ))
        },
    );
    let events: Vec<_> = rx.into_iter().collect();
    assert_eq!(decoded, 1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ExportEvent::Skipped { .. }))
    );
    assert_eq!(
        completed_paths(&events),
        vec![temp.path().join("same_1.png")]
    );
    assert_eq!(
        std::fs::read(temp.path().join("same.png")).unwrap(),
        b"existing"
    );
}

#[test]
fn replace_supports_long_valid_filenames_for_new_and_existing_outputs() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 30, 40, 255]))
        .save(&source)
        .unwrap();
    let mut opts = options(temp.path());
    opts.overwrite = OverwritePolicy::Replace;
    opts.template = "a".repeat(241);
    let output = temp.path().join(format!("{}.png", opts.template));
    assert_eq!(output.file_name().unwrap().len(), 245);
    for existing in [false, true] {
        if existing {
            std::fs::write(&output, b"old").unwrap();
        }
        let events = run(opts.clone(), vec![file_item(&source, "source")]);
        assert_eq!(
            completed_paths(&events),
            vec![output.clone()],
            "existing={existing}, events={events:#?}"
        );
        assert_eq!(image::image_dimensions(&output).unwrap(), (2, 2));
        assert_eq!(
            image::open(&output).unwrap().to_rgba8(),
            image::open(&source).unwrap().to_rgba8()
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, ExportEvent::Failed(_)))
        );
    }
    assert!(std::fs::read_dir(temp.path()).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".miv-tmp-")
    }));
}

#[test]
#[cfg(windows)]
fn replace_supports_unprefixed_long_directory_for_new_and_existing_outputs() {
    use std::os::windows::ffi::OsStrExt;

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 30, 40, 255]))
        .save(&source)
        .unwrap();
    let mut directory = temp.path().to_owned();
    while directory.as_os_str().encode_wide().count() <= 280 {
        directory.push("batch-export-long-path-segment");
    }
    assert!(directory.is_absolute());
    assert!(!directory.to_string_lossy().starts_with(r"\\?\"));
    std::fs::create_dir_all(&directory).unwrap();

    // The pre-stage-A batch writer uses this std OpenOptions save path, without
    // tempfile's native MoveFileExW publication. It must still support this path.
    let reference = directory.join("books.png");
    let entry = file_item(&source, "source");
    crate::books::write_composited_page(
        &entry.source,
        &entry.edits,
        &reference,
        ExportScale::Full,
        None,
    )
    .unwrap();
    let reference_bytes = std::fs::read(&reference).unwrap();
    let mut opts = options(&directory);
    opts.overwrite = OverwritePolicy::Replace;
    opts.template = "output".into();
    let output = directory.join("output.png");
    for existing in [false, true] {
        if existing {
            std::fs::write(&output, b"old").unwrap();
        }
        let events = run(opts.clone(), vec![file_item(&source, "source")]);
        assert_eq!(
            completed_paths(&events),
            vec![output.clone()],
            "existing={existing}, events={events:#?}"
        );
        assert_eq!(std::fs::read(&output).unwrap(), reference_bytes);
    }
    assert!(std::fs::read_dir(&directory).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".miv-tmp-")
    }));
}

#[test]
fn replace_is_atomic_and_protects_input_with_case_or_dot_alias() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 30, 40, 255]))
        .save(&input)
        .unwrap();
    let original = std::fs::read(&input).unwrap();
    let mut opts = options(temp.path());
    opts.overwrite = OverwritePolicy::Replace;
    let events = run(opts.clone(), vec![file_item(&input, "SOURCE")]);
    assert!(
        events.iter().any(
            |e| matches!(e,ExportEvent::Failed(f) if f.message == "元ファイルは上書きしません")
        )
    );
    assert_eq!(std::fs::read(&input).unwrap(), original);
    opts.destination = BatchDestination::Folder {
        path: temp.path().join("."),
        keep_structure: false,
    };
    let events = run(opts.clone(), vec![file_item(&input, "source")]);
    assert!(completed_paths(&events).is_empty());
    std::fs::write(temp.path().join("output.png"), b"old").unwrap();
    opts.template = "output".into();
    let events = run(
        opts,
        vec![file_item(&input, "one"), file_item(&input, "two")],
    );
    assert_eq!(
        completed_paths(&events),
        vec![
            temp.path().join(".").join("output.png"),
            temp.path().join(".").join("output_1.png")
        ]
    );
    assert_eq!(
        image::image_dimensions(temp.path().join("output.png")).unwrap(),
        (2, 2)
    );
    assert!(
        std::fs::read_dir(temp.path()).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("miv-tmp"))
    );
}

#[test]
fn reservations_unify_directory_spelling_and_case_for_all_policies() {
    let temp = tempfile::tempdir().unwrap();
    for policy in [
        OverwritePolicy::Rename,
        OverwritePolicy::Skip,
        OverwritePolicy::Replace,
    ] {
        let mut reservation = OutputReservation::default();
        let Target::Write { path: first, .. } = reservation
            .reserve(temp.path(), "A", "png", policy)
            .unwrap()
        else {
            panic!()
        };
        std::fs::write(&first, b"first").unwrap();
        reservation.record_written(&first).unwrap();
        let Target::Write { path: second, .. } = reservation
            .reserve(&temp.path().join("."), "a", "png", policy)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(second.file_name().unwrap(), "a_1.png");
        assert_eq!(std::fs::read(&first).unwrap(), b"first");
        std::fs::remove_file(first).unwrap();
    }
}

#[test]
fn webp_oversize_fails_one_item_and_continues_without_panicking() {
    let temp = tempfile::tempdir().unwrap();
    let mut opts = options(temp.path());
    opts.format.kind = BatchFormatKind::Webp;
    let (tx, rx) = mpsc::channel();
    run_batch_export_with_decoder(
        BatchExportPlan {
            options: opts,
            items: vec![item("huge", ""), item("small", "")],
            raw: None,
        },
        Arc::new(AtomicBool::new(false)),
        tx,
        &mut |item, _, _, _| {
            let width = if item.filename == "huge" { 16384 } else { 1 };
            Ok((
                eframe::egui::ColorImage::new([width, 1], vec![eframe::egui::Color32::RED; width]),
                None,
            ))
        },
    );
    let events: Vec<_> = rx.into_iter().collect();
    assert!(events.iter().any(
        |e| matches!(e,ExportEvent::Failed(f) if f.label == "huge" && f.message.contains("16384×1"))
    ));
    assert_eq!(
        completed_paths(&events),
        vec![temp.path().join("small.webp")]
    );
    assert!(matches!(events.last(), Some(ExportEvent::AllDone)));
    assert!(!temp.path().join("huge.webp").exists());
    assert!(validate_dimensions(&SrcFormat::Jpeg, [65501, 1]).is_err());
    assert!(validate_dimensions(&SrcFormat::Jpeg, [65500, 1]).is_ok());
}

#[test]
fn cancellation_during_erase_uses_same_token_and_never_writes() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 30, 40, 255]))
        .save(&input)
        .unwrap();
    let mut entry = file_item(&input, "result");
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);
    let cancel = Arc::new(AtomicBool::new(false));
    let expected = Arc::clone(&cancel);
    entry.edits.erase = Some(crate::books::BookEraseSnapshot {
        mask: crate::books::BookMaskSnapshot {
            bitmap: vec![true; 4],
            shapes: Vec::new(),
            size: [2, 2],
        },
        run: Box::new(move |_, _, _, token| {
            assert!(Arc::ptr_eq(token, &expected));
            entered_tx.send(()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            assert!(token.load(Ordering::Relaxed));
            Err("cancelled injected erase".into())
        }),
    });
    let (tx, rx) = mpsc::channel();
    let plan = BatchExportPlan {
        options: options(temp.path()),
        items: vec![entry],
        raw: None,
    };
    let worker_cancel = Arc::clone(&cancel);
    let worker = std::thread::spawn(move || run_batch_export(plan, worker_cancel, tx));
    entered_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    cancel.store(true, Ordering::Relaxed);
    release_tx.send(()).unwrap();
    worker.join().unwrap();
    let events: Vec<_> = rx.into_iter().collect();
    assert!(matches!(events.last(), Some(ExportEvent::Cancelled)));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ExportEvent::Completed(_) | ExportEvent::Failed(_)))
    );
    assert!(!temp.path().join("result.png").exists());
}

#[test]
fn replace_same_size_output_advances_second_based_cache_stamp() {
    use std::time::{Duration, UNIX_EPOCH};

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    image::RgbaImage::from_pixel(64, 64, image::Rgba([96, 96, 96, 255]))
        .save(&source)
        .unwrap();
    let mut opts = options(temp.path());
    opts.overwrite = OverwritePolicy::Replace;
    opts.keep_file_time = true;
    let output = temp.path().join("result.png");
    let first = run(opts.clone(), vec![file_item(&source, "result")]);
    assert_eq!(completed_paths(&first), vec![output.clone()], "{first:#?}");
    let before_bytes = std::fs::read(&output).unwrap();
    let now = SystemTime::now();
    let current_second = now.duration_since(UNIX_EPOCH).unwrap().as_secs();
    let old_time = UNIX_EPOCH + Duration::from_secs(current_second) + Duration::from_millis(100);
    std::fs::File::options()
        .write(true)
        .open(&output)
        .unwrap()
        .set_modified(old_time)
        .unwrap();
    let before = crate::catalog::file_stamp(&std::fs::metadata(&output).unwrap());
    assert_eq!(before.0, current_second as i64);
    let mut edited = file_item(&source, "result");
    edited.edits.params.brightness = 25.0;
    let events = run(opts, vec![edited]);
    assert_eq!(
        completed_paths(&events),
        vec![output.clone()],
        "{events:#?}"
    );
    let after_bytes = std::fs::read(&output).unwrap();
    assert_ne!(before_bytes, after_bytes);
    assert_eq!(
        before_bytes.len(),
        after_bytes.len(),
        "reproduce equal encoded sizes"
    );
    let after = crate::catalog::file_stamp(&std::fs::metadata(&output).unwrap());
    assert_eq!(after.1, before.1);
    assert!(
        after.0 > before.0,
        "second-based stamp must advance: {before:?} -> {after:?}"
    );
}

#[test]
fn replacement_file_time_uses_next_second_or_later_write_time() {
    use std::time::{Duration, UNIX_EPOCH};

    let temp = tempfile::tempdir().unwrap();
    let output = temp.path().join("output.png");
    std::fs::write(&output, b"written output").unwrap();
    let base = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for (old_ms, written_ms, expected_ms) in [
        (100, 900, 1000),
        (900, 950, 1000),
        (0, 900, 1000),
        (100, 2345, 2345),
        (5100, 2345, 6000),
    ] {
        let previous = base + Duration::from_millis(old_ms);
        let written = base + Duration::from_millis(written_ms);
        set_replacement_file_time(&output, Some(previous), written).unwrap();
        assert_eq!(
            std::fs::metadata(&output).unwrap().modified().unwrap(),
            base + Duration::from_millis(expected_ms),
            "old={old_ms}ms written={written_ms}ms"
        );
    }
    // A pre-epoch old file is older than the actual write time too.
    set_replacement_file_time(&output, Some(UNIX_EPOCH - Duration::from_millis(100)), base)
        .unwrap();
    assert_eq!(
        std::fs::metadata(&output).unwrap().modified().unwrap(),
        base
    );
}

#[test]
fn replacement_file_time_leaves_new_output_unchanged() {
    use std::time::Duration;

    let temp = tempfile::tempdir().unwrap();
    let output = temp.path().join("output.png");
    std::fs::write(&output, b"new output").unwrap();
    let before = std::fs::metadata(&output).unwrap().modified().unwrap();
    // With no previous file, even a later sampled clock must not set the mtime.
    set_replacement_file_time(&output, None, before + Duration::from_secs(10)).unwrap();
    assert_eq!(
        std::fs::metadata(&output).unwrap().modified().unwrap(),
        before
    );
}

#[test]
fn file_time_follows_overwrite_policy_for_new_and_existing_outputs() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    let pixels = image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 30, 40, 255]));
    pixels.save(&source).unwrap();
    let source_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    let old_output_time = source_time - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(source_time)
        .unwrap();
    for (policy, existing) in [
        (OverwritePolicy::Rename, false),
        (OverwritePolicy::Rename, true),
        (OverwritePolicy::Skip, false),
        (OverwritePolicy::Replace, false),
        (OverwritePolicy::Replace, true),
    ] {
        for keep_file_time in [false, true] {
            let out = tempfile::tempdir_in(temp.path()).unwrap();
            let original_output = out.path().join("result.png");
            if existing {
                image::RgbaImage::from_pixel(2, 2, image::Rgba([180, 20, 20, 255]))
                    .save(&original_output)
                    .unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(&original_output)
                    .unwrap()
                    .set_modified(old_output_time)
                    .unwrap();
            }
            let mut opts = options(out.path());
            opts.overwrite = policy;
            opts.keep_file_time = keep_file_time;
            // Allow filesystem timestamp rounding; no sleeps or clock changes.
            let earliest = SystemTime::now() - std::time::Duration::from_secs(2);
            let events = run(opts, vec![file_item(&source, "result")]);
            let latest = SystemTime::now() + std::time::Duration::from_secs(2);
            let expected = if policy == OverwritePolicy::Rename && existing {
                out.path().join("result_1.png")
            } else {
                original_output.clone()
            };
            assert_eq!(
                completed_paths(&events),
                vec![expected.clone()],
                "{policy:?} keep={keep_file_time} existing={existing}: {events:#?}"
            );
            assert_eq!(image::open(&expected).unwrap().to_rgba8(), pixels);
            let modified = std::fs::metadata(&expected).unwrap().modified().unwrap();
            if policy != OverwritePolicy::Replace && keep_file_time {
                assert_eq!(modified, source_time, "{policy:?} existing={existing}");
            } else {
                assert_ne!(
                    modified, source_time,
                    "{policy:?} keep={keep_file_time} existing={existing}"
                );
                assert!(
                    modified >= earliest && modified <= latest,
                    "{policy:?} keep={keep_file_time} existing={existing}: {modified:?} outside {earliest:?}..={latest:?}"
                );
            }
            if policy == OverwritePolicy::Rename && existing {
                assert_eq!(
                    std::fs::metadata(original_output)
                        .unwrap()
                        .modified()
                        .unwrap(),
                    old_output_time
                );
            }
        }
    }
}

#[test]
fn file_time_uses_source_file_and_archive_time() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 30, 40, 255]))
        .save(&source)
        .unwrap();
    let timestamp = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(timestamp)
        .unwrap();
    let mut opts = options(temp.path());
    opts.keep_file_time = true;
    opts.template = "<filename>_<date>_<time>".into();
    let events = run(opts.clone(), vec![file_item(&source, "output")]);
    let output = completed_paths(&events).pop().unwrap();
    assert_eq!(
        std::fs::metadata(output).unwrap().modified().unwrap(),
        std::fs::metadata(&source).unwrap().modified().unwrap()
    );
    let archive = temp.path().join("archive.zip");
    std::fs::write(&archive, b"archive fixture handled by injected decoder").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&archive)
        .unwrap()
        .set_modified(timestamp)
        .unwrap();
    let entries = vec![
        BatchExportItem::new(
            "zip".into(),
            "archive".into(),
            &archive,
            crate::books::CompositeSource::ZipEntry {
                zip_path: archive.clone(),
                entry_name: "page.png".into(),
            },
            item("", "").edits,
        ),
        BatchExportItem::new(
            "pdf".into(),
            "archive".into(),
            &archive,
            crate::books::CompositeSource::PdfPage {
                pdf_path: archive.clone(),
                page_num: 0,
                password: None,
            },
            item("", "").edits,
        ),
    ];
    let (tx, rx) = mpsc::channel();
    run_batch_export_with_decoder(
        BatchExportPlan {
            options: opts,
            items: entries,
            raw: None,
        },
        Arc::new(AtomicBool::new(false)),
        tx,
        &mut |_, _, _, _| {
            Ok((
                eframe::egui::ColorImage::new([1, 1], vec![eframe::egui::Color32::RED]),
                None,
            ))
        },
    );
    let events: Vec<_> = rx.into_iter().collect();
    assert_eq!(completed_paths(&events).len(), 2);
    for output in completed_paths(&events) {
        assert_eq!(
            std::fs::metadata(output).unwrap().modified().unwrap(),
            timestamp
        );
    }
}

#[cfg(windows)]
#[test]
fn junction_alias_destinations_never_overwrite_or_skip_earlier_output() {
    use std::os::windows::process::CommandExt;
    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("real");
    let alias = temp.path().join("alias");
    std::fs::create_dir(&real).unwrap();
    let status = std::process::Command::new("cmd")
        .args(["/D", "/C", "mklink", "/J"])
        .arg(&alias)
        .arg(&real)
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "junction fixture: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    // Remove the link itself before TempDir recursively removes its target tree.
    struct Junction(PathBuf);
    impl Drop for Junction {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let _junction = Junction(alias.clone());
    for name in ["a.png", "b.png"] {
        image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 30, 40, 255]))
            .save(real.join(name))
            .unwrap();
    }
    for policy in [OverwritePolicy::Skip, OverwritePolicy::Replace] {
        let mut opts = options(&real);
        opts.overwrite = policy;
        opts.template = "fixed".into();
        let subfolder = format!("output-{policy:?}");
        opts.destination = BatchDestination::SameAsSource {
            subfolder: subfolder.clone(),
        };
        let events = run(
            opts,
            vec![
                file_item(&real.join("a.png"), "a"),
                file_item(&alias.join("b.png"), "b"),
            ],
        );
        assert_eq!(completed_paths(&events).len(), 2);
        assert!(real.join(&subfolder).join("fixed.png").exists());
        assert!(real.join(&subfolder).join("fixed_1.png").exists());
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, ExportEvent::Skipped { .. } | ExportEvent::Failed(_)))
        );
    }
    let mut opts = options(&alias);
    opts.overwrite = OverwritePolicy::Replace;
    opts.template = "a".into();
    let before = std::fs::read(real.join("a.png")).unwrap();
    let events = run(opts, vec![file_item(&real.join("a.png"), "a")]);
    assert!(
        events.iter().any(
            |e| matches!(e,ExportEvent::Failed(f) if f.message == "元ファイルは上書きしません")
        )
    );
    assert_eq!(std::fs::read(real.join("a.png")).unwrap(), before);
}

#[cfg(windows)]
#[test]
fn short_filename_alias_never_replaces_or_skips_this_runs_output() {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows::{Win32::Storage::FileSystem::GetShortPathNameW, core::PCWSTR};
    let temp = tempfile::tempdir().unwrap();
    for policy in [OverwritePolicy::Skip, OverwritePolicy::Replace] {
        let mut reservations = OutputReservation::default();
        let Target::Write { path: first, .. } = reservations
            .reserve(temp.path(), "Long Batch Export Filename", "png", policy)
            .unwrap()
        else {
            panic!()
        };
        std::fs::write(&first, b"first-output").unwrap();
        reservations.record_written(&first).unwrap();
        let wide: Vec<_> = first.as_os_str().encode_wide().chain(Some(0)).collect();
        let needed = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), None) };
        if needed == 0 {
            eprintln!("volume does not expose short names");
            return;
        }
        let mut short = vec![0; needed as usize];
        let len = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut short)) };
        assert!(len > 0 && len < needed);
        let short = PathBuf::from(std::ffi::OsString::from_wide(&short[..len as usize]));
        if short.file_name() == first.file_name() {
            eprintln!("8.3 creation disabled on fixture volume");
            return;
        }
        let stem = short.file_stem().unwrap().to_str().unwrap();
        let Target::Write { path: second, .. } = reservations
            .reserve(temp.path(), stem, "png", policy)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(second.file_stem().unwrap(), format!("{stem}_1").as_str());
        assert_eq!(std::fs::read(&first).unwrap(), b"first-output");
        std::fs::remove_file(first).unwrap();
    }
}

fn png_with_prompt(path: &Path) -> Vec<u8> {
    png_with_text(path, b"parameters\0batch-test-prompt")
}

fn png_with_text(path: &Path, payload: &[u8]) -> Vec<u8> {
    image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 30, 40, 255]))
        .save(path)
        .unwrap();
    let mut png = std::fs::read(path).unwrap();
    let mut chunk = (payload.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(b"tEXt");
    chunk.extend_from_slice(payload);
    // PNG CRC32, kept local so the test adds no dependency.
    let mut crc = !0u32;
    for byte in &chunk[4..] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320u32 & 0u32.wrapping_sub(crc & 1));
        }
    }
    chunk.extend_from_slice(&(!crc).to_be_bytes());
    png.splice(33..33, chunk);
    std::fs::write(path, &png).unwrap();
    png
}

#[test]
fn batch_export_failures_and_thumbnail_warnings_reach_normal_log() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "export_batch::tests::batch_export_normal_log_sink_child",
            "--ignored",
            "--nocapture",
        ])
        .env("MIV_BATCH_EXPORT_LOG_TEST_CHILD", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "isolated batch export log test failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "isolated helper invoked by batch_export_failures_and_thumbnail_warnings_reach_normal_log"]
fn batch_export_normal_log_sink_child() {
    assert_eq!(
        std::env::var("MIV_BATCH_EXPORT_LOG_TEST_CHILD").unwrap(),
        "1"
    );
    let temp = tempfile::tempdir().unwrap();
    assert!(
        crate::data_dir::DATA_DIR
            .set(temp.path().to_owned())
            .is_ok()
    );
    // Initialize the product facade filter and asynchronous writer in isolation.
    crate::logger::init();

    let source = temp.path().join("source.jpg");
    image::RgbImage::from_pixel(2, 2, image::Rgb([50, 60, 70]))
        .save(&source)
        .unwrap();
    let mut jpeg = std::fs::read(&source).unwrap();
    let xmp = b"http://ns.adobe.com/xap/1.0/\0<rdf xmlns:xmpGImg=\"http://ns.adobe.com/xap/1.0/g/img/\"/>";
    let mut app1 = vec![0xff, 0xe1];
    app1.extend_from_slice(&((xmp.len() + 2) as u16).to_be_bytes());
    app1.extend_from_slice(xmp);
    jpeg.splice(2..2, app1);
    std::fs::write(&source, jpeg).unwrap();

    let mut opts = options(&temp.path().join("out"));
    opts.format.kind = BatchFormatKind::SameAsSource;
    opts.keep_metadata = true;
    let pending = spawn_batch_export_worker(BatchExportRequest {
        ai_runtime_init: crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("unused"),
        options: opts,
        items: vec![
            file_item(&temp.path().join("missing.jpg"), "missing-source"),
            file_item(&source, "thumbnail"),
        ],
        raw: None,
        local_ai_activity: crate::app::LocalAiActivityLease::new(Arc::new(
            std::sync::atomic::AtomicUsize::new(0),
        )),
    })
    .unwrap();
    let mut events = Vec::new();
    loop {
        let event = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        let done = matches!(event, ExportEvent::AllDone);
        events.push(event);
        if done {
            break;
        }
    }
    let failure = events
        .iter()
        .find_map(|event| match event {
            ExportEvent::Failed(failure) if failure.label == "missing-source" => Some(failure),
            _ => None,
        })
        .expect("the missing source must fail");
    let warning_path = events
        .iter()
        .find_map(|event| match event {
            ExportEvent::ThumbnailNotice { label, path, kinds }
                if label == "thumbnail" && kinds.xmp =>
            {
                Some(path)
            }
            _ => None,
        })
        .expect("the copied JPEG XMP must produce a thumbnail warning");
    assert_eq!(completed_paths(&events), vec![warning_path.clone()]);

    // flush() only requests delivery; shutdown waits for the real writer to drain.
    assert!(crate::log_writer::shutdown_until(
        Instant::now() + std::time::Duration::from_secs(5)
    ));
    let text = std::fs::read_to_string(temp.path().join("logs/v2/mimageviewer.log")).unwrap();
    let failure_line =
        crate::safe_format!("batch export {}: {}", failure.label, failure.message).into_string();
    let warning_line = crate::safe_format!(
        "batch export thumbnail metadata: {}:",
        warning_path.display()
    )
    .into_string();
    assert!(
        text.lines().any(|line| line.contains(&failure_line)),
        "batch export failure did not reach normal log:\n{text}"
    );
    assert!(
        text.lines()
            .any(|line| line.contains(&warning_line) && line.contains("xmp=true")),
        "batch export thumbnail warning did not reach normal log:\n{text}"
    );
}

#[test]
fn thumbnail_notice_follows_completed_only_for_copied_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    png_with_text(
        &source,
        b"XML:com.adobe.xmp\0<rdf xmlns:xmpGImg=\"http://ns.adobe.com/xap/1.0/g/img/\"/>",
    );
    for (kind, keep, notice) in [
        (BatchFormatKind::Png, true, true),
        (BatchFormatKind::Png, false, false),
        (BatchFormatKind::Jpeg, true, false),
    ] {
        let out = tempfile::tempdir_in(temp.path()).unwrap();
        let mut opts = options(out.path());
        opts.format.kind = kind;
        opts.keep_metadata = keep;
        let events = run(opts, vec![file_item(&source, "result")]);
        assert_eq!(completed_paths(&events).len(), 1);
        let warning = events
            .iter()
            .position(|e| matches!(e,ExportEvent::ThumbnailNotice { kinds, .. } if kinds.xmp));
        assert_eq!(warning.is_some(), notice);
        if let Some(index) = warning {
            assert!(matches!(events[index - 1], ExportEvent::Completed(_)));
        }
    }
}

#[test]
fn worker_metadata_is_only_kept_for_matching_output_format() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    png_with_prompt(&source);
    for (kind, keep, expected) in [
        (BatchFormatKind::Png, true, true),
        (BatchFormatKind::Png, false, false),
        (BatchFormatKind::Jpeg, true, false),
        (BatchFormatKind::Webp, true, false),
    ] {
        let out = tempfile::tempdir_in(temp.path()).unwrap();
        let mut opts = options(out.path());
        opts.format.kind = kind;
        opts.keep_metadata = keep;
        let events = run(opts, vec![file_item(&source, "result")]);
        let path = completed_paths(&events).pop().unwrap();
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(
            bytes
                .windows(b"batch-test-prompt".len())
                .any(|v| v == b"batch-test-prompt"),
            expected
        );
    }
}

#[test]
fn zip_decode_returns_entry_bytes_for_metadata_without_second_entry_read() {
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    let png = png_with_prompt(&source);
    let archive = temp.path().join("archive.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    zip.start_file("nested/page.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&png).unwrap();
    zip.finish().unwrap();
    let entry = BatchExportItem::new(
        "zip-page".into(),
        "archive".into(),
        &archive,
        crate::books::CompositeSource::ZipEntry {
            zip_path: archive.clone(),
            entry_name: "nested/page.png".into(),
        },
        item("", "").edits,
    );
    let (_, retained) = crate::books::decode_composite_source_for_materialization_with_bytes(
        &entry.source,
        4096,
        Arc::new(AtomicBool::new(false)),
        None,
    )
    .unwrap();
    assert_eq!(retained.as_deref(), Some(png.as_slice()));
    let mut opts = options(temp.path());
    opts.keep_metadata = true;
    let events = run(opts, vec![entry]);
    let path = completed_paths(&events).pop().unwrap();
    let output = std::fs::read(path).unwrap();
    assert!(
        output
            .windows(b"batch-test-prompt".len())
            .any(|v| v == b"batch-test-prompt")
    );
}

fn item(filename: &str, dirname: &str) -> BatchExportItem {
    BatchExportItem {
        composition_check: None,
        source_dir: PathBuf::new(),
        source_ext: "png".into(),
        filename: filename.to_string(),
        dirname: dirname.to_string(),
        source: crate::books::CompositeSource::File {
            path: PathBuf::from("unused"),
        },
        edits: crate::books::BakedEditSnapshot {
            ai_colorize: None,
            params: crate::adjustment::AdjustParams::default(),
            rotation: crate::rotation_db::Rotation::None,
            conceal: None,
            erase: None,
            local_adjust: None,
            comic: None,
            comic_source_dims: None,
            export_crop: None,
            crop_legacy_writeback: None,
            format: crate::capture::CaptureFormat::Png,
            jpeg_matte: crate::capture::JpegMatte::Black,
            stage: crate::bake_stage::BakeStage::default(),
            creative_lut: None,
            ai: None,
        },
    }
}

#[test]
fn template_expands_every_placeholder() {
    let got = expand_filename_template("<dirname>/<filename>_<num>", "shot", "trip", 7);

    assert_eq!(got, "trip/shot_0007");
}

#[test]
fn template_keeps_unknown_placeholders_instead_of_dropping_them() {
    let got = expand_filename_template("<filename>_<unknown>", "shot", "trip", 1);

    assert_eq!(got, "shot_<unknown>");
}

#[test]
fn stem_replaces_path_separators_so_the_output_stays_in_the_chosen_folder() {
    let got = resolve_item_stem("<dirname>/<filename>", &item("shot", "trip"), 1);

    assert_eq!(got, "trip_shot");
}

#[test]
fn worker_qualifies_captured_selection_against_latest_hidden_and_preserves_visible_order() {
    use crate::book_composition::{
        BookComposition, BookCompositionService, CandidatePage, CompositionOutputCheck,
        CompositionPageRef, PageDomain, ReadingDirection,
    };
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("real.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([50, 60, 70, 255]))
        .save(&input)
        .unwrap();
    let (service, owner) =
        BookCompositionService::spawn_at(temp.path().join("data"), None).unwrap();
    let scope = crate::book_scope::BookScopeKey::document("C:/selected.pdf").unwrap();
    service
        .prepare(scope.clone(), PageDomain::Document)
        .recv()
        .unwrap()
        .status
        .unwrap();
    let mut items: Vec<_> = [2, 0, 1]
        .into_iter()
        .map(|page| {
            let mut item = item(&format!("page-{page}"), "book");
            item.source = crate::books::CompositeSource::File {
                path: input.clone(),
            };
            item.composition_check = Some(CompositionOutputCheck::new(
                service.clone(),
                CandidatePage {
                    identity: crate::book_resume_db::PageIdentity::Document {
                        container: "C:/selected.pdf".into(),
                        page_num: page,
                    },
                    physical_archive: None,
                    raw_tree: None,
                },
            ));
            item
        })
        .collect();
    // A hidden selection may be nonexistent; admission must precede decode.
    items[2].source = crate::books::CompositeSource::File {
        path: temp.path().join("hidden-must-not-decode.png"),
    };
    let mut record = BookComposition::new(
        ReadingDirection::Ltr,
        (0..3)
            .map(|page_num| CompositionPageRef::PdfPage { page_num })
            .collect(),
    );
    record
        .hidden_pages
        .push(CompositionPageRef::PdfPage { page_num: 1 });
    service
        .save(scope, PageDomain::Document, record)
        .recv()
        .unwrap()
        .status
        .unwrap();
    let output = temp.path().join("out");
    let (tx, rx) = mpsc::channel();
    run_batch_export(
        BatchExportPlan {
            options: BatchExportOptions::from_legacy(
                output.clone(),
                "<num>_<filename>".into(),
                crate::capture::CaptureFormat::Png,
                ExportScale::Full,
            ),
            items,
            raw: None,
        },
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    let events: Vec<_> = rx.into_iter().collect();
    let completed: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ExportEvent::Completed(result) => Some(result.label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(completed, vec!["page-2", "page-0"]);
    assert!(events.iter().any(|event| matches!(event, ExportEvent::Failed(failure) if failure.label == "page-1" && failure.message == crate::book_composition::COMPOSITION_OUTPUT_HIDDEN_NOTICE)));
    assert!(output.join("0001_page-2.png").exists());
    assert!(output.join("0002_page-0.png").exists());
    assert_eq!(std::fs::read_dir(output).unwrap().count(), 2);
    owner.shutdown_and_join();
}

#[test]
fn worker_reports_unreadable_composition_without_reading_source_or_writing_page() {
    use crate::book_composition::{
        BookCompositionService, CandidatePage, CompositionOutputCheck, PageDomain,
    };
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("book_composition.db"),
        b"preserve unreadable composition",
    )
    .unwrap();
    let (service, owner) = BookCompositionService::spawn_at(data.clone(), None).unwrap();
    service
        .prepare(
            crate::book_scope::BookScopeKey::document("C:/selected.pdf").unwrap(),
            PageDomain::Document,
        )
        .recv()
        .unwrap();
    let mut source = item("unreadable", "book");
    source.composition_check = Some(CompositionOutputCheck::new(
        service,
        CandidatePage {
            identity: crate::book_resume_db::PageIdentity::Document {
                container: "C:/selected.pdf".into(),
                page_num: 0,
            },
            physical_archive: None,
            raw_tree: None,
        },
    ));
    let output = temp.path().join("out");
    // Admission now precedes output-folder creation. Keep the original empty-folder
    // assertion by providing that folder as part of the fixture.
    std::fs::create_dir_all(&output).unwrap();
    let (tx, rx) = mpsc::channel();
    run_batch_export(
        BatchExportPlan {
            options: BatchExportOptions::from_legacy(
                output.clone(),
                "<filename>".into(),
                crate::capture::CaptureFormat::Png,
                ExportScale::Full,
            ),
            items: vec![source],
            raw: None,
        },
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    let events: Vec<_> = rx.into_iter().collect();
    assert!(events.iter().any(
        |event| matches!(event, ExportEvent::Failed(failure) if failure.label == "unreadable")
    ));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ExportEvent::Completed(_)))
    );
    assert_eq!(std::fs::read_dir(output).unwrap().count(), 0);
    owner.shutdown_and_join();
    assert_eq!(
        std::fs::read(data.join("book_composition.db")).unwrap(),
        b"preserve unreadable composition"
    );
}

#[test]
fn ai_idle_release_batch_job_survives_item_gaps_and_returns_on_all_terminals() {
    for terminal in ["success", "error", "cancel"] {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([12, 34, 56, 255]))
            .save(&source)
            .unwrap();
        let owner = crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("fake AI runner");
        let tracker = owner.trt_worker_lifecycle().ai_use_tracker();
        let mut items = Vec::new();
        for index in 0..3 {
            let mut item = file_item(&source, &format!("page{index}"));
            if index != 1 {
                item.edits.stage = crate::bake_stage::BakeStage::Ai;
                item.edits.params.upscale_model = Some("auto".into());
                let tracker = tracker.clone();
                item.edits.ai = Some(crate::books::BookAiSnapshot {
                    run: Box::new(move |image, cancel| {
                        // Simulate this page's inference independently of the job hold.
                        let _inference = tracker.begin();
                        assert_eq!(tracker.hold_count_for_test(), 1);
                        assert!(!tracker.consume_release_for_test());
                        tracker.request_early_release();
                        assert!(!tracker.consume_release_for_test());
                        if index == 2 && terminal == "error" {
                            return Err("fake inference failure".into());
                        }
                        if index == 2 && terminal == "cancel" {
                            cancel.store(true, Ordering::Release);
                        }
                        Ok(crate::books::BookAiResult {
                            image: image.clone(),
                            used_upscale: false,
                            info: Default::default(),
                        })
                    }),
                });
            }
            items.push(item);
        }
        let middle_checks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let middle_observed = middle_checks.clone();
        let gap_tracker = tracker.clone();
        let pending = spawn_batch_export_worker_with_runner(
            BatchExportRequest {
                ai_runtime_init: owner,
                options: options(&temp.path().join("out")),
                items,
                raw: None,
                local_ai_activity: crate::app::LocalAiActivityLease::new(Arc::new(
                    std::sync::atomic::AtomicUsize::new(0),
                )),
            },
            None,
            move |plan, cancel, tx| {
                run_batch_export_with_decoder(
                    plan,
                    cancel,
                    tx,
                    &mut |item, cancel, raw, keep_bytes| {
                        if item.filename == "page1" {
                            assert!(item.edits.ai.is_none());
                            assert_eq!(gap_tracker.active_count_for_test(), 0);
                            assert_eq!(gap_tracker.hold_count_for_test(), 1);
                            // This evaluates at last_end + five minutes, without waiting.
                            assert!(!gap_tracker.consume_release_for_test());
                            gap_tracker.request_early_release();
                            assert!(!gap_tracker.consume_release_for_test());
                            middle_observed.fetch_add(1, Ordering::Relaxed);
                        }
                        if keep_bytes {
                            crate::books::decode_composite_source_for_materialization_with_bytes(
                                &item.source,
                                4096,
                                cancel,
                                raw,
                            )
                        } else {
                            crate::books::decode_composite_source_for_materialization(
                                &item.source,
                                4096,
                                cancel,
                                raw,
                            )
                            .map(|image| (image, None))
                        }
                    },
                );
            },
        )
        .unwrap();
        let mut events = Vec::new();
        loop {
            match pending.rx.recv_timeout(std::time::Duration::from_secs(10)) {
                Ok(event) => events.push(event),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(error) => panic!("batch worker timed out: {error}"),
            }
        }
        // Receiver disconnection may precede the outer RAII scope's final Drop.
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while tracker.hold_count_for_test() != 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(tracker.hold_count_for_test(), 0);
        assert_eq!(tracker.active_count_for_test(), 0);
        assert_eq!(middle_checks.load(Ordering::Relaxed), 1);
        assert!(tracker.consume_release_for_test());
        assert!(events.iter().any(
            |event| matches!(event, ExportEvent::Completed(success) if success.label == "page1")
        ));
        let successes = events
            .iter()
            .filter(|event| matches!(event, ExportEvent::Completed(_)))
            .count();
        assert_eq!(successes, if terminal == "success" { 3 } else { 2 });
    }
}
