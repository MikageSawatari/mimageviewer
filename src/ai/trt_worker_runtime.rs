//! TensorRT 推論ワーカープロセス側のメインループ。
//!
//! `mimageviewer.exe --tensorrt-infer-worker` で起動された子プロセスが
//! 走らせる。stdin から JSON コマンドを 1 行ずつ読み、TRT バックエンドで
//! セッションをロードして推論し、結果を stdout に書く。
//!
//! Step 1 (現状) では `LoadModel` / `Shutdown` のみ実装。`Infer` は Step 2 で追加。
//!
//! ## ライフサイクル
//!
//! 1. 親が `Command::spawn(mimageviewer.exe --tensorrt-infer-worker)`
//! 2. 子: data_dir::init → ORT を TRT pack で初期化 → ハンドシェイク待機
//! 3. ループ:
//!    - stdin から WorkerCmd を読む
//!    - LoadModel: AiRuntime::acquire_model でセッション作成 (engine cache HIT で速い)
//!    - Infer: shm から入力読み、推論、shm に結果書き、Resp 返す (Step 2)
//!    - Shutdown: ループ抜け
//! 4. AiRuntime drop → ORT セッション破棄 → exit 0

use std::io::{BufRead, BufReader, Write};

use super::trt_model_source::{LoadedTrtSources, TrtModelSource};
use super::trt_worker_proto::{
    RESPONSE_PREFIX, TRT_INFER_WORKER_ARG, WorkerCmd, WorkerFailureKind, WorkerInferBreakdown,
    WorkerRequest, WorkerResp,
};
use super::{AiBackend, ModelKind};
use std::path::PathBuf;

/// 子プロセス側のエントリ。`main.rs` から `--tensorrt-infer-worker` 引数で
/// 呼ばれたときに実行される。`!` (never) を返す = 関数内で `std::process::exit`。
pub fn run_infer_worker() -> ! {
    // logger は親プロセスで初期化されているとは限らないので、子プロセス独自に
    // init する。**worker は専用ファイル `trt-worker.log` に append**
    // (= 親の mimageviewer.log を truncate しない)。
    crate::logger::init_for_worker("trt-worker");
    crate::logger::log(format!("[TRT-worker] 起動 (pid={})", std::process::id()));

    // Windows: プロセス優先度を HIGH に設定。子プロセスのデフォルトは NORMAL で、
    // Phase 3 計測で worker session.run が main 比 +15 ms/tile かかる原因として
    // 「CUDA scheduling や Win32 スケジューラ粒度の影響」を疑い、検証のため設定。
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, HIGH_PRIORITY_CLASS, SetPriorityClass,
        };
        let h = GetCurrentProcess();
        match SetPriorityClass(h, HIGH_PRIORITY_CLASS) {
            Ok(_) => {
                crate::logger::log("[TRT-worker] process priority = HIGH に設定".to_string());
            }
            Err(e) => {
                crate::logger::log(format!("[TRT-worker] SetPriorityClass(HIGH) 失敗: {e:?}"));
            }
        }
    }

    // ORT を TensorRT バックエンドで初期化。pack 不在なら DirectML フォールバック
    // するが、その場合は親が DirectML 経路で直接動かすべきなので、ここで TRT
    // フォールバックが起きたらエラーを返してすぐ exit する。
    let runtime = match super::runtime::AiRuntime::new_with_backend(AiBackend::TensorRt) {
        Ok(rt) => rt,
        Err(e) => {
            emit_resp(
                Some(0),
                &WorkerResp::runtime_init_err(format!("AiRuntime init failed: {e}")),
            );
            crate::logger::log(format!("[TRT-worker] AiRuntime init 失敗: {e}"));
            crate::exit_with_logs(1);
        }
    };

    let active = runtime.active_backend();
    if active.effective != AiBackend::TensorRt {
        emit_resp(
            Some(0),
            &WorkerResp::runtime_init_err(format!(
                "TensorRT pack 未利用、effective={:?} (理由: {})",
                active.effective,
                active.fallback_reason.as_deref().unwrap_or("不明")
            )),
        );
        crate::logger::log(format!(
            "[TRT-worker] TRT で初期化されず、effective={:?}",
            active.effective
        ));
        crate::exit_with_logs(1);
    }

    // ハンドシェイク: 起動成功を親に通知
    let mut handshake = WorkerResp::ok_simple(0);
    handshake.data_dir = Some(crate::data_dir::get());
    emit_resp(Some(0), &handshake);
    crate::logger::log("[TRT-worker] 初期化完了、コマンド待機開始".to_string());

    let mm = super::model_manager::ModelManager::new();
    let mut loaded_sources = LoadedTrtSources::default();

    // 永続共有メモリのキャッシュ。Infer cmd で渡される shm 名が同じなら
    // 開き直さない (親側も pool 起動時の 1 回だけ create するので名前は固定)。
    #[cfg(windows)]
    let mut shm_cache: ShmCache = ShmCache::new();

    let stdin = std::io::stdin();
    let stdin_lock = stdin.lock();
    let reader = BufReader::new(stdin_lock);

    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                crate::logger::log(format!("[TRT-worker] stdin 読込エラー: {e}"));
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let request = match parse_request(&line) {
            Ok(request) => request,
            Err(response) => {
                emit_resp(None, &response);
                continue;
            }
        };

        let seq = Some(request.seq);
        match request.command {
            WorkerCmd::LoadModel {
                upscale_resident_limit,
                kind,
                onnx_path,
                engine_dir,
            } => {
                let resp = handle_load_model(
                    &runtime,
                    &mm,
                    &mut loaded_sources,
                    &kind,
                    onnx_path,
                    engine_dir,
                    upscale_resident_limit,
                );
                emit_resp(seq, &resp);
            }
            WorkerCmd::Infer {
                kind,
                onnx_path,
                engine_dir,
                input_shm,
                input_bytes,
                input_shape,
                output_shm,
                output_capacity,
            } => {
                // The parent cache only avoids redundant LoadModel IPC. The worker
                // owns live sessions and rechecks this identity after every eviction.
                // Both ordinary upscale (3) and MangaJaNai (2) use this path.
                let (model_lease, _, tensors) = match prepare_worker_model(
                    &runtime,
                    &mm,
                    &mut loaded_sources,
                    &kind,
                    onnx_path,
                    engine_dir,
                ) {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        emit_resp(seq, &worker_failure(&error));
                        continue;
                    }
                };
                #[cfg(windows)]
                let resp = handle_infer(
                    &runtime,
                    tensors,
                    &model_lease,
                    &input_shm,
                    input_bytes,
                    &input_shape,
                    &output_shm,
                    output_capacity,
                    &mut shm_cache,
                );
                #[cfg(not(windows))]
                let resp = handle_infer(
                    &runtime,
                    tensors,
                    &model_lease,
                    &input_shm,
                    input_bytes,
                    &input_shape,
                    &output_shm,
                    output_capacity,
                );
                emit_resp(seq, &resp);
            }
            WorkerCmd::Shutdown => {
                emit_resp(seq, &WorkerResp::ok_simple(0));
                crate::logger::log("[TRT-worker] Shutdown 受信、終了".to_string());
                break;
            }
        }
    }

    // ここまで来たら明示的に exit 0
    crate::exit_with_logs(0);
}

