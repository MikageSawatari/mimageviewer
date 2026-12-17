//! A session owns one bounded result channel; AI preparation is strictly serial.
use super::ai::{AiFrameError, FlipbookAi};
pub(crate) use super::export_model::FrameExportMetadata;
use super::model::flipbook_frame_dims;
use crate::books::CompositeSource;
use crate::pdf_passwords::PdfPasswordSnapshot;
use crate::rotation_db::Rotation;
use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, SyncSender},
};
use std::time::Instant;

pub(crate) const FLIPBOOK_RESULT_CAPACITY: usize = 8;
pub(crate) const FLIPBOOK_MAX_WORKERS: usize = 4;

#[derive(Clone)]
pub(crate) struct FlipbookFrameSpec {
    pub(crate) source: CompositeSource,
    pub(crate) export: FrameExportMetadata,
    pub(crate) rotation: Rotation,
    pub(crate) display_name: String,
    pub(crate) grid_position: Option<(usize, u64)>,
}

pub(crate) struct PrepareOptions {
    pub(crate) ai: Option<FlipbookAi>,
    pub(crate) start_index: usize,
    pub(crate) surface: [u32; 2],
    pub(crate) texel_budget: usize,
    pub(crate) raw: Option<crate::raw::RawDecodeContext>,
    pub(crate) pdf_passwords: PdfPasswordSnapshot,
}

pub(crate) enum Event {
    FrameReady {
        index: usize,
        image: egui::ColorImage,
        source_size: [u32; 2],
    },
    FrameFailed {
        index: usize,
        message: String,
    },
    AiFailed {
        message: String,
    },
}

