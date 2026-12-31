//! User-scoped Windows startup registration. Only this worker reads or writes Run.
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Unavailable(String),
    Off,
    On,
    Other,
}

struct Environment {
    executable: PathBuf,
    name: &'static str,
}

impl Environment {
    fn new(
        executable: Option<PathBuf>,
        data_dir: &Path,
        default_dir: &Path,
        portable: bool,
        explicit_data_dir: bool,
    ) -> Result<Self, String> {
        if explicit_data_dir || !same_path(data_dir, default_dir) || !default_dir.is_absolute() {
            return Err("既定のデータフォルダで起動した時だけ登録できます。".into());
        }
        let invalid_executable =
            "mIV の起動元を確認できません。mimageviewer.exe から起動してください。";
        let executable = executable
            .filter(|path| path.is_absolute())
            .ok_or(invalid_executable)?;
        let value = command(&executable).ok_or(invalid_executable)?;
        if value.encode_utf16().count() > 260 {
            return Err("mIV を置いた場所のパスが長すぎるため、登録できません。".into());
        }
        Ok(Self {
            executable,
            name: if portable {
                "mImageViewer Portable"
            } else {
                "mImageViewer"
            },
        })
    }

    #[cfg(all(windows, not(test)))]
    fn capture() -> Result<Self, String> {
        let portable = cfg!(feature = "portable");
        let executable = if portable {
            std::env::current_exe().ok()
        } else {
            std::env::var_os("MIV_LAUNCHER_EXE_PATH").map(PathBuf::from)
        };
        let explicit = crate::data_dir::explicit_override().is_some()
            || std::env::args_os()
                .skip(1)
                .take_while(|arg| arg != "--")
                .any(|arg| arg == "--data-dir");
        Self::new(
            executable,
            &crate::data_dir::get(),
            &crate::data_dir::flavor_default(),
            portable,
            explicit,
        )
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    left.to_string_lossy().replace('/', "\\").to_lowercase()
        == right.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn command(executable: &Path) -> Option<String> {
    let path = executable.to_str()?;
    (!path.contains('"')).then(|| format!("\"{path}\" --start-in-tray"))
}

/// Accept the command shape we own, including optional quoting of a single token.
/// A path with spaces must be quoted so the executable is unambiguous.
fn parse_command(value: &str) -> Option<&Path> {
    let value = value.trim_matches([' ', '\t']);
    let (path, rest) = if let Some(quoted) = value.strip_prefix('"') {
        quoted.split_once('"')?
    } else {
        let end = value.find([' ', '\t'])?;
        value.split_at(end)
    };
    if path.contains('"') || !rest.starts_with([' ', '\t']) {
        return None;
    }
    let args = rest.trim_matches([' ', '\t']);
    let path = Path::new(path);
    (path.is_absolute() && matches!(args, "--start-in-tray" | "\"--start-in-tray\""))
        .then_some(path)
}

fn classify(env: &Environment, value: Option<&str>) -> Status {
    match value {
        None => Status::Off,
        Some(value)
            if parse_command(value).is_some_and(|path| same_path(path, &env.executable)) =>
        {
            Status::On
        }
        Some(_) => Status::Other,
    }
}

trait Registry: Send + 'static {
    fn get(&mut self, name: &str) -> Result<Option<String>, String>;
    fn set(&mut self, name: &str, value: &str) -> Result<(), String>;
    fn remove(&mut self, name: &str) -> Result<(), String>;
}

#[cfg(all(windows, not(test)))]
struct NativeRegistry;

#[cfg(windows)]
fn registry_error(stage: &'static str, error: std::io::Error) -> String {
    crate::log!(
        "startup registration: stage={stage} kind={:?} os={:?}",
        error.kind(),
        error.raw_os_error()
    );
    error.to_string()
}

#[cfg(all(windows, not(test)))]
impl Registry for NativeRegistry {
    fn get(&mut self, name: &str) -> Result<Option<String>, String> {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        match RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN_KEY)
            .and_then(|key| key.get_value(name))
        {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(registry_error("read", error)),
        }
    }
    fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(RUN_KEY)
            .map_err(|e| registry_error("write", e))?;
        key.set_value(name, &value)
            .map_err(|e| registry_error("write", e))
    }
    fn remove(&mut self, name: &str) -> Result<(), String> {
        use winreg::{
            RegKey,
            enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
        };
        match RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)
            .and_then(|key| key.delete_value(name))
        {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(registry_error("remove", error)),
        }
    }
}

