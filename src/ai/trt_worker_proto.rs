//! TensorRT 推論ワーカーの IPC プロトコル型定義。
//!
//! メインプロセス ↔ 子ワーカープロセス間の通信:
//! - **コマンド/レスポンス**: stdin/stdout に行単位 JSON
//! - **テンソルデータ**: 共有メモリ (名前付き、CreateFileMappingW)
//!
//! コマンドや小さなメタ情報だけを JSON でやり取りし、入出力テンソルの
//! 巨大なバイト列は共有メモリにマップする。stdout パイプの 64 KB 帯域では
//! タイル単位 (12+ MB/output) の推論を捌けないため。
//!
//! プロトコル例:
//! ```text
//! 親 → 子: '{"cmd":"load_model","kind":"realesrgan_anime6b","upscale_resident_limit":3}\n'
//! 子 → 親: '{"ok":true,"elapsed_ms":1234}\n'
//!
//! 親 → 子: '{"cmd":"infer","kind":"realesrgan_anime6b",
//!            "input_shm":"miv_trt_in_1234_0","input_bytes":786432,
//!            "input_shape":[1,3,256,256],
//!            "output_shm":"miv_trt_out_1234_0","output_capacity":12582912}\n'
//! 子 → 親: '{"ok":true,"elapsed_ms":15,"output_shape":[1,3,1024,1024]}\n'
//!
//! 親 → 子: '{"cmd":"shutdown"}\n'
//! (子はセッションを破棄して exit)
//! ```

use serde::{Deserialize, Serialize};

/// 親 → 子 へのコマンド。stdin に行単位 JSON で書く。
///
/// `tag = "cmd"` の externally-tagged enum。`#[serde(rename_all = "snake_case")]`
/// で variant 名を Python 風に。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum WorkerCmd {
    /// 指定 ModelKind のセッションをワーカー側でロード (TRT engine cache HIT
    /// なら数秒、cold compile なら 30 秒〜数分)。
    LoadModel {
        kind: String,
        upscale_resident_limit: u32,
        /// Both paths are required for MangaJaNai, forbidden for builtin pack models.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        onnx_path: Option<std::path::PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        engine_dir: Option<std::path::PathBuf>,
    },

    /// 指定モデルで推論を 1 回実行する。実データは共有メモリ経由。
    ///
    /// 親が `input_shm` に `input_bytes` バイト書き込んでからこのコマンドを送る。
    /// 子は推論完了後、`output_shm` の先頭から書き込み、`Resp::Ok` で
    /// `output_shape` を返す。
    Infer {
        kind: String,
        /// Repeat request-owned identity so a parent cache hit cannot hide worker eviction.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        onnx_path: Option<std::path::PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        engine_dir: Option<std::path::PathBuf>,
        input_shm: String,
        input_bytes: usize,
        /// NCHW 形状 (例: [1, 3, 256, 256])
        input_shape: Vec<i64>,
        output_shm: String,
        /// `output_shm` の最大容量バイト数。子が実際に書くのは output_shape 分のみ。
        output_capacity: usize,
    },

    /// 子プロセスを終了させる。応答は `Resp::Ok` で、その後子は exit する。
    Shutdown,
}

/// Infer 推論の詳細タイミング内訳 (ワーカー内部視点、調査用)。
///
/// 各値は ms。worker → parent に Resp で返される。Phase 3 のオーバーヘッド
/// 分析用、本番でも軽く出すコストなので常時付与する。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct WorkerInferBreakdown {
    /// 入力共有メモリの read + Vec<f32> 構築
    pub read_input_ms: f64,
    /// ndarray::Array4 + ort::value::Tensor::from_array 構築
    pub tensor_build_ms: f64,
    /// session.run() 純粋時間 (= Direct TRT との比較対象)
    pub session_run_ms: f64,
    /// try_extract_tensor + 出力共有メモリへの write
    pub extract_and_write_ms: f64,
}

/// 子 → 親 のレスポンス。stdout に行単位 JSON で書く。
///
/// `ok: bool` で成功/失敗を表現する untagged 風 (`tag` 無し)。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerResp {
    pub ok: bool,
    /// コマンド実行に要した時間 (ms)。Infer の場合は内部処理全体 (with_session 含む)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    /// `Infer` 成功時の出力テンソル shape (NCHW)。他のコマンドでは None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_shape: Option<Vec<i64>>,
    /// `Infer` の詳細タイミング (調査用)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breakdown: Option<WorkerInferBreakdown>,
    /// `ok=false` のときのエラーメッセージ。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// `ok=false` の原因分類。親は detail の文言ではなくこの型だけで retry を決める。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_kind: Option<WorkerFailureKind>,
    /// Startup handshake only: actual resolved worker data directory.
    /// Optional so ordinary use can still accept an older worker; isolated diagnostics require it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerFailureKind {
    RuntimeInit,
    CommandRejected,
}

