# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Which pixel's traced shares a fragment takes up, evaluated on the CPU over a small picture."""

from __future__ import annotations

import re
import shutil
import subprocess
from pathlib import Path

import pytest

from tatolab.scene.scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG

NEAR, FAR = 2.0, 10.0
#: The depth of what is drawn at each pixel of a picture four pixels across and two down: a thing
#: one pixel wide before a wall, and nothing at the last pixels.
DEPTHS = (FAR, NEAR, FAR, 0.0) * 2

HARNESS = """
RWStructuredBuffer<float4> results;
static const bool THE_LIGHTS_LIGHT = true, THE_LIGHTS_CAST_SHADOWS = true;
static const bool A_FACES_SHADOW_IS_IN_THE_ATLAS = IN_THE_ATLAS;
static const uint THE_REST_TRACED = 1u, EVERY_FACE_TRACED = 2u;
static uint traced_faces;
static float3 traced_shares[2];
static const float DEPTHS[8] = { THE_DEPTHS };
struct Shares {
    void GetDimensions(out uint width, out uint height) { width = 4u; height = 2u; }
    // The share is the pixel's number, so what was read tells where.
    float4 Load(int3 at) { int pixel = at.y * 4 + at.x; return float4(float(pixel), 0.0, 0.0, DEPTHS[pixel]); }
};
static Shares traced_scattered_share, traced_mirrored_share;
static Shares lights_worth_scattering, lights_worth_mirroring, rest_scattered, rest_mirrored;
static uint2 worth[2];
static float3 rest_of_the_light[2];
static float worth_at_the_roughness;
THE_READ
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    traced_faces = 0u;
    traced_shares[0] = traced_shares[1] = float3(-1.0, -1.0, -1.0);
    traced_shadows_reach(float4(THE_POSITION, 0.0, 1.0), THE_DEPTH);
    results[0] = float4(traced_shares[0].x, traced_shares[1].x, float(traced_faces), 0.0);
}
"""


def read_at(position: "tuple[float, float]", depth: float, in_the_atlas: bool, tmp_path: Path) -> "list[float]":
    """The pixels the shares of what is scattered and mirrored were read at, -1 for none, and which
    faces' shadows they hold, for a fragment at `position` and `depth`."""
    slangc, compiler = shutil.which("slangc"), shutil.which("c++") or shutil.which("clang++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the read on the CPU")
    source = HARNESS
    for name, text in (
        ("THE_READ", re.sub(r"\[\[vk::binding.*?;\n", "", TRACED_SHADOWS_READ_SLANG)),
        ("THE_DEPTHS", ", ".join(map(repr, DEPTHS))),
        ("IN_THE_ATLAS;", f"{str(in_the_atlas).lower()};"),
        ("THE_POSITION", f"{position[0]!r}, {position[1]!r}"),
        ("THE_DEPTH", repr(depth)),
    ):
        source = source.replace(name, text)
    (tmp_path / "read.slang").write_text(source)
    arguments = ["-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "read.cpp"]
    subprocess.run([slangc, "read.slang", *arguments], cwd=tmp_path, check=True, capture_output=True)
    with (tmp_path / "read.cpp").open("a") as cpp:
        cpp.write("""
#include <cstdio>
int main() {
    Vector<float, 4> written[1];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = 1;
    _evaluate(nullptr, nullptr, &globals);
    std::printf("%g %g %g", written[0].x, written[0].y, written[0].z);
}
""")
    subprocess.run([compiler, "-std=c++17", "-w", "-o", "read", "read.cpp"], cwd=tmp_path, check=True, capture_output=True)
    run = subprocess.run([str(tmp_path / "read")], capture_output=True, text=True, check=True)
    return [float(number) for number in run.stdout.split()]


@pytest.mark.parametrize("in_the_atlas", [True, False], ids=["with the atlas", "without it"])
@pytest.mark.parametrize(
    ("position", "depth", "pixel"),
    [
        ((1.5, 1.5), NEAR, 5),
        ((2.5, 0.5), FAR, 2),
        ((2.0, 1.0), NEAR, 5),
        ((1.0, 1.0), FAR, 4),
        ((3.0, 0.5), FAR, 2),
    ],
    ids=["a thin thing's own pixel", "the wall's own", "a block whose middle is past the thin thing",
         "a block whose middle is on it", "a block whose middle is past everything"],
)
def test_a_fragment_takes_the_shares_of_its_own_surface(position: "tuple[float, float]", depth: float, pixel: int, in_the_atlas: bool, tmp_path: Path):
    assert read_at(position, depth, in_the_atlas, tmp_path) == [pixel, pixel, 2.0]


@pytest.mark.parametrize("depth", [5.0, -1.0], ids=["another surface", "a see-through one"])
def test_a_fragment_none_of_the_shares_are_of_keeps_the_atlas(depth: float, tmp_path: Path):
    assert read_at((2.0, 1.0), depth, True, tmp_path) == [-1.0, -1.0, 0.0]


def test_a_fragment_without_the_atlas_takes_the_shares_nearest_it(tmp_path: Path):
    assert read_at((2.0, 1.0), 3.0, False, tmp_path) == [5.0, 5.0, 2.0]
