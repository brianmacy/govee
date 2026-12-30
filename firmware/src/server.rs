//! The HTTPS API.

use std::ffi::CString;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use esp_idf_svc::http::Method;
use esp_idf_svc::http::server::{Configuration, EspHttpConnection, EspHttpServer, Request};
use esp_idf_svc::io::Write;
use esp_idf_svc::tls::X509;
use govee_core::api::{Command, MAX_BODY, Play, Refusal, Scenes, authorized, command};
use govee_core::board::Secrets;
use govee_core::store::ready;
use serde::Serialize;
use serde_json::json;

use crate::board::{self, Board};
use crate::lights::{Job, Worker};
use crate::storage::{self, Storage};
use crate::update::{self, Proof};

type Http<'a, 'b> = Request<&'a mut EspHttpConnection<'b>>;

/// Parsing a scene takes more than the default 10 KB.
const STACK: usize = 16 * 1024;

/// Each takes 25 KB, token or not. When another comes, the idlest one is closed,
/// so silent ones can't shut you out.
const CONNECTIONS: usize = 2;

/// Serve until the returned value is dropped.
pub fn start(
    board: &Arc<Board>,
    worker: &Worker,
    secrets: &Secrets,
) -> Result<EspHttpServer<'static>> {
    let mut server = EspHttpServer::new(&Configuration {
        uri_match_wildcard: true,
        stack_size: STACK,
        max_open_sockets: CONNECTIONS,
        server_certificate: Some(pem(&secrets.certificate)?),
        private_key: Some(pem(&secrets.key)?),
        ..Default::default()
    })?;
    for method in [Method::Get, Method::Post, Method::Put, Method::Delete] {
        let (board, worker) = (board.clone(), worker.clone());
        let token = secrets.token.clone();
        server.fn_handler::<anyhow::Error, _>("/*", method, move |request| {
            if authorized(&token, request.header("Authorization")) {
                answer(&board, &worker, request)
            } else {
                request.into_response(401, None, &[])?;
                Ok(())
            }
        })?;
    }
    Ok(server)
}

/// The server keeps its certificate for good, so the text is never freed.
fn pem(text: &str) -> Result<X509<'static>> {
    let text = CString::new(text).map_err(|_| anyhow!("the certificate or key is not text"))?;
    Ok(X509::pem(Box::leak(text.into_boxed_c_str())))
}

/// Answer a request that carried the token.
fn answer(board: &Arc<Board>, worker: &Worker, mut request: Http) -> Result<()> {
    let path = request.uri().to_string();
    if (request.method(), path.as_str()) == (Method::Post, "/api/update") {
        return match update::receive(board, &mut request) {
            Ok(slot) => {
                reply(request, 200, json!({ "slot": slot }).to_string().as_bytes())?;
                update::restart_soon()
            }
            Err(refusal) => {
                board.failed(format!("update refused: {}", refusal.reason));
                refuse(request, &refusal)
            }
        };
    }
    let method = match request.method() {
        Method::Get => "GET",
        Method::Put => "PUT",
        Method::Post => "POST",
        Method::Delete => "DELETE",
        _ => "",
    };
    let command = body(&mut request).and_then(|body| {
        // The night reads scenes under this lock, and two readers at once could
        // take all the memory.
        let _one_reader = board.state();
        command(method, &path, &body)
    });
    let is_status = matches!(command, Ok(Command::Status));
    match command.and_then(|c| carry_out(board, worker, c)) {
        Ok(answer) => {
            reply(request, 200, &answer)?;
            if is_status {
                // It can be reached and controlled, so it can also be updated again.
                update::proven(board, Proof::Reached);
            }
            Ok(())
        }
        Err(refusal) => refuse(request, &refusal),
    }
}

/// The whole body, which only PUT and POST have.
fn body(request: &mut Http) -> Result<Vec<u8>, Refusal> {
    if !matches!(request.method(), Method::Put | Method::Post) {
        return Ok(Vec::new());
    }
    let length: usize = request
        .header("Content-Length")
        .and_then(|l| l.parse().ok())
        .ok_or_else(|| Refusal::new(411, "the request doesn't say how long it is"))?;
    if length > MAX_BODY {
        let reason = format!("{length} bytes are more than the {MAX_BODY} the board takes");
        return Err(Refusal::new(413, reason));
    }
    let mut body = vec![0; length];
    let mut got = 0;
    while got < length {
        match request.read(&mut body[got..]) {
            Ok(n) if n > 0 => got += n,
            _ => {
                let reason = format!("it stopped after {got} of {length} bytes");
                return Err(Refusal::new(400, reason));
            }
        }
    }
    Ok(body)
}

