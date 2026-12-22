//! One immutable process-local notice for clearly broken builtin upscale output.
use super::ModelKind;
use super::model_catalog::UpscaleModelRef;
use super::runtime::directml::{self, DeviceQueryResult, RegistrationRoute};
use super::upscale::{FirstSuspectProvenance, LocalInferenceRoute, OutputCheckSummary};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

pub(crate) const DESCRIPTION: &str = "AI 補正 (アップスケール・ノイズ除去) の結果が崩れている可能性があります。mIV を終了して起動し直すと、直ることがあります。常駐しているときは、通知領域のアイコンから終了してください。ファイル名や画像は、報告用の文に含まれません。";
pub(crate) const CONTACTS: [(&str, &str); 2] =
    [("メール", "mikage@sawatari.info"), ("X", "@mikage")];
pub(crate) const REPORT_REQUEST: &str =
    "続けて起きるときは、下の文をコピーして、開発者へお知らせください。";

pub(crate) struct AiFailureReport {
    pub(crate) body: String,
}
#[derive(Default)]
pub(crate) struct NoticeState {
    started: AtomicBool,
    pub(crate) report: OnceLock<AiFailureReport>,
    context: OnceLock<egui::Context>,
}
static NOTICE: NoticeState = NoticeState {
    started: AtomicBool::new(false),
    report: OnceLock::new(),
    context: OnceLock::new(),
};
pub(crate) fn install(ctx: &egui::Context) {
    NOTICE.install(ctx);
}
pub(crate) fn report() -> Option<&'static AiFailureReport> {
    NOTICE.report.get()
}

