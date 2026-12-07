//! Govee LAN API: JSON over UDP (enable "LAN Control" in the Govee app).
//!
//! Commands go to the device's port 4003 and need no reply, so they work
//! behind a firewall that blocks incoming traffic. Discovery and status replies
//! come back to port 4002 on this host, which "block all incoming connections"
//! on macOS drops. See `docs/lan.md`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

/// Multicast group that devices listen on for `scan`.
pub const MULTICAST: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
/// Port devices listen on for `scan`.
pub const SCAN_PORT: u16 = 4001;
/// Port on this host that devices send replies to.
pub const REPLY_PORT: u16 = 4002;
/// Port devices listen on for commands.
pub const COMMAND_PORT: u16 = 4003;

#[derive(Serialize, Deserialize)]
struct Envelope<T> {
    msg: Message<T>,
}

#[derive(Serialize, Deserialize)]
struct Message<T> {
    cmd: String,
    data: T,
}

/// The JSON for command `cmd` with payload `data`: `{"msg":{"cmd":..,"data":..}}`.
pub fn message<T: Serialize>(cmd: &str, data: T) -> Result<String> {
    Ok(serde_json::to_string(&Envelope {
        msg: Message {
            cmd: cmd.to_string(),
            data,
        },
    })?)
}

/// Send command `cmd` with payload `data` to `addr` (fire and forget).
pub fn send<T: Serialize>(sock: &UdpSocket, addr: SocketAddr, cmd: &str, data: T) -> Result<()> {
    sock.send_to(message(cmd, data)?.as_bytes(), addr)
        .with_context(|| format!("sending {cmd} to {}", addr.ip()))?;
    Ok(())
}

#[derive(Serialize)]
struct Value {
    value: u8,
}

/// An RGB colour as the LAN API writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    /// Red, 0-255.
    pub r: u8,
    /// Green, 0-255.
    pub g: u8,
    /// Blue, 0-255.
    pub b: u8,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ColorWc {
    color: Rgb,
    color_tem_in_kelvin: u16,
}

/// Turn the device on or off.
pub fn turn(sock: &UdpSocket, addr: SocketAddr, on: bool) -> Result<()> {
    send(sock, addr, "turn", Value { value: on.into() })
}

/// Set brightness, 1-100 percent.
pub fn brightness(sock: &UdpSocket, addr: SocketAddr, percent: u8) -> Result<()> {
    if !(1..=100).contains(&percent) {
        return Err(anyhow!("brightness must be 1-100, got {percent}"));
    }
    send(sock, addr, "brightness", Value { value: percent })
}

/// Set the whole device to one colour (`colorwc` with colour temperature 0).
pub fn color(sock: &UdpSocket, addr: SocketAddr, rgb: Rgb) -> Result<()> {
    let data = ColorWc {
        color: rgb,
        color_tem_in_kelvin: 0,
    };
    send(sock, addr, "colorwc", data)
}

/// Set white at a colour temperature in kelvin (typically 2000-9000).
pub fn color_temp(sock: &UdpSocket, addr: SocketAddr, kelvin: u16) -> Result<()> {
    let data = ColorWc {
        color: Rgb { r: 0, g: 0, b: 0 },
        color_tem_in_kelvin: kelvin,
    };
    send(sock, addr, "colorwc", data)
}

/// A device that answered `scan`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// The device's LAN address.
    pub ip: IpAddr,
    /// Device id (its MAC with two extra bytes, colon-separated).
    pub device: String,
    /// Model, e.g. "H705E".
    pub sku: String,
    /// Bluetooth hardware version.
    #[serde(default)]
    pub ble_version_hard: String,
    /// Bluetooth firmware version.
    #[serde(default)]
    pub ble_version_soft: String,
    /// Wi-Fi hardware version.
    #[serde(default)]
    pub wifi_version_hard: String,
    /// Wi-Fi firmware version.
    #[serde(default)]
    pub wifi_version_soft: String,
}

