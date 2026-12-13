//! §1.951/§1.952: single-process, single-runtime model measurements.
use super::{SYNTHETIC_SEED, Synthetic};
use mimageviewer::ai::runtime::footprint_bench::{self as hooks, RegistrationRoute};
use mimageviewer::ai::runtime::{AiRuntime, ModelLease};
use mimageviewer::ai::{AiBackend, ModelKind, tagger, upscale};
use mimageviewer::gpu_info::query_current_process_gpu_process_memory_bytes;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::AtomicBool, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const HELP: &str = "bench_ai --footprint --target NAME [--target NAME ...] --data-dir DIR
  --target NAME             ModelKind name, migan, depth_da3, or tagger (one per flag)
  --model-path TARGET=PATH  Explicit ONNX path; ordinary models default to vendor/models
  --tagger-metadata PATH    Required tagger metadata JSON (product vocabulary)
  --backend NAME            directml (default) or tensorrt-inproc (never a worker)
  --sample-interval-ms N    GPU process-memory sampling interval (default 50)
  --runs N                  Timed runs after one first run (default 5)
  --hold-ms N               Idle hold and post-release wait (default 3000)
  --data-dir DIR            Required isolated writable runtime/pack/cache directory
  --json PATH               Also write the stdout JSON Lines to this file
  --help                    Show this help
Inputs are generated in memory; no user image, product executable or GUI is used.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Target {
    Model(ModelKind),
    Tagger,
}
impl Target {
    fn parse(name: &str) -> Result<Self, String> {
        Ok(match name {
            "tagger" => Self::Tagger,
            "migan" => Self::Model(ModelKind::InpaintMiGan),
            "depth_da3" => Self::Model(ModelKind::DepthDa3MonoLarge),
            _ => Self::Model(
                ModelKind::from_str(name).ok_or_else(|| format!("unknown target: {name}"))?,
            ),
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Tagger => "tagger",
            Self::Model(ModelKind::InpaintMiGan) => "migan",
            Self::Model(ModelKind::DepthDa3MonoLarge) => "depth_da3",
            Self::Model(kind) => kind.as_str(),
        }
    }
    fn is_upscale(self) -> bool {
        matches!(self, Self::Model(kind) if kind.pipeline_scale().is_ok())
    }
    fn trt_skip_reason(self) -> Option<&'static str> {
        match self {
            Self::Tagger => {
                Some("tagger uses the external DirectML session path; not a TensorRT target")
            }
            Self::Model(ModelKind::UpscaleRealEsrGeneralV3) => {
                Some("general v3 is not a TensorRT target")
            }
            Self::Model(ModelKind::InpaintMiGan) => Some("migan is not a TensorRT target"),
            Self::Model(ModelKind::SubjectMatte) => Some("subject_matte is not a TensorRT target"),
            Self::Model(ModelKind::DepthDa3MonoLarge) => Some("depth_da3 is not a TensorRT target"),
            _ => None,
        }
    }
    fn default_path(self) -> Option<PathBuf> {
        let filename = match self {
            Self::Model(ModelKind::InpaintMiGan) => "migan.onnx",
            Self::Model(kind) => {
                let entry = mimageviewer::ai::model_catalog::builtin(kind)?;
                let mimageviewer::ai::model_catalog::ModelLocation::Embedded(filename) =
                    entry.location
                else {
                    return None;
                };
                filename
            }
            _ => return None,
        };
        Some(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("vendor/models")
                .join(filename),
        )
    }
}

