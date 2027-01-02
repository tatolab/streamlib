# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render finds each pixel's ambient occlusion after its depth and normals pass, in two
passes the same every frame, and the color pass dims the dome's light by it; turned off, or in
the editor view, the dome's light is left whole."""

from __future__ import annotations

import math
import shutil
import struct
import subprocess
from pathlib import Path
from typing import Any

import numpy
import pytest
from scene_render_stand_ins import (
    EditorViewInputs,
    ValueInput,
    a_camera_at,
    a_scene_render,
    kernel_labeled,
    matte_kernel,
    the_room,
)
from tatolab.scene import SceneState, _native, scene_render_occlusion
from tatolab.scene.materialx_shaders import DOME_READ_SLANG
from tatolab.scene.scene_render_occlusion import (
    AMBIENT_OCCLUSION_BINDING,
    OCCLUSION_FORMAT,
    NEARNESS_BINDING,
    NORMALS_BINDING,
    OCCLUSION_PUSH_CONSTANT_FORMAT,
    SCANNED_BINDING,
    occlusion_push_constants,
    occlusion_radius,
    rays_of,
)

NEAR, FAR = 0.5, 40.0


def a_perspective_view(eye: "numpy.ndarray", aspect: float = 16 / 9) -> tuple:
    """A view from `eye` looking along -Z, 60 degrees tall, as `DrawingTextures.view` hands it
    back: its clip matrix by columns, its depth the clip w."""
    focal = 1.0 / math.tan(math.radians(30.0))
    clip = numpy.array(
        [
            [focal / aspect, 0.0, 0.0, 0.0],
            [0.0, focal, 0.0, 0.0],
            [0.0, 0.0, FAR / (NEAR - FAR), NEAR * FAR / (NEAR - FAR)],
            [0.0, 0.0, -1.0, 0.0],
        ]
    ) @ numpy.vstack([numpy.hstack([numpy.eye(3), -eye.reshape(3, 1)]), [0.0, 0.0, 0.0, 1.0]])
    return (list(clip.reshape(-1)), tuple(eye), (0.0, 0.0, -1.0), NEAR, FAR, False)


def an_orthographic_view(eye: "numpy.ndarray") -> tuple:
    """A view from `eye` along -Z, 4 wide and 3 tall, its clip z running 0 at near to 1 at far."""
    clip = numpy.array(
        [
            [0.5, 0.0, 0.0, 0.0],
            [0.0, 1.0 / 1.5, 0.0, 0.0],
            [0.0, 0.0, -1.0 / (FAR - NEAR), -NEAR / (FAR - NEAR)],
            [0.0, 0.0, 0.0, 1.0],
        ]
    ) @ numpy.vstack([numpy.hstack([numpy.eye(3), -eye.reshape(3, 1)]), [0.0, 0.0, 0.0, 1.0]])
    return (list(clip.reshape(-1)), tuple(eye), (0.0, 0.0, -1.0), NEAR, FAR, True)


def placed(view: tuple, point: "numpy.ndarray") -> "tuple[float, float, float]":
    """Where `point` lands on the picture, from -1 to 1, and its depth as the passes measure it."""
    clip = numpy.array(view[0]).reshape(4, 4) @ numpy.append(point, 1.0)
    depth = NEAR + clip[2] * (FAR - NEAR) if view[5] else clip[3]
    return clip[0] / clip[3], clip[1] / clip[3], float(depth)


@pytest.mark.parametrize("view_of", [a_perspective_view, an_orthographic_view])
def test_a_pixels_ray_at_its_depth_finds_the_point_drawn_there(view_of):
    view = view_of(numpy.array([1.0, 2.0, 5.0]))
    origins, directions = rays_of(view)

    for point in ([0.0, 0.0, 0.0], [1.5, 2.5, -3.0], [0.3, 1.2, 2.0]):
        x, y, depth = placed(view, numpy.array(point))
        origin = origins[0] + x * origins[1] + y * origins[2]
        direction = directions[0] + x * directions[1] + y * directions[2]
        assert numpy.allclose(origin + depth * direction, point, atol=1e-9)


