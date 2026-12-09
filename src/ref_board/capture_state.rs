//! Reducer-owned selection facts; captured pixels and native handles live elsewhere.
use super::{
    board_state::{Origin, RequestId},
    capture_pixels::{CapturePoint, CaptureRect},
};
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Stage {
    Destination,
    Acquiring,
    Selecting {
        outputs: Vec<CaptureRect>,
        drag: Option<(usize, CapturePoint)>,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Session {
    pub request: RequestId,
    pub origin: Option<Origin>,
    pub preloaded: bool,
    pub stage: Stage,
}
