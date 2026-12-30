//! RGBIC scene effect data (scene type 2): build, decode, and apply the app's
//! speed presets. The byte layout and what each value does: `docs/scenes.md`.
//!
//! Layout (from govee-ble-local's spec): `[layer count]`, then per layer
//! `[record length][record]`, where a record is
//! `style, mode, mode_param(2), bright_algo, n_bright, n_bright x 6 bytes,
//! color_ic, speed, duration, n_colors, n_colors x rgb, in_area_move(3), area_move(4)`.
//! Speed presets map onto these fields (inferred from Govee's library data):
//! `color` -> speed, `moveIn` -> `in_area_move[2]`, `moveAll` -> `area_move[2]`,
//! `bright` -> byte 3 of the given brightness effect.

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Govee's "Swing" scene code. Uploaded effect data plays under any type-2
/// scene's code on the H705E, so custom effects activate with this one.
pub const CUSTOM_CODE: u16 = 11312;

/// In-area move flags (the first byte of [`Layer::in_area_move`]).
/// govee-ble-local: bit 4 = can move, low bits = order. Behaviour seen on an H705E.
pub mod movement {
    /// No movement.
    pub const STATIC: u8 = 0x00;
    /// Scroll the pattern one way, wrapping round continuously.
    pub const SCROLL: u8 = 0x10;
    /// Bounce back and forth (with [`SCROLL`]: 0x11).
    pub const BOUNCE: u8 = 0x01;
    /// Reverse the direction (with [`SCROLL`]: 0x12).
    pub const REVERSE: u8 = 0x02;
    /// Enter/exit: run off the end, leaving the bulbs dark, then refill (0x14).
    pub const ENTER_EXIT: u8 = 0x04;
}

/// Brightness effect used by [`Layer::per_bulb`]: Govee's static form
/// `[max, min, algorithm, params x3]`.
pub const STATIC_BRIGHTNESS: [u8; 6] = [0xff, 0xff, 0x00, 0x80, 0x14, 0x14];

/// One layer of RGBIC effect data. Field names follow govee-ble-local's spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// Unknown; Govee's scenes use 0x00-0x60.
    pub style: u8,
    /// Unknown.
    pub mode: u8,
    /// Unknown (big-endian on the wire).
    pub mode_param: u16,
    /// Unknown.
    pub bright_algo: u8,
    /// Brightness effects, 6 bytes each.
    pub brightness: Vec<[u8; 6]>,
    /// How colours map to bulbs: 1 = one colour per bulb, from bulb 0.
    pub color_ic: u8,
    /// Colour-change speed.
    pub speed: u8,
    /// Unknown timing; 0 and 50 behave the same for a scroll.
    pub duration: u8,
    /// The colours, RGB.
    pub colors: Vec<[u8; 3]>,
    /// `[flags, p_c, speed]`: see [`movement`]; speed is higher = faster.
    pub in_area_move: [u8; 3],
    /// `[flags, p_c, p_d, p_e]`: movement of the whole area; we leave it off.
    pub area_move: [u8; 4],
    /// Bytes after `area_move` within the record (kept for round trips).
    pub extra: Vec<u8>,
}

impl Layer {
    /// A layer with one colour per bulb, static, as `make-scene` builds it.
    /// Give exactly the controller's configured bulb count of colours.
    pub fn per_bulb(colors: Vec<[u8; 3]>) -> Self {
        Layer {
            style: 0,
            mode: 0,
            mode_param: 1,
            bright_algo: 0,
            brightness: vec![STATIC_BRIGHTNESS],
            color_ic: 1,
            speed: 0,
            duration: 0,
            colors,
            in_area_move: [movement::STATIC, 0, 0],
            area_move: [0, 0, 0x80, 0],
            extra: Vec::new(),
        }
    }

    /// Sparkles: the controller keeps lighting random bulbs in random picks from
    /// `colors`, as fast as it can. Unlit bulbs show the layer below. `density`
    /// is how many: 5 leaves gaps, 20 covers 24 bulbs. Based on Govee's Fireworks.
    pub fn sparkles(colors: Vec<[u8; 3]>, density: u8) -> Self {
        Layer {
            mode: 2,
            mode_param: u16::from_be_bytes([density, 7]),
            brightness: vec![[0xff, 0x00, 0x03, 0xff, 0x00, 0x00]],
            color_ic: 2,
            speed: 255,
            duration: 1,
            in_area_move: [movement::STATIC, 0, 0xff],
            ..Layer::per_bulb(colors)
        }
    }

