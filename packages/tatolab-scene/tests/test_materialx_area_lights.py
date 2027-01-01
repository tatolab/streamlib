# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A rect or disk light reaches a MaterialX material whole: what `area_lights_reaching` adds to its
environment is, for a surface that scatters and reflects alike, what a loop over the lights adding
each face's light lights it with. Both are compiled by
slangc for the CPU and evaluated over records written here, with a constant for the fitted
table's matrix, for a rect light's image and for the shadow. A light standing on a surface whose
glow is a live picture sends that picture's colors in place of its own."""

from __future__ import annotations

import math
import re
import shutil
import subprocess
from pathlib import Path
from typing import Any

import numpy
import pytest

from tatolab.scene.materialx_shaders import AREA_LIGHTS_REACHING_SLANG
from tatolab.scene.scene_render_area_lights import AREA_LIGHT_FACES_SLANG
from tatolab.scene.scene_render_lights_at_hand import as_points

NO_CONE = -2.0


def a_light(kind: float, center, facing, across, up, cone: float = NO_CONE, image: bool = False, stands_on: "tuple[float, float]" = (0.0, 0.0), sent=(10.0, 1.0, 0.5, 0.25), mirrored: float = 1.0) -> "list[tuple[float, ...]]":
    """A rect (2) or disk (3) light's record as the drawing's textures lay it out."""
    return [
        (kind, sent[0], cone, 0.5),
        (*sent[1:], 0.0),
        (*center, 0.3),
        (*facing, 1.0),
        (*across, 0.0),
        (*up, mirrored),
        (0.0, stands_on[0], 1.0 if image else 0.0, stands_on[1]),
    ]


# Each face's half sides cross to its +Z, which it shines away from.
DOWN = (0.0, -1.0, 0.0)
OVERHEAD = a_light(2.0, (0.2, 2.0, 0.1), DOWN, (0.5, 0.0, 0.0), (0.0, 0.0, -0.25))
WITH_AN_IMAGE = a_light(2.0, (0.2, 1.0, 0.1), DOWN, (0.5, 0.0, 0.0), (0.0, 0.0, -0.25), image=True)
DISK = a_light(3.0, (-0.5, 1.0, 0.0), DOWN, (0.4, 0.0, 0.0), (0.0, 0.0, -0.4))
# A wall light half under the floor's horizon.
RISING = a_light(2.0, (0.0, 0.1, -2.0), (0.0, 0.0, 1.0), (-1.0, 0.0, 0.0), (0.0, 1.0, 0.0))
IN_A_CONE = a_light(2.0, (0.6, 1.0, 0.0), DOWN, (0.1, 0.0, 0.0), (0.0, 0.0, -0.1), cone=math.cos(math.radians(40.0)))
UNDER_THE_FLOOR = a_light(2.0, (0.0, -1.0, 0.0), (0.0, 1.0, 0.0), (0.5, 0.0, 0.0), (0.0, 0.0, 0.5))
FACING_AWAY = a_light(2.0, (0.0, 1.0, 0.0), (0.0, 1.0, 0.0), (0.5, 0.0, 0.0), (0.0, 0.0, 0.5))
# Wholly under the flat floor's horizon, and over that of the normal a normal map bends towards it.
UNDER_THE_FLAT_HORIZON = a_light(2.0, (2.0, -0.1, 0.0), (-1.0, 0.0, 0.0), (0.0, 0.0, -0.5), (0.0, 0.05, 0.0))
# Standing on the surface of the material whose glow the live picture is, three times as bright as the
# surface's own, on one no picture is wired to, and sending from the first what the picture does.
LIVE_MATERIAL = 1501.0
_OVER_A_SCREEN = ((0.2, 2.0, 0.1), DOWN, (0.5, 0.0, 0.0), (0.0, 0.0, -0.25))
_A_FAR_FACE = ((1.0, 9.0, 0.4), DOWN, (0.5, 0.0, 0.0), (0.0, 0.0, -0.5))
ON_A_LIVE_SCREEN = a_light(2.0, *_OVER_A_SCREEN, stands_on=(3.0, LIVE_MATERIAL))
ON_A_STILL_SCREEN = a_light(2.0, *_OVER_A_SCREEN, stands_on=(3.0, LIVE_MATERIAL + 1.0))
SENDING_THE_PICTURE = a_light(2.0, *_OVER_A_SCREEN, sent=(3.0, 0.2, 0.9, 0.4))
A_SPHERE = [(1.0, 10.0, NO_CONE, 0.1), (1.0, 1.0, 1.0, 0.0), (0.0, 1.0, 0.0, 0.0), (*DOWN, 1.0), *[(0.0,) * 4] * 3]
FAR_OVERHEAD = a_light(2.0, *_A_FAR_FACE)
FAR_DISK = a_light(3.0, (-3.0, 7.0, 1.0), DOWN, (0.4, 0.0, 0.0), (0.0, 0.0, -0.4))
FAR_AND_UPRIGHT = a_light(2.0, (0.0, 3.0, -9.0), (0.0, 0.0, 1.0), (-0.5, 0.0, 0.0), (0.0, 0.5, 0.0))
# Far off on a live screen, in a cone, across the horizon, and facing away.
FAR_ON_A_LIVE_SCREEN = a_light(2.0, *_A_FAR_FACE, stands_on=(3.0, LIVE_MATERIAL))
FAR_IN_A_CONE = a_light(2.0, *_A_FAR_FACE, cone=math.cos(math.radians(40.0)))
FAR_ACROSS_THE_HORIZON = a_light(2.0, (0.0, 0.1, -9.0), (0.0, 0.0, 1.0), (-0.5, 0.0, 0.0), (0.0, 0.5, 0.0))
FAR_FACING_AWAY = a_light(2.0, (1.0, 9.0, 0.4), (0.0, 1.0, 0.0), (0.5, 0.0, 0.0), (0.0, 0.0, 0.5))

