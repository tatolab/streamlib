# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A material's height map moves the corners of its mesh: the drawing divides the mesh and packs the
way each corner goes, and the vertex stage's own reading of them is compiled by slangc for the CPU
and evaluated over the vertices and records the drawing hands on."""

from __future__ import annotations

import math
import shutil
import subprocess
from pathlib import Path

import numpy
import pytest
from test_materialx_relief import a_gray_pixel

from tatolab.scene import _native
from tatolab.scene.scene_render_deformations import DISPLACEMENT_SLANG, without_heights
from tatolab.scene.scene_render_shaders import SCENE_RENDER_VERTEX_SLANG

#: A triangle leaning every way at once and one facing down the Z axis, each its own object, with a
#: material raising them by the green of a map read at a scale and a bias.
STAGE = """#usda 1.0
def Scope "Walls" (prepend apiSchemas = ["MaterialBindingAPI"])
{
    rel material:binding = </Brick>
    def Mesh "Leaning"
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(1, 0, 0), (0, -2, 0), (0, 0, 3)]
        texCoord2f[] primvars:st = [(0, 0), (1, 0), (0, 1)] (interpolation = "vertex")
    }
    def Mesh "Down"
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (0, 1, 0), (1, 0, 0)]
        texCoord2f[] primvars:st = [(0, 0), (1, 0), (0, 1)] (interpolation = "vertex")
    }
}
def Material "Brick"
{
    token outputs:surface.connect = </Brick/Surface.outputs:surface>
    def Shader "Surface"
    {
        uniform token info:id = "UsdPreviewSurface"
        float inputs:displacement.connect = </Brick/Heights.outputs:g>
        token outputs:surface
    }
    def Shader "Heights"
    {
        uniform token info:id = "UsdUVTexture"
        asset inputs:file = @heights.png@
        float4 inputs:scale = (1, 2, 1, 1)
        float4 inputs:bias = (0, 0.25, 0, 0)
        float outputs:g
    }
}
"""

HARNESS = """
struct Records { int unused; };
static const float4 TEXELS[THE_TEXEL_COUNT] = { THE_TEXELS };
static const Records records = { 0 };
float4 texel_of(Records data, uint index) { return TEXELS[index]; }
static const uint TEXELS_PER_MATERIAL = THE_TEXELS_PER_MATERIAL;
uint material_record(int material) { return THE_FIRST_MATERIAL + uint(material) * TEXELS_PER_MATERIAL; }
// The map: at each place, that place.
struct Map { float4 SampleLevel(float2 at, float level) { return float4(9.0, at.x, 9.0, 9.0); } };
static const Map images[1] = { {} };
THE_DISPLACEMENT
static const uint2 CORNERS[THE_COUNT] = { THE_CORNERS };
static const float2 PLACES[THE_COUNT] = { THE_PLACES };
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int corner = 0; corner < THE_COUNT; corner++) {
        float3 along;
        float height = height_of(records, CORNERS[corner].x, 0, CORNERS[corner].y, PLACES[corner], along);
        results[corner] = float4(normalize(along), height);
    }
}
"""

CPP_MAIN = """
#include <cstdio>
int main() {
    float4 results[THE_COUNT] = {};
    GlobalParams_0 globals = {};
    globals.results_0.data = results;
    globals.results_0.count = THE_COUNT;
    ComputeVaryingInput varying = {};
    varying.endGroupID = {1, 1, 1};
    evaluate(&varying, nullptr, &globals);
    for (auto& r : results) std::printf("%.9g %.9g %.9g %.9g\\n", r.x, r.y, r.z, r.w);
}
"""


def the_drawing(folder: Path) -> "_native.DrawingTextures":
    (folder / "heights.png").write_bytes(a_gray_pixel(90))
    (folder / "walls.usda").write_text(STAGE)
    return _native.SceneStage(str(folder / "walls.usda"), "", str(folder / "scratch")).drawing_textures()


def moved(drawing: "_native.DrawingTextures", folder: Path) -> "list[tuple[float, ...]]":
    """The way and the height the vertex stage moves each corner of `drawing` by."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler move the corners on the CPU")
    layout = _native.DrawingTextures
    corners = numpy.frombuffer(drawing.vertices, "<f4").reshape(-1, layout.FLOATS_PER_CORNER)
    material_end = drawing.first_material_texel + layout.TEXELS_PER_MATERIAL
    texels = numpy.frombuffer(drawing.records, "<f4").reshape(-1, 4)[:material_end]
    source = HARNESS.replace("THE_DISPLACEMENT", DISPLACEMENT_SLANG.replace("Sampler2D held", "Records held"))
    for name, value in {
        "THE_TEXEL_COUNT": str(material_end),
        "THE_TEXELS_PER_MATERIAL": f"{layout.TEXELS_PER_MATERIAL}u",
        "THE_TEXELS": ", ".join(f"float4({', '.join(map(repr, texel.tolist()))})" for texel in texels),
        "THE_FIRST_MATERIAL": f"{drawing.first_material_texel}u",
        "THE_CORNERS": ", ".join(f"uint2({int(row[3]) * layout.TEXELS_PER_MESH}u, {int(row[13])}u)" for row in corners),
        "THE_PLACES": ", ".join(f"float2({float(row[7])!r}, {float(row[8])!r})" for row in corners),
        "THE_COUNT": str(len(corners)),
    }.items():
        source = source.replace(name, value)
    (folder / "moved.slang").write_text(source)
    command = [slangc, "moved.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "moved.cpp"]
    translated = subprocess.run(command, cwd=folder, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    cpp = folder / "moved.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_COUNT", str(len(corners))))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "moved", "moved.cpp"], cwd=folder, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(folder / "moved")], capture_output=True, text=True, check=True)
    return [tuple(float(value) for value in line.split()) for line in run.stdout.splitlines()]


def test_each_corner_goes_out_along_its_normal_by_the_height_at_its_place(tmp_path: Path):
    drawing = the_drawing(tmp_path)

    [first, second, third, *of_the_other] = moved(drawing, tmp_path)

    length = math.sqrt(36 + 9 + 4)
    for way in (first, second, third):
        assert way[:3] == pytest.approx((-6 / length, 3 / length, -2 / length), abs=2e-3)
    for way in of_the_other:
        assert way[:3] == pytest.approx((0.0, 0.0, -1.0), abs=2e-3)
    assert [way[3] for way in (first, second, third)] == pytest.approx([0.25, 2.25, 0.25]), "twice the map's green, plus 0.25"


def test_a_pass_that_draws_no_mesh_reads_no_height_map():
    assert "images[NonUniformResourceIndex(uint(map.x" in SCENE_RENDER_VERTEX_SLANG
    assert "map.x" not in without_heights(SCENE_RENDER_VERTEX_SLANG)
