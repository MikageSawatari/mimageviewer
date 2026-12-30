use std::sync::{Arc, Weak};

pub use crate::idle_release::{
    JobHold as AiJobHold, UseLease as AiUse, UseTracker as AiUseTracker,
};

pub(super) fn start(owner: Weak<super::runtime::AiRuntimeInitOwner>, tracker: Arc<AiUseTracker>) {
    crate::idle_release::start(
        owner,
        tracker,
        "ai-idle-release",
        "[AI]",
        |owner, reason| {
            let (models, external, trt_worker) = owner.release_idle_resources();
            if !models.is_empty() || external > 0 || trt_worker {
                crate::logger::log(format!(
                    "[AI] idle release: reason={reason} models={models:?} external={external} trt_worker={trt_worker}"
                ));
            }
            false
        },
    );
}
