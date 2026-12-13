//! Immutable upscale-selection definitions and request admission.
//! No model file or settings store is read at this boundary.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use serde::{Deserialize, Serialize};

use super::upscale_selection::UpscaleRequest;
use super::{ImageCategory, ModelKind};
use crate::settings::AiFeatureMode;

pub const SELECT_SLOT_KEYS: [&str; 5] =
    ["select:1", "select:2", "select:3", "select:4", "select:5"];
pub type UpscaleSelectSlots = [Option<UpscaleSelectSlot>; 5];

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UpscaleSelectSlot {
    pub name: String,
    pub rule: UpscaleSelectRule,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UpscaleSelectRule {
    Size {
        metric: SelectionSizeMetric,
        threshold: u64,
        at_least: Option<String>,
        below: Option<String>,
    },
    ImageType {
        photo: Option<String>,
        illustration: Option<String>,
        comic: Option<String>,
        three_d: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionSizeMetric {
    LongEdge,
    ShortEdge,
    Pixels,
}

impl UpscaleSelectSlot {
    pub fn label(&self, number: u8) -> String {
        if self.name.trim().is_empty() {
            format!("選択 {number}")
        } else {
            format!("選択 {number}「{}」", self.name)
        }
    }
}

impl UpscaleSelectRule {
    pub(crate) fn candidates(&self) -> Vec<&Option<String>> {
        match self {
            Self::Size {
                at_least, below, ..
            } => vec![at_least, below],
            Self::ImageType {
                photo,
                illustration,
                comic,
                three_d,
            } => {
                vec![photo, illustration, comic, three_d]
            }
        }
    }

    pub fn uses_category(&self) -> bool {
        matches!(self, Self::ImageType { .. })
    }

    fn selected(&self, [width, height]: [u32; 2], category: ImageCategory) -> Option<&str> {
        match self {
            Self::Size {
                metric,
                threshold,
                at_least,
                below,
            } => {
                let value = match metric {
                    SelectionSizeMetric::LongEdge => u64::from(width.max(height)),
                    SelectionSizeMetric::ShortEdge => u64::from(width.min(height)),
                    SelectionSizeMetric::Pixels => u64::from(width) * u64::from(height),
                };
                if value >= *threshold { at_least } else { below }.as_deref()
            }
            Self::ImageType {
                photo,
                illustration,
                comic,
                three_d,
            } => match category {
                ImageCategory::RealLife => photo,
                ImageCategory::Illustration => illustration,
                ImageCategory::Comic => comic,
                ImageCategory::ThreeD => three_d,
            }
            .as_deref(),
        }
    }
}

/// A missing/unsupported target is a successful result, never a substitute model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnselectedReason {
    NoUpscale,
    EmptySlot,
    ModelUnavailable,
    ModeRestricted,
    NotDownloaded,
    // Reserved terminal note for the script stage.
    ScriptFailed,
}

impl UnselectedReason {
    pub fn note(self) -> &'static str {
        match self {
            Self::NoUpscale => "選択の条件により、拡大していません",
            Self::EmptySlot => "選択の枠が空のため、拡大していません",
            Self::ModelUnavailable => "選択したモデルが使えないため、拡大していません",
            Self::ModeRestricted => "選択したモデルは現在の AI モードでは実行されません",
            Self::NotDownloaded => {
                "選択したモデルが未取得のため、拡大していません (環境設定の AI から取得できます)"
            }
            Self::ScriptFailed => "モデルの選択に失敗したため、拡大していません",
        }
    }
}

#[derive(Clone, Debug)]
pub struct UpscaleSelectionSnapshot {
    pub revision: u64,
    pub slots: UpscaleSelectSlots,
    /// Catalog and availability are captured together. The legacy HQ four rely on
    /// mode admission (HighQuality implies installed). Incomplete startup verification
    /// preserves the saved mode; it and rare file loss use the existing load error path.
    /// HqPackExtra entries use the startup/install projection, unlike these four.
    models: BTreeMap<String, (ModelKind, bool)>,
}

impl UpscaleSelectionSnapshot {
    fn new(revision: u64, slots: UpscaleSelectSlots) -> Self {
        Self::with_downloaded_pack(revision, slots, false)
    }

    fn with_downloaded_pack(revision: u64, slots: UpscaleSelectSlots, downloaded: bool) -> Self {
        Self {
            revision,
            slots,
            models: super::model_catalog::BUILTIN_MODELS
                .iter()
                .filter(|entry| entry.purpose == super::model_catalog::ModelPurpose::Upscale)
                .map(|entry| {
                    let available = !matches!(
                        entry.location,
                        super::model_catalog::ModelLocation::HqPackExtra(_)
                    ) || downloaded;
                    (entry.id.to_owned(), (entry.kind, available))
                })
                .collect(),
        }
    }

    fn has_downloaded_pack(&self) -> bool {
        self.models
            .get(ModelKind::UpscaleNomosUni2x.as_str())
            .is_some_and(|(_, available)| *available)
    }

    pub fn model_digest(&self, kind: ModelKind) -> u64 {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.models
            .get(kind.as_str())
            .map(|(_, available)| *available)
            .hash(&mut hash);
        hash.finish()
    }

    pub fn slot(&self, number: u8) -> Option<&UpscaleSelectSlot> {
        self.slots
            .get(usize::from(number).checked_sub(1)?)?
            .as_ref()
    }

    pub fn selectable(&self, request: &UpscaleRequest) -> bool {
        match request {
            UpscaleRequest::SelectSlot(number) => self.slot(*number).is_some(),
            UpscaleRequest::None | UpscaleRequest::Auto => true,
            UpscaleRequest::Model(kind) => self
                .models
                .values()
                .any(|(model, available)| model == kind && *available),
            UpscaleRequest::Unknown(_) => false,
        }
    }

    pub fn selection_digest(&self, number: u8) -> u64 {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        let slot = self.slot(number);
        // Presentation-only names never affect the selected pixels.
        slot.map(|slot| &slot.rule).hash(&mut hash);
        if let Some(slot) = slot {
            for candidate in slot.rule.candidates() {
                candidate
                    .as_ref()
                    .map(|id| self.models.get(id).map(|(_, available)| *available))
                    .hash(&mut hash);
            }
        }
        hash.finish()
    }

    pub fn evaluate(
        &self,
        number: u8,
        dims: [u32; 2],
        category: ImageCategory,
        mode: AiFeatureMode,
    ) -> Result<ModelKind, UnselectedReason> {
        let slot = self.slot(number).ok_or(UnselectedReason::EmptySlot)?;
        let id = slot
            .rule
            .selected(dims, category)
            .ok_or(UnselectedReason::NoUpscale)?;
        self.evaluate_model(id, mode)
    }

    pub fn evaluate_model(
        &self,
        id: &str,
        mode: AiFeatureMode,
    ) -> Result<ModelKind, UnselectedReason> {
        let (kind, available) = self
            .models
            .get(id)
            .ok_or(UnselectedReason::ModelUnavailable)?;
        if !mode.allows_upscale_model(*kind) {
            return Err(UnselectedReason::ModeRestricted);
        }
        if !available {
            return Err(
                if super::model_catalog::builtin(*kind).is_some_and(|entry| {
                    matches!(
                        entry.location,
                        super::model_catalog::ModelLocation::HqPackExtra(_)
                    )
                }) {
                    UnselectedReason::NotDownloaded
                } else {
                    UnselectedReason::ModelUnavailable
                },
            );
        }
        Ok(*kind)
    }
}

#[allow(dead_code)] // Stage 3 loads the registry asynchronously; tests force Preparing now.
enum SelectionState {
    Preparing,
    Ready(Arc<UpscaleSelectionSnapshot>),
}

/// One App/process owner, shared with workers and Remote; never context-mounted.
#[derive(Clone)]
pub struct UpscaleSelectionOwner {
    shared: Arc<(Mutex<SelectionState>, Condvar, Mutex<Option<egui::Context>>)>,
}

impl Default for UpscaleSelectionOwner {
    fn default() -> Self {
        Self::new(Default::default())
    }
}

impl UpscaleSelectionOwner {
    pub fn new(slots: UpscaleSelectSlots) -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(SelectionState::Ready(Arc::new(
                    UpscaleSelectionSnapshot::new(1, slots),
                ))),
                Condvar::new(),
                Mutex::new(None),
            )),
        }
    }

    pub fn capture(&self) -> UpscaleSelectionAdmission {
        match &*self.shared.0.lock().unwrap_or_else(|e| e.into_inner()) {
            SelectionState::Ready(snapshot) => UpscaleSelectionAdmission::Ready(snapshot.clone()),
            SelectionState::Preparing => UpscaleSelectionAdmission::Preparing(self.clone()),
        }
    }

    pub fn publish(&self, slots: UpscaleSelectSlots) {
        self.publish_projection(Some(slots), None);
    }

    /// Projection of the existing startup result/install completion, never a new scan.
    pub fn publish_downloaded_pack(&self, downloaded: bool) {
        self.publish_projection(None, Some(downloaded));
    }

    fn publish_projection(&self, slots: Option<UpscaleSelectSlots>, downloaded: Option<bool>) {
        let mut state = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        let (slots, downloaded) = match &*state {
            SelectionState::Ready(snapshot) => (
                slots.unwrap_or_else(|| snapshot.slots.clone()),
                downloaded.unwrap_or_else(|| snapshot.has_downloaded_pack()),
            ),
            SelectionState::Preparing => (slots.unwrap_or_default(), downloaded.unwrap_or(false)),
        };
        let revision = match &*state {
            SelectionState::Ready(snapshot)
                if snapshot.slots == slots && snapshot.has_downloaded_pack() == downloaded =>
            {
                return;
            }
            SelectionState::Ready(snapshot) => snapshot.revision.wrapping_add(1),
            SelectionState::Preparing => 1,
        };
        *state = SelectionState::Ready(Arc::new(UpscaleSelectionSnapshot::with_downloaded_pack(
            revision, slots, downloaded,
        )));
        self.shared.1.notify_all();
        drop(state);
        if let Some(ctx) = self
            .shared
            .2
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            ctx.request_repaint();
        }
    }

    pub fn watch(&self, ctx: &egui::Context) {
        let mut repaint = self.shared.2.lock().unwrap_or_else(|e| e.into_inner());
        if repaint.is_none() {
            *repaint = Some(ctx.clone());
        }
    }

    #[cfg(test)]
    pub(crate) fn preparing_for_test() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(SelectionState::Preparing),
                Condvar::new(),
                Mutex::new(None),
            )),
        }
    }
}