impl WorkerResp {
    pub fn ok_simple(elapsed_ms: u64) -> Self {
        Self {
            ok: true,
            elapsed_ms: Some(elapsed_ms),
            output_shape: None,
            breakdown: None,
            error: None,
            failure_kind: None,
            data_dir: None,
        }
    }

    pub fn ok_infer(
        elapsed_ms: u64,
        output_shape: Vec<i64>,
        breakdown: WorkerInferBreakdown,
    ) -> Self {
        Self {
            ok: true,
            elapsed_ms: Some(elapsed_ms),
            output_shape: Some(output_shape),
            breakdown: Some(breakdown),
            error: None,
            failure_kind: None,
            data_dir: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            elapsed_ms: None,
            output_shape: None,
            breakdown: None,
            error: Some(msg.into()),
            failure_kind: Some(WorkerFailureKind::CommandRejected),
            data_dir: None,
        }
    }

    pub fn runtime_init_err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            elapsed_ms: None,
            output_shape: None,
            breakdown: None,
            error: Some(msg.into()),
            failure_kind: Some(WorkerFailureKind::RuntimeInit),
            data_dir: None,
        }
    }
}

/// メインから子プロセスを起動するときに渡す引数。
pub const TRT_INFER_WORKER_ARG: &str = "--tensorrt-infer-worker";

/// 共有メモリ名のプリフィックス。`miv_trt_<role>_<pid>_<seq>` 形式。
///
/// PID を含めることで複数 mIV インスタンスが同時起動しても衝突しない。
/// `<role>` は "in" / "out"。`<seq>` は親プロセスの単調増加カウンタで、
/// 異なる入力サイズ用に複数の shm を持てるようにする。
pub const SHM_NAME_PREFIX: &str = "miv_trt";

