# Case for the light board

A 3D-printed wall case for the Seeed Studio XIAO ESP32C6 (no header pins), about
54 x 31 x 14 mm, for a sheltered place outdoors. Printed in PETG, the board and
lid fit well.

- **Board:** tuck the antenna end under the two lips, then lower the USB end into
  its slot. Unplug the cable and lift the USB end to take it out.
- **Lid:** snaps on.
- **Mounting:** two screws or adhesive, with the USB plug pointing **down** so that
  water runs off. A cable tie through the two slots holds the cable.

| File | Holds |
|---|---|
| `xiao_case.py` | The model (build123d); sizes to tune are at the top |
| `check.py` | Clearances, the snap, and tilting the board in |
| `view_board.py` | Views of the board seated and tilting in |

The scripts run with the `cad` command of the text-to-cad tools:

    cd case
    cad run check.py
    cad run xiao_case.py        # prints an id for each part
    cad model export <id> out/base.stl out/base.3mf --tolerance 0.02

`out/` is not in git. Print in PETG with 0.2 mm layers; no supports are needed. On
an Ender-5 S1, both parts on one plate take about 1 hour 10 minutes with heating;
separately, the base takes about 38 minutes and the lid about 32.
