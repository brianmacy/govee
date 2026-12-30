//! Firmware for the ESP32-C6 light board. See `docs/superpowers/specs` for the design.

mod board;
mod crash;
mod lights;
mod link;
mod server;
mod storage;
mod update;
mod wifi;

use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context, Result};
use esp_idf_svc::hal::gpio::{Gpio3, Gpio14, Output, PinDriver};
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::reset::restart;
use esp_idf_svc::log::EspLogger;
use esp_idf_svc::sntp::EspSntp;
use govee_core::board::Setup;

use board::Board;
use lights::Worker;
use storage::Storage;

/// Between looks at the Wi-Fi, and between tries to join it.
const WIFI_CHECK: Duration = Duration::from_secs(10);
/// Keeps a failure that repeats at every start readable over USB.
const RESTART_PAUSE: Duration = Duration::from_secs(10);

fn main() {
    esp_idf_svc::sys::link_patches();
    EspLogger::initialize_default();
    if let Err(e) = run() {
        log::error!("{e:#}; restarting");
    }
    sleep(RESTART_PAUSE);
    // Also ends a trial: the old version starts instead.
    restart();
}

/// Start everything, then keep the Wi-Fi up. Returns only on failure.
fn run() -> Result<()> {
    let p = Peripherals::take()?;
    let _antenna = built_in_antenna(p.pins.gpio3, p.pins.gpio14)?;
    let storage = Storage::open().context("opening the storage")?;
    let Some(setup) = storage.load::<Setup>(storage::SETUP)? else {
        log::error!("this board has no setup; run firmware/flash.sh --setup <config.yaml>");
        loop {
            sleep(RESTART_PAUSE);
        }
    };
    let secrets = setup.secrets.clone();
    let board = Arc::new(Board::new(storage, setup)?);
    update::begin(&board)?;
    crash::report(&board);
    let mut wifi = wifi::Wifi::start(p.modem, &secrets)?;
    let _clock = EspSntp::new_default()?;
    link::start()?;
    let worker = Worker::start(&board)?;
    let _server = server::start(&board, &worker, &secrets)?;
    let mut clock_set = false;
    loop {
        wifi.keep_up(&board)?;
        if !clock_set && board::now().is_some() {
            clock_set = true;
            board.event("clock set");
        }
        sleep(WIFI_CHECK);
    }
}

/// Selects the XIAO ESP32C6's built-in antenna: GPIO3 low powers the switch,
/// GPIO14 low picks the built-in one. Holds only while the pins are kept.
fn built_in_antenna(
    power: Gpio3<'static>,
    select: Gpio14<'static>,
) -> Result<[PinDriver<'static, Output>; 2]> {
    let mut power = PinDriver::output(power)?;
    power.set_low()?;
    sleep(Duration::from_millis(100));
    let mut select = PinDriver::output(select)?;
    select.set_low()?;
    Ok([power, select])
}
