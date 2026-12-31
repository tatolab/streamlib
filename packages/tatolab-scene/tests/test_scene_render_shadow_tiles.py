# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""While rays find the shadows of the rect and disk lights, the shadow atlas is drawn a few tiles a
frame: the tiles rays stand in for take turns, any other is drawn in the frame after something in its
view moved, each from the meshes its light sees, and each is read through the view it was drawn with."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import numpy
from materialx_stand_ins import StandInGpu
from scene_render_stand_ins import a_scene_render, driving, kernel_labeled
from tatolab.scene import SceneState
from tatolab.scene.scene_render_shadows import _on_a_grid
from tatolab.scene.scene_render_shadow_tiles import TILES_IN_A_TURN, TilesInTurns
from test_scene_render_in_view import IN_ITS_BOX, corners_drawn, meshes_of

EMPTIED, DRAWN = "scene-render-shadow-tile-emptied", "scene-render-shadows"

#: Lights hung ten apart along X, each over a block of its own.
STAGE = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
BLOCKS
}
"""
BLOCK = """
    def Mesh "Block{at}"
    {{
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 0, 1)]
        double3 xformOp:translate = ({at}0, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }}
    def {light} "Light{at}"
    {{
        float inputs:intensity = 10
        bool inputs:shadow:enable = true
        double3 xformOp:translate = ({at}0, 1, 0)
        float xformOp:rotateX = -90
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateX"]
    }}
