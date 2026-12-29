//! Fixed haruka-tagger add-on contract. All disk access is worker-only.
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::addon::{
    AddonKind, AddonStatus, FileKind, MAX_PART_BYTES, ModelAddon, ModelIndex,
    validate_hash_for_kind, validate_name_for_kind,
};

pub const MODEL_FILENAME: &str = "haruka-tagger.onnx";
pub const METADATA_FILENAME: &str = "haruka-tagger_metadata.json";
/// Add-on pack/index identity (content hash), not the auto_tag_items DB model_id.
/// The DB model_id and vocab_version use VOCAB_VERSION for this fixed model.
pub const MODEL_ID: &str = "haruka-tagger-b28b2297e3b1";
/// Semantic model/vocabulary identity stored in the DB, independent of pack paths.
pub const VOCAB_VERSION: &str = "haruka-tagger@a65f3de8a32d";
const MODEL_BYTES: u64 = 822_251_226;
const METADATA_BYTES: u64 = 12_733_242;
const MODEL_SHA256: &str = "b28b2297e3b17609ee4f1bb211f4f84906cfa9b35fad7f51a99bd492c774d2f5";
const METADATA_SHA256: &str = "2cf9d93efb84c6c2fe253e444ae6b6b47caf5c4e426eb38aa1b7ac24d5f1b3fe";

pub fn validate_index(index: &ModelIndex) -> Result<(), String> {
    if index.schema != 1 || index.model_id != MODEL_ID || index.files.len() != 4 {
        return Err("Tagger index requires the fixed model identity and four files".into());
    }
    let mut names: HashSet<String> = [AddonKind::Tagger.index_name(), "INSTALL_OK", "active.json"]
        .into_iter()
        .map(str::to_ascii_lowercase)
        .collect();
    for file in &index.files {
        validate_name_for_kind(AddonKind::Tagger, &file.name)?;
        validate_hash_for_kind(AddonKind::Tagger, &file.sha256)?;
        if !names.insert(file.name.to_ascii_lowercase())
            || file.bytes == 0
            || file.bytes > MAX_PART_BYTES
            || file.license != "Apache-2.0"
            || !file.parts.is_empty()
        {
            return Err("Invalid Tagger filename, size, license or split asset".into());
        }
    }
    for (kind, name) in [
        (FileKind::Model, MODEL_FILENAME),
        (FileKind::Vocabulary, METADATA_FILENAME),
        (FileKind::License, "LICENSE"),
        (FileKind::Notice, "NOTICE"),
    ] {
        if index
            .files
            .iter()
            .filter(|file| file.kind == kind && file.name == name)
            .count()
            != 1
        {
            return Err("Tagger index requires ONNX, vocabulary, LICENSE and NOTICE".into());
        }
    }
    for (kind, bytes, hash) in [
        (FileKind::Model, MODEL_BYTES, MODEL_SHA256),
        (FileKind::Vocabulary, METADATA_BYTES, METADATA_SHA256),
    ] {
        let file = index.file(kind);
        if file.bytes != bytes || !file.sha256.eq_ignore_ascii_case(hash) {
            return Err("Tagger model or vocabulary does not match the fixed release".into());
        }
    }
    Ok(())
}

pub fn addon_root() -> PathBuf {
    crate::data_dir::get().join("addons").join("tagger")
}

/// Verify every indexed asset before returning an installed model to a worker.
pub fn model_path() -> Option<PathBuf> {
    model_path_at(&addon_root(), &AtomicBool::new(false))
}

pub(crate) fn model_path_at(root: &Path, cancel: &AtomicBool) -> Option<PathBuf> {
    let status = crate::addon::scan_for_kind(AddonKind::Tagger, root, cancel);
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return None;
    }
    match status {
        AddonStatus::Valid { model_path, .. } => Some(model_path),
        AddonStatus::Corrupt(error) => {
            crate::logger::log(format!("[Tagger addon] {error}"));
            None
        }
        AddonStatus::Missing => None,
    }
}

