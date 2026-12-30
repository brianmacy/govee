//! The HTTPS API.

use std::ffi::CString;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use esp_idf_svc::http::Method;
use esp_idf_svc::http::server::{Configuration, EspHttpConnection, EspHttpServer, Request};
use esp_idf_svc::io::Write;
use esp_idf_svc::tls::X509;
use govee_core::api::{Refusal, authorized};
use govee_core::board::Secrets;
use serde::Serialize;

use crate::board::Board;
use crate::update::{self, Proof};

type Http<'a, 'b> = Request<&'a mut EspHttpConnection<'b>>;

/// Serve until the returned value is dropped.
pub fn start(board: &Arc<Board>, secrets: &Secrets) -> Result<EspHttpServer<'static>> {
    let mut server = EspHttpServer::new(&Configuration {
        uri_match_wildcard: true,
        server_certificate: Some(pem(&secrets.certificate)?),
        private_key: Some(pem(&secrets.key)?),
        ..Default::default()
    })?;
    for method in [Method::Get, Method::Post, Method::Put, Method::Delete] {
        let (board, token) = (board.clone(), secrets.token.clone());
        server.fn_handler::<anyhow::Error, _>("/*", method, move |request| {
            if authorized(&token, request.header("Authorization")) {
                answer(&board, request)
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
fn answer(board: &Arc<Board>, mut request: Http) -> Result<()> {
    let path = request.uri().to_string();
    match (request.method(), path.as_str()) {
        (Method::Get, "/api/status") => {
            reply(request, 200, &board.status()?)?;
            // It can be reached and controlled, so it can also be updated again.
            update::proven(board, Proof::Reached);
            Ok(())
        }
        (Method::Get, "/api/log") => reply(request, 200, &board.log()),
        (Method::Post, "/api/update") => match update::receive(board, &mut request) {
            Ok(slot) => {
                reply(request, 200, &serde_json::json!({ "slot": slot }))?;
                update::restart_soon()
            }
            Err(refusal) => {
                board.failed(format!("update refused: {}", refusal.reason));
                refuse(request, &refusal)
            }
        },
        _ => refuse(request, &Refusal::new(404, format!("no {path} here"))),
    }
}

fn refuse(request: Http, refusal: &Refusal) -> Result<()> {
    let body = serde_json::json!({ "error": refusal.reason });
    reply(request, refusal.status, &body)
}

fn reply(request: Http, status: u16, body: &impl Serialize) -> Result<()> {
    let body = serde_json::to_vec(body)?;
    let json = [("Content-Type", "application/json")];
    request
        .into_response(status, None, &json)?
        .write_all(&body)?;
    Ok(())
}
