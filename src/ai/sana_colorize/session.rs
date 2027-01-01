//! Five dynamic-shape DirectML sessions, exclusively owned by the colorize
//! worker. They never enter the shared AI model-session cache.

use std::path::{Path, PathBuf};
use std::time::Instant;

use ort::session::{Session, SessionOutputs};
use ort::value::Tensor;

use crate::ai::AiError;
use crate::ai::runtime::directml::DirectMlOnlyError;
use crate::sana_colorize_addon::Graph;

use super::AiColorizeResult;
use super::input::SanaInput;
use super::sampler::{self, HostTensor, StepCache};
use super::tags::AiColorizeTags;

// Evaluate tensor construction before entering the inference-only guard. Drop
// it immediately after run, including errors/unwinding, before output extraction.
macro_rules! run_gpu_graph {
    ($session:expr, $inputs:expr) => {{
        let inputs = $inputs;
        let _gpu_inference = crate::ai::gpu_pressure::GpuInferenceGuard::new();
        $session.run(inputs)
    }};
}

pub(super) struct SanaSessions {
    encode: Session,
    head: Session,
    blocks: Session,
    out: Session,
    decode: Session,
    last_stats: (usize, usize),
}

#[derive(Debug)]
pub(super) enum SessionLoadError {
    DirectMlUnavailable(String),
    Failed(String),
}

impl From<DirectMlOnlyError> for SessionLoadError {
    fn from(error: DirectMlOnlyError) -> Self {
        match error {
            DirectMlOnlyError::Provider(error) => Self::DirectMlUnavailable(error.to_string()),
            DirectMlOnlyError::Model(error) => Self::Failed(error.to_string()),
        }
    }
}

fn tensor(value: &HostTensor) -> Result<Tensor<f32>, AiError> {
    Tensor::from_array((value.shape.clone(), value.data.clone()))
        .map_err(|e| AiError::ort_status(&e, format!("Sana tensor: {e}")))
}

fn extract(outputs: &SessionOutputs<'_>, index: usize, graph: &str) -> Result<HostTensor, AiError> {
    if index >= outputs.len() {
        return Err(AiError::ImageProcessing(format!(
            "Sana {graph}: missing output {index}"
        )));
    }
    let (shape, data) = outputs[index]
        .try_extract_tensor::<f32>()
        .map_err(|e| AiError::ort_status(&e, format!("Sana {graph} output {index}: {e}")))?;
    Ok(HostTensor {
        shape: shape.to_vec(),
        data: data.to_vec(),
    })
}

/// Each graph receives zeros at its real inference input shapes. In particular,
/// the transformer uses batch two and flattened tokens, while the VAE uses
/// batch one and spatial latents. This is one graph pass, not a sampler run.
struct WarmupInputs {
    bw: HostTensor,
    latent: HostTensor,
    latent2: HostTensor,
    feat2: HostTensor,
    hidden: HostTensor,
    enc: HostTensor,
    temb: HostTensor,
    emb_t: HostTensor,
    t: HostTensor,
    ink: HostTensor,
    tag_shape: Vec<i64>,
    tag_ids: Vec<i64>,
}

impl WarmupInputs {
    fn new() -> Self {
        let zeros = |shape: &[i64]| HostTensor {
            shape: shape.to_vec(),
            data: vec![0.; shape.iter().map(|&n| n as usize).product()],
        };
        let (h, w) = (768, 512);
        let (lh, lw) = (h / 32, w / 32);
        Self {
            bw: zeros(&[1, 3, h, w]),
            latent: zeros(&[1, 32, lh, lw]),
            latent2: zeros(&[2, 32, lh, lw]),
            feat2: zeros(&[2, 64, lh, lw]),
            hidden: zeros(&[2, lh * lw, 1152]),
            enc: zeros(&[2, 5, 1152]),
            temb: zeros(&[2, 6912]),
            emb_t: zeros(&[2, 1152]),
            t: zeros(&[2]),
            ink: zeros(&[1]),
            tag_shape: vec![2, 5],
            tag_ids: vec![0; 10],
        }
    }
}

