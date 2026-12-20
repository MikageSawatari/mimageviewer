use super::*;
use image::AnimationDecoder;

#[test]
fn depth_export_typed_job_preserves_progress_result_and_failure_on_one_channel() {
    #[derive(Debug, PartialEq, Eq)]
    struct Published {
        frames: u32,
        recipe: String,
    }
    for outcome in 0..3 {
        let mut process = DepthExportProcessOwner::default();
        let job = process
            .client()
            .spawn_typed(
                egui::Context::default(),
                egui::ViewportId::ROOT,
                move |_, progress| {
                    progress(0, 2);
                    progress(1, 2);
                    progress(2, 2);
                    match outcome {
                        0 => Ok(Published {
                            frames: 2,
                            recipe: "typed-result".into(),
                        }),
                        1 => Err(ExportFailure::Cancelled),
                        _ => Err(ExportFailure::Failed("typed-failure".into())),
                    }
                },
            )
            .unwrap();
        for expected in 0..=2 {
            assert!(
                matches!(job.rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
                DepthExportEvent::Progress { completed, total: 2 } if completed == expected)
            );
        }
        let terminal = job
            .rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        match (outcome, terminal) {
            (0, DepthExportEvent::Finished(Ok(published))) => assert_eq!(
                published,
                Published {
                    frames: 2,
                    recipe: "typed-result".into()
                }
            ),
            (1, DepthExportEvent::Cancelled) => {}
            (2, DepthExportEvent::Finished(Err(error))) => assert_eq!(error, "typed-failure"),
            _ => panic!("wrong terminal result for outcome {outcome}"),
        }
        process.shutdown_and_join();
        assert!(matches!(
            job.rx.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }
}

#[test]
fn depth_export_typed_job_uses_process_cancel_and_join_owner() {
    let mut process = DepthExportProcessOwner::default();
    let workers = process.client();
    let held = Arc::new(());
    let guard = held.clone();
    let (started, ready) = mpsc::channel();
    let job = workers
        .spawn_typed::<Vec<u32>>(
            egui::Context::default(),
            egui::ViewportId::ROOT,
            move |cancel, _| {
                let _guard = guard;
                started.send(()).unwrap();
                while !cancel.load(Ordering::Relaxed) {
                    std::thread::park_timeout(std::time::Duration::from_millis(1));
                }
                Err(ExportFailure::Cancelled)
            },
        )
        .unwrap();
    ready
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert_eq!(Arc::strong_count(&held), 2);
    workers.retire();
    assert!(job.cancel.load(Ordering::Relaxed));
    process.shutdown_and_join();
    assert_eq!(
        Arc::strong_count(&held),
        1,
        "outer owner joins the typed job too"
    );
    assert!(matches!(job.rx.try_recv(), Ok(DepthExportEvent::Cancelled)));
    assert!(
        workers
            .spawn_typed::<Vec<u32>>(egui::Context::default(), egui::ViewportId::ROOT, |_, _| Ok(
                vec![]
            ),)
            .is_err()
    );
}

fn options(format: DepthExportFormat) -> DepthExportOptions {
    DepthExportOptions {
        format,
        long_edge: 720,
        motion: MotionKind::Circle,
        loops: 2,
    }
}
fn frame(size: [u32; 2], index: u32) -> Result<Vec<u8>, String> {
    Ok((0..size[0] * size[1])
        .flat_map(|p| [((p + index) % 256) as u8, 128, 64, 255])
        .collect())
}

#[test]
fn depth_export_finished_reports_published_file_size_or_omits_unavailable_metadata() {
    let dir = tempfile::tempdir().unwrap();
    for remove_after_publish in [false, true] {
        let output = dir.path().join("published.gif");
        std::fs::write(&output, b"old").unwrap();
        let destination = output.clone();
        let mut process = DepthExportProcessOwner::default();
        let job = process
            .client()
            .spawn(
                egui::Context::default(),
                egui::ViewportId::ROOT,
                output.clone(),
                move |cancel, _| {
                    let partial = PartialOutput::new(&destination)?;
                    std::fs::write(partial.path(), b"completed export").unwrap();
                    partial.commit(&destination, true, cancel)?;
                    if remove_after_publish {
                        // Simulate a file disappearing before the worker's metadata lookup.
                        std::fs::remove_file(&destination).unwrap();
                    }
                    Ok(())
                },
            )
            .unwrap();
        let DepthExportEvent::Finished(Ok(summary)) = job
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
        else {
            panic!("expected successful completion even when metadata is unavailable")
        };
        assert_eq!(summary.output, output);
        assert!(!summary.skipped);
        assert_eq!(
            summary.bytes,
            if remove_after_publish { None } else { Some(16) }
        );
        process.shutdown_and_join();
    }
}

#[test]
fn depth_export_publishing_summary_uses_actual_path_and_omits_skipped_size() {
    for skipped in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("chosen_1.gif");
        std::fs::write(&output, b"completed export").unwrap();
        let actual = output.clone();
        let mut process = DepthExportProcessOwner::default();
        let job = process
            .client()
            .spawn_publishing(
                egui::Context::default(),
                egui::ViewportId::ROOT,
                move |_, _| Ok((actual, skipped)),
            )
            .unwrap();
        let DepthExportEvent::Finished(Ok(summary)) = job
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
        else {
            panic!("expected successful publication outcome")
        };
        assert_eq!(summary.output, output);
        assert_eq!(summary.skipped, skipped);
        assert_eq!(summary.bytes, if skipped { None } else { Some(16) });
        process.shutdown_and_join();
    }
}

#[test]
fn depth_export_animation_roundtrip_counts_delays_cycle_dimensions_and_loop() {
    let dir = tempfile::tempdir().unwrap();
    for format in [DepthExportFormat::Gif, DepthExportFormat::Apng] {
        for period in [1., 3., 3.7, 10.] {
            let options = options(format);
            let output = dir.path().join(format!("{period}.{}", format.extension()));
            let cancel = AtomicBool::new(false);
            encode_frames(
                &output,
                &options,
                period,
                [32, 18],
                &cancel,
                |i, _| frame([32, 18], i),
                |_, _| {},
            )
            .unwrap();
            let expected = options.cycle_frames(period);
            if format == DepthExportFormat::Gif {
                let bytes = std::fs::read(&output).unwrap();
                assert!(bytes.windows(11).any(|b| b == b"NETSCAPE2.0"));
                let start = bytes.windows(11).position(|b| b == b"NETSCAPE2.0").unwrap() + 11;
                assert_eq!(&bytes[start..start + 5], &[3, 1, 0, 0, 0]);
                let frames = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(
                    std::fs::File::open(&output).unwrap(),
                ))
                .unwrap()
                .into_frames()
                .collect_frames()
                .unwrap();
                assert_eq!(frames.len(), expected as usize);
                let mut ms = 0;
                for (index, f) in frames.iter().enumerate() {
                    assert_eq!(f.buffer().dimensions(), (32, 18));
                    let (numer, denom) = f.delay().numer_denom_ms();
                    assert_eq!(denom, 1);
                    assert_eq!(
                        numer,
                        u32::from(delay_ticks(index as u32, expected, period, 100)) * 10
                    );
                    assert!([60, 70].contains(&numer));
                    ms += numer;
                }
                assert_eq!(ms, (period * 100.).round() as u32 * 10);
            } else {
                let mut reader = png::Decoder::new(std::io::BufReader::new(
                    std::fs::File::open(&output).unwrap(),
                ))
                .read_info()
                .unwrap();
                let control = reader.info().animation_control.unwrap();
                assert_eq!(control.num_frames, expected);
                assert_eq!(control.num_plays, 0);
                let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
                let mut ms = 0;
                for index in 0..expected {
                    let info = reader.next_frame(&mut pixels).unwrap();
                    assert_eq!((info.width, info.height), (32, 18));
                    let control = reader.info().frame_control.unwrap();
                    assert_eq!(control.delay_den, 1000);
                    assert_eq!(
                        control.delay_num,
                        delay_ticks(index, expected, period, 1000)
                    );
                    ms += u32::from(control.delay_num);
                }
                assert_eq!(ms, (period * 1000.).round() as u32);
            }
        }
    }
}

