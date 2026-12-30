# govee

Control Govee RGBIC lights locally, with no cloud, over the LAN API and
Govee's encrypted Bluetooth protocol. Built on and tested with an H705E
permanent outdoor light kit.

- **A Rust SDK** (`govee_ctl` crate): LAN commands, Bluetooth state and control,
  per-segment colours, Govee's scenes, and your own per-bulb effects with
  movement. See [docs/sdk.md](docs/sdk.md).
- **`govee-ctl`**, a CLI and daemon: power, brightness, colours, scenes and
  effects from the command line; as a daemon, on at sunset and off at sunrise
  (each a setting), a scene at sunset, and a log of state changes.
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
govee-ctl config.yaml status                 # schedule settings and tonight's on/off times
govee-ctl config.yaml on                     # or off (LAN)
govee-ctl config.yaml run                    # scheduler loop (what launchd runs)
govee-ctl config.yaml state                  # power, brightness, mode, bulb count, segment colours (Bluetooth)
govee-ctl config.yaml bright 60              # brightness (Bluetooth)
govee-ctl config.yaml color 1 255 200 0      # strand 1 (from `strands`) yellow; or "all" or a segment range "3-5"
govee-ctl config.yaml scenes                 # list scenes (yours first) with their speed presets
govee-ctl config.yaml scene "Candy Stripe"   # play one by name or code; `scene <name> <level>` picks a speed
govee-ctl config.yaml play --pattern 'ff0000*3,ffffff*3' --move scroll --speed 236   # try an effect, no file edit
govee-ctl make-scene "Stripes" --bulbs 24 --pattern 'ff0000*3,ffffff*3' --move scroll  # print a raw scene entry
govee-ctl config.yaml snapshot lights.jpg    # one frame from the camera (`camera:` section)
govee-ctl config.yaml ptz home               # aim the camera at the lights; also status, move <dp> <dt>, goto <p> <t>
```

Bluetooth commands must run from Terminal or launchd, not from another app's
shell (see [docs/macos.md](docs/macos.md)). A segment is 4 bulbs, so a 12-bulb
strand is 3 segments.

## Scenes

`scenes.yaml` holds Govee's library for your model. `custom_scenes.yaml` holds
your own scenes, which are searched first. It ships examples such as **Pong**
(a red pair bouncing on green), **Candy Stripe** (3 red / 3 white scrolling)
and **Middle Red** (static), plus sets for the holidays:

| Category | Evenings | Scenes |
|---|---|---|
| Christmas | Dec 1-30 | Evergreen & Gold, Retro C9, Candle Glow, Winter Frost, Ruby & Gold, Tree Garland, Midnight Sleigh, Holly Drift, Christmas Insanity 5 (a strobe, see below) |
| New Year's | Dec 31 - Jan 1 | Midnight Toast |
| Easter | Good Friday - Easter Sunday | Easter Pastels |
| Memorial/Veterans Day | Memorial Day weekend, Nov 11 | Quiet Honor |
| 4th of July | Jul 3-5 | Stars & Stripes |
| Ukraine Independence Day | Aug 23-24 | Ukraine Free |
| Fall Harvest | Oct 30 - Nov 1 | Harvest Moon |
| Thanksgiving | Monday - Sunday of its week | Thanksgiving Table |
| Default | every other evening | Flag Lights |

`calendar.yaml` holds those dates. To add a scene to a holiday, give it that
`category:`. To add a holiday, add a line to `calendar.yaml` and at least one
scene with its category. `rotate: false` keeps a scene out of the nightly pick.

New schemes need no rebuild. Try one with `play`,
then save it as a readable entry (`effect:` with pattern, move and speed) in
`custom_scenes.yaml` and run it with `scene`. [docs/scenes.md](docs/scenes.md) explains every byte and which
movement flags do what.

**Epileptic Christmas** is a set of fast random patterns with bright white
bursts: `./epileptic-xmas.sh rotate` shuffles them for two hours, and
`./epileptic-xmas.sh calm` stops it. They stay under 3 flashes a second per
bulb. `./epileptic-xmas.sh strobe` shuffles the **Epileptic Strobe** scenes
instead. **Warning:** those flash 8-9 times a second, which can trigger
seizures. Use them only where people read a warning sign before they can see the
lights. The same warning goes for **Christmas Insanity**, 12 random layouts that
strobe about 9 times a second in pure colours, with random sparkles in all of
them on top. Only number 5 is in the nightly pick; add `rotate: false` to it
to leave strobes out altogether. `./deploy-xmas.sh <user@host>` starts either on another Mac and takes
camera stills.

## Camera

`snapshot` saves one frame from an RTSP camera aimed at the lights, so you (or an
AI assistant) can check a scene without going outside. It needs `ffmpeg` on the
PATH. `ptz` pans and tilts it over ONVIF. Tested with a Tapo C520WS:

1. In the Tapo app, create a Camera Account (gear → Advanced Settings → Camera
   Account) and turn on Me → Tapo Lab → Third-Party Compatibility. RTSP (554)
   and ONVIF (2020) stay closed until both are done and, sometimes, the camera
   has been updated and power-cycled. Privacy Mode must be off.
2. Put the stream URL in a file outside the repo and point `camera:
   credentials_file:` at it:
   ```bash
   mkdir -p ~/.config/govee && printf 'rtsp_url: rtsp://USER:PASS@CAMERA_IP:554/stream1\n' > ~/.config/govee/camera.yaml && chmod 600 ~/.config/govee/camera.yaml
   ```
   `stream1` is full resolution (2560x1440 on the C520WS), `stream2` low.
3. Aim it: `ptz move <dpan> <dtilt>` (steps of 0.1-0.2) and `snapshot` until the
   lights are framed, then copy `ptz status` into `camera: home:`. Set
   `flip: true` if it's mounted upside down.

Errors and logs show the URL as `rtsp://***@...`, never the credentials.

