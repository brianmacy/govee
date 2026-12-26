//! The board's credentials, setup and HTTPS client.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use common::{load_with_sunset_scene, temp_dir};
use govee_core::board::Setup;
use govee_ctl::Config;
use govee_ctl::board::{Credentials, setup_from, write_nvs_input};

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn write_private(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

/// The test config with a calendar and a board section.
fn config(credentials: &Path) -> Config {
    let calendar = Path::new(env!("CARGO_MANIFEST_DIR")).join("calendar.yaml");
    load_with_sunset_scene(&format!(
        "calendar_file: {}\nboard:\n  credentials_file: {}",
        calendar.display(),
        credentials.display()
    ))
    .unwrap()
}

#[test]
fn create_makes_a_private_file() {
    let dir = temp_dir("board-create");
    let (a, b) = (dir.join("a/board.yaml"), dir.join("b/board.yaml"));
    let made = [&a, &b].map(|f| Credentials::create_or_complete(f).unwrap());
    assert_eq!((mode(&a), mode(&b)), (0o600, 0o600));
    for c in &made {
        assert_eq!(c.secrets.token.len(), 64);
        assert!(c.secrets.token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(
            c.secrets
                .certificate
                .starts_with("-----BEGIN CERTIFICATE-----")
        );
        assert!(c.secrets.key.starts_with("-----BEGIN PRIVATE KEY-----"));
    }
    assert_ne!(made[0].secrets.token, made[1].secrets.token);
    assert_ne!(made[0].secrets.key, made[1].secrets.key);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn create_keeps_what_is_there() {
    let dir = temp_dir("board-keep");
    let file = dir.join("board.yaml");
    write_private(
        &file,
        "# my note\nwifi_ssid: \"Test Net\"\nwifi_password: 'p#: \"x'\n",
    );
    let first = Credentials::create_or_complete(&file).unwrap();
    assert_eq!(first.secrets.wifi_ssid, "Test Net");
    assert_eq!(first.secrets.wifi_password, "p#: \"x");
    assert_eq!(first.address, "");
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .starts_with("# my note\n")
    );
    assert_eq!(mode(&file), 0o600);
    // A second run, and a plain load, change nothing.
    let again = Credentials::create_or_complete(&file).unwrap();
    assert_eq!(again.secrets.token, first.secrets.token);
    assert_eq!(
        Credentials::load(&file).unwrap().secrets.key,
        first.secrets.key
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn load_refuses_open_permissions() {
    let dir = temp_dir("board-open");
    let file = dir.join("board.yaml");
    Credentials::create_or_complete(&file).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    for r in [
        Credentials::load(&file),
        Credentials::create_or_complete(&file),
    ] {
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains("chmod 600"), "{e}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn errors_do_not_quote_the_file() {
    let dir = temp_dir("board-quote");
    let file = dir.join("board.yaml");
    for text in [
        "wifi_password: [hunter2]\n",
        "hunter2\n",
        "wifi_password: \"hunter2\n",
    ] {
        write_private(&file, text);
        for r in [
            Credentials::load(&file),
            Credentials::create_or_complete(&file),
        ] {
            let e = format!("{:#}", r.unwrap_err());
            assert!(!e.contains("hunter2"), "{e}");
            assert!(e.contains("board.yaml"), "{e}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn setup_needs_wifi() {
    let dir = temp_dir("board-wifi");
    let file = dir.join("board.yaml");
    write_private(&file, "wifi_ssid: \"Test Net\"\nwifi_password: \"\"\n");
    let c = Credentials::create_or_complete(&file).unwrap();
    let e = format!("{:#}", setup_from(&config(&file), &c).unwrap_err());
    assert!(
        e.contains("wifi_password") && e.contains("board.yaml"),
        "{e}"
    );
    assert!(
        !e.contains("Test Net") && !e.contains(&c.secrets.token),
        "{e}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Credentials ready for a setup, and the config that names them.
fn ready(dir: &Path) -> (Config, Credentials) {
    let file = dir.join("board.yaml");
    write_private(
        &file,
        "wifi_ssid: \"Test Net\"\nwifi_password: \"hunter2\"\n",
    );
    let c = Credentials::create_or_complete(&file).unwrap();
    (config(&file), c)
}

#[test]
fn setup_comes_from_the_config() {
    let dir = temp_dir("board-setup");
    let (cfg, c) = ready(&dir);
    let s = setup_from(&cfg, &c).unwrap();
    assert_eq!((s.settings.latitude, s.settings.segments), (38.90, 6));
    assert_eq!(s.settings.controller.to_string(), "192.168.1.50");
    assert_eq!(s.settings.ble_name, "Govee_H705E");
    assert_eq!(
        (s.settings.fallback_minutes, s.settings.reassert_minutes),
        (5, 10)
    );
    let calendar = Path::new(env!("CARGO_MANIFEST_DIR")).join("calendar.yaml");
    assert_eq!(s.calendar, std::fs::read_to_string(calendar).unwrap());

    // The board has nothing to go by without a calendar.
    let line = format!(
        "sunset_scene: Pong\nboard:\n  credentials_file: {}",
        dir.join("board.yaml").display()
    );
    let e = setup_from(&load_with_sunset_scene(&line).unwrap(), &c).unwrap_err();
    assert!(e.to_string().contains("calendar_file"), "{e}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn secrets_do_not_show() {
    let dir = temp_dir("board-debug");
    let (cfg, c) = ready(&dir);
    let shown = format!("{c:?} {:?} {:?}", c.secrets, setup_from(&cfg, &c).unwrap());
    let s = &c.secrets;
    for secret in [
        &s.wifi_ssid,
        &s.wifi_password,
        &s.token,
        &s.certificate,
        &s.key,
    ] {
        assert!(!shown.contains(secret.as_str()));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn nvs_input_lists_one_blob() {
    let dir = temp_dir("board-nvs");
    let (cfg, c) = ready(&dir);
    let setup = setup_from(&cfg, &c).unwrap();
    write_nvs_input(&setup, &dir).unwrap();
    let (csv, yaml) = (dir.join("setup.csv"), dir.join("setup.yaml"));
    assert_eq!(
        std::fs::read_to_string(&csv).unwrap(),
        format!(
            "key,type,encoding,value\nboard,namespace,,\nsetup,file,binary,{}\n",
            yaml.display()
        )
    );
    assert_eq!((mode(&csv), mode(&yaml)), (0o600, 0o600));
    let back: Setup = serde_yaml_ng::from_str(&std::fs::read_to_string(&yaml).unwrap()).unwrap();
    assert_eq!(back.settings, setup.settings);
    assert_eq!(back.secrets.key, c.secrets.key);
    assert_eq!(back.calendar, setup.calendar);
    std::fs::remove_dir_all(&dir).unwrap();
}
