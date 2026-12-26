//! The parts of govee-ctl that need no particular computer: protocol frames,
//! effects, scenes and the schedule. The Mac program and the ESP32 firmware
//! both build on it.
//!
//! Protocol documentation lives in `docs/` in the repository.
#![warn(missing_docs)]

pub mod ble;
pub mod effect;
pub mod lan;
pub mod scene;
pub mod schedule;
