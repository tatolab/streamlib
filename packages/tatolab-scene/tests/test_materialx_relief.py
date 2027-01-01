# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The relief a material's height map gives a flat surface: what the eye sees of it moves and hides
as the heights it stands for would, its bumps shadow each other, and the shader of a material
without one is the one it was. The walk along the eye's ray and each light's is compiled by slangc
for the CPU and evaluated over a floor with one step in it."""

from __future__ import annotations

import math
import re
import shutil
import struct
import subprocess
import zlib
from pathlib import Path

import pytest

from tatolab.scene import _native
from tatolab.scene.materialx_inputs import inputs_of_the_document, members_given
from tatolab.scene.materialx_relief import RELIEF_WALK_SLANG, generated_material_shader
from tatolab.scene.materialx_shaders import RELIEF_HEIGHTS
from tatolab.scene.preview_surface_materialx import TextureFed, generated_preview_surface_shader, shape_of, values_of
from tatolab.scene.scene_render_materialx import BINDINGS
from tatolab.scene.scene_render_surface_shaders import (
    MaterialXDocument,
    SurfaceKind,
    generated_shader,
    preview_surface_fragment,
    surface_fragment,
)


def drawn(document: Path) -> str:
    """The fragment stage the opaque meshes of the material of `document` are drawn through."""
    kind = SurfaceKind(MaterialXDocument(str(document), None), False)
    return surface_fragment(kind, generated_shader(kind), BINDINGS)


#: How far apart two pixels are on the floor.
PIXEL = 0.002

#: Each fragment of the floor: where it is, the direction the eye is in, and the direction a light is.
#: The floor is 0.1 high past x = 0.5 and 0 before it.
FRAGMENTS = {
    "from straight above": ((0.3, 0.0), (0.0, 1.0, 0.0), (0.0, 1.0, 0.0)),
    "facing the step": ((0.55, 0.0), (-1.0, 1.0, 0.0), (0.0, 1.0, 0.0)),
    "behind the step": ((0.45, 0.0), (1.0, 1.0, 0.0), (0.0, 1.0, 0.0)),
    "short of the step": ((0.3, 0.0), (-1.0, 1.0, 0.0), (0.0, 1.0, 0.0)),
    "on top of the step": ((0.8, 0.2), (0.0, 1.0, 1.0), (0.0, 1.0, 0.0)),
    "in the step's shadow": ((0.45, 0.0), (0.0, 1.0, 0.0), (1.0, 1.0, 0.0)),
    "out of the step's shadow": ((0.35, 0.0), (0.0, 1.0, 0.0), (1.0, 1.0, 0.0)),
    "lit from the other side": ((0.45, 0.0), (0.0, 1.0, 0.0), (-1.0, 1.0, 0.0)),
}

HARNESS = """
static const float relief_scale = 0.1;
static const float relief_bias = THE_BIAS;
float relief_height_at(float2 coordinates) {
    return (coordinates.x > 0.5 ? 1.0 : 0.0) * relief_scale + relief_bias;
}
THE_WALK
static const float2 AT[THE_COUNT] = { THE_PLACES };
static const float3 EYES[THE_COUNT] = { THE_EYES };
static const float3 LIGHTS[THE_COUNT] = { THE_LIGHTS };
static const float2 MOVED[THE_COUNT] = { THE_MOVES };
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int fragment = 0; fragment < THE_COUNT; fragment++) {
        float2 seen = relief_coordinates(AT[fragment], float4(THE_PIXEL, 0.0, 0.0, THE_PIXEL), float3(THE_PIXEL, 0.0, 0.0),
                                         float3(0.0, 0.0, THE_PIXEL), float3(0.0, 1.0, 0.0), normalize(EYES[fragment]),
                                         MOVED[fragment]);
        results[fragment] = float4(seen, relief_found, relief_shadow(normalize(LIGHTS[fragment])));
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


#: Heights that climb across the picture, down it, along a leaning triangle, and over one seen edge
#: on: how much from one pixel to the next, the surface's normal, how its place changes, and the normal.
SLOPES = {
    "across": ((0.002, 0.0), (0.0, 1.0, 0.0), (0.002, 0.0, 0.0), (0.0, 0.0, 0.002), (-1.0, 1.0, 0.0)),
    "down": ((0.0, -0.001), (0.0, 1.0, 0.0), (0.002, 0.0, 0.0), (0.0, 0.0, 0.002), (0.0, 1.0, 0.5)),
    "in a mirrored picture": ((0.002, 0.0), (0.0, 1.0, 0.0), (0.002, 0.0, 0.0), (0.0, 0.0, -0.002), (-1.0, 1.0, 0.0)),
    "on a moved triangle": ((0.002, 0.0), (0.0, 1.0, 0.0), (0.002, 0.002, 0.0), (0.0, 0.0, 0.002), (-1.0, 1.0, 0.0)),
    "edge on": ((0.002, 0.0), (0.0, 1.0, 0.0), (0.0, 0.002, 0.0), (0.0, 0.0, 0.002), (0.0, 1.0, 0.0)),
}

SLOPES_HARNESS = """
static const float relief_scale = 1.0;
static const float relief_bias = 0.0;
float relief_height_at(float2 coordinates) { return 0.0; }
THE_WALK
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    THE_CALLS
}
"""


def evaluated(tmp_path: Path, source: str, count: int) -> "list[tuple[float, ...]]":
    """The `count` results `source` writes, compiled for the CPU."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler walk the relief on the CPU")
    (tmp_path / "relief.slang").write_text(source)
    command = [slangc, "relief.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "relief.cpp"]
    translated = subprocess.run(command, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "relief.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_COUNT", str(count)))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "relief", "relief.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "relief")], capture_output=True, text=True, check=True)
    return [tuple(float(value) for value in line.split()) for line in run.stdout.splitlines()]


def seen_of_the_floor(tmp_path: Path, bias: float = 0.0, moved_to: "float | None" = None) -> "dict[str, tuple[float, float, float, float]]":
    """Where the eye sees the floor through each of `FRAGMENTS`, how high it is there and how much of
    the light reaches it; with `moved_to`, on a floor whose triangles were moved up that far."""
    def listed(place: int, kind: str) -> str:
        return ", ".join(f"{kind}({', '.join(map(repr, fragment[place]))})" for fragment in FRAGMENTS.values())

    source = (
        HARNESS.replace("THE_WALK", RELIEF_WALK_SLANG)
        .replace("THE_BIAS", repr(bias))
        .replace("THE_COUNT", str(len(FRAGMENTS)))
        .replace("THE_PIXEL", repr(PIXEL))
        .replace("THE_PLACES", listed(0, "float2"))
        .replace("THE_EYES", listed(1, "float3"))
        .replace("THE_LIGHTS", listed(2, "float3"))
        .replace("THE_MOVES", ", ".join([f"float2({moved_to or 0.0!r}, {float(moved_to is not None)!r})"] * len(FRAGMENTS)))
    )
    rows = evaluated(tmp_path, source, len(FRAGMENTS))
    return dict(zip(FRAGMENTS, rows))  # type: ignore[arg-type]


def test_the_eye_sees_the_heights_where_they_stand(tmp_path: Path):
    seen = seen_of_the_floor(tmp_path)

    def is_seen(fragment: str, x: float, height: float) -> None:
        got = seen[fragment]
        assert got[0] == pytest.approx(x, abs=PIXEL) and got[2] == pytest.approx(height, abs=PIXEL), f"{fragment}: {got}"

    is_seen("from straight above", 0.3, 0.0)
    is_seen("facing the step", 0.5, 0.05)
    is_seen("behind the step", 0.55, 0.1)
    is_seen("short of the step", 0.3, 0.0)
    is_seen("on top of the step", 0.8, 0.1)
    assert seen["on top of the step"][1] == pytest.approx(0.3, abs=PIXEL), "the top stands nearer the eye than the floor"


def test_a_height_added_to_every_one_moves_the_whole_relief(tmp_path: Path):
    seen = seen_of_the_floor(tmp_path, bias=-0.1)

    assert seen["short of the step"][0] == pytest.approx(0.4, abs=PIXEL), "the floor lies 0.1 under the surface"
    assert seen["on top of the step"][1] == pytest.approx(0.2, abs=PIXEL), "the top is the surface itself"


def test_a_moved_floor_shows_the_heights_near_it_and_itself_where_none_are(tmp_path: Path):
    seen = seen_of_the_floor(tmp_path, moved_to=0.02)

    assert seen["short of the step"][0] == pytest.approx(0.32, abs=PIXEL), "the floor lies 0.02 under where it was moved to"
    assert seen["short of the step"][2] == pytest.approx(0.0, abs=PIXEL)
    assert seen["on top of the step"][0] == pytest.approx(0.8, abs=PIXEL), "the top is out of reach: the moved floor is seen"
    assert seen["on top of the step"][2] == pytest.approx(0.02, abs=PIXEL)


def test_the_heights_shadow_each_other(tmp_path: Path):
    seen = seen_of_the_floor(tmp_path)

    assert seen["in the step's shadow"][3] == 0.0
    assert seen["out of the step's shadow"][3] == 1.0
    assert seen["lit from the other side"][3] == 1.0


def test_a_surface_without_a_normal_map_faces_away_from_where_its_heights_climb(tmp_path: Path):
    def called(slope: "tuple[tuple[float, ...], ...]") -> str:
        climbs, *directions = slope[:4]
        given = [f"float2{climbs!r}", *(f"float3{direction!r}" for direction in directions)]
        return f"relief_normal_climbing({', '.join(given)})"

    calls = "\n".join(f"results[{at}] = float4({called(slope)}, 0.0);" for at, slope in enumerate(SLOPES.values()))
    source = SLOPES_HARNESS.replace("THE_WALK", RELIEF_WALK_SLANG).replace("THE_CALLS", calls)

    normals = evaluated(tmp_path, source, len(SLOPES))

    for (name, slope), normal in zip(SLOPES.items(), normals, strict=True):
        length = math.hypot(*slope[4])
        assert normal[:3] == pytest.approx([part / length for part in slope[4]], abs=1e-5), name


DOCUMENT = """<?xml version="1.0"?>
<materialx version="1.38" fileprefix="textures/">
  <nodegraph name="NG_brick">
    <texcoord name="st" type="vector2" />
    <image name="color" type="color3">
      <input name="file" type="filename" value="brick.png" colorspace="srgb_texture" />
      <input name="texcoord" type="vector2" nodename="st" />
    </image>
    THE_HEIGHTS
    <output name="color_out" type="color3" nodename="color" />
    <output name="heights_out" type="float" nodename="heights" />
  </nodegraph>
  <displacement name="raised" type="displacementshader">
    <input name="displacement" type="float" nodegraph="NG_brick" output="heights_out" />
    <input name="scale" type="float" value="0.02" />
  </displacement>
  <standard_surface name="surface" type="surfaceshader">
    <input name="base_color" type="color3" nodegraph="NG_brick" output="color_out" />
  </standard_surface>
  <surfacematerial name="brick" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="surface" />
    <input name="displacementshader" type="displacementshader" nodename="raised" />
  </surfacematerial>
</materialx>
"""

TILED_HEIGHTS = """<tiledimage name="heights" type="float">
      <input name="file" type="filename" value="brick_height.png" />
      <input name="texcoord" type="vector2" nodename="st" />
      <input name="uvtiling" type="vector2" value="3, 2" />
    </tiledimage>"""

NORMAL_MAP = """<normalmap name="turned" type="vector3">
    <input name="in" type="vector3" value="0.5, 0.5, 1" />
  </normalmap>
  <standard_surface name="surface" type="surfaceshader">
    <input name="normal" type="vector3" nodename="turned" />"""

COMPUTED_HEIGHTS = """<noise2d name="heights" type="float" />"""


def a_document(tmp_path: Path, heights: str = TILED_HEIGHTS, displaced: bool = True) -> Path:
    document = tmp_path / "brick.mtlx"
    text = DOCUMENT.replace("THE_HEIGHTS", heights)
    document.write_text(text if displaced else text.replace('<input name="displacementshader" type="displacementshader" nodename="raised" />', ""))
    return document


def test_a_materials_height_map_and_how_it_is_placed_reach_its_shader_as_values(tmp_path: Path):
    document = a_document(tmp_path)

    shader = generated_material_shader(document)
    values = {member.name: member.value for member in shader.uniforms.members}

    assert shader.textures[RELIEF_HEIGHTS] == "textures/brick_height.png"
    assert values["relief_scale"] == pytest.approx(0.02)
    assert values["relief_tiling"] == (3.0, 2.0)
    given = members_given(shader, [("raised:scale", [0.05]), ("NG_brick:heights:uvtiling", [4.0, 4.0])])
    assert given["relief_scale"] == 0.05 and given["relief_tiling"] == (4.0, 4.0)
    inputs = inputs_of_the_document(document, None)
    assert inputs["raised:scale"].value == 0.02
    assert inputs["NG_brick:heights:file"].value == {"texture": "textures/brick_height.png"}


def it_compiles(fragment: str, folder: Path) -> None:
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (folder / "fragment.slang").write_text(fragment)
    command = [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "fragment.spv"]
    compiled = subprocess.run(command, cwd=folder, capture_output=True, text=True)
    assert compiled.returncode == 0, compiled.stderr


def test_the_fragment_reads_every_image_and_dims_every_light_through_the_relief(tmp_path: Path):
    fragment = drawn(a_document(tmp_path))

    assert "_vd.texcoord_0 = relief_reaching(" in fragment
    assert "left *= relief_shadow(l);" in fragment and "SHADOWS_ITSELF = true" in fragment, "traced lights too"
    assert "radiance *= relief_shadow(l);" in fragment and "dome_suns_lit[sun] *= relief_shadow(towards);" in fragment
    it_compiles(fragment, tmp_path)


def test_a_document_is_lit_by_its_heights_unless_it_has_a_normal_map(tmp_path: Path):
    def fragment_of(document: Path) -> str:
        return generated_material_shader(document).pixel_source

    document = a_document(tmp_path)
    assert "geomprop_Nworld_out1 = relief_lit_normal();" in fragment_of(document)

    opened = '<standard_surface name="surface" type="surfaceshader">'
    document.write_text(document.read_text().replace(opened, NORMAL_MAP))
    fragment = fragment_of(document)
    assert "relief_reaching(" in fragment and "= relief_lit_normal()" not in fragment


def test_a_material_without_a_displacement_draws_through_the_shader_it_did(tmp_path: Path):
    document = a_document(tmp_path, displaced=False)
    shader, fragment = generated_material_shader(document), drawn(document)

    assert RELIEF_HEIGHTS not in shader.textures and not re.search("relief", fragment)


def test_a_displacement_of_no_image_is_drawn_flat_and_says_why(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    said: "list[str]" = []
    monkeypatch.setattr("tatolab.scene.materialx_relief.log.warning", said.append)

    shader = generated_material_shader(a_document(tmp_path, COMPUTED_HEIGHTS))

    assert RELIEF_HEIGHTS not in shader.textures
    assert said == [
        "Scene Render draws the MaterialX material brick of brick.mtlx flat: its displacement is no `image` or `tiledimage` of one float"
    ]


def a_gray_pixel(shade: int) -> bytes:
    """A PNG of one pixel of `shade`."""

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", 1, 1, 8, 0, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(bytes([0, shade]))) + chunk(b"IEND", b"")


BRICK_USDA = """#usda 1.0
def Mesh "Wall" (prepend apiSchemas = ["MaterialBindingAPI"])
{
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (0, 1)] (interpolation = "vertex")
    rel material:binding = </Brick>
}
def Material "Brick"
{
    token outputs:surface.connect = </Brick/Surface.outputs:surface>
    def Shader "Surface"
    {
        uniform token info:id = "UsdPreviewSurface"
        color3f inputs:diffuseColor.connect = </Brick/Color.outputs:rgb>
        float inputs:displacement.connect = </Brick/Heights.outputs:g>
        token outputs:surface
    }
    def Shader "Color"
    {
        uniform token info:id = "UsdUVTexture"
        asset inputs:file = @color.png@
        float3 outputs:rgb
    }
    def Shader "Heights"
    {
        uniform token info:id = "UsdUVTexture"
        asset inputs:file = @heights.png@
        float4 inputs:scale = (1, 0.04, 1, 1)
        float4 inputs:bias = (0, -0.02, 0, 0)
        float outputs:g
    }
}
"""


def test_a_preview_surfaces_height_map_is_a_relief_of_its_scale_and_bias(tmp_path: Path):
    (tmp_path / "color.png").write_bytes(a_gray_pixel(200))
    (tmp_path / "heights.png").write_bytes(a_gray_pixel(90))
    (tmp_path / "brick.usda").write_text(BRICK_USDA)
    drawing = _native.SceneStage(str(tmp_path / "brick.usda"), "", str(tmp_path / "scratch")).drawing_textures()
    [brick] = drawing.preview_surface_materials

    shader = generated_preview_surface_shader(shape_of(brick).textures, False, brick["model"])
    values = values_of(shader, brick)

    assert values["relief_scale"] == pytest.approx(0.04) and values["relief_bias"] == pytest.approx(-0.02)
    assert values["relief_channel"] == (0.0, 1.0, 0.0, 0.0)
    assert values["relief_heights_image"] == brick["inputs"]["displacement"]["image"]
    fragment = preview_surface_fragment(shader, BINDINGS)
    assert "_vd.texcoord_0 = relief_reaching(" in fragment
    assert "geomprop_Nworld_out1 = relief_lit_normal();" in fragment
    it_compiles(fragment, tmp_path)


@pytest.mark.parametrize("model", ["UsdPreviewSurface", "gltf_pbr"])
def test_a_preview_surface_with_a_normal_map_is_lit_by_it(model: str):
    heights = TextureFed("displacement", "r", False)

    def is_lit_by_its_heights(*textures: "TextureFed") -> bool:
        return "= relief_lit_normal()" in generated_preview_surface_shader(textures, False, model).pixel_source

    assert is_lit_by_its_heights(heights)
    assert not is_lit_by_its_heights(heights, TextureFed("normal", "rgb", False))
