//! External URL validation and fire-and-forget Shell opening helpers.
//!
//! Metadata can be user-provided, so its URLs must be browser-safe HTTP(S).
//! AI app schemes are constructed only from typed, fixed destinations.
//! Shell calls run on short-lived STA workers; callers
//! never wait for Shell handlers and workers never borrow App state.

use crate::ui_dialogs::context_menu::{ClipboardImageWriteResult, EditedClipboardWriteRequest};
use std::path::PathBuf;
use std::sync::mpsc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AiAppLink {
    ClaudeNew { prompt: String },
    CodexNew { prompt: String },
    CodexSettings,
}

impl AiAppLink {
    fn url(&self) -> Result<String, String> {
        // RFC 3986 unreserved bytes only. In particular, a space is %20, never +.
        const ENCODE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
            .remove(b'-')
            .remove(b'.')
            .remove(b'_')
            .remove(b'~');
        let encode =
            |prompt: &str| percent_encoding::utf8_percent_encode(prompt, ENCODE).to_string();
        let url = match self {
            Self::ClaudeNew { prompt } => format!("claude://claude.ai/new?q={}", encode(prompt)),
            Self::CodexNew { prompt } => format!("codex://new?prompt={}", encode(prompt)),
            Self::CodexSettings => "codex://settings".into(),
        };
        if url.len() > MAX_EXTERNAL_URL_LEN {
            Err("AI app URL too long".into())
        } else {
            Ok(url)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AiWebSite {
    Google,
    ChatGpt,
    Claude,
}

impl AiWebSite {
    pub(crate) fn url(self) -> &'static str {
        match self {
            Self::Google => "https://google.com/ai",
            Self::ChatGpt => "https://chatgpt.com/",
            Self::Claude => "https://claude.ai/",
        }
    }
}

pub(crate) enum OpenTarget {
    Url(String),
    Player(PathBuf),
    Tweet(String),
    Map(String),
    AiApp(AiAppLink),
    AiWeb {
        site: AiWebSite,
        text: String,
        clipboard_seq: EditedClipboardWriteRequest,
    },
}

impl OpenTarget {
    fn kind(&self) -> &'static str {
        match self {
            Self::Url(_) => "url",
            Self::Player(_) => "player",
            Self::Tweet(_) => "tweet",
            Self::Map(_) => "map",
            Self::AiApp(_) => "ai_app",
            Self::AiWeb { .. } => "ai_web",
        }
    }

    fn normalize(self) -> Result<Self, String> {
        let normalize = |raw: String| {
            normalize_http_url(&raw).ok_or_else(|| "unsafe or unsupported URL".to_string())
        };
        Ok(match self {
            Self::Url(raw) => Self::Url(normalize(raw)?),
            Self::Tweet(raw) => Self::Tweet(normalize(raw)?),
            Self::Map(raw) => Self::Map(normalize(raw)?),
            target @ Self::AiApp(_) => {
                if let Self::AiApp(link) = &target {
                    link.url()?;
                }
                target
            }
            target @ Self::AiWeb { .. } => {
                if let Self::AiWeb { site, .. } = &target {
                    normalize(site.url().into())?;
                }
                target
            }
            target @ Self::Player(_) => target,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExternalOpenFailure {
    DetectorFolder,
    GoogleMaps,
    ClaudeApp,
    ChatGptApp,
    AiWebClipboardWritten,
    AiWebClipboardSkipped,
    AiWebClipboardFailed,
}

impl ExternalOpenFailure {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::DetectorFolder => "検出器フォルダを開けませんでした",
            Self::GoogleMaps => "Google マップを開けませんでした",
            Self::ClaudeApp => "Claude Desktop を開けませんでした",
            Self::ChatGptApp => "ChatGPT のアプリを開けませんでした",
            Self::AiWebClipboardWritten => {
                "案内の文をコピーしました。開いたページの入力欄に貼り付けて (Ctrl+V)、続けて質問を書いてください"
            }
            Self::AiWebClipboardSkipped => {
                "ほかのコピーがあったため、案内の文はクリップボードに入れていません"
            }
            Self::AiWebClipboardFailed => "案内の文をクリップボードに入れられませんでした",
        }
    }

    pub(crate) fn is_warning(self) -> bool {
        !matches!(
            self,
            Self::AiWebClipboardWritten | Self::AiWebClipboardSkipped
        )
    }
}

#[derive(Clone)]
pub(crate) struct FailureSink {
    pub(crate) tx: mpsc::Sender<ExternalOpenFailure>,
    pub(crate) ctx: egui::Context,
}

fn notify(result: ExternalOpenFailure, sink: Option<&FailureSink>) {
    if let Some(sink) = sink {
        let _ = sink.tx.send(result);
        sink.ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

fn report_failure(
    kind: &str,
    os: Option<i32>,
    failure: Option<ExternalOpenFailure>,
    sink: Option<&FailureSink>,
) {
    // Opener errors may embed the target. GPS coordinates must never enter logs.
    crate::logger::write(failure_log(kind, os));
    if let Some(failure) = failure {
        notify(failure, sink);
    }
}

fn failure_log(kind: &str, os: Option<i32>) -> mimageviewer_safe_log::SafeText {
    crate::safe_format!("external_open {kind} opened ok=false os={os:?}")
}

/// Validate on the caller, then submit once without waiting for Shell.
/// The Result only describes validation/spawn; Shell failures use the optional
/// process-wide notification sink. Order, cancellation and join are not promised.
pub(crate) fn spawn_open(
    target: OpenTarget,
    on_failure: Option<FailureSink>,
) -> Result<(), String> {
    let kind = target.kind();
    let failure = match &target {
        OpenTarget::Map(_) => Some(ExternalOpenFailure::GoogleMaps),
        OpenTarget::AiApp(AiAppLink::ClaudeNew { .. }) => Some(ExternalOpenFailure::ClaudeApp),
        OpenTarget::AiApp(_) => Some(ExternalOpenFailure::ChatGptApp),
        _ => None,
    };
    let target = target.normalize().inspect_err(|_| {
        report_failure(kind, None, failure, on_failure.as_ref());
    })?;
    let opener = WorkerOpener::for_caller();
    let clipboard = WorkerClipboard::for_caller(&target);
    #[cfg(test)]
    TEST_SPAWNS.with(|count| count.set(count.get() + 1));
    let worker_sink = on_failure.clone();
    let spawn_result = std::thread::Builder::new()
        .name(format!("external-open-{kind}"))
        .spawn(move || {
            let started = std::time::Instant::now();
            if let OpenTarget::AiWeb {
                text,
                clipboard_seq,
                ..
            } = &target
            {
                let result = clipboard.write(text, *clipboard_seq);
                let notification = match result {
                    ClipboardImageWriteResult::Written => {
                        ExternalOpenFailure::AiWebClipboardWritten
                    }
                    ClipboardImageWriteResult::Superseded
                    | ClipboardImageWriteResult::ClipboardChanged => {
                        ExternalOpenFailure::AiWebClipboardSkipped
                    }
                    ClipboardImageWriteResult::Failed(_) => {
                        crate::log!("external_open ai_web clipboard failed");
                        ExternalOpenFailure::AiWebClipboardFailed
                    }
                };
                notify(notification, worker_sink.as_ref());
            }
            let result = opener.open(&target);
            if crate::perf::is_enabled() {
                crate::perf_event!(
                    "ext",
                    "open_end",
                    seq = 0,
                    {
                        "target_kind": kind,
                        "ms": (started.elapsed().as_secs_f64() * 1000.0),
                        "ok": result.is_ok(),
                    },
                );
            }
            match result {
                Ok(()) => crate::log!("external_open {kind} opened ok=true"),
                Err((_error, os)) => {
                    report_failure(kind, os, failure, worker_sink.as_ref());
                }
            }
        });
    spawn_result.map(|_| ()).map_err(|error| {
        report_failure(kind, error.raw_os_error(), failure, on_failure.as_ref());
        format!("worker start failed: {error}")
    })
}

struct WorkerClipboard {
    #[cfg(test)]
    writer: Option<TestClipboardWriter>,
}

impl WorkerClipboard {
    fn for_caller(_target: &OpenTarget) -> Self {
        #[cfg(test)]
        let writer = TEST_CLIPBOARD.with(|slot| slot.borrow().clone());
        #[cfg(test)]
        assert!(
            !matches!(_target, OpenTarget::AiWeb { .. }) || writer.is_some(),
            "headless AI web opening requires an injected clipboard writer"
        );
        Self {
            #[cfg(test)]
            writer,
        }
    }

    fn write(self, text: &str, request: EditedClipboardWriteRequest) -> ClipboardImageWriteResult {
        #[cfg(test)]
        if let Some(writer) = self.writer {
            return writer(text, request);
        }
        crate::ui_dialogs::context_menu::write_text_clipboard_if_latest(text, request)
    }
}

#[cfg(test)]
type TestClipboardWriter = std::sync::Arc<
    dyn Fn(&str, EditedClipboardWriteRequest) -> ClipboardImageWriteResult + Send + Sync,
>;

#[cfg(test)]
thread_local! {
    static TEST_CLIPBOARD: std::cell::RefCell<Option<TestClipboardWriter>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) struct TestClipboardGuard(Option<TestClipboardWriter>);

#[cfg(test)]
impl TestClipboardGuard {
    pub(crate) fn install(
        writer: impl Fn(&str, EditedClipboardWriteRequest) -> ClipboardImageWriteResult
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(TEST_CLIPBOARD.with(|slot| slot.replace(Some(std::sync::Arc::new(writer)))))
    }
}

#[cfg(test)]
impl Drop for TestClipboardGuard {
    fn drop(&mut self) {
        TEST_CLIPBOARD.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

struct WorkerOpener {
    #[cfg(test)]
    opener: Option<TestOpener>,
}

impl WorkerOpener {
    fn for_caller() -> Self {
        Self {
            #[cfg(test)]
            opener: TEST_OPENER.with(|opener| opener.borrow().clone()),
        }
    }

    fn open(self, target: &OpenTarget) -> Result<(), (String, Option<i32>)> {
        #[cfg(windows)]
        let _com = crate::open_with::initialize_com_sta().map_err(|error| {
            (
                format!("COM initialization failed: {error}"),
                Some(error.code().0),
            )
        })?;
        #[cfg(test)]
        if let Some(opener) = self.opener {
            return opener(target).map_err(|error| (error, None));
        }
        let result = match target {
            OpenTarget::Url(url) | OpenTarget::Tweet(url) | OpenTarget::Map(url) => {
                opener::open(url)
            }
            OpenTarget::Player(path) => opener::open(path),
            OpenTarget::AiApp(link) => opener::open(link.url().map_err(|error| (error, None))?),
            OpenTarget::AiWeb { site, .. } => opener::open(site.url()),
        };
        result.map_err(|error| {
            let os = match &error {
                opener::OpenError::Io(error) | opener::OpenError::Spawn { source: error, .. } => {
                    error.raw_os_error()
                }
                opener::OpenError::ExitStatus { status, .. } => status.code(),
                _ => None,
            };
            (format!("open failed: {error}"), os)
        })
    }
}

#[cfg(test)]
type TestOpener = std::sync::Arc<dyn Fn(&OpenTarget) -> Result<(), String> + Send + Sync>;

#[cfg(test)]
thread_local! {
    static TEST_OPENER: std::cell::RefCell<Option<TestOpener>> = const { std::cell::RefCell::new(None) };
    static TEST_SPAWNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The submitting test thread owns the override; each worker captures its copy.
/// Parallel tests never replace one another's opener.
#[cfg(test)]
pub(crate) struct TestOpenerGuard(Option<TestOpener>);

#[cfg(test)]
impl TestOpenerGuard {
    pub(crate) fn install(
        opener: impl Fn(&OpenTarget) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self(TEST_OPENER.with(|slot| slot.replace(Some(std::sync::Arc::new(opener)))))
    }
}

#[cfg(test)]
impl Drop for TestOpenerGuard {
    fn drop(&mut self) {
        TEST_OPENER.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

const MAX_EXTERNAL_URL_LEN: usize = 4096;

pub(crate) fn google_maps_url(gps: crate::exif_reader::GpsCoordinates) -> String {
    // Fixed precision is locale-independent. Normalize rounded negative zero too.
    let decimal = |value: f64| {
        let text = format!("{value:.7}");
        if text == "-0.0000000" {
            "0.0000000".to_string()
        } else {
            text
        }
    };
    format!(
        "https://www.google.com/maps/search/?api=1&query={}%2C{}",
        decimal(gps.latitude),
        decimal(gps.longitude),
    )
}

pub fn normalize_http_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim_matches(|c: char| c.is_whitespace() || c == '<' || c == '>');
    if trimmed.is_empty() || trimmed.len() > MAX_EXTERNAL_URL_LEN {
        return None;
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return None;
    }
    let (scheme, rest) = trimmed.split_once(':')?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return None;
    }
    if !rest.starts_with("//") || rest.len() <= 2 {
        return None;
    }
    Some(trimmed.to_string())
}

pub fn is_http_url(raw: &str) -> bool {
    normalize_http_url(raw).is_some()
}

/// Submit a browser URL without waiting for Shell. Errors report validation or
/// worker startup only; a later Shell failure is logged on the worker.
pub fn open_url(raw: &str) -> Result<(), String> {
    spawn_open(OpenTarget::Url(raw.to_string()), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_ai_app_urls_encode_only_unreserved_bytes_and_enforce_limit() {
        let fixed = crate::app::ask_ai::APP_PROMPT;
        for prompt in [fixed, "質問: a b+c&d?#%/\"\nあ🙂-._~"] {
            for (link, prefix) in [
                (
                    AiAppLink::ClaudeNew {
                        prompt: prompt.into(),
                    },
                    "claude://claude.ai/new?q=",
                ),
                (
                    AiAppLink::CodexNew {
                        prompt: prompt.into(),
                    },
                    "codex://new?prompt=",
                ),
            ] {
                let url = link.url().unwrap();
                assert!(url.len() <= MAX_EXTERNAL_URL_LEN);
                let encoded = url.strip_prefix(prefix).unwrap();
                assert!(!encoded.contains('+'));
                assert!(!encoded.contains(' '));
                assert!(encoded.contains("%20"));
                assert_eq!(
                    percent_encoding::percent_decode_str(encoded)
                        .decode_utf8()
                        .unwrap(),
                    prompt
                );
                assert!(
                    encoded
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-._~%".contains(&byte))
                );
                assert!(!is_http_url(&url), "metadata must still reject app schemes");
            }
        }
        assert_eq!(AiAppLink::CodexSettings.url().unwrap(), "codex://settings");
        for link in [
            AiAppLink::ClaudeNew {
                prompt: "あ".repeat(4096),
            },
            AiAppLink::CodexNew {
                prompt: "a".repeat(4096),
            },
        ] {
            assert!(link.url().is_err());
        }
        assert_eq!(
            AiAppLink::CodexNew {
                prompt: "AZaz09-._~ +".into()
            }
            .url()
            .unwrap(),
            "codex://new?prompt=AZaz09-._~%20%2B"
        );
    }

    #[test]
    fn ask_ai_web_urls_and_prompts_are_fixed_and_single_line() {
        for (site, url) in [
            (AiWebSite::Google, "https://google.com/ai"),
            (AiWebSite::ChatGpt, "https://chatgpt.com/"),
            (AiWebSite::Claude, "https://claude.ai/"),
        ] {
            assert_eq!(site.url(), url);
            assert_eq!(normalize_http_url(site.url()).as_deref(), Some(url));
        }
        let web = crate::app::ask_ai::web_prompt();
        assert!(web.contains(env!("CARGO_PKG_VERSION")));
        assert!(web.contains("https://www.mikage.to/mimageviewer/manual/"));
        for prompt in [crate::app::ask_ai::APP_PROMPT, &web] {
            assert!(prompt.ends_with("質問: "));
            assert!(!prompt.contains(['\n', '\r']));
        }
    }

    #[test]
    fn ask_ai_app_failure_reports_typed_notification_without_prompt_in_log() {
        for (link, expected, message) in [
            (
                AiAppLink::ClaudeNew {
                    prompt: "private prompt".into(),
                },
                ExternalOpenFailure::ClaudeApp,
                "Claude Desktop を開けませんでした",
            ),
            (
                AiAppLink::CodexNew {
                    prompt: "private prompt".into(),
                },
                ExternalOpenFailure::ChatGptApp,
                "ChatGPT のアプリを開けませんでした",
            ),
            (
                AiAppLink::CodexSettings,
                ExternalOpenFailure::ChatGptApp,
                "ChatGPT のアプリを開けませんでした",
            ),
        ] {
            let (tx, rx) = mpsc::channel();
            let caller = std::thread::current().id();
            let _opener = TestOpenerGuard::install(move |target| {
                assert_ne!(caller, std::thread::current().id());
                assert_eq!(target.kind(), "ai_app");
                let OpenTarget::AiApp(link) = target else {
                    panic!("app link required")
                };
                Err(format!("failed {} private prompt", link.url().unwrap()))
            });
            spawn_open(
                OpenTarget::AiApp(link),
                Some(FailureSink {
                    tx,
                    ctx: egui::Context::default(),
                }),
            )
            .unwrap();
            let result = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            assert_eq!(result, expected);
            assert_eq!(result.message(), message);
            assert!(result.is_warning());
        }
        for kind in ["ai_app", "ai_web"] {
            assert_eq!(
                failure_log(kind, None).as_str(),
                format!("external_open {kind} opened ok=false os=None")
            );
        }
    }

    #[test]
    #[ignore = "isolated URL log writer"]
    fn url_privacy_child() {
        let directory = std::env::var_os("MIV_URL_PRIVACY_DIR").unwrap();
        let _lock = crate::data_dir::test_override_lock();
        crate::data_dir::set_test_override(Some(directory.clone().into()));
        let logs = crate::data_dir::logs_dir();
        let writer = crate::log_writer::test_support::writer(&logs, 256, 1024 * 1024);
        crate::log_writer::test_support::install_global(&writer);
        let _opener = TestOpenerGuard::install(|target| match target {
            OpenTarget::Url(url) => Err(format!("open failed {url}")),
            OpenTarget::Player(path) => Err(format!("open failed {}", path.display())),
            OpenTarget::AiWeb { .. } => Err("open failed".into()),
            _ => panic!("unexpected fixture target"),
        });
        let _clipboard = TestClipboardGuard::install(|text, _| {
            ClipboardImageWriteResult::Failed(text.to_owned())
        });
        let path = logs.join("mimageviewer.log");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let markers = [
            "日本語 空白🙂\u{202e}2024.jpg cafe",
            "別文字 別名🙃\u{202e}2035.jpg babe",
        ];
        assert_eq!(markers[0].len(), markers[1].len());
        for (i, marker) in markers.into_iter().enumerate() {
            // Percent-encode the fixture to pass the same HTTP validation as a real URL.
            let url = format!(
                "https://example.com/{}",
                percent_encoding::utf8_percent_encode(marker, percent_encoding::NON_ALPHANUMERIC)
            );
            open_url(&url).unwrap();
            spawn_open(OpenTarget::Player(logs.join(marker)), None).unwrap();
            spawn_open(
                OpenTarget::AiWeb {
                    site: AiWebSite::ChatGpt,
                    text: marker.to_owned(),
                    clipboard_seq: EditedClipboardWriteRequest::fixture(),
                },
                None,
            )
            .unwrap();
            loop {
                if std::fs::read_to_string(&path).is_ok_and(|text| {
                    text.lines()
                        .filter(|line| line.contains("opened ok=false"))
                        .count()
                        == (i + 1) * 3
                }) {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "external results were not written"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        assert!(writer.shutdown());
    }

    #[test]
    fn url_diagnostic_file_has_only_result_and_os_code() {
        let directory = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "external_links::tests::url_privacy_child",
                "--ignored",
            ])
            .env("MIV_URL_PRIVACY_DIR", directory.path())
            .status()
            .unwrap();
        assert!(status.success());
        let output =
            std::fs::read_to_string(directory.path().join("logs/v2/mimageviewer.log")).unwrap();
        for kind in ["url", "player", "ai_web"] {
            let message = format!("external_open {kind} opened ok=false os=None");
            assert_eq!(
                output
                    .lines()
                    .filter(|line| line.ends_with(&message))
                    .count(),
                2
            );
        }
        assert_eq!(
            output
                .lines()
                .filter(|line| line.ends_with("external_open ai_web clipboard failed"))
                .count(),
            2
        );
        for marker in [
            "日本語",
            "空白",
            "🙂",
            "\u{202e}",
            "2024.jpg",
            "cafe",
            "example.com",
            "別文字",
            "別名",
            "🙃",
            "2035.jpg",
            "babe",
        ] {
            assert!(!output.contains(marker));
        }
        let perf =
            std::fs::read_to_string(directory.path().join("logs/v2/perf_events.jsonl")).unwrap();
        let plain_perf = crate::log_privacy_tests::without_text_numbers(&perf);
        for marker in [
            "日本語",
            "空白",
            "🙂",
            "\u{202e}",
            "2024.jpg",
            "cafe",
            "example.com",
            "別文字",
            "別名",
            "🙃",
            "2035.jpg",
            "babe",
        ] {
            assert!(!plain_perf.contains(marker));
        }
        for kind in ["url", "player", "ai_web"] {
            let rows = perf
                .lines()
                .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .filter(|row| {
                    row["cat"] == "ext" && row["kind"] == "open_end" && row["target_kind"] == kind
                })
                .collect::<Vec<_>>();
            assert_eq!(rows.len(), 2);
            let payload = |mut row: serde_json::Value| {
                let fields = row.as_object_mut().unwrap();
                for key in ["t", "tid", "ms"] {
                    fields.remove(key);
                }
                row
            };
            assert_eq!(payload(rows[0].clone()), payload(rows[1].clone()));
            assert_eq!(rows[0]["ok"], false);
        }
    }

    #[test]
    fn external_open_url_returns_before_shell_and_opens_once_on_worker() {
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        };
        use std::time::Duration;

        let caller = std::thread::current().id();
        let (called_tx, called_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let calls = Arc::new(AtomicUsize::new(0));
        let worker_calls = calls.clone();
        let _opener = TestOpenerGuard::install(move |target| {
            worker_calls.fetch_add(1, Ordering::SeqCst);
            assert!(matches!(target, OpenTarget::Url(url) if url == "https://example.com/path"));
            called_tx.send(std::thread::current().id()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            Ok(())
        });

        let before = TEST_SPAWNS.with(|count| count.get());
        crate::ui_helpers::open_url(" <https://example.com/path> ");
        assert_eq!(TEST_SPAWNS.with(|count| count.get()), before + 1);
        // The worker is still inside the opener when the UI helper has returned.
        let worker = called_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_ne!(caller, worker);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        release_tx.send(()).unwrap();
    }

    #[test]
    fn external_open_invalid_urls_never_spawn() {
        let _opener = TestOpenerGuard::install(|_| panic!("invalid URL reached opener"));
        let before = TEST_SPAWNS.with(|count| count.get());
        for raw in [
            "javascript:alert(1)",
            "file:///C:/test",
            "https://",
            "https://a/\ncalc",
        ] {
            assert!(open_url(raw).is_err());
            crate::ui_helpers::open_url(raw);
            assert!(spawn_open(OpenTarget::Tweet(raw.to_owned()), None).is_err());
            assert!(spawn_open(OpenTarget::Map(raw.to_owned()), None).is_err());
        }
        assert_eq!(TEST_SPAWNS.with(|count| count.get()), before);
    }

    #[test]
    fn external_open_player_and_tweet_use_the_same_worker_boundary() {
        let caller = std::thread::current().id();
        let (called_tx, called_rx) = mpsc::channel();
        let _opener = TestOpenerGuard::install(move |target| {
            assert_ne!(caller, std::thread::current().id());
            match target {
                OpenTarget::Player(path) => assert_eq!(path, &PathBuf::from("movie & still.mp4")),
                OpenTarget::Tweet(url) => assert_eq!(url, "https://x.com/example/status/1"),
                _ => panic!("unexpected target"),
            }
            called_tx.send(target.kind()).unwrap();
            Ok(())
        });
        crate::ui_helpers::open_external_player(std::path::Path::new("movie & still.mp4"));
        spawn_open(
            OpenTarget::Tweet("https://x.com/example/status/1".into()),
            None,
        )
        .unwrap();
        let mut kinds = [
            called_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap(),
            called_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap(),
        ];
        kinds.sort_unstable();
        assert_eq!(kinds, ["player", "tweet"]);
    }

    #[test]
    fn google_maps_url_orders_and_formats_coordinates() {
        use crate::exif_reader::GpsCoordinates;
        assert_eq!(
            google_maps_url(GpsCoordinates {
                latitude: -35.123456789,
                longitude: -139.75
            }),
            "https://www.google.com/maps/search/?api=1&query=-35.1234568%2C-139.7500000"
        );
        assert_eq!(
            google_maps_url(GpsCoordinates {
                latitude: -0.000000001,
                longitude: -0.0
            }),
            "https://www.google.com/maps/search/?api=1&query=0.0000000%2C0.0000000"
        );
        assert_eq!(
            google_maps_url(GpsCoordinates {
                latitude: 90.0,
                longitude: 180.0
            }),
            "https://www.google.com/maps/search/?api=1&query=90.0000000%2C180.0000000"
        );
    }

    #[test]
    fn accepts_http_and_https_urls() {
        assert_eq!(
            normalize_http_url(" https://youtu.be/abc?x=1 ").as_deref(),
            Some("https://youtu.be/abc?x=1")
        );
        assert_eq!(
            normalize_http_url("HTTP://example.com/path").as_deref(),
            Some("HTTP://example.com/path")
        );
    }

    #[test]
    fn rejects_non_browser_or_control_urls() {
        assert!(normalize_http_url("javascript:alert(1)").is_none());
        assert!(normalize_http_url("file:///C:/Windows/win.ini").is_none());
        assert!(normalize_http_url("https://example.com/\ncalc").is_none());
        assert!(normalize_http_url("https://").is_none());
    }
}
