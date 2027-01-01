//! Opt-in release fixtures: worker I/O and typed root-UI requests only.
//! The idle pause intentionally sends no command, log or repaint.
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rhai::{Dynamic, Engine, EvalAltResult, ImmutableString, Map};
use serde_json::{Value, json};

use super::{
    RunnerBridge, TestScriptActionSelection, TestScriptWindowIdentity, UiCommand, rhai_error,
};

mod tray_witness;

#[derive(Debug)]
pub(crate) enum Operation {
    Observe,
    Open(PathBuf),
    Text(String),
    Pin(PathBuf),
}

pub(crate) struct Observation {
    pub(crate) value: Value,
    pub(crate) catalog: Option<Arc<crate::catalog::CatalogDb>>,
    pub(crate) catalog_targets: HashMap<usize, CatalogProbeTarget>,
    pub(crate) cache: Option<Arc<RwLock<HashMap<String, crate::catalog::CacheEntry>>>>,
    pub(crate) pins: Option<Arc<crate::folder_thumb_pins::FolderThumbPinDb>>,
}

// Captured without I/O by ROOT; only the recipe worker opens a parent reader.
pub(crate) enum CatalogProbeTarget {
    Fixed,
    Parent {
        row: crate::thumb_loader::ParentRow,
        work: crate::catalog::CatalogWork,
    },
    Unsupported(&'static str),
}

pub(crate) struct Request {
    pub(crate) owner: TestScriptWindowIdentity,
    pub(crate) operation: Operation,
    pub(crate) deadline: Instant,
    pub(crate) reply: mpsc::SyncSender<Result<Observation, String>>,
}
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReleaseCheckRequest")
            .field("operation", &self.operation)
            .finish()
    }
}

#[derive(Default)]
pub(crate) struct Session {
    pub(crate) case_id: String,
    pub(crate) directory: PathBuf,
    pub(crate) fixture: PathBuf,
    pub(crate) close_mode: Option<String>,
    pub(crate) close_sequence: u64,
    pub(crate) close_proof: Value,
    pub(crate) cache_proof: Value,
    pub(crate) opens: Vec<Value>,
    pub(crate) preflight_opens: Vec<Value>,
    pub(crate) quit_after_finish: bool,
    // Diagnostic history only; the canonical ThumbnailRequests owner is never mutated.
    pub(crate) witnesses: Vec<Value>,
}

