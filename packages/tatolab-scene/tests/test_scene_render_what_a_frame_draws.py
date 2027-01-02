# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render reports the triangles, lights and draw calls of each frame, those the frame really
draws: a pass that does not run draws none, copies are each drawn, and a mesh out of view is not."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import a_scene_render, the_room
from tatolab.scene import scene_render_what_a_frame_draws
from tatolab.scene.scene_render_frame_passes import FramePass
from tatolab.scene.scene_render_frame_program import Counts, FramePlan
from tatolab.scene.scene_render_in_view import RangesInView
from tatolab.scene.scene_render_laid_over import Place, RangesLaidOver
from tatolab.scene.scene_render_what_a_frame_draws import draw_calls_and_triangles
from tatolab.scene.scene_state import AddedLight, SceneState
from test_preview_surfaces_through_materialx import SURFACES_USDA
from test_scene_render_in_view import ALONG_MINUS_Z, IN_ITS_BOX, StandInGpu, meshes_of


def a_pass(enabled_by: "str | None" = None, **arguments: Any) -> FramePass:
    return FramePass("color", object(), arguments, enabled_by)


def test_each_draw_counts_the_triangles_of_all_its_copies_and_a_pass_that_does_not_run_none():
    plan = FramePlan(
        [
            a_pass(index_count=30),
            a_pass(vertex_count=3),
            a_pass(index_count=12, instance_count=6),
            a_pass(vertex_count=36, draw_counts=Counts({"instance_count": 100, "first_instance": 0})),
            a_pass(index_count=0, draw_counts=Counts({"first_index": 5, "index_count": 9})),
            a_pass("shadows", index_count=3000),
            a_pass("reflections", index_count=6),
            a_pass(group_count=(8, 8, 1)),
        ],
        enabled={"shadows": False, "reflections": True},
    )
    assert draw_calls_and_triangles(plan, []) == (6, 10 + 1 + 24 + 1200 + 3 + 2)


def test_a_pass_of_ranges_makes_a_draw_of_each_stretch_left_in_view():
    before, behind = (0.0, 0.0, -10.0, 1.0, 1.0, 1.0), (0.0, 0.0, 10.0, 1.0, 1.0, 1.0)
    ranges = RangesInView()
    meshes = meshes_of(*((3 * at, IN_ITS_BOX, box) for at, box in enumerate((before, before, behind, before))))
    ranges.take_up(StandInGpu(), meshes, [(0, 12)], ALONG_MINUS_Z)

    whole = a_pass(first_index=0, index_count=12, **ranges.drawn_from(0, 12))
    behind_alone = a_pass(first_index=6, index_count=3, **ranges.drawn_from(6, 3))
    assert draw_calls_and_triangles(FramePlan([whole, behind_alone]), [RangesInView(), ranges]) == (2, 3), (
        "the first two meshes in one draw, the last in another, and none of the one behind the camera"
    )


def test_a_place_see_through_meshes_are_laid_over_in_makes_a_draw_of_each_stretch_of_its_own():
    nearer, farther = Place(0, 0, None, [(3, 3), (6, 6), (0, 3)]), Place(0, 0, None, [(12, 3)])
    ranges = RangesLaidOver()
    ranges.take_up(StandInGpu(), [(0, 3), (3, 3), (6, 6), (12, 3)], 30, [farther, nearer], [(6, 3)])

    passes = [a_pass(index_ranges=ranges.buffer, draw_counts=place.counts) for place in (farther, nearer)]

    assert draw_calls_and_triangles(FramePlan(passes), [ranges]) == (1 + 2, 1 + 4)
    assert draw_calls_and_triangles(FramePlan([a_pass(**ranges.far_sides())]), [ranges]) == (1, 1)


def test_a_frame_is_counted_with_the_ranges_its_see_through_surfaces_are_drawn_by(tmp_path: Path):
    scene = tmp_path / "surfaces.usda"
    scene.write_text(SURFACES_USDA)
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(scene)))
    counted: "list[Any]" = []

    def counting(plan: FramePlan, in_view: Any) -> "tuple[int, int]":
        counted.append(in_view)
        return draw_calls_and_triangles(plan, in_view)

    with pytest.MonkeyPatch.context() as patched:
        patched.setattr(scene_render_what_a_frame_draws, "draw_calls_and_triangles", counting)
        each_frame(ctx)

    assert any(isinstance(each, RangesLaidOver) and each.buffer is not None for each in counted[0])


def test_each_frame_reports_what_it_drew_beside_its_passes(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    each_frame(ctx)
    assert ctx.values == {}, "a frame with nothing to draw drew nothing to report"

    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    (passes,) = ctx.gpu_limited_access.batches
    assert ctx.values["draw calls"][-1] == len(passes)
    assert ctx.values["lights"][-1] == 0
    drawn_over_the_whole_picture = ctx.values["draw calls"][-1] - 3
    assert ctx.values["triangles"][-1] == 3 * 2 + drawn_over_the_whole_picture, (
        "the floor's two in its depth, color and material passes, and one covering the picture in each other"
    )


def test_each_frame_reports_the_lights_of_each_kind_and_how_many_a_pixel_goes_through(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = str(the_room(tmp_path))
    lights = (AddedLight("Key", "rect"), AddedLight("Fill", "rect"), AddedLight("Sun", "distant"))
    states.waiting.append(SceneState(room, lights=lights))
    each_frame(ctx)
    reported = {name: values[-1] for name, values in ctx.values.items()}
    assert {name: count for name, count in reported.items() if name.endswith(" lights")} == {
        "distant lights": 1, "sphere lights": 0, "spot lights": 0, "rect lights": 2, "disk lights": 0, "dome lights": 0,
    }
    assert reported["lights"] == reported["lights each lit pixel goes through"] == 3

    states.waiting.append(SceneState(room))
    each_frame(ctx)
    assert (ctx.values["lights"][-1], ctx.values["lights each lit pixel goes through"][-1]) == (0, 1), (
        "a scene without lights is lit by one of the shader's own"
    )
