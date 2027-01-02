# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light that soaks into skin, wax and the like is kept apart from the light its surface mirrors,
spread over that surface alone, as far as the profile it is spread by says, and a scene without such a
surface draws and holds nothing for it."""

from __future__ import annotations

import math
import shutil
import subprocess
from pathlib import Path
from typing import Any

import numpy
import pytest
from materialx_stand_ins import TARGETS, StandInGpu, StandInTextures, a_scene_render_s_materials, drawn_by, is_matte, passes_until, ready_passes, view_from
from tatolab.scene import scene_render_values_built_in
from tatolab.scene.scene_render_frame_passes import (
    HDR_COLOR,
    HDR_COLOR_FORMAT,
    SHOWN_AS_IT_ARRIVES,
    SHOWN_AS_IT_ARRIVES_FORMAT,
    PassTargets,
)
from tatolab.scene.scene_render_lamps_landing import LEFT_FORMATS
from tatolab.scene.scene_render_materialx import BINDINGS
from tatolab.scene.scene_render_soaked_light import (
    ALONG_COLUMNS_FRAGMENT_SLANG,
    ALONG_ROWS_FRAGMENT_SLANG,
    COLOR_OF_THE_SOAKED_LIGHT,
    LIGHT_SOAKED_IN,
    SOAKED_LIGHT_ALONG_ROWS,
    SOAKED_LIGHT_OUTPUT_FORMATS,
    SOAKED_LIGHT_TARGETS,
    WHERE_LIGHT_SOAKED_IN,
    SoakedLight,
    with_the_soaked_light_drawn_apart,
)
from tatolab.scene.scene_render_surface_shaders import MaterialXDocument, SurfaceKind, generated_shader, surface_fragment

SURFACE = """<?xml version="1.0"?>
<materialx version="1.39">
  <THE_MODEL name="surface" type="surfaceshader">
    THE_INPUTS
  </THE_MODEL>
  <surfacematerial name="parquet" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="surface" />
  </surfacematerial>
