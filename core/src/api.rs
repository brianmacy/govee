//! The rules of the board's HTTPS API: who may use it and what it answers.

use std::collections::VecDeque;
use std::time::Duration;

use chrono::{DateTime, Utc};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::board::Settings;
use crate::calendar::Calendar;
use crate::scene::Scene;
use crate::store::Listed;

/// The longest request body the board reads, updates excepted.
pub const MAX_BODY: usize = 16 * 1024;

/// The most parts a request's YAML may have. The reader keeps them
/// all in memory: up to 165 KB for this many, and the board has little more.
pub const MAX_PARTS: usize = 200;

/// Where scenes are, each under its name.
const SCENES: &str = "/api/scenes/";

/// What a scene's name keeps as it is in a URL.
const NAME: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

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
    /// Which of the two program slots it runs from.
    pub slot: String,
    /// A new version that hasn't proven itself yet.
    pub on_trial: bool,
    /// Seconds since the board started.
    pub uptime_secs: u64,
    /// The board's time; None until it has been set over the internet.
    pub clock: Option<DateTime<Utc>>,
    /// Whether the board runs the lights every night.
    #[serde(default)]
    pub nightly: bool,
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

/// How far a new version sent to the board has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateStep {
    /// The old version is still up, about to restart into the new one.
    Restarting,
    /// The new version runs but hasn't proven itself yet.
    OnTrial,
    /// The new version is there to stay.
    Done,
    /// The new version failed, and the board runs the old one again.
    WentBack,
}

impl UpdateStep {
    /// The step that `now` shows, for an update stored in `slot`. `before` is the
    /// board's status from before it was sent, `elapsed` ago.
    pub fn after(before: &Status, slot: &str, now: &Status, elapsed: Duration) -> Self {
        if now.slot != slot {
            // Without a restart the two uptimes differ by `elapsed`, give or take rounding.
            let without_restart = before.uptime_secs + elapsed.as_secs();
            if now.uptime_secs + 2 < without_restart {
                Self::WentBack
            } else {
                Self::Restarting
            }
        } else if now.on_trial {
            Self::OnTrial
        } else {
            Self::Done
        }
    }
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

/// What `GET /api/scenes` answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scenes {
    /// Every scene the board can play.
    pub scenes: Vec<Listed>,
    /// Names of those the next night (or this one) is picked from.
    pub rotation: Vec<String>,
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

/// A scene to play.
#[derive(Debug, PartialEq)]
pub enum Play {
    /// One the board has, by name.
    Stored(String),
    /// One in the request, to try out; not yet checked against the bulb count.
    Unsaved(Box<Scene>),
}

/// What a request asks for. Updates are not in here: they are too long to read
/// into memory.
#[derive(Debug, PartialEq)]
pub enum Command {
    /// The board's state.
    Status,
    /// Recent events.
    Log,
    /// The list of scenes.
    Scenes,
    /// Save a scene.
    PutScene {
        /// Name in the URL.
        name: String,
        /// Its entry, not yet checked.
        yaml: String,
    },
    /// Remove a scene.
    DeleteScene(String),
    /// The calendar's text.
    GetCalendar,
    /// Replace the calendar; whether its categories have scenes isn't checked yet.
    PutCalendar(String),
    /// Play a scene now.
    Play(Play),
    /// Lights on or off.
    Power(bool),
    /// Brightness, 1-100.
    Brightness(u8),
    /// The settings.
    GetSettings,
    /// Replace the settings.
    PutSettings(Settings),
}

/// Why a request is not carried out; sent as `{"error": reason}`.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    /// HTTP status.
    pub status: u16,
    /// For the person who asked.
    pub reason: String,
}

impl Refusal {
    /// A refusal with this HTTP status.
    pub fn new(status: u16, reason: impl Into<String>) -> Self {
        Refusal {
            status,
            reason: reason.into(),
        }
    }

    /// The request itself is wrong (400).
    pub fn bad(error: impl Into<anyhow::Error>) -> Self {
        Self::new(400, format!("{:#}", error.into()))
    }
}

/// The path of the scene called `name`.
pub fn scene_path(name: &str) -> String {
    format!("{SCENES}{}", utf8_percent_encode(name, NAME))
}

