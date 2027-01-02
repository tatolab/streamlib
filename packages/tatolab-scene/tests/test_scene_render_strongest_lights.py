# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Where a ray meets a surface, the strongest lights and one standing for the others land what all of the
scene's lights do: exactly where there are few, and on average, each time not far off, where there are
many. Compiled by slangc for the CPU and evaluated over records written here."""

from __future__ import annotations

import math
import random
import shutil
import subprocess
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest
from tatolab.scene.scene_render_area_lights import AREA_LIGHT_FACES_SLANG
from tatolab.scene.scene_render_area_lights_reaching import AREA_LIGHTS_REACHING_SLANG
from tatolab.scene.scene_render_lights_at_hand import MOST_LIGHTS_AT_HAND, _laid_out
from tatolab.scene.scene_render_strongest_lights import STRONGEST_LIGHTS_SLANG
from tatolab.scene.scene_render_traced_shadow_shaders import PICKING_A_LIGHT_SLANG
from test_materialx_area_lights import (
    DISK,
    FACING_AWAY,
    HARNESS,
    IN_A_CONE,
    ON_A_LIVE_SCREEN,
    OVERHEAD,
    RISING,
    UNDER_THE_FLOOR,
    WITH_AN_IMAGE,
    a_light,
    without_its_textures,
)

#: How many numbers from 0 to 1, evenly apart, pick the light that stands for the others.
PICKS = 65536
A_SPHERE = [(1.0, 2.0, -2.0, 0.1), (1.0, 1.0, 1.0, 0.0), (0.0, 1.0, 0.0, 0.0), (0.0, -1.0, 0.0, 1.0), *[(0.0,) * 4] * 3]

EVALUATE = """
static float frame;
struct lightshader { float3 intensity; float3 direction; };
void scene_light<Records : LightRecords>(int light, float3 p, float3 n, float3 eye, out lightshader result) {
    float3 towards = Records::texel(light, 2u).xyz - p;
    result.direction = normalize(towards);
    result.intensity = Records::texel(light, 1u).rgb * Records::texel(light, 0u).y / dot(towards, towards);
}
static const float4 WEIGHED_BY[] = { THE_WEIGHED };
float4 center_and_reach_at_hand(uint light) { return WEIGHED_BY[light * 2u]; }
float4 sent_and_cone_at_hand(uint light) { return WEIGHED_BY[light * 2u + 1u]; }
static const uint shining_from_a_point_0 = THE_FIRST_POINTSu;
static const uint shining_from_a_point_1 = THE_OTHER_POINTSu;
THE_PICKING
THE_STRONGEST
PickedLight none_met(float number) {
    PickedLight picked;
    picked.sent = picked.color = float3(0.0, 0.0, 0.0);
    picked.weight = 0.0;
    picked.number = number;
    picked.light = 0u;
    return picked;
}
// What all the lights land; what those met do on average; and how far off they are, and how many times
// they land nothing although some do.
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    view.light_count = THE_LIGHT_COUNTu;
    view.first_light_texel = 0u;
    records = 0;
    frame = 0.0;
    float3 p = float3(0.0, 0.0, 0.0);
    float3 n = float3(0.0, 1.0, 0.0);
    area_lights_reach(p, n);
    float3 t1, t2;
    fitted_frame(n, n, t1, t2);
    PickedLight all_met = none_met(0.5);
    for (uint light = 0u; light < view.light_count; light++) {
        if (shines_from_a_face(light_texel(light, 0u))) meet(all_met, light, scattered_of_a_face<LightsInTheTexture>(light, p, n, t1, t2));
        else meet_from_afar<LightsInTheTexture>(light, p, n, all_met);
    }
    float3 average = float3(0.0, 0.0, 0.0);
    float off_squared = 0.0;
    for (uint pick = 0u; pick < THE_PICKSu; pick++) {
        PickedLight picked = none_met(0.5);
        meet_the_lights(p, n, (float(pick) + 0.5) / float(THE_PICKSu), picked);
        average += picked.sent / float(THE_PICKSu);
        float off = picked.weight - all_met.weight;
        off_squared += off * off / float(THE_PICKSu);
    }
    results[0] = float4(all_met.sent, 0.0);
    results[1] = float4(average, 0.0);
    results[2] = float4(sqrt(off_squared) / max(all_met.weight, 1e-9), 0.0, 0.0, 0.0);
}
"""

CPP_MAIN = """
#include <cstdio>
int main() {
    Vector<float, 4> written[3];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = 3;
    _evaluate(nullptr, nullptr, &globals);
    for (int at = 0; at < 3; at++) std::printf("%.9g %.9g %.9g\\n", written[at].x, written[at].y, written[at].z);
    return 0;
}
"""


def landed(lights: "list[Any]", tmp_path: Path, most_at_hand: int = 64) -> "tuple[list[float], list[float], float]":
    """What `lights` land on a floor, what those met do on average, and how far off one pick is, as a
    share of it."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the lights on the CPU")

    def texels(numbers: Any) -> str:
        return ", ".join(f"float4({', '.join(repr(float(number)) for number in texel)})" for texel in numbers)

    flat = [texel for light in lights for texel in light]
    held = _laid_out(SimpleNamespace(records=numpy.array(flat, "<f4").tobytes(), lights=lights, first_light_texel=0))
    numbers = numpy.frombuffer(held, "<f4").reshape(-1, 4)
    points = numbers[:2].view("<u4")[:, 3]
    weighed = numbers[2:].reshape(MOST_LIGHTS_AT_HAND, -1, 4)[:, -2:].reshape(-1, 4)
    declared = HARNESS[: HARNESS.index("// What a surface scattering")]
    source = (declared + EVALUATE).replace("THE_RECORDS", texels(flat)).replace("THE_MOST_AT_HAND", str(most_at_hand))
    for name, held in (
        ("THE_WEIGHED", texels(weighed)),
        ("THE_FIRST_POINTS", str(points[0] & ((1 << min(most_at_hand, 32)) - 1))),
        ("THE_OTHER_POINTS", str(points[1] if most_at_hand > 32 else 0)),
        ("THE_LIGHT_COUNT", str(len(lights))),
        ("THE_PICKS", str(PICKS)),
        ("THE_AREA_LIGHTS", without_its_textures(AREA_LIGHT_FACES_SLANG)),
        ("THE_REACHING", AREA_LIGHTS_REACHING_SLANG),
        ("THE_PICKING", PICKING_A_LIGHT_SLANG),
        ("THE_STRONGEST", STRONGEST_LIGHTS_SLANG),
    ):
        source = source.replace(name, held)
    (tmp_path / "lights.slang").write_text(source)
    translate = [slangc, "lights.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "lights.cpp"]
    translated = subprocess.run(translate, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    with (tmp_path / "lights.cpp").open("a") as cpp:
        cpp.write(CPP_MAIN)
    built = subprocess.run([compiler, "-std=c++17", "-O1", "-w", "-o", "lights", "lights.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "lights")], capture_output=True, text=True, check=True)
    every, average, off = [[float(number) for number in line.split()] for line in run.stdout.splitlines()]
    return every, average, off[0]


@pytest.mark.parametrize(
    "lights",
    [
        [OVERHEAD],
        [OVERHEAD, WITH_AN_IMAGE, DISK, RISING, IN_A_CONE],
        [UNDER_THE_FLOOR, OVERHEAD, FACING_AWAY, A_SPHERE, RISING, UNDER_THE_FLOOR, ON_A_LIVE_SCREEN, A_SPHERE],
        [UNDER_THE_FLOOR, FACING_AWAY],
    ],
    ids=["one", "five, one of them under the horizon in part", "among others that land nothing", "none that lands"],
)
def test_few_lights_land_all_they_send_whichever_is_picked(lights: "list[Any]", tmp_path: Path) -> None:
    every, average, off = landed(lights, tmp_path)
    assert average == pytest.approx(every, rel=2e-3, abs=1e-9)
    assert off < 1e-4


def a_street(signs: int) -> "list[Any]":
    """Signs of every size, color and brightness, over and along a floor, each facing some way of its own."""
    chance = random.Random(7)
    lights = []
    for _ in range(signs):
        around, tilt = chance.uniform(0.0, 2.0 * math.pi), chance.uniform(-0.6, 0.4)
        facing = (math.cos(around) * math.cos(tilt), math.sin(tilt), math.sin(around) * math.cos(tilt))
        across = (-math.sin(around), 0.0, math.cos(around))
        up = (
            across[1] * facing[2] - across[2] * facing[1],
            across[2] * facing[0] - across[0] * facing[2],
            across[0] * facing[1] - across[1] * facing[0],
        )
        # Mostly in front of the floor's point, as far off as a street is wide or long.
        apart, aside = chance.uniform(2.0, 25.0), chance.uniform(-4.0, 4.0)
        center = (-facing[0] * apart + across[0] * aside, chance.uniform(0.1, 9.0), -facing[2] * apart + across[2] * aside)
        wide, high = chance.uniform(0.1, 2.0), chance.uniform(0.05, 1.0)
        sent = (chance.uniform(1.0, 20.0), *(chance.uniform(0.05, 1.0) for _ in range(3)))
        kind = chance.choice((2.0, 2.0, 3.0))
        lights.append(a_light(kind, center, facing, [wide * each for each in across], [high * each for each in up], sent=sent))
    return lights


@pytest.mark.parametrize("most_at_hand", [64, 16], ids=["at hand", "some past those at hand"])
def test_many_lights_land_on_average_all_they_send_and_seldom_far_from_it(most_at_hand: int, tmp_path: Path) -> None:
    every, average, off = landed(a_street(48), tmp_path, most_at_hand)
    assert all(number > 0.0 for number in every)
    assert average == pytest.approx(every, rel=3e-3)
    assert 0.0 < off < 0.15
