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
from tatolab.scene.scene_render_frame_program import PerFrame
from tatolab.scene.scene_render_shadows import _on_a_grid
from tatolab.scene.scene_render_shadow_tiles import STILL_AFTER, TILES_IN_A_TURN, TilesInTurns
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
    tiles = TilesInTurns(gpu, {})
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


def test_a_box_that_is_no_number_is_drawn_in_every_tile():
    gpu, places = AGpu(), (0.0, 10.0)
    tiles = tiles_over(gpu, *places, taking_turns=False)

    sees, beside = tiles._sees(boxes_at(0.0, 10.0, 50.0, float("nan")), None)

    # The last is the see-through meshes, which every tile draws.
    assert sees.tolist() == beside.tolist() == [[True, False, False, True, True], [False, True, False, True, True]]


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


def test_a_mesh_posed_anew_in_the_box_it_filled_has_its_tile_drawn_again():
    gpu, places = AGpu(), (0.0, 10.0, 20.0)
    tiles = tiles_over(gpu, *places)

    def posed(pose: int) -> Any:
        meshes = boxes_at(*places)
        meshes.poses = numpy.array([0, pose, 0], numpy.uint64)
        return meshes

    chosen(tiles, gpu, posed(5), 9)

    assert chosen(tiles, gpu, posed(5), 9) == []
    assert chosen(tiles, gpu, posed(6), 9) == [1]
    assert chosen(tiles, gpu, posed(6), 9) == []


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

    passes = tiles.passes("scene", {"color_targets": ["atlas"], "extent": (4, 4)})
    still, moving = (
        [corners_drawn(tiles.buffer, [(0, 12)], each.arguments) for each in passes[drawn::4]] for drawn in (1, 3)
    )
    assert still == [[0, 1, 2], [3, 4, 5], [6, 7, 8]]
    assert moving == [[9, 10, 11]] * 3, "whose order the view tells"


