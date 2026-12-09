//! Minimal ONVIF client for pan/tilt cameras (tested on a Tapo C520WS).
//!
//! SOAP 1.2 over plain HTTP with a WS-Security UsernameToken digest. Tapo
//! serves every ONVIF service at `http://<ip>:2020/onvif/service` and uses the
//! Camera Account from the app. Pan and tilt run from -1 to 1.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use sha1::{Digest, Sha1};

/// Tapo's ONVIF port.
pub const PORT: u16 = 2020;
const PATH: &str = "/onvif/service";
const TIMEOUT: Duration = Duration::from_secs(10);

/// A camera's ONVIF endpoint and login.
pub struct Onvif {
    host: String,
    port: u16,
    user: String,
    pass: String,
}

/// Pan/tilt position, each -1 to 1.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
pub struct PanTilt {
    /// Horizontal.
    pub pan: f32,
    /// Vertical.
    pub tilt: f32,
}

impl Onvif {
    /// An endpoint at `host:port` with the camera account's login.
    pub fn new(host: &str, port: u16, user: &str, pass: &str) -> Self {
        Self {
            host: host.into(),
            port,
            user: user.into(),
            pass: pass.into(),
        }
    }

    /// Token of the first media profile (Tapo: `profile_1`).
    pub fn profile(&self) -> Result<String> {
        let reply = self.call(r#"<GetProfiles xmlns="http://www.onvif.org/ver10/media/wsdl"/>"#)?;
        let start = reply
            .find("Profiles")
            .ok_or_else(|| anyhow!("no media profiles in reply"))?;
        attr(&reply[start..], "token").ok_or_else(|| anyhow!("profile has no token"))
    }

    /// Current pan/tilt position.
    pub fn status(&self, profile: &str) -> Result<PanTilt> {
        let reply = self.call(&format!(
            r#"<GetStatus xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{profile}</ProfileToken></GetStatus>"#
        ))?;
        parse_pan_tilt(&reply).ok_or_else(|| anyhow!("no PanTilt position in reply"))
    }

    /// Move by `delta` from the current position.
    pub fn relative_move(&self, profile: &str, delta: PanTilt) -> Result<()> {
        self.call(&format!(
            r#"<RelativeMove xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{profile}</ProfileToken><Translation><PanTilt xmlns="http://www.onvif.org/ver10/schema" x="{}" y="{}"/></Translation></RelativeMove>"#,
            delta.pan, delta.tilt
        ))
        .map(drop)
    }

    /// Move to an absolute position.
    pub fn absolute_move(&self, profile: &str, to: PanTilt) -> Result<()> {
        self.call(&format!(
            r#"<AbsoluteMove xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{profile}</ProfileToken><Position><PanTilt xmlns="http://www.onvif.org/ver10/schema" x="{}" y="{}"/></Position></AbsoluteMove>"#,
            to.pan, to.tilt
        ))
        .map(drop)
    }

    /// Send one SOAP request body and return the reply envelope.
    pub fn call(&self, body: &str) -> Result<String> {
        let envelope = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"><s:Header>{}</s:Header><s:Body>{body}</s:Body></s:Envelope>"#,
            self.security()?
        );
        let addr = format!("{}:{}", self.host, self.port);
        let mut stream =
            TcpStream::connect(&addr).with_context(|| format!("connecting to ONVIF at {addr}"))?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        // One write: Tapo's server drops requests that arrive in pieces.
        let request = format!(
            "POST {PATH} HTTP/1.0\r\nHost: {addr}\r\nContent-Type: application/soap+xml; charset=utf-8\r\nContent-Length: {}\r\n\r\n{envelope}",
            envelope.len()
        );
        stream.write_all(request.as_bytes())?;
        let mut raw = Vec::new();
        stream
            .read_to_end(&mut raw)
            .context("reading ONVIF reply")?;
        let text = String::from_utf8_lossy(&raw);
        let (head, reply) = text.split_once("\r\n\r\n").ok_or_else(|| {
            anyhow!(
                "malformed HTTP reply: {:?}",
                text.chars().take(200).collect::<String>()
            )
        })?;
        let status = head.lines().next().unwrap_or_default();
        if !status.contains(" 200") {
            return Err(anyhow!("ONVIF {status}: {}", fault_text(reply)));
        }
        Ok(reply.to_string())
    }

    /// WS-Security UsernameToken with a password digest.
    fn security(&self) -> Result<String> {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|e| anyhow!("random nonce: {e}"))?;
        let created = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        Ok(format!(
            r#"<Security s:mustUnderstand="1" xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd"><UsernameToken><Username>{}</Username><Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{}</Password><Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-soap-message-security-1.0#Base64Binary">{}</Nonce><Created xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd">{created}</Created></UsernameToken></Security>"#,
            xml_escape(&self.user),
            password_digest(&nonce, &created, &self.pass),
            B64.encode(nonce)
        ))
    }
}

/// WS-Security digest: base64(SHA-1(nonce + created + password)).
pub fn password_digest(nonce: &[u8], created: &str, password: &str) -> String {
    let mut h = Sha1::new();
    h.update(nonce);
    h.update(created.as_bytes());
    h.update(password.as_bytes());
    B64.encode(h.finalize())
}

/// The `x`/`y` of the first `PanTilt` element in `xml`.
pub fn parse_pan_tilt(xml: &str) -> Option<PanTilt> {
    let start = xml.find(":PanTilt ").or_else(|| xml.find("<PanTilt "))?;
    let elem = &xml[start..start + xml[start..].find('>')?];
    Some(PanTilt {
        pan: attr(elem, "x")?.parse().ok()?,
        tilt: attr(elem, "y")?.parse().ok()?,
    })
}

/// Value of the first `name="..."` attribute in `xml`.
fn attr(xml: &str, name: &str) -> Option<String> {
    let key = format!(" {name}=\"");
    let start = xml.find(&key)? + key.len();
    let len = xml[start..].find('"')?;
    Some(xml[start..start + len].to_string())
}

/// The text of a SOAP fault's reason (or the first 200 bytes of the reply).
fn fault_text(reply: &str) -> String {
    reply
        .find(":Text")
        .and_then(|i| {
            let rest = &reply[i..];
            let start = rest.find('>')? + 1;
            let end = rest[start..].find('<')?;
            Some(rest[start..start + end].trim().to_string())
        })
        .unwrap_or_else(|| reply.chars().take(200).collect())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