/// 共有メモリのキャッシュ (worker 側、永続 shm を使い回す)。
/// 親が pool 起動時に create した shm を最初の Infer で open し、以降同じ名前で
/// 来たら再 open しない。
#[cfg(windows)]
struct ShmCache {
    in_shm: Option<(String, super::trt_worker_shm::SharedMem)>,
    out_shm: Option<(String, super::trt_worker_shm::SharedMem)>,
}

#[cfg(windows)]
impl ShmCache {
    fn new() -> Self {
        Self {
            in_shm: None,
            out_shm: None,
        }
    }

    /// 名前 + サイズが既存キャッシュと一致したら既存 SharedMem を返す。
    /// 一致しない (初回 or 名前変更) なら open + キャッシュ更新。
    fn get_or_open<'a>(
        slot: &'a mut Option<(String, super::trt_worker_shm::SharedMem)>,
        name: &str,
        size: usize,
    ) -> Result<&'a mut super::trt_worker_shm::SharedMem, String> {
        let needs_open = match slot.as_ref() {
            Some((cached_name, cached_shm)) => cached_name != name || cached_shm.size() != size,
            None => true,
        };
        if needs_open {
            let shm = super::trt_worker_shm::SharedMem::open(name, size)
                .map_err(|e| format!("open '{name}' size={size}: {e}"))?;
            *slot = Some((name.to_string(), shm));
        }
        Ok(&mut slot.as_mut().unwrap().1)
    }
}