/// A device's `devStatus` reply.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// 1 = on, 0 = off.
    pub on_off: u8,
    /// Brightness, 1-100.
    pub brightness: u8,
    /// Current colour (zero while showing white or a scene).
    pub color: Rgb,
    /// Colour temperature in kelvin, or 0 while showing a colour.
    pub color_tem_in_kelvin: u16,
}

/// A reply a device sends to port 4002.
#[derive(Debug, Clone)]
pub enum Reply {
    /// Answer to `scan`.
    Scan(Device),
    /// Answer to `devStatus`.
    Status(Status),
}

/// Parse a reply datagram; `None` for commands this module doesn't know.
pub fn parse_reply(bytes: &[u8]) -> Result<Option<Reply>> {
    let env: Envelope<serde_json::Value> =
        serde_json::from_slice(bytes).context("parsing LAN reply")?;
    Ok(match env.msg.cmd.as_str() {
        "scan" => Some(Reply::Scan(serde_json::from_value(env.msg.data)?)),
        "devStatus" => Some(Reply::Status(serde_json::from_value(env.msg.data)?)),
        _ => None,
    })
}

#[derive(Serialize)]
struct ScanRequest {
    account_topic: &'static str,
}

/// Find devices: multicast `scan` and collect replies on [`REPLY_PORT`] for `wait`.
pub fn scan(wait: Duration) -> Result<Vec<Device>> {
    let rx = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, REPLY_PORT))
        .with_context(|| format!("binding reply port {REPLY_PORT}"))?;
    let tx = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    tx.set_multicast_ttl_v4(2)?;
    let request = ScanRequest {
        account_topic: "reserve",
    };
    send(&tx, (MULTICAST, SCAN_PORT).into(), "scan", request)?;
    let mut found: Vec<Device> = Vec::new();
    collect(&rx, wait, |reply, _| {
        if let Reply::Scan(d) = reply
            && !found.iter().any(|f| f.ip == d.ip)
        {
            found.push(d);
        }
        false
    })?;
    Ok(found)
}

/// Ask the device at `ip` for its status; the reply arrives on [`REPLY_PORT`].
pub fn status(ip: IpAddr, wait: Duration) -> Result<Status> {
    let rx = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, REPLY_PORT))
        .with_context(|| format!("binding reply port {REPLY_PORT}"))?;
    status_via(&rx, (ip, COMMAND_PORT).into(), wait)
}

/// [`status`] with the reply socket and device address given (for other ports).
pub fn status_via(rx: &UdpSocket, device: SocketAddr, wait: Duration) -> Result<Status> {
    send(rx, device, "devStatus", serde_json::json!({}))?;
    let mut status = None;
    collect(rx, wait, |reply, from| {
        if let Reply::Status(s) = reply
            && from.ip() == device.ip()
        {
            status = Some(s);
            return true;
        }
        false
    })?;
    status.ok_or_else(|| {
        anyhow!(
            "no status reply from {} in {}s (is incoming UDP to port {} blocked?)",
            device.ip(),
            wait.as_secs(),
            rx.local_addr().map_or(REPLY_PORT, |a| a.port())
        )
    })
}

/// Feed replies to `f` until it returns true or `wait` passes.
fn collect(
    rx: &UdpSocket,
    wait: Duration,
    mut f: impl FnMut(Reply, SocketAddr) -> bool,
) -> Result<()> {
    let end = Instant::now() + wait;
    let mut buf = [0u8; 2048];
    while let Some(left) = end
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
    {
        rx.set_read_timeout(Some(left))?;
        let (n, from) = match rx.recv_from(&mut buf) {
            Ok(r) => r,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                break;
            }
            Err(e) => return Err(e).context("receiving LAN reply"),
        };
        // Skip datagrams that aren't Govee replies.
        if let Ok(Some(reply)) = parse_reply(&buf[..n])
            && f(reply, from)
        {
            break;
        }
    }
    Ok(())
}
