//! TensorRT 配布パックの GitHub Releases 用アセット作成ツール (Apr 28 改訂)。
//!
//! ## Inputs
//!
//! `--pack-dir` selects runtime DLLs (default: data-dir/tensorrt).
//! `--engines-dir` selects the seven standard model directories (default: data-dir/tensorrt-engines).
//! `--build-summary` is repeatable and required for the two unpublished engines.
//! `--same-runtime-as` verifies unchanged v3 DLLs and the ORT license against a manifest.
//!
//! ## 出力 (`dist/trt-pack-v<N>/`)
//!
//! - `manifest.json` - 全アセットの SHA-256 + サイズ + 各種バージョン情報
//! - `<dll>.dll` × ~17 - GitHub Releases にそのままアップロードする runtime DLL 群
//! - `engines-ampere_plus.zip` - 7 モデル分の事前ビルド済み engine をまとめた zip
//! - `NOTICE-NVIDIA.txt` - NVIDIA SDK SLA / 各 Supplement の attribution と利用条件抜粋
//! - `LICENSE-onnxruntime.txt` - ONNX Runtime (Microsoft) の MIT ライセンス全文
//! - `NOTICE-models.txt` / `LICENSE-models.txt` - 変換元7モデルの帰属・変更とライセンス
//!
//! ## 設計判断 (Apr 28 ライセンス調査結果反映)
//!
//! - **`nvinfer_builder_resource_*.dll` は配布しない**: TensorRT SLA で再配布許諾が
//!   明確でない (`runtime files` に該当しない可能性が高い) ため、エンジンを
//!   mikage 側で事前 build して `.engine` ファイルとして配布する方針に切替。
//!   ユーザー機での engine compile は行わない。
//! - **`kAMPERE_PLUS` モード**: `runtime.rs` で `with_engine_hw_compatible(true)` を
//!   ハードコードしているため、生成 engine は sm80+ (RTX 30/40/50) で動く。実測 perf
//!   低下は wall time 平均 +5.4%、最大 +8.8%。Turing (sm75) は将来別 engine pack で対応。
//! - **per-DLL 配信** (vs 1 個の zip): GitHub Releases の 2 GiB / file 上限に収まる、
//!   resume が file 単位で素直、必要なら部分更新できる。
//! - Engine zip: 標準7種 (高速汎用・写真2倍を含む) と6 profiles (13 files)。
//!   MangaJaNaiは別アドオンのため含めない。旧5種のバイト列は公開済みv3と照合する。
//!
//! ## 使い方
//! ```sh
//! cargo run --release --features pack-build-tools --bin build_trt_pack -- --same-runtime-as dist/trt-pack-v3/manifest.json --build-summary engines/build-summary.json --out dist/trt-pack-v3-r2
//! ```

use mimageviewer::ai::trt_engine_table::{ENGINE_SET_ALL_STANDARD, ENGINES, EngineEntry};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// pack バージョン。`tensorrt_pack.rs::EXPECTED_TRT_PACK_VERSION` と揃える。
/// CUDA / cuDNN / TensorRT / ORT のいずれかを更新したら bump する。
///
/// - v1 (Apr 28): 初版。trim test 不十分で TRT EP load 失敗 → CPU fallback で
///   公開直後に取り下げ
/// - v2 (Apr 29): trim test を `session_run min < 200ms` 判定に強化して再決定。
///   v1 で誤って REMOVABLE 判定していた 4 個 (cublas64_12, cudnn64_9,
///   cudnn_graph64_9, nvonnxparser_10) を REQUIRED に戻した
const PACK_VERSION: u32 = 3;

/// `NOTICE-NVIDIA.txt` 文面。pack に同梱する NVIDIA コンポーネントの attribution と
/// 利用条件 (= mIV 専用、抽出再配布禁止、リバースエンジニアリング禁止) を明記する。
///
/// 出典:
/// - docs/licensing-tensorrt.md §NOTICE-NVIDIA.txt 推奨文面 (Apr 28 確定)
/// - 列挙する DLL は §最終 DLL セット の REQUIRED 17 個に合わせて整理
///
/// 注意: バージョン番号 (CUDA 12.9 / cuDNN 9.21 / TensorRT 10.16) を更新する場合は
/// `setup-tensorrt-pack.ps1` 側の `$*_VERSION` と同期させる。
const NOTICE_NVIDIA: &str = "\
This product includes software components from NVIDIA Corporation, redistributed under
the NVIDIA Software License Agreement for NVIDIA Software Development Kits and its
supplements. Use of these components is subject to those agreements.

Components included (mImageViewer TensorRT acceleration pack v3):

  CUDA Runtime / Math / NVRTC / nvJitLink (CUDA Toolkit 12.9)
    cudart64_12.dll
    cublas64_12.dll
    cublasLt64_12.dll
    cufft64_11.dll
    nvJitLink_120_0.dll
    nvrtc64_120_0.dll
    nvrtc-builtins64_129.dll

  cuDNN (NVIDIA cuDNN 9.21)
    cudnn64_9.dll
    cudnn_graph64_9.dll
    cudnn_ops64_9.dll

  TensorRT (NVIDIA TensorRT 10.16)
    nvinfer_10.dll
    nvinfer_plugin_10.dll
    nvonnxparser_10.dll

  Pre-built TensorRT engines (kAMPERE_PLUS hardware-compatible mode, sm80+)
    engines-ampere_plus.zip
      The engines were generated with NVIDIA TensorRT 10.16.1.11 from the ONNX
      models listed in NOTICE-models.txt. Running them requires the NVIDIA
      runtime libraries in this pack, which are distributed under NVIDIA's
      license terms above.

Copyright (c) NVIDIA Corporation. All rights reserved.

Source license texts (please consult the latest revision at the URLs below):
  CUDA Toolkit EULA:   https://docs.nvidia.com/cuda/eula/index.html
  cuDNN SLA:           https://docs.nvidia.com/deeplearning/cudnn/sla/index.html
  TensorRT SLA:        https://docs.nvidia.com/deeplearning/tensorrt/sla/index.html

These components are redistributed solely for use with mImageViewer
(https://mikage.to/mimageviewer/). The following are prohibited:

  - Reverse engineering, decompilation, or disassembly of the components,
    except to the extent expressly permitted by applicable law.
  - Extraction of the components for use outside of mImageViewer or for
    redistribution as a standalone or repackaged NVIDIA SDK.
  - Use of the components in violation of the NVIDIA license agreements
    referenced above, including but not limited to the Distribution
    Requirements of the NVIDIA Software License Agreement for SDKs.

mImageViewer makes no claim of endorsement or affiliation with NVIDIA
Corporation. \"NVIDIA\", \"CUDA\", \"cuDNN\", and \"TensorRT\" are trademarks of
NVIDIA Corporation.
";

/// `LICENSE-onnxruntime.txt` 文面 (Microsoft ONNX Runtime MIT License 全文)。
///
/// 出典: https://github.com/microsoft/onnxruntime/blob/main/LICENSE
/// (2024 年版を確認、本文は 2018 年から実質的な変更なし)
const LICENSE_ONNXRUNTIME: &str = "\
MIT License

Copyright (c) Microsoft Corporation

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the \"Software\"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
";

/// Apr 28 multi-model trim test で「全 6 モデルが動く最小セット」から除外可能と
/// 確定した DLL のリスト。**Apr 29 trim test v2** で全 6 モデル (Real-ESRGAN
/// x4plus / anime6b / general_v3 / RealCUGAN-4x / NMKD-Siax-4x / RealPLKSR) で
/// TRT EP が実際に動作することを実機検証した結果。
///
/// ## v1 trim test の問題と v2 での修正
///
/// v1 (Apr 28) は `bench_ai --runs 1` の "wall total" 出力だけで成功判定していたが、
/// ORT は **TRT EP load 失敗時に CUDA → CPU と silent fallback** するので、CPU で
/// 完走しても "成功" に見える落とし穴があった。実機 distribution 後にユーザー機
/// (RTX 4090) で worker crash (STATUS_STACK_BUFFER_OVERRUN) が判明し、原因は
/// 4 個の DLL の hard import 不足 (= LoadLibrary 失敗の連鎖) と特定。
///
/// v2 では以下の検証強化:
/// 1. `bench_ai --warmup 1 --runs 1` を全 6 モデルで実行
/// 2. **全モデルで session_run min < 200 ms を確認** (TRT は 10-50ms、CUDA EP は
///    200-500ms、CPU EP は 1500ms+。200ms 閾値で TRT 経路を保証)
/// 3. crash (worker EOF) も明示的に検出
///
/// 検証スクリプト: `scripts/trim_dlls_v2.sh` (実行ログ: `/tmp/trim_dlls_v2/result.txt`)
///
/// `nvinfer_builder_resource_*.dll` は別判定 (= ライセンス上必ず除外、prefix match)。
/// ただし v2 trim test でも全 8 個が REMOVABLE と確認できているので、技術的にも
/// 不要であることが裏付け済み。
///
/// 最終 REQUIRED DLL (= mIV 配布物に含まれる) は 17 個、約 2.05 GB:
///   cublas64_12, cublasLt64_12, cudart64_12, cudnn64_9, cudnn_graph64_9,
///   cudnn_ops64_9, cufft64_11, nvJitLink_120_0, nvinfer_10, nvinfer_plugin_10,
///   nvonnxparser_10, nvrtc-builtins64_129, nvrtc64_120_0, onnxruntime,
///   onnxruntime_providers_{shared,cuda,tensorrt}
const REMOVABLE_DLLS: &[&str] = &[
    // 数学ライブラリ系 (cuFFTW / cuRAND / cuSOLVER / cuSPARSE)
    // 注意: cublas64_12 は v1 で REMOVABLE 判定したが provider DLL の hard import
    // にあったため REQUIRED へ戻した (= ここから除外)
    "cufftw64_11.dll",
    "curand64_10.dll",
    "cusolver64_11.dll",
    "cusolverMg64_11.dll",
    "cusparse64_12.dll",
    // cuDNN 補助 (cudnn64_9, cudnn_ops64_9, cudnn_graph64_9 は REQUIRED で残す)
    // 注意: cudnn64_9, cudnn_graph64_9 は v1 で REMOVABLE 判定したが trim_dlls_v2
    // で REQUIRED と確定したため除外
    "cudnn_adv64_9.dll",
    "cudnn_cnn64_9.dll",
    "cudnn_engines_precompiled64_9.dll",
    "cudnn_engines_runtime_compiled64_9.dll",
    "cudnn_engines_tensor_ir64_9.dll",
    "cudnn_heuristic64_9.dll",
    // TensorRT 補助 runtime (lean / dispatch / vc_plugin)
    // 注意: nvonnxparser_10 は v1 で REMOVABLE 判定したが provider DLL の hard
    // import にあったため REQUIRED へ戻した
    "nvinfer_lean_10.dll",
    "nvinfer_dispatch_10.dll",
    "nvinfer_vc_plugin_10.dll",
    // NVRTC alt variant (Hopper 系で使う代替経路、画像ビューワーでは未使用)
    "nvrtc64_120_0.alt.dll",
];

/// `onnxruntime_providers_*.dll` の hard import 一覧 (`dumpbin /dependents` 由来)。
/// pack 構築時の sanity check に使う: ここに列挙される DLL が REQUIRED に
/// 含まれていなければ build を失敗させる (= v1 で起きた CPU fallback バグの
/// 再発防止)。
///
/// 出典: `dumpbin /dependents <provider_dll>` の出力 (Apr 29 確認、
/// CUDA Toolkit 12.9 / cuDNN 9.21 / TensorRT 10.16)。CUDA / cuDNN / TRT の
/// メジャー版が変わったら再確認すること。
///
/// system DLL (KERNEL32, MSVCP140, api-ms-win-crt-*, dbghelp 等) は除外。
const PROVIDER_DLL_IMPORTS: &[(&str, &[&str])] = &[
    (
        "onnxruntime_providers_tensorrt.dll",
        &[
            "cublas64_12.dll",
            "nvinfer_10.dll",
            "nvonnxparser_10.dll",
            "onnxruntime_providers_shared.dll",
            "cudart64_12.dll",
            "cudnn64_9.dll",
        ],
    ),
    (
        "onnxruntime_providers_cuda.dll",
        &[
            "cublasLt64_12.dll",
            "cublas64_12.dll",
            "cufft64_11.dll",
            "cudart64_12.dll",
            "onnxruntime_providers_shared.dll",
            "cudnn64_9.dll",
        ],
    ),
];

/// 既存 INSTALL_OK の中身 (setup-tensorrt-pack.ps1 が書いた版情報)。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstallOk {
    version: u32,
    ort_gpu_version: String,
    cuda_cudart_version: String,
    cuda_cublas_version: String,
    cudnn_version: String,
    trt_version: String,
    #[allow(dead_code)]
    installed_at: String,
}