"""


def looking_down_at(x: float) -> "numpy.ndarray":
    """A tile whose view runs along -Y, one wide each way of `x` on X and of 0 on Z."""
    return numpy.array(
        [[1, 0, 0, -x], [0, 0, 1, 0], [0, 0, 0, 0], [0, 0, 0, 1], [0, -1, 0, 100], [2, 0, 0, 0]], numpy.float32
    )


def boxes_at(*places: float) -> Any:
    return meshes_of(*((3 * at, IN_ITS_BOX, (x, 0.0, 0.0, 0.5, 0.5, 0.5)) for at, x in enumerate(places)))


def tiles_over(gpu: Any, *places: float, taking_turns: bool = True) -> TilesInTurns:
    tiles = TilesInTurns(gpu)
    tiles.lay_out(
        numpy.stack([looking_down_at(x) for x in places]),
        tuple(f"light {at}" for at in range(len(places))),
        numpy.full(len(places), taking_turns),
    )
    return tiles


class AGpu(StandInGpu):
    """A GPU whose kernels nothing is drawn with."""

    def create_graphics_kernel(self, **arguments: Any) -> str:
        return arguments["label"]


def chosen(tiles: TilesInTurns, gpu: Any, meshes: Any, corners: int) -> "list[int]":
    tiles.choose(gpu, meshes, (0, 0), corners)
    now = list(tiles.chosen)
    tiles.drawn()
    return now


def test_every_tile_is_drawn_first_and_then_those_something_moved_in_two_a_frame_in_turn():
    gpu, places = AGpu(), (0.0, 10.0, 20.0, 30.0, 40.0)
    tiles = tiles_over(gpu, *places)
    still = boxes_at(*places)

    assert chosen(tiles, gpu, still, 15) == [0, 1, 2, 3, 4]
    assert chosen(tiles, gpu, still, 15) == [], "nothing moved"

    drawn = [chosen(tiles, gpu, boxes_at(*(x + 0.01 * frame for x in places)), 15) for frame in range(1, 6)]
    assert all(len(each) == TILES_IN_A_TURN for each in drawn)
    assert sorted(tile for each in drawn for tile in each) == sorted([*range(5), *range(5)]), "none waits longer than another"


def test_a_move_out_of_a_tiles_view_draws_it_once_more_and_one_beside_every_view_draws_none():
    gpu, places = AGpu(), (0.0, 10.0, 20.0)
    tiles = tiles_over(gpu, *places)
    chosen(tiles, gpu, boxes_at(0.0, 10.0, 20.0, 50.0), 12)

    assert chosen(tiles, gpu, boxes_at(0.0, 10.0, 20.0, 55.0), 12) == []
    assert chosen(tiles, gpu, boxes_at(0.0, 15.0, 20.0, 55.0), 12) == [1], "it no longer holds the shadow"
    assert chosen(tiles, gpu, boxes_at(0.0, 16.0, 20.0, 55.0), 12) == []


def test_a_tile_no_ray_stands_in_for_is_drawn_in_the_frame_something_moved_in_it():
    gpu, places = AGpu(), (0.0, 10.0, 20.0, 30.0)
    tiles = tiles_over(gpu, *places, taking_turns=False)
    chosen(tiles, gpu, boxes_at(*places), 12)

    assert chosen(tiles, gpu, boxes_at(*(x + 0.1 for x in places)), 12) == [0, 1, 2, 3]


def test_a_tile_is_read_through_the_view_it_was_drawn_with_until_its_turn():
    gpu, places = AGpu(), (0.0, 10.0, 20.0)
    tiles, still = tiles_over(gpu, *places), boxes_at(*places)
    chosen(tiles, gpu, still, 9)
    before = tiles.views()
    moved = numpy.stack([looking_down_at(x + 0.25) for x in places])
    tiles.lay_out(moved, ("light 0", "light 1", "light 2"), numpy.ones(3, bool))

    tiles.choose(gpu, still, (0, 0), 9)
    assert tiles.chosen == [0, 1]
    assert numpy.array_equal(tiles.views(), numpy.stack([moved[0], moved[1], before[2]]))

    # Another light takes the second tile, so what it holds is no light's any longer.
    tiles.drawn()
    tiles.lay_out(moved, ("light 0", "another", "light 2"), numpy.ones(3, bool))
    tiles.choose(gpu, still, (0, 0), 9)
    assert tiles.chosen == [1, 2]


def test_a_dropped_frames_tiles_are_drawn_by_the_next():
    gpu, places = AGpu(), (0.0, 10.0, 20.0)
    tiles, still = tiles_over(gpu, *places), boxes_at(*places)
    tiles.choose(gpu, still, (0, 0), 9)

    assert chosen(tiles, gpu, still, 9) == [0, 1, 2]


def test_a_tile_draws_what_its_light_sees_and_always_the_see_through_meshes():
    gpu, places = AGpu(), (0.0, 10.0, 20.0)
    tiles = tiles_over(gpu, *places)
    # The corners of the see-through meshes follow the opaque ones.
    tiles.choose(gpu, boxes_at(*places), (9, 3), 12)

    corners = [
        corners_drawn(tiles.buffer, [(0, 12)], each.arguments) for each in tiles.passes("scene", {"color_targets": [], "extent": (4, 4)})[1::2]
    ]
    assert corners == [[0, 1, 2, 9, 10, 11], [3, 4, 5, 9, 10, 11], [6, 7, 8, 9, 10, 11]]


def a_stage(tmp_path: Path, *lights: str) -> str:
    stage = tmp_path / "stage.usda"
    stage.write_text(STAGE.replace("BLOCKS", "".join(BLOCK.format(at=at, light=light) for at, light in enumerate(lights))))
    return str(stage)


def test_what_reaches_across_few_texels_is_drawn_only_where_no_ray_finds_its_shadow():
    # A tile is 1024 texels across the two units its view is wide: these reach 3 and 5.
    small, larger = 1.5 / 512, 2.5 / 512
    meshes = meshes_of(
        *((3 * at, IN_ITS_BOX, (0.0, 0.0, 0.0, half, half, half)) for at, half in enumerate((small, larger)))
    )
    gpu, tiles = AGpu(), tiles_over(AGpu(), 0.0)
    assert chosen(tiles, gpu, meshes, 6) == [0]
    assert tiles.draws_and_indices(0, len(tiles._counts))[1] == 3
    # Its rays let go of, every surface reads the tile, which draws both.
    tiles.lay_out(numpy.stack([looking_down_at(0.0)]), ("light 0",), numpy.array([False]))
    assert chosen(tiles, gpu, meshes, 6) == [0]
    assert tiles.draws_and_indices(0, len(tiles._counts))[1] == 6


def test_with_rays_a_moved_mesh_has_the_tiles_that_see_it_take_turns(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(traces_rays=True)
    stage = a_stage(tmp_path, "RectLight", "RectLight", "RectLight")

    def tiles_drawn(state: "SceneState | None") -> "list[int]":
        if state is not None:
            states.waiting.append(state)
        emptied, drawn = kernel_labeled(ctx, EMPTIED).draws, kernel_labeled(ctx, DRAWN).draws
        before = len(emptied), len(drawn)
        assert each_frame(ctx) is not False
        tiles = [draw["first_instance"] for draw in drawn[before[1] :]]
        assert [draw["first_instance"] for draw in emptied[before[0] :]] == tiles, "each is emptied first"
        return tiles

    def raised(height: float) -> SceneState:
        placement = (1.0, 0.0, 0.0, 10.0, 0.0, 1.0, 0.0, height, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)
        return SceneState(stage, added=driving("/World/Block1", placement=placement))

    whole = tiles_drawn(raised(0.0))
    assert whole == list(range(len(whole))) and len(whole) >= 3, "every light's tiles at first"
    assert tiles_drawn(None) == [], "nothing moved"
    declared = len(ctx.gpu_limited_access.frame_programs["scene render"].declarations)
    a_move = [tiles_drawn(raised(0.2)), *(tiles_drawn(None) for _ in whole)]
    drawn = [tile for tiles in a_move for tile in tiles]
    assert max(len(tiles) for tiles in a_move) == TILES_IN_A_TURN
    assert 0 < len(set(drawn)) == len(drawn) < len(whole), "each that sees it once, and no other"
    assert len(ctx.gpu_limited_access.frame_programs["scene render"].declarations) == declared

    states.waiting.append(SceneState(a_stage(tmp_path, "SphereLight", "RectLight")))
    assert each_frame(ctx) is not False


def test_without_rays_the_whole_atlas_is_drawn_by_one_pass(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(a_stage(tmp_path, "RectLight", "RectLight")))
    each_frame(ctx)

    (draw,) = kernel_labeled(ctx, DRAWN).draws
    assert draw["instance_count"] > 1 and "index_ranges" not in draw
    assert not kernel_labeled(ctx, EMPTIED).draws


def test_the_views_stay_as_they_are_while_something_at_the_scenes_edge_moves_a_little():
    lowest, highest = numpy.array([-8.5, 0.0, -60.2]), numpy.array([8.4, 22.5, 4.1])

    held = _on_a_grid(lowest, highest)
    moved = _on_a_grid(lowest, highest + (0.0, 0.1, 0.0))

    assert (held[0] <= lowest).all() and (held[1] >= highest).all()
    assert numpy.array_equal(held, moved)
    # Not so much wider that a tile's texels are spent beside the scene.
    assert (held[1] - held[0] - (highest - lowest)).max() <= 2.5 * numpy.linalg.norm(highest - lowest) / 16.0
