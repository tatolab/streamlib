# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light a MaterialX material's light loop reads from each of the scene's lights is the light
the color pass lights a surface with: a sphere light over its distance squared, a spot faded over
its cone's softness, each in its shadow, and nothing from a dome or from a rect light, which light
through the environment. `scene_light` is compiled by slangc for the CPU and evaluated over records
written here, its shadow stood in for by a constant share."""

from __future__ import annotations

import math
import re
import shutil
import subprocess
from pathlib import Path

import pytest

from scene_render_stand_ins import a_scene_render, kernel_labeled
from tatolab.scene.materialx_shaders import SCENE_LIGHT_SLANG, SCENE_LIGHTS_SLANG

#: The share of every light the stand-in shadow lets through.
SHADOW = 0.5

#: The shaded point, its surface's own normal, and the eye.
POINT = (0.0, 0.0, 0.0)
NORMAL = (0.0, 1.0, 0.0)
EYE = (0.0, 1.0, 3.0)

#: Each light's record as the color pass lays it out: kind, intensity, cone cosine; color; position
#: and softness; facing; a rect or disk light's two half sides.
SPHERE = [(1.0, 40.0, -2.0, 0.0), (1.0, 0.5, 0.25, 0.0), (0.0, 2.0, 0.0, 0.0), (0.0, -1.0, 0.0, 0.0), (0, 0, 0, 0), (0, 0, 0, 0)]
SPOT_CONE = math.cos(math.radians(30.0))
SPOT = [(1.0, 40.0, SPOT_CONE, 0.0), (1.0, 1.0, 1.0, 0.0), (-1.1, 2.0, 0.0, 0.5), (0.0, -1.0, 0.0, 0.0), (0, 0, 0, 0), (0, 0, 0, 0)]
RECT = [(2.0, 10.0, -2.0, 0.0), (1.0, 1.0, 1.0, 0.0), (0.0, 2.0, 0.0, 0.0), (0.0, -1.0, 0.0, 0.0), (0.5, 0.0, 0.0, 0.0), (0.0, 0.0, 0.25, 0.0)]
# A dome's record given a position and sides, so a light loop reading it as any other light sends light.
DOME = [(4.0, 1.0, -2.0, 0.0), (1.0, 1.0, 1.0, 1.0), (0.0, 5.0, 0.0, 0.0), (0.0, -1.0, 0.0, 0.0), (1.0, 0.0, 0.0, 0.0), (0.0, 0.0, 1.0, 0.0)]
# A sphere and a rect light under the floor, which the eye sees from above.
SPHERE_BELOW = [(1.0, 40.0, -2.0, 0.0), (1.0, 1.0, 1.0, 0.0), (0.0, -2.0, 0.0, 0.0), (0.0, 1.0, 0.0, 0.0), (0, 0, 0, 0), (0, 0, 0, 0)]
RECT_BELOW = [(2.0, 10.0, -2.0, 0.0), (1.0, 1.0, 1.0, 0.0), (0.0, -2.0, 0.0, 0.0), (0.0, 1.0, 0.0, 0.0), (0.5, 0.0, 0.0, 0.0), (0.0, 0.0, 0.25, 0.0)]
# A rect light 5 cm over the floor, nearer than its own size.
RECT_NEAR = [(2.0, 10.0, -2.0, 0.0), (1.0, 1.0, 1.0, 0.0), (0.0, 0.05, 0.0, 0.0), (0.0, -1.0, 0.0, 0.0), (0.5, 0.0, 0.0, 0.0), (0.0, 0.0, 0.25, 0.0)]
# A ball of radius 0.5 whose center is 0.2 under the floor's plane, its top above it.
SPHERE_RISING = [(1.0, 40.0, -2.0, 0.5), (1.0, 1.0, 1.0, 0.0), (2.0, -0.2, 0.0, 0.0), (0.0, -1.0, 0.0, 0.0), (0, 0, 0, 0), (0, 0, 0, 0)]
LIGHTS = [SPHERE, SPOT, RECT, DOME, SPHERE_BELOW, RECT_BELOW, RECT_NEAR, SPHERE_RISING]

HARNESS = """struct lightshader { float3 intensity; float3 direction; };
#define M_PI 3.1415926535897932
static const float4 RECORDS[THE_TEXEL_COUNT] = { THE_RECORDS };
interface LightRecords { static float4 texel(uint light, uint texel); }
struct Lights : LightRecords { static float4 texel(uint light, uint texel) { return RECORDS[light * 6u + texel]; } }
float shadow_reaching(uint light, float3 world, float3 n, float3 towards_the_light, float3 light_position) {
    return THE_SHADOW;
}
THE_SCENE_LIGHT
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int light = 0; light < THE_LIGHT_COUNT; light++) {
        lightshader sent;
        scene_light<Lights>(light, float3(THE_POINT), float3(THE_NORMAL), float3(THE_EYE), sent);
        results[2 * light] = float4(sent.intensity, 0.0);
        results[2 * light + 1] = float4(sent.direction, 0.0);
    }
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


