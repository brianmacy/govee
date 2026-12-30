# LAN API

Govee's local API: JSON over UDP. Turn on "LAN Control" for the device in the
Govee Home app. The Rust implementation is `core/src/lan.rs`, and `govee.py` is a
small Python equivalent.

## Ports

| Direction | Address | Port | Used for |
|---|---|---|---|
| to devices | multicast `239.255.255.250` | 4001 | `scan` |
| to this host | your IP | 4002 | replies to `scan` and `devStatus` |
| to a device | its IP | 4003 | commands |

There is no TCP and no acknowledgement. Commands need nothing back, so they
work from behind any firewall. **Replies are incoming UDP to port 4002.**
macOS's firewall setting "Block all incoming connections" drops them, and so
does any firewall without an exception. Then `scan` and `devStatus` time out
even though commands work. Use Bluetooth ([ble.md](ble.md)) to read state in
that case, as govee-ctl does.

Give each device a DHCP reservation, because the LAN API has no names.

## Messages

Every message, both ways, is `{"msg":{"cmd":"<cmd>","data":{…}}}`.

| `cmd` | `data` | Effect |
|---|---|---|
| `scan` | `{"account_topic":"reserve"}` | sent to the multicast group; each device replies |
| `turn` | `{"value":1}` / `{"value":0}` | on / off |
| `brightness` | `{"value":1-100}` | brightness |
| `colorwc` | `{"color":{"r":..,"g":..,"b":..},"colorTemInKelvin":0}` | whole-device colour; give a kelvin value instead for white |
| `devStatus` | `{}` | asks for status; the reply goes to port 4002 |

**`scan` reply** (example values):

```json
{"msg":{"cmd":"scan","data":{"ip":"192.168.1.50","device":"1F:80:C5:32:32:36:72:4E",
 "sku":"H705E","bleVersionHard":"3.01.01","bleVersionSoft":"1.03.01",
 "wifiVersionHard":"1.00.10","wifiVersionSoft":"1.02.03"}}}
```

**`devStatus` reply** (an H705E showing 2000 K white):

```json
{"msg":{"cmd":"devStatus","data":{"onOff":1,"brightness":100,
 "color":{"r":0,"g":0,"b":0},"colorTemInKelvin":2000}}}
```

The LAN API can't do per-segment colour, scenes or custom effects on the H705E.
Those need Bluetooth.
