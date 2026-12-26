//! The rules of the board's HTTPS API: who may use it and what it answers.

use std::collections::VecDeque;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

/// How many events the board keeps.
const LOG_LENGTH: usize = 100;

/// Whether a request's `Authorization` header carries the board's token. Takes
/// the same time however much of a guess is right.
pub fn authorized(token: &str, header: Option<&str>) -> bool {
    let guess = header.and_then(|h| h.strip_prefix("Bearer "));
    !token.is_empty() && guess.is_some_and(|g| g.as_bytes().ct_eq(token.as_bytes()).into())
}

/// What `GET /api/status` answers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    /// Firmware version.
    pub version: String,
    /// A new version that hasn't proven itself yet.
    pub on_trial: bool,
    /// Seconds since the board started.
    pub uptime_secs: u64,
    /// The board's time; None until it has been set over the internet.
    pub clock: Option<DateTime<Utc>>,
    /// Tonight's (else the next night's) scene category.
    pub category: Option<String>,
    /// The last scene played.
    pub scene: Option<String>,
    /// When it was loaded.
    pub scene_loaded_at: Option<DateTime<Utc>>,
    /// The most recent failure.
    pub last_error: Option<LogEntry>,
    /// When the lights next go on (in the past during a night).
    pub next_on: Option<DateTime<Utc>>,
    /// When they go off after that.
    pub next_off: Option<DateTime<Utc>>,
    /// The lights, when last read.
    pub lights: Option<Lights>,
    /// Wi-Fi signal.
    pub wifi_dbm: Option<i32>,
    /// Bluetooth signal at the last connection.
    pub bluetooth_dbm: Option<i32>,
    /// Free memory now, in bytes.
    pub free_memory: u32,
    /// The least there has been since the start.
    pub least_free_memory: u32,
}

/// The lights, as the board last saw them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lights {
    /// Power.
    pub on: bool,
    /// Brightness, 1-100.
    pub brightness: u8,
    /// When they were read; None if the clock wasn't set.
    pub read_at: Option<DateTime<Utc>>,
}

/// One event in the board's log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    /// When; None if the clock wasn't set.
    pub at: Option<DateTime<Utc>>,
    /// Seconds after the start.
    pub uptime_secs: u64,
    /// What happened.
    pub text: String,
}

/// The board's latest events, in memory only.
#[derive(Debug, Default)]
pub struct EventLog(VecDeque<LogEntry>);

impl EventLog {
    /// Add an event, dropping the oldest once full.
    pub fn add(&mut self, at: Option<DateTime<Utc>>, uptime_secs: u64, text: String) {
        if self.0.len() == LOG_LENGTH {
            self.0.pop_front();
        }
        self.0.push_back(LogEntry {
            at,
            uptime_secs,
            text,
        });
    }

    /// All events, oldest first.
    pub fn entries(&self) -> Vec<LogEntry> {
        self.0.iter().cloned().collect()
    }
}
