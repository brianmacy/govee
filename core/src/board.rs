//! What an ESP32 light board needs to know: its settings and its secrets.

use std::net::IpAddr;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::ble::BULBS_PER_SEGMENT;
use crate::schedule::Times;

/// The most segments one controller can have (see `segment_color_frame`).
const MAX_SEGMENTS: usize = 56;

/// A board's settings: where it is, how to reach the lights and how to run the night.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Latitude, decimal degrees.
    pub latitude: f64,
    /// Longitude, decimal degrees (west is negative).
    pub longitude: f64,
    /// Whether the board runs the lights every night. Off, it only does what it
    /// is asked, so a computer can still be in charge.
    #[serde(default)]
    pub nightly: bool,
    /// Minutes after sunset to turn on (negative = before sunset).
    #[serde(default)]
    pub on_offset_minutes: i64,
    /// Minutes after sunrise to turn off (negative = before sunrise).
    #[serde(default)]
    pub off_offset_minutes: i64,
    /// Brightness 1-100 set with each scene; omit to leave unchanged.
    #[serde(default)]
    pub brightness: Option<u8>,
    /// Without Bluetooth for this long, turn the lights on over Wi-Fi.
    #[serde(default = "default_fallback_minutes")]
    pub fallback_minutes: i64,
    /// How often to check at night that the lights are still on (0 = never).
    #[serde(default = "default_reassert_minutes")]
    pub reassert_minutes: i64,
    /// LAN address of the lights' controller.
    pub controller: IpAddr,
    /// LAN API command port.
    #[serde(default = "default_port")]
    pub port: u16,
    /// Part of the controller's Bluetooth name.
    pub ble_name: String,
    /// How long to look for the controller before giving up.
    #[serde(default = "default_scan_secs")]
    pub scan_secs: u64,
    /// Colour segments the controller is set to (4 bulbs each).
    #[serde(default = "default_segments")]
    pub segments: usize,
}

fn default_fallback_minutes() -> i64 {
    5
}

fn default_reassert_minutes() -> i64 {
    10
}

fn default_port() -> u16 {
    crate::lan::COMMAND_PORT
}

fn default_scan_secs() -> u64 {
    30
}

fn default_segments() -> usize {
    18
}

impl Settings {
    /// An error naming the first setting that makes no sense.
    pub fn check(&self) -> Result<()> {
        self.times().coords()?;
        if let Some(b) = self.brightness
            && !(1..=100).contains(&b)
        {
            bail!("brightness must be 1-100, got {b}");
        }
        if !(1..=MAX_SEGMENTS).contains(&self.segments) {
            bail!("segments must be 1-{MAX_SEGMENTS}, got {}", self.segments);
        }
        for (name, minutes) in [
            ("fallback_minutes", self.fallback_minutes),
            ("reassert_minutes", self.reassert_minutes),
        ] {
            if minutes < 0 {
                bail!("{name} can't be negative, got {minutes}");
            }
        }
        if self.ble_name.trim().is_empty() {
            bail!("ble_name is empty");
        }
        Ok(())
    }

    /// The location and offsets the schedule needs.
    pub fn times(&self) -> Times {
        Times {
            latitude: self.latitude,
            longitude: self.longitude,
            on_offset_minutes: self.on_offset_minutes,
            off_offset_minutes: self.off_offset_minutes,
        }
    }

    /// Bulbs the controller is set to.
    pub fn bulbs(&self) -> usize {
        self.segments * BULBS_PER_SEGMENT
    }
}

/// What must stay private. `Debug` shows none of it.
#[derive(Clone, Serialize, Deserialize)]
pub struct Secrets {
    /// The Wi-Fi network's name.
    pub wifi_ssid: String,
    /// The Wi-Fi password.
    pub wifi_password: String,
    /// What every API request must carry.
    pub token: String,
    /// The board's certificate (PEM).
    pub certificate: String,
    /// The certificate's private key (PEM).
    pub key: String,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secrets")
    }
}

/// Everything a new board is given over USB.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Setup {
    /// Wi-Fi login, token and certificate.
    pub secrets: Secrets,
    /// First settings; the API changes them later.
    pub settings: Settings,
    /// The text of `calendar.yaml`.
    pub calendar: String,
}
