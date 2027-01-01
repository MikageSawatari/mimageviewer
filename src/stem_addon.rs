//! Fixed release contracts and cached, verified model resolution for stem separation.
use crate::addon::{AddonKind, AddonOperation, AddonStatus, FileKind, ModelAddon, ModelIndex};
use crate::ai::runtime::directml::AdapterDisplayState;
use crate::stem::StemMode;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StemModelKind {
    Vocal,
    Four,
}

impl StemModelKind {
    pub const ALL: [Self; 2] = [Self::Vocal, Self::Four];

    pub fn from_mode(mode: StemMode) -> Self {
        match mode {
            StemMode::Vocals => Self::Vocal,
            StemMode::Four => Self::Four,
        }
    }

    pub(crate) fn mode(self) -> StemMode {
        match self {
            Self::Vocal => StemMode::Vocals,
            Self::Four => StemMode::Four,
        }
    }

    pub fn addon(self) -> AddonKind {
        match self {
            Self::Vocal => AddonKind::StemVocal,
            Self::Four => AddonKind::StemFour,
        }
    }

    pub fn directory(self) -> &'static str {
        match self {
            Self::Vocal => "stem-vocal",
            Self::Four => "stem-four",
        }
    }

    pub fn model_id(self) -> &'static str {
        match self {
            Self::Vocal => "stem-vocal-v1",
            Self::Four => "stem-four-v1",
        }
    }

    pub fn filename(self) -> &'static str {
        match self {
            Self::Vocal => "mel_band_roformer_vocals_fp16.onnx",
            Self::Four => "stem_fission_v1_small_fp16.onnx",
        }
    }

    pub fn model_bytes(self) -> u64 {
        match self {
            Self::Vocal => 459_887_393,
            Self::Four => 909_972_511,
        }
    }

    fn model_sha256(self) -> &'static str {
        match self {
            Self::Vocal => "c765251826d2e0d9ffd5d68c1940b4c126c4142d678593b03ba74b752da6bf56",
            Self::Four => "4f1baa6320dd1b0504ed82e0490ec24818b3b52c3d7d16756a71fc792d82265a",
        }
    }

    pub(crate) fn documents(self) -> &'static [(&'static str, FileKind, &'static [u8])] {
        match self {
            Self::Vocal => &[
                (
                    "LICENSE",
                    FileKind::License,
                    include_bytes!("../tools/stem_model/vocal/LICENSE"),
                ),
                (
                    "NOTICE",
                    FileKind::Notice,
                    include_bytes!("../tools/stem_model/vocal/NOTICE"),
                ),
            ],
            Self::Four => &[
                (
                    "LICENSE",
                    FileKind::License,
                    include_bytes!("../tools/stem_model/four/LICENSE"),
                ),
                (
                    "LICENSE_PupuM2D",
                    FileKind::License,
                    include_bytes!("../tools/stem_model/four/LICENSE_PupuM2D"),
                ),
                (
                    "NOTICE",
                    FileKind::Notice,
                    include_bytes!("../tools/stem_model/four/NOTICE"),
                ),
            ],
        }
    }

    pub fn required_bytes(self) -> u64 {
        match self {
            Self::Vocal => 7 * (1 << 29),
            Self::Four => 15 * (1 << 30),
        }
    }

    pub fn product_gb(self) -> u64 {
        match self {
            Self::Vocal => 4,
            Self::Four => 16,
        }
    }
}

pub(crate) fn validate_index(kind: AddonKind, index: &ModelIndex) -> Result<(), String> {
    let kind = match kind {
        AddonKind::StemVocal => StemModelKind::Vocal,
        AddonKind::StemFour => StemModelKind::Four,
        _ => return Err("Invalid stem model kind".into()),
    };
    let (model_bytes, model_sha256) = (kind.model_bytes(), kind.model_sha256());
    #[cfg(test)]
    let test_identity = TEST_MODEL_IDENTITY.with(|value| value.borrow().clone());
    #[cfg(test)]
    let (model_bytes, model_sha256) = test_identity
        .as_ref()
        .map_or((model_bytes, model_sha256), |(bytes, sha)| {
            (*bytes, sha.as_str())
        });
    let mut expected = vec![(
        kind.filename(),
        FileKind::Model,
        model_bytes,
        model_sha256.to_owned(),
    )];
    expected.extend(kind.documents().iter().map(|(name, ty, bytes)| {
        (
            *name,
            *ty,
            bytes.len() as u64,
            format!("{:x}", Sha256::digest(bytes)),
        )
    }));
    if index.schema != 1 || index.model_id != kind.model_id() || index.files.len() != expected.len()
    {
        return Err("Invalid stem index identity or file count".into());
    }
    for file in &index.files {
        crate::addon::validate_name_for_kind(kind.addon(), &file.name)?;
        crate::addon::validate_hash_for_kind(kind.addon(), &file.sha256)?;
        let Some(position) = expected
            .iter()
            .position(|(name, ty, _, _)| *name == file.name && *ty == file.kind)
        else {
            return Err("Unexpected or duplicate stem addon file".into());
        };
        let (_, _, bytes, sha256) = expected.swap_remove(position);
        if file.license != "MIT"
            || !file.parts.is_empty()
            || file.bytes != bytes
            || !file.sha256.eq_ignore_ascii_case(&sha256)
        {
            return Err("Invalid stem addon size, SHA-256, license or parts".into());
        }
    }
    Ok(())
}

