//! When the lights should be on, and the scheduler's decisions.

use anyhow::{Result, anyhow};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use sunrise::{Coordinates, SolarDay, SolarEvent};

/// Where the lights are, and how far from sunset and sunrise to switch them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Times {
    /// Latitude, decimal degrees.
    pub latitude: f64,
    /// Longitude, decimal degrees (west is negative).
    pub longitude: f64,
    /// Minutes after sunset to turn on (negative = before sunset).
    pub on_offset_minutes: i64,
    /// Minutes after sunrise to turn off (negative = before sunrise).
    pub off_offset_minutes: i64,
}

impl Times {
    /// The location as sunrise-crate coordinates.
    pub fn coords(&self) -> Result<Coordinates> {
        Coordinates::new(self.latitude, self.longitude)
            .ok_or_else(|| anyhow!("invalid latitude/longitude"))
    }
}

/// The on/off window starting on the evening of `date`.
pub fn night_window(times: &Times, date: NaiveDate) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    let coords = times.coords()?;
    let sunset = SolarDay::new(coords, date)
        .event_time(SolarEvent::Sunset)
        .ok_or_else(|| anyhow!("no sunset on {date}"))?;
    let next = date.succ_opt().ok_or_else(|| anyhow!("date overflow"))?;
    let sunrise = SolarDay::new(coords, next)
        .event_time(SolarEvent::Sunrise)
        .ok_or_else(|| anyhow!("no sunrise on {next}"))?;
    Ok((
        sunset + Duration::minutes(times.on_offset_minutes),
        sunrise + Duration::minutes(times.off_offset_minutes),
    ))
}

/// Whether the lights should be on at `now`. `today` is the local calendar date.
pub fn is_night(times: &Times, now: DateTime<Utc>, today: NaiveDate) -> Result<bool> {
    let yesterday = today.pred_opt().ok_or_else(|| anyhow!("date underflow"))?;
    for d in [yesterday, today] {
        let (on, off) = night_window(times, d)?;
        if now >= on && now < off {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Decides when to send commands; kept free of I/O so it can be tested.
pub struct Scheduler {
    on_at_sunset: bool,
    off_at_sunrise: bool,
    last_state: Option<bool>,
    last_sent: Option<DateTime<Utc>>,
    scene_due: bool,
}

impl Scheduler {
    /// A scheduler that sends "on" at sunset and/or "off" at sunrise.
    pub fn new(on_at_sunset: bool, off_at_sunrise: bool) -> Self {
        Self {
            on_at_sunset,
            off_at_sunrise,
            last_state: None,
            last_sent: None,
            scene_due: false,
        }
    }

    /// Returns the power state to send now, if any.
    pub fn step(&mut self, night: bool, now: DateTime<Utc>, reassert_minutes: i64) -> Option<bool> {
        let send = match self.last_state {
            // At startup only turn on; don't switch off lights someone lit by hand.
            None => night,
            Some(prev) if prev != night => true,
            Some(_) => {
                night
                    && reassert_minutes > 0
                    && self
                        .last_sent
                        .is_none_or(|t| now - t >= Duration::minutes(reassert_minutes))
            }
        };
        // Only the enabled direction is ever sent.
        let send = send
            && if night {
                self.on_at_sunset
            } else {
                self.off_at_sunrise
            };
        // The sunset scene is due when day turns to night (not on restarts or
        // reasserts) and stays due until played or sunrise. It would light the
        // strand, so it follows on_at_sunset.
        if !night {
            self.scene_due = false;
        } else if self.last_state == Some(false) && self.on_at_sunset {
            self.scene_due = true;
        }
        self.last_state = Some(night);
        if send {
            self.last_sent = Some(now);
            Some(night)
        } else {
            None
        }
    }

    /// Call when the send `step` asked for failed, so the next step retries it.
    pub fn retry(&mut self) {
        self.last_state = self.last_state.map(|s| !s);
    }

    /// Whether tonight's sunset scene still needs playing.
    pub fn scene_due(&self) -> bool {
        self.scene_due
    }

    /// Call once the sunset scene has been played.
    pub fn scene_played(&mut self) {
        self.scene_due = false;
    }
}

/// Index of tonight's sunset scene out of `count`, from a random number:
/// any scene but last night's, when there is more than one.
pub fn pick_scene(count: usize, last: Option<usize>, random: u32) -> usize {
    match last {
        Some(prev) if count > 1 && prev < count => {
            let i = random as usize % (count - 1);
            if i >= prev { i + 1 } else { i }
        }
        _ => random as usize % count.max(1),
    }
}
