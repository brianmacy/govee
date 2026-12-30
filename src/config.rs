//! govee-ctl's YAML configuration.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use chrono::NaiveDate;
use govee_core::calendar::Calendar;
use govee_core::schedule::Times;
use serde::Deserialize;

use crate::onvif::PanTilt;
use crate::scene::{Scene, find_scene, load_scenes};

/// The daemon's config file (see config.example.yaml).
#[derive(Debug, Deserialize)]
pub struct Config {
    /// Latitude for sunset/sunrise, decimal degrees.
    pub latitude: f64,
    /// Longitude, decimal degrees (west is negative).
    pub longitude: f64,
    /// LAN addresses of the controllers.
    pub devices: Vec<IpAddr>,
    /// LAN API command port.
    #[serde(default = "default_port")]
    pub port: u16,
    /// Turn the lights on at sunset (plus `on_offset_minutes`).
    #[serde(default = "default_true")]
    pub on_at_sunset: bool,
    /// Turn the lights off at sunrise (plus `off_offset_minutes`).
    #[serde(default = "default_true")]
    pub off_at_sunrise: bool,
    /// Minutes after sunset to turn on (negative = before sunset).
    #[serde(default)]
    pub on_offset_minutes: i64,
    /// Minutes after sunrise to turn off (negative = before sunrise).
    #[serde(default)]
    pub off_offset_minutes: i64,
    /// Brightness 1-100 sent with every "on"; omit to leave unchanged.
    pub brightness: Option<u8>,
    /// How often the daemon checks the schedule.
    #[serde(default = "default_check_interval")]
    pub check_interval_secs: u64,
    /// Re-send "on" this often during the night (0 = only at sunset).
    #[serde(default)]
    pub reassert_minutes: i64,
    /// Optional Bluetooth state monitoring.
    pub ble: Option<BleConfig>,
    /// Optional camera aimed at the lights.
    pub camera: Option<CameraConfig>,
    /// Optional ESP32 board that runs the lights by itself.
    pub board: Option<BoardConfig>,
}

/// The config's `board:` section.
#[derive(Debug, Deserialize)]
pub struct BoardConfig {
    /// The board's Wi-Fi login, token and certificate; `~/` is the home folder,
    /// other relative paths are relative to the config.
    pub credentials_file: PathBuf,
    /// Whether the board runs the lights every night. Turn it on only when no
    /// computer does.
    #[serde(default)]
    pub nightly: bool,
    /// Without Bluetooth for this long, the board turns the lights on over Wi-Fi.
    #[serde(default = "default_fallback_minutes")]
    pub fallback_minutes: i64,
    /// How often the board checks at night that the lights are still on (0 = never).
    #[serde(default = "default_board_reassert")]
    pub reassert_minutes: i64,
}

/// The config's `camera:` section.
#[derive(Debug, Deserialize)]
pub struct CameraConfig {
    /// Credentials file (`rtsp_url: ...`); `~/` is the home folder, other
    /// relative paths are relative to the config.
    pub credentials_file: PathBuf,
    /// Rotate snapshots 180 degrees (camera mounted upside down).
    #[serde(default)]
    pub flip: bool,
    /// Pan/tilt that frames the lights, for `ptz home`.
    pub home: Option<PanTilt>,
}

/// The config's `ble:` section.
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
    /// How many more times to try a Bluetooth command that fails (0 = once).
    #[serde(default)]
    pub retries: u32,
    /// Number of colour segments the controller reports.
    #[serde(default = "default_segments")]
    pub segments: usize,
    /// Segment range of each strand, e.g. ["0-8", "9-17"]; strand 1 is first.
    #[serde(default)]
    pub strands: Vec<String>,
    /// YAML file of built-in scenes (from fetch_scenes.py), relative to the config.
    pub scenes_file: Option<PathBuf>,
    /// YAML file of your own scenes, same format; these take precedence by name.
    pub custom_scenes_file: Option<PathBuf>,
    /// Scene (name or code) to play each night after the sunset "on"
    /// (only when `on_at_sunset` is true). A list picks one at random each
    /// night, never the same as the night before.
    #[serde(default, deserialize_with = "one_or_many")]
    pub sunset_scene: Vec<String>,
    /// YAML file saying which category of scenes plays on which evenings (see
    /// calendar.yaml), relative to the config. Use it instead of `sunset_scene`.
    pub calendar_file: Option<PathBuf>,
    /// YAML file where the daemon keeps the last sunset scene it played, so a
    /// restart doesn't repeat it; relative to the config. Omit to forget it.
    pub last_scene_file: Option<PathBuf>,
    /// Scenes loaded from `scenes_file`.
    #[serde(skip)]
    pub scenes: Vec<Scene>,
    /// Loaded from `calendar_file`.
    #[serde(skip)]
    pub calendar: Option<Calendar>,
}

