# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The sharpening after the anti-aliasing gives a faint line back its contrast, leaves an even
surface as it is, and neither rings beside a hard edge nor makes a glint swell."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

import pytest

from tatolab.scene.scene_render_sharpening import MOST_BRIGHTENED, SHARPENING_FRAGMENT_SLANG, SHARPNESS

HARNESS = """
THE_FUNCTIONS
RWStructuredBuffer<float> given;
RWStructuredBuffer<float> results;
float3 lit(float light) { return seen(light * THE_COLOR, 1.0); }
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        float3 sharp = sharpened(lit(given[5 * at]), lit(given[5 * at + 1]), lit(given[5 * at + 2]),
                                 lit(given[5 * at + 3]), lit(given[5 * at + 4]), THE_SHARPNESS);
        results[at] = unseen(sharp, 1.0).x;
    }
}
"""

MAIN = """
#include <cstdio>
int main() {
    float given[] = { THE_CASES };
    float results[THE_COUNT];
    GlobalParams_0 globals;
    globals.given_0.data = given;
    globals.given_0.count = 5 * THE_COUNT;
    globals.results_0.data = results;
    globals.results_0.count = THE_COUNT;
    _evaluate(nullptr, nullptr, &globals);
    for (float one : results) std::printf("%.7g\\n", one);
    return 0;
}
"""


def sharpened(cases: "list[tuple[float, float, float, float, float]]", scratch: Path, color: str = "float3(1.0, 1.0, 1.0)") -> "list[float]":
    """The light of `color` the shader leaves for each pixel and the four beside it, evaluated on
    the CPU at an exposure of 1."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the sharpening on the CPU")
    source = SHARPENING_FRAGMENT_SLANG
    functions = source[source.index("static const float MOST_TAKEN") : source.index("float4 main(")]
    count = str(len(cases))
    (scratch / "sharpening.slang").write_text(
        HARNESS.replace("THE_FUNCTIONS", functions).replace("THE_COUNT", count).replace("THE_SHARPNESS", str(SHARPNESS)).replace("THE_COLOR", color)
    )
    translated = subprocess.run(
        [slangc, "sharpening.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "sharpening.cpp"],
        cwd=scratch, capture_output=True, text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = scratch / "sharpening.cpp"
    numbers = ", ".join(f"{float(number)!r}f" for case in cases for number in case)
    cpp.write_text(cpp.read_text() + MAIN.replace("THE_CASES", numbers).replace("THE_COUNT", count))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "sharpening", "sharpening.cpp"], cwd=scratch, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    return [float(one) for one in subprocess.run([str(scratch / "sharpening")], capture_output=True, text=True, check=True).stdout.split()]


def test_a_faint_line_keeps_more_of_its_contrast_and_an_even_surface_stays_as_it_is(tmp_path: Path):
    # A joint a pixel wide, running down, a tenth darker than the brick beside it.
    joint, brick, even, hardly_lit = sharpened(
        [(0.18, 0.18, 0.2, 0.2, 0.18), (0.2, 0.2, 0.18, 0.2, 0.2), (0.2,) * 5, (2e-7,) * 5], tmp_path
    )

    assert even == pytest.approx(0.2, rel=1e-4)
    assert hardly_lit == pytest.approx(2e-7, rel=1e-3)
    assert 1.3 < (brick - joint) / 0.02 < 4.0


def test_a_line_of_one_pure_color_is_sharpened_as_a_gray_one_is(tmp_path: Path):
    joint, brick = sharpened(
        [(0.18, 0.18, 0.2, 0.2, 0.18), (0.2, 0.2, 0.18, 0.2, 0.2)], tmp_path, "float3(1.0, 0.0, 0.0)"
    )

    assert 1.3 < (brick - joint) / 0.02 < 4.0


def test_a_hard_edge_takes_no_halo_and_a_glint_does_not_swell(tmp_path: Path):
    black_side, white_side, glint = sharpened(
        [(0.0, 0.0, 0.0, 1.0, 0.0), (1.0, 1.0, 0.0, 1.0, 1.0), (30.0, 2.0, 2.0, 2.0, 2.0)], tmp_path
    )

    assert black_side == pytest.approx(0.0, abs=1e-6)
    assert white_side == pytest.approx(1.0, rel=1e-4), "the dark beside it leaves nothing to take"
    assert glint <= 30.0 * MOST_BRIGHTENED * 1.001


def test_the_fragment_compiles(tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (tmp_path / "fragment.slang").write_text(SHARPENING_FRAGMENT_SLANG)
    run = subprocess.run(
        [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "fragment.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert run.returncode == 0, run.stderr
