//! Govee's Bluetooth LE protocol (encrypted, as newer controllers require).
//!
//! Every frame is 20 bytes ending in an XOR checksum, encrypted with AES-128-ECB
//! on bytes 0..16 and RC4 (fresh keystream each frame) on bytes 16..20. A
//! two-step `e7` handshake under a fixed pre-shared key returns the session key
//! used for all later frames. Protocol facts come from the MIT-licensed
//! govee-ble-local project; `docs/ble.md` has the full description.
//!
//! [`Controller`] is the high-level API. Each call scans for the device,
//! connects, runs its frames and disconnects, because the controller accepts
//! only one Bluetooth connection (the Govee app's included).

use std::time::Duration;

use aes::Aes128;
use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use anyhow::{Context, Result, anyhow, bail};
use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::{Stream, StreamExt};
use tokio::sync::OnceCell;
use uuid::Uuid;

/// Every frame is this long.
pub const FRAME_LEN: usize = 20;
/// One plaintext or encrypted frame.
pub type Frame = [u8; FRAME_LEN];

/// Pre-shared key for the handshake, from the Govee Home app.
pub const PSK: [u8; 16] = *b"MakingLifeSmarte";
const WRITE_CHAR: Uuid = Uuid::from_u128(0x00010203_0405_0607_0809_0a0b0c0d2b11);
const NOTIFY_CHAR: Uuid = Uuid::from_u128(0x00010203_0405_0607_0809_0a0b0c0d2b10);
const REPLY_TIMEOUT: Duration = Duration::from_secs(6);
/// Limit for each link setup step (connect, service discovery, subscribe),
/// which otherwise wait forever on a weak or busy link.
const LINK_TIMEOUT: Duration = Duration::from_secs(15);

/// Wait between Bluetooth retries, so the controller can drop a half-open link.
const RETRY_PAUSE: Duration = Duration::from_secs(2);

/// Runs `op`, and again up to `retries` more times while it fails, pausing
/// `pause` between tries and logging each failure. Returns the last error.
pub async fn with_retries<T, Fut>(
    retries: u32,
    pause: Duration,
    mut op: impl FnMut() -> Fut,
) -> Result<T>
where
    Fut: Future<Output = Result<T>>,
{
    let mut tried = 0;
    loop {
        match op().await {
            Ok(v) => return Ok(v),
            Err(e) if tried < retries => {
                tried += 1;
                crate::log(&format!(
                    "Bluetooth try {tried} of {} failed: {e:#}",
                    retries + 1
                ));
                tokio::time::sleep(pause).await;
            }
            Err(e) if retries > 0 => return Err(e.context(format!("after {} tries", retries + 1))),
            Err(e) => return Err(e),
        }
    }
}

/// `fut`, or an error naming `what` if it takes longer than `LINK_TIMEOUT`.
async fn bounded<T>(what: &str, fut: impl Future<Output = btleplug::Result<T>>) -> Result<T> {
    tokio::time::timeout(LINK_TIMEOUT, fut)
        .await
        .map_err(|_| anyhow!("{what}: no answer in {}s", LINK_TIMEOUT.as_secs()))?
        .with_context(|| what.to_string())
}

/// Log a failed clean-up. It must not fail a command the lights already took,
/// or `with_retries` would send it again.
fn log_failure(cleanup: Result<()>) {
    if let Err(e) = cleanup {
        crate::log(&format!("Bluetooth clean-up failed: {e:#}"));
    }
}

/// Build a plaintext frame: `bytes`, zero fill, XOR checksum.
pub fn frame(bytes: &[u8]) -> Frame {
    let mut f = [0u8; FRAME_LEN];
    f[..bytes.len()].copy_from_slice(bytes);
    f[FRAME_LEN - 1] = f[..FRAME_LEN - 1].iter().fold(0, |a, b| a ^ b);
    f
}

/// Whether a decrypted frame's last byte is the XOR of the others.
pub fn checksum_ok(f: &Frame) -> bool {
    f[..FRAME_LEN - 1].iter().fold(0, |a, b| a ^ b) == f[FRAME_LEN - 1]
}