#[derive(Clone)]
pub enum UpscaleSelectionAdmission {
    Ready(Arc<UpscaleSelectionSnapshot>),
    Preparing(UpscaleSelectionOwner),
}

#[derive(Clone, Debug)]
pub struct AdmittedUpscaleSelection {
    pub request: UpscaleRequest,
    pub snapshot: Option<Arc<UpscaleSelectionSnapshot>>,
    /// None means an ordinary image: use the actual final-pipeline input dimensions.
    pub canonical_dims: Option<[u32; 2]>,
}

impl AdmittedUpscaleSelection {
    pub fn builtin(request: UpscaleRequest) -> Self {
        assert!(!request.needs_selection_snapshot());
        Self {
            request,
            snapshot: None,
            canonical_dims: None,
        }
    }
    pub fn selection_digest(&self) -> Option<u64> {
        match self.request {
            UpscaleRequest::SelectSlot(number) => Some(
                self.snapshot
                    .as_ref()
                    .expect("selection-slot admission requires a Ready snapshot")
                    .selection_digest(number),
            ),
            UpscaleRequest::Model(kind) if self.request.needs_selection_snapshot() => Some(
                self.snapshot
                    .as_ref()
                    .expect("extra-model admission requires a Ready snapshot")
                    .model_digest(kind),
            ),
            _ => None,
        }
    }
}