/// Infer コマンド処理: 共有メモリ経由で入力を受け、推論し、結果を共有メモリに書く。
///
/// 入出力ともに NCHW float32。共有メモリは生バイト列として扱い、`unsafe`
/// `std::slice::from_raw_parts` で f32 として解釈する (ページ整列されているので
/// f32 alignment は満たされる)。
///
/// `shm_cache` で永続 shm を使い回す。同じ name + size で来た場合は再 open しない。
#[cfg(windows)]
fn handle_infer(
    runtime: &super::runtime::AiRuntime,
    mut tensors: super::upscale::TileTensorContract,
    lease: &super::runtime::ModelLease,
    input_shm: &str,
    input_bytes: usize,
    input_shape: &[i64],
    output_shm: &str,
    output_capacity: usize,
    shm_cache: &mut ShmCache,
) -> WorkerResp {
    // 形状チェック
    if input_shape.len() != 4
        || input_shape[0] != 1
        || input_shape[1] != 3
        || input_shape[2] <= 0
        || input_shape[2] != input_shape[3]
    {
        return WorkerResp::err(format!(
            "input_shape は 4 次元 NCHW でなければならない (got {} 次元)",
            input_shape.len()
        ));
    }
    // Only immutable builtins/MangaJaNai are admitted by this protocol. Their
    // scale and precision come from the same table as the parent; the incoming
    // square tile preserves its explicit benchmark override. User models never
    // travel through this wire protocol.
    tensors.tile_size = match u32::try_from(input_shape[2]) {
        Ok(size) => size,
        Err(_) => return WorkerResp::err("input tile size is out of range"),
    };
    let expected_bytes = match input_shape.iter().try_fold(4_usize, |size, &dim| {
        usize::try_from(dim)
            .ok()
            .and_then(|dim| size.checked_mul(dim))
    }) {
        Some(size) => size,
        None => return WorkerResp::err("input tensor size overflows"),
    };
    if expected_bytes != input_bytes {
        return WorkerResp::err(format!(
            "shape product * 4 ({expected_bytes}) != input_bytes ({input_bytes})"
        ));
    }

    // 共有メモリは ShmCache で使い回す (毎回 open しない、起動時 1 回 + キャッシュ)。
    let in_shm = match ShmCache::get_or_open(
        &mut shm_cache.in_shm,
        input_shm,
        PERSIST_IN_SHM_SIZE_HINT.max(input_bytes),
    ) {
        Ok(s) => s,
        Err(e) => return WorkerResp::err(format!("get_or_open input shm: {e}")),
    };

    // ── 計装 phase 1: 入力 shm 読み込み (Vec<f32>) ──
    let t_phase = std::time::Instant::now();
    let f32_count = input_bytes / 4;
    let input_data: Vec<f32> = unsafe {
        let bytes = in_shm.as_slice(input_bytes);
        std::slice::from_raw_parts(bytes.as_ptr() as *const f32, f32_count).to_vec()
    };
    let read_input_ms = t_phase.elapsed().as_secs_f64() * 1000.0;

    // ── 計装 phase 2: ndarray::Array4 + ort::Tensor 構築 ──
    let t_phase = std::time::Instant::now();
    let shape = (
        input_shape[0] as usize,
        input_shape[1] as usize,
        input_shape[2] as usize,
        input_shape[3] as usize,
    );
    let array = match ndarray::Array4::from_shape_vec(shape, input_data) {
        Ok(a) => a,
        Err(e) => return WorkerResp::err(format!("ndarray reshape: {e}")),
    };
    let mut tensor_build_ms = t_phase.elapsed().as_secs_f64() * 1000.0;

    // ── 計装 phase 3+4: session.run() (純粋) + extract + 出力 shm 書き込み ──
    // closure 内では session.run のみを別個に計測し、extract+write は外で計測する
    // ことで GPU 純粋時間と CPU 後処理時間を分離する。
    //
    // 環境変数 MIV_TRT_BENCH_LOOP を設定すると、同じ tensor で session.run を N 回
    // 連続実行して時間を計測 (Phase 3 調査用、最後の output だけ shm に書く)。
    // 結果は logger に出力。N >= 2 で「IPC 間隔が原因か process-level か」が
    // 分かる: 1st と 2nd 以降の差が大きければ IPC 間隔起因 (= GPU sleep)、
    // 全部同じなら process-level の何か (= ORT/CUDA の固定 cost)。
    let bench_loop_n: usize = std::env::var("MIV_TRT_BENCH_LOOP")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let t_total = std::time::Instant::now();
    let out_shm_slot = &mut shm_cache.out_shm;
    let mut session_run_ms_inner: f64 = 0.0;
    let mut tensor_conversion_ms: f64 = 0.0;
    let result: Result<Vec<i64>, super::AiError> =
        runtime.with_leased_session(lease, |session, _element_type, _providers| {
            let t_tensor = std::time::Instant::now();
            let element_type = match tensors.input_precision {
                super::model_catalog::ModelPrecision::Fp32 => {
                    ort::value::TensorElementType::Float32
                }
                super::model_catalog::ModelPrecision::Fp16 => {
                    ort::value::TensorElementType::Float16
                }
            };
            let tensor = super::upscale::tile_input_tensor(array, Some(element_type))?;
            tensor_conversion_ms = t_tensor.elapsed().as_secs_f64() * 1000.0;
            tensor_build_ms += tensor_conversion_ms;
            // phase 3: pure session.run() 計測 (オプションで連続 N 回)
            let t_run = std::time::Instant::now();
            let mut consec_times: Vec<f64> = Vec::with_capacity(bench_loop_n);
            // 最初の N-1 回は出力をすぐ drop して計測のみ (借用衝突回避)
            for _ in 0..bench_loop_n.saturating_sub(1) {
                let t_one = std::time::Instant::now();
                let _outputs = session
                    .run(ort::inputs![tensor.view()])
                    .map_err(|e| super::AiError::ort_status(&e, format!("session.run: {e}")))?;
                consec_times.push(t_one.elapsed().as_secs_f64() * 1000.0);
                // _outputs はこのスコープで drop
            }
            // 最後の 1 回 (loop_n=1 の場合は唯一の) — 出力を保持
            let t_one = std::time::Instant::now();
            let outputs = session
                .run(ort::inputs![tensor.view()])
                .map_err(|e| super::AiError::ort_status(&e, format!("session.run: {e}")))?;
            consec_times.push(t_one.elapsed().as_secs_f64() * 1000.0);
            session_run_ms_inner = t_run.elapsed().as_secs_f64() * 1000.0;
            if bench_loop_n > 1 {
                crate::logger::log(format!(
                    "[TRT-worker] consecutive session.run times (n={}): {:?}",
                    bench_loop_n, consec_times
                ));
            }

            // phase 4: extract + shm write
            let (output_shape, raw) =
                super::upscale::checked_tile_output_tensor(&outputs[0], tensors)?;
            let total_bytes = raw
                .len()
                .checked_mul(4)
                .ok_or_else(|| super::AiError::Ort("output tensor size overflows".into()))?;

            if total_bytes > output_capacity {
                return Err(super::AiError::Ort(format!(
                    "output too large: needed {total_bytes} bytes, shm capacity {output_capacity}"
                )));
            }

            let raw_bytes: &[u8] =
                unsafe { std::slice::from_raw_parts(raw.as_ptr() as *const u8, total_bytes) };
            let out_shm = ShmCache::get_or_open(out_shm_slot, output_shm, output_capacity)
                .map_err(|e| super::AiError::Ort(format!("get_or_open output shm: {e}")))?;
            out_shm.write(raw_bytes);
            Ok(output_shape)
        });

    let total_with_session_ms = t_total.elapsed().as_secs_f64() * 1000.0;
    // extract + shm write の時間 = with_session 全体 - 純粋 session_run 時間
    let extract_and_write_ms =
        (total_with_session_ms - session_run_ms_inner - tensor_conversion_ms).max(0.0);

    match result {
        Ok(shape) => {
            let elapsed_ms = total_with_session_ms as u64;
            let breakdown = WorkerInferBreakdown {
                read_input_ms,
                tensor_build_ms,
                session_run_ms: session_run_ms_inner,
                extract_and_write_ms,
            };
            WorkerResp::ok_infer(elapsed_ms, shape, breakdown)
        }
        Err(e) => worker_failure(&e),
    }
}

