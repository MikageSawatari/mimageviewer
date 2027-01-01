//! Main-process DirectML policy (§1.950). Adapter choice is process-wide;
//! provider/session failures are request-local and never change that choice.
use std::path::Path;
use std::sync::{
    OnceLock,
    atomic::{AtomicI64, Ordering},
};

use crate::ai::display_probe::DisplayProbe;

use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::{GraphOptimizationLevel, SessionBuilder};

use super::AiError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AdapterLuid {
    low: u32,
    high: i32,
}

#[derive(Clone, Debug)]
struct Adapter {
    name: String,
    luid: AdapterLuid,
    software: bool,
    d3d12: Result<(), String>,
    dedicated_bytes: u64,
    shared_bytes: u64,
}

#[derive(Clone, Debug)]
struct SelectedAdapter {
    name: String,
    luid: AdapterLuid,
    device_id: i32,
    dedicated_bytes: u64,
    shared_bytes: u64,
}

const NO_HARDWARE_ADAPTER: &str = "no hardware D3D12 adapter";

/// The ORT DML device ID is the unfiltered EnumAdapters1 index, never a
/// high-performance rank or an index after removing unsuitable candidates.
fn select_adapter(
    high_performance: &[Adapter],
    original_order: &[Adapter],
) -> Result<SelectedAdapter, String> {
    let candidate = high_performance
        .iter()
        .find(|adapter| !adapter.software && adapter.d3d12.is_ok())
        .ok_or_else(|| NO_HARDWARE_ADAPTER.to_owned())?;
    let index = original_order
        .iter()
        .position(|adapter| adapter.luid == candidate.luid)
        .ok_or_else(|| {
            format!(
                "selected adapter LUID {:?} absent from EnumAdapters1",
                candidate.luid
            )
        })?;
    let device_id =
        i32::try_from(index).map_err(|_| "DXGI adapter index exceeds i32".to_owned())?;
    Ok(SelectedAdapter {
        name: candidate.name.clone(),
        luid: candidate.luid,
        device_id,
        dedicated_bytes: candidate.dedicated_bytes,
        shared_bytes: candidate.shared_bytes,
    })
}

static SELECTED_ADAPTER: OnceLock<Result<SelectedAdapter, String>> = OnceLock::new();

/// Worker-only lookup. Shares inference's selection, without changing display state.
pub(crate) fn selected_adapter_for_pressure() -> Result<Option<((u32, i32), u64)>, ()> {
    pressure_adapter(cached_adapter(&SELECTED_ADAPTER, enumerate_and_select))
}

fn pressure_adapter(
    selection: &Result<SelectedAdapter, String>,
) -> Result<Option<((u32, i32), u64)>, ()> {
    match selection {
        Ok(selected) => Ok(Some((
            (selected.luid.low, selected.luid.high),
            selected.dedicated_bytes,
        ))),
        Err(reason) if reason == NO_HARDWARE_ADAPTER => Ok(None),
        Err(_) => Err(()),
    }
}

#[cfg(test)]
#[test]
fn pressure_adapter_distinguishes_no_supported_hardware_from_query_failure() {
    assert_eq!(pressure_adapter(&Err(NO_HARDWARE_ADAPTER.into())), Ok(None));
    assert_eq!(
        pressure_adapter(&Err("fictional DXGI query error".into())),
        Err(())
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterKind {
    Discrete,
    Integrated,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterDisplay {
    pub name: String,
    pub device_id: i32,
    pub dedicated_bytes: u64,
    pub shared_bytes: u64,
    pub kind: AdapterKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdapterDisplayState {
    Checking,
    Ready(AdapterDisplay),
    Unavailable,
}

static ADAPTER_DISPLAY: DisplayProbe<AdapterDisplay> = DisplayProbe::new();

/// Read-only: never enumerates, creates a device, initializes or waits.
pub fn directml_adapter_display() -> AdapterDisplayState {
    #[cfg(test)]
    if let Some(state) = ADAPTER_DISPLAY_OVERRIDE.with(|slot| slot.borrow().clone()) {
        return state;
    }
    adapter_display_state(ADAPTER_DISPLAY.get())
}

#[cfg(test)]
thread_local! {
    static ADAPTER_DISPLAY_OVERRIDE: std::cell::RefCell<Option<AdapterDisplayState>> = const { std::cell::RefCell::new(None) };
}

/// Scope-bound display fixture; never changes the process-wide probe or selection.
#[cfg(test)]
pub(crate) fn with_test_adapter_display<R>(
    state: AdapterDisplayState,
    draw: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<AdapterDisplayState>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ADAPTER_DISPLAY_OVERRIDE.with(|slot| {
                slot.replace(self.0.take());
            });
        }
    }
    let _restore = Restore(ADAPTER_DISPLAY_OVERRIDE.with(|slot| slot.replace(Some(state))));
    draw()
}

fn adapter_display_state(value: Option<&Result<AdapterDisplay, String>>) -> AdapterDisplayState {
    match value {
        None => AdapterDisplayState::Checking,
        Some(Ok(info)) => AdapterDisplayState::Ready(info.clone()),
        Some(Err(_)) => AdapterDisplayState::Unavailable,
    }
}

pub fn request_adapter_display(ctx: &egui::Context) {
    ADAPTER_DISPLAY.request("directml-gpu-display", ctx, || {
        let selected = cached_adapter(&SELECTED_ADAPTER, enumerate_and_select)
            .as_ref()
            .map_err(Clone::clone)?;
        Ok(describe_selected_adapter(selected, query_uma))
    });
}

fn describe_selected_adapter(
    selected: &SelectedAdapter,
    query: impl FnOnce(&SelectedAdapter) -> Result<bool, String>,
) -> AdapterDisplay {
    let kind = match query(selected) {
        Ok(true) => AdapterKind::Integrated,
        Ok(false) => AdapterKind::Discrete,
        Err(reason) => {
            crate::log!("[AI] DirectML GPU UMA query failed: {reason}");
            AdapterKind::Unknown
        }
    };
    crate::log!(
        "[AI] DirectML selected GPU display: name={}, LUID={:?}, device_id={}, dedicated_bytes={}, shared_bytes={}, kind={kind:?}",
        selected.name,
        selected.luid,
        selected.device_id,
        selected.dedicated_bytes,
        selected.shared_bytes
    );
    AdapterDisplay {
        name: selected.name.clone(),
        device_id: selected.device_id,
        dedicated_bytes: selected.dedicated_bytes,
        shared_bytes: selected.shared_bytes,
        kind,
    }
}

#[cfg(not(windows))]
fn query_uma(_: &SelectedAdapter) -> Result<bool, String> {
    Err("D3D12 is only available on Windows".into())
}

/// Only called on the display worker. This is independent of ORT registration.
#[cfg(windows)]
fn query_uma(selected: &SelectedAdapter) -> Result<bool, String> {
    use windows::Win32::Foundation::LUID;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_FEATURE_ARCHITECTURE1, D3D12_FEATURE_DATA_ARCHITECTURE1, D3D12CreateDevice,
        ID3D12Device,
    };
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};
    #[cfg(test)]
    crate::test_gpu_group::assert_gpu_test_group();
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().map_err(|e| e.to_string())?;
        let adapter: IDXGIAdapter1 = factory
            .EnumAdapterByLuid(LUID {
                LowPart: selected.luid.low,
                HighPart: selected.luid.high,
            })
            .map_err(|e| e.to_string())?;
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device)
            .map_err(|e| e.to_string())?;
        let device = device.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
        let mut architecture = D3D12_FEATURE_DATA_ARCHITECTURE1::default();
        device
            .CheckFeatureSupport(
                D3D12_FEATURE_ARCHITECTURE1,
                (&mut architecture as *mut D3D12_FEATURE_DATA_ARCHITECTURE1).cast(),
                std::mem::size_of_val(&architecture) as u32,
            )
            .map_err(|e| e.to_string())?;
        Ok(architecture.UMA.as_bool())
        // COM adapter/device references are released here, including on error.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistrationRoute {
    Selected(i32),
    OrtDefault,
    Cpu,
    None,
}

// Negative sentinels cannot overlap DXGI's nonnegative adapter indices.
static LAST_ROUTE: AtomicI64 = AtomicI64::new(-1);

