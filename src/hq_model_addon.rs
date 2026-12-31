//! Exact-byte HQ pack contract, startup-only legacy hashing, and worker-side resolution.
//! The UI receives the startup result and install completion; it never calls resolve().
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::addon::{AddonKind, FileKind, ModelIndex, PackVerification};
use crate::ai::model_catalog::{self, DownloadIdentity, ModelLocation};
use crate::settings::AiFeatureMode;

pub const MODEL_ID: &str = "hq-model-v1";
// Identifies ONLY the four legacy expectations, independently of future pack additions.
// Change this ID when their expected bytes or hashes change.
pub const LOCAL_EXPECTATIONS_ID: &str = "hq-local-four-v1";
pub const LOCAL_RECORD: &str = "local-verified.json";
pub const MISSING_GUIDANCE: &str = "高画質モードの追加モデルがありません (取得するか、models\\ に置いて本体を一度通常どおり起動し、検証を済ませてください)";
pub const STARTUP_NOTICE: &str = "高画質モードの追加モデルが見つからないため、軽量に切り替えました。環境設定の AI から取得できます";
pub const VERIFICATION_NOTICE: &str = "高画質モードのモデルの確認を完了できませんでした。設定は変更していません。この起動では追加モデルを使えません。次回の起動で確認し直します";
pub const MODE_UNAVAILABLE: &str = "高画質は追加モデルの取得後に選べます";
const KIND: AddonKind = AddonKind::HqModels;

#[derive(Clone, Copy, Debug)]
pub struct ExpectedModel {
    pub name: &'static str,
    pub identity: DownloadIdentity,
    pub license: &'static str,
    pub legacy: bool,
}

/// Catalog is the only source of filenames, identities and membership.
pub fn models() -> impl Iterator<Item = ExpectedModel> {
    model_catalog::BUILTIN_MODELS.iter().filter_map(|entry| {
        let (name, legacy) = match entry.location {
            ModelLocation::HqPack(name) => (name, true),
            ModelLocation::HqPackExtra(name) => (name, false),
            _ => return None,
        };
        Some(ExpectedModel {
            name,
            identity: entry.download.expect("HQ catalog download identity"),
            license: entry.license,
            legacy,
        })
    })
}

pub fn download_bytes() -> u64 {
    models().map(|model| model.identity.bytes).sum()
}

pub fn download_size_label() -> String {
    download_size_label_for_language(crate::i18n::UiLanguage::Japanese)
}

fn download_size_label_for_language(lang: crate::i18n::UiLanguage) -> String {
    // Matches the established UI convention (MiB rounded, displayed as MB).
    crate::i18n::translate(lang, "約 {size} MB").replace(
        "{size}",
        &format!("{:.0}", download_bytes() as f64 / 1_048_576.0),
    )
}

pub fn mode_choice_label(mode: AiFeatureMode, admission: Admission) -> String {
    mode_choice_label_for_language(mode, admission, crate::i18n::UiLanguage::Japanese)
}

pub(crate) fn mode_choice_label_for_language(
    mode: AiFeatureMode,
    admission: Admission,
    lang: crate::i18n::UiLanguage,
) -> String {
    use crate::i18n::translate;
    let mut label = format!(
        "{} - {}",
        translate(lang, mode.label()),
        translate(lang, mode.description())
    );
    if mode == AiFeatureMode::HighQuality && !admission.has_verified_models() {
        label.push_str(
            &translate(lang, " (追加モデル{size} を取得)")
                .replace("{size}", &download_size_label_for_language(lang)),
        );
    }
    label
}

pub fn mode_requires_download(mode: AiFeatureMode, admitted: bool) -> bool {
    mode == AiFeatureMode::HighQuality && !admitted
}

pub fn slots_use_extra_models(slots: &crate::ai::upscale_slots::UpscaleSelectSlots) -> bool {
    slots.iter().flatten().any(|slot| {
        slot.rule.candidates().iter().any(|candidate| {
            crate::ai::upscale_selection::UpscaleRequest::from_saved(candidate.as_deref())
                .needs_selection_snapshot()
        })
    })
}

/// The only automatic rewrite of an existing, saved mode (G3). Caller saves before IPC.
pub fn reconcile_startup_mode(mode: &mut AiFeatureMode, check: &StartupCheck) -> bool {
    if *mode == AiFeatureMode::HighQuality && check.is_missing() {
        *mode = AiFeatureMode::Light;
        true
    } else {
        false
    }
}