fn rc4(key: &[u8; 16], data: &mut [u8]) {
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    for b in data {
        i = i.wrapping_add(1);
        j = j.wrapping_add(s[i as usize]);
        s.swap(i as usize, j as usize);
        *b ^= s[s[i as usize].wrapping_add(s[j as usize]) as usize];
    }
}

/// Encrypt a frame: AES-128-ECB on bytes 0..16, RC4 on bytes 16..20.
pub fn encrypt(f: &Frame, key: &[u8; 16]) -> Frame {
    let mut out = *f;
    let mut block = Array::from(<[u8; 16]>::try_from(&f[..16]).expect("16 bytes"));
    Aes128::new(&Array::from(*key)).encrypt_block(&mut block);
    out[..16].copy_from_slice(&block);
    rc4(key, &mut out[16..]);
    out
}

/// Decrypt a frame (the inverse of [`encrypt`]).
pub fn decrypt(f: &Frame, key: &[u8; 16]) -> Frame {
    let mut out = *f;
    let mut block = Array::from(<[u8; 16]>::try_from(&f[..16]).expect("16 bytes"));
    Aes128::new(&Array::from(*key)).decrypt_block(&mut block);
    out[..16].copy_from_slice(&block);
    rc4(key, &mut out[16..]);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// One colour segment (4 bulbs on the H705E).
pub struct Segment {
    /// Segment brightness, 0-100.
    pub brightness: u8,
    /// Colour.
    pub rgb: [u8; 3],
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// What [`Controller::state`] reads.
pub struct LightState {
    /// Power.
    pub on: bool,
    /// Brightness, 1-100.
    pub brightness: u8,
    /// Mode byte from the `aa 05` reply (e.g. 0x04 = scene).
    pub mode: u8,
    /// Mode parameter: for scene mode, the scene code.
    pub mode_param: u16,
    /// Stored per-segment colours (shown when not running a scene).
    pub segments: Vec<Segment>,
    /// Bulb count the controller is configured for (`aa 40`): the Govee
    /// app's Number of Segments x 4.
    pub bulbs: u16,
    /// Section count it is configured for (`aa 40`).
    pub sections: u8,
}

impl std::fmt::Display for LightState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mode = match self.mode {
            0x04 => format!("scene {}", self.mode_param),
            0x15 => "segment colours".to_string(),
            m => format!("mode 0x{m:02x}"),
        };
        write!(
            f,
            "{} brightness {}% {mode}; {} bulbs in {} sections; segments",
            if self.on { "on" } else { "off" },
            self.brightness,
            self.bulbs,
            self.sections
        )?;
        // Collapse runs of identical segments: "0-8 #ffff00@100".
        let mut i = 0;
        while i < self.segments.len() {
            let s = self.segments[i];
            let mut j = i;
            while j + 1 < self.segments.len() && self.segments[j + 1] == s {
                j += 1;
            }
            let [r, g, b] = s.rgb;
            let range = if i == j {
                format!("{i}")
            } else {
                format!("{i}-{j}")
            };
            write!(f, " {range} #{r:02x}{g:02x}{b:02x}@{}", s.brightness)?;
            i = j + 1;
        }
        Ok(())
    }
}

/// Parse the decrypted replies to `aa 01`, `aa 04` and `aa 05`.
pub fn parse_state(power: &Frame, bright: &Frame, mode: &Frame) -> LightState {
    LightState {
        on: power[2] == 1,
        brightness: bright[2],
        mode: mode[2],
        mode_param: u16::from_le_bytes([mode[3], mode[4]]),
        segments: Vec::new(),
        bulbs: 0,
        sections: 0,
    }
}

/// Parse the `aa 40` reply: configured bulb count (big-endian) and section count.
pub fn parse_bulb_count(f: &Frame) -> (u16, u8) {
    (u16::from_be_bytes([f[2], f[3]]), f[4])
}

/// Bulbs per colour segment on the H705E.
pub const BULBS_PER_SEGMENT: usize = 4;

/// Segment pages hold four `[brightness, r, g, b]` records each, page 1 first.
pub const SEGMENTS_PER_PAGE: usize = 4;

