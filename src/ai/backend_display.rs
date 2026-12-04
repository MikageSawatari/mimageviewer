//! Display-only GPU probes. ASR keeps its existing selection/eligibility rule.
#[cfg(all(windows, not(test)))]
use super::asr_worker;
#[cfg(windows)]
use super::asr_worker::GpuDetection;
use super::display_probe::DisplayProbe;
use crate::gpu_info::GpuVendor;

static VENDOR: DisplayProbe<Option<GpuVendor>> = DisplayProbe::new();
static ASR: DisplayProbe<String> = DisplayProbe::new();

#[cfg(not(test))]
pub(crate) fn request(ctx: &egui::Context) {
    VENDOR.request("ai-vendor-display", ctx, || {
        Ok(crate::gpu_info::query_primary_gpu_vendor())
    });
    ASR.request("asr-gpu-display", ctx, detect_asr);
}

pub(crate) fn vendor() -> Option<&'static Result<Option<GpuVendor>, String>> {
    VENDOR.get()
}
pub(crate) fn asr() -> Option<&'static Result<String, String>> {
    ASR.get()
}

#[cfg(all(windows, not(test)))]
fn detect_asr() -> Result<String, String> {
    asr_worker::detect_gpu()
        .map(asr_label)
        .map_err(|e| e.to_string())
}

#[cfg(all(not(windows), not(test)))]
fn detect_asr() -> Result<String, String> {
    Err("文字起こしは Windows で利用できます".into())
}

#[cfg(windows)]
fn asr_label(detection: GpuDetection) -> String {
    match detection {
        GpuDetection::Device(gpu) if gpu.is_eligible() => gpu.device.unwrap().name,
        GpuDetection::Device(_) => "使える GPU がありません".into(),
        GpuDetection::VulkanLoaderUnavailable => {
            "Vulkan に対応したグラフィックスドライバが見つかりません".into()
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::ai::asr_worker::GpuDecision;

    #[test]
    fn asr_display_preserves_selection_and_eligibility() {
        let adapter = crate::ai::worker_gpu::Adapter {
            name: "ASR integrated GPU".into(),
            luid: "123".into(),
            dedicated_bytes: 0,
            software: false,
        };
        assert_eq!(
            asr_label(GpuDetection::Device(GpuDecision {
                device: Some(adapter.clone()),
                vulkan_available: true
            })),
            adapter.name
        );
        assert_eq!(
            asr_label(GpuDetection::Device(GpuDecision {
                device: Some(adapter),
                vulkan_available: false
            })),
            "使える GPU がありません"
        );
        assert_eq!(
            asr_label(GpuDetection::Device(GpuDecision {
                device: None,
                vulkan_available: true
            })),
            "使える GPU がありません"
        );
        assert!(
            asr_label(GpuDetection::VulkanLoaderUnavailable).contains("グラフィックスドライバ")
        );
    }
}