pub fn last_registration_route() -> RegistrationRoute {
    read_route(&LAST_ROUTE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeviceQueryApi {
    CreateDxgiFactory,
    EnumAdapterByLuid,
    EnumAdapters,
    CreateDevice,
}

impl DeviceQueryApi {
    fn name(self) -> &'static str {
        match self {
            Self::CreateDxgiFactory => "CreateDXGIFactory1",
            Self::EnumAdapterByLuid => "EnumAdapterByLuid",
            Self::EnumAdapters => "EnumAdapters1",
            Self::CreateDevice => "D3D12CreateDevice",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeviceQuerySkip {
    TensorRt,
    Cpu,
    NoDirectMlTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeviceQueryResult {
    Hresult(i32),
    QueryFailed {
        api: Option<DeviceQueryApi>,
        hresult: Option<i32>,
    },
    NotQueried(DeviceQuerySkip),
}

pub(crate) fn selected_adapter_luid_for_notice() -> Option<(u32, i32)> {
    SELECTED_ADAPTER
        .get()?
        .as_ref()
        .ok()
        .map(|adapter| (adapter.luid.low, adapter.luid.high))
}

#[cfg(test)]
thread_local! {
    pub(crate) static OUTPUT_CHECK_DEVICE_QUERY: std::cell::RefCell<Option<Box<dyn Fn(RegistrationRoute) -> DeviceQueryResult>>> = const { std::cell::RefCell::new(None) };
}

/// Request-end diagnostic only, outside the session lock and off the UI thread.
pub(crate) fn output_check_device_query(target: RegistrationRoute) -> (String, DeviceQueryResult) {
    if let Some(reason) = non_directml_query_reason(target) {
        return (
            reason.into(),
            DeviceQueryResult::NotQueried(if target == RegistrationRoute::Cpu {
                DeviceQuerySkip::Cpu
            } else {
                DeviceQuerySkip::NoDirectMlTarget
            }),
        );
    }
    #[cfg(test)]
    {
        // CPU fixtures must never accidentally reach a real adapter.
        return OUTPUT_CHECK_DEVICE_QUERY.with(|slot| match slot.borrow().as_ref() {
            Some(query) => {
                let result = query(target);
                (format_device_query_result(result), result)
            }
            None => (
                "query_failed(test query not injected)".into(),
                DeviceQueryResult::QueryFailed {
                    api: None,
                    hresult: None,
                },
            ),
        });
    }
    #[cfg(not(test))]
    match query_device_removed_reason(target) {
        Ok(code) => (
            format_device_removed_reason(code),
            DeviceQueryResult::Hresult(code),
        ),
        Err(failure) => (
            format_query_failure(&failure.log),
            DeviceQueryResult::QueryFailed {
                api: failure.api,
                hresult: failure.hresult,
            },
        ),
    }
}

#[cfg(test)]
fn format_device_query_result(result: DeviceQueryResult) -> String {
    match result {
        DeviceQueryResult::Hresult(code) => format_device_removed_reason(code),
        DeviceQueryResult::QueryFailed {
            api: Some(api),
            hresult: Some(code),
        } => format_query_failure(&query_api_failure(api.name(), code)),
        DeviceQueryResult::QueryFailed { .. } => "query_failed(unavailable)".into(),
        DeviceQueryResult::NotQueried(skip) => match skip {
            DeviceQuerySkip::TensorRt => "not_queried(trt)",
            DeviceQuerySkip::Cpu => "not_queried(cpu)",
            DeviceQuerySkip::NoDirectMlTarget => "not_queried(no_directml_target)",
        }
        .into(),
    }
}

#[cfg(not(test))]
struct DeviceQueryFailure {
    log: String,
    api: Option<DeviceQueryApi>,
    hresult: Option<i32>,
}

#[cfg(not(test))]
impl DeviceQueryFailure {
    fn unavailable(log: impl Into<String>) -> Self {
        Self {
            log: log.into(),
            api: None,
            hresult: None,
        }
    }

    fn api(api: DeviceQueryApi, code: i32) -> Self {
        Self {
            log: query_api_failure(api.name(), code),
            api: Some(api),
            hresult: Some(code),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputCheckAdapter {
    Selected,
    OrtDefault,
    Cpu,
    NoDirectMlTarget,
}

fn adapter_for_target(target: RegistrationRoute) -> OutputCheckAdapter {
    match target {
        RegistrationRoute::Selected(_) => OutputCheckAdapter::Selected,
        RegistrationRoute::OrtDefault => OutputCheckAdapter::OrtDefault,
        RegistrationRoute::Cpu => OutputCheckAdapter::Cpu,
        RegistrationRoute::None => OutputCheckAdapter::NoDirectMlTarget,
    }
}

pub(crate) fn non_directml_query_reason(target: RegistrationRoute) -> Option<&'static str> {
    match adapter_for_target(target) {
        OutputCheckAdapter::Cpu => Some("not_queried(cpu)"),
        OutputCheckAdapter::NoDirectMlTarget => Some("not_queried(no_directml_target)"),
        OutputCheckAdapter::Selected | OutputCheckAdapter::OrtDefault => None,
    }
}

#[cfg(test)]
#[test]
fn ai_1128_non_directml_targets_have_distinct_reasons() {
    for (target, reason) in [
        (RegistrationRoute::Cpu, "not_queried(cpu)"),
        (RegistrationRoute::None, "not_queried(no_directml_target)"),
    ] {
        assert_eq!(non_directml_query_reason(target), Some(reason));
        assert_eq!(output_check_device_query(target).0, reason);
    }
    assert_eq!(
        non_directml_query_reason(RegistrationRoute::Selected(2)),
        None
    );
    assert_eq!(
        non_directml_query_reason(RegistrationRoute::OrtDefault),
        None
    );
}

fn single_line(message: &str) -> String {
    message.replace(['\r', '\n'], " ")
}

fn query_api_failure(api: &str, code: i32) -> String {
    format!(
        "{} {}",
        single_line(api),
        format_device_removed_reason(code)
    )
}

fn format_query_failure(reason: &str) -> String {
    format!("query_failed({})", single_line(reason))
}

#[cfg(test)]
#[test]
fn ai_1128_session_targets_survive_later_creation() {
    let mut selected = super::SessionIdentity::new(registration_target(Target::Selected(2)));
    let mut default = super::SessionIdentity::new(registration_target(Target::Default));
    let _later = super::SessionIdentity::new(registration_target(Target::Cpu));
    assert_eq!(
        selected.begin_run().registration_target,
        RegistrationRoute::Selected(2)
    );
    assert_eq!(
        default.begin_run().registration_target,
        RegistrationRoute::OrtDefault
    );
    assert_eq!(
        adapter_for_target(selected.registration_target),
        OutputCheckAdapter::Selected
    );
    assert_eq!(
        adapter_for_target(default.registration_target),
        OutputCheckAdapter::OrtDefault
    );
    assert_eq!(
        adapter_for_target(RegistrationRoute::Cpu),
        OutputCheckAdapter::Cpu
    );
}

#[cfg(test)]
#[test]
fn ai_1128_query_failures_include_api_hresult_and_stay_single_line() {
    assert_eq!(
        format_query_failure(&query_api_failure(
            "D3D12CreateDevice",
            0x887A0005_u32 as i32
        )),
        "query_failed(D3D12CreateDevice 0x887A0005 DXGI_ERROR_DEVICE_REMOVED)"
    );
    for (api, name) in [
        (DeviceQueryApi::CreateDxgiFactory, "CreateDXGIFactory1"),
        (DeviceQueryApi::EnumAdapterByLuid, "EnumAdapterByLuid"),
        (DeviceQueryApi::EnumAdapters, "EnumAdapters1"),
    ] {
        assert_eq!(
            query_api_failure(api.name(), 0x80004005_u32 as i32),
            format!("{name} 0x80004005 UNKNOWN")
        );
    }
    assert_eq!(
        format_query_failure("detail\r\nnext"),
        "query_failed(detail  next)"
    );
}

fn device_removed_reason_name(code: i32) -> &'static str {
    match code as u32 {
        0 => "S_OK",
        0x887A0005 => "DXGI_ERROR_DEVICE_REMOVED",
        0x887A0006 => "DXGI_ERROR_DEVICE_HUNG",
        0x887A0007 => "DXGI_ERROR_DEVICE_RESET",
        0x887A0020 => "DXGI_ERROR_DRIVER_INTERNAL_ERROR",
        0x887A0001 => "DXGI_ERROR_INVALID_CALL",
        _ => "UNKNOWN",
    }
}

fn format_device_removed_reason(code: i32) -> String {
    format!("0x{:08X} {}", code as u32, device_removed_reason_name(code))
}

pub(crate) fn device_query_log(result: DeviceQueryResult) -> mimageviewer_safe_log::SafeText {
    let code_text = |code: i32| {
        crate::safe_format!("0x{:08X} {}", code as u32, device_removed_reason_name(code))
    };
    match result {
        DeviceQueryResult::Hresult(code) => code_text(code),
        DeviceQueryResult::QueryFailed {
            api: Some(api),
            hresult: Some(code),
        } => crate::safe_format!("query_failed({} {})", api.name(), code_text(code)),
        DeviceQueryResult::QueryFailed { api, hresult } => crate::safe_format!(
            "query_failed(api={:?} hresult={:?})",
            api.map(DeviceQueryApi::name),
            hresult
        ),
        DeviceQueryResult::NotQueried(DeviceQuerySkip::TensorRt) => {
            crate::safe_format!("not_queried(trt)")
        }
        DeviceQueryResult::NotQueried(DeviceQuerySkip::Cpu) => {
            crate::safe_format!("not_queried(cpu)")
        }
        DeviceQueryResult::NotQueried(DeviceQuerySkip::NoDirectMlTarget) => {
            crate::safe_format!("not_queried(no_directml_target)")
        }
    }
}

#[cfg(test)]
#[test]
fn ai_1128_device_removed_reason_names() {
    for (code, name) in [
        (0_u32, "S_OK"),
        (0x887A0005, "DXGI_ERROR_DEVICE_REMOVED"),
        (0x887A0006, "DXGI_ERROR_DEVICE_HUNG"),
        (0x887A0007, "DXGI_ERROR_DEVICE_RESET"),
        (0x887A0020, "DXGI_ERROR_DRIVER_INTERNAL_ERROR"),
        (0x887A0001, "DXGI_ERROR_INVALID_CALL"),
        (0x80004005, "UNKNOWN"),
    ] {
        assert_eq!(
            format_device_removed_reason(code as i32),
            format!("0x{code:08X} {name}")
        );
    }
}

#[cfg(test)]
#[test]
fn ai_1201_device_query_keeps_typed_hresult_and_existing_log() {
    for (result, expected) in [
        (
            DeviceQueryResult::Hresult(0x887A0006_u32 as i32),
            "0x887A0006 DXGI_ERROR_DEVICE_HUNG",
        ),
        (
            DeviceQueryResult::QueryFailed {
                api: Some(DeviceQueryApi::CreateDevice),
                hresult: Some(0x887A0005_u32 as i32),
            },
            "query_failed(D3D12CreateDevice 0x887A0005 DXGI_ERROR_DEVICE_REMOVED)",
        ),
    ] {
        OUTPUT_CHECK_DEVICE_QUERY.with(|slot| {
            slot.replace(Some(Box::new(move |_| result)));
        });
        let (log, typed) = output_check_device_query(RegistrationRoute::OrtDefault);
        OUTPUT_CHECK_DEVICE_QUERY.with(|slot| {
            slot.replace(None);
        });
        assert_eq!(typed, result);
        assert_eq!(log, expected);
    }
    for (target, skip) in [
        (RegistrationRoute::Cpu, DeviceQuerySkip::Cpu),
        (RegistrationRoute::None, DeviceQuerySkip::NoDirectMlTarget),
    ] {
        assert_eq!(
            output_check_device_query(target).1,
            DeviceQueryResult::NotQueried(skip)
        );
    }
}

#[cfg(all(not(test), not(windows)))]
fn query_device_removed_reason(_target: RegistrationRoute) -> Result<i32, DeviceQueryFailure> {
    Err(DeviceQueryFailure::unavailable(
        "D3D12 is only available on Windows",
    ))
}

#[cfg(all(not(test), windows))]
fn query_device_removed_reason(target: RegistrationRoute) -> Result<i32, DeviceQueryFailure> {
    use windows::Win32::Foundation::LUID;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Direct3D12::{D3D12CreateDevice, ID3D12Device};
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1()
            .map_err(|e| DeviceQueryFailure::api(DeviceQueryApi::CreateDxgiFactory, e.code().0))?;
        let adapter: IDXGIAdapter1 = match adapter_for_target(target) {
            OutputCheckAdapter::Selected => {
                let selected = SELECTED_ADAPTER
                    .get()
                    .ok_or_else(|| DeviceQueryFailure::unavailable("selected adapter unavailable"))?
                    .as_ref()
                    .map_err(|error| DeviceQueryFailure::unavailable(error.clone()))?;
                factory
                    .EnumAdapterByLuid::<IDXGIAdapter1>(LUID {
                        LowPart: selected.luid.low,
                        HighPart: selected.luid.high,
                    })
                    .map_err(|e| {
                        DeviceQueryFailure::api(DeviceQueryApi::EnumAdapterByLuid, e.code().0)
                    })
            }
            OutputCheckAdapter::OrtDefault => factory
                .EnumAdapters1(0)
                .map_err(|e| DeviceQueryFailure::api(DeviceQueryApi::EnumAdapters, e.code().0)),
            OutputCheckAdapter::Cpu | OutputCheckAdapter::NoDirectMlTarget => {
                return Err(DeviceQueryFailure::unavailable(
                    "session has no DirectML adapter",
                ));
            }
        }?;
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device)
            .map_err(|e| DeviceQueryFailure::api(DeviceQueryApi::CreateDevice, e.code().0))?;
        let device = device.ok_or_else(|| {
            DeviceQueryFailure::unavailable("D3D12CreateDevice returned no device")
        })?;
        Ok(match device.GetDeviceRemovedReason() {
            Ok(()) => 0,
            Err(error) => error.code().0,
        })
    }
}

fn registration_target(target: Target) -> RegistrationRoute {
    match target {
        Target::Selected(id) => RegistrationRoute::Selected(id),
        Target::Default => RegistrationRoute::OrtDefault,
        Target::Cpu => RegistrationRoute::Cpu,
    }
}

fn read_route(route: &AtomicI64) -> RegistrationRoute {
    match route.load(Ordering::Acquire) {
        -1 => RegistrationRoute::None,
        -2 => RegistrationRoute::OrtDefault,
        -3 => RegistrationRoute::Cpu,
        id => RegistrationRoute::Selected(id as i32),
    }
}

fn record_registration(route: &AtomicI64, target: Target) {
    route.store(
        match target {
            Target::Selected(id) => i64::from(id),
            Target::Default => -2,
            Target::Cpu => -3,
        },
        Ordering::Release,
    );
}

fn record_created_session<S, E>(
    result: &Result<S, E>,
    use_directml: bool,
    target: Target,
    route: &AtomicI64,
) {
    if result.is_ok() && use_directml {
        record_registration(route, target);
    }
}

fn selected_device_id() -> Option<i32> {
    cached_adapter(&SELECTED_ADAPTER, enumerate_and_select)
        .as_ref()
        .ok()
        .map(|adapter| adapter.device_id)
}

fn cached_adapter(
    cache: &OnceLock<Result<SelectedAdapter, String>>,
    select: impl FnOnce() -> Result<SelectedAdapter, String>,
) -> &Result<SelectedAdapter, String> {
    cache.get_or_init(|| {
            let selected = select();
            match &selected {
                Ok(adapter) => crate::log!(
                    "[AI] DirectML selected GPU: name={}, LUID={:?}, device_id={}, preference=high_performance, dedicated_bytes={}, shared_bytes={}, kind=pending",
                    adapter.name, adapter.luid, adapter.device_id, adapter.dedicated_bytes, adapter.shared_bytes
                ),
                Err(reason) => crate::log!(
                    "[AI] DirectML GPU selection unavailable, using ORT default: {reason}"
                ),
            }
            selected
        })
}

#[cfg(not(windows))]
fn enumerate_and_select() -> Result<SelectedAdapter, String> {
    Err("DXGI is only available on Windows".to_owned())
}

#[cfg(windows)]
fn enumerate_and_select() -> Result<SelectedAdapter, String> {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Direct3D12::{D3D12CreateDevice, ID3D12Device};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND,
        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
    };
    use windows::core::Interface;

    // A null output probes support without retaining a device. In particular,
    // S_FALSE is a successful HRESULT (windows' wrapper accepts it).
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| e.to_string())?;
        let preferred: IDXGIFactory6 = factory.cast().map_err(|e| e.to_string())?;
        let describe = |adapter: &IDXGIAdapter1| -> Result<Adapter, String> {
            let desc = adapter.GetDesc1().map_err(|e| e.to_string())?;
            let end = desc
                .Description
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(desc.Description.len());
            Ok(Adapter {
                name: String::from_utf16_lossy(&desc.Description[..end]),
                luid: AdapterLuid {
                    low: desc.AdapterLuid.LowPart,
                    high: desc.AdapterLuid.HighPart,
                },
                software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
                d3d12: Ok(()),
                dedicated_bytes: desc.DedicatedVideoMemory as u64,
                shared_bytes: desc.SharedSystemMemory as u64,
            })
        };
        let mut original_order = Vec::new();
        for index in 0.. {
            let adapter = match factory.EnumAdapters1(index) {
                Ok(adapter) => adapter,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(error) => return Err(format!("EnumAdapters1: {error}")),
            };
            original_order.push(describe(&adapter)?);
        }
        let mut high_performance = Vec::new();
        for index in 0.. {
            let adapter: IDXGIAdapter1 = match preferred
                .EnumAdapterByGpuPreference(index, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            {
                Ok(adapter) => adapter,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(error) => return Err(format!("EnumAdapterByGpuPreference: {error}")),
            };
            let mut info = describe(&adapter)?;
            if !info.software {
                #[cfg(test)]
                crate::test_gpu_group::assert_gpu_test_group();
                info.d3d12 = D3D12CreateDevice::<_, ID3D12Device>(
                    &adapter,
                    D3D_FEATURE_LEVEL_11_0,
                    std::ptr::null_mut(),
                )
                .map_err(|error| error.to_string());
            }
            let reason = if info.software {
                "excluded: software".to_owned()
            } else {
                match &info.d3d12 {
                    Ok(()) => "eligible".to_owned(),
                    Err(reason) => format!("excluded: D3D12 probe failed: {reason}"),
                }
            };
            crate::log!(
                "[AI] DirectML GPU candidate: rank={index}, name={}, LUID={:?}, {reason}",
                info.name,
                info.luid
            );
            high_performance.push(info);
        }
        select_adapter(&high_performance, &original_order)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Selected(i32),
    Default,
    Cpu,
}

impl Target {
    fn session_providers(self) -> super::SessionExecutionProviders {
        super::SessionExecutionProviders::from_registered_backend(match self {
            Self::Selected(_) | Self::Default => super::AiBackend::DirectMl,
            Self::Cpu => super::AiBackend::Cpu,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SessionSettings {
    intra_threads: usize,
    optimization: GraphOptimizationLevel,
}

const SESSION_SETTINGS: SessionSettings = SessionSettings {
    intra_threads: 4,
    optimization: GraphOptimizationLevel::Level3,
};

pub(super) fn session_builder(environment: &Environment) -> Result<SessionBuilder, AiError> {
    configured_session_builder(environment, SESSION_SETTINGS)
}

fn configured_session_builder(
    environment: &Environment,
    settings: SessionSettings,
) -> Result<SessionBuilder, AiError> {
    let mut builder = Session::builder(environment)
        .map_err(|e| AiError::ort_status(&e, format!("Session::builder: {e}")))?
        .with_optimization_level(settings.optimization)
        .map_err(|e| AiError::ort_status(&e, format!("optimization_level: {e}")))?
        .with_intra_threads(settings.intra_threads)
        .map_err(|e| AiError::ort_status(&e, format!("intra_threads: {e}")))?;
    if super::ORT_DIAGNOSTIC_LOGGER.get().is_some() {
        builder = builder
            .with_log_level(ort::logging::LogLevel::Verbose)
            .map_err(|e| AiError::ort_status(&e, format!("log_level: {e}")))?
            .with_log_verbosity(1)
            .map_err(|e| AiError::ort_status(&e, format!("log_verbosity: {e}")))?;
    }
    Ok(builder)
}

fn register(builder: SessionBuilder, target: Target) -> Result<SessionBuilder, AiError> {
    if target == Target::Cpu {
        return Ok(builder);
    }
    #[cfg(test)]
    crate::test_gpu_group::assert_gpu_test_group();
    let provider = match target {
        Target::Selected(index) => ort::ep::DirectML::default().with_device_id(index),
        Target::Default => ort::ep::DirectML::default(),
        Target::Cpu => unreachable!(),
    };
    builder
        .with_execution_providers([provider.build().error_on_failure()])
        .map_err(|e| AiError::ort_status(&e, format!("DirectML {target:?} registration: {e}")))
}

#[derive(Debug, PartialEq)]
enum CommitFailure<E> {
    Provider(E),
    Model(E),
}

/// Only provider/device errors are eligible for compatibility fallback.
/// Missing files, malformed protobuf/graphs and other model errors are returned
/// unchanged, even when their file names happen to contain "DirectML".
fn provider_initialization_failure(code: ort::ErrorCode, message: &str) -> bool {
    use ort::ErrorCode;
    match code {
        ErrorCode::ExecutionProviderFailure | ErrorCode::DeviceReset => true,
        ErrorCode::GenericFailure | ErrorCode::RuntimeException | ErrorCode::EngineError => {
            let message = message.to_ascii_lowercase();
            [
                "dml_execution_provider",
                "dmlexecutionprovider",
                "dml_provider_factory",
                "directml.dll",
                "\\dml\\",
                "/dml/",
                "d3d12",
                "dml::",
                "dxgi_error",
            ]
            .iter()
            .any(|marker| message.contains(marker))
        }
        _ => false,
    }
}

fn target_log(target: Target) -> mimageviewer_safe_log::SafeText {
    match target {
        Target::Selected(index) => crate::safe_format!("Selected({index})"),
        Target::Default => crate::safe_format!("Default"),
        Target::Cpu => crate::safe_format!("Cpu"),
    }
}

/// Each attempt owns a fresh, identically configured builder. A failed builder
/// is dropped, never recovered with a previous provider still registered.
fn create_with_fallback<B, S, E>(
    use_directml: bool,
    select: impl FnOnce() -> Option<i32>,
    mut new_builder: impl FnMut(SessionSettings) -> Result<B, E>,
    mut register: impl FnMut(B, Target) -> Result<B, E>,
    mut commit: impl FnMut(B) -> Result<S, CommitFailure<E>>,
    error_log: impl Fn(&E) -> mimageviewer_safe_log::SafeText,
    mut log: impl FnMut(mimageviewer_safe_log::SafeText),
) -> Result<S, E> {
    let selected = if use_directml { select() } else { None };
    let targets = if !use_directml {
        vec![Target::Cpu]
    } else if let Some(index) = selected {
        vec![Target::Selected(index), Target::Default, Target::Cpu]
    } else {
        vec![Target::Default, Target::Cpu]
    };
    for target in targets {
        let builder = new_builder(SESSION_SETTINGS)?;
        let result = match register(builder, target) {
            Ok(builder) => commit(builder),
            Err(error) => Err(CommitFailure::Provider(error)),
        };
        match result {
            Ok(session) => {
                if use_directml {
                    log(crate::safe_format!(
                        "[AI] DirectML session initialized: route={}",
                        target_log(target)
                    ));
                }
                return Ok(session);
            }
            Err(CommitFailure::Model(error)) => return Err(error),
            Err(CommitFailure::Provider(error)) if target == Target::Cpu => return Err(error),
            Err(CommitFailure::Provider(error)) => log(crate::safe_format!(
                "[AI] DirectML {} registration/session initialization failed: {}; {}",
                target_log(target),
                error_log(&error),
                if matches!(target, Target::Selected(_)) {
                    crate::safe_format!("retrying ORT default once with fresh builder")
                } else {
                    crate::safe_format!(
                        "ORT default failed, falling back to CPU with fresh builder"
                    )
                }
            )),
        }
    }
    unreachable!("CPU attempt always returns")
}

pub(super) fn create_session(
    environment: &Environment,
    path: &Path,
    use_directml: bool,
) -> Result<(Session, super::SessionExecutionProviders, RegistrationRoute), AiError> {
    let observed = std::cell::Cell::new(Target::Cpu);
    let result = create_with_fallback(
        use_directml,
        selected_device_id,
        |settings| configured_session_builder(environment, settings),
        |builder, target| {
            observed.set(target);
            register(builder, target)
        },
        |mut builder| {
            builder.commit_from_file(path).map_err(|error| {
                let provider_failure =
                    provider_initialization_failure(error.code(), error.message());
                let error = AiError::ort_status(
                    &error,
                    format!("Failed to load {}: {error}", path.display()),
                );
                if provider_failure {
                    CommitFailure::Provider(error)
                } else {
                    CommitFailure::Model(error)
                }
            })
        },
        AiError::log_detail,
        crate::logger::write,
    );
    record_created_session(&result, use_directml, observed.get(), &LAST_ROUTE);
    #[cfg(feature = "dev-tools")]
    if result.is_ok() {
        use super::footprint_bench::{RegistrationRoute, record_route};
        record_route(match observed.get() {
            Target::Selected(id) => RegistrationRoute::DirectMlSelected(id),
            Target::Default => RegistrationRoute::OrtDefault,
            Target::Cpu => RegistrationRoute::Cpu,
        });
    }
    // The successful attempt owns this fact. CPU fallback must not inherit the
    // runtime's DirectML preference, and another load cannot overwrite it.
    result.map(|session| {
        (
            session,
            observed.get().session_providers(),
            registration_target(observed.get()),
        )
    })
}

/// A separate entry point for models which must never run in a CPU-only
/// session. Compatibility retry retains the existing selected-GPU policy, but
/// stops after ORT's default DirectML device. Existing callers keep their CPU
/// fallback through `create_session`.
// Stage A keeps the plain API for future callers; Sana also needs typed load errors.
#[allow(dead_code)]
pub(crate) fn create_session_directml_only(
    environment: &Environment,
    path: &Path,
) -> Result<Session, AiError> {
    create_session_directml_only_typed(environment, path, DirectMlSessionLogs::Standard).map_err(
        |error| match error {
            DirectMlOnlyError::Provider(error) | DirectMlOnlyError::Model(error) => error,
        },
    )
}

/// Preserve the distinction at the session-creation boundary: an unusable
/// provider closes Sana admission, whereas a missing/broken model fails only
/// the current request. The plain entry point above retains its AiError API.
#[derive(Debug)]
pub(crate) enum DirectMlOnlyError {
    Provider(AiError),
    Model(AiError),
}

/// Session diagnostics may contain paths supplied by the caller. Stem
/// separation uses the redacted policy for all messages from its session.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirectMlSessionLogs {
    Standard,
    Redacted,
}

pub(crate) fn create_session_directml_only_typed(
    environment: &Environment,
    path: &Path,
    logs: DirectMlSessionLogs,
) -> Result<Session, DirectMlOnlyError> {
    create_session_directml_only_inner(environment, path, None, logs)
}

/// Explicit CPU execution for Light V6. This is a construction choice, never
/// a fallback from a failed DirectML session. Keep the common Level3 / four
/// intra-op-thread settings and leave all free dimensions dynamic.
pub(crate) fn create_session_cpu_only_profiled(
    environment: &Environment,
    path: &Path,
    profile_prefix: Option<&Path>,
) -> Result<Session, AiError> {
    let mut builder = configured_session_builder(environment, SESSION_SETTINGS)?;
    if let Some(prefix) = profile_prefix {
        builder = builder
            .with_profiling(prefix)
            .map_err(|e| AiError::ort_status(&e, format!("Light V6 profiling: {e}")))?;
    }
    builder
        .commit_from_file(path)
        .map_err(|e| AiError::ort_status(&e, format!("Failed to load {}: {e}", path.display())))
}

fn sana_placement_log(
    level: ort::logging::LogLevel,
    message: &str,
) -> Option<mimageviewer_safe_log::SafeText> {
    use ort::logging::LogLevel;
    let topic = if message.contains("placed on") {
        "placed_on"
    } else if message.contains("Number of nodes") {
        "node_count"
    } else if message.contains("not assigned") {
        "not_assigned"
    } else if message.contains("Number of partitions") {
        "partition_count"
    } else if message.contains("Memcpy") || message.contains("memcpy") {
        "memcpy"
    } else if level >= LogLevel::Warning {
        "other"
    } else {
        return None;
    };
    let level = match level {
        LogLevel::Verbose => "Verbose",
        LogLevel::Info => "Info",
        LogLevel::Warning => "Warning",
        LogLevel::Error => "Error",
        LogLevel::Fatal => "Fatal",
    };
    Some(crate::safe_format!(
        "[AI Sana ORT] level={level} topic={topic} message_chars={}",
        message.chars().count()
    ))
}

/// Optional worker-side ORT profiling for the opt-in GPU regression. A prefix
/// is supplied by the test, never inferred from the read-only model directory.
/// Never use a CPU-only session. Allow small CPU nodes inside the DirectML EP:
/// verified Sana graphs include nodes without DirectML kernels, so CPU EP fallback stays enabled.
pub(crate) fn create_session_directml_only_profiled(
    environment: &Environment,
    path: &Path,
    profile_prefix: Option<&Path>,
) -> Result<Session, DirectMlOnlyError> {
    create_session_directml_only_inner(
        environment,
        path,
        profile_prefix,
        DirectMlSessionLogs::Standard,
    )
}

fn create_session_directml_only_inner(
    environment: &Environment,
    path: &Path,
    profile_prefix: Option<&Path>,
    logs: DirectMlSessionLogs,
) -> Result<Session, DirectMlOnlyError> {
    let observed = std::cell::Cell::new(Target::Default);
    let result = create_without_cpu_fallback(
        selected_device_id(),
        |settings| {
            let mut builder = configured_session_builder(environment, settings)?;
            if let Some(prefix) = profile_prefix {
                builder = builder
                    .with_profiling(prefix)
                    .map_err(|e| AiError::ort_status(&e, format!("Sana profiling: {e}")))?;
            }
            if logs == DirectMlSessionLogs::Redacted {
                builder = builder
                    .with_logger(std::sync::Arc::new(|level, _, _, _, _| {
                        if level >= ort::logging::LogLevel::Warning {
                            crate::logger::log(format!("[stem] ORT diagnostic: {level:?}"));
                        }
                    }))
                    .map_err(|e| AiError::ort_status(&e, "stem session logger".into()))?
                    .with_log_level(ort::logging::LogLevel::Warning)
                    .map_err(|e| AiError::ort_status(&e, "stem session log level".into()))?;
            } else if std::env::var_os("MIV_SANA_PLACEMENT_LOG").as_deref()
                == Some(std::ffi::OsStr::new("1"))
            {
                let id = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("sana");
                builder = builder
                    .with_log_id(id)
                    .map_err(|e| AiError::ort_status(&e, format!("Sana log_id: {e}")))?
                    .with_logger(std::sync::Arc::new(
                        |level, _category, _id, _location, message| {
                            if crate::logger::is_enabled() {
                                if let Some(line) = sana_placement_log(level, message) {
                                    crate::logger::write(line);
                                }
                            }
                        },
                    ))
                    .map_err(|e| AiError::ort_status(&e, format!("Sana logger: {e}")))?
                    .with_log_level(ort::logging::LogLevel::Verbose)
                    .map_err(|e| AiError::ort_status(&e, format!("Sana log_level: {e}")))?
                    .with_log_verbosity(1)
                    .map_err(|e| AiError::ort_status(&e, format!("Sana log_verbosity: {e}")))?;
            }
            Ok(builder)
        },
        |builder, target| {
            observed.set(target);
            register(builder, target)
        },
        |mut builder| {
            builder.commit_from_file(path).map_err(|error| {
                let is_provider = provider_initialization_failure(error.code(), error.message());
                let detail = AiError::ort_status(
                    &error,
                    format!("Failed to load {}: {error}", path.display()),
                );
                if is_provider {
                    CommitFailure::Provider(detail)
                } else {
                    CommitFailure::Model(detail)
                }
            })
        },
        AiError::log_detail,
        crate::logger::write,
    );
    record_created_session(&result, true, observed.get(), &LAST_ROUTE);
    result.map_err(|error| match error {
        CommitFailure::Provider(error) => DirectMlOnlyError::Provider(error),
        CommitFailure::Model(error) => DirectMlOnlyError::Model(error),
    })
}

fn create_without_cpu_fallback<B, S, E>(
    selected: Option<i32>,
    mut new_builder: impl FnMut(SessionSettings) -> Result<B, E>,
    mut register: impl FnMut(B, Target) -> Result<B, E>,
    mut commit: impl FnMut(B) -> Result<S, CommitFailure<E>>,
    error_log: impl Fn(&E) -> mimageviewer_safe_log::SafeText,
    mut log: impl FnMut(mimageviewer_safe_log::SafeText),
) -> Result<S, CommitFailure<E>> {
    let targets = selected
        .map(Target::Selected)
        .into_iter()
        .chain([Target::Default]);
    for target in targets {
        let builder = new_builder(SESSION_SETTINGS).map_err(CommitFailure::Provider)?;
        let result = match register(builder, target) {
            Ok(builder) => commit(builder),
            Err(error) => Err(CommitFailure::Provider(error)),
        };
        match result {
            Ok(session) => {
                log(crate::safe_format!(
                    "[AI] DirectML-only session initialized: route={}",
                    target_log(target)
                ));
                return Ok(session);
            }
            Err(CommitFailure::Model(error)) => return Err(CommitFailure::Model(error)),
            Err(CommitFailure::Provider(error)) if target == Target::Default => {
                return Err(CommitFailure::Provider(error));
            }
            Err(CommitFailure::Provider(error)) => log(crate::safe_format!(
                "[AI] DirectML-only {} initialization failed: {}; retrying ORT default once with fresh builder",
                target_log(target),
                error_log(&error)
            )),
        }
    }
    unreachable!("ORT default attempt always returns")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn sana_placement_log_keeps_only_level_topic_and_length() {
        use ort::logging::LogLevel;
        for (message, topic) in [
            ("\u{79d8}\u{5bc6} placed on GPU", "placed_on"),
            ("Number of nodes private", "node_count"),
            ("private not assigned", "not_assigned"),
            ("Number of partitions private", "partition_count"),
            ("Memcpy private", "memcpy"),
            ("memcpy private", "memcpy"),
        ] {
            let line = sana_placement_log(LogLevel::Verbose, message).unwrap();
            assert_eq!(
                line.as_str(),
                format!(
                    "[AI Sana ORT] level=Verbose topic={topic} message_chars={}",
                    message.chars().count()
                )
            );
        }
        assert!(sana_placement_log(LogLevel::Info, "\u{79d8}\u{5bc6}").is_none());
        assert_eq!(
            sana_placement_log(LogLevel::Warning, "\u{79d8}\u{5bc6}")
                .unwrap()
                .as_str(),
            "[AI Sana ORT] level=Warning topic=other message_chars=2"
        );
    }

    #[test]
    fn adapter_display_override_restores_after_nested_scope_and_panic() {
        let before = directml_adapter_display();
        with_test_adapter_display(AdapterDisplayState::Unavailable, || {
            assert_eq!(directml_adapter_display(), AdapterDisplayState::Unavailable);
            let result = std::panic::catch_unwind(|| {
                with_test_adapter_display(AdapterDisplayState::Checking, || {
                    assert_eq!(directml_adapter_display(), AdapterDisplayState::Checking);
                    panic!("display fixture unwind");
                });
            });
            assert!(result.is_err());
            assert_eq!(directml_adapter_display(), AdapterDisplayState::Unavailable);
        });
        assert_eq!(directml_adapter_display(), before);
    }

    #[test]
    fn sana_colorize_directml_only_retries_default_with_fresh_settings_and_never_tries_cpu() {
        for selected in [Some(2), None] {
            let attempts = RefCell::new(Vec::new());
            let created = Cell::new(0);
            let result = create_without_cpu_fallback(
                selected,
                |settings| {
                    assert_eq!(settings, SESSION_SETTINGS);
                    created.set(created.get() + 1);
                    Ok::<_, &str>(())
                },
                |(), target| {
                    attempts.borrow_mut().push(target);
                    assert_ne!(target, Target::Cpu);
                    Err("provider unavailable")
                },
                |()| Ok(()),
                |error| crate::safe_format!("detail_chars={}", error.chars().count()),
                |_| {},
            );
            assert_eq!(result, Err(CommitFailure::Provider("provider unavailable")));
            let expected = if selected.is_some() {
                vec![Target::Selected(2), Target::Default]
            } else {
                vec![Target::Default]
            };
            assert_eq!(*attempts.borrow(), expected);
            assert_eq!(created.get(), expected.len());
        }
    }

    #[test]
    fn sana_colorize_directml_only_returns_model_error_without_retry() {
        let attempts = RefCell::new(Vec::new());
        let result = create_without_cpu_fallback(
            Some(3),
            |_| Ok::<_, &str>(()),
            |(), target| {
                attempts.borrow_mut().push(target);
                Ok(())
            },
            |()| Err::<(), _>(CommitFailure::Model("invalid graph")),
            |error| crate::safe_format!("detail_chars={}", error.chars().count()),
            |_| {},
        );
        assert_eq!(result, Err(CommitFailure::Model("invalid graph")));
        assert_eq!(*attempts.borrow(), [Target::Selected(3)]);
    }

    #[test]
    fn sana_colorize_directml_only_retries_provider_commit_failure_and_records_default_success() {
        let attempts = RefCell::new(Vec::new());
        let route = AtomicI64::new(-1);
        let result = create_without_cpu_fallback(
            Some(4),
            |_| Ok::<_, &str>(Target::Cpu),
            |fresh, target| {
                assert_eq!(fresh, Target::Cpu);
                attempts.borrow_mut().push(target);
                Ok(target)
            },
            |target| {
                if target == Target::Selected(4) {
                    Err(CommitFailure::Provider("DML device initialization"))
                } else {
                    Ok(target)
                }
            },
            |error| crate::safe_format!("detail_chars={}", error.chars().count()),
            |_| {},
        );
        assert_eq!(result, Ok(Target::Default));
        assert_eq!(*attempts.borrow(), [Target::Selected(4), Target::Default]);
        record_created_session(&result, true, Target::Default, &route);
        assert_eq!(read_route(&route), RegistrationRoute::OrtDefault);
    }

    fn adapter(id: u32) -> Adapter {
        Adapter {
            name: format!("GPU {id}"),
            luid: AdapterLuid { low: id, high: 7 },
            software: false,
            d3d12: Ok(()),
            dedicated_bytes: 2048 * 1024 * 1024,
            shared_bytes: 8192 * 1024 * 1024,
        }
    }

    #[test]
    fn selection_maps_luid_to_original_unfiltered_adapter_index() {
        let integrated = adapter(1);
        let discrete = adapter(2);
        let mut software = adapter(3);
        software.software = true;
        let mut old = adapter(4);
        old.d3d12 = Err("no D3D12".to_owned());
        assert_eq!(
            select_adapter(&[discrete.clone()], &[discrete.clone()])
                .unwrap()
                .device_id,
            0
        );
        let selected = select_adapter(
            &[
                software.clone(),
                old.clone(),
                discrete.clone(),
                integrated.clone(),
            ],
            &[software, integrated, old, discrete.clone()],
        )
        .unwrap();
        assert_eq!(selected.device_id, 3);
        assert_eq!(selected.luid, discrete.luid);
        assert_eq!(selected.dedicated_bytes, discrete.dedicated_bytes);
        assert_eq!(selected.shared_bytes, discrete.shared_bytes);
    }

    #[test]
    fn selection_rejects_empty_unsupported_and_missing_luid_lists() {
        assert!(select_adapter(&[], &[]).is_err());
        assert!(select_adapter(&[adapter(1)], &[]).is_err());
        let mut software = adapter(1);
        software.software = true;
        let mut old = adapter(2);
        old.d3d12 = Err("unsupported".to_owned());
        assert!(select_adapter(&[software, old], &[adapter(1), adapter(2)]).is_err());
        let mut different_high_part = adapter(1);
        different_high_part.luid.high += 1;
        assert!(select_adapter(&[adapter(1)], &[different_high_part]).is_err());
    }

    #[test]
    fn process_choice_caches_success_and_enumeration_failure_once() {
        for fail in [false, true] {
            let cache = OnceLock::new();
            let calls = Cell::new(0);
            for _ in 0..3 {
                let selected = cached_adapter(&cache, || {
                    calls.set(calls.get() + 1);
                    if fail {
                        Err("DXGI unavailable".to_owned())
                    } else {
                        select_adapter(&[adapter(1)], &[adapter(1)])
                    }
                });
                assert_eq!(selected.is_err(), fail);
            }
            assert_eq!(calls.get(), 1);
        }
    }

    #[test]
    fn display_getter_never_initializes_and_uma_is_information_only() {
        let display = DisplayProbe::new();
        assert_eq!(
            adapter_display_state(display.get()),
            AdapterDisplayState::Checking
        );
        assert!(display.get().is_none());
        assert_eq!(
            adapter_display_state(Some(&Err("DXGI unavailable".into()))),
            AdapterDisplayState::Unavailable
        );
        for inference_first in [false, true] {
            let selected_cache = OnceLock::new();
            let selects = Cell::new(0);
            let choose = || {
                selects.set(selects.get() + 1);
                select_adapter(&[adapter(1)], &[adapter(2), adapter(1)])
            };
            if inference_first {
                let _ = cached_adapter(&selected_cache, choose);
            }
            let selected = cached_adapter(&selected_cache, choose).as_ref().unwrap();
            let route = AtomicI64::new(-2);
            for (uma, expected) in [
                (Ok(true), AdapterKind::Integrated),
                (Ok(false), AdapterKind::Discrete),
                (Err("UMA unavailable".into()), AdapterKind::Unknown),
            ] {
                let info = describe_selected_adapter(selected, |actual| {
                    assert_eq!(actual.device_id, 1);
                    uma
                });
                assert_eq!(info.kind, expected);
                assert_eq!(
                    adapter_display_state(Some(&Ok(info.clone()))),
                    AdapterDisplayState::Ready(info.clone())
                );
                assert_eq!(info.dedicated_bytes, 2048 * 1024 * 1024);
                assert_eq!(info.shared_bytes, 8192 * 1024 * 1024);
                assert_eq!(read_route(&route), RegistrationRoute::OrtDefault);
            }
            assert_eq!(
                cached_adapter(&selected_cache, choose)
                    .as_ref()
                    .unwrap()
                    .device_id,
                selected.device_id
            );
            assert_eq!(
                selects.get(),
                1,
                "display and inference must share the process choice"
            );
        }
    }

    #[test]
    fn route_records_creation_only_and_cached_session_reuse_does_not_change_it() {
        use super::super::model_sessions::ModelSessions;
        use crate::ai::ModelKind;
        let route = AtomicI64::new(-1);
        assert_eq!(read_route(&route), RegistrationRoute::None);
        let mut sessions = ModelSessions::new();
        let a = ModelKind::UpscaleRealEsrGeneralV3;
        let b = ModelKind::DenoiseRealplksr;
        for (target, expected) in [
            (Target::Selected(2), RegistrationRoute::Selected(2)),
            (Target::Default, RegistrationRoute::OrtDefault),
            (Target::Cpu, RegistrationRoute::Cpu),
        ] {
            let failures = match target {
                Target::Selected(_) => vec![],
                Target::Default => vec![Target::Selected(2)],
                Target::Cpu => vec![Target::Selected(2), Target::Default],
            };
            let (result, _, _, _) = fallback_case(&failures, None, false, true, Some(2));
            assert_eq!(result, Ok(target));
            record_created_session(&result, true, target, &route);
            assert_eq!(read_route(&route), expected);
            if target == Target::Selected(2) {
                // Ordinary upscale models are grouped (§1.952): create through
                // the leased path, then return the request lease.
                sessions.acquire_with(a, || Ok::<_, &str>(target)).unwrap();
                sessions.release(a);
            }
            sessions.insert(b, target);
            sessions
                .acquire_with(a, || -> Result<Target, &str> {
                    panic!("cached session recreated")
                })
                .unwrap();
            sessions.release(a);
            assert_eq!(sessions.get_mut(&a).copied(), Some(Target::Selected(2)));
            assert_eq!(read_route(&route), expected);
        }
        let failed: Result<(), &str> = Err("model error");
        record_created_session(&failed, true, Target::Default, &route);
        record_created_session(&Ok::<_, &str>(()), false, Target::Cpu, &route);
        assert_eq!(read_route(&route), RegistrationRoute::Cpu);
    }

    #[derive(Debug)]
    struct FakeBuilder {
        id: usize,
        settings: SessionSettings,
        target: Option<Target>,
    }

    fn fallback_case(
        registration_failures: &[Target],
        commit_failure: Option<Target>,
        model_failure: bool,
        use_directml: bool,
        selected: Option<i32>,
    ) -> (
        Result<Target, &'static str>,
        Vec<Target>,
        usize,
        Vec<String>,
    ) {
        let created = Cell::new(0);
        let selected_count = Cell::new(0);
        let attempts = RefCell::new(Vec::new());
        let logs = RefCell::new(Vec::new());
        let result = create_with_fallback(
            use_directml,
            || {
                selected_count.set(selected_count.get() + 1);
                selected
            },
            |settings| {
                let id = created.get();
                created.set(id + 1);
                Ok(FakeBuilder {
                    id,
                    settings,
                    target: None,
                })
            },
            |mut builder, target| {
                assert_eq!(builder.settings, SESSION_SETTINGS);
                assert_eq!(builder.id, attempts.borrow().len());
                assert!(
                    builder.target.is_none(),
                    "fresh builder must have no previous EP"
                );
                attempts.borrow_mut().push(target);
                if registration_failures.contains(&target) {
                    return Err("registration failure");
                }
                builder.target = Some(target);
                Ok(builder)
            },
            |builder| {
                let target = builder.target.unwrap();
                if commit_failure == Some(target) {
                    if model_failure {
                        Err(CommitFailure::Model("model corruption"))
                    } else {
                        Err(CommitFailure::Provider("DML initialization failed"))
                    }
                } else {
                    Ok(target)
                }
            },
            |error| crate::safe_format!("detail_chars={}", error.chars().count()),
            |line| logs.borrow_mut().push(line.into_string()),
        );
        assert_eq!(created.get(), attempts.borrow().len());
        (
            result,
            attempts.into_inner(),
            selected_count.get(),
            logs.into_inner(),
        )
    }

    #[test]
    fn selected_success_default_retry_and_cpu_use_fresh_configured_builders() {
        for (failures, expected, attempts) in [
            (vec![], Target::Selected(2), vec![Target::Selected(2)]),
            (
                vec![Target::Selected(2)],
                Target::Default,
                vec![Target::Selected(2), Target::Default],
            ),
            (
                vec![Target::Selected(2), Target::Default],
                Target::Cpu,
                vec![Target::Selected(2), Target::Default, Target::Cpu],
            ),
        ] {
            let (result, actual, selects, logs) =
                fallback_case(&failures, None, false, true, Some(2));
            assert_eq!(result, Ok(expected));
            assert_eq!(actual, attempts);
            assert_eq!(selects, 1);
            assert_eq!(logs.len(), actual.len());
            assert!(
                logs.last()
                    .unwrap()
                    .contains(&format!("route={expected:?}"))
            );
        }
    }

    #[test]
    fn pressure_provider_follows_successful_directml_attempt_including_cpu_fallback() {
        use super::super::SessionExecutionProviders as Providers;
        for (use_directml, failures, expected) in [
            (true, vec![], Providers::DirectMl),
            (true, vec![Target::Selected(2)], Providers::DirectMl),
            (
                true,
                vec![Target::Selected(2), Target::Default],
                Providers::WithoutDirectMl,
            ),
            (false, vec![], Providers::WithoutDirectMl),
        ] {
            let (result, _, _, _) = fallback_case(&failures, None, false, use_directml, Some(2));
            assert_eq!(result.unwrap().session_providers(), expected);
        }
    }

    #[test]
    fn session_provider_failure_retries_default_once_but_model_failure_does_not() {
        let (result, attempts, _, _) =
            fallback_case(&[], Some(Target::Selected(2)), false, true, Some(2));
        assert_eq!(result, Ok(Target::Default));
        assert_eq!(attempts, [Target::Selected(2), Target::Default]);
        let (result, attempts, _, _) =
            fallback_case(&[], Some(Target::Selected(2)), true, true, Some(2));
        assert_eq!(result, Err("model corruption"));
        assert_eq!(attempts, [Target::Selected(2)]);
        let (result, attempts, _, _) = fallback_case(
            &[Target::Selected(2)],
            Some(Target::Default),
            true,
            true,
            Some(2),
        );
        assert_eq!(result, Err("model corruption"));
        assert_eq!(attempts, [Target::Selected(2), Target::Default]);
        let (result, attempts, _, _) = fallback_case(
            &[Target::Selected(2)],
            Some(Target::Default),
            false,
            true,
            Some(2),
        );
        assert_eq!(result, Ok(Target::Cpu));
        assert_eq!(
            attempts,
            [Target::Selected(2), Target::Default, Target::Cpu]
        );
    }

    #[test]
    fn cpu_only_does_not_select_and_enumeration_failure_uses_default_once() {
        let (result, attempts, selects, logs) = fallback_case(&[], None, false, false, Some(2));
        assert_eq!(result, Ok(Target::Cpu));
        assert_eq!(attempts, [Target::Cpu]);
        assert_eq!(selects, 0);
        assert!(logs.is_empty());
        let (result, attempts, _, _) = fallback_case(&[Target::Default], None, false, true, None);
        assert_eq!(result, Ok(Target::Cpu));
        assert_eq!(attempts, [Target::Default, Target::Cpu]);
    }

    #[test]
    fn model_error_codes_never_trigger_directml_retry() {
        use ort::ErrorCode;
        for code in [
            ErrorCode::InvalidProtobuf,
            ErrorCode::InvalidGraph,
            ErrorCode::NoSuchFile,
            ErrorCode::NoModel,
            ErrorCode::InvalidArgument,
        ] {
            assert!(!provider_initialization_failure(
                code,
                "DirectML/model.onnx malformed"
            ));
        }
        assert!(!provider_initialization_failure(
            ErrorCode::GenericFailure,
            "unsupported opset"
        ));
        assert!(provider_initialization_failure(
            ErrorCode::GenericFailure,
            "DMLExecutionProvider initialization failed"
        ));
        assert!(provider_initialization_failure(
            ErrorCode::ExecutionProviderFailure,
            "provider failed"
        ));
        assert!(provider_initialization_failure(
            ErrorCode::DeviceReset,
            "device removed"
        ));
    }
}

#[cfg(all(test, windows))]
mod gpu_tests {
    use super::*;
    use ort::ep::directml::DMLSessionBuilderExt;
    use std::path::PathBuf;
    use windows::Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device};
    use windows::core::Interface;

    #[cfg(not(feature = "portable"))]
    #[test]
    fn directml_distribution_product_init_extracts_and_loads_data_dir_companion() {
        crate::test_gpu_group::assert_gpu_test_group();
        const CHILD_ENV: &str = "MIV_DIRECTML_PRODUCT_INIT_DIR";
        if let Some(directory) = std::env::var_os(CHILD_ENV) {
            use std::os::windows::ffi::OsStringExt;
            use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
            use windows::core::w;

            let directory = PathBuf::from(directory);
            let _override_lock = crate::data_dir::test_override_lock();
            // この exact 子テストの終了まで override を維持する。DLL を保持する子の
            // 終了後に親がフォルダを削除するため、子では TempDir を所有しない。
            crate::data_dir::set_test_override(Some(directory.clone()));
            assert_eq!(crate::data_dir::get(), directory);
            assert!(std::fs::read_dir(&directory).unwrap().next().is_none());
            assert!(super::super::ORT_INIT.get().is_none());
            assert!(unsafe { GetModuleHandleW(w!("DirectML.dll")) }.is_err());

            // 前処理を直接呼ばず、製品の初期化入口に配置を任せる。
            let initialized = super::super::ensure_ort_initialized(crate::ai::AiBackend::DirectMl)
                .expect("product DirectML runtime initialization");
            assert_eq!(
                initialized.backend.dll_path,
                directory.join("onnxruntime.dll")
            );
            let _registered = register(
                session_builder(&initialized.environment).unwrap(),
                Target::Default,
            )
            .expect("product DirectML registration");

            let companion = directory.join("DirectML.dll");
            let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/ort/DirectML.dll");
            // System32 で登録できても、製品が同梱版を展開しなければここで必ず失敗する。
            let extracted = std::fs::read(&companion).expect("product must extract DirectML.dll");
            assert!(
                extracted == std::fs::read(vendor).unwrap(),
                "extracted DirectML.dll must match vendor bytes"
            );
            let module = unsafe { GetModuleHandleW(w!("DirectML.dll")) }
                .expect("product registration must load DirectML.dll");
            let mut buffer = vec![0_u16; 32768];
            let length = unsafe { GetModuleFileNameW(Some(module), &mut buffer) } as usize;
            assert!(length > 0 && length < buffer.len(), "complete module path");
            let loaded = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length]));
            assert_eq!(
                std::fs::canonicalize(&loaded).unwrap(),
                std::fs::canonicalize(&companion).unwrap(),
                "product must load the extracted data-dir companion"
            );
            eprintln!("Product DirectML runtime loaded {}", loaded.display());
            return;
        }

        // ORT_INIT と native DLL は process lifetime に固定されるので子へ隔離する。
        // 親は空のフォルダだけを用意し、ORT / DirectML をコピーしない。
        let directory = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "ai::runtime::directml::gpu_tests::directml_distribution_product_init_extracts_and_loads_data_dir_companion", "--nocapture"])
            .env(CHILD_ENV, directory.path())
            .spawn()
            .expect("isolated product DirectML initialization child");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "product DirectML child: {status}");
                break;
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("product DirectML child timed out");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        directory
            .close()
            .expect("remove product DirectML test files");
    }

    #[test]
    fn directml_distribution_loads_ort_companion_before_system32() {
        crate::test_gpu_group::assert_gpu_test_group();
        const CHILD_ENV: &str = "MIV_DIRECTML_DISTRIBUTION_CHILD";
        const DIRECTORY_ENV: &str = "MIV_DIRECTML_DISTRIBUTION_DIR";
        if let Some(case) = std::env::var_os(CHILD_ENV) {
            use std::os::windows::ffi::OsStringExt;
            use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
            use windows::core::w;

            assert!(unsafe { GetModuleHandleW(w!("DirectML.dll")) }.is_err());
            let local = match case.to_str().unwrap() {
                "local" => true,
                "system32" => false,
                other => panic!("unknown DirectML distribution case: {other}"),
            };
            let directory = PathBuf::from(std::env::var_os(DIRECTORY_ENV).unwrap());
            let companion = directory.join("DirectML.dll");
            assert_eq!(companion.exists(), local);
            let environment = super::super::build_ort_environment(
                ort::init_from(directory.join("onnxruntime.dll")).expect("temporary vendor ORT"),
            )
            .expect("vendor environment");
            // System32 の旧版では登録自体は失敗し得る。読み込み元は失敗時も検査する。
            let registration = register(session_builder(&environment).unwrap(), Target::Default);
            let module = unsafe { GetModuleHandleW(w!("DirectML.dll")) }
                .expect("EP registration must load DirectML.dll");
            let mut buffer = vec![0_u16; 32768];
            let length = unsafe { GetModuleFileNameW(Some(module), &mut buffer) } as usize;
            assert!(length > 0 && length < buffer.len(), "complete module path");
            let loaded = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length]));
            let system32 = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join("System32/DirectML.dll");
            let expected = if local { &companion } else { &system32 };
            assert_eq!(
                std::fs::canonicalize(&loaded).unwrap(),
                std::fs::canonicalize(expected).unwrap(),
                "DirectML case={case:?}, registration error={:?}",
                registration.as_ref().err()
            );
            if local {
                assert_ne!(
                    std::fs::canonicalize(&loaded).unwrap(),
                    std::fs::canonicalize(&system32).unwrap()
                );
                registration.expect("bundled DirectML must register on the test GPU");
            }
            eprintln!("DirectML case={case:?}: {}", loaded.display());
            return;
        }
        // DLL と ORT は process lifetime に固定されるため、対照ごとに別 process。
        for case in ["local", "system32"] {
            // DLL を持つ子の終了後に親で削除する。Windows の loaded file lock を避ける。
            let directory = tempfile::tempdir().unwrap();
            let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/ort");
            for name in ["onnxruntime.dll", "onnxruntime_providers_shared.dll"] {
                std::fs::copy(vendor.join(name), directory.path().join(name)).unwrap();
            }
            if case == "local" {
                std::fs::copy(
                    vendor.join("DirectML.dll"),
                    directory.path().join("DirectML.dll"),
                )
                .unwrap();
            }
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "ai::runtime::directml::gpu_tests::directml_distribution_loads_ort_companion_before_system32", "--nocapture"])
                .env(CHILD_ENV, case)
                .env(DIRECTORY_ENV, directory.path())
                .spawn()
                .expect("isolated DirectML distribution child");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            loop {
                if let Some(status) = child.try_wait().unwrap() {
                    assert!(status.success(), "DirectML {case} child: {status}");
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("DirectML {case} child timed out");
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }

    fn queue_luid(builder: &SessionBuilder) -> AdapterLuid {
        let raw = builder
            .d3d_command_queue()
            .expect("vendor ORT supports DML")
            .expect("DML command queue")
            .cast();
        // ORT owns the queue. Borrow without AddRef/Release; builder stays alive
        // throughout the query. GetDevice separately returns an owned reference.
        let queue =
            unsafe { ID3D12CommandQueue::from_raw_borrowed(&raw) }.expect("non-null DML queue");
        let mut device: Option<ID3D12Device> = None;
        unsafe { queue.GetDevice(&mut device) }.expect("queue device");
        let luid = unsafe { device.unwrap().GetAdapterLuid() };
        AdapterLuid {
            low: luid.LowPart,
            high: luid.HighPart,
        }
    }

    #[test]
    fn directml_selected_adapter_and_default_fallback_use_real_vendor_ort() {
        crate::test_gpu_group::assert_gpu_test_group();
        const CHILD_ENV: &str = "MIV_DIRECTML_950_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "ai::runtime::directml::gpu_tests::directml_selected_adapter_and_default_fallback_use_real_vendor_ort", "--nocapture"])
                .env(CHILD_ENV, "1").spawn().expect("isolated DirectML child");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            loop {
                if let Some(status) = child.try_wait().unwrap() {
                    assert!(status.success(), "DirectML child: {status}");
                    return;
                }
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("DirectML child timed out");
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        let environment = super::super::build_ort_environment(
            ort::init_from(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/ort/onnxruntime.dll"),
            )
            .expect("vendor DLL"),
        )
        .expect("vendor environment");
        let selected = enumerate_and_select().expect("hardware D3D12 adapter required");
        let selected_builder = register(
            session_builder(&environment).unwrap(),
            Target::Selected(selected.device_id),
        )
        .expect("selected GPU registration");
        let selected_luid = queue_luid(&selected_builder);
        assert_eq!(selected_luid, selected.luid);
        let default_builder = register(session_builder(&environment).unwrap(), Target::Default)
            .expect("ORT default registration");
        let default_luid = queue_luid(&default_builder);
        eprintln!(
            "selected={} index={} LUID={selected_luid:?}; ORT default LUID={default_luid:?}",
            selected.name, selected.device_id
        );
        assert!(
            register(
                session_builder(&environment).unwrap(),
                Target::Selected(i32::MAX)
            )
            .is_err(),
            "error_on_failure must reject an invalid ID"
        );
        let directory = tempfile::tempdir().unwrap();
        let model_path = directory.path().join("resize.onnx");
        std::fs::write(
            &model_path,
            include_bytes!("upscale/fixtures/resize_f32_2x.onnx"),
        )
        .unwrap();
        for (index, expected_luid) in [
            (selected.device_id, selected.luid),
            (i32::MAX, default_luid),
        ] {
            let attempts = std::cell::RefCell::new(Vec::new());
            let observed = std::cell::RefCell::new(Vec::new());
            let mut session = create_with_fallback(
                true,
                || Some(index),
                |settings| configured_session_builder(&environment, settings),
                |builder, target| {
                    attempts.borrow_mut().push(target);
                    let builder = register(builder, target)?;
                    assert_ne!(target, Target::Cpu, "test must exercise real DirectML");
                    observed.borrow_mut().push((target, queue_luid(&builder)));
                    Ok(builder)
                },
                |mut builder| {
                    builder.commit_from_file(&model_path).map_err(|error| {
                        let failure =
                            provider_initialization_failure(error.code(), error.message());
                        let error = AiError::ort_status(&error, error.to_string());
                        if failure {
                            CommitFailure::Provider(error)
                        } else {
                            CommitFailure::Model(error)
                        }
                    })
                },
                AiError::log_detail,
                |line| eprintln!("{line}"),
            )
            .expect("selected/default fallback session");
            if index == i32::MAX {
                assert_eq!(
                    *attempts.borrow(),
                    [Target::Selected(i32::MAX), Target::Default]
                );
            } else {
                assert_eq!(*attempts.borrow(), [Target::Selected(index)]);
            }
            assert_eq!(observed.borrow().last().unwrap().1, expected_luid);
            assert_eq!(
                observed.borrow().last().unwrap().0,
                if index == i32::MAX {
                    Target::Default
                } else {
                    Target::Selected(index)
                }
            );
            let input =
                ort::value::Tensor::from_array(ndarray::Array4::from_elem((1, 3, 2, 3), 0.5_f32))
                    .unwrap();
            let outputs = session
                .run(ort::inputs![input])
                .expect("small DML inference");
            let (shape, values) = outputs[0].try_extract_tensor::<f32>().unwrap();
            assert_eq!(shape.as_ref(), &[1, 3, 4, 6]);
            assert!(values.iter().all(|&value| (value - 0.5).abs() < 0.001));
        }
    }
}
