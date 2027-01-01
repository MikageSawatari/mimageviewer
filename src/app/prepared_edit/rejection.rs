//! Diagnostics describe existing decisions; they do not own work or change admission.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreparedEditReject {
    Cancelled,
    ItemsGeneration,
    ItemIdentity,
    EditGeneration,
    CompositeKey,
    Context,
    PageIdentity,
    Params,
    ProducerConflict,
    LayersChanged,
    NormalizationRequired,
    FinalBaseChanged,
    SourceMissing,
    SourceArcChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComicExclusion {
    Generation,
    DocumentChanged,
    FontSetChanged,
    FontKeysChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FinalPipelineInvalidation {
    CreativeLutLoaded,
    CreativeLutSettingsChanged,
    ItemsChanged,
    PageEditsReplaced,
    VirtualPagesReprepared,
    EraseGenerationChanged,
    ConcealGenerationChanged,
    EditStagesChanged,
    AdjustmentChanged,
    AiGenerationChanged,
    FinalAiCompleted,
    DisplayEffectReplaced,
    AcceptedAdjustment,
    SessionClosed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreparedEditCancel {
    Rejected(PreparedEditReject),
    EditingEntry,
    DisplayComputing,
    DemandObsolete,
    KeepSetEviction,
    Pressure,
    NextPriority,
    FullResolutionDeferred,
    PipelineInvalidation(FinalPipelineInvalidation),
    RequestSuperseded,
    WorkerDisconnected,
    WorkerFailed,
    SessionRetired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreparedEditDisposition {
    Cancelled(PreparedEditCancel),
    ComicExcluded(ComicExclusion),
}

#[derive(Clone, Debug)]
pub(crate) struct PreparedEditEvent {
    pub request_id: u64,
    pub context: u64,
    #[cfg(test)]
    pub key: FinalCompositeKey,
    pub state: &'static str,
    #[cfg(test)]
    pub frame: Option<u64>,
    #[cfg(test)]
    pub entry: &'static std::panic::Location<'static>,
    #[cfg(test)]
    pub reason: PreparedEditDisposition,
}

#[cfg(test)]
thread_local! {
    static EVENTS: std::cell::RefCell<Option<Vec<PreparedEditEvent>>> = const { std::cell::RefCell::new(None) };
}

/// Opt-in, thread-local observation of the same typed records sent to perf.
/// It is available with perf disabled and never participates in state decisions.
#[cfg(test)]
pub(crate) struct PreparedEditEvents;

#[cfg(test)]
impl PreparedEditEvents {
    pub(crate) fn start() -> Self {
        EVENTS.with_borrow_mut(|events| assert!(events.replace(Vec::new()).is_none()));
        Self
    }
    pub(crate) fn take(&self) -> Vec<PreparedEditEvent> {
        EVENTS.with_borrow_mut(|events| std::mem::take(events.as_mut().unwrap()))
    }
}

#[cfg(test)]
impl Drop for PreparedEditEvents {
    fn drop(&mut self) {
        EVENTS.with_borrow_mut(|events| *events = None);
    }
}

pub(crate) fn observing() -> bool {
    if crate::perf::is_enabled() {
        return true;
    }
    #[cfg(test)]
    return EVENTS.with_borrow(|events| events.is_some());
    #[cfg(not(test))]
    false
}

pub(crate) fn record_pending_disposition(
    pending: &FinalEffectPending,
    key: FinalCompositeKey,
    reason: PreparedEditDisposition,
    frame: Option<u64>,
    pass: Option<usize>,
    entry: &'static std::panic::Location<'static>,
    proof: Option<mimageviewer_safe_log::SafeFields>,
) {
    let Some(input) = pending.state.edit_input() else {
        return;
    };
    if !observing() {
        return;
    }
    let event = PreparedEditEvent {
        request_id: pending.gpu_diagnostics.request_id(),
        context: pending
            .origin
            .unit()
            .map_or(0, |unit| unit.context.serial()),
        #[cfg(test)]
        key,
        state: match &pending.state {
            FinalEffectState::Computing(_) => "computing",
            FinalEffectState::CpuReady(_) => "cpu_ready",
            FinalEffectState::Registering(_) => "registering",
        },
        #[cfg(test)]
        frame,
        #[cfg(test)]
        entry,
        #[cfg(test)]
        reason,
    };
    if crate::perf::is_enabled() {
        let reason_text = match reason {
            PreparedEditDisposition::Cancelled(cancel) => {
                let (nested, word) = match cancel {
                    PreparedEditCancel::Rejected(reason) => (
                        Some("Rejected"),
                        match reason {
                            PreparedEditReject::Cancelled => "Cancelled",
                            PreparedEditReject::ItemsGeneration => "ItemsGeneration",
                            PreparedEditReject::ItemIdentity => "ItemIdentity",
                            PreparedEditReject::EditGeneration => "EditGeneration",
                            PreparedEditReject::CompositeKey => "CompositeKey",
                            PreparedEditReject::Context => "Context",
                            PreparedEditReject::PageIdentity => "PageIdentity",
                            PreparedEditReject::Params => "Params",
                            PreparedEditReject::ProducerConflict => "ProducerConflict",
                            PreparedEditReject::LayersChanged => "LayersChanged",
                            PreparedEditReject::NormalizationRequired => "NormalizationRequired",
                            PreparedEditReject::FinalBaseChanged => "FinalBaseChanged",
                            PreparedEditReject::SourceMissing => "SourceMissing",
                            PreparedEditReject::SourceArcChanged => "SourceArcChanged",
                        },
                    ),
                    PreparedEditCancel::EditingEntry => (None, "EditingEntry"),
                    PreparedEditCancel::DisplayComputing => (None, "DisplayComputing"),
                    PreparedEditCancel::DemandObsolete => (None, "DemandObsolete"),
                    PreparedEditCancel::KeepSetEviction => (None, "KeepSetEviction"),
                    PreparedEditCancel::Pressure => (None, "Pressure"),
                    PreparedEditCancel::NextPriority => (None, "NextPriority"),
                    PreparedEditCancel::FullResolutionDeferred => (None, "FullResolutionDeferred"),
                    PreparedEditCancel::PipelineInvalidation(reason) => (
                        Some("PipelineInvalidation"),
                        match reason {
                            FinalPipelineInvalidation::CreativeLutLoaded => "CreativeLutLoaded",
                            FinalPipelineInvalidation::CreativeLutSettingsChanged => {
                                "CreativeLutSettingsChanged"
                            }
                            FinalPipelineInvalidation::ItemsChanged => "ItemsChanged",
                            FinalPipelineInvalidation::PageEditsReplaced => "PageEditsReplaced",
                            FinalPipelineInvalidation::VirtualPagesReprepared => {
                                "VirtualPagesReprepared"
                            }
                            FinalPipelineInvalidation::EraseGenerationChanged => {
                                "EraseGenerationChanged"
                            }
                            FinalPipelineInvalidation::ConcealGenerationChanged => {
                                "ConcealGenerationChanged"
                            }
                            FinalPipelineInvalidation::EditStagesChanged => "EditStagesChanged",
                            FinalPipelineInvalidation::AdjustmentChanged => "AdjustmentChanged",
                            FinalPipelineInvalidation::AiGenerationChanged => "AiGenerationChanged",
                            FinalPipelineInvalidation::FinalAiCompleted => "FinalAiCompleted",
                            FinalPipelineInvalidation::DisplayEffectReplaced => {
                                "DisplayEffectReplaced"
                            }
                            FinalPipelineInvalidation::AcceptedAdjustment => "AcceptedAdjustment",
                            FinalPipelineInvalidation::SessionClosed => "SessionClosed",
                        },
                    ),
                    PreparedEditCancel::RequestSuperseded => (None, "RequestSuperseded"),
                    PreparedEditCancel::WorkerDisconnected => (None, "WorkerDisconnected"),
                    PreparedEditCancel::WorkerFailed => (None, "WorkerFailed"),
                    PreparedEditCancel::SessionRetired => (None, "SessionRetired"),
                };
                match nested {
                    Some(nested) => crate::safe_format!("Cancelled({nested}({word}))"),
                    None => crate::safe_format!("Cancelled({word})"),
                }
            }
            PreparedEditDisposition::ComicExcluded(exclusion) => {
                let word = match exclusion {
                    ComicExclusion::Generation => "Generation",
                    ComicExclusion::DocumentChanged => "DocumentChanged",
                    ComicExclusion::FontSetChanged => "FontSetChanged",
                    ComicExclusion::FontKeysChanged => "FontKeysChanged",
                };
                crate::safe_format!("ComicExcluded({word})")
            }
        };
        let edit_key = crate::perf_fields!(
            "item_id": key.edit_key.item_id.serial(),
            "items_generation": key.edit_key.items_generation,
            "idx": key.edit_key.idx,
            "source_gen": key.edit_key.source_gen,
            "erase_mask_gen": key.edit_key.erase_mask_gen,
            "local_gen": key.edit_key.local_gen,
            "conceal_mask_gen": key.edit_key.conceal_mask_gen,
            "conceal_gen": key.edit_key.conceal_gen,
        )
        .into_safe_value();
        let mut composite_key = crate::perf_fields!(
            "params_hash": mimageviewer_safe_log::StableId::new(key.params_hash),
            "bg": key.bg,
        );
        composite_key.insert("edit_key", edit_key.clone());
        let mut fields = crate::perf_fields!(
            "request_id": event.request_id,
            "context": event.context,
            "idx": key.edit_key.idx,
            "params_hash": mimageviewer_safe_log::StableId::new(key.params_hash),
            "state": event.state,
            "frame": frame,
            "pass": pass,
            "entry": crate::safe_format!("{}:{}", entry.file().rsplit(['/', '\\']).next().unwrap_or("unknown"), entry.line()),
            "disposition": match reason {
                PreparedEditDisposition::Cancelled(_) => "cancelled",
                PreparedEditDisposition::ComicExcluded(_) => "comic_excluded",
            },
            "reason": reason_text,
        );
        fields.insert("edit_key", edit_key);
        fields.insert("composite_key", composite_key.into_safe_value());
        fields.insert(
            "proof",
            proof.map_or_else(
                || crate::perf_value!(None::<u64>),
                mimageviewer_safe_log::SafeFields::into_safe_value,
            ),
        );
        crate::perf_event!(
            "fs",
            "prepared_edit_disposition",
            key = &input.page_key,
            fields
        );
    }
    #[cfg(test)]
    EVENTS.with_borrow_mut(|events| {
        if let Some(events) = events {
            events.push(event);
        }
    });
}

impl App {
    #[track_caller]
    pub(in crate::app) fn record_prepared_edit_disposition(
        &self,
        key: FinalCompositeKey,
        reason: PreparedEditDisposition,
    ) {
        if !observing() {
            return;
        }
        let Some(pending) = self.final_effect_pending.get(&key) else {
            return;
        };
        let Some(input) = pending.state.edit_input() else {
            return;
        };
        // No document serialization, mask hashing, or allocation identity work
        // unless an observer is enabled. The same source resolver validates B.
        let proof = if crate::perf::is_enabled() {
            let current = self.current_prepared_edit_source(input);
            Some(crate::perf_fields!(
                "expected_allocation": Arc::as_ptr(&input.source) as usize,
                "expected_size": (input.source.resolution()[0], input.source.resolution()[1]),
                "current_allocation": current.as_ref().map(|p| Arc::as_ptr(p) as usize),
                "current_size": current.as_ref().map(|p| { let [w, h] = p.resolution(); (w, h) }),
                "memory_layers_equal": match &input.local {
                    Some(LocalMaterializeLayers::Memory(layers)) => Some(self.local_adjust_page_layers.get(&key.edit_key.idx) == Some(layers)),
                    _ => None,
                },
            ))
        } else {
            None
        };
        record_pending_disposition(
            pending,
            key,
            reason,
            Some(self.frame_counter),
            self.edit_preview_repaint_ctx
                .as_ref()
                .map(egui::Context::current_pass_index),
            std::panic::Location::caller(),
            proof,
        );
    }

    /// Every cancellation records while the request, resources and state still
    /// belong to this map. Legacy jobs retain their previous cancellation policy.
    #[track_caller]
    pub(in crate::app) fn cancel_final_effect_key(
        &mut self,
        key: FinalCompositeKey,
        reason: PreparedEditCancel,
    ) {
        self.record_prepared_edit_disposition(key, PreparedEditDisposition::Cancelled(reason));
        if let Some(pending) = self.final_effect_pending.remove(&key) {
            pending.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests;