impl UpscaleSelectionAdmission {
    pub fn try_admit(
        &self,
        request: UpscaleRequest,
        canonical_dims: Option<[u32; 2]>,
    ) -> Option<AdmittedUpscaleSelection> {
        if !request.needs_selection_snapshot() {
            return Some(AdmittedUpscaleSelection {
                request,
                snapshot: None,
                canonical_dims: None,
            });
        }
        match self {
            Self::Ready(snapshot) => Some(AdmittedUpscaleSelection {
                request,
                snapshot: Some(snapshot.clone()),
                canonical_dims,
            }),
            Self::Preparing(owner) => match owner.capture() {
                Self::Ready(snapshot) => Some(AdmittedUpscaleSelection {
                    request,
                    snapshot: Some(snapshot),
                    canonical_dims,
                }),
                Self::Preparing(_) => None,
            },
        }
    }

    /// Worker only. Condvar wait is bounded to observe cancellation; no polling lock/sleep.
    pub fn admit(
        &self,
        request: UpscaleRequest,
        canonical_dims: Option<[u32; 2]>,
        cancel: &AtomicBool,
    ) -> Option<AdmittedUpscaleSelection> {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        if let Some(admitted) = self.try_admit(request.clone(), canonical_dims) {
            return Some(admitted);
        }
        let Self::Preparing(owner) = self else {
            unreachable!()
        };
        let mut state = owner.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            if let SelectionState::Ready(snapshot) = &*state {
                return Some(AdmittedUpscaleSelection {
                    request,
                    snapshot: Some(snapshot.clone()),
                    canonical_dims,
                });
            }
            state = owner
                .shared
                .1
                .wait_timeout(state, std::time::Duration::from_millis(50))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

/// Metadata-only common projection, independent of zoom, render cap and route.
pub fn canonical_pdf_selection_dims(
    content_type: crate::pdf_loader::PdfPageContentType,
    points: Option<crate::pdf_loader::PdfPageSizePoints>,
) -> Option<[u32; 2]> {
    if let Some(dims) = crate::pdf_loader::canonical_pdf_raster_dims(content_type) {
        return Some(dims);
    }
    if !matches!(content_type, crate::pdf_loader::PdfPageContentType::Vector) {
        return None;
    }
    let points = points?;
    let axis = |value: f32| {
        (value.is_finite() && value > 0.0).then(|| {
            (f64::from(value) * 300.0 / 72.0)
                .round()
                .max(1.0)
                .min(u32::MAX as f64) as u32
        })
    };
    Some([axis(points.width)?, axis(points.height)?])
}

#[cfg(test)]
mod tests;
