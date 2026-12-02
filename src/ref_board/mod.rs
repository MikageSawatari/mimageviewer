//! Sticky-note board values, pure transitions/geometry and persistent snapshots.
//! No App or window ownership lives here yet.
//!
//! Production callers use `store_worker`; `store` is the synchronous worker-side
//! implementation. Opening, image coding and SQLite work must stay off the UI thread.

// The board thread and App wiring land after §1.967 (App boxing). Until then these
// worker-side parts are exercised only by their tests; remove this when they gain callers.
#![allow(dead_code)]

pub(crate) mod board_state;
pub(crate) mod geometry;
pub(crate) mod hotkey;
pub(crate) mod hotkey_preferences;
pub(crate) mod image_codec;
pub(crate) mod model;
pub(crate) mod store;
pub(crate) mod store_worker;