/// Keep readiness at the load boundary: callers never receive unwarmed sessions,
/// and every newly loaded set is warmed, including profiled verification loads.
fn finish_loading<S>(
    mut sessions: S,
    mut run: impl FnMut(&mut S, Graph, &WarmupInputs) -> Result<(), AiError>,
) -> Result<S, SessionLoadError> {
    let inputs = WarmupInputs::new();
    for graph in Graph::ALL {
        run(&mut sessions, graph, &inputs).map_err(|error| {
            SessionLoadError::Failed(format!("Sana {} warmup: {error}", graph.filename()))
        })?;
    }
    Ok(sessions)
}

impl SanaSessions {
    /// Worker only. Uses the process's existing ORT environment (including when
    /// the normal upscale backend is TensorRT), and never initializes another.
    pub fn load(model_dir: &Path) -> Result<Self, SessionLoadError> {
        Self::load_paths(Graph::ALL.map(|graph| model_dir.join(graph.filename())))
    }

    fn load_paths(paths: [PathBuf; 5]) -> Result<Self, SessionLoadError> {
        Self::load_paths_with_profile(paths, None)
    }

    fn load_paths_with_profile(
        paths: [PathBuf; 5],
        profile_dir: Option<&Path>,
    ) -> Result<Self, SessionLoadError> {
        let environment = crate::ai::runtime::sana_ort_environment()
            .map_err(|error| SessionLoadError::DirectMlUnavailable(error.to_string()))?;
        let load = |path: &Path| {
            let started = Instant::now();
            let result = if let Some(dir) = profile_dir {
                let prefix = dir.join(path.file_name().expect("graph file name"));
                crate::ai::runtime::directml::create_session_directml_only_profiled(
                    environment,
                    path,
                    Some(&prefix),
                )
            } else {
                crate::ai::runtime::directml::create_session_directml_only_typed(
                    environment,
                    path,
                    crate::ai::runtime::directml::DirectMlSessionLogs::Standard,
                )
            }
            .map_err(SessionLoadError::from);
            crate::log!(
                "[AI Sana] session {}: {:.1}ms, success={}",
                path.display(),
                started.elapsed().as_secs_f64() * 1000.,
                result.is_ok()
            );
            result
        };
        finish_loading(
            Self {
                encode: load(&paths[0])?,
                head: load(&paths[1])?,
                blocks: load(&paths[2])?,
                out: load(&paths[3])?,
                decode: load(&paths[4])?,
                last_stats: (0, 0),
            },
            Self::run_warmup_graph,
        )
    }

    fn run_warmup_graph(&mut self, graph: Graph, input: &WarmupInputs) -> Result<(), AiError> {
        let result = match graph {
            Graph::Encode => run_gpu_graph!(self.encode, ort::inputs!["bw" => tensor(&input.bw)?]),
            Graph::Head => {
                let ids = Tensor::from_array((input.tag_shape.clone(), input.tag_ids.clone()))
                    .map_err(|e| AiError::ort_status(&e, format!("Sana warmup tag IDs: {e}")))?;
                run_gpu_graph!(
                    self.head,
                    ort::inputs![
                        "z_t" => tensor(&input.latent2)?, "z_bw" => tensor(&input.latent2)?,
                        "feat" => tensor(&input.feat2)?, "t" => tensor(&input.t)?, "tag_ids" => ids,
                    ]
                )
            }
            Graph::Blocks => run_gpu_graph!(
                self.blocks,
                ort::inputs![
                    "h0" => tensor(&input.hidden)?, "feat" => tensor(&input.feat2)?,
                    "enc" => tensor(&input.enc)?, "temb" => tensor(&input.temb)?,
                ]
            ),
            Graph::Out => run_gpu_graph!(
                self.out,
                ort::inputs![
                    "hn" => tensor(&input.hidden)?, "emb_t" => tensor(&input.emb_t)?,
                    "feat" => tensor(&input.feat2)?,
                ]
            ),
            Graph::Decode => run_gpu_graph!(
                self.decode,
                ort::inputs![
                    "z" => tensor(&input.latent)?, "bw" => tensor(&input.bw)?,
                    "ink" => tensor(&input.ink)?,
                ]
            ),
        };
        result
            .map(|_| ())
            .map_err(|e| AiError::ort_status(&e, format!("Sana {} warmup: {e}", graph.filename())))
    }

