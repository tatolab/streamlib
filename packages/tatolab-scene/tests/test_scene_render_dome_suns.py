# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render pulls each bright patch of its dome's image out as a sun: a distant light that
casts a soft shadow from a tile of the shadow atlas the lights leave, shining from the way the
patch's light comes, as wide as the patch is seen. The dome is prefiltered from its whole image
as before, and the suns' light again into cubes of its own, a sun to each channel."""

from __future__ import annotations

import math
import shutil
import struct
import subprocess
from pathlib import Path

import numpy
import pytest
from scene_render_stand_ins import THE_FLOOR_RAISED, ValueInput, a_scene_render, matte_kernel
from test_scene_render_environment import THE_SKY_TURNED, a_room_lit_by_a_sky, kernel_labeled
from tatolab.scene import SceneState, scene_render_environment
from tatolab.scene.scene_render_dome_suns import (
    DOME_SUN_THRESHOLD_TIMES_MEAN,
    MOST_DOME_SUNS,
    SUNS_IMAGE_CHANNELS,
    SUNS_IRRADIANCE_BINDING,
    SUNS_SPECULAR_BINDING,
    DomeSun,
    dome_suns_read_slang,
    suns_of,
    suns_of_an_image,
    turned_into_the_stage,
)
from tatolab.scene.scene_render_environment import EnvironmentLight, CUBE_FACES, PLACEHOLDER_SIDE, SPECULAR_LEVELS
from tatolab.scene.scene_render_finish import JITTER_PHASES
from tatolab.scene.scene_render_frame_passes import BACKDROP_BINDING
from tatolab.scene.scene_render_shaders import (
    FACE_POINT_COUNT_SHIFT,
    SCENE_RENDER_PUSH_CONSTANT_FORMAT,
    SCENE_RENDER_SHADOW_READ_SLANG,
)
from tatolab.scene.scene_render_lights_casting_shadows import (
    MOST_SHADOW_TILES,
    SPHERE,
    ShadowedLight,
    casting_shadows,
    counting_for,
)
from tatolab.scene.scene_render_shadows import (
    FIRST_TILE_AFTER_THE_LIGHTS,
    JITTER_PHASE_SHIFT,
    SHADOW_VIEWS_BINDING,
    TEXELS_PER_DOME_SUN,
    orthographic_tile,
)

WIDTH, HEIGHT = 64, 32
#: Where the bright patch lies on the image: rows and columns.
PATCH_ROWS, PATCH_COLUMNS = slice(10, 14), slice(8, 12)


def solid_angles(height: int, width: int) -> "numpy.ndarray":
    latitude = (0.5 - (numpy.arange(height) + 0.5) / height) * math.pi
    return numpy.cos(latitude)[:, None] * (2.0 * math.pi / width) * (math.pi / height) * numpy.ones((1, width))


def direction_of(row: float, column: float, height: int = HEIGHT, width: int = WIDTH) -> "numpy.ndarray":
    """The way to the middle of texel (`row`, `column`) in the image's frame."""
    latitude = (0.5 - (row + 0.5) / height) * math.pi
    longitude = (0.5 - (column + 0.5) / width) * 2.0 * math.pi
    return numpy.array(
        [math.cos(latitude) * math.sin(longitude), math.sin(latitude), math.cos(latitude) * math.cos(longitude)]
    )


def a_dim_sky_with_patches(*patches: "tuple[slice, slice, float]") -> "numpy.ndarray":
    light = numpy.ones((HEIGHT, WIDTH, 3))
    for rows, columns, brightness in patches:
        light[rows, columns] = brightness
    return light


def a_radiance_hdr_with_a_patch() -> bytes:
    """A Radiance HDR of a sky of radiance 1 with a patch of 256 at `PATCH_ROWS` and
    `PATCH_COLUMNS`."""
    texels = numpy.tile(numpy.array([128, 128, 128, 129], numpy.uint8), (HEIGHT, WIDTH, 1))
    texels[PATCH_ROWS, PATCH_COLUMNS] = [128, 128, 128, 137]
    header = f"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {HEIGHT} +X {WIDTH}\n".encode()
    return header + texels.tobytes()


