//! Preparation never modifies active runtime/engine files or INSTALL_OK.
//! Applying owns the short, uncancellable commit; failures are logged by the caller.
use super::super::trt_engine_table;
use super::*;

pub(super) fn partial_path(directory: &Path, asset: &AssetEntry) -> PathBuf {
    directory.join(format!("{}.{}.partial", asset.name, &asset.sha256[..16]))
}

pub(super) fn prepare_partial(
    directory: &Path,
    asset: &AssetEntry,
    common: bool,
) -> Result<PathBuf, String> {
    let expected = partial_path(directory, asset);
    let prefix = format!("{}.", asset.name);
    for entry in fs::read_dir(directory).map_err(|e| format!("read partial directory: {e}"))? {
        let entry = entry.map_err(|e| format!("read partial entry: {e}"))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(hash) = name
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(".partial"))
        else {
            continue;
        };
        if hash.len() == 16
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && !hash.eq_ignore_ascii_case(&asset.sha256[..16])
        {
            fs::remove_file(entry.path()).map_err(|e| format!("remove stale partial: {e}"))?;
        }
    }
    let legacy = directory.join(format!("{}.partial", asset.name));
    if legacy.exists() {
        if common && !expected.exists() {
            fs::rename(&legacy, &expected).map_err(|e| format!("migrate common partial: {e}"))?;
        } else if !common {
            fs::remove_file(&legacy).map_err(|e| format!("remove legacy partial: {e}"))?;
        }
    }
    Ok(expected)
}

fn matches_asset(
    path: &Path,
    asset: &AssetEntry,
    cancel: &Arc<AtomicBool>,
) -> Result<bool, String> {
    check_cancel(cancel)?;
    let matches = fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == asset.bytes)
        && sha256_of_file(path, cancel).is_ok_and(|hash| hash == asset.sha256);
    check_cancel(cancel)?;
    Ok(matches)
}

