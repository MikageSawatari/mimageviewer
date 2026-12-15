//! Logical overlay selection. Admission never inspects pixels or the filesystem.
#[cfg(test)]
use std::sync::Arc;

use super::ModelKind;
use super::model_catalog::UpscaleModelRef;
use super::upscale::AiProcessSizeLimit;
use crate::adjustment::AdjustParams;
use crate::mangajanai_addon::{InstallationState, Snapshot};
use crate::settings::AiFeatureMode;

#[cfg(test)]
mod tests;

/// Logical upscale request decoded from the unchanged saved model string.
/// Unknown values stay in saved parameters, but do not request processing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpscaleRequest {
    #[default]
    None,
    Auto,
    Model(UpscaleModelRef),
    SelectSlot(u8),
    Unknown(String),
}

impl UpscaleRequest {
    pub fn from_saved(value: Option<&str>) -> Self {
        match value {
            None => Self::None,
            Some("auto") => Self::Auto,
            Some(value) if super::upscale_slots::SELECT_SLOT_KEYS.contains(&value) => {
                Self::SelectSlot(value.as_bytes()[7] - b'0')
            }
            Some(value) => UpscaleModelRef::from_saved(value)
                .map(Self::Model)
                .unwrap_or_else(|| Self::Unknown(value.to_owned())),
        }
    }

    pub fn is_requested(&self) -> bool {
        matches!(self, Self::Auto | Self::Model(_) | Self::SelectSlot(_))
    }

    pub fn needs_selection_snapshot(&self) -> bool {
        matches!(self, Self::SelectSlot(_))
            || matches!(self, Self::Model(UpscaleModelRef::User(_)))
            || matches!(self, Self::Model(UpscaleModelRef::Builtin(kind)) if super::model_catalog::builtin(*kind)
                .is_some_and(|entry| matches!(entry.location, super::model_catalog::ModelLocation::HqPackExtra(_))))
    }

    pub fn model_kind(&self) -> Option<ModelKind> {
        match self {
            Self::Model(model) => model.builtin(),
            Self::None | Self::Auto | Self::SelectSlot(_) | Self::Unknown(_) => None,
        }
    }
}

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

/// The request-only limit projection shared by every pixel-free admission route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AiAdmissionLimits {
    pub(crate) upscale: AiProcessSizeLimit,
    pub(crate) denoise: AiProcessSizeLimit,
}

fn manga_upscale_possible(
    overlay: Option<MangaOverlay>,
    mode: AiFeatureMode,
    snapshot: &Snapshot,
) -> bool {
    overlay.is_some()
        && mode == AiFeatureMode::HighQuality
        && matches!(
            availability(snapshot),
            Availability::Available | Availability::Checking
        )
}

pub(crate) fn admission_size_limits(
    upscale_limit: AiProcessSizeLimit,
    manga_upscale_limit: AiProcessSizeLimit,
    denoise_limit: AiProcessSizeLimit,
    overlay: Option<MangaOverlay>,
    mode: AiFeatureMode,
    snapshot: &Snapshot,
) -> AiAdmissionLimits {
    let manga_possible = manga_upscale_possible(overlay, mode, snapshot);
    AiAdmissionLimits {
        upscale: if manga_possible {
            effective_manga_size_limit(upscale_limit, manga_upscale_limit)
        } else {
            upscale_limit
        },
        denoise: denoise_limit,
    }
}

fn effective_manga_size_limit(
    usual: AiProcessSizeLimit,
    manga: AiProcessSizeLimit,
) -> AiProcessSizeLimit {
    AiProcessSizeLimit {
        long_edge_px: usual
            .long_edge_px
            .max(usual.short_edge_px)
            .max(manga.long_edge_px.max(manga.short_edge_px)),
        short_edge_px: usual
            .long_edge_px
            .min(usual.short_edge_px)
            .max(manga.long_edge_px.min(manga.short_edge_px)),
    }
}

/// Only request-relevant settings participate in shared caches and fingerprints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct AiSizeLimitKey {
    pub(crate) upscale: Option<(u32, u32)>,
    pub(crate) manga_upscale: Option<(u32, u32)>,
    pub(crate) denoise: Option<(u32, u32)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) selection_digest: Option<u64>,
}

impl std::hash::Hash for AiSizeLimitKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.upscale.hash(state);
        self.manga_upscale.hash(state);
        self.denoise.hash(state);
        // Preserve the exact released hash stream for every existing request.
        if let Some(digest) = self.selection_digest {
            "upscale_selection".hash(state);
            digest.hash(state);
        }
    }
}

