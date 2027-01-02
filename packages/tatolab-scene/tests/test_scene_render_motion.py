# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render measures how far each pixel moved since the last frame it drew: from that frame's
camera, the records its meshes were placed by and each copy's place, and from none where the
picture was cut to."""

from __future__ import annotations

import math
import shutil
import struct
import subprocess
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest
from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled, the_room
from tatolab.scene import SceneState, scene_render_uploaded_drawing
from tatolab.scene.scene_render_finish import ANTI_ALIASING_FRAGMENT_SLANG
from tatolab.scene.scene_render_instances import FLOATS_PER_ROW, instance_rows
from tatolab.scene.scene_render_material_pictures import MOST_MATERIAL_PICTURES
from tatolab.scene.scene_render_motion import (
    CAMERA_MOTION_PUSH_CONSTANT_FORMAT,
    FRAME_BEFORE_BINDING,
    FRAME_BEFORE_FORMAT,
    NOWHERE_IN_THE_FRAME_BEFORE,
    ONE_OVER_THE_DISTANCE_BEFORE_SLANG,
    RECORDS_BEFORE_BINDING,
    SCENE_RENDER_DEPTH_AND_MOTION_FRAGMENT_SLANG,
    SCENE_RENDER_DEPTH_AND_MOTION_VERTEX_SLANG,
    WHOLE_MOTION_FRAGMENT_SLANG,
    FrameMeasured,
    SceneMotion,
    camera_motion_push_constants,
    is_a_cut,
)
from tatolab.scene.scene_render_occlusion import rays_of
from tatolab.scene.scene_render_lights_casting_shadows import MOST_SHADOW_TILES
from test_scene_render_instances import copies_of, rows_read_by, with_dots
from test_scene_render_moved_prims import declarations, the_floor_at
from test_scene_render_occlusion import a_perspective_view, an_orthographic_view
from test_scene_render_shadows import the_lit_room


def measured_by(draw: "dict[str, Any]") -> "tuple[list[float], bool, tuple[float, float], bool]":
    """What `draw` of the depth and normals pass measures the motion by: the frame before's clip
    columns, whether its records changed, the picture's size, and whether there is a frame before."""
    numbers = struct.unpack(FRAME_BEFORE_FORMAT, bytes(draw["bindings"][FRAME_BEFORE_BINDING]))
    return list(numbers[:16]), numbers[16] > 0.5, (numbers[17], numbers[18]), numbers[19] > 0.5


def test_the_materials_a_live_picture_changed_of_are_named_by_their_index():
    motion = SceneMotion(SimpleNamespace(create_graphics_kernel=lambda **_: None))
    motion.take_up(FrameMeasured(a_perspective_view(numpy.zeros(3)), (64, 32), "room"), 0.0)

    def named(*materials: int) -> "tuple[int, ...]":
        block = bytes(motion.bindings(None, False, materials)[FRAME_BEFORE_BINDING].data)
        return struct.unpack(FRAME_BEFORE_FORMAT, block)[24:]

    assert named() == (-1,) * MOST_MATERIAL_PICTURES
    assert named(3, 0) == (3, 0, *(-1,) * (MOST_MATERIAL_PICTURES - 2))


def depth_draws(ctx: Any) -> "list[dict[str, Any]]":
    return kernel_labeled(ctx, "scene-render-depth").draws