/// 永続入力 shm のヒントサイズ (親側 PERSIST_IN_SHM_SIZE と一致)。
/// 子側はこれをデフォルトサイズとして使い、入力 bytes が大きければそちらを使う。
#[cfg(windows)]
const PERSIST_IN_SHM_SIZE_HINT: usize = 4 * 1024 * 1024;

#[cfg(not(windows))]
fn handle_infer(
    _runtime: &super::runtime::AiRuntime,
    _tensors: super::upscale::TileTensorContract,
    _lease: &super::runtime::ModelLease,
    _input_shm: &str,
    _input_bytes: usize,
    _input_shape: &[i64],
    _output_shm: &str,
    _output_capacity: usize,
) -> WorkerResp {
    WorkerResp::err("Infer は Windows 専用 (共有メモリ依存)".to_string())
}

fn worker_model_source(
    kind_str: &str,
    onnx_path: Option<PathBuf>,
    engine_dir: Option<PathBuf>,
) -> Result<TrtModelSource, String> {
    let kind =
        ModelKind::from_str(kind_str).ok_or_else(|| format!("unknown model_kind: {kind_str}"))?;
    if kind.is_mangajanai() {
        let (Some(onnx_path), Some(engine_dir)) = (onnx_path, engine_dir) else {
            return Err("MangaJaNai requires validated ONNX and engine paths".to_owned());
        };
        TrtModelSource::for_worker_diagnostic(kind, onnx_path, engine_dir)
    } else if super::trt_worker_lifecycle::model_uses_trt_worker(kind)
        && onnx_path.is_none()
        && engine_dir.is_none()
    {
        Ok(TrtModelSource::Builtin(kind))
    } else {
        Err("TensorRT worker model/source is not supported".to_owned())
    }
}

