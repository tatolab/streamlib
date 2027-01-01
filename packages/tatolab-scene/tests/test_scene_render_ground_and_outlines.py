# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's editor view draws a grid on the ground and the outlines of the scene's lights and
cameras into the scene, behind what stands before them. The shaders are compiled with slangc for the
CPU and run where known places are seen."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path
from typing import Any

import numpy
import pytest
from scene_render_stand_ins import EditorViewInputs, a_camera_at, a_scene_render, kernel_labeled
from tatolab.scene.scene_render_ground_grid import GROUND_GRID_FRAGMENT_SLANG, ground_grid_push_constants
from tatolab.scene.scene_render_outlines import FLOATS_PER_ROW, OUTLINE_VERTEX_SLANG, outline_push_constants, outline_rows
from tatolab.scene.scene_state import AddedLight, SceneState
from tatolab.sdk import Vector3
from test_scene_render_cameras import a_scene_of_two_cameras

GRID, OUTLINES, OUTLINES_PICKED = "scene-render-ground-grid", "scene-render-outlines", "scene-render-outlines-pick"


def an_editor_view_of_the_cameras_and_a_lamp(tmp_path: Path) -> "tuple[EditorViewInputs, Any, Any]":
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    cameras = a_scene_of_two_cameras(tmp_path)
    states.waiting.append(SceneState(cameras.source, lights=(AddedLight("Lamp", "sphere"),)))
    return editor, lambda: each_frame(ctx), ctx


def numbers_outlined(ctx: Any, label: str = OUTLINES) -> "set[int]":
    """The number of each light and camera the newest draw of the kernel labeled `label` outlines."""
    draw = kernel_labeled(ctx, label).draws[-1]
    rows = numpy.frombuffer(bytes(draw["vertex_buffers"][0].data), dtype="<f4").reshape(-1, FLOATS_PER_ROW)
    return {int(number) for number in rows[: draw["instance_count"], 11]}


def test_the_grid_and_the_outlines_are_drawn_only_while_asked_for(tmp_path: Path):
    editor, draw_a_frame, ctx = an_editor_view_of_the_cameras_and_a_lamp(tmp_path)
    draw_a_frame()
    assert kernel_labeled(ctx, GRID).draws == [] and kernel_labeled(ctx, OUTLINES).draws == []

    editor.ground_grid.value = editor.outlines.value = True
    draw_a_frame()

    drawn_in_order = [kernel.arguments["label"] for kernel in ctx.gpu_limited_access.batches[-1]]
    assert drawn_in_order[-2:] == [GRID, OUTLINES], "over the finished picture"
    for label in (GRID, OUTLINES):
        kernel = kernel_labeled(ctx, label)
        (draw,) = kernel.draws
        assert kernel.arguments["depth_test"] == "greater" and kernel.arguments["depth_write"] is False
        assert draw["keep"] == [*draw["color_targets"], draw["depth_target"]], "behind what the scene drew"

    editor.ground_grid.value = editor.outlines.value = False
    draw_a_frame()
    assert len(kernel_labeled(ctx, GRID).draws) == 1 and len(kernel_labeled(ctx, OUTLINES).draws) == 1


def test_the_camera_the_view_looks_through_has_no_outline(tmp_path: Path):
    editor, draw_a_frame, ctx = an_editor_view_of_the_cameras_and_a_lamp(tmp_path)
    editor.outlines.value = True
    draw_a_frame()
    assert numbers_outlined(ctx) == {1, 2, 3}, "the lamp and both cameras"

    editor.through_camera.value = "/Wide"
    draw_a_frame()
    assert numbers_outlined(ctx) == {1, 2}


