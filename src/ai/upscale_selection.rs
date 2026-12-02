//! Logical overlay selection. Admission never inspects pixels or the filesystem.
#[cfg(test)]
use std::sync::Arc;

use super::ModelKind;
use crate::adjustment::AdjustParams;
use crate::mangajanai_addon::{InstallationState, Snapshot};
use crate::settings::AiFeatureMode;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MangaScope {
    Mono,
    All,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MangaScale {
    Auto,
    X2,
    X4,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MangaOverlay {
    pub scope: MangaScope,
    pub scale: MangaScale,
}
impl MangaOverlay {
    pub fn parse(value: &str) -> Option<Self> {
        let (scope, scale) = value.split_once(':')?;
        Some(Self {
            scope: match scope {
                "mono" => MangaScope::Mono,
                "all" => MangaScope::All,
                _ => return None,
            },
            scale: match scale {
                "auto" => MangaScale::Auto,
                "2x" => MangaScale::X2,
                "4x" => MangaScale::X4,
                _ => return None,
            },
        })
    }
    pub fn as_str(self) -> &'static str {
        match (self.scope, self.scale) {
            (MangaScope::Mono, MangaScale::Auto) => "mono:auto",
            (MangaScope::Mono, MangaScale::X2) => "mono:2x",
            (MangaScope::Mono, MangaScale::X4) => "mono:4x",
            (MangaScope::All, MangaScale::Auto) => "all:auto",
            (MangaScope::All, MangaScale::X2) => "all:2x",
            (MangaScope::All, MangaScale::X4) => "all:4x",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayAdmission {
    Allowed,
    Preparing,
    DownloadNeeded,
    ModeRestricted,
}
pub fn admit_overlay(
    value: Option<MangaOverlay>,
    mode: AiFeatureMode,
    snapshot: &Snapshot,
) -> OverlayAdmission {
    if value.is_none() {
        return OverlayAdmission::Allowed;
    }
    if mode != AiFeatureMode::HighQuality {
        return OverlayAdmission::ModeRestricted;
    }
    match snapshot.state {
        InstallationState::Checking => OverlayAdmission::Preparing,
        InstallationState::Installed(_) => OverlayAdmission::Allowed,
        _ => OverlayAdmission::DownloadNeeded,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub enum Availability {
    Checking,
    Available,
    Unavailable,
}
pub fn availability(snapshot: &Snapshot) -> Availability {
    match snapshot.state {
        InstallationState::Checking => Availability::Checking,
        InstallationState::Installed(_) => Availability::Available,
        _ => Availability::Unavailable,
    }
}

/// The note is attached only to a page for which the overlay would have run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MangaUnavailable {
    NotInstalled,
    RemovalPending,
    LightMode,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AiResultInfo {
    pub upscale_model: Option<ModelKind>,
    pub manga_unavailable: Option<MangaUnavailable>,
}
impl AiResultInfo {
    pub fn note(self) -> Option<String> {
        self.manga_unavailable.map(|_| match self.upscale_model {
            Some(kind) => format!(
                "MangaJaNai が使えないため、通常のモデル ({}) で拡大しています",
                kind.display_label()
            ),
            None => "MangaJaNai が使えないため、拡大していません".to_owned(),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AiNoteCounts {
    pub base_upscale: usize,
    pub no_upscale: usize,
}
impl AiNoteCounts {
    pub fn add(&mut self, info: AiResultInfo) {
        if info.manga_unavailable.is_some() {
            if info.upscale_model.is_some() {
                self.base_upscale += 1;
            } else {
                self.no_upscale += 1;
            }
        }
    }
    pub fn suffix(self) -> String {
        if self == Self::default() {
            String::new()
        } else {
            format!(
                " (MangaJaNai が使えないため、通常のモデルで拡大 {} 件 / 拡大なし {} 件)",
                self.base_upscale, self.no_upscale
            )
        }
    }
}

#[derive(Clone)]
pub(crate) struct FinalAiSelection {
    pub(crate) params: AdjustParams,
    pub(crate) mode: AiFeatureMode,
    pub(crate) upscale_limit: super::upscale::AiProcessSizeLimit,
    pub(crate) denoise_limit: super::upscale::AiProcessSizeLimit,
    pub(crate) snapshot: crate::mangajanai_addon::MangaAdmitted,
}
impl FinalAiSelection {
    pub(crate) fn preparing(&self) -> bool {
        self.mode != AiFeatureMode::Disabled
            && self.params.manga_overlay().is_some()
            && availability(&self.snapshot.models) == Availability::Checking
    }
}

/// Candidate admission includes overlay-only selections, also when unavailable:
/// those requests must produce a completed result carrying a note.
pub(crate) fn upscale_candidate(mode: AiFeatureMode, params: &AdjustParams) -> bool {
    mode != AiFeatureMode::Disabled
        && (params.manga_overlay().is_some()
            || super::final_pipeline::effective_base_upscale_request(mode, params).is_some())
}

pub(crate) fn resolve_upscale(
    image: &egui::ColorImage,
    selection: &FinalAiSelection,
    category: Option<super::ImageCategory>,
) -> AiResultInfo {
    let params = &selection.params;
    let mode = selection.mode;
    let [w, h] = image.size;
    if !upscale_candidate(mode, params)
        || !super::upscale::should_process_rect(w as u32, h as u32, selection.upscale_limit)
    {
        return AiResultInfo::default();
    }
    let mut info = AiResultInfo::default();
    if let Some(overlay) = params.manga_overlay() {
        let applies = match overlay.scope {
            MangaScope::All => true,
            MangaScope::Mono => {
                let started = std::time::Instant::now();
                let mono = crate::colorize::is_near_monochrome(
                    image,
                    params.manga_mono_tolerance.clamp(1, 64),
                );
                crate::perf::event(
                    "ai",
                    "mangajanai_monochrome",
                    None,
                    0,
                    &[
                        (
                            "ms",
                            serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                        ),
                        ("height", serde_json::json!(h)),
                        ("monochrome", serde_json::json!(mono)),
                    ],
                );
                mono
            }
        };
        if applies {
            match &selection.snapshot.models.state {
                InstallationState::Checking => unreachable!("admission must await verification"),
                InstallationState::Installed(_) if mode == AiFeatureMode::HighQuality => {
                    let heights = [1200usize, 1300, 1400, 1500, 1600, 1920, 2048];
                    let band = heights
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, height)| height.abs_diff(h))
                        .unwrap()
                        .0;
                    let x2 = match overlay.scale {
                        MangaScale::X2 => true,
                        MangaScale::X4 => false,
                        MangaScale::Auto => h >= 1080,
                    };
                    info.upscale_model =
                        Some(crate::mangajanai_addon::MODELS[band + if x2 { 0 } else { 7 }].kind);
                    return info;
                }
                _ => {
                    info.manga_unavailable = Some(if mode == AiFeatureMode::Light {
                        MangaUnavailable::LightMode
                    } else if matches!(
                        selection.snapshot.models.state,
                        InstallationState::RemovalPending
                    ) {
                        MangaUnavailable::RemovalPending
                    } else {
                        MangaUnavailable::NotInstalled
                    })
                }
            }
        }
    }
    info.upscale_model = super::final_pipeline::effective_base_upscale_request(mode, params)
        .and_then(|request| {
            request.or_else(|| {
                let category = category.unwrap_or_else(|| {
                    super::classify::classify_heuristic(&crate::app::color_image_to_dynamic(image))
                });
                mode.auto_upscale_model(category)
            })
        });
    info
}
