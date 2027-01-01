//! パフォーマンス計装用の構造化イベントログ (JSON Lines)。
//!
//! 既存の `logger.rs` (人間可読フラットテキスト) と併存する。
//! `--perf-log` 起動引数が指定された場合のみ有効化し、
//! 無効時は `is_enabled()` の Atomic 読みのみで即 return する。
//!
//! 出力先: `%APPDATA%\mimageviewer\logs\v2\perf_events.jsonl`
//! (起動時と 1 GiB を超える行の書き込み前に世代交代、現在を含め 3 世代)
//!
//! 行フォーマット:
//! ```text
//! {"t":12.345,"tid":5,"cat":"fs","kind":"paint","key":"C:\\a.jpg","seq":42,"decode_ms":15.2}
//! ```
//!
//! - `t`: 起動からの経過秒 (f64, 3 桁)
//! - `tid`: `ThreadId` から数字部分のみ
//! - `cat`: イベントカテゴリ (input / fs / thumb / pdf / ai / frame など)
//! - `kind`: begin / end / request / ready / paint / enqueue / pick / skip 等
//! - `key`: 画像・ページ識別キー (省略可)
//! - `seq`: 相関する input_seq (省略時は 0)
//! - その他: 呼び出し側が任意キーで追加できる (extras)

use mimageviewer_safe_log::{SafeFields, SafeText, legacy_value, path_key, path_value};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) mod close_nav;
pub(crate) mod memory;
pub(crate) mod stall;
#[cfg(feature = "test-script")]
mod wait_witness;

static ENABLED: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
std::thread_local! {
    static ENABLED_FOR_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Scope instrumentation to the calling test thread without changing another
/// test's logger or the worker's scheduling state.
#[cfg(test)]
pub(crate) fn with_enabled_for_test<T>(enabled: bool, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ENABLED_FOR_TEST.with(|value| value.set(self.0));
        }
    }
    let _restore = Restore(ENABLED_FOR_TEST.with(|value| value.replace(Some(enabled))));
    run()
}
static START: OnceLock<Instant> = OnceLock::new();

/// 直近何世代分の perf log を残すか。`perf_events.jsonl` (現在) +
/// `perf_events.1.jsonl` 〜 `perf_events.{N-1}.jsonl` (過去) で N ファイル。
/// 同じ動画症状を複数回試したいときに、毎回手動で退避する手間を省くため。
const MAX_GENERATIONS: usize = 3;
const LEGACY_MAX_GENERATIONS: usize = 5;
pub(crate) const MAX_LOG_BYTES: u64 = 1024 * 1024 * 1024;

/// 起動時に 1 回だけ呼ぶ。`enabled=false` なら何もしない。
///
/// `start_override` に `Some(Instant)` を渡すと、それを `t=0` の基準にする。
/// `main()` 冒頭で取得した Instant を渡すことで、perf::init よりも前に実行された
/// 初期化ステップ (data_dir / モデル展開 / Susie 展開 等) の時間も、
/// 後からイベントとして打刻できる。`None` なら `Instant::now()` を基準にする。
pub fn init(enabled: bool, start_override: Option<Instant>) {
    init_with_path(enabled, start_override, None);
}

/// `init` と同じだが、`log_path_override` が指定された場合はそのパスへ直接書く。
/// soak test では 1 動画 1 JSONL に分けるため、固定ログの rotation は行わない。
pub fn init_with_path(
    enabled: bool,
    start_override: Option<Instant>,
    log_path_override: Option<PathBuf>,
) {
    if !enabled {
        return;
    }
    let start = start_override.unwrap_or_else(Instant::now);
    START.set(start).ok();
    let rotate = log_path_override.is_none();
    let log_path =
        log_path_override.unwrap_or_else(|| crate::data_dir::logs_dir().join("perf_events.jsonl"));
    let t = START.get().unwrap().elapsed().as_secs_f64();
    let mut session = mimageviewer_safe_log::perf_fields!("pid": std::process::id());
    session.event_header(
        (t * 1000.0).round() / 1000.0,
        crate::logger::current_thread_id_num().unwrap_or(0),
        "session",
        "start",
        None,
        0,
    );
    if let Some(created) = process_start_unix_ms() {
        session.insert(
            "process_start_unix_ms",
            mimageviewer_safe_log::perf_value!(created),
        );
    }
    if let Some(anchor) = wall_clock_anchor(SystemTime::now(), START.get().unwrap().elapsed()) {
        for (k, v) in anchor {
            session.insert(k, legacy_value(&v));
        }
    }
    if crate::log_writer::configure_perf(crate::log_writer::PerfConfig {
        path: log_path.clone(),
        rotate,
        start: *START.get().unwrap(),
        session,
    }) {
        stall::init();
        ENABLED.store(true, Ordering::Release);
        #[cfg(feature = "test-script")]
        wait_witness::install();
        flush();
        memory::emit("perf_enabled", "milestone");
        memory::start_sampler();
        crate::log!("perf: JSONL log enabled at {}", log_path.display());
    }
}

