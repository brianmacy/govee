//! When the lights should be on, and the scheduler's decisions.

use std::net::{SocketAddr, UdpSocket};

use anyhow::{Result, anyhow};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use sunrise::{SolarDay, SolarEvent};

use crate::config::Config;
use crate::lan;

/// The on/off window starting on the evening of `date`.
pub fn night_window(cfg: &Config, date: NaiveDate) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    let coords = cfg.coords()?;
    let sunset = SolarDay::new(coords, date)
        .event_time(SolarEvent::Sunset)
        .ok_or_else(|| anyhow!("no sunset on {date}"))?;
    let next = date.succ_opt().ok_or_else(|| anyhow!("date overflow"))?;
    let sunrise = SolarDay::new(coords, next)
        .event_time(SolarEvent::Sunrise)
        .ok_or_else(|| anyhow!("no sunrise on {next}"))?;
    Ok((
        sunset + Duration::minutes(cfg.on_offset_minutes),
        sunrise + Duration::minutes(cfg.off_offset_minutes),
    ))
}

/// Whether the lights should be on at `now`. `today` is the local calendar date.
pub fn is_night(cfg: &Config, now: DateTime<Utc>, today: NaiveDate) -> Result<bool> {
    let yesterday = today.pred_opt().ok_or_else(|| anyhow!("date underflow"))?;
    for d in [yesterday, today] {
        let (on, off) = night_window(cfg, d)?;
        if now >= on && now < off {
            return Ok(true);
        }
    }
    Ok(false)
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
