//! The ESP32 light board, seen from the Mac: its credentials file and its setup.

use std::fmt;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use govee_core::board::{Secrets, Settings, Setup};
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