/// Do what was asked. Changes are stored before they count.
fn carry_out(board: &Board, worker: &Worker, command: Command) -> Result<Vec<u8>, Refusal> {
    let done = || json(&json!({ "ok": true }));
    let failed = |e: anyhow::Error| Refusal::new(500, format!("{e:#}"));
    let store = |key: &str, value: &dyn Fn(&Storage) -> Result<()>| {
        value(&board.storage()).map_err(|e| {
            board.failed(format!("storing the {key}: {e:#}"));
            failed(e)
        })
    };
    let run = |job| {
        let lights = worker.run(job);
        let lights = lights.map_err(|e| Refusal::new(502, format!("{e:#}")))?;
        json(&lights)
    };
    match command {
        Command::Status => json(&board.status().map_err(failed)?),
        Command::Log => json(&board.log()),
        Command::Scenes => {
            let state = board.state();
            let rotation = board::now().map(|t| state.rotation(t)).transpose();
            json(&Scenes {
                scenes: state.scenes.list(),
                rotation: rotation.map_err(failed)?.unwrap_or_default(),
            })
        }
        Command::PutScene { name, yaml } => {
            let mut state = board.state();
            let mut scenes = state.scenes.clone();
            scenes.put(&name, &yaml, state.settings.bulbs(), &state.calendar)?;
            let text = scenes.own_yaml();
            store("scenes", &|s| s.save_text(storage::SCENES, &text))?;
            state.scenes = scenes;
            board.event(format!("got the scene {name:?}"));
            done()
        }
        Command::DeleteScene(name) => {
            let mut state = board.state();
            let mut scenes = state.scenes.clone();
            scenes.delete(&name, &state.calendar)?;
            let text = scenes.own_yaml();
            store("scenes", &|s| s.save_text(storage::SCENES, &text))?;
            state.scenes = scenes;
            board.event(format!("removed the scene {name:?}"));
            done()
        }
        Command::GetCalendar => json(&json!({ "calendar": board.state().calendar_text })),
        Command::PutCalendar(text) => {
            let mut state = board.state();
            let calendar = state.scenes.check_calendar(&text)?;
            store("calendar", &|s| s.save_text(storage::CALENDAR, &text))?;
            state.calendar = calendar;
            state.calendar_text = text;
            board.event("got a calendar");
            done()
        }
        Command::GetSettings => json(&board.state().settings),
        Command::PutSettings(settings) => {
            let mut state = board.state();
            store("settings", &|s| s.save(storage::SETTINGS, &settings))?;
            state.settings = settings;
            board.event("got settings");
            done()
        }
        Command::Play(what) => {
            let bulbs = board.state().settings.bulbs();
            let scene = match what {
                Play::Stored(name) => {
                    let scene = board.state().scenes.scene(&name, bulbs);
                    scene.map_err(|e| Refusal::new(404, format!("{e:#}")))?
                }
                Play::Unsaved(scene) => ready(*scene, bulbs)?,
            };
            run(Job::Play(Box::new(scene)))
        }
        Command::Power(on) => run(Job::Power(on)),
        Command::Brightness(percent) => run(Job::Brightness(percent)),
    }
}

/// As text at once: a tree of the scene list would take most of the memory.
fn json(value: &impl Serialize) -> Result<Vec<u8>, Refusal> {
    serde_json::to_vec(value).map_err(|e| Refusal::new(500, e.to_string()))
}

fn refuse(request: Http, refusal: &Refusal) -> Result<()> {
    let body = json!({ "error": refusal.reason });
    reply(request, refusal.status, body.to_string().as_bytes())
}

fn reply(request: Http, status: u16, body: &[u8]) -> Result<()> {
    let json = [("Content-Type", "application/json")];
    request
        .into_response(status, None, &json)?
        .write_all(body)?;
    Ok(())
}
