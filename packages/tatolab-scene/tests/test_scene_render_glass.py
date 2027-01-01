# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Clear glass shows what is behind it bent through its thickness and tinted by its base color:
its shader compiles, a ray crosses a ball and a flat pane of it exactly as it would the solid ones
and is followed to what it meets,
only a surface whose opacity is one number is glass, and the light behind it is copied ahead of
its draws, farthest first, and again between them."""

from __future__ import annotations

import math
import shutil
import subprocess
from pathlib import Path

import numpy
import pytest

from tatolab.scene.preview_surface_materialx import TextureFed, generated_preview_surface_shader
from tatolab.scene.scene_render_environment import SPECULAR_BINDING
from tatolab.scene.scene_render_glass import (
    BEHIND_THE_GLASS_BINDING,
    GLASS_SLANG,
    MOST_COPIES_BEHIND_THE_GLASS,
    copies_before,
)
from tatolab.scene.scene_render_materialx import BINDINGS
from tatolab.scene.scene_render_surface_shaders import preview_surface_fragment

TINTED = (TextureFed("diffuseColor", "rgb", True),)
IOR = 1.5

CROSSING_HARNESS = """
THE_FUNCTION
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        // The angle the ray comes in at, and the thickness and curvature of the glass, met at the
        // origin facing along z.
        float4 one = cases[at];
        float3 inside, out_of;
        float crossed = across_the_glass(float3(0.0, 0.0, 1.0), float3(sin(one.x), 0.0, cos(one.x)), one.y, one.z,
                                         THE_IOR, inside, out_of);
        results[2 * at] = float4(inside, crossed);
        results[2 * at + 1] = float4(out_of, 0.0);
    }
}
"""

CROSSING_MAIN = """
#include <cstdio>
int main() {
    float given[] = { THE_CASES };
    Vector<float, 4> cases[THE_COUNT];
    Vector<float, 4> results[2 * THE_COUNT];
    for (int at = 0; at < THE_COUNT; at++) cases[at] = Vector<float, 4>(given[3 * at], given[3 * at + 1], given[3 * at + 2], 0.0f);
    GlobalParams_0 globals;
    globals.cases_0.data = cases;
    globals.cases_0.count = THE_COUNT;
    globals.results_0.data = results;
    globals.results_0.count = 2 * THE_COUNT;
    _evaluate(nullptr, nullptr, &globals);
    for (auto& one : results) std::printf("%.7g %.7g %.7g %.7g\\n", one.x, one.y, one.z, one.w);
    return 0;
}
"""

KEPT_HARNESS = """
THE_FUNCTION
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        // As `CROSSING_HARNESS` reads it, kept in by the far side once.
        float4 one = cases[at];
        float3 n = float3(0.0, 0.0, 1.0);
        float3 inside, out_of, let_out_at;
        float crossed = across_the_glass(n, float3(sin(one.x), 0.0, cos(one.x)), one.y, one.z, THE_IOR, inside, out_of);
        float3 met_at = float3(0.0, 0.0, 0.0);
        float3 way = let_out_of_the_near_side(met_at, n, inside * crossed, reflect(inside, -out_of), crossed, one.y,
                                              one.z, THE_IOR, let_out_at);
        results[2 * at] = float4(way, 0.0);
        results[2 * at + 1] = float4(let_out_at, 0.0);
    }
}
"""

MEETING_HARNESS = """
// An eye at the origin looking along z over a floor 1 below it, in a picture 1080 pixels high, with
// a post standing nearer than all else in front of it.
float3 on_the_picture(float3 at) { return at.z <= 0.0 ? float3(0.0, 0.0, 0.0) : float3(at.x / at.z * 0.5 + 0.5, -at.y / at.z * 0.5 + 0.5, at.z); }
float depth_behind_the_glass(float2 uv) {
    if (abs(uv.x - THE_POST) < 0.02) return 1.0;
    float below = (floor(uv.y * 1080.0) + 0.5) / 540.0 - 1.0;
    return below > 0.02 ? 1.0 / below : 0.0;
}
float video_behind_the_glass(float2 uv) { return 0.0; }
float3 light_behind_the_glass(float2 uv, float3 way, float apart, float depth) { return float3(uv, 1.0); }
float3 dome_through_the_glass(float3 way) { return float3(0.0, 0.0, 0.0); }
THE_FUNCTION
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        // The way of a ray leaving the glass 2 in front of the eye.
        results[2 * at] = float4(light_met_behind_the_glass(float3(0.0, 0.0, 2.0), normalize(cases[at].xyz), THE_NEAR_SIDE), 0.0);
        results[2 * at + 1] = float4(0.0, 0.0, 0.0, 0.0);
    }
}
"""

SHELL_HARNESS = """
// A ball 2 across, 3 in front of an eye at the origin looking along z, red to the light passing its
// far side, a stripe of which, right of the middle, lets no light through.
struct VertexToFragment { float3 world_position; float3 world_normal; float camera_depth; };
static float glass_curvature = 1.0;
float3 towards_the_eye(VertexToFragment fragment) { return normalize(-fragment.world_position); }
float3 on_the_picture(float3 at) { return at; }
float glass_thickness(VertexToFragment fragment) { return THE_THICKNESS; }
float depth_behind_the_glass(float2 uv) { return 9.0; }
float3 light_behind_the_glass(float2 uv, float3 way, float apart, float depth) { return float3(0.8, 0.8, 0.8); }
float3 light_met_behind_the_glass(float3 at, float3 way, float depth) { return float3(0.0, 0.0, 0.0); }
float3 dome_through_the_glass(float3 way) { return float3(0.0, 0.0, 0.0); }
float clear_fresnel(float cosine, float ior) { return 0.0; }
float3 let_out_of_the_near_side(float3 a, float3 b, float3 c, float3 d, float e, float f, float g, float h, out float3 at) { at = a; return a; }
float4 far_side_of_the_glass(float3 at, float crossed, float thickness, out float found) {
    found = abs(length(at - float3(0.0, 0.0, 3.0)) - 1.0) < 1e-3 && at.z > 3.0 ? 1.0 : 0.0;
    return at.x > 0.0 ? float4(0.1, 0.2, 0.3, 1.0) * found : float4(0.0, 0.0, 0.0, 0.0);
}
THE_FUNCTION
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        VertexToFragment fragment;
        fragment.world_normal = normalize(cases[at].xyz);
        fragment.world_position = float3(0.0, 0.0, 3.0) + fragment.world_normal;
        fragment.camera_depth = fragment.world_position.z;
        results[2 * at] = float4(light_through_the_glass(fragment, 1.0, float3(1.0, 0.5, 0.25)), 0.0);
        results[2 * at + 1] = float4(0.0, 0.0, 0.0, 0.0);
    }
}
"""

SCATTERING_HARNESS = """
// A picture of a wall 4 in front of the eye, a bright video filling its right half, and a dome each
// of whose levels sends its own number.
struct Eye { float4 clip_column_0; float4 clip_column_1; uint flags; float near; };
static const Eye view = { float4(1.0, 0.0, 0.0, 0.0), float4(0.0, 1.0, 0.0, 0.0), 0u, 0.1 };
static const uint FLAG_ORTHOGRAPHIC = 1u;
struct Picture {
    void GetDimensions(out uint width, out uint height) { width = 1920u; height = 1080u; }
    float4 SampleLevel(float2 uv, float level) { return uv.x > 0.5 ? float4(9.0, 9.0, 9.0, 1.0) : float4(0.25, 0.25, 0.25, 1.0); }
};
struct Dome { float4 SampleLevel(float3 way, float level) { return float4(level, level, level, 1.0); } };
static const Picture THE_PICTURE = {};
static const Dome THE_DOME = {};
static const float4 from_the_domes_images = float4(1.0, 1.0, 1.0, 0.0);
static const float4 from_every_way = float4(0.0, 0.0, 0.0, 0.0);
static const bool THE_SURROUNDINGS_LIGHT = true;
float depth_behind_the_glass(float2 uv) { return 4.0; }
float video_behind_the_glass(float2 uv) { return uv.x > 0.5 ? 1.0 : 0.0; }
static float glass_roughness;
static float glass_scatter;
static float glass_turn = 0.0;
THE_FUNCTION
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        glass_roughness = cases[at].y;
        glass_scatter = cases[at].z;
        results[2 * at] = light_scattered_from(float2(cases[at].x, 0.5), 2.0, 2.0);
        results[2 * at + 1] = float4(dome_through_the_glass(float3(0.0, 0.0, 1.0)), 0.0);
    }
}
"""


def evaluated(harness: str, cases: "list[tuple[float, float, float]]", scratch: Path) -> numpy.ndarray:
    """The two results of `harness` for each of `cases`, evaluated on the CPU."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the ray through the glass on the CPU")
    count = str(len(cases))
    (scratch / "crossing.slang").write_text(harness.replace("THE_COUNT", count))
    subprocess.run(
        [slangc, "crossing.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "crossing.cpp"],
        cwd=scratch,
        capture_output=True,
        check=True,
    )
    cpp = scratch / "crossing.cpp"
    numbers = ", ".join(f"{float(number)!r}f" for case in cases for number in case)
    cpp.write_text(cpp.read_text() + CROSSING_MAIN.replace("THE_CASES", numbers).replace("THE_COUNT", count))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "crossing", "crossing.cpp"], cwd=scratch, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    printed = subprocess.run([str(scratch / "crossing")], capture_output=True, text=True, check=True).stdout.split()
    return numpy.array([float(number) for number in printed]).reshape(-1, 2, 4)