SCENES = {
    "overhead": [OVERHEAD],
    "with an image": [WITH_AN_IMAGE],
    "on a live screen": [ON_A_LIVE_SCREEN],
    "disk": [DISK],
    "rising over the horizon": [RISING],
    "under the flat surface's horizon alone": [UNDER_THE_FLAT_HORIZON],
    "in a cone's soft edge": [IN_A_CONE],
    "under the floor or facing away, beside a sphere": [UNDER_THE_FLOOR, A_SPHERE, FACING_AWAY],
    "far off": [FAR_OVERHEAD, FAR_DISK, FAR_AND_UPRIGHT, OVERHEAD],
    "far off, but not as good as one point alone": [
        FAR_ON_A_LIVE_SCREEN, FAR_IN_A_CONE, FAR_ACROSS_THE_HORIZON, FAR_FACING_AWAY, OVERHEAD,
    ],
    "more than are kept between closures": [A_SPHERE, *[OVERHEAD, DISK, RISING] * 12],
}
DARK = ("under the floor or facing away, beside a sphere",)

HARNESS = """
static const float PI = 3.14159265358979;
static const uint TEXELS_PER_LIGHT = 7u;
struct View { uint light_count; uint first_light_texel; };
static View view;
static int records;
static const float4 RECORDS[] = { THE_RECORDS };
static const float4 AS_POINTS[] = { THE_FAR_TEXELS };
float4 as_a_point(uint light, uint texel) { return AS_POINTS[light * 3u + texel]; }
float4 texel_of(int data, uint index) { return RECORDS[index]; }
float4 light_texel(uint light, uint texel) { return RECORDS[light * TEXELS_PER_LIGHT + texel]; }
static const uint MOST_LIGHTS_AT_HAND = THE_MOST_AT_HANDu;
static const bool LIGHTS_PAST_THOSE_AT_HAND = true;
static const bool DISK_LIGHTS = true;
interface LightRecords { static float4 texel(uint light, uint texel); }
struct LightsAtHand : LightRecords {
    static float4 texel(uint light, uint texel) { return light < MOST_LIGHTS_AT_HAND ? light_texel(light, texel) : float4(0.0, 0.0, 0.0, 0.0); }
}
struct LightsInTheTexture : LightRecords {
    static float4 texel(uint light, uint texel) { return light_texel(light, texel); }
}
struct Constant {
    float4 texel;
    float4 SampleLevel(float2 at, float level) { return texel; }
    // The third slot's mark names the live material, and the first two others.
    float4 Load(int3 at) {
        if (all(at == int3(66, 0, 0))) return float4(477.0, 1.0, 0.0, 0.0);
        return at.x < 66 && at.y == 0 ? float4(3.0, 0.0, 0.0, 0.0) : float4(0.0, 0.0, 0.0, 0.0);
    }
};
static Constant area_light_table;
// The first light alone has no view in the shadow atlas.
struct ShadowViews { int unread; };
static ShadowViews shadow_views;
float4 texel_of(ShadowViews views, uint light) { return float4(light == 0u ? -1.0 : 0.0, 0.0, 0.0, 0.0); }
float3 light_image_color(float3 c, float3 a, float3 u, uint image, bool srgb) { return float3(0.5, 0.25, 0.125); }
float3 live_light_color(float3 c, float3 a, float3 u, int slot) { return slot == 2 ? float3(0.2, 0.9, 0.4) : float3(0.0, 0.0, 0.0); }
float shadow_reaching(uint light, float3 world, float3 n, float3 towards_the_light, float3 light_position) { return 0.5; }
THE_AREA_LIGHTS
THE_REACHING
// What a surface scattering `diffuse` and reflecting `mirrored` sends the eye of one face's light.
float3 reflected(uint light, bool disk, float3 p, float3 n, float3 v, float3 radiance, float3 diffuse, float3 mirrored) {
    float3 t1, t2;
    fitted_frame(n, v, t1, t2);
    FaceSeen face = face_seen<LightsInTheTexture>(light, disk, p, t1, t2, n);
    return radiance * (diffuse * light_off(face, SCATTERED) + mirrored * light_off(face, mirrored_by(0.4, saturate(dot(n, v)))));
}
RWStructuredBuffer<float4> results;
// Which of the first 24 lights scatter off the surface as points.
static uint added_as_points;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    view.light_count = THE_LIGHT_COUNTu;
    view.first_light_texel = 0u;
    records = 0;
    area_light_table.texel = float4(1.3, 0.2, -0.15, 0.9);
    float3 p = float3(0.0, 0.0, 0.0);
    float3 surface_normal = float3(0.0, 1.0, 0.0);
    float3 n = normalize(float3(0.1, 1.0, 0.05));
    float3 eye = float3(0.0, 1.0, 3.0);
    float3 v = normalize(eye - p);
    float3 diffuse = float3(0.4, 0.5, 0.6);
    float3 mirrored = float3(0.13, 0.12, 0.11);
    // What a GPU's register may hold before anything is written there.
    traced_shares[0] = traced_shares[1] = asfloat(uint3(0x7fc00000u, 0x7fc00000u, 0x7fc00000u));
    area_lights_reach(p, surface_normal);
    reflections_found = THE_REFLECTIONS_FOUND;
    if (THE_FACES_TRACED != NO_FACE_TRACED) {
        traced_faces = THE_FACES_TRACED;
        traced_shares[0] = float3(0.9, 0.8, 0.7);
        traced_shares[1] = float3(0.3, 0.2, 0.1);
    }
    // Closures mirror one after another: one as rough as the last, after one rougher and one seen
    // from the mirrored way.
    float3 others = area_lights_reaching(n, v, 0.7) + area_lights_reaching(n, reflect(-v, n), 0.4);
    results[0] = float4(diffuse * area_lights_reaching(n, n, -1.0)
                        + area_lights_reaching(n, v, 0.4) * 0.25 * mirrored
                        + area_lights_reaching(n, v, 0.4) * 0.75 * mirrored + 0.0 * others, 0.0);
    float3 as_points_x, as_points_y;
    float3 as_points = float3(0.0, 0.0, 0.0);
    fitted_frame(n, n, as_points_x, as_points_y);
    it_mirrors = false;
    added_as_points = points_added(0u, taken_by(float3x3(as_points_x, as_points_y, n), SCATTERED), as_points) & 0xffffffu;
    float3 color = float3(0.0, 0.0, 0.0);
    for (uint light = 0u; light < view.light_count; light++) {
        float4 kind = light_texel(light, 0u);
        if (kind.x < 1.5) continue;
        if (face_cannot_land<LightsInTheTexture>(light, kind.x > 2.5, p, n)) continue;
        float4 position_and_softness = light_texel(light, 2u);
        float3 l = normalize(position_and_softness.xyz - p);
        float3 radiance = face_radiance<LightsInTheTexture>(light);
        bool traced = traced_faces == EVERY_FACE_TRACED || (traced_faces == THE_REST_TRACED && light == 0u);
        float3 scattered_left = traced ? traced_shares[0] : float3(0.5, 0.5, 0.5);
        float3 mirrored_left = traced ? traced_shares[1] : float3(0.5, 0.5, 0.5);
        if (kind.z > -1.5) {
            float fade = max((1.0 - kind.z) * position_and_softness.w, 1e-4);
            radiance *= smoothstep(kind.z, kind.z + fade, dot(-l, light_texel(light, 3u).xyz));
        }
        color += reflected(light, kind.x > 2.5, p, n, v, radiance, diffuse * scattered_left, mirrored * mirrored_left);
    }
    results[1] = float4(color, 0.0);
    results[2] = float4(float(added_as_points), 0.0, 0.0, 0.0);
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


def without_its_textures(area_lights: str) -> str:
    """`area_lights` without its table's declaration or its read of a rect light's image."""
    without_the_table, tables = re.subn(r"\[\[vk::binding\([^\n]*\)\]\] Sampler2D area_light_table;\n", "", area_lights)
    without_the_image, images = re.subn(r"float3 li\w+_color\(.*?\n\}\n", "", without_the_table, flags=re.S)
    assert (tables, images) == (1, 2)
    return without_the_image


def lit_by(lights: "list[Any]", tmp_path: Path, most_at_hand: int = 64, traced: str = "NO_FACE_TRACED", reflections_found: float = 0.0) -> "tuple[list[float], list[float]]":
    """What `lights` light the material with, through `area_lights_reaching` and added up one by one."""
    through_materialx, added_up, _ = lit_and_found_far(lights, tmp_path, most_at_hand, traced, reflections_found)
    return through_materialx, added_up


def lit_and_found_far(
    lights: "list[Any]", tmp_path: Path, most_at_hand: int, traced: str, reflections_found: float
) -> "tuple[list[float], list[float], list[int]]":
    """What `lit_by` gives, and which of `lights` it scattered as points."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the lights on the CPU")
    records = ", ".join(f"float4({', '.join(repr(float(number)) for number in texel)})" for light in lights for texel in light)
    far = as_points(numpy.array(lights, dtype="<f4")).reshape(-1, 4).astype(float)
    (tmp_path / "faces.slang").write_text(
        HARNESS.replace("THE_RECORDS", records)
        .replace("THE_FAR_TEXELS", ", ".join(f"float4({', '.join(map(repr, texel))})" for texel in far.tolist()))
        .replace("THE_MOST_AT_HAND", str(most_at_hand))
        .replace("THE_FACES_TRACED", traced)
        .replace("THE_REFLECTIONS_FOUND", repr(reflections_found))
        .replace("THE_LIGHT_COUNT", str(len(lights)))
        .replace("THE_AREA_LIGHTS", without_its_textures(AREA_LIGHT_FACES_SLANG))
        .replace("THE_REACHING", AREA_LIGHTS_REACHING_SLANG)
    )
    translated = subprocess.run(
        [slangc, "faces.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "faces.cpp"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "faces.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN)
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "faces", "faces.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "faces")], capture_output=True, text=True, check=True)
    through_materialx, added_up, far_bits = [[float(number) for number in line.split()] for line in run.stdout.splitlines()]
    return through_materialx, added_up, [light for light in range(len(lights)) if int(far_bits[0]) >> light & 1]


@pytest.mark.parametrize("most_at_hand", [2, 64])
@pytest.mark.parametrize("scene", SCENES)
def test_the_faces_light_a_materialx_material_with_all_they_send(scene: str, most_at_hand: int, tmp_path: Path) -> None:
    through_materialx, added_up = lit_by(SCENES[scene], tmp_path, most_at_hand)
    assert through_materialx == pytest.approx(added_up, rel=1e-5, abs=1e-7)
    assert all(number > 0.0 for number in added_up) == (scene not in DARK)


@pytest.mark.parametrize("traced", ["THE_REST_TRACED", "EVERY_FACE_TRACED"])
@pytest.mark.parametrize("scene", SCENES)
def test_the_faces_whose_shadows_rays_found_light_with_the_shares_found(scene: str, traced: str, tmp_path: Path) -> None:
    through_materialx, added_up = lit_by(SCENES[scene], tmp_path, traced=traced)
    assert through_materialx == pytest.approx(added_up, rel=1e-5, abs=1e-7)


@pytest.mark.parametrize(
    ("scene", "traced", "far_off"),
    [
        ("far off", "EVERY_FACE_TRACED", [0, 1, 2]),
        ("far off", "THE_REST_TRACED", [0]),
        ("far off", "NO_FACE_TRACED", []),
        ("far off, but not as good as one point alone", "EVERY_FACE_TRACED", []),
    ],
)
def test_the_faces_far_off_whose_shadows_rays_found_are_lit_as_points(scene: str, traced: str, far_off: "list[int]", tmp_path: Path) -> None:
    assert lit_and_found_far(SCENES[scene], tmp_path, 64, traced, 0.0)[2] == far_off


@pytest.mark.parametrize("mirrored", [1.0, 0.5])
@pytest.mark.parametrize("is_an_image", [0.0, 1.0])
def test_a_light_far_off_sends_what_its_record_says(mirrored: float, is_an_image: float, tmp_path: Path) -> None:
    light = [*FAR_OVERHEAD[:5], (*FAR_OVERHEAD[5][:3], mirrored), (is_an_image, 3.0, 0.0, LIVE_MATERIAL + 1.0)]
    # The second light alone is past those at hand, and read from its record.
    through_points, _, far_off = lit_and_found_far([FACING_AWAY, light], tmp_path, 64, "EVERY_FACE_TRACED", 1.0)
    from_its_record, _, none = lit_and_found_far([FACING_AWAY, light], tmp_path, 1, "EVERY_FACE_TRACED", 1.0)

    assert (far_off, none) == ([1], [])
    assert through_points == pytest.approx(from_its_record, rel=1e-5)


def test_a_light_on_a_live_screen_sends_the_picture_and_one_on_a_still_screen_its_own_color(tmp_path: Path) -> None:
    live, _ = lit_by([ON_A_LIVE_SCREEN], tmp_path)
    assert live == pytest.approx(lit_by([SENDING_THE_PICTURE], tmp_path)[0], rel=1e-5)
    still, _ = lit_by([ON_A_STILL_SCREEN], tmp_path)
    assert still == pytest.approx(lit_by([OVERHEAD], tmp_path)[0], rel=1e-5)


def test_a_light_on_an_image_gives_way_where_the_reflections_show_the_image(tmp_path: Path) -> None:
    on_an_image = [*ON_A_STILL_SCREEN[:-1], (1.0, *ON_A_STILL_SCREEN[-1][1:])]
    own_color, _ = lit_by([ON_A_STILL_SCREEN], tmp_path, reflections_found=1.0)
    alone, _ = lit_by([on_an_image], tmp_path)
    found, _ = lit_by([on_an_image], tmp_path, reflections_found=1.0)
    half_found, _ = lit_by([on_an_image], tmp_path, reflections_found=0.5)

    assert alone == own_color, "a surface of one color is mirrored as its light, and so is an image nothing found"
    # Of what a surface as rough as 0.4 mirrors, the reflections show 5/32.
    share = 5.0 / 32.0
    given_up = [(whole - left) / mirrored for whole, left, mirrored in zip(alone, found, (0.13, 0.12, 0.11))]
    assert all(each > 0.0 for each in given_up)
    assert [(whole - left) * 2.0 for whole, left in zip(alone, half_found)] == pytest.approx(
        [whole - left for whole, left in zip(alone, found)], rel=1e-3
    )
    scattered_alone = [whole - given * mirrored / share for whole, given, mirrored in zip(alone, given_up, (0.13, 0.12, 0.11))]
    assert all(0.0 < scattered < whole for scattered, whole in zip(scattered_alone, alone)), "what it scatters stays"


def test_a_light_that_is_not_mirrored_still_lights_what_a_surface_scatters(tmp_path: Path) -> None:
    whole, half, none = (lit_by([[*OVERHEAD[:5], (*OVERHEAD[5][:3], mirrored), *OVERHEAD[6:]]], tmp_path)[0] for mirrored in (1.0, 0.5, 0.0))

    assert all(0.0 < scattered < both for scattered, both in zip(none, whole))
    assert half == pytest.approx([(one + other) / 2.0 for one, other in zip(whole, none)], rel=1e-4)


def _dot(a, b) -> float:
    return sum(x * y for x, y in zip(a, b))


def _cross(a, b) -> "tuple[float, float, float]":
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def _normalized(a) -> "tuple[float, ...]":
    return tuple(x / math.sqrt(_dot(a, a)) for x in a)


def added_up_over_its_face(light: "list[tuple[float, ...]]") -> "list[float]":
    """What the harness's surface sends the eye of `light`, a rect wholly over its horizon, added up
    over a grid of its face's points."""
    n = _normalized((0.1, 1.0, 0.05))
    v = _normalized((0.0, 1.0, 3.0))
    t1 = _normalized([x - y * _dot(v, n) for x, y in zip(v, n)])
    frame = (t1, _cross(n, t1), n)
    center, across, up = ([_dot(light[texel][:3], axis) for axis in frame] for texel in (2, 4, 5))
    sent = []
    # A scattering surface's matrix, and the harness's constant for the fitted table's.
    for x_x, x_z, z_x, z_z in ((1.0, 0.0, 0.0, 1.0), (1.3, 0.2, -0.15, 0.9)):
        c, a, u = ((x_x * d[0] + x_z * d[2], d[1], z_x * d[0] + z_z * d[2]) for d in (center, across, up))
        steps = 200
        total = 0.0
        for i in range(steps):
            for j in range(4):
                x, y = (2 * i + 1) / steps - 1.0, (2 * j + 1) / 4 - 1.0
                point = [c[axis] + x * a[axis] + y * u[axis] for axis in range(3)]
                total += max(point[2], 0.0) / _dot(point, point) ** 2
        sent.append(abs(_dot(_cross(a, u), c)) * 4.0 / (steps * 4) * total / math.pi)
    radiance = [light[0][1] * color * 0.5 for color in light[1][:3]]
    return [r * (d * sent[0] + m * sent[1]) for r, d, m in zip(radiance, (0.4, 0.5, 0.6), (0.13, 0.12, 0.11))]


@pytest.mark.parametrize(
    "light",
    [
        # As good as one point, small for how far they are, and just past being so.
        a_light(2.0, (0.5, 9.0, 0.4), DOWN, (0.5, 0.0, 0.0), (0.0, 0.0, -1.5)),
        a_light(2.0, (0.5, 3.0, 0.4), DOWN, (0.5, 0.0, 0.0), (0.0, 0.0, -0.5)),
        a_light(2.0, (0.5, 1.5, 0.4), DOWN, (0.5, 0.0, 0.0), (0.0, 0.0, -0.01)),
        # A light strip as the virtual set's risers have: seen from far, from as near as its points
        # are summed, and from nearer.
        a_light(2.0, (0.3, 2.5, 0.2), DOWN, (0.551, 0.0, 0.0), (0.0, 0.0, -0.0125)),
        a_light(2.0, (0.3, 0.75, 0.2), DOWN, (0.551, 0.0, 0.0), (0.0, 0.0, -0.0125)),
        a_light(2.0, (0.3, 0.45, 0.2), DOWN, (0.551, 0.0, 0.0), (0.0, 0.0, -0.0125)),
        # Upright beside the surface.
        a_light(2.0, (0.0, 2.0, -2.5), (0.0, 0.0, 1.0), (-0.015, 0.0, 0.0), (0.0, 1.5, 0.0)),
    ],
    ids=["one point", "small", "strip, end on", "strip, far", "strip, near", "strip, nearer", "strip, upright"],
)
def test_a_small_or_thin_face_lights_with_what_its_whole_face_sends(light: "list[tuple[float, ...]]", tmp_path: Path) -> None:
    lit, _ = lit_by([light], tmp_path)
    # The outline's own fit at the horizon is over 1% off where the table takes a face near it.
    assert lit == pytest.approx(added_up_over_its_face(light), rel=0.02)
