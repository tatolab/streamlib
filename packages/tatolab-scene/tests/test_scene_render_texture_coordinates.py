# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Where Scene Render's own shader code reads a material's textures: its functions, evaluated on the
CPU over records laid out as the native module lays them out."""

from __future__ import annotations

from pathlib import Path

import pytest
from tatolab.scene import _native
from tatolab.scene.scene_render_shaders import SCENE_RENDER_VERTEX_SLANG
from test_scene_render_dome_suns import evaluated_on_the_cpu

FIRST, SECOND = _native.DrawingTextures.READ_AT_THE_FIRST_SET, _native.DrawingTextures.READ_AT_THE_SECOND_SET
FIRST_PLACED = (FIRST + SECOND) / 2.0

#: The functions of the shader source a harness runs, by how each is declared.
RUN = (
    "float wrapped(",
    "float4 material_input(",
    "float2 second_coordinates_at(",
    "float2 second_coordinates_inside(",
    "uint input_texel(",
    "bool cuts_glass_away(",
    "float2 second_coordinates_of(",
)

#: What those functions read, stood in for: `cases` holds the records, a texel of the deformations
#: holds which two corners past `first_texel` it is of, and an image notes where it is read.
STAND_INS = f"""
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
enum Held {{ Records, Deformations }};
static const Held records = Held::Records;
static const Held deformations = Held::Deformations;
static const uint MOST_IMAGES = 1u;
static const uint TEXELS_PER_MATERIAL_INPUT = {_native.DrawingTextures.TEXELS_PER_MATERIAL_INPUT}u;
static const float READ_AT_THE_FIRST_SET = {FIRST!r};
static const float READ_AT_THE_SECOND_SET = {SECOND!r};
static uint first_texel;
static float4 st_slopes;
static float2 second_st;
static float4 second_st_slopes;
static float2 read_at;
static float4 read_over;
float4 texel_of(Held data, uint index) {{
    if (data == Held::Records) return cases[index];
    float two = float(int(index - first_texel)) * 2.0;
    return float4(two, 0.5, two + 1.0, 0.5);
}}
float srgb_to_linear(float value) {{ return value; }}
struct ImageStandIn {{
    float4 SampleGrad(float2 at, float2 across, float2 down) {{
        read_at = at;
        read_over = float4(across, down);
        return float4(0.25, 0.5, 0.75, 0.3);
    }}
}};
static ImageStandIn images[1];
static ImageStandIn clamped_images[1];
"""


def the_functions() -> str:
    source = SCENE_RENDER_VERTEX_SLANG
    taken = []
    for declared in RUN:
        start = source.index(f"\n{declared}") + 1
        taken.append(source[start : source.index("\n}\n", start) + 3])
    return "".join(taken).replace("NonUniformResourceIndex", "")


def run(tmp_path: Path, body: str, cases: "list[tuple[float, ...]]", count: int) -> "list[list[float]]":
    """The `count` results `body` writes, reading `cases` as the records."""
    stage = f"[numthreads(1, 1, 1)]\nvoid evaluate(uint3 id : SV_DispatchThreadID) {{\n{body}\n}}\n"
    return evaluated_on_the_cpu(tmp_path, STAND_INS + the_functions() + stage, cases, count)


def an_input_read(read_at: float, across: "tuple[float, float]", up: "tuple[float, float]", moved: "tuple[float, float]", channel: float = 0.0):
    """The record texels of a material input read from the first image, as the native module lays them out."""
    return [(0.0, 0.0, 0.0, 1.0), (0.0, read_at, *moved), (1.0,) * 4, (0.0,) * 4, (channel, 0.0, 0.0, 0.0), (*across, *up)]


@pytest.mark.parametrize(
    ("read_at", "expected_at", "expected_over"),
    [
        # As they are, whatever the placement's texels hold.
        (FIRST, (0.25, 0.5), (0.01, 0.0, 0.0, -0.02)),
        # (2s + 3t + 0.125, -s + 4t + 0.25) of (0.25, 0.5), and of each slope without the move, down the image.
        (FIRST_PLACED, (2.125, 2.0), (0.02, 0.01, 0.06, -0.08)),
        # The same of (0.5, 0.125), whose own slopes are others.
        (SECOND, (1.5, 0.25), (0.09, -0.12, 0.1, 0.05)),
    ],
    ids=["first", "first placed", "second placed"],
)
def test_a_material_s_texture_is_read_at_its_own_set_where_its_record_places_it(read_at, expected_at, expected_over, tmp_path: Path):
    """Fail-without-fix: every texture is read at the first set as it is."""
    body = """
    st_slopes = float4(0.01, 0.0, 0.0, 0.02);
    second_st = float2(0.5, 0.125);
    second_st_slopes = float4(0.0, 0.03, 0.05, 0.0);
    material_input(0u, float2(0.25, 0.5));
    results[0] = float4(read_at.x, 1.0 - read_at.y, 0.0, 0.0);
    results[1] = read_over;"""

    at, over = run(tmp_path, body, an_input_read(read_at, (2.0, 3.0), (-1.0, 4.0), (0.125, 0.25)), 2)

    assert at[:2] == pytest.approx(expected_at, abs=1e-5)
    assert over == pytest.approx(expected_over, abs=1e-5)


@pytest.mark.parametrize("first_corner", [0, 7, 2**23 + 1, 2**23 + 2])
@pytest.mark.parametrize("first_texel", [0, 5, 2**23 + 1])
def test_each_corner_finds_its_own_second_coordinates(first_corner: int, first_texel: int, tmp_path: Path):
    """Fail-without-fix: past 2^23 a half added to a whole number rounds to its neighbor, so each
    corner reads another's."""
    record = [(0.0,) * 4] * 12 + [(0.0, 0.0, float(first_texel + 1), float(first_corner))]
    body = f"""
    first_texel = {first_texel}u;
    for (uint corner = 0u; corner < 5u; corner++) results[corner] = float4(second_coordinates_of(0u, {first_corner}u + corner), 0.0, 0.0);
    // The seventh triangle a ray meets, at the middle of its second and third corners.
    results[5] = float4(second_coordinates_inside({first_texel}u, 7u, float2(0.5, 0.5)), 0.0, 0.0);"""

    *corners, met = run(tmp_path, body, record, 6)

    assert [corner[:2] for corner in corners] == [[float(at), 0.5] for at in range(5)]
    assert met[:2] == [22.5, 0.5]


def test_a_mesh_reading_one_set_has_no_second_coordinates(tmp_path: Path):
    (none,) = run(tmp_path, "results[0] = float4(second_coordinates_of(0u, 3u), 0.0, 0.0);", [(0.0,) * 4] * 13, 1)

    assert none[:2] == [0.0, 0.0]


def test_glass_is_cut_away_where_its_alpha_is_below_its_cutoff(tmp_path: Path):
    alpha = 4.0
    inputs = [(0.0,) * 4] * (1 + 7 * _native.DrawingTextures.TEXELS_PER_MATERIAL_INPUT)
    record = inputs + an_input_read(FIRST, (1.0, 0.0), (0.0, 1.0), (0.0, 0.0), alpha)
    # The image's alpha is 0.3. A material fading with its opacity, and one that does not, cut nothing here.
    fades = (-0.5, -0.31, -0.29, 0.0, 1.0)
    body = "\n".join(f"results[{at}] = float4(cuts_glass_away(0u, {fade!r}, float2(0.5, 0.5)) ? 1.0 : 0.0);" for at, fade in enumerate(fades))

    cut = run(tmp_path, body, record, len(fades))

    assert [row[0] for row in cut] == [1.0, 1.0, 0.0, 0.0, 0.0]