pub(crate) struct Connection {
    pub(crate) rx: Receiver<Event>,
    pub(crate) cancel: Arc<AtomicBool>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        // Dropping the receiver also releases a worker blocked in bounded send.
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn spawn(
    specs: Arc<[FlipbookFrameSpec]>,
    options: PrepareOptions,
    ctx: egui::Context,
) -> Result<Connection, String> {
    let (events, rx) = mpsc::sync_channel(FLIPBOOK_RESULT_CAPACITY);
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    std::thread::Builder::new()
        .name("flipbook".into())
        .spawn(move || {
            if worker_cancel.load(Ordering::Relaxed) && options.ai.is_none() {
                return;
            }
            // DPAPI runs here, once per distinct selected PDF, before page fan-out.
            // A cancelled AI request still passes through run_ai's common perf
            // terminal boundary, without decoding credentials or source pixels.
            let passwords = if worker_cancel.load(Ordering::Relaxed) {
                HashMap::new()
            } else {
                options.pdf_passwords.resolve()
            };
            let count = specs.len();
            if let Some(ai) = options.ai {
                run_ai(
                    &specs,
                    options.start_index,
                    &worker_cancel,
                    &events,
                    ai,
                    |spec, cancel, ai| {
                        materialize_ai(
                            spec,
                            &passwords,
                            options.surface,
                            options.texel_budget,
                            count,
                            options.raw.as_ref(),
                            cancel,
                            ai,
                        )
                    },
                    &root_waker(ctx),
                );
                return;
            }
            let load = Arc::new(move |spec: &FlipbookFrameSpec, cancel: &Arc<AtomicBool>| {
                materialize(
                    spec,
                    &passwords,
                    options.surface,
                    options.texel_budget,
                    count,
                    options.raw.as_ref(),
                    cancel,
                )
            });
            let workers = std::thread::available_parallelism()
                .map_or(1, |value| value.get())
                .min(FLIPBOOK_MAX_WORKERS)
                .min(count.max(1));
            run_pool_from(
                specs,
                workers,
                options.start_index,
                worker_cancel,
                events,
                load,
                root_waker(ctx),
            );
        })
        .map_err(|error| format!("パラパラ再生の準備を開始できません: {error}"))?;
    Ok(Connection { rx, cancel })
}

struct DecodedFrame {
    image: egui::ColorImage,
    source_size: [u32; 2],
}

type Loader =
    dyn Fn(&FlipbookFrameSpec, &Arc<AtomicBool>) -> Result<DecodedFrame, String> + Send + Sync;
type Wake = dyn Fn() + Send + Sync;

fn root_waker(ctx: egui::Context) -> Arc<Wake> {
    Arc::new(move || ctx.request_repaint_of(egui::ViewportId::ROOT))
}

#[cfg(test)]
fn run_pool(
    specs: Arc<[FlipbookFrameSpec]>,
    workers: usize,
    cancel: Arc<AtomicBool>,
    events: SyncSender<Event>,
    load: Arc<Loader>,
    wake: Arc<Wake>,
) {
    run_pool_from(specs, workers, 0, cancel, events, load, wake);
}

fn run_pool_from(
    specs: Arc<[FlipbookFrameSpec]>,
    workers: usize,
    start_index: usize,
    cancel: Arc<AtomicBool>,
    events: SyncSender<Event>,
    load: Arc<Loader>,
    wake: Arc<Wake>,
) {
    let next = Arc::new(AtomicUsize::new(0));
    // The coordinating flipbook thread performs the same work as its children.
    // A rare child-spawn failure only reduces concurrency; all indices remain
    // available through the same atomic queue.
    for _ in 1..workers {
        let (specs, cancel, events, load, wake, next) = (
            specs.clone(),
            cancel.clone(),
            events.clone(),
            load.clone(),
            wake.clone(),
            next.clone(),
        );
        if let Err(error) = std::thread::Builder::new()
            .name("flipbook-decode".into())
            .spawn(move || run_worker(&specs, start_index, &next, &cancel, &events, &load, &wake))
        {
            crate::logger::log(format!("flipbook: decode thread unavailable: {error}"));
        }
    }
    run_worker(&specs, start_index, &next, &cancel, &events, &load, &wake);
}

fn run_worker(
    specs: &[FlipbookFrameSpec],
    start_index: usize,
    next: &AtomicUsize,
    cancel: &Arc<AtomicBool>,
    events: &SyncSender<Event>,
    load: &Arc<Loader>,
    wake: &Arc<Wake>,
) {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let ordinal = next.fetch_add(1, Ordering::Relaxed);
        if ordinal >= specs.len() {
            return;
        }
        let index = circular_index(start_index, ordinal, specs.len());
        let spec = &specs[index];
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let start = Instant::now();
        let result = load(spec, cancel);
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let (event, source, output) = match result {
            Ok(DecodedFrame { image, source_size }) => {
                let size = image.resolution();
                (
                    Event::FrameReady {
                        index,
                        image,
                        source_size,
                    },
                    Some(source_size),
                    Some(size),
                )
            }
            Err(message) => {
                crate::logger::log(format!("flipbook: frame {index} failed: {message}"));
                (Event::FrameFailed { index, message }, None, None)
            }
        };
        crate::perf::event(
            "flipbook",
            "decode",
            None,
            0,
            &[
                ("index", index.into()),
                ("ms", (start.elapsed().as_secs_f64() * 1000.0).into()),
                ("success", output.is_some().into()),
                ("source", serde_json::json!(source)),
                ("output", serde_json::json!(output)),
            ],
        );
        if events.send(event).is_err() {
            return;
        }
        wake();
    }
}

fn circular_index(start: usize, ordinal: usize, count: usize) -> usize {
    let start = start % count;
    if ordinal >= count - start {
        ordinal - (count - start)
    } else {
        start + ordinal
    }
}

struct AiDecodedFrame {
    frame: DecodedFrame,
    used_upscale: bool,
}

