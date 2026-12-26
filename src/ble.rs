//! Govee's Bluetooth LE protocol over this computer's Bluetooth. The frames and
//! their encryption are in [`govee_core::ble`], re-exported here.
//!
//! [`Controller`] is the high-level API. Each call scans for the device,
//! connects, runs its frames and disconnects, because the controller accepts
//! only one Bluetooth connection (the Govee app's included).

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::{Stream, StreamExt};
pub use govee_core::ble::*;
use tokio::sync::OnceCell;
use uuid::Uuid;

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
        let replies = self.exchange(&state_steps(segments)).await?;
        Ok(state_from(&replies, segments))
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
        let replies = self.exchange(&play_steps(code, upload)?).await?;
        check_play(upload.is_some(), &replies)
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
