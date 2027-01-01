//! Native video rendering types.
//!
//! Window ownership lives in `native_window_host`; this module exposes only the
//! GPU/DComp render core and value-type overlay commands/state.

mod bottom_hud;
pub(crate) mod overlay_draw;
mod overlay_gpu;
pub(crate) mod render_core;

pub use overlay_draw::draw_native_video_touch_first_run_help_snapshot_fixture;
pub use overlay_draw::draw_norm_popup_states_snapshot_fixture;
#[doc(hidden)]
pub use overlay_draw::{
    draw_part_popup_four_snapshot_fixture, draw_part_popup_states_snapshot_fixture,
};
pub use render_core::*;