// The transport tests exercise the real installer and scanner on tiny assets,
// only on the thread executing the test. Production always uses the pinned identity.
#[cfg(test)]
thread_local! {
    static TEST_MODEL_IDENTITY: std::cell::RefCell<Option<(u64, String)>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_test_model_identity<T>(bytes: u64, sha256: &str, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<(u64, String)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_MODEL_IDENTITY.with(|value| value.replace(self.0.take()));
        }
    }
    let _restore =
        Restore(TEST_MODEL_IDENTITY.with(|value| value.replace(Some((bytes, sha256.to_owned())))));
    run()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StemGpuAvailability {
    Checking,
    Unavailable,
    NoDedicatedMemory,
    Insufficient(u64),
    Available,
}

impl StemGpuAvailability {
    pub fn can_download(self) -> bool {
        self == Self::Available
    }

    pub fn reason(self) -> Option<String> {
        match self {
            Self::Checking => Some("GPU を確認中...".into()),
            Self::Unavailable => Some("使える GPU がありません".into()),
            Self::NoDedicatedMemory => Some("専用 GPU メモリがありません".into()),
            Self::Insufficient(bytes) => Some(format!(
                "この PC の GPU メモリ ({:.1} GB) では使えません",
                bytes as f64 / (1u64 << 30) as f64
            )),
            Self::Available => None,
        }
    }
}

