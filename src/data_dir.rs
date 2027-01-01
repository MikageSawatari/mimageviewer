//! データディレクトリの管理。
//!
//! `%APPDATA%\mimageviewer` をデフォルトとし、
//! 起動引数 `--data-dir <path>` で上書きできる。
//! 設定・キャッシュ・回転DB が全てここを参照する。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use sha2::{Digest, Sha256};

pub static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
static EXPLICIT_DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// テスト用の data_dir 上書き。`None` なら本番の OnceLock を参照する。
///
/// Phase C で `App::new_for_test()` が TempDir を割り当てるために使う。
/// プロセス全体で 1 箇所のグローバル状態 (`OnceLock` は再代入不可 + App の
/// 子スレッドが同じ dir を参照する必要があるため thread-local 化できない)
/// なので、Phase C テストは `#[serial]` 相当で同時 1 本に絞って動かす前提。
static TEST_OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// 起動引数を解析してデータディレクトリを初期化する。
/// `main()` の先頭で一度だけ呼ぶこと。
pub fn init() {
    let args: Vec<String> = std::env::args().collect();
    let explicit = resolve_explicit_data_dir(&args).unwrap_or_else(|error| {
        eprintln!("--data-dir の絶対パス解決に失敗: {error}");
        std::process::exit(1);
    });
    let dir = if let Some(path) = explicit {
        // Resolve once before any caller or worker can change its working directory.
        EXPLICIT_DATA_DIR.set(path.clone()).ok();
        path
    } else {
        default()
    };

    // portable ビルド: `--data-dir` 未指定で既定の `<exe_dir>/data` が書込不可
    // (read-only メディア / Program Files 等の保護先) の場合は、APPDATA へフォールバック
    // **せず** 明確なエラーで起動を中止する。ポータブルを選ぶユーザーは「APPDATA を触らない
    // 自己完結動作」を期待しており、黙ってフォールバックすると最も嫌われる挙動になるため。
    // `--data-dir <書込可パス>` を明示した場合は read-only メディア上でも起動できる抜け道として
    // チェックしない。詳細: docs/portable-build-plan.md §4.4。
    #[cfg(all(feature = "portable", not(test)))]
    {
        let explicit_data_dir = args.windows(2).any(|w| w[0] == "--data-dir");
        if !explicit_data_dir {
            if let Err(e) = ensure_writable(&dir) {
                portable_fatal_unwritable(&dir, &e);
                std::process::exit(1);
            }
        }
    }

    DATA_DIR.set(dir).ok();
}

/// Explicit startup override only. Default/portable workers retain their existing startup rules.
pub(crate) fn explicit_override() -> Option<&'static Path> {
    EXPLICIT_DATA_DIR.get().map(PathBuf::as_path)
}

fn resolve_explicit_data_dir(args: &[String]) -> std::io::Result<Option<PathBuf>> {
    args.windows(2)
        .find(|pair| pair[0] == "--data-dir")
        .map(|pair| std::path::absolute(&pair[1]))
        .transpose()
}

/// データディレクトリを返す。
///
/// 優先順位: `TEST_OVERRIDE` (テスト時) → `DATA_DIR` (本番 OnceLock) →
/// `default()` (%APPDATA% + mimageviewer)。
pub fn get() -> PathBuf {
    let wait = crate::perf::close_nav::Wait::for_close(
        crate::perf::close_nav::WaitSite::DataDirOverride,
        "get",
    );
    if let Ok(guard) = {
        let result = TEST_OVERRIDE.lock();
        wait.acquired();
        result
    } {
        if let Some(p) = guard.as_ref() {
            return p.clone();
        }
    }
    DATA_DIR.get().cloned().unwrap_or_else(default)
}

/// テスト用: data_dir をテンポラリディレクトリに差し替える (None で解除)。
///
/// Phase C の `App::new_for_test` から呼ぶ。`TempDir` の `close()` が先に走ると
/// テスト中の supervisor スレッドが生き残って disk を触りに行くので、呼び出し側は
/// `TempDir` を App より長生きさせること。
pub fn set_test_override(path: Option<PathBuf>) {
    if let Ok(mut guard) = TEST_OVERRIDE.lock() {
        *guard = path;
    }
}