pub(crate) fn relevant_size_limits(
    mode: AiFeatureMode,
    params: &AdjustParams,
    upscale_limit: AiProcessSizeLimit,
    manga_upscale_limit: AiProcessSizeLimit,
    denoise_limit: AiProcessSizeLimit,
    snapshot: &Snapshot,
) -> AiSizeLimitKey {
    let limits = admission_size_limits(
        upscale_limit,
        manga_upscale_limit,
        denoise_limit,
        params.manga_overlay(),
        mode,
        snapshot,
    );
    let canonical = |limit: AiProcessSizeLimit| {
        (
            limit.long_edge_px.max(limit.short_edge_px),
            limit.long_edge_px.min(limit.short_edge_px),
        )
    };
    let upscale = upscale_candidate(mode, params);
    let manga_possible = manga_upscale_possible(params.manga_overlay(), mode, snapshot);
    AiSizeLimitKey {
        upscale: upscale.then(|| canonical(upscale_limit)),
        manga_upscale: (upscale && manga_possible).then(|| canonical(limits.upscale)),
        denoise: super::final_pipeline::effective_denoise_request(mode, params)
            .map(|_| canonical(limits.denoise)),
        selection_digest: None,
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
    /// 対象だった AI 着色が Applied にならなかったページだけに付ける。
    pub ai_colorize_skipped: bool,
    pub upscale_size_limited: bool,
    pub upscale_model: Option<UpscaleModelRef>,
    pub manga_unavailable: Option<MangaUnavailable>,
    pub upscale_unselected: Option<super::upscale_slots::UnselectedReason>,
    pub selection_slot: Option<u8>,
}
impl AiResultInfo {
    pub fn note(self) -> Option<String> {
        if let Some(reason) = self.upscale_unselected {
            return Some(reason.note().to_owned());
        }
        self.manga_note()
    }

    /// Page annotations and notifications have different policies. Ordinary
    /// selection no-ops remain visible in `note`, without warning on every page.
    pub fn toast_note(self) -> Option<String> {
        match self.upscale_unselected {
            Some(
                super::upscale_slots::UnselectedReason::NotDownloaded
                | super::upscale_slots::UnselectedReason::ScriptFailed,
            ) => self.note(),
            _ => self.manga_note(),
        }
    }

    fn manga_note(self) -> Option<String> {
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
    pub ai_colorize_skipped: usize,
    pub base_upscale: usize,
    pub no_upscale: usize,
}
impl AiNoteCounts {
    pub fn add(&mut self, info: AiResultInfo) {
        if info.ai_colorize_skipped {
            self.ai_colorize_skipped += 1;
        }
        if info.manga_unavailable.is_some() {
            if info.upscale_model.is_some() {
                self.base_upscale += 1;
            } else {
                self.no_upscale += 1;
            }
        }
    }
    pub fn suffix(self) -> String {
        let mut suffix = String::new();
        if self.base_upscale > 0 || self.no_upscale > 0 {
            suffix.push_str(&format!(
                " (MangaJaNai が使えないため、通常のモデルで拡大 {} 件 / 拡大なし {} 件)",
                self.base_upscale, self.no_upscale
            ));
        }
        if self.ai_colorize_skipped > 0 {
            suffix.push_str(&format!(" (AI 着色なし {} 件)", self.ai_colorize_skipped));
        }
        suffix
    }
}

#[cfg(test)]
mod ai_colorize_note_tests {
    use super::*;

    #[test]
    fn ai_colorize_note_counts_are_independent_of_mangajanai_notes() {
        let mut counts = AiNoteCounts::default();
        assert!(counts.suffix().is_empty());
        counts.add(AiResultInfo {
            ai_colorize_skipped: true,
            ..Default::default()
        });
        assert_eq!(counts.suffix(), " (AI 着色なし 1 件)");
        counts.add(AiResultInfo {
            ai_colorize_skipped: true,
            manga_unavailable: Some(MangaUnavailable::NotInstalled),
            ..Default::default()
        });
        assert_eq!(counts.base_upscale, 0);
        assert_eq!(counts.no_upscale, 1);
        assert_eq!(counts.ai_colorize_skipped, 2);
        assert!(counts.suffix().ends_with(" (AI 着色なし 2 件)"));
        assert!(counts.suffix().contains("拡大なし 1 件"));
    }
}

#[derive(Clone)]
pub(crate) struct FinalAiSelection {
    pub(crate) params: AdjustParams,
    pub(crate) mode: AiFeatureMode,
    pub(crate) upscale_limit: super::upscale::AiProcessSizeLimit,
    pub(crate) manga_upscale_limit: super::upscale::AiProcessSizeLimit,
    pub(crate) denoise_limit: super::upscale::AiProcessSizeLimit,
    pub(crate) snapshot: crate::mangajanai_addon::MangaAdmitted,
    pub(crate) upscale: super::upscale_slots::AdmittedUpscaleSelection,
}
impl FinalAiSelection {
    pub(crate) fn preparing(&self) -> bool {
        self.mode == AiFeatureMode::HighQuality
            && self.params.manga_overlay().is_some()
            && availability(&self.snapshot.models) == Availability::Checking
    }
}

/// Candidate admission includes overlay-only selections, also when unavailable:
/// those requests must produce a completed result carrying a note.
pub(crate) fn upscale_candidate(mode: AiFeatureMode, params: &AdjustParams) -> bool {
    mode != AiFeatureMode::Disabled
        && (params.manga_overlay().is_some()
            || super::final_pipeline::effective_base_upscale_request(mode, params).is_requested())
}

pub(crate) fn resolve_upscale(
    image: &egui::ColorImage,
    selection: &FinalAiSelection,
    category: Option<super::ImageCategory>,
) -> AiResultInfo {
    let params = &selection.params;
    let mode = selection.mode;
    let [w, h] = image.resolution();
    if !upscale_candidate(mode, params) {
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
                InstallationState::Checking if mode == AiFeatureMode::HighQuality => {
                    unreachable!("admission must await verification")
                }
                InstallationState::Installed(_) if mode == AiFeatureMode::HighQuality => {
                    if !super::upscale::should_process_rect(
                        w as u32,
                        h as u32,
                        effective_manga_size_limit(
                            selection.upscale_limit,
                            selection.manga_upscale_limit,
                        ),
                    ) {
                        info.upscale_size_limited = true;
                        return info;
                    }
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
                    info.upscale_model = Some(
                        crate::mangajanai_addon::MODELS[band + if x2 { 0 } else { 7 }]
                            .kind
                            .into(),
                    );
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
    if !super::upscale::should_process_rect(w as u32, h as u32, selection.upscale_limit) {
        info.upscale_size_limited = true;
        return info;
    }
    info.upscale_model = match &selection.upscale.request {
        UpscaleRequest::Model(kind) if selection.upscale.request.needs_selection_snapshot() => {
            let result = selection
                .upscale
                .snapshot
                .as_ref()
                .expect("extra model requires the admitted Ready snapshot")
                .evaluate_model(&kind.as_saved(), mode);
            match result {
                Ok(kind) => Some(kind),
                Err(reason) => {
                    info.upscale_unselected = Some(reason);
                    None
                }
            }
        }
        UpscaleRequest::Model(kind) => kind.allows_upscale(mode).then_some(*kind),
        UpscaleRequest::Auto => {
            let category = category.unwrap_or_else(|| {
                super::classify::classify_heuristic(&crate::app::color_image_to_dynamic(image))
            });
            mode.auto_upscale_model(category).map(Into::into)
        }
        UpscaleRequest::SelectSlot(number) => {
            let snapshot = selection
                .upscale
                .snapshot
                .as_ref()
                .expect("slot evaluation must use the admitted Ready snapshot");
            let category = if snapshot
                .slot(*number)
                .is_some_and(|slot| slot.rule.uses_category())
            {
                category.unwrap_or_else(|| {
                    super::classify::classify_heuristic(&crate::app::color_image_to_dynamic(image))
                })
            } else {
                super::ImageCategory::RealLife
            };
            let dims = selection.upscale.canonical_dims.unwrap_or([
                u32::try_from(w).unwrap_or(u32::MAX),
                u32::try_from(h).unwrap_or(u32::MAX),
            ]);
            info.selection_slot = Some(*number);
            let result = snapshot.evaluate(*number, dims, category, mode);
            let label = snapshot
                .slot(*number)
                .map_or_else(|| format!("選択 {number}"), |slot| slot.label(*number));
            crate::logger::log(format!(
                "[AI] {label} → {}",
                result
                    .as_ref()
                    .map_or("拡大しない", |kind| kind.display_label())
            ));
            match result {
                Ok(kind) => Some(kind),
                Err(reason) => {
                    info.upscale_unselected = Some(reason);
                    None
                }
            }
        }
        UpscaleRequest::None | UpscaleRequest::Unknown(_) => None,
    };
    info
}