def test_the_first_frame_moves_nothing_and_each_after_it_is_measured_from_the_last_one_drawn(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    first, second = (measured_by(draw) for draw in depth_draws(ctx))
    assert not first[3] and second[3]
    assert first[2] == second[2] == (64.0, 32.0)
    assert second[0] == first[0] and not second[1], "a still camera and still meshes"
    whole = kernel_labeled(ctx, "scene-render-motion").draws
    there_is_one_before = [struct.unpack(CAMERA_MOTION_PUSH_CONSTANT_FORMAT, draw["push_constants"])[25] for draw in whole]
    assert there_is_one_before == [0.0, 1.0]
    assert len(ctx.motion.writes) == 2, "handed on every frame"


def test_a_moved_prim_is_measured_from_where_the_last_frame_drawn_had_it_and_a_still_one_from_where_it_is(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = str(the_room(tmp_path))
    held_by_the_records, copied_in = [], []
    for height in (0.5, 1.0, 1.5, None):
        if height is not None:
            states.waiting.append(the_floor_at(room, height))
        each_frame(ctx)
        records, before = (depth_draws(ctx)[-1]["bindings"][name] for name in ("records", RECORDS_BEFORE_BINDING))
        assert records is not before
        held_by_the_records.append((records.pixels.copy(), before.pixels.copy()))
        copied_in.append(len(ctx.gpu_limited_access.fills))

    assert copied_in[1:] == [copied_in[0] + 1, copied_in[0] + 2, copied_in[0] + 2], "one submission a move"
    assert [measured_by(draw)[1] for draw in depth_draws(ctx)] == [False, True, True, False]
    for frame in (1, 2):
        assert numpy.array_equal(held_by_the_records[frame][1], held_by_the_records[frame - 1][0])
        assert not numpy.array_equal(held_by_the_records[frame][1], held_by_the_records[frame][0])
    assert declarations(ctx) == 1, "measured by the program declared once"


def test_a_frame_dropped_is_not_the_one_the_next_is_measured_from(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = str(the_room(tmp_path))
    states.waiting.append(the_floor_at(room, 0.5))
    each_frame(ctx)
    drawn = depth_draws(ctx)[-1]["bindings"]["records"].pixels.copy()
    states.waiting.append(the_floor_at(room, 1.0))
    ctx.gpu_limited_access.refusing = "past the budget"
    with pytest.raises(FrameDroppedStandIn):
        each_frame(ctx)
    ctx.gpu_limited_access.refusing = None
    states.waiting.append(the_floor_at(room, 1.5))
    each_frame(ctx)

    last = depth_draws(ctx)[-1]
    assert measured_by(last)[1]
    assert numpy.array_equal(last["bindings"][RECORDS_BEFORE_BINDING].pixels, drawn)


def test_a_new_size_starts_from_no_frame_before(tmp_path: Path):
    width = ValueInput(64)
    each_frame, ctx, states, _, _ = a_scene_render(width=width)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    width.value = 80
    each_frame(ctx)
    each_frame(ctx)

    assert [measured_by(draw)[3] for draw in depth_draws(ctx)] == [False, False, True]


def test_a_copy_that_moves_carries_its_last_place_until_it_rests_and_only_its_moves_draw_its_shadow_again(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = the_lit_room(tmp_path)
    states.waiting.append(with_dots(room, tmp_path, [[0, 0, 0], [1, 0, 0]]))
    each_frame(ctx)
    states.waiting.append(with_dots(room, tmp_path, [[0, 2, 0], [1, 0, 0], [5, 0, 0]]))
    each_frame(ctx)
    moved = rows_read_by(depth_draws(ctx)[-1]).copy()
    shadows = kernel_labeled(ctx, "scene-render-copies-shadows")
    drawn = len(shadows.draws)
    each_frame(ctx)
    rested = rows_read_by(depth_draws(ctx)[-1])

    assert moved[:, 0:3].tolist() == [[0, 2, 0], [1, 0, 0], [5, 0, 0]]
    assert moved[:, 12:15].tolist() == [[0, 0, 0], [1, 0, 0], [5, 0, 0]], "a copy not drawn before moves nothing"
    assert moved[:, 16:19].tolist() == [[1, 1, 1]] * 3
    assert rested[:, 12:15].tolist() == rested[:, 0:3].tolist()
    assert len(shadows.draws) == drawn, "a copy at rest casts the shadow it cast"


def test_a_copys_row_says_where_the_frame_before_had_it():
    before, now = copies_of("Dots", [[1, 2, 3]]), copies_of("Dots", [[4, 5, 6]])
    data, (row,) = instance_rows([now], [before])
    rows = numpy.frombuffer(data, dtype="<f4").reshape(-1, FLOATS_PER_ROW)
    assert rows[row, 12:15].tolist() == [1, 2, 3]
    assert rows[:MOST_SHADOW_TILES, 16:19].tolist() == [[1, 1, 1]] * MOST_SHADOW_TILES


def test_a_copy_is_found_the_frame_before_by_how_many_left_ahead_of_it():
    before = replace(copies_of("Dots", [[1, 0, 0], [2, 0, 0], [3, 0, 0]]), left=4)
    now = replace(copies_of("Dots", [[2, 5, 0], [3, 5, 0], [9, 5, 0]]), left=5)
    data, (flat,) = instance_rows([now], [before])
    rows = numpy.frombuffer(data, dtype="<f4").reshape(-1, FLOATS_PER_ROW)
    assert rows[flat : flat + 3, 12:15].tolist() == [[2, 0, 0], [3, 0, 0], [9, 5, 0]], "the new one moves nothing"


def turned(degrees: float, about: int = 1, across: "Any" = a_perspective_view) -> tuple:
    """The view `across` gives from the origin, its camera turned `degrees` about its axis `about`."""
    clip, eye, forward, *rest = across(numpy.zeros(3))
    cosine, sine = math.cos(math.radians(degrees)), math.sin(math.radians(degrees))
    turn = numpy.eye(4)
    one, other = (about + 1) % 3, (about + 2) % 3
    turn[one, one] = turn[other, other] = cosine
    turn[one, other], turn[other, one] = -sine, sine
    columns = numpy.array(clip).reshape(4, 4) @ turn.T
    return (list(columns.reshape(-1)), eye, tuple(turn[:3, :3] @ numpy.array(forward)), *rest)


@pytest.mark.parametrize(
    ("before", "now", "cut"),
    [
        (FrameMeasured(turned(0), (64, 32), "a"), FrameMeasured(turned(20), (64, 32), "a"), False),
        (FrameMeasured(turned(0), (64, 32), "a"), FrameMeasured(turned(40), (64, 32), "a"), True),
        (FrameMeasured(turned(0), (64, 32), "a"), FrameMeasured(turned(0), (64, 32), "b"), True),
        (FrameMeasured(turned(0), (64, 32), "a"), FrameMeasured(turned(0), (32, 32), "a"), True),
        (FrameMeasured(turned(0), (64, 32), "a", 5.0), FrameMeasured(turned(0), (64, 32), "a", 6.0), False),
        # A saved path beginning again: one that ends where it starts goes on, and one that does not is cut.
        (FrameMeasured(turned(1), (64, 32), "a", 499.0), FrameMeasured(turned(0), (64, 32), "a", 0.0), False),
        (FrameMeasured(turned(40), (64, 32), "a", 499.0), FrameMeasured(turned(0), (64, 32), "a", 0.0), True),
        (FrameMeasured(turned(0), (64, 32), "a", 6.0), FrameMeasured(turned(0), (64, 32), "a"), True),
        (FrameMeasured(turned(0), (64, 32), "a"), FrameMeasured(turned(0), (64, 32), "a", 1.0), True),
    ],
)
def test_a_picture_that_does_not_go_on_from_the_last_is_a_cut(before: FrameMeasured, now: FrameMeasured, cut: bool):
    assert is_a_cut(before, now, 10.0) is cut


@pytest.mark.parametrize("across", [a_perspective_view, an_orthographic_view])
@pytest.mark.parametrize("about", [0, 1, 2])
def test_a_camera_turned_far_in_any_direction_was_cut_to(about: int, across: Any):
    still, near, far = (FrameMeasured(turned(degrees, about, across), (64, 32), "a") for degrees in (0, 29, 31))
    assert not is_a_cut(still, near, 10.0) and is_a_cut(still, far, 10.0)


def test_a_sheared_camera_whose_way_ahead_alone_turned_far_was_cut_to():
    view = a_perspective_view(numpy.zeros(3))
    near, far = ((0.0, -math.sin(math.radians(turn)), -math.cos(math.radians(turn))) for turn in (29, 40))
    still, near, far = (FrameMeasured((*view[:2], ahead, *view[3:]), (64, 32), "a") for ahead in (view[2], near, far))
    assert not is_a_cut(still, near, 10.0) and is_a_cut(still, far, 10.0)


def test_a_gpu_refusing_the_records_of_the_frame_before_draws_what_moves_as_still_until_it_has_them(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_uploaded_drawing.log, "warning", lambda message, **attrs: warned.append(message))
    each_frame, ctx, states, render, _ = a_scene_render()
    room = str(the_room(tmp_path))
    filled = scene_render_uploaded_drawing.UploadedDrawing._float_texture
    refusing = True

    def refused(self: Any, gpu: Any, name: str, *rest: Any) -> Any:
        if refusing and name == scene_render_uploaded_drawing.RECORDS_BEFORE:
            raise RuntimeError("no memory is left")
        return filled(self, gpu, name, *rest)

    monkeypatch.setattr(scene_render_uploaded_drawing.UploadedDrawing, "_float_texture", refused)
    for height in (0.5, 1.0, 1.5):
        states.waiting.append(the_floor_at(room, height))
        each_frame(ctx)
    refusing = False
    states.waiting.append(the_floor_at(room, 2.0))
    each_frame(ctx)

    assert [measured_by(draw)[1] for draw in depth_draws(ctx)] == [False, False, False, True]
    assert len(render.writes) == 4, "every frame is drawn"
    assert warned == ["Scene Render cannot measure how what it draws moves: no memory is left"]


def test_what_the_frame_before_had_behind_the_camera_is_told_apart_from_what_did_not_move():
    nowhere = numpy.float16(NOWHERE_IN_THE_FRAME_BEFORE)
    assert float(nowhere) == float(NOWHERE_IN_THE_FRAME_BEFORE), "a half float holds it in full"
    assert 0.0 < nowhere < 1e-3, "too small a part of a pixel to move anything by"
    assert f"motion == {NOWHERE_IN_THE_FRAME_BEFORE}" in ANTI_ALIASING_FRAGMENT_SLANG
    assert NOWHERE_IN_THE_FRAME_BEFORE in SCENE_RENDER_DEPTH_AND_MOTION_FRAGMENT_SLANG
    assert NOWHERE_IN_THE_FRAME_BEFORE in WHOLE_MOTION_FRAGMENT_SLANG


def test_a_camera_farther_than_it_moves_in_a_frame_was_cut_to():
    still = FrameMeasured(a_perspective_view(numpy.zeros(3)), (64, 32), "a")
    near, far = (FrameMeasured(a_perspective_view(numpy.array([at, 0.0, 0.0])), (64, 32), "a") for at in (2.0, 3.0))
    assert not is_a_cut(still, near, 10.0) and is_a_cut(still, far, 10.0)
    assert not is_a_cut(still, far, 0.0), "a scene of no size has no measure of far"


def test_a_camera_whose_way_begins_again_elsewhere_was_cut_to():
    gpu = SimpleNamespace(create_graphics_kernel=lambda **_: None)
    motion = SceneMotion(gpu)
    goes_on = []
    # On its way, then back where the way began, on it again, at rest, and moved by hand from there.
    for at in (1.0, 1.01, 1.02, 0.0, 0.01, 0.02, 0.02, 0.02, 1.02):
        motion.take_up(FrameMeasured(a_perspective_view(numpy.array([at, 0.0, 0.0])), (64, 32), "a"), 10.0)
        motion.drawn()
        goes_on.append(motion.view_before is not None)
    assert goes_on == [False, True, True, False, True, True, True, True, True]


def test_each_point_lands_where_the_view_before_saw_it():
    view = a_perspective_view(numpy.array([0.0, 1.0, 5.0]))
    before = a_perspective_view(numpy.array([0.3, 1.2, 5.5]))
    numbers = struct.unpack(CAMERA_MOTION_PUSH_CONSTANT_FORMAT, camera_motion_push_constants(view, before))
    at, at_x, at_y, along, along_x, along_y = (numpy.array(numbers[4 * row : 4 * row + 4]) for row in range(6))
    assert numpy.allclose(numbers[24:], (view[4], 1.0, 0.0, 0.0))
    origins, directions = rays_of(view)
    clip_before = numpy.array(before[0]).reshape(4, 4)
    for x, y, depth in ((0.0, 0.0, 3.0), (0.6, -0.4, 7.5), (-0.9, 0.8, 1.2)):
        point = origins[0] + x * origins[1] + y * origins[2] + depth * (directions[0] + x * directions[1] + y * directions[2])
        landed = at + x * at_x + y * at_y + depth * (along + x * along_x + y * along_y)
        assert numpy.allclose(landed, clip_before @ numpy.append(point, 1.0), rtol=1e-5, atol=1e-4)


def test_a_corner_its_heights_move_was_where_the_records_before_moved_it():
    assert "moved_before = moved_by_its_heights(records_before, record," in SCENE_RENDER_DEPTH_AND_MOTION_VERTEX_SLANG
    assert "+ moved_before, 1.0)" in SCENE_RENDER_DEPTH_AND_MOTION_VERTEX_SLANG


def test_the_distance_a_point_was_at_is_told_whatever_depths_each_frame_was_seen_between(tmp_path: Path):
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler run the distance on the CPU")
    eye = numpy.array([0.3, 1.0, 5.0])
    asked, told = [], []
    for across in (a_perspective_view, an_orthographic_view):
        motion = SceneMotion(SimpleNamespace(create_graphics_kernel=lambda **_: None))
        motion.take_up(FrameMeasured(across(eye), (64, 32), "room"), 10.0)
        motion.drawn()
        columns, *rest = across(eye)
        # The next frame is seen between other depths, which say nothing of the one before.
        motion.take_up(FrameMeasured((columns, rest[0], rest[1], 0.7, 33.0, rest[4]), (64, 32), "room"), 10.0)
        numbers = struct.unpack(
            FRAME_BEFORE_FORMAT, bytes(motion.bindings(None, False)[FRAME_BEFORE_BINDING].data)
        )
        clip_before = numpy.array(numbers[:16]).reshape(4, 4)
        for distance in (2.0, 7.5):
            point = eye + distance * numpy.asarray(rest[1])
            clip = clip_before @ numpy.append(point, 1.0)
            asked.append([*clip, float(across is an_orthographic_view), *numbers[20:22], 0.0])
            told.append(1.0 / distance)
    given = ", ".join(f"{float(number)!r}" for row in asked for number in row)
    (tmp_path / "distance.slang").write_text(f"""{ONE_OVER_THE_DISTANCE_BEFORE_SLANG}
static const float given[{8 * len(asked)}] = {{ {given} }};
RWStructuredBuffer<float> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {{
    for (int at = 0; at < {len(asked)}; at++) {{
        int from = 8 * at;
        results[at] = one_over_the_distance_before(
            float4(given[from], given[from + 1], given[from + 2], given[from + 3]), given[from + 4] > 0.5,
            float2(given[from + 5], given[from + 6]));
    }}
}}
""")
    command = [slangc, "distance.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "distance.cpp"]
    translated = subprocess.run(command, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "distance.cpp"
    cpp.write_text(cpp.read_text() + f"""
#include <cstdio>
int main() {{
    float results[{len(asked)}];
    GlobalParams_0 globals;
    globals.results_0.data = results;
    globals.results_0.count = {len(asked)};
    _evaluate(nullptr, nullptr, &globals);
    for (float one : results) std::printf("%.9g\\n", one);
}}
""")
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "distance", "distance.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    printed = subprocess.run([str(tmp_path / "distance")], capture_output=True, text=True, check=True).stdout
    assert numpy.allclose([float(one) for one in printed.split()], told, rtol=1e-4)


@pytest.mark.parametrize(
    ("source", "stage"),
    [
        (SCENE_RENDER_DEPTH_AND_MOTION_VERTEX_SLANG, "vertex"),
        (SCENE_RENDER_DEPTH_AND_MOTION_FRAGMENT_SLANG, "fragment"),
        (WHOLE_MOTION_FRAGMENT_SLANG, "fragment"),
    ],
)
def test_the_motion_s_shaders_compile(source: str, stage: str, tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "shader.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, "shader.slang", "-entry", "main", "-stage", stage, "-target", "spirv", "-o", "shader.spv"],
        cwd=tmp_path, capture_output=True, text=True, check=False,
    )
    assert compiled.returncode == 0, compiled.stderr