A_FLOOR_UNDER_A_STUDIO_DOME_USDA = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)]
    }

    def DomeLight "Sky"
    {
        asset inputs:texture:file = @./studio.hdr@
    }
BULB}
"""

A_BULB = """
    def SphereLight "Bulb"
    {
        float inputs:intensity = 10
        double3 xformOp:translate = (0, 2, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
"""


def a_floor_under_a_studio_dome(tmp_path: Path, bulb: bool = False) -> str:
    (tmp_path / "studio.hdr").write_bytes(a_radiance_hdr_with_a_patch())
    room = tmp_path / "studio.usda"
    room.write_text(A_FLOOR_UNDER_A_STUDIO_DOME_USDA.replace("BULB", A_BULB if bulb else ""))
    return str(room)


def test_a_bright_patch_is_pulled_out_of_the_image_as_a_sun_shining_from_it():
    light = a_dim_sky_with_patches((PATCH_ROWS, PATCH_COLUMNS, 256.0))

    (sun,), taken_by_sun = suns_of_an_image(light)

    solid_angle = solid_angles(HEIGHT, WIDTH)
    threshold = DOME_SUN_THRESHOLD_TIMES_MEAN * (light[..., 0] * solid_angle).sum() / (4.0 * math.pi)
    assert taken_by_sun.shape == (HEIGHT, WIDTH, SUNS_IMAGE_CHANNELS)
    assert numpy.allclose(taken_by_sun[PATCH_ROWS, PATCH_COLUMNS, 0], 256.0 - threshold)
    outside = numpy.ones((HEIGHT, WIDTH), bool)
    outside[PATCH_ROWS, PATCH_COLUMNS] = False
    assert not taken_by_sun[outside].any() and not taken_by_sun[..., 1:].any()
    taken = (taken_by_sun[..., 0] * solid_angle).sum()
    assert sun.irradiance == pytest.approx([taken] * 3), "a white patch sends white light"
    assert numpy.dot(sun.towards, direction_of(11.5, 9.5)) == pytest.approx(1.0, abs=1e-3)
    seen_across = solid_angle[PATCH_ROWS, PATCH_COLUMNS].sum()
    assert sun.half_angle == pytest.approx(math.acos(1.0 - seen_across / (2.0 * math.pi)))


def test_an_image_without_a_bright_patch_stays_whole():
    light = a_dim_sky_with_patches((PATCH_ROWS, PATCH_COLUMNS, 2.0))

    suns, taken_by_sun = suns_of_an_image(light)

    assert suns == [] and not taken_by_sun.any()


def test_only_the_brightest_patches_carrying_enough_of_the_light_are_suns():
    patches = [(slice(4, 6), slice(column, column + 2), 100.0 + column) for column in range(0, 60, 10)]
    faint = (slice(26, 27), slice(30, 31), 6.0)
    light = a_dim_sky_with_patches(*patches, faint)

    suns, taken_by_sun = suns_of_an_image(light)

    assert len(suns) == MOST_DOME_SUNS
    expected = [direction_of(4.5, column + 0.5) for column in (50, 40, 30, 20)[:MOST_DOME_SUNS]]
    for sun, towards in zip(suns, expected):
        assert numpy.dot(sun.towards, towards) == pytest.approx(1.0, abs=1e-3)
    assert [bool(taken_by_sun[4:6, column, number].all()) for number, column in enumerate((50, 40, 30, 20)[:MOST_DOME_SUNS])] == [True] * MOST_DOME_SUNS
    assert not taken_by_sun[4:6, 0:2].any(), "a patch left over stays in the dome alone"
    assert not taken_by_sun[26, 30].any()


def test_a_turned_dome_turns_its_suns():
    sun = DomeSun(numpy.array([0.0, 0.0, 1.0]), 0.1, numpy.ones(3))
    # A dome turned a quarter about +Y, as `THE_SKY_TURNED` turns one: the image's +Z lies
    # along the stage's +X.
    into_the_image = [0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0]

    turned = turned_into_the_stage(sun, into_the_image)

    assert turned.towards == pytest.approx([1.0, 0.0, 0.0])
    assert (turned.half_angle, turned.irradiance.tolist()) == (0.1, [1.0, 1.0, 1.0])


def test_an_8_bit_image_keeps_its_light_in_the_dome():
    texels = numpy.full((HEIGHT, WIDTH, 4), 255, numpy.uint8).tobytes()

    pulled_out = suns_of(("sky.png", WIDTH, HEIGHT, "rgba8_unorm", [1, 0, 0, 0, 1, 0, 0, 0, 1]), texels)

    assert pulled_out.suns == () and pulled_out.suns_texels is None


def a_sun_entry(ctx, light_count: int) -> "numpy.ndarray":
    """The first dome sun's texels in the shadow views the color pass read last."""
    texels = matte_kernel(ctx).draws[-1]["bindings"][SHADOW_VIEWS_BINDING].pixels.reshape(-1, 4)
    return texels[light_count : light_count + TEXELS_PER_DOME_SUN]


def test_a_sun_casts_its_shadow_from_a_tile_and_lights_the_surfaces(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = a_floor_under_a_studio_dome(tmp_path)
    states.waiting.append(SceneState(room))
    each_frame(ctx)

    (shadow_draw,) = ctx.gpu_full_access.kernels[4].draws
    assert shadow_draw["instance_count"] == 1, "the sun's one view"
    entry, towards, irradiance = a_sun_entry(ctx, light_count=1)
    (sun,), _ = suns_of_an_image(a_dim_sky_with_patches((PATCH_ROWS, PATCH_COLUMNS, 256.0)))
    assert entry.tolist() == pytest.approx([0.0, 1.0, math.tan(sun.half_angle), 1.0])
    assert towards[:3] == pytest.approx(sun.towards, abs=1e-3)
    assert irradiance[:3] == pytest.approx(sun.irradiance, rel=1e-3)

    states.waiting.append(SceneState(room, THE_SKY_TURNED))
    each_frame(ctx)

    _, turned, _ = a_sun_entry(ctx, light_count=1)
    assert turned[:3] == pytest.approx([sun.towards[2], sun.towards[1], -sun.towards[0]], abs=1e-3)
    assert len(ctx.gpu_full_access.kernels[4].draws) == 2, "the turned sun's shadow is drawn again"


@pytest.mark.parametrize("setting, tile, softness_times", [
    ("bool inputs:shadow:enable = false", -1.0, 0.0),
    ("float inputs:shadow:softness = 0", 0.0, 0.0),
    ("float inputs:shadow:softness = 2", 0.0, 2.0),
])
def test_a_dome_s_shadow_settings_are_its_suns_too(tmp_path: Path, setting: str, tile: float, softness_times: float):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = Path(a_floor_under_a_studio_dome(tmp_path))
    texture = "asset inputs:texture:file = @./studio.hdr@"
    room.write_text(room.read_text().replace(texture, f"{texture}\n        {setting}"))
    states.waiting.append(SceneState(str(room)))
    each_frame(ctx)

    entry, _, _ = a_sun_entry(ctx, light_count=1)
    (sun,), _ = suns_of_an_image(a_dim_sky_with_patches((PATCH_ROWS, PATCH_COLUMNS, 256.0)))
    assert entry[0] == tile
    assert entry[2] == pytest.approx(softness_times * math.tan(sun.half_angle))


def test_a_dome_keeps_its_light_when_the_gpu_refuses_its_suns_cubes(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    prefiltered, asked = EnvironmentLight._prefiltered, []

    def refusing_the_second(self, *arguments):
        asked.append(arguments)
        if len(asked) > 1:
            raise RuntimeError("no memory is left")
        return prefiltered(self, *arguments)

    warned: "list[str]" = []
    monkeypatch.setattr(EnvironmentLight, "_prefiltered", refusing_the_second)
    monkeypatch.setattr(scene_render_environment.log, "warning", lambda message, **attrs: warned.append(message))
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(a_floor_under_a_studio_dome(tmp_path)))
    each_frame(ctx)

    bound = matte_kernel(ctx).draws[-1]["bindings"]
    assert len(asked) == 2 and len(warned) == 1, warned
    assert bound["environment_specular"] is kernel_labeled(ctx, "specular").draws[0]["color_targets"][0]
    assert not bound["environment_specular"].closed
    assert bound[SUNS_SPECULAR_BINDING].width == PLACEHOLDER_SIDE


def test_the_dome_is_prefiltered_whole_and_its_suns_light_again_a_sun_to_a_channel(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(a_floor_under_a_studio_dome(tmp_path)))
    each_frame(ctx)

    image_to_cube = kernel_labeled(ctx, "image-to-cube")
    whole, suns = (image_to_cube.draws[face]["bindings"]["image"] for face in (0, CUBE_FACES))
    assert float(whole.pixels[11, 9, 0]) == 256.0, "the dome's own image, whole"
    assert float(suns.pixels[11, 9, 0]) > 200.0 and not suns.pixels[11, 9, 1:].any()
    assert not suns.pixels[0, 0].any()
    specular_draws = kernel_labeled(ctx, "specular").draws
    assert len(specular_draws) == 2 * SPECULAR_LEVELS * CUBE_FACES
    sources = [specular_draws[0]["bindings"]["source"], specular_draws[-1]["bindings"]["source"]]
    bound = matte_kernel(ctx).draws[-1]["bindings"]
    assert bound[SUNS_SPECULAR_BINDING] is specular_draws[-1]["color_targets"][0]
    assert bound[SUNS_IRRADIANCE_BINDING] is kernel_labeled(ctx, "irradiance").draws[-1]["color_targets"][0]
    assert bound["environment_specular"] is specular_draws[0]["color_targets"][0]
    (tone_map,) = [
        draw
        for kernel in ctx.gpu_full_access.kernels
        if kernel.arguments["label"] == "scene-render-tone-map"
        for draw in kernel.draws
    ]
    assert tone_map["bindings"][BACKDROP_BINDING] is sources[0], "the backdrop is the whole image"
    assert sources[1].closed and not sources[0].closed


def test_a_dome_without_suns_binds_placeholders_for_their_cubes(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    states.waiting.append(SceneState(str(a_room_lit_by_a_sky(tmp_path))))
    each_frame(ctx)

    bound = matte_kernel(ctx).draws[-1]["bindings"]
    assert bound[SUNS_SPECULAR_BINDING].width == PLACEHOLDER_SIDE
    assert bound[SUNS_IRRADIANCE_BINDING] is bound[SUNS_SPECULAR_BINDING]
    assert len(kernel_labeled(ctx, "image-to-cube").draws) == CUBE_FACES


def test_a_sun_casts_its_shadow_beside_the_lights(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    room = a_floor_under_a_studio_dome(tmp_path, bulb=True)
    states.waiting.append(SceneState(room))
    each_frame(ctx)
    states.waiting.append(SceneState(room, THE_FLOOR_RAISED))
    each_frame(ctx)

    assert ctx.gpu_full_access.kernels[4].draws[-1]["instance_count"] == 7, "the bulb's six views and the sun's"
    entry, _, _ = a_sun_entry(ctx, light_count=2)
    assert entry[:2].tolist() == [6.0, 1.0]


def test_lights_and_suns_share_the_tiles_by_how_much_light_they_send_the_scene():
    meshes = numpy.array([[0.0, 0.0, 0.0, 1.0]])
    lights = [
        ShadowedLight(index, SPHERE, 40.0 + index, 0.8, 0.1, numpy.array([0.0, 2.0, 0.0]), numpy.array([0.0, -1.0, 0.0]))
        for index in range(MOST_SHADOW_TILES)
    ]
    bright = DomeSun(numpy.array([0.0, 1.0, 0.0]), 0.1, numpy.full(3, 100.0))
    faint = DomeSun(numpy.array([1.0, 0.0, 0.0]), 0.1, numpy.full(3, 0.01))

    chosen_lights, chosen_suns = casting_shadows(lights, meshes, [bright, faint], (1.0, 1.0, 1.0))

    assert chosen_suns == [0], "the bright sun outshines every light, the faint one none"
    assert [light.index for light in chosen_lights] == list(range(MOST_SHADOW_TILES - 1, 0, -1))
    assert counting_for(lights, [bright], (1.0, 1.0, 1.0), meshes)[0][4] == pytest.approx(44.0 / 4.0 / 100.0)


#: The dome's light in its suns' shadows evaluated on the CPU, over cubes that send the same light
#: from every direction and shadows given for each case: two suns, the first white, the second red,
#: each sending `suns` of the dome's 4, in a shadow letting `lit` of the first through, none of the
#: second. Every shadow read is counted.
DOME_LIGHT_HARNESS = """
struct Cube { float4 light; float4 SampleLevel(float3 direction, float level) { return light; } };
static Cube dome_suns_specular;
static Cube dome_suns_irradiance;
static const uint MOST_DOME_SUNS = 2u;
static float first_tile, second_tile, first_lit;
static int shadows_read;
static int views;
static float2 spiral_turn;
float2 spiral_turn_at(float2 pixel) { return float2(0.0, 1.0); }
uint dome_sun_entry(uint sun) { return sun * 3u; }
float4 texel_of(int texture, uint texel) {
    if (texel == 0u) return float4(first_tile, 1.0, 0.1, 1.0);
    if (texel == 3u) return float4(second_tile, 1.0, 0.1, 1.0);
    if (texel == 5u) return float4(1.0, 0.0, 0.0, 0.0);
    return float4(1.0, 1.0, 1.0, 0.0);
}
float shadow_reaching_of(bool dome_sun, uint entry_texel, float3 world, float3 n, float3 towards,
                         float3 position) {
    shadows_read += 1;
    // A sun is read as one, by the turned spiral.
    if (!dome_sun || spiral_turn.y != 1.0) return -100.0;
    return entry_texel == 0u ? first_lit : 0.0;
}
THE_DOME_SUNS
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        float4 tiles_lit_occlusion = cases[2 * at];
        first_tile = tiles_lit_occlusion.x;
        second_tile = tiles_lit_occlusion.y;
        first_lit = tiles_lit_occlusion.z;
        shadows_read = 0;
        dome_suns_lit = float4(-1.0, -1.0, -1.0, -1.0);
        dome_suns_let_through = cases[2 * at + 1].w;
        Cube dome;
        dome.light = float4(4.0, 4.0, 4.0, 1.0);
        dome_suns_specular.light = cases[2 * at + 1];
        dome_suns_irradiance.light = cases[2 * at + 1];
        dome_light_reaches(float3(0.0, 0.0, 0.0), float3(0.0, 1.0, 0.0), float2(0.5, 0.5));
        float3 up = float3(0.0, 1.0, 0.0);
        float3 reflected = dome_reflection_reaching(dome, up, 0.0, tiles_lit_occlusion.w);
        float3 scattered = dome_irradiance_reaching(dome, up, tiles_lit_occlusion.w);
        results[at] = float4(reflected.r, reflected.g, scattered.r, float(shadows_read));
    }
}
"""

THE_CPU_MAIN = """
#include <cstdio>
int main() {
    Vector<float, 4> cases[THE_CASE_COUNT] = { THE_CASES };
    Vector<float, 4> results[THE_COUNT];
    GlobalParams_0 globals;
    globals.cases_0.data = cases;
    globals.cases_0.count = THE_CASE_COUNT;
    globals.results_0.data = results;
    globals.results_0.count = THE_COUNT;
    _evaluate(nullptr, nullptr, &globals);
    for (int at = 0; at < THE_COUNT; at++)
        std::printf("%g %g %g %g\\n", results[at].x, results[at].y, results[at].z, results[at].w);
    return 0;
}
"""


def evaluated_on_the_cpu(tmp_path: Path, slang: str, cases: "list[tuple[float, ...]]", count: int) -> "list[list[float]]":
    """What `slang`, whose compute stage `evaluate` reads `cases` and writes `count` results, writes."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the shader on the CPU")
    (tmp_path / "read.slang").write_text(slang.replace("THE_COUNT", str(count)))
    subprocess.run(
        [slangc, "read.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "read.cpp"],
        cwd=tmp_path,
        capture_output=True,
        check=True,
    )
    numbers = ", ".join(f"Vector<float, 4>({', '.join(f'{number}f' for number in vector)})" for vector in cases)
    cpp = tmp_path / "read.cpp"
    cpp.write_text(cpp.read_text() + THE_CPU_MAIN.replace("THE_CASES", numbers).replace("THE_CASE_COUNT", str(len(cases))).replace("THE_COUNT", str(count)))
    subprocess.run([compiler, "-std=c++17", "-w", "-o", "read", "read.cpp"], cwd=tmp_path, capture_output=True, check=True)
    printed = subprocess.run([str(tmp_path / "read")], capture_output=True, text=True, check=True).stdout
    return [[float(number) for number in line.split()] for line in printed.splitlines()]


def test_each_sun_s_share_of_the_dome_s_light_is_dimmed_by_its_shadow_and_the_rest_by_the_occlusion(tmp_path: Path):
    reading = "\n".join(
        line for line in dome_suns_read_slang(1, "views").splitlines() if not line.startswith("[[vk::binding")
    ).replace("SamplerCube", "Cube")
    # (the first sun's tile, the second's, the first's light let through, the dome's occlusion),
    # then the suns' brightness, of the dome's 4, and how much of them what lies close by lets through.
    cases = [
        ((0.0, -1.0, 0.0, 1.0), (1.0, 0.0, 0.0, 1.0)),
        ((0.0, -1.0, 1.0, 0.5), (1.0, 0.0, 0.0, 0.5)),
        ((-1.0, -1.0, 0.0, 0.5), (1.0, 1.0, 0.0, 1.0)),
        ((0.0, -1.0, 0.0, 1.0), (0.05, 0.0, 0.0, 1.0)),
        ((-1.0, 0.0, 0.0, 1.0), (0.0, 0.2126, 0.0, 1.0)),
        ((0.0, -1.0, 0.0, 0.05), (1.0, 0.0, 0.0, 0.05)),
        ((0.0, -1.0, 1.0, 0.05), (1.0, 0.0, 0.0, 1.0)),
        ((0.0, -1.0, 0.0, 0.05), (1.0, 0.0, 0.0, 1.0)),
        ((0.0, -1.0, 1.0, 0.05), (1.0, 0.0, 0.0, 0.5)),
    ]
    slang = DOME_LIGHT_HARNESS.replace("THE_DOME_SUNS", reading)
    vectors = [vector for case in cases for vector in case]
    results = evaluated_on_the_cpu(tmp_path, slang, vectors, len(cases))
    shadowed, open_to_it, without_a_tile, too_faint, red, occluded, through_a_window, beside_it, in_a_corner = results

    assert shadowed == pytest.approx([3.0, 3.0, 3.0, 1.0]), "the sun's share is gone, its shadow read once for both"
    assert open_to_it == pytest.approx([2.0, 2.0, 2.0, 1.0]), "a sun nothing shadows keeps the occlusion, as the rest does"
    assert without_a_tile == pytest.approx([2.0, 2.0, 2.0, 0.0]), "a sun without a tile keeps the occlusion"
    assert too_faint == pytest.approx([4.0, 4.0, 4.0, 0.0]), "a share too small to show spares its shadow's reading"
    assert red == pytest.approx([3.0, 4.0, 3.0, 1.0]), "a red sun's shadow takes its red light alone"
    assert occluded == pytest.approx([0.2, 0.2, 0.2, 0.0]), "nor is it read where the occlusion leaves too little"
    assert through_a_window == pytest.approx([1.15, 1.15, 1.15, 1.0]), "a room's point sees little sky and the whole sun"
    assert beside_it == pytest.approx([0.15, 0.15, 0.15, 1.0]), "the sun's shadow in the room takes all its light"
    assert in_a_corner == pytest.approx([0.65, 0.65, 0.65, 1.0]), "what lies close around the point still dims the sun"


#: A dome sun's shadow of a thin shaft, `SHAFT_WIDTH` texels of the atlas wide, evaluated on the CPU
#: at points across it, each at 256 pixels: with the fixed spiral a light reads by, and with the
#: spiral turned for each pixel. Beside them, a light's shadow of it.
SHAFT_WIDTH = 14
SHAFT_HARNESS = """
struct View { uint flags; uint light_count; };
static View view;
static const float PI = 3.14159265358979;
struct Shaft {
    // A caster 200 deep along a strip, nothing past it.
    float stored(int across) { return abs(across - 512) <= THE_SHAFT_WIDTH / 2 ? 1.0 / 201.0 : 0.0; }
    float4 Load(int3 at) { return float4(stored(at.x), 0.0, 0.0, 0.0); }
    float4 Gather(float2 uv) {
        int across = int(floor(uv.x * SHADOW_ATLAS_SIZE + 0.5));
        return float4(stored(across - 1), stored(across), stored(across), stored(across - 1));
    }
    void GetDimensions(out uint width, out uint height) { width = 1u; height = 1u; }
};
static Shaft shadow_views;
static Shaft shadow_atlas;
static Shaft card_shadow_atlas;
float4 texel_of(Shaft data, uint index) { return 0.0; }
THE_SHADOW_READ
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int at = 0; at < THE_COUNT; at++) {
        float2 st = float2((512.0 + float(at - THE_COUNT / 2)) / 1024.0, 0.5);
        float lit[2] = { 0.0, 0.0 };
        for (uint pixel = 0u; pixel < 256u; pixel++) {
            view.flags = (pixel % 8u) << JITTER_PHASE_SHIFT;
            for (int turned = 0; turned < 2; turned++) {
                spiral_turn = turned == 1 ? spiral_turn_at(float2(float(pixel % 16u), float(pixel / 16u)))
                                          : float2(1.0, 0.0);
                lit[turned] += soft_shadow_over(false, 0u, st, 400.0, WIDEST_DOME_SUN_REACH, 1.0, 1.0, 0.0,
                                                1.0 / 1024.0, 0.2, false, true, float2(0.0, 0.0)) / 256.0;
            }
        }
        // A light's, on a surface nearly edge-on to it, 20 under the strip.
        float close = soft_shadow_over(false, 0u, st, 220.0, WIDEST_SHADOW_REACH, 5.0, 1.0, 4.0,
                                       1.0 / 1024.0, 0.2, false, false, float2(0.0, 0.0));
        // A sun's behind a camera card whose shadow has no strength, at the edge of its atlas.
        float card = soft_shadow_over(true, 0u, float2(1.0, 0.5), 400.0, 2.0 / 1024.0, 1.0, 1.0, 0.0,
                                      1.0 / 1024.0, 0.002, false, true, float2(0.0, 0.0));
        results[at] = float4(lit[0], lit[1], close, card);
    }
}
"""


def test_a_thin_caster_shadows_every_point_under_it_from_a_dome_s_sun(tmp_path: Path):
    reading = "\n".join(
        line for line in SCENE_RENDER_SHADOW_READ_SLANG.splitlines() if not line.startswith("[[vk::binding")
    )
    slang = SHAFT_HARNESS.replace("THE_SHADOW_READ", reading).replace("THE_SHAFT_WIDTH", str(SHAFT_WIDTH))
    results = evaluated_on_the_cpu(tmp_path, slang, [(0.0, 0.0, 0.0, 0.0)], 41)

    fixed, turned, close, card = numpy.array(results).T
    assert fixed.max() == 1.0, "a fixed spiral misses the shaft in places, and leaves them lit"
    assert turned.max() < 0.97 and turned.min() > 0.5, turned
    step, fixed_step = (float(numpy.abs(numpy.diff(lit)).max()) for lit in (turned, fixed))
    assert step < 0.07 < 0.14 < fixed_step, "the shadow has no edge under its middle"
    assert close[20] == 0.0, "a light's shadow is kept just under its caster, on a surface nearly edge-on to it"
    assert card.min() == 1.0, "a card's shadow keeps its strength where the card blocks every sample"


#: A dome sun's shadow evaluated on the CPU, on a plane through the middle of a scene 10 in radius, facing
#: each case's first three numbers: of a roof the fourth number before all of it, as the sun sees it.
LEANING_HARNESS = """
struct View { uint flags; uint light_count; };
static View view;
static const float PI = 3.14159265358979;
float4 row_of_the_tile(uint row) {
    float4 rows[6] = { THE_TILE };
    return rows[row];
}
static float3 faces;
static float roof;
struct Views { float4 Load(int3 at) { return 0.0; } };
struct Atlas {
    // How deep the roof is where the sun sees it at a texel: its rows are ten times a unit long and square.
    float stored(float2 texel) {
        float2 at = (texel + 0.5) / 1024.0 * 2.0 - 1.0;
        float3 forward = row_of_the_tile(4u).xyz;
        float3 beside = 100.0 * (at.x * row_of_the_tile(0u).xyz + at.y * row_of_the_tile(1u).xyz);
        return 1.0 / (1.0 + 10.0 - dot(beside, faces) / dot(forward, faces) - roof);
    }
    float4 Load(int3 at) { return float4(stored(float2(at.xy)), 0.0, 0.0, 0.0); }
    float4 Gather(float2 uv) {
        float2 corner = floor(uv * SHADOW_ATLAS_SIZE + 0.5) - 1.0;
        return float4(stored(corner + float2(0.0, 1.0)), stored(corner + float2(1.0, 1.0)),
                      stored(corner + float2(1.0, 0.0)), stored(corner));
    }
    void GetDimensions(out uint width, out uint height) { width = 1u; height = 1u; }
};
static Views shadow_views;
static Atlas shadow_atlas;
static Atlas card_shadow_atlas;
float4 texel_of(Views data, uint index) { return index == 0u ? float4(0.0, 1.0, 0.1, 1.0) : row_of_the_tile(index - THE_FIRST_TILE); }
THE_SHADOW_READ
RWStructuredBuffer<float4> cases;
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    view.flags = view.light_count = 0u;
    for (int at = 0; at < THE_COUNT; at++) {
        faces = cases[at].xyz;
        roof = cases[at].w;
        spiral_turn = spiral_turn_at(float2(float(at), 0.0));
        float3 origin = float3(0.0, 0.0, 0.0);
        results[at] = float4(shadow_reaching_of(true, 0u, origin, faces, -row_of_the_tile(4u).xyz, origin), 0.0, 0.0, 0.0);
    }
}
"""


def test_a_dome_s_sun_neither_lights_a_leaning_wall_through_a_roof_nor_shadows_it_by_itself(tmp_path: Path):
    reading = "\n".join(
        line for line in SCENE_RENDER_SHADOW_READ_SLANG.splitlines() if not line.startswith("[[vk::binding")
    )
    forward = numpy.array([-0.6, -0.64, -0.48])
    tile = orthographic_tile(forward, (numpy.zeros(3), 10.0))
    rows = ", ".join(f"float4({', '.join(repr(float(number)) for number in row)})" for row in tile)
    across, up = (numpy.array(tile[row][:3]) * 10.0 for row in (0, 1))
    cases = []
    for leaning in (across, -across, up, -up, (across - up) / math.sqrt(2.0)):
        # Leaning by 70 degrees.
        normal = math.cos(math.radians(70.0)) * -forward + math.sin(math.radians(70.0)) * leaning
        cases += [(*normal.tolist(), 1.0), (*normal.tolist(), 0.0)]
    slang = LEANING_HARNESS.replace("THE_SHADOW_READ", reading).replace("THE_TILE", rows)
    slang = slang.replace("THE_FIRST_TILE", f"{FIRST_TILE_AFTER_THE_LIGHTS}u")
    results = evaluated_on_the_cpu(tmp_path, slang, cases, len(cases))

    assert [lit for lit, *_ in results] == [0.0, 1.0] * 5


def test_the_scene_s_flags_count_the_frames_of_the_jitter(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=ValueInput(True))
    states.waiting.append(SceneState(a_floor_under_a_studio_dome(tmp_path)))
    for _ in range(JITTER_PHASES + 1):
        each_frame(ctx)

    draws = matte_kernel(ctx).draws
    flags = [struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])[-4] for draw in draws]
    phases = [(flag >> JITTER_PHASE_SHIFT) & 7 for flag in flags]
    assert phases == [*range(JITTER_PHASES), 0]
    assert not any(flag >> FACE_POINT_COUNT_SHIFT for flag in flags), "the phase stays below the face points"
