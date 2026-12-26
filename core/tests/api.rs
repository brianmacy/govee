//! The board's API, without a network.

use govee_core::api::{Command, EventLog, Play, Refusal, authorized, command, scene_path};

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