class Atlases:
    """What the atlas and the still atlas hold of each tile, drawn by the passes `tiles` runs: the
    corners, each where its mesh stood, and through which view."""

    def __init__(self, tiles: TilesInTurns) -> None:
        self.tiles = tiles
        self.first_corners: Any = None
        self.held: "dict[tuple[str, int], set[tuple[int, float, float]]]" = {}

    def choose(self, places: "list[float]") -> None:
        """Choose the tiles of a frame over boxes at `places`."""
        meshes = boxes_at(*places)
        # As `MeshesShown.take_up` leaves them while the meshes stay laid out alike.
        self.first_corners = meshes.first_corners = meshes.first_corners if self.first_corners is None else self.first_corners
        self.tiles.choose(AGpu(), meshes, (3 * len(places), 0), 3 * len(places))

    def drawn(self, places: "list[float]") -> int:
        """Run this frame's passes over boxes at `places`, and hand back how many corners they draw."""
        self.tiles.still = "still"
        enabled, corners = self.tiles.enabled, 0
        for each in self.tiles.passes("scene", {"color_targets": ["atlas"], "extent": (4, 4), "depth_target": "depth"}):
            if not enabled[str(each.enabled_by)]:
                continue
            (target,), tile = each.arguments["color_targets"], each.arguments["first_instance"]
            if "index_ranges" not in each.arguments:
                laid_in = each.arguments["bindings"]
                self.held[target, tile] = set(self.held["still", tile]) if laid_in else set()
                continue
            view = float(self.tiles._laid_out[tile, 0, 3])
            drawn = corners_drawn(self.tiles.buffer, [(0, 3 * len(places))], each.arguments)
            self.held[target, tile] |= {(corner // 3, places[corner // 3], view) for corner in drawn}
            corners += len(drawn)
        self.tiles.drawn()
        return corners


def test_a_tile_holds_what_moves_over_what_stands_still_however_either_changes():
    chance = numpy.random.default_rng(7)
    views, places = [0.0, 10.0, 20.0], [0.0, 0.2, 0.4, 10.0, 10.3, 20.0]
    tiles = tiles_over(AGpu(), *views, taking_turns=False)
    atlases, drawn_again = Atlases(tiles), 0
    for frame in range(400):
        # Now and then something begins or ends moving, and a light does.
        moving = {(frame // 45) % 6, (frame // 70 + 3) % 6} if frame % 200 < 130 else set()
        for mesh in moving:
            places[mesh] += float(chance.uniform(-0.4, 0.4))
        if 150 < frame < 160:
            views[1] += 0.1
        tiles.lay_out(numpy.stack([looking_down_at(x) for x in views]), ("a", "b", "c"), numpy.zeros(3, bool))
        atlases.choose(places)
        chosen_now = list(tiles.chosen)
        if frame % 37 == 5:
            continue  # The frame was dropped: none of its passes ran.
        atlases.drawn(places)
        for tile in chosen_now:
            view = float(numpy.float32(-views[tile]))
            seen = {(mesh, x, view) for mesh, x in enumerate(places) if abs(x - views[tile]) <= 1.5}
            held = atlases.held["atlas", tile]
            assert seen <= held and all(x == places[mesh] and by == view for mesh, x, by in held), (frame, tile)
            drawn_again += 1
    assert drawn_again > 200


def the_simpler_drawn(tiles: TilesInTurns, meshes: Any, whole: "tuple[int, int]" = (0, 0)) -> "list[int]":
    """The corners the first tile draws of `meshes`, two balls of twelve corners and the simpler ones of the first."""
    tiles.choose(AGpu(), meshes, whole, 24)
    passes = tiles.passes("scene", {"color_targets": ["atlas"], "extent": (4, 4)})
    # The engine refuses a draw one of whose ranges reads past the indices it names.
    read_to = (numpy.frombuffer(bytes(tiles.buffer.data), "<u4").reshape(-1, 2) @ [1, 1]).max()
    assert all(each.arguments["index_count"] >= read_to for each in passes[1:4:2])
    return sorted(corner for each in passes[1:4:2] for corner in corners_drawn(tiles.buffer, [(0, 33)], each.arguments))


def two_balls(half: float, x: float = 0.0) -> Any:
    balls = [(first, IN_ITS_BOX, (x, 0.0, 0.0, half, half, half)) for first in (0, 12)]
    # Half a texel of a tile two wide and 1024 texels across, and five of them, for a ball half as wide as 1.
    return meshes_of(*balls, simpler=((0.0, 24.0, 6.0, 5e-4), (0.0, 30.0, 3.0, 5e-3)))


def test_a_tile_draws_a_mesh_as_simple_as_its_texels_tell_no_difference_finer_where_surfaces_read_it():
    the_other = list(range(12, 24))
    for half, taking_turns, drawn in (
        (1.0, True, [*the_other, *range(24, 30)]),
        (0.1, True, [*the_other, 30, 31, 32]),
        (10.0, True, [*range(12), *the_other]),
        (1.0, False, [*the_other, *range(24, 30)]),
        (0.15, True, [*the_other, 30, 31, 32]),
        (0.15, False, [*the_other, *range(24, 30)]),
    ):
        tiles = tiles_over(AGpu(), 0.0, taking_turns=taking_turns)
        assert the_simpler_drawn(tiles, two_balls(half)) == drawn, (half, taking_turns)


def test_the_see_through_meshes_are_drawn_as_they_are():
    assert the_simpler_drawn(tiles_over(AGpu(), 0.0), two_balls(0.1), (0, 12)) == list(range(24))


def test_a_mesh_that_grows_is_drawn_finer_at_once_and_one_that_shrinks_stays_as_it_was_drawn():
    tiles, the_other = tiles_over(AGpu(), 0.0), list(range(12, 24))
    meshes = two_balls(0.1)
    for half, drawn in ((0.1, [30, 31, 32]), (1.0, [*range(24, 30)]), (0.9, [*range(24, 30)])):
        grown = two_balls(half)
        meshes.middles, meshes.halves = grown.middles, grown.halves
        assert the_simpler_drawn(tiles, meshes) == sorted([*drawn, *the_other])
        assert tiles.draws_and_indices(len(tiles._meshes), len(tiles._meshes))[1] in (0, len(drawn) + 12)
        for which in range(2):
            held = tiles._written.reshape(-1, len(tiles._meshes))[which]
            assert tiles.draws_and_indices(which * len(tiles._meshes), len(tiles._meshes)) == tiles._draws_and_indices_of(held)
        tiles.drawn()


def test_only_what_moves_is_drawn_again_once_the_rest_has_stood_still():
    places = [0.0, 0.2, 0.4]
    tiles = tiles_over(AGpu(), 0.0, taking_turns=False)
    atlases, corners = Atlases(tiles), []
    for _ in range(4):
        places[2] += 0.01
        atlases.choose(places)
        corners.append(atlases.drawn(places))
    assert corners == [9, 9, 3, 3], "all, then the two that stand still beside the one that moves, then that one"

    for _ in range(STILL_AFTER + 1):
        atlases.choose(places)
        assert tiles.chosen == []
    places[0] += 0.01
    atlases.choose(places)
    assert atlases.drawn(places) == 9, "the one that came to rest is kept from now on"


def test_what_moved_and_came_to_rest_while_every_frame_was_dropped_is_drawn_where_it_stands():
    for mesh_moves, light_moves in ((0.3, 0.0), (0.0, 0.3)):
        places, tiles = [0.0, 0.2], tiles_over(AGpu(), 0.0, taking_turns=False)
        atlases = Atlases(tiles)
        for _ in range(3):
            atlases.choose(places)
            atlases.drawn(places)
        places[0] += mesh_moves
        tiles.lay_out(numpy.stack([looking_down_at(light_moves)]), ("light 0",), numpy.zeros(1, bool))
        for _ in range(STILL_AFTER + 2):
            atlases.choose(places)
        atlases.drawn(places)
        view = float(numpy.float32(-light_moves))
        assert atlases.held["atlas", 0] == {(0, places[0], view), (1, places[1], view)}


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
    assert tiles.draws_and_indices(0, len(tiles._meshes))[1] == 3
    # Its rays let go of, every surface reads the tile, which draws both.
    tiles.lay_out(numpy.stack([looking_down_at(0.0)]), ("light 0",), numpy.array([False]))
    assert chosen(tiles, gpu, meshes, 6) == [0]
    assert tiles.draws_and_indices(0, len(tiles._meshes))[1] == 6


def test_the_passes_are_made_again_only_where_they_are_drawn_with_something_else():
    gpu, tiles = AGpu(), tiles_over(AGpu(), 0.0, 10.0)
    tiles.choose(gpu, boxes_at(0.0, 10.0), (0, 0), 6)

    def passes(constants: bytes, target: str = "atlas") -> "list[Any]":
        return tiles.passes("scene", {"color_targets": [target], "extent": (4, 4), "push_constants": PerFrame(constants)})

    first = passes(b"one ")
    again = passes(b"two ")
    assert all(one is other for one, other in zip(first, again, strict=True)), "a frame's program compares none"
    assert again[1].arguments["push_constants"].data == b"two "
    assert passes(b"two ", "another")[2].arguments["color_targets"] == ["another"]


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
