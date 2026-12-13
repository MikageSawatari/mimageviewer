//! TensorRT エンジンビルダー (mikage 側で配布用 engine を生成するための CLI)。
//!
//! ## 用途
//!
//! mikage が `mimageviewer.exe --tensorrt-build <model_kind>` を実行すると、
//! 指定モデルの ONNX を読み込んで TensorRT engine をコンパイルし、結果を
//! `%APPDATA%/mimageviewer/tensorrt-engines/<model_kind>/` にキャッシュする。
//! これを `build_trt_pack` でまとめて配布パックに同梱する。
//!
//! Apr 28 のライセンス調査で「`nvinfer_builder_resource_*.dll` の再配布は
//! TensorRT SLA 上グレー」と判明したため、**ユーザー機での engine compile は
//! 廃止し、配布物には事前 build した engine をそのまま入れる方針**に切り替えた。
//! このバイナリ (= `--tensorrt-build` サブコマンド) はその事前 build 専用ツール。
//!
//! ## なぜ子プロセスか
//!
//! `ort::init_from()` はプロセス内 1 回限りなので、DirectML で動いている
//! メイン GUI 側で TRT 版 onnxruntime.dll をロードして engine だけ生成する、
//! ということができない。サブコマンドとして別プロセスで起動して、そのプロセス内で
//! TRT 版 ORT を初期化して仕事を終えれば良い。
//!
//! ## I/O フォーマット
//!
//! 引数: `mimageviewer.exe --tensorrt-build <model_kind>`
//! stdout: `[load|compile|done|error] <kind> <message>` 形式の人間可読ログ
//! 終了コード: 0 = 成功、1 = エラー

use super::ModelKind;

/// メインから子プロセスを起動するときに渡す引数。
pub const TRT_BUILD_ARG: &str = "--tensorrt-build";

pub(crate) fn supports_model(kind: ModelKind) -> bool {
    if let Some(model) = super::model_catalog::builtin(kind) {
        return model.trt_worker;
    }
    // MangaJaNai must be rejected before model resolution or runtime creation.
    matches!(kind, ModelKind::InpaintMiGan | ModelKind::SubjectMatte)
}

/// `--tensorrt-build <model_kind>` で起動された子プロセスのエントリ。
/// 成功で exit 0、失敗で exit 1 を返す。
pub fn run_worker_process() -> ! {
    run_worker_with_args(std::env::args().collect())
}

