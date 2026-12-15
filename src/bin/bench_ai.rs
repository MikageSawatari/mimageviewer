//! AI upscale benchmark: disjoint wall intervals and exact premultiplied output hashes.
#[path = "bench_ai/footprint.rs"]
mod footprint;
use mimageviewer::ai::trt_model_source::TrtModelSource;
use mimageviewer::ai::upscale::UpscaleTimings;
use mimageviewer::ai::{
    AiBackend, ModelKind, model_manager, runtime::AiRuntime, tensorrt_pack, upscale,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::{Duration, Instant};

const DEFAULT_IMAGES: &[&str] = &[
    "testimage/うちのこ/ComfyUI_2_0003.png",
    "testimage/Sonic Melty _ TuneCore Japan_files/itc316342.png",
];
const SYNTHETIC_SEED: u32 = 0x9260_2026;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Synthetic {
    width: u32,
    height: u32,
    alpha: bool,
}
impl Synthetic {
    fn parse(value: &str) -> Result<Self, String> {
        let (size, alpha) = match value.split_once(':') {
            Some((size, "alpha")) => (size, true),
            Some(_) => return Err("--synthetic expects WxH[:alpha]".into()),
            None => (value, false),
        };
        let (w, h) = size
            .split_once('x')
            .ok_or("--synthetic expects WxH[:alpha]")?;
        let width: u32 = w.parse().map_err(|_| "invalid synthetic width")?;
        let height: u32 = h.parse().map_err(|_| "invalid synthetic height")?;
        if width == 0
            || height == 0
            || (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .is_none()
        {
            return Err("synthetic dimensions must be positive and fit memory addressing".into());
        }
        Ok(Self {
            width,
            height,
            alpha,
        })
    }
    fn name(self) -> String {
        format!(
            "synthetic_{}x{}{}",
            self.width,
            self.height,
            if self.alpha { "_alpha" } else { "" }
        )
    }
    fn image(self) -> image::DynamicImage {
        let mut state = SYNTHETIC_SEED;
        let mut pixels = image::RgbaImage::new(self.width, self.height);
        for (x, y, pixel) in pixels.enumerate_pixels_mut() {
            // Integer gradients and a fixed xorshift seed are portable and reproducible.
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let gx = (u64::from(x) * 255 / u64::from(self.width.saturating_sub(1).max(1))) as u8;
            let gy = (u64::from(y) * 255 / u64::from(self.height.saturating_sub(1).max(1))) as u8;
            let noise = (state >> 24) as u8;
            let alpha = if self.alpha {
                ((u64::from(x) + u64::from(y)) * 255
                    / (u64::from(self.width) + u64::from(self.height) - 2).max(1))
                    as u8
            } else {
                255
            };
            *pixel = image::Rgba([
                gx.wrapping_add(noise & 15),
                gy.wrapping_add(noise >> 4),
                gx ^ gy ^ noise,
                alpha,
            ]);
        }
        if self.alpha {
            image::DynamicImage::ImageRgba8(pixels)
        } else {
            image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(pixels).to_rgb8())
        }
    }
}
fn parse_model_path(value: &str) -> Result<(ModelKind, PathBuf), String> {
    parse_named_path(value, "--model-path")
}

fn parse_named_path(value: &str, flag: &str) -> Result<(ModelKind, PathBuf), String> {
    let (name, path) = value
        .split_once('=')
        .ok_or_else(|| format!("{flag} expects MODEL=PATH"))?;
    let kind = ModelKind::from_str(name).ok_or("Unknown explicit model kind")?;
    if !kind.is_mangajanai() || path.is_empty() {
        return Err(format!(
            "{flag} requires a concrete MangaJaNai model and nonempty path"
        ));
    }
    Ok((kind, PathBuf::from(path)))
}

#[cfg(test)]
mod mangajanai_tests {
    use super::*;

    #[test]
    fn mangajanai_bench_paths_are_explicit_and_do_not_consult_addon_state() {
        for entry in mimageviewer::mangajanai_addon::MODELS {
            let value = format!(
                "{}=C:\\fixtures\\{}.onnx",
                entry.kind.as_str(),
                entry.kind.as_str()
            );
            let (kind, path) = parse_model_path(&value).unwrap();
            assert_eq!(kind, entry.kind);
            assert!(path.to_string_lossy().starts_with("C:\\fixtures\\"));
        }
        for value in [
            "mangajanai_2x_1200p",
            "mangajanai_2x_1200p=",
            "unknown=model.onnx",
            "realesrgan_anime6b=model.onnx",
        ] {
            assert!(parse_model_path(value).is_err());
        }
    }

    fn parse(raw: &[&str]) -> Result<Args, String> {
        parse_args_from(raw.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn mangajanai_bench_engine_dirs_require_trt_and_explicit_models() {
        let args = parse(&[
            "--engine-dir",
            "mangajanai_2x_1200p=C:\\cache=one",
            "--engine-dir",
            "mangajanai_4x_2048p=C:\\cache-two",
            "--legacy-direct-trt",
            "--backend",
            "tensorrt",
            "--ort-verbose",
            "--model-path",
            "mangajanai_2x_1200p=C:\\models\\2x.onnx",
            "--model-path",
            "mangajanai_4x_2048p=C:\\models\\4x.onnx",
        ])
        .unwrap();
        assert!(args.ort_verbose);
        assert!(args.legacy_direct_trt);
        assert_eq!(args.engine_dirs.len(), 2);
        assert_eq!(
            args.engine_dirs[&ModelKind::UpscaleMangaJaNai2x1200p],
            PathBuf::from("C:\\cache=one")
        );
        assert_eq!(args.models.len(), 2);
        for raw in [
            vec!["--engine-dir", "mangajanai_2x_1200p=cache"],
            vec![
                "--backend",
                "tensorrt",
                "--engine-dir",
                "mangajanai_2x_1200p=cache",
            ],
            vec![
                "--legacy-direct-trt",
                "--engine-dir",
                "mangajanai_2x_1200p=cache",
            ],
            vec![
                "--legacy-direct-trt",
                "--backend",
                "tensorrt",
                "--engine-dir",
                "mangajanai_2x_1200p=cache",
            ],
            vec!["--engine-dir"],
            vec!["--model-path", "--ort-verbose"],
        ] {
            assert!(parse(&raw).is_err(), "{raw:?}");
        }
        for value in [
            "mangajanai_2x_1200p",
            "mangajanai_2x_1200p=",
            "unknown=cache",
            "realesrgan_anime6b=cache",
        ] {
            assert!(parse_named_path(value, "--engine-dir").is_err());
        }
    }

    #[test]
    fn mangajanai_bench_duplicate_engine_dir_is_rejected() {
        assert!(
            parse(&[
                "--backend",
                "tensorrt",
                "--legacy-direct-trt",
                "--model-path",
                "mangajanai_2x_1200p=model.onnx",
                "--engine-dir",
                "mangajanai_2x_1200p=one",
                "--engine-dir",
                "mangajanai_2x_1200p=two",
            ])
            .is_err()
        );
    }

    #[test]
    fn mangajanai_worker_bench_requires_an_engine_dir_for_every_selected_model() {
        let raw = [
            "--backend",
            "tensorrt",
            "--model-path",
            "mangajanai_2x_1200p=2x.onnx",
            "--model-path",
            "mangajanai_4x_2048p=4x.onnx",
            "--engine-dir",
            "mangajanai_2x_1200p=engines",
        ];
        assert!(
            parse(&raw)
                .unwrap_err()
                .contains("--engine-dir mangajanai_4x_2048p=DIR")
        );
        let mut complete = raw.to_vec();
        complete.extend(["--engine-dir", "mangajanai_4x_2048p=engines"]);
        let args = parse(&complete).unwrap();
        assert!(!args.legacy_direct_trt);
        assert_eq!(args.engine_dirs.len(), 2);
        for backend in ["directml", "cpu"] {
            assert!(
                parse(&[
                    "--backend",
                    backend,
                    "--model-path",
                    "mangajanai_2x_1200p=model.onnx"
                ])
                .is_ok()
            );
            assert!(
                parse(&[
                    "--backend",
                    backend,
                    "--model-path",
                    "mangajanai_2x_1200p=model.onnx",
                    "--engine-dir",
                    "mangajanai_2x_1200p=engines"
                ])
                .is_err()
            );
        }
    }

    #[test]
    fn mangajanai_bench_old_arguments_keep_defaults_and_optional_diagnostics() {
        let defaults = parse(&[]).unwrap();
        assert_eq!(defaults.runs, 3);
        assert_eq!(defaults.warmup, 1);
        assert_eq!(defaults.backend, AiBackend::DirectMl);
        assert_eq!(defaults.models.len(), 2);
        assert!(defaults.engine_dirs.is_empty());
        assert!(!defaults.ort_verbose);
        let args = parse(&[
            "--backend",
            "tensorrt",
            "--legacy-direct-trt",
            "--ort-verbose",
            "--model-path",
            "mangajanai_2x_1200p=model.onnx",
            "--synthetic",
            "16x32:alpha",
            "--runs",
            "2",
            "--warmup",
            "0",
            "--tile-size",
            "192,256",
            "--data-dir",
            "isolated",
            "--json",
            "bench.json",
            "--target-max-dim",
            "2048",
            "--save-output",
            "output",
        ])
        .unwrap();
        assert!(args.engine_dirs.is_empty());
        assert_eq!(args.tile_sizes, [192, 256]);
        assert_eq!(args.runs, 2);
        assert_eq!(args.warmup, 0);
        assert_eq!(
            args.synthetic[0],
            Synthetic {
                width: 16,
                height: 32,
                alpha: true
            }
        );
        assert_eq!(args.json_output, Some(PathBuf::from("bench.json")));
    }
}

#[derive(Debug)]
struct Args {
    model_paths: HashMap<ModelKind, PathBuf>,
    engine_dirs: HashMap<ModelKind, PathBuf>,
    images: Vec<PathBuf>,
    synthetic: Vec<Synthetic>,
    models: Vec<(&'static str, ModelKind)>,
    runs: usize,
    warmup: usize,
    tile_sizes: Vec<u32>,
    save_output: Option<PathBuf>,
    backend: AiBackend,
    json_output: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    target_max_dim: Option<u32>,
    legacy_direct_trt: bool,
    ort_verbose: bool,
}
fn parse_args() -> Args {
    let raw: Vec<_> = std::env::args().skip(1).collect();
    if raw.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        std::process::exit(0);
    }
    parse_args_from(raw).unwrap_or_else(|error| {
        eprintln!("ERROR: {error}");
        std::process::exit(1);
    })
}

fn parse_args_from(raw: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        model_paths: HashMap::new(),
        engine_dirs: HashMap::new(),
        images: Vec::new(),
        synthetic: Vec::new(),
        models: Vec::new(),
        runs: 3,
        warmup: 1,
        tile_sizes: Vec::new(),
        save_output: None,
        backend: AiBackend::DirectMl,
        json_output: None,
        data_dir: None,
        target_max_dim: None,
        legacy_direct_trt: false,
        ort_verbose: false,
    };
    let mut raw = raw.into_iter();
    while let Some(arg) = raw.next() {
        if arg == "--legacy-direct-trt" {
            args.legacy_direct_trt = true;
            continue;
        }
        if arg == "--ort-verbose" {
            args.ort_verbose = true;
            continue;
        }
        let value = raw
            .next()
            .ok_or_else(|| format!("{arg} requires a value"))?;
        if value.starts_with("--") {
            return Err(format!("{arg} requires a value"));
        }
        match arg.as_str() {
            "--image" => args.images.push(value.into()),
            "--synthetic" => args.synthetic.push(Synthetic::parse(&value)?),
            "--models" => {
                for name in value.split(',').map(str::trim) {
                    let model = ModelKind::from_str(name)
                        .ok_or_else(|| format!("unknown model: {name}"))?;
                    args.models.push((model.as_str(), model));
                }
            }
            "--model-path" => {
                let (kind, path) = parse_model_path(&value)?;
                args.model_paths.insert(kind, path);
                if !args.models.iter().any(|(_, model)| *model == kind) {
                    args.models.push((kind.as_str(), kind));
                }
            }
            "--engine-dir" => {
                let (kind, path) = parse_named_path(&value, "--engine-dir")?;
                if args.engine_dirs.insert(kind, path).is_some() {
                    return Err(format!("Repeated --engine-dir for {}", kind.as_str()));
                }
            }
            "--runs" => args.runs = value.parse().map_err(|_| "--runs expects integer")?,
            "--warmup" => args.warmup = value.parse().map_err(|_| "--warmup expects integer")?,
            "--tile-size" => {
                for size in value.split(',') {
                    let size = size
                        .trim()
                        .parse()
                        .map_err(|_| "--tile-size expects comma-separated integers")?;
                    if size == 0 {
                        return Err("tile size must be positive".into());
                    }
                    args.tile_sizes.push(size);
                }
            }
            "--save-output" => args.save_output = Some(value.into()),
            "--backend" => {
                args.backend = AiBackend::from_str(&value)
                    .ok_or_else(|| format!("unknown backend: {value}"))?
            }
            "--json" => args.json_output = Some(value.into()),
            "--data-dir" => {
                if args.data_dir.is_some() {
                    return Err("--data-dir may be specified only once".into());
                }
                args.data_dir = Some(value.into());
            }
            "--target-max-dim" => {
                let size = value
                    .parse()
                    .map_err(|_| "--target-max-dim expects integer")?;
                if size == 0 {
                    return Err("target max dimension must be positive".into());
                }
                args.target_max_dim = Some(size);
            }
            _ => return Err(format!("unknown arg: {arg}")),
        }
    }
    if args.runs == 0 {
        return Err("--runs must be positive".into());
    }
    if !args.engine_dirs.is_empty() && args.backend != AiBackend::TensorRt {
        return Err("--engine-dir requires --backend tensorrt".into());
    }
    if args.images.is_empty() && args.synthetic.is_empty() {
        args.images = DEFAULT_IMAGES.iter().map(PathBuf::from).collect();
    }
    if args.models.is_empty() {
        args.models = vec![
            ("realesrgan_anime6b", ModelKind::UpscaleRealEsrganAnime6B),
            ("denoise_realplksr", ModelKind::DenoiseRealplksr),
        ];
    }
    for (_, kind) in &args.models {
        if kind.is_mangajanai() && !args.model_paths.contains_key(kind) {
            return Err(format!(
                "MangaJaNai requires --model-path {}=PATH",
                kind.as_str()
            ));
        }
        if kind.is_mangajanai()
            && args.backend == AiBackend::TensorRt
            && !args.legacy_direct_trt
            && !args.engine_dirs.contains_key(kind)
        {
            return Err(format!(
                "MangaJaNai worker benchmark requires --engine-dir {}=DIR",
                kind.as_str()
            ));
        }
    }
    for kind in args.engine_dirs.keys() {
        if !args.models.iter().any(|(_, model)| model == kind) {
            return Err(format!(
                "--engine-dir model {} is not selected; supply --model-path",
                kind.as_str()
            ));
        }
    }
    Ok(args)
}
fn print_help() {
    println!("GPU footprint measurement: bench_ai --footprint --help\n");
    println!(
        "bench_ai [OPTIONS]\n\n  --image PATH             Input image (repeatable)\n  --synthetic WxH[:alpha]   Fixed-seed gradient/noise input (repeatable)\n  --models a,b,c           Model names\n  --model-path MODEL=PATH  MangaJaNai concrete model and explicit ONNX path (repeatable)\n  --engine-dir MODEL=DIR   MangaJaNai cache (repeatable; requires --backend tensorrt; mandatory for MangaJaNai worker)\n  --ort-verbose            In-process ORT verbose diagnostics on stderr\n  --backend NAME           directml (default), tensorrt, cpu\n  --data-dir DIR           Models/pack/engines/logs; passed to worker\n  --warmup N               Warmup calls [default: 1]\n  --runs N                 Measured calls [default: 3]\n  --tile-size a,b,c         Positive tile-size sweep\n  --target-max-dim N       Use the capped production output route\n  --save-output DIR        Save final PNG (premultiplied diagnostic only)\n  --json PATH              Environment, per-run timings and hashes\n  --legacy-direct-trt      Diagnostic in-process TRT, no worker\n  --help, -h               Show help"
    );
}
struct LoggingShutdown;
impl Drop for LoggingShutdown {
    fn drop(&mut self) {
        mimageviewer::finish_logs();
    }
}
fn exit_with_logs(code: i32) -> ! {
    mimageviewer::finish_logs();
    std::process::exit(code)
}
fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn file_identity(path: &Path) -> Value {
    match hash_file(path) {
        Ok(hash) => json!({"path": path, "sha256": hash}),
        Err(error) => json!({"path": path, "sha256": null, "error": error}),
    }
}
/// Full stored premultiplied bytes including alpha; never derived from a PNG.
fn color_image_hash(image: &egui::ColorImage) -> String {
    let mut hash = Sha256::new();
    for pixel in image.pixels() {
        hash.update(pixel.to_array());
    }
    format!("{:x}", hash.finalize())
}
fn asset_identities(directory: &Path) -> Vec<Value> {
    fn collect(directory: &Path, paths: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    continue;
                }
            }
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                collect(&path, paths);
            } else if metadata.is_file() {
                paths.push(path);
            }
        }
    }
    let mut paths = Vec::new();
    collect(directory, &mut paths);
    paths.sort();
    paths.iter().map(|path| file_identity(path)).collect()
}
/// Local read-only driver inventory; unavailable information remains null.
#[cfg(windows)]
fn gpu_driver_version() -> Option<String> {
    use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};
    let name = mimageviewer::gpu_info::query_primary_gpu_description()?;
    let video = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Video")
        .ok()?;
    for key in video.enum_keys().flatten() {
        let Ok(adapter) = video.open_subkey(format!(r"{key}\0000")) else {
            continue;
        };
        let description = adapter
            .get_value::<String, _>("DriverDesc")
            .unwrap_or_default();
        if description.eq_ignore_ascii_case(&name) {
            if let Ok(version) = adapter.get_value::<String, _>("DriverVersion") {
                return Some(version);
            }
        }
    }
    None
}
#[cfg(not(windows))]
fn gpu_driver_version() -> Option<String> {
    None
}
fn distribution(values: &[f64]) -> Value {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let count = sorted.len();
    let median = if count % 2 == 0 {
        (sorted[count / 2 - 1] + sorted[count / 2]) / 2.0
    } else {
        sorted[count / 2]
    };
    json!({"min_ms": sorted[0], "median_ms": median, "max_ms": sorted[count-1], "mean_ms": sorted.iter().sum::<f64>() / count as f64})
}
fn call_upscale(
    runtime: &AiRuntime,
    model: ModelKind,
    model_path: &std::path::Path,
    image: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
    tile: Option<u32>,
    max_dim: Option<u32>,
    source: Option<&TrtModelSource>,
    legacy_engine_dir: Option<&Path>,
) -> Result<(egui::ColorImage, UpscaleTimings), mimageviewer::ai::AiError> {
    let model = if let Some(engine_dir) = legacy_engine_dir {
        upscale::PreparedModel::prepare_with_backend(
            model,
            model_path.to_path_buf(),
            runtime.active_backend().effective,
            cancel,
            || runtime.trt_route_or_begin(model, source, cancel),
            |path| {
                // Every run uses the same immutable explicit-path mappings.
                // Re-acquire the cached diagnostic session and keep its lease.
                if runtime.is_loaded(model) {
                    runtime.acquire_model(model, path)
                } else {
                    runtime.acquire_model_with_trt_engine_dir(model, path, engine_dir)
                }
                .map(Some)
            },
        )?
    } else {
        upscale::PreparedModel::prepare_with_source(
            runtime,
            model,
            model_path.to_path_buf(),
            source,
            cancel,
        )?
    };
    match max_dim {
        Some(max_dim) => {
            upscale::upscale_with_timings_to_max_dim(runtime, model, image, cancel, tile, max_dim)
        }
        None => upscale::upscale_with_timings(runtime, model, image, cancel, tile),
    }
}
fn main() {
    let raw: Vec<_> = std::env::args().skip(1).collect();
    if raw.iter().any(|arg| arg == "--footprint") {
        if let Err(error) = footprint::run(raw) {
            eprintln!("ERROR: {error}");
            std::process::exit(1);
        }
        return;
    }
    // Publish the resolved directory before logger, model extraction, or runtime access.
    let args = parse_args();
    // Diagnostic sources use only the explicit files; no GUI add-on state is read.
    // The legacy route deliberately has no worker source and keeps in-process TRT.
    let mut trt_sources = HashMap::new();
    if args.backend == AiBackend::TensorRt && !args.legacy_direct_trt {
        for (_, kind) in &args.models {
            if kind.is_mangajanai() {
                let source = TrtModelSource::for_worker_diagnostic(
                    *kind,
                    args.model_paths[kind].clone(),
                    args.engine_dirs[kind].clone(),
                )
                .unwrap_or_else(|error| {
                    eprintln!("ERROR: {}: {error}", kind.as_str());
                    std::process::exit(1);
                });
                trt_sources.insert(*kind, source);
            }
        }
    }
    if args.ort_verbose {
        mimageviewer::ai::runtime::enable_ort_verbose_logging()
            .expect("enable ORT verbose logging");
        eprintln!("ORT verbose diagnostics for the in-process runtime are written to stderr");
    }
    mimageviewer::data_dir::init();
    let parent_data_dir = mimageviewer::data_dir::get();
    std::fs::create_dir_all(&parent_data_dir).expect("create data dir");
    let parent_data_dir = std::fs::canonicalize(parent_data_dir).expect("resolve parent data dir");
    let _logs = LoggingShutdown;
    mimageviewer::logger::init();
    println!(
        "bench_ai: backend={} warmup={} runs={} data_dir={}",
        args.backend.as_str(),
        args.warmup,
        args.runs,
        parent_data_dir.display()
    );
    let startup = Instant::now();
    model_manager::ensure_models_extracted();
    let manager = model_manager::ModelManager::new();
    if args.data_dir.is_some()
        && let Err(message) = manager.prepare_cli_models()
    {
        eprintln!("{message}");
        exit_with_logs(1);
    }
    // Missing HQ data is reported before DLL/GPU/worker initialization.
    for (_, kind) in &args.models {
        if !args.model_paths.contains_key(kind)
            && let Err(message) = manager.require_model_path(*kind)
        {
            eprintln!("{message}");
            exit_with_logs(1);
        }
    }
    let bench_exe = std::env::current_exe().expect("current_exe");
    let worker_exe = if args.backend == AiBackend::TensorRt && !args.legacy_direct_trt {
        let path = bench_exe
            .parent()
            .expect("exe parent")
            .join("mimageviewer-core.exe");
        if !path.is_file() {
            eprintln!("ERROR: worker executable missing: {}", path.display());
            exit_with_logs(1);
        }
        Some(path)
    } else {
        None
    };
    let runtime = if let Some(exe) = &worker_exe {
        AiRuntime::new_with_backend_and_worker_exe(AiBackend::DirectMl, exe.clone())
    } else {
        AiRuntime::new_with_backend(args.backend)
    }
    .expect("initialize runtime");
    let runtime = Arc::new(runtime);
    let mut worker_data_dir = None;
    let mut worker_start_ms = None;
    if worker_exe.is_some() {
        let t0 = Instant::now();
        let lifecycle = runtime.trt_worker_lifecycle();
        lifecycle.select_backend(AiBackend::TensorRt);
        let actual = lifecycle
            .wait_for_diagnostic_start(Duration::from_secs(60))
            .and_then(|()| lifecycle.diagnostic_data_dir())
            .and_then(|path| {
                std::fs::canonicalize(path).map_err(|e| format!("resolve worker data dir: {e}"))
            });
        match actual {
            Ok(actual) if actual == parent_data_dir => {
                println!("worker data_dir verified: {}", actual.display());
                worker_data_dir = Some(actual);
                worker_start_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
            }
            Ok(actual) => {
                eprintln!(
                    "ERROR: worker data dir mismatch: parent={} worker={}; no model measurement started",
                    parent_data_dir.display(),
                    actual.display()
                );
                exit_with_logs(1);
            }
            Err(error) => {
                eprintln!(
                    "ERROR: worker isolation handshake failed: {error}; no model measurement started"
                );
                exit_with_logs(1);
            }
        }
    }
    let active = runtime.active_backend();
    println!(
        "main runtime: requested={:?} effective={:?} dll={}",
        active.requested,
        active.effective,
        active.dll_path.display()
    );
    let mut model_loads = Vec::new();
    let mut resolved_model_paths = std::collections::HashMap::new();
    for (label, model) in &args.models {
        let path = args
            .model_paths
            .get(model)
            .cloned()
            .or_else(|| {
                if model.is_mangajanai() {
                    None
                } else {
                    manager.model_path(*model)
                }
            })
            .unwrap_or_else(|| {
                eprintln!("model file not found: {label}");
                exit_with_logs(1);
            });
        let t0 = Instant::now();
        model
            .pipeline_scale()
            .unwrap_or_else(|e| panic!("model {label}: {e}"));
        assert!(path.is_file(), "model not found: {}", path.display());
        resolved_model_paths.insert(*model, path.clone());
        let path_check_ms = t0.elapsed().as_secs_f64() * 1000.0;
        model_loads.push((*label, path, path_check_ms));
    }
    let startup_and_path_check_ms = startup.elapsed().as_secs_f64() * 1000.0;
    let model_files: Vec<_> = model_loads
        .into_iter()
        .map(|(label, path, path_check_ms)| {
            json!({"model": label, "file": file_identity(&path), "parent_load_ms": null, "path_check_ms": path_check_ms, "model_preparation": "per_request"})
        })
        .collect();
    if let Some(dir) = &args.save_output {
        std::fs::create_dir_all(dir).expect("create output directory");
    }
    // Keep decoded/generated inputs alive throughout every warmup and measured call.
    let mut inputs = Vec::new();
    let mut errors = Vec::new();
    for path in &args.images {
        let result = if mimageviewer::raw_format::is_raw_path(path) {
            image::open(path)
        } else {
            mimageviewer::image_decode::decode(
                mimageviewer::image_decode::Source::Path(path),
                mimageviewer::avif_decoder::Workload::Background,
                false,
                None,
            )
            .map(|decoded| decoded.image)
        };
        match result {
            Ok(image) => inputs.push((path.display().to_string(), image, file_identity(path))),
            Err(error) => {
                eprintln!("skip {}: {error}", path.display());
                errors.push(json!({"image": path, "error": error.to_string()}));
            }
        }
    }
    for spec in &args.synthetic {
        let image = spec.image();
        let input_hash = format!("{:x}", Sha256::digest(image.as_bytes()));
        inputs.push((spec.name(), image, json!({"kind": "synthetic_v1", "width": spec.width, "height": spec.height, "alpha": spec.alpha, "seed": SYNTHETIC_SEED, "sha256": input_hash})));
    }
    let sweep = if args.tile_sizes.is_empty() {
        vec![None]
    } else {
        args.tile_sizes.iter().copied().map(Some).collect()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let mut records = Vec::new();
    for (name, image, identity) in &inputs {
        for (label, model) in &args.models {
            for &tile in &sweep {
                println!(
                    "image={name} {}x{} model={label} tile={tile:?} target_max_dim={:?}",
                    image.width(),
                    image.height(),
                    args.target_max_dim
                );
                let mut warmup_ms = Vec::new();
                let mut warmup_records = Vec::new();
                let mut baseline: Option<([usize; 2], String)> = None;
                let mut failure = None;
                for warmup in 0..args.warmup {
                    let t0 = Instant::now();
                    match call_upscale(
                        &runtime,
                        *model,
                        &resolved_model_paths[model],
                        image,
                        &cancel,
                        tile,
                        args.target_max_dim,
                        trt_sources.get(model),
                        args.engine_dirs
                            .get(model)
                            .filter(|_| args.legacy_direct_trt)
                            .map(PathBuf::as_path),
                    ) {
                        Ok((output, timings)) => {
                            let caller_ms = t0.elapsed().as_secs_f64() * 1000.0;
                            warmup_ms.push(caller_ms);
                            warmup_records.push(run_record(
                                "warmup",
                                warmup + 1,
                                &output,
                                &timings,
                                caller_ms,
                                &mut baseline,
                            ));
                        }
                        Err(error) => {
                            failure = Some(error.to_string());
                            break;
                        }
                    }
                }
                let mut run_records = Vec::new();
                let mut caller_totals = Vec::new();
                let mut internal_totals = Vec::new();
                let mut last_output = None;
                if failure.is_none() {
                    for run in 0..args.runs {
                        let t0 = Instant::now();
                        let result = call_upscale(
                            &runtime,
                            *model,
                            &resolved_model_paths[model],
                            image,
                            &cancel,
                            tile,
                            args.target_max_dim,
                            trt_sources.get(model),
                            args.engine_dirs
                                .get(model)
                                .filter(|_| args.legacy_direct_trt)
                                .map(PathBuf::as_path),
                        );
                        // End the caller clock before hashing, serialization, or result destruction.
                        let caller_ms = t0.elapsed().as_secs_f64() * 1000.0;
                        match result {
                            Ok((output, timings)) => {
                                run_records.push(run_record(
                                    "measured",
                                    run + 1,
                                    &output,
                                    &timings,
                                    caller_ms,
                                    &mut baseline,
                                ));
                                caller_totals.push(caller_ms);
                                internal_totals.push(timings.total_ms);
                                if args.save_output.is_some() && run + 1 == args.runs {
                                    last_output = Some(output);
                                }
                            }
                            Err(error) => {
                                failure = Some(error.to_string());
                                break;
                            }
                        }
                    }
                }
                if let Some(error) = &failure {
                    eprintln!("  failed: {error}");
                    errors.push(
                        json!({"image": name, "model": label, "tile_size": tile, "error": error}),
                    );
                }
                if let (Some(dir), Some(output)) = (&args.save_output, &last_output) {
                    let stem = Path::new(name)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("image");
                    let path = dir.join(format!(
                        "{stem}__{label}__tile{}__max{}.png",
                        tile.map_or_else(|| "default".into(), |n| n.to_string()),
                        args.target_max_dim
                            .map_or_else(|| "full".into(), |n| n.to_string())
                    ));
                    if let Err(error) = save_color_image_png(output, &path) {
                        errors.push(json!({"save_output": path, "error": error}));
                    }
                }
                let totals = if caller_totals.is_empty() {
                    Value::Null
                } else {
                    distribution(&caller_totals)
                };
                let internal = if internal_totals.is_empty() {
                    Value::Null
                } else {
                    distribution(&internal_totals)
                };
                let mismatch = warmup_records
                    .iter()
                    .chain(&run_records)
                    .any(|run| run["matches_first_run"] == false);
                let interval_summary = interval_distributions(&run_records);
                println!("  caller wall distribution: {totals} output_mismatch={mismatch}");
                records.push(json!({"image": name, "input": identity, "image_w": image.width(), "image_h": image.height(), "model": label, "tile_size_override": tile, "target_max_dim": args.target_max_dim, "route": if args.target_max_dim.is_some() { "capped" } else { "full" }, "warmup": args.warmup, "warmup_caller_ms": warmup_ms, "warmup_records": warmup_records, "interval_distributions": interval_summary, "runs": run_records.len(), "requested_runs": args.runs, "output_mismatch": mismatch, "error": failure, "caller_wall": totals, "internal_total": internal, "run_records": run_records}));
            }
        }
    }
    let pack = tensorrt_pack::pack_dir();
    let pack_manifest = std::fs::read_to_string(tensorrt_pack::install_sentinel_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
    let dll_files: Vec<_> = std::fs::read_dir(bench_exe.parent().expect("exe directory"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dll"))
        })
        .map(|path| file_identity(&path))
        .collect();
    let summary = json!({
        "schema_version": 2, "benchmark": "upscale_926_stage0", "backend": args.backend.as_str(), "legacy_direct_trt": args.legacy_direct_trt,
        "tensorrt_fp16": args.backend == AiBackend::TensorRt, "warmup": args.warmup, "runs": args.runs,
        "environment": {
            "bench_executable": file_identity(&bench_exe), "worker_executable": worker_exe.as_deref().map(file_identity),
            "parent_data_dir": parent_data_dir, "worker_data_dir": worker_data_dir,
            "worker_data_dir_verified": worker_exe.is_some() && worker_data_dir.is_some(), "explicit_data_dir": args.data_dir.is_some(),
            "main_backend_effective": active.effective.as_str(), "main_fallback_reason": active.fallback_reason,
            "runtime_dll": file_identity(&active.dll_path), "sibling_dlls": dll_files,
            "tensorrt_pack": {"path": pack, "manifest": pack_manifest, "expected_version": tensorrt_pack::EXPECTED_TRT_PACK_VERSION, "files": asset_identities(&pack)},
            "engine_cache": {"path": tensorrt_pack::engine_cache_dir(), "files": asset_identities(&tensorrt_pack::engine_cache_dir())},
            "model_files": model_files, "gpu_name_dxgi": mimageviewer::gpu_info::query_primary_gpu_description(),
            "gpu_vram_bytes_dxgi": mimageviewer::gpu_info::query_primary_gpu_vram_bytes(),
            "gpu_driver": gpu_driver_version(), "gpu_driver_source": "local registry, primary DXGI adapter name match; null if unavailable",
            "logical_cores": std::thread::available_parallelism().ok().map(|n| n.get()),
            "ort_intra_threads": 4, "ort_inter_threads": "runtime default", "rayon_num_threads": std::env::var("RAYON_NUM_THREADS").ok(),
            "rayon_threads": rayon::current_num_threads(), "miv_trt_bench_loop": std::env::var("MIV_TRT_BENCH_LOOP").ok(),
            "build": {"package_version": env!("CARGO_PKG_VERSION"), "debug_assertions": cfg!(debug_assertions), "portable": cfg!(feature = "portable"), "arch": std::env::consts::ARCH, "os": std::env::consts::OS},
            "worker_start_ms": worker_start_ms, "startup_and_parent_model_load_ms": null, "startup_and_path_check_ms": startup_and_path_check_ms
        }, "records": records, "errors": errors
    });
    if let Some(path) = &args.json_output {
        if let Err(error) = std::fs::write(
            path,
            serde_json::to_vec_pretty(&summary).expect("serialize summary"),
        ) {
            eprintln!("ERROR: JSON write {}: {error}", path.display());
            exit_with_logs(1);
        }
        println!("JSON summary written: {}", path.display());
    }
    let mismatched = records
        .iter()
        .any(|record| record["output_mismatch"] == true);
    if !errors.is_empty() || mismatched || records.is_empty() {
        exit_with_logs(1);
    }
}
/// Each map is a distinct clock domain. Never sum worker or blender into wall time.
fn tile_exclusive(t: &UpscaleTimings) -> Value {
    let sum = |field: fn(&upscale::TileTiming) -> f64| t.tiles.iter().map(field).sum::<f64>();
    json!({
        "extract_ms": sum(|t| t.extract_ms), "model_load_ms": sum(|t| t.model_load_ms), "shm_write_ms": sum(|t| t.shm_write_ms),
        "ipc_roundtrip_ms": sum(|t| t.ipc_roundtrip_ms), "shm_read_ms": sum(|t| t.shm_read_ms),
        "pool_wait_ms": sum(|t| t.pool_wait_ms),
        "tensor_build_ms": sum(|t| if t.route == "trt" { 0.0 } else { t.tensor_build_ms }),
        "session_run_ms": sum(|t| if t.route == "trt" { 0.0 } else { t.session_run_ms }),
        "tensor_extract_ms": sum(|t| if t.route == "trt" { 0.0 } else { t.tensor_extract_ms }),
        "post_copy_ms": sum(|t| t.post_copy_ms), "send_wait_ms": sum(|t| t.send_wait_ms),
        "progress_ms": sum(|t| t.progress_ms), "accounted_ms": sum(|t| t.accounted_ms())
    })
}
fn run_record(
    phase: &str,
    run: usize,
    output: &egui::ColorImage,
    t: &UpscaleTimings,
    caller_ms: f64,
    baseline: &mut Option<([usize; 2], String)>,
) -> Value {
    let hash = color_image_hash(output);
    let same = baseline
        .as_ref()
        .is_none_or(|(size, baseline_hash)| *size == output.resolution() && *baseline_hash == hash);
    if baseline.is_none() {
        *baseline = Some((output.resolution(), hash.clone()));
    }
    let incomplete = t.unaccounted_ms.abs() > t.total_ms * 0.03;
    let exclusive = tile_exclusive(t);
    println!(
        "  {phase}={run} output={}x{} sha256={} match={} total={:.3} caller={:.3} delta={:+.3} unaccounted={:+.3}{}",
        output.resolution()[0],
        output.resolution()[1],
        hash,
        same,
        t.total_ms,
        caller_ms,
        caller_ms - t.total_ms,
        t.unaccounted_ms,
        if incomplete { " [accounting >3%]" } else { "" }
    );
    println!(
        "    disjoint: prep={:.3} alpha={:.3} tiles={:.3} blend_wait={:.3} finalize={:.3} cleanup={:.3}",
        t.prep_ms,
        t.alpha_ms,
        exclusive["accounted_ms"].as_f64().unwrap(),
        t.blend_wait_ms,
        t.finalize_ms,
        t.cleanup_ms
    );
    println!(
        "    prep detail: rgb={:.3} alloc={:.3} scale_detect={:.3} hit={}; parallel convert={:.3} blend={:.3} (excluded from wall sum)",
        t.prep_rgb_ms,
        t.alloc_ms,
        t.scale_detect_ms,
        t.scale_detect_hit,
        t.convert_ms_sum,
        t.blend_ms_sum
    );
    println!("    tile exclusive intervals: {exclusive}");
    let timing_json = serde_json::to_value(t).expect("serialize timings");
    let routes: Vec<_> = t.tiles.iter().enumerate().map(|(index, tile)| json!({"tile": index, "route": tile.route, "fallback": tile.route.contains("fallback")})).collect();
    let worker: Vec<_> = t.tiles.iter().enumerate().map(|(index, tile)| json!({"tile": index, "read_input_ms": tile.read_input_ms, "tensor_build_ms": tile.worker_tensor_build_ms, "session_run_ms": tile.worker_session_run_ms, "extract_and_write_ms": tile.extract_and_write_ms})).collect();
    json!({"phase": phase, "run": run, "output_w": output.resolution()[0], "output_h": output.resolution()[1], "output_sha256_premultiplied_rgba": hash, "matches_first_run": same, "caller_wall_ms": caller_ms, "caller_minus_internal_ms": caller_ms-t.total_ms, "accounting_incomplete": incomplete, "tile_routes": routes, "tile_exclusive": exclusive, "worker_within_ipc": worker, "parallel_blender": {"convert_ms_sum": t.convert_ms_sum, "blend_ms_sum": t.blend_ms_sum}, "timings": timing_json})
}
fn interval_distributions(runs: &[Value]) -> Value {
    fn map_fields(runs: &[Value], category: &str, fields: &[&str]) -> Value {
        let mut result = serde_json::Map::new();
        for &field in fields {
            let values: Vec<_> = runs
                .iter()
                .filter_map(|run| run[category][field].as_f64())
                .collect();
            if !values.is_empty() {
                result.insert(field.into(), distribution(&values));
            }
        }
        Value::Object(result)
    }
    let wall = map_fields(
        runs,
        "timings",
        &[
            "total_ms",
            "prep_ms",
            "alpha_ms",
            "blend_wait_ms",
            "finalize_ms",
            "cleanup_ms",
            "unaccounted_ms",
        ],
    );
    let prep_detail = map_fields(
        runs,
        "timings",
        &["prep_rgb_ms", "alloc_ms", "scale_detect_ms"],
    );
    let tile_exclusive = map_fields(
        runs,
        "tile_exclusive",
        &[
            "accounted_ms",
            "extract_ms",
            "model_load_ms",
            "shm_write_ms",
            "ipc_roundtrip_ms",
            "shm_read_ms",
            "pool_wait_ms",
            "tensor_build_ms",
            "session_run_ms",
            "tensor_extract_ms",
            "post_copy_ms",
            "send_wait_ms",
            "progress_ms",
        ],
    );
    let blender = map_fields(
        runs,
        "parallel_blender",
        &["convert_ms_sum", "blend_ms_sum"],
    );
    let mut worker = serde_json::Map::new();
    for field in [
        "read_input_ms",
        "tensor_build_ms",
        "session_run_ms",
        "extract_and_write_ms",
    ] {
        // Sum per run before comparing distributions; null means unavailable, not zero.
        let values: Vec<_> = runs
            .iter()
            .filter_map(|run| {
                let values: Vec<_> = run["worker_within_ipc"]
                    .as_array()?
                    .iter()
                    .filter_map(|tile| tile[field].as_f64())
                    .collect();
                (!values.is_empty()).then(|| values.iter().sum::<f64>())
            })
            .collect();
        if !values.is_empty() {
            worker.insert(field.into(), distribution(&values));
        }
    }
    json!({"wall": wall, "prep_detail_within_prep": prep_detail, "tile_exclusive": tile_exclusive, "worker_within_ipc": worker, "parallel_blender": blender})
}

fn save_color_image_png(img: &egui::ColorImage, path: &std::path::Path) -> Result<(), String> {
    let w = img.resolution()[0] as u32;
    let h = img.resolution()[1] as u32;
    let mut rgba = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let c = img.pixels()[(y as usize) * (w as usize) + (x as usize)];
            rgba.put_pixel(x, y, image::Rgba([c.r(), c.g(), c.b(), c.a()]));
        }
    }
    rgba.save(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upscale_926_synthetic_is_deterministic_and_alpha_is_explicit() {
        let spec = Synthetic::parse("17x13:alpha").unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(spec.image().as_bytes())),
            "3bb3afb0ca75166e2c2eb5dc7aea514cfd5ac0946cedf761c7a2848cc67fd9b8"
        );
        assert_eq!(spec.image().color(), image::ColorType::Rgba8);
        assert_eq!(
            Synthetic::parse("17x13").unwrap().image().color(),
            image::ColorType::Rgb8
        );
        assert_eq!(spec.image().to_rgba8().get_pixel(0, 0)[3], 0);
        assert_eq!(spec.image().to_rgba8().get_pixel(16, 12)[3], 255);
        for bad in ["0x1", "1x0", "1x1:other", "1", "1x1:alpha:alpha"] {
            assert!(Synthetic::parse(bad).is_err());
        }
    }
    #[test]
    fn upscale_926_output_hash_covers_alpha_and_all_pixels() {
        let mut image = egui::ColorImage::new(
            [2, 1],
            vec![egui::Color32::from_rgba_premultiplied(10, 20, 30, 40); 2],
        );
        let baseline = color_image_hash(&image);
        image.pixels_mut()[1] = egui::Color32::from_rgba_premultiplied(10, 20, 30, 41);
        assert_ne!(baseline, color_image_hash(&image));
        image.pixels_mut()[1] = egui::Color32::from_rgba_premultiplied(11, 20, 30, 40);
        assert_ne!(baseline, color_image_hash(&image));
    }
    #[test]
    fn upscale_926_distribution_uses_middle_pair_for_even_count() {
        assert_eq!(distribution(&[4.0, 1.0, 2.0, 3.0])["median_ms"], 2.5);
        assert_eq!(distribution(&[3.0, 1.0, 2.0])["median_ms"], 2.0);
    }
    #[test]
    fn upscale_926_interval_distributions_keep_nested_clocks_separate() {
        let runs = vec![
            json!({"timings": {"total_ms": 20.0, "prep_ms": 1.0, "alpha_ms": 2.0, "unaccounted_ms": -0.5}, "tile_exclusive": {"accounted_ms": 12.0, "pool_wait_ms": 2.0, "ipc_roundtrip_ms": 9.0}, "worker_within_ipc": [{"session_run_ms": 6.0}, {"session_run_ms": 2.0}], "parallel_blender": {"convert_ms_sum": 10.0, "blend_ms_sum": 30.0}}),
            json!({"timings": {"total_ms": 30.0, "prep_ms": 2.0, "alpha_ms": 4.0, "unaccounted_ms": 0.5}, "tile_exclusive": {"accounted_ms": 18.0, "pool_wait_ms": 3.0, "ipc_roundtrip_ms": 14.0}, "worker_within_ipc": [{"session_run_ms": 10.0}], "parallel_blender": {"convert_ms_sum": 20.0, "blend_ms_sum": 50.0}}),
        ];
        let stats = interval_distributions(&runs);
        assert_eq!(stats["wall"]["total_ms"]["median_ms"], 25.0);
        assert_eq!(stats["wall"]["unaccounted_ms"]["min_ms"], -0.5);
        assert_eq!(stats["tile_exclusive"]["accounted_ms"]["median_ms"], 15.0);
        assert_eq!(stats["tile_exclusive"]["pool_wait_ms"]["median_ms"], 2.5);
        assert_eq!(
            stats["worker_within_ipc"]["session_run_ms"]["median_ms"],
            9.0
        );
        assert_eq!(stats["parallel_blender"]["blend_ms_sum"]["median_ms"], 40.0);
        assert_eq!(
            stats["parallel_blender"]["convert_ms_sum"]["median_ms"],
            15.0
        );
        assert!(stats["wall"].get("blend_ms_sum").is_none());
        assert!(stats["wall"].get("convert_ms_sum").is_none());
        assert!(stats["tile_exclusive"].get("convert_ms").is_none());
        assert!(stats["worker_within_ipc"].get("read_input_ms").is_none());
    }
}
