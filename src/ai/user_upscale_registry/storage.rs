use super::super::model_catalog::ModelPrecision;
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::time::{Duration, UNIX_EPOCH};

const MAX_BYTES: u64 = 2_147_483_648;
const REGISTRY_BYTES: u64 = 256 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema: u32,
    items: Vec<Record>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    id: String,
    name: String,
    memo: String,
    sha256: String,
    size: u64,
    modified_secs: u64,
    modified_nanos: u32,
    scale: u32,
    tile_size: u32,
    input_precision: ModelPrecision,
    output_precision: ModelPrecision,
    deleted: bool,
}

pub(super) struct Store {
    root: PathBuf,
    document: Document,
}

pub(super) enum Inspection {
    Duplicate(String),
    Model(tempfile::TempPath, InspectedModel),
}

fn hex_id(id: UserModelId) -> String {
    id.hex()
}

fn parse_id(value: &str) -> Result<UserModelId, String> {
    UserModelId::parse(value).ok_or_else(|| "モデルの ID が正しくありません".into())
}

pub(super) fn validate_text(name: &str, memo: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err("名前は制御文字を含まない 1〜64 文字にしてください".into());
    }
    if memo.chars().count() > 1_000 {
        return Err("メモは 1,000 文字以内にしてください".into());
    }
    Ok(())
}

