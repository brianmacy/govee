//! Still frames from an RTSP camera (e.g. a Tapo C520WS) via ffmpeg.
//!
//! The stream URL, with its username and password, lives in a separate
//! credentials file (`rtsp_url: rtsp://user:pass@host:554/stream1`) that the
//! config points to, so it stays out of the config and the repository.
//! Errors and `Debug` output never include the credentials.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;

/// An RTSP camera.
#[derive(Deserialize)]
pub struct Camera {
    /// Stream URL, including credentials.
    pub rtsp_url: String,
}

impl fmt::Debug for Camera {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Camera")
            .field("rtsp_url", &redact(&self.rtsp_url))
            .finish()
    }
}

impl Camera {
    /// Read a credentials file (`rtsp_url: ...`).
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let cam: Camera = serde_yaml_ng::from_str(&text)
            .with_context(|| format!("parsing {}", path.display()))?;
        if !cam.rtsp_url.starts_with("rtsp://") {
            return Err(anyhow!(
                "{}: rtsp_url must start with rtsp://",
                path.display()
            ));
        }
        Ok(cam)
    }

    /// The camera's ONVIF endpoint, using the login and host from `rtsp_url`.
    pub fn onvif(&self) -> Result<crate::onvif::Onvif> {
        let (user, pass, host) = split_url(&self.rtsp_url)
            .ok_or_else(|| anyhow!("rtsp_url needs user:pass@host for ONVIF"))?;
        Ok(crate::onvif::Onvif::new(
            &host,
            crate::onvif::PORT,
            &user,
            &pass,
        ))
    }

    /// Save one frame as a JPEG (or whatever `out`'s extension says),
    /// rotated 180 degrees if `flip`.
    pub fn snapshot(&self, out: &Path, flip: bool) -> Result<()> {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-nostdin", "-loglevel", "error", "-rtsp_transport", "tcp"])
            .args(["-timeout", "10000000", "-i", &self.rtsp_url]);
        if flip {
            cmd.args(["-vf", "hflip,vflip"]);
        }
        let output = cmd
            .args(["-frames:v", "1", "-update", "1", "-y"])
            .arg(out)
            .output()
            .context("running ffmpeg (is it installed and on PATH?)")?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(anyhow!(
                "ffmpeg failed for {}: {}",
                redact(&self.rtsp_url),
                redact(err.trim())
            ));
        }
        Ok(())
    }
}

/// `text` with every `rtsp://user:pass@` shown as `rtsp://***@`.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("rtsp://") {
        let (head, tail) = rest.split_at(i + "rtsp://".len());
        out.push_str(head);
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(at) => {
                out.push_str("***");
                rest = &tail[at..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

/// `path` with a leading `~/` expanded to `$HOME`, else relative to `base`.
pub fn resolve_path(path: &Path, base: &Path) -> PathBuf {
    match (path.strip_prefix("~"), std::env::var_os("HOME")) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => base.join(path),
    }
}

/// `(user, password, host)` from `rtsp://user:pass@host[:port]/...`, with
/// `%XX` escapes in the user and password decoded.
pub fn split_url(url: &str) -> Option<(String, String, String)> {
    let rest = url.strip_prefix("rtsp://")?;
    let authority = &rest[..rest.find('/').unwrap_or(rest.len())];
    let (userinfo, hostport) = authority.rsplit_once('@')?;
    let (user, pass) = userinfo.split_once(':')?;
    let host = hostport.split(':').next()?;
    Some((
        percent_decode(user)?,
        percent_decode(pass)?,
        host.to_string(),
    ))
}

fn percent_decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}