#[test]
fn depth_export_cancel_removes_each_partial_and_preserves_destination() {
    let dir = tempfile::tempdir().unwrap();
    for format in [
        DepthExportFormat::Gif,
        DepthExportFormat::Apng,
        DepthExportFormat::Mp4,
    ] {
        let output = dir.path().join(format!("cancel.{}", format.extension()));
        std::fs::write(&output, b"existing file").unwrap();
        let cancel = AtomicBool::new(false);
        let result = encode_frames(
            &output,
            &options(format),
            1.,
            [32, 18],
            &cancel,
            |i, _| {
                if i == 2 {
                    cancel.store(true, Ordering::Relaxed);
                }
                frame([32, 18], i)
            },
            |_, _| {},
        );
        assert!(
            matches!(result, Err(ExportFailure::Cancelled)),
            "{format:?}: {result:?}"
        );
        assert_eq!(std::fs::read(&output).unwrap(), b"existing file");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        std::fs::remove_file(output).unwrap();
    }
}

#[test]
fn depth_export_dimensions_rotate_crop_and_round_mp4_even() {
    let uv = egui::Rect::from_min_max(egui::pos2(0.25, 0.), egui::pos2(0.75, 1.));
    let mut opt = options(DepthExportFormat::Gif);
    assert_eq!(opt.dimensions([1920, 1080], uv, 0), [640, 720]);
    assert_eq!(opt.dimensions([1920, 1080], uv, 1), [720, 640]);
    assert_eq!(
        opt.dimensions(
            [63, 47],
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            0
        ),
        [63, 47]
    );
    opt.format = DepthExportFormat::Mp4;
    assert_eq!(
        opt.dimensions(
            [63, 47],
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            0
        ),
        [62, 46]
    );
}