pub(crate) fn session() -> &'static Mutex<Option<Session>> {
    static SESSION: OnceLock<Mutex<Option<Session>>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(None))
}
fn requests() -> &'static Mutex<VecDeque<Request>> {
    static REQUESTS: OnceLock<Mutex<VecDeque<Request>>> = OnceLock::new();
    REQUESTS.get_or_init(|| Mutex::new(VecDeque::new()))
}
pub(crate) fn enqueue(request: Request) {
    requests().lock().unwrap().push_back(request);
}
pub(crate) fn take_request() -> Option<Request> {
    requests().lock().unwrap().pop_front()
}
struct StartupProof {
    case_id: String,
    directory: PathBuf,
    opens: Vec<Value>,
}
static STARTUP: OnceLock<StartupProof> = OnceLock::new();
pub(crate) fn is_active() -> bool {
    STARTUP.get().is_some() || session().lock().is_ok_and(|s| s.is_some())
}
pub(crate) fn take_quit_after_finish() -> bool {
    session()
        .lock()
        .ok()
        .and_then(|mut s| s.as_mut().map(|s| std::mem::take(&mut s.quit_after_finish)))
        .unwrap_or(false)
}
fn qa_perf_fields(value: &Value) -> mimageviewer_safe_log::SafeFields {
    use mimageviewer_safe_log::{SafeFields, SafeValue};

    fn scalar(value: &Value) -> Option<SafeValue> {
        match value {
            Value::Null => Some(crate::perf_value!(None::<u64>)),
            Value::Bool(value) => Some(crate::perf_value!(value)),
            Value::Number(value) => {
                if let Some(value) = value.as_u64() {
                    Some(crate::perf_value!(value))
                } else if let Some(value) = value.as_i64() {
                    Some(crate::perf_value!(value))
                } else {
                    value.as_f64().map(|value| crate::perf_value!(value))
                }
            }
            Value::String(value) => Some(crate::perf_value!(value)),
            _ => None,
        }
    }

    fn fields(value: &Value, names: &[&'static str]) -> SafeFields {
        let mut fields = SafeFields::empty();
        for &name in names {
            if let Some(value) = value.get(name).and_then(scalar) {
                fields.insert(name, value);
            }
        }
        fields
    }

    let mut proof = fields(
        value,
        &[
            "case_id",
            "pid",
            "executable",
            "data_dir",
            "seed_kind",
            "normal_producer",
            "pin_saved",
            "saved_cache",
            "folder_path",
            "key",
            "completed",
            "actual_hits",
            "granted",
            "app_pid",
            "root_hwnd",
            "runner_pid",
            "flush_complete",
            "request_id",
            "idx",
            "items_gen",
            "evaluated_display_px",
            "input_seq",
            "worker_pending",
            "image_backlog_contains_request",
            "window_visible",
            "close_sequence",
            "origin",
            "from_cache",
            "should_save",
            "force_cache",
            "pressed",
            "repeat",
            "ctrl",
            "shift",
            "alt",
            "target_viewport",
            "target_hwnd",
            "text",
            "loading_complete",
            "cache_check_unix_ms",
            "native_message",
            "included",
            "first",
            "started",
            "start_t",
            "end_t",
            "model",
            "backend",
            "pack",
        ],
    );
    if let Some(targets) = value.get("targets").and_then(Value::as_array) {
        proof.insert(
            "targets",
            SafeValue::array(targets.iter().map(|target| {
                fields(
                    target,
                    &[
                        "key",
                        "idx",
                        "items_gen",
                        "cache_base_key",
                        "catalog_absent",
                        "catalog_scope",
                        "catalog_row_key",
                        "catalog_folder_path",
                        "cache_map_absent",
                    ],
                )
                .into_safe_value()
            })),
        );
    }
    proof
}

pub(crate) fn trace(kind: &str, mut value: Value) {
    let id = session()
        .lock()
        .ok()
        .and_then(|s| s.as_ref().map(|s| s.case_id.clone()))
        .or_else(|| STARTUP.get().map(|s| s.case_id.clone()));
    if let (Some(id), Some(fields)) = (id, value.as_object_mut()) {
        fields.insert("case_id".into(), Value::String(id));
        crate::perf_event!("qa", kind, seq = 0, qa_perf_fields(&value));
        // Record after publishing: this conservative clock cannot place evidence
        // earlier than its perf event. Setup polling reads memory, never the log.
        if let Some(t) = crate::perf::program_start().map(|start| start.elapsed().as_secs_f64()) {
            value["kind"] = json!(kind);
            value["t"] = json!(t);
            if let Ok(mut state) = session().lock()
                && let Some(state) = state.as_mut()
            {
                state.witnesses.push(value);
            }
        }
    }
}
pub(crate) fn record_on_exit() {
    trace("on_exit", json!({"flush_complete":true}));
    crate::perf::flush();
}
fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[derive(Debug, serde::Serialize)]
struct RootWindowRecord {
    schema_version: u32,
    pid: u32,
    root_hwnd: u64,
    unix_ms: u64,
}

impl RootWindowRecord {
    fn new(selection: &TestScriptActionSelection, pid: u32, unix_ms: u64) -> Result<Self, String> {
        let root_hwnd = match selection {
            TestScriptActionSelection::Targeted(TestScriptWindowIdentity::Root {
                context_serial: 0,
                hwnd,
                ..
            }) if *hwnd > 0 => *hwnd,
            _ => {
                return Err(
                    "environment: root publication requires the selected Root context 0 owner with a positive HWND"
                        .into(),
                );
            }
        };
        if pid == 0 || unix_ms == 0 {
            return Err("environment: invalid root publication pid or timestamp".into());
        }
        Ok(Self {
            schema_version: 1,
            pid,
            root_hwnd,
            unix_ms,
        })
    }
}

fn publish_root(bridge: &RunnerBridge, state: &Mutex<Option<Session>>) -> Result<(), String> {
    let directory = state
        .lock()
        .map_err(|_| "environment: release session poisoned")?
        .as_ref()
        .ok_or("environment: root publication requires an active release session")?
        .directory
        .clone();
    // select_root already selected and logged this exact owner. Publication is
    // worker-only I/O: no new HWND discovery, snapshot request, focus or UI wake.
    let record = RootWindowRecord::new(&bridge.action_selection()?, std::process::id(), unix_ms())?;
    write_json(
        &directory.join("root-window.json"),
        &serde_json::to_value(record).map_err(|error| error.to_string())?,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
enum ForegroundWaitKind {
    #[serde(rename = "exact-root-foreground")]
    ExactRootForeground,
    #[serde(rename = "ctrl-g-search-focus")]
    CtrlGSearchFocus,
}

impl ForegroundWaitKind {
    fn parse(kind: &str) -> Result<Self, String> {
        match kind {
            "exact-root-foreground" => Ok(Self::ExactRootForeground),
            "ctrl-g-search-focus" => Ok(Self::CtrlGSearchFocus),
            _ => Err("unsupported foreground wait kind".into()),
        }
    }

    fn failure_message(self) -> &'static str {
        match self {
            Self::ExactRootForeground => "exact root foreground was not acquired",
            Self::CtrlGSearchFocus => "Ctrl+G search did not focus",
        }
    }
}

#[derive(Debug, serde::Serialize)]
struct ForegroundWaitFailure {
    schema_version: u32,
    pid: u32,
    root_hwnd: u64,
    wait_kind: ForegroundWaitKind,
    wait_start_unix_ms: u64,
    failure_unix_ms: u64,
}

impl ForegroundWaitFailure {
    fn new(
        pid: u32,
        root_hwnd: u64,
        kind: &str,
        wait_start_unix_ms: rhai::INT,
        failure_unix_ms: u64,
    ) -> Result<Self, String> {
        let wait_kind = ForegroundWaitKind::parse(kind)?;
        let wait_start_unix_ms = u64::try_from(wait_start_unix_ms)
            .map_err(|_| "invalid foreground wait start timestamp".to_string())?;
        if pid == 0
            || root_hwnd == 0
            || wait_start_unix_ms == 0
            || failure_unix_ms < wait_start_unix_ms
        {
            return Err("invalid foreground wait identity or timestamp interval".into());
        }
        Ok(Self {
            schema_version: 1,
            pid,
            root_hwnd,
            wait_kind,
            wait_start_unix_ms,
            failure_unix_ms,
        })
    }
}

fn fail_foreground_wait(directory: &Path, failure: &ForegroundWaitFailure) -> Result<(), String> {
    write_json(
        &directory.join("foreground-wait-failure.json"),
        &serde_json::to_value(failure).map_err(|error| error.to_string())?,
    )?;
    // Evidence refines the external runner's classification, never the script outcome.
    Err(failure.wait_kind.failure_message().into())
}

fn foreground_wait_failure(
    bridge: &RunnerBridge,
    kind: &str,
    wait_start_unix_ms: rhai::INT,
) -> Result<(), String> {
    // Capture the failure boundary before reading cached identity or writing evidence.
    // A failed wait must not issue Observe, request focus, or wait on a UI writer.
    let failure_unix_ms = unix_ms();
    let root_hwnd = bridge
        .snapshot
        .try_read()
        .map_err(|_| "foreground wait cached root snapshot unavailable".to_string())?
        .windows
        .iter()
        .find_map(|window| match window.identity.as_ref() {
            Some(TestScriptWindowIdentity::Root { hwnd, .. }) if window.role == "root" => {
                Some(*hwnd)
            }
            _ => None,
        })
        .ok_or("foreground wait cached root identity unavailable")?;
    let failure = ForegroundWaitFailure::new(
        std::process::id(),
        root_hwnd,
        kind,
        wait_start_unix_ms,
        failure_unix_ms,
    )?;
    let directory = session()
        .try_lock()
        .map_err(|_| "foreground wait release session unavailable".to_string())?
        .as_ref()
        .ok_or("foreground wait requires an active release session")?
        .directory
        .clone();
    fail_foreground_wait(&directory, &failure)
}

// Every ancestor is checked: canonicalize alone would hide a junction escape.
fn plain_path(path: &Path) -> Result<PathBuf, String> {
    for ancestor in path.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor)
            .map_err(|e| format!("environment: missing path {}: {e}", ancestor.display()))?;
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(format!(
                "environment: reparse path refused: {}",
                ancestor.display()
            ));
        }
    }
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    let s = canonical.to_string_lossy();
    Ok(if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        canonical
    })
}
const DISPOSABLE_SMOKE_MARKER: &str = "mimageviewer-disposable-smoke-v1;test-script=true";

fn validate_portable_data_layout<'a>(exe: &'a Path, data: &Path) -> Result<&'a Path, String> {
    let sandbox = exe
        .parent()
        .ok_or("environment: missing executable parent")?;
    if exe.file_name().and_then(|s| s.to_str()) != Some("mimageviewer.exe")
        || sandbox.file_name().and_then(|s| s.to_str()) != Some("portable-smoke")
        || sandbox
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            != Some("target")
        || data != sandbox.join("data")
    {
        return Err(
            "environment: release checks require the exact portable-smoke core/data layout".into(),
        );
    }
    Ok(sandbox)
}
#[cfg(feature = "test-script")]
pub(crate) fn validate_log_names_data(exe: &Path, data: &Path) -> Result<(), String> {
    let exe = plain_path(exe)?;
    let data = plain_path(data)?;
    let sandbox = validate_portable_data_layout(&exe, &data)?;
    let marker = plain_path(&data.join(".disposable-smoke-data"))?;
    if !plain_path(&sandbox.join(".test-script-build.json"))?.is_file() {
        return Err("environment: diagnostic build marker missing".into());
    }
    if std::fs::read_to_string(marker)
        .map_err(|error| error.to_string())?
        .trim()
        != DISPOSABLE_SMOKE_MARKER
    {
        return Err("environment: disposable smoke marker missing".into());
    }
    Ok(())
}
fn validate_layout(exe: &Path, data: &Path, directory: &Path) -> Result<PathBuf, String> {
    let sandbox = validate_portable_data_layout(exe, data)?;
    let target = sandbox.parent().unwrap();
    super::evidence_path::release_fixture(target, directory)
        .map_err(|error| format!("environment: {error}"))
}
fn isolated_context(directory: &Path) -> Result<(PathBuf, PathBuf, PathBuf, PathBuf), String> {
    let exe = plain_path(&std::env::current_exe().map_err(|e| e.to_string())?)?;
    let data = plain_path(&crate::data_dir::get())?;
    let directory =
        super::evidence_path::validate_directory(Path::new(env!("CARGO_MANIFEST_DIR")), directory)?;
    let directory = plain_path(&directory)?;
    let fixture = validate_layout(&exe, &data, &directory)?;
    let fixture = plain_path(&fixture)?;
    let explicit = std::env::args()
        .collect::<Vec<_>>()
        .windows(2)
        .any(|a| a[0] == "--data-dir" && plain_path(Path::new(&a[1])).ok().as_ref() == Some(&data));
    let marker =
        std::fs::read_to_string(data.join(".disposable-smoke-data")).map_err(|e| e.to_string())?;
    if !explicit
        || marker.trim() != DISPOSABLE_SMOKE_MARKER
        || !exe
            .parent()
            .unwrap()
            .join(".test-script-build.json")
            .is_file()
        || !fixture.join("fixture-manifest.json").is_file()
    {
        return Err(
            "environment: explicit isolated data/diagnostic marker/fixture manifest missing".into(),
        );
    }
    Ok((exe, data, directory, fixture))
}