def numbers(values: "tuple[float, ...]") -> str:
    return ", ".join(f"{float(value)!r}" for value in values)


def rows_of(source: str, count: int, tmp_path: Path) -> "list[tuple[float, ...]]":
    """What the compute stage `source` writes, `count` rows of it, evaluated on the CPU."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the light on the CPU")
    (tmp_path / "scene_light.slang").write_text(source)
    translated = subprocess.run(
        [slangc, "scene_light.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "scene_light.cpp"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "scene_light.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_RESULT_COUNT", str(count)))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "scene_light", "scene_light.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "scene_light")], capture_output=True, text=True, check=True)
    return [tuple(float(value) for value in line.split()) for line in run.stdout.splitlines()]


def evaluated(scene_light: str, tmp_path: Path) -> "list[tuple[tuple[float, ...], tuple[float, ...]]]":
    """What `scene_light` sends from each of `LIGHTS` to `POINT`: its intensity and direction."""
    records = ", ".join(f"float4({numbers(texel)})" for light in LIGHTS for texel in light)
    source = (
        HARNESS.replace("THE_TEXEL_COUNT", str(6 * len(LIGHTS)))
        .replace("THE_RECORDS", records)
        .replace("THE_SHADOW", repr(SHADOW))
        .replace("THE_SCENE_LIGHT", scene_light)
        .replace("THE_LIGHT_COUNT", str(len(LIGHTS)))
        .replace("THE_POINT", numbers(POINT))
        .replace("THE_NORMAL", numbers(NORMAL))
        .replace("THE_EYE", numbers(EYE))
    )
    rows = rows_of(source, 2 * len(LIGHTS), tmp_path)
    return [(rows[2 * light], rows[2 * light + 1]) for light in range(len(LIGHTS))]


def normalized(vector: "tuple[float, ...]") -> "tuple[float, ...]":
    length = math.sqrt(sum(value * value for value in vector))
    return tuple(value / length for value in vector)


def smoothstep(low: float, high: float, x: float) -> float:
    t = min(max((x - low) / (high - low), 0.0), 1.0)
    return t * t * (3.0 - 2.0 * t)


def assert_close(got: "tuple[float, ...]", wanted: "tuple[float, ...]", what: str) -> None:
    assert all(math.isclose(g, w, rel_tol=1e-4, abs_tol=1e-6) for g, w in zip(got, wanted)), f"{what}: {got} != {wanted}"


@pytest.fixture(scope="module")
def sent(tmp_path_factory: pytest.TempPathFactory) -> "list[tuple[tuple[float, ...], tuple[float, ...]]]":
    return evaluated(SCENE_LIGHT_SLANG, tmp_path_factory.mktemp("scene_light"))


def test_a_sphere_light_falls_off_with_its_distance_squared_in_its_shadow(sent):
    intensity, direction = sent[0]
    # 40 at 2 m away, its color (1, 0.5, 0.25), half of it let through.
    assert_close(intensity, (40.0 / 4.0 * SHADOW, 40.0 / 4.0 * 0.5 * SHADOW, 40.0 / 4.0 * 0.25 * SHADOW), "sphere")
    assert_close(direction, (0.0, 1.0, 0.0), "sphere direction")


def test_a_spot_fades_over_its_cone_s_softness_as_the_color_pass_fades_it(sent):
    intensity, direction = sent[1]
    to_light = (-1.1, 2.0, 0.0)
    distance_squared = sum(value * value for value in to_light)
    l = normalized(to_light)
    fade = max((1.0 - SPOT_CONE) * 0.5, 1e-4)
    share = smoothstep(SPOT_CONE, SPOT_CONE + fade, l[1])
    assert 0.0 < share < 1.0, "the point lies in the cone's soft edge"
    wanted = 40.0 / distance_squared * share * SHADOW
    assert_close(intensity, (wanted, wanted, wanted), "spot")
    assert_close(direction, l, "spot direction")


def test_a_rect_light_sends_nothing_through_the_light_loop(sent):
    for light, what in ((2, "rect overhead"), (5, "rect below"), (6, "rect near")):
        intensity, _direction = sent[light]
        assert intensity == (0.0, 0.0, 0.0), what


def test_a_dome_sends_nothing_through_the_light_loop(sent):
    intensity, direction = sent[3]
    assert intensity == (0.0, 0.0, 0.0) and direction == (0.0, 0.0, 0.0)


def test_a_sphere_light_wholly_behind_the_side_the_eye_sees_sends_nothing(sent):
    intensity, _direction = sent[4]
    assert intensity == (0.0, 0.0, 0.0)


def test_a_sphere_light_whose_ball_rises_over_the_surface_lights_it_from_the_top_of_the_ball(sent):
    intensity, direction = sent[7]
    assert all(value > 0.0 for value in intensity), "part of its ball is above the floor"
    assert_close(direction, normalized((2.0, 0.3, 0.0)), "from the top of the ball, over the floor")


#: The loop over the lights, each light standing in for what it sends by its own number, and by 1
#: where it is read from the lights at hand and 2 from the texture.
LOOP_HARNESS = """struct lightshader { float3 intensity; float3 direction; };
struct Seen { uint light_count; uint flags; float3 forward; };
static const Seen view = { THE_LIGHT_COUNT, 0u, float3(0.0, 0.0, -1.0) };
static const uint FLAG_Z_UP = 1u;
static const uint MOST_LIGHTS_AT_HAND = 64u;
static const bool LIGHTS_PAST_THOSE_AT_HAND = THE_LIGHT_COUNT > 64u;
static const bool THE_LIGHTS_LIGHT = true;
static const uint shining_from_a_point_0 = THE_FIRSTu;
static const uint shining_from_a_point_1 = THE_RESTu;
interface LightRecords { static float from(); }
struct LightsAtHand : LightRecords { static float from() { return 1.0; } }
struct LightsInTheTexture : LightRecords { static float from() { return 2.0; } }
void scene_light<Records : LightRecords>(int index, float3 position, float3 surface_normal, float3 eye, out lightshader result) {
    result.intensity = float3(float(index), Records::from(), 0.0);
    result.direction = surface_normal;
}
THE_LOOP
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    int count = numActiveLightSources();
    results[0] = float4(float(count), 0.0, 0.0, 0.0);
    for (int index = 0; index < count; index++) {
        lightshader sent;
        light_reaching(index, float3(0.0), float3(0.0, 1.0, 0.0), float3(0.0), sent);
        results[1 + index] = float4(sent.intensity, 0.0);
    }
}
"""

#: What lands on a surface that waits for its own kernel, by the loop its shader holds.
WAITING_HARNESS = LOOP_HARNESS[: LOOP_HARNESS.index("[numthreads")] + """
static const float PI = 1.0;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    float3 light = float3(0.0), position = float3(0.0), surface_normal = float3(0.0, 1.0, 0.0), n = surface_normal;
    float metal = 0.0;
    THE_WAITING_LOOP
    results[0] = float4(light, 0.0);
}
"""


@pytest.mark.parametrize(
    ("light_count", "from_a_point", "wanted"),
    [
        (63, [2, 31, 32, 62], [(2, 1), (31, 1), (32, 1), (62, 1)]),
        (5, [], []),
        (66, [0, 63], [(0, 1), (63, 1), (64, 2), (65, 2)]),
        (65, [], [(64, 2)]),
    ],
    ids=["at hand", "faces and domes alone", "past those at hand", "faces at hand and one past them"],
)
def test_the_loop_takes_each_light_that_shines_from_a_point_once(
    light_count: int, from_a_point: "list[int]", wanted: "list[tuple[int, int]]", tmp_path: Path
) -> None:
    loop = SCENE_LIGHTS_SLANG.removeprefix(SCENE_LIGHT_SLANG)
    source = (
        LOOP_HARNESS.replace("THE_LIGHT_COUNT", f"{light_count}u")
        .replace("THE_FIRST", str(sum(1 << place for place in from_a_point if place < 32)))
        .replace("THE_REST", str(sum(1 << (place - 32) for place in from_a_point if place >= 32)))
        .replace("THE_LOOP", loop)
    )

    (count, *_), *met = rows_of(source, 1 + len(wanted), tmp_path)

    assert count == len(wanted)
    assert [(light, read_from) for light, read_from, _ in met] == wanted


def test_a_surface_waiting_for_its_own_kernel_is_lit_by_each_light_once(tmp_path: Path) -> None:
    _, ctx, _, _, _ = a_scene_render()
    fragment = kernel_labeled(ctx, "scene-render-matte").arguments["fragment_source"]
    waiting = re.search(r"[^\n]*\n    for \(int index = 0;.*?\n    \}", fragment, re.S)
    assert waiting is not None
    source = (
        WAITING_HARNESS.replace("THE_WAITING_LOOP", waiting[0].replace("view.eye", "position"))
        .replace("THE_LIGHT_COUNT", "63u")
        .replace("THE_FIRST", str(1 << 2))
        .replace("THE_REST", str(1 << 8 | 1 << 30))
        .replace("THE_LOOP", SCENE_LIGHTS_SLANG.removeprefix(SCENE_LIGHT_SLANG))
    )

    # Each of the three sends its number, and 1 for having been met.
    assert rows_of(source, 1, tmp_path) == [(2.0 + 40.0 + 62.0, 3.0, 0.0)]