def test_the_rays_of_a_view_drawing_from_a_centimeter_on_hold_hundreds_of_kilometers_from_the_origin():
    clip_columns, eye, forward, _, far, _ = a_perspective_view(numpy.array([1.5e5, 1.6, 1e5]))
    clip = numpy.array(clip_columns).reshape(4, 4)
    # What is left of the near depth in a clip z held as a 32-bit float: nothing.
    clip[2] = clip[3]

    origins, directions = rays_of((list(clip.reshape(-1)), eye, forward, 0.01, far, False))

    assert numpy.allclose(origins, [eye, (0.0, 0.0, 0.0), (0.0, 0.0, 0.0)])
    assert numpy.allclose(directions[0], forward)


def test_the_rays_of_a_view_the_drawing_hands_back_start_at_its_eye_and_run_along_its_forward(tmp_path: Path):
    scratch = tmp_path / "scratch"
    scratch.mkdir()
    view = _native.SceneStage(the_room(tmp_path), "", scratch).drawing_textures().view(1920, 1080)
    _, eye, forward, _, _, _ = view
    origins, directions = rays_of(view)

    assert numpy.allclose(origins[0], eye, atol=1e-4)
    assert numpy.allclose(origins[0] + 3.0 * directions[0], numpy.array(eye) + 3.0 * numpy.array(forward), atol=1e-4)


def test_the_occlusion_passes_read_in_one_block_of_push_constants():
    constants = occlusion_push_constants(a_perspective_view(numpy.zeros(3)), (1920, 1080), 0.5)

    assert len(constants) == struct.calcsize(OCCLUSION_PUSH_CONSTANT_FORMAT) <= 128
    numbers = struct.unpack(OCCLUSION_PUSH_CONSTANT_FORMAT, constants)
    assert numbers[-4:-2] == (1920.0, 1080.0)
    assert numbers[15] == 1.0, "a perspective view"


