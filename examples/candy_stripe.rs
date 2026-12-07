//! Build a 3 red / 3 white stripe that scrolls one way, and play it over Bluetooth.
//!
//! cargo run --example candy_stripe -- <bluetooth-name> <bulb-count>
//!
//! The bulb count is the controller's configured length (govee-sun's `state`
//! command shows it). On macOS, run it from a terminal app that has Bluetooth
//! permission.
use std::time::Duration;

use anyhow::{Context, Result};
use govee_sun::ble::Controller;
use govee_sun::effect::{Effect, Layer, movement, repeat};

const RED: [u8; 3] = [0xff, 0, 0];
const WHITE: [u8; 3] = [0xff, 0xff, 0xff];

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: candy_stripe <bluetooth-name> <bulb-count>";
    let name = args.next().context(usage)?;
    let bulbs: usize = args.next().context(usage)?.parse().context(usage)?;

    let stripe = repeat(&[RED, RED, RED, WHITE, WHITE, WHITE], bulbs)?;
    let effect = Effect {
        layers: vec![Layer::per_bulb(stripe).moving(movement::SCROLL, 236)],
    };
    let lights = Controller::new(&name, Duration::from_secs(30));
    lights.play_effect(&effect).await?;
    println!("{}", lights.state(bulbs / 4).await?);
    Ok(())
}
