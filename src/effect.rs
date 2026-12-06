//! RGBIC scene effect data (scene type 2) and the app's speed presets.
//!
//! Layout (from govee-ble-local's spec): `[layer count]`, then per layer
//! `[record length][record]`, where a record is
//! `style, mode, mode_param(2), bright_algo, n_bright, n_bright x 6 bytes,
//! color_ic, speed, duration, n_colors, n_colors x rgb, in_area_move(3), area_move(4)`.
//! Speed presets map onto these fields (inferred from Govee's library data):
//! `color` -> speed, `moveIn` -> in_area_move[2], `moveAll` -> area_move[2],
//! `bright` -> byte 3 of the given brightness effect.

use anyhow::{Result, bail};
use serde::Deserialize;

/// One layer's ("page") speed presets, as Govee's scene library gives them.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedPage {
    pub page: usize,
    #[serde(default)]
    pub default_index: usize,
    pub color: Option<Vec<u8>>,
    pub move_in: Option<Vec<u8>>,
    pub move_all: Option<Vec<u8>>,
    #[serde(default)]
    pub bright: Vec<BrightPreset>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrightPreset {
    /// Index of the brightness effect within the layer (a string in Govee's data).
    pub bright_page: String,
    pub bright_value: Vec<u8>,
}

/// Byte offsets of the speed-related fields within one layer's record.
struct Layer {
    /// Offset of the record's first byte in the whole effect data.
    start: usize,
    n_bright: usize,
    speed: usize,
    move_in: usize,
    move_all: usize,
}

fn layers(data: &[u8]) -> Result<Vec<Layer>> {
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
        out.push(Layer {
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
    let layers = layers(data)?;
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