/// Parse `aa a5 <page>` replies into the first `count` segments.
pub fn parse_segments(pages: &[Frame], count: usize) -> Vec<Segment> {
    pages
        .iter()
        .flat_map(|p| p[3..3 + 4 * SEGMENTS_PER_PAGE].chunks(4))
        .take(count)
        .map(|c| Segment {
            brightness: c[0],
            rgb: [c[1], c[2], c[3]],
        })
        .collect()
}

/// The queries [`Controller::state`] sends: power, brightness, mode, bulb
/// count, then one `aa a5` page per 4 segments.
pub fn state_queries(segments: usize) -> Vec<Frame> {
    let mut q = vec![
        frame(&[0xaa, 0x01]),
        frame(&[0xaa, 0x04]),
        frame(&[0xaa, 0x05, 0x01]),
        frame(&[0xaa, 0x40]),
    ];
    let pages = segments.div_ceil(SEGMENTS_PER_PAGE);
    q.extend((1..=pages).map(|p| frame(&[0xaa, 0xa5, p as u8])));
    q
}

/// Frame turning the lights on or off: `33 01 <0|1>`.
pub fn power_frame(on: bool) -> Frame {
    frame(&[0x33, 0x01, on.into()])
}

/// Frame setting brightness: `33 04 <1-100>`.
pub fn brightness_frame(percent: u8) -> Result<Frame> {
    if !(1..=100).contains(&percent) {
        bail!("brightness must be 1-100, got {percent}");
    }
    Ok(frame(&[0x33, 0x04, percent]))
}

/// Frame setting the colour of the segments whose bits are set in `mask`
/// (bit 0 = segment 0). RGBIC "0x15" colour scheme.
pub fn segment_color_frame(mask: u64, rgb: [u8; 3]) -> Frame {
    let mut b = vec![
        0x33, 0x05, 0x15, 0x01, rgb[0], rgb[1], rgb[2], 0, 0, 0, 0, 0,
    ];
    b.extend_from_slice(&mask.to_le_bytes()[..FRAME_LEN - 1 - 12]);
    frame(&b)
}

/// Frame activating built-in scene `code`.
pub fn scene_frame(code: u16) -> Frame {
    let [lo, hi] = code.to_le_bytes();
    frame(&[0x33, 0x05, 0x04, lo, hi])
}

/// Bytes of upload data carried per `a3` frame, and in the first frame after its header.
const A3_PIECE: usize = 17;
const A3_HEADER: usize = 3;
/// Gap between upload frames (the Govee app's compose interval).
const UPLOAD_GAP: Duration = Duration::from_millis(120);

/// Frames uploading a scene's effect data: the stream `[01, frame count, comm, data..]`
/// cut into 17-byte chunks, `a3 <seq>` each, the last with seq `ff`.
/// `comm` is the scene type (1 = RGB, 2 = RGBIC).
pub fn scene_upload_frames(data: &[u8], comm: u8) -> Result<Vec<Frame>> {
    let count = (A3_HEADER + data.len()).div_ceil(A3_PIECE).max(2);
    if count > 0xff {
        bail!("scene data too large ({} bytes)", data.len());
    }
    let mut stream = vec![0x01, count as u8, comm];
    stream.extend_from_slice(data);
    stream.resize(count * A3_PIECE, 0);
    Ok(stream
        .chunks(A3_PIECE)
        .enumerate()
        .map(|(i, chunk)| {
            let seq = if i == count - 1 { 0xff } else { i as u8 };
            let mut b = vec![0xa3, seq];
            b.extend_from_slice(chunk);
            frame(&b)
        })
        .collect())
}

/// One frame to send and, if `reply` is set, the header of the reply to wait for.
pub struct Step {
    /// Plaintext frame (encrypted when sent).
    pub frame: Frame,
    /// Header the reply starts with; `None` = send and don't wait.
    pub reply: Option<Vec<u8>>,
}

impl Step {
    /// A frame the device answers with a frame starting with the same header.
    pub fn echoed(frame: Frame) -> Self {
        // Segment page replies share `aa a5`; match the page byte too.
        let n = if frame[..2] == [0xaa, 0xa5] { 3 } else { 2 };
        Step {
            reply: Some(frame[..n].to_vec()),
            frame,
        }
    }
}

