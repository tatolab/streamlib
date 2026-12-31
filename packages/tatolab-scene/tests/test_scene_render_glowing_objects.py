# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render's glowing objects light what is around them from all of their surface, whatever
of it the picture shows: the light a few numbers tell of each is what its surface sends, copies
send theirs from where they are, each pixel block adds up every one of them, and what stands
between takes the light."""

from __future__ import annotations

import math
import shutil
import subprocess
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest

from tatolab.scene.scene_render_bounce import bounce_view
from tatolab.scene.scene_render_frame_passes import SURFACE_ALPHA_SLANG
from tatolab.scene.scene_render_texels_copied_in_on_the_gpu import CopiesSubmittedTogether
from tatolab.scene.scene_render_glowing_objects import (
    FLOATS_PER_PART,
    GLOWING_OBJECTS_SLANG,
    GLOWING_PARTS_BINDING,
    MOST_GLOWING_PARTS,
    GlowingObjects,
    parts_of_the_copies,
)

NEAR, FAR = 0.1, 100.0
SIZE = (320, 180)
EYE = numpy.array([0.0, 1.0, 6.0])


def a_part(middle: Any, radiance: Any, facing: Any = (0.0, 0.0, 0.0), spread: Any = numpy.zeros((3, 3)), object_: float = -1.0):
    """One glowing part's row, as `DrawingTextures.glowing_parts` lays it out."""
    q = numpy.asarray(spread, dtype=float)
    return [*middle, object_, *facing, q[2, 2], q[0, 0], q[0, 1], q[0, 2], q[1, 1], *radiance, q[1, 2]]


def a_ball(middle: Any, radius: float, radiance: Any = (1.0, 1.0, 1.0)) -> "list[float]":
    area = 4.0 * math.pi * radius * radius
    # Told so that it covers its disk from every side.
    return a_part(middle, radiance, spread=numpy.eye(3) * (area / 2.0) ** 2)


def a_panel(middle: Any, facing: Any, area: float, radiance: Any = (1.0, 1.0, 1.0)) -> "list[float]":
    normal = numpy.asarray(facing, dtype=float)
    return a_part(middle, radiance, normal * area, numpy.outer(normal, normal) * area * area)


HARNESS = """
struct TexelsOfTheParts { float4 Load(int3 at) { return PARTS[at.x + at.y * 4096]; } };
static const float4 PARTS[] = { THE_PARTS };
static const float VIEW[] = { THE_VIEW };
static float4 origin, direction, direction_x, now_x, now_y, now_w;
static float2 picture_size;
float4 row(uint at) { return float4(VIEW[at], VIEW[at + 1], VIEW[at + 2], VIEW[at + 3]); }
THE_ALPHA
float depth_of(float nearness) { return 1.0 / (nearness * (1.0 / THE_NEAR - 1.0 / THE_FAR) + 1.0 / THE_FAR); }
// The picture: a floor at y 0, and a wall at x 1, 0.05 thick and 1.5 high, from z -3 to 3.
static const float WALL_HEIGHT = THE_WALL_HEIGHT;
static const float WALL_FRONT = THE_WALL_FRONT;
static const float BACK_WALL = THE_BACK_WALL;
float4 seen_at(int3 at, bool normal) {
    float2 ndc = (float2(at.xy) + 0.5) / picture_size * 2.0 - 1.0;
    float3 way = direction.xyz + ndc.x * direction_x.xyz + ndc.y * row(20).xyz;
    float nearest = 1e6;
    float3 facing = float3(0.0, 1.0, 0.0);
    if (way.y < 0.0) nearest = -origin.y / way.y;
    for (uint face = 0u; face < 2u; face++) {
        float ahead = ((face == 0u ? 0.975 : 1.025) - origin.x) / (abs(way.x) < 1e-6 ? 1e-6 : way.x);
        float3 met = origin.xyz + way * ahead;
        if (ahead > 0.0 && ahead < nearest && met.y > 0.0 && met.y < WALL_HEIGHT && met.z > -3.0 && met.z < WALL_FRONT) {
            nearest = ahead;
            facing = float3(-sign(way.x), 0.0, 0.0);
        }
    }
    // A wall behind it all where asked, and the thin wall's own edge toward the eye.
    float behind_it = (BACK_WALL - origin.z) / way.z;
    if (behind_it > 0.0 && behind_it < nearest) { nearest = behind_it; facing = float3(0.0, 0.0, 1.0); }
    float edge = (WALL_FRONT - origin.z) / way.z;
    float3 on_the_edge = origin.xyz + way * edge;
    if (edge > 0.0 && edge < nearest && abs(on_the_edge.x - 1.0) < 0.025 && on_the_edge.y > 0.0 && on_the_edge.y < WALL_HEIGHT) {
        nearest = edge;
        facing = float3(0.0, 0.0, 1.0);
    }
    if (normal) return float4(facing, 0.5);
    if (nearest > THE_FAR) return float4(0.0);
    return float4((1.0 / nearest - 1.0 / THE_FAR) / (1.0 / THE_NEAR - 1.0 / THE_FAR), 0.0, 0.0, 0.0);
}
struct ThePicture { float4 Load(int3 at) { return seen_at(at, false); } };
struct TheNormals { float4 Load(int3 at) { return seen_at(at, true); } };
float3 point_at(float2 pixel, float depth) {
    float2 ndc = (pixel + 0.5) / picture_size * 2.0 - 1.0;
    return origin.xyz + depth * (direction.xyz + ndc.x * direction_x.xyz + ndc.y * row(20).xyz);
}
static TexelsOfTheParts THE_PARTS_BINDING;
static ThePicture the_nearness;
static TheNormals the_normals;
THE_GLOW
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    static const float3 POINTS[] = { THE_POINTS };
    static const float3 FACINGS[] = { THE_FACINGS };
    origin = row(0); direction = row(12); direction_x = row(16);
    picture_size = float2(VIEW[40], VIEW[41]);
    now_x = row(44); now_y = row(48); now_w = row(52);
    for (uint at = 0u; at < THE_POINT_COUNTu; at++) {
        float3 sum = float3(0.0, 0.0, 0.0);
        float depth = dot(POINTS[at] - origin.xyz, direction.xyz);
        float3 v = normalize(origin.xyz - POINTS[at]);
        for (uint order = 0u; order < 64u; order++) {
            float3 shine;
            float3 light = light_of_the_glowing_objects(POINTS[at], FACINGS[at], v, THE_ROUGHNESS, depth, order, shine);
            sum += THE_SHINE ? shine : light;
        }
        results[at] = float4(sum / 64.0, 0.0);
    }
}
"""
CPP_MAIN = """
#include <cstdio>
int main() {
    Vector<float, 4> written[THE_POINT_COUNT];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = THE_POINT_COUNT;
    _evaluate(nullptr, nullptr, &globals);
    for (auto& each : written) std::printf("%.9g %.9g %.9g\\n", each.x, each.y, each.z);
    return 0;
}
"""