fn wall_clock_anchor(wall: SystemTime, elapsed: Duration) -> Option<[(&'static str, Value); 2]> {
    let unix_ms = u64::try_from(wall.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()?;
    Some([
        ("wall_unix_ms", unix_ms.into()),
        ("wall_t", elapsed.as_secs_f64().into()),
    ])
}

#[cfg(any(windows, test))]
fn filetime_to_unix_ms(ticks: u64) -> Option<u64> {
    // FILETIME counts 100 ns since 1601-01-01; Unix time starts at 1970-01-01.
    ticks
        .checked_sub(116_444_736_000_000_000)
        .map(|v| v / 10_000)
}

#[cfg(windows)]
pub(crate) fn process_start_unix_ms() -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    unsafe {
        let mut creation: FILETIME = std::mem::zeroed();
        let mut exit = std::mem::zeroed();
        let mut kernel = std::mem::zeroed();
        let mut user = std::mem::zeroed();
        if GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        ) == 0
        {
            return None;
        }
        filetime_to_unix_ms(
            (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime),
        )
    }
}

#[cfg(not(windows))]
pub(crate) fn process_start_unix_ms() -> Option<u64> {
    None
}

/// 起動時の世代交代。旧版の `.3` / `.4` も削除する。
/// 失敗は writer の既存の書き込み失敗処理に渡す (再試行しない)。
pub(crate) fn rotate_logs(log_dir: &std::path::Path) -> std::io::Result<()> {
    for generation in MAX_GENERATIONS..LEGACY_MAX_GENERATIONS {
        crate::logger::remove_old_generation(
            &log_dir.join(format!("perf_events.{generation}.jsonl")),
        )?;
    }
    rotate_log_file(&log_dir.join("perf_events.jsonl"))
}

/// 起動時と実行中で共通の保持規則。呼び出し側の単一 writer が close 済み。
pub(crate) fn rotate_log_file(path: &std::path::Path) -> std::io::Result<()> {
    crate::logger::rotate_generations(MAX_GENERATIONS - 1, |generation| {
        if generation == 0 {
            path.to_owned()
        } else {
            path.with_extension(format!("{generation}.jsonl"))
        }
    })
}

/// ホットパスで先頭に挟むチェック関数。
#[inline]
pub fn is_enabled() -> bool {
    #[cfg(test)]
    if CAPTURED_LINES.with_borrow(|lines| lines.is_some()) {
        return true;
    }
    #[cfg(test)]
    if let Some(enabled) = ENABLED_FOR_TEST.with(|value| value.get()) {
        return enabled;
    }
    ENABLED.load(Ordering::Relaxed)
}

/// perf-log 有効時に `init` が基準として設定した `Instant` を返す。
/// 起動時間計測 (`startup.first_frame` 等) で `main()` 入口からの経過を
/// 計算するのに使う。無効時 / 未初期化時は `None`。
pub fn program_start() -> Option<Instant> {
    START.get().copied()
}

#[cfg(test)]
pub(crate) fn install_test_clock(start: Instant) {
    assert!(START.set(start).is_ok());
    stall::init();
    ENABLED.store(true, Ordering::Release);
}

