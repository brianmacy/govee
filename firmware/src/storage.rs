//! What the board keeps through a power cut.

use anyhow::{Context, Result};
use esp_idf_svc::nvs::{EspCustomNvs, EspCustomNvsPartition};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Partition (see `partitions.csv`) and namespace; USB setup writes to both.
const PARTITION: &str = "settings";
const NAMESPACE: &str = "board";

/// Key of the [`govee_core::board::Setup`] written over USB.
pub const SETUP: &str = "setup";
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
        let Some(len) = self.0.blob_len(key)? else {
            return Ok(None);
        };
        let mut buf = vec![0; len];
        let Some(bytes) = self.0.get_blob(key, &mut buf)? else {
            return Ok(None);
        };
        serde_yaml_ng::from_slice(bytes)
            .map(Some)
            .map_err(|_| anyhow::anyhow!("the stored {key} is not valid"))
    }

    pub fn save<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let text = serde_yaml_ng::to_string(value)?;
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
