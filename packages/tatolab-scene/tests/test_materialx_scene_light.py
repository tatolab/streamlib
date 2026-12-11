# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light a MaterialX material's light loop reads from each of the scene's lights is the light
the color pass lights a surface with: a sphere light over its distance squared, a spot faded over
its cone's softness, a rect light its radiance times its area seen from the point over its
distance squared, from the point of its face the reflected ray finds, each in its shadow, and
nothing from a dome. `scene_light` is compiled by slangc for the CPU and evaluated over records
written here, its shadow stood in for by a constant share."""

from __future__ import annotations

import math
import shutil
import subprocess
from pathlib import Path

import pytest

from tatolab.scene.materialx_shaders import SCENE_LIGHT_SLANG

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
float4 light_texel(uint light, uint texel) { return RECORDS[light * 6u + texel]; }
float shadow_reaching(uint light, float3 world, float3 n, float3 towards_the_light, float3 light_position) {
    return THE_SHADOW;
}
THE_SCENE_LIGHT
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int light = 0; light < THE_LIGHT_COUNT; light++) {
        lightshader sent;
        scene_light(light, float3(THE_POINT), float3(THE_NORMAL), float3(THE_EYE), sent);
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


def evaluated(scene_light: str, tmp_path: Path) -> "list[tuple[tuple[float, ...], tuple[float, ...]]]":
    """What `scene_light` sends from each of `LIGHTS` to `POINT`: its intensity and direction."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the light on the CPU")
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
    (tmp_path / "scene_light.slang").write_text(source)
    translated = subprocess.run(
        [slangc, "scene_light.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "scene_light.cpp"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "scene_light.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_RESULT_COUNT", str(2 * len(LIGHTS))))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "scene_light", "scene_light.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "scene_light")], capture_output=True, text=True, check=True)
    rows = [tuple(float(value) for value in line.split()) for line in run.stdout.splitlines()]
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


def test_a_rect_light_sends_its_area_seen_from_the_point_from_where_the_reflected_ray_meets_its_face(sent):
    intensity, direction = sent[2]
    # A face 1 m by 0.5 m straight overhead, 2 m away.
    wanted = 10.0 * (1.0 * 0.5) / 4.0 * SHADOW
    assert_close(intensity, (wanted, wanted, wanted), "rect")
    # The eye's ray reflects off the floor towards (0, 2, -6), taken onto the face's near edge.
    assert_close(direction, normalized((0.0, 2.0, -0.25)), "rect direction")


def test_a_dome_sends_nothing_through_the_light_loop(sent):
    intensity, direction = sent[3]
    assert intensity == (0.0, 0.0, 0.0) and direction == (0.0, 0.0, 0.0)


def test_a_light_wholly_behind_the_side_the_eye_sees_sends_nothing(sent):
    for light, what in ((4, "sphere below"), (5, "rect below")):
        intensity, _direction = sent[light]
        assert intensity == (0.0, 0.0, 0.0), what


def test_a_rect_light_near_the_surface_sends_no_more_than_a_face_filling_its_sky(sent):
    intensity, _direction = sent[6]
    wanted = 10.0 * math.pi * SHADOW
    assert_close(intensity, (wanted, wanted, wanted), "near rect")


def test_a_sphere_light_whose_ball_rises_over_the_surface_lights_it_from_the_top_of_the_ball(sent):
    intensity, direction = sent[7]
    assert all(value > 0.0 for value in intensity), "part of its ball is above the floor"
    assert_close(direction, normalized((2.0, 0.3, 0.0)), "from the top of the ball, over the floor")
