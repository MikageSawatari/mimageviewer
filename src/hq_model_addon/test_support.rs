//! Complete installed-pack metadata for fake TRT workers. Resolution is never bypassed.
use super::*;
use crate::addon::ModelFile;

pub(crate) fn index() -> ModelIndex {
    let mut files: Vec<_> = models()
        .map(|model| ModelFile {
            name: model.name.into(),
            kind: FileKind::Model,
            bytes: model.identity.bytes,
            sha256: model.identity.sha256.into(),
            license: model.license.into(),
            parts: vec![],
        })
        .collect();
    for (name, kind) in [("LICENSE", FileKind::License), ("NOTICE", FileKind::Notice)] {
        files.push(ModelFile {
            name: name.into(),
            kind,
            bytes: 7,
            sha256: crate::vlm_addon_download::tests::digest(b"fixture"),
            license: "multiple".into(),
            parts: vec![],
        });
    }
    ModelIndex {
        schema: 1,
        model_id: MODEL_ID.into(),
        files,
    }
}

/// Files intentionally contain no valid ONNX: only the fake worker may load them.
/// The real metadata resolver still validates the entire pack and fixed index.
pub(crate) fn downloaded(root: &Path) -> PathBuf {
    let index = index();
    let pack = root.join("packs").join(MODEL_ID);
    std::fs::create_dir_all(&pack).unwrap();
    for file in &index.files {
        std::fs::File::create(pack.join(&file.name))
            .unwrap()
            .set_len(file.bytes)
            .unwrap();
    }
    std::fs::write(pack.join("INSTALL_OK"), b"ok").unwrap();
    std::fs::write(
        pack.join(KIND.index_name()),
        serde_json::to_vec(&index).unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.join("active.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema": 1, "model_id": MODEL_ID,
        }))
        .unwrap(),
    )
    .unwrap();
    pack
}

pub(crate) fn manager(models_dir: PathBuf) -> crate::ai::model_manager::ModelManager {
    let root = models_dir.join("isolated-test-hq-addon");
    downloaded(&root);
    crate::ai::model_manager::ModelManager::with_hq_root_for_test(models_dir, root)
}