def test_each_frame_finds_the_occlusion_from_its_depth_and_normals_and_the_surfaces_read_it(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    surfaces, depth_kernel = matte_kernel(ctx), ctx.gpu_full_access.kernels[1]
    scan_kernel = kernel_labeled(ctx, "scene-render-occlusion-scan")
    smoothing_kernel = kernel_labeled(ctx, "scene-render-occlusion-smoothing")

    nearness, normals, _ = depth_kernel.draws[-1]["color_targets"]
    scan = scan_kernel.draws[-1]
    assert scan["bindings"] == {NEARNESS_BINDING: nearness, NORMALS_BINDING: normals}
    assert scan["vertex_count"] == 3 and scan["extent"] == (64, 32)
    (scanned,) = scan["color_targets"]
    smoothing = smoothing_kernel.draws[-1]
    assert smoothing["bindings"] == {SCANNED_BINDING: scanned}
    assert smoothing["push_constants"] == scan["push_constants"]
    (occlusion,) = smoothing["color_targets"]
    assert surfaces.draws[-1]["bindings"][AMBIENT_OCCLUSION_BINDING] is occlusion
    assert scan_kernel.draws[0]["push_constants"] == scan["push_constants"], "a still view scans the same"


def test_a_small_scene_s_horizon_is_looked_for_near_each_surface_and_a_room_s_no_farther_than_before():
    a_board_of_pieces = ((-0.35, 0.0, -0.35), (0.35, 0.17, 0.35))
    a_studio = ((-9.0, 0.0, -4.7), (9.0, 5.05, 4.7))

    assert occlusion_radius(a_board_of_pieces) == pytest.approx(0.05 * math.sqrt(0.7**2 + 0.17**2 + 0.7**2))
    assert occlusion_radius(a_studio) == scene_render_occlusion.OCCLUSION_RADIUS
    assert occlusion_radius(None) == occlusion_radius(((1.0, 1.0, 1.0), (1.0, 1.0, 1.0))) == scene_render_occlusion.OCCLUSION_RADIUS


def test_the_scan_looks_for_each_horizon_within_the_radius_of_the_scene_drawn(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = the_room(tmp_path)
    states.waiting.append(SceneState(str(room)))
    each_frame(ctx)
    scratch = tmp_path / "scratch"
    scratch.mkdir()
    bounds = _native.SceneStage(room, "", scratch).drawing_textures().bounds

    numbers = struct.unpack(OCCLUSION_PUSH_CONSTANT_FORMAT, kernel_labeled(ctx, "scene-render-occlusion-scan").draws[-1]["push_constants"])
    assert numbers[3] == pytest.approx(occlusion_radius(bounds))


def test_turned_off_the_occlusion_is_not_drawn_its_targets_are_let_go_and_the_dome_is_left_whole(tmp_path: Path):
    turned_on = ValueInput(True)
    each_frame, ctx, states, _, _ = a_scene_render(ambient_occlusion=turned_on)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    surfaces = matte_kernel(ctx)
    occlusion = surfaces.draws[-1]["bindings"][AMBIENT_OCCLUSION_BINDING]
    scan_kernel = kernel_labeled(ctx, "scene-render-occlusion-scan")
    (scanned,) = scan_kernel.draws[-1]["color_targets"]

    turned_on.value = False
    each_frame(ctx)

    assert len(scan_kernel.draws) == 1 and len(kernel_labeled(ctx, "scene-render-occlusion-smoothing").draws) == 1
    assert occlusion.closed and scanned.closed
    stand_in = surfaces.draws[-1]["bindings"][AMBIENT_OCCLUSION_BINDING]
    assert (stand_in.width, stand_in.height) == (1, 1)


def test_a_gpu_refusing_the_occlusion_draws_the_picture_without_it_warning_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_occlusion.log, "warning", lambda message, **attrs: warned.append(message))
    # The reflections, whose pictures are of the format too, are left out.
    each_frame, ctx, states, render, _ = a_scene_render(reflections=ValueInput(False))
    acquire_texture = ctx.gpu_limited_access.acquire_texture
    # The frame's normals, light, video light and card light are the first four of the format at
    # its size.
    granted = [4]

    def refusing_the_occlusion(width: int, height: int, texture_format: str, *rest: Any, **keywords: Any) -> Any:
        if (width, height, texture_format) == (64, 32, OCCLUSION_FORMAT):
            if granted[0] == 0:
                raise RuntimeError(f"the GPU refused a {texture_format} texture")
            granted[0] -= 1
        return acquire_texture(width, height, texture_format, *rest, **keywords)

    monkeypatch.setattr(ctx.gpu_limited_access, "acquire_texture", refusing_the_occlusion)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    assert len(render.writes) == 2, "the picture is still drawn"
    assert kernel_labeled(ctx, "scene-render-occlusion-scan").draws == []
    assert matte_kernel(ctx).draws[-1]["bindings"][AMBIENT_OCCLUSION_BINDING].width == 1
    assert warned == ["Scene Render draws without ambient occlusion at 64x32: the GPU refused a rgba16_float texture"]


def test_the_editor_view_leaves_the_dome_whole(tmp_path: Path):
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    editor.camera.value = a_camera_at((0.0, 2.0, 4.0), (0.0, 0.0, 0.0))
    each_frame(ctx)

    frame_draw, editor_draw = matte_kernel(ctx).draws
    assert frame_draw["bindings"][AMBIENT_OCCLUSION_BINDING].width == 64
    assert editor_draw["bindings"][AMBIENT_OCCLUSION_BINDING].width == 1


#: `specular_occlusion` evaluated on the CPU over (n_dot_v, visible, alpha) triples, alpha being GGX's, the
#: roughness squared.
SPECULAR_OCCLUSION_HARNESS = """
THE_FUNCTION
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        float4 one = cases[at];
        results[at] = specular_occlusion(one.x, one.y, one.z);
    }
}
"""

SPECULAR_OCCLUSION_MAIN = """
#include <cstdio>
int main() {
    float given[] = { THE_CASES };
    Vector<float, 4> cases[THE_COUNT];
    float results[THE_COUNT];
    for (int at = 0; at < THE_COUNT; at++) cases[at] = Vector<float, 4>(given[3 * at], given[3 * at + 1], given[3 * at + 2], 0.0f);
    GlobalParams_0 globals;
    globals.cases_0.data = cases;
    globals.cases_0.count = THE_COUNT;
    globals.results_0.data = results;
    globals.results_0.count = THE_COUNT;
    _evaluate(nullptr, nullptr, &globals);
    for (int at = 0; at < THE_COUNT; at++) std::printf("%g\\n", results[at]);
    return 0;
}
"""


def specular_occlusions(cases: "list[tuple[float, float, float]]", tmp_path: Path) -> "list[float]":
    """The color pass's `specular_occlusion` at each `(n_dot_v, visible, alpha)`, compiled by
    slangc to C++ and run."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the specular occlusion on the CPU")
    read = DOME_READ_SLANG
    start = read.index("float specular_occlusion(")
    function = read[start : read.index("\n}\n", start) + 3]
    count = str(len(cases))
    (tmp_path / "occlusion.slang").write_text(
        SPECULAR_OCCLUSION_HARNESS.replace("THE_FUNCTION", function).replace("THE_COUNT", count)
    )
    translated = subprocess.run(
        [slangc, "occlusion.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "occlusion.cpp"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "occlusion.cpp"
    numbers = ", ".join(f"{number}f" for case in cases for number in case)
    cpp.write_text(cpp.read_text() + SPECULAR_OCCLUSION_MAIN.replace("THE_CASES", numbers).replace("THE_COUNT", count))
    built = subprocess.run(
        [compiler, "-std=c++17", "-w", "-o", "occlusion", "occlusion.cpp"], cwd=tmp_path, capture_output=True, text=True
    )
    assert built.returncode == 0, built.stderr[-4000:]
    printed = subprocess.run([str(tmp_path / "occlusion")], capture_output=True, text=True, check=True).stdout.split()
    return [float(value) for value in printed]


def test_occlusion_dims_a_surface_s_reflection_far_less_than_the_light_it_scatters(tmp_path: Path):
    whole, none, half_glossy_square, half_glossy_grazing, half_rough_square = specular_occlusions(
        [(0.8, 1.0, 0.09), (0.8, 0.0, 0.09), (0.9, 0.5, 0.04), (0.1, 0.5, 0.04), (0.9, 0.5, 1.0)], tmp_path
    )

    assert whole == pytest.approx(1.0) and none == pytest.approx(0.0)
    assert half_glossy_square > 0.6, "a glossy surface seen squarely reflects past what half hides of its sky"
    assert half_glossy_grazing < half_glossy_square, "seen at a grazing angle its lobe runs nearer the occluders"
    assert half_glossy_grazing == pytest.approx(0.5), "a reflection is never dimmed more than the scattered light"
    assert half_rough_square == pytest.approx(0.5, abs=0.05), "a rough surface's lobe is as occluded as its sky"


def test_a_matte_surface_dims_the_dome_s_scattered_light_by_the_occlusion():
    _, ctx, _, _, _ = a_scene_render()
    fragment = matte_kernel(ctx).arguments["fragment_source"]

    assert "float sky = ambient_occlusion_reaching(fragment.clip_position, fragment.camera_depth," in fragment
    assert "domes_scattered(environment_irradiance, lit_from, min(sky, bounced.a))" in fragment
