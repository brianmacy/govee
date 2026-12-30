//! What the parts of the firmware share: storage, settings, the event log and
//! the board's own state.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use anyhow::Result;
use chrono::{DateTime, Utc};
use esp_idf_svc::ota::EspOta;
use esp_idf_svc::sys;
use govee_core::api::{EventLog, Lights, LogEntry, Status};
use govee_core::board::{Settings, Setup};
use govee_core::calendar::Calendar;
use govee_core::night::{Nightly, next_night};
use govee_core::store::{Builtin, Store};

use crate::storage::{self, Storage};

// `BUILTIN`, the scene files split by build.rs.
include!(concat!(env!("OUT_DIR"), "/scenes.rs"));

/// 2026-01-01. The chip starts in 1970, so anything earlier means "not set".
const CLOCK_SET: i64 = 1_767_225_600;

pub struct Board {
    /// The program slot this version runs from.
    pub slot: String,
    /// What this version still has to prove (bits of [`crate::update::Proof`]).
    pub unproven: AtomicU8,
    started: Instant,
    storage: Mutex<Storage>,
    state: Mutex<State>,
    events: Mutex<EventLog>,
    last_error: Mutex<Option<LogEntry>>,
}

/// What the API and the night change. Never kept locked while talking to the lights.
pub struct State {
    pub settings: Settings,
    pub calendar: Calendar,
    /// Its text, as it was sent.
    pub calendar_text: String,
    pub scenes: Store,
    pub nightly: Nightly,
    /// The lights when last read.
    pub lights: Option<Lights>,
    /// The signal at the last Bluetooth connection.
    pub bluetooth_dbm: Option<i32>,
}

impl State {
    /// Tonight's rotation, or the next night's by day.
    pub fn rotation(&self, now: DateTime<Utc>) -> Result<Vec<String>> {
        let night = next_night(&self.settings.times(), now)?;
        Ok(self.scenes.rotation(self.calendar.category(night.evening)))
    }
}

/// The time, once it has been set over the internet.
pub fn now() -> Option<DateTime<Utc>> {
    Some(Utc::now()).filter(|t| t.timestamp() >= CLOCK_SET)
}

/// A panic restarts the board, so no thread ever sees a poisoned lock.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().expect("a panic restarts the board")
}

impl Board {
    pub fn new(storage: Storage, setup: Setup) -> Result<Self> {
        // What the API stored replaces what came over USB, unless it can't be read:
        // a board that didn't start would have to be fetched.
        let mut problems = Vec::new();
        let mut or_else = |what: &str, e: anyhow::Error| {
            problems.push(format!("the stored {what} can't be used: {e:#}"));
        };
        let settings = storage.load(storage::SETTINGS).and_then(|stored| {
            let settings: Settings = stored.unwrap_or_else(|| setup.settings.clone());
            settings.check()?;
            Ok(settings)
        });
        let settings = settings.unwrap_or_else(|e| {
            or_else("settings", e);
            setup.settings
        });
        let calendar = storage.load_text(storage::CALENDAR).and_then(|stored| {
            let text: String = stored.unwrap_or_else(|| setup.calendar.clone());
            Ok((Calendar::parse(&text)?, text))
        });
        let (calendar, calendar_text) = match calendar {
            Ok(both) => both,
            Err(e) => {
                or_else("calendar", e);
                (Calendar::parse(&setup.calendar)?, setup.calendar)
            }
        };
        let scenes = storage
            .load_text(storage::SCENES)
            .and_then(|own| Store::new(BUILTIN, own.as_deref()));
        let scenes = match scenes {
            Ok(scenes) => scenes,
            Err(e) => {
                or_else("scenes", e);
                Store::new(BUILTIN, None)?
            }
        };
        let memory = storage.load(storage::NIGHT).unwrap_or_else(|e| {
            or_else("night", e);
            None
        });
        let state = State {
            settings,
            calendar,
            calendar_text,
            scenes,
            nightly: Nightly::new(memory.unwrap_or_default()),
            lights: None,
            bluetooth_dbm: None,
        };
        let board = Board {
            slot: EspOta::new()?.get_running_slot()?.label.to_string(),
            unproven: AtomicU8::new(0),
            started: Instant::now(),
            storage: Mutex::new(storage),
            state: Mutex::new(state),
            events: Mutex::default(),
            last_error: Mutex::default(),
        };
        for problem in problems {
            board.failed(problem);
        }
        Ok(board)
    }

    pub fn on_trial(&self) -> bool {
        self.unproven.load(Ordering::SeqCst) != 0
    }

    pub fn storage(&self) -> MutexGuard<'_, Storage> {
        lock(&self.storage)
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Note what happened, on USB too.
    pub fn event(&self, text: impl Into<String>) {
        let text = text.into();
        log::info!("{text}");
        let uptime = self.started.elapsed().as_secs();
        lock(&self.events).add(now(), uptime, text);
    }

    /// Note a failure; the status shows the latest.
    pub fn failed(&self, text: impl Into<String>) {
        self.event(text);
        *lock(&self.last_error) = lock(&self.events).entries().pop();
    }

    pub fn log(&self) -> Vec<LogEntry> {
        lock(&self.events).entries()
    }

    pub fn status(&self) -> Result<Status> {
        let clock = now();
        let state = self.state();
        let night = clock
            .map(|t| next_night(&state.settings.times(), t))
            .transpose()?;
        let memory = state.nightly.memory();
        // SAFETY: both only read counters.
        let (free_memory, least_free_memory) = unsafe {
            (
                sys::esp_get_free_heap_size(),
                sys::esp_get_minimum_free_heap_size(),
            )
        };
        Ok(Status {
            version: env!("FIRMWARE_VERSION").to_string(),
            slot: self.slot.clone(),
            on_trial: self.on_trial(),
            uptime_secs: self.started.elapsed().as_secs(),
            clock,
            nightly: state.settings.nightly,
            category: night
                .as_ref()
                .map(|n| state.calendar.category(n.evening).to_string()),
            scene: memory.last_scene.clone(),
            scene_loaded_at: memory.loaded_at,
            last_error: lock(&self.last_error).clone(),
            next_on: night.as_ref().map(|n| n.on),
            next_off: night.as_ref().map(|n| n.off),
            lights: state.lights.clone(),
            wifi_dbm: crate::wifi::dbm(),
            bluetooth_dbm: state.bluetooth_dbm,
            free_memory,
            least_free_memory,
        })
    }
}
