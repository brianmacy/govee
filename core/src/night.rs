//! A light board's night: when to play which scene, and when to switch.
//!
//! [`Nightly`] decides and the caller does it, so all of this runs in tests
//! without lights. Its [`Memory`] is what has to survive a power cut.

use anyhow::{Result, anyhow};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::board::Settings;
use crate::schedule::{Times, night_window, pick_scene};

/// Wait after something failed before trying again.
const RETRY: Duration = Duration::seconds(30);

/// One night, from switching on to switching off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Night {
    /// The date of its sunset; this alone identifies the night.
    pub evening: NaiveDate,
    /// Sunset plus the offset.
    pub on: DateTime<Utc>,
    /// Sunrise plus the offset.
    pub off: DateTime<Utc>,
}

impl Night {
    fn of(times: &Times, evening: NaiveDate) -> Result<Self> {
        let (on, off) = night_window(times, evening)?;
        Ok(Night { evening, on, off })
    }
}

/// The date by the sun at `longitude`. No sunset or sunrise falls near its
/// midnight, so the schedule needs no time zone.
fn solar_date(longitude: f64, now: DateTime<Utc>) -> NaiveDate {
    (now + Duration::seconds((longitude * 240.0) as i64)).date_naive()
}

/// The nights that began yesterday, today and tomorrow, by the sun.
fn nights_around(times: &Times, now: DateTime<Utc>) -> Result<[Night; 3]> {
    let today = solar_date(times.longitude, now);
    let night = |date: Option<NaiveDate>| {
        Night::of(times, date.ok_or_else(|| anyhow!("date out of range"))?)
    };
    Ok([
        night(today.pred_opt())?,
        night(Some(today))?,
        night(today.succ_opt())?,
    ])
}

/// The night it is at `now`, if it is night.
pub fn night_at(times: &Times, now: DateTime<Utc>) -> Result<Option<Night>> {
    let nights = nights_around(times, now)?;
    Ok(nights.into_iter().find(|n| n.on <= now && now < n.off))
}

/// The night it is at `now`, or else the next one.
pub fn next_night(times: &Times, now: DateTime<Utc>) -> Result<Night> {
    let nights = nights_around(times, now)?;
    nights
        .into_iter()
        .find(|n| now < n.off)
        .ok_or_else(|| anyhow!("no night after {now}"))
}

/// What the board must remember through a power cut.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    /// The last scene played, at sunset or by hand.
    pub last_scene: Option<String>,
    /// The latest night the board has worked in.
    pub night: Option<NaiveDate>,
    /// When the scene now showing was loaded; None = that night's is still due.
    pub loaded_at: Option<DateTime<Utc>>,
    /// Switched off by hand for the rest of that night.
    pub held_off: bool,
    /// That night's "off" at sunrise is done.
    pub ended: bool,
}

/// Something to do to the lights now.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Play this scene, which also turns them on.
    Play(String),
    /// Turn them on any way that works.
    TurnOn,
    /// See whether they are still on, and turn them on if not.
    Check,
    /// Turn them off.
    TurnOff,
}

/// Decides what to do when. Ask [`next`](Self::next) every few seconds, do what
/// it says, and report back with [`finished`](Self::finished).
#[derive(Debug, Default)]
pub struct Nightly {
    memory: Memory,
    /// Tonight's scene, chosen once so that a failure retries the same one.
    pick: Option<String>,
    first_try: Option<DateTime<Utc>>,
    /// Turned on without a scene, because Bluetooth didn't work.
    lit: bool,
    last_look: Option<DateTime<Utc>>,
    wait_until: Option<DateTime<Utc>>,
}

impl Nightly {
    /// Carry on from what was stored.
    pub fn new(memory: Memory) -> Self {
        Nightly {
            memory,
            ..Nightly::default()
        }
    }

    /// What to store, whenever it has changed.
    pub fn memory(&self) -> &Memory {
        &self.memory
    }

