# govee

Control Govee RGBIC lights locally, with no cloud, over the LAN API and
Govee's encrypted Bluetooth protocol. Built on and tested with an H705E
permanent outdoor light kit.

- **A Rust SDK** (`govee_sun` crate): LAN commands, Bluetooth state and control,
  per-segment colours, Govee's scenes, and your own per-bulb effects with
  movement. See [docs/sdk.md](docs/sdk.md).
- **`govee-sun`**, a daemon and CLI that turns the lights on at sunset and off
  at sunrise, plays a scene at sunset, and logs state changes.
- **Documentation** of everything we had to dig out: [docs/](docs/README.md)
  covers the LAN API, the Bluetooth protocol and encryption, the scene effect
  format byte by byte, and the macOS permission details.

## Setup

You need macOS, a Rust toolchain, and Python 3 for the scene fetcher.

```sh
cp config.example.yaml config.yaml          # set your location, IP, Bluetooth name
./fetch_scenes.py H705E scenes.yaml         # your model's built-in scenes (only the model number is sent)
./build.sh                                  # build + sign (see docs/macos.md)
./install-launchd.sh [config.yaml]          # run the daemon at login via launchd
```

In the Govee app, enable **LAN Control**, and set **Number of Segments** to the
strands actually connected. Effects run over the configured length, not the
connected length. Match `segments:` and `strands:` in the config to it.

## Commands

```sh
govee-sun config.yaml status                 # tonight's on/off times
govee-sun config.yaml on                     # or off (LAN)
govee-sun config.yaml run                    # scheduler loop (what launchd runs)
govee-sun config.yaml state                  # power, brightness, mode, bulb count, segment colours (Bluetooth)
govee-sun config.yaml bright 60              # brightness (Bluetooth)
govee-sun config.yaml color 1 255 200 0      # strand 1 (from `strands`) yellow; or "all" or a segment range "3-5"
govee-sun config.yaml scenes                 # list scenes (yours first) with their speed presets
govee-sun config.yaml scene "Candy Stripe"   # play one by name or code; `scene <name> <level>` picks a speed
govee-sun config.yaml play --pattern 'ff0000*3,ffffff*3' --move scroll --speed 236   # try an effect, no file edit
govee-sun make-scene "Stripes" --bulbs 24 --pattern 'ff0000*3,ffffff*3' --move scroll  # print a raw scene entry
```

Bluetooth commands must run from Terminal or launchd, not from another app's
shell (see [docs/macos.md](docs/macos.md)). A segment is 4 bulbs, so a 12-bulb
strand is 3 segments.

## Scenes

`scenes.yaml` holds Govee's library for your model. `custom_scenes.yaml` holds
your own scenes, which are searched first. It ships three examples: **Pong**
(a red pair bouncing on green), **Candy Stripe** (3 red / 3 white scrolling)
and **Middle Red** (static). New schemes need no rebuild. Try one with `play`,
then save it as a readable entry (`effect:` with pattern, move and speed) in
`custom_scenes.yaml` and run it with `scene`. [docs/scenes.md](docs/scenes.md) explains every byte and which
movement flags do what.

## The daemon

- **Sunset and sunrise:** it turns the lights on at sunset and off at sunrise,
  from the latitude and longitude in the config, shifted by
  `on_offset_minutes` / `off_offset_minutes`.
- **Starting during the day:** it leaves the lights alone, and only turns them
  off at sunrise.
- **Reassert:** with `reassert_minutes` > 0 it re-sends "on" that often during
  the night, so lights switched off by an app timer or a power blip come back.
  Set it to 0 to disable.
- **Sunset scene:** `ble: sunset_scene:` plays a scene once each night after the
  sunset "on". If Bluetooth is busy it retries. Restarts and reasserts don't
  replay it, so a scene you pick by hand stays until the next sunset.
- **State log:** with a `ble:` section it reads state over Bluetooth every
  `poll_minutes` and logs each change to `~/Library/Logs/govee-sun.log`.
- **Commands only:** it never needs incoming traffic, so it works with the macOS
  firewall blocking incoming connections.
- **Config changes:** re-run `install-launchd.sh` after changing the config or
  code.
- **Uninstall:** run `launchctl bootout gui/$(id -u)/com.github.govee-sun`, then
  delete `~/Library/LaunchAgents/com.github.govee-sun.plist`.

## govee.py

A quick Python LAN tool (`scan`, `status`, `on`, `off`, `bright`, `color`).
`scan` and `status` need incoming UDP on port 4002.

## License

MIT. The Bluetooth protocol facts come from the MIT-licensed
[govee-ble-local](https://pypi.org/project/govee-ble-local/). Govee's scene data
is not included; `fetch_scenes.py` downloads it.