#[cfg(all(windows, not(test)))]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Presence {
    Present,
    Missing,
    Unknown,
}

#[cfg(windows)]
fn presence(path: &Path) -> Presence {
    match std::fs::metadata(path) {
        Ok(_) => Presence::Present,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // A missing drive/share also reports NotFound. Only repair if its
            // root can actually be reached.
            if path
                .ancestors()
                .last()
                .is_some_and(|root| std::fs::metadata(root).is_ok_and(|m| m.is_dir()))
            {
                Presence::Missing
            } else {
                Presence::Unknown
            }
        }
        Err(_) => Presence::Unknown,
    }
}

#[derive(Clone, Copy)]
enum Action {
    Inspect,
    Set(bool),
}

struct Completion {
    status: Status,
    error: Option<String>,
}

fn read_failure(error: String) -> Completion {
    Completion {
        status: Status::Unavailable(error.clone()),
        error: Some(error),
    }
}

fn operate(
    env: &Environment,
    registry: &mut impl Registry,
    presence: &impl Fn(&Path) -> Presence,
    action: Action,
) -> Completion {
    let current = match registry.get(env.name) {
        Ok(value) => value,
        Err(error) => return read_failure(error),
    };
    let status = classify(env, current.as_deref());
    let repair = matches!(action, Action::Inspect)
        && status == Status::Other
        && current
            .as_deref()
            .and_then(parse_command)
            .is_some_and(|path| presence(path) == Presence::Missing);
    let result = if repair || matches!(action, Action::Set(true)) {
        registry.set(
            env.name,
            &command(&env.executable).expect("eligible executable"),
        )
    } else if matches!(action, Action::Set(false)) && status == Status::On {
        registry.remove(env.name)
    } else {
        return Completion {
            status,
            error: None,
        };
    };
    // Read the actual result, including after a failed write. Never speculate
    // about the checkmark or retry the operation.
    match registry.get(env.name) {
        Ok(value) => Completion {
            status: classify(env, value.as_deref()),
            error: result.err(),
        },
        Err(error) => read_failure(error),
    }
}

struct Worker {
    commands: mpsc::Sender<Action>,
    results: mpsc::Receiver<Completion>,
    pending: usize,
    tray_enabled: bool,
}

pub(crate) struct Registration {
    status: Status,
    worker: Option<Worker>,
}

impl Default for Registration {
    fn default() -> Self {
        Self {
            status: Status::Unavailable("起動時の登録を利用できません。".into()),
            worker: None,
        }
    }
}

impl Registration {
    pub(crate) fn start(
        ctx: &egui::Context,
        tray_enabled: bool,
        settings_loaded: bool,
    ) -> (Self, Option<String>) {
        if !settings_loaded {
            return (
                Self {
                    status: Status::Unavailable(
                        "設定を読み込めなかったため、この起動では変更できません。".into(),
                    ),
                    worker: None,
                },
                None,
            );
        }
        #[cfg(all(windows, not(test)))]
        {
            match Environment::capture() {
                Ok(env) => match Self::spawn(env, NativeRegistry, presence, ctx, tray_enabled) {
                    Ok(registration) => (registration, None),
                    Err(error) => (
                        Self {
                            status: Status::Unavailable(error.clone()),
                            worker: None,
                        },
                        Some(error),
                    ),
                },
                Err(reason) => (
                    Self {
                        status: Status::Unavailable(reason),
                        worker: None,
                    },
                    None,
                ),
            }
        }
        #[cfg(any(not(windows), test))]
        {
            let _ = (ctx, tray_enabled);
            (Self::default(), None)
        }
    }