/// data_dir override を使うテスト群全体を直列化するための共有ロック (Codex P2 v8b
/// 2026-05-14)。`set_test_override` は process-global なので、同時に使う複数の
/// テストモジュールがファイル別の Mutex を持つと cross-file race が起きる。
/// `set_test_override` を使うすべてのテストは入り口で `test_override_lock()` を
/// 取って guard を持ち続けること。poison は無視 (= panic 後も後続テストを進める)。
pub fn test_override_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    let mu = LOCK.get_or_init(|| Mutex::new(()));
    mu.lock().unwrap_or_else(|e| e.into_inner())
}

/// 軽量な data_dir override 用 RAII ガード (test only)。`settings_db` を触らない
/// テスト (e.g. `archive_cache::cache_zip_path_uses_basename`) から呼ぶ。
///
/// 既定のテスト sandbox はプロセス共通なので、テスト単位で隔離したい場合は
/// 入り口でこのガードを取って TEST_OVERRIDE を設定すること。
/// Drop で override 解除 + 一時領域削除 + lock 解放。
///
/// `settings_db` の `DataDirOverrideGuard` (= GLOBAL_DB / SAVE_SUPPRESSED もリセット)
/// と違って **TEST_OVERRIDE と lock しか触らない** ので、settings DB を使うテストには
/// 機能不足。settings DB に触るテストは `settings_db` 側のガードを使うこと。
#[cfg(test)]
pub struct TestDataDirGuard {
    _tmp: tempfile::TempDir,
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl TestDataDirGuard {
    pub fn new() -> Self {
        let lock = test_override_lock();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        set_test_override(Some(tmp.path().to_path_buf()));
        Self {
            _tmp: tmp,
            _lock: lock,
        }
    }

    #[allow(dead_code)]
    pub fn path(&self) -> &Path {
        self._tmp.path()
    }
}

#[cfg(test)]
impl Drop for TestDataDirGuard {
    fn drop(&mut self) {
        set_test_override(None);
    }
}

/// Versioned diagnostic directory shared with the editor.
pub fn logs_dir_for(data_dir: &Path) -> PathBuf {
    data_dir.join("logs").join("v2")
}

/// ログ用サブディレクトリ `<data_dir>/logs/v2` を返す。
pub fn logs_dir() -> PathBuf {
    #[cfg(all(feature = "test-script", windows))]
    if let Some(directory) = crate::log_names::directory() {
        return directory.to_owned();
    }
    logs_dir_for(&get())
}

/// 利用者のスクリプト出力 (名前を含み得るので診断ログの外に置く)。
pub(crate) fn stack_script_output_path() -> PathBuf {
    get().join("logs/script-output/stack-script.txt")
}

/// Returns the data directory when it is on a network location and has not been dismissed.
///
/// UNC detection is textual so it does not require contacting the share again. A mapped drive
/// needs the Windows volume classification, which is queried only after settings have already
/// been loaded from this directory.
pub(crate) fn pending_network_notice(dismissed_for: Option<&str>) -> Option<PathBuf> {
    let data_dir = get();
    pending_network_notice_for(&data_dir, dismissed_for)
}

fn pending_network_notice_for(path: &Path, dismissed_for: Option<&str>) -> Option<PathBuf> {
    if !is_network_path(path) || notice_dismissed_for(path, dismissed_for) {
        return None;
    }
    Some(path.to_path_buf())
}

/// Stores the spelling shown to the user; comparisons normalize Windows-equivalent spellings.
pub(crate) fn network_notice_path_value(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn notice_dismissed_for(path: &Path, dismissed_for: Option<&str>) -> bool {
    dismissed_for.is_some_and(|dismissed| {
        normalize_network_path(&path.to_string_lossy()) == normalize_network_path(dismissed)
    })
}

fn normalize_network_path(path: &str) -> String {
    let mut normalized = path.replace('/', "\\");
    if normalized
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"))
    {
        normalized.replace_range(..8, r"\\");
    }
    while normalized.len() > 3 && normalized.ends_with('\\') {
        normalized.pop();
    }
    normalized.to_lowercase()
}

fn is_network_path(path: &Path) -> bool {
    if has_unc_prefix(path) {
        return true;
    }

    #[cfg(windows)]
    {
        return mapped_drive_root(path).is_some_and(|root| windows_drive_is_remote(&root));
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Pure textual UNC check, kept platform-independent for regression coverage on CI.
fn has_unc_prefix(path: &Path) -> bool {
    let normalized = path.to_string_lossy().replace('/', "\\");
    let tail = if normalized
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"))
    {
        &normalized[8..]
    } else if normalized.starts_with(r"\\")
        && !normalized.starts_with(r"\\?\")
        && !normalized.starts_with(r"\\.\")
    {
        &normalized[2..]
    } else {
        return false;
    };

    let mut components = tail.split('\\').filter(|component| !component.is_empty());
    components.next().is_some() && components.next().is_some()
}

#[cfg(windows)]
fn mapped_drive_root(path: &Path) -> Option<String> {
    let normalized = path.to_string_lossy().replace('/', "\\");
    let drive = normalized
        .strip_prefix(r"\\?\")
        .unwrap_or(normalized.as_str());
    let bytes = drive.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return None;
    }
    Some(format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()))
}

#[cfg(windows)]
fn windows_drive_is_remote(root: &str) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::PCWSTR;

    const DRIVE_REMOTE: u32 = 4;
    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) == DRIVE_REMOTE }
}

fn default() -> PathBuf {
    // 2026-05-17 事故ガード (cfg(test)): テストで `set_test_override(Some(temp))` を
    // 呼び忘れたまま `data_dir::get()` に落ちると、本物の %APPDATA%\mimageviewer に
    // SettingsDb の open/save や `log_diag` の append が流れ込み、ユーザーの本番
    // settings.db / settings.log を汚染する経路に入る (実害: 2026-05-16 夜の
    // cargo test 中に発生)。
    //
    // 主防御は `settings_db::with_db` の data_dir 不一致検知で `SaveSuppressed` に
    // 倒すこと。default() 側はそれと別の二重防御として、**cfg(test) ではプロセス毎の
    // sandbox temp dir を返す**。これで:
    //   - 本物の %APPDATA% を絶対に触らない (= 汚染ゼロ)
    //   - panic で test を片っ端から落とさない (= log_diag のような副次的な
    //     get() 呼び出しを許容)
    //   - 乱数名で PID 再利用から隔離し、通常終了時に sandbox の削除を試みる
    //     (残存 worker / SQLite 接続による削除失敗や異常終了は許容する)
    //
    // 厳格に書き忘れを検出したい場合は、test 側で明示的に `TestDataDirGuard` または
    // `DataDirOverrideGuard` を取って override をセットすること。
    #[cfg(test)]
    {
        test_sandbox()
    }
    // portable: 既定の data_dir は exe と同じ場所の `data/` サブディレクトリ。
    // これにより `data_dir::init()` を呼ぶ前に `get()` が呼ばれても (= worker など)
    // APPDATA に逃げず、常にポータブル配下を指す。
    #[cfg(all(not(test), feature = "portable"))]
    {
        flavor_default()
    }
    #[cfg(all(not(test), not(feature = "portable")))]
    {
        flavor_default()
    }
}

// static は終了時に Drop されないため、プロセス共有の所有者を atexit で取り出す。
// thread-local の所有では、呼出スレッド終了後も使う worker を保護できない。
#[cfg(test)]
struct TestSandbox {
    // 終了中の worker にも確定済みパスを返す。削除用所有の有無とは独立。
    path: PathBuf,
    directory: Mutex<Option<tempfile::TempDir>>,
}

#[cfg(test)]
static TEST_SANDBOX: OnceLock<TestSandbox> = OnceLock::new();

#[cfg(test)]
fn test_sandbox() -> PathBuf {
    TEST_SANDBOX
        .get_or_init(|| {
            let directory = tempfile::Builder::new()
                .prefix("mimageviewer-cfg-test-sandbox-")
                .tempdir()
                .expect("create process test sandbox");
            // SAFETY: callback は引数・借用を持たず、プロセス終了まで有効。
            assert_eq!(unsafe { libc::atexit(cleanup_test_sandbox) }, 0);
            TestSandbox {
                path: directory.path().to_path_buf(),
                directory: Mutex::new(Some(directory)),
            }
        })
        .path
        .clone()
}

#[cfg(test)]
extern "C" fn cleanup_test_sandbox() {
    cleanup_test_sandbox_with(|| {});
}

#[cfg(test)]
fn cleanup_test_sandbox_with(before_drop: impl FnOnce()) {
    // 終了中に worker を待たない。取得できない場合や削除失敗は best effort で諦める。
    if let Some(sandbox) = TEST_SANDBOX.get() {
        if let Ok(mut owner) = sandbox.directory.try_lock() {
            let directory = owner.take();
            // 回帰テストはこの境界で同期する。atexit からの呼出しは何も待たない。
            before_drop();
            drop(directory);
        }
    }
}

/// 現在の build flavor が `--data-dir` 無指定時に使う data directory。
/// single-instance 名前空間は、解決済みの `get()` がこの path と異なる場合だけ分離する。
pub(crate) fn flavor_default() -> PathBuf {
    #[cfg(feature = "portable")]
    {
        crate::native_assets::bundled_root().join("data")
    }
    #[cfg(not(feature = "portable"))]
    {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(appdata).join("mimageviewer")
    }
}

/// Managed remote diagnostics use a sibling of the resolved core data directory.
///
/// Appending -remote to the data directory's final component preserves data-dir isolation while
/// keeping server-owned writes outside the core-owned data root. A filesystem root has no sibling
/// name to derive; fail explicitly instead of escaping to LOCALAPPDATA or another namespace.
pub(crate) fn remote_service_log_dir(data_dir: &Path) -> Result<PathBuf, String> {
    let directory_name = data_dir
        .file_name()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            format!(
                "リモート接続の診断ログ保存先をデータディレクトリから作成できません: {}",
                data_dir.display()
            )
        })?;
    let parent = data_dir.parent().ok_or_else(|| {
        format!(
            "リモート接続の診断ログ保存先をデータディレクトリから作成できません: {}",
            data_dir.display()
        )
    })?;
    let mut sibling_name = directory_name.to_os_string();
    sibling_name.push("-remote");
    Ok(parent.join(sibling_name))
}