## The daemon

- **Sunset and sunrise:** it turns the lights on at sunset and off at sunrise,
  from the latitude and longitude in the config, shifted by
  `on_offset_minutes` / `off_offset_minutes`. Each is a setting:
  `on_at_sunset: false` or `off_at_sunrise: false` turns that one off (both
  default to true). With both off, `run` only logs state.
- **Starting during the day:** it leaves the lights alone, and only turns them
  off at sunrise.
- **Reassert:** with `reassert_minutes` > 0 it re-sends "on" that often during
  the night, so lights switched off by an app timer or a power blip come back.
  Set it to 0 to disable.
- **Sunset scene:** with `ble: calendar_file:` it plays a scene from the evening's
  category (see [Scenes](#scenes)) once each night after the sunset "on" (so only
  with `on_at_sunset` on). It picks one at random, never the same as the night
  before if the category has others (`last_scene_file:` remembers it across
  restarts). `status` shows tonight's category and the next one. To ignore the
  date, use `sunset_scene:` instead, with one scene or a list. If Bluetooth is busy it retries. Restarts and reasserts don't
  replay it, so a scene you pick by hand stays until the next sunset.
- **State log:** with a `ble:` section it reads state over Bluetooth every
  `poll_minutes` and logs each change to `~/Library/Logs/govee-ctl.log`.
- **Commands only:** it never needs incoming traffic, so it works with the macOS
  firewall blocking incoming connections.
- **Config changes:** re-run `install-launchd.sh` after changing the config or
  code.
- **A Mac without Rust:** clone the repo there, copy a signed
  `target/release/govee-ctl` from a Mac that builds it (delete the old one
  first: macOS kills a signed binary overwritten in place), and run
  `install-launchd.sh`; it installs the copied build. Allow govee-ctl under
  Privacy & Security → Bluetooth on that Mac; the permission follows the path.
- **Bluetooth range:** the Mac must be close enough to connect, not just to see
  the controller. Too far, and reads fail with `connecting: no answer in 15s`.
  `ble: retries:` (default 0) tries each command again that many more times,
  logging each failed try; at the edge of range, 10 gets commands through.
- **Uninstall:** run `launchctl bootout gui/$(id -u)/com.github.govee-ctl`, then
  delete `~/Library/LaunchAgents/com.github.govee-ctl.plist`.

## ESP32 board (in progress)

`firmware/` is for an ESP32-C6 board that will run the lights by itself. It can be
set up, watched and updated over Wi-Fi, and it reads the lights; it doesn't control
them yet. See
[docs/board.md](docs/board.md).

## govee.py

A quick Python LAN tool (`scan`, `status`, `on`, `off`, `bright`, `color`).
`scan` and `status` need incoming UDP on port 4002.

## License

MIT. The Bluetooth protocol facts come from the MIT-licensed
[govee-ble-local](https://pypi.org/project/govee-ble-local/). Govee's scene data
is not included; `fetch_scenes.py` downloads it.
