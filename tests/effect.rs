use std::path::Path;

use base64::Engine;
use govee_ctl::effect::{Effect, Layer, movement, repeat};
use govee_ctl::scene::{Scene, load_scenes};

fn scenes(file: &str) -> Vec<Scene> {
    load_scenes(&Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap()
}

fn find<'a>(all: &'a [Scene], name: &str) -> &'a Scene {
    all.iter().find(|s| s.name == name).unwrap()
}

const RED: [u8; 3] = [0xff, 0, 0];
const WHITE: [u8; 3] = [0xff, 0xff, 0xff];
const GREEN: [u8; 3] = [0, 0xff, 0];
const CANDY_STRIPE_24: &str = "AV8AAAABAAH//wCAFBQBAAAY/wAA/wAA/wAA/////////////wAA/wAA/wAA/////////////wAA/wAA/wAA/////////////wAA/wAA/wAA////////////EADsAACAAA==";

#[test]
fn decode_encode_round_trips_real_scenes() {
    // Govee's library excerpt and our own scenes.
    for s in scenes("tests/data/scenes.yaml")
        .into_iter()
        .chain(scenes("custom_scenes.yaml"))
        .filter(|s| s.scene_type == 2 && !s.param.is_empty())
    {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(&s.param)
            .unwrap();
        let effect = s.effect().unwrap();
        assert_eq!(effect.encode().unwrap(), raw, "{}", s.name);
    }
}

#[test]
fn decode_reads_candy_cane_layers() {
    // Govee's Candy Cane: a background layer and a red/white layer moving 0x14.
    let e = find(&scenes("tests/data/scenes.yaml"), "Candy Cane")
        .effect()
        .unwrap();
    assert_eq!(e.layers.len(), 2);
    let top = &e.layers[1];
    assert_eq!(top.color_ic, 1);
    assert_eq!(top.colors, [RED, WHITE, RED, WHITE, RED, WHITE]);
    assert_eq!(top.in_area_move, [0x14, 0, 252]);
}

#[test]
fn builder_reproduces_our_scenes() {
    let custom = scenes("custom_scenes.yaml");
    let candy = Effect {
        layers: vec![
            Layer::per_bulb(repeat(&[RED, RED, RED, WHITE, WHITE, WHITE], 24).unwrap())
                .moving(movement::SCROLL, 236),
        ],
    };
    // The Candy Stripe that was confirmed on the H705E (24 bulbs).
    assert_eq!(
        Scene::custom("Candy Stripe", &candy).unwrap().param,
        CANDY_STRIPE_24
    );

    // Pong predates the static brightness default: it used an animated one
    // and duration 50.
    let mut pong = Layer::per_bulb(repeat(&[GREEN], 24).unwrap())
        .moving(movement::SCROLL | movement::BOUNCE, 247);
    pong.colors[0] = RED;
    pong.colors[1] = RED;
    pong.brightness = vec![[0xff, 0xff, 0x01, 0x00, 0x32, 0x01]];
    pong.duration = 50;
    let pong = Effect { layers: vec![pong] };
    assert_eq!(
        Scene::custom("Pong", &pong).unwrap().param,
        find(&custom, "Pong").param
    );
}

#[test]
fn repeat_rejects_a_seam() {
    assert!(repeat(&[RED; 5], 24).is_err());
    assert_eq!(repeat(&[RED, WHITE], 4).unwrap(), [RED, WHITE, RED, WHITE]);
}

#[test]
fn decode_rejects_bad_lengths() {
    assert!(Effect::decode(&[]).is_err());
    assert!(Effect::decode(&[1, 50, 0, 0]).is_err()); // truncated layer
    let mut ok = Effect {
        layers: vec![Layer::per_bulb(vec![RED])],
    }
    .encode()
    .unwrap();
    ok.push(0); // trailing byte after the last layer
    assert!(Effect::decode(&ok).is_err());
}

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

#[test]
fn effect_spec_yaml_forms() {
    use govee_ctl::effect::EffectSpec;
    let spec: EffectSpec = serde_yaml_ng::from_str(
        "pattern: 00ff00\nset: {11: ff0000, 12: ff0000}\nmove: 0x11\nspeed: 247\n",
    )
    .unwrap();
    let l = &spec.build(24).unwrap().layers[0];
    assert_eq!(
        (l.colors[10], l.colors[11], l.colors[12]),
        (GREEN, RED, RED)
    );
    assert_eq!(l.in_area_move, [0x11, 0, 247]);

    let named: EffectSpec = serde_yaml_ng::from_str("pattern: ff0000\nmove: bounce\n").unwrap();
    assert_eq!(named.build(4).unwrap().layers[0].in_area_move[0], 0x11);
    let bad: EffectSpec = serde_yaml_ng::from_str("pattern: ff0000\nmove: sideways\n").unwrap();
    assert!(bad.build(4).is_err());
    assert!(EffectSpec::new("ff0000*5").build(24).is_err()); // seam
    assert!(EffectSpec::new("ff00").build(4).is_err()); // not RRGGBB
}

#[test]
fn sparkle_adds_a_random_layer_over_the_pattern() {
    use govee_ctl::effect::EffectSpec;
    let spec: EffectSpec = serde_yaml_ng::from_str(
        "pattern: ff0000*3,000000*3\nmove: scroll\nspeed: 255\n\
         sparkle: {colors: \"ffffff,00ff00\", density: 10}\n",
    )
    .unwrap();
    let e = spec.build(24).unwrap();
    assert_eq!(e.layers.len(), 2);
    assert_eq!(e.layers[0].colors.len(), 24);
    assert_eq!(e.layers[1].colors, [[0xff; 3], [0, 0xff, 0]]);
    // The bytes that sparkled on an H705E.
    let hex: String = e.encode().unwrap()[1 + 1 + e.encode().unwrap()[1] as usize..]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        hex,
        "1d00020a070001ff0003ff000002ff0102ffffff00ff000000ff00008000"
    );
}

/// Each Christmas Insanity scene flashes four times a lap, with red and green.
#[test]
fn christmas_insanity_scenes_keep_the_strobe_rate() {
    let all = scenes("custom_scenes.yaml");
    let set: Vec<_> = all
        .iter()
        .filter(|s| s.name.starts_with("Christmas Insanity "))
        .collect();
    assert_eq!(set.len(), 12);
    for s in set {
        let mut s = s.clone();
        s.resolve(24).unwrap();
        let e = s.effect().unwrap();
        let c = &e.layers[0].colors;
        let starts = (0..24)
            .filter(|&i| c[i] != [0; 3] && c[(i + 23) % 24] == [0; 3])
            .count();
        assert_eq!(starts, 4, "{}", s.name);
        assert_eq!(e.layers[0].in_area_move[2], 255, "{}", s.name);
        assert!(
            c.contains(&[0xff, 0, 0]) && c.contains(&[0, 0xff, 0]),
            "{}",
            s.name
        );
    }
}