    fn spawn(
        env: Environment,
        mut registry: impl Registry,
        presence: impl Fn(&Path) -> Presence + Send + 'static,
        ctx: &egui::Context,
        tray_enabled: bool,
    ) -> Result<Self, String> {
        let (commands, receiver) = mpsc::channel();
        let (sender, results) = mpsc::channel();
        let ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("startup-registration".into())
            .spawn(move || {
                for action in receiver {
                    if sender
                        .send(operate(&env, &mut registry, &presence, action))
                        .is_err()
                    {
                        break;
                    }
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            });
        let _ = spawn.map_err(|error| error.to_string())?;
        let mut registration = Self {
            status: Status::Off,
            worker: Some(Worker {
                commands,
                results,
                pending: 0,
                tray_enabled,
            }),
        };
        registration.request(if tray_enabled {
            Action::Inspect
        } else {
            Action::Set(false)
        });
        Ok(registration)
    }

    pub(crate) fn status(&self) -> &Status {
        &self.status
    }
    pub(crate) fn busy(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.pending != 0)
    }
    pub(crate) fn set(&mut self, enabled: bool) {
        if !self.busy() && !matches!(self.status, Status::Unavailable(_)) {
            self.request(Action::Set(enabled));
        }
    }
    fn request(&mut self, action: Action) {
        if let Some(worker) = &mut self.worker {
            worker.pending += 1;
            // poll observes disconnection and reports it once.
            let _ = worker.commands.send(action);
        }
    }
    pub(crate) fn sync_tray_setting(&mut self, enabled: bool) {
        if let Some(worker) = &mut self.worker {
            let before = std::mem::replace(&mut worker.tray_enabled, enabled);
            if before && !enabled {
                self.request(Action::Set(false));
            }
        }
    }
    pub(crate) fn poll(&mut self) -> Vec<String> {
        let mut errors = Vec::new();
        while let Some(worker) = &self.worker {
            match worker.results.try_recv() {
                Ok(completion) => {
                    errors.extend(self.adopt(completion));
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let error = "起動時の登録の処理が終了しました。".to_owned();
                    self.status = Status::Unavailable(error.clone());
                    errors.push(error);
                    self.worker = None;
                    break;
                }
            }
        }
        errors
    }

    fn adopt(&mut self, completion: Completion) -> Option<String> {
        self.worker
            .as_mut()
            .expect("worker owns completion")
            .pending -= 1;
        self.status = completion.status;
        completion.error
    }
}

impl crate::app::App {
    pub(crate) fn poll_startup_registration(&mut self) {
        for error in self.startup_registration.poll() {
            self.report_startup_registration_error(error);
        }
    }