fn handle_load_model(
    runtime: &super::runtime::AiRuntime,
    mm: &super::model_manager::ModelManager,
    loaded_sources: &mut LoadedTrtSources,
    kind_str: &str,
    onnx_path: Option<PathBuf>,
    engine_dir: Option<PathBuf>,
    upscale_resident_limit: u32,
) -> WorkerResp {
    runtime.set_upscale_resident_limit(upscale_resident_limit);
    match prepare_worker_model(runtime, mm, loaded_sources, kind_str, onnx_path, engine_dir) {
        Ok((_lease, elapsed_ms, _tensors)) => WorkerResp::ok_simple(elapsed_ms),
        Err(error) => worker_failure(&error),
    }
}

/// One serial worker command owns one pin. LoadModel releases it on return;
/// Infer retains it until shared-memory output and the response are complete.
fn prepare_worker_model(
    runtime: &super::runtime::AiRuntime,
    mm: &super::model_manager::ModelManager,
    loaded_sources: &mut LoadedTrtSources,
    kind_str: &str,
    onnx_path: Option<PathBuf>,
    engine_dir: Option<PathBuf>,
) -> Result<
    (
        super::runtime::ModelLease,
        u64,
        super::upscale::TileTensorContract,
    ),
    super::AiError,
> {
    prepare_worker_model_at(
        runtime,
        mm,
        loaded_sources,
        kind_str,
        onnx_path,
        engine_dir,
        &super::tensorrt_pack::engine_cache_dir(),
    )
}

fn prepare_worker_model_at(
    runtime: &super::runtime::AiRuntime,
    mm: &super::model_manager::ModelManager,
    loaded_sources: &mut LoadedTrtSources,
    kind_str: &str,
    onnx_path: Option<PathBuf>,
    engine_dir: Option<PathBuf>,
    builtin_engine_root: &std::path::Path,
) -> Result<
    (
        super::runtime::ModelLease,
        u64,
        super::upscale::TileTensorContract,
    ),
    super::AiError,
> {
    let kind = ModelKind::from_str(kind_str).ok_or_else(|| {
        super::AiError::ImageProcessing(format!("unknown model_kind: {kind_str}"))
    })?;
    let tensors = super::upscale::TileTensorContract::for_builtin(kind, AiBackend::TensorRt)?;
    let source = if kind.is_mangajanai() {
        let (Some(onnx_path), Some(engine_dir)) = (onnx_path, engine_dir) else {
            return Err(super::AiError::ImageProcessing(
                "MangaJaNai requires validated ONNX and engine paths".to_owned(),
            ));
        };
        TrtModelSource::MangaJaNai {
            kind,
            onnx_path,
            engine_dir,
        }
    } else {
        worker_model_source(kind_str, onnx_path, engine_dir)
            .map_err(super::AiError::ImageProcessing)?
    };
    let (lease, elapsed_ms) = loaded_sources.acquire_with(
        &source,
        || runtime.is_loaded(kind),
        || {
            // Validate only when creating/replacing the session, not on each tile.
            let (onnx_path, engine_dir) = source.worker_paths();
            let validated = worker_model_source(kind_str, onnx_path, engine_dir)
                .map_err(super::AiError::ImageProcessing)?;
            if matches!(validated, TrtModelSource::Builtin(_)) {
                require_builtin_engine(kind, &builtin_engine_root.join(kind.as_str()))?;
            }
            runtime.unload_model(kind);
            let t0 = std::time::Instant::now();
            let lease = match &validated {
                TrtModelSource::MangaJaNai {
                    onnx_path,
                    engine_dir,
                    ..
                } => runtime.acquire_model_with_trt_engine_dir(kind, onnx_path, engine_dir),
                TrtModelSource::Builtin(_) => match mm.model_path(kind) {
                    Some(path) => runtime.acquire_model(kind, &path),
                    None => {
                        return Err(super::AiError::ImageProcessing(format!(
                            "model file not found for {kind:?}"
                        )));
                    }
                },
            }?;
            let elapsed_ms = t0.elapsed().as_millis() as u64;
            crate::logger::log(format!(
                "[TRT-worker] LoadModel {kind_str}: {elapsed_ms} ms"
            ));
            Ok((lease, elapsed_ms))
        },
        || runtime.acquire_loaded_model(kind).map(|lease| (lease, 0)),
    )?;
    Ok((lease, elapsed_ms, tensors))
}