#[derive(Debug)]
struct Args {
    targets: Vec<Target>,
    paths: HashMap<Target, PathBuf>,
    backend: AiBackend,
    interval_ms: u64,
    runs: usize,
    hold_ms: u64,
    data_dir: PathBuf,
    json: Option<PathBuf>,
    tagger_metadata: Option<PathBuf>,
}
impl Args {
    fn parse(raw: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut args = Self {
            targets: Vec::new(),
            paths: HashMap::new(),
            backend: AiBackend::DirectMl,
            interval_ms: 50,
            runs: 5,
            hold_ms: 3000,
            data_dir: PathBuf::new(),
            json: None,
            tagger_metadata: None,
        };
        let mut raw = raw.into_iter();
        while let Some(flag) = raw.next() {
            if flag == "--footprint" {
                continue;
            }
            let value = raw
                .next()
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| format!("{flag} requires a value"))?;
            match flag.as_str() {
                "--target" => {
                    let target = Target::parse(&value)?;
                    if args.targets.contains(&target) {
                        return Err(format!("duplicate target: {value}"));
                    }
                    args.targets.push(target);
                }
                "--model-path" => {
                    let (target, path) = value
                        .split_once('=')
                        .ok_or("--model-path expects TARGET=PATH")?;
                    if path.is_empty() {
                        return Err("empty model path".into());
                    }
                    if args
                        .paths
                        .insert(Target::parse(target)?, path.into())
                        .is_some()
                    {
                        return Err(format!("duplicate model path: {target}"));
                    }
                }
                "--backend" => {
                    args.backend = match value.as_str() {
                        "directml" => AiBackend::DirectMl,
                        "tensorrt-inproc" => AiBackend::TensorRt,
                        _ => {
                            return Err(
                                "footprint backend must be directml or tensorrt-inproc".into()
                            );
                        }
                    }
                }
                "--sample-interval-ms" => args.interval_ms = positive(&value, &flag)?,
                "--hold-ms" => args.hold_ms = positive(&value, &flag)?,
                "--runs" => {
                    args.runs =
                        usize::try_from(positive(&value, &flag)?).map_err(|e| e.to_string())?
                }
                "--data-dir" => {
                    if !args.data_dir.as_os_str().is_empty() {
                        return Err("duplicate --data-dir".into());
                    }
                    args.data_dir = value.into();
                }
                "--json" => args.json = Some(value.into()),
                "--tagger-metadata" => args.tagger_metadata = Some(value.into()),
                _ => return Err(format!("unknown footprint flag: {flag}")),
            }
        }
        if args.targets.is_empty() {
            return Err("--footprint requires at least one --target".into());
        }
        if args.data_dir.as_os_str().is_empty() {
            return Err("--footprint requires --data-dir (never use the normal profile)".into());
        }
        // Keep baseline duration and Instant arithmetic bounded even for malformed CLI input.
        if args.interval_ms > 60_000 || args.hold_ms > 3_600_000 || args.runs > 10_000 {
            return Err("interval <= 60000 ms, hold <= 3600000 ms, runs <= 10000 required".into());
        }
        for target in args.paths.keys() {
            if !args.targets.contains(target) {
                return Err(format!(
                    "model path for unselected target: {}",
                    target.name()
                ));
            }
        }
        for &target in &args.targets {
            if args.backend == AiBackend::TensorRt && target.trt_skip_reason().is_some() {
                continue;
            }
            if !args.paths.contains_key(&target) && target.default_path().is_none() {
                return Err(format!(
                    "{} requires --model-path {}=PATH",
                    target.name(),
                    target.name()
                ));
            }
            if target == Target::Tagger && args.tagger_metadata.is_none() {
                return Err("tagger requires --tagger-metadata PATH".into());
            }
        }
        Ok(args)
    }
    fn backend_name(&self) -> &'static str {
        if self.backend == AiBackend::TensorRt {
            "tensorrt-inproc"
        } else {
            "directml"
        }
    }
}
fn positive(value: &str, flag: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("{flag} expects a positive integer"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum Phase {
    Baseline,
    Load,
    Run,
    Hold,
    Releasing,
    Released,
}
const PHASES: [Phase; 6] = [
    Phase::Baseline,
    Phase::Load,
    Phase::Run,
    Phase::Hold,
    Phase::Releasing,
    Phase::Released,
];
#[derive(Debug, Clone, Copy)]
struct Memory {
    dedicated: f64,
    shared: f64,
}
impl Memory {
    fn json(self) -> Value {
        json!({"dedicated": self.dedicated, "shared": self.shared})
    }
    fn delta(self, baseline: Self) -> Self {
        Self {
            dedicated: self.dedicated - baseline.dedicated,
            shared: self.shared - baseline.shared,
        }
    }
}
fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut values = values.to_vec();
    values.sort_by(f64::total_cmp);
    let n = values.len();
    Some(if n % 2 == 0 {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    } else {
        values[n / 2]
    })
}
#[derive(Default)]
struct Samples {
    values: Vec<Memory>,
    missing: usize,
}
impl Samples {
    fn push(&mut self, memory: Option<Memory>) {
        match memory {
            Some(memory) => self.values.push(memory),
            None => self.missing += 1,
        }
    }
    fn median(&self) -> Option<Memory> {
        Some(Memory {
            dedicated: median(&self.values.iter().map(|m| m.dedicated).collect::<Vec<_>>())?,
            shared: median(&self.values.iter().map(|m| m.shared).collect::<Vec<_>>())?,
        })
    }
    fn max(&self) -> Option<Memory> {
        Some(Memory {
            dedicated: self
                .values
                .iter()
                .map(|m| m.dedicated)
                .max_by(f64::total_cmp)?,
            shared: self
                .values
                .iter()
                .map(|m| m.shared)
                .max_by(f64::total_cmp)?,
        })
    }
}
#[derive(Default)]
struct Book {
    phases: [Samples; 6],
    missed_ticks: usize,
}
impl Book {
    fn push(&mut self, phase: Phase, memory: Option<Memory>) {
        self.phases[phase as usize].push(memory);
    }
    fn phase(&self, phase: Phase) -> &Samples {
        &self.phases[phase as usize]
    }
    fn counts(&self) -> Value {
        Value::Array(
            PHASES
                .iter()
                .map(|&phase| {
                    json!({"phase": format!("{phase:?}"),
                        "samples": self.phase(phase).values.len(), "missing": self.phase(phase).missing,
                        "max_mib": self.phase(phase).max().map(Memory::json)})
                })
                .collect(),
        )
    }
}
enum Command {
    Phase(Phase, mpsc::SyncSender<()>),
    Stop,
}
struct Sampler {
    tx: mpsc::Sender<Command>,
    worker: Option<JoinHandle<Book>>,
}
impl Sampler {
    fn start(interval_ms: u64) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("footprint-gpu-memory".into())
            .spawn(move || {
                let interval = Duration::from_millis(interval_ms);
                let mut next = Instant::now();
                let mut phase = Phase::Baseline;
                let mut book = Book::default();
                let sample = |book: &mut Book, phase| {
                    book.push(
                        phase,
                        query_current_process_gpu_process_memory_bytes().map(|m| Memory {
                            dedicated: m.dedicated_usage_bytes as f64 / 1_048_576.0,
                            shared: m.shared_usage_bytes as f64 / 1_048_576.0,
                        }),
                    );
                };
                loop {
                    match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                        Ok(Command::Phase(new_phase, ack)) => {
                            // Drain the old phase at the boundary before acknowledging the new
                            // phase. Main-thread session work cannot cross an unfinished sample.
                            sample(&mut book, phase);
                            phase = new_phase;
                            sample(&mut book, phase);
                            let _ = ack.send(());
                        }
                        Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            sample(&mut book, phase);
                            next += interval;
                            while next <= Instant::now() {
                                next += interval;
                                book.missed_ticks += 1;
                            }
                        }
                    }
                }
                book
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            tx,
            worker: Some(worker),
        })
    }
    fn phase(&self, phase: Phase) -> Result<(), String> {
        let (tx, rx) = mpsc::sync_channel(0);
        self.tx
            .send(Command::Phase(phase, tx))
            .map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())
    }
    fn finish(mut self) -> Result<Book, String> {
        let _ = self.tx.send(Command::Stop);
        self.worker
            .take()
            .unwrap()
            .join()
            .map_err(|_| "memory sampler panicked".into())
    }
}
impl Drop for Sampler {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Input {
    image: image::DynamicImage,
    color: Arc<egui::ColorImage>,
    mask: Vec<bool>,
    depth_rgba: Vec<u8>,
    description: Value,
}
impl Input {
    fn new(target: Target) -> Self {
        let manga = matches!(target, Target::Model(kind) if kind.is_mangajanai());
        let (width, height) = if manga {
            (1200, 1700)
        } else if target.is_upscale() {
            (1920, 1080)
        } else if target == Target::Model(ModelKind::InpaintMiGan) {
            (512, 512)
        } else {
            (1024, 1024)
        };
        let image = if manga {
            image::DynamicImage::ImageLuma8(image::GrayImage::from_fn(width, height, |x, y| {
                // White margin, panel borders, line-like strokes and a regular screentone.
                let inside = x >= 60 && x < 1140 && y >= 60 && y < 1640;
                let border = x % 360 < 5 || y % 500 < 5;
                let stroke = (x + 2 * y) % 113 < 3;
                let tone = x % 6 < 2 && y % 6 < 2;
                image::Luma([if inside && (border || stroke || tone) {
                    24
                } else {
                    245
                }])
            }))
        } else {
            Synthetic {
                width,
                height,
                alpha: false,
            }
            .image()
        };
        let rgba = image.to_rgba8();
        let color = Arc::new(egui::ColorImage::from_rgba_unmultiplied(
            [width as usize, height as usize],
            rgba.as_raw(),
        ));
        let mask: Vec<_> = (0..height)
            .flat_map(|y| {
                (0..width).map(move |x| (208..304).contains(&x) && (224..288).contains(&y))
            })
            .collect();
        let depth_rgba = if target == Target::Model(ModelKind::DepthDa3MonoLarge) {
            image::imageops::resize(&rgba, 504, 504, image::imageops::FilterType::Triangle)
                .into_raw()
        } else {
            Vec::new()
        };
        let description = json!({"generator": if manga { "page_v1" } else { "synthetic_v1" },
            "width": width, "height": height, "pixel_format": if manga { "Gray8" } else { "RGB8" },
            "seed": if manga { Value::Null } else { json!(SYNTHETIC_SEED) },
            "sha256": format!("{:x}", Sha256::digest(image.as_bytes())),
            "algorithm": if manga { "background=245; ink=24 inside x=[60,1140),y=[60,1640) where x%360<5 or y%500<5 or (x+2*y)%113<3 or (x%6<2 and y%6<2)" } else { "row-major; per pixel u32 state ^= state<<13; state ^= state>>17; state ^= state<<5; noise=state>>24; gx=floor(x*255/max(width-1,1)); gy=floor(y*255/max(height-1,1)); R=(gx+(noise&15)) mod 256; G=(gy+(noise>>4)) mod 256; B=gx^gy^noise; opaque RGB" },
            "mask": if target == Target::Model(ModelKind::InpaintMiGan) { json!({"shape":"rectangle", "x":208,"y":224,"width":96,"height":64,"true_means":"hole","mono_tone_axis":null,"native_tile":512}) } else { Value::Null },
            "feature_preprocess": match target {
                Target::Tagger => "product tagger::preprocess (448x448 white letterbox, bicubic)",
                Target::Model(ModelKind::SubjectMatte) => "product subject segmentation (1024x1024 triangle, ImageNet)",
                Target::Model(ModelKind::DepthDa3MonoLarge) => "CPU triangle stretch RGBA8 to 504x504, then product infer_disparity ImageNet; replaces viewer GPU readback only",
                _ => "product pipeline defaults",
            }, "depth_input_sha256": if depth_rgba.is_empty() { Value::Null } else { json!(format!("{:x}", Sha256::digest(&depth_rgba))) }});
        Self {
            image,
            color,
            mask,
            depth_rgba,
            description,
        }
    }
    fn infer(
        &self,
        runtime: &Arc<AiRuntime>,
        target: Target,
        path: &Path,
        metadata: Option<&tagger::TaggerMetadata>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        match target {
            Target::Tagger => tagger::infer(
                runtime,
                metadata.ok_or("missing tagger metadata")?,
                &self.image,
                path,
            )
            .map(drop)
            .map_err(|e| e.to_string()),
            Target::Model(ModelKind::InpaintMiGan) => {
                hooks::infer_erase(runtime, &self.color, &self.mask, cancel).map(drop)
            }
            Target::Model(ModelKind::SubjectMatte) => {
                hooks::infer_matte(Arc::clone(runtime), path, Arc::clone(&self.color), cancel)
            }
            Target::Model(ModelKind::DepthDa3MonoLarge) => {
                hooks::infer_depth(runtime, &self.depth_rgba, cancel)
            }
            Target::Model(kind) => {
                // Explicit local route: never ask the worker lifecycle to begin.
                let prepared = upscale::PreparedModel::prepare_with_backend(
                    kind,
                    path.to_path_buf(),
                    runtime.active_backend().effective,
                    cancel,
                    || {
                        upscale::PreparedModel::local(kind, path.to_path_buf())
                            .map(|model| model.route)
                    },
                    |path| runtime.acquire_model(kind, path).map(Some),
                )
                .map_err(|e| e.to_string())?;
                upscale::upscale_with_timings(runtime, prepared, &self.image, cancel, None)
                    .map(drop)
                    .map_err(|e| e.to_string())
            }
        }
    }
}

fn route_invalid_reason(
    backend: AiBackend,
    route: Option<RegistrationRoute>,
) -> Option<&'static str> {
    match route {
        Some(RegistrationRoute::Cpu) => {
            Some("CPU registration route: GPU footprint is unmeasured; no retry")
        }
        None => Some("session registration route unavailable"),
        Some(RegistrationRoute::Cuda) if backend == AiBackend::TensorRt => {
            Some("CUDA fallback: TensorRT registration failed; no retry")
        }
        Some(RegistrationRoute::DirectMlSelected(_) | RegistrationRoute::OrtDefault)
            if backend == AiBackend::TensorRt =>
        {
            Some("runtime fell back to DirectML; TensorRT is unmeasured")
        }
        _ => None,
    }
}

