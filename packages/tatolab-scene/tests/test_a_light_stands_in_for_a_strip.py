# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Which points of a glowing LED strip a rect light in front of it lights the scene for: worked out
on the processor from the shader's own code."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

import pytest
from tatolab.scene.scene_render_shaders import A_LIGHT_STANDS_ON_IT_SLANG

#: Each point and the way its surface faces, about a strip 2 m long, 3 cm wide and 4 cm deep whose
#: light is 2 mm in front of it at the origin, facing +z.
POINTS = {
    "front": ((0.4, 0.0, -0.002), (0.0, 0.0, 1.0)),
    "side": ((0.4, 0.015, -0.02), (0.0, 1.0, 0.0)),
    "back": ((0.4, 0.0, -0.042), (0.0, 0.0, -1.0)),
    "beyond its end": ((1.2, 0.0, -0.002), (0.0, 0.0, 1.0)),
    "behind the wall": ((0.4, 0.0, -0.5), (0.0, 1.0, 0.0)),
}

HARNESS = """
struct View { uint light_count; uint first_light_texel; };
static const View view = { 1u, 0u };
static const uint TEXELS_PER_LIGHT = 7u;
static const uint records = 0u;
static const float4 LIGHT[7] = {
    float4(2.0, 1.0, 0.0, 0.0), float4(1.0, 1.0, 1.0, 0.0), float4(0.0, 0.0, 0.0, 0.0), float4(0.0, 0.0, 1.0, 0.0),
    float4(1.0, 0.0, 0.0, 0.0), float4(0.0, 0.015, 0.0, 0.0), float4(0.0, 0.0, 0.0, 0.0)
};
float4 texel_of(uint texture, uint texel) { return LIGHT[texel]; }
THE_CODE
RWStructuredBuffer<float4> results;
[shader("compute")]
[numthreads(1, 1, 1)]
void evaluate() {
THE_CALLS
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
    for (int index = 0; index < THE_COUNT; index++) std::printf("%g %g\\n", written[index].x, written[index].y);
    return 0;
}
"""


def test_a_light_in_front_of_a_strip_stands_in_for_its_sides_too(tmp_path: Path):
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate it on the processor")
    calls = "\n".join(
        f"    results[{index}] = float4(a_light_stands_on(float3{p}, float3{n}) ? 1.0 : 0.0,"
        f" a_light_stands_in_for(float3{p}, float3{n}) ? 1.0 : 0.0, 0.0, 0.0);"
        for index, (p, n) in enumerate(POINTS.values())
    )
    (tmp_path / "strip.slang").write_text(HARNESS.replace("THE_CODE", A_LIGHT_STANDS_ON_IT_SLANG).replace("THE_CALLS", calls))
    translate = [slangc, "strip.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "strip.cpp"]
    translated = subprocess.run(translate, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "strip.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_COUNT", str(len(POINTS))))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "strip", "strip.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "strip")], capture_output=True, text=True, check=True)
    told = dict(zip(POINTS, (tuple(line.split()) for line in run.stdout.splitlines())))
    assert told == {
        "front": ("1", "1"),
        "side": ("0", "1"),
        "back": ("0", "0"),
        "beyond its end": ("0", "0"),
        "behind the wall": ("0", "0"),
    }
