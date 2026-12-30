//! Shared by the integration tests.
#![allow(dead_code)] // each test file uses only some of it

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use govee_ctl::Config;

/// A new empty folder for one test.
pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("govee-ctl-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Numbers the folders, because tests run at the same time.
static COUNT: AtomicUsize = AtomicUsize::new(0);

/// Loads the test config with its `sunset_scene` line swapped for `line`.
pub fn load_with_sunset_scene(line: &str) -> anyhow::Result<Config> {
    let dir = std::env::temp_dir().join(format!(
        "govee-ctl-test-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let text = std::fs::read_to_string(base.join("config.yaml"))
        .unwrap()
        .replace("sunset_scene: Pong", line)
        .replace(
            "scenes_file: scenes.yaml",
            &format!("scenes_file: {}", base.join("scenes.yaml").display()),
        )
        .replace(
            "../../custom_scenes.yaml",
            &base.join("../../custom_scenes.yaml").display().to_string(),
        );
    let path = dir.join("config.yaml");
    std::fs::write(&path, text).unwrap();
    let cfg = Config::load(&path);
    std::fs::remove_dir_all(&dir).unwrap();
    cfg
}