def test_a_pick_on_an_outline_names_its_light_or_camera(tmp_path: Path):
    editor, draw_a_frame, ctx = an_editor_view_of_the_cameras_and_a_lamp(tmp_path)
    editor.outlines.value = True
    editor.through_camera.value = "/Wide"
    draw_a_frame()

    picked = []
    for request, number in enumerate((1.0, 2.0), start=1):
        kernel_labeled(ctx, OUTLINES_PICKED).painting = (-number, 0.0, 0.0, 0.0)
        editor.pick_at.value = Vector3(10.0, 10.0, request)
        draw_a_frame()
        picked.append(ctx.contents_reports[-1][0]["properties"]["picked"]["path"])

    assert picked == ["/AddedLights/Lamp", "/Flat"]
    draw = kernel_labeled(ctx, OUTLINES_PICKED).draws[-1]
    assert draw["depth_target"] in draw["keep"], "one behind an object is not picked"


def test_the_outline_of_the_prim_selected_is_marked_and_the_camera_of_the_picture_has_its_mark_filled():
    place = {"pivot": [1.0, 2.0, 3.0], "axes": [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]]}
    lamp = {"path": "/Lamp", "kind": "sphere", **place}
    shot = {"path": "/Shot", "sees": [0.5, 0.25], "orthographic": False, "looked_through": True, **place}

    rows = outline_rows([lamp], [shot], "/Shot")

    assert set(map(tuple, rows[:, :3])) == {(1.0, 2.0, 3.0)}
    of_the_lamp, of_the_shot = rows[rows[:, 11] == 1], rows[rows[:, 11] == 2]
    assert set(of_the_lamp[:, 7]).isdisjoint(set(of_the_shot[of_the_shot[:, 7] > 0][:, 7])), "another color"
    filled = rows[rows[:, 3] == 0]
    assert filled[:, 11].tolist() == [2.0]
    unlooked = outline_rows([lamp], [{**shot, "looked_through": False}], "/Shot")
    assert (unlooked[:, 3] > 0).all()
    # As large in the view however its light is scaled.
    unscaled = outline_rows([{**lamp, "axes": numpy.eye(3).tolist()}], [], None)
    assert numpy.allclose(unscaled[:, 4:7], outline_rows([lamp], [], None)[:, 4:7])


HARNESS = """
RWStructuredBuffer<float4> written;

[shader("compute")]
[numthreads(1, 1, 1)]
void evaluate() {
    for (int index = 0; index < THE_COUNT; index++) written[index] = evaluated(index);
}
"""
GRID_EVALUATED = """
static const float2 PIXELS[] = { THE_PIXELS };
float4 evaluated(int index) {
    GroundDrawn drawn = grid_at(PIXELS[index]);
    return float4(drawn.color.rgb, drawn.depth);
}
"""
# A line from each place to ten pixels right of it, by its first corner.
OUTLINE_EVALUATED = """
static const float3 PLACES[] = { THE_PLACES };
float4 evaluated(int index) {
    Row row;
    row.at_and_width = float4(PLACES[index], 1.5);
    row.first_and_color = float4(0.0, 0.0, 0.0, 1.0);
    row.second_and_number = float4(10.0, 0.0, 0.0, 1.0);
    row.third = float4(0.0, 0.0, 0.0, 0.0);
    return placed(row, 0u).position;
}
"""

CPP_MAIN = """
#include <cstdio>
#include <vector>
int main() {
    std::vector<Vector<float, 4>> written(THE_COUNT);
    GlobalParams_0 globals;
    globals.written_0.data = written.data();
    globals.written_0.count = written.size();
    _evaluate(nullptr, nullptr, &globals);
    std::FILE* file = std::fopen("picture", "wb");
    std::fwrite(written.data(), 16, written.size(), file);
    std::fclose(file);
    return 0;
}
"""

EXTENT = (800, 600)
EYE, NEAR, FAR = numpy.array((3.0, 2.0, 5.0)), 0.1, 50.0