    /// Set in-area movement `flags` (see [`movement`]) at `speed` (higher = faster).
    pub fn moving(mut self, flags: u8, speed: u8) -> Self {
        self.in_area_move = [flags, 0, speed];
        self
    }

    fn encode_into(&self, out: &mut Vec<u8>) -> Result<()> {
        if self.brightness.len() > 255 || self.colors.len() > 255 {
            bail!("too many brightness effects or colours (max 255)");
        }
        let mut r = vec![self.style, self.mode];
        r.extend_from_slice(&self.mode_param.to_be_bytes());
        r.extend([self.bright_algo, self.brightness.len() as u8]);
        r.extend(self.brightness.iter().flatten());
        r.extend([
            self.color_ic,
            self.speed,
            self.duration,
            self.colors.len() as u8,
        ]);
        r.extend(self.colors.iter().flatten());
        r.extend(self.in_area_move);
        r.extend(self.area_move);
        r.extend(&self.extra);
        let len =
            u8::try_from(r.len()).map_err(|_| anyhow::anyhow!("layer longer than 255 bytes"))?;
        out.push(len);
        out.extend(r);
        Ok(())
    }

    fn decode(rec: &[u8]) -> Result<Self> {
        let byte = |i: usize| -> Result<u8> {
            rec.get(i)
                .copied()
                .ok_or_else(|| anyhow::anyhow!("layer too short"))
        };
        let n_bright = byte(5)? as usize;
        let ic = 6 + 6 * n_bright;
        let n_colors = byte(ic + 3)? as usize;
        let mv = ic + 4 + 3 * n_colors;
        if mv + 7 > rec.len() {
            bail!("layer too short for its movement fields");
        }
        Ok(Layer {
            style: rec[0],
            mode: rec[1],
            mode_param: u16::from_be_bytes([rec[2], rec[3]]),
            bright_algo: rec[4],
            brightness: rec[6..ic]
                .chunks(6)
                .map(|c| c.try_into().expect("6"))
                .collect(),
            color_ic: rec[ic],
            speed: rec[ic + 1],
            duration: rec[ic + 2],
            colors: rec[ic + 4..mv]
                .chunks(3)
                .map(|c| c.try_into().expect("3"))
                .collect(),
            in_area_move: rec[mv..mv + 3].try_into()?,
            area_move: rec[mv + 3..mv + 7].try_into()?,
            extra: rec[mv + 7..].to_vec(),
        })
    }
}

/// RGBIC effect data: one or more layers, drawn together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effect {
    /// The layers, bottom first.
    pub layers: Vec<Layer>,
}

impl Effect {
    /// Effect data as uploaded: `[layer count]`, then `[length][record]` per layer.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let count =
            u8::try_from(self.layers.len()).map_err(|_| anyhow::anyhow!("too many layers"))?;
        let mut out = vec![count];
        for l in &self.layers {
            l.encode_into(&mut out)?;
        }
        Ok(out)
    }

    /// Parse effect data (e.g. a decoded scene `param`).
    pub fn decode(data: &[u8]) -> Result<Self> {
        let Some(&count) = data.first() else {
            bail!("empty effect data");
        };
        let mut layers = Vec::new();
        let mut pos = 1;
        for i in 0..count {
            let len = *data
                .get(pos)
                .ok_or_else(|| anyhow::anyhow!("effect data ends before layer {i}"))?
                as usize;
            let rec = data
                .get(pos + 1..pos + 1 + len)
                .ok_or_else(|| anyhow::anyhow!("layer {i} truncated"))?;
            layers.push(Layer::decode(rec).with_context(|| format!("layer {i}"))?);
            pos += 1 + len;
        }
        if pos != data.len() {
            bail!("{} bytes after the last layer", data.len() - pos);
        }
        Ok(Effect { layers })
    }
}

/// Repeat `period` to fill `bulbs` colours; errors if it doesn't divide evenly
/// (a wrapping scroll would show a seam).
pub fn repeat(period: &[[u8; 3]], bulbs: usize) -> Result<Vec<[u8; 3]>> {
    if period.is_empty() || !bulbs.is_multiple_of(period.len()) {
        bail!(
            "pattern period {} doesn't divide {bulbs} bulbs",
            period.len()
        );
    }
    Ok(period.iter().copied().cycle().take(bulbs).collect())
}

