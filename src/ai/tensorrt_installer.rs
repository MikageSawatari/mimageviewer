//! TensorRT パックの新規取得と更新。I/O は取得 thread 内だけで行う。
//!
//! 新規取得は INSTALL_OK を外し、notices / DLL / engine zip を取得・展開して
//! manifest の engine_set を書く。更新は runtime と今使えるエンジンを照合し、
//! 使えない種類だけを追加する。INSTALL_OK は適用の最後に rename で置き換える。
//!
//! 途中の取得は <name>.<sha16>.partial で再開する。旧形式の途中ファイルを
//! 引き継ぐのは common だけ。キャンセルでは途中ファイルを残す。
//!
//! 終了結果の正本は JoinHandle の戻り値 InstallOutcome。is_finished() の後も
//! 進捗が残り得る。UI は進捗を読み切り take_result() を一度受け取り、更新の成功なら
//! Updated に入った BuiltinEngineSet を lifecycle.pack_updated に渡す (段 2c)。
//! 更新の適用開始後はキャンセルを受け付けず、成功を取り消さない。

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::tensorrt_pack;

mod update;
use update::{apply_update, obtain_asset, prepare_update};

/// r2 の取得先。pack_version は 3 のまま、タグだけを切り替える。
/// debug の環境変数 override と dev-tools の明示的な loopback URL を除き固定。
const DEFAULT_PACK_BASE_URL: &str =
    "https://github.com/MikageSawatari/mimageviewer/releases/download/trt-pack-v3-r2";

const PACK_BASE_URL_ENV: &str = "MIV_TRT_PACK_BASE_URL";

/// 実際に DL に使う base URL を返す。env var が立っていればそちら、なければ既定値。
/// 末尾の `/` は呼び出し側が `format!("{}/{}", base, name)` で連結するので付けない。
///
/// T47 (Codex P2 / 2026-05-16): release ビルドでは `MIV_TRT_PACK_BASE_URL` の override を
/// **無視**する。理由: 任意 `http://` (= 平文) URL からの DLL DL は `LoadLibrary` 経由で
/// 任意コード実行ベクタになる。ローカル開発の `python -m http.server` 用 override は
/// debug ビルド (= `cfg(debug_assertions)`) でのみ受け入れる。manifest の発行者認証
/// (= 公開鍵署名検証) は v0.10 で本格対応。今は (a) リリースは固定 `https://github.com/...`
/// (b) Mark-of-the-Web 検証は OS 任せ、で運用する。
fn pack_base_url() -> String {
    #[cfg(debug_assertions)]
    {
        match std::env::var(PACK_BASE_URL_ENV) {
            Ok(v) if !v.trim().is_empty() => return v.trim_end_matches('/').to_string(),
            _ => {}
        }
    }
    #[cfg(not(debug_assertions))]
    {
        // T47: release では env override を無視する。設定されていたらログで通知。
        if let Ok(v) = std::env::var(PACK_BASE_URL_ENV) {
            if !v.trim().is_empty() {
                crate::logger::log(format!(
                    "[TRT install] ignoring {PACK_BASE_URL_ENV}={v:?} in release build (security: only the embedded https URL is accepted)"
                ));
            }
        }
    }
    DEFAULT_PACK_BASE_URL.to_string()
}

/// HTTP timeout (秒)。GitHub Releases CDN の応答時間に余裕を持たせる。
const HTTP_CONNECT_TIMEOUT_SECS: u64 = 30;
/// 単一 read の timeout。CDN がストリーム途中で stall しても worker が無限待機しないように。
const HTTP_READ_TIMEOUT_SECS: u64 = 60;

/// 一過性 HTTP エラー (5xx / transport error) のリトライ間隔 (ミリ秒)。
/// GitHub Releases CDN は時々 502 Bad Gateway を返すため、自動リトライで吸収する。
/// 配列長 = 最大リトライ回数。0 ms 始まりにしないのは「すぐ再要求しても同じエラーで
/// 帰ってくる」のが普通だから。
const HTTP_RETRY_BACKOFFS_MS: &[u64] = &[1000, 3000, 7000, 15000];

/// HTTP DL 時のチャンクサイズ (256 KiB)。
/// 進捗更新の単位 + cancel チェックポイントを兼ねる。
const DL_CHUNK_SIZE: usize = 256 * 1024;

/// manifest.json のスキーマ。`build_trt_pack.rs::Manifest` と必ず同期させる。
/// `manifest_format = 3` (NOTICE/LICENSE 同梱版) を前提。
#[derive(Debug, Deserialize)]
pub struct Manifest {
    /// マニフェスト構造のバージョン。3 未満は本コードがパースできない (engines/notices なし)。
    pub manifest_format: u32,
    /// pack バージョン。`tensorrt_pack::EXPECTED_TRT_PACK_VERSION` と一致するか検証。
    pub pack_version: u32,
    /// CUDA / cuDNN / TRT / ORT のバージョン情報 (UI 表示 + 互換性ログ用)。
    #[allow(dead_code)]
    pub versions: BTreeMap<String, String>,
    /// 全ユーザー共通の DLL 群 (CUDA / TRT runtime / ORT)。
    pub common: Vec<AssetEntry>,
    /// 法務同梱必須テキスト (NOTICE-NVIDIA.txt / LICENSE-onnxruntime.txt)。
    pub notices: Vec<AssetEntry>,
    /// GPU 世代別の事前ビルド engine zip。
    pub engines: Vec<EnginePack>,
    /// 進捗 UI の分母として使う合計バイト数。
    /// (notices と engine zip は別途 [`AssetEntry::bytes`] を sum すれば total に出来る)
    #[allow(dead_code)]
    pub common_total_bytes: u64,
    /// pack 作成時刻 (UTC ISO 8601)。デバッグ用。
    #[allow(dead_code)]
    pub created_at: String,
}

