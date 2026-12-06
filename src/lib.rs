//! Sunset/sunrise scheduling for Govee lights over the LAN API.

pub mod ble;
pub mod effect;

use std::net::{IpAddr, UdpSocket};
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Duration, Local, NaiveDate, Utc};
use serde::Deserialize;
use sunrise::{Coordinates, SolarDay, SolarEvent};

#[derive(Debug, Deserialize)]
pub struct Config {
    pub latitude: f64,
    pub longitude: f64,
    pub devices: Vec<IpAddr>,
    #[serde(default = "default_port")]
    pub port: u16,
    /// Minutes after sunset to turn on (negative = before sunset).
    #[serde(default)]
    pub on_offset_minutes: i64,
    /// Minutes after sunrise to turn off (negative = before sunrise).
    #[serde(default)]
    pub off_offset_minutes: i64,
    /// Brightness 1-100 sent with every "on"; omit to leave unchanged.
    pub brightness: Option<u8>,
    #[serde(default = "default_check_interval")]
    pub check_interval_secs: u64,
    /// Re-send "on" this often during the night (0 = only at sunset).
    #[serde(default)]
    pub reassert_minutes: i64,
    /// Optional Bluetooth state monitoring.
    pub ble: Option<BleConfig>,
}

#[derive(Debug, Deserialize)]
pub struct BleConfig {
    /// Substring of the device's Bluetooth name, e.g. "Govee_H705E_1A2B".
    pub name: String,
    /// How often the daemon reads and logs state (0 = never).
    #[serde(default = "default_poll_minutes")]
    pub poll_minutes: i64,
    /// How long to scan for the device before giving up.
    #[serde(default = "default_scan_secs")]
    pub scan_secs: u64,
    /// Number of colour segments the controller reports.
    #[serde(default = "default_segments")]
    pub segments: usize,
    /// Segment range of each strand, e.g. ["0-8", "9-17"]; strand 1 is first.
    #[serde(default)]
    pub strands: Vec<String>,
    /// YAML file of built-in scenes (from fetch_scenes.py), relative to the config.
    pub scenes_file: Option<std::path::PathBuf>,
    /// YAML file of your own scenes, same format; these take precedence by name.
    pub custom_scenes_file: Option<std::path::PathBuf>,
    /// Scene (name or code) to play each night after the sunset "on".
    pub sunset_scene: Option<String>,
    /// Scenes loaded from `scenes_file`.
    #[serde(skip)]
    pub scenes: Vec<Scene>,
}

/// A built-in scene from the Govee scene library.
#[derive(Debug, Clone, Deserialize)]
pub struct Scene {
    pub name: String,
    #[serde(default)]
    pub category: String,
    pub code: u16,
    /// Scene type: 1 = RGB and 2 = RGBIC need their effect data uploaded first.
    #[serde(rename = "type")]
    pub scene_type: u8,
    /// Base64 effect data.
    #[serde(default)]
    pub param: String,
    /// Speed presets the Govee app offers for this scene.
    #[serde(default)]
    pub speed: Vec<effect::SpeedPage>,
}

impl Scene {
    /// Effect data to upload and its upload `comm` byte, if this scene needs one,
    /// with speed preset `speed` applied (None = the app's default preset).
    pub fn upload(&self, speed: Option<usize>) -> Result<Option<(Vec<u8>, u8)>> {
        use base64::Engine;
        if self.param.is_empty() || !matches!(self.scene_type, 1 | 2) {
            return Ok(None);
        }
        let mut data = base64::engine::general_purpose::STANDARD
            .decode(&self.param)
            .with_context(|| format!("scene {:?} has bad effect data", self.name))?;
        if self.scene_type == 2 && !self.speed.is_empty() {
            effect::apply_speed(&mut data, &self.speed, speed)
                .with_context(|| format!("scene {:?}", self.name))?;
        }
        Ok(Some((data, self.scene_type)))
    }

    /// Number of speed levels (0 = the scene has no speed setting).
    pub fn speed_levels(&self) -> usize {
        effect::speed_levels(&self.speed)
    }
}

#[derive(Deserialize)]
struct SceneFile {
    scenes: Vec<Scene>,
}

fn default_segments() -> usize {
    18
}