    pub fn last_stats(&self) -> (usize, usize) {
        self.last_stats
    }

    /// `None` is cancellation, not an inference failure. The closure is checked
    /// at every step boundary and before/after encode and decode.
    pub fn infer(
        &mut self,
        input: &SanaInput,
        tags: AiColorizeTags,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AiColorizeResult>, AiError> {
        self.last_stats = (0, 0);
        if cancel() {
            return Ok(None);
        }
        let bw = sampler::grayscale_input(input.w, input.h, &input.luma)?;
        let noise = sampler::noise(input.w, input.h);
        let rgb = self.run_tensors(&bw, &noise, tags.ids(), sampler::CACHE_THRESHOLD, cancel)?;
        rgb.map(|rgb| {
            Ok(AiColorizeResult {
                w: input.w,
                h: input.h,
                rgb: sampler::rgb_bytes(&rgb, input.w, input.h)?,
            })
        })
        .transpose()
    }

    fn run_tensors(
        &mut self,
        bw: &HostTensor,
        noise: &HostTensor,
        tags: [u8; 5],
        cache_threshold: f32,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<HostTensor>, AiError> {
        self.last_stats = (0, 0);
        if cancel() {
            return Ok(None);
        }
        if bw.shape.len() != 4 {
            return Err(AiError::ImageProcessing("Sana input must be NCHW".into()));
        }
        let (h, w) = (bw.shape[2], bw.shape[3]);
        if h <= 0 || w <= 0 || h % 32 != 0 || w % 32 != 0 || h > 1536 || w > 1536 {
            return Err(AiError::ImageProcessing(
                "Invalid Sana tensor dimensions".into(),
            ));
        }
        let (lh, lw) = (h / 32, w / 32);
        bw.expect_shape(&[1, 3, h, w], "input")?;
        noise.expect_shape(&[1, 32, lh, lw], "noise")?;
        let encoded = run_gpu_graph!(self.encode, ort::inputs!["bw" => tensor(bw)?])
            .map_err(|e| AiError::ort_status(&e, format!("Sana encode: {e}")))?;
        let (z_bw, feat) = (
            extract(&encoded, 0, "encode")?,
            extract(&encoded, 1, "encode")?,
        );
        drop(encoded);
        if cancel() {
            return Ok(None);
        }
        z_bw.expect_shape(&[1, 32, lh, lw], "encoded latent")?;
        feat.expect_shape(&[1, 64, lh, lw], "encoded features")?;
        let (z_bw2, feat2) = (z_bw.twice(), feat.twice());
        let ids = Tensor::from_array((vec![2i64, 5], sampler::tag_batch(tags)))
            .map_err(|e| AiError::ort_status(&e, format!("Sana tag IDs: {e}")))?;
        let mut z = noise.clone();
        let sigmas = sampler::sigmas();
        let mut cache = StepCache::default();
        for index in 0..sampler::STEPS {
            if cancel() {
                return Ok(None);
            }
            let t = Tensor::from_array((vec![2i64], vec![sigmas[index] * 1000.; 2]))
                .map_err(|e| AiError::ort_status(&e, format!("Sana timestep: {e}")))?;
            let outputs = run_gpu_graph!(
                self.head,
                ort::inputs![
                    "z_t" => tensor(&z.twice())?, "z_bw" => tensor(&z_bw2)?,
                    "feat" => tensor(&feat2)?, "t" => t, "tag_ids" => ids.clone(),
                ]
            )
            .map_err(|e| AiError::ort_status(&e, format!("Sana head: {e}")))?;
            let (h0, r0, enc, temb, emb_t) = (
                extract(&outputs, 0, "head")?,
                extract(&outputs, 1, "head")?,
                extract(&outputs, 2, "head")?,
                extract(&outputs, 3, "head")?,
                extract(&outputs, 4, "head")?,
            );
            drop(outputs);
            let hidden_shape = [2, lh * lw, 1152];
            h0.expect_shape(&hidden_shape, "head hidden")?;
            r0.expect_shape(&hidden_shape, "head residual")?;
            enc.expect_shape(&[2, 5, 1152], "tag embeddings")?;
            temb.expect_shape(&[2, 6912], "time embedding")?;
            emb_t.expect_shape(&[2, 1152], "output time embedding")?;
            let hn = if let Some(reused) = cache.reuse(&h0, &r0, cache_threshold) {
                self.last_stats.1 += 1;
                reused
            } else {
                let outputs = run_gpu_graph!(
                    self.blocks,
                    ort::inputs![
                        "h0" => tensor(&h0)?, "feat" => tensor(&feat2)?,
                        "enc" => tensor(&enc)?, "temb" => tensor(&temb)?,
                    ]
                )
                .map_err(|e| AiError::ort_status(&e, format!("Sana blocks: {e}")))?;
                let hn = extract(&outputs, 0, "blocks")?;
                drop(outputs);
                hn.expect_shape(&hidden_shape, "blocks hidden")?;
                cache.record(&h0, r0, &hn);
                self.last_stats.0 += 1;
                hn
            };
            let outputs = run_gpu_graph!(
                self.out,
                ort::inputs![
                    "hn" => tensor(&hn)?, "emb_t" => tensor(&emb_t)?, "feat" => tensor(&feat2)?,
                ]
            )
            .map_err(|e| AiError::ort_status(&e, format!("Sana out: {e}")))?;
            let velocity = extract(&outputs, 0, "out")?;
            drop(outputs);
            sampler::euler_step(&mut z, &velocity, sigmas[index + 1] - sigmas[index])?;
        }
        if cancel() {
            return Ok(None);
        }
        let ink = Tensor::from_array((vec![1i64], vec![1.0f32]))
            .map_err(|e| AiError::ort_status(&e, format!("Sana ink: {e}")))?;
        let decoded = run_gpu_graph!(
            self.decode,
            ort::inputs!["z" => tensor(&z)?, "bw" => tensor(bw)?, "ink" => ink]
        )
        .map_err(|e| AiError::ort_status(&e, format!("Sana decode: {e}")))?;
        let rgb = extract(&decoded, 0, "decode")?;
        drop(decoded);
        if cancel() {
            return Ok(None);
        }
        rgb.expect_shape(&[1, 3, h, w], "decode output")?;
        Ok(Some(rgb))
    }
}

#[cfg(test)]
mod warmup_tests {
    use super::*;

    #[test]
    fn ai_colorize_every_load_runs_all_graphs_once_at_portrait_shape_with_zero_inputs() {
        for _ in 0..2 {
            let graphs = finish_loading(Vec::new(), |graphs, graph, input| {
                graphs.push(graph);
                for (tensor, shape) in [
                    (&input.bw, vec![1, 3, 768, 512]),
                    (&input.latent, vec![1, 32, 24, 16]),
                    (&input.latent2, vec![2, 32, 24, 16]),
                    (&input.feat2, vec![2, 64, 24, 16]),
                    (&input.hidden, vec![2, 384, 1152]),
                    (&input.enc, vec![2, 5, 1152]),
                    (&input.temb, vec![2, 6912]),
                    (&input.emb_t, vec![2, 1152]),
                    (&input.t, vec![2]),
                    (&input.ink, vec![1]),
                ] {
                    tensor.expect_shape(&shape, "warmup fixture")?;
                    assert!(tensor.data.iter().all(|&value| value == 0.));
                }
                assert_eq!(input.tag_shape, [2, 5]);
                assert_eq!(input.tag_ids, vec![0i64; 10]);
                Ok(())
            })
            .unwrap();
            assert_eq!(graphs, Graph::ALL);
        }
    }

    #[test]
    fn ai_colorize_warmup_failure_fails_load_and_drops_sessions_without_running_later_graphs() {
        use std::cell::{Cell, RefCell};
        struct FakeSessions<'a>(&'a Cell<bool>);
        impl Drop for FakeSessions<'_> {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }
        for failed in Graph::ALL {
            let dropped = Cell::new(false);
            let visited = RefCell::new(Vec::new());
            let result = finish_loading(FakeSessions(&dropped), |_, graph, _| {
                visited.borrow_mut().push(graph);
                if graph == failed {
                    Err(AiError::ImageProcessing("fake graph failure".into()))
                } else {
                    Ok(())
                }
            });
            let Err(SessionLoadError::Failed(message)) = result else {
                panic!("warmup failure must fail session loading");
            };
            assert!(message.contains(failed.filename()));
            assert!(message.contains("fake graph failure"));
            assert!(dropped.get());
            let count = Graph::ALL
                .iter()
                .position(|&graph| graph == failed)
                .unwrap()
                + 1;
            assert_eq!(*visited.borrow(), Graph::ALL[..count]);
        }
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;

    fn read_f32(path: &Path) -> Vec<f32> {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(bytes.len() % 4, 0, "invalid f32 dump {}", path.display());
        bytes
            .chunks_exact(4)
            .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()))
            .collect()
    }

