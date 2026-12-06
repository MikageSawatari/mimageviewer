//! Bounded Desktop Duplication acquisition. Call only on the preparation
//! worker: every COM/D3D/DXGI resource is created and dropped in this call.
use super::{
    capture_frame_wait::{Acquisition, Source, WaitStats, wait_for_desktop},
    capture_pixels::{
        CaptureRect, Desktop, Output, Rotation, checked_desktop_bytes, checked_mapped_bytes,
        checked_pixel_bytes, normalize_bgra,
    },
    prepare_worker::PreparationToken,
};
use std::{sync::Arc, time::Instant};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::Interface,
};

fn api(operation: &str, error: windows::core::Error) -> String {
    format!(
        "{operation}: HRESULT=0x{:08x}: {error}",
        error.code().0 as u32
    )
}

struct Timing(&'static str, Option<Instant>);
impl Timing {
    fn new(kind: &'static str) -> Self {
        Self(kind, crate::perf::is_enabled().then(Instant::now))
    }
}
impl Drop for Timing {
    fn drop(&mut self) {
        if let Some(start) = self.1 {
            crate::perf::event(
                "ref_board",
                self.0,
                None,
                0,
                &[(
                    "elapsed_us",
                    serde_json::json!(start.elapsed().as_micros() as u64),
                )],
            );
        }
    }
}

struct FrameWaitTiming {
    started: Instant,
    enabled: bool,
    stats: WaitStats,
}
impl Drop for FrameWaitTiming {
    fn drop(&mut self) {
        if self.enabled {
            crate::perf::event(
                "ref_board",
                "capture_frame_acquire",
                None,
                0,
                &[
                    (
                        "elapsed_us",
                        serde_json::json!(self.started.elapsed().as_micros() as u64),
                    ),
                    ("wait_count", serde_json::json!(self.stats.waits)),
                    ("empty_frames", serde_json::json!(self.stats.empty_frames)),
                    ("timeouts", serde_json::json!(self.stats.timeouts)),
                ],
            );
        }
    }
}

struct OutputPlan {
    output: IDXGIOutput,
    rect: CaptureRect,
    rotation: Rotation,
}
struct AdapterPlan {
    adapter: IDXGIAdapter1,
    outputs: Vec<OutputPlan>,
}

/// Allocate no pixel/staging buffers until all full physical monitor rectangles
/// have been checked together. Work-area rectangles are deliberately not used.
fn enumerate(token: &PreparationToken) -> Result<Vec<AdapterPlan>, String> {
    let factory: IDXGIFactory1 =
        unsafe { CreateDXGIFactory1() }.map_err(|e| api("CreateDXGIFactory1 capture", e))?;
    let mut plans = Vec::new();
    let mut adapter_index = 0;
    loop {
        token.ensure_current()?;
        let adapter = match unsafe { factory.EnumAdapters1(adapter_index) } {
            Ok(adapter) => adapter,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => return Err(api("EnumAdapters1 capture", e)),
        };
        adapter_index += 1;
        let mut outputs = Vec::new();
        let mut output_index = 0;
        loop {
            token.ensure_current()?;
            let output = match unsafe { adapter.EnumOutputs(output_index) } {
                Ok(output) => output,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(api("EnumOutputs capture", e)),
            };
            output_index += 1;
            let desc = unsafe { output.GetDesc() }.map_err(|e| api("GetDesc capture output", e))?;
            if !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            let r = desc.DesktopCoordinates;
            let rect = CaptureRect::from_edges(r.left, r.top, r.right, r.bottom)?;
            let rotation = match desc.Rotation {
                DXGI_MODE_ROTATION_UNSPECIFIED | DXGI_MODE_ROTATION_IDENTITY => Rotation::Identity,
                DXGI_MODE_ROTATION_ROTATE90 => Rotation::Clockwise90,
                DXGI_MODE_ROTATION_ROTATE180 => Rotation::Clockwise180,
                DXGI_MODE_ROTATION_ROTATE270 => Rotation::Clockwise270,
                _ => return Err("unsupported capture output rotation".into()),
            };
            outputs.push(OutputPlan {
                output,
                rect,
                rotation,
            });
        }
        if !outputs.is_empty() {
            plans.push(AdapterPlan { adapter, outputs });
        }
    }
    checked_desktop_bytes(plans.iter().flat_map(|a| a.outputs.iter().map(|o| o.rect)))?;
    Ok(plans)
}

/// Frame ownership is independent from cancellation: an acquired frame is
/// always released before its duplication object/device leaves the worker.
struct Frame<'a> {
    duplication: &'a IDXGIOutputDuplication,
    held: bool,
}
impl Frame<'_> {
    fn release(mut self) -> Result<(), String> {
        self.held = false;
        unsafe { self.duplication.ReleaseFrame() }.map_err(|e| api("ReleaseFrame capture", e))
    }
}
impl Drop for Frame<'_> {
    fn drop(&mut self) {
        if self.held {
            if let Err(e) = unsafe { self.duplication.ReleaseFrame() } {
                crate::logger::log(format!("[RefBoard] {}", api("ReleaseFrame capture", e)));
            }
        }
    }
}