fn record_outcome(record: &mut Value, error: Option<String>) {
    record["valid"] = json!(error.is_none());
    record["reason"] = json!(error);
}

fn empty_record(args: &Args, target: Target) -> Value {
    json!({"schema_version":1, "benchmark":"ai_footprint_951_952", "target":target.name(),
        "backend":args.backend_name(), "route":null, "valid":false, "reason":null,
        "pid":std::process::id(), "tile":null, "sample_interval_ms":args.interval_ms,
        "baseline_duration_ms":args.interval_ms * 3, "hold_ms":args.hold_ms, "requested_runs":args.runs,
        "input":null, "baseline_mib":null, "load_ms":null, "load_max_delta_mib":null,
        "run_max_delta_mib":null, "first_run_ms":null, "timed_ms":[], "median_ms":null,
        "resident_delta_mib":null, "released_delta_mib":null,
        "memory_semantics":"PDH GPU Process Memory attribution summed over this PID's adapters; MiB=2^20 bytes; dedicated/shared separate; signed deltas; not physical VRAM residency",
        "route_semantics":"successful EP registration, not per-node placement; tensorrt-inproc differs from product worker",
        "build":{"version":env!("CARGO_PKG_VERSION"),"debug_assertions":cfg!(debug_assertions)}})
}

