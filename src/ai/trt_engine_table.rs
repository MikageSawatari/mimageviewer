//! Fixed standard pack identities shared by distribution and worker routing.
use super::ModelKind;

pub const ENGINE_SET_ALL_STANDARD: u32 = 2;

#[derive(Debug, Clone, Copy)]
pub struct PublishedIdentity {
    pub engine_bytes: u64,
    pub engine_sha256: &'static str,
    pub profile_bytes: Option<u64>,
    pub profile_sha256: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub struct EngineEntry {
    pub kind: ModelKind,
    pub engine_filename: &'static str,
    pub profile_filename: Option<&'static str>,
    pub published: Option<PublishedIdentity>,
}

pub const ENGINES: &[EngineEntry] = &[
    EngineEntry {
        kind: ModelKind::UpscaleRealEsrganX4Plus,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_8455103445195220972_0_0_fp16_sm80+.engine",
        profile_filename: Some(
            "TensorrtExecutionProvider_TRTKernel_graph_main_graph_8455103445195220972_0_0_fp16_sm80+.profile",
        ),
        published: Some(PublishedIdentity {
            engine_bytes: 80781548,
            engine_sha256: "f8faa66affb543caaeb875ea02b325fe932d0a0a6700d997059aeafb41912ff0",
            profile_bytes: Some(42),
            profile_sha256: Some(
                "d1cfb66981e08d53b5ca699628fe03c8922259c0e7a132fd6666b79da8264b6a",
            ),
        }),
    },
    EngineEntry {
        kind: ModelKind::UpscaleRealEsrganAnime6B,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_17022472180114412884_0_0_fp16_sm80+.engine",
        profile_filename: Some(
            "TensorrtExecutionProvider_TRTKernel_graph_main_graph_17022472180114412884_0_0_fp16_sm80+.profile",
        ),
        published: Some(PublishedIdentity {
            engine_bytes: 22225868,
            engine_sha256: "efffbbea7a81401f861a06c8b53866e48f020802dc2e3f64089b8a459d88ee3f",
            profile_bytes: Some(42),
            profile_sha256: Some(
                "d1cfb66981e08d53b5ca699628fe03c8922259c0e7a132fd6666b79da8264b6a",
            ),
        }),
    },
    EngineEntry {
        kind: ModelKind::UpscaleRealCugan4x,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_10296723668066820755_0_0_fp16_sm80+.engine",
        profile_filename: Some(
            "TensorrtExecutionProvider_TRTKernel_graph_main_graph_10296723668066820755_0_0_fp16_sm80+.profile",
        ),
        published: Some(PublishedIdentity {
            engine_bytes: 11396700,
            engine_sha256: "09f9179f02f3bac3da61550787953ab950dd94e60e1884c19f360e89c925ffc5",
            profile_bytes: Some(42),
            profile_sha256: Some(
                "d1cfb66981e08d53b5ca699628fe03c8922259c0e7a132fd6666b79da8264b6a",
            ),
        }),
    },
    EngineEntry {
        kind: ModelKind::UpscaleNmkdSiax4x,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_17020569797435611132_0_0_fp16_sm80+.engine",
        profile_filename: Some(
            "TensorrtExecutionProvider_TRTKernel_graph_main_graph_17020569797435611132_0_0_fp16_sm80+.profile",
        ),
        published: Some(PublishedIdentity {
            engine_bytes: 81399548,
            engine_sha256: "c6fc86f2d04fe6d3b2b200456daf44dd75b871546763ffa61ded8cdd48c22998",
            profile_bytes: Some(42),
            profile_sha256: Some(
                "d1cfb66981e08d53b5ca699628fe03c8922259c0e7a132fd6666b79da8264b6a",
            ),
        }),
    },
    EngineEntry {
        kind: ModelKind::DenoiseRealplksr,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_13246061261915126115_0_0_fp16_sm80+.engine",
        profile_filename: None,
        published: Some(PublishedIdentity {
            engine_bytes: 39771804,
            engine_sha256: "55dac572527b6898be609cf82fa72e97efecdc8a7d4299fb29425a35ec72f70e",
            profile_bytes: None,
            profile_sha256: None,
        }),
    },
    EngineEntry {
        kind: ModelKind::UpscaleRealEsrGeneralV3,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_17743400742132924805_0_0_fp16_sm80+.engine",
        profile_filename: Some(
            "TensorrtExecutionProvider_TRTKernel_graph_main_graph_17743400742132924805_0_0_fp16_sm80+.profile",
        ),
        published: None,
    },
    EngineEntry {
        kind: ModelKind::UpscaleNomosUni2x,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_4512576452533796509_0_0_fp16_sm80+.engine",
        profile_filename: Some(
            "TensorrtExecutionProvider_TRTKernel_graph_main_graph_4512576452533796509_0_0_fp16_sm80+.profile",
        ),
        published: None,
    },
];

pub fn entry(kind: ModelKind) -> Option<&'static EngineEntry> {
    ENGINES.iter().find(|entry| entry.kind == kind)
}

/// Unknown sets retain only the five published v3 engines.
pub fn engines_for_set(engine_set: Option<u32>) -> impl Iterator<Item = &'static EngineEntry> {
    ENGINES.iter().filter(move |entry| {
        engine_set == Some(ENGINE_SET_ALL_STANDARD) || entry.published.is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn trt_engine_table_names_catalog_and_published_profiles() {
        let mut kinds = HashSet::new();
        let mut names = HashSet::new();
        assert_eq!(ENGINES.len(), 7);
        for entry in ENGINES {
            assert!(kinds.insert(entry.kind));
            assert!(names.insert(entry.engine_filename));
            assert!(super::super::model_catalog::builtin(entry.kind).is_some());
            let stem = entry.engine_filename.strip_suffix(".engine").unwrap();
            let number = stem
                .strip_prefix("TensorrtExecutionProvider_TRTKernel_graph_main_graph_")
                .unwrap()
                .strip_suffix("_0_0_fp16_sm80+")
                .unwrap();
            assert!(!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
            if let Some(profile) = entry.profile_filename {
                assert!(names.insert(profile));
                assert_eq!(profile, format!("{stem}.profile"));
            }
            if let Some(identity) = entry.published {
                assert_eq!(
                    entry.profile_filename.is_some(),
                    entry.kind != ModelKind::DenoiseRealplksr
                );
                assert_eq!(identity.profile_bytes, entry.profile_filename.map(|_| 42));
                assert_eq!(
                    identity.profile_sha256.is_some(),
                    entry.profile_filename.is_some()
                );
                for hash in std::iter::once(identity.engine_sha256).chain(identity.profile_sha256) {
                    assert_eq!(hash.len(), 64);
                    assert!(
                        hash.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    );
                }
            }
        }
    }

    #[test]
    fn trt_engine_table_sets_preserve_current_worker_models() {
        let published: HashSet<_> = engines_for_set(None).map(|e| e.kind).collect();
        assert_eq!(published.len(), 5);
        let workers: HashSet<_> = super::super::trt_worker_lifecycle::TRT_WORKER_MODEL_KINDS
            .iter()
            .copied()
            .collect();
        assert_eq!(workers.len(), 7);
        assert!(published.is_subset(&workers));
        assert_eq!(workers, ENGINES.iter().map(|entry| entry.kind).collect());
        assert_eq!(
            published,
            engines_for_set(Some(999)).map(|e| e.kind).collect()
        );
        assert_eq!(engines_for_set(Some(ENGINE_SET_ALL_STANDARD)).count(), 7);
    }
}
