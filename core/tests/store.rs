//! The board's scenes: those in the firmware and those pushed to it.

use std::path::{Path, PathBuf};

use govee_core::calendar::Calendar;
use govee_core::scene::{Scene, entries, load_scenes};
use govee_core::store::{Builtin, MAX_OWN, MAX_SCENES, Store, ready};
use serde::Deserialize;

const BULBS: usize = 24;

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(name)
}

/// `custom_scenes.yaml` as the firmware holds it.
fn builtins() -> &'static [Builtin] {
    let text = std::fs::read_to_string(file("custom_scenes.yaml")).unwrap();
    let list: Vec<_> = entries(&text)
        .unwrap()
        .into_iter()
        .map(|yaml| {
            let scene: Scene = serde_yaml_ng::from_str(&yaml).unwrap();
            Builtin {
                name: scene.name.leak(),
                category: scene.category.leak(),
                rotate: scene.rotate,
                yaml: yaml.leak(),
            }
        })
        .collect();
    list.leak()
}

fn store() -> Store {
    Store::new(builtins(), None).unwrap()
}

fn calendar() -> Calendar {
    Calendar::load(&file("calendar.yaml")).unwrap()
}

/// A valid scene entry.
fn entry(name: &str, more: &str) -> String {
    format!("name: {name:?}\neffect: {{pattern: \"ff0000,000000\"}}\n{more}")
}

#[test]
fn builtins_load_as_in_the_file() {
    let store = store();
    let mut scenes = load_scenes(&file("custom_scenes.yaml")).unwrap();
    for scene in &mut scenes {
        scene.resolve(BULBS).unwrap();
        let ours = store.scene(&scene.name, BULBS).unwrap();
        assert_eq!((&ours.name, &ours.param), (&scene.name, &scene.param));
    }
    let e = store.scene("Nope", BULBS).unwrap_err();
    assert!(e.to_string().contains("Nope"), "{e}");
}

#[test]
fn rotation_is_the_same_as_on_the_mac() {
    let scenes = load_scenes(&file("custom_scenes.yaml")).unwrap();
    let (store, calendar) = (store(), calendar());
    for category in calendar.categories() {
        assert_eq!(
            store.rotation(category),
            calendar.rotation(category, &scenes).unwrap()
        );
    }
    assert!(store.rotation("Halloween").is_empty());
}

#[test]
fn own_scenes_win_whatever_the_case() {
    let mut store = store();
    let old = store.scene("Pong", BULBS).unwrap().param;
    store
        .put(
            "PONG",
            &entry("PONG", "category: Christmas"),
            BULBS,
            &calendar(),
        )
        .unwrap();
    let own = store.scene("pong", BULBS).unwrap();
    assert_eq!(own.name, "PONG");
    assert_ne!(own.param, old);
    // Listed and picked once, as the one that plays.
    let named: Vec<_> = store
        .list()
        .into_iter()
        .filter(|s| s.name.eq_ignore_ascii_case("pong"))
        .collect();
    assert_eq!(named.len(), 1);
    assert!(named[0].own && named[0].category == "Christmas");
    assert!(store.rotation("christmas").contains(&"PONG".to_string()));
    // Removing it brings the built-in one back.
    store.delete("Pong", &calendar()).unwrap();
    assert_eq!(store.scene("pong", BULBS).unwrap().param, old);
}

#[test]
fn put_replaces_whatever_the_case() {
    let mut store = store();
    store
        .put("Mine", &entry("Mine", ""), BULBS, &calendar())
        .unwrap();
    store
        .put("MINE", &entry("MINE", "rotate: false"), BULBS, &calendar())
        .unwrap();
    let own: Vec<_> = store.list().into_iter().filter(|s| s.own).collect();
    assert_eq!(own.len(), 1);
    assert_eq!((own[0].name.as_str(), own[0].rotate), ("MINE", false));
}

#[test]
fn put_refuses_and_changes_nothing() {
    let mut store = store();
    store
        .put("Mine", &entry("Mine", ""), BULBS, &calendar())
        .unwrap();
    let before = store.own_yaml();
    for (yaml, reason) in [
        (entry("Other", ""), "Other"),
        ("name: Mine\neffect: {pattern: \"red\"}".into(), "red"),
        (
            "name: Mine\neffect: {pattern: \"ff0000,00ff00*4\"}".into(),
            "5",
        ),
        (entry("Mine", "param: \"AAAA\""), "both"),
        ("name: Mine\nparam: \"not base64!\"".into(), "effect data"),
        ("name: Mine".into(), "effect"),
        // Misspelled fields: ignoring the first would put a strobe in the rotation.
        (entry("Mine", "rotat: false"), "rotat"),
        (
            "name: Mine\neffect: {pattern: ff0000, sped: 9}".into(),
            "sped",
        ),
        (
            "name: Mine\neffect: {pattern: ff0000, sparkle: {colors: ff0000, dense: 9}}".into(),
            "dense",
        ),
        ("- 1".into(), ""),
        ("\"open".into(), ""),
    ] {
        let r = store.put("Mine", &yaml, BULBS, &calendar()).unwrap_err();
        assert_eq!(r.status, 400, "{yaml}");
        assert!(r.reason.contains(reason), "{yaml}: {}", r.reason);
        assert_eq!(store.own_yaml(), before);
    }
}