fn measure(
    args: &Args,
    runtime: &Arc<AiRuntime>,
    target: Target,
    record: &mut Value,
) -> Result<(), String> {
    let path = args
        .paths
        .get(&target)
        .cloned()
        .or_else(|| target.default_path())
        .ok_or("missing model path")?;
    record["model_path"] = json!(path);
    if !path.is_file() {
        return Err(format!("model does not exist: {}", path.display()));
    }
    let metadata = if target == Target::Tagger {
        let path = args
            .tagger_metadata
            .as_ref()
            .ok_or("missing tagger metadata")?;
        record["tagger_metadata"] = json!(path);
        Some(tagger::TaggerMetadata::load(path).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let input = Input::new(target);
    record["input"] = input.description.clone();
    if let Target::Model(kind) = target {
        if target.is_upscale() {
            record["tile"] = json!(upscale::model_tile_size(
                kind,
                runtime.active_backend().effective
            ));
        }
    }
    let sampler = Sampler::start(args.interval_ms)?;
    std::thread::sleep(Duration::from_millis(args.interval_ms * 3));
    sampler.phase(Phase::Load)?;
    // §1.952 §3.4: the subject matte never enters the shared session cache.
    // Each run creates, infers and drops it, so there is no separate load
    // phase; the route is observed during the first run instead.
    let transient = target == Target::Model(ModelKind::SubjectMatte);
    if transient {
        record["session_lifetime"] =
            json!("transient: each run creates, infers and drops the session (load included)");
    }
    let started = Instant::now();
    let (loaded, mut route) = hooks::observe_load(|| -> Result<Option<ModelLease>, String> {
        if transient {
            return Ok(None);
        }
        match target {
            Target::Tagger => runtime
                .with_external_session(&path, |_| Ok(()))
                .map(|()| None)
                .map_err(|e| e.to_string()),
            Target::Model(kind) if args.backend == AiBackend::TensorRt => runtime
                .acquire_model_with_trt_engine_dir(
                    kind,
                    &path,
                    &mimageviewer::ai::tensorrt_pack::engine_cache_dir().join(kind.as_str()),
                )
                .map(Some)
                .map_err(|e| e.to_string()),
            Target::Model(kind) => runtime
                .acquire_model(kind, &path)
                .map(Some)
                .map_err(|e| e.to_string()),
        }
    });
    record["load_ms"] = json!(started.elapsed().as_secs_f64() * 1000.0);
    record["route"] = json!(route.map(RegistrationRoute::as_str));
    if let Some(RegistrationRoute::DirectMlSelected(id)) = route {
        record["directml_device_id"] = json!(id);
    }
    sampler.phase(Phase::Run)?;
    let mut error = loaded.as_ref().err().cloned();
    if !transient {
        error = error.or_else(|| route_invalid_reason(args.backend, route).map(str::to_owned));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let mut timed = Vec::new();
    if error.is_none() {
        let started = Instant::now();
        let result = if transient {
            let (result, observed) = hooks::observe_load(|| {
                input.infer(runtime, target, &path, metadata.as_ref(), &cancel)
            });
            route = observed;
            record["route"] = json!(route.map(RegistrationRoute::as_str));
            if let Some(RegistrationRoute::DirectMlSelected(id)) = route {
                record["directml_device_id"] = json!(id);
            }
            result.and_then(|()| match route_invalid_reason(args.backend, route) {
                Some(reason) => Err(reason.to_owned()),
                None => Ok(()),
            })
        } else {
            input.infer(runtime, target, &path, metadata.as_ref(), &cancel)
        };
        record["first_run_ms"] = json!(started.elapsed().as_secs_f64() * 1000.0);
        error = result.err();
        if error.is_none() {
            for _ in 0..args.runs {
                let started = Instant::now();
                let result = input.infer(runtime, target, &path, metadata.as_ref(), &cancel);
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                if let Err(failure) = result {
                    error = Some(failure);
                    break;
                }
                timed.push(ms);
            }
        }
    }
    record["median_ms"] = json!(median(&timed));
    record["timed_ms"] = json!(timed);
    sampler.phase(Phase::Hold)?;
    std::thread::sleep(Duration::from_millis(args.hold_ms));
    sampler.phase(Phase::Releasing)?;
    // Drop request leases before cache removal. Keep the one runtime alive.
    drop(loaded);
    match target {
        Target::Tagger => {
            if let Err(failure) = runtime.release_external_session_for_bench(&path) {
                error = Some(failure.to_string());
            }
        }
        // Nothing of the transient matte stays in the shared cache.
        Target::Model(_) if transient => {}
        Target::Model(kind) => runtime.unload_model(kind),
    }
    std::thread::sleep(Duration::from_millis(args.hold_ms));
    sampler.phase(Phase::Released)?; // One endpoint sample after the complete release wait.
    let book = sampler.finish()?;
    record["samples"] = book.counts();
    record["missed_sample_ticks"] = json!(book.missed_ticks);
    if let Some(baseline) = book.phase(Phase::Baseline).median() {
        record["baseline_mib"] = baseline.json();
        for (field, memory) in [
            ("load_max_delta_mib", book.phase(Phase::Load).max()),
            ("run_max_delta_mib", book.phase(Phase::Run).max()),
            ("resident_delta_mib", book.phase(Phase::Hold).median()),
            ("released_delta_mib", book.phase(Phase::Released).median()),
        ] {
            record[field] = memory
                .map(|m| m.delta(baseline).json())
                .unwrap_or(Value::Null);
        }
    }
    if PHASES
        .iter()
        .any(|&phase| book.phase(phase).values.is_empty() || book.phase(phase).missing != 0)
    {
        error.get_or_insert_with(|| {
            "GPU process-memory samples unavailable (null is unmeasured, never zero)".into()
        });
    }
    record_outcome(record, error);
    Ok(())
}

pub(super) fn run(raw: Vec<String>) -> Result<(), String> {
    if raw.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let args = Args::parse(raw)?;
    // Reject explicit paths into APPDATA too, including an existing junction's
    // destination. Requiring a flag alone must not authorize the real profile.
    for path in std::iter::once(&args.data_dir)
        .chain(args.paths.values())
        .chain(args.json.iter())
        .chain(args.tagger_metadata.iter())
    {
        reject_appdata_path(path)?;
    }
    // No initialization/logger/model-manager access before the explicit directory check.
    mimageviewer::data_dir::init();
    let actual = mimageviewer::data_dir::get();
    if actual != std::path::absolute(&args.data_dir).map_err(|e| e.to_string())? {
        return Err("data-dir initialization mismatch".into());
    }
    std::fs::create_dir_all(&actual).map_err(|e| e.to_string())?;
    let _logs = super::LoggingShutdown;
    mimageviewer::logger::init();
    // If everything is unsupported, do not even load a runtime or consult a pack.
    let supported = args
        .targets
        .iter()
        .any(|t| args.backend != AiBackend::TensorRt || t.trt_skip_reason().is_none());
    let runtime = if supported {
        Some(
            AiRuntime::new_with_backend(args.backend)
                .map(Arc::new)
                .map_err(|e| e.to_string()),
        )
    } else {
        None
    };
    let mut lines = String::new();
    for &target in &args.targets {
        let mut record = empty_record(&args, target);
        record["data_dir"] = json!(actual);
        if let Some(reason) = target
            .trt_skip_reason()
            .filter(|_| args.backend == AiBackend::TensorRt)
        {
            record["route"] = json!("skipped");
            record["reason"] = json!(reason);
        } else if let Some(Ok(runtime)) = &runtime {
            record["runtime_backend"] = json!(runtime.active_backend().effective.as_str());
            record["runtime_dll"] = json!(runtime.active_backend().dll_path);
            if args.backend != runtime.active_backend().effective {
                record["reason"] = json!(runtime.active_backend().fallback_reason);
            } else if let Err(error) = measure(&args, runtime, target, &mut record) {
                // A sampler/setup error aborts this target. Its local leases have
                // unwound; remove any cache entry before another target's baseline.
                match target {
                    Target::Model(kind) => runtime.unload_model(kind),
                    Target::Tagger => {
                        if let Some(path) = args.paths.get(&target) {
                            if let Err(error) = runtime.release_external_session_for_bench(path) {
                                eprintln!("tagger release: {error}");
                            }
                        }
                    }
                }
                record["reason"] = json!(error);
            }
        } else if let Some(Err(error)) = &runtime {
            record["reason"] = json!(format!("runtime initialization failed: {error}"));
        }
        let line = serde_json::to_string(&record).map_err(|e| e.to_string())?;
        println!("{line}");
        lines.push_str(&line);
        lines.push('\n');
        eprintln!(
            "{} [{}] route={} valid={} load={} ms median={} ms resident={} MiB released={} MiB{}",
            target.name(),
            args.backend_name(),
            record["route"],
            record["valid"],
            record["load_ms"],
            record["median_ms"],
            record["resident_delta_mib"],
            record["released_delta_mib"],
            record["reason"]
                .as_str()
                .map(|reason| format!(" ({reason})"))
                .unwrap_or_default()
        );
    }
    if let Some(path) = &args.json {
        std::fs::write(path, lines).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

fn reject_appdata_path(path: &Path) -> Result<(), String> {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Ok(());
    };
    let appdata =
        std::fs::canonicalize(appdata).map_err(|e| format!("resolve APPDATA boundary: {e}"))?;
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut ancestor = absolute.as_path();
    // Resolve the closest existing ancestor without creating any directory/file.
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or("path has no existing ancestor")?;
    }
    let resolved = std::fs::canonicalize(ancestor).map_err(|e| e.to_string())?;
    let parent: Vec<_> = appdata.components().collect();
    let child: Vec<_> = resolved.components().collect();
    if child.len() >= parent.len()
        && parent.iter().zip(&child).all(|(a, b)| {
            a.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
        })
    {
        return Err(format!(
            "footprint paths must be outside APPDATA: {}",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn footprint_default_paths_preserve_released_filenames() {
        use ModelKind::*;
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/models");
        for (kind, filename) in [
            (UpscaleRealEsrganX4Plus, "realesrgan_x4plus.onnx"),
            (UpscaleRealEsrganAnime6B, "realesrgan_x4plus_anime_6b.onnx"),
            (UpscaleRealEsrGeneralV3, "realesr_general_x4v3.onnx"),
            (UpscaleRealCugan4x, "realcugan_4x_conservative.onnx"),
            (UpscaleNmkdSiax4x, "4x_NMKD-Siax_200k.onnx"),
            (DenoiseRealplksr, "dejpg_realplksr_otf.onnx"),
            (InpaintMiGan, "migan.onnx"),
        ] {
            assert_eq!(
                Target::Model(kind).default_path(),
                Some(directory.join(filename))
            );
        }
        assert_eq!(Target::Tagger.default_path(), None);
        assert_eq!(Target::Model(SubjectMatte).default_path(), None);
    }

    fn parse(raw: &[&str]) -> Result<Args, String> {
        Args::parse(raw.iter().map(|v| (*v).into()))
    }
    #[test]
    fn footprint_arguments_defaults_and_overrides() {
        let defaults = parse(&[
            "--footprint",
            "--target",
            "realesrgan_anime6b",
            "--data-dir",
            "isolated",
        ])
        .unwrap();
        assert_eq!(
            (defaults.interval_ms, defaults.runs, defaults.hold_ms),
            (50, 5, 3000)
        );
        assert_eq!(defaults.backend, AiBackend::DirectMl);
        let args = parse(&[
            "--footprint",
            "--target",
            "mangajanai_4x_1600p",
            "--model-path",
            "mangajanai_4x_1600p=C:\\models=x.onnx",
            "--backend",
            "tensorrt-inproc",
            "--sample-interval-ms",
            "25",
            "--runs",
            "7",
            "--hold-ms",
            "4000",
            "--data-dir",
            "isolated",
            "--json",
            "out.jsonl",
        ])
        .unwrap();
        assert_eq!((args.interval_ms, args.runs, args.hold_ms), (25, 7, 4000));
        assert_eq!(args.backend, AiBackend::TensorRt);
        assert_eq!(
            args.paths[&args.targets[0]],
            PathBuf::from("C:\\models=x.onnx")
        );
        assert_eq!(args.json, Some("out.jsonl".into()));
        assert!(
            parse(&[
                "--target",
                "tagger",
                "--model-path",
                "tagger=t.onnx",
                "--tagger-metadata",
                "tags.json",
                "--data-dir",
                "isolated"
            ])
            .is_ok()
        );
        assert_eq!(
            Target::parse("migan").unwrap(),
            Target::parse("inpaint_migan").unwrap()
        );
        assert_eq!(
            Target::parse("depth_da3").unwrap(),
            Target::parse("depth_da3_mono_large").unwrap()
        );
        for entry in mimageviewer::mangajanai_addon::MODELS {
            assert!(Target::parse(entry.kind.as_str()).is_ok());
        }
    }
    #[test]
    fn footprint_arguments_reject_unsafe_and_ambiguous_inputs() {
        for raw in [
            vec!["--target", "migan"],
            vec!["--data-dir", "isolated"],
            vec!["--target", "tagger", "--data-dir", "isolated"],
            vec!["--target", "subject_matte", "--data-dir", "isolated"],
        ] {
            assert!(parse(&raw).is_err(), "{raw:?}");
        }
        let base = ["--target", "migan", "--data-dir", "isolated"];
        for extra in [
            vec!["--runs", "0"],
            vec!["--sample-interval-ms", "0"],
            vec!["--hold-ms", "0"],
            vec!["--backend", "tensorrt"],
            vec!["--backend", "cpu"],
            vec!["--image", "user.png"],
            vec!["--target", "inpaint_migan"],
            vec!["--model-path", "migan="],
            vec!["--data-dir", "other"],
            vec!["--runs"],
            vec!["--runs", "--json"],
        ] {
            assert!(parse(&base.iter().copied().chain(extra).collect::<Vec<_>>()).is_err());
        }
    }
    #[test]
    fn footprint_phase_max_and_median_are_independent_and_signed() {
        let mut book = Book::default();
        for (phase, dedicated, shared) in [
            (Phase::Baseline, 10., 20.),
            (Phase::Load, 40., 22.),
            (Phase::Load, 25., 45.),
            (Phase::Run, 30., 90.),
            (Phase::Hold, 15., 18.),
            (Phase::Hold, 19., 22.),
            (Phase::Released, 8., 17.),
        ] {
            book.push(phase, Some(Memory { dedicated, shared }));
        }
        let baseline = book.phase(Phase::Baseline).median().unwrap();
        assert_eq!(
            book.phase(Phase::Load)
                .max()
                .unwrap()
                .delta(baseline)
                .dedicated,
            30.
        );
        assert_eq!(book.phase(Phase::Run).max().unwrap().shared, 90.);
        assert_eq!(book.phase(Phase::Load).max().unwrap().shared, 45.);
        assert_eq!(book.phase(Phase::Hold).median().unwrap().dedicated, 17.);
        assert_eq!(
            book.phase(Phase::Released)
                .median()
                .unwrap()
                .delta(baseline)
                .dedicated,
            -2.
        );
        book.push(Phase::Hold, None);
        assert_eq!(book.phase(Phase::Hold).missing, 1);
        assert!(book.phase(Phase::Releasing).max().is_none());
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[3., 1., 2.]), Some(2.));
        assert_eq!(median(&[4., 1., 3., 2.]), Some(2.5));
    }
    #[test]
    fn footprint_cpu_route_is_unmeasured() {
        for backend in [AiBackend::DirectMl, AiBackend::TensorRt] {
            let mut record = json!({});
            record_outcome(
                &mut record,
                route_invalid_reason(backend, Some(RegistrationRoute::Cpu)).map(str::to_owned),
            );
            assert_eq!(record["valid"], false);
            assert!(record["reason"].as_str().unwrap().contains("CPU"));
        }
        assert!(
            route_invalid_reason(AiBackend::DirectMl, Some(RegistrationRoute::OrtDefault))
                .is_none()
        );
        assert!(
            route_invalid_reason(
                AiBackend::DirectMl,
                Some(RegistrationRoute::DirectMlSelected(2))
            )
            .is_none()
        );
        assert!(route_invalid_reason(AiBackend::TensorRt, Some(RegistrationRoute::Cuda)).is_some());
        assert!(
            route_invalid_reason(AiBackend::TensorRt, Some(RegistrationRoute::TensorRt)).is_none()
        );
        assert!(route_invalid_reason(AiBackend::DirectMl, None).is_some());
    }
    #[test]
    fn footprint_tensorrt_skips_are_explicit_without_requiring_unused_files() {
        for name in [
            "realesr_general_v3",
            "tagger",
            "migan",
            "subject_matte",
            "depth_da3",
        ] {
            let target = Target::parse(name).unwrap();
            assert!(target.trt_skip_reason().unwrap().contains("TensorRT"));
            assert!(
                parse(&[
                    "--target",
                    name,
                    "--backend",
                    "tensorrt-inproc",
                    "--data-dir",
                    "isolated"
                ])
                .is_ok()
            );
        }
        for kind in ModelKind::upscale_models().iter().copied().chain([
            ModelKind::DenoiseRealplksr,
            ModelKind::UpscaleMangaJaNai2x1600p,
            ModelKind::UpscaleMangaJaNai4x1600p,
        ]) {
            assert_eq!(
                Target::Model(kind).trt_skip_reason().is_none(),
                kind != ModelKind::UpscaleRealEsrGeneralV3
            );
        }
    }
}