/// No child threads: only one source, inference workspace and resize are live.
/// Owning `ai` keeps Remote's activity lease through the final bounded send.
fn run_ai(
    specs: &[FlipbookFrameSpec],
    start_index: usize,
    cancel: &Arc<AtomicBool>,
    events: &SyncSender<Event>,
    ai: FlipbookAi,
    load: impl Fn(
        &FlipbookFrameSpec,
        &Arc<AtomicBool>,
        &FlipbookAi,
    ) -> Result<AiDecodedFrame, AiFrameError>,
    wake: &Arc<Wake>,
) {
    let started = Instant::now();
    let mut upscaled = 0usize;
    let mut unchanged = 0usize;
    let mut outcome = "completed";
    for ordinal in 0..specs.len() {
        if cancel.load(Ordering::Relaxed) {
            outcome = "cancelled";
            break;
        }
        let index = circular_index(start_index, ordinal, specs.len());
        let result = load(&specs[index], cancel, &ai);
        if cancel.load(Ordering::Relaxed) {
            outcome = "cancelled";
            break;
        }
        let mut terminal = false;
        let event = match result {
            Ok(AiDecodedFrame {
                frame,
                used_upscale,
            }) => {
                if used_upscale {
                    upscaled += 1;
                } else {
                    unchanged += 1;
                }
                Event::FrameReady {
                    index,
                    image: frame.image,
                    source_size: frame.source_size,
                }
            }
            Err(AiFrameError::Decode(message)) => {
                crate::logger::log(format!("flipbook: frame {index} failed: {message}"));
                outcome = "failed";
                Event::FrameFailed { index, message }
            }
            Err(AiFrameError::Ai(message)) => {
                crate::logger::log(format!("flipbook: AI preparation failed: {message}"));
                outcome = "failed";
                terminal = true;
                Event::AiFailed { message }
            }
        };
        if events.send(event).is_err() {
            outcome = "cancelled";
            break;
        }
        wake();
        if terminal {
            break;
        }
    }
    crate::perf::event(
        "flipbook",
        "ai_prepare",
        None,
        0,
        &[
            ("frames", specs.len().into()),
            ("upscaled", upscaled.into()),
            ("unchanged", unchanged.into()),
            ("ms", (started.elapsed().as_secs_f64() * 1000.0).into()),
            ("result", outcome.into()),
        ],
    );
}

fn materialize_ai(
    spec: &FlipbookFrameSpec,
    passwords: &HashMap<String, Option<String>>,
    surface: [u32; 2],
    texel_budget: usize,
    count: usize,
    raw: Option<&crate::raw::RawDecodeContext>,
    cancel: &Arc<AtomicBool>,
    ai: &FlipbookAi,
) -> Result<AiDecodedFrame, AiFrameError> {
    let loaded = super::ai::load_rotated_frame(
        spec,
        passwords,
        surface[0].max(surface[1]),
        raw,
        cancel,
        ai,
        |src| flipbook_frame_dims(src, spec.rotation, surface, count, texel_budget),
    )?;
    let LoadedFrame { rgba, source_size } = loaded.frame;
    Ok(AiDecodedFrame {
        frame: DecodedFrame {
            image: egui::ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            ),
            source_size,
        },
        used_upscale: loaded.used_upscale,
    })
}

fn materialize(
    spec: &FlipbookFrameSpec,
    passwords: &HashMap<String, Option<String>>,
    surface: [u32; 2],
    texel_budget: usize,
    count: usize,
    raw: Option<&crate::raw::RawDecodeContext>,
    cancel: &Arc<AtomicBool>,
) -> Result<DecodedFrame, String> {
    let LoadedFrame { rgba, source_size } = load_rotated_frame(
        spec,
        passwords,
        surface[0].max(surface[1]),
        raw,
        cancel,
        |src| flipbook_frame_dims(src, spec.rotation, surface, count, texel_budget),
    )?;
    Ok(DecodedFrame {
        image: egui::ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        ),
        source_size,
    })
}

pub(crate) struct LoadedFrame {
    pub(crate) rgba: image::RgbaImage,
    /// Decoded source dimensions before sizing/rotation (AI output for AI jobs).
    pub(crate) source_size: [u32; 2],
}

/// Loads the common source and saved rotation for playback and export.
/// Playback sizes before rotation to preserve its existing sampling exactly;
/// export supplies identity sizing and fits the rotated frame to its canvas.
pub(crate) fn load_rotated_frame(
    spec: &FlipbookFrameSpec,
    passwords: &HashMap<String, Option<String>>,
    long_edge_hint: u32,
    raw: Option<&crate::raw::RawDecodeContext>,
    cancel: &Arc<AtomicBool>,
    size_before_rotation: impl FnOnce([u32; 2]) -> [u32; 2],
) -> Result<LoadedFrame, String> {
    let image = decode_frame_image(spec, passwords, long_edge_hint, raw, cancel)?;
    finish_frame_image(image, spec.rotation, cancel, size_before_rotation)
}

