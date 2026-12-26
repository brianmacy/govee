use std::net::UdpSocket;
use std::path::Path;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use govee_ctl::{BleConfig, Config, Scheduler, is_night, night_window, pick_scene, set_power};

fn cfg() -> Config {
    Config::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/config.yaml")).unwrap()
}

fn utc(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn date(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

#[test]
fn night_window_matches_published_times() {
    // Washington DC, 2026-12-06: sunset ~16:46 EST, sunrise 12-07 ~07:12 EST.
    let (on, off) = night_window(&cfg(), date("2026-12-06")).unwrap();
    assert!(
        (on - utc("2026-12-06T21:46:00Z")).num_minutes().abs() <= 5,
        "{on}"
    );
    assert!(
        (off - utc("2026-12-07T12:12:00Z")).num_minutes().abs() <= 5,
        "{off}"
    );
}

#[test]
fn is_night_across_midnight() {
    let c = cfg();
    let d = date("2026-12-06");
    assert!(!is_night(&c, utc("2026-12-06T17:00:00Z"), d).unwrap()); // noon EST
    assert!(is_night(&c, utc("2026-12-06T23:00:00Z"), d).unwrap()); // 18:00 EST
    // 02:00 EST on the 7th: covered by the previous evening's window.
    assert!(is_night(&c, utc("2026-12-07T07:00:00Z"), date("2026-12-07")).unwrap());
    assert!(!is_night(&c, utc("2026-12-07T13:00:00Z"), date("2026-12-07")).unwrap());
}

#[test]
fn offsets_shift_window() {
    let mut c = cfg();
    let (on0, off0) = night_window(&c, date("2026-12-06")).unwrap();
    c.on_offset_minutes = -30;
    c.off_offset_minutes = 15;
    let (on, off) = night_window(&c, date("2026-12-06")).unwrap();
    assert_eq!(on0 - on, Duration::minutes(30));
    assert_eq!(off - off0, Duration::minutes(15));
}

#[test]
fn scheduler_transitions_and_reasserts() {
    let t0 = utc("2026-12-06T17:00:00Z");
    let m = |n| t0 + Duration::minutes(n);
    let mut s = Scheduler::new(true, true);
    assert_eq!(s.step(false, t0, 10), None); // daytime start: leave lights alone
    assert_eq!(s.step(true, m(1), 10), Some(true)); // sunset
    assert_eq!(s.step(true, m(5), 10), None);
    assert_eq!(s.step(true, m(11), 10), Some(true)); // reassert
    assert_eq!(s.step(false, m(12), 10), Some(false)); // sunrise
    assert_eq!(s.step(false, m(30), 10), None); // never reassert off

    let mut s = Scheduler::new(true, true);
    assert_eq!(s.step(true, t0, 0), Some(true)); // nighttime start turns on
    assert_eq!(s.step(true, m(60), 0), None); // reassert disabled
}

#[test]
fn scheduler_retries_failed_send() {
    let t0 = utc("2026-12-06T17:00:00Z");
    let mut s = Scheduler::new(true, true);
    s.step(true, t0, 0);
    assert_eq!(s.step(false, t0, 0), Some(false));
    s.retry();
    assert_eq!(s.step(false, t0, 0), Some(false));
    assert_eq!(s.step(false, t0, 0), None);
}

#[test]
fn sunset_scene_due_only_at_sunset() {
    let t0 = utc("2026-12-06T17:00:00Z");
    let m = |n| t0 + Duration::minutes(n);
    let mut s = Scheduler::new(true, true);
    s.step(true, t0, 10); // restart at night: leave the current scene alone
    assert!(!s.scene_due());
    s.step(false, m(1), 10);
    s.step(true, m(2), 10); // sunset
    assert!(s.scene_due());
    s.step(true, m(3), 10); // still due until played (e.g. Bluetooth busy)
    assert!(s.scene_due());
    s.scene_played();
    s.step(true, m(20), 10); // reassert doesn't replay it
    assert!(!s.scene_due());
    s.step(false, m(30), 10);
    s.step(true, m(40), 10); // next sunset
    s.step(false, m(50), 10); // unplayed by sunrise: dropped
    assert!(!s.scene_due());
}

/// Loads the test config with its `sunset_scene` line swapped for `line`.
fn load_with_sunset_scene(line: &str) -> anyhow::Result<Config> {
    let dir = std::env::temp_dir().join(format!(
        "govee-ctl-test-{}-{}",
        std::process::id(),
        line.len()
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

#[test]
fn sunset_scene_must_exist() {
    assert_eq!(cfg().ble.unwrap().sunset_scene, ["Pong"]);
    let err = load_with_sunset_scene("sunset_scene: Nope").unwrap_err();
    assert!(format!("{err:#}").contains("sunset_scene"), "{err:#}");
    let err = load_with_sunset_scene("sunset_scene: [Pong, Nope]").unwrap_err();
    assert!(format!("{err:#}").contains("Nope"), "{err:#}");
}

#[test]
fn sunset_scene_takes_a_list() {
    let c = load_with_sunset_scene("sunset_scene: [Pong, \"Holly Drift\", Retro C9]").unwrap();
    assert_eq!(
        c.ble.unwrap().sunset_scene,
        ["Pong", "Holly Drift", "Retro C9"]
    );
}

#[test]
fn calendar_picks_the_rotation() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("calendar.yaml");
    let line = format!("calendar_file: {}", file.display());
    let b = load_with_sunset_scene(&line).unwrap().ble.unwrap();
    let on = |d: &str| b.rotation(date(d)).unwrap();
    let christmas = on("2026-12-30");
    assert!(christmas.contains(&"Holly Drift".to_string()));
    assert!(!christmas.contains(&"Christmas Insanity 1".to_string()));
    assert_eq!(on("2026-12-31"), ["Midnight Toast"]);
    assert_eq!(on("2027-01-02"), ["Flag Lights"]);

    // Not both ways of choosing at once.
    let both = format!("sunset_scene: Pong\n  {line}");
    let e = format!("{:#}", load_with_sunset_scene(&both).unwrap_err());
    assert!(
        e.contains("calendar_file") && e.contains("sunset_scene"),
        "{e}"
    );
}

#[test]
fn calendar_category_without_scenes_is_refused_at_start() {
    let file = std::env::temp_dir().join(format!("govee-calendar-{}.yaml", std::process::id()));
    std::fs::write(
        &file,
        "{default: Default, days: [{category: Halloween, from: 10-31}]}",
    )
    .unwrap();
    let r = load_with_sunset_scene(&format!("calendar_file: {}", file.display()));
    std::fs::remove_file(&file).unwrap();
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("Halloween"), "{e}");
}

#[test]
fn pick_scene_never_repeats_last_night_and_covers_the_rest() {
    for last in 0..4 {
        let picks: Vec<usize> = (0..12).map(|r| pick_scene(4, Some(last), r)).collect();
        assert!(!picks.contains(&last), "{last}: {picks:?}");
        for i in (0..4).filter(|&i| i != last) {
            assert!(picks.contains(&i), "{last}: {picks:?}");
        }
    }
    // First night: any scene; one scene: always it.
    let first: Vec<usize> = (0..8).map(|r| pick_scene(4, None, r)).collect();
    assert!((0..4).all(|i| first.contains(&i)));
    assert!((0..5).all(|r| pick_scene(1, Some(0), r) == 0));
    // A stale index (list shortened) is ignored.
    assert!((0..5).all(|r| pick_scene(2, Some(7), r) < 2));
}

/// A restarted daemon must still know last night's scene.
#[test]
fn last_scene_survives_a_restart() {
    let file = std::env::temp_dir().join(format!("govee-last-scene-{}.yaml", std::process::id()));
    let load = |list: &str| {
        let line = format!(
            "sunset_scene: [{list}]\n  last_scene_file: {}",
            file.display()
        );
        load_with_sunset_scene(&line).unwrap().ble.unwrap()
    };
    let before = load("Pong, Holly Drift, Retro C9");
    assert_eq!(before.last_scene().unwrap(), None); // first ever night
    before
        .save_last_scene(before.scene("holly drift").unwrap())
        .unwrap();

    let after = load("Pong, Holly Drift, Retro C9");
    assert_eq!(after.last_scene().unwrap().as_deref(), Some("Holly Drift"));
    let list = |b: &BleConfig| b.rotation(date("2026-12-06")).unwrap();
    let last = after.last_in(&list(&after)).unwrap();
    assert_eq!(last, Some(1));
    assert!((0..9).all(|r| pick_scene(3, last, r) != 1));
    // Found by name after the list is reordered; ignored once dropped from it.
    let b = load("Holly Drift, Pong");
    assert_eq!(b.last_in(&list(&b)).unwrap(), Some(0));
    let b = load("Pong, Retro C9");
    assert_eq!(b.last_in(&list(&b)).unwrap(), None);

    std::fs::write(&file, "[not, a, name]").unwrap();
    assert!(after.last_scene().is_err());
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn set_power_sends_lan_api_json() {
    let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
    rx.set_read_timeout(Some(StdDuration::from_secs(2)))
        .unwrap();
    let mut c = cfg();
    c.devices = vec!["127.0.0.1".parse().unwrap()];
    c.port = rx.local_addr().unwrap().port();
    c.brightness = Some(80);
    let tx = UdpSocket::bind("127.0.0.1:0").unwrap();

    let mut buf = [0u8; 256];
    let mut recv = || {
        let n = rx.recv(&mut buf).unwrap();
        String::from_utf8(buf[..n].to_vec()).unwrap()
    };
    set_power(&tx, &c, true).unwrap();
    assert_eq!(recv(), r#"{"msg":{"cmd":"turn","data":{"value":1}}}"#);
    assert_eq!(
        recv(),
        r#"{"msg":{"cmd":"brightness","data":{"value":80}}}"#
    );
    set_power(&tx, &c, false).unwrap();
    assert_eq!(recv(), r#"{"msg":{"cmd":"turn","data":{"value":0}}}"#);
}

#[test]
fn strand_masks_from_config() {
    let c = cfg();
    let b = c.ble.as_ref().unwrap();
    assert_eq!(b.segment_mask("1").unwrap(), 0b111);
    assert_eq!(b.segment_mask("2").unwrap(), 0b111_000);
    assert_eq!(b.segment_mask("all").unwrap(), 0b111_111);
    assert_eq!(b.segment_mask("3-4").unwrap(), 0b11000);
    assert_eq!(
        b.segment_mask("3").unwrap_err().to_string(),
        "no strand 3 in config (have 2)"
    );
    assert!(b.segment_mask("0").is_err());
    assert!(b.segment_mask("5-6").is_err());
    assert!(b.segment_mask("x").is_err());
}

#[test]
fn scenes_from_scenes_file() {
    let c = cfg();
    let b = c.ble.as_ref().unwrap();
    let tree = b.scene("christmas tree").unwrap();
    assert_eq!(tree.code, 11272);
    assert_eq!(b.scene("11272").unwrap().name, "Christmas Tree");
    let (data, comm) = tree.upload(None).unwrap().unwrap();
    assert_eq!(comm, 2);
    assert_eq!(&data[..4], &[0x03, 0x26, 0x00, 0x00]);
    assert!(b.scene("nope").is_err());
}

#[test]
fn scene_speed_presets_set_effect_fields() {
    use base64::Engine;
    let c = cfg();
    let b = c.ble.as_ref().unwrap();
    let raw = |s: &govee_ctl::Scene| {
        base64::engine::general_purpose::STANDARD
            .decode(&s.param)
            .unwrap()
    };

    // Christmas: raw data holds the slowest presets (moveIn 239/242, moveAll 221).
    let xmas = b.scene("Christmas").unwrap();
    assert_eq!(xmas.speed_levels(), 3);
    let orig = raw(xmas);
    let diff = |level| {
        let (d, _) = xmas.upload(level).unwrap().unwrap();
        orig.iter()
            .zip(&d)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, (a, b))| (i, *a, *b))
            .collect::<Vec<_>>()
    };
    // Default (index 1): exactly the three movement bytes change.
    assert_eq!(
        diff(None),
        vec![(38, 239, 249), (74, 242, 249), (77, 221, 234)]
    );
    assert_eq!(
        diff(Some(2)),
        vec![(38, 239, 252), (74, 242, 252), (77, 221, 247)]
    );
    assert_eq!(diff(Some(0)), vec![]);
    assert_eq!(diff(Some(9)), diff(Some(2))); // clamped to the fastest

    // Candy Cane: raw is already at its default; colour speed + brightness presets.
    let cane = b.scene("Candy Cane").unwrap();
    assert_eq!(cane.upload(None).unwrap().unwrap().0, raw(cane));

    // Christmas Tree has no speed presets.
    assert_eq!(b.scene("Christmas Tree").unwrap().speed_levels(), 0);
}

#[test]
fn custom_scenes_load_before_catalogue() {
    let c = cfg();
    let b = c.ble.as_ref().unwrap();
    let s = b.scene("middle red").unwrap();
    assert_eq!(s.category, "Custom");
    // 24 colours, one per bulb: bulbs 11 and 12 (0-based) red.
    let (data, comm) = s.upload(None).unwrap().unwrap();
    assert_eq!(comm, 2);
    let colours = &data[2 + 16..2 + 16 + 24 * 3];
    let red: Vec<usize> = colours
        .chunks(3)
        .enumerate()
        .filter(|(_, c)| c == &[255, 0, 0])
        .map(|(i, _)| i)
        .collect();
    assert_eq!(red, vec![11, 12]);
    assert!(b.scene("Christmas").is_ok()); // catalogue still loaded
}

#[test]
fn scheduler_honours_disabled_directions() {
    let t0 = utc("2026-12-06T17:00:00Z");
    let m = |n| t0 + Duration::minutes(n);

    // Off at sunrise only: never sends "on", and no sunset scene.
    let mut s = Scheduler::new(false, true);
    assert_eq!(s.step(false, t0, 10), None);
    assert_eq!(s.step(true, m(1), 10), None); // sunset
    assert!(!s.scene_due());
    assert_eq!(s.step(true, m(20), 10), None); // no reassert either
    assert_eq!(s.step(false, m(30), 10), Some(false)); // sunrise

    // On at sunset only: never sends "off".
    let mut s = Scheduler::new(true, false);
    assert_eq!(s.step(false, t0, 10), None);
    assert_eq!(s.step(true, m(1), 10), Some(true));
    assert!(s.scene_due());
    assert_eq!(s.step(false, m(30), 10), None); // sunrise
    assert_eq!(s.step(true, m(40), 10), Some(true)); // next sunset

    // Neither: nothing is ever sent.
    let mut s = Scheduler::new(false, false);
    for (n, night) in [(0, false), (1, true), (20, true), (30, false)] {
        assert_eq!(s.step(night, m(n), 10), None);
    }
}

#[test]
fn on_off_settings_default_to_true() {
    let c = cfg();
    assert!(c.on_at_sunset && c.off_at_sunrise);
    let c: Config =
        serde_yaml_ng::from_str("latitude: 1\nlongitude: 2\ndevices: [10.0.0.1]\n").unwrap();
    assert!(c.on_at_sunset && c.off_at_sunrise);
}

#[test]
fn ble_retries_default_to_none_and_can_be_set() {
    assert_eq!(cfg().ble.unwrap().retries, 0);
    let c = load_with_sunset_scene("sunset_scene: Pong\n  retries: 10").unwrap();
    assert_eq!(c.ble.unwrap().retries, 10);
}

// What the Bluetooth reference data gives for 24 bulbs (as in core/tests/effect.rs).
const CANDY_STRIPE_24: &str = "AV8AAAABAAH//wCAFBQBAAAY/wAA/wAA/wAA/////////////wAA/wAA/wAA/////////////wAA/wAA/wAA/////////////wAA/wAA/wAA////////////EADsAACAAA==";

#[test]
fn readable_effect_scene_builds_for_config_bulbs() {
    // tests/data/config.yaml: 6 segments = 24 bulbs, loading custom_scenes.yaml.
    let cfg = govee_ctl::Config::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/config.yaml"),
    )
    .unwrap();
    let b = cfg.ble.as_ref().unwrap();
    let s = b.scene("candy stripe").unwrap();
    assert_eq!(
        (s.code, s.scene_type, s.category.as_str()),
        (11312, 2, "Custom")
    );
    assert_eq!(s.param, CANDY_STRIPE_24);

    // The same spec scales: 36 bulbs gives 6 periods instead of 4.
    let mut s = s.clone();
    s.param.clear();
    s.resolve(36).unwrap();
    assert_eq!(s.effect().unwrap().layers[0].colors.len(), 36);
}