fn require_builtin_engine(
    kind: ModelKind,
    directory: &std::path::Path,
) -> Result<(), super::AiError> {
    if super::tensorrt_pack::builtin_engine_files_present(kind, directory) {
        Ok(())
    } else {
        Err(super::AiError::BuiltinTrtEngineMissing(kind))
    }
}

/// レスポンスを stdout に行単位 JSON で書く。flush も毎回。
fn emit_resp(seq: Option<u64>, resp: &WorkerResp) {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = write_response(&mut out, seq, resp);
}

/// `main.rs` から呼ぶ判定: 子プロセスならこれが true。
fn parse_request(line: &str) -> Result<WorkerRequest, WorkerResp> {
    serde_json::from_str(line)
        .map_err(|error| WorkerResp::err(format!("command JSON parse failed: {error} ({line:?})")))
}

fn write_response(
    out: &mut impl Write,
    seq: Option<u64>,
    resp: &WorkerResp,
) -> std::io::Result<()> {
    let mut resp = resp.clone();
    resp.seq = seq;
    let json = serde_json::to_string(&resp)?;
    writeln!(out, "{RESPONSE_PREFIX}{json}")?;
    out.flush()
}

fn worker_lost_device(error: &super::AiError) -> bool {
    if super::failed_due_to_device_loss(error) {
        return true;
    }
    let detail = match error {
        super::AiError::Ort(detail) | super::AiError::OrtStatus { detail, .. } => detail,
        _ => return false,
    }
    .to_ascii_lowercase();
    [
        "cudaerrorillegaladdress",
        "illegal memory access",
        "cudaerrorlaunchfailure",
        "unspecified launch failure",
    ]
    .iter()
    .any(|marker| detail.contains(marker))
}

fn worker_failure(error: &super::AiError) -> WorkerResp {
    let mut response = WorkerResp::err(error.to_string());
    if worker_lost_device(error) {
        response.failure_kind = Some(WorkerFailureKind::DeviceLost);
    }
    response
}

pub fn is_worker_invocation() -> bool {
    std::env::args().any(|a| a == TRT_INFER_WORKER_ARG)
}

#[cfg(test)]
mod mangajanai_tests {
    use super::*;

    #[test]
    fn builtin_missing_engine_rejects_before_session_creation_and_after_eviction() {
        let runtime = super::super::runtime::AiRuntime::empty_for_test();
        let temp = tempfile::tempdir().unwrap();
        let manager = super::super::model_manager::ModelManager::at_for_test(temp.path().into());
        let mut loaded = LoadedTrtSources::default();
        for entry in super::super::trt_engine_table::ENGINES {
            let directory = temp.path().join(entry.kind.as_str());
            std::fs::create_dir_all(&directory).unwrap();
            // A remembered source with no live session must recheck files too.
            loaded
                .load_if_needed(
                    &TrtModelSource::Builtin(entry.kind),
                    || false,
                    || Ok::<_, ()>(()),
                )
                .unwrap();
            for missing_profile in [false, true] {
                if missing_profile {
                    if entry.profile_filename.is_none() {
                        continue;
                    }
                    std::fs::write(directory.join(entry.engine_filename), b"engine").unwrap();
                }
                let error = prepare_worker_model_at(
                    &runtime,
                    &manager,
                    &mut loaded,
                    entry.kind.as_str(),
                    None,
                    None,
                    temp.path(),
                )
                .err()
                .expect("missing files");
                assert!(
                    matches!(error, super::super::AiError::BuiltinTrtEngineMissing(kind) if kind == entry.kind)
                );
                assert_eq!(
                    worker_failure(&error).failure_kind,
                    Some(WorkerFailureKind::CommandRejected)
                );
                assert!(!runtime.is_loaded(entry.kind));
                // Model resolution/session creation would fail differently on this empty runtime.
            }
        }
    }

    #[test]
    fn load_model_command_applies_resident_limit_before_loading() {
        let runtime = super::super::runtime::AiRuntime::empty_for_test();
        let directory = tempfile::tempdir().unwrap();
        let manager =
            super::super::model_manager::ModelManager::at_for_test(directory.path().into());
        let mut loaded = LoadedTrtSources::default();
        for (value, expected) in [(1, 1), (5, 5), (0, 1), (6, 5)] {
            let command = WorkerCmd::LoadModel {
                kind: ModelKind::UpscaleRealEsrganX4Plus.as_str().into(),
                onnx_path: None,
                engine_dir: None,
                upscale_resident_limit: value,
            };
            let wire = serde_json::to_string(&command).unwrap();
            let WorkerCmd::LoadModel {
                kind,
                onnx_path,
                engine_dir,
                upscale_resident_limit,
            } = serde_json::from_str(&wire).unwrap()
            else {
                panic!("LoadModel");
            };
            let response = handle_load_model(
                &runtime,
                &manager,
                &mut loaded,
                &kind,
                onnx_path,
                engine_dir,
                upscale_resident_limit,
            );
            assert!(!response.ok, "the disposable directory has no real models");
            assert_eq!(
                runtime.upscale_resident_limit(),
                expected,
                "apply policy before even a failed load"
            );
        }
    }

