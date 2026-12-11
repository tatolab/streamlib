# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The tone map keeps a camera card's video and the set's light apart: the set's light, the light
less the video, is tone mapped on the set's own share of the pixel and the video passes through
on its own. `set_and_video_mapped` and the tone curve are compiled by slangc for the CPU and
evaluated over pixels written here."""

from __future__ import annotations

import math
import shutil
import subprocess
from pathlib import Path

import pytest

from tatolab.scene.scene_render_frame_passes import SET_AND_VIDEO_MAPPED_SLANG, TONE_MAP_FRAGMENT_SLANG

#: Each pixel the test maps: its light premultiplied by its coverage, with the coverage, the video's
#: light premultiplied by its share, the video's share, the glow, the light wrap and the exposure.
Pixel = "tuple[tuple[float, float, float, float], tuple[float, float, float], float, tuple[float, float, float], tuple[float, float, float], float]"

HARNESS = """static const bool SCENE_LINEAR = false;
THE_TONE_CURVE
THE_SET_AND_VIDEO_MAPPED
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
THE_CALLS
}
"""

CPP_MAIN = """
#include <cstdio>
int main() {
    Vector<float, 4> written[THE_RESULT_COUNT];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = THE_RESULT_COUNT;
    _evaluate(nullptr, nullptr, &globals);
    for (int index = 0; index < THE_RESULT_COUNT; index++) {
        std::printf("%.9g %.9g %.9g\\n", written[index].x, written[index].y, written[index].z);
    }
    return 0;
}
"""


def tone_curve() -> str:
    """The tone map's own curve, as its fragment declares it."""
    start = TONE_MAP_FRAGMENT_SLANG.index("float3 pbr_neutral(float3 color) {")
    end = TONE_MAP_FRAGMENT_SLANG.index("\n}\n", start) + 3
    return TONE_MAP_FRAGMENT_SLANG[start:end]


def numbers(values: "tuple[float, ...]") -> str:
    return ", ".join(f"{float(value)!r}" for value in values)


def mapped(pixels: "list[Pixel]", tmp_path: Path) -> "list[tuple[float, ...]]":
    """Each of `pixels` as `set_and_video_mapped` maps it, straight."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the tone map on the CPU")
    calls = "\n".join(
        f"    results[{index}] = float4(set_and_video_mapped(float4({numbers(light)}), float3({numbers(video)}), "
        f"{float(share)!r}, float3({numbers(glow)}), float3({numbers(wrap)}), {float(exposure)!r}), 0.0);"
        for index, (light, video, share, glow, wrap, exposure) in enumerate(pixels)
    )
    source = (
        HARNESS.replace("THE_TONE_CURVE", tone_curve())
        .replace("THE_SET_AND_VIDEO_MAPPED", SET_AND_VIDEO_MAPPED_SLANG)
        .replace("THE_CALLS", calls)
    )
    (tmp_path / "mapped.slang").write_text(source)
    translated = subprocess.run(
        [slangc, "mapped.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "mapped.cpp"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "mapped.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_RESULT_COUNT", str(len(pixels))))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "mapped", "mapped.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "mapped")], capture_output=True, text=True, check=True)
    return [tuple(float(value) for value in line.split()) for line in run.stdout.splitlines()]


def pbr_neutral(color: "tuple[float, float, float]") -> "tuple[float, float, float]":
    """The Khronos PBR Neutral curve, as the tone map's own."""
    start_compression, desaturation = 0.8 - 0.04, 0.15
    darkest = min(color)
    offset = darkest - 6.25 * darkest * darkest if darkest < 0.08 else 0.04
    shifted = [channel - offset for channel in color]
    peak = max(shifted)
    if peak < start_compression:
        return (shifted[0], shifted[1], shifted[2])
    d = 1.0 - start_compression
    new_peak = 1.0 - d * d / (peak + d - start_compression)
    scaled = [channel * new_peak / peak for channel in shifted]
    g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0)
    return (scaled[0] + (new_peak - scaled[0]) * g, scaled[1] + (new_peak - scaled[1]) * g, scaled[2] + (new_peak - scaled[2]) * g)