/// アセット 1 個のメタデータ。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct AssetEntry {
    /// ファイル名 (DLL 名そのまま、または engine zip ファイル名)。
    name: String,
    /// SHA-256 (hex 小文字、64 文字)。
    sha256: String,
    /// バイト数。
    bytes: u64,
}

/// engine pack 1 セットのメタデータ。将来 sm75 (Turing) 用 pack を追加するので Vec で持つ。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct EnginePack {
    /// pack 内部識別子 (URL 安全、英小文字+数字+underscore)。
    id: String,
    #[serde(default)]
    engine_set: Option<u32>,
    /// 対応する最小 CUDA Compute Capability (× 10)。例: 80 = sm80+。
    /// downloader が GPU SM を検出して、該当する最大値の pack を選ぶ。
    compute_capability_min: u32,
    /// UI / マニュアル表示用の人間可読ラベル。
    human_label: String,
    /// この pack を構成するファイル群 (通常 1 個の zip)。
    files: Vec<AssetEntry>,
}

/// マニフェスト全体。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Manifest {
    /// マニフェスト構造のバージョン。`Manifest` のフィールド構造を変えたら bump。
    /// - v2 (Apr 28): per_sm/optional/PTX を撤廃、engines bucket を導入
    /// - v3 (Apr 28): NOTICE-NVIDIA.txt / LICENSE-onnxruntime.txt の同梱を追加
    manifest_format: u32,
    /// pack バージョン (`PACK_VERSION`)。
    pack_version: u32,
    /// 各種ライブラリバージョン (UI 表示用 + ローカル INSTALL_OK 検証用)。
    versions: BTreeMap<String, String>,
    /// 全ユーザーが DL する DLL 群 (CUDA / cuDNN / TRT runtime / ORT)。
    /// `nvinfer_builder_resource_*.dll` は含めない (ライセンス上の判断)。
    common: Vec<AssetEntry>,
    /// 法的に同梱必須のテキストファイル (NOTICE-NVIDIA.txt, LICENSE-onnxruntime.txt)。
    /// ハッシュ検証対象。downloader は common と同じ経路で DL し
    /// `%APPDATA%/mimageviewer/tensorrt/` に配置する。
    notices: Vec<AssetEntry>,
    /// GPU 世代別の engine pack (zip)。downloader は SM に合わせて 1 個だけ DL。
    engines: Vec<EnginePack>,
    /// common DL 量の合計 (UI で進捗表示する際の分母)。
    common_total_bytes: u64,
    /// pack 作成時刻 (UTC ISO 8601)。
    created_at: String,
}

#[derive(Debug)]
struct Args {
    pack_dir: PathBuf,
    engines_dir: PathBuf,
    out: PathBuf,
    same_runtime_as: Option<PathBuf>,
    build_summaries: Vec<PathBuf>,
}

fn parse_args(raw: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        pack_dir: data_dir().join("tensorrt"),
        engines_dir: data_dir().join("tensorrt-engines"),
        out: PathBuf::from("dist/trt-pack-v3-r2"),
        same_runtime_as: None,
        build_summaries: Vec::new(),
    };
    let mut seen = HashSet::new();
    let mut raw = raw.into_iter();
    while let Some(flag) = raw.next() {
        if flag != "--build-summary" && !seen.insert(flag.clone()) {
            return Err(format!("Repeated argument: {flag}"));
        }
        let value = raw
            .next()
            .filter(|v| !v.is_empty() && !v.starts_with("--"))
            .ok_or_else(|| format!("{flag} requires a value"))?;
        match flag.as_str() {
            "--pack-dir" => args.pack_dir = value.into(),
            "--engines-dir" => args.engines_dir = value.into(),
            "--out" => args.out = value.into(),
            "--same-runtime-as" => args.same_runtime_as = Some(value.into()),
            "--build-summary" => args.build_summaries.push(value.into()),
            _ => return Err(format!("Unknown argument: {flag}")),
        }
    }
    if args.same_runtime_as.is_none() {
        return Err("--same-runtime-as is required for r2".into());
    }
    Ok(args)
}

/// Check without creating anything, so invalid output cannot reach the PE gate.
fn check_empty_output(path: &Path) -> Result<(), String> {
    match fs::read_dir(path) {
        Ok(mut entries) => match entries.next() {
            None => Ok(()),
            Some(Ok(_)) => Err("--out must be nonexistent or empty".into()),
            Some(Err(e)) => Err(e.to_string()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Resolve existing ancestors (including directory aliases) for nonexistent outputs.
fn resolved_candidate(path: &Path) -> Result<PathBuf, String> {
    fn resolve(path: &Path) -> Result<PathBuf, String> {
        match fs::canonicalize(path) {
            Ok(path) => Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let parent = path.parent().ok_or_else(|| e.to_string())?;
                let name = path.file_name().ok_or_else(|| e.to_string())?;
                Ok(resolve(parent)?.join(name))
            }
            Err(e) => Err(e.to_string()),
        }
    }
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    resolve(&normalized)
}

fn validate_output(path: &Path, report: &Path) -> Result<(), String> {
    let key = |path: &Path| -> Result<String, String> {
        let path = resolved_candidate(path)?;
        let key = path
            .to_str()
            .ok_or("Non-UTF8 output/report path")?
            .replace('\\', "/");
        #[cfg(windows)]
        let key = key.to_lowercase();
        Ok(key.trim_end_matches('/').to_owned())
    };
    let output = key(path)?;
    let report = key(report)?;
    if report == output || report.starts_with(&format!("{output}/")) {
        return Err("--out must not contain the PE report path".into());
    }
    check_empty_output(path)
}

fn prepare_empty_output(path: &Path) -> Result<(), String> {
    // Recheck after preflight, before any asset writes.
    check_empty_output(path)?;
    fs::create_dir_all(path).map_err(|e| e.to_string())
}

const PE_REPORT_PATH: &str = "target/vcrt-pe-reports/trt-pack-v3.json";
#[cfg(any(windows, test))]
const PE_INPUT_PATHS_ENV: &str = "MIV_TRT_PE_INPUT_PATHS_JSON";
#[cfg(any(windows, test))]
const PE_REPORT_PATH_ENV: &str = "MIV_TRT_PE_REPORT_PATH";
#[cfg(any(windows, test))]
const PE_SCRIPT_PATH_ENV: &str = "MIV_TRT_PE_SCRIPT_PATH";

#[cfg(any(windows, test))]
fn pe_gate_code() -> &'static str {
    // PS5.1 ConvertFrom-Json emits an array as one pipeline object. Assign it
    // directly, without @(), as in check-dependency-updates.ps1::Get-GitHubJson.
    r#"$ErrorActionPreference = 'Stop';
$inputPaths = ConvertFrom-Json -InputObject $env:MIV_TRT_PE_INPUT_PATHS_JSON;
if ($inputPaths.Count -ne 17) { throw 'Expected exactly 17 PE input paths' };
& $env:MIV_TRT_PE_SCRIPT_PATH -InputPaths $inputPaths -ReportPath $env:MIV_TRT_PE_REPORT_PATH;
if (-not $?) { exit 1 }"#
}

/// Paths are data in child-only environment variables, never PowerShell source.
#[cfg(any(windows, test))]
fn pe_gate_command(paths: &[PathBuf]) -> Result<std::process::Command, String> {
    pe_gate_command_for_script(paths, Path::new("scripts/check-vcrt-pe-dependencies.ps1"))
}

#[cfg(any(windows, test))]
fn pe_gate_command_for_script(
    paths: &[PathBuf],
    script: &Path,
) -> Result<std::process::Command, String> {
    let json = serde_json::to_string(paths).map_err(|e| e.to_string())?;
    let mut command = std::process::Command::new("powershell");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            pe_gate_code(),
        ])
        .env(PE_INPUT_PATHS_ENV, json)
        .env(PE_REPORT_PATH_ENV, PE_REPORT_PATH)
        .env(PE_SCRIPT_PATH_ENV, script);
    Ok(command)
}

