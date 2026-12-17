//! Isolated, development-only MangaJaNai / standard TensorRT engine builder (no GUI/worker).
use mimageviewer::ai::{
    AiBackend, AiError, ModelKind, model_catalog, runtime, trt_engine_table, upscale,
};
use mimageviewer::mangajanai_addon::MODELS;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug)]
struct Args {
    data_dir: PathBuf,
    onnx_dir: PathBuf,
    out: PathBuf,
    models: Vec<SelectedModel>,
}

#[derive(Debug, Clone, Copy)]
struct SelectedModel {
    kind: ModelKind,
    filename: &'static str,
}

fn select_model(name: &str) -> Result<SelectedModel, String> {
    if let Some(entry) = MODELS.iter().find(|entry| entry.kind.as_str() == name) {
        return Ok(SelectedModel {
            kind: entry.kind,
            filename: entry.filename,
        });
    }
    let entry = trt_engine_table::ENGINES
        .iter()
        .find(|entry| entry.kind.as_str() == name)
        .ok_or_else(|| format!("Unknown concrete model: {name}"))?;
    let model = model_catalog::builtin(entry.kind).ok_or("Missing catalog entry")?;
    let filename = match model.location {
        model_catalog::ModelLocation::Embedded(name)
        | model_catalog::ModelLocation::HqPack(name)
        | model_catalog::ModelLocation::HqPackExtra(name) => name,
        model_catalog::ModelLocation::User(_) => return Err("Expected builtin ONNX".into()),
    };
    Ok(SelectedModel {
        kind: entry.kind,
        filename,
    })
}

fn model_output(root: &Path, kind: ModelKind) -> PathBuf {
    if trt_engine_table::entry(kind).is_some() {
        root.join(kind.as_str())
    } else {
        root.to_owned()
    }
}

fn validate_onnx(kind: ModelKind, actual: &FileSummary) -> Result<(), String> {
    let Some(model) = model_catalog::builtin(kind) else {
        return Ok(());
    };
    let (bytes, sha256) = if let Some(identity) = model.download {
        (identity.bytes, identity.sha256.to_owned())
    } else {
        #[cfg(not(feature = "portable"))]
        {
            if model.embedded_bytes.is_empty() {
                return Err("Missing embedded ONNX identity".into());
            }
            (
                model.embedded_bytes.len() as u64,
                format!("{:x}", Sha256::digest(model.embedded_bytes)),
            )
        }
        #[cfg(feature = "portable")]
        return Err("Embedded ONNX identity requires a non-portable builder".into());
    };
    if actual.bytes != bytes || actual.sha256 != sha256 {
        return Err(format!("ONNX identity mismatch: {}", kind.as_str()));
    }
    Ok(())
}

fn validate_artifact_names(
    kind: ModelKind,
    engine: &FileSummary,
    profile: Option<&FileSummary>,
) -> Result<(), String> {
    if let Some(entry) = trt_engine_table::entry(kind) {
        if engine.filename != entry.engine_filename
            || profile.map(|p| p.filename.as_str()) != entry.profile_filename
        {
            return Err(format!("Engine/profile name mismatch: {}", kind.as_str()));
        }
    }
    Ok(())
}

fn parse_args(raw: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut data_dir = None;
    let mut onnx_dir = None;
    let mut out = None;
    let mut models = None;
    let mut seen = HashSet::new();
    let mut raw = raw.into_iter();
    while let Some(arg) = raw.next() {
        if arg == "--tile" || arg.starts_with("--tile=") {
            return Err("--tile is no longer supported; input size is fixed by the model".into());
        }
        if !seen.insert(arg.clone()) {
            return Err(format!("Repeated argument: {arg}"));
        }
        let value = raw
            .next()
            .ok_or_else(|| format!("{arg} requires a value"))?;
        if value.is_empty() || value.starts_with("--") {
            return Err(format!("{arg} requires a nonempty value"));
        }
        match arg.as_str() {
            "--data-dir" => data_dir = Some(PathBuf::from(value)),
            "--onnx-dir" => onnx_dir = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--models" => {
                let mut selected = Vec::new();
                let mut kinds = HashSet::new();
                for name in value.split(',').map(str::trim) {
                    let entry = select_model(name)?;
                    if !kinds.insert(entry.kind) {
                        return Err(format!("Duplicate model: {name}"));
                    }
                    selected.push(entry);
                }
                models = Some(selected);
            }
            _ => return Err(format!("Unknown argument: {arg}")),
        }
    }
    let mut models = models.unwrap_or_else(|| {
        MODELS
            .iter()
            .map(|entry| SelectedModel {
                kind: entry.kind,
                filename: entry.filename,
            })
            .collect()
    });
    // Keep flat MangaJaNai output free of directories until all Manga models finish.
    models.sort_by_key(|entry| trt_engine_table::entry(entry.kind).is_some());
    Ok(Args {
        data_dir: data_dir.ok_or("--data-dir is required; the default profile is forbidden")?,
        onnx_dir: onnx_dir.ok_or("--onnx-dir is required")?,
        out: out.ok_or("--out is required")?,
        models,
    })
}