pub fn validate_index(index: &ModelIndex) -> Result<(), String> {
    if index.schema != 1 || index.model_id != MODEL_ID {
        return Err("Unsupported HQ model index identity".into());
    }
    if index.files.len() != models().count() + 2 {
        return Err("HQ index requires the complete catalog, LICENSE and NOTICE".into());
    }
    let mut names = std::collections::HashSet::new();
    for file in &index.files {
        crate::addon::validate_name_for_kind(KIND, &file.name)?;
        crate::addon::validate_hash_for_kind(KIND, &file.sha256)?;
        if !names.insert(file.name.to_ascii_lowercase()) || !file.parts.is_empty() {
            return Err("Duplicate HQ file or unsupported split asset".into());
        }
        if let Some(model) = models().find(|model| model.name == file.name) {
            if file.kind != FileKind::Model
                || file.bytes != model.identity.bytes
                || file.sha256 != model.identity.sha256
                || file.license != model.license
            {
                return Err(format!("HQ catalog identity mismatch: {}", file.name));
            }
        } else {
            let expected = match file.name.as_str() {
                "LICENSE" => FileKind::License,
                "NOTICE" => FileKind::Notice,
                _ => return Err("Unexpected HQ asset".into()),
            };
            if file.kind != expected || file.bytes == 0 || file.bytes > 256 * 1024 {
                return Err("Invalid HQ LICENSE or NOTICE".into());
            }
        }
    }
    Ok(())
}

pub fn addon_root() -> PathBuf {
    crate::data_dir::get().join("addons").join("hq-models")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Downloaded,
    Local,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledModels {
    pub source: Source,
    pub root: PathBuf,
}

/// A failed verification is not evidence that the user's models are missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartupCheck {
    Available(InstalledModels),
    Missing,
    Incomplete(String),
}

/// UI projection of startup verification; no path lookup or new verification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Admission {
    #[default]
    Missing,
    Local,
    Downloaded,
    Incomplete,
}

impl Admission {
    /// Only successful verification confirms that the HQ models are at hand.
    /// Incomplete still admits a saved mode, but must retain the download hint.
    pub fn has_verified_models(self) -> bool {
        matches!(self, Self::Local | Self::Downloaded)
    }

    pub fn allows_high_quality(self) -> bool {
        self != Self::Missing
    }

    pub fn has_downloaded_pack(self) -> bool {
        self == Self::Downloaded
    }
}

impl StartupCheck {
    pub fn admission(&self) -> Admission {
        match self {
            Self::Available(models) => match models.source {
                Source::Local => Admission::Local,
                Source::Downloaded => Admission::Downloaded,
            },
            Self::Missing => Admission::Missing,
            Self::Incomplete(_) => Admission::Incomplete,
        }
    }
    /// Admission deliberately accepts rare verification failures. Resolution does not.
    pub fn allows_high_quality(&self) -> bool {
        self.admission().allows_high_quality()
    }

    pub fn startup_notice(&self, downgraded: bool) -> Option<&'static str> {
        if downgraded {
            Some(STARTUP_NOTICE)
        } else if matches!(self, Self::Incomplete(_)) {
            Some(VERIFICATION_NOTICE)
        } else {
            None
        }
    }

    pub fn installed(&self) -> Option<&InstalledModels> {
        match self {
            Self::Available(models) => Some(models),
            Self::Missing | Self::Incomplete(_) => None,
        }
    }

    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Missing)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FileStamp {
    bytes: u64,
    modified_secs: u64,
    modified_nanos: u32,
}

fn read_stamp(path: &Path) -> Result<Option<FileStamp>, String> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Read {} metadata: {error}", path.display())),
    };
    if !metadata.is_file() {
        return Ok(None);
    }
    let modified = metadata
        .modified()
        .map_err(|error| format!("Read model modification time: {error}"))?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("Read model modification time: {error}"))?;
    Ok(Some(FileStamp {
        bytes: metadata.len(),
        modified_secs: modified.as_secs(),
        modified_nanos: modified.subsec_nanos(),
    }))
}