const NOTICE_MODELS: &str = r#"mImageViewer TensorRT acceleration pack - model attributions

engines-ampere_plus.zip contains NVIDIA TensorRT engines that the mImageViewer
developer generated from the ONNX models listed below. Each engine was produced
by ONNX Runtime 1.24.2 (TensorRT execution provider) with NVIDIA TensorRT
10.16.1.11: FP16 precision, hardware-compatibility level AMPERE_PLUS (sm80 and
newer), builder optimization level 3, and one fixed input shape per model
(shown below). This is a technical conversion of each model's format. No weights
were retrained, fine-tuned or otherwise changed by training.

Real-ESRGAN x4plus - Xintao Wang / Real-ESRGAN - BSD-3-Clause
  Copyright (c) 2021, Xintao Wang. All rights reserved.
  Project: https://github.com/xinntao/Real-ESRGAN
  ONNX: realesrgan_x4plus.onnx as used by mImageViewer (also distributed in
  its high-quality additional model pack; see that pack's NOTICE for its
  history).
  Engine input shape: 1x3x256x256.

Real-ESRGAN x4plus Anime 6B - Xintao Wang / Real-ESRGAN - BSD-3-Clause
  Copyright (c) 2021, Xintao Wang. All rights reserved.
  Project: https://github.com/xinntao/Real-ESRGAN
  ONNX: realesrgan_x4plus_anime_6b.onnx as used by mImageViewer (also
  distributed in its high-quality additional model pack; see that pack's NOTICE
  for its history).
  Engine input shape: 1x3x256x256.

realesr-general-x4v3 - Xintao Wang / Real-ESRGAN - BSD-3-Clause
  Copyright (c) 2021, Xintao Wang. All rights reserved.
  Project: https://github.com/xinntao/Real-ESRGAN
  ONNX: realesr_general_x4v3.onnx, embedded in mImageViewer. mImageViewer's
  records name a third-party mirror as its earliest download location; the
  original download date, upstream revision and any conversion by mImageViewer
  are not recorded.
  Engine input shape: 1x3x512x512.

Real-CUGAN 4x conservative - bilibili / Real-CUGAN - MIT
  Copyright (c) 2022 bilibili
  Project: https://github.com/bilibili/ailab/tree/main/Real-CUGAN
  ONNX: realcugan_4x_conservative.onnx, embedded in mImageViewer. The original
  download location, upstream revision and PyTorch-to-ONNX conversion history
  are not recorded.
  Engine input shape: 1x3x256x256.

4x-NMKD-Siax-200k - Nmkd - WTFPL
  ONNX: 4x_NMKD-Siax_200k.onnx as used by mImageViewer (also distributed in its
  high-quality additional model pack; see that pack's NOTICE for its history).
  Engine input shape: 1x3x256x256.

1xDeJPG_realplksr_otf - Phhofm - CC BY 4.0
  Source: https://github.com/Phhofm/models/releases/download/1xDeJPG_realplksr_otf/1xDeJPG_realplksr_otf_fp32_fullyoptimized.onnx
  License: https://creativecommons.org/licenses/by/4.0/
  ONNX: dejpg_realplksr_otf.onnx as used by mImageViewer (also distributed in
  its high-quality additional model pack; see that pack's NOTICE for its
  history).
  Changes: converted to a TensorRT engine as described above.
  Engine input shape: 1x3x256x256 (the model's own fixed shape).

2xNomosUni_esrgan_multijpg - Philip Hofmann (Phhofm) - CC BY 4.0
  Author release: https://github.com/Phhofm/models/releases/tag/2xNomosUni_esrgan_multijpg
  License: https://creativecommons.org/licenses/by/4.0/
  ONNX: the author's distributed 2xNomosUni_esrgan_multijpg_fp32_opset17.onnx,
  unchanged before conversion.
  Changes: converted to a TensorRT engine as described above.
  Engine input shape: 1x3x256x256.

The engines run only through mImageViewer and the NVIDIA runtime libraries in
this pack (see NOTICE-NVIDIA.txt). The license texts for the models above are
in LICENSE-models.txt. mImageViewer itself is MIT licensed; that does not
replace the licenses of these models.
"#;

const LICENSE_MODELS: &str = r#"Real-ESRGAN (x4plus, x4plus Anime 6B, realesr-general-x4v3) - BSD-3-Clause
Source: https://github.com/xinntao/Real-ESRGAN

BSD 3-Clause License

Copyright (c) 2021, Xintao Wang
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.


Real-CUGAN - MIT
Source: https://github.com/bilibili/ailab/tree/main/Real-CUGAN

MIT License

Copyright (c) 2022 bilibili

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.


4x-NMKD-Siax-200k - WTFPL (Nmkd)
License: http://www.wtfpl.net/txt/copying/

            DO WHAT THE FUCK YOU WANT TO PUBLIC LICENSE
                    Version 2, December 2004

 Copyright (C) 2004 Sam Hocevar <sam@hocevar.net>

 Everyone is permitted to copy and distribute verbatim or modified
 copies of this license document, and changing it is allowed as long
 as the name is changed.

            DO WHAT THE FUCK YOU WANT TO PUBLIC LICENSE
   TERMS AND CONDITIONS FOR COPYING, DISTRIBUTION AND MODIFICATION

  0. You just DO WHAT THE FUCK YOU WANT TO.


1xDeJPG_realplksr_otf - CC BY 4.0 (Phhofm)
2xNomosUni_esrgan_multijpg - CC BY 4.0 (Philip Hofmann / Phhofm)
License: https://creativecommons.org/licenses/by/4.0/
Legal code: https://creativecommons.org/licenses/by/4.0/legalcode
"#;

const NOTICES: &[(&str, &str)] = &[
    ("NOTICE-NVIDIA.txt", NOTICE_NVIDIA),
    ("LICENSE-onnxruntime.txt", LICENSE_ONNXRUNTIME),
    ("NOTICE-models.txt", NOTICE_MODELS),
    ("LICENSE-models.txt", LICENSE_MODELS),
];

fn notice_assets() -> Vec<AssetEntry> {
    NOTICES
        .iter()
        .map(|(name, body)| AssetEntry {
            name: (*name).into(),
            bytes: body.len() as u64,
            sha256: format!("{:x}", Sha256::digest(body.as_bytes())),
        })
        .collect()
}

fn runtime_versions(marker: &InstallOk) -> BTreeMap<String, String> {
    [
        ("ort_gpu", &marker.ort_gpu_version),
        ("cuda_cudart", &marker.cuda_cudart_version),
        ("cuda_cublas", &marker.cuda_cublas_version),
        ("cudnn", &marker.cudnn_version),
        ("trt", &marker.trt_version),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.clone()))
    .collect()
}

fn assemble_manifest(
    marker: &InstallOk,
    common: Vec<AssetEntry>,
    notices: Vec<AssetEntry>,
    engine_zip: AssetEntry,
) -> Manifest {
    Manifest {
        manifest_format: 3,
        pack_version: PACK_VERSION,
        versions: runtime_versions(marker),
        common_total_bytes: common.iter().map(|a| a.bytes).sum(),
        common,
        notices,
        engines: vec![EnginePack {
            id: "ampere_plus".into(),
            engine_set: Some(ENGINE_SET_ALL_STANDARD),
            compute_capability_min: 80,
            human_label: "RTX 30/40/50 series (compute capability 8.0+)".into(),
            files: vec![engine_zip],
        }],
        created_at: utc_now_iso8601(),
    }
}

struct ValidatedPack {
    marker: InstallOk,
    common: Vec<AssetEntry>,
    dll_paths: Vec<PathBuf>,
    notices: Vec<AssetEntry>,
    engine_files: Vec<(String, PathBuf)>,
}

/// Read-only preflight: no output directory or asset is created on validation failure.
fn validate_inputs(
    args: &Args,
    table: &[EngineEntry],
    pe_gate: impl FnOnce(&[PathBuf]) -> Result<(), String>,
) -> Result<ValidatedPack, String> {
    validate_output(&args.out, Path::new(PE_REPORT_PATH))?;
    let reference_path = args
        .same_runtime_as
        .as_ref()
        .ok_or("--same-runtime-as is required for r2")?;
    let raw = fs::read_to_string(reference_path).map_err(|e| e.to_string())?;
    let reference: Manifest =
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let raw = fs::read_to_string(args.pack_dir.join("INSTALL_OK")).map_err(|e| e.to_string())?;
    let marker: InstallOk =
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    if marker.version != PACK_VERSION {
        return Err("INSTALL_OK.version must be 3".into());
    }
    if runtime_versions(&marker) != reference.versions {
        return Err("Runtime versions differ from reference manifest".into());
    }
    let summaries = read_build_summaries(&args.build_summaries)?;
    let mut dll_paths = Vec::new();
    for entry in fs::read_dir(&args.pack_dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path
            .extension()
            .is_some_and(|ext| ext.to_str().is_some_and(|v| v.eq_ignore_ascii_case("dll")))
            && !name.starts_with("nvinfer_builder_resource_")
            && !REMOVABLE_DLLS.contains(&name.as_str())
        {
            if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
                return Err("Expected regular DLL".into());
            }
            dll_paths.push(path);
        }
    }
    dll_paths.sort();
    let common = dll_paths
        .iter()
        .map(|path| compute_asset(path).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    check_provider_imports(&common).map_err(|e| format!("Missing provider imports: {e:?}"))?;
    let notices = notice_assets();
    check_same_runtime(&common, &notices, &reference)?;
    let engine_files = validate_engine_files(&args.engines_dir, table, &summaries)?;
    pe_gate(&dll_paths)?;
    Ok(ValidatedPack {
        marker,
        common,
        dll_paths,
        notices,
        engine_files,
    })
}

fn check_pe_inputs(paths: &[PathBuf]) -> Result<(), String> {
    #[cfg(windows)]
    {
        let status = pe_gate_command(paths)?
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("VC runtime / PE dependency gate failed".into());
        }
    }
    #[cfg(not(windows))]
    let _ = paths;
    Ok(())
}