fn default_segments() -> usize {
    18
}

impl BleConfig {
    /// Bulbs the controller is configured for: `segments` x 4.
    pub fn bulbs(&self) -> usize {
        self.segments * crate::ble::BULBS_PER_SEGMENT
    }

    /// Scene named `target` (case-insensitive) or with code `target`.
    pub fn scene(&self, target: &str) -> Result<&Scene> {
        find_scene(&self.scenes, target)
    }

    /// Scenes to pick from for the night that starts on `evening`: the
    /// calendar's category, else `sunset_scene`.
    pub fn rotation(&self, evening: NaiveDate) -> Result<Vec<String>> {
        match &self.calendar {
            Some(c) => c.rotation(c.category(evening), &self.scenes),
            None => Ok(self.sunset_scene.clone()),
        }
    }

    /// Index in `rotation` of the last scene played; None if it isn't in there.
    pub fn last_in(&self, rotation: &[String]) -> Result<Option<usize>> {
        let Some(last) = self.last_scene()? else {
            return Ok(None);
        };
        for (i, listed) in rotation.iter().enumerate() {
            if self.scene(listed)?.name == last {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    /// Name of the last sunset scene played, from `last_scene_file`.
    pub fn last_scene(&self) -> Result<Option<String>> {
        let Some(path) = &self.last_scene_file else {
            return Ok(None);
        };
        let text = match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            r => r.with_context(|| format!("reading {}", path.display()))?,
        };
        let last = serde_yaml_ng::from_str(&text)
            .with_context(|| format!("parsing {}", path.display()))?;
        Ok(Some(last))
    }

    /// Save `scene` to `last_scene_file`, if there is one.
    pub fn save_last_scene(&self, scene: &Scene) -> Result<()> {
        let Some(path) = &self.last_scene_file else {
            return Ok(());
        };
        std::fs::write(path, serde_yaml_ng::to_string(&scene.name)?)
            .with_context(|| format!("writing {}", path.display()))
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

/// Accepts either a single string or a list of strings.
fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => vec![s],
        OneOrMany::Many(v) => v,
    })
}

fn default_fallback_minutes() -> i64 {
    5
}

fn default_board_reassert() -> i64 {
    10
}

fn default_true() -> bool {
    true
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
    /// Load and check a config, with the scene files it names.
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
                b.scenes.extend(load_scenes(&dir.join(file))?);
            }
            b.last_scene_file = b.last_scene_file.as_ref().map(|f| dir.join(f));
            let bulbs = b.bulbs();
            for s in &mut b.scenes {
                s.resolve(bulbs)?;
            }
            for name in &b.sunset_scene {
                b.scene(name).context("sunset_scene")?;
            }
            b.calendar_file = b.calendar_file.as_ref().map(|f| dir.join(f));
            if let Some(file) = &b.calendar_file {
                if !b.sunset_scene.is_empty() {
                    bail!("set either calendar_file or sunset_scene, not both");
                }
                let calendar = Calendar::load(file)?;
                for category in calendar.categories() {
                    calendar
                        .rotation(category, &b.scenes)
                        .context("calendar_file")?;
                }
                b.calendar = Some(calendar);
            }
        }
        if let Some(c) = cfg.camera.as_mut() {
            let dir = path.parent().unwrap_or(Path::new("."));
            c.credentials_file = crate::camera::resolve_path(&c.credentials_file, dir);
        }
        if let Some(b) = cfg.board.as_mut() {
            let dir = path.parent().unwrap_or(Path::new("."));
            b.credentials_file = crate::camera::resolve_path(&b.credentials_file, dir);
        }
        cfg.times().coords()?;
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

    /// The `board:` section, or an error if there is none.
    pub fn board(&self) -> Result<&BoardConfig> {
        self.board
            .as_ref()
            .ok_or_else(|| anyhow!("no board section in config"))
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
}
