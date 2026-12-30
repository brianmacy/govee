//! The home network: joins it, and joins it again whenever it is lost.

use anyhow::{Result, anyhow};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::handle::RawHandle;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use esp_idf_svc::sys::{self, EspError, esp};
use esp_idf_svc::wifi::{BlockingWifi, ClientConfiguration, Configuration, EspWifi};
use govee_core::board::Secrets;

use crate::board::Board;

/// What the router lists the board as.
const HOST_NAME: &std::ffi::CStr = c"govee-board";

pub struct Wifi {
    wifi: BlockingWifi<EspWifi<'static>>,
    /// Whether it was up at the last look.
    up: bool,
}

impl Wifi {
    /// Get ready to join; [`Wifi::keep_up`] does it.
    pub fn start(modem: Modem<'static>, secrets: &Secrets) -> Result<Self> {
        // The driver's own messages name the network.
        // SAFETY: the tag is a constant.
        unsafe { sys::esp_log_level_set(c"wifi".as_ptr(), sys::esp_log_level_t_ESP_LOG_WARN) };
        let events = EspSystemEventLoop::take()?;
        let nvs = EspDefaultNvsPartition::take()?;
        let mut wifi = BlockingWifi::wrap(EspWifi::new(modem, events.clone(), Some(nvs))?, events)?;
        wifi.set_configuration(&Configuration::Client(ClientConfiguration {
            ssid: secrets
                .wifi_ssid
                .as_str()
                .try_into()
                .map_err(|_| anyhow!("the Wi-Fi name is too long"))?,
            password: secrets
                .wifi_password
                .as_str()
                .try_into()
                .map_err(|_| anyhow!("the Wi-Fi password is too long"))?,
            ..Default::default()
        }))?;
        let netif = wifi.wifi().sta_netif().handle();
        // SAFETY: the interface lives as long as `wifi`; the name is copied.
        esp!(unsafe { sys::esp_netif_set_hostname(netif, HOST_NAME.as_ptr()) })?;
        wifi.start()?;
        Ok(Wifi { wifi, up: false })
    }

    /// Join if the network is gone. A failure is only noted: the next call tries again.
    pub fn keep_up(&mut self, board: &Board) -> Result<()> {
        if self.wifi.is_up()? {
            return Ok(());
        }
        if self.up {
            board.failed("Wi-Fi lost");
            self.up = false;
        }
        match self.join() {
            Ok(()) => {
                self.up = true;
                let ip = self.wifi.wifi().sta_netif().get_ip_info()?.ip;
                board.event(format!("on Wi-Fi at {ip}"));
            }
            Err(e) => log::warn!("joining Wi-Fi: {e}"),
        }
        Ok(())
    }

    fn join(&mut self) -> Result<(), EspError> {
        if self.wifi.is_connected()? {
            // On the network but without an address.
            self.wifi.disconnect()?;
        }
        self.wifi.connect()?;
        self.wifi.wait_netif_up()
    }
}

/// The signal, while on a network.
pub fn dbm() -> Option<i32> {
    let mut ap = sys::wifi_ap_record_t::default();
    // SAFETY: fills in the record it is given.
    esp!(unsafe { sys::esp_wifi_sta_get_ap_info(&mut ap) })
        .ok()
        .map(|()| ap.rssi.into())
}