/// アセット 1 個 (DLL / NOTICE / engine zip 共通)。
#[derive(Debug, Clone, Deserialize)]
pub struct AssetEntry {
    /// ファイル名。GitHub Releases のアセット名と一致させる。
    pub name: String,
    /// SHA-256 (hex 64 文字)。
    pub sha256: String,
    /// ファイルサイズ (バイト)。
    pub bytes: u64,
}

/// engine pack 1 個 (GPU 世代単位)。
#[derive(Debug, Clone, Deserialize)]
pub struct EnginePack {
    /// pack 識別子 (= zip ファイル名のキー)。例: "ampere_plus"
    #[allow(dead_code)]
    pub id: String,
    /// 対応最小 SM × 10。例: 80 = sm80+ (Ampere 以降)
    pub compute_capability_min: u32,
    /// UI 用の人間可読ラベル。
    #[allow(dead_code)]
    pub human_label: String,
    /// この pack を構成するファイル群 (通常 1 個の zip)。
    pub files: Vec<AssetEntry>,
    #[serde(default)]
    pub engine_set: Option<u32>,
}

/// インストール進捗イベント。worker → UI へ mpsc で送る。
#[derive(Debug, Clone)]
pub enum InstallProgress {
    /// manifest.json を fetch 中。
    FetchingManifest,
    /// manifest fetch 完了。total_bytes は notices + common + 選択 engine zip の合計。
    ManifestFetched {
        pack_version: u32,
        total_files: usize,
        total_bytes: u64,
        engine_pack_label: String,
    },
    /// あるファイルの DL が始まった。
    StartingFile {
        name: String,
        file_index: usize,
        total_files: usize,
        bytes_total: u64,
    },
    /// あるファイルの DL 進捗。bytes_done は今回 DL 開始時点 + 累積 (resume の場合 base 分は含む)。
    FileProgress {
        name: String,
        bytes_done: u64,
        bytes_total: u64,
    },
    /// あるファイルが SHA-256 検証中。
    VerifyingFile { name: String },
    /// engine zip を展開中。
    ExtractingEngine { entry_index: usize, total: usize },
    /// Legacy UI notification only; take_result() is the terminal authority.
    Done,
    /// Read-only runtime identity checks, separate from acquisition progress.
    CheckingRuntime,
    /// Engine verification, including the zero-download case.
    CheckingEngines,
    /// Uncancellable update commit boundary.
    ApplyingUpdate,
    /// Legacy UI notification only; take_result() is the terminal authority.
    Error { message: String },
}

/// インストールハンドル。UI 側はこれを保持して [`Self::poll`] で進捗を取り出す。
pub struct InstallHandle {
    rx: mpsc::Receiver<InstallProgress>,
    cancel: Arc<AtomicBool>,
    worker: InstallWorker,
    /// 最後に observe した進捗。`poll` が None を返した後でも UI が最終状態を表示できるよう保持。
    last_progress: Option<InstallProgress>,
}

enum InstallWorker {
    Running(JoinHandle<InstallOutcome>),
    Ready(InstallOutcome),
    Consumed,
}

impl InstallHandle {
    /// UI ownership tests inject progress/outcomes without files, HTTP or GPU work.
    #[cfg(test)]
    pub(crate) fn for_ui_test(
        progress: Vec<InstallProgress>,
        outcome: InstallOutcome,
        finish: Option<mpsc::Receiver<()>>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        for event in progress {
            tx.send(event).unwrap();
        }
        drop(tx);
        let worker = match finish {
            Some(finish) => InstallWorker::Running(std::thread::spawn(move || {
                finish.recv().unwrap();
                outcome
            })),
            None => InstallWorker::Ready(outcome),
        };
        Self {
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
            worker,
            last_progress: None,
        }
    }

    /// チャネルから 1 件 progress を取り出す。残っていなければ None。
    /// `Done` または `Error` を受け取ったら以降は新規 progress は来ない。
    pub fn poll(&mut self) -> Option<InstallProgress> {
        match self.rx.try_recv() {
            Ok(p) => {
                self.last_progress = Some(p.clone());
                Some(p)
            }
            Err(_) => None,
        }
    }

    /// 最後に observe した進捗 (poll で受け取り済みでも残る)。UI が状態表示に使う。
    pub fn last_progress(&self) -> Option<&InstallProgress> {
        self.last_progress.as_ref()
    }

    /// キャンセル要求。worker thread は次のチャンク境界で停止する。
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// worker thread が終了したか。終了後も未読の進捗が残ることがある。
    pub fn is_finished(&mut self) -> bool {
        match &self.worker {
            InstallWorker::Running(handle) => handle.is_finished(),
            InstallWorker::Ready(_) | InstallWorker::Consumed => true,
        }
    }

    /// Reap only a finished thread; consume the authoritative outcome exactly once.
    /// Progress can remain queued after is_finished(). Drain it before taking the result.
    pub fn take_result(&mut self) -> Option<InstallOutcome> {
        if !self.is_finished() {
            return None;
        }
        match std::mem::replace(&mut self.worker, InstallWorker::Consumed) {
            InstallWorker::Running(join) => Some(join.join().unwrap_or_else(|_| {
                let message = "TensorRT 取得 worker が想定外に終了しました".to_string();
                crate::logger::log(format!("[TRT install] {message}"));
                InstallOutcome::Failed(message)
            })),
            InstallWorker::Ready(outcome) => Some(outcome),
            InstallWorker::Consumed => None,
        }
    }
}