/// portable: data_dir が実際に書き込み可能かを確認する。ACL を推測せず、ディレクトリ作成 +
/// プローブファイルの write/remove を実際に試す (Windows の ACL は事前予測が不確実なため)。
#[cfg(all(feature = "portable", not(test)))]
fn ensure_writable(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("ディレクトリ作成に失敗: {e}"))?;
    let probe = dir.join(".mimv_write_probe.tmp");
    std::fs::write(&probe, b"ok").map_err(|e| format!("書き込みテストに失敗: {e}"))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// portable: data_dir 書込不可時に、原因と対処を示すネイティブダイアログを出す。
/// `logger::init()` 前に呼ばれ得るので stderr 併用 (ログには頼らない)。
#[cfg(all(feature = "portable", not(test)))]
fn portable_fatal_unwritable(dir: &Path, detail: &str) {
    let msg = format!(
        "ポータブル版はこのフォルダにデータを書き込めません:\n  {}\n\n\
         書き込み可能な場所 (デスクトップ / D ドライブ / USB メモリ等) に\n\
         展開し直してから起動してください。\n\n詳細: {}",
        dir.display(),
        detail
    );
    eprintln!("{msg}");
    show_fatal_messagebox(&msg);
}

pub(crate) const FATAL_DIALOG_TITLE: &str = if cfg!(feature = "portable") {
    "mImageViewer (ポータブル版)"
} else {
    "mImageViewer"
};

