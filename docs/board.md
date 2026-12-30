# The ESP32 light board

A Seeed Studio XIAO ESP32C6 near the lights that can run them by itself: a scene
from the calendar at sunset, off at sunrise. It also does what you ask over HTTPS
and updates over Wi-Fi.

It leaves the nights alone until you set `nightly: true`, because only one thing
should run the lights. Stop the daemons on your computers first.

A 3D-printable case is in [case/](../case/README.md).

## Set it up, once, over USB

You need ESP-IDF's tools (the first build fetches them), `espflash`, and the Rust
toolchain in `firmware/rust-toolchain.toml` with `rust-src`.

1. Add the `board:` section from `config.example.yaml` to your `config.yaml`.
2. Run `govee-ctl config.yaml board setup`. It creates the credentials file with a
   new token and certificate. Type your 2.4 GHz Wi-Fi name and password into it.
3. Plug the board in and run `firmware/flash.sh --setup config.yaml`.
4. Look for `on Wi-Fi at <address>` in `espflash monitor`. Put that address in the
   credentials file, and reserve it for the board in your router (it appears there
   as `govee-board`).

After that the board only needs power.

**Where to put it:** close to the lights' controller, with Wi-Fi. `board status`
shows both signals. Bluetooth at -50 dBm worked at almost every first try; at
-80 dBm only about half the tries did, so each read is tried up to 12 times.

## Use it

| Command | Does |
|---|---|
| `status` | Version, time, next night, last scene, the lights when last read, signals, memory, last error |
| `log` | The latest 100 events since the start, and why it crashed if it did |
| `on`, `off` | Switches the lights. At night, `off` holds until the next sunset |
| `bright <1-100>` | Sets the brightness |
| `play <name>` | Plays one of the board's scenes until the next sunset |
| `scenes` | Lists the board's scenes and tonight's rotation |
| `push <name>` | Sends a scene from `custom_scenes_file`, to keep; it replaces a built-in one of that name |
| `remove <name>` | Removes a scene that was sent |
| `calendar [file]` | Shows the calendar, or replaces it |
| `settings [file]` | Shows the settings, or replaces them |
| `update <file>` | Sends new firmware and sees it through its trial |

Each is `govee-ctl config.yaml board <command>`. To hand the nights to the board,
save what `settings` prints, change `nightly` to `true` and send the file back.

They work from any Mac that has `govee-ctl`, the config with the files it names,
and the credentials file (mode 600). The firmware file holds no private details,
so building it and sending it can happen on different Macs.

Your scenes and Govee's library are built into the firmware. The board takes up to
64 more, 20 KB in all, and requests of up to 16 KB and 200 parts (about 15 calendar
lines): its memory is small.

## If it does not answer

1. Wait a minute: it may be restarting, or busy with the lights over Bluetooth.
2. Check that it has power and that `address` in the credentials file is still its
   address in your router.
3. Unplug it for a few seconds. It carries on with the night where it was.
4. Connect it over USB and run `espflash monitor` to read what it says.
5. `firmware/flash.sh` writes the firmware again and keeps the settings and scenes.

Until it is back, `govee-ctl config.yaml on` and `off` still switch the lights over
Wi-Fi.

## At night

- At sunset it plays a scene from the evening's category, never last night's.
- Every `reassert_minutes` it checks that the lights are still on, and turns them
  on if not, unless they were switched off with `board off`.
- If Bluetooth fails for `fallback_minutes`, it turns the lights on over Wi-Fi and
  keeps trying to load the scene.
- After a restart or a power cut it carries on where it was.

## Update it over Wi-Fi

```bash
firmware/build.sh
govee-ctl config.yaml board update firmware/target/riscv32imac-esp-espidf/release/govee-board.bin
```

The new version goes to the spare slot and starts on trial. It stays only once
it has answered a request with the right token, which `board update` sends, and
has read the lights over Bluetooth. If it crashes, loses power, or hasn't done
both within 10 minutes, the board returns to the old version, so the lights'
controller must have power during an update. A damaged, cut-off or wrong file is refused
and nothing changes.

The partition table, the bootloader and the credentials can only be changed over USB.

## The API

What `govee-ctl board` uses, for your own programs. HTTPS on port 443, with
`Authorization: Bearer <token>` in every request. Requests carry YAML (so JSON works
too) and replies are JSON; a refusal is `{"error": "<reason>"}`.

| Request | Body | Does |
|---|---|---|
| `GET /api/status` | | The board's state, as `board status` shows it |
| `GET /api/log` | | Recent events, newest last |
| `GET /api/scenes` | | Every scene, and tonight's rotation |
| `PUT /api/scenes/<name>` | An entry as in `custom_scenes.yaml` | Saves a scene |
| `DELETE /api/scenes/<name>` | | Removes a scene that was sent |
| `GET`, `PUT /api/calendar` | As `calendar.yaml` | Which category plays when |
| `POST /api/play` | `{"scene": "Retro C9"}`, or a scene's entry | Plays a stored scene, or one in the request to try it |
| `POST /api/power` | `{"on": true}` | Lights on or off |
| `POST /api/brightness` | `{"brightness": 60}` | 1-100 |
| `GET`, `PUT /api/settings` | As `board settings` prints | The settings, never the secrets |
| `POST /api/update` | The firmware file | New firmware, on trial |

`play`, `power` and `brightness` answer once the lights have confirmed, which can
take a minute or two. Two connections fit at a time.

## Security

Only HTTPS, only with the token, and `govee-ctl` accepts only this board's own
certificate. Someone holding the board can read the Wi-Fi password and token out of
it over USB, so keep it out of reach. How to replace them: [SECURITY.md](../SECURITY.md).