/// The scene name in the last part of a path.
fn scene_name(encoded: &str) -> Result<String, Refusal> {
    let bad = || Refusal::new(400, format!("{encoded:?} is not a scene name in URL form"));
    // The decoder would let a stray % through.
    let escapes_ok = encoded
        .split('%')
        .skip(1)
        .all(|rest| rest.len() >= 2 && rest.bytes().take(2).all(|b| b.is_ascii_hexdigit()));
    if encoded.is_empty() || encoded.contains('/') || !escapes_ok {
        return Err(bad());
    }
    let name = percent_decode_str(encoded).decode_utf8();
    name.map(|n| n.into_owned()).map_err(|_| bad())
}

fn parse<T: DeserializeOwned>(text: &str) -> Result<T, Refusal> {
    serde_yaml_ng::from_str(text).map_err(Refusal::bad)
}

fn play(text: &str) -> Result<Play, Refusal> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Stored {
        scene: String,
    }
    let value: serde_yaml_ng::Value = parse(text)?;
    if value.get("scene").is_some() {
        Ok(Play::Stored(parse::<Stored>(text)?.scene))
    } else {
        Ok(Play::Unsaved(Box::new(parse(text)?)))
    }
}

/// About how many parts YAML text has, from the characters that begin one.
fn parts(yaml: &[u8]) -> usize {
    yaml.iter()
        .map(|b| match b {
            // A mapping, its key and its value.
            b'?' => 3,
            b',' | b':' | b'[' | b']' | b'{' | b'}' | b'-' | b'\r' | b'\n' => 1,
            _ => 0,
        })
        .sum()
}

/// What an authorized request asks for, or why it makes no sense.
pub fn command(method: &str, path: &str, body: &[u8]) -> Result<Command, Refusal> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Power {
        on: bool,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Brightness {
        brightness: u8,
    }
    let text = || {
        let parts = parts(body);
        if parts > MAX_PARTS {
            let reason = format!("too many parts: {parts}, and the board takes {MAX_PARTS}");
            return Err(Refusal::new(413, reason));
        }
        std::str::from_utf8(body).map_err(|_| Refusal::new(400, "the request is not UTF-8 text"))
    };
    if let Some(name) = path.strip_prefix(SCENES) {
        let name = scene_name(name)?;
        return match method {
            "PUT" => Ok(Command::PutScene {
                name,
                yaml: text()?.to_string(),
            }),
            "DELETE" => Ok(Command::DeleteScene(name)),
            _ => Err(wrong_method(method, path)),
        };
    }
    match (path, method) {
        ("/api/status", "GET") => Ok(Command::Status),
        ("/api/log", "GET") => Ok(Command::Log),
        ("/api/scenes", "GET") => Ok(Command::Scenes),
        ("/api/calendar", "GET") => Ok(Command::GetCalendar),
        ("/api/calendar", "PUT") => {
            let text = text()?;
            Calendar::parse(text).map_err(Refusal::bad)?;
            Ok(Command::PutCalendar(text.to_string()))
        }
        ("/api/play", "POST") => Ok(Command::Play(play(text()?)?)),
        ("/api/power", "POST") => Ok(Command::Power(parse::<Power>(text()?)?.on)),
        ("/api/brightness", "POST") => {
            let Brightness { brightness } = parse(text()?)?;
            if !(1..=100).contains(&brightness) {
                let reason = format!("brightness must be 1-100, got {brightness}");
                return Err(Refusal::new(400, reason));
            }
            Ok(Command::Brightness(brightness))
        }
        ("/api/settings", "GET") => Ok(Command::GetSettings),
        ("/api/settings", "PUT") => {
            let settings: Settings = parse(text()?)?;
            settings.check().map_err(Refusal::bad)?;
            Ok(Command::PutSettings(settings))
        }
        (
            "/api/status" | "/api/log" | "/api/scenes" | "/api/calendar" | "/api/play"
            | "/api/power" | "/api/brightness" | "/api/settings",
            _,
        ) => Err(wrong_method(method, path)),
        _ => Err(Refusal::new(404, format!("no such path: {path}"))),
    }
}

fn wrong_method(method: &str, path: &str) -> Refusal {
    Refusal::new(405, format!("{path} doesn't take {method}"))
}
