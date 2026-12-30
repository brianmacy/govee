# Bluetooth LE protocol

How to talk to a Govee H705E (and its relatives) directly over Bluetooth:
encryption, handshake, commands, state queries and scene upload. Protocol
facts come from the MIT-licensed
[govee-ble-local](https://pypi.org/project/govee-ble-local/), which traced the
Govee Home app. Everything below was also checked against a real H705E. The
Rust implementation is `core/src/ble.rs` (frames) and `src/ble.rs` (the Mac's
Bluetooth). `core/tests/ble.rs` checks it against govee-ble-local's known-answer
vectors and against frames captured from the device.

Bluetooth works where the LAN API can't: it reads state when incoming UDP is
blocked, sets per-segment colours, and uploads scenes and custom effects.

## Finding the device

The controller advertises a name like `Govee_H705E_1A2B`, which ends in the
last 4 hex digits of its MAC. It advertises only every few seconds, so scan for
up to about 30 s. It accepts **one connection at a time**. While the Govee app
is connected over Bluetooth, connecting fails or drops ("Device
disconnected"), so connect, do the work and disconnect.

| GATT characteristic | UUID |
|---|---|
| write (without response) | `00010203-0405-0607-0809-0a0b0c0d2b11` |
| notify (replies) | `00010203-0405-0607-0809-0a0b0c0d2b10` |

Subscribe to notify before sending anything.

## Frames

Every frame is **20 bytes**: the command bytes, zero fill, then an XOR checksum
of bytes 0–18 in byte 19.

```
33 04 32 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 05
└ command ┘                                              └ XOR of the rest
```

## Encryption

Newer controllers, the H705E included, ignore plaintext frames. Each frame,
sent or received, is encrypted on its own:

- bytes 0–15: **AES-128-ECB** under the key;
- bytes 16–19: **RC4** under the same key, with a fresh keystream for every
  frame (XOR with the first 4 keystream bytes).

Decryption is the same with AES decrypt. The key is the pre-shared key
`MakingLifeSmarte` (ASCII) for the handshake, then the session key.

## Handshake

1. Send `e7 01` under the PSK. The reply is `e7 01 <16-byte session key> …`.
   Take bytes 2–17 as the session key.
2. Send `e7 02` under the PSK and wait for the `e7 02` reply.
3. Use the session key for everything after this.

## Replies

A reply starts with the request's first two bytes (`aa 01` → `aa 01 …`,
`33 04` → `33 04 …`). Segment pages also repeat the page byte. The device sends
other notifications as well, such as late handshake copies and status pushes.
Skip anything whose decrypted header doesn't match or whose checksum fails.
Wait about 6 s at most.

## Commands (`33`)

| Frame | Effect | Verified on H705E |
|---|---|---|
| `33 01 01` / `33 01 00` | power on / off | built per govee-ble-local; H705E profile lists `power` |
| `33 04 <1-100>` | brightness percent | yes |
| `33 05 15 01 r g b 00 00 00 00 00 <mask>` | colour the segments in `mask` (7 bytes, little-endian; bit 0 = segment 0) | yes |
| `33 05 04 <code LE>` | activate scene `code` | yes |

Each command is acknowledged with a frame starting with the same two bytes.

**Segments:** a segment is 4 bulbs, so a 12-bulb strand is 3 segments. The
controller drives as many segments as it is configured for (see `aa 40`), not
as many as are connected.

## Queries (`aa`)

| Query | Reply bytes | Meaning |
|---|---|---|
| `aa 01` | [2] | power, 1 = on |
| `aa 04` | [2] | brightness percent |
| `aa 05 01` | [2] mode, [3–4] parameter LE | mode: `04` = scene (parameter = scene code), `15` = segment colours |
| `aa 40` | [2–3] BE, [4] | configured bulb count and section count (the Govee app's "Number of Segments" × 4 bulbs) |
| `aa a5 <page>` | [3..19]: 4 × `[brightness, r, g, b]` | stored segment colours, pages from 1, 4 segments per page |

A captured `aa 40` reply looks like `aa 40 00 48 12 …`: 72 bulbs in 18 sections.
The segment colours are the stored "colour mode" colours. They don't change
while a scene plays.

## Scenes: upload, then activate

On the H705E, activating a scene code alone shows nothing new. The app first
uploads the scene's effect data, then activates it, and govee-ctl does the
same. The device plays whatever was uploaded, whatever code you activate,
which is how custom effects run (see [scenes.md](scenes.md)).

**Upload stream:** `[01, frame count, comm, effect data…]`, where `comm` is
the scene type (1 = RGB, 2 = RGBIC). The stream is cut into 17-byte pieces and
each is sent as `a3 <seq> <piece>`. Seq counts from 0, and the last frame's seq
is `ff`. There are always at least 2 frames (a start frame and an end frame).
The last piece is zero-padded.

```
a3 00 01 04 02 02 1a 00 02 14 0f 02 01 ff 00 00 96 32 32 cf   (first: header + data)
a3 01 00 dc 32 01 ff c7 14 00 00 00 00 00 00 00 1a 00 02 79
a3 02 14 0a 02 01 ff 00 03 d6 14 14 00 dc 32 01 ff c7 14 55
a3 ff 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 5c   (last)
```

That is Govee's "Star" scene. Send the frames about 120 ms apart without
waiting. After the last one the device acknowledges the whole upload once, as
`a3 <comm> <status>`, where status 0 means accepted. Then send `33 05 04 <code>`.

## Govee's scene library

The app's scenes come from a public endpoint. Only the model number is sent:

```
GET https://app2.govee.com/appsku/v1/light-effect-libraries?sku=H705E
headers: AppVersion: 5.6.01, User-Agent: GoveeHome/5.6.01
```

The reply is `data.categories[].scenes[]`, and each scene has `lightEffects[]`.
The first effect is the one the app plays. It has `sceneCode`, `sceneType` and
`scenceParam` (base64 effect data; Govee's spelling), plus `speedInfo`
(`supSpeed`, and a JSON `config` of per-layer speed presets).
`fetch_scenes.py` turns this into `scenes.yaml`.

**Speed presets:** `config` is a list of `{page, defaultIndex, color, moveIn,
moveAll, bright}`. `page` is a layer index. Each list holds one value per
preset, which replaces a byte in that layer:

| Preset list | Byte it replaces |
|---|---|
| `color` | speed |
| `moveIn` | `in_area_move[2]` |
| `moveAll` | `area_move[2]` |
| `bright[].brightValue` | byte 3 of brightness effect `brightPage` |

The stored `param` is often at the slowest preset. The app applies
`defaultIndex`. See `effect::apply_speed`.
