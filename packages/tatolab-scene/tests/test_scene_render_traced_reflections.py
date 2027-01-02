# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's reflections found with rays where the march across the picture finds none: when they
are, in what order, and what keeps the march alone."""

from __future__ import annotations

import re
import shutil
import subprocess
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled
from tatolab.scene import SceneState, scene_render_traced_light
from tatolab.scene.scene_render_frame_passes import SURFACE_ALPHA_SLANG
from tatolab.scene.scene_render_images import IMAGE_SAMPLERS
from tatolab.scene.scene_render_traced_reflections import halvings_to_reflect, rays_apart
from tatolab.scene.scene_render_traced_reflections_shaders import (
    REFLECTIONS_FILLED_FRAGMENT_SLANG,
    REFLECTIONS_LIGHT_RAYS_SLANG,
    REFLECTIONS_MET_FRAGMENT_SLANG,
    REFLECTIONS_RAYS_SLANG,
)
from tatolab.scene.scene_render_traced_scene import Casters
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


@pytest.mark.parametrize(("extent", "halvings"), [((1280, 720), 0), ((1920, 1080), 0), ((2560, 1440), 0), ((3840, 2160), 1), ((7680, 4320), 2)])
def test_a_larger_picture_is_traced_at_half_its_size(extent: "tuple[int, int]", halvings: int):
    assert halvings_to_reflect(extent) == halvings


@pytest.mark.parametrize(("extent", "apart"), [((1280, 720), 1), ((1920, 1080), 2), ((2560, 1440), 2), ((3840, 2160), 1)])
def test_pixels_share_rays_in_a_picture_past_720p_that_is_not_traced_at_half_its_size(extent: "tuple[int, int]", apart: int):
    assert rays_apart(extent) == apart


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


#: A wet floor of roughness 0.17, and the picture's textures as functions of the pixel read.
SHARED_RAYS_HARNESS = """
static const float2 picture_size = float2(16.0, 16.0);
static const float rays_apart = 2.0;
struct Nearness { float4 Load(int3 at) { return float4(0.5, 0.0, 0.0, 0.0); } };
struct Normals { float4 Load(int3 at) { return float4(0.0, 1.0, 0.0, 0.17); } };
struct Marched { float4 Load(int3 at) { return float4(0.0, 0.0, 0.0, 0.0); } };
struct BroughtBack { float4 Load(int3 at) { float light = THE_LIGHT; return float4(light, light, light, 1.0); } };
static Nearness rays_nearness;
static Normals rays_normals;
static Marched reflections_marched;
static BroughtBack rays_brought_back;
THE_ROUGHNESS
THE_SHARING
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) { results[0] = shared_by(int2(7, 7), float3(0.0, 1.0, 0.0)); }
"""
SHARED_RAYS_MAIN = """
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
    ("light", "least", "most"),
    [
        ("0.4", 0.3999, 0.4001),
        # One ray of them all met a lamp, and then all those on one side of a lamp's edge.
        ("all(at.xy == int2(8, 8)) ? 100.0 : 0.1", 0.1, 0.2),
        ("at.x >= 8 ? 100.0 : 0.0", 50.0, 90.0),
    ],
    ids=["as much as every ray brings", "no speck of one ray alone", "the light of many that meet a lamp"],
)
def test_pixels_that_share_rays_show_what_those_around_them_brought(light: str, least: float, most: float, tmp_path: Path):
    slangc, compiler = shutil.which("slangc"), shutil.which("c++") or shutil.which("clang++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the sharing on the CPU")
    sharing = re.search(r"float4 shared_by\(.*?\n\}", REFLECTIONS_FILLED_FRAGMENT_SLANG, re.S)
    assert sharing is not None
    source = SHARED_RAYS_HARNESS.replace("THE_LIGHT", light).replace("THE_ROUGHNESS", SURFACE_ALPHA_SLANG)
    (tmp_path / "shared.slang").write_text(source.replace("THE_SHARING", sharing[0]))
    translate = [slangc, "shared.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "shared.cpp"]
    translated = subprocess.run(translate, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    with (tmp_path / "shared.cpp").open("a") as cpp:
        cpp.write(SHARED_RAYS_MAIN)
    subprocess.run([compiler, "-std=c++17", "-w", "-o", "shared", "shared.cpp"], cwd=tmp_path, check=True, capture_output=True)
    run = subprocess.run([str(tmp_path / "shared")], capture_output=True, text=True, check=True)
    brought, share = map(float, run.stdout.split())
    assert least <= brought <= most
    assert share == pytest.approx(1.0)
