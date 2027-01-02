# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Surfaces that lie millimeters apart far from the camera are told apart by the depth test, as on a
sign whose lit face stands 4 mm off its box at the end of a street."""

from __future__ import annotations

import re
import shutil
import struct
import subprocess
from pathlib import Path

import pytest
from scene_render_stand_ins import a_scene_render, kernel_labeled
from tatolab.scene.scene_render_shaders import SCENE_RENDER_VERTEX_SLANG

NEAR, FAR = 0.05, 260.0

HARNESS = """
static const uint FLAG_ORTHOGRAPHIC = 1u;
struct View { uint flags; float near; float far; };
struct Output { float4 clip_position; float camera_depth; };
RWStructuredBuffer<float> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    static const float AHEAD[] = { THE_DEPTHS };
    for (uint at = 0u; at < THE_COUNTu; at++) {
        View view;
        view.flags = at < THE_COUNTu / 2u ? 0u : FLAG_ORTHOGRAPHIC;
        view.near = THE_NEAR;
        view.far = THE_FAR;
        Output output;
        float ahead = AHEAD[at];
        output.clip_position = at < THE_COUNTu / 2u
            ? float4(0.0, 0.0, (ahead - view.near) * view.far / (view.far - view.near), ahead)
            : float4(0.0, 0.0, (ahead - view.near) / (view.far - view.near), 1.0);
        THE_DEPTH_TESTED
        results[at] = output.clip_position.z / output.clip_position.w;
    }
}
"""

CPP_MAIN = """
#include <cstdio>
int main() {
    float written[THE_COUNT];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = THE_COUNT;
    _evaluate(nullptr, nullptr, &globals);
    for (float each : written) std::printf("%.9g\\n", each);
    return 0;
}
"""


def depths_tested(ahead: "list[float]", tmp_path: Path) -> "tuple[list[float], list[float]]":
    """What the vertex stage has the depth test compare `ahead` of a perspective camera, and of an orthographic one."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the depth on the processor")
    found = re.search(r"output\.camera_depth = \(view\.flags.*?output\.clip_position\.z = .*?;\n", SCENE_RENDER_VERTEX_SLANG, re.S)
    assert found is not None
    given = {
        "THE_DEPTHS": ", ".join(map(repr, [*ahead, *ahead])), "THE_COUNT": str(2 * len(ahead)),
        "THE_NEAR": repr(NEAR), "THE_FAR": repr(FAR), "THE_DEPTH_TESTED": found.group(),
    }
    harness, main = HARNESS, CPP_MAIN
    for name, value in given.items():
        harness, main = harness.replace(name, value), main.replace(name, value)
    (tmp_path / "depth.slang").write_text(harness)
    for command in (
        [slangc, "depth.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "depth.cpp"],
        [compiler, "-std=c++17", "-O1", "-w", "-o", "depth", "main.cpp"],
    ):
        if command[0] == compiler:
            (tmp_path / "main.cpp").write_text((tmp_path / "depth.cpp").read_text() + main)
        run = subprocess.run(command, cwd=tmp_path, capture_output=True, text=True)
        assert run.returncode == 0, run.stderr
    written = subprocess.run([str(tmp_path / "depth")], capture_output=True, text=True, check=True).stdout.split()
    numbers = [float(each) for each in written]
    return numbers[: len(ahead)], numbers[len(ahead) :]


def steps_between(nearer: float, farther: float) -> int:
    """How many floats `nearer` lies above `farther`."""
    first, second = (struct.unpack("<i", struct.pack("<f", each))[0] for each in (nearer, farther))
    return first - second


def test_a_sign_s_face_stands_before_its_box_at_the_end_of_the_street(tmp_path: Path):
    perspective, orthographic = depths_tested([NEAR, 60.0, 60.004, FAR], tmp_path)

    for depths in (perspective, orthographic):
        assert depths[0] == pytest.approx(1.0) and depths[-1] == pytest.approx(0.0, abs=1e-6)
        assert depths == sorted(depths, reverse=True)
    assert steps_between(perspective[1], perspective[2]) > 100, "far more than interpolating a triangle's depth is off"


def test_the_nearest_surface_has_the_greatest_depth_and_shadows_the_least():
    _, ctx, *_ = a_scene_render()

    tests = {label: kernel_labeled(ctx, label).arguments["depth_test"] for label in ("scene-render-depth", "scene-render-shadows")}
    assert tests == {"scene-render-depth": "greater", "scene-render-shadows": "less"}


def test_a_camera_background_is_behind_a_mesh_at_the_far_side_of_a_scene_drawn_from_a_centimeter_on():
    found = re.search(r"BACKGROUND_DEPTH = ([^;]*);", SCENE_RENDER_VERTEX_SLANG)
    assert found is not None
    near, far = 0.01, 7_000_000.0
    # A millionth short of the far side, as the vertex stage finds its depth.
    at_the_back = near * 1e-6 / (far - near)

    assert 0.0 < struct.unpack("<f", struct.pack("<f", float(found[1])))[0] < at_the_back
