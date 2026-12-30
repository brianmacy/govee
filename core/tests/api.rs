//! The board's API, without a network.

use std::time::Duration;

use govee_core::api::{
    Command, EventLog, MAX_PARTS, Play, Refusal, Status, UpdateStep, authorized, command,
    scene_path,
};

const TOKEN: &str = "0123456789abcdef";

#[test]
fn only_the_exact_token_is_let_in() {
    assert!(authorized(TOKEN, Some("Bearer 0123456789abcdef")));
    for header in [
        None,
        Some(""),
        Some("Bearer "),
        Some("Bearer"),
        Some("0123456789abcdef"),
        Some("bearer 0123456789abcdef"),
        Some("Bearer 0123456789abcdeF"),
        Some("Bearer 0123456789abcde"),
        Some("Bearer 0123456789abcdef0"),
        Some("Bearer  0123456789abcdef"),
        Some("Bearer 0123456789abcdef "),
        Some("Basic 0123456789abcdef"),
    ] {
        assert!(!authorized(TOKEN, header), "{header:?}");
    }
    // A board without a token lets nobody in.
    assert!(!authorized("", Some("Bearer ")));
}

#[test]
fn the_log_keeps_the_newest_100() {
    let mut log = EventLog::default();
    let at = "2026-12-26T21:53:00Z".parse().unwrap();
    for i in 0..130 {
        log.add((i % 2 == 0).then_some(at), i, format!("event {i}"));
    }
    let entries = log.entries();
    assert_eq!(entries.len(), 100);
    assert_eq!((entries[0].uptime_secs, entries[99].uptime_secs), (30, 129));
    assert_eq!(entries[99].text, "event 129");
    assert_eq!((entries[98].at, entries[99].at), (Some(at), None));
}

const SETTINGS: &str = "{latitude: 38.9, longitude: -77.0, controller: 192.168.1.50, ble_name: Govee_H705E, segments: 6}";
const CALENDAR: &str = "{default: Default, days: [{category: Christmas, from: 12-01, to: 12-30}]}";

fn refused(method: &str, path: &str, body: &str) -> Refusal {
    command(method, path, body.as_bytes()).unwrap_err()
}

#[test]
fn every_route_parses() {
    let c = |method: &str, path: &str, body: &str| command(method, path, body.as_bytes()).unwrap();
    assert_eq!(c("GET", "/api/status", ""), Command::Status);
    assert_eq!(c("GET", "/api/log", ""), Command::Log);
    assert_eq!(c("GET", "/api/scenes", ""), Command::Scenes);
    assert_eq!(
        c("PUT", "/api/scenes/Pong", "name: Pong"),
        Command::PutScene {
            name: "Pong".into(),
            yaml: "name: Pong".into()
        }
    );
    assert_eq!(
        c("DELETE", "/api/scenes/Pong", ""),
        Command::DeleteScene("Pong".into())
    );
    assert_eq!(c("GET", "/api/calendar", ""), Command::GetCalendar);
    assert_eq!(
        c("PUT", "/api/calendar", CALENDAR),
        Command::PutCalendar(CALENDAR.into())
    );
    assert_eq!(
        c("POST", "/api/play", "scene: Pong"),
        Command::Play(Play::Stored("Pong".into()))
    );
    let Command::Play(Play::Unsaved(scene)) = c(
        "POST",
        "/api/play",
        "{name: Try, effect: {pattern: ff0000}}",
    ) else {
        panic!("not an unsaved scene");
    };
    assert_eq!(scene.name, "Try");
    assert_eq!(c("POST", "/api/power", "on: false"), Command::Power(false));
    assert_eq!(
        c("POST", "/api/brightness", "brightness: 40"),
        Command::Brightness(40)
    );
    assert_eq!(c("GET", "/api/settings", ""), Command::GetSettings);
    let Command::PutSettings(settings) = c("PUT", "/api/settings", SETTINGS) else {
        panic!("not settings");
    };
    assert_eq!(settings.segments, 6);
}

#[test]
fn names_in_urls() {
    for (url, name) in [
        ("Evergreen%20%26%20Gold", "Evergreen & Gold"),
        ("A%2FB", "A/B"),
        ("No%C3%ABl", "Noël"),
        ("a+b", "a+b"),
    ] {
        let path = format!("/api/scenes/{url}");
        assert_eq!(
            command("DELETE", &path, b"").unwrap(),
            Command::DeleteScene(name.into())
        );
        // What the Mac sends for that name comes back as that name.
        assert_eq!(
            command("DELETE", &scene_path(name), b"").unwrap(),
            Command::DeleteScene(name.into())
        );
    }
    for bad in ["", "%zz", "%", "a%2", "%ff", "a/b"] {
        assert_eq!(
            refused("DELETE", &format!("/api/scenes/{bad}"), "").status,
            400,
            "{bad}"
        );
    }
}