impl Drop for InstallHandle {
    /// Nonblocking. A live JoinHandle detaches when dropped; the worker observes
    /// cancellation before apply, or completes an update already being applied.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOperation {
    Install,
    Update,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallSuccess {
    Installed,
    Updated(tensorrt_pack::BuiltinEngineSet),
}

impl InstallSuccess {
    pub fn operation(&self) -> InstallOperation {
        match self {
            Self::Installed => InstallOperation::Install,
            Self::Updated(_) => InstallOperation::Update,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    Success(InstallSuccess),
    Cancelled,
    Failed(String),
}

/// インストールを開始する。worker thread が spawn される。
///
/// `target_sm_x10`: ユーザー GPU の compute capability × 10 (例: 89 = RTX 4090)。
/// 該当する engine pack (= `compute_capability_min <= target_sm_x10` のうち最大値) が
/// 選ばれる。`None` の場合は最も低い `compute_capability_min` を持つ pack を使う。
pub fn start_install(target_sm_x10: Option<u32>, operation: InstallOperation) -> InstallHandle {
    start_install_from(target_sm_x10, operation, None)
}

/// Explicit URL entry for the isolated dev tool; release URL policy is unchanged.
#[cfg(any(feature = "dev-tools", feature = "manual-e2e"))]
pub fn start_isolated_install(
    operation: InstallOperation,
    base_url: &str,
) -> Result<InstallHandle, String> {
    let base_url = crate::dev_tool_paths::local_pack_base_url(base_url)?;
    Ok(start_install_from(None, operation, Some(base_url)))
}

fn start_install_from(
    target_sm_x10: Option<u32>,
    operation: InstallOperation,
    base_url: Option<String>,
) -> InstallHandle {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_for_thread = cancel.clone();
    let tx_for_spawn_error = tx.clone();
    let spawn_result = thread::Builder::new()
        .name("trt-installer".to_string())
        .spawn(move || {
            let paths = InstallPaths::new(&crate::data_dir::get());
            let mut source = HttpSource {
                follow_redirects: base_url.is_none(),
                base_url: base_url.unwrap_or_else(pack_base_url),
            };
            let outcome = run_install_at(
                &paths,
                target_sm_x10,
                operation,
                &cancel_for_thread,
                &tx,
                &mut source,
            );
            // Legacy notifications for the existing UI, removed/ignored by stage 2c.
            // The authoritative outcome always comes from this thread's return value.
            match &outcome {
                InstallOutcome::Success(_) => {
                    let _ = tx.send(InstallProgress::Done);
                }
                InstallOutcome::Cancelled => {
                    let _ = tx.send(InstallProgress::Error {
                        message: CANCEL_MESSAGE.into(),
                    });
                }
                InstallOutcome::Failed(message) => {
                    crate::logger::log(format!("[TRT install] {message}"));
                    let _ = tx.send(InstallProgress::Error {
                        message: message.clone(),
                    });
                }
            }
            outcome
        });
    let worker = match spawn_result {
        Ok(join) => InstallWorker::Running(join),
        Err(e) => {
            let message = format!("TensorRT インストール worker を開始できません: {e}");
            crate::logger::log(format!("[TRT install] {message}"));
            let _ = tx_for_spawn_error.send(InstallProgress::Error {
                message: message.clone(),
            });
            InstallWorker::Ready(InstallOutcome::Failed(message))
        }
    };
    InstallHandle {
        rx,
        cancel,
        worker,
        last_progress: None,
    }
}

const CANCEL_MESSAGE: &str = "ユーザーによってキャンセルされました";
const REINSTALL_MESSAGE: &str = "パックを削除してから入れ直してください";

struct InstallPaths {
    pack: PathBuf,
    engines: PathBuf,
}
impl InstallPaths {
    fn new(data: &Path) -> Self {
        Self {
            pack: data.join("tensorrt"),
            engines: data.join("tensorrt-engines"),
        }
    }
    fn engine_set(&self) -> tensorrt_pack::BuiltinEngineSet {
        tensorrt_pack::BuiltinEngineSet::compute_at(
            &tensorrt_pack::pack_status_at(&self.pack),
            &self.pack.join("INSTALL_OK"),
            &self.engines,
        )
    }
}

/// Tests inject bytes here without sockets or process-global data_dir overrides.
trait InstallSource {
    fn manifest(&mut self, cancel: &Arc<AtomicBool>) -> Result<Manifest, String>;
    fn download(
        &mut self,
        asset: &AssetEntry,
        partial: &Path,
        cancel: &Arc<AtomicBool>,
        tx: &mpsc::Sender<InstallProgress>,
    ) -> Result<(), String>;
}
struct HttpSource {
    base_url: String,
    follow_redirects: bool,
}
impl InstallSource for HttpSource {
    fn manifest(&mut self, cancel: &Arc<AtomicBool>) -> Result<Manifest, String> {
        fetch_manifest(&self.base_url, self.follow_redirects, cancel)
    }
    fn download(
        &mut self,
        asset: &AssetEntry,
        partial: &Path,
        cancel: &Arc<AtomicBool>,
        tx: &mpsc::Sender<InstallProgress>,
    ) -> Result<(), String> {
        download_http(
            &self.base_url,
            self.follow_redirects,
            asset,
            partial,
            cancel,
            tx,
        )
    }
}

fn run_install_at(
    paths: &InstallPaths,
    target_sm_x10: Option<u32>,
    operation: InstallOperation,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::Sender<InstallProgress>,
    source: &mut impl InstallSource,
) -> InstallOutcome {
    let valid = tensorrt_pack::pack_status_at(&paths.pack) == tensorrt_pack::PackStatus::Valid;
    if valid != (operation == InstallOperation::Update) {
        return InstallOutcome::Failed(
            "パックの状態が変わりました。環境設定を開き直してください".into(),
        );
    }
    enum PreparedOperation {
        Installed,
        Update(Manifest, update::PreparedUpdate),
    }
    let preparation: Result<PreparedOperation, String> = (|| {
        check_cancel(cancel)?;
        let _ = tx.send(InstallProgress::FetchingManifest);
        let mut manifest = source.manifest(cancel)?;
        validate_manifest(&mut manifest)?;
        let engine = pick_engine_pack(&manifest.engines, target_sm_x10)?;
        if engine.files.len() != 1 {
            return Err("manifest のエンジン zip は 1 個必要です".into());
        }
        if operation == InstallOperation::Update {
            if engine.engine_set != Some(super::trt_engine_table::ENGINE_SET_ALL_STANDARD) {
                return Err("manifest の更新には engine_set: 2 が必要です".into());
            }
            let prepared = prepare_update(paths, &manifest, engine, cancel, tx, source)?;
            Ok(PreparedOperation::Update(manifest, prepared))
        } else {
            run_new_install(paths, &manifest, engine, cancel, tx, source)?;
            Ok(PreparedOperation::Installed)
        }
    })();
    match preparation {
        Err(message) => {
            if cancel.load(Ordering::SeqCst) {
                InstallOutcome::Cancelled
            } else {
                InstallOutcome::Failed(message)
            }
        }
        Ok(PreparedOperation::Update(manifest, prepared)) => {
            // Final cancel check is in preparation. No reads of that flag after here,
            // including apply errors: a late cancel cannot erase successful completion.
            let _ = tx.send(InstallProgress::ApplyingUpdate);
            match apply_update(paths, &manifest, prepared, tx) {
                Ok(set) => InstallOutcome::Success(InstallSuccess::Updated(set)),
                Err(message) => InstallOutcome::Failed(message),
            }
        }
        Ok(PreparedOperation::Installed) => InstallOutcome::Success(InstallSuccess::Installed),
    }
}

fn validate_manifest(manifest: &mut Manifest) -> Result<(), String> {
    if manifest.manifest_format < 3
        || manifest.pack_version != tensorrt_pack::EXPECTED_TRT_PACK_VERSION
    {
        return Err("manifest の形式または pack_version が非対応です".into());
    }
    // Validate all hashes before any deletion, including unselected assets.
    let mut names = std::collections::HashSet::new();
    for asset in manifest
        .common
        .iter_mut()
        .chain(manifest.notices.iter_mut())
        .chain(
            manifest
                .engines
                .iter_mut()
                .flat_map(|engine| engine.files.iter_mut()),
        )
    {
        validate_safe_filename(&asset.name)?;
        if asset.sha256.len() != 64 || !asset.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("manifest の sha256 が不正です: {}", asset.name));
        }
        asset.sha256.make_ascii_lowercase();
        if !names.insert(asset.name.to_ascii_lowercase())
            || asset.name.eq_ignore_ascii_case("INSTALL_OK")
            || asset.name.eq_ignore_ascii_case("INSTALL_OK.tmp")
        {
            return Err(format!(
                "manifest の資産名が重複または予約されています: {}",
                asset.name
            ));
        }
    }
    Ok(())
}

fn run_new_install(
    paths: &InstallPaths,
    manifest: &Manifest,
    engine: &EnginePack,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::Sender<InstallProgress>,
    source: &mut impl InstallSource,
) -> Result<(), String> {
    let files: Vec<_> = manifest
        .notices
        .iter()
        .chain(&manifest.common)
        .chain(&engine.files)
        .collect();
    let _ = tx.send(InstallProgress::ManifestFetched {
        pack_version: manifest.pack_version,
        total_files: files.len(),
        total_bytes: files.iter().map(|a| a.bytes).sum(),
        engine_pack_label: engine.human_label.clone(),
    });
    fs::create_dir_all(&paths.pack).map_err(|e| format!("create pack_dir: {e}"))?;
    let sentinel = paths.pack.join("INSTALL_OK");
    if sentinel.exists() {
        fs::remove_file(&sentinel).map_err(|e| format!("remove INSTALL_OK: {e}"))?;
    }
    for (index, asset) in files.iter().enumerate() {
        check_cancel(cancel)?;
        let _ = tx.send(InstallProgress::StartingFile {
            name: asset.name.clone(),
            file_index: index,
            total_files: files.len(),
            bytes_total: asset.bytes,
        });
        let common = manifest.common.iter().any(|a| a.name == asset.name);
        let verified = obtain_asset(asset, &paths.pack, common, cancel, tx, source)?;
        let dst = paths.pack.join(&asset.name);
        if verified != dst {
            fs::rename(verified, dst).map_err(|e| format!("rename asset: {e}"))?;
        }
    }
    extract_engine_zip(
        &paths.pack.join(&engine.files[0].name),
        &paths.engines,
        engine.engine_set == Some(super::trt_engine_table::ENGINE_SET_ALL_STANDARD),
        cancel,
        tx,
    )?;
    check_cancel(cancel)?;
    write_install_sentinel(&paths.pack, manifest, &engine.id, engine.engine_set)
}

/// `manifest.common[].name` / `manifest.notices[].name` / `engine_pack.files[].name`
/// を `pack_dir.join(name)` 経由で local path にする前に、name が
/// **path separator / `..` を含まない単純なファイル名** であることを検証する。
///
/// SECURITY: 信頼できない (理屈上は壊れた / 改竄された) manifest が `..\..\Windows\system32\..`
/// のような相対パスを送ってくると pack_dir 外に書き込まれてしまう。SHA-256 検証は
/// 本検証の代わりにはならない (= 攻撃者が payload と SHA-256 を一緒に偽造可能)。
///
/// 受理する name の規則:
/// - 空文字でない
/// - `\\`, `/`, `:` を含まない (Windows / Unix 両方の separator)
/// - `..` 単独でない / 含まない
/// - 先頭が `.` でない (= dotfile / 隠しファイル避け、保守的)
fn validate_safe_filename(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("manifest asset name が空です".to_string());
    }
    if name.contains('/') || name.contains('\\') || name.contains(':') {
        return Err(format!(
            "manifest asset name に path separator が含まれます: {:?}",
            name
        ));
    }
    if name.contains("..") {
        return Err(format!(
            "manifest asset name に `..` が含まれます (path traversal): {:?}",
            name
        ));
    }
    if name.starts_with('.') {
        return Err(format!(
            "manifest asset name が `.` で始まります (拒否): {:?}",
            name
        ));
    }
    Ok(())
}