def a_view_from_the_eye(z_up: bool) -> "tuple[Any, ...]":
    """A camera at `EYE` looking at the stage's origin, as `DrawingTextures.view` gives one."""
    away = EYE / numpy.linalg.norm(EYE)
    right = numpy.cross((0.0, 0.0, 1.0) if z_up else (0.0, 1.0, 0.0), away)
    right /= numpy.linalg.norm(right)
    turned = numpy.array((right, numpy.cross(away, right), away))
    view = numpy.eye(4)
    view[:3, :3], view[:3, 3] = turned, -turned @ EYE
    slope = FAR / (NEAR - FAR)
    projection = numpy.array(((1.5, 0, 0, 0), (0, -2.0, 0, 0), (0, 0, slope, NEAR * slope), (0, 0, -1, 0)))
    return tuple((projection @ view).ravel()), tuple(EYE), tuple(-away), NEAR, FAR, False


def seen_at(view: "tuple[Any, ...]", place: "tuple[float, float, float]") -> "tuple[float, float, float]":
    """The pixel `place` is seen at, and its depth, 1 on the near side and 0 on the far."""
    x, y, z, w = numpy.array(view[0]).reshape(4, 4) @ (*place, 1.0)
    return (x / w * 0.5 + 0.5) * EXTENT[0], (y / w * 0.5 + 0.5) * EXTENT[1], 1.0 - z / w


def evaluated(tmp_path: Path, shader: str, count: int) -> "numpy.ndarray":
    """What the function `evaluated` of `shader` answers for each index below `count`."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler run the shaders on the CPU")
    (tmp_path / "drawn.slang").write_text(shader + HARNESS.replace("THE_COUNT", str(count)))
    translate = [slangc, "drawn.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "drawn.cpp"]
    translated = subprocess.run(translate, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "drawn.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_COUNT", str(count)))
    build = [compiler, "-std=c++17", "-O1", "-w", "-o", "drawn", "drawn.cpp"]
    built = subprocess.run(build, cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    subprocess.run([str(tmp_path / "drawn")], cwd=tmp_path, check=True)
    return numpy.fromfile(tmp_path / "picture", dtype="<f4").reshape(-1, 4)


def holding(shader: str, block: str, name: str, constants: "bytes | None", vectors: "tuple[int, ...]") -> str:
    """`shader` with the push constants of its `block` held in it: `constants` read as vectors of as
    many floats each as `vectors` says, the first ones as the block's array."""
    assert constants is not None
    numbers = iter(numpy.frombuffer(constants, "<f4").tolist())
    read = [f"float{size if size > 1 else ''}({', '.join(repr(next(numbers)) for _ in range(size))})" for size in vectors]
    in_the_array = {"GroundView": 3, "OutlineView": 4}[block]
    declared = f"[[vk::push_constant]] ConstantBuffer<{block}> {name};"
    assert declared in shader
    held = f"static const {block} {name} = {{ {{ {', '.join(read[:in_the_array])} }}, {', '.join(read[in_the_array:])} }};"
    return shader.replace(declared, held)


def grid_drawn_at(tmp_path: Path, constants: "bytes | None", pixels: "list[tuple[float, float]]") -> "numpy.ndarray":
    """The premultiplied color and the depth the grid's shader draws at each of `pixels`."""
    shader = holding(GROUND_GRID_FRAGMENT_SLANG, "GroundView", "ground", constants, (4, 4, 4, 4, 4, 2, 1, 1, 1, 1, 2))
    places = ", ".join(f"float2({float(x)!r}, {float(y)!r})" for x, y in pixels)
    return evaluated(tmp_path, shader.split("GroundDrawn main(")[0] + GRID_EVALUATED.replace("THE_PIXELS", places), len(pixels))


