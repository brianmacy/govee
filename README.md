# govee

Control Govee lights over the local LAN API (UDP, LAN Control enabled in the Govee app).

## govee-sun (Rust)

Turns the lights on at sunset and off at sunrise, computed from the
latitude/longitude in `config.yaml`. During the night it re-sends "on" every
`reassert_minutes`, so lights that get switched off (app timer, power blip)
come back. It only sends commands, so it works with the macOS firewall set to
block incoming connections.

Setup (macOS, Rust toolchain, Python 3 for the scene fetcher):

```sh
cp config.example.yaml config.yaml          # set your location, IP, Bluetooth name
./fetch_scenes.py H705E scenes.yaml         # your model's built-in scenes
```

In the Govee app, enable LAN Control and set "Number of Segments" to the
strands you have connected; match `segments:` and `strands:` in the config.

```sh
./build.sh                                  # build + sign (see Bluetooth)
cargo run --release -- config.yaml status   # tonight's on/off times
cargo run --release -- config.yaml on       # or off
cargo run --release -- config.yaml run      # scheduler loop
./install-launchd.sh [config.yaml]          # run at login via launchd
```

### Bluetooth (state and segment colours)

With a `ble:` section in the config, govee-sun talks to the controller over
Bluetooth LE: the daemon reads state every `poll_minutes` and logs each change
(so you can see when and from what the lights go off), and two commands use it:

```sh
govee-sun config.yaml state                  # power, brightness, mode, segment colours
govee-sun config.yaml color 1 255 200 0      # strand 1 (from `strands`) yellow
govee-sun config.yaml color 9-17 0 0 255     # a segment range; or "all"
govee-sun config.yaml scenes                 # list built-in scenes
govee-sun config.yaml scene "Christmas Tree" # run one (by name or code)
```

Each segment is 4 lights, so a 12-light strand is 3 segments; `strands:` in
the config maps strand numbers to segment ranges.

Built-in scenes come from `scenes.yaml`, generated from Govee's scene library
with `./fetch_scenes.py H705E scenes.yaml` (only the model number is sent). On
the H705E a scene's effect data must be uploaded (`a3` frames) before the
`33 05 04 <code>` activation; govee-sun does both. `scene <name> <level>` picks
one of the app's speed presets (`scenes` lists how many each has).

Your own scenes go in `custom_scenes.yaml` (same format, found before the
catalogue). What we've confirmed about the effect data is noted at the top of
that file: with 1 bulb per colour the colour list maps onto single bulbs, and
movement flags 0x11 bounce the pattern. Movement spans the controller's
configured length, not just the connected strands: set "Number of Segments"
in the Govee app (device settings) to match what's installed, then `segments:`
and `strands:` in the config. `state` shows the configured bulb count.

Newer Govee controllers only accept encrypted BLE frames (AES-128-ECB + RC4
with a session key from an `e7` handshake). The protocol facts come from the
MIT-licensed [govee-ble-local](https://pypi.org/project/govee-ble-local/);
the tests check our frames against its reference output and against frames
captured from an H705E.

macOS kills a process that uses Bluetooth unless the process itself is the one
asking. The binary embeds `Info.plist` with a Bluetooth usage string, and must be
started by launchd or from Terminal (which then needs Bluetooth permission), not
from inside another app's shell.

macOS ties the Bluetooth permission to the binary's code signature. Build with
`./build.sh` (the installer does): it signs the binary with a stable identity
(`$GOVEE_SIGN_IDENTITY`, or the first code-signing identity in your keychain)
so you approve Bluetooth once instead of after every build.

The first LAN command the daemon sends (at sunset) triggers a second, one-time
prompt for Local Network access; until it's allowed, sends fail with
"No route to host".

Log: `~/Library/Logs/govee-sun.log`. Re-run `install-launchd.sh` after
changing the config or code. To remove:
`launchctl bootout gui/$(id -u)/com.github.govee-sun` and delete
`~/Library/LaunchAgents/com.github.govee-sun.plist`.

Notes:
- If the scheduler starts during the day it leaves the lights alone; it only
  turns them off at sunrise.
- Give each controller a DHCP reservation; the config uses fixed IPs.
- `ble: sunset_scene:` plays a scene (name or code) once each night after the
  sunset "on", retrying while Bluetooth is busy. Restarts and reasserts don't
  replay it, so a scene you pick by hand stays until the next sunset.
- With `reassert_minutes` > 0, switching the lights off at night is undone at
  the next reassert. Set it to 0 to disable.

## govee.py

Quick Python tool for discovery and manual control (`scan`, `status`, `on`,
`off`, `bright`, `color`). `scan` and `status` need incoming UDP on port 4002,
which the macOS firewall's "block all incoming connections" setting drops.

## License

MIT. Govee's scene data is not included; `fetch_scenes.py` downloads it.