/// A Govee controller, found by (part of) its Bluetooth name.
#[derive(Debug, Clone)]
pub struct Controller {
    name: String,
    scan_timeout: Duration,
    retries: u32,
    /// Opened on first use and kept: btleplug never ends an adapter's thread,
    /// so a new one per command would pile up in a long-running program.
    adapter: OnceCell<Adapter>,
}

impl Controller {
    /// The controller whose advertised name contains `name`
    /// (e.g. "Govee_H705E_1A2B"), scanning up to `scan_timeout` to find it.
    pub fn new(name: &str, scan_timeout: Duration) -> Self {
        Controller {
            name: name.to_string(),
            scan_timeout,
            retries: 0,
            adapter: OnceCell::new(),
        }
    }

    /// Read power, brightness, mode, configured bulb count and the first
    /// `segments` segment colours.
    pub async fn state(&self, segments: usize) -> Result<LightState> {
        let steps: Vec<Step> = state_queries(segments)
            .into_iter()
            .map(Step::echoed)
            .collect();
        let r = self.exchange(&steps).await?;
        let mut state = parse_state(&r[0], &r[1], &r[2]);
        (state.bulbs, state.sections) = parse_bulb_count(&r[3]);
        state.segments = parse_segments(&r[4..], segments);
        Ok(state)
    }

    /// Turn the lights on or off.
    pub async fn set_power(&self, on: bool) -> Result<()> {
        self.exchange(&[Step::echoed(power_frame(on))]).await?;
        Ok(())
    }

    /// Set brightness, 1-100.
    pub async fn set_brightness(&self, percent: u8) -> Result<()> {
        self.exchange(&[Step::echoed(brightness_frame(percent)?)])
            .await?;
        Ok(())
    }

    /// Set the colour of the segments whose bits are set in `mask` (bit 0 = segment 0).
    pub async fn set_segment_color(&self, mask: u64, rgb: [u8; 3]) -> Result<()> {
        self.exchange(&[Step::echoed(segment_color_frame(mask, rgb))])
            .await?;
        Ok(())
    }

    /// Upload effect data (if given, with its scene type as `comm`) and
    /// activate scene `code`.
    pub async fn play_scene(&self, code: u16, upload: Option<(&[u8], u8)>) -> Result<()> {
        let mut steps = Vec::new();
        if let Some((data, comm)) = upload {
            let frames = scene_upload_frames(data, comm)?;
            let last = frames.len() - 1;
            for (i, f) in frames.into_iter().enumerate() {
                // The device acks the whole upload once, as `a3 <comm> <status>`.
                let reply = (i == last).then(|| vec![0xa3, comm]);
                steps.push(Step { frame: f, reply });
            }
        }
        steps.push(Step::echoed(scene_frame(code)));
        let replies = self.exchange(&steps).await?;
        if upload.is_some() && replies[0][2] != 0 {
            bail!("device rejected scene upload (status {})", replies[0][2]);
        }
        Ok(())
    }

    /// Upload and play an RGBIC effect under [`effect::CUSTOM_CODE`](crate::effect::CUSTOM_CODE).
    pub async fn play_effect(&self, effect: &crate::effect::Effect) -> Result<()> {
        let data = effect.encode()?;
        self.play_scene(crate::effect::CUSTOM_CODE, Some((&data, 2)))
            .await
    }

    /// Connect, handshake, send `steps` and return the replies they wait for.
    /// For commands this API doesn't wrap.
    pub async fn exchange(&self, steps: &[Step]) -> Result<Vec<Frame>> {
        with_retries(self.retries, RETRY_PAUSE, || self.exchange_once(steps)).await
    }

    async fn exchange_once(&self, steps: &[Step]) -> Result<Vec<Frame>> {
        let central = self.adapter().await?;
        let result = match find(central, &self.name, self.scan_timeout).await {
            Ok(p) => connect_and_run(&p, steps).await,
            Err(e) => Err(e),
        };
        // Cancels a connect that timed out. macOS keeps trying it otherwise, and
        // enough of them use up the connections it allows one program.
        log_failure(bounded("releasing connections", central.clear_peripherals()).await);
        result
    }