/// 共有メモリ名を生成する。
pub fn shm_name(role: &str, pid: u32, seq: u32) -> String {
    format!("{SHM_NAME_PREFIX}_{role}_{pid}_{seq}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upscale_926_handshake_data_dir_is_optional_and_roundtrips() {
        let legacy: WorkerResp = serde_json::from_str(r#"{"ok":true,"elapsed_ms":0}"#).unwrap();
        assert!(legacy.data_dir.is_none());
        let mut response = WorkerResp::ok_simple(0);
        response.data_dir = Some(std::env::current_dir().unwrap().join("isolated bench data"));
        let encoded = serde_json::to_string(&response).unwrap();
        let decoded: WorkerResp = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.data_dir, response.data_dir);
        assert!(
            !serde_json::to_string(&WorkerResp::ok_simple(0))
                .unwrap()
                .contains("data_dir")
        );
    }

    #[test]
    fn cmd_roundtrip_load_model() {
        let c = WorkerCmd::LoadModel {
            upscale_resident_limit: 3,
            kind: "realesrgan_anime6b".to_string(),
            onnx_path: None,
            engine_dir: None,
        };
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(
            s,
            r#"{"cmd":"load_model","kind":"realesrgan_anime6b","upscale_resident_limit":3}"#
        );
        let back: WorkerCmd = serde_json::from_str(&s).unwrap();
        match back {
            WorkerCmd::LoadModel {
                upscale_resident_limit,
                kind,
                onnx_path: None,
                engine_dir: None,
            } => {
                assert_eq!(upscale_resident_limit, 3);
                assert_eq!(kind, "realesrgan_anime6b");
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn worker_948_load_model_paths_roundtrip_and_legacy_builtin_remains_pathless() {
        for model in crate::mangajanai_addon::MODELS {
            let command = WorkerCmd::LoadModel {
                upscale_resident_limit: 3,
                kind: model.kind.as_str().to_owned(),
                onnx_path: Some(std::path::PathBuf::from("verified models").join(model.filename)),
                engine_dir: Some(std::path::PathBuf::from("verified engines")),
            };
            let json = serde_json::to_string(&command).unwrap();
            let decoded: WorkerCmd = serde_json::from_str(&json).unwrap();
            match decoded {
                WorkerCmd::LoadModel {
                    upscale_resident_limit,
                    kind,
                    onnx_path,
                    engine_dir,
                } => {
                    assert_eq!(upscale_resident_limit, 3);
                    assert_eq!(kind, model.kind.as_str());
                    assert_eq!(
                        onnx_path.unwrap(),
                        std::path::PathBuf::from("verified models").join(model.filename)
                    );
                    assert_eq!(
                        engine_dir.unwrap(),
                        std::path::PathBuf::from("verified engines")
                    );
                }
                _ => panic!("expected LoadModel"),
            }
        }
        let legacy: WorkerCmd = serde_json::from_str(
            r#"{"cmd":"load_model","kind":"realesrgan_anime6b","upscale_resident_limit":3}"#,
        )
        .unwrap();
        assert!(matches!(
            legacy,
            WorkerCmd::LoadModel {
                onnx_path: None,
                engine_dir: None,
                ..
            }
        ));
    }

    #[test]
    fn cmd_roundtrip_infer() {
        let c = WorkerCmd::Infer {
            kind: "realesrgan_anime6b".to_string(),
            onnx_path: None,
            engine_dir: None,
            input_shm: "miv_trt_in_1234_0".to_string(),
            input_bytes: 786432,
            input_shape: vec![1, 3, 256, 256],
            output_shm: "miv_trt_out_1234_0".to_string(),
            output_capacity: 12582912,
        };
        let s = serde_json::to_string(&c).unwrap();
        let back: WorkerCmd = serde_json::from_str(&s).unwrap();
        match back {
            WorkerCmd::Infer {
                kind, input_bytes, ..
            } => {
                assert_eq!(kind, "realesrgan_anime6b");
                assert_eq!(input_bytes, 786432);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn worker_infer_carries_full_manga_source_identity() {
        for model in crate::mangajanai_addon::MODELS {
            let onnx = std::path::PathBuf::from("admitted models").join(model.filename);
            let engines = std::path::PathBuf::from("admitted engines");
            let command = WorkerCmd::Infer {
                kind: model.kind.as_str().to_owned(),
                onnx_path: Some(onnx.clone()),
                engine_dir: Some(engines.clone()),
                input_shm: "input".into(),
                input_bytes: 12,
                input_shape: vec![1, 3, 1, 1],
                output_shm: "output".into(),
                output_capacity: 192,
            };
            let json = serde_json::to_string(&command).unwrap();
            let decoded: WorkerCmd = serde_json::from_str(&json).unwrap();
            match decoded {
                WorkerCmd::Infer {
                    kind,
                    onnx_path,
                    engine_dir,
                    ..
                } => {
                    assert_eq!(kind, model.kind.as_str());
                    assert_eq!(onnx_path, Some(onnx));
                    assert_eq!(engine_dir, Some(engines));
                }
                _ => panic!("expected Infer"),
            }
        }
        let builtin: WorkerCmd = serde_json::from_str(
            r#"{"cmd":"infer","kind":"realesrgan_anime6b","input_shm":"i","input_bytes":12,"input_shape":[1,3,1,1],"output_shm":"o","output_capacity":192}"#,
        ).unwrap();
        assert!(matches!(
            builtin,
            WorkerCmd::Infer {
                onnx_path: None,
                engine_dir: None,
                ..
            }
        ));
    }

    #[test]
    fn cmd_roundtrip_shutdown() {
        let c = WorkerCmd::Shutdown;
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(s, r#"{"cmd":"shutdown"}"#);
    }

    #[test]
    fn resp_ok_simple_serialize() {
        let r = WorkerResp::ok_simple(1234);
        let s = serde_json::to_string(&r).unwrap();
        assert!(s.contains(r#""ok":true"#));
        assert!(s.contains(r#""elapsed_ms":1234"#));
        assert!(!s.contains("output_shape"));
        assert!(!s.contains("error"));
    }

    #[test]
    fn resp_err_serialize() {
        let r = WorkerResp::err("model not found");
        let s = serde_json::to_string(&r).unwrap();
        assert!(s.contains(r#""ok":false"#));
        assert!(s.contains(r#""error":"model not found""#));
    }

    #[test]
    fn shm_name_format() {
        assert_eq!(shm_name("in", 1234, 0), "miv_trt_in_1234_0");
        assert_eq!(shm_name("out", 5678, 42), "miv_trt_out_5678_42");
    }
}
