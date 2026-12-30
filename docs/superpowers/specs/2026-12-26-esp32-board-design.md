# ESP32-C6 light board: design

Status: approved 2026-12-26. Plan: `docs/superpowers/plans/2026-12-26-esp32-board.md`.

## Goal

A small board near the lights runs them every night by itself. No Mac has to be
awake or in Bluetooth range. A Mac (or anything else on the home network that
holds the token) can manage it through an encrypted API.

**Done means:** for seven nights in a row the lights come on at sunset showing a
new random scene, never the previous one, and go off at sunrise, with both Macs'
daemons removed. Status can be read, and a new scene pushed and played, without
touching the board.

## What it does each night

1. Time comes from the internet (SNTP). Sunset and sunrise are computed on the
   board from latitude and longitude, by the same code as today. The board works in
   UTC; `govee-ctl` shows times in the Mac's time zone.
2. At sunset the calendar gives the evening's category (Christmas, Easter, ...,
   else the default), and it picks a random scene from that category, never the
   last one played if there are others, and uploads it over Bluetooth. Playing a scene also turns the lights
   on, so they come on already showing it.
3. If Bluetooth fails it keeps retrying until sunrise. After `fallback_minutes`
   (default 5) it also turns the lights on through the Wi-Fi LAN API, so the
   night is never dark.
4. During the night it checks every `reassert_minutes` and turns the lights back on
   if something else switched them off. Switching them off through the API holds
   until the next sunset.
5. At sunrise it turns the lights off over Bluetooth, or the LAN API if that fails.

It stores the last scene and the night it belongs to. After a power cut at night
it plays tonight's scene if that has not happened yet, and otherwise leaves the
lights alone. A scene played by hand stays until the next sunset and counts as
the last scene, so the next pick differs from it.

Until the clock is set (Wi-Fi down since power-on) it does nothing to the lights
and keeps trying. Once set, the clock keeps running through a Wi-Fi outage.

## Parts