fn build_pack(
    args: &Args,
    table: &[EngineEntry],
    pe_gate: impl FnOnce(&[PathBuf]) -> Result<(), String>,
) -> Result<Manifest, String> {
    let valid = validate_inputs(args, table, pe_gate)?;
    prepare_empty_output(&args.out)?;
    for path in &valid.dll_paths {
        copy_to_dist(path, &args.out);
    }
    for (name, body) in NOTICES {
        fs::write(args.out.join(name), body).map_err(|e| e.to_string())?;
    }
    let zip = args.out.join("engines-ampere_plus.zip");
    write_engine_zip(&zip, &valid.engine_files)?;
    let manifest = assemble_manifest(
        &valid.marker,
        valid.common,
        valid.notices,
        compute_asset(&zip).map_err(|e| e.to_string())?,
    );
    fs::write(
        args.out.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(manifest)
}

fn main() {
    let result = parse_args(std::env::args().skip(1)).and_then(|args| {
        let manifest = build_pack(&args, ENGINES, check_pe_inputs)?;
        println!("Output: {}", args.out.display());
        println!(
            "common DLL: {} files, {} bytes",
            manifest.common.len(),
            manifest.common_total_bytes
        );
        println!("notices: {} files", manifest.notices.len());
        println!(
            "Upload all assets in {} to GitHub Releases (tag: trt-pack-v3-r2).",
            args.out.display()
        );
        Ok(())
    });
    if let Err(e) = result {
        eprintln!("ERROR: {e}");
        std::process::exit(1);
    }
}

/// Seven standard models in r2; runtime routing stays at five until stage 2.
#[cfg(test)]
fn required_engine_models() -> Vec<&'static str> {
    ENGINES.iter().map(|entry| entry.kind.as_str()).collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SummaryFile {
    filename: String,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SummaryModel {
    kind: String,
    tile: u32,
    onnx: SummaryFile,
    elapsed_ms: u64,
    engine: SummaryFile,
    profile: Option<SummaryFile>,
}

#[derive(Debug, Deserialize)]
struct BuildSummary {
    fp16: bool,
    hardware_compatible: bool,
    builder_optimization_level: u8,
    #[allow(dead_code)] // Build provenance, not an artifact identity.
    install_ok: Option<String>,
    #[allow(dead_code)]
    created_at: String,
    models: Vec<SummaryModel>,
}

type Summaries = BTreeMap<String, SummaryModel>;

fn read_build_summaries(paths: &[PathBuf]) -> Result<Summaries, String> {
    let mut result = Summaries::new();
    for path in paths {
        let raw = fs::read(path).map_err(|e| format!("Read summary {}: {e}", path.display()))?;
        let summary: BuildSummary = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        if summary.fp16 != mimageviewer::ai::runtime::TRT_FP16
            || summary.hardware_compatible != mimageviewer::ai::runtime::TRT_HW_COMPAT
            || summary.builder_optimization_level
                != mimageviewer::ai::runtime::TRT_BUILDER_OPT_LEVEL
        {
            return Err("Summary does not use FP16 / AMPERE_PLUS / opt level 3".into());
        }
        for model in summary.models {
            if let Some(entry) = ENGINES.iter().find(|e| e.kind.as_str() == model.kind) {
                check_summary_model(entry, &model)?;
            }
            if result.insert(model.kind.clone(), model).is_some() {
                return Err("Duplicate kind in build summaries".into());
            }
        }
    }
    Ok(result)
}

fn catalog_onnx(kind: mimageviewer::ai::ModelKind) -> Result<SummaryFile, String> {
    use mimageviewer::ai::model_catalog::{self, ModelLocation};
    let model = model_catalog::builtin(kind).ok_or("Missing catalog model")?;
    let filename = match model.location {
        ModelLocation::Embedded(name)
        | ModelLocation::HqPack(name)
        | ModelLocation::HqPackExtra(name) => name,
        ModelLocation::User(_) => return Err("Expected builtin".into()),
    };
    let (bytes, sha256) = if let Some(identity) = model.download {
        (identity.bytes, identity.sha256.into())
    } else {
        #[cfg(not(feature = "portable"))]
        {
            (
                model.embedded_bytes.len() as u64,
                format!("{:x}", Sha256::digest(model.embedded_bytes)),
            )
        }
        #[cfg(feature = "portable")]
        return Err("Embedded ONNX identity requires non-portable builder".into());
    };
    Ok(SummaryFile {
        filename: filename.into(),
        bytes,
        sha256,
    })
}

fn check_summary_model(entry: &EngineEntry, model: &SummaryModel) -> Result<(), String> {
    use mimageviewer::ai::{AiBackend, upscale};
    let expected = catalog_onnx(entry.kind)?;
    if model.tile != upscale::model_tile_size(entry.kind, AiBackend::TensorRt)
        || model.onnx.filename != expected.filename
        || model.onnx.bytes != expected.bytes
        || model.onnx.sha256 != expected.sha256
    {
        return Err(format!("Summary tile/ONNX mismatch: {}", model.kind));
    }
    Ok(())
}

fn check_identity(actual: &AssetEntry, bytes: u64, sha256: &str) -> Result<(), String> {
    if actual.bytes != bytes || actual.sha256 != sha256 {
        return Err(format!("Identity mismatch: {}", actual.name));
    }
    Ok(())
}

/// Validate every input before creating the zip. Stale artifacts are errors.
fn validate_engine_files(
    src: &Path,
    table: &[EngineEntry],
    summaries: &Summaries,
) -> Result<Vec<(String, PathBuf)>, String> {
    let expected: HashSet<String> = table
        .iter()
        .flat_map(|entry| {
            std::iter::once(entry.engine_filename)
                .chain(entry.profile_filename)
                .map(move |name| format!("{}/{name}", entry.kind.as_str()))
        })
        .collect();
    let allowed: HashSet<&str> = expected.iter().map(String::as_str).collect();
    reject_unlisted_artifacts(src, src, &allowed)?;
    let mut files = Vec::new();
    for entry in table {
        let kind = entry.kind.as_str();
        let summary = if entry.published.is_none() {
            Some(
                summaries
                    .get(kind)
                    .ok_or_else(|| format!("Missing build summary: {kind}"))?,
            )
        } else {
            None
        };
        if let Some(summary) = summary {
            check_summary_model(entry, summary)?;
            if summary.engine.filename != entry.engine_filename
                || summary.profile.as_ref().map(|p| p.filename.as_str()) != entry.profile_filename
            {
                return Err(format!("Summary names/profile mismatch: {kind}"));
            }
        }
        for (is_profile, name) in std::iter::once((false, entry.engine_filename))
            .chain(entry.profile_filename.map(|name| (true, name)))
        {
            let path = src.join(kind).join(name);
            if !fs::symlink_metadata(&path)
                .map_err(|e| format!("Missing {kind}/{name}: {e}"))?
                .file_type()
                .is_file()
            {
                return Err(format!("Expected regular file: {}", path.display()));
            }
            let actual = compute_asset(&path).map_err(|e| e.to_string())?;
            if let Some(identity) = entry.published {
                if is_profile {
                    check_identity(
                        &actual,
                        identity
                            .profile_bytes
                            .ok_or("Missing published profile bytes")?,
                        identity
                            .profile_sha256
                            .ok_or("Missing published profile hash")?,
                    )?;
                } else {
                    check_identity(&actual, identity.engine_bytes, identity.engine_sha256)?;
                }
            } else if let Some(summary) = summary {
                let expected = if is_profile {
                    summary.profile.as_ref().ok_or("Missing summary profile")?
                } else {
                    &summary.engine
                };
                check_identity(&actual, expected.bytes, &expected.sha256)?;
            }
            files.push((format!("{kind}/{name}"), path));
        }
    }
    Ok(files)
}

fn reject_unlisted_artifacts(
    root: &Path,
    dir: &Path,
    allowed: &HashSet<&str>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if fs::symlink_metadata(dir)
            .map_err(|e| e.to_string())?
            .file_attributes()
            & 0x400
            != 0
        {
            return Err(format!("Reparse point in engine input: {}", dir.display()));
        }
    }
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        if ty.is_symlink() {
            return Err(format!("Linked engine input: {}", path.display()));
        }
        if ty.is_dir() {
            reject_unlisted_artifacts(root, &path, allowed)?;
        } else if path.extension().is_some_and(|ext| {
            ext.to_str().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("engine") || ext.eq_ignore_ascii_case("profile")
            })
        }) {
            let relative = path
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            if !allowed.contains(relative.as_str()) {
                return Err(format!("Unlisted engine/profile: {relative}"));
            }
        }
    }
    Ok(())
}

