"""Wall case for a Seeed Studio XIAO ESP32C6, sheltered outdoor use, PETG on FDM.

Hangs with the USB socket DOWN. Origin: board centre, back of the case on z=0.
+X points at the USB socket (down, once mounted), +Y at the U.FL / RESET side.
Board positions are from Seeed's XIAO_ESP32_C6_v1.0_SCH&PCB_260114 KiCad files.

Check: cad model dfm "$ID" --build-volume 210x220x280 --nozzle 0.4
"""

import build123d as bd
from cad import model

# --- What a person may tune -------------------------------------------------
PCB_T = model.param("pcb_thickness", 1.6, min=0.8, max=2.0, unit="mm")
BOARD_GAP = model.param("board_gap", 0.3, min=0.1, max=0.6, unit="mm")
LID_GAP = model.param("lid_gap", 0.25, min=0.1, max=0.6, unit="mm")
SNAP = model.param("snap_ridge", 0.6, min=0.0, max=1.0, unit="mm")
PLUG_W = model.param("plug_opening_width", 14.0, min=10, max=15, unit="mm")
PLUG_H = model.param("plug_opening_height", 8.5, min=7, max=9.5, unit="mm")
SCREW_D = model.param("screw_hole", 4.2, min=3, max=5, unit="mm")

# --- The board (Seeed's files) ----------------------------------------------
PCB_X, PCB_Y, PCB_R = 20.955, 17.78, 1.905
USB_FACE = 12.07            # socket mouth, 1.6 past the board's edge
USB_W, USB_H = 9.0, 3.31    # socket shell; height from the GCT USB4105 drawing
ANT = (-9.32, -3.12, 2.0, 5.2, 1.1)     # built-in antenna: x, y, size x, y, z
UFL = (-9.07, 4.30, 2.6, 2.6, 1.25)
BOOT = (9.39, -6.58, 1.6, 2.6, 0.6)
RESET = (9.39, 6.58, 1.6, 2.6, 0.6)
LEDS = ((6.07, 5.87), (6.07, -5.81))    # charge (red), user (yellow)

# --- The case ---------------------------------------------------------------
FLOOR = 2.4                 # back plate
STAND = 2.5                 # air under the board, and room for the plug's body
WALL = 1.6
LID_FRONT = 1.6
THIN = 1.0                  # lid over the antenna
WINDOW = 0.6                # lid over the LEDs
HEADROOM = max(6.0, (USB_H + PLUG_H) / 2)   # the plug opening stays below the lid's front
ANT_GAP = 5.0               # air past the antenna end of the board
BULKHEAD = 1.2              # wall the board bears on when the plug is pulled
SKIRT = 5.0                 # lid's drip skirt below the plug opening
DRAIN_W, DRAIN_H = 4.0, 1.5 # drain and vent behind the board, facing down
LIP, LIP_GAP = 1.5, 0.1      # solid lips over the board's antenna end, 45 degrees below
TAIL_X = 35.0               # end of the back plate
TAIL_W = 31.0
SCREW = (29.0, 10.5)
TIE_X, TIE_Y, TIE_W, TIE_T = 21.6, 8.2, 3.4, 1.8

Z_PCB = FLOOR + STAND
Z_TOP = Z_PCB + PCB_T
Z_USB = Z_TOP + USB_H / 2
Z_LID_IN = Z_TOP + HEADROOM
Z_LID = Z_LID_IN + LID_FRONT

IN_Y = PCB_Y / 2 + BOARD_GAP
IN_X0 = -PCB_X / 2 - ANT_GAP
IN_X1 = PCB_X / 2 + BOARD_GAP
OUT_Y = IN_Y + WALL
OUT_X0 = IN_X0 - WALL
OUT_X1 = IN_X1 + BULKHEAD
LID_Y = OUT_Y + LID_GAP
LID_X0 = OUT_X0 - LID_GAP
LID_X1 = OUT_X1 + LID_GAP
CASE_Y = LID_Y + WALL
CASE_X0 = LID_X0 - WALL
LID_END = LID_X1 + WALL

SNAP_X, SNAP_L, SNAP_Z = -2.0, 12.0, FLOOR + 3.0


