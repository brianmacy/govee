//! The parts of govee-ctl that need no particular computer: protocol frames,
//! effects, scenes and the schedule. The Mac program and the ESP32 firmware
//! both build on it.
//!
//! Protocol documentation lives in `docs/` in the repository.
#![warn(missing_docs)]

pub mod api;
pub mod ble;
pub mod board;
pub mod calendar;
pub mod effect;
pub mod lan;
pub mod night;
pub mod scene;
pub mod schedule;
pub mod store;