    pub(crate) fn report_startup_registration_error(&mut self, error: String) {
        crate::log!("[tray-start] registration: {error}");
        self.show_feedback_warning(format!("起動時の登録を確認・変更できませんでした: {error}"));
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    struct FakeRegistry {
        value: Option<String>,
        fail_write: bool,
        writes: usize,
    }

    impl FakeRegistry {
        fn new(value: Option<&str>) -> Self {
            Self {
                value: value.map(str::to_owned),
                fail_write: false,
                writes: 0,
            }
        }
    }

    impl Registry for FakeRegistry {
        fn get(&mut self, _: &str) -> Result<Option<String>, String> {
            Ok(self.value.clone())
        }
        fn set(&mut self, _: &str, value: &str) -> Result<(), String> {
            self.writes += 1;
            if self.fail_write {
                return Err("write failed".into());
            }
            self.value = Some(value.into());
            Ok(())
        }
        fn remove(&mut self, _: &str) -> Result<(), String> {
            self.writes += 1;
            if self.fail_write {
                return Err("remove failed".into());
            }
            self.value = None;
            Ok(())
        }
    }

    const OWN: &str = r#""C:\Program Files\miv\mimageviewer.exe" --start-in-tray"#;
    const OTHER: &str = r#""D:\miv\mimageviewer.exe" --start-in-tray"#;

    fn environment() -> Environment {
        let data = Path::new(r"C:\profile\mimageviewer");
        Environment::new(
            Some(PathBuf::from(r"C:\Program Files\miv\mimageviewer.exe")),
            data,
            data,
            false,
            false,
        )
        .unwrap()
    }

    #[test]
    fn tray_start_1417b_command_exact_arguments_and_path() {
        let env = environment();
        assert_eq!(command(&env.executable).as_deref(), Some(OWN));
        for value in [
            OWN,
            r#" "c:/PROGRAM FILES/MIV/mimageviewer.exe"   --start-in-tray  "#,
            r#""C:\Program Files\miv\mimageviewer.exe" "--start-in-tray""#,
        ] {
            assert_eq!(classify(&env, Some(value)), Status::On, "{value}");
        }
        for value in [
            OTHER,
            r#""C:\Program Files\miv\mimageviewer.exe" --start-in-tray --view a.jpg"#,
            r#""C:\Program Files\miv\mimageviewer.exe" --start-in-tray-extra"#,
            r#""C:\Program Files\miv\mimageviewer.exe"--start-in-tray"#,
            r#"C:\Program Files\miv\mimageviewer.exe --start-in-tray"#,
            r#""C:\Program Files\miv\mimageviewer.exe" --START-IN-TRAY"#,
        ] {
            assert_eq!(classify(&env, Some(value)), Status::Other, "{value}");
        }
        assert_eq!(
            parse_command(r"C:\miv\mimageviewer.exe --start-in-tray"),
            Some(Path::new(r"C:\miv\mimageviewer.exe"))
        );
        assert_eq!(classify(&env, None), Status::Off);
    }

    #[test]
    fn tray_start_1417b_registration_eligibility_and_value_names() {
        let data = Path::new(r"C:\profile\mimageviewer");
        let exe = Some(PathBuf::from(r"C:\miv\mimageviewer.exe"));
        assert_eq!(environment().name, "mImageViewer");
        assert_eq!(
            Environment::new(exe.clone(), data, data, true, false)
                .unwrap()
                .name,
            "mImageViewer Portable"
        );
        for portable in [false, true] {
            assert!(Environment::new(exe.clone(), data, data, portable, true).is_err());
            assert!(
                Environment::new(
                    exe.clone(),
                    Path::new(r"D:\isolated"),
                    data,
                    portable,
                    false
                )
                .is_err()
            );
            assert!(Environment::new(None, data, data, portable, false).is_err());
        }
    }

    #[test]
    fn tray_start_1417b_unreadable_settings_disable_registration() {
        for tray_enabled in [false, true] {
            let (registration, error) =
                Registration::start(&egui::Context::default(), tray_enabled, false);
            assert_eq!(
                registration.status(),
                &Status::Unavailable(
                    "設定を読み込めなかったため、この起動では変更できません。".into()
                )
            );
            assert!(registration.worker.is_none());
            assert!(error.is_none());
        }
    }

    #[test]
    fn tray_start_1417b_run_value_length_counts_utf16_units() {
        let data = Path::new(r"C:\profile\mimageviewer");
        let path = |suffix: &str| PathBuf::from(format!(r"C:\miv\{suffix}.exe"));
        let padding = 260 - command(&path("")).unwrap().encode_utf16().count();
        for (suffix, expected_len) in [
            ("a".repeat(padding), 260),
            ("a".repeat(padding + 1), 261),
            (format!("{}\u{1F600}", "a".repeat(padding - 2)), 260),
            (format!("{}\u{1F600}", "a".repeat(padding - 1)), 261),
        ] {
            let exe = path(&suffix);
            assert_eq!(command(&exe).unwrap().encode_utf16().count(), expected_len);
            let result = Environment::new(Some(exe), data, data, false, false);
            if expected_len == 260 {
                assert!(result.is_ok());
            } else {
                assert_eq!(
                    result.err().as_deref(),
                    Some("mIV を置いた場所のパスが長すぎるため、登録できません。")
                );
            }
        }
    }

    #[test]
    fn tray_start_1417b_presence_distinguishes_missing_exe_and_unavailable_drive() {
        use windows::Win32::Storage::FileSystem::GetLogicalDrives;
        let temp = tempfile::tempdir().unwrap();
        let existing = temp.path().join("exists.exe");
        std::fs::write(&existing, b"fixture").unwrap();
        assert!(matches!(presence(&existing), Presence::Present));
        assert!(matches!(
            presence(&temp.path().join("missing.exe")),
            Presence::Missing
        ));
        let drives = unsafe { GetLogicalDrives() };
        assert_ne!(drives, 0);
        if let Some(letter) = (b'A'..=b'Z').find(|letter| drives & (1 << (*letter - b'A')) == 0) {
            let missing_drive =
                PathBuf::from(format!("{}:\\miv-presence-probe.exe", char::from(letter)));
            assert!(matches!(presence(&missing_drive), Presence::Unknown));
        }
    }

    #[test]
    fn tray_start_1417b_registration_write_remove_and_repair_only_owned_value() {
        let env = environment();
        let mut reg = FakeRegistry::new(None);
        assert_eq!(
            operate(&env, &mut reg, &|_| Presence::Present, Action::Inspect).status,
            Status::Off
        );
        assert_eq!(
            operate(&env, &mut reg, &|_| Presence::Present, Action::Set(true)).status,
            Status::On
        );
        assert_eq!(reg.value.as_deref(), Some(OWN));
        assert_eq!(
            operate(&env, &mut reg, &|_| Presence::Present, Action::Set(false)).status,
            Status::Off
        );
        reg.value = Some(OTHER.into());
        let writes = reg.writes;
        for presence in [Presence::Present, Presence::Unknown] {
            assert_eq!(
                operate(&env, &mut reg, &|_| presence, Action::Inspect).status,
                Status::Other
            );
        }
        assert_eq!(
            operate(&env, &mut reg, &|_| Presence::Present, Action::Set(false)).status,
            Status::Other
        );
        assert_eq!(reg.writes, writes);
        assert_eq!(reg.value.as_deref(), Some(OTHER));
        assert_eq!(
            operate(&env, &mut reg, &|_| Presence::Missing, Action::Inspect).status,
            Status::On
        );
        assert_eq!(reg.value.as_deref(), Some(OWN));
        reg.value = Some(OTHER.into());
        assert_eq!(
            operate(&env, &mut reg, &|_| Presence::Present, Action::Set(true)).status,
            Status::On
        );
    }

    fn receive(registration: &mut Registration) -> Option<String> {
        let receipt = registration
            .worker
            .as_ref()
            .unwrap()
            .results
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        registration.adopt(receipt)
    }

    #[test]
    fn tray_start_1417b_initial_registration_follows_tray_setting() {
        let ctx = egui::Context::default();
        for (tray_enabled, value, forbid_write, expected) in [
            (false, Some(OWN), false, Status::Off),
            (false, Some(OTHER), true, Status::Other),
            (false, None, true, Status::Off),
            (true, Some(OWN), true, Status::On),
            (true, Some(OTHER), false, Status::On),
            (true, None, true, Status::Off),
        ] {
            let mut registry = FakeRegistry::new(value);
            // Any unexpected set/remove must appear as an error in the receipt.
            registry.fail_write = forbid_write;
            let mut registration = Registration::spawn(
                environment(),
                registry,
                |_| Presence::Missing,
                &ctx,
                tray_enabled,
            )
            .unwrap();
            assert!(registration.busy());
            assert!(
                receive(&mut registration).is_none(),
                "tray_enabled={tray_enabled}, value={value:?}"
            );
            assert_eq!(registration.status(), &expected);
            assert!(!registration.busy());
        }
    }

    #[test]
    fn tray_start_1417b_worker_failed_write_adopts_actual_status() {
        let mut reg = FakeRegistry::new(None);
        reg.fail_write = true;
        let mut registration = Registration::spawn(
            environment(),
            reg,
            |_| Presence::Present,
            &egui::Context::default(),
            true,
        )
        .unwrap();
        assert!(registration.busy());
        assert!(receive(&mut registration).is_none());
        assert_eq!(registration.status(), &Status::Off);
        registration.set(true);
        assert!(registration.busy());
        assert!(receive(&mut registration).is_some());
        assert!(!registration.busy());
        assert_eq!(registration.status(), &Status::Off);

        let mut reg = FakeRegistry::new(Some(OWN));
        reg.fail_write = true;
        let mut registration = Registration::spawn(
            environment(),
            reg,
            |_| Presence::Present,
            &egui::Context::default(),
            true,
        )
        .unwrap();
        assert!(receive(&mut registration).is_none());
        registration.set(false);
        assert!(receive(&mut registration).is_some());
        assert_eq!(registration.status(), &Status::On);
        assert!(!registration.busy());
    }

    #[test]
    fn tray_start_1417b_tray_off_queues_removal_behind_initial_inspection() {
        let reg = FakeRegistry::new(Some(OWN));
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.startup_registration =
            Registration::spawn(environment(), reg, |_| Presence::Present, &ctx, true).unwrap();
        // OFF can arrive without any tray controller (e.g. during a settings
        // restore); it must still reach the one registration owner.
        app.settings.minimize_to_tray_on_close = false;
        assert!(app.tray_controller.is_none());
        app.sync_tray_with_settings(&ctx);
        app.sync_tray_with_settings(&ctx);
        assert!(receive(&mut app.startup_registration).is_none());
        assert_eq!(app.startup_registration.status(), &Status::On);
        assert!(app.startup_registration.busy());
        assert!(receive(&mut app.startup_registration).is_none());
        assert_eq!(app.startup_registration.status(), &Status::Off);
        assert!(!app.startup_registration.busy());
    }
}

#[cfg(all(test, windows))]
#[test]
fn registration_failure_keeps_stage_and_os_code() {
    let (_, lines) = crate::logger::capture_for_test(|| {
        for stage in ["read", "write", "remove"] {
            registry_error(stage, std::io::Error::from_raw_os_error(5));
        }
    });
    assert_eq!(lines.len(), 3);
    for (line, stage) in lines.iter().zip(["read", "write", "remove"]) {
        assert!(line.contains(&format!("stage={stage}")));
        assert!(line.contains("kind=PermissionDenied"));
        assert!(line.contains("os=Some(5)"));
    }
}
