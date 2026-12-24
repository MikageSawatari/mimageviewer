//! Process-start icon choice and allocation-scoped taskbar relaunch properties.
//! Settings changes only persist a choice for the next process. Neither the
//! window icon writer (eframe) nor the tray receives live replacement commands.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};

use crate::app_icon_palette::{APP_ICON_PALETTE, AppIconEntry};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum AppIconColor {
    Sky = 1,
    Green,
    Orange,
    Navy,
    Teal,
    Graphite,
    // serde(other) must be last; discriminants index the single palette table.
    #[default]
    #[serde(other)]
    Pink = 0,
}

impl AppIconColor {
    pub const ALL: [Self; 7] = [
        Self::Pink,
        Self::Sky,
        Self::Green,
        Self::Orange,
        Self::Navy,
        Self::Teal,
        Self::Graphite,
    ];

    fn entry(self) -> &'static AppIconEntry {
        &APP_ICON_PALETTE[self as usize]
    }

    pub fn key(self) -> &'static str {
        self.entry().key
    }

    pub fn display_name(self) -> &'static str {
        self.entry().display_name
    }

    pub fn resource_id(self) -> u16 {
        self.entry().resource_id
    }

    pub fn png_bytes(self) -> &'static [u8] {
        self.entry().png_bytes
    }

    fn icon_data(self) -> egui::IconData {
        let image = image::load_from_memory(self.png_bytes())
            .expect("embedded app icon PNG")
            .into_rgba8();
        let (width, height) = image.dimensions();
        egui::IconData {
            rgba: image.into_raw(),
            width,
            height,
        }
    }
}

const INSTALLED_APP_ID: &str = "MikageSawatari.mImageViewer";
pub(crate) const FAILURE_MESSAGE: &str = "タスクバーのピン留め用の情報を設定できませんでした";

pub(crate) struct RelaunchTarget {
    path: PathBuf,
    via_launcher: bool,
}

impl RelaunchTarget {
    pub(crate) fn resolve() -> Result<Self, String> {
        Ok(Self {
            path: crate::explorer_integration::app_executable_path()?,
            via_launcher: std::env::var_os(crate::explorer_integration::LAUNCHER_EXE_ENV_VAR)
                .is_some_and(|path| !path.is_empty()),
        })
    }

