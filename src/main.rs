use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Local, Utc};
use govee_core::night::next_night;
use govee_ctl::camera::Camera;
use govee_ctl::config::CameraConfig;
use govee_ctl::effect::{self, EffectSpec};
use govee_ctl::onvif::PanTilt;
use govee_ctl::{
    BleConfig, Config, Scene, Scheduler, ble, is_night, log, night_window, pick_scene, set_power,
};
use tokio::runtime::Runtime;

mod board_cmd;

const USAGE: &str = "usage: govee-ctl <config.yaml> [run|status|state|on|off|bright <1-100>|color <all|strand|a-b> <r> <g> <b>|scene <name|code> [speed]|scenes|play <effect>|snapshot <out.jpg>|ptz [status|home|move <dpan> <dtilt>|goto <pan> <tilt>]|board <setup [folder]|status|log|update <file>>]
       govee-ctl make-scene <name> --bulbs <n> <effect>
effect: --pattern <RRGGBB[*n],..> [--set <i>=<RRGGBB>].. [--move <name|flags>] [--speed <0-255>]
        move names: static scroll bounce scroll-reverse enter-exit wipe enter-exit-reverse";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = args.first() else {
        bail!(USAGE);
    };
    if path == "make-scene" {
        return make_scene(&args[1..]);
    }
    let cfg = Config::load(&PathBuf::from(path))?;
    let sock = UdpSocket::bind("0.0.0.0:0").context("binding UDP socket")?;
    match args.get(1).map(String::as_str).unwrap_or("run") {
        "run" => run(&cfg, &sock),
        "status" => status(&cfg),
        "state" => {
            let b = cfg
                .ble
                .as_ref()
                .ok_or_else(|| anyhow!("no ble section in config"))?;
            println!("{}", read_state(&runtime()?, &controller(b), b)?);
            Ok(())
        }
        "bright" => {
            let [_, _, pct] = args.as_slice() else {
                bail!(USAGE);
            };
            let pct = pct.parse().context("brightness must be 1-100")?;
            let b = cfg
                .ble
                .as_ref()
                .ok_or_else(|| anyhow!("no ble section in config"))?;
            runtime()?.block_on(controller(b).set_brightness(pct))?;
            println!("brightness {pct}%");
            Ok(())
        }
        "color" => {
            let b = cfg
                .ble
                .as_ref()
                .ok_or_else(|| anyhow!("no ble section in config"))?;
            let [_, _, target, r, g, bl] = args.as_slice() else {
                bail!(USAGE);
            };
            let rgb = [r.parse()?, g.parse()?, bl.parse()?];
            let mask = b.segment_mask(target)?;
            runtime()?.block_on(controller(b).set_segment_color(mask, rgb))?;
            println!("set {target} to {rgb:?}");
            Ok(())
        }
        "scene" => {
            let b = cfg
                .ble
                .as_ref()
                .ok_or_else(|| anyhow!("no ble section in config"))?;
            let (target, speed) = match args.as_slice() {
                [_, _, t] => (t, None),
                [_, _, t, s] => (
                    t,
                    Some(s.parse::<usize>().context("speed must be a number")?),
                ),
                _ => bail!(USAGE),
            };
            let scene = b.scene(target)?;
            play_scene(&runtime()?, &controller(b), scene, speed)?;
            println!("scene {} ({})", scene.name, scene.code);
            Ok(())
        }
        "play" => {
            let b = cfg
                .ble
                .as_ref()
                .ok_or_else(|| anyhow!("no ble section in config"))?;
            let (spec, bulbs) = effect_args(&args[2..])?;
            let effect = spec.build(bulbs.unwrap_or(b.bulbs()))?;
            runtime()?.block_on(controller(b).play_effect(&effect))?;
            println!("playing {}", spec.pattern);
            Ok(())
        }
        "scenes" => {
            let b = cfg
                .ble
                .as_ref()
                .ok_or_else(|| anyhow!("no ble section in config"))?;
            for s in &b.scenes {
                let speeds = match s.speed_levels() {
                    0 => String::new(),
                    n => format!("  (speed 0-{})", n - 1),
                };
                println!("{:>6}  {:<12} {}{speeds}", s.code, s.category, s.name);
            }
            Ok(())
        }
        "snapshot" => {
            let [_, _, out] = args.as_slice() else {
                bail!(USAGE);
            };
            let c = camera_config(&cfg)?;
            Camera::load(&c.credentials_file)?.snapshot(Path::new(out), c.flip)?;
            println!("saved {out}");
            Ok(())
        }
        "ptz" => ptz(&cfg, &args[2..]),
        "board" => board_cmd::run(&cfg, &args[2..]),
        "on" => set_power(&sock, &cfg, true),
        "off" => set_power(&sock, &cfg, false),
        _ => bail!(USAGE),
    }
}

fn camera_config(cfg: &Config) -> Result<&CameraConfig> {
    cfg.camera
        .as_ref()
        .ok_or_else(|| anyhow!("no camera section in config"))
}

