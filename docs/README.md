# Documentation

Everything we had to work out to control a Govee H705E permanent outdoor light
kit directly, with no cloud, written so the next person (or LLM) doesn't have
to hunt for it.

| Document | Covers |
|---|---|
| [lan.md](lan.md) | LAN API: ports, JSON commands, scan and status replies, firewall limits |
| [ble.md](ble.md) | Bluetooth: GATT, frame format, AES/RC4 encryption, handshake, commands, state queries, scene upload, Govee's scene library and speed presets |
| [scenes.md](scenes.md) | RGBIC effect data byte by byte: per-bulb colours, movement flags, speed; writing new scenes |
| [sdk.md](sdk.md) | Using the Rust crate: LAN, `ble::Controller`, building and playing effects |
| [board.md](board.md) | The ESP32-C6 board: setup over USB, commands, its HTTPS API, updates over Wi-Fi, what to do when it does not answer |
| [macos.md](macos.md) | Bluetooth and Local Network permissions, code signing, firewall, launchd |

**Sources:** protocol field names and the encryption come from the
MIT-licensed [govee-ble-local](https://pypi.org/project/govee-ble-local/).
Behaviour (what values do on the device) was confirmed on an H705E. The docs
mark what was confirmed, inferred from Govee's own scenes, or is still unknown.