fn http_agent(follow_redirects: bool) -> Result<ureq::Agent, String> {
    let builder = crate::https_client::agent_builder()?
        .timeout_connect(std::time::Duration::from_secs(HTTP_CONNECT_TIMEOUT_SECS))
        .timeout_read(std::time::Duration::from_secs(HTTP_READ_TIMEOUT_SECS));
    // Keep ureq's existing redirect policy for GitHub Releases/CDN requests.
    if follow_redirects {
        Ok(builder.build())
    } else {
        Ok(builder.redirects(0).build())
    }
}

fn require_success_status(status: u16) -> Result<(), String> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(format!(
            "HTTP status {status} is not an acquisition response"
        ))
    }
}

/// `<base_url>/manifest.json` を fetch & parse する。
fn fetch_manifest(
    base_url: &str,
    follow_redirects: bool,
    cancel: &Arc<AtomicBool>,
) -> Result<Manifest, String> {
    check_cancel(cancel)?;
    let url = format!("{base_url}/manifest.json");
    let agent = http_agent(follow_redirects)?;
    let resp = agent.get(&url).call().map_err(|e| {
        let failure = crate::https_client::classify(&e);
        if matches!(e, ureq::Error::Transport(_)) && !failure.retryable {
            failure.message
        } else {
            format!("fetch manifest: {e}")
        }
    })?;
    require_success_status(resp.status()).map_err(|e| format!("fetch manifest: {e}"))?;
    let json = resp
        .into_string()
        .map_err(|e| format!("read manifest body: {e}"))?;
    serde_json::from_str(&json).map_err(|e| format!("parse manifest: {e}"))
}