    async fn adapter(&self) -> Result<&Adapter> {
        // On macOS this waits for Bluetooth to be on and allowed, with no limit.
        let open = self.adapter.get_or_try_init(|| async {
            Manager::new()
                .await?
                .adapters()
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| anyhow!("no Bluetooth adapter"))
        });
        tokio::time::timeout(self.scan_timeout, open)
            .await
            .map_err(|_| {
                anyhow!(
                    "Bluetooth not ready after {}s: is it on, and is govee-ctl allowed to use it?",
                    self.scan_timeout.as_secs()
                )
            })?
    }

    /// Try each exchange up to `retries` more times (scan, connect and all)
    /// when it fails, e.g. at the edge of Bluetooth range.
    pub fn with_retries(mut self, retries: u32) -> Self {
        self.retries = retries;
        self
    }
}

/// Connect, handshake, run the steps and return the replies they waited for.
async fn connect_and_run(p: &Peripheral, steps: &[Step]) -> Result<Vec<Frame>> {
    bounded("connecting", p.connect()).await?;
    let result = session(p, steps).await;
    // Free the device's single BLE slot for the Govee app either way.
    log_failure(bounded("disconnecting", p.disconnect()).await);
    result
}

/// Scan until a device whose name contains `name` shows up.
async fn find(central: &Adapter, name: &str, timeout: Duration) -> Result<Peripheral> {
    central.start_scan(ScanFilter::default()).await?;
    let deadline = tokio::time::Instant::now() + timeout;
    // The device advertises only every few seconds, so poll until it shows up.
    let found = loop {
        let mut hit = None;
        for p in central.peripherals().await? {
            if let Some(props) = p.properties().await?
                && props
                    .local_name
                    .as_deref()
                    .is_some_and(|n| n.contains(name))
            {
                hit = Some(p);
                break;
            }
        }
        if hit.is_some() || tokio::time::Instant::now() >= deadline {
            break hit;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    central.stop_scan().await?;
    found.ok_or_else(|| anyhow!("{name} not seen in {}s", timeout.as_secs()))
}

async fn session(p: &Peripheral, steps: &[Step]) -> Result<Vec<Frame>> {
    bounded("discovering services", p.discover_services()).await?;
    let chars = p.characteristics();
    let write = chars
        .iter()
        .find(|c| c.uuid == WRITE_CHAR)
        .ok_or_else(|| anyhow!("no Govee write characteristic"))?;
    let notify = chars
        .iter()
        .find(|c| c.uuid == NOTIFY_CHAR)
        .ok_or_else(|| anyhow!("no Govee notify characteristic"))?;
    bounded("subscribing", p.subscribe(notify)).await?;
    let mut rx = p.notifications().await?;

    // Handshake: e7 01 returns the session key, e7 02 confirms it.
    let send = |f: Frame, key: [u8; 16]| async move {
        p.write(write, &encrypt(&f, &key), WriteType::WithoutResponse)
            .await
    };
    send(frame(&[0xe7, 0x01]), PSK).await?;
    let reply = recv(&mut rx, &PSK, &[0xe7, 0x01]).await?;
    let session: [u8; 16] = reply[2..18].try_into()?;
    send(frame(&[0xe7, 0x02]), PSK).await?;
    recv(&mut rx, &PSK, &[0xe7, 0x02]).await?;

    let mut replies = Vec::new();
    for step in steps {
        send(step.frame, session).await?;
        match &step.reply {
            Some(head) => replies.push(recv(&mut rx, &session, head).await?),
            None => tokio::time::sleep(UPLOAD_GAP).await,
        }
    }
    Ok(replies)
}

/// Wait for a reply whose decrypted header is `head`, skipping other notifications
/// (late handshake copies, unsolicited pushes).
async fn recv<S>(rx: &mut S, key: &[u8; 16], head: &[u8]) -> Result<Frame>
where
    S: Stream<Item = btleplug::api::ValueNotification> + Unpin,
{
    let wait = async {
        while let Some(n) = rx.next().await {
            let Ok(f) = Frame::try_from(n.value.as_slice()) else {
                continue;
            };
            let plain = decrypt(&f, key);
            if plain.starts_with(head) && checksum_ok(&plain) {
                return Ok(plain);
            }
        }
        bail!("notification stream ended")
    };
    tokio::time::timeout(REPLY_TIMEOUT, wait)
        .await
        .map_err(|_| anyhow!("no reply to {head:02x?}"))?
}
