# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""While the MaterialX passes draw every Preview Surface, a Scene Render's color pass draws in two
parts: the first, then the MaterialX pass shading the opaque surfaces, then the second over what
it shaded, keeping every target, then the see-through surfaces laid over it all. Until then the
color pass draws once."""

from __future__ import annotations

import struct
import time
from pathlib import Path
from typing import Any

import pytest

import tatolab.scene.scene_render_materialx as materialx_module
from scene_render_stand_ins import a_scene_render
from test_scene_render_instances import SHARD, copies_of, with_dots
from tatolab.scene.preview_surface_materialx import FLAG_PREVIEW_SURFACES_THROUGH_MATERIALX, FLAG_WHAT_IS_LAID_OVER
from tatolab.scene.instances import AddedObject, SceneState, scene_with_the_copies
from tatolab.scene.scene_render_instances import MOST_INSTANCED_OBJECTS
from tatolab.scene.scene_render_reflections import SCENE_REFLECTIONS_BINDING, SCENE_REFLECTIONS_NEARNESS_BINDING
from tatolab.scene.scene_render_shaders import FLAG_WHAT_IS_BEHIND_THE_GLASS

DOME = Path(__file__).resolve().parents[3] / "examples/virtual-set/scenes/textures/studio_small_09_2k.hdr"

#: Where the flags sit in the push constants: after the clip columns, the eye, the light count, the
#: forward axis, the first material and light texels, and the clip range.
FLAGS_OFFSET = 4 * (16 + 3 + 1 + 3 + 2 + 2)

#: A floor of an opaque Preview Surface and a pane of a see-through one, under a dome light; the
#: test adds copies of an instanced object beside them.
A_FLOOR_AND_A_PANE_USDA = f"""#usda 1.0
(
    upAxis = "Y"
)

def DomeLight "Dome"
{{
    asset inputs:texture:file = @{DOME}@
}}

def Xform "World"
{{
    def Mesh "Floor"
    {{
        rel material:binding = </Looks/Floor>
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]
    }}

    def Mesh "Pane"
    {{
        rel material:binding = </Looks/Glass>
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0.5, 0), (1, 0.5, 0), (0, 1.5, 0)]
    }}
}}

def Scope "Looks"
{{
    def Material "Floor"
    {{
        token outputs:surface.connect = </Looks/Floor/Surface.outputs:surface>

        def Shader "Surface"
        {{
            uniform token info:id = "UsdPreviewSurface"
            token outputs:surface
        }}
    }}

    def Material "Glass"
    {{
        token outputs:surface.connect = </Looks/Glass/Surface.outputs:surface>

        def Shader "Surface"
        {{
            uniform token info:id = "UsdPreviewSurface"
            float inputs:opacity = 0.2
            token outputs:surface
        }}
    }}
}}
"""

#: A camera card nearer the eye than the pane, then one behind it.
A_CARD_EITHER_SIDE_OF_THE_PANE = "".join(
    f"""    def CameraCard "{name}"
    {{
        double3 xformOp:translate = (0, 0, {z})
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }}

