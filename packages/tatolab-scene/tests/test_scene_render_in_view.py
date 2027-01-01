# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A view of Scene Render draws only the meshes it may see: those whose box reaches into the picture,
and any its shader may place elsewhere. As the camera moves, which ranges its draws read stays, and
only what the ranges hold is written."""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest
from materialx_stand_ins import StandInBuffer, StandInGpu
from scene_render_stand_ins import a_scene_render, kernel_labeled, matte_kernel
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


def meshes_of(*meshes: "tuple[int, int, tuple[float, ...]]") -> MeshesShown:
    """The meshes of a drawing, each its first corner, where it is shown and its box's middle and
    half its widths."""
    first_corners, shown, boxes = zip(*meshes) if meshes else ((), (), ())
    held = MeshesShown()
    held.take_up(
        SimpleNamespace(
            meshes_shown=[
                numpy.array(first_corners, dtype="<u4").tobytes(),
                bytes(shown),
                numpy.array(boxes, dtype="<f8").tobytes(),
                bytes(8 * len(first_corners)),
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
    whole = (6, 6)

    ranges.take_up(gpu, meshes, [(0, 6), whole, (12, 3)], ALONG_MINUS_Z, whole)

    (buffer,) = gpu.index_buffers
    as_ordered = [(0, 6), (9, 3), (6, 3), (12, 3)]
    assert corners_drawn(buffer, as_ordered, ranges.which_ranges(0, 15)) == [3, 4, 5, 9, 10, 11, 6, 7, 8]


def test_the_nearest_meshes_are_drawn_first_and_what_the_view_orders_itself_stays_last():
    def a_box(ahead: float, long: float = 1.0) -> "tuple[float, ...]":
        return (0.0, 0.0, -ahead, 1.0, 1.0, long)

    # A wall all along the way, two things beside each other, a near one, two veils and the background.
    boxes = [a_box(45.0, 45.0), a_box(20.0), a_box(20.5), a_box(5.0), a_box(3.0), a_box(30.0)]
    meshes = meshes_of(*((3 * at, IN_ITS_BOX, box) for at, box in enumerate(boxes)), (18, ANYWHERE, a_box(0.0)))
    gpu, ranges = StandInGpu(), RangesInView(nearest_first=True)
    veils = (12, 6)
    runs = [(0, 12), veils, (18, 3)]

    ranges.take_up(gpu, meshes, runs, ALONG_MINUS_Z, veils)

    drawn = corners_drawn(gpu.index_buffers[0], runs, ranges.which_ranges(0, 21))
    assert drawn[::3] == [9, 3, 6, 0, 12, 15, 18]
    assert ranges.draws_and_indices(0, 6) == (4, 21), "the two beside each other are one draw, and so is all from the veils on"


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


def drawn_by(draw: "dict[str, Any]") -> "list[int]":
    ranges = numpy.frombuffer(bytes(draw["index_ranges"].data), dtype="<u4").reshape(-1, 2)
    indices = numpy.frombuffer(bytes(draw["index_buffer"].data), dtype="<u4")
    read = ranges[draw["first_range"] :][: draw["range_count"]].tolist()
    window = (draw.get("first_index", 0), draw.get("first_index", 0) + draw["index_count"])
    assert all(window[0] <= first and first + count <= window[1] for first, count in read), "as the engine asks"
    return [corner for first, count in read for corner in indices[first : first + count].tolist()]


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
