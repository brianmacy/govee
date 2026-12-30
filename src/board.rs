//! The ESP32 light board, seen from the Mac: its credentials file and its setup.

use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use govee_core::board::{Secrets, Settings, Setup};
use govee_core::scene::{Scene, entries};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{
    CryptoProvider, WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde::Deserialize;

use crate::Config;

/// Name in the board's certificate.
const CERTIFICATE_NAME: &str = "govee-board";

/// What a new credentials file starts with.
const NEW_FILE: &str = "\
# The ESP32 light board's private details. Keep this file to yourself.
# Your 2.4 GHz Wi-Fi network; fill in both and keep the quotes.
wifi_ssid: \"\"
wifi_password: \"\"
";

/// The credentials file: where the board is, and its secrets.
pub struct Credentials {
    /// The board's address on the home network; empty until it is known.
    pub address: String,
    /// Shared with the board.
    pub secrets: Secrets,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

/// The file as it stands, perhaps not complete yet.
#[derive(Default, Deserialize)]
struct Fields {
    address: Option<String>,
    wifi_ssid: Option<String>,
    wifi_password: Option<String>,
    token: Option<String>,
    certificate: Option<String>,
    key: Option<String>,
}

impl Fields {
    /// Read the file, refusing one that other people on this Mac can read.
    /// Errors never quote it.
    fn read(path: &Path) -> Result<(String, Self)> {
        let shown = path.display();
        let meta = std::fs::metadata(path).with_context(|| format!("reading {shown}"))?;
        if meta.permissions().mode() & 0o077 != 0 {
            bail!("{shown} can be read by others; run: chmod 600 {shown}");
        }
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {shown}"))?;
        let fields: Option<Self> = serde_yaml_ng::from_str(&text).map_err(|e| {
            let line = e.location().map_or(1, |l| l.line());
            anyhow!("{shown} is not valid near line {line} (every value needs quotes)")
        })?;
        Ok((text, fields.unwrap_or_default()))
    }

    fn complete(self, path: &Path) -> Result<Credentials> {
        let field = |name: &str, value: Option<String>| {
            value.ok_or_else(|| {
                anyhow!(
                    "{} has no {name}; run the board setup command",
                    path.display()
                )
            })
        };
        Ok(Credentials {
            address: field("address", self.address)?,
            secrets: Secrets {
                wifi_ssid: field("wifi_ssid", self.wifi_ssid)?,
                wifi_password: field("wifi_password", self.wifi_password)?,
                token: field("token", self.token)?,
                certificate: field("certificate", self.certificate)?,
                key: field("key", self.key)?,
            },
        })
    }
}

impl Credentials {
    /// Read a complete credentials file.
    pub fn load(path: &Path) -> Result<Self> {
        Fields::read(path)?.1.complete(path)
    }

    /// Create the file, or add what it lacks: a new token, certificate and key.
    /// What is already there stays as it was written.
    pub fn create_or_complete(path: &Path) -> Result<Self> {
        if !path.exists() {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("creating {}", dir.display()))?;
            }
            write_private(path, NEW_FILE)?;
        }
        let (mut text, fields) = Fields::read(path)?;
        let before = text.len();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        for (name, value) in [
            ("wifi_ssid", &fields.wifi_ssid),
            ("wifi_password", &fields.wifi_password),
        ] {
            if value.is_none() {
                text += &format!("{name}: \"\"\n");
            }
        }
        if fields.address.is_none() {
            text +=
                "# The board's address on your network; it prints it over USB.\naddress: \"\"\n";
        }
        if fields.token.is_none() {
            text += &format!("token: \"{}\"\n", new_token()?);
        }
        match (&fields.certificate, &fields.key) {
            (Some(_), Some(_)) => {}
            (None, None) => {
                let (certificate, key) = new_certificate()?;
                text += &format!("certificate: |\n{}", indented(&certificate));
                text += &format!("key: |\n{}", indented(&key));
            }
            _ => bail!(
                "{} has only one of certificate and key; remove it to get a new pair",
                path.display()
            ),
        }
        if text.len() > before {
            write_private(path, &text)?;
        }
        Self::load(path)
    }
}

/// 256 random bits as hex.
fn new_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("random token: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A self-signed P-256 certificate and its key, both PEM. govee-ctl compares the
/// whole certificate, so its dates and name don't matter.
fn new_certificate() -> Result<(String, String)> {
    let key = rcgen::KeyPair::generate().context("making the board's key")?;
    let mut params = rcgen::CertificateParams::new([CERTIFICATE_NAME.to_string()])?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, CERTIFICATE_NAME);
    params.not_after = rcgen::date_time_ymd(2099, 12, 31);
    let certificate = params
        .self_signed(&key)
        .context("making the board's certificate")?;
    Ok((certificate.pem(), key.serialize_pem()))
}