#[test]
fn unknown_path_404_wrong_method_405() {
    for path in [
        "/",
        "/api",
        "/api/",
        "/api/statu",
        "/api/status/",
        "/API/status",
        "/api/scenesX",
        "",
    ] {
        assert_eq!(refused("GET", path, "").status, 404, "{path}");
    }
    for (method, path) in [
        ("POST", "/api/status"),
        ("DELETE", "/api/scenes"),
        ("GET", "/api/scenes/Pong"),
        ("GET", "/api/play"),
        ("DELETE", "/api/settings"),
        ("POST", "/api/calendar"),
        ("get", "/api/status"),
    ] {
        assert_eq!(refused(method, path, "").status, 405, "{method} {path}");
    }
}

#[test]
fn bad_bodies_are_400_with_a_reason() {
    let r = command("PUT", "/api/scenes/X", &[b'a', 0xff]).unwrap_err();
    assert!(r.status == 400 && r.reason.contains("UTF-8"), "{r:?}");
    let unknown = SETTINGS.replace('}', ", colour: red}");
    let polar = SETTINGS.replace("38.9", "138.9");
    for (method, path, body, reason) in [
        ("POST", "/api/power", "on: maybe", "on"),
        ("POST", "/api/power", "", "on"),
        ("POST", "/api/power", "{on: true, off: true}", "off"),
        ("POST", "/api/brightness", "brightness: 0", "1-100"),
        ("POST", "/api/brightness", "brightness: 101", "1-100"),
        ("POST", "/api/play", "\"open", ""),
        ("POST", "/api/play", "{scene: Pong, name: X}", ""),
        ("POST", "/api/play", "[]", ""),
        ("PUT", "/api/settings", unknown.as_str(), "colour"),
        ("PUT", "/api/settings", polar.as_str(), "latitude"),
        (
            "PUT",
            "/api/calendar",
            "{default: D, days: [{category: C, from: 13-01}]}",
            "13-01",
        ),
    ] {
        let r = refused(method, path, body);
        assert_eq!(r.status, 400, "{path} {body}");
        assert!(
            !r.reason.is_empty() && r.reason.contains(reason),
            "{path} {body}: {}",
            r.reason
        );
    }
}

/// A board running from `slot`, up for `uptime_secs`.
fn status(slot: &str, uptime_secs: u64, on_trial: bool) -> Status {
    Status {
        version: "0.1.0".into(),
        slot: slot.into(),
        on_trial,
        uptime_secs,
        clock: None,
        nightly: true,
        category: None,
        scene: None,
        scene_loaded_at: None,
        last_error: None,
        next_on: None,
        next_off: None,
        lights: None,
        wifi_dbm: None,
        bluetooth_dbm: None,
        free_memory: 0,
        least_free_memory: 0,
    }
}

#[test]
fn an_update_is_followed_to_its_end() {
    // However long the board was up before: 3 s is less than it takes to come back.
    for up in [3, 500] {
        let before = status("ota_0", up, false);
        let step = |slot, uptime, on_trial, elapsed| {
            let now = status(slot, uptime, on_trial);
            UpdateStep::after(&before, "ota_1", &now, Duration::from_secs(elapsed))
        };
        // Still the old version, about to restart. Whole seconds may differ by one.
        assert_eq!(step("ota_0", up + 8, false, 8), UpdateStep::Restarting);
        assert_eq!(step("ota_0", up + 7, false, 8), UpdateStep::Restarting);
        assert_eq!(step("ota_1", 4, true, 14), UpdateStep::OnTrial);
        assert_eq!(step("ota_1", 30, false, 40), UpdateStep::Done);
        // It restarted, and into the old version.
        assert_eq!(step("ota_0", 9, false, 25), UpdateStep::WentBack);
    }
}

#[test]
fn status_of_older_firmware_can_still_be_read() {
    let mut old = serde_json::to_value(status("ota_0", 1, false)).unwrap();
    old.as_object_mut().unwrap().remove("nightly").unwrap();
    let read: Status = serde_json::from_value(old).unwrap();
    assert!(!read.nightly);
}

#[test]
fn yaml_with_too_many_parts_is_413() {
    let many = |piece: &str| piece.repeat(MAX_PARTS + 1);
    for (method, path, body) in [
        ("PUT", "/api/settings", many("[")),
        ("PUT", "/api/calendar", many("- a\n")),
        ("PUT", "/api/scenes/X", many("a: 1\n")),
        ("POST", "/api/play", many("? ")),
        ("POST", "/api/power", many("{a,")),
        ("POST", "/api/brightness", many("a:\r")),
    ] {
        assert_eq!(refused(method, path, &body).status, 413, "{path}");
    }
    // What the board is really sent is far smaller.
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let calendar = std::fs::read_to_string(format!("{root}/calendar.yaml")).unwrap();
    command("PUT", "/api/calendar", calendar.as_bytes()).unwrap();
    let scenes = std::fs::read_to_string(format!("{root}/custom_scenes.yaml")).unwrap();
    for entry in govee_core::scene::entries(&scenes).unwrap() {
        command("PUT", "/api/scenes/X", entry.as_bytes()).unwrap();
    }
}