#[cfg(windows)]
pub(crate) fn show_fatal_messagebox(msg: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    use windows::core::PCWSTR;

    let title: Vec<u16> = FATAL_DIALOG_TITLE.encode_utf16().chain([0]).collect();
    let body: Vec<u16> = msg.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
pub(crate) fn show_fatal_messagebox(_msg: &str) {}

/// `include_bytes!` で埋め込んだファイルを指定パスに展開する。
///
/// サイズ一致チェックで、既に同じ長さのファイルが存在すれば書き込みをスキップする
/// (例: アプリ再起動時の無駄な書き戻し抑制)。新バージョンの exe でバイトサイズが
/// 変われば自動的に更新される。書き込みが発生したら `logger::log` に記録する。
///
/// 同サイズ別内容の破損ファイルには気付けないが、これは PDFium / ONNX Runtime DLL 等
/// 公式配布ファイルを埋め込んでいる前提で許容する (Susie ワーカーのみ別途内容比較)。
pub fn extract_embedded_file(path: &Path, bytes: &[u8], label: &str) -> std::io::Result<()> {
    let expected_hash = sha256_hex(bytes);
    let hash_path = sidecar_hash_path(path);
    let needs_write = match std::fs::metadata(path) {
        Ok(meta) => {
            meta.len() != bytes.len() as u64
                || !embedded_file_hash_matches(path, &hash_path, &expected_hash)?
        }
        Err(_) => true,
    };
    if needs_write {
        write_atomic(path, bytes)?;
        write_atomic(&hash_path, expected_hash.as_bytes())?;
        crate::log!(
            "{} extracted to {} ({} bytes)",
            label,
            path.display(),
            bytes.len()
        );
    }
    Ok(())
}

fn embedded_file_hash_matches(
    path: &Path,
    hash_path: &Path,
    expected_hash: &str,
) -> std::io::Result<bool> {
    if let Ok(stored) = std::fs::read_to_string(hash_path) {
        return Ok(stored.trim().eq_ignore_ascii_case(expected_hash));
    }

    let actual_hash = sha256_file_hex(path)?;
    if actual_hash.eq_ignore_ascii_case(expected_hash) {
        write_atomic(hash_path, expected_hash.as_bytes())?;
        return Ok(true);
    }
    Ok(false)
}

/// `bytes` を `path` にアトミックに書き出す。
///
/// 旧実装は `remove_file(path)` → `rename(tmp, path)` だったが、その間 `path` の実体が
/// 物理的に存在しない race window があった (spec §11.1)。Rust の `std::fs::rename` は
/// Windows でも `MoveFileExW(MOVEFILE_REPLACE_EXISTING)` を使うので、既存ファイルへの
/// 上書きは OS レベルでアトミックに行われる。よって `remove_file` は不要。
///
/// `rename` が失敗した場合は tmp ファイルだけ掃除してエラーを返す
/// (= 元の `path` は手付かずで残る)。
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp_path = tmp_path_for(path);
    std::fs::write(&tmp_path, bytes)?;
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        // rename 失敗時は中途半端な tmp を残さない。remove 失敗は無視 (元エラーを優先)。
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

fn tmp_path_for(path: &Path) -> PathBuf {
    let mut tmp_path = path.to_path_buf();
    let mut name = tmp_path
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| std::ffi::OsString::from("unknown"));
    name.push(".tmp");
    tmp_path.set_file_name(name);
    tmp_path
}

