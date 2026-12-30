//! §1.1268: application-wide idle preparation core and thumbnail backend.
//!
//! The App connects these entry points in B3.
#![allow(dead_code)]

mod auto_tags;
mod captions;
pub(crate) mod db;
pub(crate) mod decision;
mod gpu;
pub(crate) mod inventory;
mod list;
pub(crate) mod observations;
pub(crate) mod owner;
pub(crate) mod review;
pub(crate) mod thumbnails;
pub(crate) mod ui_query;