/// Parse an `RRGGBB` colour (a leading `#` is allowed).
pub fn parse_rgb(text: &str) -> Result<[u8; 3]> {
    let t = text.trim().trim_start_matches('#');
    let v = u32::from_str_radix(t, 16).ok().filter(|_| t.len() == 6);
    let v = v.ok_or_else(|| anyhow::anyhow!("colour {text:?} is not RRGGBB"))?;
    let [_, r, g, b] = v.to_be_bytes();
    Ok([r, g, b])
}

/// Parse a pattern: comma-separated `RRGGBB` colours, each optionally `*N`
/// (e.g. `ff0000*3,ffffff*3`).
pub fn parse_pattern(text: &str) -> Result<Vec<[u8; 3]>> {
    let mut out = Vec::new();
    for token in text.split(',') {
        let (c, n) = token.split_once('*').unwrap_or((token, "1"));
        let n: usize = n
            .trim()
            .parse()
            .with_context(|| format!("count in {token:?}"))?;
        out.extend(std::iter::repeat_n(parse_rgb(c)?, n));
    }
    Ok(out)
}

/// Movement names accepted by [`parse_move`] and their flags.
pub const MOVE_NAMES: [(&str, u8); 7] = [
    ("static", 0x00),
    ("scroll", 0x10),
    ("bounce", 0x11),
    ("scroll-reverse", 0x12),
    ("enter-exit", 0x14),
    ("wipe", 0x15),
    ("enter-exit-reverse", 0x16),
];

/// Parse movement: a name from [`MOVE_NAMES`], or flags as hex (`0x10`) or decimal.
pub fn parse_move(text: &str) -> Result<u8> {
    let t = text.trim();
    if let Some((_, f)) = MOVE_NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(t)) {
        return Ok(*f);
    }
    let n = match t.strip_prefix("0x") {
        Some(h) => u8::from_str_radix(h, 16).ok(),
        None => t.parse().ok(),
    };
    n.ok_or_else(|| {
        let names: Vec<_> = MOVE_NAMES.iter().map(|(n, _)| *n).collect();
        anyhow::anyhow!(
            "movement {text:?} is not one of {} or a number",
            names.join(", ")
        )
    })
}

/// A per-bulb effect described by pattern and movement, sized at build time.
/// This is what a readable `effect:` entry in a scene file holds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectSpec {
    /// Colours repeated along the lights, e.g. `ff0000*3,ffffff*3`.
    pub pattern: String,
    /// Single-bulb overrides, bulb number (from 0) to `RRGGBB`.
    #[serde(default)]
    pub set: std::collections::BTreeMap<usize, String>,
    /// Movement: a name from [`MOVE_NAMES`] or the flags as a number.
    #[serde(default = "default_move", rename = "move")]
    pub movement: MoveSpec,
    /// Move speed 0-255, higher is faster.
    #[serde(default = "default_speed")]
    pub speed: u8,
    /// Random sparkles on top of the pattern.
    #[serde(default)]
    pub sparkle: Option<SparkleSpec>,
}

/// Random sparkles in an [`EffectSpec`]; see [`Layer::sparkles`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SparkleSpec {
    /// Colours to pick from, e.g. `ff0000,00ff00`.
    pub colors: String,
    /// How many bulbs sparkle: 5 is sparse, 20 covers 24 bulbs.
    pub density: u8,
}

/// Movement in an [`EffectSpec`]: a name or the flags.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum MoveSpec {
    /// Flags byte.
    Flags(u8),
    /// A name from [`MOVE_NAMES`].
    Name(String),
}

fn default_move() -> MoveSpec {
    MoveSpec::Flags(movement::STATIC)
}

fn default_speed() -> u8 {
    236
}

impl EffectSpec {
    /// A spec with this pattern, static.
    pub fn new(pattern: &str) -> Self {
        EffectSpec {
            pattern: pattern.to_string(),
            set: Default::default(),
            movement: default_move(),
            speed: default_speed(),
            sparkle: None,
        }
    }

    /// Build the effect for `bulbs` bulbs (the controller's configured length).
    pub fn build(&self, bulbs: usize) -> Result<Effect> {
        let mut colors = repeat(&parse_pattern(&self.pattern)?, bulbs)?;
        for (&i, c) in &self.set {
            *colors
                .get_mut(i)
                .ok_or_else(|| anyhow::anyhow!("bulb {i} is past {bulbs} bulbs"))? = parse_rgb(c)?;
        }
        let flags = match &self.movement {
            MoveSpec::Flags(f) => *f,
            MoveSpec::Name(n) => parse_move(n)?,
        };
        let mut layer = Layer::per_bulb(colors);
        if flags != movement::STATIC {
            layer = layer.moving(flags, self.speed);
        }
        let mut layers = vec![layer];
        if let Some(s) = &self.sparkle {
            layers.push(Layer::sparkles(parse_pattern(&s.colors)?, s.density));
        }
        Ok(Effect { layers })
    }
}