fn io(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn copy_reader(
    input: &mut impl Read,
    output: &mut impl Write,
    expected: u64,
    cancel: &Cancellation,
) -> Result<String, String> {
    let mut hash = Sha256::new();
    let mut copied = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        cancel.check()?;
        let count = input.read(&mut buffer).map_err(io)?;
        if count == 0 {
            break;
        }
        copied = copied
            .checked_add(count as u64)
            .ok_or("モデルが大きすぎます")?;
        if copied > expected {
            return Err("読み込み中にファイルの大きさが変わりました".into());
        }
        output.write_all(&buffer[..count]).map_err(io)?;
        hash.update(&buffer[..count]);
    }
    if copied != expected {
        return Err("読み込み中にファイルの大きさが変わりました".into());
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

/// Check only from the management root downward; ancestors can be user junctions.
fn reject_links(root: &Path, path: &Path) -> Result<(), String> {
    let relative = path.strip_prefix(root).map_err(io)?;
    let mut current = root.to_path_buf();
    for component in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(component) = component {
            if !matches!(component, std::path::Component::Normal(_)) {
                return Err("モデルの管理パスが正しくありません".into());
            }
            current.push(component.as_os_str());
        }
        match fs::symlink_metadata(&current) {
            Ok(meta) if is_link(&meta) => {
                return Err("モデルの管理フォルダ内のリンクは使えません".into());
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
    }
    Ok(())
}

fn reject_tree(root: &Path, path: &Path) -> Result<(), String> {
    reject_links(root, path)?;
    if fs::symlink_metadata(path).map_err(io)?.is_dir() {
        for entry in fs::read_dir(path).map_err(io)? {
            reject_tree(root, &entry.map_err(io)?.path())?;
        }
    }
    Ok(())
}

fn remove_folder(root: &Path, path: &Path) -> Result<(), String> {
    reject_links(root, path)?;
    crate::owned_files::remove_listed("user upscale model", path, &["model.onnx".into()], &[])?;
    crate::owned_files::remove_empty_root("user upscale model", path);
    Ok(())
}

fn validate_document(document: &Document) -> Result<(), String> {
    if document.schema != 1
        || document.items.len() > 64
        || document.items.iter().filter(|r| !r.deleted).count() > 32
    {
        return Err("モデルの登録表の形式・件数が正しくありません".into());
    }
    let mut ids = HashSet::new();
    let mut hashes = HashSet::new();
    for record in &document.items {
        let id = parse_id(&record.id)?;
        validate_text(&record.name, &record.memo)?;
        if record.name != record.name.trim()
            || !ids.insert(id)
            || record.sha256.len() != 64
            || !record
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || (!record.deleted && !hashes.insert(&record.sha256))
            || !(1..=MAX_BYTES).contains(&record.size)
            || record.modified_nanos >= 1_000_000_000
            || UNIX_EPOCH
                .checked_add(Duration::new(record.modified_secs, record.modified_nanos))
                .is_none()
            || !(2..=8).contains(&record.scale)
            || !(64..=1024).contains(&record.tile_size)
            || record
                .tile_size
                .checked_mul(record.scale)
                .is_none_or(|side| side > 2048)
        {
            return Err("モデルの登録項目が正しくありません".into());
        }
    }
    Ok(())
}

impl Store {
    pub(super) fn load(root: PathBuf) -> Result<Self, String> {
        reject_links(&root, &root)?;
        let path = root.join("registry.json");
        reject_links(&root, &path)?;
        let document = match File::open(&path) {
            Ok(file) => {
                if !file.metadata().map_err(io)?.is_file() {
                    return Err("登録表が普通のファイルではありません".into());
                }
                let mut bytes = Vec::new();
                file.take(REGISTRY_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .map_err(io)?;
                if bytes.len() as u64 > REGISTRY_BYTES {
                    return Err("モデルの登録表が大きすぎます".into());
                }
                serde_json::from_slice(&bytes).map_err(io)?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Document {
                schema: 1,
                items: Vec::new(),
            },
            Err(e) => return Err(io(e)),
        };
        // Absolutely no cleanup before the entire registry has passed validation.
        validate_document(&document)?;
        let mut store = Self { root, document };
        store.cleanup()?;
        Ok(store)
    }

    fn save(&self, document: &Document) -> Result<(), String> {
        validate_document(document)?;
        let bytes = serde_json::to_vec(document).map_err(io)?;
        if bytes.len() as u64 > REGISTRY_BYTES {
            return Err("モデルの登録表が大きすぎます".into());
        }
        reject_links(&self.root, &self.root.join("registry.json"))?;
        let temporary = self
            .root
            .join(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
        reject_links(&self.root, &temporary)?;
        let result = (|| {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(io)?;
            file.write_all(&bytes).map_err(io)?;
            file.sync_all().map_err(io)?;
            drop(file);
            reject_links(&self.root, &temporary)?;
            reject_links(&self.root, &self.root.join("registry.json"))?;
            crate::archive_converter::replace_file_atomic(
                &temporary,
                &self.root.join("registry.json"),
                false,
            )
            .map_err(io)
        })();
        if result.is_err() && reject_links(&self.root, &temporary).is_ok() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    fn cleanup(&mut self) -> Result<(), String> {
        if self.root.exists() {
            reject_tree(&self.root, &self.root)?;
        }
        reject_links(&self.root, &self.root.join("staging"))?;
        fs::create_dir_all(self.root.join("staging")).map_err(io)?;
        // Check the newly created tree too, before cleanup mutates any child.
        reject_tree(&self.root, &self.root)?;
        for entry in fs::read_dir(self.root.join("staging")).map_err(io)? {
            let entry = entry.map_err(io)?;
            if entry.file_type().map_err(io)?.is_file() {
                reject_links(&self.root, &entry.path())?;
                if let Err(e) = fs::remove_file(entry.path()) {
                    log::warn!("user upscale staging cleanup: {e}");
                }
            }
        }
        let mut cleaned = self.document.clone();
        cleaned.items.retain(|item| {
            if !item.deleted {
                return true;
            }
            match remove_folder(&self.root, &self.root.join(&item.id)) {
                Ok(()) => false,
                Err(error) => {
                    log::warn!("user upscale deleted cleanup: {error}");
                    true
                }
            }
        });
        let known: HashSet<_> = self.document.items.iter().map(|r| r.id.as_str()).collect();
        for entry in fs::read_dir(&self.root).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().map_err(io)?.is_dir()
                && parse_id(&name).is_ok()
                && !known.contains(name.as_str())
            {
                if let Err(error) = remove_folder(&self.root, &entry.path()) {
                    log::warn!("user upscale orphan cleanup: {error}");
                }
            }
        }
        if cleaned.items.len() != self.document.items.len() {
            self.save(&cleaned)?;
            self.document = cleaned;
        }
        Ok(())
    }

    pub(super) fn models(&self) -> Vec<UserUpscaleModel> {
        self.document
            .items
            .iter()
            .filter(|r| !r.deleted)
            .map(|r| {
                let path = self.root.join(&r.id).join("model.onnx");
                let modified = UNIX_EPOCH + Duration::new(r.modified_secs, r.modified_nanos);
                let unavailable = match fs::metadata(&path) {
                    Ok(meta)
                        if meta.is_file()
                            && meta.len() == r.size
                            && meta.modified().ok() == Some(modified) =>
                    {
                        None
                    }
                    Ok(_) => Some("モデルのファイルが変わりました。登録し直してください".into()),
                    Err(_) => Some("ファイルがありません".into()),
                };
                UserUpscaleModel {
                    id: parse_id(&r.id).expect("validated ID"),
                    name: r.name.clone(),
                    memo: r.memo.clone(),
                    path,
                    tensors: TileTensorContract {
                        scale: r.scale,
                        tile_size: r.tile_size,
                        input_precision: r.input_precision,
                        output_precision: r.output_precision,
                    },
                    file_identity: PreparedModelFileIdentity {
                        size: r.size,
                        modified,
                    },
                    unavailable,
                }
            })
            .collect()
    }

    pub(super) fn inspect(
        &self,
        source: &Path,
        cancel: &Cancellation,
    ) -> Result<Inspection, String> {
        if self.document.items.iter().filter(|r| !r.deleted).count() >= 32 {
            return Err("登録できるモデルは 32 件までです".into());
        }
        if self.document.items.len() >= 64 {
            return Err("mIV を再起動すると追加できます".into());
        }
        if !source
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("onnx"))
        {
            return Err("ONNX ファイルを選んでください".into());
        }
        // The selected path is opened once; all subsequent source reads use this handle.
        let mut input = File::open(source).map_err(io)?;
        let metadata = input.metadata().map_err(io)?;
        if !metadata.is_file() || !(1..=MAX_BYTES).contains(&metadata.len()) {
            return Err("1 バイト以上 2 GiB 以下の普通のファイルを選んでください".into());
        }
        reject_links(&self.root, &self.root.join("staging"))?;
        let mut output = tempfile::Builder::new()
            .suffix(".part")
            .tempfile_in(self.root.join("staging"))
            .map_err(io)?;
        let sha256 = copy_reader(&mut input, &mut output, metadata.len(), cancel)?;
        drop(input);
        output.flush().map_err(io)?;
        if let Some(record) = self
            .document
            .items
            .iter()
            .find(|r| !r.deleted && r.sha256 == sha256)
        {
            return Ok(Inspection::Duplicate(record.name.clone()));
        }
        let path = output.into_temp_path();
        scanner::scan(path.as_ref(), cancel)?;
        let tensors = inspection::inspect(path.as_ref(), cancel)?;
        cancel.check()?;
        let model = InspectedModel {
            id: UserModelId(*uuid::Uuid::new_v4().as_bytes()),
            default_name: source
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect::<String>()
                .trim()
                .to_owned(),
            sha256,
            size: metadata.len(),
            tensors,
        };
        Ok(Inspection::Model(path, model))
    }

    pub(super) fn register(
        &mut self,
        staged: tempfile::TempPath,
        model: InspectedModel,
        name: String,
        memo: String,
    ) -> Result<(), String> {
        validate_text(&name, &memo)?;
        let id = hex_id(model.id);
        let folder = self.root.join(&id);
        let destination = folder.join("model.onnx");
        reject_links(&self.root, &destination)?;
        reject_links(&self.root, &staged)?;
        fs::create_dir(&folder).map_err(io)?;
        let result = (|| {
            fs::rename(&staged, &destination).map_err(io)?;
            let modified = fs::metadata(&destination)
                .map_err(io)?
                .modified()
                .map_err(io)?
                .duration_since(UNIX_EPOCH)
                .map_err(io)?;
            let mut updated = self.document.clone();
            updated.items.push(Record {
                id,
                name: name.trim().into(),
                memo,
                sha256: model.sha256,
                size: model.size,
                modified_secs: modified.as_secs(),
                modified_nanos: modified.subsec_nanos(),
                scale: model.tensors.scale,
                tile_size: model.tensors.tile_size,
                input_precision: model.tensors.input_precision,
                output_precision: model.tensors.output_precision,
                deleted: false,
            });
            self.save(&updated)?;
            self.document = updated;
            Ok(())
        })();
        if result.is_err() {
            if let Err(error) = remove_folder(&self.root, &folder) {
                log::warn!("user upscale registration cleanup: {error}");
            }
        }
        result
    }

    pub(super) fn rename(
        &mut self,
        id: UserModelId,
        name: String,
        memo: String,
    ) -> Result<(), String> {
        validate_text(&name, &memo)?;
        let mut updated = self.document.clone();
        let item = updated
            .items
            .iter_mut()
            .find(|r| r.id == hex_id(id) && !r.deleted)
            .ok_or("登録されていないモデルです")?;
        item.name = name.trim().into();
        item.memo = memo;
        self.save(&updated)?;
        self.document = updated;
        Ok(())
    }

    pub(super) fn delete(&mut self, id: UserModelId) -> Result<(), String> {
        let mut updated = self.document.clone();
        updated
            .items
            .iter_mut()
            .find(|r| r.id == hex_id(id) && !r.deleted)
            .ok_or("登録されていないモデルです")?
            .deleted = true;
        self.save(&updated)?;
        self.document = updated;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_folder_keeps_user_files() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("model");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("model.onnx"), b"owned").unwrap();
        fs::write(path.join("memo.txt"), b"user").unwrap();
        remove_folder(temp.path(), &path).unwrap();
        assert!(!path.join("model.onnx").exists());
        assert_eq!(fs::read(path.join("memo.txt")).unwrap(), b"user");
    }

    #[test]
    fn streamed_copy_rejects_growth_truncation_and_cancellation() {
        let cancel = Cancellation::default();
        assert!(copy_reader(&mut &b"abcd"[..], &mut Vec::new(), 3, &cancel).is_err());
        assert!(copy_reader(&mut &b"ab"[..], &mut Vec::new(), 3, &cancel).is_err());
        let mut copied = Vec::new();
        let digest = copy_reader(&mut &b"abc"[..], &mut copied, 3, &cancel).unwrap();
        assert_eq!(copied, b"abc");
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        cancel.request();
        assert!(copy_reader(&mut &b"abc"[..], &mut Vec::new(), 3, &cancel).is_err());
    }

    #[test]
    fn inspection_cancel_removes_its_staging_copy_without_opening_ort() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("managed");
        let store = Store::load(root.clone()).unwrap();
        let source = temp.path().join("chosen.onnx");
        fs::write(&source, b"abc").unwrap();
        let cancel = Cancellation::default();
        cancel.request();
        assert!(store.inspect(&source, &cancel).is_err());
        assert_eq!(fs::read_dir(root.join("staging")).unwrap().count(), 0);
        assert_eq!(fs::read(source).unwrap(), b"abc");
    }

    #[test]
    fn duplicates_compare_active_records_only_and_never_leave_staging() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("managed");
        let mut store = Store::load(root.clone()).unwrap();
        let source = temp.path().join("chosen.onnx");
        fs::write(&source, b"abc").unwrap();
        let cancel = Cancellation::default();
        let mut row = record(1);
        row.sha256 = format!("{:x}", Sha256::digest(b"abc"));
        store.document.items.push(row);
        assert!(matches!(
            store.inspect(&source, &cancel).unwrap(),
            Inspection::Duplicate(_)
        ));
        assert_eq!(fs::read_dir(root.join("staging")).unwrap().count(), 0);
        store.document.items[0].deleted = true;
        // The same bytes are inspected anew, then fail as malformed protobuf before ORT.
        assert!(store.inspect(&source, &cancel).is_err());
        assert_eq!(fs::read_dir(root.join("staging")).unwrap().count(), 0);
    }

    #[test]
    fn missing_models_remain_visible_and_rename_preserves_inference_properties() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = Store::load(temp.path().to_path_buf()).unwrap();
        store.document.items.push(record(1));
        store.save(&store.document).unwrap();
        let before = store.models().pop().unwrap();
        let before_sha256 = store.document.items[0].sha256.clone();
        assert!(before.unavailable.is_some());
        store
            .rename(before.id, "  new name  ".into(), "license memo".into())
            .unwrap();
        let after = store.models().pop().unwrap();
        assert_eq!(after.name, "new name");
        assert_eq!(after.memo, "license memo");
        assert_eq!(before.id, after.id);
        assert_eq!(before.path, after.path);
        assert_eq!(before_sha256, store.document.items[0].sha256);
        assert_eq!(before.tensors, after.tensors);
        assert_eq!(before.file_identity, after.file_identity);
    }

    fn record(id: u8) -> Record {
        Record {
            id: hex_id(UserModelId([id; 16])),
            name: "model".into(),
            memo: String::new(),
            sha256: format!("{id:064x}"),
            size: 3,
            modified_secs: 1,
            modified_nanos: 0,
            scale: 2,
            tile_size: 192,
            input_precision: ModelPrecision::Fp32,
            output_precision: ModelPrecision::Fp16,
            deleted: false,
        }
    }

    #[test]
    fn invalid_registry_never_deletes_staging_or_orphans_or_original() {
        for original in [
            b"broken".as_slice(),
            br#"{"schema":1,"items":[],"unknown":1}"#,
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            fs::create_dir(root.join("staging")).unwrap();
            fs::write(root.join("staging/keep.part"), b"keep").unwrap();
            let orphan = root.join(hex_id(UserModelId([9; 16])));
            fs::create_dir(&orphan).unwrap();
            fs::write(orphan.join("model.onnx"), b"keep").unwrap();
            fs::write(root.join("registry.json"), original).unwrap();
            assert!(Store::load(root.to_path_buf()).is_err());
            assert_eq!(fs::read(root.join("registry.json")).unwrap(), original);
            assert!(root.join("staging/keep.part").is_file());
            assert!(orphan.join("model.onnx").is_file());
        }
    }

    #[test]
    fn registry_rejects_invalid_fields_duplicates_and_count_limits() {
        let mut doc = Document {
            schema: 1,
            items: vec![record(1)],
        };
        validate_document(&doc).unwrap();
        doc.items.push(record(1));
        assert!(validate_document(&doc).is_err());
        doc.items = (0..33).map(record).collect();
        assert!(validate_document(&doc).is_err());
        for row in &mut doc.items {
            row.deleted = true;
        }
        validate_document(&doc).unwrap();
        doc.items = (0..65)
            .map(record)
            .map(|mut r| {
                r.deleted = true;
                r
            })
            .collect();
        assert!(validate_document(&doc).is_err());
        let mut row = record(1);
        row.id = "../outside".into();
        doc.items = vec![row];
        assert!(validate_document(&doc).is_err());
        assert!(validate_text("  ", "").is_err());
        assert!(validate_text("a\nb", "").is_err());
        assert!(validate_text("a", &"x".repeat(1001)).is_err());
        assert!(validate_text("名前", "任意のメモ").is_ok());
    }

    #[test]
    fn missing_registry_is_empty_and_unknown_names_are_preserved() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("not-an-id")).unwrap();
        fs::write(temp.path().join("readme.txt"), b"keep").unwrap();
        let store = Store::load(temp.path().to_path_buf()).unwrap();
        assert!(store.models().is_empty());
        assert!(temp.path().join("readme.txt").is_file());
        assert!(temp.path().join("not-an-id").is_dir());
    }

    #[test]
    fn logical_delete_keeps_old_path_until_next_start_and_stale_reference_stays_absent() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = Store::load(temp.path().to_path_buf()).unwrap();
        let mut row = record(1);
        let folder = temp.path().join(&row.id);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("model.onnx"), b"abc").unwrap();
        let modified = fs::metadata(folder.join("model.onnx"))
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap();
        row.modified_secs = modified.as_secs();
        row.modified_nanos = modified.subsec_nanos();
        store.document.items.push(row);
        store.save(&store.document).unwrap();
        let old = store.models().pop().unwrap();
        assert!(old.unavailable.is_none());
        store.delete(old.id).unwrap();
        assert!(store.models().is_empty());
        assert!(old.path.is_file());
        let store = Store::load(temp.path().to_path_buf()).unwrap();
        assert!(store.models().is_empty());
        assert!(!old.path.exists());
        assert!(store.document.items.is_empty());
    }

    #[test]
    fn registry_serialized_size_is_checked_before_replacing_original() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::load(temp.path().to_path_buf()).unwrap();
        store.save(&store.document).unwrap();
        let original = fs::read(temp.path().join("registry.json")).unwrap();
        let doc = Document {
            schema: 1,
            items: (0..64)
                .map(|id| {
                    let mut r = record(id);
                    r.deleted = id >= 32;
                    r.memo = "\0".repeat(1000);
                    r
                })
                .collect(),
        };
        assert!(store.save(&doc).is_err());
        assert_eq!(
            fs::read(temp.path().join("registry.json")).unwrap(),
            original
        );
    }

    #[cfg(windows)]
    #[test]
    fn managed_junction_is_rejected_without_deleting_target() {
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("keep"), b"keep").unwrap();
        // Junction creation does not require developer mode; use the repository's existing helper.
        let link = temp.path().join("staging");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(outside.path())
            .output()
            .unwrap();
        assert!(status.status.success());
        assert!(Store::load(temp.path().to_path_buf()).is_err());
        assert!(outside.path().join("keep").is_file());
        fs::remove_dir(link).unwrap();
    }
}