// Before App construction: validate only immutable stopped-profile evidence.
// No catalog access, UI request or lifecycle state change occurs here.
pub(crate) fn arm_startup(directory: &Path) -> Result<(), String> {
    if !directory.join("pre-launch-cache.json").exists() {
        return Ok(());
    }
    let (_, data, directory, fixture) = isolated_context(directory)?;
    let proof_path = plain_path(&directory.join("pre-launch-cache.json"))?;
    let proof: Value =
        serde_json::from_slice(&std::fs::read(proof_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let case_id = proof["case_id"]
        .as_str()
        .ok_or("environment: prelaunch case ID missing")?
        .to_owned();
    if proof["schema_version"] != 1
        || proof["stopped"] != true
        || plain_path(Path::new(proof["data_dir"].as_str().unwrap_or("")))? != data
        || plain_path(Path::new(proof["fixture_manifest"].as_str().unwrap_or("")))?
            != fixture.join("fixture-manifest.json")
    {
        return Err("environment: stopped cache proof context mismatch".into());
    }
    let opens = proof["opens"]
        .as_array()
        .ok_or("environment: stopped cache proof missing")?
        .clone();
    for entry in &opens {
        let folder = plain_path(Path::new(entry["folder_path"].as_str().unwrap_or("")))?;
        if !folder.starts_with(&fixture)
            || folder == fixture
            || !entry["pre_open_absent"].is_boolean()
            || !entry["catalog_keys"].is_array()
        {
            return Err("environment: invalid stopped cache proof target".into());
        }
    }
    STARTUP
        .set(StartupProof {
            case_id,
            directory,
            opens,
        })
        .map_err(|_| "environment: startup proof already armed".into())
}
fn begin(case_id: String, directory: PathBuf) -> Result<(), String> {
    let (exe, data, directory, fixture) = isolated_context(&directory)?;
    let startup = STARTUP
        .get()
        .ok_or("environment: stopped prelaunch cache proof missing")?;
    if startup.case_id != case_id || startup.directory != directory {
        return Err("environment: startup case context mismatch".into());
    }
    let mut state = session()
        .lock()
        .map_err(|_| "environment: release session poisoned")?;
    if state.is_some() {
        return Err("environment: release check already started".into());
    }
    *state = Some(Session {
        case_id,
        directory,
        fixture,
        preflight_opens: startup.opens.clone(),
        ..Default::default()
    });
    drop(state);
    trace(
        "begin",
        json!({"pid":std::process::id(),"executable":exe,"data_dir":data}),
    );
    Ok(())
}

fn fixture_path(path: &str) -> Result<PathBuf, String> {
    let path = plain_path(Path::new(path))?;
    let guard = session().lock().unwrap();
    let fixture = &guard
        .as_ref()
        .ok_or("environment: begin release checks first")?
        .fixture;
    if !path.starts_with(fixture) || path == *fixture {
        return Err("environment: refusing path outside generated fixture".into());
    }
    Ok(path)
}
fn output_path(path: &str) -> Result<PathBuf, String> {
    let path = plain_path(Path::new(path))?;
    if session()
        .lock()
        .unwrap()
        .as_ref()
        .is_none_or(|s| s.directory != path)
    {
        return Err("environment: refusing another case output directory".into());
    }
    Ok(path)
}
fn request(bridge: &RunnerBridge, operation: Operation) -> Result<Observation, String> {
    if !is_active() {
        return Err("environment: begin release checks first".into());
    }
    let owner = match bridge.action_selection()? {
        TestScriptActionSelection::Targeted(owner @ TestScriptWindowIdentity::Root { .. }) => owner,
        _ => return Err("environment: release checks require the selected Root owner".into()),
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    bridge.validate_selected_owner_fresh(&owner, deadline)?;
    let (reply, rx) = mpsc::sync_channel(1);
    bridge.send(UiCommand::ReleaseCheck(Request {
        owner,
        operation,
        deadline,
        reply,
    }))?;
    loop {
        bridge.interrupt.check()?;
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(result) => {
                if let Ok(o) = &result {
                    remember_open_targets(&o.value);
                }
                return result;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("environment: release UI request disconnected".into());
            }
            Err(_) if Instant::now() >= deadline => {
                return Err("environment: release UI request timeout".into());
            }
            Err(_) => (),
        }
    }
}
fn remember_open_targets(observation: &Value) {
    if observation["search_active"] == true {
        return;
    }
    let mut guard = session().lock().unwrap();
    if let Some(s) = guard.as_mut() {
        if s.opens
            .last()
            .is_none_or(|o| o["folder_path"] != observation["current_folder_path"])
        {
            if let Some(proof) = s
                .preflight_opens
                .iter()
                .find(|p| p["folder_path"] == observation["current_folder_path"])
                .cloned()
            {
                s.opens.push(proof);
            }
        }
        if let Some(open) = s.opens.last_mut() {
            if open["folder_path"] == observation["current_folder_path"]
                && observation["loading_complete"] == true
                && open.get("target_keys").is_none()
            {
                open["target_keys"] = json!(
                    observation["targets"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|t| t["key"].clone())
                        .collect::<Vec<_>>()
                );
                open["items_gen"] = observation["items_generation"].clone();
            }
        }
    }
}
fn catalog_preflight(path: &Path) -> Result<Value, String> {
    let catalog = crate::catalog::CatalogDb::open_existing_read_only(
        &crate::catalog::default_cache_dir(),
        path,
    )
    .map_err(|e| e.to_string())?;
    let keys = match catalog {
        Some(c) => c
            .load_all()
            .map_err(|e| e.to_string())?
            .into_keys()
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    Ok(json!({"folder_path":path,"pre_open_absent":keys.is_empty(),"catalog_keys":keys}))
}
fn open(bridge: &RunnerBridge, path: &str) -> Result<(), String> {
    let path = fixture_path(path)?;
    let proof = catalog_preflight(&path)?;
    session()
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .opens
        .push(proof);
    request(bridge, Operation::Open(path))?;
    Ok(())
}
fn cache_probe(observation: &Observation) -> Result<Value, String> {
    let cache_keys = observation
        .cache
        .as_ref()
        .ok_or("environment: cache map unavailable")?
        .read()
        .map_err(|_| "environment: cache map poisoned")?
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let mut targets = observation.value["targets"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for target in &mut targets {
        let base = target["cache_base_key"]
            .as_str()
            .ok_or("environment: missing cache key")?;
        let base = base.to_owned();
        let idx = target["idx"]
            .as_u64()
            .and_then(|idx| usize::try_from(idx).ok())
            .ok_or("environment: missing cache target index")?;
        let catalog_target = observation
            .catalog_targets
            .get(&idx)
            .ok_or("environment: missing catalog target")?;
        let (present, scope, row_key, folder) = match catalog_target {
            CatalogProbeTarget::Fixed => {
                let catalog = observation
                    .catalog
                    .as_ref()
                    .ok_or("environment: catalog unavailable")?;
                (
                    catalog
                        .load_latest_with_prefix(&base)
                        .map_err(|e| e.to_string())?
                        .is_some(),
                    "fixed",
                    base.as_str(),
                    None,
                )
            }
            CatalogProbeTarget::Parent { row, work } => {
                let catalog = work
                    .open_existing_collection_parent(&row.folder)
                    .map_err(|e| e.to_string())?;
                let present = catalog
                    .as_ref()
                    .map(|db| db.load_latest_with_prefix(&row.row_key))
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .flatten()
                    .is_some();
                (
                    present,
                    "parent",
                    row.row_key.as_str(),
                    Some(row.folder.as_path()),
                )
            }
            CatalogProbeTarget::Unsupported(reason) => {
                return Err(format!(
                    "environment: unsupported release cache witness: {reason}"
                ));
            }
        };
        target["catalog_absent"] = json!(!present);
        target["catalog_scope"] = json!(scope);
        target["catalog_row_key"] = json!(row_key);
        target["catalog_folder_path"] = json!(folder);
        target["cache_map_absent"] = json!(!cache_keys.iter().any(|key| key.starts_with(&base)));
    }
    Ok(
        json!({"targets":targets,"folder_path":observation.value["current_folder_path"],
        "items_gen":observation.value["items_generation"],"cache_check_unix_ms":unix_ms()}),
    )
}
fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let temporary = path.with_extension("json.tmp");
    std::fs::write(
        &temporary,
        serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    // One producer, fresh case paths. Readers see the complete protocol message.
    std::fs::rename(temporary, path).map_err(|e| e.to_string())
}
pub(super) fn to_dynamic(value: &Value) -> Dynamic {
    match value {
        Value::Null => Dynamic::UNIT,
        Value::Bool(v) => Dynamic::from(*v),
        Value::Number(v) => v
            .as_i64()
            .map(Dynamic::from)
            .unwrap_or_else(|| Dynamic::from(v.as_f64().unwrap())),
        Value::String(v) => Dynamic::from(v.clone()),
        Value::Array(v) => Dynamic::from(v.iter().map(to_dynamic).collect::<rhai::Array>()),
        Value::Object(v) => Dynamic::from(
            v.iter()
                .map(|(k, v)| (k.clone().into(), to_dynamic(v)))
                .collect::<Map>(),
        ),
    }
}
fn from_dynamic(value: Dynamic) -> Result<Value, String> {
    if value.is_unit() {
        Ok(Value::Null)
    } else if value.is::<bool>() {
        Ok(json!(value.cast::<bool>()))
    } else if value.is::<rhai::INT>() {
        Ok(json!(value.cast::<rhai::INT>()))
    } else if value.is::<rhai::FLOAT>() {
        Ok(json!(value.cast::<rhai::FLOAT>()))
    } else if value.is::<ImmutableString>() {
        Ok(json!(value.cast::<ImmutableString>().as_str()))
    } else if value.is::<rhai::Array>() {
        value
            .cast::<rhai::Array>()
            .into_iter()
            .map(from_dynamic)
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array)
    } else if value.is::<Map>() {
        value
            .cast::<Map>()
            .into_iter()
            .map(|(k, v)| Ok((k.to_string(), from_dynamic(v)?)))
            .collect::<Result<serde_json::Map<_, _>, String>>()
            .map(Value::Object)
    } else {
        Err("environment: unsupported script evidence type".into())
    }
}
fn evidence(bridge: &RunnerBridge, directory: &str, script: Map) -> Result<(), String> {
    let directory = output_path(directory)?;
    let observation = request(bridge, Operation::Observe)?;
    let mut value = from_dynamic(Dynamic::from(script))?;
    {
        let guard = session().lock().unwrap();
        let state = guard.as_ref().unwrap();
        value["case_id"] = json!(state.case_id);
        value["pid"] = json!(std::process::id());
        value["observation"] = observation.value.clone();
        value["requested_px"] = observation.value["requested_px"].clone();
        value["close"] = state.close_proof.clone();
        value["cache"] = json!({"mode":if state.case_id=="perf-uncached" {"uncached"} else {"cached"},"opens":state.opens});
        if state.case_id == "video-pin-background" {
            value["target_key"] = observation.value["targets"]
                .as_array()
                .and_then(|t| t.first())
                .map(|t| t["key"].clone())
                .unwrap_or(Value::Null);
        }
    }
    write_json(&directory.join("case-evidence.json"), &value)
}
fn search_seed_evidence(observation: &Value) -> Option<Value> {
    (observation["search_results_settled"] == true && observation["search_searching"] == false)
        .then(|| {
            json!({"seed_kind":"search","normal_producer":true,"completed":true,
            "actual_hits":observation["search_hits"]})
        })
}

pub(super) fn register(engine: &mut Engine, bridge: RunnerBridge) {
    engine.register_fn("release_check_foreground_wait_start", || -> rhai::INT {
        unix_ms() as rhai::INT
    });
    let b = bridge.clone();
    engine.register_fn(
        "release_check_foreground_wait_failure",
        move |kind: ImmutableString, start: rhai::INT| -> Result<(), Box<EvalAltResult>> {
            foreground_wait_failure(&b, kind.as_str(), start).map_err(rhai_error)
        },
    );
    engine.register_fn(
        "release_check_begin",
        |id: ImmutableString, dir: ImmutableString| -> Result<(), Box<EvalAltResult>> {
            begin(id.to_string(), PathBuf::from(dir.as_str())).map_err(rhai_error)
        },
    );
    let b = bridge.clone();
    engine.register_fn(
        "release_check_publish_root",
        move || -> Result<(), Box<EvalAltResult>> {
            publish_root(&b, session()).map_err(rhai_error)
        },
    );
    let b = bridge.clone();
    engine.register_fn(
        "release_check_observe",
        move || -> Result<Dynamic, Box<EvalAltResult>> {
            request(&b, Operation::Observe)
                .map(|o| to_dynamic(&o.value))
                .map_err(rhai_error)
        },
    );
    let b = bridge.clone();
    engine.register_fn(
        "release_check_open",
        move |path: ImmutableString| -> Result<(), Box<EvalAltResult>> {
            open(&b, path.as_str()).map_err(rhai_error)
        },
    );
    let b = bridge.clone();
    engine.register_fn(
        "release_check_text",
        move |text: ImmutableString| -> Result<(), Box<EvalAltResult>> {
            request(&b, Operation::Text(text.to_string()))
                .map(|_| ())
                .map_err(rhai_error)
        },
    );
    let b = bridge.clone();
    engine.register_fn("release_check_pin", move |path: ImmutableString| -> Result<(),Box<EvalAltResult>> {
        let path = fixture_path(path.as_str()).map_err(rhai_error)?;
        // Normal capture/encode/DB producers run on this worker, never the UI thread.
        let frame = crate::video::screenshot::capture_frame(&path,0.5,crate::rotation_db::Rotation::None).map_err(|e|rhai_error(e.to_string()))?;
        let webp = webp::Encoder::from_rgba(&frame.rgba,frame.width,frame.height).encode(75.0);
        let db = crate::video_pins::VideoPinDb::open().map_err(|e|rhai_error(e.to_string()))?;
        db.set_pin(&path,0.5,&webp).map_err(|e|rhai_error(e.to_string()))?;
        if db.lookup(&path).is_none_or(|p|p.thumb_webp.is_empty()) { return Err(rhai_error("environment: video pin not persisted")); }
        let pinned=request(&b,Operation::Pin(path.clone())).map_err(rhai_error)?;
        let source=pinned.pins.as_ref().and_then(|db|db.lookup(path.parent().unwrap())).ok_or_else(||rhai_error("environment: normal folder video pin was not persisted"))?;
        if source.db_kind()!="video" || source.rel()!=path.file_name().unwrap().to_string_lossy() {return Err(rhai_error("environment: unexpected folder pin source"));}
        trace("seed",json!({"seed_kind":"video-pin","normal_producer":true,"pin_saved":true,"key":path.to_string_lossy()}));
        Ok(())
    });
    let b = bridge.clone();
    engine.register_fn("release_check_seed", move |kind: ImmutableString| -> Result<(),Box<EvalAltResult>> {
        let o = request(&b,Operation::Observe).map_err(rhai_error)?;
        if o.value["index_settled"] != true || o.value["interaction_ready"] != true || (kind.as_str()=="cache" && o.value["loading_complete"] != true) { return Err(rhai_error("environment: seed not settled")); }
        match kind.as_str() {
            "cache" => {
                let proof = cache_probe(&o).map_err(rhai_error)?;
                let targets=proof["targets"].as_array().unwrap();
                if targets.is_empty() || targets.iter().any(|t|t["catalog_absent"] != false) { return Err(rhai_error("environment: normal cache seed missing kept target")); }
                trace("seed",json!({"seed_kind":"cache","normal_producer":true,"saved_cache":true,"folder_path":o.value["current_folder_path"],"targets":targets,"key":targets[0]["key"]}));
            }
            "search" => {
                let evidence = search_seed_evidence(&o.value)
                    .ok_or_else(|| rhai_error("environment: unknown or unprepared seed"))?;
                trace("seed", evidence);
            }
            _ => return Err(rhai_error("environment: unknown or unprepared seed")),
        }
        Ok(())
    });
    let b = bridge.clone();
    engine.register_fn(
        "release_check_close",
        move |mode: ImmutableString| -> Result<(), Box<EvalAltResult>> {
            if !matches!(mode.as_str(), "while-loading" | "after-loading") {
                return Err(rhai_error("environment: invalid tray close mode"));
            }
            let deadline = Instant::now() + Duration::from_secs(20);
            let o = loop {
                let o = request(&b, Operation::Observe).map_err(rhai_error)?;
                if tray_witness::close_ready(&o.value, mode.as_str()) {
                    break o;
                }
                if mode.as_str() == "while-loading"
                    && o.value["interaction_ready"] == true
                    && o.value["loading_complete"] == true
                {
                    return Err(rhai_error(
                        "environment: tray finished before loading close",
                    ));
                }
                if Instant::now() >= deadline {
                    return Err(rhai_error(
                        "environment: tray keep set did not become ready",
                    ));
                }
                b.interrupt
                    .wait(Duration::from_millis(10))
                    .map_err(rhai_error)?;
            };
            let proof = cache_probe(&o).map_err(rhai_error)?;
            if o.value["cache_policy_off"] != true
                || proof["targets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["catalog_absent"] != true || t["cache_map_absent"] != true)
            {
                return Err(rhai_error(
                    "environment: tray cache-save suppression/absence not established",
                ));
            }
            {
                let mut s = session().lock().unwrap();
                let s = s.as_mut().unwrap();
                s.close_mode = Some(mode.to_string());
                s.cache_proof = proof;
            }
            let owner = match b.action_selection().map_err(rhai_error)? {
                TestScriptActionSelection::Targeted(
                    owner @ TestScriptWindowIdentity::Root { .. },
                ) => owner,
                _ => return Err(rhai_error("environment: Root selection lost before close")),
            };
            b.validate_selected_owner_fresh(&owner, deadline)
                .map_err(rhai_error)?;
            let hwnd = o.value["root_hwnd"]
                .as_u64()
                .ok_or_else(|| rhai_error("environment: missing root HWND"))?;
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW};
            b.validate_selected_owner_cached(&owner, deadline)
                .map_err(rhai_error)?;
            let mut native_pid = 0;
            unsafe {
                GetWindowThreadProcessId(HWND(hwnd as usize as *mut _), Some(&mut native_pid));
            }
            if hwnd != owner.hwnd() || native_pid != std::process::id() {
                return Err(rhai_error("environment: close HWND/PID owner changed"));
            }
            unsafe {
                PostMessageW(
                    Some(HWND(hwnd as usize as *mut _)),
                    0x0010,
                    WPARAM(0),
                    LPARAM(0),
                )
            }
            .map_err(|e| rhai_error(e.to_string()))?;
            Ok(())
        },
    );
    let b = bridge.clone();
    engine.register_fn("release_check_pause", move |dir: ImmutableString, seconds: rhai::INT, runner_pid: rhai::INT| -> Result<(),Box<EvalAltResult>> {
        let directory=output_path(dir.as_str()).map_err(rhai_error)?;
        if !(30..=60).contains(&seconds) { return Err(rhai_error("environment: release idle pause must be 30..60 seconds")); }
        // Active preparation may wake ROOT to drain real worker messages. It
        // ends BEFORE ready.json and the following no-command idle interval.
        let o=wait_idle_ready(&b).map_err(rhai_error)?;
        let case_id=session().lock().unwrap().as_ref().ok_or_else(||rhai_error("environment: release session lost"))?.case_id.clone();
        let grant=if matches!(case_id.as_str(), "static-background" | "video-pin-background") {
            use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow,GetForegroundWindow,GetWindowThreadProcessId};
            let runner_pid=u32::try_from(runner_pid).map_err(|_|rhai_error("environment: invalid runner PID"))?;
            let root=o.value["root_hwnd"].as_u64().unwrap_or(0);
            let foreground=unsafe {GetForegroundWindow()};
            let mut foreground_pid=0;
            unsafe {GetWindowThreadProcessId(foreground,Some(&mut foreground_pid))};
            validate_foreground_grant(&case_id,root,foreground.0 as usize as u64,foreground_pid,std::process::id(),runner_pid).map_err(rhai_error)?;
            // This runs on the Rhai worker, before ready/sleep. Only the exact
            // runner PID supplied by the generated recipe receives permission;
            // no global grant, input attachment or measured-interval wake.
            unsafe {AllowSetForegroundWindow(runner_pid)}.map_err(|e|rhai_error(format!("environment: runner foreground grant failed: {e}")))?;
            let proof=json!({"granted":true,"app_pid":std::process::id(),"root_hwnd":root,"runner_pid":runner_pid});
            trace("foreground_grant",proof.clone());
            proof
        } else {Value::Null};
        let start=unix_ms();
        let target=o.value["targets"].as_array().and_then(|t|t.first()).map(|t|t["key"].clone()).unwrap_or(Value::Null);
        write_json(&directory.join("ready.json"),&json!({"pid":std::process::id(),"root_hwnd":o.value["root_hwnd"],"target_key":target,"sleep_start_unix_ms":start,"sleep_duration_seconds":seconds,"background_foreground_grant":grant,"index_scan_wait":if o.value["index_settled"]==true {"settled"} else {"pending"}})).map_err(rhai_error)?;
        b.interrupt.wait(Duration::from_secs(seconds as u64)).map_err(rhai_error)?;
        write_json(&directory.join("completion.json"),&json!({"pid":std::process::id(),"sleep_start_unix_ms":start,"sleep_end_unix_ms":unix_ms()})).map_err(rhai_error)?;
        let deadline=Instant::now()+Duration::from_secs(30);
        while !directory.join("sampler-finished.json").is_file() {
            if Instant::now()>=deadline { return Err(rhai_error("environment: isolated sampler completion timeout")); }
            b.interrupt.wait(Duration::from_millis(50)).map_err(rhai_error)?;
        }
        Ok(())
    });
    let b = bridge.clone();
    engine.register_fn(
        "release_check_evidence",
        move |dir: ImmutableString, values: Map| -> Result<(), Box<EvalAltResult>> {
            evidence(&b, dir.as_str(), values).map_err(rhai_error)
        },
    );
    let b = bridge.clone();
    engine.register_fn(
        "release_check_evidence",
        move |dir: ImmutableString| -> Result<(), Box<EvalAltResult>> {
            evidence(&b, dir.as_str(), Map::new()).map_err(rhai_error)
        },
    );
    let b = bridge.clone();
    engine.register_fn(
        "release_check_quit",
        move || -> Result<(), Box<EvalAltResult>> {
            if request(&b, Operation::Observe).map_err(rhai_error)?.value["tray_available"] != true
            {
                return Err(rhai_error("environment: normal tray Quit unavailable"));
            }
            let mut state = session().lock().unwrap();
            state
                .as_mut()
                .ok_or_else(|| rhai_error("environment: begin release checks first"))?
                .quit_after_finish = true;
            Ok(())
        },
    );
    let b = bridge;
    engine.register_fn("release_check_first_ai",move |path:ImmutableString| -> Result<Dynamic,Box<EvalAltResult>> {
        // Explicit optional case: no pack installation, model download or simulated success.
        use sha2::{Digest,Sha256};
        let model=crate::ai::model_manager::ModelManager::new().model_path(crate::ai::ModelKind::UpscaleRealEsrGeneralV3)
            .ok_or_else(||rhai_error("environment: isolated AI model unavailable"))?;
        let pack=format!("builtin-model-sha256:{:x}",Sha256::digest(std::fs::read(&model).map_err(|e|rhai_error(e.to_string()))?));
        open(&b,path.as_str()).map_err(rhai_error)?;
        let deadline=Instant::now()+Duration::from_secs(180);
        loop {
            let o=request(&b,Operation::Observe).map_err(rhai_error)?;
            if o.value["loading_complete"]==true && o.value["interaction_ready"]==true && o.value["index_settled"]==true {break;}
            if Instant::now()>=deadline {return Err(rhai_error("environment: first AI folder did not settle"));}
            b.interrupt.wait(Duration::from_millis(100)).map_err(rhai_error)?;
        }
        super::tap_key_impl(&b,"Home",crate::key_input::SyntheticModifiers::default())?;
        super::tap_key_impl(&b,"Enter",crate::key_input::SyntheticModifiers::default())?;
        let fullscreen = loop {
            let o=request(&b,Operation::Observe).map_err(rhai_error)?;
            if o.value["is_fullscreen"]==true {
                if o.value["ai_ready"].as_u64().unwrap_or(0)!=0 || o.value["ai_pending"].as_u64().unwrap_or(0)!=0 {return Err(rhai_error("environment: first AI case already has AI work"));}
                // The dedicated host/witness may be published after is_fullscreen.
                if let Some(window) = b.latest_snapshot().map_err(rhai_error)?.windows.into_iter().find(|window| matches!(window.identity, Some(TestScriptWindowIdentity::MainFullscreen { .. }))) {
                    break window;
                }
            }
            if Instant::now()>=deadline {return Err(rhai_error("environment: first AI fullscreen unavailable"));}
            b.interrupt.wait(Duration::from_millis(100)).map_err(rhai_error)?;
        };
        let start=crate::perf::program_start().ok_or_else(||rhai_error("environment: perf clock unavailable"))?;
        let start_t=start.elapsed().as_secs_f64();
        run_first_ai_viewer_action(&b, &fullscreen, crate::keymap::KeyAction::FsAiModelRealEsrGeneralV3).map_err(rhai_error)?;
        loop {
            let o=request(&b,Operation::Observe).map_err(rhai_error)?;
            if o.value["ai_ready"].as_u64().unwrap_or(0)>0 && o.value["ai_pending"]==0 && o.value["ai_backend"].is_string() {
                let proof=json!({"included":true,"first":true,"started":true,"start_t":start_t,
                    "end_t":start.elapsed().as_secs_f64(),"model":"realesr_general_v3","backend":o.value["ai_backend"],"pack":pack});
                protocol_ai_trace(&proof);
                run_first_ai_viewer_action(&b, &fullscreen, crate::keymap::KeyAction::FsClose).map_err(rhai_error)?;
                return Ok(to_dynamic(&proof));
            }
            if Instant::now()>=deadline {return Err(rhai_error("environment: actual isolated AI inference did not complete"));}
            b.interrupt.wait(Duration::from_millis(100)).map_err(rhai_error)?;
        }
    });
}

pub(super) fn run_first_ai_viewer_action(
    bridge: &RunnerBridge,
    fullscreen: &super::TestScriptWindowSnapshot,
    action: crate::keymap::KeyAction,
) -> Result<(), String> {
    // Reuse the original exact host for both actions; never follow a replacement.
    bridge.select_window_snapshot(fullscreen)?;
    bridge.run_action(action, Duration::from_secs(30))?;
    // Observe/evidence/quit require Root. Selection itself never requests Focus.
    bridge.select_root()?;
    Ok(())
}
fn validate_foreground_grant(
    case_id: &str,
    root: u64,
    foreground: u64,
    foreground_pid: u32,
    app_pid: u32,
    runner_pid: u32,
) -> Result<(), String> {
    if !matches!(case_id, "static-background" | "video-pin-background")
        || root == 0
        || root != foreground
        || app_pid == 0
        || foreground_pid != app_pid
        || runner_pid == 0
        || runner_pid == u32::MAX
        || runner_pid == app_pid
    {
        return Err("environment: exact root foreground / runner grant identity mismatch".into());
    }
    Ok(())
}

fn wait_idle_ready(bridge: &RunnerBridge) -> Result<Observation, String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let observation = request(bridge, Operation::Observe)?;
        let ready = {
            let state = session().lock().unwrap();
            let state = state.as_ref().ok_or("environment: release session lost")?;
            match state.close_mode.as_deref() {
                Some(mode) => crate::perf::program_start().is_some_and(|start| {
                    observation.value["window_visible"] == false
                        && tray_witness::established(
                            &state.witnesses,
                            mode,
                            start.elapsed().as_secs_f64(),
                        )
                        .is_some()
                }),
                None => {
                    observation.value["loading_complete"] == true
                        && observation.value["index_settled"] == true
                        && observation.value["interaction_ready"] == true
                }
            }
        };
        if ready {
            return Ok(observation);
        }
        if Instant::now() >= deadline {
            return Err(
                "environment: canonical tray request witnesses not established before idle sleep"
                    .into(),
            );
        }
        bridge.interrupt.wait(Duration::from_millis(25))?;
    }
}

