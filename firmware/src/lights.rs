//! The thread that owns Bluetooth: it does what the API asks of the lights, one
//! job at a time, and runs the night in between.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{Builder, sleep};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use esp_idf_svc::sys;
use govee_core::api::Lights;
use govee_core::ble::{
    Frame, Step, brightness_frame, check_play, play_steps, power_frame, state_from, state_steps,
};
use govee_core::lan;
use govee_core::night::Action;
use govee_core::scene::Scene;

use crate::board::{self, Board};
use crate::update::Proof;
use crate::{link, storage, update};

/// The board can be at the edge of range, where many single tries fail.
const TRIES: u32 = 12;
const PAUSE: Duration = Duration::from_secs(1);
/// No new try starts after this long.
const ENOUGH: Duration = Duration::from_secs(60);
/// Between looks at whether the night needs something.
const NIGHT_CHECK: Duration = Duration::from_secs(10);
/// For the controller's answer over Wi-Fi.
const LAN_WAIT: Duration = Duration::from_secs(2);
/// Over Wi-Fi nothing says that a command got lost, so it is sent again.
const LAN_TRIES: u32 = 3;
/// Holds a scene being parsed, a scan, the encryption and the replies.
const STACK: usize = 16 * 1024;

/// Something the API asks of the lights.
pub enum Job {
    /// Play this scene, already checked.
    Play(Box<Scene>),
    Power(bool),
    Brightness(u8),
}

type Reply = Sender<Result<Lights>>;

/// The way to the thread.
#[derive(Clone)]
pub struct Worker(Sender<(Job, Reply)>);

impl Worker {
    pub fn start(board: &Arc<Board>) -> Result<Self> {
        let (jobs, todo) = channel();
        let board = board.clone();
        Builder::new()
            .stack_size(STACK)
            .spawn(move || work(&board, &todo))?;
        Ok(Worker(jobs))
    }

    /// Do `job`; returns once the lights have confirmed it, or with the reason.
    pub fn run(&self, job: Job) -> Result<Lights> {
        let (reply, answer) = channel();
        self.0
            .send((job, reply))
            .context("the lights' thread is gone")?;
        answer.recv().context("the lights' thread is gone")?
    }
}

