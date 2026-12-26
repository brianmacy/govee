# Writing scenes for the H705E

This is the reference for writing your own effects: per-bulb colours, scrolling,
bouncing. It is written so a person or an LLM can make a new scene without
having to repeat our experiments. Field names come from the MIT-licensed
[govee-ble-local](https://pypi.org/project/govee-ble-local/) spec. What each
value *does* was worked out on an H705E with 2 strands (24 bulbs) and is marked
**confirmed**, **inferred** (from Govee's own scenes) or **unknown**.

## How a scene plays

1. govee-ctl uploads the scene's effect data over Bluetooth in `a3` frames.
2. It then activates the scene with `33 05 04 <code LE>`.

The H705E plays the uploaded data, whatever the code is (confirmed). Custom
scenes reuse Govee's "Swing" code, 11312.

## Quick start (no code, no rebuild)

Try an effect straight away. It's sized to the config's bulb count
(`segments:` × 4):

```sh
govee-ctl config.yaml play --pattern 'ff0000*3,ffffff*3' --move scroll --speed 236
```

To keep it, add a readable entry to `custom_scenes.yaml`. Scene files are read
each time govee-ctl runs, so a new scheme never needs a rebuild or a new
binary:

```yaml
  - name: "Candy Stripe"
    effect:
      pattern: "ff0000*3,ffffff*3"   # RRGGBB colours, *N repeats, repeated along the lights
      set: {11: ff0000}              # optional single-bulb overrides (bulb from 0)
      move: scroll                   # static scroll bounce scroll-reverse enter-exit wipe enter-exit-reverse, or flags (0x10)
      speed: 236                     # 0-255, higher is faster (default 236)
```

Then run `govee-ctl config.yaml scene "Candy Stripe"`, or set it as
`sunset_scene:`. A `category:` from `calendar.yaml` puts it in that holiday's
nightly pick, unless it also has `rotate: false`. `code` (default 11312) and `type` (default 2) can be left out.
A misspelled field is an error.
The entry is built for the configured bulb count when it loads, so it still fits
after you add strands, as long as the pattern's period divides the new count.
`govee-ctl config.yaml state` shows what's playing and the configured bulb
count.

`sparkle: {colors: "ff0000,00ff00,ffffff", density: 10}` adds a second layer: the
controller keeps lighting random bulbs in random picks from those colours, and
the pattern shows between them. Density 5 is sparse; 20 covers 24 bulbs. Its
bytes are a sped-up version of Govee's Fireworks: mode 2, with the density as the
high byte of mode_param (the low byte's meaning is unknown).

For a raw entry instead (base64 `param`), `govee-ctl make-scene <name> --bulbs N`
takes the same options and prints one.

The command-line options match the YAML fields: `--pattern`, `--set I=RRGGBB`
(repeatable), `--move` and `--speed`. From Rust, use `effect::EffectSpec` or build
an `effect::Effect`; see [sdk.md](sdk.md).
Both are tested to reproduce the shipped Candy Stripe and Pong byte for byte,
so use them rather than hand-encoding.

The decoder (`effect::Effect::decode`) gives the same fields as govee-ble-local's
parser on all 301 layers of the H705E's 113 library scenes. It's a reliable
way to study Govee's own scenes: `cargo run --example dump_scenes -- scenes.yaml`.

## The scene entry

```yaml
- name: "Candy Stripe"   # what you type after `scene`
  category: "Custom"
  code: 11312            # activation code (Swing); any type-2 code works
  type: 2                # 2 = RGBIC effect data, uploaded before activation
  param: "AV8AAAAB..."   # base64 of the effect data below
```

`custom_scenes.yaml` is searched before `scenes.yaml`, so a custom scene's name
overrides a built-in scene's.

## Effect data (type 2)

```
[layer count] then for each layer: [record length] [record]
```

Our scenes use 1 layer. Govee's scenes stack up to 4 or 5 layers, for example
a background layer plus a moving layer. A record is laid out like this; offsets
are within the record:

| Offset | Field | Our value | Meaning |
|---|---|---|---|
| 0 | style | `00` | unknown; Govee's scenes use 0x00–0x60 |
| 1 | mode | `00` | unknown |
| 2–3 | mode_param (BE) | `00 01` | unknown |
| 4 | bright_algo | `00` | unknown |
| 5 | n_bright | `01` | number of 6-byte brightness effects that follow |
| 6.. | brightness effect ×n | `ff ff 00 80 14 14` | max, min, algorithm, params; this is the static form from Govee's Candy Cane (inferred) |
| … | color_ic | `01` | **confirmed**: 1 maps the colour list one-to-one onto bulbs, from bulb 0 (Govee uses 0–3) |
| … | speed | `00` | colour-change speed (inferred) |
| … | duration | `00` | unknown; 0 and 50 behave the same for a scroll |
| … | n_colors | `18` (24) | number of colours |
| … | colours | `rr gg bb` ×n | one per bulb with color_ic 1 |
| … | in_area_move | `flags p_c p_d` | movement of the pattern (below) |
| … | area_move | `00 00 80 00` | flags, p_c, p_d, p_e; we leave this off |

The record length byte must match the record. govee-ctl reports an upload
error if the controller's ack status is non-zero.

### in_area_move flags

govee-ble-local says the byte packs a "can move" bit (0x10) and an "order"
value in the low bits. On the H705E:

| Flags | Effect | Status |
|---|---|---|
| `00` | static | confirmed |
| `10` | scrolls one way and wraps round, continuously | confirmed |
| `12` | 0x02 reverses the direction | confirmed (with 0x16) |
| `14` | 0x04 = enter/exit: the pattern runs off the end, leaving the bulbs dark, then refills | confirmed |
| `11` | bounces back and forth (Pong) | confirmed |
| `15` | one-way wipe | confirmed |
| `13`, `16`, `17` | used by Govee's scenes (Fire uses 0x17) | `16` = reversed `14`; the others are unknown |

`p_d` is the move speed: higher is faster. 236 is a calm scroll and 247 a
brisk bounce (confirmed). Govee's speed presets range over about 220–252. The top
of the range is steep. Measured by camera on 24 bulbs:

| Speed | Bulbs per second |
|---|---|
| 247 | 5.7 |
| 250 | 8.4 |
| 252 | 13 |
| 254 | 26 |
| 255 | 52 |

Each bulb flashes (bulbs per second ÷ pattern length) × bright bursts per
pattern times a second. More than 3 a second can trigger seizures.

`p_c` is usually 0; a few Govee scenes use 1 or 3 (unknown).

## Rules that matter

- **Bulb count:** the controller animates over its *configured* length. That is
  the Govee app's "Number of Segments" × 4 bulbs, not the strands actually
  connected. With the wrong setting, a bounce wraps across missing strands and
  looks like several pairs. Set it in the app, then make the colour list exactly
  that long.
- **Seamless wrap:** for a wrapping scroll, the pattern's period must divide the
  bulb count (3+3 = 6 divides 24). Otherwise a seam shows up, such as 3 red
  next to 1 white.
- **One Bluetooth connection:** the controller takes one connection at a time.
  If the Govee app is connected, uploads fail with a disconnect; retry.
- **Built-in scenes are examples:** `./fetch_scenes.py <SKU> scenes.yaml`
  downloads Govee's library. Decoding its `param`s is how most of the above
  was found.

## Examples (in custom_scenes.yaml)

| Scene | `play` / `make-scene` options |
|---|---|
| Middle Red | `--pattern 00ff00 --set 11=ff0000 --set 12=ff0000` (static) |
| Pong | `--pattern 'ff0000*2,00ff00*22' --move 0x11 --speed 247` (the saved copy also has an older animated brightness effect and duration 50; `tests/effect.rs` builds it exactly) |
| Candy Stripe | `--pattern 'ff0000*3,ffffff*3' --move 0x10 --speed 236` |

All are built with `--bulbs 24`.
