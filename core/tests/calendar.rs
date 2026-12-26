//! Which category of scenes each evening gets.

use std::path::Path;

use chrono::{Duration, NaiveDate};
use govee_core::calendar::Calendar;
use govee_core::scene::load_scenes;

fn repo_file(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(name)
}

fn calendar() -> Calendar {
    Calendar::load(&repo_file("calendar.yaml")).unwrap()
}

fn date(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

#[test]
fn our_calendar_gives_each_holiday_its_days() {
    let c = calendar();
    for (category, first, last) in [
        ("Christmas", "2026-12-01", "2026-12-30"),
        ("New Year's", "2026-12-31", "2027-01-01"),
        ("Easter", "2027-03-26", "2027-03-28"),
        ("Memorial/Veterans Day", "2027-05-29", "2027-05-31"),
        ("4th of July", "2027-07-03", "2027-07-05"),
        ("Ukraine Independence Day", "2027-08-23", "2027-08-24"),
        ("Memorial/Veterans Day", "2027-11-11", "2027-11-11"),
        ("Thanksgiving", "2027-11-22", "2027-11-28"),
    ] {
        let (first, last) = (date(first), date(last));
        for d in first.iter_days().take_while(|d| *d <= last) {
            assert_eq!(c.category(d), category, "{d}");
        }
        assert_ne!(c.category(first - Duration::days(1)), category);
        assert_ne!(c.category(last + Duration::days(1)), category);
    }
    // Fall Harvest runs until December, round Veterans Day and Thanksgiving.
    for d in [
        "2027-09-22",
        "2027-10-31",
        "2027-11-10",
        "2027-11-12",
        "2027-11-30",
    ] {
        assert_eq!(c.category(date(d)), "Fall Harvest", "{d}");
    }
    for d in ["2027-01-02", "2027-02-14", "2027-06-15", "2027-09-21"] {
        assert_eq!(c.category(date(d)), "Default", "{d}");
    }
}

#[test]
fn moving_holidays_match_published_dates() {
    // Western Easter, US Memorial Day and Thanksgiving.
    let c: Calendar = serde_yaml_ng::from_str(
        "{default: none, days: [
           {category: e, from: easter}, {category: m, from: last mon of 05}, {category: t, from: 4th thu of 11}]}",
    )
    .unwrap();
    for (category, days) in [
        (
            "e",
            [
                "2024-03-31",
                "2025-04-20",
                "2026-04-05",
                "2027-03-28",
                "2038-04-25",
            ],
        ),
        (
            "m",
            [
                "2024-05-27",
                "2025-05-26",
                "2026-05-25",
                "2027-05-31",
                "2038-05-31",
            ],
        ),
        (
            "t",
            [
                "2024-11-28",
                "2025-11-27",
                "2026-11-26",
                "2027-11-25",
                "2038-11-25",
            ],
        ),
    ] {
        for d in days {
            assert_eq!(c.category(date(d)), category, "{d}");
            assert_eq!(c.category(date(d) + Duration::days(1)), "none", "{d}");
        }
    }
}

#[test]
fn a_range_can_cross_new_year() {
    let c: Calendar =
        serde_yaml_ng::from_str("{default: d, days: [{category: n, from: 12-31, to: 01-01}]}")
            .unwrap();
    for (d, category) in [
        ("2026-12-30", "d"),
        ("2026-12-31", "n"),
        ("2027-01-01", "n"),
        ("2027-01-02", "d"),
    ] {
        assert_eq!(c.category(date(d)), category, "{d}");
    }
}

#[test]
fn bad_days_are_refused() {
    for day in [
        "13-01",
        "02-30",
        "easter+",
        "5th mon of 05x",
        "6th mon of 05",
        "mon",
        "",
        "easter+400",
    ] {
        let text = format!("{{default: d, days: [{{category: c, from: \"{day}\"}}]}}");
        let e = serde_yaml_ng::from_str::<Calendar>(&text)
            .unwrap_err()
            .to_string();
        assert!(e.contains(day), "{day:?}: {e}");
    }
}

#[test]
fn next_change_names_what_comes_next() {
    let c = calendar();
    let (day, category) = c.next_change(date("2026-12-26")).unwrap();
    assert_eq!((day, category), (date("2026-12-31"), "New Year's"));
    let (day, category) = c.next_change(date("2027-01-01")).unwrap();
    assert_eq!((day, category), (date("2027-01-02"), "Default"));
}

#[test]
fn every_category_has_a_scene_and_no_strays() {
    let c = calendar();
    let scenes = load_scenes(&repo_file("custom_scenes.yaml")).unwrap();
    for category in c.categories() {
        let names = c.rotation(category, &scenes).unwrap();
        assert!(!names.is_empty(), "{category}");
    }
    assert_eq!(c.rotation("Default", &scenes).unwrap(), ["Flag Lights"]);
    // Christmas: the calm ones and a single strobe; the other strobes sit out.
    let christmas = c.rotation("christmas", &scenes).unwrap();
    assert_eq!(christmas.len(), 9, "{christmas:?}");
    let strobes: Vec<_> = christmas
        .iter()
        .filter(|n| n.contains("Insanity") || n.contains("Epileptic"))
        .collect();
    assert_eq!(strobes, ["Christmas Insanity 5"]);
    // A holiday scene filed under a category the calendar never uses is a typo.
    let filed = |c: &str| !c.is_empty() && c != "Custom";
    for s in scenes.iter().filter(|s| filed(&s.category)) {
        assert!(
            c.categories().any(|k| k.eq_ignore_ascii_case(&s.category)),
            "{}: {}",
            s.name,
            s.category
        );
    }
}

#[test]
fn a_category_without_scenes_is_an_error() {
    let scenes = load_scenes(&repo_file("custom_scenes.yaml")).unwrap();
    let e = calendar().rotation("Halloween", &scenes).unwrap_err();
    assert!(e.to_string().contains("Halloween"), "{e}");
}
