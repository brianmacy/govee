//! The schedule for govee-ctl's [`Config`], and on/off over the LAN.

use std::net::{SocketAddr, UdpSocket};

use anyhow::Result;
use chrono::{DateTime, NaiveDate, Utc};
use govee_core::schedule;
pub use govee_core::schedule::{Scheduler, pick_scene};

use crate::config::Config;
use crate::lan;

/// The on/off window starting on the evening of `date`.
pub fn night_window(cfg: &Config, date: NaiveDate) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    schedule::night_window(&cfg.times(), date)
}

/// Whether the lights should be on at `now`. `today` is the local calendar date.
pub fn is_night(cfg: &Config, now: DateTime<Utc>, today: NaiveDate) -> Result<bool> {
    schedule::is_night(&cfg.times(), now, today)
}

/// Turn every configured device on (with brightness) or off.
pub fn set_power(sock: &UdpSocket, cfg: &Config, on: bool) -> Result<()> {
    for &ip in &cfg.devices {
        let addr = SocketAddr::new(ip, cfg.port);
        lan::turn(sock, addr, on)?;
        if on && let Some(b) = cfg.brightness {
            lan::brightness(sock, addr, b)?;
        }
    }
    Ok(())
}