def the_function(declared: str) -> str:
    """The function of `GLASS_SLANG` its source declares by `declared`."""
    start = GLASS_SLANG.index(declared)
    return GLASS_SLANG[start : GLASS_SLANG.index("\n}\n", start) + 3]


def crossings(cases: "list[tuple[float, float, float]]", scratch: Path) -> "list[tuple[numpy.ndarray, float, numpy.ndarray]]":
    """Each of `cases`' way inside the glass, how far it runs there and the way the far side faces
    where it leaves, as the shader finds them, evaluated on the CPU."""
    harness = CROSSING_HARNESS.replace("THE_FUNCTION", the_function("float across_the_glass(")).replace("THE_IOR", str(IOR))
    rows = evaluated(harness, cases, scratch)
    return [(row[0, :3], float(row[0, 3]), row[1, :3]) for row in rows]


@pytest.mark.parametrize("shape", [(), TINTED])
def test_the_glass_fragment_compiles_tinted_by_the_surface_s_base_color(shape, tmp_path: Path):
    fragment = preview_surface_fragment(generated_preview_surface_shader(shape, True), BINDINGS, True)

    base_color = "diffuseColor_biased_out" if shape else "usd_preview_surface_diffuseColor"
    ior, roughness = "usd_preview_surface_ior", "usd_preview_surface_roughness"
    drawn = f"saturate(preview_surface_out.transparency), {base_color} * surface_tint, float3(1.0, 1.0, 1.0), {ior}, {roughness}, {ior});"
    assert drawn in fragment
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (tmp_path / "glass.slang").write_text(fragment)
    run = subprocess.run(
        [slangc, "glass.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "glass.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert run.returncode == 0, run.stderr


def test_a_ray_crosses_a_ball_of_glass_to_its_far_side_and_leaves_square_to_the_ball_there(tmp_path: Path):
    diameter = 0.8
    angles = [0.0, 0.3, 0.8, 1.3, 1.5]

    for inside, crossed, out_of in crossings([(angle, diameter, 2.0 / diameter) for angle in angles], tmp_path):
        center = numpy.array([0.0, 0.0, -diameter / 2.0])
        left_at = inside * crossed
        assert numpy.linalg.norm(left_at - center) == pytest.approx(diameter / 2.0, abs=1e-5), "on the ball"
        assert out_of == pytest.approx((left_at - center) / (diameter / 2.0), abs=1e-5)


def test_a_ray_crosses_a_flat_pane_to_its_far_side_and_leaves_the_way_it_came(tmp_path: Path):
    thickness = 0.1
    angles = [0.0, 0.5, 1.2]

    for angle, (inside, crossed, out_of) in zip(angles, crossings([(angle, thickness, 0.0) for angle in angles], tmp_path)):
        assert (inside * crossed)[2] == pytest.approx(-thickness, abs=1e-6), "at the far side"
        assert out_of == pytest.approx((0.0, 0.0, -1.0), abs=1e-6)
        assert IOR * inside[0] == pytest.approx(-math.sin(angle), abs=1e-5), "bent by Snell's law, and back again"


def test_light_the_far_side_keeps_in_bends_as_the_near_side_lets_it_out(tmp_path: Path):
    diameter, thickness = 0.8, 0.1
    angles = [0.1, 0.5, 1.2]
    cases = [(angle, diameter, 2.0 / diameter) for angle in angles] + [(angle, thickness, 0.0) for angle in angles]
    functions = the_function("float across_the_glass(") + the_function("float3 let_out_of_the_near_side(")
    harness = KEPT_HARNESS.replace("THE_FUNCTION", functions).replace("THE_IOR", str(IOR))

    results = evaluated(harness, cases, tmp_path)[:, :, :3]

    for angle, (way, let_out_at) in zip(angles, results[:3]):
        center = numpy.array([0.0, 0.0, -diameter / 2.0])
        assert numpy.linalg.norm(let_out_at - center) == pytest.approx(diameter / 2.0, abs=1e-5), "on the ball"
        # Each side turns it by the angle it comes in at less that inside, and the far side turns it back.
        turned = math.pi + 2.0 * angle - 4.0 * math.asin(math.sin(angle) / IOR)
        assert way @ (-math.sin(angle), 0.0, -math.cos(angle)) == pytest.approx(math.cos(turned), abs=1e-5)
    for angle, (way, let_out_at) in zip(angles, results[3:]):
        assert let_out_at[2] == pytest.approx(0.0, abs=1e-6), "at the near side"
        assert way == pytest.approx((-math.sin(angle), 0.0, math.cos(angle)), abs=1e-5), "as a mirror sends it"


MET_BEHIND_THE_GLASS = the_function("float where_it_goes_behind(") + the_function("float3 light_met_behind_the_glass(")


@pytest.mark.parametrize("post", [-1.0, 0.4])
def test_a_ray_leaving_the_glass_shows_the_floor_where_it_meets_it_past_what_it_goes_behind(post: float, tmp_path: Path):
    ways = [(across, -down, 1.0) for across in (-0.5, -0.3, 0.2) for down in numpy.linspace(0.2, 0.9, 40)]
    harness = MEETING_HARNESS.replace("THE_FUNCTION", MET_BEHIND_THE_GLASS).replace("THE_POST", str(post))
    harness = harness.replace("THE_NEAR_SIDE", "2.0")

    results = evaluated(harness, ways, tmp_path)[:, 0]

    for (across, up, _along), (u, v, lit, _rest) in zip(ways, results):
        depth = 2.0 - 1.0 / up
        expected = across_where_it_meets_the_floor((across, up, _along))
        if abs(expected - post) < 0.03:
            continue
        assert lit == 1.0, "met the picture, not the dome"
        assert u == pytest.approx(expected, abs=4e-3)
        assert v == pytest.approx(1.0 / depth * 0.5 + 0.5, abs=4e-3)


def across_where_it_meets_the_floor(way: "tuple[float, float, float]") -> float:
    """How far across the picture of `MEETING_HARNESS` a ray leaving the glass `way` meets the floor."""
    depth = 2.0 - 1.0 / way[1]
    return way[0] * (depth - 2.0) / depth * 0.5 + 0.5


def test_a_ray_that_meets_the_floor_behind_something_nearer_shows_the_floor_beside_it(tmp_path: Path):
    # The post hides where each ray meets the floor, and the ray goes on below it past the post.
    post = 0.4
    ways = [(across, -down, 1.0) for across in (-0.6, -0.5, -0.4) for down in numpy.linspace(0.2, 1.2, 60)]
    hidden = [way for way in ways if abs(across_where_it_meets_the_floor(way) - post) < 0.018]
    assert hidden, "some of the rays meet the floor behind the post"
    harness = MEETING_HARNESS.replace("THE_FUNCTION", MET_BEHIND_THE_GLASS).replace("THE_POST", str(post))

    results = evaluated(harness.replace("THE_NEAR_SIDE", "2.0"), hidden, tmp_path)[:, 0]

    for way, (u, v, lit, _rest) in zip(hidden, results):
        met = 1.0 / (2.0 - 1.0 / way[1]) * 0.5 + 0.5
        assert lit == 1.0, "met the picture, not the dome"
        assert u == pytest.approx(post - 0.02, abs=4e-3), "just past the post's edge"
        assert v == pytest.approx(met, abs=0.1), "about as far down the floor"


@pytest.mark.parametrize("near_side, sunk_in", [(0.9, True), (1.5, False)])
def test_glass_sunk_into_a_thing_shows_it_where_the_ray_starts_and_not_a_thing_before_the_glass(
    near_side: float, sunk_in: bool, tmp_path: Path
):
    # The post, 1 from the eye, stands across the middle of the picture, where the ray starts.
    harness = MEETING_HARNESS.replace("THE_FUNCTION", MET_BEHIND_THE_GLASS)
    harness = harness.replace("THE_POST", "0.5").replace("THE_NEAR_SIDE", str(near_side))

    ((u, v, lit, _rest), _unused), = evaluated(harness, [(-0.5, -0.5, 1.0)], tmp_path)

    assert lit == 1.0
    assert ((u, v) == pytest.approx((0.5, 0.5), abs=1e-6)) == sunk_in


def test_the_light_behind_the_glass_is_copied_at_most_so_often_evenly_between_its_draws():
    assert copies_before([]) == []
    assert copies_before([False, True, False, True]) == [False, True, False, True], "before each piece of glass"
    ten = copies_before([True] * 10)
    assert [at for at, copied in enumerate(ten) if copied] == [0, 2, 3, 4, 5, 7, 8, 9]
    assert sum(ten) == MOST_COPIES_BEHIND_THE_GLASS
    assert copies_before([True] * 6) == [True] * 6, "a ball in front of another shows it"
    assert copies_before([True] * 6, 4) == [True, False, True, True, False, True], "no copy is left over"
    assert copies_before([True] * 3, 1) == [True, False, False]


@pytest.mark.parametrize("thickness, behind", [(2.0, (0.8, 0.4, 0.2)), (0.0, (0.8, 0.8, 0.8))])
def test_a_shell_shows_its_far_side_straight_behind_and_is_tinted_by_it_once_more(thickness: float, behind, tmp_path: Path):
    functions = the_function("float across_the_glass(") + the_function("float3 light_through_the_glass(")
    harness = SHELL_HARNESS.replace("THE_FUNCTION", functions).replace("THE_THICKNESS", str(thickness))

    left, right = evaluated(harness, [(-0.3, 0.1, -1.0), (0.4, 0.1, -1.0)], tmp_path)[:, 0, :3]

    assert left == pytest.approx(behind, abs=1e-5), "a sheet has no far side"
    if thickness > 0.0:
        assert right == pytest.approx((0.1, 0.2, 0.3), abs=1e-5), "its stripe hides what is behind it"


def test_rough_glass_beside_a_video_scatters_none_of_it_and_glass_that_scatters_nothing_keeps_the_dome_sharp(tmp_path: Path):
    functions = the_function("float3 dome_through_the_glass(") + the_function("float4 light_scattered_from(")
    harness = SCATTERING_HARNESS.replace("THE_FUNCTION", functions)
    harness = harness.replace("THE_PICTURE", BEHIND_THE_GLASS_BINDING).replace("THE_DOME", SPECULAR_BINDING)

    rough, unscattered = evaluated(harness, [(0.49, 0.5, 0.35), (0.49, 0.5, 0.0)], tmp_path)

    assert rough[0, :3] == pytest.approx((0.25, 0.25, 0.25), abs=1e-5), "the wall's light alone"
    assert rough[1, 0] > 1.0, "a rough surface blurs the dome"
    assert unscattered[1, 0] == 0.0, "one of index 1 bends nothing, however rough"
