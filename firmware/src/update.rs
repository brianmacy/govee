//! New firmware over Wi-Fi. It goes to the spare slot and starts on trial: the
//! bootloader returns to the old version at the next restart, whatever its
//! cause, unless the new one has proven itself by then.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::{Builder, sleep};
use std::time::{Duration, Instant};

use anyhow::Result;
use esp_idf_svc::hal::reset::{ResetReason, restart};
use esp_idf_svc::http::server::{EspHttpConnection, Request};
use esp_idf_svc::ota::{EspOta, SlotState};
use esp_idf_svc::sys;
use govee_core::api::Refusal;

use crate::board::Board;
use crate::storage::UPDATE;

/// How long a new version has to prove itself.
const TRIAL: Duration = Duration::from_secs(10 * 60);
/// How long a transfer may pause.
const PATIENCE: Duration = Duration::from_secs(30);
/// Lets the reply reach the Mac before a restart.
const REPLY_TIME: Duration = Duration::from_secs(1);

/// What a version on trial has to show.
#[derive(Clone, Copy)]
pub enum Proof {
    /// It answered a request with the right token, so it can be updated again.
    Reached = 1,
    /// It read the lights over Bluetooth.
    Lights = 2,
}

/// At the start: note how an update went, and put a new version on trial.
pub fn begin(board: &Arc<Board>) -> Result<()> {
    board.event(format!(
        "started {} in {} ({:?})",
        env!("FIRMWARE_VERSION"),
        board.slot,
        ResetReason::get()
    ));
    let tried = board.storage().load::<String>(UPDATE)?;
    if let Some(slot) = tried.filter(|slot| *slot != board.slot) {
        board.failed(format!("the update in {slot} did not pass its trial"));
        board.storage().remove(UPDATE)?;
    }
    if EspOta::new()?.get_running_slot()?.state != SlotState::Unverified {
        return Ok(());
    }
    let all = Proof::Reached as u8 | Proof::Lights as u8;
    board.unproven.store(all, Ordering::SeqCst);
    board.event("on trial");
    let board = board.clone();
    Builder::new().spawn(move || {
        sleep(TRIAL);
        if board.on_trial() {
            log::error!("the trial ran out; restarting into the old version");
            restart();
        }
    })?;
    Ok(())
}

/// Note that this version showed `proof`, and keep it once it has shown both.
/// Does nothing when it is not on trial.
pub fn proven(board: &Board, proof: Proof) {
    let before = board.unproven.fetch_and(!(proof as u8), Ordering::SeqCst);
    if before != proof as u8 {
        return;
    }
    let keep = || -> Result<()> {
        EspOta::new()?.mark_running_slot_valid()?;
        board.storage().remove(UPDATE)
    };
    match keep() {
        Ok(()) => board.event("passed its trial"),
        Err(e) => board.failed(format!("ending the trial: {e:#}")),
    }
}

/// Store the image in `request` in the spare slot and select it for the next
/// start. Returns the slot. On any failure the running version stays selected.
pub fn receive(
    board: &Board,
    request: &mut Request<&mut EspHttpConnection>,
) -> Result<String, Refusal> {
    if board.on_trial() {
        return Err(Refusal::new(409, "this version is still on trial"));
    }
    let size: usize = request
        .header("Content-Length")
        .and_then(|l| l.parse().ok())
        .ok_or_else(|| Refusal::new(411, "the request doesn't say how long it is"))?;
    // SAFETY: returns a pointer to the partition table, or null.
    let slot = unsafe { sys::esp_ota_get_next_update_partition(std::ptr::null()).as_ref() }
        .ok_or_else(|| Refusal::new(500, "there is no spare slot"))?;
    if size > slot.size as usize {
        let most = slot.size;
        return Err(Refusal::new(
            413,
            format!("{size} bytes don't fit the slot's {most}"),
        ));
    }
    let failed = |what: &str, e: sys::EspError| Refusal::new(500, format!("{what}: {e}"));
    let mut ota = EspOta::new().map_err(|e| failed("starting", e))?;
    let label = ota
        .get_update_slot()
        .map_err(|e| failed("finding the spare slot", e))?
        .label
        .to_string();
    let mut update = ota
        .initiate_update_with_known_size(size)
        .map_err(|e| failed("clearing the slot", e))?;
    let mut buf = [0u8; 1024];
    let mut got = 0;
    let mut last = Instant::now();
    while got < size {
        // Leaving early drops `update`, which gives the slot up.
        let n = match request.read(&mut buf) {
            Ok(n) if n > 0 => n,
            // One read waits 5 s, and Bluetooth can hold the radio longer.
            Err(e) if e.0.code() == sys::MBEDTLS_ERR_SSL_WANT_READ && last.elapsed() < PATIENCE => {
                continue;
            }
            _ => {
                let reason = format!("it stopped after {got} of {size} bytes");
                return Err(Refusal::new(400, reason));
            }
        };
        update.write(&buf[..n]).map_err(not_firmware)?;
        got += n;
        last = Instant::now();
    }
    let update = update.finish().map_err(not_firmware)?;
    board
        .storage()
        .save(UPDATE, &label)
        .map_err(|e| Refusal::new(500, format!("{e:#}")))?;
    update
        .activate()
        .map_err(|e| failed("selecting the new version", e))?;
    board.event(format!("got {size} bytes of new firmware in {label}"));
    Ok(label)
}

/// ESP-IDF checks the start of an image, then its chip, layout and checksum.
fn not_firmware(e: sys::EspError) -> Refusal {
    if e.code() == sys::ESP_ERR_OTA_VALIDATE_FAILED {
        Refusal::new(400, "that is not firmware for this board")
    } else {
        Refusal::new(500, format!("writing the slot: {e}"))
    }
}

pub fn restart_soon() -> Result<()> {
    Builder::new().spawn(|| {
        sleep(REPLY_TIME);
        restart();
    })?;
    Ok(())
}