pub(crate) fn decode_frame_image(
    spec: &FlipbookFrameSpec,
    passwords: &HashMap<String, Option<String>>,
    long_edge_hint: u32,
    raw: Option<&crate::raw::RawDecodeContext>,
    cancel: &Arc<AtomicBool>,
) -> Result<egui::ColorImage, String> {
    let mut source = spec.source.clone();
    if let CompositeSource::PdfPage {
        pdf_path, password, ..
    } = &mut source
    {
        *password = passwords
            .get(&crate::path_key::normalize(pdf_path))
            .cloned()
            .flatten();
    }
    let image = crate::books::decode_composite_source_for_materialization_with_priority(
        &source,
        long_edge_hint.min(4096).max(1),
        cancel.clone(),
        raw,
        crate::pdf_loader::JobPriority::HighNormal,
    )?;
    if cancel.load(Ordering::Relaxed) {
        return Err("キャンセルしました".into());
    }
    Ok(image)
}

pub(crate) fn finish_frame_image(
    image: egui::ColorImage,
    rotation: Rotation,
    cancel: &Arc<AtomicBool>,
    size_before_rotation: impl FnOnce([u32; 2]) -> [u32; 2],
) -> Result<LoadedFrame, String> {
    let src = [image.resolution()[0] as u32, image.resolution()[1] as u32];
    let dims = size_before_rotation(src);
    let rgba = image::RgbaImage::from_raw(
        src[0],
        src[1],
        crate::save_with_metadata::color_image_to_rgba(&image),
    )
    .ok_or("画像の寸法が無効です")?;
    drop(image);
    let rgba = if dims != src {
        crate::fast_resize::resize_rgba8_exact(
            &rgba,
            dims[0],
            dims[1],
            crate::fast_resize::Quality::Lanczos3,
        )
    } else {
        rgba
    };
    if cancel.load(Ordering::Relaxed) {
        return Err("キャンセルしました".into());
    }
    let rgba = match rotation {
        Rotation::None => rgba,
        Rotation::Cw90 => image::imageops::rotate90(&rgba),
        Rotation::Cw180 => image::imageops::rotate180(&rgba),
        Rotation::Cw270 => image::imageops::rotate270(&rgba),
    };
    Ok(LoadedFrame {
        rgba,
        source_size: src,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    fn specs(n: usize) -> Arc<[FlipbookFrameSpec]> {
        (0..n)
            .map(|index| FlipbookFrameSpec {
                export: FrameExportMetadata::new(
                    &CompositeSource::File {
                        path: format!("{index}.png").into(),
                    },
                    format!("{index}.png").into(),
                    index.to_string(),
                    String::new(),
                ),
                source: CompositeSource::File {
                    path: format!("{index}.png").into(),
                },
                rotation: Rotation::None,
                display_name: index.to_string(),
                grid_position: Some((index, 1)),
            })
            .collect::<Vec<_>>()
            .into()
    }

    fn image() -> DecodedFrame {
        DecodedFrame {
            image: egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]),
            source_size: [1, 1],
        }
    }

    fn ai_file_specs(n: usize) -> (tempfile::TempDir, Arc<[FlipbookFrameSpec]>) {
        let temp = tempfile::tempdir().unwrap();
        let specs = (0..n)
            .map(|index| {
                let path = temp.path().join(format!("{index}.png"));
                image::RgbaImage::from_pixel(6, 4, image::Rgba([index as u8, 0, 0, 255]))
                    .save(&path)
                    .unwrap();
                FlipbookFrameSpec {
                    export: FrameExportMetadata::new(
                        &CompositeSource::File { path: path.clone() },
                        path.clone(),
                        index.to_string(),
                        String::new(),
                    ),
                    source: CompositeSource::File { path },
                    rotation: if index == 2 {
                        Rotation::Cw90
                    } else {
                        Rotation::None
                    },
                    display_name: index.to_string(),
                    grid_position: None,
                }
            })
            .collect::<Vec<_>>()
            .into();
        (temp, specs)
    }

    fn ai_options(ai: FlipbookAi, start_index: usize) -> PrepareOptions {
        PrepareOptions {
            ai: Some(ai),
            start_index,
            surface: [8, 8],
            texel_budget: 128,
            raw: None,
            pdf_passwords: Default::default(),
        }
    }

    fn fake_ai(
        activity: Arc<AtomicUsize>,
        run: impl Fn(&egui::ColorImage, &Arc<AtomicBool>) -> Result<crate::books::BookAiResult, String>
        + Send
        + 'static,
    ) -> FlipbookAi {
        FlipbookAi::with_runner_for_test(
            crate::ai::upscale::AiProcessSizeLimit::square(2048),
            crate::books::BookAiSnapshot { run: Box::new(run) },
            crate::LocalAiActivityLease::new(activity),
        )
    }

    #[test]
    fn flipbook_worker_ai_serial_circular_order_and_output_source_size() {
        let (_temp, specs) = ai_file_specs(4);
        let activity = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observed = calls.clone();
        let lease = activity.clone();
        let ai = fake_ai(activity.clone(), move |image, _| {
            assert_eq!(lease.load(Ordering::Acquire), 1);
            // AI sees the original source before display sizing or rotation.
            assert_eq!(image.resolution(), [6, 4]);
            let index = image.pixels()[0].r();
            observed
                .lock()
                .unwrap()
                .push((index, std::thread::current().id()));
            let used_upscale = index != 1;
            Ok(crate::books::BookAiResult {
                image: if used_upscale {
                    egui::ColorImage::filled([24, 16], egui::Color32::RED)
                } else {
                    image.clone()
                },
                used_upscale,
                info: Default::default(),
            })
        });
        let connection = spawn(specs.clone(), ai_options(ai, 2), egui::Context::default()).unwrap();
        let mut indices = Vec::new();
        loop {
            match connection.rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Event::FrameReady {
                    index,
                    image,
                    source_size,
                }) => {
                    indices.push(index);
                    let expected_source = if index == 1 { [6, 4] } else { [24, 16] };
                    assert_eq!(source_size, expected_source);
                    let dims =
                        flipbook_frame_dims(expected_source, specs[index].rotation, [8, 8], 4, 128);
                    let expected = if index == 2 { [dims[1], dims[0]] } else { dims };
                    assert_eq!(image.resolution(), expected.map(|v| v as usize));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                _ => panic!("unexpected result"),
            }
        }
        assert_eq!(indices, [2, 3, 0, 1]);
        let calls = calls.lock().unwrap();
        assert_eq!(
            calls.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
            [2, 3, 0, 1]
        );
        assert!(calls.iter().all(|(_, thread)| *thread == calls[0].1));
        assert_ne!(calls[0].1, std::thread::current().id());
        assert_eq!(activity.load(Ordering::Acquire), 0);
    }

    #[test]
    fn flipbook_worker_ai_decode_failure_is_per_frame_but_ai_failure_is_terminal() {
        let (_temp, specs) = ai_file_specs(3);
        let CompositeSource::File { path } = &specs[0].source else {
            unreachable!()
        };
        std::fs::remove_file(path).unwrap();
        let activity = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let ai = fake_ai(activity.clone(), move |_, _| {
            observed.fetch_add(1, Ordering::Relaxed);
            Err("fake inference failed".into())
        });
        let connection = spawn(specs, ai_options(ai, 0), egui::Context::default()).unwrap();
        assert!(matches!(
            connection.rx.recv_timeout(Duration::from_secs(5)),
            Ok(Event::FrameFailed { index: 0, .. })
        ));
        assert!(
            matches!(connection.rx.recv_timeout(Duration::from_secs(5)), Ok(Event::AiFailed { message }) if message == "fake inference failed")
        );
        assert!(matches!(
            connection.rx.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(activity.load(Ordering::Acquire), 0);
    }

    #[test]
    fn flipbook_worker_ai_cancel_suppresses_result_and_holds_activity_until_exit() {
        let (_temp, specs) = ai_file_specs(3);
        let activity = Arc::new(AtomicUsize::new(0));
        let (entered, entry) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let released = Mutex::new(released);
        let lease = activity.clone();
        let ai = fake_ai(activity.clone(), move |image, cancel| {
            assert_eq!(lease.load(Ordering::Acquire), 1);
            entered.send(()).unwrap();
            released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            assert!(cancel.load(Ordering::Acquire));
            assert_eq!(lease.load(Ordering::Acquire), 1);
            Ok(crate::books::BookAiResult {
                image: image.clone(),
                used_upscale: false,
                info: Default::default(),
            })
        });
        let connection = spawn(specs, ai_options(ai, 1), egui::Context::default()).unwrap();
        entry.recv_timeout(Duration::from_secs(5)).unwrap();
        connection.cancel.store(true, Ordering::Release);
        assert_eq!(activity.load(Ordering::Acquire), 1);
        release.send(()).unwrap();
        assert!(matches!(
            connection.rx.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(activity.load(Ordering::Acquire), 0);
        assert!(entry.try_recv().is_err());
    }

    #[test]
    fn flipbook_worker_ai_drop_releases_a_bounded_send_and_lease() {
        let (_temp, specs) = ai_file_specs(20);
        let activity = Arc::new(AtomicUsize::new(0));
        let (loaded, loads) = mpsc::channel();
        let ai = fake_ai(activity.clone(), move |image, _| {
            loaded.send(()).unwrap();
            Ok(crate::books::BookAiResult {
                image: image.clone(),
                used_upscale: false,
                info: Default::default(),
            })
        });
        let (events, rx) = mpsc::sync_channel(FLIPBOOK_RESULT_CAPACITY);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let handle = std::thread::spawn(move || {
            run_ai(
                &specs,
                0,
                &worker_cancel,
                &events,
                ai,
                |spec, cancel, ai| {
                    materialize_ai(
                        spec,
                        &HashMap::new(),
                        [8, 8],
                        128,
                        specs.len(),
                        None,
                        cancel,
                        ai,
                    )
                },
                &(Arc::new(|| {}) as Arc<Wake>),
            );
        });
        let connection = Connection { rx, cancel };
        for _ in 0..FLIPBOOK_RESULT_CAPACITY + 1 {
            loads.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert!(matches!(
            loads.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        assert_eq!(activity.load(Ordering::Acquire), 1);
        let cancel = connection.cancel.clone();
        drop(connection);
        assert!(cancel.load(Ordering::Acquire));
        handle.join().unwrap();
        assert_eq!(activity.load(Ordering::Acquire), 0);
        assert!(loads.iter().next().is_none());
    }

    #[test]
    fn flipbook_worker_results_request_root_repaint_without_input() {
        let ctx = egui::Context::default();
        for _ in 0..4 {
            ctx.run_ui(Default::default(), |_| {})
                .drop_without_applying_deltas();
        }
        let (wakes, observed) = mpsc::channel();
        ctx.set_request_repaint_callback(move |info| {
            wakes.send(info.viewport_id).unwrap();
        });
        let (events, rx) = mpsc::sync_channel(FLIPBOOK_RESULT_CAPACITY);
        run_pool(
            specs(2),
            1,
            Arc::new(AtomicBool::new(false)),
            events,
            Arc::new(|_, _| Ok(image())),
            root_waker(ctx),
        );
        assert_eq!(rx.iter().count(), 2);
        let wake = observed.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(wake, egui::ViewportId::ROOT);
        assert!(
            observed
                .try_iter()
                .all(|viewport| viewport == egui::ViewportId::ROOT)
        );
    }

    #[test]
    fn flipbook_worker_pdf_materialization_submits_high_normal_priority() {
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        crate::books::with_materialization_pdf_renderer_for_test(
            move |priority| {
                assert_eq!(priority, crate::pdf_loader::JobPriority::HighNormal);
                observed.fetch_add(1, Ordering::Relaxed);
                Ok(egui::ColorImage::new([2, 1], vec![egui::Color32::WHITE; 2]))
            },
            || {
                let spec = FlipbookFrameSpec {
                    export: FrameExportMetadata {
                        visible_source_path: "missing-flipbook-priority-fixture.pdf".into(),
                        filename: "fixture p1".into(),
                        dirname: String::new(),
                        source_ext: "pdf".into(),
                    },
                    source: CompositeSource::PdfPage {
                        pdf_path: "missing-flipbook-priority-fixture.pdf".into(),
                        page_num: 0,
                        password: None,
                    },
                    rotation: Rotation::Cw90,
                    display_name: "fixture p1".into(),
                    grid_position: None,
                };
                let decoded = materialize(
                    &spec,
                    &HashMap::new(),
                    [10, 10],
                    100,
                    2,
                    None,
                    &Arc::new(AtomicBool::new(false)),
                )
                .unwrap();
                assert_eq!(decoded.source_size, [2, 1]);
                assert_eq!(decoded.image.resolution(), [1, 2]);
            },
        );
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn flipbook_worker_shared_loader_preserves_playback_pixels_and_source_size() {
        let original = egui::ColorImage::new(
            [13, 7],
            (0..91)
                .map(|pixel| {
                    egui::Color32::from_rgba_unmultiplied(
                        (pixel * 17) as u8,
                        (pixel * 31) as u8,
                        (pixel * 7) as u8,
                        80 + (pixel % 176) as u8,
                    )
                })
                .collect(),
        );
        let expected_source = image::RgbaImage::from_raw(
            13,
            7,
            crate::save_with_metadata::color_image_to_rgba(&original),
        )
        .unwrap();
        crate::books::with_materialization_pdf_renderer_for_test(
            move |priority| {
                assert_eq!(priority, crate::pdf_loader::JobPriority::HighNormal);
                Ok(original.clone())
            },
            || {
                for rotation in [
                    Rotation::None,
                    Rotation::Cw90,
                    Rotation::Cw180,
                    Rotation::Cw270,
                ] {
                    let spec = FlipbookFrameSpec {
                        export: FrameExportMetadata {
                            visible_source_path: "missing-flipbook-shared-loader.pdf".into(),
                            filename: "fixture p1".into(),
                            dirname: String::new(),
                            source_ext: "pdf".into(),
                        },
                        source: CompositeSource::PdfPage {
                            pdf_path: "missing-flipbook-shared-loader.pdf".into(),
                            page_num: 0,
                            password: None,
                        },
                        rotation,
                        display_name: "fixture p1".into(),
                        grid_position: None,
                    };
                    let cancel = Arc::new(AtomicBool::new(false));
                    let source_rotated = match rotation {
                        Rotation::None => expected_source.clone(),
                        Rotation::Cw90 => image::imageops::rotate90(&expected_source),
                        Rotation::Cw180 => image::imageops::rotate180(&expected_source),
                        Rotation::Cw270 => image::imageops::rotate270(&expected_source),
                    };
                    let loaded =
                        load_rotated_frame(&spec, &HashMap::new(), 1280, None, &cancel, |src| src)
                            .unwrap();
                    assert_eq!(loaded.source_size, [13, 7]);
                    assert_eq!(loaded.rgba, source_rotated);

                    // This is the original playback pipeline: budget sizing,
                    // Lanczos3 sampling, then rotation (never the reverse).
                    let dims = flipbook_frame_dims([13, 7], rotation, [9, 5], 3, 60);
                    let resized = crate::fast_resize::resize_rgba8_exact(
                        &expected_source,
                        dims[0],
                        dims[1],
                        crate::fast_resize::Quality::Lanczos3,
                    );
                    let expected = match rotation {
                        Rotation::None => resized,
                        Rotation::Cw90 => image::imageops::rotate90(&resized),
                        Rotation::Cw180 => image::imageops::rotate180(&resized),
                        Rotation::Cw270 => image::imageops::rotate270(&resized),
                    };
                    let decoded =
                        materialize(&spec, &HashMap::new(), [9, 5], 60, 3, None, &cancel).unwrap();
                    assert_eq!(decoded.source_size, [13, 7]);
                    assert_eq!(
                        decoded.image,
                        egui::ColorImage::from_rgba_unmultiplied(
                            [expected.width() as usize, expected.height() as usize],
                            expected.as_raw(),
                        )
                    );
                }
            },
        );
    }

    #[test]
    fn flipbook_worker_ready_event_keeps_original_unrotated_dimensions() {
        let (events, rx) = mpsc::sync_channel(FLIPBOOK_RESULT_CAPACITY);
        run_pool(
            specs(1),
            1,
            Arc::new(AtomicBool::new(false)),
            events,
            Arc::new(|_, _| {
                Ok(DecodedFrame {
                    image: egui::ColorImage::new([2, 3], vec![egui::Color32::WHITE; 6]),
                    source_size: [30, 20],
                })
            }),
            Arc::new(|| {}),
        );
        let Event::FrameReady {
            index,
            image,
            source_size,
        } = rx.recv().unwrap()
        else {
            panic!("ready")
        };
        assert_eq!(index, 0);
        assert_eq!(image.resolution(), [2, 3]);
        assert_eq!(source_size, [30, 20]);
    }

    #[test]
    fn flipbook_worker_cancel_stops_before_next_frame_and_drop_cancels() {
        let (events, rx) = mpsc::sync_channel(8);
        let cancel = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        run_pool(
            specs(10),
            1,
            cancel.clone(),
            events,
            Arc::new(move |_, cancel| {
                count.fetch_add(1, Ordering::Relaxed);
                cancel.store(true, Ordering::Relaxed);
                Ok(image())
            }),
            Arc::new(|| {}),
        );
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert!(rx.try_recv().is_err());
        cancel.store(false, Ordering::Relaxed);
        drop(Connection {
            rx,
            cancel: cancel.clone(),
        });
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn flipbook_worker_out_of_order_results_keep_index_and_wake() {
        let (events, rx) = mpsc::sync_channel(8);
        let cancel = Arc::new(AtomicBool::new(false));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (wakes, awakened) = mpsc::channel();
        let loader_gate = gate.clone();
        let handle = std::thread::spawn(move || {
            run_pool(
                specs(3),
                2,
                cancel,
                events,
                Arc::new(move |spec, _| {
                    if spec.display_name == "0" {
                        let (lock, changed) = &*loader_gate;
                        let mut ready = lock.lock().unwrap();
                        while !*ready {
                            ready = changed.wait(ready).unwrap();
                        }
                    }
                    if spec.display_name == "2" {
                        Err("broken".into())
                    } else {
                        Ok(image())
                    }
                }),
                Arc::new(move || {
                    wakes.send(()).unwrap();
                }),
            )
        });
        let Event::FrameReady { index, .. } = rx.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("ready")
        };
        assert_eq!(index, 1);
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        let mut ready = vec![false; 3];
        ready[index] = true;
        let mut failed = Vec::new();
        for event in rx.iter() {
            match event {
                Event::FrameReady { index, .. } => ready[index] = true,
                Event::FrameFailed { index, message } => {
                    assert_eq!(message, "broken");
                    failed.push(index);
                }
                Event::AiFailed { message } => panic!("unexpected AI failure: {message}"),
            }
        }
        handle.join().unwrap();
        assert_eq!(ready, [true, true, false]);
        assert_eq!(failed, [2]);
        assert_eq!(awakened.iter().count(), 3);
    }

    #[test]
    fn flipbook_worker_bounded_channel_limits_decoded_images() {
        let workers = 4;
        let (events, rx) = mpsc::sync_channel(FLIPBOOK_RESULT_CAPACITY);
        let cancel = Arc::new(AtomicBool::new(false));
        let (loaded, notifications) = mpsc::channel();
        let worker_cancel = cancel.clone();
        let handle = std::thread::spawn(move || {
            run_pool(
                specs(100),
                workers,
                worker_cancel,
                events,
                Arc::new(move |_, _| {
                    loaded.send(()).unwrap();
                    Ok(image())
                }),
                Arc::new(|| {}),
            )
        });
        for _ in 0..FLIPBOOK_RESULT_CAPACITY + workers {
            notifications.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert!(matches!(
            notifications.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        cancel.store(true, Ordering::Relaxed);
        drop(rx);
        handle.join().unwrap();
    }
}
