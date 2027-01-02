# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's reflections found with rays where the march across the picture finds none: when they
are, in what order, and what keeps the march alone."""

from __future__ import annotations

import shutil
import struct
import subprocess
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled
from tatolab.scene import SceneState, scene_render_traced_light
from tatolab.scene.scene_render_frame_passes import SURFACE_ALPHA_SLANG
from tatolab.scene.scene_render_images import IMAGE_SAMPLERS
from tatolab.scene.scene_render_reflections import (
    MOST_MARCH_STEPS,
    MOST_MARCH_STEPS_BEFORE_RAYS,
    REFLECTIONS_VIEW_BINDING,
    REFLECTIONS_VIEW_FORMAT,
)
from tatolab.scene.scene_render_traced_reflections import halvings_to_reflect, squares_traced
from tatolab.scene.scene_render_traced_reflections_shaders import (
    REFLECTIONS_FILLED_FRAGMENT_SLANG,
    REFLECTIONS_LIGHT_RAYS_SLANG,
    REFLECTIONS_MET_FRAGMENT_SLANG,
    REFLECTIONS_RAYS_SLANG,
)
from tatolab.scene.scene_render_traced_scene import Casters
from tatolab.scene.scene_render_what_rays_meet import SURFACE_OF_A_PIXEL_SLANG
from test_scene_render_traced_bounce import drew
from test_scene_render_traced_shadows import a_room

MARCH = "scene-render-reflections"
MET = "scene-render-reflections-met"
FILLED = "scene-render-reflections-filled"
SMOOTHING = "scene-render-reflections-smoothing"


def rays_of_the_reflections(ctx: Any) -> "tuple[Any, Any]":
    first, second = [k for k in ctx.gpu_limited_access.compute_kernels if "way_reflected" in k.arguments["source"]]
    return first, second


def test_rays_fill_what_the_march_leaves_before_it_is_smoothed(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(True), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    each_frame(ctx)
    assert not drew(ctx, FILLED), "a first frame has no light of a frame before to reflect"
    each_frame(ctx)

    order = ctx.gpu_limited_access.batches[-1]
    first, second = rays_of_the_reflections(ctx)
    named = [kernel_labeled(ctx, label) for label in (MARCH, MET, FILLED, SMOOTHING)]
    places = [order.index(each) for each in (named[0], first, named[1], second, named[2], named[3])]
    assert places == sorted(places)
    marched = named[0].draws[-1]["color_targets"][0]
    filled = named[2].draws[-1]["color_targets"][0]
    assert named[2].draws[-1]["bindings"]["reflections_marched"] is marched
    assert named[3].draws[-1]["bindings"]["reflections_traced"] is filled


@pytest.mark.parametrize("why", ["no rays", "something cut out", "no room on the GPU", "no reflections"])
def test_what_rays_cannot_find_is_left_to_the_march(tmp_path: Path, why: str, monkeypatch: pytest.MonkeyPatch):
    monkeypatch.setattr(scene_render_traced_light.log, "warning", lambda message, **_: None)
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(why != "no reflections"), traces_rays=why != "no rays")
    if why == "something cut out":
        monkeypatch.setattr(Casters, "are_every_mesh", property(lambda _: False, lambda *_: None), raising=False)
    if why == "no room on the GPU":
        ctx.gpu_limited_access.refusing = "traced scene"
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    for _ in range(2):
        assert each_frame(ctx) is not False
    assert drew(ctx, SMOOTHING) == (why != "no reflections") and not drew(ctx, FILLED)


@pytest.mark.parametrize(("traces_rays", "most_steps"), [(True, MOST_MARCH_STEPS_BEFORE_RAYS), (False, MOST_MARCH_STEPS)])
def test_the_march_takes_fewer_steps_where_rays_find_what_it_steps_over(tmp_path: Path, traces_rays: bool, most_steps: int):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(True), traces_rays=traces_rays)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    for _ in range(2):
        each_frame(ctx)
    march = kernel_labeled(ctx, MARCH).draws[-1]["bindings"][REFLECTIONS_VIEW_BINDING]
    assert struct.unpack(REFLECTIONS_VIEW_FORMAT, march)[60] == most_steps


@pytest.mark.parametrize(("extent", "halvings"), [((1280, 720), 0), ((1920, 1080), 0), ((2560, 1440), 0), ((3840, 2160), 1), ((7680, 4320), 2)])
def test_a_larger_picture_is_traced_at_half_its_size(extent: "tuple[int, int]", halvings: int):
    assert halvings_to_reflect(extent) == halvings


@pytest.mark.parametrize(("extent", "every_other"), [((1280, 720), False), ((1920, 1080), True), ((2560, 1440), True), ((3840, 2160), False)])
def test_every_other_pixel_has_a_ray_in_a_picture_past_720p_not_traced_at_half_its_size(extent: "tuple[int, int]", every_other: bool):
    traced = [squares_traced(extent, phase) for phase in range(16)]
    assert traced == ([1, 2, 1, 2, 1, 2, 1, 2, 2, 1, 2, 1, 2, 1, 2, 1] if every_other else [0] * 16)


@pytest.mark.parametrize(
    ("stage", "source"),
    [
        ("compute", REFLECTIONS_RAYS_SLANG),
        ("fragment", REFLECTIONS_MET_FRAGMENT_SLANG),
        ("compute", REFLECTIONS_LIGHT_RAYS_SLANG),
        ("fragment", REFLECTIONS_FILLED_FRAGMENT_SLANG),
    ],
    ids=["rays", "met", "light rays", "filled"],
)
def test_the_passes_compile(tmp_path: Path, stage: str, source: str):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "pass.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, "pass.slang", "-target", "spirv", "-stage", stage, "-entry", "main", "-o", "pass.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert compiled.returncode == 0, compiled.stderr


@pytest.mark.parametrize("label", [MET, "scene-render-bounce-met"])
def test_an_image_repeats_where_a_ray_reads_it(tmp_path: Path, label: str):
    each_frame, ctx, states, _, _ = a_scene_render(
        reflections=ValueInput(True), ambient_occlusion=ValueInput(True), traces_rays=True
    )
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    each_frame(ctx)
    assert kernel_labeled(ctx, label).arguments["samplers"] == IMAGE_SAMPLERS


#: A floor, and the picture's textures as functions of the pixel read: of a checkerboard's squares those
#: whose numbers add up to an even one have a ray, and it brought back `THE_LIGHT` of the pixel.
BESIDE_HARNESS = """
static const float2 picture_size = float2(17.0, 16.0);
static const float pixels_each_way = 1.0;
static const float checkered = 2.0;
static const float near_reciprocal = 1.0;
static const float far_reciprocal = 0.0;
static const float4 ray_origin = 0.0, ray_origin_x = 0.0, ray_origin_y = 0.0;
static const float4 ray_direction = 0.0, ray_direction_x = 0.0, ray_direction_y = 0.0;
THE_ROUGHNESS
THE_PIXELS
struct Nearness { float4 Load(int3 at) { return float4(0.5, 0.0, 0.0, 0.0); } };
struct Normals { float4 Load(int3 at) { return float4(0.0, 1.0, 0.0, THE_FLOORS); } };
struct Marched { float4 Load(int3 at) { return float4(0.0, 0.0, 0.0, 0.0); } };
struct BroughtBack {
    float4 Load(int3 traced) {
        int2 at = stands_for(traced.xy);
        float light = THE_LIGHT;
        return float4(light, light, light, 1.0);
    }
};
static Nearness rays_nearness;
static Normals rays_normals;
static Marched reflections_marched;
static BroughtBack rays_brought_back;
THE_BESIDE
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) { results[0] = THE_BROUGHT; }
"""
BESIDE_MAIN = """
#include <cstdio>
int main() {
    Vector<float, 4> written[1];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = 1;
    _evaluate(nullptr, nullptr, &globals);
    std::printf("%.9g %.9g", written[0].x, written[0].w);
}
"""


@pytest.mark.parametrize(
    ("light", "roughness", "brought"),
    [
        ("0.4", "0.17", 0.4),
        ("at.x == 8 ? 20.0 : 0.1", "0.02", 20.0),
        ("at.y == 7 ? 20.0 : 0.1", "0.02", 20.0),
        ("at.x >= 8 ? 20.0 : 0.1", "0.02", 20.0),
        ("at.x == 9 ? 20.0 : 0.1", "0.02", 0.1),
        ("at.x == 8 ? 20.0 : 0.0", "0.17", 10.0),
    ],
    ids=["what all bring", "a line down a mirror", "a line across a mirror", "an edge in a mirror", "a line beside it", "a rough floor's mean"],
)
def test_a_pixel_without_a_ray_shows_what_those_beside_it_brought(light: str, roughness: str, brought: float, tmp_path: Path):
    called = f"brought_beside(int2(8, 7), float3(0.0, 1.0, 0.0), {roughness})"
    assert filled_with(called, light, roughness, tmp_path) == pytest.approx((brought, 1.0), rel=0.02)


@pytest.mark.parametrize(
    ("pixel", "has_one", "light", "brought"),
    [
        ("int2(8, 8)", "true", "0.4", 0.4),
        ("int2(8, 7)", "false", "0.4", 0.4),
        ("int2(8, 8)", "true", "all(at == int2(8, 8)) ? 20.0 : 0.0", 4.0),
        ("int2(8, 7)", "false", "all(at == int2(9, 9)) ? 20.0 : 0.0", 5.0),
        # Two of the four are left of the picture.
        ("int2(0, 7)", "false", "at.x == 1 ? 20.0 : 0.0", 10.0),
    ],
    ids=["what all bring", "what all bring, without one", "its own, a fifth", "one around it, a quarter", "beside the picture's edge"],
)
def test_a_rough_surface_s_pixel_shows_the_mean_of_the_rays_around_it(pixel: str, has_one: str, light: str, brought: float, tmp_path: Path):
    called = f"brought_around({pixel}, float3(0.0, 1.0, 0.0), 0.17, {has_one})"
    assert filled_with(called, light, "0.17", tmp_path) == pytest.approx((brought, 1.0), rel=1e-4)


def filled_with(called: str, light: str, roughness: str, tmp_path: Path) -> "tuple[float, float]":
    """The light and the share the filling's `called` finds on a floor of `roughness`, run on the CPU."""
    slangc, compiler = shutil.which("slangc"), shutil.which("c++") or shutil.which("clang++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the filling on the CPU")
    filling = REFLECTIONS_FILLED_FRAGMENT_SLANG
    functions = filling[filling.index("float4 brought_from(") : filling.index("float4 main(")]
    source = BESIDE_HARNESS.replace("THE_ROUGHNESS", SURFACE_ALPHA_SLANG).replace("THE_PIXELS", SURFACE_OF_A_PIXEL_SLANG)
    source = source.replace("THE_LIGHT", light).replace("THE_FLOORS", roughness).replace("THE_BESIDE", functions).replace("THE_BROUGHT", called)
    (tmp_path / "beside.slang").write_text(source)
    translate = [slangc, "beside.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "beside.cpp"]
    translated = subprocess.run(translate, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    with (tmp_path / "beside.cpp").open("a") as cpp:
        cpp.write(BESIDE_MAIN)
    subprocess.run([compiler, "-std=c++17", "-w", "-o", "beside", "beside.cpp"], cwd=tmp_path, check=True, capture_output=True)
    run = subprocess.run([str(tmp_path / "beside")], capture_output=True, text=True, check=True)
    found, share = map(float, run.stdout.split())
    return found, share
