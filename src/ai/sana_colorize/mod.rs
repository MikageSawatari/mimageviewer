//! Sana v1 inference core. App planning and UI wiring are introduced in stage B.
// Stage A intentionally exposes a not-yet-connected service and pure helpers.
#![allow(dead_code)]

pub(crate) mod compose;
pub(crate) mod disk;
pub(crate) mod input;
pub(crate) mod key;
pub(crate) mod light_v6;
pub(crate) mod sampler;
pub(crate) mod service;
pub(crate) mod session;
pub(crate) mod tags;
pub(crate) mod telemetry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AiColorizeResult {
    pub w: usize,
    pub h: usize,
    /// Interleaved RGB, without alpha, at the model resolution.
    pub rgb: Vec<u8>,
}