fn write_engine_zip(dst: &Path, files: &[(String, PathBuf)]) -> Result<u64, String> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)
        .map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(3))
        .large_file(true);
    let mut total_bytes_in = 0;
    for (name, path) in files {
        zip.start_file(name.as_str(), opts)
            .map_err(|e| e.to_string())?;
        let mut src = fs::File::open(path).map_err(|e| e.to_string())?;
        total_bytes_in += std::io::copy(&mut src, &mut zip).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    let zip_size = fs::metadata(dst).map_err(|e| e.to_string())?.len();
    let total_files = files.len();
    println!(
        "[engine zip] {} ファイル、{:.1} MiB → {:.1} MiB ({:.0}% 圧縮)",
        total_files,
        total_bytes_in as f64 / 1024.0 / 1024.0,
        zip_size as f64 / 1024.0 / 1024.0,
        if total_bytes_in == 0 {
            0.0
        } else {
            100.0 * (1.0 - zip_size as f64 / total_bytes_in as f64)
        }
    );
    Ok(zip_size)
}

fn check_same_runtime(
    common: &[AssetEntry],
    notices: &[AssetEntry],
    reference: &Manifest,
) -> Result<(), String> {
    if reference.pack_version != 3 {
        return Err("Reference pack_version must be 3".into());
    }
    if common.len() != 17 || reference.common.len() != 17 {
        return Err("Expected exactly 17 DLLs".into());
    }
    let mut names = HashSet::new();
    for actual in common {
        if !names.insert(&actual.name) {
            return Err("Duplicate runtime DLL".into());
        }
        let matching: Vec<_> = reference
            .common
            .iter()
            .filter(|a| a.name == actual.name)
            .collect();
        if matching.len() != 1 {
            return Err(format!("Reference DLL missing/duplicated: {}", actual.name));
        }
        check_identity(actual, matching[0].bytes, &matching[0].sha256)?;
    }
    let name = "LICENSE-onnxruntime.txt";
    let actual: Vec<_> = notices.iter().filter(|a| a.name == name).collect();
    let expected: Vec<_> = reference
        .notices
        .iter()
        .filter(|a| a.name == name)
        .collect();
    if actual.len() != 1 || expected.len() != 1 {
        return Err(format!("Missing/duplicated notice: {name}"));
    }
    check_identity(actual[0], expected[0].bytes, &expected[0].sha256)?;
    Ok(())
}

fn check_provider_imports(common: &[AssetEntry]) -> Result<(), Vec<MissingImport>> {
    let names: std::collections::HashSet<&str> = common.iter().map(|a| a.name.as_str()).collect();
    let mut missing = Vec::new();
    for (provider, imports) in PROVIDER_DLL_IMPORTS {
        for imp in *imports {
            if !names.contains(imp) {
                missing.push(MissingImport {
                    dll: imp.to_string(),
                    required_by: provider.to_string(),
                });
            }
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing)
    }
}

/// `check_provider_imports` のエラー報告型。
#[derive(Debug)]
struct MissingImport {
    dll: String,
    required_by: String,
}

/// SHA-256 + サイズを計算してアセットエントリを作る。
fn compute_asset(path: &Path) -> std::io::Result<AssetEntry> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut bytes: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        bytes += n as u64;
    }
    let hash = hasher.finalize();
    Ok(AssetEntry {
        name: path.file_name().unwrap().to_string_lossy().to_string(),
        sha256: hex_encode(&hash),
        bytes,
    })
}

/// バイト列を hex 小文字に変換 (依存追加せず手書き)。
fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}

/// 入力 DLL を出力ディレクトリへハードリンク (失敗したらコピー)。
/// ハードリンクが効けば 7 GB のコピーが瞬時に終わる。
fn copy_to_dist(src: &Path, dist_dir: &Path) {
    let dst = dist_dir.join(src.file_name().unwrap());
    if fs::hard_link(src, &dst).is_err() {
        // ボリューム跨ぎ等でハードリンク不可ならコピー
        if let Err(e) = fs::copy(src, &dst) {
            eprintln!("ERROR: copy {} → {}: {}", src.display(), dst.display(), e);
            std::process::exit(1);
        }
    }
}

fn data_dir() -> PathBuf {
    mimageviewer::data_dir::get()
}

/// 現在時刻を UTC ISO 8601 形式で返す (chrono 等の依存追加を避ける手書き実装)。
fn utc_now_iso8601() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let secs = now.as_secs();
    let (year, month, day, hour, min, sec) = unix_to_ymdhms(secs);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, month, day, hour, min, sec
    )
}

