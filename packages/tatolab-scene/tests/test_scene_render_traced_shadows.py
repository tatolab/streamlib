# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""On a GPU that traces rays from a dispatch, Scene Render finds how much of its rect and disk
lights' light arrives at each pixel by two rays a frame, through a structure of its own vertex
buffer that follows its meshes and copies; elsewhere, in the editor view, and with a project's own
shadows, the lights keep the shadow atlas's."""

from __future__ import annotations

import re
import shutil
import struct
import subprocess
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest
from scene_render_stand_ins import EditorViewInputs, ValueInput, a_camera_at, a_scene_render, kernel_labeled, matte_kernel
from tatolab.scene import SceneState, _native, scene_render_traced_scene, scene_render_traced_shadows
from tatolab.scene.scene_render_traced_shadow_shaders import (
    AVERAGE_FRAGMENT_SLANG,
    PICKS_FRAGMENT_SLANG,
    RAYS_PUSH_CONSTANT_FORMAT,
    RAYS_SLANG,
    SMOOTHING_STEPS,
    SPREAD_FRAGMENT_SLANG,
    TRACED_VIEW_BINDING,
    TRACED_VIEW_FORMAT,
    smoothing_fragment_slang,
)
from tatolab.scene.scene_render_traced_shadows import FRAMES_A_MOVE_IS_FOLLOWED, halvings_to_trace
from tatolab.scene.scene_render_traced_shadows_read import MIRRORED_SHARE_BINDING, SCATTERED_SHARE_BINDING
from test_scene_render_instances import with_dots
from test_scene_render_own_shadow_shader import AProjectsShader

SHARES = (SCATTERED_SHARE_BINDING, MIRRORED_SHARE_BINDING)
PICKS = "scene-render-traced-picks"
#: One placed mesh as the engine reads it.
PLACED = numpy.dtype([("rows", "<f4", (3, 4)), ("mesh", "<u4"), ("mask", "<u4")])

