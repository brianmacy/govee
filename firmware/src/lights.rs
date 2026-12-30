//! The thread that owns Bluetooth. For now it only reads the lights.

use std::sync::Arc;
use std::thread::{Builder, sleep};
use std::time::{Duration, Instant};

use anyhow::Result;
use govee_core::api::Lights;
use govee_core::ble::{state_from, state_steps};

use crate::board::{self, Board};
use crate::{link, update};

/// The board can be at the edge of range, where many single tries fail.
const TRIES: u32 = 12;
const PAUSE: Duration = Duration::from_secs(1);
/// No new try starts after this long.
const ENOUGH: Duration = Duration::from_secs(60);
/// Holds a scan, the encryption and the replies.
const STACK: usize = 8 * 1024;

/// Read the lights now and then every `reassert_minutes` (0 = only now).
pub fn start(board: &Arc<Board>) -> Result<()> {
    let board = board.clone();
    let minutes = u64::try_from(board.settings.reassert_minutes)?;
    Builder::new().stack_size(STACK).spawn(move || {
        loop {
            match read(&board) {
                Ok(()) => update::proven(&board, update::Proof::Lights),
                Err(e) => board.failed(format!("reading the lights: {e:#}")),
            }
            // A version on trial needs one read that works.
            let trial = board.on_trial();
            if minutes == 0 && !trial {
                return;
            }
            sleep(Duration::from_secs(if trial { 10 } else { minutes * 60 }));
        }
    })?;
    Ok(())
}

/// Read the lights and note them for the status.
fn read(board: &Board) -> Result<()> {
    let s = &board.settings;
    let steps = state_steps(s.segments);
    let start = Instant::now();
    let mut tried = 0;
    loop {
        tried += 1;
        match link::exchange(&s.ble_name, Duration::from_secs(s.scan_secs), &steps) {
            Ok((replies, dbm)) => {
                let state = state_from(&replies, s.segments);
                let lights = Lights {
                    on: state.on,
                    brightness: state.brightness,
                    read_at: board::now(),
                };
                board.seen(lights, dbm);
                return Ok(());
            }
            Err(e) if tried == TRIES || start.elapsed() > ENOUGH => {
                return Err(e.context(format!("after {tried} tries")));
            }
            Err(e) => log::info!("Bluetooth try {tried}: {e:#}"),
        }
        sleep(PAUSE);
    }
}