"""
    for name, z in (("Near", 0.8), ("Far", -0.8))
)


@pytest.fixture(autouse=True)
def quiet(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(materialx_module.log, "info", lambda message, **attrs: None)


def flags_of(draw: "dict[str, Any]") -> int:
    return struct.unpack_from("<I", draw["push_constants"], FLAGS_OFFSET)[0]


def build_the_copy_behind_the_glass(gpu: Any) -> Any:
    (request,) = [request for request in gpu.requested if request.arguments["label"] == "scene-render-behind-the-glass"]
    return request.build()


def test_the_color_pass_draws_in_two_parts_around_the_materialx_pass_once_every_kernel_is_ready(tmp_path: Path):
    scene = tmp_path / "floor_and_pane.usda"
    scene.write_text(A_FLOOR_AND_A_PANE_USDA.replace("    def Mesh \"Pane\"", A_CARD_EITHER_SIDE_OF_THE_PANE + "    def Mesh \"Pane\""))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(with_dots(str(scene), tmp_path, [[0, 0, 0], [1, 0, 0]]))
    gpu = ctx.gpu_limited_access
    color_kernel = ctx.gpu_full_access.kernels[0]

    each_frame(ctx)
    (first_frame,) = [batch for batch in gpu.batches if color_kernel in batch][-1:]
    assert first_frame.count(color_kernel) == 2, "until the kernels are ready the color pass draws once, then its copies"
    assert not flags_of(color_kernel.draws[-1]) & FLAG_PREVIEW_SURFACES_THROUGH_MATERIALX
    deadline = time.monotonic() + 30.0
    def preview_surface_requests() -> "list[Any]":
        return [request for request in gpu.requested if request.arguments["label"].startswith("materialx preview surface")]

    while len(preview_surface_requests()) < 2:
        each_frame(ctx)
        assert time.monotonic() < deadline, "the opaque and see-through shaders are asked for"
        time.sleep(0.01)
    opaque, see_through = (
        request.build() for request in sorted(preview_surface_requests(), key=lambda request: "color_blend" in request.arguments)
    )
    behind_the_glass = build_the_copy_behind_the_glass(gpu)
    drawn_before = len(color_kernel.draws)

    each_frame(ctx)

    frame = [batch for batch in gpu.batches if color_kernel in batch][-1]
    order = [kernel for kernel in frame if kernel in (color_kernel, opaque, behind_the_glass, see_through)]
    assert order == [
        color_kernel, color_kernel, opaque, color_kernel, color_kernel, behind_the_glass, see_through, color_kernel
    ], (
        "the first part of the color pass, then its copies, then the second from the farthest: the card behind the pane "
        "and the copies, the pane over a copy of the light behind it, and the card before it"
    )
    scene_draws = [draw for draw in color_kernel.draws[drawn_before:] if "first_instance" not in draw]
    copy_draws = [draw for draw in color_kernel.draws[drawn_before:] if "first_instance" in draw]
    first_part, far_card, near_card = scene_draws
    assert [flags_of(draw) for draw in copy_draws] == [flags_of(first_part), flags_of(far_card)], (
        "each part draws the copies after it, so a see-through copy is laid over in the second"
    )
    assert all(draw["instance_count"] == 2 and "first_index" not in draw for draw in copy_draws)
    assert flags_of(first_part) & FLAG_PREVIEW_SURFACES_THROUGH_MATERIALX
    assert not flags_of(first_part) & FLAG_WHAT_IS_LAID_OVER
    assert "keep" not in first_part, "the first part clears what it draws into"
    for card in (far_card, near_card):
        assert flags_of(card) & FLAG_PREVIEW_SURFACES_THROUGH_MATERIALX and flags_of(card) & FLAG_WHAT_IS_LAID_OVER
        assert card["keep"] == [*card["color_targets"], card["depth_target"]], (
            "the second part keeps every target it draws over"
        )
    floor_corners, pane_corners = 6, 3
    assert (far_card["first_index"], near_card["first_index"]) == (
        first_part["index_count"] - 2 * far_card["index_count"] - pane_corners,
        first_part["index_count"] - near_card["index_count"],
    ), "each card is drawn alone, from its own place in the scene's index buffer"
    assert far_card["first_index"] >= floor_corners
    (copied,), (pane,) = behind_the_glass.draws, see_through.draws
    assert copied["bindings"]["light_so_far"] is first_part["color_targets"][0]
    assert pane["bindings"]["behind_the_glass"] is copied["color_targets"][0]
    assert opaque.draws[-1]["keep"] == [first_part["color_targets"][0], first_part["depth_target"]]


def test_the_materialx_passes_read_the_scene_s_reflections_the_color_pass_reads(tmp_path: Path):
    scene = tmp_path / "floor_and_pane.usda"
    scene.write_text(A_FLOOR_AND_A_PANE_USDA)
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(with_dots(str(scene), tmp_path, [[0, 0, 0]]))
    gpu = ctx.gpu_limited_access
    color_kernel = ctx.gpu_full_access.kernels[0]

    def preview_surface_requests() -> "list[Any]":
        return [request for request in gpu.requested if request.arguments["label"].startswith("materialx preview surface")]

    deadline = time.monotonic() + 30.0
    while len(preview_surface_requests()) < 2:
        each_frame(ctx)
        assert time.monotonic() < deadline, "the opaque and see-through shaders are asked for"
        time.sleep(0.01)
    built = [request.build() for request in preview_surface_requests()]
    build_the_copy_behind_the_glass(gpu)
    each_frame(ctx)
    each_frame(ctx)

    color = color_kernel.draws[-1]["bindings"]
    assert color[SCENE_REFLECTIONS_BINDING].width == 64, "the reflections are traced this frame"
    for kernel in built:
        bindings = kernel.draws[-1]["bindings"]
        assert bindings[SCENE_REFLECTIONS_BINDING] is color[SCENE_REFLECTIONS_BINDING]
        assert bindings[SCENE_REFLECTIONS_NEARNESS_BINDING] is color[SCENE_REFLECTIONS_NEARNESS_BINDING]


@pytest.mark.parametrize(
    "opacity, mode, hides_its_depth", [(0.49, "transparent", False), (0.5, "transparent", True), (0.75, "presence", False)]
)
def test_glass_the_depth_pass_draws_reads_the_depth_of_what_is_behind_it_drawn_ahead_of_the_picture_s(
    opacity: float, mode: str, hides_its_depth: bool, tmp_path: Path
):
    scene = tmp_path / "floor_and_pane.usda"
    stated = f'inputs:opacity = {opacity}\n        token inputs:opacityMode = "{mode}"'
    scene.write_text(A_FLOOR_AND_A_PANE_USDA.replace("inputs:opacity = 0.2", stated))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(with_dots(str(scene), tmp_path, [[0, 0, 0]]))
    gpu = ctx.gpu_limited_access
    depth_kernel = ctx.gpu_full_access.kernels[1]
    deadline = time.monotonic() + 30.0
    while len(asked := [each for each in gpu.requested if each.arguments["label"].startswith("materialx preview surface")]) < 2:
        each_frame(ctx)
        assert time.monotonic() < deadline, "the opaque and see-through shaders are asked for"
        time.sleep(0.01)
    _opaque, see_through = (request.build() for request in sorted(asked, key=lambda request: "color_blend" in request.arguments))
    build_the_copy_behind_the_glass(gpu)
    drawn_before = len(depth_kernel.draws)

    each_frame(ctx)

    *behind, picture = [draw for draw in depth_kernel.draws[drawn_before:] if "first_instance" not in draw]
    assert not flags_of(picture) & FLAG_WHAT_IS_BEHIND_THE_GLASS
    assert [bool(flags_of(draw) & FLAG_WHAT_IS_BEHIND_THE_GLASS) for draw in behind] == [True] * hides_its_depth
    read = see_through.draws[-1]["bindings"]["behind_the_glass_nearness"]
    assert read is (behind[0] if hides_its_depth else picture)["color_targets"][0]


def test_as_many_instanced_objects_as_a_scene_render_draws_fit_beside_glass_the_depth_pass_draws(tmp_path: Path):
    scene_file, shard = tmp_path / "floor_and_pane.usda", tmp_path / "shard.usda"
    scene_file.write_text(A_FLOOR_AND_A_PANE_USDA.replace("inputs:opacity = 0.2", "inputs:opacity = 0.6"))
    shard.write_text(SHARD)
    scene = SceneState(str(scene_file))
    for name in (f"Dots{index}" for index in range(MOST_INSTANCED_OBJECTS)):
        scene = scene_with_the_copies(scene, AddedObject(name, str(shard), None, instanced=True), copies_of(name, [[0, 0, 0]]))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(scene)
    gpu = ctx.gpu_limited_access
    color_kernel, depth_kernel = ctx.gpu_full_access.kernels[:2]
    deadline = time.monotonic() + 30.0
    while len(asked := [each for each in gpu.requested if each.arguments["label"].startswith("materialx preview surface")]) < 2:
        each_frame(ctx)
        assert time.monotonic() < deadline, "the opaque and see-through shaders are asked for"
        time.sleep(0.01)
    for request in asked:
        request.build()
    build_the_copy_behind_the_glass(gpu)

    # The stand-in engine refuses a kernel drawn more often than one batch draws it.
    each_frame(ctx)

    frame = [batch for batch in gpu.batches if color_kernel in batch][-1]
    assert frame.count(color_kernel) == 1 + 2 * MOST_INSTANCED_OBJECTS, "the scene once, and every object in both parts"
    assert frame.count(depth_kernel) == 2 * (1 + MOST_INSTANCED_OBJECTS), "behind the glass, and with it"
