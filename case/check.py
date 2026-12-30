"""Clearances, the snap's grip, and taking the lid and the board out with the plug in."""
import sys
import build123d as bd
import xiao_case as c

fails = 0
def say(name, value, ok):
    global fails
    fails += not ok
    print(f"{'ok  ' if ok else 'FAIL'} {name}: {value:.2f}")

def shared(a, b):
    r = a & b
    if r is None: return 0.0
    return sum(s.volume for s in r.solids()) if hasattr(r, "solids") else 0.0

base, lid, board, plug = c.base_body(), c.lid_body(), c.board_body(), c.plug_body()
pcb = board.children[0]
print(f"board thickness {c.PCB_T}")
say("base to socket, mm", base.distance_to(board.children[1]), base.distance_to(board.children[1]) >= 0.2)
for ch in board.children:
    d = lid.distance_to(ch); say(f"lid to {ch.label}, mm", d, d >= 0.15)
say("plug to lid, mm", plug.distance_to(lid), plug.distance_to(lid) >= 0.7)
say("plug to base, mm", plug.distance_to(base), plug.distance_to(base) >= 0.05)
ant = board.children[2]
say("base to antenna, mm", base.distance_to(ant), base.distance_to(ant) >= 0.5)
hole = min(((bd.Vector(c.SCREW[0], s*c.SCREW[1], c.FLOOR) - ant.center()).length) for s in (1, -1))
say("screw to antenna, mm", hole, hole > 30)
# Snap: with the lid lifted 1 mm the ridges must foul it; past them it must be free.
say("snap grip when lifted 1 mm, mm3", shared(base, bd.Pos(0, 0, 1) * lid), shared(base, bd.Pos(0, 0, 1) * lid) > 0.5)
grip = c.SNAP - c.LID_GAP
say("snap overlap per side, mm", grip, 0.2 <= grip <= 0.45)
for z in (2, 4, 6, 9, 12):
    up = bd.Pos(0, 0, z) * lid
    v = shared(up, plug) + sum(shared(up, x) for x in board.children)
    say(f"lid lifted {z}: fouls board or plug, mm3", v, v < 1e-6)
# Lips: the antenna end cannot lift out, wherever the board has slid to.
for dx in (-0.25, 0.0, 0.25):
    v = shared(bd.Pos(dx, 0, 2.5) * pcb, base)
    say(f"antenna end lifted 2.5 at {dx}: lips hold it, mm3", v, v > 0.1)

# Tilting the board in: at each angle some position must be free of the base.
def tilted(angle, dx, dz):
    x, z = -c.PCB_X / 2, c.Z_PCB
    move = bd.Pos(x + dx, 0, z + dz) * bd.Rot(0, -angle, 0) * bd.Pos(-x, 0, -z)
    return [move * ch for ch in board.children]
last = None
for angle in (0, 2, 5, 9, 14, 20, 27, 35):
    spots = [(dx / 10, dz / 10) for dx in (0, 1, 2, -1, -2, 3, 5, 8, 12) for dz in (0, 1, 2, 4, 7, 10)]
    if last: spots.sort(key=lambda s: abs(s[0] - last[0]) + abs(s[1] - last[1]))
    spot = next((s for s in spots if not any(shared(x, base) > 1e-6 for x in tilted(angle, *s))), None)
    step = 0.0 if not (last and spot) else abs(spot[0] - last[0]) + abs(spot[1] - last[1])
    print("    angle", angle, "free at", spot)
    say(f"tilt {angle} degrees: shift from the last step, mm", step, spot is not None and step <= 0.8)
    last = spot
# The board bears on the bottom wall when pulled, on the corners when pushed.
for dx, what in ((0.6, "pull"), (-0.6, "push")):
    v = shared(bd.Pos(dx, 0, 0) * pcb, base)
    say(f"{what}: wall catches the board, mm3", v, v > 0.5)
v = shared(bd.Pos(0, 0, -3) * plug, lid) + shared(bd.Pos(0, 3, 0) * plug, lid)
say("planted fault (plug shifted 3 mm) is seen, mm3", v, v > 1)
print("FAILED" if fails else "all passed"); sys.exit(bool(fails))