fn run_worker_with_args(args: Vec<String>) -> ! {
    // 引数解析: --tensorrt-build <model_kind_str>
    let kind_str = match args.iter().position(|a| a == TRT_BUILD_ARG) {
        Some(i) if i + 1 < args.len() => args[i + 1].clone(),
        _ => {
            eprintln!("usage: mimageviewer.exe {} <model_kind>", TRT_BUILD_ARG);
            crate::exit_startup(1);
        }
    };

    let kind = match ModelKind::from_str(&kind_str) {
        Some(k) => k,
        None => {
            eprintln!("unknown model_kind: {kind_str}");
            crate::exit_startup(1);
        }
    };

    // pack v3 以降、`UpscaleRealEsrGeneralV3` は in-process DirectML 経路に固定で、
    // 配布 pack には含めない方針 (`model_uses_trt_worker` / `TRT_WORKER_MODEL_KINDS`)。
    // ここでも build を拒否しておかないと、ユーザが `--tensorrt-build realesr_general_v3`
    // を打つと無意味な engine を生成し、`build_trt_pack` 検証で「想定外の engine が
    // 余分にある」状態を作ってしまう。
    if !supports_model(kind) {
        eprintln!(
            "[skip] {kind_str}: TRT pack v3 ではこのモデルは DirectML 専用です。\n\
             build をスキップします (engine cache は作成されません)。"
        );
        crate::exit_startup(0);
    }

    // モデルパスの取得
    super::model_manager::ensure_models_extracted();
    let mm = super::model_manager::ModelManager::new();
    let model_path = match mm.model_path(kind) {
        Some(p) => p,
        None => {
            eprintln!("model file not found for {kind:?}");
            crate::exit_startup(1);
        }
    };

    println!("[load] {kind_str} from {}", model_path.display());

    // AiRuntime を TensorRT バックエンドで初期化。
    // この呼び出し自体は速い (DLL extract & init_from のみ)。
    let runtime = match super::runtime::AiRuntime::new_with_backend(super::AiBackend::TensorRt) {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("[error] {kind_str}: AiRuntime init failed: {e}");
            crate::exit_startup(1);
        }
    };

    let active = runtime.active_backend();
    if active.effective != super::AiBackend::TensorRt {
        eprintln!(
            "[error] {kind_str}: TensorRT backend unavailable, runtime fell back to {:?} ({})",
            active.effective,
            active.fallback_reason.as_deref().unwrap_or("unknown")
        );
        crate::exit_startup(1);
    }

    // acquire_model → session.commit_from_file が走り、形状情報が固定されると
    // engine の準備に入る。動的 shape のモデルは最初の session.run で完全に
    // コンパイルされるので、後段の warmup が必須。
    println!("[compile] {kind_str}");

    let t0 = std::time::Instant::now();
    // ── warmup inference: runtime tile size でダミー session.run ──
    // 動的形状モデル (Real-ESRGAN / NMKD-Siax / RealCUGAN) は acquire_model だけでは
    // 完全に engine がコンパイルされず、最初の session.run() で shape 単位の
    // 最終コンパイルが走る。配布用 engine では「shape 込みでフルコンパイル済み」
    // にしておきたいので、ここで強制的に session.run を走らせる。
    let (n, c, h, w) = warmup_input_shape(kind);
    let dummy = ndarray::Array4::<f32>::zeros((n, c, h, w));
    let warmup_result = warmup_with_lease(
        || runtime.acquire_model(kind, &model_path),
        || {
            runtime.with_session(kind, |session| {
                let tensor = ort::value::Tensor::from_array(dummy)
                    .map_err(|e| super::AiError::Ort(format!("warmup tensor: {e}")))?;
                let _ = session
                    .run(ort::inputs![tensor])
                    .map_err(|e| super::AiError::Ort(format!("warmup session.run: {e}")))?;
                Ok(())
            })
        },
    );
    if let Err(e) = warmup_result {
        eprintln!("[error] {kind_str}: acquire/warmup failed: {e}");
        crate::exit_startup(1);
    }

    let elapsed_ms = t0.elapsed().as_millis() as u64;
    let cache_dir = super::tensorrt_pack::engine_cache_dir().join(kind.as_str());
    println!(
        "[done] {kind_str}: {elapsed_ms} ms, cache={}",
        cache_dir.display()
    );
    crate::exit_startup(0);
}

/// Pin before warmup and drop outside its session callback, also on errors.
pub(super) fn warmup_with_lease<L, E>(
    acquire: impl FnOnce() -> Result<L, E>,
    warmup: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    let _model_lease = acquire()?;
    warmup()
}

/// 各 ModelKind に対する warmup 推論の入力テンソル shape (N, C, H, W)。
///
/// runtime で実際に呼ばれる shape と一致させる必要がある。一致していないと
/// TRT engine が runtime 1 タイル目で再コンパイルされ、ユーザーが体感する
/// 30〜60 秒の hang が発生する (Apr 28 のユーザー報告で発覚)。
///
/// shape の出どころ:
/// - `DenoiseRealplksr`: 256×256 固定 (モデル仕様)
/// - `InpaintMiGan`: `ui_erase.rs::MIGAN_SIZE = 512`、4 ch (RGB + mask)
/// - `UpscaleRealEsrGeneralV3`: TRT tile = 512 (`upscale.rs::model_tile_size`)
/// - その他アップスケール: TRT tile = 256
fn warmup_input_shape(kind: ModelKind) -> (usize, usize, usize, usize) {
    if let Some(model) = super::model_catalog::builtin(kind) {
        let tile = model.tile_size(super::AiBackend::TensorRt) as usize;
        return (1, 3, tile, tile);
    }
    match kind {
        ModelKind::InpaintMiGan => (1, 4, 512, 512),
        // SubjectMatte (BiRefNet) は model_uses_trt_worker=false なので TRT engine は作らないが、
        // match の網羅性のため shape を残す (= BiRefNet 入力 1024²)。
        ModelKind::SubjectMatte => (1, 3, 1024, 1024),
        // Depth is never admitted above: its three 5D camera/image inputs are
        // supplied by depth_estimation through the shared DirectML runtime.
        ModelKind::DepthDa3MonoLarge => unreachable!("depth has no TRT pack warmup"),
        ModelKind::UpscaleMangaJaNai2x1200p
        | ModelKind::UpscaleMangaJaNai2x1300p
        | ModelKind::UpscaleMangaJaNai2x1400p
        | ModelKind::UpscaleMangaJaNai2x1500p
        | ModelKind::UpscaleMangaJaNai2x1600p
        | ModelKind::UpscaleMangaJaNai2x1920p
        | ModelKind::UpscaleMangaJaNai2x2048p
        | ModelKind::UpscaleMangaJaNai4x1200p
        | ModelKind::UpscaleMangaJaNai4x1300p
        | ModelKind::UpscaleMangaJaNai4x1400p
        | ModelKind::UpscaleMangaJaNai4x1500p
        | ModelKind::UpscaleMangaJaNai4x1600p
        | ModelKind::UpscaleMangaJaNai4x1920p
        | ModelKind::UpscaleMangaJaNai4x2048p => unreachable!("MangaJaNai has no TRT pack warmup"),
        _ => unreachable!("builtin pipeline models are covered by the catalog"),
    }
}