impl BleConfig {
    /// Scene named `target` (case-insensitive) or with code `target`.
    pub fn scene(&self, target: &str) -> Result<&Scene> {
        let code = target.parse::<u16>().ok();
        self.scenes
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(target) || Some(s.code) == code)
            .ok_or_else(|| anyhow!("unknown scene {target:?}; run the scenes command to list them"))
    }

    /// Segment bitmask for `target`: "all", a strand number from `strands`, or "a-b".
    pub fn segment_mask(&self, target: &str) -> Result<u64> {
        if target == "all" {
            return range_mask(0, self.segments - 1, self.segments);
        }
        let spec = match target.parse::<usize>() {
            Ok(n) if !target.contains('-') => self
                .strands
                .get(n.wrapping_sub(1))
                .ok_or_else(|| anyhow!("no strand {n} in config (have {})", self.strands.len()))?,
            _ => target,
        };
        let (a, b) = spec.split_once('-').unwrap_or((spec, spec));
        let parse = |x: &str| {
            x.trim()
                .parse::<usize>()
                .with_context(|| format!("bad segment range {spec:?}"))
        };
        range_mask(parse(a)?, parse(b)?, self.segments)
    }
}

fn range_mask(first: usize, last: usize, count: usize) -> Result<u64> {
    if first > last || last >= count || count > 56 {
        return Err(anyhow!(
            "segments {first}-{last} out of range 0-{}",
            count - 1
        ));
    }
    Ok((first..=last).fold(0, |m, i| m | 1 << i))
}

fn default_poll_minutes() -> i64 {
    5
}

fn default_scan_secs() -> u64 {
    30
}

fn default_port() -> u16 {
    4003
}

fn default_check_interval() -> u64 {
    60
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut cfg: Config = serde_yaml_ng::from_str(&text)
            .with_context(|| format!("parsing {}", path.display()))?;
        if let Some(b) = cfg.ble.as_mut() {
            let dir = path.parent().unwrap_or(Path::new("."));
            for file in [&b.custom_scenes_file, &b.scenes_file]
                .into_iter()
                .flatten()
            {
                let file = dir.join(file);
                let text = std::fs::read_to_string(&file)
                    .with_context(|| format!("reading {}", file.display()))?;
                let scenes = serde_yaml_ng::from_str::<SceneFile>(&text)
                    .with_context(|| format!("parsing {}", file.display()))?
                    .scenes;
                b.scenes.extend(scenes);
            }
            if let Some(name) = &b.sunset_scene {
                b.scene(name).context("sunset_scene")?;
            }
        }
        cfg.coords()?;
        if cfg.devices.is_empty() {
            return Err(anyhow!("config lists no devices"));
        }
        if let Some(b) = cfg.brightness
            && !(1..=100).contains(&b)
        {
            return Err(anyhow!("brightness must be 1-100, got {b}"));
        }
        Ok(cfg)
    }

    pub fn coords(&self) -> Result<Coordinates> {
        Coordinates::new(self.latitude, self.longitude)
            .ok_or_else(|| anyhow!("invalid latitude/longitude"))
    }
}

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

/// Send one LAN API command whose data is `{"value": n}` (fire and forget).
pub fn send(sock: &UdpSocket, ip: IpAddr, port: u16, cmd: &str, value: u8) -> Result<()> {
    let msg = format!(r#"{{"msg":{{"cmd":"{cmd}","data":{{"value":{value}}}}}}}"#);
    sock.send_to(msg.as_bytes(), (ip, port))
        .with_context(|| format!("sending {cmd} to {ip}"))?;
    Ok(())
}

/// Turn every configured device on (with brightness) or off.
pub fn set_power(sock: &UdpSocket, cfg: &Config, on: bool) -> Result<()> {
    for &ip in &cfg.devices {
        send(sock, ip, cfg.port, "turn", u8::from(on))?;
        if on && let Some(b) = cfg.brightness {
            send(sock, ip, cfg.port, "brightness", b)?;
        }
    }
    Ok(())
}

/// Decides when to send commands; kept free of I/O so it can be tested.
#[derive(Default)]
pub struct Scheduler {
    last_state: Option<bool>,
    last_sent: Option<DateTime<Utc>>,
    scene_due: bool,
}

impl Scheduler {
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
        // The sunset scene is due when day turns to night (not on restarts or
        // reasserts) and stays due until played or sunrise.
        if !night {
            self.scene_due = false;
        } else if self.last_state == Some(false) {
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

pub fn log(msg: &str) {
    println!("{} {msg}", Local::now().format("%Y-%m-%d %H:%M:%S %Z"));
}