fn protocol_ai_trace(proof: &Value) {
    trace("first_ai", proof.clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root_window_test_bridge(
        selection: TestScriptActionSelection,
    ) -> (RunnerBridge, mpsc::Receiver<UiCommand>) {
        let (tx, rx) = mpsc::channel();
        (
            RunnerBridge {
                published_seq: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                observation: Arc::new(Mutex::new(Default::default())),
                gamepad: super::super::gamepad_input::WorkerState::default(),
                tx,
                snapshot: Arc::new(RwLock::new(super::super::TestScriptSnapshot::default())),
                interrupt: Arc::new(super::super::InterruptState::default()),
                wake: Arc::new(|| panic!("root publication must not wake the UI")),
                next_hold_id: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                action_selection: Arc::new(Mutex::new(selection)),
                pointer_regions: super::super::pointer_input::new_shared_catalog(),
            },
            rx,
        )
    }

    #[test]
    fn root_window_record_requires_the_selected_root_context_and_valid_boundaries() {
        let selected = |context_serial, hwnd| {
            TestScriptActionSelection::Targeted(TestScriptWindowIdentity::Root {
                context_serial,
                hwnd,
                backend_token: 23,
            })
        };
        let record = RootWindowRecord::new(&selected(0, 0x4a11), 42, 1700000000000).unwrap();
        assert_eq!(
            serde_json::to_value(record).unwrap(),
            json!({"schema_version":1,"pid":42,"root_hwnd":0x4a11,
                "unix_ms":1700000000000_u64})
        );
        for selection in [
            TestScriptActionSelection::LegacyImplicit,
            selected(1, 0x4a11),
            selected(0, 0),
            TestScriptActionSelection::Targeted(TestScriptWindowIdentity::MainFullscreen {
                context_serial: 0,
                viewport_id: egui::ViewportId::ROOT,
                hwnd: 0x4a11,
                backend_token: 23,
            }),
        ] {
            assert!(RootWindowRecord::new(&selection, 42, 100).is_err());
        }
        assert!(RootWindowRecord::new(&selected(0, 0x4a11), 0, 100).is_err());
        assert!(RootWindowRecord::new(&selected(0, 0x4a11), 42, 0).is_err());
    }

    #[test]
    fn root_window_publication_is_atomic_and_uses_selected_identity_without_ui() {
        let selection = TestScriptActionSelection::Targeted(TestScriptWindowIdentity::Root {
            context_serial: 0,
            hwnd: 0x4a11,
            backend_token: 23,
        });
        let (bridge, rx) = root_window_test_bridge(selection.clone());
        let directory = tempfile::tempdir().unwrap();
        let state = Mutex::new(Some(Session {
            directory: directory.path().to_path_buf(),
            ..Default::default()
        }));
        // A stalled UI snapshot writer cannot delay publication of the owner
        // already selected by select_root. No alternate cached HWND is needed.
        let _writer = bridge.snapshot.write().unwrap();
        let before = unix_ms();
        publish_root(&bridge, &state).unwrap();
        let after = unix_ms();
        let path = directory.path().join("root-window.json");
        let value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["pid"], std::process::id());
        assert_eq!(value["root_hwnd"], 0x4a11);
        assert!((before..=after).contains(&value["unix_ms"].as_u64().unwrap()));
        assert_eq!(value.as_object().unwrap().len(), 4);
        assert!(!path.with_extension("json.tmp").exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
        assert_eq!(bridge.action_selection().unwrap(), selection);
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn root_window_publication_rejects_missing_session_and_invalid_selection_without_output() {
        let (bridge, rx) = root_window_test_bridge(TestScriptActionSelection::LegacyImplicit);
        assert!(
            publish_root(&bridge, &Mutex::new(None))
                .unwrap_err()
                .contains("active release session")
        );
        let directory = tempfile::tempdir().unwrap();
        let state = Mutex::new(Some(Session {
            directory: directory.path().to_path_buf(),
            ..Default::default()
        }));
        assert!(publish_root(&bridge, &state).is_err());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn root_window_registered_api_requires_a_session_without_ui_requests() {
        let (bridge, rx) = root_window_test_bridge(TestScriptActionSelection::Targeted(
            TestScriptWindowIdentity::Root {
                context_serial: 0,
                hwnd: 0x4a11,
                backend_token: 23,
            },
        ));
        let mut engine = Engine::new();
        register(&mut engine, bridge.clone());
        let _writer = bridge.snapshot.write().unwrap();
        let error = engine
            .eval::<()>("release_check_publish_root()")
            .unwrap_err();
        assert!(error.to_string().contains("active release session"));
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn foreground_wait_failure_publishes_typed_record_and_still_fails() {
        for kind in ["exact-root-foreground", "ctrl-g-search-focus"] {
            let directory = tempfile::tempdir().unwrap();
            let failure =
                ForegroundWaitFailure::new(42, 0x1234, kind, 1700000000000, 1700000020000).unwrap();
            let error = fail_foreground_wait(directory.path(), &failure).unwrap_err();
            assert_eq!(error, failure.wait_kind.failure_message());
            assert!(matches!(
                *rhai_error(error),
                EvalAltResult::ErrorRuntime(..)
            ));
            let path = directory.path().join("foreground-wait-failure.json");
            let value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                value,
                json!({"schema_version":1,"pid":42,"root_hwnd":0x1234,
                    "wait_kind":kind,"wait_start_unix_ms":1700000000000_u64,
                    "failure_unix_ms":1700000020000_u64})
            );
            assert!(!path.with_extension("json.tmp").exists());
            assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn foreground_wait_failure_rejects_untyped_kinds_and_invalid_boundaries() {
        for kind in [
            "",
            "EXACT-ROOT-FOREGROUND",
            "Ctrl+G search did not focus",
            "initial-index-settle",
            "fixture-search-settle",
            "perf-folder-mismatch",
        ] {
            assert!(ForegroundWaitFailure::new(42, 1234, kind, 100, 200).is_err());
        }
        for (pid, hwnd, start, end) in [
            (0, 1234, 100, 200),
            (42, 0, 100, 200),
            (42, 1234, -1, 200),
            (42, 1234, 0, 200),
            (42, 1234, 201, 200),
        ] {
            assert!(
                ForegroundWaitFailure::new(pid, hwnd, "exact-root-foreground", start, end).is_err()
            );
        }
    }

    #[test]
    fn foreground_wait_failure_write_error_does_not_report_success() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing");
        let failure =
            ForegroundWaitFailure::new(42, 1234, "exact-root-foreground", 100, 200).unwrap();
        assert!(fail_foreground_wait(&missing, &failure).is_err());
        assert!(!missing.exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn foreground_wait_failure_registered_api_uses_only_available_cached_identity() {
        let (tx, rx) = mpsc::channel();
        let bridge = RunnerBridge {
            published_seq: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            observation: Arc::new(Mutex::new(Default::default())),
            gamepad: super::super::gamepad_input::WorkerState::default(),
            tx,
            snapshot: Arc::new(RwLock::new(super::super::TestScriptSnapshot::default())),
            interrupt: Arc::new(super::super::InterruptState::default()),
            wake: Arc::new(|| panic!("foreground failure must not wake the UI")),
            next_hold_id: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            action_selection: Arc::new(Mutex::new(TestScriptActionSelection::LegacyImplicit)),
            pointer_regions: super::super::pointer_input::new_shared_catalog(),
        };
        let mut engine = Engine::new();
        register(&mut engine, bridge.clone());
        let start = engine
            .eval::<rhai::INT>("release_check_foreground_wait_start()")
            .unwrap();
        assert!(start > 0);
        let script =
            format!("release_check_foreground_wait_failure(\"exact-root-foreground\", {start})");
        let missing = engine.eval::<()>(&script).unwrap_err();
        assert!(
            missing
                .to_string()
                .contains("cached root identity unavailable")
        );
        // A writer held by a stalled UI cannot delay this timeout path.
        let _writer = bridge.snapshot.write().unwrap();
        let unavailable = engine.eval::<()>(&script).unwrap_err();
        assert!(
            unavailable
                .to_string()
                .contains("cached root snapshot unavailable")
        );
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn release_checks_search_seed_evidence_requires_settled_results() {
        let mut observation = json!({"search_done":true,"search_searching":false,
            "search_results_settled":false,"search_hits":[]});
        assert!(search_seed_evidence(&observation).is_none());
        observation["search_results_settled"] = json!(true);
        observation["search_hits"] = json!(["C:/fixture/a.png", "C:/fixture/b.png"]);
        let evidence = search_seed_evidence(&observation).unwrap();
        assert_eq!(evidence["seed_kind"], "search");
        assert_eq!(evidence["completed"], true);
        assert_eq!(evidence["actual_hits"], observation["search_hits"]);
        observation["search_searching"] = json!(true);
        assert!(search_seed_evidence(&observation).is_none());
        observation
            .as_object_mut()
            .unwrap()
            .remove("search_results_settled");
        observation["search_searching"] = json!(false);
        assert!(search_seed_evidence(&observation).is_none());
    }

    fn parent_observation(cache_dir: &Path, source: &Path) -> Observation {
        let request_key = crate::path_key::normalize_keep_drive(source);
        Observation {
            value: json!({"targets":[{"idx":0,"key":source,"cache_base_key":request_key}],
                "items_generation":17,"current_folder_path":"__search_results__"}),
            catalog: None,
            catalog_targets: HashMap::from([(
                0,
                CatalogProbeTarget::Parent {
                    row: crate::thumb_loader::ParentRow {
                        source: source.to_owned(),
                        folder: source.parent().unwrap().to_owned(),
                        row_key: source.file_name().unwrap().to_string_lossy().into_owned(),
                    },
                    work: crate::catalog::CatalogWork::capture(cache_dir),
                },
            )]),
            cache: Some(Arc::new(RwLock::new(HashMap::new()))),
            pins: None,
        }
    }

    #[test]
    fn section1741_release_probe_checks_parent_catalog_and_request_memory_independently() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("physical-parent").join("cover.png");
        let mut observation = parent_observation(temp.path(), &source);
        let request_key = observation.value["targets"][0]["cache_base_key"]
            .as_str()
            .unwrap()
            .to_owned();
        let synthetic =
            crate::catalog::CatalogDb::open(temp.path(), Path::new("__search_results__")).unwrap();
        synthetic
            .save(
                &request_key,
                1,
                2,
                1,
                1,
                None,
                &[1, 2, 3],
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        observation.catalog = Some(Arc::new(synthetic));
        let before = cache_probe(&observation).unwrap();
        assert_eq!(
            before["targets"][0]["catalog_absent"], true,
            "a synthetic row is not proof of the parent save target"
        );
        let parent =
            crate::catalog::CatalogDb::open(temp.path(), source.parent().unwrap()).unwrap();
        parent
            .save(
                "cover.png",
                3,
                4,
                1,
                1,
                None,
                &[4, 5, 6],
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let entry = parent.load_one("cover.png").unwrap().unwrap();
        let cache = observation.cache.as_ref().unwrap();
        cache.write().unwrap().insert(request_key, entry.clone());
        let proof = cache_probe(&observation).unwrap();
        assert_eq!(proof["targets"][0]["catalog_absent"], false);
        assert_eq!(proof["targets"][0]["catalog_scope"], "parent");
        assert_eq!(proof["targets"][0]["catalog_row_key"], "cover.png");
        assert_eq!(
            proof["targets"][0]["catalog_folder_path"],
            json!(source.parent().unwrap())
        );
        assert_eq!(proof["targets"][0]["cache_map_absent"], false);
        cache.write().unwrap().clear();
        cache.write().unwrap().insert("cover.png".into(), entry);
        assert_eq!(
            cache_probe(&observation).unwrap()["targets"][0]["cache_map_absent"],
            true,
            "a parent basename must not stand in for the request memory key"
        );
        observation
            .catalog_targets
            .insert(0, CatalogProbeTarget::Fixed);
        let fixed = cache_probe(&observation).unwrap();
        assert_eq!(fixed["targets"][0]["catalog_scope"], "fixed");
        assert_eq!(fixed["targets"][0]["catalog_absent"], false);
    }

    #[test]
    fn section1741_release_probe_is_read_only_and_refuses_unknown_routes() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("physical-parent").join("cover.png");
        let mut observation = parent_observation(temp.path(), &source);
        let proof = cache_probe(&observation).unwrap();
        assert_eq!(proof["targets"][0]["catalog_absent"], true);
        assert_eq!(
            std::fs::read_dir(temp.path()).unwrap().count(),
            0,
            "an absence probe must not create a DB or hash directory"
        );
        observation
            .catalog_targets
            .insert(0, CatalogProbeTarget::Unsupported("container pin"));
        assert!(
            cache_probe(&observation)
                .unwrap_err()
                .contains("unsupported release cache witness: container pin")
        );
        observation
            .catalog_targets
            .insert(0, CatalogProbeTarget::Fixed);
        assert!(
            cache_probe(&observation)
                .unwrap_err()
                .contains("catalog unavailable")
        );
    }

    #[test]
    fn section1741_release_probe_preserves_captured_catalog_admission() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("physical-parent").join("cover.png");
        let observation = parent_observation(temp.path(), &source);
        let work = match &observation.catalog_targets[&0] {
            CatalogProbeTarget::Parent { work, .. } => work,
            _ => unreachable!(),
        };
        let access = work.access();
        drop(
            access
                .begin_delete(crate::catalog::CatalogDeleteOperation::All)
                .unwrap(),
        );
        assert!(
            cache_probe(&observation).is_err(),
            "a witness accepted before clear must not adopt a new admission"
        );
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn foreground_grant_requires_background_case_exact_root_and_one_runner() {
        for case in ["static-background", "video-pin-background"] {
            assert!(validate_foreground_grant(case, 888, 888, 101, 101, 202).is_ok());
            for runner in [0, 101, u32::MAX] {
                assert!(validate_foreground_grant(case, 888, 888, 101, 101, runner).is_err());
            }
            assert!(validate_foreground_grant(case, 0, 0, 101, 101, 202).is_err());
            assert!(validate_foreground_grant(case, 888, 889, 101, 101, 202).is_err());
            assert!(validate_foreground_grant(case, 888, 888, 303, 101, 202).is_err());
        }
        for case in [
            "static-foreground",
            "tray-close-while-loading",
            "tray-close-after-loading",
            "perf-cached",
            "perf-uncached",
        ] {
            assert!(validate_foreground_grant(case, 888, 888, 101, 101, 202).is_err());
        }
    }
    #[test]
    fn release_layout_refuses_real_data_and_other_binaries() {
        let root = Path::new(r"C:\repo\target\portable-smoke");
        let output = Path::new(r"C:\repo\target\ui-smoke\runs\run1\static");
        let exe = root.join("mimageviewer.exe");
        let data = root.join("data");
        assert!(validate_layout(&exe, &data, output).is_ok());
        assert!(validate_layout(&root.join("mimageviewer-core.exe"), &data, output).is_err());
        assert!(
            validate_layout(
                &exe,
                Path::new(r"C:\Users\user\AppData\Roaming\mimageviewer"),
                output
            )
            .is_err()
        );
        assert!(
            validate_layout(&exe, &data, Path::new(r"C:\repo\target\ui-smoke\runs2\x")).is_err()
        );
    }
    #[test]
    fn script_evidence_keeps_types_and_nested_denominators() {
        let expected = json!({"completed":true,"n":200,"paths":["one","two"],"raw":0.3});
        assert_eq!(from_dynamic(to_dynamic(&expected)).unwrap(), expected);
    }
    #[test]
    fn release_protocol_message_is_published_as_complete_json() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("ready.json");
        write_json(
            &path,
            &json!({"pid":42,"sleep_start_unix_ms":1700000000000_u64}),
        )
        .unwrap();
        assert!(!path.with_extension("json.tmp").exists());
        let value: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(value["pid"], 42);
    }
}