#[cfg(test)]
mod exit_tests {
    #[test]
    fn warmup_shapes_preserve_builtin_tensor_contracts() {
        use super::ModelKind;
        for (kind, tile) in [
            (ModelKind::UpscaleRealEsrganX4Plus, 256),
            (ModelKind::UpscaleRealEsrganAnime6B, 256),
            (ModelKind::UpscaleRealCugan4x, 256),
            (ModelKind::UpscaleNmkdSiax4x, 256),
            (ModelKind::UpscaleRealEsrGeneralV3, 512),
            (ModelKind::DenoiseRealplksr, 256),
        ] {
            assert_eq!(super::warmup_input_shape(kind), (1, 3, tile, tile));
        }
        assert_eq!(
            super::warmup_input_shape(ModelKind::InpaintMiGan),
            (1, 4, 512, 512)
        );
        assert_eq!(
            super::warmup_input_shape(ModelKind::SubjectMatte),
            (1, 3, 1024, 1024)
        );
    }

    #[test]
    fn builder_support_preserves_released_model_set() {
        use super::ModelKind::*;
        for (kind, supported) in [
            (UpscaleRealEsrganX4Plus, true),
            (UpscaleRealEsrganAnime6B, true),
            (UpscaleRealCugan4x, true),
            (UpscaleNmkdSiax4x, true),
            (UpscaleRealEsrGeneralV3, false),
            (DenoiseRealplksr, true),
            (InpaintMiGan, true),
            (SubjectMatte, true),
            (DepthDa3MonoLarge, false),
            (UpscaleMangaJaNai2x1200p, false),
            (UpscaleMangaJaNai4x2048p, false),
        ] {
            assert_eq!(super::supports_model(kind), supported);
        }
    }

    #[test]
    fn builder_usage_invalid_and_skip_exit_preserve_startup_tail() {
        for (mode, code) in [("usage", 1), ("invalid", 1), ("skip", 0), ("mangajanai", 0)] {
            let directory = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ai::tensorrt_builder::exit_tests::builder_exit_child",
                    "--ignored",
                    "--nocapture",
                ])
                .env("MIV_BUILDER_EXIT_TEST", mode)
                .env("LOCALAPPDATA", directory.path())
                .env_remove(miv_startup::HANDOFF_ENV)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(code), "{:?}", output);
            let log = std::fs::read_dir(directory.path().join("mimageviewer/startup-logs"))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
                .unwrap();
            let rows = std::fs::read_to_string(log)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .collect::<Vec<_>>();
            assert!(
                rows.iter()
                    .any(|row| row["detail"] == "builder-pending-before-exit")
            );
            assert_eq!(rows.last().unwrap()["name"], "process.terminal");
            assert_eq!(
                rows.last().unwrap()["outcome"],
                if code == 0 { "Ok" } else { "Error" }
            );
        }
    }
    #[test]
    #[ignore = "isolated actual builder entry and process exit; no runtime/model work"]
    fn builder_exit_child() {
        let mode = std::env::var("MIV_BUILDER_EXIT_TEST").unwrap();
        miv_startup::init_process(miv_startup::Role::Core, env!("CARGO_PKG_VERSION"), false);
        for _ in 0..512 {
            miv_startup::record_detail("exit-fixture", "builder-pending-before-exit");
        }
        let mut args = vec!["test-worker".to_owned(), super::TRT_BUILD_ARG.to_owned()];
        match mode.as_str() {
            "usage" => {}
            "invalid" => args.push("invalid-kind".into()),
            "skip" => args.push("realesr_general_v3".into()),
            "mangajanai" => args.push("mangajanai_2x_1200p".into()),
            _ => panic!("bad fixture"),
        }
        super::run_worker_with_args(args);
    }
}