| Part | Job | Depends on |
|---|---|---|
| `govee-core` (new library crate) | Frames and encryption, effects, scenes, rotation, sunset times, LAN commands, the nightly decisions | Nothing Mac- or board-specific |
| `govee-ctl` (today's program) | Mac Bluetooth, camera, commands; gains `board ...` commands | `govee-core` |
| `firmware/` (new, own workspace) | Wi-Fi, clock, Bluetooth link, storage, API | `govee-core` |

`govee-core` is today's code moved, not rewritten; the existing tests move with
it. The firmware has its own workspace, lock file and pinned nightly toolchain,
because it builds for a different chip and its crates break easily.

Inside the firmware, one worker thread owns Bluetooth and is the only thing that
talks to the lights. The scheduler and the API both send it jobs, so they cannot
collide. The lights accept one connection at a time, so it connects for each job
and disconnects after, which leaves the Govee app usable.

## Secure API

HTTPS only, on the home network only. No port is opened to the internet and no
cloud service is involved.

- **Encryption:** the Mac generates a private key and certificate for the board
  at setup. `govee-ctl` accepts only that exact certificate, so nothing else on
  the network can pose as the board.
- **Access:** every request, reads included, needs `Authorization: Bearer <token>`.
  The token is 256 random bits made at setup and compared in constant time. A
  wrong or missing token gets 401 and no other information.
- **Limits:** request bodies up to 16 KB (updates excepted), to protect the board's memory;
  64 pushed scenes of 20 KB in all, 200 YAML parts in a request (the reader keeps
  them all in memory), and two connections, the idlest making way for a new one.
- **Secrets** live in `~/.config/govee/board.yaml` on the Mac, readable only by
  the user and outside the repository, and in the board's storage. They are never
  logged and never returned by the API. You type the Wi-Fi password into that
  file yourself.

| Request | Does |
|---|---|
| `GET /api/status` | Tonight's scene and when it loaded, last error, next on and off, lights' state, signal strengths, free memory, uptime, version |
| `GET /api/log` | Recent events, newest last (kept in memory) |
| `GET /api/scenes` | Names and categories of the stored scenes, and tonight's rotation |
| `PUT /api/scenes/<name>` | Save a scene: the same YAML entry as `custom_scenes.yaml` |
| `DELETE /api/scenes/<name>` | Remove a scene; refused if it is the last one of a category the calendar uses |
| `GET`, `PUT /api/calendar` | Which category plays on which evenings, as in `calendar.yaml`; every category needs a scene |
| `POST /api/play` | Play a stored scene, or an unsaved one to try it out |
| `POST /api/power` | Lights on or off |
| `POST /api/brightness` | 1-100 |
| `GET`, `PUT /api/settings` | Location, offsets, brightness, fallback and reassert times, how to reach the lights; never the secrets |
| `POST /api/update` | New firmware |

Requests carry YAML and replies are JSON. A new scene goes through the same
checks as in `govee-ctl`; a bad one is refused with the reason and nothing
changes. Changes are stored before the reply is sent. `play`, `power` and
`brightness` reply once the lights have confirmed, or with the Bluetooth error.

On the Mac: `govee-ctl board status`, `log`, `scenes`, `push <name>`,
`remove <name>`, `calendar [<file>]`, `play <name>`, `on`, `off`,
`bright <1-100>`, `update <file>` and `setup`.

**Firmware updates** go to a second program slot. The board starts the new
version on trial and keeps it only once Wi-Fi, the API and a Bluetooth read of
the lights all work; otherwise it returns to the old one by itself.

**Not protected:** someone holding the board can read the Wi-Fi password and
token out of it over USB. The chip can encrypt its storage, but turning that on
is permanent and makes mistakes hard to undo, so it is left off. Keep the board
indoors or out of reach.

## Settings and storage

Settings and scenes are the YAML used today, stored in the board's settings
partition (NVS), which survives power loss during a write. USB setup writes the
first copy; after that the API changes it. Scenes that ship with the firmware are
part of the program; pushed ones are stored separately and win by name.

Flash layout for 4 MB: 64 KB for settings and scenes, and two equal program slots
of 2.03 MB.

## Size

Measured with a throwaway build for the C6 holding Wi-Fi, Bluetooth, the clock,
an HTTPS server, updates, all scenes and the nightly code:

- Program: 1.76 MB of a 2.03 MB slot (87%), with unused features switched off
  (enterprise Wi-Fi, the public certificate bundle, error-name tables). Without
  that it was 1.87 MB.
- Memory in use before start: about 165 KB of 512 KB. Running use must be
  measured on the board (step 1).

The size is checked in CI and must stay under 95% of a slot. If space runs short,
first drop Govee's own scene library (37 KB), then the second slot, which means
updating over USB only.

## Order of work

Each step must work before the next starts.

1. **Link test (throwaway).** From where the board will live: 20 connections that
   read the lights' state, with Wi-Fi and HTTPS running. Pass: at least 19 of 20
   within 15 s each, and at least 60 KB of memory still free. Otherwise stop and
   rethink the place, antenna or design.
2. **Split out `govee-core`.** `govee-ctl` behaves as before and all tests pass.
3. **Nightly run.** Firmware with the schedule, storage and `GET /api/status`,
   tested with a simulated sunset and a power cut.
4. **Rest of the API**, and the `govee-ctl board` commands.
5. **Updates over Wi-Fi**, including a deliberately broken one that must roll back.
6. **Switch over.** Remove both Macs' daemons, then watch seven nights. Update the
   README, `docs/` and SECURITY.md.

The MacBook keeps loading the scenes, and the mini keeps doing on and off, until
step 6.

## Testing

- `govee-core` and the API's request handling run as ordinary tests on the Mac:
  tokens, limits, bad scenes, and the nightly decisions across restarts and
  clock-not-set.
- On the real board and lights: link test, simulated sunset, power cut at night,
  Wi-Fi off at sunset, wrong token, wrong certificate, failed update. The camera
  confirms what the lights show.
- CI builds the firmware and checks its size; it cannot run it.

## Left out for now

Buttons, motion and sound; a phone page (it would need its own sign-in); control
from outside the home; more than one set of lights.
