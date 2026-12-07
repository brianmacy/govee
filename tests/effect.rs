use std::path::Path;

use base64::Engine;
use govee_sun::effect::{Effect, Layer, movement, repeat};
use govee_sun::scene::{Scene, load_scenes};

fn scenes(file: &str) -> Vec<Scene> {
    load_scenes(&Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap()
}

fn find<'a>(all: &'a [Scene], name: &str) -> &'a Scene {
    all.iter().find(|s| s.name == name).unwrap()
}

const RED: [u8; 3] = [0xff, 0, 0];
const WHITE: [u8; 3] = [0xff, 0xff, 0xff];
const GREEN: [u8; 3] = [0, 0xff, 0];

#[test]
fn decode_encode_round_trips_real_scenes() {
    // Govee's library excerpt and our own scenes.
    for s in scenes("tests/data/scenes.yaml")
        .into_iter()
        .chain(scenes("custom_scenes.yaml"))
        .filter(|s| s.scene_type == 2)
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
    assert_eq!(
        Scene::custom("Candy Stripe", &candy).unwrap().param,
        find(&custom, "Candy Stripe").param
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