    /// Run only through run-heavy.ps1 -Gpu. MODEL_DIR points at research
    /// compare/models/sana; DUMP_DIR may override ort-trial/dump75_512x736_dml_int8
    /// (or another INT8 DirectML dump with both rgb.f32 and rgb_cache.f32). For a built
    /// distribution pack set MODEL_SUFFIX=onnx; research defaults to dml.onnx.
    #[test]
    fn directml_dump_matches_ort_trial_cache_on_and_off_when_configured() {
        let Some(models) = std::env::var_os("MIV_SANA_MODEL_DIR") else {
            eprintln!("Sana GPU comparison skipped: MIV_SANA_MODEL_DIR is unset");
            return;
        };
        let model_dir = PathBuf::from(models);
        let dump = std::env::var_os("MIV_SANA_DUMP_DIR").map(PathBuf::from).unwrap_or_else(|| {
            let relative = model_dir.ancestors().nth(3)
                .map(|root| root.join("ort-trial").join("dump75_512x736_dml_int8"));
            relative.filter(|path| path.join("shape.txt").is_file()).unwrap_or_else(|| {
                PathBuf::from(r"C:\home\mimageviewer-research\colorize-2026-12\ort-trial\dump75_512x736_dml_int8")
            })
        });
        crate::test_gpu_group::assert_gpu_test_group();
        let _data_lock = crate::data_dir::test_override_lock();
        let scratch = tempfile::tempdir().expect("isolated Sana GPU scratch directory");
        crate::data_dir::set_test_override(Some(scratch.path().to_path_buf()));
        struct RestoreDataDir;
        impl Drop for RestoreDataDir {
            fn drop(&mut self) {
                crate::data_dir::set_test_override(None);
            }
        }
        let _restore = RestoreDataDir;
        let dimensions: Vec<usize> = std::fs::read_to_string(dump.join("shape.txt"))
            .unwrap()
            .split_whitespace()
            .map(|value| value.parse().unwrap())
            .collect();
        assert_eq!(dimensions.len(), 2);
        let (w, h) = (dimensions[0], dimensions[1]);
        let bw = HostTensor {
            shape: vec![1, 3, h as i64, w as i64],
            data: read_f32(&dump.join("bw.f32")),
        };
        let noise = HostTensor {
            shape: vec![1, 32, (h / 32) as i64, (w / 32) as i64],
            data: read_f32(&dump.join("noise.f32")),
        };
        assert_eq!(noise.data, sampler::noise(w, h).data, "seed-zero RNG drift");
        let suffix = std::env::var("MIV_SANA_MODEL_SUFFIX").unwrap_or_else(|_| "dml.onnx".into());
        let paths = Graph::ALL.map(|graph| {
            model_dir.join(format!(
                "{}.{}",
                graph.filename().trim_end_matches(".onnx"),
                suffix
            ))
        });
        let mut sessions = SanaSessions::load_paths_with_profile(paths, Some(scratch.path()))
            .expect("DirectML-only Sana load");
        for (threshold, expected_name) in
            [(0., "rgb.f32"), (sampler::CACHE_THRESHOLD, "rgb_cache.f32")]
        {
            let actual = sessions
                .run_tensors(&bw, &noise, [0; 5], threshold, &mut || false)
                .expect("Sana inference")
                .expect("not cancelled");
            let expected = read_f32(&dump.join(expected_name));
            assert_eq!(actual.data.len(), expected.len());
            assert!(
                actual
                    .data
                    .iter()
                    .chain(&expected)
                    .all(|value| value.is_finite())
            );
            let mad: f64 = actual
                .data
                .iter()
                .zip(&expected)
                .map(|(a, b)| (*a as f64 - *b as f64).abs())
                .sum::<f64>()
                / expected.len() as f64;
            assert!(mad < 0.001, "{expected_name}: MAD={mad}, expected <0.001");
            let (full, skipped) = sessions.last_stats();
            assert_eq!(full + skipped, sampler::STEPS);
            if threshold == 0. {
                assert_eq!(skipped, 0);
            } else {
                assert!(skipped > 0);
            }
            eprintln!("Sana {expected_name}: MAD={mad:.7}, full={full}, skipped={skipped}");
        }
        // ORT's profiler records provider and op_name for executed kernel nodes,
        // including fused DirectML partitions. Inspect the actual execution,
        // rather than treating successful provider registration as placement proof.
        let mut directml_kernels = 0;
        for (name, session) in [
            ("encode", &mut sessions.encode),
            ("head", &mut sessions.head),
            ("blocks", &mut sessions.blocks),
            ("out", &mut sessions.out),
            ("decode", &mut sessions.decode),
        ] {
            let profile = session.end_profiling().expect("finish ORT profile");
            let events: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&profile).unwrap()).unwrap();
            let mut counts = std::collections::BTreeMap::new();
            for event in events.as_array().expect("ORT profile array") {
                let args = &event["args"];
                let Some(provider) = args["provider"].as_str() else {
                    continue;
                };
                let op = args["op_name"].as_str().unwrap_or("unknown");
                *counts
                    .entry((provider.to_owned(), op.to_owned()))
                    .or_insert(0usize) += 1;
                if provider == "DmlExecutionProvider" {
                    directml_kernels += 1;
                }
                if provider == "CPUExecutionProvider" {
                    assert!(
                        ![
                            "Conv",
                            "ConvTranspose",
                            "FusedConv",
                            "MatMul",
                            "MatMulInteger",
                            "QLinearMatMul",
                            "Gemm",
                            "Attention"
                        ]
                        .contains(&op),
                        "heavy Sana op ran on CPU: graph={name}, op={op}"
                    );
                }
            }
            let placement = format!("[AI Sana placement] graph={name} kernels={counts:?}");
            eprintln!("{placement}");
            crate::log!("[AI Sana placement] kernels={directml_kernels}");
        }
        assert!(
            directml_kernels > 0,
            "ORT profile contains no executed DirectML kernels"
        );
    }
}
