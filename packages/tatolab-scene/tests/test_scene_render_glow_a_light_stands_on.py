# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A glowing surface a rect or disk light stands on is told apart from one that glows by itself, so
the bounced light and the reflections do not count its light a second time."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

import pytest

from tatolab.scene.scene_render_frame_passes import SURFACE_ALPHA_SLANG
from tatolab.scene.scene_render_shaders import A_LIGHT_STANDS_ON_IT_SLANG

FACING = (0.0, 0.0, 1.0)


def a_light(kind: float, at: "tuple[float, ...]", half_width: float, half_height: float, intensity: float = 8.0):
    """The records of a light facing `FACING`: its kind and brightness, color, place, facing, sides and image."""
    return [
        (kind, intensity, -2.0, 1.0), (1.0, 1.0, 1.0, 0.0), (*at, 0.0), (*FACING, 1.0),
        (half_width, 0.0, 0.0, 0.0), (0.0, half_height, 0.0, 0.0), (0.0, 0.0, 0.0, 0.0),
    ]


#: A sphere light, a screen's light 2 mm before it, a strip's along a bent desk, a disk's, and one switched off.
LIGHTS = [
    a_light(1.0, (20.0, 0.0, 0.0), 0.0, 0.0),
    a_light(2.0, (0.0, 0.0, 0.002), 1.23, 0.685),
    a_light(2.0, (5.0, 0.0, 0.0), 0.3268, 0.02),
    a_light(3.0, (10.0, 0.0, 0.0), 0.5, 0.5),
    a_light(2.0, (15.0, 0.0, 0.0), 1.0, 1.0, intensity=0.0),
    # Signs' lights: over the image material 4 gives off, over the one color of material 5, and with
    # an image of its own.
    [*a_light(2.0, (30.0, 0.0, 0.0), 1.0, 1.0)[:-1], (1.0, 1.0, 0.0, 5.0)],
    [*a_light(2.0, (40.0, 0.0, 0.0), 1.0, 1.0)[:-1], (0.0, 0.5, 0.0, 6.0)],
    [*a_light(2.0, (50.0, 0.0, 0.0), 1.0, 1.0)[:-1], (1.0, 0.0, 1.0, 0.0)],
]
#: Points of glowing signs, the material each is of, and whether its light gives way to its image.
SIGNS = [
    ((30.2, 0.0, 0.0), 4, True),
    ((30.2, 0.0, 0.0), 3, False),
    ((40.2, 0.0, 0.0), 5, False),
    ((50.2, 0.0, 0.0), 0, False),
    ((60.0, 0.0, 0.0), 4, False),
]
#: Points of glowing surfaces, the way each faces, and whether a light stands on it.
POINTS = [
    ((1.22, -0.68, 0.0), FACING, True),
    ((5.0, 0.01, 0.03), FACING, True),
    ((10.3, 0.3, 0.0), FACING, True),
    ((0.0, 0.0, -0.01), (0.0, 0.0, -1.0), False),
    ((1.4, 0.0, 0.0), FACING, False),
    ((0.0, 0.0, 0.5), FACING, False),
    ((20.0, 0.0, 0.0), FACING, False),
    ((15.0, 0.0, 0.0), FACING, False),
]

HARNESS = """
static const uint TEXELS_PER_LIGHT = 7u;
struct View { uint light_count; uint first_light_texel; };
static View view;
static int records;
static const float4 RECORDS[] = { THE_RECORDS };
float4 texel_of(int data, uint index) { return RECORDS[index]; }
THE_ALPHA
THE_TEST
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    static const float3 POINTS[] = { THE_POINTS };
    static const float3 FACINGS[] = { THE_FACINGS };
    view.light_count = THE_LIGHT_COUNTu;
    view.first_light_texel = 0u;
    records = 0;
    for (uint at = 0u; at < THE_POINT_COUNTu; at++) {
        float held = (a_light_stands_on(POINTS[at], FACINGS[at]) ? -3.0 : -1.0) - 0.25;
        results[at] = float4(is_lit_for(held) ? 1.0 : 0.0, glows(held) ? 1.0 : 0.0, roughness_held(held), roughness_held(0.25));
    }
    static const float3 SIGNS[] = { THE_SIGNS };
    static const int MATERIALS[] = { THE_MATERIALS };
    for (uint at = 0u; at < THE_SIGN_COUNTu; at++) {
        bool gives_way = the_light_gives_way(SIGNS[at], float3(0.0, 0.0, 1.0), MATERIALS[at]);
        float held = (gives_way ? -7.0 : -3.0) - 0.25;
        results[THE_POINT_COUNTu + at] = float4(shows_its_own_picture(held) ? 1.0 : 0.0, is_lit_for(held) ? 1.0 : 0.0,
                                                roughness_held(held), is_told_apart(held) ? 1.0 : 0.0);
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
    for (auto& each : written) std::printf("%.9g %.9g %.9g %.9g\\n", each.x, each.y, each.z, each.w);
    return 0;
}
"""


def _vectors(rows: "list[tuple[float, ...]]") -> str:
    return ", ".join(f"float{len(row)}({', '.join(repr(float(number)) for number in row)})" for row in rows)


def test_a_glowing_surface_is_left_to_the_light_standing_on_it_and_lights_by_itself_without_one(tmp_path: Path):
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the test on the CPU")
    source = (
        HARNESS.replace("THE_RECORDS", _vectors([texel for light in LIGHTS for texel in light]))
        .replace("THE_LIGHT_COUNT", str(len(LIGHTS)))
        .replace("THE_POINT_COUNT", str(len(POINTS)))
        .replace("THE_SIGN_COUNT", str(len(SIGNS)))
        .replace("THE_SIGNS", _vectors([point for point, _, _ in SIGNS]))
        .replace("THE_MATERIALS", ", ".join(str(material) for _, material, _ in SIGNS))
        .replace("THE_POINTS", _vectors([point for point, _, _ in POINTS]))
        .replace("THE_FACINGS", _vectors([facing for _, facing, _ in POINTS]))
        .replace("THE_ALPHA", SURFACE_ALPHA_SLANG)
        .replace("THE_TEST", A_LIGHT_STANDS_ON_IT_SLANG)
    )
    (tmp_path / "glow.slang").write_text(source)
    translated = subprocess.run(
        [slangc, "glow.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "glow.cpp"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "glow.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_COUNT", str(len(POINTS) + len(SIGNS))))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "glow", "glow.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]

    run = subprocess.run([str(tmp_path / "glow")], capture_output=True, text=True, check=True)

    rows = [[float(number) for number in line.split()] for line in run.stdout.splitlines()]
    rows, signs = rows[: len(POINTS)], rows[len(POINTS) :]
    assert [bool(row[0]) for row in signs] == [gives_way for _, _, gives_way in SIGNS]
    assert all(row[1:] == [1.0, 0.25, 0.0] for row in signs), "each stays lit for, and keeps its roughness"
    assert [bool(row[0]) for row in rows] == [lit_for for _, _, lit_for in POINTS]
    assert all(row[1:] == [1.0, 0.25, 0.25] for row in rows), "each glows and keeps its roughness"
