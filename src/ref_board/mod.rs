//! Sticky-note board values, pure transitions/geometry and persistent snapshots.
//! App uses a service; USER32 and worker join ownership remain outside its pass.
//!
//! Production callers use `store_worker`; `store` is the synchronous worker-side
//! implementation. Opening, image coding and SQLite work must stay off the UI thread.

// P2b-2/3 input contracts and non-Windows adapters are intentionally reusable.
#![allow(dead_code)]

pub(crate) mod board_menu;
mod board_perf;
pub(crate) mod board_state;
pub(crate) mod board_thread;
mod clipboard_read;
pub(crate) mod display_materials;
pub(crate) mod display_pixels;
mod draw_batch;
pub(crate) mod drop_input;
pub(crate) mod geometry;
#[cfg(windows)]
mod hint_native;
pub(crate) mod hotkey;
pub(crate) mod hotkey_preferences;
mod hotkey_runtime;
pub(crate) mod image_codec;
pub(crate) mod image_history;
mod item_flash;
pub(crate) mod item_input;
#[cfg(windows)]
mod item_render;
pub(crate) mod item_window;
mod marks;
mod memo;
#[cfg(windows)]
mod memo_native;
pub(crate) mod model;
pub(crate) mod notice_input;
#[cfg(windows)]
mod notice_native;
pub(crate) mod notices;
pub(crate) mod pointer_feedback;
pub(crate) mod preferences;
pub(crate) mod prepare_worker;
pub(crate) mod render_plan;
pub(crate) mod service;
pub(crate) mod store;
pub(crate) mod store_worker;
pub(crate) mod window_order;

/// Shared admission and display budget; each source image is counted once.
pub(crate) const DISPLAY_BUDGET_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[cfg(test)]
mod logging_tests;

#[cfg(windows)]
mod capture_acquire;
#[cfg(any(windows, test))]
mod capture_frame_wait;
mod capture_input;
#[cfg(windows)]
mod capture_overlay;
#[cfg(any(windows, test))]
mod capture_overlay_paint;
pub(crate) mod capture_pixels;
mod capture_read;
pub(crate) mod capture_state;