#[cfg(test)]
type TestOffer = Box<dyn Fn(&OutputCheckSummary, UpscaleModelRef, u32, u32, u32)>;
#[cfg(test)]
thread_local! {
    pub(crate) static TEST_OFFER: std::cell::RefCell<Option<TestOffer>> = const { std::cell::RefCell::new(None) };
}
pub(crate) fn offer(
    summary: &OutputCheckSummary,
    model: UpscaleModelRef,
    scale: u32,
    width: u32,
    height: u32,
) {
    #[cfg(test)]
    if TEST_OFFER.with(|slot| {
        if let Some(offer) = slot.borrow().as_ref() {
            offer(summary, model, scale, width, height);
            true
        } else {
            false
        }
    }) {
        return;
    }
    let Some(m) = NOTICE.claim(summary, model, scale, width, height) else {
        return;
    };
    if let Err(error) = std::thread::Builder::new()
        .name("ai-failure-notice".into())
        .spawn(move || {
            NOTICE.publish(m, query_environment());
        })
    {
        crate::logger::log(format!(
            "[AI] failure notice worker could not start: {error}"
        ));
    }
}
impl NoticeState {
    pub(crate) fn install(&self, ctx: &egui::Context) {
        let _ = self.context.set(ctx.clone());
    }
    fn claim(
        &self,
        s: &OutputCheckSummary,
        model: UpscaleModelRef,
        scale: u32,
        width: u32,
        height: u32,
    ) -> Option<Measurements> {
        self.context.get()?;
        let UpscaleModelRef::Builtin(model) = model else {
            return None;
        };
        if !s.is_clear_failure()
            || self
                .started
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return None;
        }
        // No diagnostic strings, model paths or image names cross into the worker.
        Some(Measurements {
            model,
            scale,
            width,
            height,
            tiles: s.tiles,
            suspect: s.suspect,
            clear: s.clear_failure_tiles,
            cell: s.max_cell_diff,
            out_rough: s.max_out_rough,
            in_rough: s.paired_in_rough,
            nan: s.nan,
            provenance: s.first_suspect,
            device: s.device_query,
            uptime_seconds: crate::logger::elapsed_micros() / 1_000_000,
            detected: detection_time(),
        })
    }
    fn publish(&self, m: Measurements, environment: Environment) {
        let _ = self.report.set(format_report(m, environment));
        if let Some(ctx) = self.context.get() {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
    #[cfg(test)]
    pub(crate) fn offer_sync(
        &self,
        s: &OutputCheckSummary,
        model: UpscaleModelRef,
        scale: u32,
        width: u32,
        height: u32,
        query: impl FnOnce() -> Environment,
    ) -> bool {
        let Some(m) = self.claim(s, model, scale, width, height) else {
            return false;
        };
        self.publish(m, query());
        true
    }
}
struct Measurements {
    model: ModelKind,
    scale: u32,
    width: u32,
    height: u32,
    tiles: usize,
    suspect: usize,
    clear: usize,
    cell: f64,
    out_rough: f64,
    in_rough: f64,
    nan: u64,
    provenance: Option<FirstSuspectProvenance>,
    device: Option<DeviceQueryResult>,
    uptime_seconds: u64,
    detected: Option<[u16; 5]>,
}
#[derive(Default)]
pub(crate) struct Environment {
    windows: Option<WindowsVersion>,
    gpus: Vec<Gpu>,
    selected: Option<(u32, i32)>,
}
struct WindowsVersion {
    major: u32,
    minor: u32,
    build: u32,
    revision: Option<u32>,
    release: Option<(u32, u32)>,
}
struct Gpu {
    // Only DXGI Description is admitted as free-form environment text.
    description: String,
    luid: (u32, i32),
    index: u32,
    software: bool,
    driver: Option<u64>,
}

fn format_report(m: Measurements, env: Environment) -> AiFailureReport {
    use std::fmt::Write;
    let mut body = format!(
        "mIV {}: AI 補正の結果が崩れている可能性\n",
        env!("CARGO_PKG_VERSION")
    );
    let windows = env
        .windows
        .map(|v| {
            let name = if v.major == 10 && v.build >= 22000 {
                "11".into()
            } else {
                format!("{}.{}", v.major, v.minor)
            };
            let release = v
                .release
                .map(|(year, half)| format!(" {year}H{half}"))
                .unwrap_or_default();
            let revision = v
                .revision
                .map(|r| format!(".{r}"))
                .unwrap_or_else(|| ".不明".into());
            format!("Windows {name}{release} ({}{revision})", v.build)
        })
        .unwrap_or_else(|| "Windows 不明".into());
    let target = match m.provenance {
        Some(FirstSuspectProvenance::Local {
            target: RegistrationRoute::Selected(_),
            ..
        }) => env.selected,
        Some(FirstSuspectProvenance::Local {
            target: RegistrationRoute::OrtDefault,
            ..
        }) => env
            .gpus
            .iter()
            .find(|gpu| gpu.index == 0)
            .map(|gpu| gpu.luid),
        _ => None,
    };
    let method = match m.provenance {
        Some(FirstSuspectProvenance::TensorRt) => "TensorRT",
        Some(FirstSuspectProvenance::Local {
            target: RegistrationRoute::Selected(_) | RegistrationRoute::OrtDefault,
            ..
        }) => "DirectML",
        Some(FirstSuspectProvenance::Local {
            target: RegistrationRoute::Cpu,
            ..
        }) => "CPU",
        _ => "不明",
    };
    let gpu = env
        .gpus
        .iter()
        .find(|gpu| !gpu.software && Some(gpu.luid) == target);
    let headline_gpu = gpu
        .map(|gpu| {
            format!(
                "{} (ドライバ {})",
                gpu.description,
                driver_version(gpu.driver)
            )
        })
        .unwrap_or_else(|| "不明 (下の一覧)".into());
    let _ = writeln!(
        body,
        "GPU: {headline_gpu} / {method} / {} ({} 倍)",
        m.model.as_str(),
        m.scale
    );
    let _ = writeln!(
        body,
        "判定: 崩れ {}/{} タイル, cell {:.1}, rough {:.1}/{:.1}, nan {}",
        m.clear, m.tiles, m.cell, m.out_rough, m.in_rough, m.nan
    );
    let _ = writeln!(body, "---\n{windows}");
    let gpus: Vec<_> = env
        .gpus
        .iter()
        .filter(|gpu| !gpu.software)
        .map(|gpu| {
            let marker = if Some(gpu.luid) == target {
                " [DirectML の処理先]"
            } else {
                ""
            };
            format!(
                "{} ({}){marker}",
                gpu.description,
                driver_version(gpu.driver)
            )
        })
        .collect();
    let _ = writeln!(
        body,
        "この PC の GPU: {}",
        if gpus.is_empty() {
            "不明".into()
        } else {
            gpus.join(", ")
        }
    );
    let _ = writeln!(
        body,
        "画像の大きさ: {}x{} / 疑い {}/{} タイル",
        m.width, m.height, m.suspect, m.tiles
    );
    let provenance = match m.provenance {
        Some(FirstSuspectProvenance::TensorRt) => format!("{method} (経路 trt) / セッション trt"),
        Some(FirstSuspectProvenance::Local {
            serial, run, route, ..
        }) => {
            let session = serial
                .map(|s| format!("#{s} run={run}"))
                .unwrap_or_else(|| "不明".into());
            let route = match route {
                LocalInferenceRoute::DirectMl => "dml",
                LocalInferenceRoute::TrtFallbackDirectMl => "trt_fallback_dml",
                LocalInferenceRoute::Unknown => "不明",
            };
            format!("{method} (経路 {route}) / セッション {session}")
        }
        None => format!("{method} (経路 不明) / セッション 不明"),
    };
    let device = match m.device {
        Some(DeviceQueryResult::Hresult(code)) => device_status(code),
        Some(DeviceQueryResult::QueryFailed {
            hresult: Some(code),
            ..
        }) => format!("照会失敗 ({})", device_status(code)),
        _ => "不明".into(),
    };
    let _ = writeln!(
        body,
        "最初に疑いが出たタイル: {provenance} / GPU の状態 {device}"
    );
    let detected = m
        .detected
        .map(|[year, month, day, hour, minute]| {
            format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
        })
        .unwrap_or_else(|| "不明".into());
    let _ = write!(
        body,
        "起動からの時間: {} 時間 {} 分 / 検出した時刻: {detected}",
        m.uptime_seconds / 3600,
        m.uptime_seconds / 60 % 60
    );
    AiFailureReport { body }
}

fn driver_version(value: Option<u64>) -> String {
    value
        .map(|v| {
            format!(
                "{}.{}.{}.{}",
                v >> 48,
                (v >> 32) & 65535,
                (v >> 16) & 65535,
                v & 65535
            )
        })
        .unwrap_or_else(|| "不明".into())
}

fn device_status(code: i32) -> String {
    let name = match code as u32 {
        0 => "S_OK",
        0x887A0005 => "DXGI_ERROR_DEVICE_REMOVED",
        0x887A0006 => "DXGI_ERROR_DEVICE_HUNG",
        0x887A0007 => "DXGI_ERROR_DEVICE_RESET",
        0x887A0020 => "DXGI_ERROR_DRIVER_INTERNAL_ERROR",
        0x887A0001 => "DXGI_ERROR_INVALID_CALL",
        _ => "不明",
    };
    format!("0x{:08X} {name}", code as u32)
}

#[cfg(windows)]
fn detection_time() -> Option<[u16; 5]> {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Some([t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute])
}
#[cfg(not(windows))]
fn detection_time() -> Option<[u16; 5]> {
    None
}

#[cfg(windows)]
fn query_environment() -> Environment {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIDevice, IDXGIFactory1,
    };
    use windows::core::Interface;
    let mut env = Environment {
        windows: query_windows(),
        selected: directml::selected_adapter_luid_for_notice(),
        ..Default::default()
    };
    if env.windows.is_none() {
        crate::logger::log("[AI] failure notice: Windows version unavailable");
    }
    unsafe {
        let factory: Result<IDXGIFactory1, _> = CreateDXGIFactory1();
        if let Ok(factory) = factory {
            for index in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(index) else {
                    break;
                };
                let Ok(desc) = adapter.GetDesc1() else {
                    crate::logger::log("[AI] failure notice: DXGI description unavailable");
                    continue;
                };
                let end = desc
                    .Description
                    .iter()
                    .position(|&v| v == 0)
                    .unwrap_or(desc.Description.len());
                let software = (desc.Flags as i32 & DXGI_ADAPTER_FLAG_SOFTWARE.0) != 0;
                let driver = if software {
                    None
                } else {
                    let driver = adapter
                        .CheckInterfaceSupport(&IDXGIDevice::IID)
                        .ok()
                        .map(|v| v as u64);
                    if driver.is_none() {
                        crate::logger::log("[AI] failure notice: DXGI driver version unavailable");
                    }
                    driver
                };
                env.gpus.push(Gpu {
                    description: String::from_utf16_lossy(&desc.Description[..end]),
                    luid: (desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart),
                    index,
                    software,
                    driver,
                });
            }
        } else {
            crate::logger::log("[AI] failure notice: DXGI enumeration unavailable");
        }
    }
    env
}