struct DesktopFrame<'a> {
    guard: Frame<'a>,
    resource: Option<IDXGIResource>,
}

/// All waits share the deadline that starts immediately after DuplicateOutput.
/// Resource/texture access only happens after the common wait loop accepts the
/// frame. Empty frames are released without inspecting their texture.
struct FrameSource<'a> {
    duplication: &'a IDXGIOutputDuplication,
    token: &'a PreparationToken,
    started: Instant,
}
impl<'a> Source for FrameSource<'a> {
    type Frame = DesktopFrame<'a>;

    fn ensure_current(&mut self) -> Result<(), String> {
        self.token.ensure_current()
    }
    fn elapsed(&mut self) -> std::time::Duration {
        self.started.elapsed()
    }
    fn acquire(&mut self, wait_ms: u32) -> Result<Acquisition<Self::Frame>, String> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        match unsafe {
            self.duplication
                .AcquireNextFrame(wait_ms, &mut info, &mut resource)
        } {
            Ok(()) => Ok(Acquisition::Frame {
                last_present_time: info.LastPresentTime,
                frame: DesktopFrame {
                    guard: Frame {
                        duplication: self.duplication,
                        held: true,
                    },
                    resource,
                },
            }),
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => Ok(Acquisition::Timeout),
            Err(error) => Err(api("AcquireNextFrame capture", error)),
        }
    }
    fn release(&mut self, frame: Self::Frame) -> Result<(), String> {
        frame.guard.release().inspect_err(|error| {
            // Cancellation/deadline keeps its original error, so report even
            // when the common loop discards this release error on that path.
            crate::logger::log(format!("[RefBoard] {error}"));
        })
    }
}
struct Mapping<'a> {
    context: &'a ID3D11DeviceContext,
    texture: &'a ID3D11Texture2D,
}
impl Drop for Mapping<'_> {
    fn drop(&mut self) {
        unsafe { self.context.Unmap(self.texture, 0) };
    }
}

fn capture_output(
    plan: &OutputPlan,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    token: &PreparationToken,
) -> Result<Output, String> {
    token.ensure_current()?;
    // The original DuplicateOutput contract supplies BGRA8, including for HDR
    // desktops; it does not promise accurate HDR tone mapping. Still inspect the
    // actual texture and reject other formats instead of reinterpreting bytes.
    let duplication = {
        let _timing = Timing::new("capture_duplication_new");
        let output: IDXGIOutput1 = plan
            .output
            .cast()
            .map_err(|e| api("IDXGIOutput1 capture", e))?;
        unsafe { output.DuplicateOutput(device) }.map_err(|e| api("DuplicateOutput capture", e))?
    };
    let started = Instant::now();
    let frame = {
        let mut timing = FrameWaitTiming {
            started,
            enabled: crate::perf::is_enabled(),
            stats: WaitStats::default(),
        };
        let mut source = FrameSource {
            duplication: &duplication,
            token,
            started,
        };
        wait_for_desktop(&mut source, &mut timing.stats)?
    };
    token.ensure_current()?;
    let resource = frame
        .resource
        .as_ref()
        .ok_or("AcquireNextFrame returned no capture resource")?;
    let texture: ID3D11Texture2D = resource
        .cast()
        .map_err(|e| api("capture frame texture", e))?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
        || desc.SampleDesc.Count != 1
        || desc.MipLevels != 1
        || desc.ArraySize != 1
    {
        return Err(format!(
            "unsupported capture texture: format={:?}, samples={}, mips={}, array={}",
            desc.Format, desc.SampleDesc.Count, desc.MipLevels, desc.ArraySize
        ));
    }
    checked_pixel_bytes(desc.Width, desc.Height)?;
    if plan.rotation.dimensions(desc.Width, desc.Height) != (plan.rect.width, plan.rect.height) {
        return Err("capture display dimensions changed during acquisition".into());
    }
    let bgra = {
        let _timing = Timing::new("capture_readback");
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..desc
        };
        let mut staging = None;
        unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) }
            .map_err(|e| api("CreateTexture2D capture staging", e))?;
        let staging = staging.ok_or("capture staging texture is null")?;
        unsafe { context.CopyResource(&staging, &texture) };
        token.ensure_current()?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
            .map_err(|e| api("Map capture staging", e))?;
        let _mapping = Mapping {
            context,
            texture: &staging,
        };
        token.ensure_current()?;
        let length = checked_mapped_bytes(desc.Width, desc.Height, mapped.RowPitch as usize)?;
        if mapped.pData.is_null() {
            return Err("capture staging data is null".into());
        }
        // SAFETY: successful Map owns this texture's row-pitched allocation;
        // all dimensions/pitch/caps were checked before constructing the slice.
        let source = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), length) };
        normalize_bgra(
            source,
            desc.Width,
            desc.Height,
            mapped.RowPitch as usize,
            plan.rotation,
        )?
    };
    frame.guard.release()?;
    token.ensure_current()?;
    Ok(Output {
        rect: plan.rect,
        bgra,
    })
}

