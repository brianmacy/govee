//! The board's API, without a network.

use govee_core::api::{EventLog, authorized};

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