</materialx>
"""


#: A camera five ahead of the surfaces, facing them.
VIEW = (((1.0, 0.0, 0.0, 0.0), (0.0, 1.0, 0.0, 0.0), (0.0, 0.0, -1.001, 4.9), (0.0, 0.0, -1.0, 5.0)), *view_from((0.0, 0.0, 5.0))[1:])


def a_document(tmp_path: Path, inputs: "dict[str, float]", model: str = "open_pbr_surface") -> Path:
    document = tmp_path / f"{model}{len(list(tmp_path.iterdir()))}.mtlx"
    written = "".join(f'<input name="{name}" type="float" value="{value}" />' for name, value in inputs.items())
    document.write_text(SURFACE.replace("THE_MODEL", model).replace("THE_INPUTS", written))
    return document


def skin(tmp_path: Path) -> Path:
    return a_document(tmp_path, {"subsurface_weight": 1.0})


@pytest.mark.parametrize(
    ("model", "inputs", "soaks"),
    [
        ("open_pbr_surface", {"subsurface_weight": 0.3}, True),
        ("open_pbr_surface", {"subsurface_weight": 0.0}, False),
        ("open_pbr_surface", {}, False),
        ("standard_surface", {"subsurface": 1.0}, True),
        ("standard_surface", {}, False),
        ("disney_principled", {"subsurface": 0.5}, True),
        ("gltf_pbr", {}, False),
    ],
)
def test_light_soaks_into_the_materials_that_say_so(tmp_path: Path, model: str, inputs: "dict[str, float]", soaks: bool):
    document = str(a_document(tmp_path, inputs, model))
    assert generated_shader(SurfaceKind(MaterialXDocument(document, None), False)).soaks == soaks
    assert not generated_shader(SurfaceKind(MaterialXDocument(document, None), True)).soaks, "a see-through one"


def test_light_soaks_into_a_material_the_stage_gives_a_share_of_it(tmp_path: Path):
    gpu = StandInGpu()
    textures = StandInTextures(a_document(tmp_path, {}), given=[("surface:subsurface_weight", [0.5])])
    (surface, *_spread) = ready_passes(a_scene_render_s_materials(gpu), gpu, textures, view=VIEW)
    assert LIGHT_SOAKED_IN in surface.arguments["color_targets"]


def test_a_soaking_surface_tells_it_is_as_near_as_itself_while_surfaces_tell_what_they_mirror(tmp_path: Path):
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    materials.surfaces.tell_what_they_mirror = True
    (surface, *_spread) = ready_passes(materials, gpu, StandInTextures(skin(tmp_path)), view=VIEW)

    drawn_apart = [LIGHT_SOAKED_IN, COLOR_OF_THE_SOAKED_LIGHT, WHERE_LIGHT_SOAKED_IN]
    assert surface.arguments["color_targets"] == [TARGETS[HDR_COLOR], TARGETS[SHOWN_AS_IT_ARRIVES], *drawn_apart]
    asked_for = next(each.arguments for each in gpu.requests if each.built is surface.kernel)
    assert asked_for["color_attachment_formats"] == [HDR_COLOR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT, *SOAKED_LIGHT_OUTPUT_FORMATS]


def test_a_soaking_surface_s_shader_compiles(tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragments with")
    kind = SurfaceKind(MaterialXDocument(str(skin(tmp_path)), None), False)
    shader = generated_shader(kind)
    surfaces = (surface_fragment(each, shader, BINDINGS) for each in (kind, kind.telling(True)))
    fragments = (*surfaces, ALONG_ROWS_FRAGMENT_SLANG, ALONG_COLUMNS_FRAGMENT_SLANG)
    for number, fragment in enumerate(fragments):
        (tmp_path / f"{number}.slang").write_text(fragment)
        command = [slangc, f"{number}.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", f"{number}.spv"]
        compiled = subprocess.run(command, cwd=tmp_path, capture_output=True, text=True)
        assert compiled.returncode == 0, compiled.stderr[-4000:]


@pytest.fixture(autouse=True)
def _targets_hold_the_soaked_light(monkeypatch: pytest.MonkeyPatch) -> None:
    for name in SOAKED_LIGHT_TARGETS:
        monkeypatch.setitem(TARGETS, name, name)


def test_the_light_is_spread_right_after_the_opaque_surfaces(tmp_path: Path):
    gpu, both = StandInGpu(), {"opaque": [(0, 6)], "see_through": [(12, 6, (0.0, 0.0, 0.0))]}
    surface, along_rows, along_columns, see_through = ready_passes(
        a_scene_render_s_materials(gpu), gpu, StandInTextures(skin(tmp_path), **both), view=VIEW
    )

    drawn_apart = [LIGHT_SOAKED_IN, COLOR_OF_THE_SOAKED_LIGHT, WHERE_LIGHT_SOAKED_IN]
    assert surface.arguments["color_targets"] == [TARGETS[HDR_COLOR], *drawn_apart]
    assert not set(drawn_apart) & set(surface.arguments["keep"]), "the first drawn into them clears the frame before's"
    asked_for = next(each.arguments for each in gpu.requests if each.built is surface.kernel)
    assert asked_for["color_attachment_formats"] == [HDR_COLOR_FORMAT, *SOAKED_LIGHT_OUTPUT_FORMATS]

    assert along_rows.arguments["color_targets"] == [SOAKED_LIGHT_ALONG_ROWS]
    assert along_columns.arguments["color_targets"] == along_columns.arguments["keep"] == [TARGETS[HDR_COLOR]]
    assert SOAKED_LIGHT_ALONG_ROWS in along_columns.arguments["bindings"].values()
    assert see_through.arguments["color_targets"][0] == TARGETS[HDR_COLOR]
    assert {each.enabled_by for each in (surface, along_rows, along_columns)} == {SoakedLight.FLAG}


TWO_SOAKING_CLOSURES = """<?xml version="1.0"?>
<materialx version="1.39">
  <subsurface_bsdf name="red" type="BSDF"><input name="color" type="color3" value="1, 0, 0" /></subsurface_bsdf>
  <subsurface_bsdf name="blue" type="BSDF"><input name="color" type="color3" value="0, 0, 1" /></subsurface_bsdf>
  <mix name="both" type="BSDF">
    <input name="fg" type="BSDF" nodename="red" />
    <input name="bg" type="BSDF" nodename="FILLED_WITH" />
    <input name="mix" type="float" value="0.5" />
  </mix>
  <surface name="surface" type="surfaceshader"><input name="bsdf" type="BSDF" nodename="both" /></surface>
  <surfacematerial name="parquet" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="surface" />
  </surfacematerial>