pub(super) fn acquire(token: &PreparationToken) -> Result<Arc<Desktop>, String> {
    let _timing = Timing::new("capture_acquire_total");
    token.ensure_current()?;
    let plans = {
        let _timing = Timing::new("capture_enumerate");
        enumerate(token)?
    };
    let mut outputs = Vec::new();
    for plan in &plans {
        token.ensure_current()?;
        // Exactly one device and immediate context per adapter, reused by all
        // attached outputs of that adapter, then dropped on this worker.
        let (device, context) = {
            let _timing = Timing::new("capture_device_new");
            let base: IDXGIAdapter = plan.adapter.cast().map_err(|e| api("capture adapter", e))?;
            let mut device = None;
            let mut context = None;
            unsafe {
                D3D11CreateDevice(
                    &base,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            }
            .map_err(|e| api("D3D11CreateDevice capture", e))?;
            (
                device.ok_or("capture device is null")?,
                context.ok_or("capture context is null")?,
            )
        };
        for output in &plan.outputs {
            outputs.push(capture_output(output, &device, &context, token)?);
        }
    }
    // A topology change can happen before overlays exist (and therefore before
    // their WM_DISPLAYCHANGE). Never put the old snapshot on newly arranged
    // monitors. This is one validation pass, not an acquisition retry.
    let current = enumerate(token)?;
    let before: Vec<_> = plans
        .iter()
        .flat_map(|a| a.outputs.iter().map(|o| (o.rect, o.rotation)))
        .collect();
    let after: Vec<_> = current
        .iter()
        .flat_map(|a| a.outputs.iter().map(|o| (o.rect, o.rotation)))
        .collect();
    if before != after {
        return Err("capture display configuration changed during acquisition".into());
    }
    let desktop = Desktop { outputs };
    desktop.validate()?;
    token.ensure_current()?;
    Ok(Arc::new(desktop))
}

#[cfg(test)]
mod tests {
    use super::super::prepare_worker::PreparationControl;
    use super::*;
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        SetThreadDpiAwarenessContext,
    };

    #[test]
    #[ignore = "diagnostic: reads the real desktop; run explicitly on a local Windows desktop"]
    fn production_capture_reports_nonzero_desktop_image_statistics() {
        struct DpiGuard(DPI_AWARENESS_CONTEXT);
        impl Drop for DpiGuard {
            fn drop(&mut self) {
                unsafe { SetThreadDpiAwarenessContext(self.0) };
            }
        }
        // The product is PMv2 process-wide. The test executable is not; without
        // this thread context DXGI output rectangles can be DPI-virtualized.
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        assert!(
            !previous.0.is_null(),
            "could not set PMv2 test thread context"
        );
        let _dpi = DpiGuard(previous);
        let control = PreparationControl::default();
        let desktop = acquire(&control.token()).expect("production desktop acquisition");
        let mut any_nonzero = false;
        for output in &desktop.outputs {
            let mut nonzero = 0u64;
            let mut sum = [0u64; 3];
            for pixel in output.bgra.chunks_exact(4) {
                nonzero += u64::from(pixel[..3].iter().any(|&value| value != 0));
                for channel in 0..3 {
                    sum[channel] += u64::from(pixel[channel]);
                }
            }
            let count = f64::from(output.rect.width) * f64::from(output.rect.height);
            let mean = sum.map(|value| value as f64 / count);
            println!(
                "rect={:?}, dimensions={}x{}, nonzero_bgr_pixels={nonzero}, mean_bgr={mean:?}",
                output.rect, output.rect.width, output.rect.height
            );
            any_nonzero |= nonzero != 0;
        }
        assert!(
            any_nonzero,
            "no output contained a nonzero BGR desktop pixel"
        );
    }
}