def test_an_outline_nearer_than_every_mesh_or_past_them_all_is_drawn_and_one_behind_the_eye_is_not(tmp_path: Path):
    view = a_view_from_the_eye(False)
    away = EYE / numpy.linalg.norm(EYE)
    # The view's near side is fitted to the meshes it holds.
    _, _, _, near, far, _ = view
    along = {"before the near side": near / 2, "among the meshes": 5.0, "past the far side": far * 2, "behind the eye": -1.0}
    places = ", ".join(f"float3({', '.join(repr(float(x)) for x in EYE - away * distance)})" for distance in along.values())
    constants = outline_push_constants(view, EXTENT, 1.0, False)
    shader = holding(OUTLINE_VERTEX_SLANG, "OutlineView", "view", constants, (4, 4, 4, 4, 1, 1, 2, 1, 1, 2))
    drawn = evaluated(
        tmp_path, shader.replace("Seen main(", "Seen placed(") + OUTLINE_EVALUATED.replace("THE_PLACES", places), len(along)
    )

    depths = dict(zip(along, drawn[:, 2] / drawn[:, 3]))
    assert depths["before the near side"] == 1.0, "before every mesh"
    assert depths["among the meshes"] == pytest.approx(near * (far - 5.0) / ((far - near) * 5.0), abs=1e-5)
    assert 0.0 < depths["past the far side"] < 1e-4, "over the background"
    assert not 0.0 <= depths["behind the eye"] <= 1.0, "outside what is drawn"
    middle = drawn[:3, :2] / drawn[:3, 3:]
    assert numpy.abs(middle).max() < 0.02, "each in the middle of the view"


@pytest.mark.parametrize("z_up", [False, True])
def test_the_grids_lines_lie_on_the_ground_a_unit_apart_with_the_axes_through_the_origin(z_up: bool, tmp_path: Path):
    view = a_view_from_the_eye(z_up)

    def on_the_ground(first: float, second: float) -> "tuple[float, float, float]":
        return (first, second, 0.0) if z_up else (first, 0.0, second)

    places = {
        "first axis": on_the_ground(0.5, 0.0),
        "second axis": on_the_ground(0.0, 0.5),
        "line": on_the_ground(1.0, 0.55),
        "between lines": on_the_ground(0.55, 0.55),
    }
    seen = {name: seen_at(view, place) for name, place in places.items()}
    constants = ground_grid_push_constants(view, EXTENT, z_up, 1.0)
    # The last is above the horizon.
    drawn = grid_drawn_at(tmp_path, constants, [*((x, y) for x, y, _ in seen.values()), (400.0, 1.0)])
    first_axis, second_axis, line, between, sky = drawn[:, :3]

    assert first_axis.argmax() == 0, "X is red"
    assert second_axis.argmax() == (1 if z_up else 2), "Y is green and Z blue"
    assert line.max() > between.max() + 0.2 and numpy.ptp(line) < 0.1, "a gray line, and little between them"
    assert sky.tolist() == [0.0, 0.0, 0.0]
    for (_, _, depth), behind in zip(seen.values(), drawn[:, 3]):
        assert depth - 1e-4 < behind < depth, "where it lies, a little behind a floor lying there"


def test_the_grid_is_drawn_past_the_far_side_and_not_seen_by_an_eye_in_the_ground(tmp_path: Path):
    view = a_view_from_the_eye(False)
    x, y, depth = seen_at(view, (-100.0, 0.0, -100.0))
    (drawn,) = grid_drawn_at(tmp_path, ground_grid_push_constants(view, EXTENT, False, 1.0), [(x, y)])
    assert depth < 0.0 and drawn[:3].max() > 0.05 and drawn[3] > 0.0

    clip, eye, *rest = view
    assert ground_grid_push_constants((clip, (eye[0], 0.0, eye[2]), *rest), EXTENT, False, 1.0) is None


def test_the_grid_is_drawn_in_a_scene_that_holds_nothing(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    editor.ground_grid.value = True
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    empty = tmp_path / "empty.usda"
    empty.write_text("#usda 1.0\n")
    states.waiting.append(SceneState(str(empty)))
    each_frame(ctx)
    assert len(kernel_labeled(ctx, GRID).draws) == 1