    /// What to do at `now` (None: the clock isn't set yet), if anything.
    /// Nothing while `settings.nightly` is off.
    pub fn next(
        &mut self,
        settings: &Settings,
        rotation: &[String],
        now: Option<DateTime<Utc>>,
        random: u32,
    ) -> Result<Option<Action>> {
        let Some(now) = now.filter(|_| settings.nightly) else {
            return Ok(None);
        };
        let times = settings.times();
        let night = night_at(&times, now)?;
        if let Some(n) = night {
            self.begin(n);
        }
        if self.wait_until.is_some_and(|t| now < t) {
            return Ok(None);
        }
        if night.is_none() {
            return Ok(self.off_is_due(&times, now)?.then_some(Action::TurnOff));
        }
        if self.memory.held_off {
            return Ok(None);
        }
        if self.memory.loaded_at.is_none() {
            let first_try = *self.first_try.get_or_insert(now);
            let waited = now - first_try >= Duration::minutes(settings.fallback_minutes);
            if !self.lit && (waited || rotation.is_empty()) {
                return Ok(Some(Action::TurnOn));
            }
            if !rotation.is_empty() {
                return Ok(Some(Action::Play(self.pick(rotation, random))));
            }
        }
        let every = Duration::minutes(settings.reassert_minutes);
        let due = !every.is_zero() && self.last_look.is_none_or(|t| now - t >= every);
        Ok(due.then_some(Action::Check))
    }

    /// Report how `action` went.
    pub fn finished(&mut self, action: &Action, now: DateTime<Utc>, ok: bool) {
        if !ok {
            self.wait_until = Some(now + RETRY);
            return;
        }
        self.wait_until = None;
        match action {
            Action::Play(name) => self.played(name, Some(now)),
            Action::TurnOn => {
                self.lit = true;
                self.last_look = Some(now);
            }
            Action::Check => self.last_look = Some(now),
            Action::TurnOff => self.memory.ended = true,
        }
    }

    /// Someone played `name`. It stays until the next sunset.
    pub fn played_by_hand(
        &mut self,
        name: &str,
        settings: &Settings,
        now: Option<DateTime<Utc>>,
    ) -> Result<()> {
        self.begin_at(settings, now)?;
        self.memory.held_off = false;
        self.played(name, now);
        Ok(())
    }

    /// Someone switched the lights. At night, "off" holds until the next sunset.
    pub fn switched_by_hand(
        &mut self,
        on: bool,
        settings: &Settings,
        now: Option<DateTime<Utc>>,
    ) -> Result<()> {
        let night = self.begin_at(settings, now)?;
        self.memory.held_off = night && !on;
        Ok(())
    }

    fn played(&mut self, name: &str, now: Option<DateTime<Utc>>) {
        self.memory.last_scene = Some(name.to_string());
        self.memory.loaded_at = now;
        self.last_look = now;
        self.pick = None;
    }

    /// Whether it is night at `now`, which it then becomes for `self` too.
    fn begin_at(&mut self, settings: &Settings, now: Option<DateTime<Utc>>) -> Result<bool> {
        let Some(now) = now else { return Ok(false) };
        let night = night_at(&settings.times(), now)?;
        if let Some(n) = night {
            self.begin(n);
        }
        Ok(night.is_some())
    }

    /// Forget the previous night, if `night` is a new one.
    fn begin(&mut self, night: Night) {
        if self.memory.night == Some(night.evening) {
            return;
        }
        *self = Nightly::new(Memory {
            last_scene: self.memory.last_scene.take(),
            night: Some(night.evening),
            ..Memory::default()
        });
    }

    /// Whether the last night is over by the clock but not yet for the lights.
    fn off_is_due(&self, times: &Times, now: DateTime<Utc>) -> Result<bool> {
        match self.memory.night {
            Some(evening) if !self.memory.ended => Ok(now >= Night::of(times, evening)?.off),
            _ => Ok(false),
        }
    }

    /// Tonight's scene: the one already chosen, while it is in the rotation.
    fn pick(&mut self, rotation: &[String], random: u32) -> String {
        if let Some(p) = self.pick.as_ref().filter(|p| rotation.contains(p)) {
            return p.clone();
        }
        let last = self.memory.last_scene.as_ref();
        let last = last.and_then(|l| rotation.iter().position(|r| r.eq_ignore_ascii_case(l)));
        let name = &rotation[pick_scene(rotation.len(), last, random)];
        self.pick.insert(name.clone()).clone()
    }
}
