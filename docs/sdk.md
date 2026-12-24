# Using the Rust SDK

The crate (`govee_ctl`) is a library as well as the `govee-ctl` daemon. Run
`cargo doc --open` for the API reference. The protocols behind it are described
in [lan.md](lan.md), [ble.md](ble.md) and [scenes.md](scenes.md).

```toml
[dependencies]
govee-ctl = { git = "https://github.com/brianmacy/govee" }
tokio = { version = "1", features = ["rt", "macros"] }
```

| Module | What it does |
|---|---|
| `lan` | LAN API: `turn`, `brightness`, `color`, `color_temp`, `scan`, `status` |
| `ble` | Bluetooth: `Controller` (state, power, brightness, segment colours, scenes, effects), plus the frame builders and crypto underneath |
| `effect` | Build and decode RGBIC effect data: `Effect`, `Layer`, `movement`, `repeat` |
| `scene` | Scene files: `load_scenes`, `Scene::custom`, `Scene::upload` with speed presets |
| `camera` | RTSP snapshots via ffmpeg: `Camera::load`, `Camera::snapshot`, `Camera::onvif`, `redact` |
| `onvif` | Pan/tilt over ONVIF (WS-Security digest login): `Onvif::profile`, `status`, `relative_move`, `absolute_move` |
| `config`, `schedule` | The daemon's config and sunset/sunrise logic |

## LAN

```rust
use std::net::UdpSocket;
use govee_ctl::lan;

let sock = UdpSocket::bind("0.0.0.0:0")?;
let light = "192.168.1.50:4003".parse()?;
lan::turn(&sock, light, true)?;
lan::brightness(&sock, light, 80)?;
lan::color(&sock, light, lan::Rgb { r: 255, g: 120, b: 0 })?;
// Needs incoming UDP on port 4002 (see lan.md):
let status = lan::status("192.168.1.50".parse()?, std::time::Duration::from_secs(2))?;
```

## Bluetooth

Each `Controller` call scans, connects, handshakes, runs its frames and
disconnects. The device takes one connection at a time, so this leaves it free
for the Govee app. Keep one `Controller` for the life of a long-running program,
on one tokio runtime: it reuses its Bluetooth adapter, and btleplug never ends an
adapter's thread, so making a new `Controller` per command leaks them.

```rust
use std::time::Duration;
use govee_ctl::ble::Controller;

let lights = Controller::new("Govee_H705E", Duration::from_secs(30));
let state = lights.state(6).await?;          // 6 segments = 24 bulbs
println!("{state}");                          // on brightness 100% scene 11312; 24 bulbs in 6 sections; ...
lights.set_brightness(60).await?;
lights.set_segment_color(0b000111, [255, 200, 0]).await?;  // segments 0-2 (strand 1)
```

For a command the API doesn't wrap, build frames and use
`Controller::exchange` with `ble::Step`s. The plaintext frame, encryption and
reply matching are handled for you.

## Effects (per-bulb patterns and movement)

```rust
use govee_ctl::effect::{Effect, Layer, movement, repeat};

const RED: [u8; 3] = [255, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];

let stripe = repeat(&[RED, RED, RED, WHITE, WHITE, WHITE], 24)?;   // must divide the bulb count
let effect = Effect { layers: vec![Layer::per_bulb(stripe).moving(movement::SCROLL, 236)] };
lights.play_effect(&effect).await?;
```

`effect::EffectSpec` is the same description as the readable scene entries: a
pattern string, overrides, a movement name and a speed. Use `EffectSpec::build(bulbs)`
to get an `Effect`. To change schemes without rebuilding, keep them in a scene file
and load it with `scene::load_scenes` plus `Scene::resolve(bulbs)`, as govee-ctl does.
`examples/candy_stripe.rs` is a complete program. `Effect::decode` reads
any type-2 scene's effect data. `examples/dump_scenes.rs` prints every layer of a
scene file. To save an effect for the `scene` command, use
`Scene::custom(name, &effect)?.to_yaml()` (or `govee-ctl make-scene`) and add
the result to `custom_scenes.yaml`.

## Platform notes

The Bluetooth stack is [btleplug](https://crates.io/crates/btleplug) (macOS,
Linux, Windows). This SDK has only been run on macOS. There, a binary using
Bluetooth needs an embedded usage string and the right launch context. Copy
this repo's `build.rs` and `Info.plist` (see [macos.md](macos.md)).
