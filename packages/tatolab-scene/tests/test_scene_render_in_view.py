# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A view of Scene Render draws only the meshes it may see: those whose box reaches into the picture,
and any its shader may place elsewhere. As the camera moves, which ranges its draws read stays, and
only what the ranges hold is written."""

from __future__ import annotations

import math
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest
from materialx_stand_ins import StandInBuffer, StandInGpu
from scene_render_stand_ins import EditorViewInputs, a_camera_at, a_scene_render, drawn_by, kernel_labeled, matte_kernel
from tatolab.scene import _native
from tatolab.scene.scene_render_in_view import MeshesShown, RangesInView
from tatolab.scene.scene_render_see_through import indices_of
from tatolab.scene.scene_state import SceneState

IN_ITS_BOX, ANYWHERE, NOWHERE = 0, 1, 2

#: Looks along -Z from the origin, as wide as it is tall, a right angle across, from 1 to 100.
ALONG_MINUS_Z = (
    ((1.0, 0.0, 0.0, 0.0), (0.0, 1.0, 0.0, 0.0), (0.0, 0.0, -100.0 / 99.0, -100.0 / 99.0), (0.0, 0.0, -1.0, 0.0)),
    (0.0, 0.0, 0.0),
    (0.0, 0.0, -1.0),
    1.0,
    100.0,
    False,
)


def meshes_of(
    *meshes: "tuple[int, int, tuple[float, ...]]", simpler: "tuple[tuple[float, ...], ...]" = ()
) -> MeshesShown:
    """The meshes of a drawing, each its first corner, where it is shown and its box's middle and
    half its widths, then the `simpler` ones."""
    first_corners, shown, boxes = zip(*meshes) if meshes else ((), (), ())
    held = MeshesShown()
    held.take_up(
        SimpleNamespace(
            meshes_shown=[
                numpy.array(first_corners, dtype="<u4").tobytes(),
                bytes(shown),
                numpy.array(boxes, dtype="<f8").tobytes(),
                bytes(8 * len(first_corners)),
                numpy.array(simpler, dtype="<f8").tobytes(),
            ],
            vertices_generation=1,
            vertex_of_each_corner=b"",
        )
    )
    return held


def corners_drawn(buffer: StandInBuffer, runs: "list[tuple[int, int]]", which: "dict[str, int]") -> "list[int]":
    """The corners the ranges `which` of `buffer` draw from an index buffer of `runs`."""
    ranges = numpy.frombuffer(bytes(buffer.data), dtype="<u4").reshape(-1, 2)
    indices = numpy.frombuffer(indices_of(runs, numpy.arange(4096, dtype="<u4")), dtype="<u4")
    read = ranges[which["first_range"] :][: which["range_count"]]
    return [corner for first, count in read.tolist() for corner in indices[first : first + count].tolist()]


@pytest.mark.parametrize(
    ("at", "seen"),
    [
        ((0.0, 0.0, -10.0), True),
        ((0.0, 0.0, 10.0), False),
        ((10.9, 0.0, -10.0), True),
        ((14.0, 0.0, -10.0), False),
        ((0.0, -14.0, -10.0), False),
        ((0.0, 0.0, -100.5), True),
        ((0.0, 0.0, -102.0), False),
        ((float("nan"), 0.0, 0.0), True),
    ],
)
def test_a_mesh_is_seen_where_its_box_reaches_into_the_picture(at: "tuple[float, float, float]", seen: bool):
    meshes = meshes_of((0, IN_ITS_BOX, (*at, 1.0, 1.0, 1.0)))

    assert meshes.seen_through(ALONG_MINUS_Z)[0].tolist() == [seen, True]


def test_what_stands_kilometers_off_at_the_back_of_a_scene_is_seen_from_a_camera_that_draws_from_a_centimeter_on(
    tmp_path: Path,
):
    wall = "point3f[] points = [(-7000, -7000, 0), (7000, -7000, 0), (7000, 7000, 0), (-7000, 7000, 0)]"
    walls = "".join(
        f"""