fn absolute_normalized(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut result = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            _ => result.push(component.as_os_str()),
        }
    }
    Ok(result)
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("//?/")
        .trim_end_matches('/')
        .to_lowercase()
}

fn reject_default_data_dir(path: &Path, forbidden: &[PathBuf]) -> Result<(), String> {
    let key = path_key(&absolute_normalized(path)?);
    for default in forbidden {
        let default_key = path_key(&absolute_normalized(default)?);
        if key == default_key || key.starts_with(&format!("{default_key}/")) {
            return Err("--data-dir must be outside the default mImageViewer profile".into());
        }
    }
    Ok(())
}

/// Resolve existing ancestors too, so a junction/alias cannot hide the real profile.
/// The textual default check happens first and never opens the default directory.
fn isolated_data_dir(path: &Path, forbidden: &[PathBuf]) -> Result<PathBuf, String> {
    let path = absolute_normalized(path)?;
    reject_default_data_dir(&path, forbidden)?;
    let resolved = resolve_existing_ancestor(&path)?;
    reject_default_data_dir(&resolved, forbidden)?;
    Ok(resolved)
}

fn resolve_existing_ancestor(path: &Path) -> Result<PathBuf, String> {
    match std::fs::canonicalize(path) {
        Ok(path) => Ok(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = path.parent().ok_or_else(|| e.to_string())?;
            let name = path.file_name().ok_or_else(|| e.to_string())?;
            Ok(resolve_existing_ancestor(parent)?.join(name))
        }
        Err(e) => Err(format!("Resolve {}: {e}", path.display())),
    }
}

