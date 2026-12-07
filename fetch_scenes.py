#!/usr/bin/env python3
"""Fetch a Govee model's built-in scene library and write it as YAML for govee-ctl.

Usage: fetch_scenes.py <SKU> <out.yaml>     e.g. fetch_scenes.py H705E scenes.yaml

Uses the same public scene-library endpoint the Govee Home app reads; only the
model number is sent.
"""
import json
import sys
import urllib.request

URL = "https://app2.govee.com/appsku/v1/light-effect-libraries?sku={sku}"
HEADERS = {"AppVersion": "5.6.01", "User-Agent": "GoveeHome/5.6.01"}


def fetch(sku):
    req = urllib.request.Request(URL.format(sku=sku), headers=HEADERS)
    with urllib.request.urlopen(req, timeout=30) as r:
        body = json.load(r)
    if body.get("status") != 200:
        sys.exit(f"scene library request failed: {body.get('message')}")
    return body["data"]["categories"]


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    sku, out = sys.argv[1], sys.argv[2]
    lines = [f"# Built-in scenes for {sku}, from Govee's scene library (fetch_scenes.py).",
             "scenes:"]
    count = 0
    for cat in fetch(sku):
        for scene in cat["scenes"]:
            effects = scene["lightEffects"]
            if not effects:
                continue
            e = effects[0]  # the effect the app plays by default
            lines += [
                f"  - name: {json.dumps(scene['sceneName'])}",
                f"    category: {json.dumps(cat['categoryName'])}",
                f"    code: {e['sceneCode']}",
                f"    type: {e['sceneType']}",
                f"    param: {json.dumps(e.get('scenceParam') or '')}",
            ]
            # Speed presets the app offers (JSON is valid YAML flow syntax).
            speed = (e.get("speedInfo") or {})
            if speed.get("supSpeed") and speed.get("config"):
                lines.append(f"    speed: {json.dumps(json.loads(speed['config']))}")
            count += 1
    with open(out, "w") as f:
        f.write("\n".join(lines) + "\n")
    print(f"wrote {count} scenes to {out}")


if __name__ == "__main__":
    main()
