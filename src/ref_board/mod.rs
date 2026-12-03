//! Sticky-note board values, pure transitions/geometry and persistent snapshots.
//! App uses a service; USER32 and worker join ownership remain outside its pass.
//!
//! Production callers use `store_worker`; `store` is the synchronous worker-side
//! implementation. Opening, image coding and SQLite work must stay off the UI thread.

// P2b item windows are not connected yet.
#![allow(dead_code)]

pub(crate) mod board_state;
pub(crate) mod board_thread;
pub(crate) mod display_materials;
pub(crate) mod geometry;
pub(crate) mod hotkey;
pub(crate) mod hotkey_preferences;
mod hotkey_runtime;
pub(crate) mod image_codec;
pub(crate) mod model;
pub(crate) mod prepare_worker;
pub(crate) mod service;
pub(crate) mod store;
pub(crate) mod store_worker;
pub(crate) mod window_order;

/// Shared admission and display budget; each source image is counted once.
pub(crate) const DISPLAY_BUDGET_BYTES: u64 = 2 * 1024 * 1024 * 1024;