    #[test]
    fn worker_948_worker_source_cache_requires_full_identity_and_a_live_session() {
        let kind = crate::mangajanai_addon::MODELS[0].kind;
        let source_a = TrtModelSource::MangaJaNai {
            kind,
            onnx_path: "admission-a/model.onnx".into(),
            engine_dir: "admission-a/engines".into(),
        };
        for source_b in [
            TrtModelSource::Builtin(kind),
            TrtModelSource::MangaJaNai {
                kind,
                onnx_path: "admission-b/model.onnx".into(),
                engine_dir: "admission-a/engines".into(),
            },
            TrtModelSource::MangaJaNai {
                kind,
                onnx_path: "admission-a/model.onnx".into(),
                engine_dir: "admission-b/engines".into(),
            },
        ] {
            let mut loaded = LoadedTrtSources::default();
            for source in [&source_a, &source_b, &source_a] {
                assert_eq!(
                    loaded.load_if_needed(
                        source,
                        || panic!("a different source cannot reuse the runtime session"),
                        || Ok::<_, ()>(23)
                    ),
                    Ok(Some(23))
                );
                assert_eq!(
                    loaded.load_if_needed(
                        source,
                        || true,
                        || -> Result<u64, ()> {
                            panic!("same source and live session must be a cache hit")
                        }
                    ),
                    Ok(None)
                );
                assert_eq!(
                    loaded.load_if_needed(source, || false, || Ok::<_, ()>(29)),
                    Ok(Some(29)),
                    "runtime.is_loaded=false must force reload even for the same source"
                );
            }
        }
    }

    #[test]
    fn worker_948_worker_source_cache_failed_load_leaves_neither_old_nor_new_identity() {
        let kind = crate::mangajanai_addon::MODELS[0].kind;
        let other_kind = crate::mangajanai_addon::MODELS[1].kind;
        let source_a = TrtModelSource::MangaJaNai {
            kind,
            onnx_path: "model.onnx".into(),
            engine_dir: "engines-a".into(),
        };
        let source_b = TrtModelSource::MangaJaNai {
            kind,
            onnx_path: "model.onnx".into(),
            engine_dir: "engines-b".into(),
        };
        let other = TrtModelSource::MangaJaNai {
            kind: other_kind,
            onnx_path: "model.onnx".into(),
            engine_dir: "engines-a".into(),
        };
        for failed in [&source_a, &source_b] {
            for retried in [&source_a, &source_b] {
                let mut loaded = LoadedTrtSources::default();
                for source in [&source_a, &other] {
                    assert_eq!(
                        loaded.load_if_needed(source, || true, || Ok::<_, &str>(())),
                        Ok(Some(()))
                    );
                }
                assert_eq!(
                    loaded.load_if_needed(failed, || false, || Err::<(), _>("runtime load failed")),
                    Err("runtime load failed")
                );
                assert_eq!(
                    loaded.load_if_needed(
                        &other,
                        || true,
                        || -> Result<(), &str> {
                            panic!("unload/load failure must not affect another kind")
                        }
                    ),
                    Ok(None)
                );
                assert_eq!(
                    loaded.load_if_needed(retried, || true, || Ok::<_, &str>(())),
                    Ok(Some(())),
                    "neither old nor failed identity may survive a failed load"
                );
            }
        }
    }

    #[test]
    fn worker_948_pathless_and_partial_manga_reject_before_runtime_or_model_resolution() {
        for entry in crate::mangajanai_addon::MODELS {
            assert!(worker_model_source(entry.kind.as_str(), None, None).is_err());
            assert!(
                worker_model_source(
                    entry.kind.as_str(),
                    Some(PathBuf::from(entry.filename)),
                    None
                )
                .is_err()
            );
            assert!(
                worker_model_source(entry.kind.as_str(), None, Some(PathBuf::from("engines")))
                    .is_err()
            );
        }
        for kind in super::super::trt_worker_lifecycle::TRT_WORKER_MODEL_KINDS {
            assert_eq!(
                worker_model_source(kind.as_str(), None, None).unwrap(),
                TrtModelSource::Builtin(kind)
            );
            assert!(
                worker_model_source(kind.as_str(), Some(PathBuf::from("override.onnx")), None)
                    .is_err()
            );
            assert!(
                worker_model_source(kind.as_str(), None, Some(PathBuf::from("engines"))).is_err()
            );
        }
        assert!(worker_model_source(ModelKind::InpaintMiGan.as_str(), None, None).is_err());
    }