def Mesh "Wall{turn}" {{
    int[] faceVertexCounts = [4]
    int[] faceVertexIndices = [0, 1, 2, 3]
    {wall}
    matrix4d xformOp:transform = ({x_axis}, (0, 1, 0, 0), {z_axis}, ({x}, 0, {z}, 1))
    uniform token[] xformOpOrder = ["xformOp:transform"]
}}"""
        for turn, (x_axis, z_axis, x, z) in enumerate(
            [
                ("(1, 0, 0, 0)", "(0, 0, 1, 0)", 0, -7000),
                ("(0, 0, 1, 0)", "(-1, 0, 0, 0)", 7000, 0),
                ("(-1, 0, 0, 0)", "(0, 0, -1, 0)", 0, 7000),
                ("(0, 0, -1, 0)", "(1, 0, 0, 0)", -7000, 0),
            ]
        )
    )
    scene, scratch = tmp_path / "walls.usda", tmp_path / "scratch"
    scene.write_text("#usda 1.0\n( metersPerUnit = 1 )\n" + walls)
    scratch.mkdir()
    drawing = _native.SceneStage(scene, "", scratch).drawing_textures()
    meshes = MeshesShown()
    meshes.take_up(drawing)

    for step in range(72):
        turned = math.radians(5.0 * step)
        cosine, sine = math.cos(turned), math.sin(turned)
        world = (cosine, 0.0, sine, 0.5, 0.0, 1.0, 0.0, 1.6, -sine, 0.0, cosine, 0.3, 0.0, 0.0, 0.0, 1.0)
        view, _, _ = drawing.editor_view(1920, 1080, world, 50.0)
        assert view[3] == pytest.approx(0.01)
        # The camera looks along its -Z.
        before_it = numpy.argmax([cosine, -sine, -cosine, sine])
        assert meshes.seen_through(view)[0][before_it], f"the wall before a camera turned {5 * step} degrees"


def test_a_mesh_shown_anywhere_is_always_seen_and_an_instanced_object_s_never():
    before, behind = (0.0, 0.0, -10.0, 1.0, 1.0, 1.0), (0.0, 0.0, 10.0, 1.0, 1.0, 1.0)

    meshes = meshes_of((0, ANYWHERE, behind), (3, NOWHERE, before))

    assert meshes.seen_through(ALONG_MINUS_Z)[0].tolist() == [True, False, True]


def test_the_ranges_draw_the_meshes_in_view_in_the_order_the_index_buffer_holds_them():
    before, behind = (0.0, 0.0, -10.0, 1.0, 1.0, 1.0), (0.0, 0.0, 10.0, 1.0, 1.0, 1.0)
    meshes = meshes_of((0, IN_ITS_BOX, before), (6, IN_ITS_BOX, behind), (9, IN_ITS_BOX, before), (12, IN_ITS_BOX, before))
    # The first mesh, then the last, then the two between them.
    runs = [(0, 6), (12, 3), (6, 6)]
    gpu, ranges = StandInGpu(), RangesInView()

    ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z)

    (buffer,) = gpu.index_buffers
    assert corners_drawn(buffer, runs, ranges.which_ranges(0, 15)) == [0, 1, 2, 3, 4, 5, 12, 13, 14, 9, 10, 11]
    assert corners_drawn(buffer, runs, ranges.which_ranges(6, 3)) == [12, 13, 14], "a draw of one mesh"
    assert corners_drawn(buffer, runs, ranges.which_ranges(9, 3)) == [], "and of one not seen"


def test_a_camera_that_turns_writes_what_the_ranges_hold_and_moves_none():
    meshes = meshes_of(*((3 * at, IN_ITS_BOX, (0.0, 0.0, side, 1.0, 1.0, 1.0)) for at, side in enumerate((-10.0, 10.0))))
    turned = (tuple((x, y, -z, w) for x, y, z, w in ALONG_MINUS_Z[0]), *ALONG_MINUS_Z[1:])
    runs = [(0, 6)]
    gpu, ranges = StandInGpu(), RangesInView()
    ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z)
    (buffer,) = gpu.index_buffers
    first = corners_drawn(buffer, runs, ranges.which_ranges(0, 6))
    drawn_from = ranges.drawn_from(0, 6)

    ranges.take_up(gpu, meshes, runs, turned)

    assert (first, corners_drawn(buffer, runs, ranges.which_ranges(0, 6))) == ([0, 1, 2], [3, 4, 5])
    assert ranges.drawn_from(0, 6) == drawn_from
    assert gpu.index_buffers == [buffer]


def test_the_ranges_are_written_again_once_a_mesh_they_leave_out_is_seen_or_much_less_is_left():
    # Before the camera, just beside the picture, and well beside it.
    middles = ((0.0, 0.0, -10.0), (12.5, 0.0, -10.0), (30.0, 0.0, -10.0))
    meshes = meshes_of(*((3 * at, IN_ITS_BOX, (*middle, 1.0, 1.0, 1.0)) for at, middle in enumerate(middles)))
    runs = [(0, 9)]
    gpu, ranges = StandInGpu(), RangesInView()

    def drawn_moved(by: float) -> "list[int]":
        across, *others = ALONG_MINUS_Z[0]
        ranges.take_up(gpu, meshes, runs, (((*across[:3], -by), *others), *ALONG_MINUS_Z[1:]))
        return corners_drawn(gpu.index_buffers[0], runs, ranges.which_ranges(0, 9))

    assert drawn_moved(0.0) == [0, 1, 2, 3, 4, 5], "what is just beside the picture is drawn too"
    written = bytes(gpu.index_buffers[0].data)
    assert drawn_moved(2.0) == [0, 1, 2, 3, 4, 5]
    assert bytes(gpu.index_buffers[0].data) == written
    assert drawn_moved(20.0) == [3, 4, 5, 6, 7, 8], "the last has come into view"
    assert drawn_moved(40.0) == [6, 7, 8], "nothing new is seen and half is left"


def test_what_a_view_orders_anew_is_all_drawn_and_leaves_the_ranges_as_they_are():
    before, behind = (0.0, 0.0, -10.0, 1.0, 1.0, 1.0), (0.0, 0.0, 10.0, 1.0, 1.0, 1.0)
    meshes = meshes_of(*((3 * at, IN_ITS_BOX, box) for at, box in enumerate((behind, before, behind, before, behind))))
    gpu, ranges = StandInGpu(), RangesInView()
    runs = [(0, 6), (6, 6), (12, 3)]

    ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z, [(9, 3), (6, 3)])
    (buffer,) = gpu.index_buffers
    which = ranges.which_ranges(0, 15)
    assert corners_drawn(buffer, runs, which) == [3, 4, 5, 9, 10, 11, 6, 7, 8]

    ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z, [(6, 3), (9, 3)])
    assert gpu.index_buffers == [buffer] and ranges.which_ranges(0, 15) == which
    assert corners_drawn(buffer, runs, which) == [3, 4, 5, 6, 7, 8, 9, 10, 11]


def test_another_order_writes_the_ranges_of_the_meshes_laid_over_each_other_alone():
    ahead = (0.0, 0.0, -10.0, 1.0, 1.0, 1.0)
    # A far wall, the background, three veils of other sizes and a simpler one of the wall, which is drawn first.
    firsts = (0, 3, 6, 9, 15)
    simpler = ((0.0, 18.0, 3.0, 1e-9),)
    meshes = meshes_of(*((first, ANYWHERE if first == 3 else IN_ITS_BOX, ahead) for first in firsts), simpler=simpler)
    runs = [(0, 6), (6, 12), (18, 3)]
    gpu, ranges = StandInGpu(), RangesInView(nearest_first=True)
    ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z, [(6, 3), (9, 6), (15, 3)])
    (buffer,) = gpu.index_buffers
    writes: "list[tuple[int, int]]" = []
    lands = buffer.write

    def noting(data: bytes, offset: int = 0) -> None:
        writes.append((len(data), offset))
        lands(data, offset)

    buffer.write = noting  # pyright: ignore[reportAttributeAccessIssue]
    ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z, [(15, 3), (6, 3), (9, 6)])

    assert corners_drawn(buffer, runs, ranges.which_ranges(0, 21)) == [18, 19, 20, 3, 4, 5, 15, 16, 17, *range(6, 15)]
    assert [size for size, _ in writes] == [3 * 8], "one range for each veil"
    # The farthest two, as of a card at the first corners of the three, then the last.
    assert corners_drawn(buffer, runs, ranges.drawn_in_turn((6, 6))) == [15, 16, 17, 6, 7, 8]
    assert corners_drawn(buffer, runs, ranges.drawn_in_turn((12, 6))) == [*range(9, 15)]

    def fails(data: bytes, offset: int = 0) -> None:
        raise RuntimeError("the write failed")

    buffer.write = fails  # pyright: ignore[reportAttributeAccessIssue]
    with pytest.raises(RuntimeError, match="the write failed"):
        ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z, [(6, 3), (15, 3), (9, 6)])
    buffer.write = lands
    ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z, [(6, 3), (15, 3), (9, 6)])
    assert corners_drawn(buffer, runs, ranges.which_ranges(0, 21))[6:] == [6, 7, 8, 15, 16, 17, *range(9, 15)]


def test_hiding_a_mesh_with_simpler_ones_leaves_which_ranges_a_turn_draws():
    ahead = (0.0, 0.0, -10.0, 1.0, 1.0, 1.0)
    simpler = ((0.0, 6.0, 3.0, 1e-9),)
    gpu, ranges = StandInGpu(), RangesInView(nearest_first=True)

    def a_turn_while(shown: int) -> "tuple[dict[str, Any], list[int]]":
        meshes = meshes_of((0, shown, ahead), (3, IN_ITS_BOX, ahead), simpler=simpler)
        runs = [(0, 3), (3, 3), (6, 3)]
        ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z, [(3, 3)])
        turn = ranges.drawn_in_turn((3, 3))
        return turn, corners_drawn(turn["index_ranges"], runs, turn)

    shown, hidden = a_turn_while(IN_ITS_BOX), a_turn_while(NOWHERE)
    assert shown == hidden and shown[1] == [3, 4, 5], "or the frame would be declared again"


def test_the_nearest_meshes_are_drawn_first_and_what_the_view_orders_itself_stays_last():
    def a_box(ahead: float, long: float = 1.0) -> "tuple[float, ...]":
        return (0.0, 0.0, -ahead, 1.0, 1.0, long)

    # A wall all along the way, two things beside each other, a near one, two veils and the background.
    boxes = [a_box(45.0, 45.0), a_box(20.0), a_box(20.5), a_box(5.0), a_box(3.0), a_box(30.0)]
    meshes = meshes_of(*((3 * at, IN_ITS_BOX, box) for at, box in enumerate(boxes)), (18, ANYWHERE, a_box(0.0)))
    gpu, ranges = StandInGpu(), RangesInView(nearest_first=True)
    runs = [(0, 12), (12, 6), (18, 3)]

    ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z, [(12, 3), (15, 3)])

    drawn = corners_drawn(gpu.index_buffers[0], runs, ranges.which_ranges(0, 21))
    assert drawn[::3] == [9, 3, 6, 0, 12, 15, 18]
    assert ranges.draws_and_indices(0, 7) == (4, 21), "the two beside each other are one draw, and so is all from the veils on"


def test_what_the_ranges_draw_is_counted_again_once_they_change():
    gpu, ranges = StandInGpu(), RangesInView()
    runs, ahead = [(0, 3), (3, 3), (6, 6)], (0.0, 0.0, -5.0, 1.0, 1.0, 1.0)
    ranges.take_up(gpu, meshes_of((0, IN_ITS_BOX, ahead), (3, IN_ITS_BOX, ahead), (6, IN_ITS_BOX, ahead)), runs, ALONG_MINUS_Z)
    assert [ranges.draws_and_indices(0, count) for count in (3, 2, 3)] == [(1, 12), (1, 6), (1, 12)]

    hidden = meshes_of((0, IN_ITS_BOX, ahead), (3, NOWHERE, ahead), (6, IN_ITS_BOX, ahead))
    ranges.take_up(gpu, hidden, runs, ALONG_MINUS_Z)
    told = {(first, count): ranges.draws_and_indices(first, count) for first, count in ((0, 3), (0, 2), (1, 1), (1, 2))}
    assert told == {(0, 3): (2, 9), (0, 2): (1, 3), (1, 1): (0, 0), (1, 2): (1, 6)}

    ranges.take_up(gpu, hidden, runs[:1], ALONG_MINUS_Z)
    assert ranges.draws_and_indices(0, 1) == (1, 3)


def test_what_the_ranges_draw_is_counted_again_once_those_laid_over_each_other_change_places():
    gpu, ranges, ahead = StandInGpu(), RangesInView(), (0.0, 0.0, -5.0, 1.0, 1.0, 1.0)
    meshes = meshes_of((0, IN_ITS_BOX, ahead), (3, IN_ITS_BOX, ahead), (9, IN_ITS_BOX, ahead))
    for laid_over, first in ([(0, 3), (3, 6), (9, 3)], 3), ([(3, 6), (0, 3), (9, 3)], 6):
        ranges.take_up(gpu, meshes, [(0, 12)], ALONG_MINUS_Z, laid_over)
        assert ranges.draws_and_indices(0, 1)[1] == first


def test_a_drawing_of_no_mesh_draws_every_corner():
    gpu, ranges = StandInGpu(), RangesInView()

    ranges.take_up(gpu, meshes_of(), [(0, 3)], ALONG_MINUS_Z)

    assert corners_drawn(gpu.index_buffers[0], [(0, 3)], ranges.which_ranges(0, 3)) == [0, 1, 2]


TWO_BOXES = """#usda 1.0
( upAxis = "Y" )
def Camera "Camera" { }
def Mesh "Before" {
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(0, 0, -5), (1, 0, -5), (0, 1, -5)]
}
def Mesh "Behind" {
    int[] faceVertexCounts = [3, 3]
    int[] faceVertexIndices = [0, 1, 2, 0, 1, 2]
    point3f[] points = [(0, 0, 5), (1, 0, 5), (0, 1, 5)]
}
"""


def test_each_pass_of_the_scene_leaves_out_the_mesh_behind_the_camera(tmp_path: Path):
    scene = tmp_path / "scene.usda"
    scene.write_text(TWO_BOXES)
    corners = _native.SceneStage(str(scene), "", str(tmp_path)).drawing_textures().corner_count
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(scene)))

    each_frame(ctx)

    assert corners == 9
    for label in ("scene-render-depth", "scene-render-color"):
        assert drawn_by(kernel_labeled(ctx, label).draws[0]) == [0, 1, 2], label
    assert [drawn_by(draw) for draw in matte_kernel(ctx).draws] == [[0, 1, 2]]


#: A ball of two simpler ones, 10 away and as good as at the eye, each step farther off it.
A_BALL = (0, IN_ITS_BOX, (0.0, 0.0, -11.0, 1.0, 1.0, 1.0))
SIMPLER_BALLS = ((0.0, 24.0, 6.0, 5e-4), (0.0, 30.0, 3.0, 5e-3))


def moved_away(by: float) -> Any:
    """`ALONG_MINUS_Z` from an eye `by` farther back."""
    return (tuple((*row[:3], row[3] - by * row[2]) for row in ALONG_MINUS_Z[0]), *ALONG_MINUS_Z[1:])


@pytest.mark.parametrize(("by", "steps"), [(-9.5, 0), (0.0, 1), (20.0, 2)])
def test_a_mesh_is_drawn_the_simpler_the_farther_it_stands(by: float, steps: int):
    meshes = meshes_of(A_BALL, (12, IN_ITS_BOX, A_BALL[2]), simpler=SIMPLER_BALLS)

    assert meshes.seen_through(moved_away(by))[2].tolist() == [steps, 0, 0]


def test_a_mesh_shown_anywhere_is_drawn_as_it_is():
    meshes = meshes_of((0, ANYWHERE, A_BALL[2]), simpler=SIMPLER_BALLS)

    assert meshes.seen_through(moved_away(50.0))[2].tolist() == [0, 0]


def test_every_view_s_draws_hold_the_one_as_simple_as_it_is_drawn():
    meshes = meshes_of(A_BALL, (12, IN_ITS_BOX, A_BALL[2]), simpler=SIMPLER_BALLS)
    # As the depth pass holds them, all corners in order, and as a material's draw does.
    for nearest_first, given in ((True, [(0, 33)]), (False, meshes.pieces.with_the_simpler([(0, 12)]))):
        gpu, ranges = StandInGpu(), RangesInView(nearest_first)
        count = sum(each for _, each in given)
        expected = {0.0: [*range(24, 30)], 20.0: [30, 31, 32], -9.5: [*range(12)]}
        for by, ball in expected.items():
            ranges.take_up(gpu, meshes, given, moved_away(by))
            drawn = corners_drawn(gpu.index_buffers[0], given, ranges.which_ranges(0, count))
            assert sorted(set(drawn) - set(range(12, 24))) == ball
            assert (set(range(12, 24)) <= set(drawn)) == nearest_first


def test_a_far_mesh_is_drawn_as_it_is_where_it_is_picked():
    meshes = meshes_of(A_BALL, simpler=((0.0, 12.0, 6.0, 5e-4),))
    gpu, ranges = StandInGpu(), RangesInView(as_they_are=True)

    ranges.take_up(gpu, meshes, [(0, 18)], moved_away(50.0))

    assert corners_drawn(gpu.index_buffers[0], [(0, 18)], ranges.which_ranges(0, 18)) == [*range(12)]


def test_the_simpler_ones_of_whole_meshes_among_the_runs_come_after_them():
    meshes = meshes_of(A_BALL, (12, IN_ITS_BOX, A_BALL[2]), simpler=(*SIMPLER_BALLS, (12.0, 33.0, 3.0, 1e-3)))

    assert meshes.pieces.with_the_simpler([(12, 12)]) == [(12, 12), (33, 3)]
    assert meshes.pieces.with_the_simpler([(0, 24)]) == [(0, 24), (24, 6), (30, 3), (33, 3)]


A_FINE_BALL = """#usda 1.0
( upAxis = "Y" )
def Camera "Camera" { }
def Sphere "Ball" {
    double radius = 1
    double3 xformOp:translate = (0, 0, -DISTANCE)
    uniform token[] xformOpOrder = ["xformOp:translate"]
}
"""


def test_the_depth_and_the_color_of_a_far_ball_are_of_the_same_simpler_one(tmp_path: Path):
    drawn = {}
    for distance in (3, 60):
        scene = tmp_path / f"scene-{distance}.usda"
        scene.write_text(A_FINE_BALL.replace("DISTANCE", str(distance)))
        each_frame, ctx, states, _, _ = a_scene_render()
        states.waiting.append(SceneState(str(scene)))
        each_frame(ctx)
        of_each = [
            drawn_by(kernel_labeled(ctx, "scene-render-depth").draws[0]),
            drawn_by(kernel_labeled(ctx, "scene-render-color").draws[0]),
            *[drawn_by(draw) for draw in matte_kernel(ctx).draws],
        ]
        assert all(sorted(each) == sorted(of_each[0]) for each in of_each)
        drawn[distance] = len(of_each[0])

    assert 0 < drawn[60] < drawn[3] / 2


def test_the_editor_view_draws_a_far_ball_as_it_is_in_its_color_and_its_surfaces(tmp_path: Path):
    scene = tmp_path / "scene.usda"
    scene.write_text(A_FINE_BALL.replace("DISTANCE", "60"))
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 0.0, 0.0), (0.0, 0.0, -60.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)

    of_color, of_surfaces = (
        sorted(len(drawn_by(draw)) for draw in kernel.draws)
        for kernel in (kernel_labeled(ctx, "scene-render-color"), matte_kernel(ctx))
    )
    # The simpler one of the picture, and the whole ball of the editor view.
    assert of_color == of_surfaces
    assert len(of_color) == 2 and of_color[0] < of_color[1] / 2
