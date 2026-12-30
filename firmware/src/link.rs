//! One Bluetooth conversation with the lights at a time: find them, connect,
//! run some steps, disconnect. The controller accepts only one connection, so
//! none is ever kept.

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::mpsc::{Receiver, channel};
use std::task::Poll;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use esp_idf_svc::hal::task::block_on;
use esp_idf_svc::sys::{self, esp};
use esp_idf_svc::timer::EspTaskTimerService;
use esp32_nimble::{BLEClient, BLEDevice, BLEError, BLEScan, uuid128};
use govee_core::ble::{Frame, PSK, Step, UPLOAD_GAP, checksum_ok, decrypt, encrypt, frame};

/// Limit for each step of setting the link up.
const LINK_TIMEOUT: Duration = Duration::from_secs(15);
const REPLY_TIMEOUT: Duration = Duration::from_secs(6);

/// Turn Bluetooth on at full power: 20 dBm. The lights hear the default 9 dBm
/// badly; at the edge of range it connected 5 times in 24, 20 dBm 13 times.
pub fn start() -> Result<()> {
    BLEDevice::take();
    for kind in [
        sys::esp_ble_power_type_t_ESP_BLE_PWR_TYPE_DEFAULT,
        sys::esp_ble_power_type_t_ESP_BLE_PWR_TYPE_SCAN,
    ] {
        // SAFETY: Bluetooth is on.
        esp!(unsafe { sys::esp_ble_tx_power_set(kind, sys::esp_power_level_t_ESP_PWR_LVL_P20) })
            .context("setting the Bluetooth power")?;
    }
    Ok(())
}

/// Run `steps` on the lights whose Bluetooth name contains `name`, looking for
/// them up to `scan`. Returns the replies the steps wait for and the signal in dBm.
pub fn exchange(name: &str, scan: Duration, steps: &[Step]) -> Result<(Vec<Frame>, i32)> {
    block_on(async {
        let device = BLEDevice::take();
        let limit = i32::try_from(scan.as_millis()).context("the scan time is too long")?;
        let found = BLEScan::new()
            .active_scan(true)
            .interval(100)
            .window(99)
            .start(device, limit, |device, data| {
                let seen = data
                    .name()?
                    .windows(name.len())
                    .any(|w| w == name.as_bytes());
                seen.then(|| device.addr())
            })
            .await
            .map_err(|e| failed("scanning", e))?
            .ok_or_else(|| anyhow!("the lights were not seen in {} s", scan.as_secs()))?;
        let mut client = device.new_client();
        bounded("connecting", client.connect(&found)).await?;
        let result = talk(&mut client, steps).await;
        // The replies count even if this fails; dropping the client ends the link too.
        if let Err(e) = client.disconnect() {
            log::warn!("disconnecting: {e:?}");
        }
        result
    })
}

fn failed(what: &str, e: BLEError) -> anyhow::Error {
    anyhow!("{what}: {e:?}")
}

/// `work`, or an error naming `what` if it takes longer than `LINK_TIMEOUT`.
async fn bounded<T>(what: &str, work: impl Future<Output = Result<T, BLEError>>) -> Result<T> {
    let mut timer = EspTaskTimerService::new()?.timer_async()?;
    let mut limit = pin!(timer.after(LINK_TIMEOUT));
    let mut work = pin!(work);
    poll_fn(|cx| {
        if let Poll::Ready(r) = work.as_mut().poll(cx) {
            return Poll::Ready(r.map_err(|e| failed(what, e)));
        }
        limit
            .as_mut()
            .poll(cx)
            .map(|_| Err(anyhow!("{what}: no answer in {} s", LINK_TIMEOUT.as_secs())))
    })
    .await
}

/// Handshake, then the steps.
async fn talk(client: &mut BLEClient, steps: &[Step]) -> Result<(Vec<Frame>, i32)> {
    let dbm = client.get_rssi().map_err(|e| failed("signal", e))?;
    let service = uuid128!("00010203-0405-0607-0809-0a0b0c0d1910");
    let service = bounded("finding the service", client.get_service(service)).await?;
    let (tx, replies) = channel::<Vec<u8>>();
    let notify = uuid128!("00010203-0405-0607-0809-0a0b0c0d2b10");
    let notify = bounded("finding replies", service.get_characteristic(notify)).await?;
    notify.on_notify(move |data| {
        if tx.send(data.to_vec()).is_err() {
            log::debug!("a reply came after the last step");
        }
    });
    bounded("subscribing", notify.subscribe_notify(false)).await?;
    let write = uuid128!("00010203-0405-0607-0809-0a0b0c0d2b11");
    let write = bounded("finding commands", service.get_characteristic(write)).await?;

    let mut run = async |step: &Step, key: &[u8; 16]| -> Result<Option<Frame>> {
        let sealed = encrypt(&step.frame, key);
        let sent = write.write_value(&sealed, false);
        bounded("sending", sent).await?;
        match &step.reply {
            Some(head) => wait_for(&replies, key, head).map(Some),
            None => {
                sleep(UPLOAD_GAP);
                Ok(None)
            }
        }
    };
    // e7 01 returns the session key, e7 02 confirms it.
    let hello = run(&Step::echoed(frame(&[0xe7, 0x01])), &PSK).await?;
    let hello = hello.context("no session key")?;
    let key = hello[2..18].try_into()?;
    run(&Step::echoed(frame(&[0xe7, 0x02])), &PSK).await?;
    let mut got = Vec::new();
    for step in steps {
        got.extend(run(step, &key).await?);
    }
    Ok((got, dbm.into()))
}

/// The reply starting with `head`, skipping anything else that arrives.
fn wait_for(replies: &Receiver<Vec<u8>>, key: &[u8; 16], head: &[u8]) -> Result<Frame> {
    let deadline = Instant::now() + REPLY_TIMEOUT;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let Ok(data) = replies.recv_timeout(left) else {
            break;
        };
        let Ok(data) = Frame::try_from(data.as_slice()) else {
            continue;
        };
        let plain = decrypt(&data, key);
        if plain.starts_with(head) && checksum_ok(&plain) {
            return Ok(plain);
        }
    }
    bail!("no reply to {head:02x?}")
}
