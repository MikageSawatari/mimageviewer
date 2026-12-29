//! §1.1268 B1: application-wide idle preparation core.
//!
//! The application and concrete thumbnail backend are connected in later stages.
// All entry points are exercised by the B1 tests before the App is connected.
#![allow(dead_code)]

pub(crate) mod db;
pub(crate) mod decision;
pub(crate) mod inventory;
pub(crate) mod owner;