    #[test]
    fn worker_948_explicit_manga_source_keeps_onnx_and_engine_identity() {
        let temp = tempfile::tempdir().unwrap();
        for entry in crate::mangajanai_addon::MODELS {
            let engine = crate::mangajanai_trt_addon::engine_entry(entry.kind).unwrap();
            let onnx = temp.path().join(entry.filename);
            std::fs::write(&onnx, b"onnx").unwrap();
            std::fs::write(temp.path().join(engine.engine_filename), b"engine").unwrap();
            std::fs::write(temp.path().join(engine.profile_filename), b"profile").unwrap();
            let source = worker_model_source(
                entry.kind.as_str(),
                Some(onnx.clone()),
                Some(temp.path().to_owned()),
            )
            .unwrap();
            assert_eq!(
                source,
                TrtModelSource::MangaJaNai {
                    kind: entry.kind,
                    onnx_path: onnx.canonicalize().unwrap(),
                    engine_dir: temp.path().canonicalize().unwrap()
                }
            );
        }
    }
}

#[cfg(test)]
mod ai_1125_tests {
    use super::super::AiError;
    #[test]
    fn ai_1125_discarded_session_reports_device_lost_without_synthetic_ort_status() {
        let error = AiError::SessionDiscardedAfterDeviceLoss;
        let response = worker_failure(&error);
        let detail = error.to_string();
        assert_eq!(response.failure_kind, Some(WorkerFailureKind::DeviceLost));
        assert_eq!(response.error.as_deref(), Some(detail.as_str()));
        assert!(!super::super::inference_lost_device(&error));
    }
    use super::*;
    fn decode(seq: Option<u64>, response: WorkerResp) -> WorkerResp {
        let mut bytes = Vec::new();
        write_response(&mut bytes, seq, &response).unwrap();
        assert!(bytes.starts_with(RESPONSE_PREFIX.as_bytes()));
        assert_eq!(bytes.last(), Some(&b'\n'));
        serde_json::from_slice(&bytes[RESPONSE_PREFIX.len()..]).unwrap()
    }
    #[test]
    fn ai_1125_request_sequence_echo_parse_failure_and_handshake_framing() {
        let request = parse_request(r#"{"seq":42,"command":{"cmd":"shutdown"}}"#).unwrap();
        assert_eq!(
            decode(Some(request.seq), WorkerResp::ok_simple(0)).seq,
            Some(42)
        );
        let bad = parse_request("broken").unwrap_err();
        let bad = decode(None, bad);
        assert_eq!(bad.seq, None);
        assert_eq!(bad.failure_kind, Some(WorkerFailureKind::CommandRejected));
        assert_eq!(decode(Some(0), WorkerResp::ok_simple(0)).seq, Some(0));
        let init = decode(
            Some(0),
            WorkerResp::runtime_init_err("initialization failed"),
        );
        assert_eq!(init.seq, Some(0));
        assert_eq!(init.failure_kind, Some(WorkerFailureKind::RuntimeInit));
    }
    #[test]
    fn ai_1125_worker_inference_and_preparation_classify_device_loss_before_formatting() {
        for detail in [
            "cudaErrorIllegalAddress",
            "illegal memory access",
            "CUDAERRORLAUNCHFAILURE",
            "unspecified launch failure",
            "DXGI_ERROR_DEVICE_REMOVED",
            "887a0007",
        ] {
            // Both inference and model preparation use this response constructor.
            let error = AiError::Ort(detail.into());
            assert!(worker_lost_device(&error));
            assert_eq!(
                decode(Some(9), worker_failure(&error)).failure_kind,
                Some(WorkerFailureKind::DeviceLost)
            );
        }
        let reset = AiError::OrtStatus {
            code: ort::sys::OrtErrorCode::ORT_DEVICE_RESET as i32,
            detail: "device reset".into(),
        };
        assert_eq!(
            worker_failure(&reset).failure_kind,
            Some(WorkerFailureKind::DeviceLost)
        );
        for detail in [
            "cudaErrorDevicesUnavailable",
            "out of memory",
            "invalid shape",
            "ExecutionProviderFailure",
            "\\dml\\internal.cpp",
        ] {
            let error = AiError::Ort(detail.into());
            assert!(!worker_lost_device(&error));
            assert_eq!(
                worker_failure(&error).failure_kind,
                Some(WorkerFailureKind::CommandRejected)
            );
        }
        assert!(!worker_lost_device(&AiError::ImageProcessing(
            "illegal memory access".into()
        )));
    }
}
