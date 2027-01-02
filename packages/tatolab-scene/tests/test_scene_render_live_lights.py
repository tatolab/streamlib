# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A live picture that is a surface's glow is drawn each frame beside the area lights' table for the
rect light standing on the surface, sharp and blurred, and forgotten once it is unwired."""

from __future__ import annotations

import shutil
import struct
import subprocess
from pathlib import Path
from typing import Any

import pytest

from scene_render_stand_ins import FullGpuStandIn, ValueInput, a_scene_render
from tatolab.scene import scene_render_live_lights as live_lights
from tatolab.scene.scene_render_area_lights import AREA_LIGHT_TABLE_FORMAT
from tatolab.scene.scene_render_live_lights import LIVE_LIGHT_BINDING, LIVE_LIGHTS_READ_SLANG, MOST_LIVE_LIGHTS, LiveLights
from tatolab.scene.scene_state import SceneState
from test_scene_render_cards import Frame
from test_scene_render_material_pictures import SCREEN, PictureElement

A_SCREEN = """#usda 1.0
def Xform "World"
{
    def Scope "Looks"
    {
        def Material "Screen"
        {
            token outputs:surface.connect = </World/Looks/Screen/Surface.outputs:surface>
            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:emissiveColor = (1, 1, 1)
                token outputs:surface
            }
        }
    }
    def Mesh "Quad" (prepend apiSchemas = ["MaterialBindingAPI"])
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, -0.5, 0), (1, -0.5, 0), (1, 0.5, 0), (-1, 0.5, 0)]
        rel material:binding = </World/Looks/Screen>
    }
}
"""


def the_marks(passes: "list[Any]") -> "tuple[int, ...]":
    return struct.unpack(f"<{MOST_LIVE_LIGHTS}I", passes[0].arguments["push_constants"].data)


def test_each_picture_is_drawn_into_its_slot_and_its_mark_cleared_once_it_is_gone():
    lights, held = LiveLights(FullGpuStandIn(), AREA_LIGHT_TABLE_FORMAT), object()
    assert lights.passes(held, []) == [], "a scene with no live picture draws nothing"
    marks, drawn = lights.passes(held, [("one", 0), ("another", 1500)])
    assert the_marks([marks]) == (1, 1501, 0, 0, 0, 0, 0, 0)
    assert drawn.arguments["bindings"] == {LIVE_LIGHT_BINDING: ["one", "another"]}
    assert drawn.arguments["push_constants"] == struct.pack("<I", 2), "both in one draw"
    assert all(each.arguments["keep"] == [held] for each in (marks, drawn)), "the table stays"
    assert the_marks(lights.passes(held, [])) == (0,) * MOST_LIVE_LIGHTS


@pytest.mark.parametrize(("material_input", "shines"), [("emissiveColor", True), ("diffuseColor", False)])
def test_a_picture_shines_from_the_light_on_its_surface_only_as_what_the_surface_gives_off(
    material_input: str, shines: bool, tmp_path: Path
):
    (tmp_path / "screen.usda").write_text(A_SCREEN)
    pictures = ValueInput([PictureElement(SCREEN, material_input, Frame("camera-0"))])
    each_frame, ctx, states, _, _ = a_scene_render(material_pictures=pictures)
    states.waiting.append(SceneState(str(tmp_path / "screen.usda")))
    each_frame(ctx)
    (picture_kernel,) = [
        kernel for kernel in ctx.gpu_full_access.kernels if kernel.arguments.get("label") == "scene-render-live-light-picture"
    ]
    assert bool(picture_kernel.draws) == shines
    if shines:
        assert picture_kernel.draws[-1]["bindings"][LIVE_LIGHT_BINDING][0].copied_from == "camera-0"


# The texture the shaders read is drawn here texel by texel as it is read, bilinearly.
HARNESS = """
struct Picture {
    // Red on its left half and blue on its right, with green over its upper half.
    float4 SampleLevel(float2 at, float level) {
        if (the_slot_read != 5u) return float4(0.0, 0.0, 0.0, 1.0);
        return float4(at.x < 0.5 ? 1.0 : 0.0, at.y < 0.5 ? 1.0 : 0.0, at.x < 0.5 ? 0.0 : 1.0, 1.0);
    }
};
// The other slots' are black.
struct Pictures {
    __subscript(uint slot) -> Picture { get { the_slot_read = slot; Picture picture; return picture; } }
};
static uint the_slot_read;
static Pictures live_light_pictures;
struct Settings { uint count; };
static Settings settings;
THE_DRAWING
static const float2 EXTENT = float2(THE_EXTENT);
struct Texture {
    float4 Load(int3 at) { return float4(0.0, 0.0, 0.0, 0.0); }
    float4 SampleLevel(float2 at, float level) {
        float2 texel = at * EXTENT - 0.5;
        float2 whole = floor(texel);
        float2 past = texel - whole;
        float4 upper = lerp(drawn(whole), drawn(whole + float2(1.0, 0.0)), past.x);
        float4 lower = lerp(drawn(whole + float2(0.0, 1.0)), drawn(whole + float2(1.0, 1.0)), past.x);
        return lerp(upper, lower, past.y);
    }
    float4 drawn(float2 texel) { return picture_drawn(float4(texel + 0.5, 0.0, 1.0)); }
};
static Texture area_light_table;
THE_READ
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    settings.count = MOST_LIVE_LIGHTS;
    static const float3 READS[] = { THE_READS };
    for (uint at = 0u; at < THE_COUNTu; at++) {
        results[at] = float4(live_light_texel(5, READS[at].xy, READS[at].z), 0.0);
    }
}
"""
CPP_MAIN = """
#include <cstdio>
int main() {
    Vector<float, 4> written[THE_COUNT];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = THE_COUNT;
    _evaluate(nullptr, nullptr, &globals);
    for (auto& each : written) std::printf("%.9g %.9g %.9g\\n", each.x, each.y, each.z);
    return 0;
}
"""
#: Where the picture is read and how blurred, and what is read.
READS = [
    ((0.25, 0.25, 0.0), (1.0, 1.0, 0.0)),
    ((0.75, 0.75, 0.0), (0.0, 0.0, 1.0)),
    ((1.0, 0.0, 0.0), (0.0, 1.0, 1.0)),
    ((0.0, 1.0, 3.5), (1.0, 0.0, 0.0)),
    ((0.5, 0.25, 6.0), (0.5, 1.0, 0.5)),
    ((0.1, 0.9, 7.0), (0.5, 0.5, 0.5)),
    ((0.1, 0.9, 20.0), (0.5, 0.5, 0.5)),
]


def test_a_picture_is_read_from_where_it_was_drawn_as_blurred_as_it_is_asked_for(tmp_path: Path):
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the picture on the CPU")
    drawing = live_lights._PICTURE_SLANG
    for taken_out, put_in in (
        ("struct Settings { uint count; };\n[[vk::push_constant]] ConstantBuffer<Settings> settings;\n", ""),
        (f"[[vk::binding(0, 0)]] Sampler2D {LIVE_LIGHT_BINDING}[MOST_LIVE_LIGHTS];\n", ""),
        ("float4 main(float4 position : SV_Position) : SV_Target0", "float4 picture_drawn(float4 position)"),
        ("    if (slot >= settings.count) discard;\n", ""),
        ("    discard;\n", ""),
        ("NonUniformResourceIndex(slot)", "slot"),
    ):
        assert drawing.count(taken_out) == 1, taken_out
        drawing = drawing.replace(taken_out, put_in)
    reading = LIVE_LIGHTS_READ_SLANG.removeprefix(live_lights._LAYOUT_SLANG).replace(
        "THE_AREA_LIGHT_TABLE_BINDING", "area_light_table"
    )
    (tmp_path / "picture.slang").write_text(
        HARNESS.replace("THE_DRAWING", drawing)
        .replace("THE_EXTENT", ", ".join(f"{side}.0" for side in live_lights.AREA_LIGHT_TEXTURE_EXTENT))
        .replace("THE_READS", ", ".join(f"float3({x}, {y}, {level})" for (x, y, level), _ in READS))
        .replace("THE_READ", reading)
        .replace("THE_COUNT", str(len(READS)))
    )
    translated = subprocess.run(
        [slangc, "picture.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "picture.cpp"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "picture.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_COUNT", str(len(READS))))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "picture", "picture.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "picture")], capture_output=True, text=True, check=True)
    read = [tuple(float(number) for number in line.split()) for line in run.stdout.splitlines()]
    for (asked, expected), found in zip(READS, read, strict=True):
        assert found == pytest.approx(expected, abs=1e-5), asked
