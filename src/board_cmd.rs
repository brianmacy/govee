//! `govee-ctl <config.yaml> board ...`

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Local, Utc};
use govee_core::api::{Lights, LogEntry, Scenes, Status, UpdateStep, scene_path};
use govee_core::board::Settings;
use govee_core::scene::Scene;
use govee_ctl::Config;
use govee_ctl::board::{Client, Credentials, scene_entry, setup_from, write_nvs_input};
use serde_json::json;

const USAGE: &str = "usage: govee-ctl <config.yaml> board <command>
  setup [folder]   complete the credentials file; with a folder, write the board's storage there
  status           what the board is doing
  log              its latest events
  on | off         switch the lights; at night, off holds until the next sunset
  bright <1-100>   set the brightness
  play <name>      play one of the board's scenes until the next sunset
  scenes           list the board's scenes and tonight's rotation
  push <name>      send a scene from custom_scenes_file, to keep
  remove <name>    remove a scene that was sent
  calendar [file]  show the calendar, or replace it
  settings [file]  show the settings, or replace them (nightly: true runs the lights every night)
  update <file>    send new firmware and see it through its trial";

/// Limit for a request the board answers from memory.
const QUICK: Duration = Duration::from_secs(15);
/// Limit for a request that waits for the lights, which can take many tries.
const LIGHTS: Duration = Duration::from_secs(180);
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
        [cmd] if cmd == "on" || cmd == "off" => {
            let body = json!({ "on": cmd == "on" });
            lights(&client(cfg)?, "/api/power", &body)
        }
        [cmd, percent] if cmd == "bright" => {
            let percent: u8 = percent.parse().context("brightness must be 1-100")?;
            let body = json!({ "brightness": percent });
            lights(&client(cfg)?, "/api/brightness", &body)
        }
        [cmd, name] if cmd == "play" => {
            lights(&client(cfg)?, "/api/play", &json!({ "scene": name }))
        }
        [cmd] if cmd == "scenes" => scenes(&client(cfg)?),
        [cmd, name] if cmd == "push" => push(cfg, name),
        [cmd, name] if cmd == "remove" => {
            client(cfg)?.send("DELETE", &scene_path(name), b"", QUICK)?;
            println!("removed {name}");
            Ok(())
        }
        [cmd, file @ ..] if cmd == "calendar" && file.len() < 2 => calendar(&client(cfg)?, file),
        [cmd, file @ ..] if cmd == "settings" && file.len() < 2 => settings(&client(cfg)?, file),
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

fn time(t: Option<DateTime<Utc>>) -> String {
    t.map_or("unknown".to_string(), local)
}

fn print_lights(l: &Lights) {
    let on = if l.on { "on" } else { "off" };
    println!(
        "lights: {on}, brightness {}%, read {}",
        l.brightness,
        time(l.read_at)
    );
}

fn print_status(s: &Status) {
    let dbm = |d: Option<i32>| d.map_or("unknown".to_string(), |d| format!("{d} dBm"));
    let trial = if s.on_trial { ", on trial" } else { "" };
    println!("version: {} in {}{trial}", s.version, s.slot);
    println!("clock: {}", time(s.clock));
    println!("up for: {} min", s.uptime_secs / 60);
    println!("runs the lights: {}", if s.nightly { "yes" } else { "no" });
    println!("next night: {} to {}", time(s.next_on), time(s.next_off));
    println!("category: {}", s.category.as_deref().unwrap_or("unknown"));
    if let Some(scene) = &s.scene {
        println!("last scene: {scene}, {}", time(s.scene_loaded_at));
    }
    if let Some(l) = &s.lights {
        print_lights(l);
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

/// Ask for something the lights must confirm, and show how they are then.
fn lights(board: &Client, path: &str, body: &serde_json::Value) -> Result<()> {
    let reply = board.send("POST", path, body.to_string().as_bytes(), LIGHTS)?;
    print_lights(&serde_json::from_value(reply).context("reading how the lights are")?);
    Ok(())
}

fn scenes(board: &Client) -> Result<()> {
    let reply = board.send("GET", "/api/scenes", b"", QUICK)?;
    let all: Scenes = serde_json::from_value(reply).context("reading the board's scenes")?;
    for s in &all.scenes {
        let own = if s.own { "  (sent)" } else { "" };
        let by_hand = if s.rotate { "" } else { "  (only by hand)" };
        println!("{:28} {}{own}{by_hand}", s.name, s.category);
    }
    println!("tonight's rotation: {}", all.rotation.join(", "));
    Ok(())
}

fn push(cfg: &Config, name: &str) -> Result<()> {
    let file = cfg.ble.as_ref().and_then(|b| b.custom_scenes_file.as_ref());
    let file = file.ok_or_else(|| anyhow!("no custom_scenes_file in the config's ble section"))?;
    let entry = scene_entry(file, name)?;
    // The board wants the name exactly as the entry has it.
    let name = serde_yaml_ng::from_str::<Scene>(&entry)?.name;
    client(cfg)?.send("PUT", &scene_path(&name), entry.as_bytes(), QUICK)?;
    println!("the board has {name}");
    Ok(())
}

/// Replace what is at `path` on the board with `file`.
fn replace(board: &Client, path: &str, file: &str) -> Result<()> {
    let text = std::fs::read(file).with_context(|| format!("reading {file}"))?;
    board.send("PUT", path, &text, QUICK)?;
    println!("the board has {file}");
    Ok(())
}

fn calendar(board: &Client, file: &[String]) -> Result<()> {
    if let [file] = file {
        return replace(board, "/api/calendar", file);
    }
    let reply = board.send("GET", "/api/calendar", b"", QUICK)?;
    let text = reply["calendar"].as_str();
    print!("{}", text.context("the board sent no calendar")?);
    Ok(())
}

fn settings(board: &Client, file: &[String]) -> Result<()> {
    if let [file] = file {
        return replace(board, "/api/settings", file);
    }
    let reply = board.send("GET", "/api/settings", b"", QUICK)?;
    let settings: Settings = serde_json::from_value(reply).context("reading the settings")?;
    print!("{}", serde_yaml_ng::to_string(&settings)?);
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
