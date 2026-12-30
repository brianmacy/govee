//! What the board keeps through a power cut.

use anyhow::{Context, Result, anyhow};
use esp_idf_svc::nvs::{EspCustomNvs, EspCustomNvsPartition};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Partition (see `partitions.csv`) and namespace; USB setup writes to both.
const PARTITION: &str = "settings";
const NAMESPACE: &str = "board";

/// Key of the [`govee_core::board::Setup`] written over USB.
pub const SETUP: &str = "setup";
/// Keys of what the API changed: the settings, the calendar's text and the
/// pushed scenes. Each replaces what came with the setup or the firmware.
pub const SETTINGS: &str = "settings";
pub const CALENDAR: &str = "calendar";
pub const SCENES: &str = "scenes";
/// Key of what the night has done so far.
pub const NIGHT: &str = "night";
/// Key of the slot an update went to, until its trial is over.
pub const UPDATE: &str = "update";

pub struct Storage(EspCustomNvs);

impl Storage {
    pub fn open() -> Result<Self> {
        let partition = EspCustomNvsPartition::take(PARTITION)?;
        Ok(Storage(EspCustomNvs::new(partition, NAMESPACE, true)?))
    }

    /// The value under `key`, if any. Errors never quote it.
    pub fn load<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let Some(text) = self.load_text(key)? else {
            return Ok(None);
        };
        serde_yaml_ng::from_str(&text)
            .map(Some)
            .map_err(|_| anyhow!("the stored {key} is not valid"))
    }

    pub fn save<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.save_text(key, &serde_yaml_ng::to_string(value)?)
    }

    /// The text under `key`, as [`Self::save_text`] was given it.
    pub fn load_text(&self, key: &str) -> Result<Option<String>> {
        let Some(len) = self.0.blob_len(key)? else {
            return Ok(None);
        };
        let mut buf = vec![0; len];
        if self.0.get_blob(key, &mut buf)?.is_none() {
            return Ok(None);
        }
        String::from_utf8(buf)
            .map(Some)
            .map_err(|_| anyhow!("the stored {key} is not text"))
    }

    /// Long texts are kept as they are: wrapping them in YAML takes much memory.
    pub fn save_text(&self, key: &str, text: &str) -> Result<()> {
        self.0
            .set_blob(key, text.as_bytes())
            .with_context(|| format!("storing {key}"))
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        self.0
            .remove(key)
            .with_context(|| format!("removing {key}"))?;
        Ok(())
    }
}