fn verified_asset(
    directory: &Path,
    asset: &AssetEntry,
    cancel: &Arc<AtomicBool>,
) -> Result<Option<PathBuf>, String> {
    for path in [directory.join(&asset.name), partial_path(directory, asset)] {
        if matches_asset(&path, asset, cancel)? {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Returns the verified final or staged file. Never replaces a final file.
pub(super) fn obtain_asset(
    asset: &AssetEntry,
    directory: &Path,
    common: bool,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::Sender<InstallProgress>,
    source: &mut impl InstallSource,
) -> Result<PathBuf, String> {
    check_cancel(cancel)?;
    let partial = prepare_partial(directory, asset, common)?;
    let _ = tx.send(InstallProgress::VerifyingFile {
        name: asset.name.clone(),
    });
    if let Some(path) = verified_asset(directory, asset, cancel)? {
        let _ = tx.send(InstallProgress::FileProgress {
            name: asset.name.clone(),
            bytes_done: asset.bytes,
            bytes_total: asset.bytes,
        });
        return Ok(path);
    }
    if fs::metadata(&partial).is_ok_and(|m| m.len() >= asset.bytes) {
        fs::remove_file(&partial).map_err(|e| format!("remove invalid partial: {e}"))?;
    }
    source.download(asset, &partial, cancel, tx)?;
    check_cancel(cancel)?;
    let _ = tx.send(InstallProgress::VerifyingFile {
        name: asset.name.clone(),
    });
    if !matches_asset(&partial, asset, cancel)? {
        fs::remove_file(&partial).map_err(|e| format!("remove corrupt partial: {e}"))?;
        return Err(format!(
            "{} の SHA-256 またはサイズが一致しません",
            asset.name
        ));
    }
    let _ = tx.send(InstallProgress::FileProgress {
        name: asset.name.clone(),
        bytes_done: asset.bytes,
        bytes_total: asset.bytes,
    });
    Ok(partial)
}

pub(super) struct PreparedUpdate {
    engine_id: String,
    usable: tensorrt_pack::BuiltinEngineSet,
    zip: PathBuf,
    entries: Vec<VerifiedEngine>,
    assets: Vec<(PathBuf, PathBuf)>,
}

struct VerifiedEngine {
    index: usize,
    relative: PathBuf,
    kind: super::super::ModelKind,
    sha256: String,
}

pub(super) fn prepare_update(
    paths: &InstallPaths,
    manifest: &Manifest,
    engine: &EnginePack,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::Sender<InstallProgress>,
    source: &mut impl InstallSource,
) -> Result<PreparedUpdate, String> {
    let _ = tx.send(InstallProgress::CheckingRuntime);
    let usable = paths.engine_set();
    let license = manifest
        .notices
        .iter()
        .find(|a| a.name == "LICENSE-onnxruntime.txt")
        .ok_or("manifest に LICENSE-onnxruntime.txt がありません")?;
    if manifest.common.len() != 17 || manifest.common.iter().any(|a| !a.name.ends_with(".dll")) {
        return Err("manifest の runtime DLL は 17 個必要です".into());
    }
    for asset in manifest.common.iter().chain(std::iter::once(license)) {
        if !matches_asset(&paths.pack.join(&asset.name), asset, cancel)? {
            return Err(format!("{}: {REINSTALL_MESSAGE}", asset.name));
        }
    }
    // Apply the same partial naming policy even to assets that updates never fetch.
    // This happens only after every runtime identity check has succeeded.
    for asset in &manifest.common {
        check_cancel(cancel)?;
        prepare_partial(&paths.pack, asset, true)?;
    }
    prepare_partial(&paths.pack, license, false)?;
    // Only changed notices and the engine zip are staged. The unchanged ORT license
    // and runtime have already passed the read-only check above.
    let candidates: Vec<_> = manifest
        .notices
        .iter()
        .filter(|a| a.name != license.name)
        .chain(&engine.files)
        .collect();
    let mut ready = Vec::new();
    let mut downloads = Vec::new();
    for asset in candidates {
        check_cancel(cancel)?;
        prepare_partial(&paths.pack, asset, false)?;
        if let Some(path) = verified_asset(&paths.pack, asset, cancel)? {
            ready.push((asset, path));
        } else {
            downloads.push(asset);
        }
    }
    let total_bytes = downloads.iter().map(|a| a.bytes).sum();
    if total_bytes > 0 {
        let _ = tx.send(InstallProgress::ManifestFetched {
            pack_version: manifest.pack_version,
            total_files: downloads.len(),
            total_bytes,
            engine_pack_label: engine.human_label.clone(),
        });
    }
    for (index, asset) in downloads.iter().enumerate() {
        let _ = tx.send(InstallProgress::StartingFile {
            name: asset.name.clone(),
            file_index: index,
            total_files: downloads.len(),
            bytes_total: asset.bytes,
        });
        let path = obtain_asset(asset, &paths.pack, false, cancel, tx, source)?;
        ready.push((asset, path));
    }
    let _ = tx.send(InstallProgress::CheckingEngines);
    let zip = ready
        .iter()
        .find(|(a, _)| a.name == engine.files[0].name)
        .map(|(_, path)| path.clone())
        .ok_or("Missing verified engine zip")?;
    let entries = inspect_engine_zip(&zip, paths, &usable, cancel)?;
    let assets = ready
        .into_iter()
        .map(|(asset, path)| (path, paths.pack.join(&asset.name)))
        .collect();
    check_cancel(cancel)?;
    Ok(PreparedUpdate {
        engine_id: engine.id.clone(),
        usable,
        zip,
        entries,
        assets,
    })
}

fn hash_reader(reader: &mut impl Read, cancel: &Arc<AtomicBool>) -> Result<String, String> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; DL_CHUNK_SIZE];
    loop {
        check_cancel(cancel)?;
        let count = reader
            .read(&mut buffer)
            .map_err(|e| format!("read engine zip: {e}"))?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hex_encode(&hash.finalize()))
}

/// zip 2.x folds duplicate central-directory names. Compare its view with EOCD
/// (or ZIP64 EOCD) before trusting len() as the complete file inventory.
pub(super) fn checked_engine_archive(path: &Path) -> Result<zip::ZipArchive<fs::File>, String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let count = raw_zip_entry_count(path, archive.offset())?;
    if count != archive.len() as u64 {
        return Err("engine zip に重複した central directory 項目があります".into());
    }
    Ok(archive)
}

fn raw_zip_entry_count(path: &Path, archive_offset: u64) -> Result<u64, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    let size = length.min(22 + u16::MAX as u64) as usize;
    let start = length - size as u64;
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut tail = vec![0; size];
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let end = (0..size.saturating_sub(21))
        .rev()
        .find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06")
                && i + 22 + u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize == size
        })
        .ok_or("Missing zip EOCD")?;
    let eocd = start + end as u64;
    // A ZIP64 locator immediately precedes the ordinary EOCD, including when
    // small archives voluntarily use ZIP64 rather than overflowing u16 fields.
    if eocd >= 20 {
        file.seek(SeekFrom::Start(eocd - 20))
            .map_err(|e| e.to_string())?;
        let mut locator = [0; 20];
        file.read_exact(&mut locator).map_err(|e| e.to_string())?;
        if locator.starts_with(b"PK\x06\x07") {
            let offset = u64::from_le_bytes(locator[8..16].try_into().unwrap())
                .checked_add(archive_offset)
                .ok_or("ZIP64 offset overflow")?;
            if offset > eocd.saturating_sub(76) {
                return Err("Invalid ZIP64 EOCD offset".into());
            }
            file.seek(SeekFrom::Start(offset))
                .map_err(|e| e.to_string())?;
            let mut record = [0; 56];
            file.read_exact(&mut record).map_err(|e| e.to_string())?;
            if !record.starts_with(b"PK\x06\x06")
                || u64::from_le_bytes(record[4..12].try_into().unwrap()) < 44
            {
                return Err("Invalid ZIP64 EOCD".into());
            }
            return Ok(u64::from_le_bytes(record[32..40].try_into().unwrap()));
        }
    }
    let count = u16::from_le_bytes([tail[end + 10], tail[end + 11]]);
    if count == u16::MAX {
        return Err("Missing ZIP64 EOCD".into());
    }
    Ok(count as u64)
}