/// `engines` の中から、ユーザー SM に合致する最大の `compute_capability_min` の pack を選ぶ。
/// `target_sm_x10 == None` のときは最小 SM の pack を返す (フォールバック)。
fn pick_engine_pack<'a>(
    engines: &'a [EnginePack],
    target_sm_x10: Option<u32>,
) -> Result<&'a EnginePack, String> {
    if engines.is_empty() {
        return Err("manifest.engines が空です。pack が壊れている可能性があります。".to_string());
    }

    if let Some(sm) = target_sm_x10 {
        // 「sm 以下の最大 pack」を選ぶ。例: sm=89, packs=[80, 90] → 80。
        let candidate = engines
            .iter()
            .filter(|p| p.compute_capability_min <= sm)
            .max_by_key(|p| p.compute_capability_min);
        if let Some(p) = candidate {
            return Ok(p);
        }
        // ターゲット SM がどの pack にも対応しない (例: sm75 で AMPERE_PLUS のみ提供時)
        return Err(format!(
            "GPU の compute capability ({}.{}) に対応する事前ビルド engine pack がありません。\
             現状 sm{} 以上の GPU が必要です (= RTX 30 シリーズ以降)。\
             RTX 20 シリーズ以前は DirectML を引き続きご利用ください。",
            sm / 10,
            sm % 10,
            engines
                .iter()
                .map(|p| p.compute_capability_min)
                .min()
                .unwrap()
        ));
    }

    // SM 不明 → 最も低い要求を選ぶ (将来 sm75 pack を追加したら自動で fallback)
    Ok(engines
        .iter()
        .min_by_key(|p| p.compute_capability_min)
        .unwrap())
}