fn stamp(path: &Path) -> Option<FileStamp> {
    read_stamp(path).ok().flatten()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct VerifiedFile {
    name: String,
    stamp: FileStamp,
    matches: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LocalVerification {
    expectations_id: String,
    models_dir: PathBuf,
    files: Vec<VerifiedFile>,
}

fn read_record(root: &Path, local: &Path) -> Option<LocalVerification> {
    let bytes = crate::addon::read_bounded_for_kind(KIND, root, &root.join(LOCAL_RECORD)).ok()?;
    let record: LocalVerification = serde_json::from_slice(&bytes).ok()?;
    (record.expectations_id == LOCAL_EXPECTATIONS_ID
        && record.models_dir == local
        && record.files.len() == models().filter(|model| model.legacy).count())
    .then_some(record)
}

/// Metadata/manifest reads only. No hashing, writes, process cache, or partial-set merging.
/// Only startup (before UI) and inference/CLI workers may call this function.
pub fn resolve(root: &Path, local: &Path) -> Option<InstalledModels> {
    match crate::addon::scan_pack_for_startup(
        KIND,
        root,
        &AtomicBool::new(false),
        PackVerification::FileSizes,
    ) {
        Ok(Some((_, pack))) => {
            return Some(InstalledModels {
                source: Source::Downloaded,
                root: pack,
            });
        }
        // An unreadable installed pack is inconclusive, not permission to mix or
        // substitute a second source during an Incomplete startup.
        Err(crate::addon::PackScanError::Unreadable(_)) => return None,
        Ok(None) | Err(crate::addon::PackScanError::Invalid(_)) => {}
    }
    let local = local.canonicalize().ok()?;
    let record = read_record(root, &local)?;
    let valid = models().filter(|model| model.legacy).all(|model| {
        let Some(current) = stamp(&local.join(model.name)) else {
            return false;
        };
        current.bytes == model.identity.bytes
            && record
                .files
                .iter()
                .filter(|file| file.name == model.name)
                .count()
                == 1
            && record
                .files
                .iter()
                .any(|file| file.name == model.name && file.matches && file.stamp == current)
    });
    valid.then_some(InstalledModels {
        source: Source::Local,
        root: local,
    })
}

/// Before settings load/UI, or once at an independent dev CLI's explicit data_dir.
/// Legacy files are read-only, even on mismatch. GUI TRT children never call this.
/// Hash only changed files; remember mismatches as well as successful verification.
pub fn prepare_startup(root: &Path, local: &Path) -> StartupCheck {
    let check = prepare_startup_with_hash(root, local, &|path| {
        crate::vlm_addon_download::sha256_file_for_kind(KIND, path, &AtomicBool::new(false))
    });
    if let StartupCheck::Incomplete(message) = &check {
        crate::logger::log(format!("[HQ models] Verification incomplete: {message}"));
    }
    check
}

fn prepare_startup_with_hash(
    root: &Path,
    local: &Path,
    hash: &dyn Fn(&Path) -> Result<String, String>,
) -> StartupCheck {
    prepare_startup_with_io(root, local, hash, &write_record)
}

fn write_record(root: &Path, record: &LocalVerification) -> Result<(), String> {
    crate::addon::reject_links_for_kind(KIND, root, &root.join(LOCAL_RECORD))?;
    std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec_pretty(record).map_err(|error| error.to_string())?;
    std::fs::write(root.join(LOCAL_RECORD), bytes).map_err(|error| error.to_string())
}

fn prepare_startup_with_io(
    root: &Path,
    local: &Path,
    hash: &dyn Fn(&Path) -> Result<String, String>,
    write: &dyn Fn(&Path, &LocalVerification) -> Result<(), String>,
) -> StartupCheck {
    match crate::addon::scan_pack_for_startup(
        KIND,
        root,
        &AtomicBool::new(false),
        PackVerification::FileSizes,
    ) {
        Ok(Some((_, pack))) => {
            return StartupCheck::Available(InstalledModels {
                source: Source::Downloaded,
                root: pack,
            });
        }
        Ok(None) => {}
        Err(crate::addon::PackScanError::Invalid(message)) => {
            crate::logger::log(format!("[HQ models] Installed pack: {message}"));
        }
        Err(crate::addon::PackScanError::Unreadable(message)) => {
            return StartupCheck::Incomplete(message);
        }
    }
    let local = match local.canonicalize() {
        Ok(local) => local,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return StartupCheck::Missing,
        Err(error) => return StartupCheck::Incomplete(format!("Resolve local models: {error}")),
    };
    let mut current = Vec::new();
    for model in models().filter(|model| model.legacy) {
        match read_stamp(&local.join(model.name)) {
            Ok(Some(stamp)) if stamp.bytes == model.identity.bytes => current.push((model, stamp)),
            Ok(_) => return StartupCheck::Missing,
            Err(error) => return StartupCheck::Incomplete(error),
        }
    }
    let previous = read_record(root, &local);
    let mut changed = false;
    let mut files = Vec::new();
    for (model, stamp) in current {
        if let Some(file) = previous.as_ref().and_then(|record| {
            record
                .files
                .iter()
                .find(|file| file.name == model.name && file.stamp == stamp)
        }) {
            files.push(file.clone());
            continue;
        }
        changed = true;
        let matches = match hash(&local.join(model.name)) {
            Ok(digest) => digest == model.identity.sha256,
            Err(error) => {
                // Do not cache a read failure as a mismatch, even for other files
                // already checked in this attempt. The next startup must retry.
                return StartupCheck::Incomplete(error);
            }
        };
        if !matches {
            crate::logger::log(format!("[HQ models] Local model differs: {}", model.name));
        }
        files.push(VerifiedFile {
            name: model.name.into(),
            stamp,
            matches,
        });
    }
    let all_match = files.iter().all(|file| file.matches);
    if changed {
        let record = LocalVerification {
            expectations_id: LOCAL_EXPECTATIONS_ID.into(),
            models_dir: local.clone(),
            files,
        };
        if let Err(error) = write(root, &record) {
            // Deliberately unavailable for this startup: no ephemeral path owner
            // or alternate worker resolution. Preserve the saved mode instead.
            return StartupCheck::Incomplete(format!("Write local verification: {error}"));
        }
    }
    // The completed verification already established the result. A second metadata
    // read must not turn an I/O failure into evidence of missing models for G3.
    if all_match {
        StartupCheck::Available(InstalledModels {
            source: Source::Local,
            root: local,
        })
    } else {
        StartupCheck::Missing
    }
}

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