#[cfg(windows)]
fn query_windows() -> Option<WindowsVersion> {
    use winreg::{
        RegKey,
        enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY},
    };
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            KEY_READ | KEY_WOW64_64KEY,
        )
        .ok()?;
    // Admit only numeric fields; never copy registry product/error text.
    let release = key
        .get_value::<String, _>("DisplayVersion")
        .ok()
        .and_then(|v| {
            let (year, half) = v.split_once('H')?;
            if !year.bytes().all(|v| v.is_ascii_digit())
                || !half.bytes().all(|v| v.is_ascii_digit())
            {
                return None;
            }
            Some((year.parse().ok()?, half.parse().ok()?))
        });
    Some(WindowsVersion {
        major: key.get_value("CurrentMajorVersionNumber").ok()?,
        minor: key.get_value("CurrentMinorVersionNumber").ok()?,
        build: key
            .get_value::<String, _>("CurrentBuildNumber")
            .ok()?
            .parse()
            .ok()?,
        revision: key.get_value("UBR").ok(),
        release,
    })
}
#[cfg(not(windows))]
fn query_environment() -> Environment {
    Environment::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    #[ignore = "real DXGI adapter driver query; run explicitly on verification hardware"]
    fn ai_1201_real_adapter_driver_versions() {
        let env = query_environment();
        let hardware: Vec<_> = env.gpus.iter().filter(|gpu| !gpu.software).collect();
        assert!(!hardware.is_empty(), "no hardware GPU enumerated");
        for gpu in hardware {
            let version = gpu.driver.expect("hardware GPU driver version unavailable");
            assert_ne!(version, 0, "hardware GPU driver version is zero");
            eprintln!("{}: {}", gpu.description, driver_version(Some(version)));
        }
    }

    #[test]
    fn ai_1201_report_method_and_route_agree_with_registration() {
        for (provenance, method, route, session) in [
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::DirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::Selected(1),
                }),
                "DirectML",
                "dml",
                "#3 run=41",
            ),
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::DirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::Cpu,
                }),
                "CPU",
                "dml",
                "#3 run=41",
            ),
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::DirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::None,
                }),
                "不明",
                "dml",
                "#3 run=41",
            ),
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::TrtFallbackDirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::OrtDefault,
                }),
                "DirectML",
                "trt_fallback_dml",
                "#3 run=41",
            ),
            (
                Some(FirstSuspectProvenance::TensorRt),
                "TensorRT",
                "trt",
                "trt",
            ),
            (None, "不明", "不明", "不明"),
        ] {
            let body = format_report(measurements(provenance), Environment::default()).body;
            assert!(
                body.lines()
                    .nth(1)
                    .unwrap()
                    .contains(&format!("/ {method} /"))
            );
            assert!(body.contains(&format!("最初に疑いが出たタイル: {method} (経路 {route}) / セッション {session} / GPU の状態")));
        }
    }

    fn summary(target: RegistrationRoute) -> OutputCheckSummary {
        OutputCheckSummary {
            tiles: 2,
            suspect: 2,
            clear_failure_tiles: 1,
            max_cell_diff: 114.2,
            max_out_rough: 56.8,
            paired_in_rough: 5.1,
            first_suspect: Some(FirstSuspectProvenance::Local {
                route: LocalInferenceRoute::DirectMl,
                serial: Some(3),
                run: 41,
                target,
            }),
            device_query: Some(DeviceQueryResult::Hresult(0)),
            ..Default::default()
        }
    }

    fn measurements(provenance: Option<FirstSuspectProvenance>) -> Measurements {
        Measurements {
            model: ModelKind::UpscaleRealEsrganX4Plus,
            scale: 4,
            width: 1280,
            height: 1810,
            tiles: 48,
            suspect: 48,
            clear: 48,
            cell: 114.2,
            out_rough: 56.8,
            in_rough: 5.1,
            nan: 0,
            provenance,
            device: Some(DeviceQueryResult::Hresult(0)),
            uptime_seconds: 7980,
            detected: Some([2026, 12, 23, 21, 4]),
        }
    }

    fn gpu(index: u32, software: bool) -> Gpu {
        Gpu {
            description: "Same GPU".into(),
            luid: (index + 1, 0),
            index,
            software,
            driver: Some((32 << 48) | (16 << 16) | 2147),
        }
    }

    #[test]
    fn ai_1201_report_gpu_identity_and_three_line_summary() {
        for (provenance, selected, first_software, expected_index, method) in [
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::DirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::Selected(1),
                }),
                Some((2, 0)),
                false,
                Some(1),
                "DirectML",
            ),
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::DirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::OrtDefault,
                }),
                None,
                false,
                Some(0),
                "DirectML",
            ),
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::DirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::OrtDefault,
                }),
                None,
                true,
                None,
                "DirectML",
            ),
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::DirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::Selected(1),
                }),
                None,
                false,
                None,
                "DirectML",
            ),
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::DirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::Cpu,
                }),
                Some((2, 0)),
                false,
                None,
                "CPU",
            ),
            (
                Some(FirstSuspectProvenance::Local {
                    route: LocalInferenceRoute::DirectMl,
                    serial: Some(3),
                    run: 41,
                    target: RegistrationRoute::None,
                }),
                Some((2, 0)),
                false,
                None,
                "不明",
            ),
            (
                Some(FirstSuspectProvenance::TensorRt),
                Some((2, 0)),
                false,
                None,
                "TensorRT",
            ),
            (None, Some((2, 0)), false, None, "不明"),
        ] {
            let mut a = gpu(0, first_software);
            let mut b = gpu(1, false);
            // Same names deliberately; only LUID may choose the marker.
            a.driver = Some(1);
            b.driver = Some(2);
            let env = Environment {
                windows: Some(WindowsVersion {
                    major: 10,
                    minor: 0,
                    build: 26300,
                    revision: Some(1234),
                    release: Some((25, 2)),
                }),
                gpus: vec![a, b],
                selected,
            };
            let report = format_report(measurements(provenance), env);
            let lines: Vec<_> = report.body.lines().collect();
            assert_eq!(
                lines[0],
                format!(
                    "mIV {}: AI 補正の結果が崩れている可能性",
                    env!("CARGO_PKG_VERSION")
                )
            );
            let expected_gpu = expected_index
                .map(|index| format!("Same GPU (ドライバ 0.0.0.{})", index + 1))
                .unwrap_or_else(|| "不明 (下の一覧)".into());
            assert_eq!(
                lines[1],
                format!("GPU: {expected_gpu} / {method} / realesrgan_x4plus (4 倍)")
            );
            assert_eq!(
                lines[2],
                "判定: 崩れ 48/48 タイル, cell 114.2, rough 56.8/5.1, nan 0"
            );
            assert_eq!(lines[3], "---");
            assert_eq!(lines[4], "Windows 11 25H2 (26300.1234)");
            assert_eq!(
                lines[5].matches("[DirectML の処理先]").count(),
                usize::from(expected_index.is_some())
            );
            match expected_index {
                Some(index) => {
                    assert!(lines[1].contains(&format!("ドライバ 0.0.0.{}", index + 1)));
                    assert!(
                        lines[5].contains(&format!("(0.0.0.{}) [DirectML の処理先]", index + 1))
                    );
                }
                None => assert!(lines[1].contains("GPU: 不明 (下の一覧)")),
            }
            assert!(
                report
                    .body
                    .ends_with("2 時間 13 分 / 検出した時刻: 2026-12-23 21:04")
            );
            assert!(!report.body.contains(DESCRIPTION));
            assert!(!report.body.contains(REPORT_REQUEST));
            for (_, value) in CONTACTS {
                assert!(!report.body.contains(value));
            }
        }
        assert_eq!(driver_version(gpu(0, false).driver), "32.0.16.2147");
    }

    #[test]
    fn ai_1201_report_unknowns_and_typed_device_failures() {
        let mut m = measurements(None);
        m.detected = None;
        m.device = Some(DeviceQueryResult::QueryFailed {
            api: None,
            hresult: None,
        });
        let body = format_report(m, Environment::default()).body;
        for text in [
            "Windows 不明",
            "この PC の GPU: 不明",
            "不明 (経路 不明) / セッション 不明 / GPU の状態 不明",
            "検出した時刻: 不明",
        ] {
            assert!(body.contains(text), "{body}");
        }
        for code in [0, 0x887A0006_u32 as i32, 0x80004005_u32 as i32] {
            let mut m = measurements(None);
            m.device = Some(DeviceQueryResult::QueryFailed {
                api: Some(directml::DeviceQueryApi::CreateDevice),
                hresult: Some(code),
            });
            assert!(
                format_report(m, Environment::default())
                    .body
                    .contains(&format!("照会失敗 ({})", device_status(code)))
            );
        }
        let mut env = Environment::default();
        env.gpus.push(Gpu {
            driver: None,
            ..gpu(0, false)
        });
        assert!(
            format_report(measurements(None), env)
                .body
                .contains("Same GPU (不明)")
        );
    }

    #[test]
    fn ai_1201_report_uses_first_suspect_only_and_excludes_log_strings() {
        let state = NoticeState::default();
        state.install(&egui::Context::default());
        let s = OutputCheckSummary {
            session_serial: Some(99),
            first_run: 1,
            last_run: 22,
            suspect_session: Some("secret-image-name.png".into()),
            device_removed_reason: Some(r"C:\private\user\error text".into()),
            ..summary(RegistrationRoute::Cpu)
        };
        assert!(state.offer_sync(
            &s,
            ModelKind::UpscaleRealEsrganX4Plus.into(),
            4,
            1280,
            1810,
            Environment::default
        ));
        let body = &state.report.get().unwrap().body;
        assert!(body.contains("CPU"));
        assert!(
            body.contains("CPU (経路 dml) / セッション #3 run=41 / GPU の状態 0x00000000 S_OK")
        );
        for forbidden in ["secret-image-name", "private", "error text", "#99", "runs="] {
            assert!(!body.contains(forbidden));
        }
    }

    #[test]
    fn ai_1201_claim_requires_context_builtin_and_clear_output() {
        use super::super::model_catalog::UserModelId;
        let state = NoticeState::default();
        let s = summary(RegistrationRoute::Cpu);
        let builtin = ModelKind::UpscaleRealEsrganX4Plus.into();
        assert!(!state.offer_sync(&s, builtin, 4, 1, 1, || panic!("no context")));
        state.install(&egui::Context::default());
        assert!(!state.offer_sync(
            &s,
            UpscaleModelRef::User(UserModelId([1; 16])),
            4,
            1,
            1,
            || panic!("user model")
        ));
        assert!(
            !state.offer_sync(&OutputCheckSummary::default(), builtin, 4, 1, 1, || panic!(
                "normal"
            ))
        );
        assert!(!state.started.load(Ordering::Acquire));
        assert!(state.offer_sync(&s, builtin, 4, 1, 1, Environment::default));
    }

    #[test]
    fn ai_1201_concurrent_workers_and_video_frames_query_and_publish_once() {
        let state = NoticeState::default();
        state.install(&egui::Context::default());
        let queries = std::sync::atomic::AtomicUsize::new(0);
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let (state, queries, barrier) = (&state, &queries, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    for _frame in 0..20 {
                        state.offer_sync(
                            &summary(RegistrationRoute::Cpu),
                            ModelKind::UpscaleRealEsrganX4Plus.into(),
                            4,
                            1,
                            1,
                            || {
                                queries.fetch_add(1, Ordering::Relaxed);
                                Environment::default()
                            },
                        );
                    }
                });
            }
        });
        assert_eq!(queries.load(Ordering::Relaxed), 1);
        assert!(state.report.get().is_some());
    }
}