#[test]
fn put_full_store_is_507() {
    let mut store = store();
    let long = format!("category: \"{}\"", "x".repeat(4000));
    let mut stored = 0;
    let refusal = loop {
        let name = format!("Big {stored}");
        match store.put(&name, &entry(&name, &long), BULBS, &calendar()) {
            Ok(()) => stored += 1,
            Err(r) => break r,
        }
    };
    // Five of about 4 KB fit in 20 KB.
    assert_eq!((refusal.status, stored), (507, 5));
    assert!(store.own_yaml().len() <= MAX_OWN);
    assert_eq!(store.list().iter().filter(|s| s.own).count(), stored);
}

#[test]
fn a_calendar_category_keeps_a_scene() {
    let mut store = store();
    store
        .put(
            "Pumpkin",
            &entry("Pumpkin", "category: Halloween"),
            BULBS,
            &calendar(),
        )
        .unwrap();
    let text = "{default: Default, days: [{category: Halloween, from: 10-31}]}";
    let calendar = store.check_calendar(text).unwrap();
    let both = |r: &str| r.contains("Pumpkin") && r.contains("Halloween");

    let r = store.delete("pumpkin", &calendar).unwrap_err();
    assert!(r.status == 409 && both(&r.reason), "{r:?}");
    // The same by changing it.
    for more in ["category: Autumn", "category: Halloween\nrotate: false"] {
        let r = store
            .put("Pumpkin", &entry("Pumpkin", more), BULBS, &calendar)
            .unwrap_err();
        assert!(r.status == 409 && both(&r.reason), "{r:?}");
    }
    assert_eq!(store.rotation("Halloween"), ["Pumpkin"]);
    // With another one there, it may go.
    store
        .put(
            "Ghost",
            &entry("Ghost", "category: Halloween"),
            BULBS,
            &calendar,
        )
        .unwrap();
    store.delete("Pumpkin", &calendar).unwrap();
}

#[test]
fn delete_refuses_builtin_and_unknown() {
    let mut store = store();
    let status = |r: Result<(), govee_core::api::Refusal>| r.unwrap_err().status;
    assert_eq!(status(store.delete("Pong", &calendar())), 403);
    assert_eq!(status(store.delete("Nope", &calendar())), 404);
}

#[test]
fn calendar_with_an_empty_category_is_400() {
    let r = store()
        .check_calendar("{default: Default, days: [{category: Halloween, from: 10-31}]}")
        .unwrap_err();
    assert!(r.status == 400 && r.reason.contains("Halloween"), "{r:?}");
    let r =
        store().check_calendar("{default: Default, days: [{category: Christmas, from: 13-01}]}");
    assert!(r.unwrap_err().reason.contains("13-01"));
}

#[test]
fn own_yaml_round_trips() {
    let mut store = store();
    assert_eq!(
        Store::new(builtins(), Some(&store.own_yaml()))
            .unwrap()
            .list()
            .len(),
        builtins().len()
    );
    for (name, more) in [
        ("No", ""),
        ("A \"b\": #1", "rotate: false"),
        ("Noël 🎄", "category: Christmas"),
    ] {
        store
            .put(name, &entry(name, more), BULBS, &calendar())
            .unwrap();
    }
    let again = Store::new(builtins(), Some(&store.own_yaml())).unwrap();
    assert_eq!(again.list(), store.list());
    for s in store.list() {
        assert_eq!(
            again.scene(&s.name, BULBS).unwrap().param,
            store.scene(&s.name, BULBS).unwrap().param
        );
    }
}

#[test]
fn ready_checks_an_unsaved_scene() {
    let scene = |yaml: &str| serde_yaml_ng::from_str::<Scene>(yaml).unwrap();
    assert!(
        !ready(scene(&entry("X", "")), BULBS)
            .unwrap()
            .param
            .is_empty()
    );
    let r = ready(scene("{name: X, effect: {pattern: red}}"), BULBS).unwrap_err();
    assert!(r.status == 400 && r.reason.contains("red"), "{r:?}");
}

/// The YAML reader holds a whole document in memory, and the board has little.
#[test]
fn own_yaml_is_one_document_per_scene() {
    let mut store = store();
    for name in ["One", "Two", "Three"] {
        store
            .put(name, &entry(name, ""), BULBS, &calendar())
            .unwrap();
    }
    let text = store.own_yaml();
    let names: Vec<_> = serde_yaml_ng::Deserializer::from_str(&text)
        .map(|d| govee_core::scene::Scene::deserialize(d).unwrap().name)
        .collect();
    assert_eq!(names, ["One", "Two", "Three"]);
}

#[test]
fn put_too_many_scenes_is_507() {
    let mut store = store();
    for i in 0..MAX_SCENES {
        let name = format!("S{i}");
        store
            .put(&name, &entry(&name, ""), BULBS, &calendar())
            .unwrap();
    }
    let r = store
        .put("More", &entry("More", ""), BULBS, &calendar())
        .unwrap_err();
    assert_eq!(r.status, 507, "{}", r.reason);
    // Changing one is still possible.
    store
        .put("S0", &entry("S0", "rotate: false"), BULBS, &calendar())
        .unwrap();
}
