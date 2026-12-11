//! Control Govee RGBIC lights (built on an H705E outdoor kit) from Rust.
//!
//! - [`lan`]: the LAN API (JSON over UDP): power, brightness, colour, scan, status.
//! - [`ble`]: the encrypted Bluetooth protocol: state, power, brightness,
//!   per-segment colour, scenes and uploaded effects, via [`ble::Controller`].
//! - [`effect`]: build and decode RGBIC effect data (per-bulb colours, movement).
//! - [`scene`]: scene files (Govee's library and your own).
//! - [`camera`]: still frames from an RTSP camera pointed at the lights.
//! - [`onvif`]: pan/tilt for ONVIF cameras.
//! - [`config`] and [`schedule`]: the govee-ctl daemon's config and sunset/sunrise logic.
//!
//! Protocol documentation lives in `docs/` in the repository.
#![warn(missing_docs)]

pub mod ble;
pub mod camera;
pub mod config;
pub mod effect;
pub mod lan;
pub mod onvif;
pub mod scene;
pub mod schedule;

pub use config::{BleConfig, Config};
pub use scene::Scene;
pub use schedule::{Scheduler, is_night, night_window, pick_scene, set_power};

/// Print `msg` with a local timestamp (the daemon's log format).
pub fn log(msg: &str) {
    println!(
        "{} {msg}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S %Z")
    );
}