#[test]
fn depth_export_job_drop_cancels_and_cleans_each_format_without_ui_wait() {
    let dir = tempfile::tempdir().unwrap();
    let mut process = DepthExportProcessOwner::default();
    let workers = process.client();
    for format in [
        DepthExportFormat::Gif,
        DepthExportFormat::Apng,
        DepthExportFormat::Mp4,
    ] {
        let output = dir.path().join(format!("drop.{}", format.extension()));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let path = output.clone();
        let job = workers
            .spawn(
                egui::Context::default(),
                egui::ViewportId::ROOT,
                output.clone(),
                move |cancel, progress| {
                    let result = encode_frames(
                        &path,
                        &options(format),
                        1.,
                        [32, 18],
                        cancel,
                        |index, _| {
                            if index == 1 {
                                entered_tx.send(()).unwrap();
                                resume_rx.recv().unwrap();
                            }
                            frame([32, 18], index)
                        },
                        progress,
                    );
                    finished_tx
                        .send(matches!(result, Err(ExportFailure::Cancelled)))
                        .unwrap();
                    result
                },
            )
            .unwrap();
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        drop(job);
        resume_tx.send(()).unwrap();
        assert!(
            finished_rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
        );
        assert!(!output.exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    process.shutdown_and_join();
}

#[test]
fn depth_export_process_exit_reaps_partial_files_after_on_exit_and_app_drop() {
    for app_drop in [false, true] {
        for format in [
            DepthExportFormat::Gif,
            DepthExportFormat::Apng,
            DepthExportFormat::Mp4,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let output = dir.path().join(format!("exit.{}", format.extension()));
            std::fs::write(&output, b"existing destination").unwrap();
            let mut process = DepthExportProcessOwner::default();
            let workers = process.client();
            let mut app = Some(crate::app::setup_app_for_test());
            app.as_mut().unwrap().depth_export_workers = Some(workers.clone());
            let (entered_tx, entered_rx) = mpsc::channel();
            let (resume_tx, resume_rx) = mpsc::channel();
            let finished = Arc::new(AtomicBool::new(false));
            let worker_finished = finished.clone();
            let path = output.clone();
            let job = workers
                .spawn(
                    egui::Context::default(),
                    egui::ViewportId::ROOT,
                    output.clone(),
                    move |cancel, progress| {
                        let result = encode_frames(
                            &path,
                            &options(format),
                            1.,
                            [32, 18],
                            cancel,
                            |index, _| {
                                if index == 1 {
                                    entered_tx.send(()).unwrap();
                                    resume_rx.recv().unwrap();
                                }
                                frame([32, 18], index)
                            },
                            progress,
                        );
                        worker_finished.store(true, Ordering::Release);
                        result
                    },
                )
                .unwrap();
            entered_rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap();
            assert_eq!(
                std::fs::read_dir(dir.path()).unwrap().count(),
                2,
                "the test must reach a real partial file before exit"
            );
            let cancel = job.cancel.clone();
            if app_drop {
                // Discarded UI receivers must not discard the process's join authority.
                drop(job);
                drop(app.take());
            } else {
                eframe::App::on_exit(&mut **app.as_mut().unwrap());
                assert!(
                    cancel.load(Ordering::Relaxed),
                    "on_exit must signal the live worker"
                );
                drop(job);
            }
            assert!(cancel.load(Ordering::Relaxed));
            assert!(
                !finished.load(Ordering::Acquire),
                "the UI teardown must not wait for the worker"
            );
            assert!(
                workers
                    .spawn(
                        egui::Context::default(),
                        egui::ViewportId::ROOT,
                        output.clone(),
                        |_, _| panic!("retired admission started a new worker")
                    )
                    .is_err()
            );
            resume_tx.send(()).unwrap();
            // The actual post-run cleanup function is the completion barrier;
            // unlike the old Drop test, no completion receiver is waited here.
            process.shutdown_and_join();
            assert!(finished.load(Ordering::Acquire));
            assert_eq!(std::fs::read(&output).unwrap(), b"existing destination");
            assert_eq!(
                std::fs::read_dir(dir.path()).unwrap().count(),
                1,
                "all temporary files must be gone when process cleanup returns"
            );
        }
    }
}

#[test]
fn depth_export_process_shutdown_linearizes_with_spawn_and_closes_surviving_clients() {
    let mut process = DepthExportProcessOwner::default();
    let workers = process.client();
    let starter = workers.clone();
    let start = Arc::new(std::sync::Barrier::new(2));
    let worker_start = start.clone();
    let finished = Arc::new(AtomicBool::new(false));
    let worker_finished = finished.clone();
    let producer = std::thread::spawn(move || {
        worker_start.wait();
        starter.spawn(
            egui::Context::default(),
            egui::ViewportId::ROOT,
            PathBuf::from("not-written.gif"),
            move |_, _| {
                worker_finished.store(true, Ordering::Release);
                Ok(())
            },
        )
    });
    start.wait();
    // No on_exit: renderer failure uses this same fallback boundary.
    process.shutdown_and_join();
    match producer.join().unwrap() {
        Ok(job) => {
            assert!(job.cancel.load(Ordering::Relaxed));
            assert!(
                finished.load(Ordering::Acquire),
                "registered worker must be joined"
            );
        }
        Err(_) => assert!(!finished.load(Ordering::Acquire)),
    }
    process.shutdown_and_join();
    assert!(
        workers
            .spawn(
                egui::Context::default(),
                egui::ViewportId::ROOT,
                PathBuf::from("not-written.gif"),
                |_, _| panic!("late client started after process cleanup")
            )
            .is_err()
    );
}

#[test]
fn depth_export_outer_owner_drop_closes_admission_without_on_exit() {
    let process = DepthExportProcessOwner::default();
    let workers = process.client();
    drop(process);
    assert!(
        workers
            .spawn(
                egui::Context::default(),
                egui::ViewportId::ROOT,
                PathBuf::from("not-written.gif"),
                |_, _| panic!("client outlived process admission")
            )
            .is_err()
    );
}

#[test]
fn depth_export_mp4_roundtrip_has_even_size_two_cycles_and_cfr_timestamps() {
    use ffmpeg_the_third as ffmpeg;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("cycles.mp4");
    let options = options(DepthExportFormat::Mp4);
    let size = options.dimensions(
        [65, 49],
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        0,
    );
    assert_eq!(size, [64, 48]);
    encode_frames(
        &output,
        &options,
        1.,
        size,
        &AtomicBool::new(false),
        |index, cycle| {
            assert_eq!(cycle, 30);
            frame(size, index % cycle)
        },
        |_, _| {},
    )
    .unwrap();
    let mut input = ffmpeg::format::input(&output).unwrap();
    assert_eq!(input.streams().len(), 1);
    let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
    assert_eq!(stream.avg_frame_rate(), ffmpeg::Rational(30, 1));
    let time_base = f64::from(stream.time_base());
    let mut decoder = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
        .unwrap()
        .decoder()
        .video()
        .unwrap();
    assert_eq!((decoder.width(), decoder.height()), (64, 48));
    let index = stream.index();
    let mut timestamps = Vec::new();
    let mut drain = |decoder: &mut ffmpeg::decoder::Video| {
        let mut frame = ffmpeg::util::frame::video::Video::empty();
        while decoder.receive_frame(&mut frame).is_ok() {
            timestamps.push(frame.timestamp().unwrap());
        }
    };
    for packet in input.packets() {
        let (stream, packet) = packet.unwrap();
        if stream.index() == index {
            decoder.send_packet(&packet).unwrap();
            drain(&mut decoder);
        }
    }
    decoder.send_eof().unwrap();
    drain(&mut decoder);
    assert_eq!(timestamps.len(), 60);
    for (index, pts) in timestamps.into_iter().enumerate() {
        assert!((pts as f64 * time_base - index as f64 / 30.).abs() < 0.0001);
    }
    assert!((input.duration() as f64 / 1_000_000. - 2.).abs() < 0.01);
}