fn download_http(
    base_url: &str,
    follow_redirects: bool,
    asset: &AssetEntry,
    partial: &Path,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::Sender<InstallProgress>,
) -> Result<(), String> {
    // (3) HTTP DL with optional Range header (一過性エラー時はリトライ)。
    let url = format!("{}/{}", base_url, asset.name);
    let agent = http_agent(follow_redirects)?;

    // ───── HTTP リトライループ ─────
    // GitHub Releases CDN の 5xx / transport error を自動吸収するため、
    // .call() と body 読み取りの両方を 1 つの試行とし、失敗時に sleep して再試行。
    // 各 attempt の冒頭で「現在の partial size」から resume するので、
    // ネットワーク途中切断でも積算される。
    let mut last_err: Option<String> = None;
    for (attempt, &backoff_ms) in std::iter::once(&0u64)
        .chain(HTTP_RETRY_BACKOFFS_MS.iter())
        .enumerate()
    {
        // 初回 (attempt=0) は backoff=0、2 回目以降は configured backoff を sleep
        if backoff_ms > 0 {
            crate::logger::log(format!(
                "[trt-installer] {} 再試行 (attempt={}, prev error: {})",
                asset.name,
                attempt,
                last_err.as_deref().unwrap_or("?")
            ));
            // cancel チェックしながら待つ (大きな backoff の途中でユーザー解約に応えるため)
            let start = Instant::now();
            while start.elapsed() < std::time::Duration::from_millis(backoff_ms) {
                check_cancel(cancel)?;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        // partial の現状サイズを再取得 (前回試行で部分書き込みがあれば加算される)
        let resume_now = fs::metadata(partial)
            .ok()
            .map(|m| m.len())
            .unwrap_or(0)
            .min(asset.bytes);

        match try_download_one(&agent, &url, partial, asset, resume_now, cancel, tx) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(DownloadAttemptError::Certificate(msg)) => return Err(msg),
            Err(DownloadAttemptError::Permanent(msg)) => {
                return Err(format!("HTTP {}: {}", asset.name, msg));
            }
            Err(DownloadAttemptError::Retryable(msg)) => {
                last_err = Some(msg);
                // 次のループで sleep してリトライ
                continue;
            }
        }
    }
    if let Some(msg) = last_err {
        return Err(format!(
            "HTTP {} (max retries exhausted): {}",
            asset.name, msg
        ));
    }

    Ok(())
}

/// HTTP DL の 1 試行 (= リトライ単位) のエラー型。
/// `Retryable` は呼び出し側で sleep + 再試行する、`Permanent` は即時 abort。
enum DownloadAttemptError {
    /// 5xx HTTP status / transport error / 部分書き込み中の I/O エラー等。
    /// 一過性なので外側のリトライループで再試行する。
    Retryable(String),
    /// 4xx HTTP / disk full / 不正な URL 等。再試行しても同じエラーになるので即終了。
    Permanent(String),
    Certificate(String),
}

/// アセット 1 個の HTTP DL を 1 試行行う (retry なし、単発)。
///
/// `resume_from` から Range リクエストして body を `partial` ファイルに append する。
/// 成功すれば `Ok(())`、失敗時はエラーが retry 可能か判定して `DownloadAttemptError`。
/// progress イベントは tx 経由で UI に通知する。
///
/// 注意: SHA-256 検証はこの関数では行わない (= 呼び出し側 `obtain_asset` で
/// 全リトライ完了後に 1 回だけ verify する)。
fn try_download_one(
    agent: &ureq::Agent,
    url: &str,
    partial: &Path,
    asset: &AssetEntry,
    resume_from: u64,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::Sender<InstallProgress>,
) -> Result<(), DownloadAttemptError> {
    let mut req = agent.get(url);
    if resume_from > 0 {
        req = req.set("Range", &format!("bytes={}-", resume_from));
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _resp)) => {
            // 5xx は GitHub Releases CDN の一過性、4xx は permanent。
            if (500..600).contains(&code) {
                return Err(DownloadAttemptError::Retryable(format!(
                    "HTTP {} status {}",
                    asset.name, code
                )));
            }
            return Err(DownloadAttemptError::Permanent(format!(
                "HTTP {} status {}",
                asset.name, code
            )));
        }
        Err(ref error @ ureq::Error::Transport(ref t)) => {
            let failure = crate::https_client::classify(error);
            if !failure.retryable {
                return Err(DownloadAttemptError::Certificate(failure.message));
            }
            // ネットワーク到達不能、DNS 失敗、TLS handshake 失敗等。基本的に再試行可能。
            return Err(DownloadAttemptError::Retryable(format!(
                "transport error: {t}"
            )));
        }
    };

    require_success_status(resp.status()).map_err(DownloadAttemptError::Permanent)?;

    // 206 (Partial Content) でも 200 (Full) でも body をそのまま append/truncate-write。
    // 200 が返ってきたのに resume_from > 0 だと既存 partial の前半が古い内容のままなので
    // truncate して 0 から書き直す。
    let server_full_response = resp.status() == 200;
    let mut file = if resume_from > 0 && !server_full_response {
        let mut f = match fs::OpenOptions::new().write(true).open(partial) {
            Ok(f) => f,
            Err(e) => {
                return Err(DownloadAttemptError::Permanent(format!(
                    "open partial: {e}"
                )));
            }
        };
        if let Err(e) = f.seek(SeekFrom::End(0)) {
            return Err(DownloadAttemptError::Permanent(format!(
                "seek partial: {e}"
            )));
        }
        f
    } else {
        match fs::File::create(partial) {
            Ok(f) => f,
            Err(e) => {
                return Err(DownloadAttemptError::Permanent(format!(
                    "create partial: {e}"
                )));
            }
        }
    };
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; DL_CHUNK_SIZE];
    let mut bytes_done: u64 = if server_full_response { 0 } else { resume_from };
    let mut last_progress = Instant::now();
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadAttemptError::Permanent(
                "ユーザーによってキャンセルされました".to_string(),
            ));
        }
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                // ストリーム途中の I/O エラーは一過性として扱い、リトライ。
                // partial には既に書いた分が残るので、次回試行で resume_from が増える。
                return Err(DownloadAttemptError::Retryable(format!(
                    "read chunk: {e} (after {} bytes)",
                    bytes_done
                )));
            }
        };
        if n == 0 {
            break;
        }
        if let Err(e) = file.write_all(&buf[..n]) {
            // ディスクフルは Permanent、それ以外も書き込みは即時 abort して安全側
            return Err(DownloadAttemptError::Permanent(format!("write chunk: {e}")));
        }
        bytes_done += n as u64;
        if last_progress.elapsed().as_millis() >= 50 {
            let _ = tx.send(InstallProgress::FileProgress {
                name: asset.name.clone(),
                bytes_done,
                bytes_total: asset.bytes,
            });
            last_progress = Instant::now();
        }
    }
    if let Err(e) = file.flush() {
        return Err(DownloadAttemptError::Retryable(format!("flush: {e}")));
    }
    Ok(())
}

