#!/usr/bin/env python3
"""Build a per-bulb RGBIC scene (type 2 effect data) and print it as a
custom_scenes.yaml entry. See docs/scenes.md for the format.

Examples:
  # 3 red / 3 white scrolling one way, wrapping (Candy Stripe):
  make_scene.py "Candy Stripe" --bulbs 24 --pattern ff0000*3,ffffff*3 --move 0x10 --speed 236
  # all green with a red pair at bulbs 11-12, static:
  make_scene.py "Middle Red" --bulbs 24 --pattern 00ff00 --set 11=ff0000 --set 12=ff0000

--pattern is a comma list of RRGGBB colours, each optionally *N, repeated to
fill --bulbs. --set I=RRGGBB then overrides single bulbs (0-based).
"""
import argparse
import base64
import sys

# Govee's "Swing" scene code. Any type-2 scene's code works: the uploaded data
# is what plays.
DEFAULT_CODE = 11312
# Brightness effect: [max, min, algorithm, param, param, param]. This is the
# static form Govee's own Candy Cane uses.
DEFAULT_BRIGHT = "ffff00801414"


def colour(text):
    text = text.strip().lstrip("#")
    if len(text) != 6:
        raise ValueError(f"colour {text!r} is not RRGGBB")
    return bytes.fromhex(text)


def expand(pattern):
    out = []
    for token in pattern.split(","):
        c, _, n = token.partition("*")
        out += [colour(c)] * (int(n) if n else 1)
    return out


def build(bulbs, pattern, sets, move, speed, bright, duration):
    period = expand(pattern)
    if bulbs % len(period):
        print(f"warning: pattern period {len(period)} doesn't divide {bulbs} bulbs; "
              "a wrapping scroll will show a seam", file=sys.stderr)
    cols = [period[i % len(period)] for i in range(bulbs)]
    for s in sets:
        i, _, c = s.partition("=")
        cols[int(i)] = colour(c)
    if not 1 <= bulbs <= 255:
        sys.exit("bulbs must be 1-255")
    bright = bytes.fromhex(bright)
    if len(bright) != 6:
        sys.exit("--bright must be 6 bytes of hex")
    record = (
        bytes([0x00, 0x00, 0x00, 0x01, 0x00, 1])  # style, mode, mode param, bright algo, 1 brightness effect
        + bright
        + bytes([1, 0, duration, bulbs])  # colour_ic 1 (one colour per bulb), speed, duration, colour count
        + b"".join(cols)
        + bytes([move, 0, speed])  # in-area move: flags, p_c, speed
        + bytes([0, 0, 0x80, 0])  # area move: off
    )
    return bytes([1, len(record)]) + record  # one layer


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("name")
    p.add_argument("--bulbs", type=int, required=True,
                   help="the controller's configured bulb count (govee-sun state shows it)")
    p.add_argument("--pattern", required=True)
    p.add_argument("--set", action="append", default=[], metavar="I=RRGGBB")
    p.add_argument("--move", type=lambda s: int(s, 0), default=0,
                   help="in-area move flags: 0 static, 0x10 scroll+wrap, 0x12 reverse, 0x11 bounce")
    p.add_argument("--speed", type=int, default=236, help="move speed 0-255, higher is faster")
    p.add_argument("--bright", default=DEFAULT_BRIGHT)
    p.add_argument("--duration", type=int, default=0)
    p.add_argument("--code", type=int, default=DEFAULT_CODE)
    a = p.parse_args()
    data = build(a.bulbs, a.pattern, a.set, a.move, a.speed, a.bright, a.duration)
    print(f'  - name: "{a.name}"\n    category: "Custom"\n    code: {a.code}\n    type: 2\n'
          f'    param: "{base64.b64encode(data).decode()}"')


if __name__ == "__main__":
    main()