/// `pem` as the body of a YAML `|` block.
fn indented(pem: &str) -> String {
    pem.lines().map(|l| format!("  {l}\n")).collect()
}

/// Write a file only its owner can read, all at once.
fn write_private(path: &Path, text: &str) -> Result<()> {
    let new = path.with_extension("new");
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        // An older file keeps its own mode when reopened.
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&new, path)
    };
    write().with_context(|| format!("writing {}", path.display()))
}

/// What to give a new board, from the config and the credentials file.
pub fn setup_from(cfg: &Config, credentials: &Credentials) -> Result<Setup> {
    let board = cfg.board()?;
    let ble = cfg
        .ble
        .as_ref()
        .ok_or_else(|| anyhow!("no ble section in config"))?;
    let calendar = ble
        .calendar_file
        .as_ref()
        .ok_or_else(|| anyhow!("the board needs a calendar_file in the config's ble section"))?;
    let secrets = &credentials.secrets;
    for (name, value) in [
        ("wifi_ssid", &secrets.wifi_ssid),
        ("wifi_password", &secrets.wifi_password),
    ] {
        if value.is_empty() {
            bail!("{name} is empty in {}", board.credentials_file.display());
        }
    }
    let settings = Settings {
        latitude: cfg.latitude,
        longitude: cfg.longitude,
        nightly: board.nightly,
        on_offset_minutes: cfg.on_offset_minutes,
        off_offset_minutes: cfg.off_offset_minutes,
        brightness: cfg.brightness,
        fallback_minutes: board.fallback_minutes,
        reassert_minutes: board.reassert_minutes,
        controller: cfg.devices[0],
        port: cfg.port,
        ble_name: ble.name.clone(),
        scan_secs: ble.scan_secs,
        segments: ble.segments,
    };
    settings.check()?;
    Ok(Setup {
        secrets: secrets.clone(),
        settings,
        calendar: std::fs::read_to_string(calendar)
            .with_context(|| format!("reading {}", calendar.display()))?,
    })
}

/// The entry called `name` in the scene file at `path`, as written there, to
/// send to the board.
pub fn scene_entry(path: &Path, name: &str) -> Result<String> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    for entry in entries(&text)? {
        let scene: Scene = serde_yaml_ng::from_str(&entry)?;
        if scene.name.eq_ignore_ascii_case(name) {
            return Ok(entry);
        }
    }
    bail!("no scene {name:?} in {}", path.display())
}

/// Write `setup` to `dir` as input for ESP-IDF's `nvs_partition_gen.py`:
/// `setup.csv`, naming `setup.yaml`.
pub fn write_nvs_input(setup: &Setup, dir: &Path) -> Result<()> {
    let yaml = dir.join("setup.yaml");
    write_private(&yaml, &serde_yaml_ng::to_string(setup)?)?;
    write_private(
        &dir.join("setup.csv"),
        &format!(
            "key,type,encoding,value\nboard,namespace,,\nsetup,file,binary,{}\n",
            yaml.display()
        ),
    )
}

/// The most a reply may hold.
const MAX_REPLY: usize = 1024 * 1024;

/// Accepts one certificate, compared byte for byte, and nothing else.
#[derive(Debug)]
struct Pinned {
    certificate: CertificateDer<'static>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if *end_entity == self.certificate {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::CertificateError::ApplicationVerificationFailure.into())
        }
    }

    // That the other side holds the certificate's key is still checked in full.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// Talks to the board: HTTPS that trusts only the board's own certificate.
