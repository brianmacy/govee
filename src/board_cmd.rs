//! `govee-ctl <config.yaml> board ...`

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Local, Utc};
use govee_core::api::{LogEntry, Status, UpdateStep};
use govee_ctl::Config;
use govee_ctl::board::{Client, Credentials, setup_from, write_nvs_input};

const USAGE: &str = "usage: govee-ctl <config.yaml> board <command>
  setup [folder]   complete the credentials file; with a folder, write the board's storage there
  status           what the board is doing
  log              its latest events
  update <file>    send new firmware and see it through its trial";

/// Limit for a request the board answers from memory.
const QUICK: Duration = Duration::from_secs(15);
/// Limit for sending firmware: the board clears a slot, then writes and checks it.
const SENDING: Duration = Duration::from_secs(180);
/// The board gives a new version 10 minutes; this adds time for its restarts.
const TRIAL: Duration = Duration::from_secs(12 * 60);
const ASK_AGAIN: Duration = Duration::from_secs(2);

pub fn run(cfg: &Config, args: &[String]) -> Result<()> {
    match args {
        [cmd] if cmd == "setup" => setup(cfg, None),
        [cmd, dir] if cmd == "setup" => setup(cfg, Some(Path::new(dir))),
        [cmd] if cmd == "status" => {
            print_status(&status(&client(cfg)?)?);
            Ok(())
        }
        [cmd] if cmd == "log" => log(&client(cfg)?),
        [cmd, file] if cmd == "update" => update(&client(cfg)?, Path::new(file)),
        _ => bail!(USAGE),
    }
}

fn client(cfg: &Config) -> Result<Client> {
    Client::new(&Credentials::load(&cfg.board()?.credentials_file)?)
}

fn status(board: &Client) -> Result<Status> {
    let reply = board.send("GET", "/api/status", b"", QUICK)?;
    serde_json::from_value(reply).context("reading the board's status")
}

fn local(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local)
        .format("%a %b %-d %H:%M:%S %Z")
        .to_string()
}

fn print_status(s: &Status) {
    let time = |t: Option<DateTime<Utc>>| t.map_or("unknown".to_string(), local);
    let dbm = |d: Option<i32>| d.map_or("unknown".to_string(), |d| format!("{d} dBm"));
    let trial = if s.on_trial { ", on trial" } else { "" };
    println!("version: {} in {}{trial}", s.version, s.slot);
    println!("clock: {}", time(s.clock));
    println!("up for: {} min", s.uptime_secs / 60);
    println!("next night: {} to {}", time(s.next_on), time(s.next_off));
    println!("category: {}", s.category.as_deref().unwrap_or("unknown"));
    if let Some(scene) = &s.scene {
        println!("last scene: {scene}, {}", time(s.scene_loaded_at));
    }
    if let Some(l) = &s.lights {
        let on = if l.on { "on" } else { "off" };
        println!(
            "lights: {on}, brightness {}%, read {}",
            l.brightness,
            time(l.read_at)
        );
    }
    println!(
        "signal: Wi-Fi {}, Bluetooth {}",
        dbm(s.wifi_dbm),
        dbm(s.bluetooth_dbm)
    );
    println!(
        "free memory: {} KB, least {} KB",
        s.free_memory / 1024,
        s.least_free_memory / 1024
    );
    if let Some(e) = &s.last_error {
        println!("last error: {}", event(e));
    }
}

fn event(e: &LogEntry) -> String {
    let when =
        e.at.map_or_else(|| format!("{} s after the start", e.uptime_secs), local);
    format!("{when}  {}", e.text)
}

fn log(board: &Client) -> Result<()> {
    let reply = board.send("GET", "/api/log", b"", QUICK)?;
    let entries: Vec<LogEntry> =
        serde_json::from_value(reply).context("reading the board's log")?;
    for e in &entries {
        println!("{}", event(e));
    }
    Ok(())
}

/// Send new firmware, then ask how it does until it is there to stay or gone.
/// Asking is also what proves the new version can be reached.
fn update(board: &Client, file: &Path) -> Result<()> {
    let image = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let before = status(board)?;
    let asked = Instant::now();
    println!(
        "sending {} KB; now on {}",
        image.len() / 1024,
        before.version
    );
    let reply = board.send("POST", "/api/update", &image, SENDING)?;
    let slot = reply["slot"]
        .as_str()
        .ok_or_else(|| anyhow!("the board didn't say where it put the update"))?;
    println!("the board has it and restarts");
    let start = Instant::now();
    let mut unreachable = None;
    while start.elapsed() < TRIAL {
        std::thread::sleep(ASK_AGAIN);
        let now = match status(board) {
            Ok(now) => now,
            // Expected while it restarts; reported if it never comes back.
            Err(e) => {
                unreachable = Some(e);
                continue;
            }
        };
        match UpdateStep::after(&before, slot, &now, asked.elapsed()) {
            UpdateStep::Done => {
                println!("updated to {}", now.version);
                return Ok(());
            }
            UpdateStep::WentBack => {
                let why = now.last_error.as_ref().map(event);
                bail!(
                    "the new version failed its trial; the board is back on {} ({})",
                    now.version,
                    why.as_deref().unwrap_or("no reason given")
                );
            }
            UpdateStep::Restarting | UpdateStep::OnTrial => unreachable = None,
        }
    }
    let minutes = TRIAL.as_secs() / 60;
    Err(match unreachable {
        Some(e) => e.context(format!(
            "the update was not settled after {minutes} minutes"
        )),
        None => anyhow!("the update was not settled after {minutes} minutes"),
    })
}

/// Complete the credentials file, check that a board could be set up from it
/// and, with `dir`, write the input for its storage there.
fn setup(cfg: &Config, dir: Option<&Path>) -> Result<()> {
    let file = &cfg.board()?.credentials_file;
    let credentials = Credentials::create_or_complete(file)?;
    let setup = setup_from(cfg, &credentials)?;
    if let Some(dir) = dir {
        write_nvs_input(&setup, dir)?;
    }
    println!("{} is complete", file.display());
    Ok(())
}
