//! A board's nights, from sunset to sunrise, without the lights.

use chrono::{DateTime, Duration, Utc};
use govee_core::board::Settings;
use govee_core::night::{Action, Memory, Night, Nightly, next_night, night_at};

fn settings() -> Settings {
    serde_yaml_ng::from_str(
        "{latitude: 38.90, longitude: -77.04, controller: 192.168.1.50, ble_name: Govee_H705E, nightly: true}",
    )
    .unwrap()
}

fn utc(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn rotation() -> Vec<String> {
    ["Retro C9", "Candle Glow", "Winter Frost", "Holly Drift"]
        .map(String::from)
        .to_vec()
}

/// The night of 2026-12-06 in Washington.
fn dec6(s: &Settings) -> Night {
    night_at(&s.times(), utc("2026-12-07T00:00:00Z"))
        .unwrap()
        .unwrap()
}

/// `next` with the usual settings and rotation.
fn next(n: &mut Nightly, now: DateTime<Utc>) -> Option<Action> {
    n.next(&settings(), &rotation(), Some(now), 5).unwrap()
}

/// What a restart does: the memory goes to storage and back.
fn restart(n: &Nightly) -> Nightly {
    let text = serde_yaml_ng::to_string(n.memory()).unwrap();
    Nightly::new(serde_yaml_ng::from_str(&text).unwrap())
}

/// A board that loaded tonight's scene at `at`.
fn after_scene(at: DateTime<Utc>) -> Nightly {
    let mut n = Nightly::new(Memory::default());
    let a = next(&mut n, at).unwrap();
    assert!(matches!(a, Action::Play(_)), "{a:?}");
    n.finished(&a, at, true);
    n
}

#[test]
fn nights_match_published_times() {
    let n = dec6(&settings());
    assert_eq!(n.evening.to_string(), "2026-12-06");
    assert!(
        (n.on - utc("2026-12-06T21:46:00Z")).num_minutes().abs() <= 5,
        "{}",
        n.on
    );
    assert!(
        (n.off - utc("2026-12-07T12:12:00Z")).num_minutes().abs() <= 5,
        "{}",
        n.off
    );
    let t = settings().times();
    assert_eq!(next_night(&t, n.on - Duration::hours(3)).unwrap(), n);
    assert_eq!(next_night(&t, n.on + Duration::hours(3)).unwrap(), n);
    assert_eq!(
        next_night(&t, n.off).unwrap().evening.to_string(),
        "2026-12-07"
    );
}

#[test]
fn solar_date_matches_local_evenings() {
    // 21:00 and noon local (standard or daylight) time on 6 December 2026.
    for (place, lat, lon, evening, noon) in [
        (
            "Washington",
            38.90,
            -77.04,
            "2026-12-07T02:00:00Z",
            "2026-12-06T17:00:00Z",
        ),
        (
            "Sydney",
            -33.87,
            151.21,
            "2026-12-06T10:00:00Z",
            "2026-12-06T01:00:00Z",
        ),
        (
            "Honolulu",
            21.31,
            -157.86,
            "2026-12-07T07:00:00Z",
            "2026-12-06T22:00:00Z",
        ),
    ] {
        let t = Settings {
            latitude: lat,
            longitude: lon,
            ..settings()
        }
        .times();
        let n = night_at(&t, utc(evening)).unwrap().expect(place);
        assert_eq!(n.evening.to_string(), "2026-12-06", "{place}");
        assert!(night_at(&t, utc(noon)).unwrap().is_none(), "{place}");
    }
}

#[test]
fn nothing_until_the_clock_is_set() {
    let mut n = Nightly::new(Memory::default());
    assert_eq!(n.next(&settings(), &rotation(), None, 5).unwrap(), None);
    assert_eq!(*n.memory(), Memory::default());
}

#[test]
fn plays_one_new_scene_at_sunset() {
    let on = dec6(&settings()).on;
    let mut n = Nightly::new(Memory {
        last_scene: Some("Candle Glow".into()),
        ..Memory::default()
    });
    assert_eq!(next(&mut n, on - Duration::minutes(1)), None);
    let a = next(&mut n, on).unwrap();
    let Action::Play(name) = &a else {
        panic!("{a:?}")
    };
    assert_ne!(name, "Candle Glow");
    n.finished(&a, on + Duration::seconds(20), true);
    assert_eq!(n.memory().last_scene.as_ref(), Some(name));
    assert_eq!(n.memory().loaded_at, Some(on + Duration::seconds(20)));
    for m in 1..(13 * 60) {
        let a = next(&mut n, on + Duration::minutes(m));
        assert!(matches!(a, None | Some(Action::Check)), "+{m} min: {a:?}");
        if let Some(a) = a {
            n.finished(&a, on + Duration::minutes(m), true);
        }
    }
}

#[test]
fn never_repeats_over_60_nights() {
    let (s, r) = (settings(), rotation());
    let mut n = Nightly::new(Memory::default());
    let mut now = dec6(&s).on;
    let (mut last, mut seen) = (None, std::collections::BTreeSet::new());
    for random in 0..60u32 {
        let a = n
            .next(&s, &r, Some(now), random.wrapping_mul(2_654_435_761))
            .unwrap()
            .unwrap();
        n.finished(&a, now, true);
        let Action::Play(name) = a else {
            panic!("{a:?}")
        };
        assert_ne!(Some(&name), last.as_ref());
        seen.insert(name.clone());
        last = Some(name);
        n = restart(&n);
        now = next_night(&s.times(), now + Duration::hours(20))
            .unwrap()
            .on;
    }
    assert_eq!(seen.len(), r.len());
}

#[test]
fn one_scene_rotation_still_plays() {
    let (s, r) = (settings(), vec!["Retro C9".to_string()]);
    let mut n = Nightly::new(Memory::default());
    for now in [
        dec6(&s).on,
        dec6(&s).on + Duration::days(1) + Duration::minutes(5),
    ] {
        let a = n.next(&s, &r, Some(now), 7).unwrap().unwrap();
        assert_eq!(a, Action::Play("Retro C9".into()));
        n.finished(&a, now, true);
    }
}

#[test]
fn retries_the_same_scene_then_falls_back() {
    let on = dec6(&settings()).on;
    let mut n = Nightly::new(Memory::default());
    let play = next(&mut n, on).unwrap();
    n.finished(&play, on, false);
    assert_eq!(next(&mut n, on + Duration::seconds(29)), None);
    let mut now = on + Duration::seconds(30);
    while now < on + Duration::minutes(5) {
        // A different random number must not change tonight's pick.
        let a = n
            .next(&settings(), &rotation(), Some(now), now.timestamp() as u32)
            .unwrap();
        assert_eq!(a.as_ref(), Some(&play), "{now}");
        n.finished(&play, now, false);
        now += Duration::seconds(30);
    }
    // Five minutes without Bluetooth: light them over Wi-Fi, until that works.
    assert_eq!(next(&mut n, now), Some(Action::TurnOn));
    n.finished(&Action::TurnOn, now, false);
    now += Duration::seconds(30);
    assert_eq!(next(&mut n, now), Some(Action::TurnOn));
    n.finished(&Action::TurnOn, now, true);
    // Then keep trying the scene.
    now += Duration::seconds(30);
    assert_eq!(next(&mut n, now), Some(play.clone()));
    n.finished(&play, now, true);
    assert_eq!(next(&mut n, now + Duration::minutes(1)), None);
}

#[test]
fn a_scene_dropped_from_the_rotation_is_picked_again() {
    let on = dec6(&settings()).on;
    let mut n = Nightly::new(Memory::default());
    let play = next(&mut n, on).unwrap();
    n.finished(&play, on, false);
    let Action::Play(name) = play else { panic!() };
    let left: Vec<_> = rotation().into_iter().filter(|r| *r != name).collect();
    let a = n
        .next(&settings(), &left, Some(on + Duration::minutes(1)), 5)
        .unwrap()
        .unwrap();
    let Action::Play(other) = a else {
        panic!("{a:?}")
    };
    assert!(left.contains(&other));
}

#[test]
fn restart_at_night_after_the_scene() {
    let on = dec6(&settings()).on;
    let mut n = restart(&after_scene(on));
    // The first thing after a power cut is a look at the lights, never a scene.
    for m in 60..180 {
        let a = next(&mut n, on + Duration::minutes(m));
        assert!(matches!(a, None | Some(Action::Check)), "+{m} min: {a:?}");
    }
}

#[test]
fn restart_at_night_before_the_scene() {
    let on = dec6(&settings()).on;
    let mut n = Nightly::new(Memory::default());
    let a = next(&mut n, on).unwrap();
    n.finished(&a, on, false);
    let a = next(&mut restart(&n), on + Duration::hours(2));
    assert!(matches!(a, Some(Action::Play(_))), "{a:?}");
}

#[test]
fn off_by_hand_holds_through_a_restart() {
    let on = dec6(&settings()).on;
    for played in [true, false] {
        let mut n = if played {
            after_scene(on)
        } else {
            Nightly::new(Memory::default())
        };
        let now = on + Duration::hours(1);
        n.switched_by_hand(false, &settings(), Some(now)).unwrap();
        let mut n = restart(&n);
        for m in 0..(11 * 60) {
            assert_eq!(next(&mut n, now + Duration::minutes(m)), None, "+{m} min");
        }
        // The next evening is a new night.
        let a = next(&mut n, on + Duration::days(1) + Duration::minutes(5));
        assert!(matches!(a, Some(Action::Play(_))), "{a:?}");
    }
}

#[test]
fn on_by_hand_ends_the_hold() {
    let on = dec6(&settings()).on;
    let mut n = after_scene(on);
    n.switched_by_hand(false, &settings(), Some(on + Duration::hours(1)))
        .unwrap();
    n.switched_by_hand(true, &settings(), Some(on + Duration::hours(2)))
        .unwrap();
    assert!(!n.memory().held_off);
    assert_eq!(next(&mut n, on + Duration::hours(3)), Some(Action::Check));
}

#[test]
fn off_by_hand_in_the_daytime_does_not_stop_the_evening() {
    let on = dec6(&settings()).on;
    let mut n = Nightly::new(Memory::default());
    n.switched_by_hand(false, &settings(), Some(on - Duration::hours(3)))
        .unwrap();
    assert!(matches!(next(&mut n, on), Some(Action::Play(_))));
}

#[test]
fn scene_by_hand_counts_as_last() {
    let on = dec6(&settings()).on;
    // By day: tonight's pick differs from it, whatever the random number.
    for random in 0..20 {
        let mut n = Nightly::new(Memory::default());
        n.played_by_hand("Holly Drift", &settings(), Some(on - Duration::hours(3)))
            .unwrap();
        let a = n
            .next(&settings(), &rotation(), Some(on), random)
            .unwrap()
            .unwrap();
        assert_ne!(a, Action::Play("Holly Drift".into()));
    }
    // By night: it is tonight's scene, and it ends an "off for tonight".
    let mut n = Nightly::new(Memory::default());
    n.switched_by_hand(false, &settings(), Some(on)).unwrap();
    n.played_by_hand("Holly Drift", &settings(), Some(on + Duration::minutes(1)))
        .unwrap();
    assert!(!n.memory().held_off);
    assert_eq!(n.memory().last_scene.as_deref(), Some("Holly Drift"));
    let a = next(&mut n, on + Duration::minutes(30));
    assert_eq!(a, Some(Action::Check));
}

#[test]
fn checks_every_reassert_minutes() {
    let on = dec6(&settings()).on;
    let mut n = after_scene(on);
    for m in [10, 20] {
        assert_eq!(
            next(&mut n, on + Duration::minutes(m) - Duration::seconds(1)),
            None
        );
        let now = on + Duration::minutes(m);
        assert_eq!(next(&mut n, now), Some(Action::Check));
        n.finished(&Action::Check, now, true);
    }
    // 0 = never.
    let s = Settings {
        reassert_minutes: 0,
        ..settings()
    };
    let mut n = after_scene(on);
    for h in 1..12 {
        let a = n
            .next(&s, &rotation(), Some(on + Duration::hours(h)), 5)
            .unwrap();
        assert_eq!(a, None);
    }
}

#[test]
fn off_at_sunrise_and_only_once() {
    let night = dec6(&settings());
    let mut n = after_scene(night.on);
    assert_eq!(next(&mut n, night.off), Some(Action::TurnOff));
    n.finished(&Action::TurnOff, night.off, false);
    assert_eq!(next(&mut n, night.off + Duration::seconds(29)), None);
    let now = night.off + Duration::seconds(30);
    assert_eq!(next(&mut n, now), Some(Action::TurnOff));
    n.finished(&Action::TurnOff, now, true);
    assert_eq!(next(&mut n, now + Duration::minutes(5)), None);
    assert_eq!(next(&mut restart(&n), now + Duration::minutes(5)), None);
}

#[test]
fn off_after_a_power_cut_over_sunrise() {
    let night = dec6(&settings());
    let mut n = restart(&after_scene(night.on));
    assert_eq!(
        next(&mut n, night.off + Duration::hours(4)),
        Some(Action::TurnOff)
    );
}

#[test]
fn first_start_by_day_leaves_lights_alone() {
    let mut n = Nightly::new(Memory::default());
    assert_eq!(
        next(&mut n, dec6(&settings()).on - Duration::hours(5)),
        None
    );
}

#[test]
fn moving_the_offsets_at_night() {
    let on = dec6(&settings()).on;
    let mut n = after_scene(on);
    let late = Settings {
        on_offset_minutes: 120,
        ..settings()
    };
    let now = on + Duration::minutes(5);
    // With sunset moved to later it is not night any more, but nothing is switched.
    assert_eq!(n.next(&late, &rotation(), Some(now), 5).unwrap(), None);
    // Moved back, or reached: no second scene.
    assert_eq!(next(&mut n, now + Duration::minutes(1)), None);
    let a = n
        .next(&late, &rotation(), Some(on + Duration::minutes(130)), 5)
        .unwrap();
    assert_eq!(a, Some(Action::Check));
}

#[test]
fn settings_checks() {
    let ok = settings();
    ok.check().unwrap();
    assert_eq!(
        (ok.fallback_minutes, ok.reassert_minutes, ok.port),
        (5, 10, 4003)
    );
    assert_eq!((ok.scan_secs, ok.segments, ok.bulbs()), (30, 18, 72));
    for (field, bad) in [
        (
            "latitude",
            Settings {
                latitude: 91.0,
                ..settings()
            },
        ),
        (
            "brightness",
            Settings {
                brightness: Some(0),
                ..settings()
            },
        ),
        (
            "brightness",
            Settings {
                brightness: Some(101),
                ..settings()
            },
        ),
        (
            "segments",
            Settings {
                segments: 0,
                ..settings()
            },
        ),
        (
            "segments",
            Settings {
                segments: 57,
                ..settings()
            },
        ),
        (
            "fallback_minutes",
            Settings {
                fallback_minutes: -1,
                ..settings()
            },
        ),
        (
            "reassert_minutes",
            Settings {
                reassert_minutes: -1,
                ..settings()
            },
        ),
        (
            "ble_name",
            Settings {
                ble_name: " ".into(),
                ..settings()
            },
        ),
    ] {
        let e = bad.check().unwrap_err().to_string();
        assert!(e.contains(field), "{field}: {e}");
    }
    let e = serde_yaml_ng::from_str::<Settings>("{latitude: 1, latitud: 2}").unwrap_err();
    assert!(e.to_string().contains("latitud"), "{e}");
}

#[test]
fn an_empty_rotation_just_lights_them() {
    let on = dec6(&settings()).on;
    let mut n = Nightly::new(Memory::default());
    let a = n.next(&settings(), &[], Some(on), 5).unwrap();
    assert_eq!(a, Some(Action::TurnOn));
    n.finished(&Action::TurnOn, on, true);
    assert_eq!(
        n.next(&settings(), &[], Some(on + Duration::minutes(1)), 5)
            .unwrap(),
        None
    );
}

#[test]
fn without_nightly_the_board_leaves_the_lights_alone() {
    let s = Settings {
        nightly: false,
        ..settings()
    };
    let night = dec6(&s);
    let mut n = Nightly::new(Memory::default());
    for now in [night.on, night.on + Duration::hours(2), night.off] {
        assert_eq!(n.next(&s, &rotation(), Some(now), 5).unwrap(), None);
    }
    // A scene played by hand doesn't start the schedule either.
    n.played_by_hand("Retro C9", &s, Some(night.on)).unwrap();
    assert_eq!(n.next(&s, &rotation(), Some(night.off), 5).unwrap(), None);
    assert_eq!(n.memory().last_scene.as_deref(), Some("Retro C9"));
}

#[test]
fn nightly_is_off_unless_asked_for() {
    let s: Settings = serde_yaml_ng::from_str(
        "{latitude: 1, longitude: 2, controller: 192.168.1.50, ble_name: Govee_H705E}",
    )
    .unwrap();
    assert!(!s.nightly);
}
