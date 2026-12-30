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
use govee_core::night::next_night;

use crate::storage::Storage;

/// 2026-01-01. The chip starts in 1970, so anything earlier means "not set".
const CLOCK_SET: i64 = 1_767_225_600;

pub struct Board {
    /// The program slot this version runs from.
    pub slot: String,
    /// What this version still has to prove (bits of [`crate::update::Proof`]).
    pub unproven: AtomicU8,
    started: Instant,
    storage: Mutex<Storage>,
    pub settings: Settings,
    calendar: Calendar,
    events: Mutex<EventLog>,
    last_error: Mutex<Option<LogEntry>>,
    /// The lights when last read, and the signal then.
    lights: Mutex<Option<(Lights, i32)>>,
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
        setup.settings.check()?;
        Ok(Board {
            slot: EspOta::new()?.get_running_slot()?.label.to_string(),
            unproven: AtomicU8::new(0),
            started: Instant::now(),
            storage: Mutex::new(storage),
            settings: setup.settings,
            calendar: Calendar::parse(&setup.calendar)?,
            events: Mutex::default(),
            last_error: Mutex::default(),
            lights: Mutex::default(),
        })
    }

    pub fn on_trial(&self) -> bool {
        self.unproven.load(Ordering::SeqCst) != 0
    }

    pub fn storage(&self) -> MutexGuard<'_, Storage> {
        lock(&self.storage)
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

    /// Note how the lights are and the Bluetooth signal in dBm.
    pub fn seen(&self, lights: Lights, dbm: i32) {
        *lock(&self.lights) = Some((lights, dbm));
    }

    pub fn log(&self) -> Vec<LogEntry> {
        lock(&self.events).entries()
    }

    pub fn status(&self) -> Result<Status> {
        let clock = now();
        let night = clock
            .map(|t| next_night(&self.settings.times(), t))
            .transpose()?;
        // SAFETY: both only read counters.
        let (free_memory, least_free_memory) = unsafe {
            (
                sys::esp_get_free_heap_size(),
                sys::esp_get_minimum_free_heap_size(),
            )
        };
        let lights = lock(&self.lights).clone();
        Ok(Status {
            version: env!("FIRMWARE_VERSION").to_string(),
            slot: self.slot.clone(),
            on_trial: self.on_trial(),
            uptime_secs: self.started.elapsed().as_secs(),
            clock,
            category: night
                .as_ref()
                .map(|n| self.calendar.category(n.evening).to_string()),
            scene: None,
            scene_loaded_at: None,
            last_error: lock(&self.last_error).clone(),
            next_on: night.as_ref().map(|n| n.on),
            next_off: night.as_ref().map(|n| n.off),
            lights: lights.as_ref().map(|(l, _)| l.clone()),
            wifi_dbm: crate::wifi::dbm(),
            bluetooth_dbm: lights.map(|(_, dbm)| dbm),
            free_memory,
            least_free_memory,
        })
    }
}