/// engine zip を開いて `tensorrt-engines/<model>/<file>` に展開する。
/// zip 内パスは `<model_name>/<file>` のフラット 2 階層を想定 (build_trt_pack.rs と整合)。
///
/// T49 (Codex P2 / 2026-05-16): 各 entry を **per-file atomic** (`.part-engine` →
/// `rename`) で書き出す。途中 cancel / disk full / 読み込みエラーで失敗した場合、
/// 既に作った `.part-engine` を全部消してから Err を返す。これで「半分展開済みの engine
/// ディレクトリが完成扱いされる」事故を防ぐ。
fn extract_engine_zip(
    zip_path: &Path,
    engine_root: &Path,
    all_standard: bool,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::Sender<InstallProgress>,
) -> Result<(), String> {
    fs::create_dir_all(&engine_root).map_err(|e| format!("create engine_root: {e}"))?;

    let mut archive = if all_standard {
        update::checked_engine_archive(zip_path)?
    } else {
        let file = fs::File::open(zip_path).map_err(|e| format!("open engine zip: {e}"))?;
        zip::ZipArchive::new(file).map_err(|e| format!("read zip: {e}"))?
    };
    let mut expected = all_standard.then(update::expected_engine_files);
    if expected
        .as_ref()
        .is_some_and(|files| files.len() != archive.len())
    {
        return Err("engine zip の 13 ファイルが揃っていません".into());
    }
    let total = archive.len();
    // T49: 中途半端な .part-engine をロールバックするための累積リスト
    let mut staged_parts: Vec<PathBuf> = Vec::new();
    let cleanup_staged = |paths: &[PathBuf]| {
        for path in paths {
            let _ = fs::remove_file(path);
        }
    };
    for i in 0..total {
        if let Err(e) = check_cancel(cancel) {
            cleanup_staged(&staged_parts);
            return Err(e);
        }
        let _ = tx.send(InstallProgress::ExtractingEngine {
            entry_index: i,
            total,
        });
        let mut entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(e) => {
                cleanup_staged(&staged_parts);
                return Err(format!("zip entry {i}: {e}"));
            }
        };
        if let Some(expected) = &mut expected {
            if entry.is_dir() || expected.remove(entry.name()).is_none() {
                cleanup_staged(&staged_parts);
                return Err("engine zip に不正または重複した名前があります".into());
            }
        }
        // zip-slip 対策: enclosed_name で `..` 含むパスを reject。
        let rel_path = match entry.enclosed_name() {
            Some(p) => p.to_owned(),
            None => {
                cleanup_staged(&staged_parts);
                return Err(format!(
                    "engine zip の entry [{}] が不正なパスです",
                    entry.name()
                ));
            }
        };
        if rel_path.as_os_str().is_empty() || entry.is_dir() {
            continue;
        }
        let dst = engine_root.join(&rel_path);
        if let Some(parent) = dst.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                cleanup_staged(&staged_parts);
                return Err(format!("mkdir engine subdir: {e}"));
            }
        }
        // T49: per-file atomic: tmp に書いてから rename
        let part = dst.with_extension(format!(
            "{}.part-engine",
            dst.extension().and_then(|s| s.to_str()).unwrap_or("engine")
        ));
        staged_parts.push(part.clone());
        let mut out = match fs::File::create(&part) {
            Ok(f) => f,
            Err(e) => {
                cleanup_staged(&staged_parts);
                return Err(format!("create engine file: {e}"));
            }
        };
        if let Err(e) = std::io::copy(&mut entry, &mut out) {
            cleanup_staged(&staged_parts);
            return Err(format!("extract {}: {e}", rel_path.display()));
        }
        if let Err(e) = out.sync_all() {
            cleanup_staged(&staged_parts);
            return Err(format!("sync engine file: {e}"));
        }
        drop(out);
        // 既存ファイルがあれば削除してから rename (Windows の `fs::rename` は既存
        // 上書きを保証しないので明示的に消す)
        if dst.exists() {
            let _ = fs::remove_file(&dst);
        }
        if let Err(e) = fs::rename(&part, &dst) {
            cleanup_staged(&staged_parts);
            return Err(format!("rename engine file: {e}"));
        }
        // rename 成功したのでこの part は staged から除外
        staged_parts.pop();
    }
    Ok(())
}

/// INSTALL_OK sentinel を atomic 書き込み (=tmp に書いて rename)。
/// 中身は manifest の versions マップ + engine_pack id を JSON で保存。
fn write_install_sentinel(
    pack_dir: &Path,
    manifest: &Manifest,
    engine_pack_id: &str,
    engine_set: Option<u32>,
) -> Result<(), String> {
    let sentinel = pack_dir.join("INSTALL_OK");
    let tmp = pack_dir.join("INSTALL_OK.tmp");
    let body = serde_json::json!({
        "version": manifest.pack_version,
        "manifest_format": manifest.manifest_format,
        "ort_gpu_version": manifest.versions.get("ort_gpu").cloned().unwrap_or_default(),
        "cuda_cudart_version": manifest.versions.get("cuda_cudart").cloned().unwrap_or_default(),
        "cuda_cublas_version": manifest.versions.get("cuda_cublas").cloned().unwrap_or_default(),
        "cudnn_version": manifest.versions.get("cudnn").cloned().unwrap_or_default(),
        "trt_version": manifest.versions.get("trt").cloned().unwrap_or_default(),
        "engine_pack_id": engine_pack_id,
        "engine_set": engine_set,
        "installed_at": utc_now_iso8601(),
    });
    let body_str =
        serde_json::to_string_pretty(&body).map_err(|e| format!("serialize INSTALL_OK: {e}"))?;
    fs::write(&tmp, body_str).map_err(|e| format!("write INSTALL_OK.tmp: {e}"))?;
    fs::rename(&tmp, &sentinel).map_err(|e| format!("rename INSTALL_OK: {e}"))?;
    Ok(())
}

