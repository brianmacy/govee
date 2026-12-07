use std::net::UdpSocket;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Local, Utc};
use govee_sun::{BleConfig, Config, Scene, Scheduler, ble, is_night, log, night_window, set_power};
use tokio::runtime::Runtime;

const USAGE: &str = "usage: govee-sun <config.yaml> [run|status|state|on|off|bright <1-100>|color <all|strand|a-b> <r> <g> <b>|scene <name|code> [speed]|scenes]
       govee-sun make-scene <name> --bulbs <n> --pattern <RRGGBB[*n],..> [--set <i>=<RRGGBB>].. [--move <flags>] [--speed <0-255>]";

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
            println!("{}", read_state(&runtime()?, b)?);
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
            play_scene(&runtime()?, b, scene, speed)?;
            println!("scene {} ({})", scene.name, scene.code);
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
        "on" => set_power(&sock, &cfg, true),
        "off" => set_power(&sock, &cfg, false),
        _ => bail!(USAGE),
    }
}

fn runtime() -> Result<Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("starting async runtime")
}

fn controller(b: &BleConfig) -> ble::Controller {
    ble::Controller::new(&b.name, Duration::from_secs(b.scan_secs))
}

fn read_state(rt: &Runtime, b: &BleConfig) -> Result<ble::LightState> {
    rt.block_on(controller(b).state(b.segments))
}

fn play_scene(rt: &Runtime, b: &BleConfig, scene: &Scene, speed: Option<usize>) -> Result<()> {
    if speed.is_some() && scene.speed_levels() == 0 {
        bail!("scene {:?} has no speed setting", scene.name);
    }
    let upload = scene.upload(speed)?;
    rt.block_on(
        controller(b).play_scene(scene.code, upload.as_ref().map(|(d, c)| (d.as_slice(), *c))),
    )
}

fn hex_rgb(text: &str) -> Result<[u8; 3]> {
    let t = text.trim_start_matches('#');
    let v = u32::from_str_radix(t, 16).ok().filter(|_| t.len() == 6);
    let v = v.ok_or_else(|| anyhow!("colour {text:?} is not RRGGBB"))?;
    let [_, r, g, b] = v.to_be_bytes();
    Ok([r, g, b])
}

/// Build a per-bulb effect and print it as a custom_scenes.yaml entry.
fn make_scene(args: &[String]) -> Result<()> {
    use govee_sun::effect::{Layer, repeat};
    let Some((name, mut rest)) = args.split_first() else {
        bail!(USAGE);
    };
    let (mut bulbs, mut pattern, mut sets) = (None, Vec::new(), Vec::new());
    let (mut flags, mut speed) = (0u8, 236u8);
    while let [flag, value, tail @ ..] = rest {
        match flag.as_str() {
            "--bulbs" => bulbs = Some(value.parse::<usize>().context("--bulbs")?),
            "--pattern" => {
                for token in value.split(',') {
                    let (c, n) = token.split_once('*').unwrap_or((token, "1"));
                    let n: usize = n.parse().with_context(|| format!("count in {token:?}"))?;
                    pattern.extend(std::iter::repeat_n(hex_rgb(c)?, n));
                }
            }
            "--set" => {
                let (i, c) = value
                    .split_once('=')
                    .ok_or_else(|| anyhow!("--set wants <bulb>=<RRGGBB>"))?;
                sets.push((i.parse::<usize>().context("--set bulb")?, hex_rgb(c)?));
            }
            "--move" => {
                let v = value.trim_start_matches("0x");
                flags = u8::from_str_radix(v, 16).context("--move wants hex flags, e.g. 0x10")?;
            }
            "--speed" => speed = value.parse().context("--speed wants 0-255")?,
            _ => bail!("unknown option {flag}\n{USAGE}"),
        }
        rest = tail;
    }
    if !rest.is_empty() {
        bail!(USAGE);
    }
    let bulbs = bulbs.ok_or_else(|| anyhow!("--bulbs is required (govee-sun state shows it)"))?;
    let mut colors = repeat(&pattern, bulbs)?;
    for (i, c) in sets {
        *colors
            .get_mut(i)
            .ok_or_else(|| anyhow!("--set bulb {i} is past {bulbs} bulbs"))? = c;
    }
    let mut layer = Layer::per_bulb(colors);
    if flags != 0 {
        layer = layer.moving(flags, speed);
    }
    let effect = govee_sun::effect::Effect {
        layers: vec![layer],
    };
    print!("{}", Scene::custom(name, &effect)?.to_yaml());
    Ok(())
}

fn status(cfg: &Config) -> Result<()> {
    let today = Local::now().date_naive();
    let (on, off) = night_window(cfg, today)?;
    println!(
        "tonight: on {}  off {}",
        on.with_timezone(&Local).format("%a %H:%M %Z"),
        off.with_timezone(&Local).format("%a %H:%M %Z")
    );
    println!(
        "lights should be on now: {}",
        is_night(cfg, Utc::now(), today)?
    );
    Ok(())
}

/// Polls light state over Bluetooth and logs whenever it changes.
struct StateMonitor<'a> {
    cfg: &'a BleConfig,
    rt: &'a Runtime,
    next: DateTime<Utc>,
    last: Option<String>,
}

impl StateMonitor<'_> {
    fn tick(&mut self, now: DateTime<Utc>) {
        if now < self.next {
            return;
        }
        self.next = now + chrono::Duration::minutes(self.cfg.poll_minutes);
        let line = match read_state(self.rt, self.cfg) {
            Ok(s) => format!("state: {s}"),
            Err(e) => format!("state read failed: {e:#}"),
        };
        if self.last.as_ref() != Some(&line) {
            log(&line);
            self.last = Some(line);
        }
    }
}

fn run(cfg: &Config, sock: &UdpSocket) -> Result<()> {
    log(&format!("starting; devices {:?}", cfg.devices));
    let mut sched = Scheduler::default();
    let rt = runtime()?;
    let mut monitor = match &cfg.ble {
        Some(b) if b.poll_minutes > 0 => Some(StateMonitor {
            cfg: b,
            rt: &rt,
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
        if let Some(b) = &cfg.ble
            && let Some(name) = &b.sunset_scene
            && night
            && sched.scene_due()
        {
            let scene = b.scene(name)?;
            match play_scene(&rt, b, scene, None) {
                Ok(()) => {
                    log(&format!("played sunset scene {}", scene.name));
                    sched.scene_played();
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