/// Pan/tilt the camera: `status`, `home`, `move <dpan> <dtilt>` or
/// `goto <pan> <tilt>` (each -1 to 1). Prints the position afterwards.
fn ptz(cfg: &Config, args: &[String]) -> Result<()> {
    let c = camera_config(cfg)?;
    let cam = Camera::load(&c.credentials_file)?.onvif()?;
    let profile = cam.profile()?;
    let num = |s: &String| s.parse::<f32>().context("pan/tilt must be numbers");
    match args {
        [] => {}
        [cmd] if cmd == "status" => {}
        [cmd] if cmd == "home" => {
            let home = c.home.ok_or_else(|| anyhow!("no camera home in config"))?;
            cam.absolute_move(&profile, home)?
        }
        [cmd, p, t] if cmd == "move" => cam.relative_move(
            &profile,
            PanTilt {
                pan: num(p)?,
                tilt: num(t)?,
            },
        )?,
        [cmd, p, t] if cmd == "goto" => cam.absolute_move(
            &profile,
            PanTilt {
                pan: num(p)?,
                tilt: num(t)?,
            },
        )?,
        _ => bail!(USAGE),
    }
    if args.first().is_some_and(|a| a != "status") {
        // Let the motors finish before reading the position.
        std::thread::sleep(Duration::from_secs(3));
    }
    let at = cam.status(&profile)?;
    println!("pan {:.3} tilt {:.3}", at.pan, at.tilt);
    Ok(())
}

fn runtime() -> Result<Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("starting async runtime")
}

fn controller(b: &BleConfig) -> ble::Controller {
    ble::Controller::new(&b.name, Duration::from_secs(b.scan_secs)).with_retries(b.retries)
}

fn read_state(rt: &Runtime, lights: &ble::Controller, b: &BleConfig) -> Result<ble::LightState> {
    rt.block_on(lights.state(b.segments))
}

fn play_scene(
    rt: &Runtime,
    lights: &ble::Controller,
    scene: &Scene,
    speed: Option<usize>,
) -> Result<()> {
    if speed.is_some() && scene.speed_levels() == 0 {
        bail!("scene {:?} has no speed setting", scene.name);
    }
    let upload = scene.upload(speed)?;
    rt.block_on(lights.play_scene(scene.code, upload.as_ref().map(|(d, c)| (d.as_slice(), *c))))
}

/// Parse `--pattern`, `--set`, `--move`, `--speed` (and `--bulbs`, if given).
fn effect_args(mut rest: &[String]) -> Result<(EffectSpec, Option<usize>)> {
    let (mut spec, mut bulbs) = (None::<EffectSpec>, None);
    let (mut sets, mut flags, mut speed) = (Vec::new(), None, None);
    while let [flag, value, tail @ ..] = rest {
        match flag.as_str() {
            "--bulbs" => bulbs = Some(value.parse::<usize>().context("--bulbs")?),
            "--pattern" => spec = Some(EffectSpec::new(value)),
            "--set" => {
                let (i, c) = value
                    .split_once('=')
                    .ok_or_else(|| anyhow!("--set wants <bulb>=<RRGGBB>"))?;
                sets.push((i.parse::<usize>().context("--set bulb")?, c.to_string()));
            }
            "--move" => flags = Some(effect::parse_move(value)?),
            "--speed" => speed = Some(value.parse().context("--speed wants 0-255")?),
            _ => bail!("unknown option {flag}\n{USAGE}"),
        }
        rest = tail;
    }
    if !rest.is_empty() {
        bail!(USAGE);
    }
    let mut spec = spec.ok_or_else(|| anyhow!("--pattern is required\n{USAGE}"))?;
    spec.set.extend(sets);
    if let Some(f) = flags {
        spec.movement = effect::MoveSpec::Flags(f);
    }
    if let Some(v) = speed {
        spec.speed = v;
    }
    Ok((spec, bulbs))
}

/// Build a per-bulb effect and print it as a custom_scenes.yaml entry.
fn make_scene(args: &[String]) -> Result<()> {
    let Some((name, rest)) = args.split_first() else {
        bail!(USAGE);
    };
    let (spec, bulbs) = effect_args(rest)?;
    let bulbs = bulbs.ok_or_else(|| anyhow!("--bulbs is required (govee-ctl state shows it)"))?;
    print!("{}", Scene::custom(name, &spec.build(bulbs)?)?.to_yaml());
    Ok(())
}

/// Which automatic switches are enabled, for status and the log.
fn schedule_summary(cfg: &Config) -> &'static str {
    match (cfg.on_at_sunset, cfg.off_at_sunrise) {
        (true, true) => "on at sunset, off at sunrise",
        (true, false) => "on at sunset only",
        (false, true) => "off at sunrise only",
        (false, false) => "no automatic on/off",
    }
}