pub fn metadata_path(model_path: &Path) -> PathBuf {
    model_path.with_file_name(METADATA_FILENAME)
}

pub struct TaggerAddon(ModelAddon);
impl Default for TaggerAddon {
    fn default() -> Self {
        Self::new(addon_root())
    }
}
impl TaggerAddon {
    pub fn new(root: PathBuf) -> Self {
        Self(ModelAddon::new_for_kind(AddonKind::Tagger, root))
    }
    pub fn installed_model_path(&self) -> Option<&Path> {
        match self.status() {
            AddonStatus::Valid { model_path, .. } => Some(model_path),
            _ => None,
        }
    }
}
impl Deref for TaggerAddon {
    type Target = ModelAddon;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl DerefMut for TaggerAddon {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon::ModelFile;

    fn fixture() -> ModelIndex {
        ModelIndex {
            schema: 1,
            model_id: MODEL_ID.into(),
            files: [
                (MODEL_FILENAME, FileKind::Model, MODEL_BYTES, MODEL_SHA256),
                (
                    METADATA_FILENAME,
                    FileKind::Vocabulary,
                    METADATA_BYTES,
                    METADATA_SHA256,
                ),
                ("LICENSE", FileKind::License, 10, MODEL_SHA256),
                ("NOTICE", FileKind::Notice, 10, MODEL_SHA256),
            ]
            .into_iter()
            .map(|(name, kind, bytes, sha256)| ModelFile {
                name: name.into(),
                kind,
                bytes,
                sha256: sha256.into(),
                license: "Apache-2.0".into(),
                parts: vec![],
            })
            .collect(),
        }
    }

    #[test]
    fn tagger_contract_pins_model_and_vocabulary_and_rejects_invalid_assets() {
        let index = fixture();
        index.validate_for(AddonKind::Tagger).unwrap();
        assert!(index.validate_for(AddonKind::Vlm).is_err());
        assert!(index.validate_for(AddonKind::Depth).is_err());
        assert_eq!(AddonKind::Tagger.index_name(), "tagger-model-index.json");
        assert!(
            AddonKind::Tagger
                .default_base_url()
                .ends_with("/tagger-model-v1")
        );
        for change in 0..17 {
            let mut bad = index.clone();
            match change {
                0 => bad.schema = 2,
                1 => bad.model_id = "../escape".into(),
                2 => bad.files[0].name = "../escape.onnx".into(),
                3 => bad.files[0].sha256 = "0".repeat(64),
                4 => bad.files[1].sha256 = "0".repeat(64),
                5 => bad.files[0].bytes += 1,
                6 => bad.files[1].bytes += 1,
                7 => bad.files[1].kind = FileKind::Model,
                8 => bad.files[2].name = "active.json".into(),
                9 => bad.files[3].sha256 = "x".repeat(64),
                10 => bad.files[3].license = "unknown".into(),
                11 => bad.files[3].bytes = 0,
                12 => {
                    bad.files.pop();
                }
                13 => bad.files.push(bad.files[0].clone()),
                14 => bad.files[1].parts.push(crate::addon::ModelPart {
                    name: "metadata.part01".into(),
                    bytes: METADATA_BYTES,
                    sha256: METADATA_SHA256.into(),
                }),
                15 => bad.files[3].kind = FileKind::Vocabulary,
                _ => bad.files[2].name = "NOTICE".into(),
            }
            assert!(validate_index(&bad).is_err(), "change {change}");
        }
    }

    #[test]
    fn vocabulary_role_roundtrips_without_changing_existing_roles() {
        assert_eq!(
            serde_json::to_string(&FileKind::Vocabulary).unwrap(),
            "\"vocabulary\""
        );
        for raw in ["\"model\"", "\"mmproj\"", "\"license\"", "\"notice\""] {
            let value: FileKind = serde_json::from_str(raw).unwrap();
            assert_eq!(serde_json::to_string(&value).unwrap(), raw);
        }
    }
}
