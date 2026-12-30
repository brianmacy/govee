"""Pictures only: the board seated in the base, and tilted on its way in. No lid."""
import build123d as bd
from cad import model
import xiao_case as c


@model
def board_in():
    return bd.Compound(label="board_in", children=[c.base_body(), c.board_body()])


@model
def board_tilting():
    x, z = -c.PCB_X / 2, c.Z_PCB
    move = bd.Pos(x + 0.5, 0, z) * bd.Rot(0, -27, 0) * bd.Pos(-x, 0, -z)
    board = move * c.board_body()
    board.label = "board"
    return bd.Compound(label="board_tilting", children=[c.base_body(), board])


if __name__ == "__main__":
    board_in()
    board_tilting()
