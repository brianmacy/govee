//! The board's credentials, setup and HTTPS client.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use common::{load_with_sunset_scene, temp_dir};
use govee_core::board::Setup;
use govee_ctl::Config;
use govee_ctl::board::{Client, Credentials, scene_entry, setup_from, write_nvs_input};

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
    assert!(!s.settings.nightly, "a computer may still run the lights");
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
    let mut c = c;
    c.address = "192.168.1.60".into();
    let shown = format!(
        "{c:?} {:?} {:?} {:?}",
        c.secrets,
        setup_from(&cfg, &c).unwrap(),
        Client::new(&c).unwrap()
    );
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

/// A real TLS server that answers one request with `reply`. Returns its address
/// and, once done, what it received.
fn serve(c: &Credentials, reply: &str) -> (String, JoinHandle<String>) {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certificate = CertificateDer::from_pem_slice(c.secrets.certificate.as_bytes()).unwrap();
    let key = PrivateKeyDer::from_pem_slice(c.secrets.key.as_bytes()).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![certificate], key)
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let reply = reply.to_string();
    let thread = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let connection = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let mut tls = rustls::StreamOwned::new(connection, tcp);
        let (mut got, mut buf) = (String::new(), [0u8; 1024]);
        // The tests' bodies end in a full stop.
        while !got.ends_with("\r\n\r\n") && !got.ends_with('.') {
            match tls.read(&mut buf) {
                Ok(n) if n > 0 => got += std::str::from_utf8(&buf[..n]).unwrap(),
                _ => return got,
            }
        }
        tls.write_all(reply.as_bytes()).unwrap();
        tls.flush().unwrap();
        // Stay connected, as the board does: the client must not wait for the end.
        let _ = tls.read(&mut buf);
        got
    });
    (address, thread)
}

fn http(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// New credentials for a board at `address`.
fn credentials(name: &str) -> Credentials {
    let dir = temp_dir(name);
    let c = Credentials::create_or_complete(&dir.join("board.yaml")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    c
}

const WAIT: Duration = Duration::from_secs(5);

#[test]
fn client_sends_token_and_reads_json() {
    let mut c = credentials("client-ok");
    let (address, server) = serve(&c, &http("200 OK", r#"{"saved":"A & B"}"#));
    c.address = address;
    let started = Instant::now();
    let reply =
        Client::new(&c)
            .unwrap()
            .send("PUT", "/api/scenes/A%20%26%20B", b"name: A & B.", WAIT);
    assert_eq!(reply.unwrap()["saved"], "A & B");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "waited for the connection to end"
    );
    let got = server.join().unwrap();
    assert!(
        got.starts_with("PUT /api/scenes/A%20%26%20B HTTP/1.1\r\n"),
        "{got}"
    );
    assert!(got.contains(&format!(
        "\r\nAuthorization: Bearer {}\r\n",
        c.secrets.token
    )));
    assert!(
        got.ends_with("\r\nContent-Length: 12\r\n\r\nname: A & B."),
        "{got}"
    );
}

#[test]
fn client_reads_a_reply_in_chunks() {
    let mut c = credentials("board-chunks");
    let chunked =
        |body: &str| format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{body}");
    let mut ask = |body: &str| {
        let (address, board) = serve(&c, &chunked(body));
        c.address = address;
        let reply =
            Client::new(&c)
                .unwrap()
                .send("GET", "/api/status", b"", Duration::from_secs(5));
        board.join().unwrap();
        reply
    };
    let reply = ask("8\r\n{\"on\": t\r\nA;x=1\r\nrue, \"n\":1\r\n1\r\n}\r\n0\r\n\r\n").unwrap();
    assert_eq!(reply, serde_json::json!({"on": true, "n": 1}));
    for broken in [
        "zz\r\n{}\r\n0\r\n\r\n",
        "2\r\n{}--0\r\n\r\n",
        "ffffffffffffffff\r\n",
    ] {
        let e = format!("{:#}", ask(broken).unwrap_err());
        assert!(e.contains("not valid HTTP"), "{broken:?}: {e}");
    }
}

#[test]
fn client_accepts_only_its_certificate() {
    // The same name in the certificate, but another key.
    let (mut c, other) = (credentials("client-pin"), credentials("client-other"));
    let (address, server) = serve(&other, &http("200 OK", "{}"));
    c.address = address;
    let e = Client::new(&c)
        .unwrap()
        .send("GET", "/api/status", b"", WAIT)
        .unwrap_err();
    assert!(format!("{e:#}").contains("certificate"), "{e:#}");
    assert_eq!(server.join().unwrap(), "", "it saw the request");
}

#[test]
fn client_shows_the_boards_reason() {
    for (reply, expected) in [
        (
            http("400 Bad Request", r#"{"error":"no scene \"X\""}"#),
            "no scene \"X\"",
        ),
        (http("401 Unauthorized", ""), "token"),
        (http("500 Internal Server Error", "oops"), "500"),
    ] {
        let mut c = credentials("client-reason");
        let (address, server) = serve(&c, &reply);
        c.address = address;
        let e = Client::new(&c)
            .unwrap()
            .send("GET", "/api/status", b"", WAIT)
            .unwrap_err();
        let e = format!("{e:#}");
        assert!(e.contains(expected) && !e.contains(&c.secrets.token), "{e}");
        server.join().unwrap();
    }
}

#[test]
fn client_times_out() {
    let mut c = credentials("client-silent");
    // Accepts the connection (the system does) and never says a word.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    c.address = listener.local_addr().unwrap().to_string();
    let started = Instant::now();
    let r = Client::new(&c)
        .unwrap()
        .send("GET", "/api/status", b"", Duration::from_secs(1));
    assert!(format!("{:#}", r.unwrap_err()).contains("no answer"));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn client_needs_an_address() {
    let e = Client::new(&credentials("client-address")).unwrap_err();
    assert!(e.to_string().contains("address"), "{e}");
}

#[test]
fn push_sends_the_entry_as_written() {
    let file = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/custom_scenes.yaml"));
    let entry = scene_entry(file, "retro c9").unwrap();
    let scene: govee_core::scene::Scene = serde_yaml_ng::from_str(&entry).unwrap();
    assert_eq!(scene.name, "Retro C9");
    assert!(scene.effect.is_some() && scene.param.is_empty(), "{entry}");

    let e = scene_entry(file, "No Such Scene").unwrap_err().to_string();
    assert!(e.contains("No Such Scene"), "{e}");
}