pub(crate) fn gpu_availability(
    kind: StemModelKind,
    state: &AdapterDisplayState,
) -> StemGpuAvailability {
    match state {
        AdapterDisplayState::Checking => StemGpuAvailability::Checking,
        AdapterDisplayState::Unavailable => StemGpuAvailability::Unavailable,
        AdapterDisplayState::Ready(adapter) if adapter.dedicated_bytes == 0 => {
            StemGpuAvailability::NoDedicatedMemory
        }
        AdapterDisplayState::Ready(adapter) if adapter.dedicated_bytes < kind.required_bytes() => {
            StemGpuAvailability::Insufficient(adapter.dedicated_bytes)
        }
        AdapterDisplayState::Ready(_) => StemGpuAvailability::Available,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PartAvailability {
    #[default]
    Checking,
    Missing,
    Busy,
    Gpu(StemGpuAvailability),
    Available,
}

pub(crate) fn part_availability(owner: &ModelAddon, gpu: StemGpuAvailability) -> PartAvailability {
    if owner.operation() != AddonOperation::None {
        PartAvailability::Busy
    } else if !owner.has_scanned() || owner.is_scanning() || gpu == StemGpuAvailability::Checking {
        PartAvailability::Checking
    } else if !gpu.can_download() {
        PartAvailability::Gpu(gpu)
    } else if !owner.status().is_installed() {
        PartAvailability::Missing
    } else {
        PartAvailability::Available
    }
}

pub(crate) struct StemAddon {
    pub owner: ModelAddon,
}

impl StemAddon {
    pub fn new(kind: StemModelKind, root: PathBuf) -> Self {
        Self {
            owner: ModelAddon::new_for_kind(kind.addon(), root),
        }
    }

    pub fn installed_model(&self) -> Option<(&Path, &str)> {
        if self.owner.operation() != AddonOperation::None || self.owner.is_scanning() {
            return None;
        }
        match self.owner.status() {
            AddonStatus::Valid {
                model_path,
                model_id,
                ..
            } => Some((model_path, model_id)),
            _ => None,
        }
    }

    pub fn start_install(&mut self, gpu: StemGpuAvailability) -> Result<(), String> {
        if !gpu.can_download() {
            return Err(gpu.reason().unwrap_or_default());
        }
        self.owner.start_install()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon::ModelFile;
    use crate::ai::runtime::directml::{AdapterDisplay, AdapterKind};

    fn fixture(kind: StemModelKind) -> ModelIndex {
        let mut files = vec![(
            kind.filename(),
            FileKind::Model,
            kind.model_bytes(),
            kind.model_sha256().to_owned(),
        )];
        files.extend(kind.documents().iter().map(|(name, ty, bytes)| {
            (
                *name,
                *ty,
                bytes.len() as u64,
                format!("{:x}", Sha256::digest(bytes)),
            )
        }));
        ModelIndex {
            schema: 1,
            model_id: kind.model_id().into(),
            files: files
                .into_iter()
                .map(|(name, ty, bytes, sha256)| ModelFile {
                    name: name.into(),
                    bytes,
                    kind: ty,
                    sha256,
                    license: "MIT".into(),
                    parts: vec![],
                })
                .collect(),
        }
    }

    #[test]
    fn stem_1406_index_contract() {
        for kind in StemModelKind::ALL {
            let index = fixture(kind);
            index.validate_for(kind.addon()).unwrap();
            let other = if kind == StemModelKind::Vocal {
                StemModelKind::Four
            } else {
                StemModelKind::Vocal
            };
            assert!(index.validate_for(other.addon()).is_err());
            for change in 0..13 {
                let mut bad = index.clone();
                match change {
                    0 => {
                        bad.files.pop();
                    }
                    1 => bad.files.push(bad.files[0].clone()),
                    2 => bad.files[0].name = "other.onnx".into(),
                    3 => bad.files[0].kind = FileKind::Notice,
                    4 => bad.files[0].license = "Apache-2.0".into(),
                    5 => bad.model_id = "other".into(),
                    6 => bad.files[0].bytes -= 1,
                    7 => bad.files[1].bytes -= 1,
                    8 => bad.files[0].sha256 = "0".repeat(64),
                    9 => bad.schema = 2,
                    10 => {
                        bad.files[0].parts = vec![crate::addon::ModelPart {
                            name: "part".into(),
                            bytes: 1,
                            sha256: "0".repeat(64),
                        }]
                    }
                    11 => bad.files[1] = bad.files[0].clone(),
                    _ => bad.files[1].sha256 = "0".repeat(64),
                }
                assert!(bad.validate_for(kind.addon()).is_err(), "{change}");
            }
        }
    }

    fn adapter(bytes: u64) -> AdapterDisplayState {
        AdapterDisplayState::Ready(AdapterDisplay {
            name: "fixture".into(),
            device_id: 0,
            dedicated_bytes: bytes,
            shared_bytes: 0,
            kind: AdapterKind::Discrete,
        })
    }

    #[test]
    fn stem_1406_four_gpu_boundary() {
        use StemGpuAvailability::{Available, Insufficient};
        let mut failures = Vec::new();
        for (bytes, vocal, four) in [
            (15u64 << 30, Available, Available),
            (
                (15u64 << 30) - 1,
                Available,
                Insufficient((15u64 << 30) - 1),
            ),
            (8u64 << 30, Available, Insufficient(8u64 << 30)),
            (12u64 << 30, Available, Insufficient(12u64 << 30)),
        ] {
            let actual = (
                gpu_availability(StemModelKind::Vocal, &adapter(bytes)),
                gpu_availability(StemModelKind::Four, &adapter(bytes)),
            );
            if actual != (vocal, four) {
                failures.push(format!("{bytes}: {actual:?} != {:?}", (vocal, four)));
            }
        }
        if StemModelKind::Four.required_bytes() != 15u64 << 30
            || StemModelKind::Four.product_gb() != 16
        {
            failures.push("4-part product threshold mismatch".into());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_gpu_boundaries_and_no_install_request() {
        for kind in StemModelKind::ALL {
            let temp = tempfile::tempdir().unwrap();
            let mut addon = StemAddon::new(kind, temp.path().join("model"));
            assert_eq!(
                gpu_availability(kind, &adapter(kind.required_bytes())),
                StemGpuAvailability::Available
            );
            for (state, expected) in [
                (
                    adapter(kind.required_bytes() - 1),
                    StemGpuAvailability::Insufficient(kind.required_bytes() - 1),
                ),
                (adapter(0), StemGpuAvailability::NoDedicatedMemory),
                (
                    AdapterDisplayState::Unavailable,
                    StemGpuAvailability::Unavailable,
                ),
                (AdapterDisplayState::Checking, StemGpuAvailability::Checking),
            ] {
                assert_eq!(gpu_availability(kind, &state), expected);
                assert!(addon.start_install(expected).is_err());
                assert_eq!(addon.owner.operation(), AddonOperation::None);
                assert!(!addon.owner.root().exists());
            }
        }
    }
}