fn prepare_empty_output(path: &Path) -> Result<(), String> {
    match std::fs::read_dir(path) {
        Ok(mut entries) => match entries.next() {
            None => Ok(()),
            Some(Ok(_)) => {
                Err("--out must be nonexistent or empty (including hidden files)".into())
            }
            Some(Err(e)) => Err(e.to_string()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(path).map_err(|e| e.to_string())
        }
        Err(e) => Err(format!("Read --out: {e}")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct FileSummary {
    filename: String,
    bytes: u64,
    sha256: String,
}

fn file_summary(path: &Path) -> Result<FileSummary, String> {
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Non-UTF8 filename")?
        .to_owned();
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("Open {}: {e}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    let mut bytes = 0;
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        hash.update(&buffer[..count]);
    }
    Ok(FileSummary {
        filename,
        bytes,
        sha256: format!("{:x}", hash.finalize()),
    })
}

type Files = BTreeMap<String, FileSummary>;

/// Snapshot the entire output, including siblings from mixed model selections.
fn snapshot_output(root: &Path) -> Result<Files, String> {
    fn visit(root: &Path, dir: &Path, files: &mut Files) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            let path = entry.path();
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if std::fs::symlink_metadata(&path)
                    .map_err(|e| e.to_string())?
                    .file_attributes()
                    & 0x400
                    != 0
                {
                    return Err(format!("Reparse point in output: {}", path.display()));
                }
            }
            if ty.is_dir() {
                visit(root, &path, files)?;
            } else if ty.is_file() {
                let key = path
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/")
                    .to_lowercase();
                if files.insert(key, file_summary(&path)?).is_some() {
                    return Err("Case-insensitive output collision".into());
                }
            } else {
                return Err(format!(
                    "Unexpected linked/non-file output: {}",
                    path.display()
                ));
            }
        }
        Ok(())
    }
    let mut files = Files::new();
    visit(root, root, &mut files)?;
    Ok(files)
}

fn snapshot_model_output(root: &Path, kind: ModelKind) -> Result<Files, String> {
    if trt_engine_table::entry(kind).is_none() {
        for entry in std::fs::read_dir(root).map_err(|e| e.to_string())? {
            if !entry
                .map_err(|e| e.to_string())?
                .file_type()
                .map_err(|e| e.to_string())?
                .is_file()
            {
                return Err("MangaJaNai output must contain only root files".into());
            }
        }
    }
    snapshot_output(root)
}

fn new_artifacts(
    before: &Files,
    after: &Files,
    expected_dir: &Path,
) -> Result<(FileSummary, Option<FileSummary>), String> {
    for (name, info) in before {
        if after.get(name) != Some(info) {
            return Err(format!(
                "Existing output was overwritten, renamed, or removed: {}",
                info.filename
            ));
        }
    }
    for name in after.keys().filter(|name| !before.contains_key(*name)) {
        if Path::new(name).parent() != Some(expected_dir) {
            return Err(format!("Artifact outside expected model directory: {name}"));
        }
    }
    let new: Vec<_> = after
        .iter()
        .filter(|(name, _)| !before.contains_key(*name))
        .map(|(_, info)| info.clone())
        .collect();
    let engines: Vec<_> = new
        .iter()
        .filter(|info| info.filename.to_lowercase().ends_with(".engine"))
        .collect();
    let profiles: Vec<_> = new
        .iter()
        .filter(|info| info.filename.to_lowercase().ends_with(".profile"))
        .collect();
    if engines.len() != 1 || profiles.len() > 1 {
        return Err(format!(
            "Expected exactly one NEW .engine and zero or one NEW .profile; found {} and {}",
            engines.len(),
            profiles.len()
        ));
    }
    Ok((
        (*engines[0]).clone(),
        profiles.first().map(|info| (**info).clone()),
    ))
}

#[derive(Debug, Serialize)]
struct ModelSummary {
    kind: String,
    tile: u32,
    onnx: FileSummary,
    engine: FileSummary,
    profile: Option<FileSummary>,
    elapsed_ms: u64,
}

#[derive(Debug, Serialize)]
struct BuildSummary {
    fp16: bool,
    hardware_compatible: bool,
    builder_optimization_level: u8,
    install_ok: Option<String>,
    created_at: String,
    models: Vec<ModelSummary>,
}

fn build_summary(
    install_ok: Option<String>,
    created_at: String,
    models: Vec<ModelSummary>,
) -> Result<BuildSummary, String> {
    let mut kinds = HashSet::new();
    let mut names = HashSet::new();
    for model in &models {
        if !kinds.insert(&model.kind) {
            return Err(format!("Duplicate model summary: {}", model.kind));
        }
        for file in std::iter::once(&model.engine).chain(model.profile.iter()) {
            if !names.insert(file.filename.to_lowercase()) {
                return Err(format!(
                    "Engine/profile filename collision: {}",
                    file.filename
                ));
            }
        }
    }
    Ok(BuildSummary {
        fp16: runtime::TRT_FP16,
        hardware_compatible: runtime::TRT_HW_COMPAT,
        builder_optimization_level: runtime::TRT_BUILDER_OPT_LEVEL,
        install_ok,
        created_at,
        models,
    })
}

fn utc_timestamp(seconds: u64) -> String {
    let mut days = seconds / 86400;
    let leap = |year: u64| year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let mut year = 1970;
    loop {
        let count = if leap(year) { 366 } else { 365 };
        if days < count {
            break;
        }
        days -= count;
        year += 1;
    }
    let months = [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1;
    for count in months {
        if days < count {
            break;
        }
        days -= count;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}Z",
        days + 1,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn run(mut args: Args) -> Result<(), String> {
    let forbidden = vec![
        PathBuf::from(
            std::env::var_os("APPDATA")
                .ok_or("APPDATA is required to identify the forbidden normal profile")?,
        )
        .join("mimageviewer"),
    ];
    #[cfg(feature = "portable")]
    let forbidden = {
        let mut paths = forbidden;
        paths.push(
            std::env::current_exe()
                .map_err(|e| e.to_string())?
                .parent()
                .ok_or("Missing exe parent")?
                .join("data"),
        );
        paths
    };
    args.data_dir = isolated_data_dir(&args.data_dir, &forbidden)?;
    // Validate all source filenames before loading any DLL or compiling any model.
    for entry in &args.models {
        if !args.onnx_dir.join(entry.filename).is_file() {
            return Err(format!(
                "Missing ONNX: {}",
                args.onnx_dir.join(entry.filename).display()
            ));
        }
        validate_onnx(
            entry.kind,
            &file_summary(&args.onnx_dir.join(entry.filename))?,
        )?;
    }
    prepare_empty_output(&args.out)?;
    let out = std::fs::canonicalize(&args.out).map_err(|e| e.to_string())?;
    mimageviewer::data_dir::DATA_DIR
        .set(args.data_dir.clone())
        .map_err(|_| "data_dir was already initialized")?;
    std::fs::create_dir_all(&args.data_dir).map_err(|e| e.to_string())?;
    mimageviewer::logger::init();
    let runtime =
        runtime::AiRuntime::new_with_backend(AiBackend::TensorRt).map_err(|e| e.to_string())?;
    if runtime.active_backend().effective != AiBackend::TensorRt {
        return Err(format!(
            "TensorRT backend unavailable: {:?}",
            runtime.active_backend()
        ));
    }
    let sentinel = args.data_dir.join("tensorrt/INSTALL_OK");
    let install_ok = match std::fs::read_to_string(sentinel) {
        Ok(raw) => Some(raw),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Read INSTALL_OK: {e}")),
    };
    let mut models = Vec::new();
    for entry in args.models {
        let tile = upscale::model_tile_size(entry.kind, AiBackend::TensorRt);
        let onnx_path = args.onnx_dir.join(entry.filename);
        let onnx = file_summary(&onnx_path)?;
        validate_onnx(entry.kind, &onnx)?;
        let model_out = model_output(&out, entry.kind);
        std::fs::create_dir_all(&model_out).map_err(|e| e.to_string())?;
        let before = snapshot_model_output(&out, entry.kind)?;
        let started = Instant::now();
        let lease = runtime
            .acquire_model_with_trt_engine_dir(entry.kind, &onnx_path, &model_out)
            .map_err(|e| e.to_string())?;
        let inference = runtime.with_typed_session(entry.kind, |session, element_type| {
            if model_catalog::builtin(entry.kind).is_none()
                && element_type != Some(ort::value::TensorElementType::Float16)
            {
                return Err(AiError::Ort(format!(
                    "Expected fp16 MangaJaNai input, got {element_type:?}"
                )));
            }
            let tensor = upscale::tile_input_tensor(
                ndarray::Array4::<f32>::zeros((1, 3, tile as usize, tile as usize)),
                element_type,
            )?;
            let _ = session
                .run(ort::inputs![tensor])
                .map_err(|e| AiError::Ort(format!("Build inference: {e}")))?;
            Ok(())
        });
        drop(lease);
        runtime.unload_model(entry.kind);
        inference.map_err(|e| e.to_string())?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let (engine, profile) = new_artifacts(
            &before,
            &snapshot_model_output(&out, entry.kind)?,
            model_out.strip_prefix(&out).map_err(|e| e.to_string())?,
        )?;
        validate_artifact_names(entry.kind, &engine, profile.as_ref())?;
        println!(
            "[done] {} {} ms {} ({} bytes)",
            entry.kind.as_str(),
            elapsed_ms,
            engine.filename,
            engine.bytes
        );
        models.push(ModelSummary {
            kind: entry.kind.as_str().into(),
            tile,
            onnx,
            engine,
            profile,
            elapsed_ms,
        });
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    let summary = build_summary(install_ok, utc_timestamp(now.as_secs()), models)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out.join("build-summary.json"))
        .map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut file, &summary).map_err(|e| e.to_string())
}

fn main() {
    let raw: Vec<_> = std::env::args().skip(1).collect();
    if raw.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "build_mangajanai_trt --data-dir DIR --onnx-dir DIR --out EMPTY_DIR [--models a,b]\nDefaults to 14 MangaJaNai models; --models also accepts the 7 standard models (mixing allowed; MangaJaNai models run first). Standard outputs use <kind>/ subdirectories. Input size is fixed by the application per model. Requires isolated data; loads DLLs from DIR/tensorrt. No product executable is launched."
        );
        return;
    }
    let result = parse_args(raw).and_then(run);
    mimageviewer::finish_logs();
    if let Err(error) = result {
        eprintln!("[error] {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimageviewer::ai::ModelKind;

    fn args(extra: &[&str]) -> Result<Args, String> {
        parse_args(
            [
                "--data-dir",
                "isolated/data",
                "--onnx-dir",
                "onnx",
                "--out",
                "engines",
            ]
            .into_iter()
            .chain(extra.iter().copied())
            .map(str::to_owned),
        )
    }

    #[test]
    fn builder_args_defaults_and_model_subset() {
        let all = args(&[]).unwrap();
        assert_eq!(all.models.len(), 14);
        let subset = args(&["--models", "mangajanai_2x_1200p,mangajanai_4x_2048p"]).unwrap();
        assert_eq!(
            subset
                .models
                .iter()
                .map(|entry| entry.kind)
                .collect::<Vec<_>>(),
            [MODELS[0].kind, MODELS[13].kind]
        );
    }

    #[test]
    fn builder_args_reject_missing_invalid_and_duplicate_values() {
        assert!(parse_args(Vec::<String>::new()).is_err());
        for extra in [
            vec!["--tile", "256"],
            vec!["--tile", "512"],
            vec!["--tile=512"],
            vec!["--tile", "0"],
            vec!["--tile", "-1"],
            vec!["--tile", "18446744073709551615"],
            vec!["--tile"],
            vec!["--models", ""],
            vec!["--models", "unknown"],
            vec!["--models", "mangajanai_2x_1200p,mangajanai_2x_1200p"],
            vec!["--data-dir", "other"],
            vec!["--unknown", "value"],
        ] {
            assert!(args(&extra).is_err(), "{extra:?}");
        }
        for missing in ["--data-dir", "--onnx-dir", "--out"] {
            let raw = ["--data-dir", "data", "--onnx-dir", "onnx", "--out", "out"]
                .chunks(2)
                .filter(|pair| pair[0] != missing)
                .flatten()
                .map(|s| s.to_string())
                .collect::<Vec<_>>();
            assert!(parse_args(raw).is_err());
        }
    }

    #[test]
    fn builder_rejects_default_data_dir_spellings_and_descendants() {
        let temp = tempfile::tempdir().unwrap();
        let default = temp.path().join("mimageviewer");
        let forbidden = [default.clone()];
        for path in [
            default.clone(),
            default.join("."),
            default.join("../mimageviewer"),
            default.join("isolated"),
        ] {
            assert!(isolated_data_dir(&path, &forbidden).is_err(), "{path:?}");
        }
        let case_variant = PathBuf::from(default.to_string_lossy().to_uppercase());
        assert!(reject_default_data_dir(&case_variant, &forbidden).is_err());
        assert!(isolated_data_dir(&temp.path().join("isolated/data"), &forbidden).is_ok());
        assert!(
            !default.exists(),
            "validation must not create the default profile"
        );
    }

    #[test]
    fn builder_output_must_be_empty_including_non_engine_files() {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        prepare_empty_output(&out).unwrap();
        prepare_empty_output(&out).unwrap();
        std::fs::write(out.join(".hidden"), "keep").unwrap();
        assert!(prepare_empty_output(&out).is_err());
        assert!(prepare_empty_output(&out.join(".hidden")).is_err());
        assert_eq!(std::fs::read(out.join(".hidden")).unwrap(), b"keep");
    }

    #[test]
    fn builder_artifacts_require_one_new_engine_and_optional_profile() {
        let temp = tempfile::tempdir().unwrap();
        let empty = snapshot_output(temp.path()).unwrap();
        assert!(new_artifacts(&empty, &empty, Path::new("")).is_err());
        std::fs::write(temp.path().join("a.engine"), "first").unwrap();
        let one = snapshot_output(temp.path()).unwrap();
        let (engine, profile) = new_artifacts(&empty, &one, Path::new("")).unwrap();
        assert_eq!(engine.filename, "a.engine");
        assert!(profile.is_none());
        assert!(new_artifacts(&one, &one, Path::new("")).is_err());
        std::fs::write(temp.path().join("a.profile"), "profile").unwrap();
        let paired = snapshot_output(temp.path()).unwrap();
        assert!(
            new_artifacts(&empty, &paired, Path::new(""))
                .unwrap()
                .1
                .is_some()
        );
        std::fs::write(temp.path().join("b.profile"), "profile").unwrap();
        assert!(
            new_artifacts(
                &empty,
                &snapshot_output(temp.path()).unwrap(),
                Path::new("")
            )
            .is_err()
        );
        std::fs::write(temp.path().join("b.engine"), "second").unwrap();
        assert!(
            new_artifacts(
                &empty,
                &snapshot_output(temp.path()).unwrap(),
                Path::new("")
            )
            .is_err()
        );
        assert_eq!(
            new_artifacts(
                &paired,
                &snapshot_output(temp.path()).unwrap(),
                Path::new("")
            )
            .unwrap()
            .0
            .filename,
            "b.engine"
        );
    }

    #[test]
    fn builder_artifacts_reject_overwrite_removal_and_case_collisions() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("a.engine"), "first").unwrap();
        let before = snapshot_output(temp.path()).unwrap();
        std::fs::write(temp.path().join("b.engine"), "new").unwrap();
        std::fs::write(temp.path().join("b.profile"), "profile").unwrap();
        let valid = snapshot_output(temp.path()).unwrap();
        assert!(new_artifacts(&before, &valid, Path::new("")).is_ok());
        for mutation in 0..3 {
            let mut after = valid.clone();
            match mutation {
                0 => after.get_mut("a.engine").unwrap().sha256 = "changed".into(),
                1 => {
                    after.remove("a.engine");
                }
                _ => after.get_mut("a.engine").unwrap().filename = "A.engine".into(),
            }
            let err = new_artifacts(&before, &after, Path::new("")).unwrap_err();
            assert!(err.contains("Existing output"));
        }
    }

    fn model(kind: ModelKind, engine_name: &str, profile: bool) -> ModelSummary {
        let file = |filename: &str| FileSummary {
            filename: filename.into(),
            bytes: 5,
            sha256: "abc".into(),
        };
        ModelSummary {
            kind: kind.as_str().into(),
            tile: upscale::model_tile_size(kind, AiBackend::TensorRt),
            onnx: file(
                MODELS
                    .iter()
                    .find(|entry| entry.kind == kind)
                    .unwrap()
                    .filename,
            ),
            engine: file(engine_name),
            profile: profile.then(|| file("a.profile")),
            elapsed_ms: 123,
        }
    }

    #[test]
    fn builder_summary_records_application_tile_for_all_fourteen_models() {
        let models = MODELS
            .iter()
            .enumerate()
            .map(|(index, entry)| model(entry.kind, &format!("{index}.engine"), false))
            .collect();
        let summary = build_summary(None, "date".into(), models).unwrap();
        let value = serde_json::to_value(summary).unwrap();
        assert!(value.get("tile").is_none());
        assert_eq!(value["models"].as_array().unwrap().len(), 14);
        for (index, entry) in MODELS.iter().enumerate() {
            let expected = if index < 7 { 512 } else { 256 };
            assert_eq!(value["models"][index]["kind"], entry.kind.as_str());
            assert_eq!(value["models"][index]["tile"], expected);
            assert_eq!(
                upscale::model_tile_size(entry.kind, AiBackend::TensorRt),
                expected
            );
        }
    }

    #[test]
    fn builder_summary_records_shared_options_hashes_marker_and_null_profile() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("source.onnx");
        std::fs::write(&path, b"abc").unwrap();
        let identity = file_summary(&path).unwrap();
        assert_eq!(identity.bytes, 3);
        assert_eq!(
            identity.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        for marker in [None, Some("{\"version\":3}".into())] {
            let summary = build_summary(
                marker.clone(),
                "2026-12-01T00:00:00Z".into(),
                vec![model(MODELS[0].kind, "a.engine", false)],
            )
            .unwrap();
            let value = serde_json::to_value(summary).unwrap();
            assert!(value.get("tile").is_none());
            assert_eq!(value["models"][0]["tile"], 512);
            assert_eq!(value["fp16"], runtime::TRT_FP16);
            assert_eq!(value["hardware_compatible"], runtime::TRT_HW_COMPAT);
            assert_eq!(
                value["builder_optimization_level"],
                runtime::TRT_BUILDER_OPT_LEVEL
            );
            assert_eq!(value["install_ok"], serde_json::to_value(marker).unwrap());
            assert!(value["models"][0]["profile"].is_null());
            assert_eq!(value["models"][0]["elapsed_ms"], 123);
            assert_eq!(value["models"][0]["onnx"]["filename"], MODELS[0].filename);
        }
        let value = serde_json::to_value(
            build_summary(
                None,
                "date".into(),
                vec![model(MODELS[0].kind, "a.engine", true)],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(value["models"][0]["profile"]["filename"], "a.profile");
    }

    #[test]
    fn builder_summary_rejects_duplicate_model_and_artifact_names() {
        assert!(
            build_summary(
                None,
                "date".into(),
                vec![
                    model(MODELS[0].kind, "a.engine", false),
                    model(MODELS[1].kind, "A.engine", false)
                ]
            )
            .is_err()
        );
        assert!(
            build_summary(
                None,
                "date".into(),
                vec![
                    model(MODELS[0].kind, "a.engine", false),
                    model(MODELS[0].kind, "b.engine", false)
                ]
            )
            .is_err()
        );
        assert!(
            build_summary(
                None,
                "date".into(),
                vec![
                    model(MODELS[0].kind, "a.engine", true),
                    model(MODELS[1].kind, "b.engine", true)
                ]
            )
            .is_err()
        );
    }

    #[test]
    fn builder_utc_dates_include_leap_day() {
        assert_eq!(utc_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_timestamp(1709251199), "2024-02-29T23:59:59Z");
        assert_eq!(utc_timestamp(1709251200), "2024-03-01T00:00:00Z");
    }

    #[test]
    fn builder_args_accept_standard_and_mixed_models() {
        for entry in trt_engine_table::ENGINES {
            let selected = args(&["--models", entry.kind.as_str()]).unwrap();
            assert_eq!(selected.models[0].kind, entry.kind);
            assert_eq!(
                selected.models[0].filename,
                select_model(entry.kind.as_str()).unwrap().filename
            );
        }
        let mixed = args(&[
            "--models",
            "realesr_general_v3,mangajanai_2x_1200p,nomosuni_2x",
        ])
        .unwrap();
        assert_eq!(mixed.models.len(), 3);
        assert_eq!(mixed.models[0].kind, MODELS[0].kind);
        assert!(args(&["--models", "nomosuni_2x,nomosuni_2x"]).is_err());
    }

    #[test]
    fn builder_standard_onnx_rejects_wrong_bytes_and_hash() {
        for entry in trt_engine_table::ENGINES {
            let wrong = FileSummary {
                filename: "wrong.onnx".into(),
                bytes: 0,
                sha256: "bad".into(),
            };
            assert!(validate_onnx(entry.kind, &wrong).is_err());
            let model = model_catalog::builtin(entry.kind).unwrap();
            if let Some(identity) = model.download {
                let mut file = FileSummary {
                    filename: select_model(entry.kind.as_str()).unwrap().filename.into(),
                    bytes: identity.bytes,
                    sha256: identity.sha256.into(),
                };
                assert!(validate_onnx(entry.kind, &file).is_ok());
                file.sha256 = "0".repeat(64);
                assert!(validate_onnx(entry.kind, &file).is_err());
                file.sha256 = identity.sha256.into();
                file.bytes += 1;
                assert!(validate_onnx(entry.kind, &file).is_err());
            }
        }
    }

    #[cfg(not(feature = "portable"))]
    #[test]
    fn builder_embedded_onnx_uses_catalog_bytes() {
        for kind in [
            ModelKind::UpscaleRealEsrGeneralV3,
            ModelKind::UpscaleRealCugan4x,
        ] {
            let model = model_catalog::builtin(kind).unwrap();
            assert!(model.download.is_none());
            let mut file = FileSummary {
                filename: select_model(kind.as_str()).unwrap().filename.into(),
                bytes: model.embedded_bytes.len() as u64,
                sha256: format!("{:x}", Sha256::digest(model.embedded_bytes)),
            };
            assert!(validate_onnx(kind, &file).is_ok());
            file.sha256 = "0".repeat(64);
            assert!(validate_onnx(kind, &file).is_err());
        }
    }

    #[test]
    fn builder_standard_output_layout_and_names() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(model_output(temp.path(), MODELS[0].kind), temp.path());
        for entry in trt_engine_table::ENGINES {
            let dir = model_output(temp.path(), entry.kind);
            assert_eq!(dir, temp.path().join(entry.kind.as_str()));
            std::fs::create_dir_all(&dir).unwrap();
            let before = snapshot_output(temp.path()).unwrap();
            std::fs::write(dir.join(entry.engine_filename), b"engine").unwrap();
            if let Some(name) = entry.profile_filename {
                std::fs::write(dir.join(name), b"profile").unwrap();
            }
            let (mut engine, profile) = new_artifacts(
                &before,
                &snapshot_output(temp.path()).unwrap(),
                Path::new(entry.kind.as_str()),
            )
            .unwrap();
            assert!(validate_artifact_names(entry.kind, &engine, profile.as_ref()).is_ok());
            engine.filename = "wrong.engine".into();
            assert!(validate_artifact_names(entry.kind, &engine, profile.as_ref()).is_err());
            engine.filename = entry.engine_filename.into();
            if entry.profile_filename.is_some() {
                assert!(validate_artifact_names(entry.kind, &engine, None).is_err());
                let mut wrong = profile.unwrap();
                wrong.filename = "wrong.profile".into();
                assert!(validate_artifact_names(entry.kind, &engine, Some(&wrong)).is_err());
            }
        }
    }

    #[test]
    fn builder_standard_summary_records_catalog_tiles_and_artifacts() {
        let models = trt_engine_table::ENGINES
            .iter()
            .map(|entry| {
                let file = |filename: &str| FileSummary {
                    filename: filename.into(),
                    bytes: 3,
                    sha256: "abc".into(),
                };
                ModelSummary {
                    kind: entry.kind.as_str().into(),
                    tile: upscale::model_tile_size(entry.kind, AiBackend::TensorRt),
                    onnx: file(select_model(entry.kind.as_str()).unwrap().filename),
                    engine: file(entry.engine_filename),
                    profile: entry.profile_filename.map(file),
                    elapsed_ms: 0,
                }
            })
            .collect();
        let value =
            serde_json::to_value(build_summary(None, "date".into(), models).unwrap()).unwrap();
        assert_eq!(value["models"].as_array().unwrap().len(), 7);
        for (index, entry) in trt_engine_table::ENGINES.iter().enumerate() {
            let model = &value["models"][index];
            assert_eq!(model["kind"], entry.kind.as_str());
            assert_eq!(
                model["tile"],
                upscale::model_tile_size(entry.kind, AiBackend::TensorRt)
            );
            assert_eq!(model["engine"]["filename"], entry.engine_filename);
            assert_eq!(model["profile"].is_null(), entry.profile_filename.is_none());
        }
    }

    #[test]
    fn builder_rejects_artifacts_in_wrong_or_split_directories() {
        let entry = trt_engine_table::ENGINES[0];
        for (engine_dir, profile_dir) in [
            ("nomosuni_2x", "nomosuni_2x"),
            (entry.kind.as_str(), "nomosuni_2x"),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let before = snapshot_output(temp.path()).unwrap();
            for (dir, name) in [
                (engine_dir, entry.engine_filename),
                (profile_dir, entry.profile_filename.unwrap()),
            ] {
                std::fs::create_dir_all(temp.path().join(dir)).unwrap();
                std::fs::write(temp.path().join(dir).join(name), b"artifact").unwrap();
            }
            let after = snapshot_output(temp.path()).unwrap();
            assert!(new_artifacts(&before, &after, Path::new(entry.kind.as_str())).is_err());
        }
        let temp = tempfile::tempdir().unwrap();
        let before = snapshot_output(temp.path()).unwrap();
        std::fs::create_dir(temp.path().join("nested")).unwrap();
        std::fs::write(temp.path().join("nested/a.engine"), b"engine").unwrap();
        assert!(
            new_artifacts(
                &before,
                &snapshot_output(temp.path()).unwrap(),
                Path::new("")
            )
            .is_err()
        );
        assert!(snapshot_model_output(temp.path(), MODELS[0].kind).is_err());
        std::fs::remove_file(temp.path().join("nested/a.engine")).unwrap();
        assert!(snapshot_model_output(temp.path(), MODELS[0].kind).is_err());
    }

    #[test]
    fn builder_preserves_sibling_files_with_valid_new_artifacts() {
        let old = trt_engine_table::ENGINES[0];
        let new = trt_engine_table::ENGINES[1];
        for mutation in 0..3 {
            let temp = tempfile::tempdir().unwrap();
            let old_dir = temp.path().join(old.kind.as_str());
            std::fs::create_dir_all(&old_dir).unwrap();
            let old_path = old_dir.join(old.engine_filename);
            std::fs::write(&old_path, b"original").unwrap();
            let before = snapshot_output(temp.path()).unwrap();
            let new_dir = temp.path().join(new.kind.as_str());
            std::fs::create_dir_all(&new_dir).unwrap();
            std::fs::write(new_dir.join(new.engine_filename), b"new engine").unwrap();
            std::fs::write(new_dir.join(new.profile_filename.unwrap()), b"new profile").unwrap();
            assert!(
                new_artifacts(
                    &before,
                    &snapshot_output(temp.path()).unwrap(),
                    Path::new(new.kind.as_str())
                )
                .is_ok()
            );
            match mutation {
                0 => std::fs::write(&old_path, b"changed").unwrap(),
                1 => std::fs::remove_file(&old_path).unwrap(),
                _ => std::fs::rename(&old_path, old_dir.join("renamed.engine")).unwrap(),
            }
            let err = new_artifacts(
                &before,
                &snapshot_output(temp.path()).unwrap(),
                Path::new(new.kind.as_str()),
            )
            .unwrap_err();
            assert!(err.contains("Existing output"), "{err}");
        }
    }
}