/// One layer's ("page") speed presets, as Govee's scene library gives them.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedPage {
    /// Layer index.
    pub page: usize,
    /// Preset the app uses by default.
    #[serde(default)]
    pub default_index: usize,
    /// Values for the layer's colour speed byte, one per preset.
    pub color: Option<Vec<u8>>,
    /// Values for in-area move speed (`in_area_move[2]`).
    pub move_in: Option<Vec<u8>>,
    /// Values for area move speed (`area_move[2]`).
    pub move_all: Option<Vec<u8>>,
    /// Values for brightness effects' byte 3.
    #[serde(default)]
    pub bright: Vec<BrightPreset>,
}

/// Speed presets for one brightness effect.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrightPreset {
    /// Index of the brightness effect within the layer (a string in Govee's data).
    pub bright_page: String,
    /// Values for the effect's byte 3, one per preset.
    pub bright_value: Vec<u8>,
}

/// Byte offsets of the speed-related fields within one layer's record.
struct Offsets {
    /// Offset of the record's first byte in the whole effect data.
    start: usize,
    n_bright: usize,
    speed: usize,
    move_in: usize,
    move_all: usize,
}

fn offsets(data: &[u8]) -> Result<Vec<Offsets>> {
    let Some(&count) = data.first() else {
        bail!("empty effect data");
    };
    let mut out = Vec::new();
    let mut pos = 1;
    for i in 0..count {
        let Some(&len) = data.get(pos) else {
            bail!("effect data ends before layer {i}");
        };
        let start = pos + 1;
        let end = start + len as usize;
        let rec = data
            .get(start..end)
            .ok_or_else(|| anyhow::anyhow!("layer {i} truncated"))?;
        let n_bright = *rec
            .get(5)
            .ok_or_else(|| anyhow::anyhow!("layer {i} too short"))? as usize;
        let ic = 6 + 6 * n_bright;
        let n_colors = *rec
            .get(ic + 3)
            .ok_or_else(|| anyhow::anyhow!("layer {i} too short"))? as usize;
        let move_in = ic + 4 + 3 * n_colors;
        if move_in + 7 > rec.len() {
            bail!("layer {i} too short for its movement fields");
        }
        out.push(Offsets {
            start,
            n_bright,
            speed: ic + 1,
            move_in,
            move_all: move_in + 3,
        });
        pos = end;
    }
    Ok(out)
}

/// Apply speed preset `level` (or each page's default) to RGBIC effect data.
/// Returns the level used for the first page, clamped to the presets available.
pub fn apply_speed(data: &mut [u8], pages: &[SpeedPage], level: Option<usize>) -> Result<usize> {
    let layers = offsets(data)?;
    let mut used = 0;
    for (n, p) in pages.iter().enumerate() {
        let Some(l) = layers.get(p.page) else {
            bail!("speed preset for missing layer {}", p.page);
        };
        let pick = |v: &[u8]| -> (usize, u8) {
            let i = level.unwrap_or(p.default_index).min(v.len() - 1);
            (i, v[i])
        };
        let mut set = |field: usize, v: &Option<Vec<u8>>| {
            if let Some(v) = v.as_deref().filter(|v| !v.is_empty()) {
                let (i, val) = pick(v);
                data[l.start + field] = val;
                if n == 0 {
                    used = i;
                }
            }
        };
        set(l.speed, &p.color);
        set(l.move_in + 2, &p.move_in);
        set(l.move_all + 2, &p.move_all);
        for b in &p.bright {
            let idx: usize = b.bright_page.parse()?;
            if idx >= l.n_bright || b.bright_value.is_empty() {
                bail!("bad brightness preset for layer {}", p.page);
            }
            let (_, val) = pick(&b.bright_value);
            data[l.start + 6 + 6 * idx + 3] = val;
        }
    }
    Ok(used)
}

/// Number of speed levels the presets offer (0 if none).
pub fn speed_levels(pages: &[SpeedPage]) -> usize {
    pages
        .iter()
        .flat_map(|p| {
            [&p.color, &p.move_in, &p.move_all]
                .into_iter()
                .flatten()
                .map(Vec::len)
                .chain(p.bright.iter().map(|b| b.bright_value.len()))
        })
        .max()
        .unwrap_or(0)
}