    fn app_id(&self, color: AppIconColor) -> String {
        let mut id = if self.via_launcher {
            INSTALLED_APP_ID.to_owned()
        } else {
            use sha2::{Digest, Sha256};
            let normalized = crate::path_key::normalize_keep_drive(
                &crate::path_key::lexical_normalize(&self.path),
            );
            let hash = Sha256::digest(normalized.as_bytes());
            format!(
                "{INSTALLED_APP_ID}.P{:02x}{:02x}{:02x}{:02x}",
                hash[0], hash[1], hash[2], hash[3]
            )
        };
        if let Some(suffix) = color.entry().app_id_suffix {
            id.push('.');
            id.push_str(suffix);
        }
        id
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RelaunchProperties {
    command: String,
    display_name: String,
    icon_resource: String,
    app_id: String,
}

impl RelaunchProperties {
    fn new(color: AppIconColor, target: &RelaunchTarget) -> Self {
        Self {
            command: format!("\"{}\"", target.path.display()),
            display_name: "mImageViewer".into(),
            icon_resource: format!("{},-{}", target.path.display(), color.resource_id()),
            app_id: target.app_id(color),
        }
    }

    fn ordered_values(&self) -> [(Property, &str); 4] {
        [
            (Property::Command, &self.command),
            (Property::DisplayName, &self.display_name),
            (Property::IconResource, &self.icon_resource),
            (Property::Id, &self.app_id),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Property {
    Command,
    DisplayName,
    IconResource,
    Id,
}

trait PropertyStore {
    fn set(&self, property: Property, value: Option<&str>) -> Result<(), String>;
}

trait ShellApi: Send + Sync {
    fn set_process_id(&self, id: &str) -> Result<(), String>;
    fn window_store(&self, hwnd: isize) -> Result<Box<dyn PropertyStore>, String>;
}

// 0 = no failure, 1 = one pending notice, 2 = notice drained. Later failures
// still log but cannot enqueue another notice, including after the first drain.
struct FailureReporter {
    notice: AtomicU8,
    log: Box<dyn Fn(&str) + Send + Sync>,
}

impl FailureReporter {
    fn new(log: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self {
            notice: AtomicU8::new(0),
            log: Box::new(log),
        }
    }

    fn report(&self, error: &str) {
        (self.log)(error);
        let _ = self
            .notice
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire);
    }

    fn take_notice(&self) -> bool {
        self.notice
            .compare_exchange(1, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

struct ProcessIcon {
    color: AppIconColor,
    icon: egui::IconData,
    relaunch: Option<RelaunchProperties>,
}

impl ProcessIcon {
    // Tests supply a local shell and reporter; they never initialize PROCESS or
    // change the test executable's actual process identity.
    fn initialize(
        color: AppIconColor,
        target: Result<RelaunchTarget, String>,
        native: &dyn ShellApi,
        failures: &FailureReporter,
    ) -> Self {
        let relaunch = match target {
            Ok(target) => {
                let properties = RelaunchProperties::new(color, &target);
                if let Err(error) = native.set_process_id(&properties.app_id) {
                    failures.report(&error);
                }
                Some(properties)
            }
            Err(error) => {
                failures.report(&error);
                None
            }
        };
        Self {
            color,
            icon: color.icon_data(),
            relaunch,
        }
    }

    fn tray_rgba(&self) -> (Vec<u8>, u32, u32) {
        (self.icon.rgba.clone(), self.icon.width, self.icon.height)
    }
}

struct ProcessState {
    icon: Arc<ProcessIcon>,
    native: Arc<dyn ShellApi>,
    failures: Arc<FailureReporter>,
}

static PROCESS: OnceLock<ProcessState> = OnceLock::new();

pub(crate) fn init_process(color: AppIconColor, relaunch: Result<RelaunchTarget, String>) {
    PROCESS.get_or_init(|| {
        let native: Arc<dyn ShellApi> = Arc::new(native::NativeShell);
        let failures = Arc::new(FailureReporter::new(|error| {
            crate::logger::log(format!("app-icon: {error}"));
        }));
        let icon = Arc::new(ProcessIcon::initialize(
            color, relaunch, &*native, &failures,
        ));
        ProcessState {
            icon,
            native,
            failures,
        }
    });
}

pub fn process_color() -> AppIconColor {
    PROCESS
        .get()
        .map_or(AppIconColor::Pink, |state| state.icon.color)
}

pub(crate) fn process_icon_data() -> egui::IconData {
    PROCESS.get().map_or_else(
        || AppIconColor::Pink.icon_data(),
        |state| state.icon.icon.clone(),
    )
}

pub(crate) fn process_tray_rgba() -> (Vec<u8>, u32, u32) {
    PROCESS.get().map_or_else(
        || {
            let icon = AppIconColor::Pink.icon_data();
            (icon.rgba, icon.width, icon.height)
        },
        |state| state.icon.tray_rgba(),
    )
}

pub(crate) fn take_failure_notice() -> bool {
    PROCESS
        .get()
        .is_some_and(|state| state.failures.take_notice())
}

#[cfg(windows)]
pub(crate) struct AppIconListener {
    icon: Arc<ProcessIcon>,
    native: Arc<dyn ShellApi>,
    failures: Arc<FailureReporter>,
}

#[cfg(windows)]
impl AppIconListener {
    pub(crate) fn for_process() -> Self {
        let state = PROCESS
            .get()
            .expect("app icon initialized before native windows");
        Self {
            icon: state.icon.clone(),
            native: state.native.clone(),
            failures: state.failures.clone(),
        }
    }

    fn install(
        &self,
        hwnd: Option<isize>,
    ) -> Box<dyn eframe::native_window_input::NativeWindowInputLease> {
        let Some(hwnd) = hwnd else {
            self.failures
                .report("native window allocation has no Windows HWND");
            return Box::new(AppIconLease::Retired);
        };
        // Retain the cleanup owner even if opening the store or any SetValue
        // fails. Retirement attempts all four VT_EMPTY writes without retrying.
        let lease = AppIconLease::Installed {
            hwnd,
            native: self.native.clone(),
            failures: self.failures.clone(),
        };
        if let Some(properties) = &self.icon.relaunch {
            let result = self.native.window_store(hwnd).and_then(|store| {
                for (property, value) in properties.ordered_values() {
                    store.set(property, Some(value))?;
                }
                Ok(())
            });
            if let Err(error) = result {
                self.failures.report(&error);
            }
        }
        Box::new(lease)
    }
}

#[cfg(windows)]
enum AppIconLease {
    Installed {
        hwnd: isize,
        native: Arc<dyn ShellApi>,
        failures: Arc<FailureReporter>,
    },
    Retired,
}

#[cfg(windows)]
impl eframe::native_window_input::NativeWindowInputLease for AppIconLease {
    fn retire(&mut self) {
        let Self::Installed {
            hwnd,
            native,
            failures,
        } = std::mem::replace(self, Self::Retired)
        else {
            return;
        };
        match native.window_store(hwnd) {
            Ok(store) => {
                for property in [
                    Property::Id,
                    Property::Command,
                    Property::DisplayName,
                    Property::IconResource,
                ] {
                    if let Err(error) = store.set(property, None) {
                        failures.report(&error);
                    }
                }
            }
            Err(error) => failures.report(&error),
        }
    }
}

/// One backend subscriber preserves the input subscriber's exact result and
/// reporting contract, while owning the icon properties for the same lifetime.
#[cfg(windows)]
pub(crate) struct NativeWindowListener {
    key_input: Arc<dyn eframe::native_window_input::NativeWindowInputListener>,
    app_icon: AppIconListener,
}

#[cfg(windows)]
impl NativeWindowListener {
    pub(crate) fn for_process() -> Self {
        Self {
            key_input: Arc::new(crate::key_input::NativeKeyInputListener),
            app_icon: AppIconListener::for_process(),
        }
    }
}

#[cfg(windows)]
impl eframe::native_window_input::NativeWindowInputListener for NativeWindowListener {
    fn install(
        &self,
        allocation: eframe::native_window_input::NativeWindowAllocation,
    ) -> Result<Box<dyn eframe::native_window_input::NativeWindowInputLease>, String> {
        let key_input = self.key_input.install(allocation);
        let mut app_icon = self.app_icon.install(allocation.windows_hwnd);
        match key_input {
            Ok(key_input) => Ok(Box::new(NativeWindowLease(Some((app_icon, key_input))))),
            Err(error) => {
                app_icon.retire();
                // Input reports inside its own install and eframe logs the Err.
                // Do not report, wrap, or swallow it in this subscriber.
                Err(error)
            }
        }
    }
}

#[cfg(windows)]
type BackendLease = Box<dyn eframe::native_window_input::NativeWindowInputLease>;

#[cfg(windows)]
struct NativeWindowLease(Option<(BackendLease, BackendLease)>);

#[cfg(windows)]
impl eframe::native_window_input::NativeWindowInputLease for NativeWindowLease {
    fn retire(&mut self) {
        if let Some((mut app_icon, mut key_input)) = self.0.take() {
            app_icon.retire();
            key_input.retire();
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use windows::Win32::Foundation::{HWND, PROPERTYKEY};
    use windows::Win32::Storage::EnhancedStorage::{
        PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand,
        PKEY_AppUserModel_RelaunchDisplayNameResource, PKEY_AppUserModel_RelaunchIconResource,
    };
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreForWindow,
    };
    use windows::Win32::UI::Shell::{SHStrDupW, SetCurrentProcessExplicitAppUserModelID};
    use windows::core::HSTRING;

    pub(super) struct NativeShell;
    struct Store(IPropertyStore);

    impl ShellApi for NativeShell {
        fn set_process_id(&self, id: &str) -> Result<(), String> {
            // SAFETY: owned, NUL-terminated UTF-16 remains alive for the call.
            unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(id)) }
                .map_err(|e| format!("SetCurrentProcessExplicitAppUserModelID: {e}"))
        }

        fn window_store(&self, hwnd: isize) -> Result<Box<dyn PropertyStore>, String> {
            // SAFETY: the backend's allocation lease keeps this HWND alive;
            // this COM pointer is used and dropped on the callback thread.
            let store =
                unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(HWND(hwnd as *mut _)) }
                    .map_err(|e| format!("SHGetPropertyStoreForWindow hwnd=0x{hwnd:x}: {e}"))?;
            Ok(Box::new(Store(store)))
        }
    }

    impl PropertyStore for Store {
        fn set(&self, property: Property, value: Option<&str>) -> Result<(), String> {
            let key: PROPERTYKEY = match property {
                Property::Command => PKEY_AppUserModel_RelaunchCommand,
                Property::DisplayName => PKEY_AppUserModel_RelaunchDisplayNameResource,
                Property::IconResource => PKEY_AppUserModel_RelaunchIconResource,
                Property::Id => PKEY_AppUserModel_ID,
            };
            let mut variant = PROPVARIANT::default(); // VT_EMPTY on retirement.
            if let Some(value) = value {
                // SAFETY: SHStrDupW allocates the string with CoTaskMemAlloc.
                // PROPVARIANT owns it after assignment and PropVariantClear
                // (its Drop) frees it. SetValue copies the value synchronously.
                let text = unsafe { SHStrDupW(&HSTRING::from(value)) }
                    .map_err(|e| format!("SHStrDupW {property:?}: {e}"))?;
                unsafe {
                    (*variant.Anonymous.Anonymous).vt = VT_LPWSTR;
                    (*variant.Anonymous.Anonymous).Anonymous.pwszVal = text;
                }
            }
            // SAFETY: key and typed variant remain alive throughout SetValue.
            // SetValue applies window properties immediately; no Commit needed.
            unsafe { self.0.SetValue(&key, &variant) }
                .map_err(|e| format!("IPropertyStore::SetValue {property:?}: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn installer_shortcut_ids_match_default_pink() {
        let installer = include_str!("../installer/mimageviewer.iss");
        let target = RelaunchTarget {
            path: PathBuf::from("C:/mIV/mimageviewer.exe"),
            via_launcher: true,
        };
        assert_eq!(target.app_id(AppIconColor::default()), INSTALLED_APP_ID);
        let icons = installer
            .lines()
            .skip_while(|line| line.trim() != "[Icons]")
            .skip(1)
            .take_while(|line| !line.trim().starts_with('['))
            .collect::<Vec<_>>();
        for name in [r"{group}\{#MyAppName}", r"{autodesktop}\{#MyAppName}"] {
            let prefix = format!("Name: \"{name}\";");
            let lines = icons
                .iter()
                .filter(|line| line.starts_with(&prefix))
                .collect::<Vec<_>>();
            assert_eq!(lines.len(), 1, "{name}");
            let ids = lines[0]
                .split(';')
                .filter_map(|field| field.trim().strip_prefix("AppUserModelID:").map(str::trim))
                .collect::<Vec<_>>();
            assert_eq!(ids, [format!("\"{INSTALLED_APP_ID}\"")]);
        }
        let uninstall = icons
            .iter()
            .filter(|line| line.contains("{uninstallexe}"))
            .collect::<Vec<_>>();
        assert_eq!(uninstall.len(), 1);
        assert!(!uninstall[0].contains("AppUserModelID:"));
    }

    use super::*;
    use std::sync::Mutex;

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Call {
        ProcessId(String),
        Open(isize),
        Set(isize, Property, Option<String>),
        IconLog(String),
        KeyInstall(isize),
        KeyRetire(isize),
        KeyLog,
        KeyNotice,
    }

    type Calls = Arc<Mutex<Vec<Call>>>;

    #[derive(Clone, Default)]
    struct FakeShell {
        calls: Calls,
        fail_process: bool,
        fail_open: bool,
        fail_set: Option<Property>,
        fail_clear: Option<Property>,
    }

    impl PropertyStore for (FakeShell, isize) {
        fn set(&self, property: Property, value: Option<&str>) -> Result<(), String> {
            self.0.calls.lock().unwrap().push(Call::Set(
                self.1,
                property,
                value.map(str::to_owned),
            ));
            if if value.is_some() {
                self.0.fail_set
            } else {
                self.0.fail_clear
            } == Some(property)
            {
                Err(format!("injected SetValue {property:?}"))
            } else {
                Ok(())
            }
        }
    }

    impl ShellApi for FakeShell {
        fn set_process_id(&self, id: &str) -> Result<(), String> {
            self.calls.lock().unwrap().push(Call::ProcessId(id.into()));
            if self.fail_process {
                Err("injected process ID failure".into())
            } else {
                Ok(())
            }
        }

        fn window_store(&self, hwnd: isize) -> Result<Box<dyn PropertyStore>, String> {
            self.calls.lock().unwrap().push(Call::Open(hwnd));
            if self.fail_open {
                Err("injected property store failure".into())
            } else {
                Ok(Box::new((self.clone(), hwnd)))
            }
        }
    }

    fn target(path: &str, via_launcher: bool) -> RelaunchTarget {
        RelaunchTarget {
            path: PathBuf::from(path),
            via_launcher,
        }
    }

    fn reporter(calls: &Calls) -> Arc<FailureReporter> {
        let calls = calls.clone();
        Arc::new(FailureReporter::new(move |error| {
            calls.lock().unwrap().push(Call::IconLog(error.into()));
        }))
    }

    #[test]
    fn app_icon_color_shipped_ids_keys_and_serde_are_fixed() {
        assert_eq!(AppIconColor::default(), AppIconColor::Pink);
        let expected = [
            ("pink", 1, None),
            ("sky", 2001, Some("Sky")),
            ("green", 2002, Some("Green")),
            ("orange", 2003, Some("Orange")),
            ("navy", 2004, Some("Navy")),
            ("teal", 2005, Some("Teal")),
            ("graphite", 2006, Some("Graphite")),
        ];
        assert_eq!(APP_ICON_PALETTE.len(), expected.len());
        for (color, (key, id, suffix)) in AppIconColor::ALL.into_iter().zip(expected) {
            assert_eq!((color.key(), color.resource_id()), (key, id));
            assert_eq!(color.entry().app_id_suffix, suffix);
            assert!(!color.display_name().is_empty());
            let json = serde_json::to_string(&color).unwrap();
            assert_eq!(json, format!("\"{key}\""));
            assert_eq!(serde_json::from_str::<AppIconColor>(&json).unwrap(), color);
            let icon = color.icon_data();
            assert_eq!(
                (icon.width, icon.height, icon.rgba.len()),
                (256, 256, 256 * 256 * 4)
            );
        }
        assert_eq!(
            AppIconColor::Pink.png_bytes(),
            include_bytes!("../assets/icon.png")
        );
    }

    #[test]
    fn app_icon_process_identity_is_deterministic_and_path_scoped() {
        let expected = [
            (
                AppIconColor::Pink,
                "MikageSawatari.mImageViewer",
                "MikageSawatari.mImageViewer.P81dd5e5d",
            ),
            (
                AppIconColor::Sky,
                "MikageSawatari.mImageViewer.Sky",
                "MikageSawatari.mImageViewer.P81dd5e5d.Sky",
            ),
            (
                AppIconColor::Green,
                "MikageSawatari.mImageViewer.Green",
                "MikageSawatari.mImageViewer.P81dd5e5d.Green",
            ),
            (
                AppIconColor::Orange,
                "MikageSawatari.mImageViewer.Orange",
                "MikageSawatari.mImageViewer.P81dd5e5d.Orange",
            ),
            (
                AppIconColor::Navy,
                "MikageSawatari.mImageViewer.Navy",
                "MikageSawatari.mImageViewer.P81dd5e5d.Navy",
            ),
            (
                AppIconColor::Teal,
                "MikageSawatari.mImageViewer.Teal",
                "MikageSawatari.mImageViewer.P81dd5e5d.Teal",
            ),
            (
                AppIconColor::Graphite,
                "MikageSawatari.mImageViewer.Graphite",
                "MikageSawatari.mImageViewer.P81dd5e5d.Graphite",
            ),
        ];
        let mut ids = std::collections::HashSet::new();
        for (color, installed, portable) in expected {
            let installed_id = target(r"C:\Program Files\mIV\mimageviewer.exe", true).app_id(color);
            let portable_id = target(r"C:\portable\mIV.exe", false).app_id(color);
            assert_eq!(installed_id, installed);
            assert_eq!(portable_id, portable);
            assert_eq!(target(r"D:\mIV.exe", true).app_id(color), installed);
            assert_eq!(target("c:/portable/miv.exe", false).app_id(color), portable);
            assert_ne!(
                target(r"D:\portable\mIV.exe", false).app_id(color),
                portable
            );
            let hash = portable_id
                .strip_prefix("MikageSawatari.mImageViewer.P")
                .unwrap()
                .split('.')
                .next()
                .unwrap();
            assert_eq!(hash, "81dd5e5d", "the path hash must not depend on color");
            assert_eq!(hash.len(), 8);
            assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
            for id in [installed_id, portable_id] {
                assert!(id.encode_utf16().count() <= 128);
                assert!(!id.chars().any(char::is_whitespace));
                assert!(
                    ids.insert(id),
                    "each color and launch mode needs a distinct ID"
                );
            }
        }
        assert_eq!(ids.len(), 14);
    }

    #[test]
    fn app_icon_process_and_relaunch_ids_match_for_every_color_and_launch_mode() {
        for via_launcher in [true, false] {
            for color in AppIconColor::ALL {
                let native = FakeShell::default();
                let failures = reporter(&native.calls);
                let process = ProcessIcon::initialize(
                    color,
                    Ok(target(r"C:\portable\mIV.exe", via_launcher)),
                    &native,
                    &failures,
                );
                let properties = process.relaunch.unwrap();
                assert_eq!(
                    native.calls.lock().unwrap().as_slice(),
                    &[Call::ProcessId(properties.app_id.clone())],
                    "initialize must set the process ID once using the relaunch ID"
                );
                assert_eq!(
                    properties.ordered_values()[3],
                    (Property::Id, properties.app_id.as_str())
                );
                assert!(!failures.take_notice());
            }
        }
    }

    #[test]
    fn app_icon_relaunch_values_quote_only_the_executable() {
        let properties = RelaunchProperties::new(
            AppIconColor::Orange,
            &target(r"C:\Program Files\mIV\mimageviewer.exe", true),
        );
        assert_eq!(
            properties.command,
            r#""C:\Program Files\mIV\mimageviewer.exe""#
        );
        assert_eq!(
            properties.icon_resource,
            r"C:\Program Files\mIV\mimageviewer.exe,-2003"
        );
        assert_eq!(properties.display_name, "mImageViewer");
        assert_eq!(properties.app_id, "MikageSawatari.mImageViewer.Orange");
        assert_eq!(
            properties.ordered_values().map(|(p, _)| p),
            [
                Property::Command,
                Property::DisplayName,
                Property::IconResource,
                Property::Id
            ]
        );
    }

    #[test]
    fn app_icon_settings_override_precedes_process_initialization() {
        let mut settings = crate::settings::Settings::default();
        let request = std::ffi::OsString::from(r#"{"app_icon_color":"teal"}"#);
        crate::settings_override::apply(&mut settings, &request, true).unwrap();
        let native = FakeShell::default();
        let failures = reporter(&native.calls);
        let process = ProcessIcon::initialize(
            settings.app_icon_color,
            Ok(target(r"C:\mIV.exe", false)),
            &native,
            &failures,
        );
        assert_eq!(process.color, AppIconColor::Teal);
        let properties = process.relaunch.unwrap();
        assert!(properties.icon_resource.ends_with(",-2005"));
        assert!(properties.app_id.ends_with(".Teal"));
        assert_eq!(
            native.calls.lock().unwrap().as_slice(),
            &[Call::ProcessId(properties.app_id)]
        );
        assert!(!failures.take_notice());

        // Guard the actual startup wiring as well as the injected initializer:
        // non-GUI worker exits precede this point; every GUI mode passes here.
        let source = include_str!("lib.rs");
        let applied = source
            .find("match settings_override::apply(&mut saved")
            .unwrap();
        let frozen = source
            .find("app_icon::init_process(saved.app_icon_color")
            .unwrap();
        let loaded = source
            .find("let icon = Arc::new(startup_operation(")
            .unwrap();
        assert!(applied < frozen && frozen < loaded);
    }

    #[test]
    fn app_icon_saved_color_does_not_change_process_properties_or_recreated_tray() {
        let mut settings = crate::settings::Settings::default();
        settings.app_icon_color = AppIconColor::Sky;
        let native = FakeShell::default();
        let failures = reporter(&native.calls);
        let process = ProcessIcon::initialize(
            settings.app_icon_color,
            Ok(target(r"C:\mIV.exe", true)),
            &native,
            &failures,
        );
        let properties = process.relaunch.clone();
        let first_tray = process.tray_rgba();

        settings.app_icon_color = AppIconColor::Green;
        let saved = serde_json::to_string(&settings).unwrap();
        let settings: crate::settings::Settings = serde_json::from_str(&saved).unwrap();
        assert_eq!(settings.app_icon_color, AppIconColor::Green);
        // The same owner supplies every tray creation, including OFF -> ON.
        let after_off_on = process.tray_rgba();
        assert_eq!(first_tray, after_off_on);
        assert_eq!(process.icon.rgba, first_tray.0);
        assert_ne!(first_tray.0, AppIconColor::Green.icon_data().rgba);
        assert_eq!(process.color, AppIconColor::Sky);
        assert_eq!(process.relaunch, properties);
        assert_eq!(
            native.calls.lock().unwrap().len(),
            1,
            "saving must make no native calls"
        );
        let tray_source = include_str!("tray.rs");
        assert!(tray_source.contains("Some(crate::app_icon::process_tray_rgba())"));
    }

    #[test]
    fn app_icon_failures_log_each_error_and_notify_once_after_drain() {
        let native = FakeShell {
            fail_process: true,
            ..Default::default()
        };
        let failures = reporter(&native.calls);
        let process = ProcessIcon::initialize(
            AppIconColor::Navy,
            Ok(target(r"C:\mIV.exe", true)),
            &native,
            &failures,
        );
        assert_eq!(process.color, AppIconColor::Navy);
        assert!(process.relaunch.is_some());
        assert!(failures.take_notice());
        failures.report("second failure");
        assert!(!failures.take_notice());
        assert_eq!(
            native
                .calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| matches!(call, Call::IconLog(_)))
                .count(),
            2
        );
    }

    #[test]
    fn app_icon_target_failure_keeps_the_selected_window_and_tray_color() {
        let native = FakeShell::default();
        let failures = reporter(&native.calls);
        let process = ProcessIcon::initialize(
            AppIconColor::Graphite,
            Err("missing executable path".into()),
            &native,
            &failures,
        );
        assert!(process.relaunch.is_none());
        assert_eq!(
            process.tray_rgba().0,
            AppIconColor::Graphite.icon_data().rgba
        );
        assert_eq!(
            native.calls.lock().unwrap().as_slice(),
            &[Call::IconLog("missing executable path".into())]
        );
        assert!(failures.take_notice());
        assert!(!failures.take_notice());
    }

    #[cfg(windows)]
    mod windows_tests {
        use super::*;
        use eframe::native_window_input::{
            NativeWindowAllocation, NativeWindowId, NativeWindowInputLease,
            NativeWindowInputListener,
        };

        struct FakeKey {
            calls: Calls,
            fail: bool,
        }
        struct FakeKeyLease {
            calls: Calls,
            hwnd: isize,
        }

        impl NativeWindowInputListener for FakeKey {
            fn install(&self, allocation: NativeWindowAllocation) -> Result<BackendLease, String> {
                let hwnd = allocation.windows_hwnd.unwrap();
                let mut calls = self.calls.lock().unwrap();
                calls.push(Call::KeyInstall(hwnd));
                if self.fail {
                    calls.extend([Call::KeyLog, Call::KeyNotice]);
                    Err("key-input unchanged error".into())
                } else {
                    Ok(Box::new(FakeKeyLease {
                        calls: self.calls.clone(),
                        hwnd,
                    }))
                }
            }
        }

        impl NativeWindowInputLease for FakeKeyLease {
            fn retire(&mut self) {
                self.calls.lock().unwrap().push(Call::KeyRetire(self.hwnd));
            }
        }

        fn listener(native: &FakeShell, key_failure: bool) -> NativeWindowListener {
            let failures = reporter(&native.calls);
            let icon = Arc::new(ProcessIcon::initialize(
                AppIconColor::Orange,
                Ok(target(r"C:\mIV.exe", true)),
                native,
                &failures,
            ));
            native.calls.lock().unwrap().clear();
            NativeWindowListener {
                key_input: Arc::new(FakeKey {
                    calls: native.calls.clone(),
                    fail: key_failure,
                }),
                app_icon: AppIconListener {
                    icon,
                    native: Arc::new(native.clone()),
                    failures,
                },
            }
        }

        fn allocation(
            ctx: &egui::Context,
            viewport_id: egui::ViewportId,
            hwnd: isize,
        ) -> NativeWindowAllocation {
            NativeWindowAllocation {
                viewport_id,
                registration: ctx.viewport_registration(viewport_id).unwrap(),
                window_id: NativeWindowId::from(hwnd as u64),
                windows_hwnd: Some(hwnd),
            }
        }

        fn clears(hwnd: isize) -> Vec<Call> {
            [
                Property::Id,
                Property::Command,
                Property::DisplayName,
                Property::IconResource,
            ]
            .map(|key| Call::Set(hwnd, key, None))
            .to_vec()
        }

        #[test]
        fn app_icon_listener_success_sets_in_order_and_retires_icon_before_input_once() {
            let native = FakeShell::default();
            let listener = listener(&native, false);
            let ctx = egui::Context::default();
            let mut lease = listener
                .install(allocation(&ctx, egui::ViewportId::ROOT, 11))
                .unwrap();
            let properties = listener.app_icon.icon.relaunch.as_ref().unwrap();
            let mut expected = vec![Call::KeyInstall(11), Call::Open(11)];
            expected.extend(
                properties
                    .ordered_values()
                    .map(|(p, v)| Call::Set(11, p, Some(v.into()))),
            );
            expected.push(Call::Open(11));
            expected.extend(clears(11));
            expected.push(Call::KeyRetire(11));
            lease.retire();
            lease.retire();
            assert_eq!(*native.calls.lock().unwrap(), expected);
            assert!(!listener.app_icon.failures.take_notice());
        }

        #[test]
        fn app_icon_listener_failure_combinations_preserve_key_result_and_reporting() {
            for key_failure in [false, true] {
                for icon_failure in [false, true] {
                    let native = FakeShell {
                        fail_set: icon_failure.then_some(Property::IconResource),
                        ..Default::default()
                    };
                    let listener = listener(&native, key_failure);
                    let ctx = egui::Context::default();
                    let result = listener.install(allocation(&ctx, egui::ViewportId::ROOT, 21));
                    match result {
                        Ok(mut lease) => {
                            assert!(!key_failure);
                            lease.retire();
                            lease.retire();
                        }
                        Err(error) => {
                            assert!(key_failure);
                            assert_eq!(error, "key-input unchanged error");
                        }
                    }
                    let calls = native.calls.lock().unwrap().clone();
                    assert_eq!(calls.first(), Some(&Call::KeyInstall(21)));
                    let count = |predicate: fn(&Call) -> bool| {
                        calls.iter().filter(|c| predicate(c)).count()
                    };
                    assert_eq!(
                        count(|c| matches!(c, Call::KeyLog)),
                        usize::from(key_failure)
                    );
                    assert_eq!(
                        count(|c| matches!(c, Call::KeyNotice)),
                        usize::from(key_failure)
                    );
                    assert_eq!(
                        count(|c| matches!(c, Call::IconLog(_))),
                        usize::from(icon_failure)
                    );
                    assert_eq!(
                        count(|c| matches!(c, Call::KeyRetire(_))),
                        usize::from(!key_failure)
                    );
                    let actual_clears: Vec<_> = calls
                        .into_iter()
                        .filter(|c| matches!(c, Call::Set(_, _, None)))
                        .collect();
                    assert_eq!(
                        actual_clears,
                        clears(21),
                        "even failed input/property installation owns cleanup"
                    );
                    assert_eq!(listener.app_icon.failures.take_notice(), icon_failure);
                    assert!(!listener.app_icon.failures.take_notice());
                    // More windows can fail, but cannot duplicate the process notice.
                    let second = listener.install(allocation(&ctx, egui::ViewportId::ROOT, 22));
                    if let Ok(mut lease) = second {
                        lease.retire();
                    }
                    assert!(!listener.app_icon.failures.take_notice());
                }
            }
        }

        #[test]
        fn app_icon_listener_each_partial_install_cleans_all_properties() {
            for property in [
                Property::Command,
                Property::DisplayName,
                Property::IconResource,
                Property::Id,
            ] {
                let native = FakeShell {
                    fail_set: Some(property),
                    ..Default::default()
                };
                let listener = listener(&native, false);
                let ctx = egui::Context::default();
                let mut lease = listener
                    .install(allocation(&ctx, egui::ViewportId::ROOT, 31))
                    .unwrap();
                lease.retire();
                let actual: Vec<_> = native
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|c| matches!(c, Call::Set(_, _, None)))
                    .cloned()
                    .collect();
                assert_eq!(actual, clears(31));
                assert!(listener.app_icon.failures.take_notice());
                assert!(!listener.app_icon.failures.take_notice());
            }
        }

        #[test]
        fn app_icon_listener_store_failure_is_nonfatal_and_retire_failure_has_no_retry() {
            let ctx = egui::Context::default();
            for fail_open in [true, false] {
                let native = FakeShell {
                    fail_open,
                    fail_clear: (!fail_open).then_some(Property::Id),
                    ..Default::default()
                };
                let listener = listener(&native, false);
                let mut lease = listener
                    .install(allocation(&ctx, egui::ViewportId::ROOT, 41))
                    .unwrap();
                lease.retire();
                lease.retire();
                let calls = native.calls.lock().unwrap();
                assert_eq!(
                    calls.iter().filter(|c| matches!(c, Call::Open(_))).count(),
                    2
                );
                assert_eq!(
                    calls
                        .iter()
                        .filter(|c| matches!(c, Call::IconLog(_)))
                        .count(),
                    if fail_open { 2 } else { 1 }
                );
                assert_eq!(calls.last(), Some(&Call::KeyRetire(41)));
                if !fail_open {
                    assert_eq!(
                        calls
                            .iter()
                            .filter(|c| matches!(c, Call::Set(_, _, None)))
                            .cloned()
                            .collect::<Vec<_>>(),
                        clears(41)
                    );
                }
                assert!(listener.app_icon.failures.take_notice());
                assert!(!listener.app_icon.failures.take_notice());
            }
        }

        #[test]
        fn app_icon_listener_root_child_recreate_close_exit_and_hwnd_reuse_are_scoped() {
            // Replay the backend's existing lifetime contract with fake native
            // calls. Registry tests separately cover publication/replay itself.
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            let child_id = egui::ViewportId::from_hash_of("app icon child");
            ctx.run_ui(Default::default(), |ui| {
                ui.ctx()
                    .show_viewport_deferred(child_id, Default::default(), |_, _| {});
            })
            .drop_without_applying_deltas();
            let native = FakeShell::default();
            let listener = listener(&native, false);
            let mut root = listener
                .install(allocation(&ctx, egui::ViewportId::ROOT, 51))
                .unwrap();
            let mut child = listener.install(allocation(&ctx, child_id, 52)).unwrap();
            child.retire(); // recreation retires before successor publication
            let mut successor = listener.install(allocation(&ctx, child_id, 52)).unwrap();
            let before_late_retire = native.calls.lock().unwrap().len();
            child.retire();
            assert_eq!(native.calls.lock().unwrap().len(), before_late_retire);
            successor.retire(); // close
            root.retire(); // exit
            let calls = native.calls.lock().unwrap();
            assert_eq!(
                calls
                    .iter()
                    .filter(|c| matches!(c, Call::KeyInstall(_)))
                    .cloned()
                    .collect::<Vec<_>>(),
                [
                    Call::KeyInstall(51),
                    Call::KeyInstall(52),
                    Call::KeyInstall(52)
                ]
            );
            assert_eq!(
                calls
                    .iter()
                    .filter(|c| matches!(c, Call::KeyRetire(_)))
                    .cloned()
                    .collect::<Vec<_>>(),
                [
                    Call::KeyRetire(52),
                    Call::KeyRetire(52),
                    Call::KeyRetire(51)
                ]
            );
            assert_eq!(
                calls
                    .iter()
                    .filter(|c| matches!(c, Call::Set(_, Property::Id, None)))
                    .count(),
                3
            );
            assert!(!listener.app_icon.failures.take_notice());
        }
    }
}

#[cfg(not(windows))]
mod native {
    use super::*;
    pub(super) struct NativeShell;
    impl ShellApi for NativeShell {
        fn set_process_id(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn window_store(&self, _: isize) -> Result<Box<dyn PropertyStore>, String> {
            Err("window properties require Windows".into())
        }
    }
}