</materialx>
"""


def test_two_soaking_closures_in_one_material_keep_their_own_colors_where_light_lands(tmp_path: Path):
    for filled_with, soaks in (("blue", False), ("plain", True)):
        plain = '<oren_nayar_diffuse_bsdf name="plain" type="BSDF" />\n  <mix '
        document = tmp_path / f"{filled_with}.mtlx"
        document.write_text(TWO_SOAKING_CLOSURES.replace("FILLED_WITH", filled_with).replace("<mix ", plain))
        assert generated_shader(SurfaceKind(MaterialXDocument(str(document), None), False)).soaks == soaks


def test_a_soaking_surface_waits_for_what_spreads_its_light_whichever_way_it_is_drawn(tmp_path: Path):
    gpu, textures = StandInGpu(), StandInTextures(skin(tmp_path))
    materials = a_scene_render_s_materials(gpu)
    passes_until(materials, gpu, textures, lambda drawn: bool(gpu.requests), view=VIEW)
    (surface,) = gpu.requests
    surface.state = "ready"

    materials.surfaces.tell_what_they_mirror = True
    (waiting,) = drawn_by(materials, gpu, textures, view=VIEW)
    assert is_matte(waiting) and len(gpu.requests) > 2, "the kernels spreading the light are asked for"
    for each in gpu.requests:
        each.state = "ready" if "telling" not in each.arguments["label"] else each.state
    (drawn, *_spread) = drawn_by(materials, gpu, textures, view=VIEW)
    assert drawn.kernel is surface.built


@pytest.mark.parametrize("soaks", [True, False])
@pytest.mark.parametrize("told", [True, False])
def test_a_soaking_surface_at_rest_adds_its_lamps_up_itself(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, soaks: bool, told: bool
):
    monkeypatch.setattr(scene_render_values_built_in, "RESTED_AFTER_SECONDS", 0.0)
    gpu, textures = StandInGpu(), StandInTextures(a_document(tmp_path, {"subsurface_weight": float(soaks)}))
    materials = a_scene_render_s_materials(gpu)
    materials.surfaces.tell_what_they_mirror = told
    reading = ready_passes(materials, gpu, textures, view=VIEW)[0]
    left = tuple(f"left {number}" for number in range(len(LEFT_FORMATS)))
    for _frame in range(3):
        materials.surfaces.values_built_in.leave_the_lamps_in(left)
        at_rest = drawn_by(materials, gpu, textures, view=VIEW)[0]
        gpu.build_all()

    assert at_rest.kernel is not reading.kernel, "its values are built in"
    asked_for = next(each.arguments for each in gpu.requests if each.built is at_rest.kernel)
    assert len(asked_for["color_attachment_formats"]) == len(at_rest.arguments["color_targets"])
    if soaks:
        assert at_rest.arguments["color_targets"] == reading.arguments["color_targets"]
        assert "area_lights_reaching(N, N, -1.0);" in asked_for["fragment_source"]
    else:
        assert at_rest.arguments["color_targets"] == [TARGETS[HDR_COLOR], *left]
    assert materials.surfaces.values_built_in.lamps_are_left != soaks


def test_every_soaking_surface_after_the_first_is_drawn_beside_it(tmp_path: Path):
    gpu, textures = StandInGpu(), StandInTextures(skin(tmp_path))
    wax = a_document(tmp_path, {"subsurface": 1.0}, "standard_surface")
    textures.materialx_materials.append({**textures.materialx_materials[0], "index": 2, "path": "/Wax", "document": str(wax)})
    first, second, *spread = ready_passes(a_scene_render_s_materials(gpu), gpu, textures, view=VIEW)
    assert LIGHT_SOAKED_IN not in first.arguments["keep"]
    assert LIGHT_SOAKED_IN in second.arguments["keep"]
    assert len(spread) == 2, "spread once for them all"


def test_a_scene_light_soaks_into_nothing_of_asks_for_nothing(tmp_path: Path):
    gpu = StandInGpu()
    (surface,) = ready_passes(a_scene_render_s_materials(gpu), gpu, StandInTextures(a_document(tmp_path, {})))
    assert surface.arguments["color_targets"] == [TARGETS[HDR_COLOR]]
    assert surface.enabled_by is None
    assert len(gpu.requests) == 1


def test_a_target_held_once_asked_for_is_of_the_others_size_and_let_go_of_with_them():
    held: "list[Any]" = []

    class Texture:
        def __init__(self, width: int, height: int) -> None:
            self.width, self.height, self.closed = width, height, False

        def close(self) -> None:
            self.closed = True

    class Gpu:
        def acquire_texture(self, width: int, height: int, *_: Any, **__: Any) -> Texture:
            held.append(Texture(width, height))
            return held[-1]

    targets = PassTargets({"light": ("rgba16_float", [])}, once_asked_for={"soaked": ("rgba16_float", [])})
    targets.fit(Gpu(), 64, 32)
    assert len(held) == 1
    soaked = targets["soaked"]
    assert (soaked.width, soaked.height) == (64, 32)
    assert targets["soaked"] is soaked
    targets.fit(Gpu(), 32, 32)
    assert soaked.closed and len(held) == 3


#: A wall a hundred pixels to a unit, seen straight on: lit left of x = 64, light soaking into all but
#: what is right of x = 100, its red, green and blue coming out from `FARTHEST` of a unit and less.
FARTHEST = 0.06
HARNESS = """
struct Rays { float4 origin; float4 origin_x; float4 origin_y; float4 direction; float4 direction_x; float4 direction_y; };
static const Rays rays = { float4(0.0), float4(0.64, 0.0, 0.0, 0.0), float4(0.0, 0.64, 0.0, 0.0), float4(0.0, 0.0, 1.0, 0.0), float4(0.0), float4(0.0) };
struct Lit {
    float4 Load(int3 at) { return at.x > 100 ? float4(0.0) : float4(float3(at.x < EDGE ? 1.0 : 0.0), FARTHEST); }
    void GetDimensions(out uint width, out uint height) { width = height = 128u; }
};
struct Placed { float4 Load(int3 at) { return float4(2.0, 0.0, 0.5, 0.1); } };
static const Lit soaked_light_drawn = {};
static const Placed soaked_place = {};
THE_CODE
RWStructuredBuffer<float4> results;
[shader("compute")] [numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    for (int x = 0; x < 128; x++) results[x] = spread_along(int2(x, 64), int2(1, 0));
}
"""
CPP_MAIN = """
#include <cstdio>
int main() {
    static float4 written[128];
    GlobalParams_0 globals{};
    globals.results_0.data = written;
    globals.results_0.count = 128;
    _evaluate(nullptr, nullptr, &globals);
    for (auto& each : written) std::printf("%g %g %g %g\\n", each.x, each.y, each.z, each.w);
    return 0;
}
"""


def evaluated(tmp_path: Path, harness: str) -> "numpy.ndarray":
    """The 128 `results` the entry point `evaluate` of `harness` writes, run on the processor."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate it on the processor")
    (tmp_path / "spread.slang").write_text(harness)
    translate = [slangc, "spread.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "spread.cpp"]
    translated = subprocess.run(translate, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "spread.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN)
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "spread", "spread.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    run = subprocess.run([str(tmp_path / "spread")], capture_output=True, text=True, check=True)
    return numpy.array([[float(number) for number in line.split()] for line in run.stdout.splitlines()])


def spread_over_the_wall(tmp_path: Path, edge: int) -> "numpy.ndarray":
    """What each pixel of a row of the wall, lit left of `edge`, shows once the light is spread."""
    code = ALONG_ROWS_FRAGMENT_SLANG[ALONG_ROWS_FRAGMENT_SLANG.index("static const int MOST_READ") :]
    code = code[: code.index("float4 main(")]
    return evaluated(tmp_path, HARNESS.replace("THE_CODE", code).replace("EDGE", str(edge)).replace("FARTHEST", str(FARTHEST)))


def comes_out_past(x: float, d: float) -> float:
    """The share of light that goes in along a line and comes out farther than `x` to one side of it, of
    all that comes out on that side, by the profile (e^(-r/d) + e^(-r/3d)) / (8 pi d r)."""
    angles = (numpy.arange(4000) + 0.5) / 4000 * math.pi / 2
    left = lambda u: numpy.exp(-u / numpy.cos(angles)).mean()  # noqa: E731
    return 0.25 * left(x / d) + 0.75 * left(x / (3 * d))


def test_light_reaches_as_far_into_the_dark_as_the_profile_says(tmp_path: Path):
    shown = spread_over_the_wall(tmp_path, edge=64)
    for pixel in (64, 66, 70, 76, 84):
        past_the_edge = (pixel + 0.5 - 64) / 100
        expected = [0.5 * comes_out_past(past_the_edge, FARTHEST * share) for share in (1.0, 0.5, 0.1)]
        assert shown[pixel, :3] == pytest.approx(expected, abs=0.02), f"pixel {pixel}"


def test_light_stays_on_the_surface_it_soaks_into(tmp_path: Path):
    shown = spread_over_the_wall(tmp_path, edge=128)
    assert shown[:101, :3] == pytest.approx(1.0), "a wall lit alike stays so up to its edge"
    assert not shown[101:].any(), "and lights nothing past it"


#: A surface a light of 1 lands on, `SHARE` of it soaking in, the rest of which shines 0.25.
DRAWN_APART = """
struct VertexToFragment { float camera_depth; float3 tint; };
static float3 soaked_light = float3(SHARE);
static float3 soaked_color = float3(0.5);
static float3 soaked_radius = float3(RADIUS, 0.5 * RADIUS, 0.0);
static float3 soaked_share = float3(SHARE);
THE_CODE
RWStructuredBuffer<float4> results;
[shader("compute")] [numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    VertexToFragment fragment;
    fragment.camera_depth = 2.0;
    fragment.tint = float3(1.0);
    DrawnWithSoakedLight drawn = drawn_apart(fragment);
    results[0] = drawn.light;
    results[1] = drawn.soaked;
    results[2] = drawn.color;
}
"""


def drawn_apart(tmp_path: Path, share: float, radius: float) -> "numpy.ndarray":
    """What a surface `share` of the light soaks into, as far as `radius`, draws: its light, the light
    that soaked in, and the color that comes back in."""
    source = "float4 main(VertexToFragment fragment) : SV_Target { return float4(0.25, 0.25, 0.25, 1.0); }"
    code = with_the_soaked_light_drawn_apart(source, False).replace(" main(", " drawn_apart(")
    return evaluated(tmp_path, DRAWN_APART.replace("THE_CODE", code).replace("SHARE", str(share)).replace("RADIUS", str(radius)))


@pytest.mark.parametrize("share", [1.0, 0.3, 0.02])
def test_what_comes_back_goes_by_the_share_that_soaks_in_and_what_is_spread_does_not(tmp_path: Path, share: float):
    light, soaked, color, *_ = drawn_apart(tmp_path, share, radius=0.01)
    assert light[:3] == pytest.approx(0.25)
    assert soaked[:3] == pytest.approx(1.0), "all the light that lands, so an edge of the share is no edge of light"
    assert soaked[3] > 0.0
    assert color[:3] ** 2 == pytest.approx(0.5 * share, rel=1e-4), "which light from behind is colored by too"


@pytest.mark.parametrize(("share", "radius", "stays"), [(0.0, 0.01, 0.0), (0.7, 0.0, 0.35), (0.7, 1e-9, 0.35)])
def test_light_that_goes_nowhere_stays_in_the_picture_s_light(tmp_path: Path, share: float, radius: float, stays: float):
    light, soaked, *_ = drawn_apart(tmp_path, share, radius)
    assert light[:3] == pytest.approx(0.25 + stays)
    assert not soaked.any(), "and the surfaces beside take none of it"


@pytest.mark.parametrize("model", ["open_pbr_surface", "standard_surface", "disney_principled"])
def test_each_closure_carries_the_share_that_soaks_in_as_it_does_the_light(tmp_path: Path, model: str):
    share = "subsurface_weight" if model == "open_pbr_surface" else "subsurface"
    document = a_document(tmp_path, {share: 1.0}, model)
    source = generated_shader(SurfaceKind(MaterialXDocument(str(document), None), False)).pixel_source
    soaked = [line.strip() for line in source.splitlines() if "result.soaked = " in line]
    soaks = [line.strip() for line in source.splitlines() if "result.soaks = " in line]
    assert soaked and soaks == [line.replace("soaked", "soaks") for line in soaked]