/// 共通ヘルパー: `t0.elapsed()` を `ms` として perf イベントを emit する。
/// `is_enabled()` が false なら即 return。`ms` は必ず最初の extra として付く。
/// 追加の `extras` を渡したい場合はこのヘルパーではなく `event()` を直接呼ぶ。
#[inline]
#[track_caller]
pub fn emit_ms(cat: &str, kind: &str, seq: u64, t0: Instant) {
    if !is_enabled() {
        return;
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    crate::perf_event!(cat, kind, seq = seq, {"ms": ms});
}

/// 1 イベントを 1 行書き込む。`is_enabled()` が false なら即 return。
///
/// `key` と `seq` はそれぞれ省略可能 (None / 0)。
/// `extras` は serde_json 可能な任意キー/値ペア。
#[track_caller]
pub fn event(cat: &str, kind: &str, key: Option<&str>, seq: u64, extras: &[(&str, Value)]) {
    if !is_enabled() {
        return;
    }
    #[cfg(all(feature = "test-script", windows))]
    if crate::log_names::directory().is_some() {
        let fields = crate::__log_format!({
            let mut fields = SafeFields::empty();
            for (name, value) in extras {
                fields.insert(name, legacy_value(value));
            }
            fields
        });
        write(cat, kind, key.map(safe_key), seq, fields);
        return;
    }
    let mut fields = SafeFields::empty();
    for (name, value) in extras {
        fields.insert(name, legacy_value(value));
    }
    write(cat, kind, key.map(path_key), seq, fields);
}

pub fn safe_key(path: impl AsRef<std::path::Path>) -> SafeText {
    #[cfg(all(feature = "test-script", windows))]
    if crate::log_names::directory().is_some() {
        return crate::__log_format!(mimageviewer_safe_log::test_names::text(
            &path.as_ref().to_string_lossy()
        ));
    }
    path_value(path.as_ref())
}

pub fn empty_fields() -> SafeFields {
    SafeFields::empty()
}

/// ```compile_fail
/// mimageviewer::perf::write("test", "sample", None, 0, serde_json::json!({"name": "unredacted"}));
/// ```
#[track_caller]
pub fn write(cat: &str, kind: &str, key: Option<SafeText>, seq: u64, mut fields: SafeFields) {
    if !is_enabled() {
        return;
    }
    #[cfg(test)]
    if crate::log_cost_bench::discarding() {
        fields.event_header(0.0, 0, cat, kind, key, seq);
        std::hint::black_box(fields.json_line());
        return;
    }
    let publication = crate::log_writer::publication(crate::log_writer::Sink::Perf);
    #[cfg(not(test))]
    if publication.is_none() {
        return;
    }
    #[cfg(test)]
    if publication.is_none() && !CAPTURED_LINES.with_borrow(|lines| lines.is_some()) {
        return;
    }
    let t = START
        .get()
        .map_or(0.0, |start| start.elapsed().as_secs_f64());
    let tid = crate::logger::current_thread_id_num().unwrap_or(0);
    crate::__log_format!(fields.event_header(
        (t * 1000.0).round() / 1000.0,
        tid,
        cat,
        kind,
        key,
        seq
    ));
    let line = fields.json_line();
    #[cfg(test)]
    CAPTURED_LINES.with_borrow_mut(|lines| {
        if let Some(lines) = lines {
            lines.push(line.as_str().to_owned());
        }
    });
    let Some(publication) = publication else {
        return;
    };
    publication.submit(line, t, tid, std::panic::Location::caller());
    if cat == "startup" {
        memory::emit(kind, "milestone");
    }
}

#[cfg(test)]
std::thread_local! {
    static CAPTURED_LINES: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn capture_for_test<T>(run: impl FnOnce() -> T) -> (T, Vec<String>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CAPTURED_LINES.with_borrow_mut(|lines| *lines = None);
        }
    }
    CAPTURED_LINES.with_borrow_mut(|lines| {
        assert!(lines.is_none(), "nested perf capture");
        *lines = Some(Vec::new());
    });
    let _reset = Reset;
    let result = run();
    let lines = CAPTURED_LINES.with_borrow_mut(|lines| lines.take().unwrap());
    (result, lines)
}

/// Nonblocking delivery request. Completion is a separate worker-only API.
#[track_caller]
pub fn flush() {
    if is_enabled() {
        crate::log_writer::request_flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_clock_pairs_wall_time_with_nonzero_log_time() {
        let anchor = wall_clock_anchor(
            UNIX_EPOCH + Duration::from_millis(1_700_000_000_123),
            Duration::from_millis(5_250),
        )
        .unwrap();
        assert_eq!(
            anchor[0],
            ("wall_unix_ms", Value::from(1_700_000_000_123_u64))
        );
        assert_eq!(anchor[1], ("wall_t", Value::from(5.25)));
    }

    #[test]
    fn process_creation_filetime_converts_epoch_and_truncates_submilliseconds() {
        let epoch = 116_444_736_000_000_000;
        assert_eq!(filetime_to_unix_ms(epoch), Some(0));
        assert_eq!(filetime_to_unix_ms(epoch + 12_345_678), Some(1234));
        assert_eq!(filetime_to_unix_ms(epoch - 1), None);
    }

    #[test]
    #[cfg(windows)]
    fn process_creation_time_is_available_for_the_current_test_process() {
        let created = process_start_unix_ms().expect("current process creation time");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        assert!(created > 0);
        assert!(u128::from(created) <= now);
    }
}

#[cfg(test)]
mod frame_diag_scope_tests {
    use egui_wgpu::frame_diag::*;
    use std::time::Instant;

    // §1.827 instrumentation: the ROOT scope closes on every exit (Sol design review round 2 P2-5).
    #[test]
    fn unfinished_root_scope_closes_and_discards_its_paint() {
        let scope = begin_root_pass(Instant::now());
        assert!(root_pass_active());
        record_root_paint(PaintStages {
            meshes: 1,
            ..Default::default()
        });
        drop(scope); // logic-only pass or early return
        assert!(!root_pass_active());
        // Outside a scope the painter does not record, and nothing leaks into the next one.
        record_root_paint(PaintStages::default());
        let scope = begin_root_pass(Instant::now());
        scope.finish(RootPass::default());
        let pass = take_root_pass().unwrap();
        assert!(pass.paint.is_none());
        assert!(!root_pass_active());
    }
}