pub(super) fn expected_engine_files() -> BTreeMap<String, super::super::ModelKind> {
    let mut expected = BTreeMap::new();
    for entry in trt_engine_table::ENGINES {
        for name in std::iter::once(entry.engine_filename).chain(entry.profile_filename) {
            expected.insert(format!("{}/{}", entry.kind.as_str(), name), entry.kind);
        }
    }
    expected
}

fn inspect_engine_zip(
    zip: &Path,
    paths: &InstallPaths,
    usable: &tensorrt_pack::BuiltinEngineSet,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<VerifiedEngine>, String> {
    let mut expected = expected_engine_files();
    let mut archive = checked_engine_archive(zip)?;
    if archive.len() != expected.len() {
        return Err("engine zip の 13 ファイルが揃っていません".into());
    }
    let mut result = Vec::new();
    for index in 0..archive.len() {
        check_cancel(cancel)?;
        let mut entry = archive
            .by_index(index)
            .map_err(|e| format!("zip entry: {e}"))?;
        if entry.is_dir() {
            return Err("engine zip にディレクトリ項目があります".into());
        }
        let kind = expected
            .remove(entry.name())
            .ok_or("engine zip に不正または重複した名前があります")?;
        let relative = entry
            .enclosed_name()
            .ok_or("engine zip のパスが不正です")?
            .to_owned();
        let sha256 = hash_reader(&mut entry, cancel)?;
        if usable.contains(kind)
            && sha256_of_file(&paths.engines.join(&relative), cancel)? != sha256
        {
            return Err(format!("{}: {REINSTALL_MESSAGE}", relative.display()));
        }
        result.push(VerifiedEngine {
            index,
            relative,
            kind,
            sha256,
        });
    }
    Ok(result)
}

pub(super) fn apply_update(
    paths: &InstallPaths,
    manifest: &Manifest,
    prepared: PreparedUpdate,
    tx: &mpsc::Sender<InstallProgress>,
) -> Result<tensorrt_pack::BuiltinEngineSet, String> {
    // An independent false token is used solely by the file hashing helper. The
    // user's cancellation token is deliberately absent from the apply interface.
    let uncancellable = Arc::new(AtomicBool::new(false));
    let file = fs::File::open(&prepared.zip).map_err(|e| format!("open apply zip: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("read apply zip: {e}"))?;
    for (index, entry) in prepared.entries.iter().enumerate() {
        if prepared.usable.contains(entry.kind) {
            continue;
        }
        let dst = paths.engines.join(&entry.relative);
        if dst.is_file() && sha256_of_file(&dst, &uncancellable)? == entry.sha256 {
            continue;
        }
        let _ = tx.send(InstallProgress::ExtractingEngine {
            entry_index: index,
            total: prepared.entries.len(),
        });
        fs::create_dir_all(dst.parent().ok_or("Missing engine parent")?)
            .map_err(|e| format!("mkdir engine: {e}"))?;
        let part = dst.with_extension("part-engine");
        let mut output = fs::File::create(&part).map_err(|e| format!("create engine: {e}"))?;
        let mut input = archive
            .by_index(entry.index)
            .map_err(|e| format!("apply entry: {e}"))?;
        std::io::copy(&mut input, &mut output).map_err(|e| format!("write engine: {e}"))?;
        output.sync_all().map_err(|e| format!("sync engine: {e}"))?;
        drop(output);
        fs::rename(&part, &dst).map_err(|e| format!("rename engine: {e}"))?;
    }
    drop(archive);
    for (staged, final_path) in prepared.assets {
        if staged != final_path {
            fs::rename(staged, final_path).map_err(|e| format!("apply asset: {e}"))?;
        }
    }
    write_install_sentinel(
        &paths.pack,
        manifest,
        &prepared.engine_id,
        Some(trt_engine_table::ENGINE_SET_ALL_STANDARD),
    )?;
    Ok(paths.engine_set())
}