def box(x0, x1, y0, y1, z0, z1):
    return bd.Pos((x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2) * bd.Box(
        x1 - x0, y1 - y0, z1 - z0
    )


def rounded(x0, x1, y0, y1, z0, z1, r):
    return bd.fillet(box(x0, x1, y0, y1, z0, z1).edges().filter_by(bd.Axis.Z), r)


def ridge(side, size, length):
    """A 45 degree ridge along X on the base's side wall, `size` proud."""
    y = side * OUT_Y
    tri = bd.Polyline(
        (y - side * 0.2, SNAP_Z - size - 0.2),
        (y + side * size, SNAP_Z),
        (y - side * 0.2, SNAP_Z + size + 0.2),
        close=True,
    )
    face = bd.make_face(bd.Plane.YZ * tri)
    return bd.Pos(SNAP_X - length / 2, 0, 0) * bd.extrude(face, length, dir=(1, 0, 0))


def lip(y0, y1):
    """A rigid lip the board's antenna end tucks under; its underside rises at 45 degrees."""
    x = -PCB_X / 2 - BOARD_GAP
    z = Z_TOP + LIP_GAP
    side = bd.Polyline(
        (x - 1.7, z - 0.2), (x, z - 0.2), (x, z), (x + LIP, z + LIP),
        (x + LIP, z + LIP + 0.8), (x - 1.7, z + LIP + 0.8), close=True,
    )
    face = bd.make_face(bd.Plane.XZ * side)
    return bd.Pos(0, y0, 0) * bd.extrude(face, y1 - y0, dir=(0, 1, 0))


def material():
    from bd_materials import plastics
    from bd_materials.processes import fdm

    return plastics.petg(process=fdm(layer_height_mm=0.2))


def base_body():
    plate = rounded(CASE_X0, LID_END + SKIRT, -CASE_Y, CASE_Y, 0, FLOOR, 2.5)
    tail = rounded(LID_END + SKIRT - 6, TAIL_X, -TAIL_W / 2, TAIL_W / 2, 0, FLOOR, 2.5)
    tub = rounded(OUT_X0, OUT_X1, -OUT_Y, OUT_Y, 0, Z_TOP + 3.0, 1.0)
    tub -= box(IN_X0, IN_X1, -IN_Y, IN_Y, FLOOR, Z_TOP + 4)
    body = plate + tail + tub

    # Corners that stop the board when a plug is pushed in, and carry it.
    x0 = -PCB_X / 2
    corners = [
        box(x0 - 2.0, x0 + 2.5, y0, y1, FLOOR, Z_TOP + 0.4)
        for y0, y1 in ((-IN_Y - 0.1, -6.2), (6.2, IN_Y + 0.1))
    ]
    pocket = rounded(
        x0 - BOARD_GAP, PCB_X / 2 + BOARD_GAP, -PCB_Y / 2 - BOARD_GAP,
        PCB_Y / 2 + BOARD_GAP, Z_PCB, Z_TOP + 5, PCB_R + BOARD_GAP,
    )
    for corner in corners:
        body += corner - pocket
    body += lip(-IN_Y - 0.1, -6.4) + lip(6.4, IN_Y + 0.1)
    for side in (-1, 1):
        y0, y1 = sorted((side * 6.6, side * (IN_Y + 0.1)))
        body += box(IN_X1 - 4.0, IN_X1 + 0.1, y0, y1, FLOOR - 0.1, Z_PCB)
        body += ridge(side, SNAP, SNAP_L)

    # Bottom wall: the socket's mouth, open upward, and the drain.
    m = USB_W / 2 + 0.35
    body -= box(IN_X1 - 0.1, OUT_X1 + 0.1, -m, m, Z_TOP - 0.3, Z_TOP + 4)
    body -= box(IN_X1 - 0.1, OUT_X1 + 0.1, -DRAIN_W / 2, DRAIN_W / 2, FLOOR, FLOOR + DRAIN_H)

    # Tail: cable-tie slots, a channel behind them so the back stays flat, screws.
    for side in (-1, 1):
        y = side * TIE_Y
        body -= box(TIE_X - TIE_W / 2, TIE_X + TIE_W / 2, y - TIE_T / 2, y + TIE_T / 2, -1, 5)
        at = bd.Pos(SCREW[0], side * SCREW[1], 0)
        body -= at * bd.Cylinder(SCREW_D / 2, 10)
    body -= box(TIE_X - TIE_W / 2, TIE_X + TIE_W / 2, -TIE_Y, TIE_Y, -1, 1.2)

    body.label = "base"
    body.color = "#3b4754"
    body.material = material()
    return body


def lid_body():
    shell = rounded(CASE_X0, LID_END + SKIRT, -CASE_Y, CASE_Y, FLOOR, Z_LID, 2.5)
    shell = bd.chamfer(shell.faces().sort_by(bd.Axis.Z)[-1].edges(), 0.6)
    shell -= rounded(LID_X0, LID_X1, -LID_Y, LID_Y, FLOOR - 1, Z_LID_IN, 1.0 + LID_GAP)

    # Skirt: open at the bottom, its rim 2 mm off the back plate for a fingernail.
    shell -= box(LID_END, LID_END + SKIRT + 1, -LID_Y, LID_Y, FLOOR - 1, Z_LID_IN)
    shell -= box(LID_END, LID_END + SKIRT + 1, -20, 20, FLOOR - 1, FLOOR + 2)

    # Plug opening.
    x0, x1 = LID_X1 - 0.1, LID_END + 0.1
    shell -= box(x0, x1, -PLUG_W / 2, PLUG_W / 2, FLOOR - 1, Z_USB + PLUG_H / 2)

    # Thin front over the antenna, and over the two LEDs.
    shell -= box(LID_X0 + 1, ANT[0] + 3.0, -8.0, 7.0, Z_LID_IN - 0.1, Z_LID - THIN)
    for x, y in LEDS:
        shell -= bd.Pos(x, y, Z_LID - WINDOW - 2.5) * bd.Cylinder(2.0, 5)

    for side in (-1, 1):
        shell -= ridge(side, SNAP + 0.15, SNAP_L + 1.0)

    # Posts that keep the board down, on the edge pads clear of every part.
    for x in (-4.0, 2.5):
        for side in (-1, 1):
            y0, y1 = sorted((side * 7.3, side * 8.9))
            shell += box(x - 1.5, x + 1.5, y0, y1, Z_TOP + 0.2, Z_LID_IN + 0.1)

    shell.label = "lid"
    shell.color = "#c9d2da"
    shell.material = material()
    return shell


def board_body():
    """A stand-in for fit checks: outline and the parts that matter, as boxes."""

    def part(name, spec, color):
        x, y, sx, sy, sz = spec
        b = box(x - sx / 2, x + sx / 2, y - sy / 2, y + sy / 2, Z_TOP, Z_TOP + sz)
        b.label, b.color = name, color
        return b

    pcb = rounded(-PCB_X / 2, PCB_X / 2, -PCB_Y / 2, PCB_Y / 2, Z_PCB, Z_TOP, PCB_R)
    pcb.label, pcb.color = "pcb", "#1c1c1c"
    usb = box(4.67, USB_FACE, -USB_W / 2, USB_W / 2, Z_TOP, Z_TOP + USB_H)
    usb.label, usb.color = "usb_socket", "#b9bcc0"
    return bd.Compound(
        label="board",
        children=[
            pcb, usb,
            part("antenna", ANT, "#e8a33d"), part("ufl", UFL, "#d9c25a"),
            part("boot", BOOT, "#d64545"), part("reset", RESET, "#e6e6e6"),
        ],
    )


def plug_body():
    """The largest plug the USB-C standard allows: 12.35 x 6.5 mm moulded body."""
    body = box(USB_FACE + 0.05, USB_FACE + 23, -6.175, 6.175, Z_USB - 3.25, Z_USB + 3.25)
    body = bd.fillet(body.edges().filter_by(bd.Axis.X), 2.5)
    cable = bd.Pos(USB_FACE + 30, 0, Z_USB) * bd.Rot(0, 90, 0) * bd.Cylinder(2.0, 14)
    plug = body + cable
    plug.label, plug.color = "plug", "#efefef"
    return plug


@model
def base():
    return base_body()


@model
def lid():
    """As it prints: front face on the bed."""
    turned = bd.Rot(180, 0, 0) * lid_body()
    turned = bd.Pos(0, 0, -turned.bounding_box().min.Z) * turned
    turned.label, turned.color, turned.material = "lid", "#c9d2da", material()
    return turned


@model
def closed():
    return bd.Compound(label="closed", children=[base_body(), lid_body(), board_body(), plug_body()])


@model
def opened():
    up = bd.Pos(0, 0, 22) * lid_body()
    up.label, up.color = "lid", "#c9d2da"
    return bd.Compound(label="opened", children=[base_body(), up, board_body(), plug_body()])


if __name__ == "__main__":
    base()
    lid()
    closed()
    opened()