fn status(cfg: &Config) -> Result<()> {
    let today = Local::now().date_naive();
    let (on, off) = night_window(cfg, today)?;
    let fmt = |t: DateTime<Utc>| t.with_timezone(&Local).format("%a %H:%M %Z").to_string();
    println!("schedule: {}", schedule_summary(cfg));
    println!("tonight: on {}  off {} (with offsets)", fmt(on), fmt(off));
    println!("night now: {}", is_night(cfg, Utc::now(), today)?);
    if let Some(b) = &cfg.ble {
        let evening = next_night(&cfg.times(), Utc::now())?.evening;
        if let Some(c) = &b.calendar {
            let names = b.rotation(evening)?;
            println!(
                "category tonight: {} ({})",
                c.category(evening),
                names.join(", ")
            );
            if let Some((day, next)) = c.next_change(evening) {
                println!("next category: {next} from {}", day.format("%a %b %-d"));
            }
        }
        match b.sunset_scene.as_slice() {
            [] => {}
            [one] => println!("sunset scene: {one}"),
            many => println!("sunset scene: one of {} at random", many.join(", ")),
        }
        if let Some(name) = b.last_scene()? {
            println!("last sunset scene: {name}");
        }
    }
    Ok(())
}

/// Polls light state over Bluetooth and logs whenever it changes.
struct StateMonitor<'a> {
    cfg: &'a BleConfig,
    rt: &'a Runtime,
    lights: &'a ble::Controller,
    next: DateTime<Utc>,
    last: Option<String>,
}

impl StateMonitor<'_> {
    fn tick(&mut self, now: DateTime<Utc>) {
        if now < self.next {
            return;
        }
        self.next = now + chrono::Duration::minutes(self.cfg.poll_minutes);
        let line = match read_state(self.rt, self.lights, self.cfg) {
            Ok(s) => format!("state: {s}"),
            Err(e) => format!("state read failed: {e:#}"),
        };
        if self.last.as_ref() != Some(&line) {
            log(&line);
            self.last = Some(line);
        }
    }
}

/// A random scene from tonight's rotation, but not last night's; None if the
/// config has no scenes to rotate.
fn tonights_scene(cfg: &Config, b: &BleConfig, now: DateTime<Utc>) -> Result<Option<String>> {
    let rotation = b.rotation(next_night(&cfg.times(), now)?.evening)?;
    if rotation.is_empty() {
        return Ok(None);
    }
    let last = b.last_in(&rotation).unwrap_or_else(|e| {
        // The lights should still work; the worst case is one repeated scene.
        log(&format!("last sunset scene unknown: {e:#}"));
        None
    });
    let random = getrandom::u32().map_err(|e| anyhow!("random scene: {e}"))?;
    Ok(Some(
        rotation[pick_scene(rotation.len(), last, random)].clone(),
    ))
}

fn run(cfg: &Config, sock: &UdpSocket) -> Result<()> {
    log(&format!(
        "starting; devices {:?}; {}",
        cfg.devices,
        schedule_summary(cfg)
    ));
    let mut sched = Scheduler::new(cfg.on_at_sunset, cfg.off_at_sunrise);
    // Tonight's scene, once chosen.
    let mut tonight: Option<String> = None;
    let rt = runtime()?;
    // One for the daemon's lifetime, so its Bluetooth adapter is reused.
    let ble = cfg.ble.as_ref().map(|b| (b, controller(b)));
    let mut monitor = match &ble {
        Some((b, lights)) if b.poll_minutes > 0 => Some(StateMonitor {
            cfg: b,
            rt: &rt,
            lights,
            next: Utc::now(),
            last: None,
        }),
        _ => None,
    };
    loop {
        let now = Utc::now();
        let night = is_night(cfg, now, Local::now().date_naive())?;
        if let Some(on) = sched.step(night, now, cfg.reassert_minutes) {
            match set_power(sock, cfg, on) {
                Ok(()) => log(if on { "sent on" } else { "sent off" }),
                // Network may be down (e.g. right after wake); retry next tick.
                Err(e) => {
                    log(&format!("send failed: {e:#}"));
                    sched.retry();
                }
            }
        }
        if !night {
            tonight = None;
        }
        if let Some((b, lights)) = &ble
            && night
            && sched.scene_due()
        {
            // Picked once per night, so a failed play retries the same scene.
            if tonight.is_none() {
                tonight = tonights_scene(cfg, b, now)?;
            }
            let Some(name) = &tonight else {
                // Nothing to rotate: keep whatever the lights last showed.
                sched.scene_played();
                continue;
            };
            let scene = b.scene(name)?;
            match play_scene(&rt, lights, scene, None) {
                Ok(()) => {
                    log(&format!("played sunset scene {}", scene.name));
                    sched.scene_played();
                    if let Err(e) = b.save_last_scene(scene) {
                        log(&format!("last sunset scene not saved: {e:#}"));
                    }
                    tonight = None;
                }
                // Bluetooth may be busy (e.g. the phone app); retry next tick.
                Err(e) => log(&format!("sunset scene failed: {e:#}")),
            }
        }
        if let Some(m) = monitor.as_mut() {
            m.tick(now);
        }
        std::thread::sleep(Duration::from_secs(cfg.check_interval_secs));
    }
}
