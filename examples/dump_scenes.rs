//! Print every layer of every type-2 scene in a scene file, one line each.
//!
//! cargo run --example dump_scenes -- scenes.yaml
use std::path::PathBuf;

use anyhow::{Context, Result};
use govee_ctl::scene::load_scenes;

fn hex(bytes: impl IntoIterator<Item = u8>) -> String {
    bytes.into_iter().map(|b| format!("{b:02x}")).collect()
}

fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .context("usage: dump_scenes <scenes.yaml>")?;
    for scene in load_scenes(&PathBuf::from(path))? {
        if scene.scene_type != 2 || scene.param.is_empty() {
            continue;
        }
        for (i, l) in scene.effect()?.layers.iter().enumerate() {
            println!(
                "{}|{i}|{} {} {} {}|{}|{} {} {}|{}|{}|{}|{}",
                scene.name,
                l.style,
                l.mode,
                l.mode_param,
                l.bright_algo,
                hex(l.brightness.iter().flatten().copied()),
                l.color_ic,
                l.speed,
                l.duration,
                hex(l.colors.iter().flatten().copied()),
                hex(l.in_area_move),
                hex(l.area_move),
                hex(l.extra.iter().copied()),
            );
        }
    }
    Ok(())
}