def _view() -> tuple:
    focal = 1.0 / math.tan(math.radians(30.0))
    clip = numpy.array(
        [
            [focal * 9 / 16, 0.0, 0.0, 0.0],
            [0.0, -focal, 0.0, 0.0],
            [0.0, 0.0, FAR / (NEAR - FAR), NEAR * FAR / (NEAR - FAR)],
            [0.0, 0.0, -1.0, 0.0],
        ]
    ) @ numpy.vstack([numpy.hstack([numpy.eye(3), -EYE.reshape(3, 1)]), [0.0, 0.0, 0.0, 1.0]])
    return (list(clip.reshape(-1)), tuple(EYE), (0.0, 0.0, -1.0), NEAR, FAR, False)


def _vectors(rows: Any) -> str:
    return ", ".join(f"float{len(row)}({', '.join(repr(float(number)) for number in row)})" for row in rows)


def light_reaching(
    tmp_path: Path, parts: "list[list[float]]", points: "list[tuple]", facings: "list[tuple]", wall_height: float = 0.0,
    wall_front: float = 3.0, back_wall: float = -1e5, size: "tuple[int, int]" = SIZE, shine_of: "float | None" = None,
) -> "numpy.ndarray":
    """The light a block of 64 pixels finds the parts to send each of `points`, or what of them a
    surface there of the roughness `shine_of` reflects to the eye."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the test on the CPU")
    view = _view()
    numbers = numpy.frombuffer(bounce_view(view, view, size, 1.0), dtype="<f4")
    texels = numpy.concatenate([[[len(parts), 0.0, 0.0, 0.0]], numpy.array(parts).reshape(-1, 4)])
    glow = GLOWING_OBJECTS_SLANG.replace("BOUNCE_NEARNESS", "the_nearness").replace("BOUNCE_NORMALS", "the_normals")
    declared = f"[[vk::binding(4, 0)]] Sampler2D {GLOWING_PARTS_BINDING};"
    assert glow.count(declared) == 1
    source = (
        HARNESS.replace("THE_GLOW", glow.replace(declared, ""))
        .replace("THE_PARTS_BINDING", GLOWING_PARTS_BINDING)
        .replace("THE_PARTS", _vectors(texels))
        .replace("THE_VIEW", ", ".join(repr(float(number)) for number in numbers))
        .replace("THE_ALPHA", SURFACE_ALPHA_SLANG)
        .replace("THE_NEAR", repr(NEAR))
        .replace("THE_FAR", repr(FAR))
        .replace("THE_ROUGHNESS", repr(shine_of or 0.0))
        .replace("THE_SHINE", "false" if shine_of is None else "true")
        .replace("THE_WALL_HEIGHT", repr(wall_height))
        .replace("THE_WALL_FRONT", repr(wall_front))
        .replace("THE_BACK_WALL", repr(back_wall))
        .replace("THE_POINT_COUNT", str(len(points)))
        .replace("THE_POINTS", _vectors(points))
        .replace("THE_FACINGS", _vectors(facings))
    )
    (tmp_path / "glow.slang").write_text(source)
    translated = subprocess.run(
        [slangc, "glow.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "glow.cpp"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "glow.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_POINT_COUNT", str(len(points))))
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "glow", "glow.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "glow")], capture_output=True, text=True, check=True)
    return numpy.array([[float(number) for number in line.split()] for line in run.stdout.splitlines()])


def summed_over(samples: "numpy.ndarray", normals: "numpy.ndarray", area: float, p: Any, n: Any) -> float:
    """The light a surface of `area`, told by `samples` spread evenly over it, sends the point `p`
    facing `n`, as the share of the light around it: its form factor."""
    off = samples - numpy.array(p)
    squared = (off * off).sum(axis=1)
    towards = off / numpy.sqrt(squared)[:, None]
    leaving = numpy.clip(-(towards * normals).sum(axis=1), 0.0, None)
    landing = numpy.clip(towards @ numpy.array(n), 0.0, None)
    return float((leaving * landing / squared).mean() * area / math.pi)


def test_a_ball_and_a_panel_light_a_floor_as_their_whole_surface_does(tmp_path: Path):
    # The ball from close by and from afar, then the panel from below it and from aside.
    points = [(-1.0, 0.0, 0.0), (-2.5, 0.0, 1.0), (-1.0, 0.0, 0.0), (-2.0, 0.0, 0.5)]
    up, aside = (0.0, 1.0, 0.0), (1.0, 0.0, 0.0)
    middle, radius = numpy.array([-1.0, 0.6, 0.0]), 0.3
    random = numpy.random.default_rng(7)
    around = random.normal(size=(200_000, 3))
    around /= numpy.linalg.norm(around, axis=1)[:, None]

    found = light_reaching(tmp_path, [a_ball(middle, radius)], points[:2], [up, up])
    for each, p in zip(found[:, 0], points):
        assert each == pytest.approx(summed_over(middle + radius * around, around, 4 * math.pi * radius**2, p, up), rel=0.03)

    # A panel 0.8 each way hung 0.7 above the floor, facing it; nothing comes of its back.
    corner = random.uniform(-0.4, 0.4, size=(200_000, 2))
    panel = numpy.stack([corner[:, 0] - 1.0, numpy.full(len(corner), 0.7), corner[:, 1]], axis=1)
    down = numpy.tile([0.0, -1.0, 0.0], (len(panel), 1))
    above = (-1.0, 1.5, 0.0)
    found = light_reaching(
        tmp_path, [a_panel((-1.0, 0.7, 0.0), (0.0, -1.0, 0.0), 0.64)], [*points[2:4], above], [up, up, (0.0, -1.0, 0.0)]
    )
    for each, p in zip(found[:2, 0], points[2:4]):
        assert each == pytest.approx(summed_over(panel, down, 0.64, p, up), rel=0.2)
    assert found[2, 0] == 0.0

    # A wall in the ball's own light, met edge on, takes half of it, as the ball does.
    (beside,) = light_reaching(tmp_path, [a_ball((-1.0, 1.0, 0.0), 0.3)], [(-1.0, 0.2, 0.0)], [aside])
    assert beside[0] == pytest.approx(
        summed_over(numpy.array([-1.0, 1.0, 0.0]) + 0.3 * around, around, 4 * math.pi * 0.09, (-1.0, 0.2, 0.0), aside), rel=0.3
    )


def test_a_block_of_pixels_adds_up_every_lamp_of_a_scene_of_many(tmp_path: Path):
    random = numpy.random.default_rng(3)
    lamps = [
        a_ball((x, 0.5 + y, z), 0.05, color)
        for (x, y, z), color in zip(random.uniform((-3, 0, -2), (0, 1, 2), size=(200, 3)), random.uniform(0, 4, size=(200, 3)))
    ]
    p, up = (-1.5, 0.0, 0.5), (0.0, 1.0, 0.0)
    halves = [light_reaching(tmp_path, some, [p], [up])[0] for some in (lamps[index : index + 25] for index in range(0, 200, 25))]

    (all_of_them,) = light_reaching(tmp_path, lamps, [p], [up])

    assert all_of_them == pytest.approx(sum(halves), rel=1e-3)


def test_a_wall_in_the_picture_takes_most_of_the_light_of_a_lamp_behind_it_and_no_other(tmp_path: Path):
    behind, beside = a_ball((2.0, 0.5, 0.0), 0.1, (8.0, 0.0, 0.0)), a_ball((-1.0, 0.8, 0.0), 0.1, (0.0, 8.0, 0.0))
    p, up = (0.2, 0.0, 0.0), (0.0, 1.0, 0.0)

    (open_,) = light_reaching(tmp_path, [behind, beside], [p], [up])
    (walled,) = light_reaching(tmp_path, [behind, beside], [p], [up], wall_height=1.5)

    assert open_[0] > 0.005 and open_[1] > 0.01
    # The wall is 0.05 thick and the picture sees it nearly edge on.
    assert walled[0] < 0.1 * open_[0]
    assert walled[1] == pytest.approx(open_[1], rel=0.05)


def test_a_thin_wall_seen_nearly_edge_on_shades_a_wall_behind_it_without_bands(tmp_path: Path):
    lamp = [a_ball((2.0, 1.0, -0.3), 0.25, (100.0,) * 3)]
    along = [(x, 1.0, -1.0) for x in numpy.linspace(-0.9, 0.9, 37)]
    facing = [(0.0, 0.0, 1.0)] * len(along)
    room = {"wall_front": 0.3, "back_wall": -1.0, "size": (960, 540)}

    open_ = light_reaching(tmp_path, lamp, along, facing, **room)[:, 0]
    walled = light_reaching(tmp_path, lamp, along, facing, wall_height=2.0, **room)[:, 0]

    let_through = walled / open_
    assert let_through.mean() < 0.05
    assert let_through.max() < 0.1


def reflected_into(middle: "numpy.ndarray", radius: float, p: "numpy.ndarray", n: "numpy.ndarray", roughness: float) -> float:
    """The share of the light a GGX surface at `p` facing `n` reflects to the eye that a ball
    fills, its light counted even all around: directions drawn by the half vectors the eye sees
    (Heitz, "Sampling the GGX Distribution of Visible Normals", 2018)."""
    random, alpha = numpy.random.default_rng(5), roughness * roughness
    right = numpy.cross(n, (0.0, 0.0, 1.0))
    right /= numpy.linalg.norm(right)
    axes = numpy.stack([right, numpy.cross(n, right), n])
    v = axes @ ((EYE - p) / numpy.linalg.norm(EYE - p))
    seen = v * (alpha, alpha, 1.0)
    seen /= numpy.linalg.norm(seen)
    across = numpy.array([-seen[1], seen[0], 0.0]) / math.hypot(seen[0], seen[1])
    out_to, turn = random.random((2, 400_000))
    first, second = numpy.sqrt(out_to) * (numpy.cos(2 * math.pi * turn), numpy.sin(2 * math.pi * turn))
    second = (1 - (1 + seen[2]) / 2) * numpy.sqrt(1 - first**2) + (1 + seen[2]) / 2 * second
    ahead = numpy.sqrt(numpy.clip(1 - first**2 - second**2, 0.0, None))
    half = (first[:, None] * across + second[:, None] * numpy.cross(seen, across) + ahead[:, None] * seen) * (alpha, alpha, 1.0)
    half /= numpy.linalg.norm(half, axis=1)[:, None]
    leaving = 2.0 * (half @ v)[:, None] * half - v
    up = numpy.clip(leaving[:, 2], 0.0, None)
    weights = 2.0 * up / (up + numpy.sqrt(alpha**2 + (1.0 - alpha**2) * up**2))
    off = axes @ (middle - p)
    apart = numpy.linalg.norm(off)
    met = leaving @ (off / apart) > math.sqrt(1.0 - (radius / apart) ** 2)
    return float((weights * met).sum() / weights.sum())


@pytest.mark.parametrize("roughness", [0.38, 0.6])
def test_a_ball_shines_in_a_surface_as_much_as_its_roughness_reflects_of_it(tmp_path: Path, roughness: float):
    up, radius = numpy.array([0.0, 1.0, 0.0]), 0.2
    middle = numpy.array([-1.0, 0.6, -1.0])
    # Under where the floor mirrors the ball, and beside it both ways.
    points = [(-0.6, 0.0, 1.6), (-0.6, 0.0, 0.6), (-1.1, 0.0, 1.6), (-0.6, 0.0, 2.6)]

    found = light_reaching(tmp_path, [a_ball(middle, radius)], points, [tuple(up)] * len(points), shine_of=roughness)[:, 0]

    for each, p in zip(found, points):
        assert each == pytest.approx(reflected_into(middle, radius, numpy.array(p), up, roughness), rel=0.4, abs=0.003)


def test_a_smooth_surface_is_left_to_the_reflections_and_a_wall_takes_the_shine_of_a_lamp_behind_it(tmp_path: Path):
    behind = [a_ball((2.0, 0.5, 0.0), 0.1, (8.0, 0.0, 0.0))]
    p, up = [(0.2, 0.0, 0.0)], [(0.0, 1.0, 0.0)]

    open_ = light_reaching(tmp_path, behind, p, up, shine_of=0.6)[0, 0]
    walled = light_reaching(tmp_path, behind, p, up, wall_height=1.5, shine_of=0.6)[0, 0]

    assert open_ > 0.001 and walled < 0.1 * open_
    assert light_reaching(tmp_path, behind, p, up, shine_of=0.1)[0, 0] == 0.0


def test_copies_send_the_light_of_their_own_place_and_size():
    panel = numpy.array([a_panel((0.0, 1.0, 0.0), (0.0, 0.0, 1.0), 2.0)], dtype="<f4")
    placed = parts_of_the_copies(panel, numpy.array([[5.0, 0.0, 0.0], [0.0, 0.0, 1.0]]), numpy.array([[2.0, 3.0, 1.0], [1.0, 1.0, -1.0]]))

    assert placed[0, 0:3].tolist() == [5.0, 3.0, 0.0]
    assert placed[0, 4:7].tolist() == [0.0, 0.0, 12.0], "twice as wide and three times as high"
    assert placed[0, 7] == 144.0
    assert placed[1, 4:7].tolist() == [0.0, 0.0, -2.0], "turned over"


class _Gpu:
    def __init__(self) -> None:
        self.copied: "list[numpy.ndarray]" = []

    def acquire_texture(self, width: int, height: int, texture_format: str, *_: Any, **__: Any) -> Any:
        return SimpleNamespace(width=width, height=height, format=texture_format)

    def acquire_pixel_buffer(self, width: int, height: int, _: str) -> Any:
        held = numpy.zeros((height, width, 4), dtype="<f4")
        return SimpleNamespace(lock=lambda read_only: None, unlock=lambda: None, as_numpy=lambda: held, close=lambda: None)

    def pass_list(self) -> Any:
        copied = self.copied

        class Copies:
            def __enter__(self) -> Any:
                return self

            def __exit__(self, *_: Any) -> None:
                return None

            def copy(self, source: Any, _: Any) -> None:
                copied.append(source.as_numpy().reshape(-1, 4).copy())

        return Copies()


def test_the_parts_are_written_again_only_when_they_change_and_the_brightest_are_kept():
    gpu, copies = _Gpu(), CopiesSubmittedTogether()
    glowing = GlowingObjects(copies)
    no_copies: Any = SimpleNamespace(rows_as_drawn=numpy.zeros((0, 12)), of_each_object={})

    def a_drawing(parts: "list[list[float]]") -> Any:
        return SimpleNamespace(glowing_parts=numpy.array(parts, dtype="<f4").reshape(-1, FLOATS_PER_PART).tobytes())

    def drawn(parts: "list[list[float]]") -> Any:
        held = glowing.texture(gpu, a_drawing(parts), no_copies)
        copies.submit(gpu)
        return held

    drawn([])
    assert gpu.copied.pop()[0, 0] == 0.0
    lamp = a_ball((1.0, 2.0, 3.0), 0.5, (4.0, 2.0, 1.0))
    held = drawn([lamp])
    assert drawn([lamp]) is held
    (texels,) = gpu.copied
    assert texels[0, 0] == 1.0 and texels[1, :3].tolist() == [1.0, 2.0, 3.0] and texels[4, :3].tolist() == [4.0, 2.0, 1.0]

    dim = a_ball((0.0, 0.0, 0.0), 0.1, (0.1, 0.1, 0.1))
    drawn([dim] * MOST_GLOWING_PARTS + [lamp])
    texels = gpu.copied[-1]
    assert texels[0, 0] == MOST_GLOWING_PARTS
    assert texels[1 + 4 * (MOST_GLOWING_PARTS - 1), :3].tolist() == [1.0, 2.0, 3.0]