fn work(board: &Board, todo: &Receiver<(Job, Reply)>) {
    let mut read_once = false;
    loop {
        // Shows the lights in the status, and is what a new version must manage.
        if !read_once || board.on_trial() {
            match talk(board, Vec::new()) {
                Ok(_) => read_once = true,
                Err(e) => {
                    board.failed(format!("reading the lights: {e:#}"));
                    read_once = !board.on_trial();
                }
            }
        }
        match todo.recv_timeout(NIGHT_CHECK) {
            Ok((job, reply)) => {
                if reply.send(by_hand(board, job)).is_err() {
                    log::warn!("nobody waits for the answer any more");
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Err(e) = night(board) {
            board.failed(format!("the night: {e:#}"));
        }
    }
}

/// Do what the API asked and tell the night about it.
fn by_hand(board: &Board, job: Job) -> Result<Lights> {
    let what = match &job {
        Job::Play(scene) => format!("play {:?}", scene.name),
        Job::Power(on) => format!("lights {}", if *on { "on" } else { "off" }),
        Job::Brightness(percent) => format!("brightness {percent}%"),
    };
    let done = match &job {
        Job::Play(scene) => play(board, scene),
        Job::Power(on) => power(board, *on),
        Job::Brightness(percent) => brightness(board, *percent),
    };
    match &done {
        Ok(_) => board.event(format!("asked: {what}")),
        Err(e) => board.failed(format!("asked: {what}: {e:#}")),
    }
    let lights = done?;
    remember(board, |state| match &job {
        Job::Play(scene) => {
            let now = board::now();
            state
                .nightly
                .played_by_hand(&scene.name, &state.settings, now)
        }
        Job::Power(on) => {
            let now = board::now();
            state.nightly.switched_by_hand(*on, &state.settings, now)
        }
        Job::Brightness(_) => Ok(()),
    })?;
    Ok(lights)
}

/// Do what the night needs now, if anything.
fn night(board: &Board) -> Result<()> {
    let mut action = None;
    remember(board, |state| {
        let now = board::now();
        let rotation = now.map(|t| state.rotation(t)).transpose()?;
        // SAFETY: only reads the chip's random number generator.
        let random = unsafe { sys::esp_random() };
        let rotation = rotation.unwrap_or_default();
        action = state
            .nightly
            .next(&state.settings, &rotation, now, random)?;
        Ok(())
    })?;
    let Some(action) = action else { return Ok(()) };
    let done = match &action {
        Action::Play(name) => {
            let scene = {
                let state = board.state();
                state.scenes.scene(name, state.settings.bulbs())
            };
            scene
                .and_then(|s| play(board, &s))
                .map(|_| Some(format!("played {name:?}")))
        }
        // Bluetooth has been failing for a while, or there is nothing to play.
        Action::TurnOn => lan_power(board, true)
            .or_else(|e| {
                log::warn!("switching over Bluetooth instead: {e:#}");
                power(board, true)
            })
            .map(|_| Some("lights on without a scene".into())),
        Action::Check => check(board),
        Action::TurnOff => power(board, false).map(|_| Some("lights off".into())),
    };
    match &done {
        Ok(Some(event)) => board.event(format!("tonight: {event}")),
        Ok(None) => {}
        Err(e) => board.failed(format!("tonight: {action:?}: {e:#}")),
    }
    // The clock is set, or there would be nothing to do.
    let now = board::now().context("the clock is not set")?;
    remember(board, |state| {
        state.nightly.finished(&action, now, done.is_ok());
        Ok(())
    })
}

/// Change the state with `change` and store the night's memory if that changed.
fn remember(board: &Board, change: impl FnOnce(&mut board::State) -> Result<()>) -> Result<()> {
    let mut state = board.state();
    let state = &mut *state;
    let before = state.nightly.memory().clone();
    let changed = change(state);
    if *state.nightly.memory() != before {
        board
            .storage()
            .save(storage::NIGHT, state.nightly.memory())?;
    }
    changed
}

/// Upload and start `scene`, with the lights on and at the brightness set.
fn play(board: &Board, scene: &Scene) -> Result<Lights> {
    let upload = scene.upload(None)?;
    let mut steps = vec![Step::echoed(power_frame(true))];
    steps.extend(play_steps(
        scene.code,
        upload.as_ref().map(|(data, comm)| (data.as_slice(), *comm)),
    )?);
    if let Some(percent) = board.state().settings.brightness {
        steps.push(Step::echoed(brightness_frame(percent)?));
    }
    let (lights, replies) = talk(board, steps)?;
    // The first reply is about the power.
    check_play(upload.is_some(), &replies[1..])?;
    expect_power(lights, true)
}

fn brightness(board: &Board, percent: u8) -> Result<Lights> {
    let (lights, _) = talk(board, vec![Step::echoed(brightness_frame(percent)?)])?;
    if lights.brightness != percent {
        bail!("the lights stayed at {}%", lights.brightness);
    }
    Ok(lights)
}

/// Switch the lights over Bluetooth or, if that fails, over Wi-Fi.
fn power(board: &Board, on: bool) -> Result<Lights> {
    let bluetooth = talk(board, vec![Step::echoed(power_frame(on))])
        .and_then(|(lights, _)| expect_power(lights, on));
    bluetooth.or_else(|e| {
        log::warn!("switching over Wi-Fi instead: {e:#}");
        let lights = lan_power(board, on).with_context(|| format!("{e:#}; then over Wi-Fi"))?;
        board.event("Bluetooth failed; switched over Wi-Fi");
        Ok(lights)
    })
}

fn expect_power(lights: Lights, on: bool) -> Result<Lights> {
    if lights.on != on {
        bail!("the lights stayed {}", if lights.on { "on" } else { "off" });
    }
    Ok(lights)
}

/// See whether the lights are still on, and turn them on if not. Asks over
/// Wi-Fi first, which leaves Bluetooth to the Govee app.
fn check(board: &Board) -> Result<Option<String>> {
    let lights = lan(board).and_then(|(socket, controller)| lan_read(board, &socket, controller));
    let lights = match lights {
        Ok(lights) => lights,
        Err(e) => {
            log::info!("asking over Wi-Fi: {e:#}");
            talk(board, Vec::new())?.0
        }
    };
    if lights.on {
        return Ok(None);
    }
    power(board, true)?;
    Ok(Some("the lights were off; turned them on".to_string()))
}

/// A socket the controller can answer to, and the controller's address.
fn lan(board: &Board) -> Result<(UdpSocket, SocketAddr)> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, lan::REPLY_PORT))?;
    let state = board.state();
    Ok((
        socket,
        (state.settings.controller, state.settings.port).into(),
    ))
}

fn lan_read(board: &Board, socket: &UdpSocket, controller: SocketAddr) -> Result<Lights> {
    let status = lan::status_via(socket, controller, LAN_WAIT)?;
    Ok(seen(board, status.on_off == 1, status.brightness))
}

fn lan_power(board: &Board, on: bool) -> Result<Lights> {
    let (socket, controller) = lan(board)?;
    let mut tried = 0;
    loop {
        tried += 1;
        lan::turn(&socket, controller, on)?;
        sleep(PAUSE);
        let lights = lan_read(board, &socket, controller).and_then(|l| expect_power(l, on));
        if lights.is_ok() || tried == LAN_TRIES {
            return lights;
        }
    }
}

/// Note how the lights are, for the status.
fn seen(board: &Board, on: bool, brightness: u8) -> Lights {
    let lights = Lights {
        on,
        brightness,
        read_at: board::now(),
    };
    board.state().lights = Some(lights.clone());
    lights
}

/// Run `steps` over Bluetooth, however many tries it takes, then read the
/// lights. Returns how they are and the replies to `steps`.
fn talk(board: &Board, mut steps: Vec<Step>) -> Result<(Lights, Vec<Frame>)> {
    let (name, scan, segments) = {
        let s = &board.state().settings;
        (
            s.ble_name.clone(),
            Duration::from_secs(s.scan_secs),
            s.segments,
        )
    };
    let asked = steps.iter().filter(|s| s.reply.is_some()).count();
    steps.extend(state_steps(segments));
    let start = Instant::now();
    let mut tried = 0;
    loop {
        tried += 1;
        match link::exchange(&name, scan, &steps) {
            Ok((mut replies, dbm)) => {
                let state = state_from(&replies.split_off(asked), segments);
                board.state().bluetooth_dbm = Some(dbm);
                update::proven(board, Proof::Lights);
                return Ok((seen(board, state.on, state.brightness), replies));
            }
            Err(e) if tried == TRIES || start.elapsed() > ENOUGH => {
                return Err(e.context(format!("after {tried} tries")));
            }
            Err(e) => log::info!("Bluetooth try {tried}: {e:#}"),
        }
        sleep(PAUSE);
    }
}