NOTHING = (0.0, 0.0, 0.0)
#: A bright window behind a card, and the card's video in front of it.
WINDOW = (20.0, 20.0, 20.0)
ORANGE = (0.8, 0.3, 0.05)

PIXELS: "list[Pixel]" = [
    # A black card covering half of a pixel over the window.
    ((10.0, 10.0, 10.0, 1.0), NOTHING, 0.5, NOTHING, NOTHING, 1.0),
    # An orange card covering 30% of a pixel over the window.
    ((14.0 + 0.24, 14.0 + 0.09, 14.0 + 0.015, 1.0), (0.24, 0.09, 0.015), 0.3, NOTHING, NOTHING, 1.0),
    # Clear glass, covering nothing, reflecting 0.3 over a whole card whose video is 0.2.
    ((0.5, 0.5, 0.5, 1.0), (0.2, 0.2, 0.2), 1.0, NOTHING, NOTHING, 1.0),
    # No card: half covered by the set, with glow, at an exposure of 2.
    ((0.3, 0.2, 0.1, 0.5), NOTHING, 0.0, (0.05, 0.05, 0.05), NOTHING, 2.0),
    # The glass over a card leaving the window behind it less and less of the pixel.
    *(
        ((0.3 + (1.0 - share) * 0.2 + share * 20.0,) * 3 + (1.0,), ((1.0 - share) * 0.2,) * 3, 1.0 - share, NOTHING, NOTHING, 1.0)
        for share in (0.0, 0.0025, 0.005, 0.0075, 0.01, 0.02)
    ),
]


@pytest.fixture(scope="module")
def results(tmp_path_factory: pytest.TempPathFactory) -> "list[tuple[float, ...]]":
    return mapped(PIXELS, tmp_path_factory.mktemp("set_and_video_mapped"))


def test_a_black_card_edge_over_a_bright_window_comes_out_dark(results):
    edge = results[0]
    expected = tuple(0.5 * channel for channel in pbr_neutral(WINDOW))
    assert all(math.isclose(got, wanted, abs_tol=1e-4) for got, wanted in zip(edge, expected)), edge
    assert max(edge) < 0.55, "half the window's white, not white"


def test_a_card_edge_is_no_brighter_than_both_the_card_and_the_set(results):
    edge = results[1]
    window = pbr_neutral(WINDOW)
    for channel in range(3):
        assert edge[channel] <= max(ORANGE[channel], window[channel]) + 1e-4, edge
        expected = 0.7 * window[channel] + 0.3 * ORANGE[channel]
        assert math.isclose(edge[channel], expected, abs_tol=1e-4), edge


def test_clear_glass_over_a_card_keeps_its_reflection(results):
    over_the_card = results[2]
    assert all(math.isclose(channel, 0.2 + pbr_neutral((0.3, 0.3, 0.3))[0], abs_tol=1e-4) for channel in over_the_card)


def test_light_with_no_share_fades_in_over_a_card_with_no_step(results):
    fading = [mapped_pixel[0] for mapped_pixel in results[4:]]
    steps = [abs(after - before) for before, after in zip(fading, fading[1:])]
    assert max(steps) < 0.15, f"no step as the set's share runs out: {fading}"


def test_a_pixel_with_no_card_is_mapped_as_it_always_was(results):
    light, _, _, glow, _, exposure = PIXELS[3]
    straight = tuple(channel / light[3] for channel in light[:3])
    expected = pbr_neutral(tuple(s * exposure + g for s, g in zip(straight, glow)))
    assert all(math.isclose(got, wanted, abs_tol=1e-5) for got, wanted in zip(results[3], expected)), results[3]