fn sidecar_hash_path(path: &Path) -> PathBuf {
    let mut hash_path = path.to_path_buf();
    let mut name = hash_path
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| std::ffi::OsString::from("unknown"));
    name.push(".sha256");
    hash_path.set_file_name(name);
    hash_path
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_lower(&hasher.finalize())
}

fn sha256_file_hex(path: &Path) -> std::io::Result<String> {
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upscale_926_explicit_data_dir_is_absolute_without_creating_it() {
        let args = vec![
            "bench_ai".into(),
            "--data-dir".into(),
            "upscale-926-nonexistent-data".into(),
        ];
        let resolved = resolve_explicit_data_dir(&args).unwrap().unwrap();
        assert!(resolved.is_absolute());
        assert_eq!(resolved, std::env::current_dir().unwrap().join(&args[2]));
        let absolute_args = vec![
            args[0].clone(),
            args[1].clone(),
            resolved.to_string_lossy().into_owned(),
        ];
        assert_eq!(
            resolve_explicit_data_dir(&absolute_args).unwrap(),
            Some(resolved)
        );
    }

    #[test]
    fn upscale_926_absent_override_keeps_flavor_default_implicit() {
        assert_eq!(
            resolve_explicit_data_dir(&["mimageviewer".into()]).unwrap(),
            None
        );
        assert_eq!(
            resolve_explicit_data_dir(&["mimageviewer".into(), "--data-dir".into()]).unwrap(),
            None
        );
    }

    #[test]
    fn default_sandbox_remains_readable_during_and_after_cleanup() {
        const CHILD: &str = "MIV_TEST_DATA_DIR_CLEANUP_CASE";
        if let Some(case) = std::env::var_os(CHILD) {
            let path = get();
            let file_path = path.join("owned.txt");
            std::fs::write(&file_path, b"sandbox content").unwrap();
            #[cfg(windows)]
            let blocked_file = if case == "blocked" {
                use std::os::windows::fs::OpenOptionsExt;
                Some(
                    std::fs::OpenOptions::new()
                        .read(true)
                        .share_mode(0)
                        .open(&file_path)
                        .unwrap(),
                )
            } else {
                None
            };
            #[cfg(not(windows))]
            assert_eq!(case, "normal");

            let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(0);
            let (read_tx, read_rx) = std::sync::mpsc::sync_channel(0);
            let cleanup = std::thread::spawn(move || {
                cleanup_test_sandbox_with(|| {
                    entered_tx.send(()).unwrap();
                    read_rx
                        .recv_timeout(std::time::Duration::from_secs(5))
                        .unwrap();
                });
            });
            // cleanup が所有を take 済み、かつ削除用 mutex を保持した時点で読む。
            entered_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            let worker = std::thread::spawn(get);
            let during_cleanup = worker.join().unwrap();
            read_tx.send(()).unwrap();
            cleanup.join().unwrap();
            assert_eq!(during_cleanup, path);
            assert_eq!(get(), path);
            assert_eq!(std::thread::spawn(get).join().unwrap(), path);
            assert!(
                TEST_SANDBOX
                    .get()
                    .unwrap()
                    .directory
                    .lock()
                    .unwrap()
                    .is_none()
            );
            #[cfg(windows)]
            if let Some(blocked_file) = blocked_file {
                assert!(file_path.exists(), "open handle must block deletion");
                drop(blocked_file);
                // 再試行は製品の cleanup に足さず、テストが作った残存物だけを片付ける。
                std::fs::remove_dir_all(&path).unwrap();
            }
            assert!(!path.exists());
            assert_eq!(get(), path);
            cleanup_test_sandbox();
            assert_eq!(get(), path);
            return;
        }

        let cases: &[&str] = if cfg!(windows) {
            &["normal", "blocked"]
        } else {
            &["normal"]
        };
        for case in cases {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "data_dir::tests::default_sandbox_remains_readable_during_and_after_cleanup",
                    "--nocapture",
                ])
                .env(CHILD, case)
                .output()
                .unwrap();
            assert!(output.status.success(), "{case}: {output:?}");
        }
    }

    #[test]
    fn default_sandbox_is_unique_and_cleaned_at_process_exit() {
        const REPORT: &str = "MIV_TEST_DATA_DIR_SANDBOX_REPORT";
        if let Some(report) = std::env::var_os(REPORT) {
            // 最初の呼出スレッドの終了では sandbox を削除しない。
            let path = std::thread::spawn(get).join().unwrap();
            assert!(path.is_dir());
            assert!(
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("mimageviewer-cfg-test-sandbox-")
            );
            assert_eq!(default(), path);
            assert_eq!(get(), path);
            assert_eq!(std::thread::spawn(get).join().unwrap(), path);
            {
                let override_guard = TestDataDirGuard::new();
                assert_eq!(get(), override_guard.path());
                assert_ne!(get(), path);
                assert_eq!(default(), path);
            }
            assert_eq!(get(), path);
            std::fs::write(path.join("owned.txt"), b"sandbox content").unwrap();
            std::fs::write(report, path.to_str().unwrap()).unwrap();
            return;
        }

        // 製品ではなく同じ unit-test executable を通常終了させ、CRT hook まで検査する。
        let reports = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        for index in 0..2 {
            let report = reports.path().join(format!("sandbox-{index}.txt"));
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "data_dir::tests::default_sandbox_is_unique_and_cleaned_at_process_exit",
                    "--nocapture",
                ])
                .env(REPORT, &report)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            let path = PathBuf::from(std::fs::read_to_string(report).unwrap());
            assert!(!path.exists(), "sandbox survived normal exit: {path:?}");
            paths.push(path);
        }
        assert_ne!(paths[0], paths[1]);
    }

    #[test]
    fn unc_detection_accepts_standard_and_verbatim_paths() {
        assert!(has_unc_prefix(Path::new(r"\\server\share")));
        assert!(has_unc_prefix(Path::new(r"\\server\share\data")));
        assert!(has_unc_prefix(Path::new(r"\\?\UNC\server\share\data")));
        assert!(has_unc_prefix(Path::new(r"\\?\unc\server\share\data")));
        assert!(has_unc_prefix(Path::new("//server/share/data")));
    }

    #[test]
    fn unc_detection_rejects_drive_relative_and_empty_paths() {
        assert!(!has_unc_prefix(Path::new(r"Z:\data")));
        assert!(!has_unc_prefix(Path::new(r"data\cache")));
        assert!(!has_unc_prefix(Path::new("")));
        assert!(!has_unc_prefix(Path::new(r"\\server")));
        assert!(!has_unc_prefix(Path::new(r"\\?\C:\data")));
        assert!(!has_unc_prefix(Path::new(r"\\.\C:\data")));
    }

    #[cfg(windows)]
    #[test]
    fn mapped_drive_root_accepts_absolute_drive_paths_only() {
        assert_eq!(
            mapped_drive_root(Path::new(r"z:\data")),
            Some(r"Z:\".into())
        );
        assert_eq!(
            mapped_drive_root(Path::new(r"\\?\Z:\data")),
            Some(r"Z:\".into())
        );
        assert_eq!(mapped_drive_root(Path::new(r"Z:data")), None);
        assert_eq!(mapped_drive_root(Path::new(r"data\cache")), None);
        assert_eq!(mapped_drive_root(Path::new(r"\\server\share\data")), None);
    }

    #[test]
    fn network_notice_suppression_is_scoped_to_the_same_path() {
        let path = Path::new(r"\\server\share\miv-data");
        assert!(!notice_dismissed_for(path, None));
        assert!(notice_dismissed_for(
            path,
            Some(r"\\SERVER\SHARE\miv-data\")
        ));
        assert!(notice_dismissed_for(
            path,
            Some(r"\\?\UNC\server\share\miv-data")
        ));
        assert!(!notice_dismissed_for(
            path,
            Some(r"\\server\share\other-data")
        ));
    }

    #[test]
    fn pending_network_notice_tracks_none_same_and_different_paths() {
        let path = Path::new(r"\\server\share\miv-data");
        assert_eq!(
            pending_network_notice_for(path, None),
            Some(path.to_path_buf())
        );
        assert_eq!(
            pending_network_notice_for(path, Some(r"\\server\share\miv-data")),
            None
        );
        assert_eq!(
            pending_network_notice_for(path, Some(r"\\server\share\other-data")),
            Some(path.to_path_buf())
        );
    }

    fn assert_remote_log_sibling(data_dir: &str, expected: &str) {
        let data_dir = PathBuf::from(data_dir);
        let log_dir = remote_service_log_dir(&data_dir).unwrap();
        assert_eq!(log_dir, PathBuf::from(expected));
        assert!(!log_dir.starts_with(&data_dir));
    }

    #[test]
    fn remote_log_dir_is_a_sibling_for_normal_portable_and_isolated_data_dirs() {
        assert_remote_log_sibling(
            "C:/Users/Alice/AppData/Roaming/mimageviewer",
            "C:/Users/Alice/AppData/Roaming/mimageviewer-remote",
        );
        assert_remote_log_sibling(
            "D:/Apps/mimageviewer/data",
            "D:/Apps/mimageviewer/data-remote",
        );
        assert_remote_log_sibling(
            "C:/home/mimageviewer-web/target/dev-runtime/data",
            "C:/home/mimageviewer-web/target/dev-runtime/data-remote",
        );
    }

    #[test]
    fn remote_log_dir_rejects_a_root_instead_of_escaping_the_data_namespace() {
        let error = remote_service_log_dir(Path::new("/")).unwrap_err();
        assert!(error.contains("診断ログ保存先をデータディレクトリから作成できません"));
    }
}