pub struct Client {
    /// Host and port.
    address: String,
    token: String,
    tls: Arc<ClientConfig>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client for the board these credentials belong to.
    pub fn new(credentials: &Credentials) -> Result<Self> {
        let address = credentials.address.trim();
        if address.is_empty() {
            bail!("the board's address is empty in the credentials file");
        }
        let certificate =
            CertificateDer::from_pem_slice(credentials.secrets.certificate.as_bytes())
                .map_err(|_| anyhow!("the certificate in the credentials file is not valid"))?;
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = ClientConfig::builder_with_provider(provider.clone() as Arc<CryptoProvider>)
            .with_safe_default_protocol_versions()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pinned {
                certificate,
                algorithms: provider.signature_verification_algorithms,
            }))
            .with_no_client_auth();
        Ok(Client {
            address: if address.contains(':') {
                address.to_string()
            } else {
                format!("{address}:443")
            },
            token: credentials.secrets.token.clone(),
            tls: Arc::new(tls),
        })
    }

    /// Send one request and return the JSON reply, or the board's reason for
    /// refusing it. Gives up after `timeout` in all.
    pub fn send(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        timeout: Duration,
    ) -> Result<serde_json::Value> {
        let (status, reply) = self
            .exchange(method, path, body, Instant::now() + timeout)
            .map_err(|e| match e.downcast_ref::<std::io::Error>() {
                Some(io) if matches!(io.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    anyhow!("no answer in {} s", timeout.as_secs())
                }
                _ => e,
            })
            .with_context(|| format!("asking the board at {}", self.address))?;
        let json = serde_json::from_slice::<serde_json::Value>(&reply);
        match status {
            200..=299 => json.context("the board's reply is not JSON"),
            401 => bail!("the board refused the token in the credentials file"),
            _ => match json.ok().as_ref().and_then(|j| j["error"].as_str()) {
                Some(reason) => bail!("{reason}"),
                None => bail!("the board answered with HTTP status {status}"),
            },
        }
    }

    /// The reply's status and body.
    fn exchange(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        deadline: Instant,
    ) -> Result<(u16, Vec<u8>)> {
        let left = || {
            deadline
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or(std::io::Error::from(ErrorKind::TimedOut))
        };
        let address = self
            .address
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| anyhow!("no such host"))?;
        let tcp = TcpStream::connect_timeout(&address, left()?)?;
        tcp.set_read_timeout(Some(left()?))?;
        tcp.set_write_timeout(Some(left()?))?;
        let name = ServerName::try_from(CERTIFICATE_NAME)?;
        let mut tls = StreamOwned::new(ClientConnection::new(self.tls.clone(), name)?, tcp);
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {CERTIFICATE_NAME}\r\nAuthorization: Bearer {}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            self.token,
            body.len()
        );
        tls.write_all(head.as_bytes())?;
        tls.write_all(body)?;
        tls.flush()?;

        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            if let Some((status, start, body)) = parse_head(&raw)?
                && let Some(body) = body.read(&raw[start..])?
            {
                return Ok((status, body));
            }
            if raw.len() > MAX_REPLY {
                bail!("the reply is too long");
            }
            tls.sock.set_read_timeout(Some(left()?))?;
            match tls.read(&mut buf)? {
                0 => bail!("the board closed the connection early"),
                n => raw.extend_from_slice(&buf[..n]),
            }
        }
    }
}

/// How a reply says where its body ends.
enum Body {
    Length(usize),
    Chunked,
}

impl Body {
    /// The body in `raw`, once all of it is there.
    fn read(&self, raw: &[u8]) -> Result<Option<Vec<u8>>> {
        match self {
            Body::Length(n) => Ok(raw.get(..*n).map(<[u8]>::to_vec)),
            Body::Chunked => unchunk(raw),
        }
    }
}

/// Join the chunks in `raw`, once the last one is there.
fn unchunk(mut raw: &[u8]) -> Result<Option<Vec<u8>>> {
    let bad = || anyhow!("the reply's chunks are not valid HTTP");
    let mut body = Vec::new();
    while let Some(end) = raw.windows(2).position(|w| w == b"\r\n") {
        let line = std::str::from_utf8(&raw[..end]).map_err(|_| bad())?;
        let size = line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size, 16).map_err(|_| bad())?;
        if size > MAX_REPLY {
            return Err(bad());
        }
        let rest = &raw[end + 2..];
        if rest.len() < size + 2 {
            return Ok(None);
        }
        if &rest[size..size + 2] != b"\r\n" {
            return Err(bad());
        }
        if size == 0 {
            return Ok(Some(body));
        }
        body.extend_from_slice(&rest[..size]);
        raw = &rest[size + 2..];
    }
    Ok(None)
}

/// Status, where the body starts and how it ends, once the head is complete.
fn parse_head(raw: &[u8]) -> Result<Option<(u16, usize, Body)>> {
    let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = std::str::from_utf8(&raw[..end]).context("the reply is not HTTP")?;
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|l| l.strip_prefix("HTTP/1.1 "))
        .and_then(|l| l.split(' ').next()?.parse().ok())
        .ok_or_else(|| anyhow!("the reply is not HTTP"))?;
    let body = lines
        .filter_map(|l| l.split_once(':'))
        .find_map(|(name, value)| {
            let value = value.trim();
            if name.eq_ignore_ascii_case("transfer-encoding") {
                value
                    .eq_ignore_ascii_case("chunked")
                    .then_some(Body::Chunked)
            } else if name.eq_ignore_ascii_case("content-length") {
                let length = value.parse().ok().filter(|n| *n <= MAX_REPLY)?;
                Some(Body::Length(length))
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow!("the reply has no usable length"))?;
    Ok(Some((status, end + 4, body)))
}