ROOM = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-2, 0, -2), (-2, 0, 2), (2, 0, 2), (2, 0, -2)]
    }
    def Mesh "Block"
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        rel material:binding = </World/Looks>
        double3 xformOp:translate = (AT, 0.5, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
    def Material "Looks"
    {
        token outputs:surface.connect = </World/Looks/Surface.outputs:surface>
        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            float inputs:opacity = OPACITY
            token outputs:surface
        }
    }
    def LIGHT "Panel"
    {
        float inputs:intensity = 10
        bool inputs:shadow:enable = CASTS
        double3 xformOp:translate = (0, 3, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
}
"""


def a_room(tmp_path: Path, name: str = "room", light: str = "RectLight", casts: bool = True, at: float = 0.0, opacity: float = 1.0) -> Path:
    stage = tmp_path / f"{name}.usda"
    stage.write_text(
        ROOM.replace("LIGHT", light).replace("CASTS", str(casts).lower()).replace("AT,", f"{at},").replace("OPACITY", str(opacity))
    )
    return stage


def placements(ctx: Any) -> "list[numpy.ndarray]":
    """Each placement of the one scene built for the rays."""
    (scene,) = ctx.gpu_limited_access.traced_scenes
    return [numpy.frombuffer(placed, dtype=PLACED) for placed in scene.placements]


def shares_read(ctx: Any) -> "list[Any]":
    """The shares the surfaces drawn matte read in the last frame."""
    return [matte_kernel(ctx).draws[-1]["bindings"][name] for name in SHARES]


def view_of(draw: "dict[str, Any]") -> "dict[str, float]":
    values = struct.unpack(TRACED_VIEW_FORMAT, draw["bindings"][TRACED_VIEW_BINDING])
    names = ("width", "height", "pixels_each_way", "frame", "near", "far", "goes_on", "stays", "every_light")
    return dict(zip(names, values[24:]))


def test_two_rays_a_pixel_are_traced_after_the_depth_pass_and_the_surfaces_read_what_arrives(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    assert each_frame(ctx) is not False

    order = ctx.gpu_limited_access.batches[-1]
    (rays,) = [kernel for kernel in ctx.gpu_limited_access.compute_kernels if kernel.dispatches]
    assert order.index(kernel_labeled(ctx, "scene-render-depth")) < order.index(kernel_labeled(ctx, PICKS)) < order.index(rays)
    assert order.index(rays) < order.index(kernel_labeled(ctx, "scene-render-traced-spread")) < order.index(matte_kernel(ctx))
    (dispatch,) = rays.dispatches
    assert tuple(dispatch["group_count"]) == (8, 4, 1), "64x32 pixels in groups of eight"
    assert dispatch["bindings"]["traced_scene"] is ctx.gpu_limited_access.traced_scenes[0]
    assert struct.unpack(RAYS_PUSH_CONSTANT_FORMAT, dispatch["push_constants"])[24:27] == (64.0, 32.0, 1.0)
    picks = kernel_labeled(ctx, PICKS).draws[-1]
    assert [dispatch["bindings"][name] for name in ("scattered_ray", "mirrored_ray")] == picks["color_targets"][:2]
    spread = kernel_labeled(ctx, "scene-render-traced-spread").draws[-1]
    assert shares_read(ctx) == spread["color_targets"]


def test_the_smoothing_draws_each_pass_from_the_one_before(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    each_frame(ctx)

    found = kernel_labeled(ctx, "scene-render-traced-average").draws[-1]["color_targets"]
    for label in (*(f"scene-render-traced-smoothing-{step}" for step in SMOOTHING_STEPS), "scene-render-traced-spread"):
        draw = kernel_labeled(ctx, label).draws[-1]
        assert [draw["bindings"][name] for name in ("scattered_found", "mirrored_found")] == found
        assert not any(target is read for target in draw["color_targets"] for read in found)
        found = draw["color_targets"]


def test_the_average_goes_on_from_the_frame_before_and_is_long_only_once_nothing_has_moved_a_while(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    for _ in range(FRAMES_A_MOVE_IS_FOLLOWED + 2):
        each_frame(ctx)
    states.waiting.append(SceneState(str(a_room(tmp_path, "moved", at=1.0))))
    each_frame(ctx)

    views = [view_of(draw) for draw in kernel_labeled(ctx, "scene-render-traced-average").draws]
    assert [view["frame"] for view in views] == list(range(len(views)))
    assert [view["goes_on"] for view in views[:3]] == [0.0, 1.0, 1.0]
    assert views[FRAMES_A_MOVE_IS_FOLLOWED - 1]["stays"] == 0.0 and views[FRAMES_A_MOVE_IS_FOLLOWED]["stays"] == 1.0
    assert views[-1]["stays"] == 0.0
    reads, before = (kernel_labeled(ctx, "scene-render-traced-average").draws[at] for at in (2, 1))
    assert [reads["bindings"][name] for name in ("scattered_found_before", "mirrored_found_before")] == before["color_targets"]


def test_a_picture_that_stands_still_places_the_traced_scene_once(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path, at=0.25))))
    for _ in range(3):
        each_frame(ctx)

    (placed,) = placements(ctx)
    assert ctx.gpu_limited_access.traced_scenes[0].meshes == [(0, 6), (6, 3)]
    assert placed["mesh"].tolist() == [0, 1] and (placed["mask"] == 0xFF).all()
    assert placed["rows"][1].tolist() == [[1, 0, 0, 0.25], [0, 1, 0, 0.5], [0, 0, 1, 0]]


def test_the_scene_is_built_with_the_box_of_each_mesh_in_it(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    for opacity in (1.0, 0.25):
        states.waiting.append(SceneState(str(a_room(tmp_path, name=f"room-{opacity}", at=0.25, opacity=opacity))))
        each_frame(ctx)

    both, without_the_block = (numpy.frombuffer(scene.boxes, "<f4").tolist() for scene in ctx.gpu_limited_access.traced_scenes)
    floor = [-2, 0, -2, 2, 0, 2]
    assert both == [*floor, 0, 0, 0, 1, 1, 0], "the block's before it is placed"
    assert without_the_block == floor


def test_copies_are_traced_where_each_stands_and_moved_without_building_again(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    room = str(a_room(tmp_path))
    for positions in ([[0, 0, 0], [1, 2, 3]], [[0, 0, 0], [4, 5, 6]], [[7, 8, 9]]):
        states.waiting.append(with_dots(room, tmp_path, positions))
        each_frame(ctx)

    built, moved, fewer = placements(ctx)
    shard = 2
    assert built["mesh"][:4].tolist() == [0, 1, shard, shard]
    assert (built["mask"][:4] == 0xFF).all() and (built["mask"][4:] == 0).all(), "room for as many again, hidden"
    assert moved["rows"][3][:, 3].tolist() == [4, 5, 6]
    assert fewer["mesh"].tolist() == [0, 1, shard] and fewer["rows"][2][:, 3].tolist() == [7, 8, 9]


def test_more_copies_than_there_is_room_for_build_the_scene_again(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    room = str(a_room(tmp_path))
    for count in (1, 40):
        states.waiting.append(with_dots(room, tmp_path, [[each, 0, 0] for each in range(count)]))
        each_frame(ctx)

    first, second = ctx.gpu_limited_access.traced_scenes
    assert (first.room, second.room) == (6, 84)
    (dispatch,) = [d for k in ctx.gpu_limited_access.compute_kernels for d in k.dispatches][-1:]
    assert dispatch["bindings"]["traced_scene"] is second


def test_a_mostly_see_through_mesh_is_left_out_as_it_casts_no_shadow(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path, opacity=0.25))))
    each_frame(ctx)

    assert ctx.gpu_limited_access.traced_scenes[0].meshes == [(0, 6)]
    assert view_of(kernel_labeled(ctx, PICKS).draws[-1])["every_light"] == 1.0


def test_the_lights_with_tiles_keep_the_atlas_while_not_every_copy_is_placed(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    monkeypatch.setattr(scene_render_traced_scene, "MOST_PLACED", 4)
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    room = str(a_room(tmp_path))
    every_light = []
    for count in (2, 3, 1):
        states.waiting.append(with_dots(room, tmp_path, [[each, 0, 0] for each in range(count)]))
        each_frame(ctx)
        every_light.append(view_of(kernel_labeled(ctx, PICKS).draws[-1])["every_light"])

    assert every_light == [1.0, 0.0, 1.0]


@pytest.mark.parametrize(
    ("opacity", "presence", "textured", "casts", "by_its_triangles"),
    [
        (0.8, 0.0, False, True, True),
        (0.8, -0.5, False, True, False),
        (0.2, -0.5, False, False, False),
        (0.2, 0.0, True, True, False),
    ],
    ids=["glass", "glass cut away by its alpha", "clear glass cut away by its alpha", "opacity from a texture"],
)
def test_a_surface_with_holes_is_not_traced_by_its_triangles(
    opacity: float, presence: float, textured: bool, casts: bool, by_its_triangles: bool
):
    textures = SimpleNamespace(first_material_texel=0)
    records = numpy.zeros((_native.DrawingTextures.TEXELS_PER_MATERIAL, 4), dtype="<f4")
    records[0, 1] = presence
    records[1 + _native.DrawingTextures.TEXELS_PER_MATERIAL_INPUT] = (opacity, opacity, opacity, float(textured))
    solid, cut_out = scene_render_traced_scene._opaque(textures, records, numpy.array([0]))
    assert (bool(solid[0]), bool(solid[0] and not cut_out[0])) == (casts, by_its_triangles)


def test_see_through_surfaces_read_no_shares_as_those_are_of_what_stands_behind_them():
    _, ctx, _, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    opaque = kernel_labeled(ctx, "scene-render-matte").arguments["fragment_source"]
    see_through = kernel_labeled(ctx, "scene-render-matte see-through").arguments["fragment_source"]
    assert "traced_shadows_reach(fragment.clip_position, fragment.camera_depth);" in opaque
    assert "traced_shadows_reach(fragment.clip_position, -1.0);" in see_through
    assert "traced_shadows_reach(fragment.clip_position, fragment.camera_depth);" not in see_through


@pytest.mark.parametrize(
    "why",
    ["no rays", "a light of no face", "a light casting none", "shadows off", "no room on the GPU"],
)
def test_lights_nothing_is_traced_for_keep_the_shadows_of_the_atlas(why: str, tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_traced_shadows.log, "warning", lambda message, **_: warnings.append(message))
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=why != "no rays", shadows=ValueInput(why != "shadows off"))
    if why == "no room on the GPU":
        ctx.gpu_limited_access.refusing = "traced scene"
    light = "SphereLight" if why == "a light of no face" else "RectLight"
    states.waiting.append(SceneState(str(a_room(tmp_path, light=light, casts=why != "a light casting none"))))
    assert each_frame(ctx) is not False
    assert each_frame(ctx) is not False

    assert not any(kernel in ctx.gpu_limited_access.batches[-1] for kernel in ctx.gpu_limited_access.compute_kernels)
    assert all((texture.width, texture.height) == (1, 1) for texture in shares_read(ctx))
    assert len(warnings) == (why == "no room on the GPU")


def test_a_projects_own_shadows_read_the_atlas_for_every_light(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    project = AProjectsShader(tmp_path, monkeypatch, room=a_room(tmp_path), traces_rays=True)
    gpu = project.ctx.gpu_limited_access
    project.each_frame(project.ctx)
    assert kernel_labeled(project.ctx, PICKS) in gpu.batches[-1]

    (request,) = project.asked_for
    own = request.build()
    project.each_frame(project.ctx)
    assert kernel_labeled(project.ctx, PICKS) not in gpu.batches[-1]
    assert [own.draws[-1]["bindings"][name].width for name in SHARES] == [1, 1]


def test_the_editor_view_reads_no_traced_shadows(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((3.0, 3.0, 3.0), (0.0, 0.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), editor=editor, traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    each_frame(ctx)

    widths = {draw["bindings"][SCATTERED_SHARE_BINDING].width for draw in matte_kernel(ctx).draws}
    assert widths == {64, 1}, "the picture's, and a stand-in for the editor view"


def test_a_gpu_refusing_the_targets_draws_the_picture_without_them_warning_once(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_traced_shadows.log, "warning", lambda message, **_: warnings.append(message))
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    acquire_texture = ctx.gpu_limited_access.acquire_texture

    def refusing_what_the_rays_write(width: int, height: int, texture_format: str, usage: "list[str]", **keywords: Any) -> Any:
        if "storage_binding" in usage:
            raise RuntimeError("the GPU refused a texture")
        return acquire_texture(width, height, texture_format, usage, **keywords)

    monkeypatch.setattr(ctx.gpu_limited_access, "acquire_texture", refusing_what_the_rays_write)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    for _ in range(2):
        assert each_frame(ctx) is not False

    assert len(warnings) == 1 and "without traced shadows at 64x32" in warnings[0]
    assert [texture.width for texture in shares_read(ctx)] == [1, 1]


@pytest.mark.parametrize(("extent", "halvings"), [((1280, 720), 0), ((1920, 1080), 1), ((2560, 1440), 1), ((3840, 2160), 2), ((7680, 4320), 3)])
def test_a_picture_past_1440p_is_traced_smaller(extent: "tuple[int, int]", halvings: int):
    assert halvings_to_trace(extent) == halvings


@pytest.mark.parametrize(
    ("stage", "source"),
    [
        ("fragment", PICKS_FRAGMENT_SLANG),
        ("compute", RAYS_SLANG),
        ("fragment", AVERAGE_FRAGMENT_SLANG),
        *(("fragment", smoothing_fragment_slang(step)) for step in SMOOTHING_STEPS),
        ("fragment", SPREAD_FRAGMENT_SLANG),
    ],
    ids=["picks", "rays", "average", *(f"smoothing {step}" for step in SMOOTHING_STEPS), "spread"],
)
def test_the_shaders_compile(tmp_path: Path, stage: str, source: str):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "pass.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, "pass.slang", "-target", "spirv", "-stage", stage, "-entry", "main", "-o", "pass.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert compiled.returncode == 0, compiled.stderr


def fields_end_at(block: str) -> int:
    """Where the last field of `block` ends as a constant buffer lays it out: no field crosses a
    register of 16 bytes, and one of three or four floats starts one."""
    end = 0
    for floats in re.findall(r"^\s*float([234]?) \w+;$", block, re.MULTILINE):
        bytes_wide = 4 * int(floats or 1)
        if floats in ("3", "4") or end // 16 != (end + bytes_wide - 1) // 16:
            end = -(-end // 16) * 16
        end += bytes_wide
    return end


@pytest.mark.parametrize(
    ("source", "opens", "packed"),
    [
        (PICKS_FRAGMENT_SLANG, f"cbuffer {TRACED_VIEW_BINDING} {{", TRACED_VIEW_FORMAT),
        (RAYS_SLANG, "struct TracedView {", RAYS_PUSH_CONSTANT_FORMAT),
    ],
)
def test_the_bytes_filled_are_those_the_shaders_lay_out(source: str, opens: str, packed: str):
    assert fields_end_at(source.split(opens)[1].split("}")[0]) == struct.calcsize(packed)


COLOR_HARNESS = """
RWStructuredBuffer<float4> results;
THE_PICKED_LIGHT
THE_COLOR
float brightness(float3 share) { return dot(share, float3(0.2126, 0.7152, 0.0722)); }
THE_CLAMP
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    float3 sent[2] = { float3(THE_FIRST), float3(THE_SECOND) };
    float3 average = float3(0.0, 0.0, 0.0);
    float3 found[2];
    float sum = 0.0, squares = 0.0;
    float weights[2];
    float all = 0.0;
    for (int at = 0; at < 2; at++) all += weights[at] = dot(sent[at], float3(0.2126, 0.7152, 0.0722));
    for (int at = 0; at < 2; at++) {
        PickedLight picked;
        picked.sent = sent[0] + sent[1];
        picked.weight = all;
        picked.number = 0.0;
        picked.light = 0u;
        picked.color = sent[at] / max(weights[at], 1e-12);
        found[at] = color_over_all(picked);
        sum += brightness(found[at]) * weights[at] / all;
        squares += brightness(found[at]) * brightness(found[at]) * weights[at] / all;
    }
    // The frame before found one of the two at the pixel, as often as it is picked.
    for (int at = 0; at < 2; at++) average += near_the_rays(found[at], sum, squares, 1.0) * weights[at] / all;
    results[0] = float4(average, 0.0);
}
"""


@pytest.mark.parametrize(
    "lights",
    [
        ((3.0, 0.0, 0.0), (0.0, 0.0, 0.0)),
        ((3.364, 0.0, 0.0), (0.0, 1.0, 0.0)),
        ((3.0, 0.0, 0.0), (0.0, 0.0, 0.5)),
        ((1.0, 0.6, 0.3), (0.1, 0.4, 1.0)),
    ],
)
def test_the_whole_light_arrives_where_every_ray_does_whatever_the_lights_colors(lights: "tuple[tuple[float, ...], ...]", tmp_path: Path):
    slangc, compiler = shutil.which("slangc"), shutil.which("c++") or shutil.which("clang++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the colors on the CPU")
    source = COLOR_HARNESS
    for name, shader, pattern in (
        ("THE_PICKED_LIGHT", PICKS_FRAGMENT_SLANG, r"struct PickedLight \{.*?\n\};"),
        ("THE_COLOR", PICKS_FRAGMENT_SLANG, r"float3 color_over_all\(.*?\n\}"),
        ("THE_CLAMP", AVERAGE_FRAGMENT_SLANG, r"float3 near_the_rays\(.*?\n\}"),
    ):
        held = re.search(pattern, shader, re.S)
        assert held is not None
        source = source.replace(name, held[0])
    for name, sent in zip(("THE_FIRST", "THE_SECOND"), lights):
        source = source.replace(name, ", ".join(map(repr, sent)))
    (tmp_path / "color.slang").write_text(source)
    arguments = ["-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "color.cpp"]
    subprocess.run([slangc, "color.slang", *arguments], cwd=tmp_path, check=True, capture_output=True)
    with (tmp_path / "color.cpp").open("a") as cpp:
        cpp.write("""
#include <cstdio>
int main() {
    Vector<float, 4> written[1];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = 1;
    _evaluate(nullptr, nullptr, &globals);
    std::printf("%.9g %.9g %.9g", written[0].x, written[0].y, written[0].z);
}
""")
    subprocess.run([compiler, "-std=c++17", "-w", "-o", "color", "color.cpp"], cwd=tmp_path, check=True, capture_output=True)
    run = subprocess.run([str(tmp_path / "color")], capture_output=True, text=True, check=True)
    # A light seldom picked is a little farther off than chance takes the others.
    assert [float(number) for number in run.stdout.split()] == pytest.approx([1.0, 1.0, 1.0], rel=0.05)
