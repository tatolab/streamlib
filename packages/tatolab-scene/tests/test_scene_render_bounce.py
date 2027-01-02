# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render gathers the light the surfaces in the picture bounce onto each other after its
depth and normals pass, from the frame before's light its finish keeps, in six passes the same
every frame, and the color pass scatters it by each surface's color; turned off, in the editor
view, or on a first frame, nothing is bounced."""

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
from tatolab.scene import SceneState, scene_render_bounce
from tatolab.scene.scene_render_bounce import (
    BOUNCE_AVERAGE_FRAGMENTS_SLANG,
    BOUNCE_FORMAT,
    BOUNCE_FOUND_BINDING,
    BOUNCE_SHINE_FOUND_BINDING,
    BOUNCE_GATHER_FRAGMENT_SLANG,
    BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING,
    BOUNCE_NEARNESS_BINDING,
    BOUNCE_NORMALS_BINDING,
    BOUNCE_RADIUS,
    BOUNCE_SMALLER_FRAGMENT_SLANG,
    BOUNCE_SPREAD_FRAGMENT_SLANG,
    BOUNCE_VIEW_BINDING,
    BOUNCE_VIEW_FORMAT,
    BOUNCED_LIGHT_BINDING,
    BOUNCED_LIGHT_NEARNESS_BINDING,
    GLOW_SHINE_BINDING,
    BRIGHTEST_BOUNCED,
    BOUNCED_LIGHT_READ_SLANG,
    WIDEST_BOUNCE_SHARE,
    bounce_view,
    halvings_to_scan,
)
from tatolab.scene.scene_render_glowing_objects import GlowingObjects
from tatolab.scene.scene_render_reflections import REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING
from test_scene_render_dome_suns import evaluated_on_the_cpu

NEAR, FAR = 0.5, 40.0
GATHER = "scene-render-bounce"
AVERAGES = ("scene-render-bounce-average-0", "scene-render-bounce-average-1")
SPREAD = "scene-render-bounce-spread"


def a_perspective_view(eye: "numpy.ndarray") -> tuple:
    """A view from `eye` looking along -Z, 60 degrees tall and 16:9, as `DrawingTextures.view`
    hands it back."""
    focal = 1.0 / math.tan(math.radians(30.0))
    clip = numpy.array(
        [
            [focal * 9 / 16, 0.0, 0.0, 0.0],
            [0.0, focal, 0.0, 0.0],
            [0.0, 0.0, FAR / (NEAR - FAR), NEAR * FAR / (NEAR - FAR)],
            [0.0, 0.0, -1.0, 0.0],
        ]
    ) @ numpy.vstack([numpy.hstack([numpy.eye(3), -eye.reshape(3, 1)]), [0.0, 0.0, 0.0, 1.0]])
    return (list(clip.reshape(-1)), tuple(eye), (0.0, 0.0, -1.0), NEAR, FAR, False)


def test_the_passes_read_the_view_the_frame_befores_clip_matrix_and_the_reach_in_one_block():
    view = a_perspective_view(numpy.zeros(3))
    before = a_perspective_view(numpy.array([0.5, 0.0, 0.0]))

    block = struct.unpack(BOUNCE_VIEW_FORMAT, bounce_view(view, before, (1920, 1080), 4.0))

    assert block[3] == BRIGHTEST_BOUNCED / 4.0, "measured before exposure, as the light kept is"
    assert block[4 + 3] == NEAR and block[8 + 3] == FAR and block[12 + 3] == 1.0
    assert block[24:40] == pytest.approx(tuple(before[0]))
    assert block[40:44] == pytest.approx((1920.0, 1080.0, BOUNCE_RADIUS, WIDEST_BOUNCE_SHARE * 1080))
    clip = tuple(view[0])
    assert block[44:] == pytest.approx((*clip[0:8], *clip[12:16])), "this frame's x, y and w"


@pytest.mark.parametrize(
    ("extent", "halvings"), [((1920, 1080), 0), ((2560, 1440), 0), ((3840, 2160), 1), ((2160, 3840), 1), ((7680, 4320), 2)]
)
def test_a_picture_past_1440p_is_halved_until_it_is_no_larger_and_scanned_no_farther(
    extent: "tuple[int, int]", halvings: int
):
    view = a_perspective_view(numpy.zeros(3))

    block = struct.unpack(BOUNCE_VIEW_FORMAT, bounce_view(view, view, extent, 1.0))

    assert halvings_to_scan(extent) == halvings
    assert block[16 + 3] == 1 << halvings
    assert block[40:42] == extent, "the whole picture's size, which the last pass draws at"
    assert block[43] == WIDEST_BOUNCE_SHARE * extent[1] / (1 << halvings)


def test_a_large_picture_is_scanned_and_averaged_in_a_smaller_one_and_spread_over_the_whole(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(scene_render_bounce, "MOST_PIXELS_SCANNED", 32 * 16)
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=ValueInput(True))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    for _ in range(3):
        each_frame(ctx)

    whole_nearness, whole_normals, _ = ctx.gpu_full_access.kernels[1].draws[-1]["color_targets"]
    smaller = kernel_labeled(ctx, "scene-render-bounce-smaller").draws[-1]
    assert smaller["extent"] == (32, 16)
    assert smaller["bindings"][BOUNCE_NEARNESS_BINDING] is whole_nearness
    nearness, normals, light = smaller["color_targets"]
    assert (nearness.width, nearness.height) == (32, 16)
    gather = kernel_labeled(ctx, GATHER).draws[-1]
    assert gather["extent"] == (16, 8)
    assert gather["bindings"][BOUNCE_NEARNESS_BINDING] is nearness
    assert gather["bindings"][BOUNCE_NORMALS_BINDING] is normals
    assert gather["bindings"][BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING] is light
    for label in AVERAGES:
        average = kernel_labeled(ctx, label).draws[-1]
        assert average["extent"] == (16, 8) and average["bindings"][BOUNCE_NEARNESS_BINDING] is nearness
    spread = kernel_labeled(ctx, SPREAD).draws[-1]
    assert spread["extent"] == (64, 32)
    assert spread["bindings"][BOUNCE_NEARNESS_BINDING] is whole_nearness
    assert spread["bindings"][BOUNCE_NORMALS_BINDING] is whole_normals


def test_a_first_frame_has_no_frame_before_and_bounces_nothing(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=ValueInput(True))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    assert kernel_labeled(ctx, GATHER).draws == []
    assert matte_kernel(ctx).draws[-1]["bindings"][BOUNCED_LIGHT_BINDING].width == 1


def test_each_frame_gathers_from_its_depth_and_normals_and_the_frame_befores_light_and_the_surfaces_read_it(
    tmp_path: Path,
):
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=ValueInput(True))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    for _ in range(3):
        each_frame(ctx)
    depth_kernel = ctx.gpu_full_access.kernels[1]

    nearness, normals, _ = depth_kernel.draws[-1]["color_targets"]
    gather = kernel_labeled(ctx, GATHER).draws[-1]
    assert gather["bindings"][BOUNCE_NEARNESS_BINDING] is nearness
    assert gather["bindings"][BOUNCE_NORMALS_BINDING] is normals
    assert gather["vertex_count"] == 3 and gather["extent"] == (32, 16), "at half the picture's size"
    gathered = gather["color_targets"]
    assert [(each.format, each.width, each.height) for each in gathered] == [(BOUNCE_FORMAT, 32, 16)] * 2
    seen = {
        name: gather["bindings"][name] for name in (BOUNCE_VIEW_BINDING, BOUNCE_NEARNESS_BINDING, BOUNCE_NORMALS_BINDING)
    }
    found = gathered
    for label in AVERAGES:
        average = kernel_labeled(ctx, label).draws[-1]
        assert average["bindings"] == {**seen, BOUNCE_FOUND_BINDING: found[0], BOUNCE_SHINE_FOUND_BINDING: found[1]} and average["extent"] == (32, 16)
        averaged = average["color_targets"]
        assert averaged[0] is not found[0] and averaged[1] is not found[1]
        found = averaged
        assert len(kernel_labeled(ctx, label).draws) == 2 * len(kernel_labeled(ctx, GATHER).draws), (
            "averaged twice, so a lamp one pixel's scan meets leaves no square"
        )
    assert found == gathered
    spread = kernel_labeled(ctx, SPREAD).draws[-1]
    assert spread["bindings"] == {**seen, BOUNCE_FOUND_BINDING: found[0], BOUNCE_SHINE_FOUND_BINDING: found[1]} and spread["extent"] == (64, 32)
    bounced, shine = spread["color_targets"]
    surface_bindings = matte_kernel(ctx).draws[-1]["bindings"]
    assert surface_bindings[BOUNCED_LIGHT_BINDING] is bounced and surface_bindings[GLOW_SHINE_BINDING] is shine
    assert surface_bindings[BOUNCED_LIGHT_NEARNESS_BINDING] is nearness, "the surface it was found for"
    trace = kernel_labeled(ctx, "scene-render-reflections").draws[-1]
    assert gather["bindings"][BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING] is trace["bindings"][
        REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING
    ], "the reflections and the bounce read the one frame before the finish keeps"
    assert kernel_labeled(ctx, GATHER).draws[0]["bindings"][BOUNCE_VIEW_BINDING] == gather["bindings"][
        BOUNCE_VIEW_BINDING
    ], "a still view gathers the same"


def test_alone_the_bounce_still_has_the_finish_keep_the_frame_befores_light(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), bounced_light=ValueInput(True))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)

    (gather,) = kernel_labeled(ctx, GATHER).draws
    color_light = ctx.gpu_full_access.kernels[0].draws[-1]["color_targets"][0]
    assert gather["bindings"][BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING].copied_from == color_light.surface_id


def test_the_first_frame_of_another_scene_bounces_none_of_the_light_of_the_one_before(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), bounced_light=ValueInput(True))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    (tmp_path / "another").mkdir()
    states.waiting.append(SceneState(str(the_room(tmp_path / "another"))))
    each_frame(ctx)

    assert len(kernel_labeled(ctx, GATHER).draws) == 1
    each_frame(ctx)
    assert len(kernel_labeled(ctx, GATHER).draws) == 2, "the frame after reads the new scene's light"


def test_turned_off_the_bounce_is_not_drawn_its_targets_are_let_go_and_nothing_is_bounced(tmp_path: Path):
    turned_on = ValueInput(True)
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=turned_on, reflections=ValueInput(False))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    gather = kernel_labeled(ctx, GATHER).draws[-1]
    held = [*gather["color_targets"], *kernel_labeled(ctx, SPREAD).draws[-1]["color_targets"]]
    kept = gather["bindings"][BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING]

    turned_on.value = False
    each_frame(ctx)

    assert len(kernel_labeled(ctx, GATHER).draws) == 1
    assert len(held) == 4 and all(each.closed for each in held)
    assert kept.closed, "with the reflections off too, nothing reads the light kept"
    assert matte_kernel(ctx).draws[-1]["bindings"][BOUNCED_LIGHT_BINDING].width == 1


def test_a_gpu_refusing_the_bounce_draws_the_picture_without_it_warning_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_bounce.log, "warning", lambda message, **attrs: warned.append(message))
    each_frame, ctx, states, render, _ = a_scene_render(
        ambient_occlusion=ValueInput(False), reflections=ValueInput(False), bounced_light=ValueInput(True)
    )
    acquire_texture = ctx.gpu_limited_access.acquire_texture
    # The frame's normals, surface motion, light and card light, then the light kept from the first
    # frame, are the first five of the format at its size.
    granted = [5]

    def refusing_the_bounce(width: int, height: int, texture_format: str, *rest: Any, **keywords: Any) -> Any:
        if (width, height, texture_format) == (64, 32, BOUNCE_FORMAT):
            if granted[0] == 0:
                raise RuntimeError(f"the GPU refused a {texture_format} texture")
            granted[0] -= 1
        return acquire_texture(width, height, texture_format, *rest, **keywords)

    monkeypatch.setattr(ctx.gpu_limited_access, "acquire_texture", refusing_the_bounce)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    for _ in range(3):
        each_frame(ctx)

    assert len(render.writes) == 3, "the picture is still drawn"
    assert kernel_labeled(ctx, GATHER).draws == []
    assert matte_kernel(ctx).draws[-1]["bindings"][BOUNCED_LIGHT_BINDING].width == 1
    assert warned == ["Scene Render draws without bounced light at 64x32: the GPU refused a rgba16_float texture"]


def test_a_gpu_refusing_the_glowing_objects_texture_draws_the_picture_without_the_bounce(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_bounce.log, "warning", lambda message, **attrs: warned.append(message))
    each_frame, ctx, states, render, _ = a_scene_render(bounced_light=ValueInput(True))

    def refused(*_: Any) -> Any:
        raise RuntimeError("no room")

    monkeypatch.setattr(GlowingObjects, "texture", refused)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    for _ in range(3):
        each_frame(ctx)

    assert len(render.writes) == 3, "the picture is still drawn"
    assert kernel_labeled(ctx, GATHER).draws == []
    assert warned == ["Scene Render draws without bounced light at 64x32: no room"]


def test_the_editor_view_bounces_nothing(tmp_path: Path):
    editor = EditorViewInputs()
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor, bounced_light=ValueInput(True))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    editor.camera.value = a_camera_at((0.0, 2.0, 4.0), (0.0, 0.0, 0.0))
    each_frame(ctx)
    each_frame(ctx)

    *_, frame_draw, editor_draw = matte_kernel(ctx).draws
    assert frame_draw["bindings"][BOUNCED_LIGHT_BINDING].width == 64
    assert editor_draw["bindings"][BOUNCED_LIGHT_BINDING].width == 1


@pytest.mark.parametrize(
    "fragment",
    [BOUNCE_SMALLER_FRAGMENT_SLANG, BOUNCE_GATHER_FRAGMENT_SLANG, *BOUNCE_AVERAGE_FRAGMENTS_SLANG, BOUNCE_SPREAD_FRAGMENT_SLANG],
    ids=["smaller", "gather", "average", "average over the block", "spread"],
)
def test_the_bounce_fragments_compile(tmp_path: Path, fragment: str):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (tmp_path / "fragment.slang").write_text(fragment)
    compiled = subprocess.run(
        [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "fragment.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert compiled.returncode == 0, compiled.stderr


#: The surfaces' reading of the bounced light evaluated on the CPU at the pixel (4, 4) of a picture of a
#: surface 4 ahead left of the pixel's column and a wall 8 ahead from it on, for a surface each case's first
#: number ahead. A quarter of the near one's hemisphere is left to the dome, and half of the wall's.
EDGE_HARNESS = """
struct View { float near; float far; };
static View view;
struct Nearness { float4 Load(int3 at) { return (1.0 / (at.x < 4 ? 4.0 : 8.0) - 1.0 / 40.0) / (1.0 / 0.5 - 1.0 / 40.0); } };
struct Light {
    float4 Load(int3 at) { return at.x < 4 ? float4(1.0, 1.0, 1.0, 0.25) : float4(2.0, 2.0, 2.0, 0.5); }
    void GetDimensions(out uint width, out uint height) { width = 8u; height = 8u; }
};
static Nearness bounced_light_nearness;
static Light bounced_light, glow_shine;
THE_READ
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    view.near = 0.5;
    view.far = 40.0;
    for (int at = 0; at < THE_COUNT; at++) {
        float4 position = float4(4.5, 4.5, 0.0, 1.0);
        float4 found = bounced_light_reaching(position, cases[at].x);
        results[at] = float4(found.r, found.a, glow_shine_reaching(position, cases[at].x).r, 0.0);
    }
}
"""


def test_a_surface_s_edge_is_lit_as_the_surface_and_not_by_the_whole_sky(tmp_path: Path):
    reading = "\n".join(line for line in BOUNCED_LIGHT_READ_SLANG.splitlines() if not line.startswith("[[vk::binding"))
    ahead = (8.0, 4.0, 4.2, 5.5)
    wall, edge, round_edge, seen_through = evaluated_on_the_cpu(
        tmp_path, EDGE_HARNESS.replace("THE_READ", reading), [(each, 0.0, 0.0, 0.0) for each in ahead], len(ahead)
    )

    assert wall == [2.0, 0.5, 2.0, 0.0]
    assert edge == [1.0, 0.25, 1.0, 0.0], "the pixel holds the wall beside it, and the one next to it the surface"
    assert round_edge == edge, "a round one bends away over its last pixel"
    assert seen_through == [0.0, 1.0, 0.0, 0.0], "a pane in front of both is lit by the whole sky"