/// Unix epoch 秒 → (年, 月, 日, 時, 分, 秒) UTC。グレゴリオ暦・うるう秒なし。
fn unix_to_ymdhms(mut secs: u64) -> (u32, u32, u32, u32, u32, u32) {
    let sec = (secs % 60) as u32;
    secs /= 60;
    let min = (secs % 60) as u32;
    secs /= 60;
    let hour = (secs % 24) as u32;
    secs /= 24;
    let mut days = secs;
    let mut year: u32 = 1970;
    loop {
        let days_in_year: u64 = if is_leap(year) { 366 } else { 365 };
        if days < days_in_year {
            break;
        }
        days -= days_in_year;
        year += 1;
    }
    let leap = is_leap(year);
    let mdays: [u32; 12] = [
        31,
        if leap { 29 } else { 28 },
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
    let mut month: u32 = 1;
    let mut day = days as u32 + 1;
    for &dm in &mdays {
        if day <= dm {
            break;
        }
        day -= dm;
        month += 1;
    }
    (year, month, day, hour, min, sec)
}

fn is_leap(y: u32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pe_test_paths() -> Vec<PathBuf> {
        (0..17)
            .map(|index| {
                PathBuf::from(format!(
                    r"C:\日本語 folder\O'Brien‘左’右\runtime {index}.dll"
                ))
            })
            .collect()
    }

    #[test]
    fn pack_pe_command_preserves_seventeen_paths_as_json_data() {
        let paths = pe_test_paths();
        let parent_env = std::env::var_os(PE_INPUT_PATHS_ENV);
        let command = pe_gate_command(&paths).unwrap();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert_eq!(
            args,
            [
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                pe_gate_code()
            ]
        );
        let env: BTreeMap<_, _> = command
            .get_envs()
            .map(|(key, value)| (key.to_str().unwrap(), value.unwrap().to_str().unwrap()))
            .collect();
        assert_eq!(env.len(), 3);
        let decoded: Vec<PathBuf> = serde_json::from_str(env[PE_INPUT_PATHS_ENV]).unwrap();
        assert_eq!(decoded.len(), 17);
        assert_eq!(decoded, paths);
        assert_eq!(env[PE_REPORT_PATH_ENV], PE_REPORT_PATH);
        assert_eq!(
            env[PE_SCRIPT_PATH_ENV],
            "scripts/check-vcrt-pe-dependencies.ps1"
        );
        assert_eq!(std::env::var_os(PE_INPUT_PATHS_ENV), parent_env);
        for path in &paths {
            assert!(!pe_gate_code().contains(path.to_str().unwrap()));
        }
        let other = pe_gate_command(&[PathBuf::from("other.dll")]).unwrap();
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            other.get_args().collect::<Vec<_>>()
        );
    }

    #[cfg(windows)]
    #[test]
    fn pack_pe_gate_powershell_51_preserves_paths_and_rejects_wrong_counts() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("日本語 space O'Brien ‘左’右");
        fs::create_dir(&dir).unwrap();
        let script = dir.join("capture.ps1");
        // ASCII script: PS5.1 needs no BOM here. Write JSON explicitly as UTF-8
        // without BOM, independently of the console code page.
        fs::write(
            &script,
            br#"param([string[]] $InputPaths, [string] $ReportPath)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -ne 5 -or $PSVersionTable.PSVersion.Minor -ne 1) {
    throw 'This regression test requires Windows PowerShell 5.1'
}
$json = ConvertTo-Json -InputObject $InputPaths -Compress
[System.IO.File]::WriteAllText($ReportPath, $json, [System.Text.UTF8Encoding]::new($false))
"#,
        )
        .unwrap();
        for count in [17, 0, 16, 18] {
            let mut paths = pe_test_paths();
            if count > paths.len() {
                paths.push(dir.join("extra.dll"));
            } else {
                paths.truncate(count);
            }
            let received = dir.join(format!("received-{count}.json"));
            // The same command builder and code function used by the real PE
            // gate; only the called script and report destination are replaced.
            let mut command = pe_gate_command_for_script(&paths, &script).unwrap();
            command.env(PE_REPORT_PATH_ENV, &received);
            let output = command.output().expect("start Windows PowerShell 5.1");
            if count == 17 {
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let decoded: Vec<PathBuf> =
                    serde_json::from_slice(&fs::read(&received).unwrap()).unwrap();
                assert_eq!(decoded.len(), 17);
                assert_eq!(decoded, paths);
            } else {
                assert!(
                    !output.status.success(),
                    "unexpected success for {count} paths"
                );
                assert!(
                    !received.exists(),
                    "wrong count must fail before calling the script"
                );
            }
        }
    }

    #[test]
    fn pack_output_validation_is_read_only_and_rejects_report_overlap() {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("output");
        let outside_report = temp.path().join("reports/pe.json");
        validate_output(&output, &outside_report).unwrap();
        assert!(!output.exists());
        assert!(!outside_report.parent().unwrap().exists());
        for existing in [false, true] {
            if existing {
                fs::create_dir(&output).unwrap();
            }
            for candidate in [output.clone(), output.join("nested/..")] {
                let error =
                    validate_output(&candidate, &output.join("reports/pe.json")).unwrap_err();
                assert!(error.contains("PE report"));
            }
            assert!(validate_output(&output, &output).is_err());
            if existing {
                assert!(fs::read_dir(&output).unwrap().next().is_none());
            } else {
                assert!(!output.exists());
            }
        }
        // Component boundaries matter: output-other is outside output.
        validate_output(&output, &temp.path().join("output-other/pe.json")).unwrap();
        #[cfg(windows)]
        assert!(
            validate_output(
                &PathBuf::from(output.to_string_lossy().to_uppercase()),
                &output.join("reports/pe.json")
            )
            .is_err()
        );
    }

    #[test]
    fn pack_invalid_output_is_rejected_before_inputs_and_pe_gate() {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        fs::create_dir(&out).unwrap();
        fs::write(out.join("keep.txt"), b"keep").unwrap();
        let mut args = Args {
            pack_dir: temp.path().join("missing-pack"),
            engines_dir: temp.path().join("missing-engines"),
            out: out.clone(),
            same_runtime_as: Some(temp.path().join("missing-reference.json")),
            build_summaries: Vec::new(),
        };
        let error = build_pack(&args, ENGINES, |_| panic!("PE gate must not run")).unwrap_err();
        assert!(error.contains("nonexistent or empty"), "{error}");
        assert_eq!(fs::read(out.join("keep.txt")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
        // These checks use the actual fixed report location without writing it.
        for output in ["target", "target/vcrt-pe-reports", PE_REPORT_PATH] {
            args.out = PathBuf::from(output);
            let error = build_pack(&args, ENGINES, |_| panic!("PE gate must not run")).unwrap_err();
            assert!(error.contains("PE report"), "{error}");
        }
    }

    #[cfg(feature = "portable")]
    #[test]
    fn pack_portable_rejects_embedded_onnx_identity_without_panicking() {
        use mimageviewer::ai::{AiBackend, ModelKind, upscale};
        let temp = tempfile::tempdir().unwrap();
        for kind in [
            ModelKind::UpscaleRealCugan4x,
            ModelKind::UpscaleRealEsrGeneralV3,
        ] {
            assert!(catalog_onnx(kind).unwrap_err().contains("non-portable"));
            let entry = ENGINES.iter().find(|entry| entry.kind == kind).unwrap();
            let model = SummaryModel {
                kind: kind.as_str().into(),
                tile: upscale::model_tile_size(kind, AiBackend::TensorRt),
                onnx: SummaryFile {
                    filename: "unverifiable.onnx".into(),
                    bytes: 0,
                    sha256: "0".repeat(64),
                },
                elapsed_ms: 0,
                engine: SummaryFile {
                    filename: entry.engine_filename.into(),
                    bytes: 1,
                    sha256: "0".repeat(64),
                },
                profile: None,
            };
            assert!(
                check_summary_model(entry, &model)
                    .unwrap_err()
                    .contains("non-portable")
            );
            let summary = temp.path().join("summary.json");
            fs::write(
                &summary,
                serde_json::to_vec(&full_summary(vec![model])).unwrap(),
            )
            .unwrap();
            assert!(
                read_build_summaries(&[summary])
                    .unwrap_err()
                    .contains("non-portable")
            );
        }
        assert!(catalog_onnx(ModelKind::UpscaleNomosUni2x).is_ok());
    }

    #[test]
    fn pack_table_matches_all_worker_capabilities() {
        let expected: std::collections::HashSet<_> =
            mimageviewer::ai::trt_worker_lifecycle::TRT_WORKER_MODEL_KINDS
                .into_iter()
                .collect();
        assert_eq!(
            ENGINES
                .iter()
                .map(|entry| entry.kind)
                .collect::<std::collections::HashSet<_>>(),
            expected
        );
        assert_eq!(expected.len(), 7);
    }

    #[test]
    fn hex_encode_basic() {
        assert_eq!(hex_encode(&[0x00, 0xff, 0xab]), "00ffab");
        assert_eq!(hex_encode(&[]), "");
    }

    #[test]
    fn unix_to_ymdhms_known() {
        // 2026-01-01T00:00:00Z = 1767225600 秒
        let (y, m, d, h, mi, s) = unix_to_ymdhms(1767225600);
        assert_eq!((y, m, d, h, mi, s), (2026, 1, 1, 0, 0, 0));
    }

    #[test]
    fn required_engine_models_are_the_fixed_table() {
        let required = required_engine_models();
        assert_eq!(
            required,
            [
                "realesrgan_x4plus",
                "realesrgan_anime6b",
                "realcugan_4x",
                "nmkd_siax_4x",
                "denoise_realplksr",
                "realesr_general_v3",
                "nomosuni_2x",
            ]
        );
        assert_eq!(
            required,
            ENGINES.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>()
        );
    }

    #[cfg(not(feature = "portable"))]
    fn fake_inputs(root: &Path) -> (Vec<EngineEntry>, Summaries) {
        let mut table = ENGINES.to_vec();
        let mut summaries = Summaries::new();
        for entry in &mut table {
            let dir = root.join(entry.kind.as_str());
            fs::create_dir_all(&dir).unwrap();
            let file = |name: &str| {
                let path = dir.join(name);
                fs::write(&path, name.as_bytes()).unwrap();
                let asset = compute_asset(&path).unwrap();
                SummaryFile {
                    filename: name.into(),
                    bytes: asset.bytes,
                    sha256: asset.sha256,
                }
            };
            let model = SummaryModel {
                kind: entry.kind.as_str().into(),
                tile: mimageviewer::ai::upscale::model_tile_size(
                    entry.kind,
                    mimageviewer::ai::AiBackend::TensorRt,
                ),
                onnx: catalog_onnx(entry.kind).unwrap(),
                elapsed_ms: 1,
                engine: file(entry.engine_filename),
                profile: entry.profile_filename.map(file),
            };
            if entry.published.is_some() {
                entry.published = Some(mimageviewer::ai::trt_engine_table::PublishedIdentity {
                    engine_bytes: model.engine.bytes,
                    engine_sha256: Box::leak(model.engine.sha256.clone().into_boxed_str()),
                    profile_bytes: model.profile.as_ref().map(|p| p.bytes),
                    profile_sha256: model
                        .profile
                        .as_ref()
                        .map(|p| &*Box::leak(p.sha256.clone().into_boxed_str())),
                });
            } else {
                summaries.insert(model.kind.clone(), model);
            }
        }
        (table, summaries)
    }

    #[test]
    fn pack_args_defaults_overrides_and_multiple_summaries() {
        let defaults = parse_args(["--same-runtime-as", "old.json"].map(str::to_owned)).unwrap();
        assert_eq!(defaults.out, PathBuf::from("dist/trt-pack-v3-r2"));
        let args = parse_args(
            [
                "--pack-dir",
                "dlls",
                "--engines-dir",
                "engines",
                "--out",
                "out",
                "--same-runtime-as",
                "old.json",
                "--build-summary",
                "a.json",
                "--build-summary",
                "b.json",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        assert_eq!(args.pack_dir, PathBuf::from("dlls"));
        assert_eq!(args.engines_dir, PathBuf::from("engines"));
        assert_eq!(args.out, PathBuf::from("out"));
        assert_eq!(args.same_runtime_as, Some(PathBuf::from("old.json")));
        assert_eq!(args.build_summaries.len(), 2);
        for raw in [
            vec!["--out"],
            vec!["--unknown", "a"],
            vec!["--out", "a", "--out", "b"],
        ] {
            assert!(parse_args(raw.into_iter().map(str::to_owned)).is_err());
        }
    }

    #[test]
    fn pack_output_refuses_nonempty_without_deleting_files() {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("out");
        prepare_empty_output(&out).unwrap();
        prepare_empty_output(&out).unwrap();
        let keep = out.join(".keep");
        fs::write(&keep, b"preserve").unwrap();
        assert!(prepare_empty_output(&out).is_err());
        assert_eq!(fs::read(&keep).unwrap(), b"preserve");
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_zip_contains_exact_thirteen_table_paths() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("engines");
        let (table, summaries) = fake_inputs(&src);
        // Non-artifact files must not leak into the zip.
        fs::write(
            src.join(table[0].kind.as_str()).join("notes.txt"),
            b"ignore",
        )
        .unwrap();
        let files = validate_engine_files(&src, &table, &summaries).unwrap();
        assert_eq!(files.len(), 13);
        let dst = temp.path().join("engines.zip");
        write_engine_zip(&dst, &files).unwrap();
        let mut zip = zip::ZipArchive::new(fs::File::open(&dst).unwrap()).unwrap();
        assert_eq!(zip.len(), 13);
        assert!(zip.comment().is_empty());
        // large_file(true) adds per-file ZIP64 fields, not a ZIP64 footer for small packs.
        assert!(zip.zip64_comment().is_none());
        let bytes = fs::read(&dst).unwrap();
        let end = &bytes[bytes.len() - 22..];
        assert_eq!(&end[..4], b"PK\x05\x06");
        assert_eq!(&end[4..8], &[0; 4]);
        assert_eq!(u16::from_le_bytes(end[8..10].try_into().unwrap()), 13);
        assert_eq!(&end[8..10], &end[10..12]);
        assert_eq!(&end[20..22], &[0; 2]);
        let directory_start = u32::from_le_bytes(end[16..20].try_into().unwrap()) as u64;
        let directory_size = u32::from_le_bytes(end[12..16].try_into().unwrap()) as u64;
        assert_eq!(directory_start, zip.central_directory_start());
        assert_eq!(directory_start + directory_size, bytes.len() as u64 - 22);
        let mut names = HashSet::new();
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).unwrap();
            names.insert(file.name().to_owned());
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, file.name().rsplit('/').next().unwrap().as_bytes());
        }
        assert_eq!(names, files.iter().map(|(name, _)| name.clone()).collect());
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_rejects_missing_engine_profile_and_unlisted_artifacts() {
        for index in 0..ENGINES.len() {
            for profile in [false, true] {
                if profile && ENGINES[index].profile_filename.is_none() {
                    continue;
                }
                let temp = tempfile::tempdir().unwrap();
                let (table, summaries) = fake_inputs(temp.path());
                let entry = table[index];
                let name = if profile {
                    entry.profile_filename.unwrap()
                } else {
                    entry.engine_filename
                };
                fs::remove_file(temp.path().join(entry.kind.as_str()).join(name)).unwrap();
                assert!(validate_engine_files(temp.path(), &table, &summaries).is_err());
            }
        }
        for relative in [
            "realesrgan_x4plus/wrong.engine",
            "denoise_realplksr/wrong.profile",
            "stale/old.engine",
            "root.profile",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let (table, summaries) = fake_inputs(temp.path());
            let path = temp.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"abc").unwrap();
            assert!(validate_engine_files(temp.path(), &table, &summaries).is_err());
        }
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_published_identity_checks_bytes_and_sha256() {
        for index in 0..5 {
            for profile in [false, true] {
                if profile && ENGINES[index].profile_filename.is_none() {
                    continue;
                }
                for extra in [0, 1] {
                    let temp = tempfile::tempdir().unwrap();
                    let (table, summaries) = fake_inputs(temp.path());
                    let entry = table[index];
                    let name = if profile {
                        entry.profile_filename.unwrap()
                    } else {
                        entry.engine_filename
                    };
                    let path = temp.path().join(entry.kind.as_str()).join(name);
                    let size = fs::metadata(&path).unwrap().len() as usize;
                    fs::write(path, vec![b'X'; size + extra]).unwrap();
                    assert!(validate_engine_files(temp.path(), &table, &summaries).is_err());
                }
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let (_, summaries) = fake_inputs(temp.path());
        assert!(validate_engine_files(temp.path(), ENGINES, &summaries).is_err());
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_new_models_require_matching_summary_names_bytes_hashes_profiles() {
        for index in [5, 6] {
            for mutation in 0..7 {
                let temp = tempfile::tempdir().unwrap();
                let (table, mut summaries) = fake_inputs(temp.path());
                let key = table[index].kind.as_str();
                let model = summaries.get_mut(key).unwrap();
                match mutation {
                    0 => model.engine.filename = "wrong.engine".into(),
                    1 => model.engine.bytes += 1,
                    2 => model.engine.sha256 = "0".repeat(64),
                    3 => model.profile = None,
                    4 => model.profile.as_mut().unwrap().filename = "wrong.profile".into(),
                    5 => model.profile.as_mut().unwrap().bytes += 1,
                    _ => model.profile.as_mut().unwrap().sha256 = "0".repeat(64),
                }
                assert!(validate_engine_files(temp.path(), &table, &summaries).is_err());
            }
            let temp = tempfile::tempdir().unwrap();
            let (table, mut summaries) = fake_inputs(temp.path());
            summaries.remove(table[index].kind.as_str());
            assert!(validate_engine_files(temp.path(), &table, &summaries).is_err());
            assert!(validate_engine_files(temp.path(), &table, &Summaries::new()).is_err());
        }
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_reads_multiple_builder_summaries_and_rejects_duplicates_bad_options() {
        let temp = tempfile::tempdir().unwrap();
        let (_, summaries) = fake_inputs(&temp.path().join("engines"));
        let mut paths = Vec::new();
        for (index, model) in summaries.values().enumerate() {
            let path = temp.path().join(format!("{index}.json"));
            let value = serde_json::json!({ "fp16": true, "hardware_compatible": true, "builder_optimization_level": 3, "install_ok": null, "created_at": "date", "models": [model] });
            fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
            paths.push(path);
        }
        assert_eq!(read_build_summaries(&paths).unwrap().len(), 2);
        assert!(read_build_summaries(&[paths[0].clone(), paths[0].clone()]).is_err());
        for options in [(false, true, 3), (true, false, 3), (true, true, 5)] {
            fs::write(&paths[0], serde_json::to_vec(&serde_json::json!({ "fp16": options.0, "hardware_compatible": options.1, "builder_optimization_level": options.2, "install_ok": null, "created_at": "date", "models": [] })).unwrap()).unwrap();
            assert!(read_build_summaries(&paths[..1]).is_err());
        }
    }

    fn fake_manifest() -> Manifest {
        assemble_manifest(
            &fake_marker(),
            (0..17)
                .map(|i| AssetEntry {
                    name: format!("runtime{i}.dll"),
                    bytes: 3,
                    sha256: "abc".into(),
                })
                .collect(),
            notice_assets(),
            AssetEntry {
                name: "engines-ampere_plus.zip".into(),
                bytes: 3,
                sha256: "abc".into(),
            },
        )
    }

    fn fake_marker() -> InstallOk {
        InstallOk {
            version: 3,
            ort_gpu_version: "ort".into(),
            cuda_cudart_version: "cuda".into(),
            cuda_cublas_version: "cublas".into(),
            cudnn_version: "cudnn".into(),
            trt_version: "trt".into(),
            installed_at: "date".into(),
        }
    }

    #[test]
    fn pack_notices_match_approved_draft_code_blocks() {
        let draft =
            include_str!("../../docs/trt-all-standard-1122-notice-draft.md").replace("\r\n", "\n");
        let block = |heading: &str| {
            draft
                .split_once(heading)
                .unwrap()
                .1
                .split_once("```text\n")
                .unwrap()
                .1
                .split_once("```")
                .unwrap()
                .0
        };
        assert_eq!(NOTICE_MODELS, block("## NOTICE-models.txt"));
        assert_eq!(LICENSE_MODELS, block("## LICENSE-models.txt"));
        let nvidia = draft
            .split_once("案:\n")
            .unwrap()
            .1
            .split_once("```text\n")
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0;
        for fragment in nvidia.split("...\n") {
            assert!(
                NOTICE_NVIDIA.contains(fragment),
                "approved NVIDIA fragment missing"
            );
        }
        assert_eq!(NOTICES.len(), 4);
        assert!(NOTICES.iter().all(|(_, body)| !body.contains('\r')));
    }

    #[test]
    fn pack_same_runtime_accepts_four_notices_against_legacy_two() {
        let mut reference = fake_manifest();
        reference
            .notices
            .retain(|a| a.name == "NOTICE-NVIDIA.txt" || a.name == "LICENSE-onnxruntime.txt");
        assert_eq!(reference.notices.len(), 2);
        let current = notice_assets();
        assert_eq!(current.len(), 4);
        assert!(check_same_runtime(&reference.common, &current, &reference).is_ok());
    }

    #[test]
    fn pack_same_runtime_checks_version_dll_set_and_notice_identity() {
        let reference = fake_manifest();
        assert!(check_same_runtime(&reference.common, &reference.notices, &reference).is_ok());
        for mutation in 0..8 {
            let mut actual = reference.clone();
            match mutation {
                0 => actual.common[0].bytes += 1,
                1 => actual.common[0].sha256 = "different".into(),
                2 => actual.common[0].name = "other.dll".into(),
                3 => {
                    actual.common.pop();
                }
                4 => actual.notices[1].bytes += 1,
                5 => actual.notices[1].sha256 = "different".into(),
                6 => actual.notices.clear(),
                _ => actual.common[0] = actual.common[1].clone(),
            }
            assert!(check_same_runtime(&actual.common, &actual.notices, &reference).is_err());
        }
        let mut old = reference.clone();
        old.pack_version = 4;
        assert!(check_same_runtime(&reference.common, &reference.notices, &old).is_err());
    }

    #[test]
    fn pack_manifest_v3_engine_set_two_and_legacy_default() {
        let mut value = serde_json::to_value(fake_manifest()).unwrap();
        assert_eq!(value["pack_version"], 3);
        assert_eq!(value["manifest_format"], 3);
        assert_eq!(value["engines"][0]["engine_set"], 2);
        assert_eq!(value["engines"].as_array().unwrap().len(), 1);
        let installer: mimageviewer::ai::tensorrt_installer::Manifest =
            serde_json::from_value(value.clone()).unwrap();
        assert_eq!(installer.pack_version, 3);
        value["engines"][0]
            .as_object_mut()
            .unwrap()
            .remove("engine_set");
        let legacy: Manifest = serde_json::from_value(value).unwrap();
        assert_eq!(legacy.engines[0].engine_set, None);
    }

    fn full_summary(models: Vec<SummaryModel>) -> serde_json::Value {
        serde_json::json!({
            "fp16": true, "hardware_compatible": true, "builder_optimization_level": 3,
            "install_ok": "{\"version\":3}", "created_at": "2026-12-17T00:00:00Z", "models": models
        })
    }

    #[cfg(not(feature = "portable"))]
    fn pack_fixture(root: &Path) -> (Args, Vec<EngineEntry>) {
        let pack = root.join("dlls");
        fs::create_dir_all(&pack).unwrap();
        let mut names: HashSet<&str> = PROVIDER_DLL_IMPORTS
            .iter()
            .flat_map(|(provider, imports)| {
                std::iter::once(*provider).chain(imports.iter().copied())
            })
            .collect();
        names.insert("onnxruntime.dll");
        let mut names: Vec<String> = names.into_iter().map(str::to_owned).collect();
        while names.len() < 17 {
            names.push(format!("extra{}.dll", names.len()));
        }
        for name in names {
            fs::write(pack.join(&name), name.as_bytes()).unwrap();
        }
        let marker = fake_marker();
        fs::write(
            pack.join("INSTALL_OK"),
            serde_json::to_vec(&marker).unwrap(),
        )
        .unwrap();
        let engines = root.join("engines");
        let (table, summaries) = fake_inputs(&engines);
        let summary = root.join("build-summary.json");
        fs::write(
            &summary,
            serde_json::to_vec(&full_summary(summaries.into_values().collect())).unwrap(),
        )
        .unwrap();
        let common = fs::read_dir(&pack)
            .unwrap()
            .map(Result::unwrap)
            .filter(|e| e.path().extension().is_some_and(|e| e == "dll"))
            .map(|e| compute_asset(&e.path()).unwrap())
            .collect();
        let reference = assemble_manifest(
            &marker,
            common,
            notice_assets(),
            AssetEntry {
                name: "engines-ampere_plus.zip".into(),
                bytes: 0,
                sha256: "0".repeat(64),
            },
        );
        let reference_path = root.join("reference.json");
        fs::write(&reference_path, serde_json::to_vec(&reference).unwrap()).unwrap();
        (
            Args {
                pack_dir: pack,
                engines_dir: engines,
                out: root.join("out"),
                same_runtime_as: Some(reference_path),
                build_summaries: vec![summary],
            },
            table,
        )
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_requires_reference_even_with_valid_summary_before_output() {
        let temp = tempfile::tempdir().unwrap();
        let (mut args, table) = pack_fixture(temp.path());
        assert!(read_build_summaries(&args.build_summaries).is_ok());
        let raw = vec![
            "--build-summary".to_owned(),
            args.build_summaries[0].to_string_lossy().into_owned(),
            "--out".into(),
            args.out.to_string_lossy().into_owned(),
        ];
        assert!(parse_args(raw).is_err());
        args.same_runtime_as = None;
        assert!(build_pack(&args, &table, |_| panic!("PE must not run")).is_err());
        assert!(!args.out.exists());
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_preflight_failures_leave_output_absent_or_empty() {
        for existing in [false, true] {
            for mutation in 0..9 {
                let temp = tempfile::tempdir().unwrap();
                let (args, table) = pack_fixture(temp.path());
                if existing {
                    fs::create_dir(&args.out).unwrap();
                }
                match mutation {
                    0 => {
                        let mut marker = fake_marker();
                        marker.version = 2;
                        fs::write(
                            args.pack_dir.join("INSTALL_OK"),
                            serde_json::to_vec(&marker).unwrap(),
                        )
                        .unwrap();
                    }
                    1 => {
                        let mut marker = fake_marker();
                        marker.trt_version = "changed".into();
                        fs::write(
                            args.pack_dir.join("INSTALL_OK"),
                            serde_json::to_vec(&marker).unwrap(),
                        )
                        .unwrap();
                    }
                    2 => {
                        fs::write(args.pack_dir.join("onnxruntime.dll"), b"wrong").unwrap();
                    }
                    3 => {
                        fs::remove_file(
                            args.engines_dir
                                .join(table[0].kind.as_str())
                                .join(table[0].engine_filename),
                        )
                        .unwrap();
                    }
                    4 | 5 => {
                        let path = &args.build_summaries[0];
                        let mut json: serde_json::Value =
                            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
                        if mutation == 4 {
                            json["models"][0]["tile"] = 1.into();
                        } else {
                            json["models"][0]["onnx"]["sha256"] = "0".repeat(64).into();
                        }
                        fs::write(path, serde_json::to_vec(&json).unwrap()).unwrap();
                    }
                    6 => {
                        fs::remove_file(args.pack_dir.join("onnxruntime_providers_cuda.dll"))
                            .unwrap();
                    }
                    7 => {
                        let path = args.same_runtime_as.as_ref().unwrap();
                        let mut json: serde_json::Value =
                            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
                        json["notices"][1]["sha256"] = "0".repeat(64).into();
                        fs::write(path, serde_json::to_vec(&json).unwrap()).unwrap();
                    }
                    _ => {}
                }
                let result = build_pack(&args, &table, |_| {
                    assert_eq!(mutation, 8, "invalid input must fail before PE gate");
                    assert!(
                        !args.out.exists() || fs::read_dir(&args.out).unwrap().next().is_none()
                    );
                    Err("injected PE validation failure".into())
                });
                assert!(result.is_err());
                if existing {
                    assert!(fs::read_dir(&args.out).unwrap().next().is_none());
                } else {
                    assert!(!args.out.exists());
                }
            }
        }
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_validated_output_uses_production_manifest_assembly() {
        let temp = tempfile::tempdir().unwrap();
        let (args, table) = pack_fixture(temp.path());
        let manifest = build_pack(&args, &table, |paths| {
            assert_eq!(paths.len(), 17);
            assert!(!args.out.exists());
            Ok(())
        })
        .unwrap();
        assert_eq!(manifest.pack_version, 3);
        assert_eq!(manifest.engines[0].engine_set, Some(2));
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(args.out.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(json["pack_version"], 3);
        assert_eq!(json["engines"][0]["engine_set"], 2);
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_summary_full_schema_and_tile_onnx_identity() {
        let temp = tempfile::tempdir().unwrap();
        let (_, summaries) = fake_inputs(&temp.path().join("engines"));
        let value = full_summary(summaries.into_values().collect());
        let parsed: BuildSummary = serde_json::from_value(value.clone()).unwrap();
        assert!(parsed.install_ok.is_some());
        assert_eq!(parsed.created_at, "2026-12-17T00:00:00Z");
        assert_eq!(parsed.models[0].elapsed_ms, 1);
        for model in parsed.models {
            let entry = ENGINES
                .iter()
                .find(|e| e.kind.as_str() == model.kind)
                .unwrap();
            assert!(check_summary_model(entry, &model).is_ok());
            for mutation in 0..4 {
                let mut wrong = model.clone();
                match mutation {
                    0 => wrong.tile += 1,
                    1 => wrong.onnx.bytes += 1,
                    2 => wrong.onnx.sha256 = "0".repeat(64),
                    _ => wrong.onnx.filename = "other.onnx".into(),
                }
                assert!(check_summary_model(entry, &wrong).is_err());
            }
        }
        for key in ["tile", "onnx", "elapsed_ms"] {
            let mut wrong = value.clone();
            wrong["models"][0].as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<BuildSummary>(wrong).is_err());
        }
        #[cfg(not(feature = "portable"))]
        for kind in [
            mimageviewer::ai::ModelKind::UpscaleRealCugan4x,
            mimageviewer::ai::ModelKind::UpscaleRealEsrGeneralV3,
        ] {
            let entry = ENGINES.iter().find(|e| e.kind == kind).unwrap();
            let mut model: SummaryModel =
                serde_json::from_value(value["models"][0].clone()).unwrap();
            model.kind = kind.as_str().into();
            model.tile = mimageviewer::ai::upscale::model_tile_size(
                kind,
                mimageviewer::ai::AiBackend::TensorRt,
            );
            model.onnx = catalog_onnx(kind).unwrap();
            assert!(check_summary_model(entry, &model).is_ok());
            model.onnx.sha256 = "0".repeat(64);
            assert!(check_summary_model(entry, &model).is_err());
        }
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn pack_distinct_artifacts_reject_swapped_engine_and_profile_payloads() {
        let temp = tempfile::tempdir().unwrap();
        let (table, summaries) = fake_inputs(temp.path());
        let files = validate_engine_files(temp.path(), &table, &summaries).unwrap();
        let hashes: HashSet<_> = files
            .iter()
            .map(|(_, p)| compute_asset(p).unwrap().sha256)
            .collect();
        assert_eq!(hashes.len(), 13);
        let engine = temp
            .path()
            .join(table[0].kind.as_str())
            .join(table[0].engine_filename);
        let profile = temp
            .path()
            .join(table[0].kind.as_str())
            .join(table[0].profile_filename.unwrap());
        let a = fs::read(&engine).unwrap();
        let b = fs::read(&profile).unwrap();
        fs::write(engine, b).unwrap();
        fs::write(profile, a).unwrap();
        assert!(validate_engine_files(temp.path(), &table, &summaries).is_err());
    }
}