/// SHA-256 を計算する。256 KiB チャンクごとに cancel チェック。
fn sha256_of_file(path: &Path, cancel: &Arc<AtomicBool>) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("open hash: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; DL_CHUNK_SIZE];
    loop {
        check_cancel(cancel)?;
        let n = file.read(&mut buf).map_err(|e| format!("read hash: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

/// SHA-256 ダイジェストを hex 小文字に。`build_trt_pack.rs` 側と同じロジック。
fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}

/// cancel フラグが立っていたらエラーで早期 return する小さなヘルパ。
fn check_cancel(cancel: &Arc<AtomicBool>) -> Result<(), String> {
    if cancel.load(Ordering::SeqCst) {
        Err(CANCEL_MESSAGE.to_string())
    } else {
        Ok(())
    }
}

/// 現在時刻を UTC ISO 8601 形式で。chrono 等の依存を避けて手書き。
/// `bin/build_trt_pack.rs` と同じロジック。
fn utc_now_iso8601() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let (year, month, day, hour, min, sec) = unix_to_ymdhms(secs);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, month, day, hour, min, sec
    )
}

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
        let dy: u64 = if is_leap(year) { 366 } else { 365 };
        if days < dy {
            break;
        }
        days -= dy;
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
    #[test]
    fn tensorrt_certificate_failure_stops_without_retry() {
        for follow_redirects in [false, true] {
            let server = crate::https_client::tests::UntrustedServer::new();
            let dir = tempfile::tempdir().unwrap();
            let partial = dir.path().join("test.partial");
            let asset = super::AssetEntry {
                name: "test.zip".into(),
                sha256: "unused".into(),
                bytes: 1,
            };
            let (tx, _rx) = std::sync::mpsc::channel();
            let error = super::download_http(
                &server.url,
                follow_redirects,
                &asset,
                &partial,
                &std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                &tx,
            )
            .unwrap_err();
            server.assert_one_attempt(&error);
            assert!(!partial.exists());
        }
    }

    use super::*;

    fn fake_engine(id: &str, sm_min: u32) -> EnginePack {
        EnginePack {
            id: id.to_string(),
            compute_capability_min: sm_min,
            human_label: format!("test pack {id}"),
            files: vec![],
            engine_set: None,
        }
    }

    #[test]
    fn pick_engine_pack_picks_highest_under_target() {
        let packs = vec![
            fake_engine("turing", 75),
            fake_engine("ampere_plus", 80),
            fake_engine("hopper", 90),
        ];
        // RTX 4090 (sm89) は ampere_plus を使う
        let p = pick_engine_pack(&packs, Some(89)).unwrap();
        assert_eq!(p.id, "ampere_plus");
        // Hopper (sm90) は hopper
        let p = pick_engine_pack(&packs, Some(90)).unwrap();
        assert_eq!(p.id, "hopper");
        // Turing (sm75) は turing
        let p = pick_engine_pack(&packs, Some(75)).unwrap();
        assert_eq!(p.id, "turing");
    }

    #[test]
    fn pick_engine_pack_rejects_unsupported_sm() {
        let packs = vec![fake_engine("ampere_plus", 80)];
        // Pascal (sm61) は Ampere pack ではカバーされない
        assert!(pick_engine_pack(&packs, Some(61)).is_err());
    }

    #[test]
    fn pick_engine_pack_fallback_when_unknown_sm() {
        let packs = vec![fake_engine("ampere_plus", 80), fake_engine("hopper", 90)];
        // SM 不明 → 最小要求 (= 最も広く動く) pack
        let p = pick_engine_pack(&packs, None).unwrap();
        assert_eq!(p.id, "ampere_plus");
    }

    #[test]
    fn pick_engine_pack_empty_errors() {
        assert!(pick_engine_pack(&[], Some(89)).is_err());
    }

    #[test]
    #[cfg(debug_assertions)]
    fn pack_base_url_uses_env_when_set() {
        // 重要: テスト同士の env var 競合を避けるため SAFETY: テストプロセスは
        // シングルスレッド前提では無いが、本テスト 1 個だけが PACK_BASE_URL_ENV を
        // 触る (= cargo test の他テストから参照されない) ので問題ない。
        // SAFETY: read/write のみで、外部に副作用なし。
        unsafe {
            std::env::set_var(PACK_BASE_URL_ENV, "http://127.0.0.1:9999/");
        }
        // 末尾の `/` は剥がされる
        assert_eq!(pack_base_url(), "http://127.0.0.1:9999");
        unsafe {
            std::env::remove_var(PACK_BASE_URL_ENV);
        }
        // 既定は GitHub Releases URL
        assert_eq!(pack_base_url(), DEFAULT_PACK_BASE_URL);
    }

    #[test]
    fn manifest_parser_accepts_real_dist_manifest() {
        // dist/trt-pack-v3/manifest.json (= 直近 build_trt_pack の出力) が
        // 本コードの `Manifest` スキーマでパースできることを保証する。
        // ファイルが無ければ skip (CI 等 build 前は無いため)。
        let path = std::path::Path::new("dist/trt-pack-v3/manifest.json");
        if !path.exists() {
            eprintln!(
                "[skip] {} not found, run build_trt_pack first",
                path.display()
            );
            return;
        }
        let body = std::fs::read_to_string(path).expect("read manifest");
        let m: Manifest = serde_json::from_str(&body).expect("parse manifest");
        assert!(m.manifest_format >= 3, "manifest_format must be >=3");
        assert_eq!(m.pack_version, tensorrt_pack::EXPECTED_TRT_PACK_VERSION);
        assert!(!m.common.is_empty(), "common DLL list must not be empty");
        assert!(!m.notices.is_empty(), "notices list must not be empty");
        assert!(!m.engines.is_empty(), "engines list must not be empty");
        // SHA-256 が hex 64 文字であることを確認
        for asset in m.common.iter().chain(m.notices.iter()) {
            assert_eq!(asset.sha256.len(), 64, "{} hash len", asset.name);
            assert!(
                asset.sha256.chars().all(|c| c.is_ascii_hexdigit()),
                "{} hash not hex",
                asset.name
            );
        }
    }

    #[test]
    fn hex_encode_basic() {
        assert_eq!(hex_encode(&[0x00, 0xff, 0xab]), "00ffab");
        assert_eq!(hex_encode(&[]), "");
    }

    #[test]
    fn validate_safe_filename_accepts_normal() {
        assert!(validate_safe_filename("cudart64_12.dll").is_ok());
        assert!(validate_safe_filename("manifest.json").is_ok());
        assert!(validate_safe_filename("engines-ampere_plus.zip").is_ok());
        assert!(validate_safe_filename("NOTICE-NVIDIA.txt").is_ok());
    }

    #[test]
    fn validate_safe_filename_rejects_path_traversal() {
        assert!(validate_safe_filename("..").is_err());
        assert!(validate_safe_filename("../foo.dll").is_err());
        assert!(validate_safe_filename("..\\foo.dll").is_err());
        assert!(validate_safe_filename("subdir/foo.dll").is_err());
        assert!(validate_safe_filename("subdir\\foo.dll").is_err());
        // Windows drive letter path
        assert!(validate_safe_filename("C:foo.dll").is_err());
        // dotfile
        assert!(validate_safe_filename(".env").is_err());
        // empty
        assert!(validate_safe_filename("").is_err());
        // contains `..` even without separator (defense in depth)
        assert!(validate_safe_filename("foo..bar.dll").is_err());
    }
}

#[cfg(test)]
mod update_tests;
