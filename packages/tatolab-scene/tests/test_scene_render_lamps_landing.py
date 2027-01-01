# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The opaque surfaces whose lights' shadows rays all found leave their rect and disk lights to a pass
that lands them on the picture: what lands is what the surfaces' own shaders add up, for every
closure and through every layer."""

from __future__ import annotations

import shutil
import subprocess
import time
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import EditorViewInputs, ValueInput, a_camera_at, a_scene_render, kernel_labeled
from tatolab.scene import SceneState, scene_render_values_built_in
from tatolab.scene.scene_render_area_lights_reaching import AREA_LIGHTS_TOLD_SLANG
from tatolab.scene.scene_render_frame_passes import SHOWN_AS_IT_ARRIVES_FORMAT
from tatolab.scene.scene_render_lamps_landing import _NOTHING_LEFT_SLANG, LEFT_FORMATS, leaves_its_lamps, leaving_its_lamps
from tatolab.scene.scene_render_lamps_landing_shaders import FEW_LIGHTS_FRAGMENT_SLANG, LANDING_FRAGMENT_SLANG, LEFT_BINDINGS
from tatolab.scene.scene_render_materialx import BINDINGS
from tatolab.scene.scene_render_surface_shaders import MaterialXDocument, SurfaceKind, generated_shader, light_fragment
from test_scene_materialx_inputs import PARQUET
from test_scene_render_focus import A_LENS
from test_scene_render_traced_shadows import a_room

LANDING, FEW_LIGHTS, NOTHING_LEFT = (f"scene-render-{pass_}" for pass_ in ("lamps-landing", "lights-worth-adding", "nothing-left"))

# A material as MaterialX writes one: fuzz over a film over stone that scatters and mirrors twice.
SURFACE = """
struct BSDF { float3 response; float3 throughput; };
struct Shaded { float3 color; };
float3 mx_environment_irradiance(float3 N) {
    return float3(0.1, 0.2, 0.3) + area_lights_reaching(N, N, -1.0);
}
float3 mx_environment_radiance(float3 N, float3 V, float avgAlpha) {
    float3 FG = float3(0.2, 0.2, 0.2) * (1.0 + dot(N, V));
    float3 from_the_faces = float3(0.0, 0.0, 0.0);
    from_the_faces = area_lights_reaching(N, V, sqrt(avgAlpha)) * FG;
    return float3(0.05, 0.06, 0.07) + from_the_faces;
}
void scatters(float3 N, float3 color, float weight, inout BSDF bsdf) {
    float3 Li = mx_environment_irradiance(N);
    bsdf.response = Li * color * weight;
    bsdf.throughput = float3(1.0 - weight);
}
void mirrors(float3 N, float3 V, float alpha, float3 tint, float weight, inout BSDF bsdf) {
    float3 Li = mx_environment_radiance(N, V, alpha);
    bsdf.response = Li * tint * weight;
    bsdf.throughput = float3(0.8, 0.7, 0.9);
}
void layered(BSDF top, BSDF base, out BSDF result) {
    result.response = top.response + base.response * top.throughput;
    result.throughput = top.throughput * base.throughput;
}
void tinted(BSDF in1, float3 tint, out BSDF result) {
    result.response = in1.response * tint;
    result.throughput = in1.throughput;
}
[shader("fragment")]
float4 main(VertexToFragment fragment) : SV_Target
{
    traced_shadows_reach(fragment.clip_position, fragment.camera_depth);
    float occlusion = 0.9;
    float surfaceOpacity = 0.75;
    float3 V = normalize(u_viewPosition - fragment.world_position);
    BSDF fuzz = BSDF(float3(0.0),float3(1.0));
    scatters(STONE, float3(0.9, 0.5, 0.2), 0.1, fuzz);
    BSDF film = BSDF(float3(0.0),float3(1.0));
    mirrors(FILM, V, 0.01, float3(1.0, 1.0, 1.0), 0.6, film);
    BSDF stone = BSDF(float3(0.0),float3(1.0));
    scatters(STONE, float3(0.2, 0.3, 0.4), 0.9, stone);
    BSDF shine = BSDF(float3(0.0),float3(1.0));
    mirrors(STONE, V, 0.2, float3(0.9, 0.3, 0.1), 1.0, shine);
    BSDF back = BSDF(float3(0.0),float3(1.0));
    mirrors(STONE, V, 0.2, float3(0.1, 0.2, 0.3), 0.5, back);
    BSDF through = BSDF(float3(0.0),float3(1.0));
    scatters(STONE, float3(0.3, 0.1, 0.2), 0.3, through);
    BSDF lit;
    layered(shine, stone, lit);
    layered(back, lit, lit);
    layered(through, lit, lit);
    tinted(lit, float3(0.9, 0.8, 0.7), lit);
    layered(film, lit, lit);
    layered(fuzz, lit, lit);
    Shaded shaded;
    shaded.color = float3(0.0, 0.0, 0.0);
    shaded.color += occlusion * lit.response;
    shaded.color *= surfaceOpacity;
    return float4(shaded.color * fragment.tint, 1.0);
}
"""
HARNESS = """
struct VertexToFragment { float4 clip_position; float camera_depth; float3 world_position; float3 tint; };
static const float3 u_viewPosition = float3(0.0, 1.0, 3.0);
static const float3 STONE = normalize(float3(0.1, 1.0, 0.05));
static const float3 FILM = normalize(float3(-0.05, 1.0, 0.02));
static const bool THE_LIGHTS_LIGHT = true;
static const uint EVERY_FACE_TRACED = 2u;
static uint traced_faces;
static float reflections_found;
void traced_shadows_reach(float4 position, float depth) { traced_faces = EVERY_FACE_TRACED; }
// Any light that differs by the normal, the way it is seen along and the roughness.
float3 area_lights_reaching(float3 n, float3 v, float roughness) {
    return float3(5.0 + n.x * 9.0, 4.0 + n.z + v.y, 3.0 + roughness * 2.0) * (1.0 + 0.5 * dot(n, v));
}
THE_SURFACE
RWStructuredBuffer<float4> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {
    VertexToFragment fragment;
    fragment.clip_position = float4(0.0, 0.0, 0.0, 1.0);
    fragment.camera_depth = 2.5;
    fragment.world_position = float3(0.0, 0.0, 0.0);
    // A film is left as its brightness alone, which a colored tint would color.
    fragment.tint = float3(0.6, 0.6, 0.6);
    reflections_found = 0.5;
    results[0] = float4(DRAWN);
}
"""
LANDED_BY_HAND = """
float3 landed(Drawn drawn) {
    float3 roughness = unpacked_three(drawn.left_by.w);
    float3 v = normalize(u_viewPosition);
    float3 stone = unpacked_way(drawn.left_by.x);
    return drawn.light.rgb + drawn.left_scattered.rgb * area_lights_reaching(stone, stone, -1.0)
         + unpacked_color(drawn.left_mirrored.rgb) * area_lights_reaching(unpacked_way(drawn.left_by.y), v, roughness.x)
         + drawn.left_scattered.a * area_lights_reaching(unpacked_way(drawn.left_by.z), v, roughness.y);
}
"""
CPP_MAIN = """
#include <cstdio>
int main() {
    Vector<float, 4> written[1];
    GlobalParams_0 globals;
    globals.results_0.data = written;
    globals.results_0.count = 1;
    _evaluate(nullptr, nullptr, &globals);
    std::printf("%.9g %.9g %.9g\\n", written[0].x, written[0].y, written[0].z);
    return 0;
}
"""


def drawn(surface: str, drawing: str, tmp_path: Path) -> "list[float]":
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the surface on the CPU")
    written = HARNESS.replace("THE_SURFACE", surface).replace("DRAWN", drawing)
    (tmp_path / "surface.slang").write_text(written)
    translate = [slangc, "surface.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "surface.cpp"]
    translated = subprocess.run(translate, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "surface.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN)
    subprocess.run([compiler, "-std=c++17", "-w", "-o", "surface", "surface.cpp"], cwd=tmp_path, check=True)
    run = subprocess.run([str(tmp_path / "surface")], capture_output=True, text=True, check=True)
    return [float(number) for number in run.stdout.split()]


def test_what_a_surface_leaves_is_what_its_lamps_would_have_lit_it_with(tmp_path: Path) -> None:
    assert leaves_its_lamps(SURFACE)
    leaving = leaving_its_lamps(SURFACE, "fragment.tint") + LANDED_BY_HAND

    itself = drawn(SURFACE, "main(fragment)", tmp_path)
    alone = drawn(leaving, "main(fragment).light", tmp_path)
    with_what_lands = drawn(leaving, "landed(main(fragment)), 1.0", tmp_path)

    assert with_what_lands == pytest.approx(itself, rel=1e-3)
    # Its own depth, as what the picture's depth is of may be a cut-out it lies behind.
    left = "main(fragment).left_mirrored.a, unpacked_three(main(fragment).left_by.w).z, 0.0, 0.0"
    assert drawn(leaving, left, tmp_path) == pytest.approx([2.5, 0.5, 0.0], abs=0.005)
    # Past 2 to the 23 a float holds no halves, so a whole number is read back as it is.
    full = "unpacked_three(packed_three(float3(0.8, 1.0, 1.0))), 0.0"
    assert drawn(leaving, full, tmp_path) == pytest.approx([0.8, 1.0, 1.0], abs=0.002)
    assert all(left < whole for left, whole in zip(alone, itself))
    assert leaving.count("area_lights_reaching(") == LANDED_BY_HAND.count("area_lights_reaching("), "it adds none of them up"


def test_how_much_a_surface_mirrors_goes_by_the_lamps_light_too(tmp_path: Path) -> None:
    """A surface 4 bright that mirrors a quarter of it, a tenth were it lit evenly."""
    share = LANDING_FRAGMENT_SLANG[LANDING_FRAGMENT_SLANG.index("float share_mirrored(") :].partition("\n}\n")[0] + "\n}\n"
    told = "packed_beside(float3(0.3, 2.0, 0.0), float3(step_of_brightness(4.0), 0.25, 0.1))"
    share = share.replace("left_mirrored.Load(int3(pixel, 0)).rgb", told)
    leaving = leaving_its_lamps(SURFACE, None) + share

    shares = drawn(leaving, "share_mirrored(0, 0.0, 0.0), share_mirrored(0, 4.0, 4.0), share_mirrored(0, 60.0, 0.0), 0.0", tmp_path)
    assert shares == pytest.approx([0.25, 0.625, 0.1], abs=0.01)
    assert drawn(leaving, f"unpacked_color({told}), 0.0", tmp_path) == pytest.approx([0.3, 2.0, 0.0], rel=1e-3)
    untold = drawn(leaving.replace(told, "packed_beside(float3(0.3, 2.0, 0.0), 0.0)"), "share_mirrored(0, 4.0, 4.0), 0.0, 0.0, 0.0", tmp_path)
    assert untold == [0.0, 0.0, 0.0]


@pytest.mark.parametrize(
    "closure, leaves",
    [
        ("mx_dielectric_bsdf<CLOSURE_TYPE_INDIRECT>(data, 1.0, float3(1.0, 1.0, 1.0), 1.5, rough, false, 0.0, N);", True),
        ("mx_dielectric_bsdf<CLOSURE_TYPE_INDIRECT>(data, 1.0, float3(1.0, 1.0, 1.0), 1.5, rough, sends_back, 0.0, N);", False),
        ("mx_translucent_bsdf<CLOSURE_TYPE_INDIRECT>(data, 0.5, color, N, it);", False),
        ("static const bool surface_geometry_thin_walled_built_in = false;\nmx_translucent_bsdf<CLOSURE_TYPE_INDIRECT>(N);", True),
        ("static const bool surface_geometry_thin_walled_built_in = true;\nmx_translucent_bsdf<CLOSURE_TYPE_INDIRECT>(N);", False),
    ],
)
def test_a_surface_lit_from_behind_or_sending_light_back_keeps_its_lamps(closure: str, leaves: bool) -> None:
    assert leaves_its_lamps(SURFACE + closure) is leaves


@pytest.mark.parametrize("source", [FEW_LIGHTS_FRAGMENT_SLANG, LANDING_FRAGMENT_SLANG, _NOTHING_LEFT_SLANG, "a material", "a mirror"])
def test_the_shaders_compile(source: str, tmp_path: Path) -> None:
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    if source in ("a material", "a mirror"):
        document = tmp_path / "parquet.mtlx"
        document.write_text(PARQUET)
        kind = SurfaceKind(MaterialXDocument(str(document), None), False, source == "a mirror")
        source = leaving_its_lamps(light_fragment(kind, generated_shader(kind), BINDINGS), "fragment.tint")
        assert source.count('[shader("fragment")]') == source.count('[shader("fragment")]\nDrawn main(') == 1, "it has one entry"
    (tmp_path / "pass.slang").write_text(source)
    compile_it = [slangc, "pass.slang", "-target", "spirv", "-stage", "fragment", "-entry", "main", "-o", "pass.spv"]
    compiled = subprocess.run(compile_it, cwd=tmp_path, capture_output=True, text=True)
    assert compiled.returncode == 0, compiled.stderr


def frames_until(each_frame: Any, ctx: Any, drawn_as_wanted: Any) -> "list[Any]":
    """The kernels the first frame `drawn_as_wanted` holds for draws with, in turn, each asked for built
    between two frames."""
    gives_up = time.monotonic() + 60.0
    built = 0
    while time.monotonic() < gives_up:
        assert each_frame(ctx) is not False
        batch = ctx.gpu_limited_access.batches[-1]
        if drawn_as_wanted(batch):
            return batch
        waiting = ctx.gpu_limited_access.requested[built:]
        built += len(waiting)
        for request in waiting:
            request.build()
        time.sleep(0.01)
    raise AssertionError("the frame wanted never came")


@pytest.mark.parametrize("lens_blurs", [False, True])
def test_surfaces_at_rest_leave_their_lamps_to_passes_right_after_them(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, lens_blurs: bool
) -> None:
    monkeypatch.setattr(scene_render_values_built_in, "RESTED_AFTER_SECONDS", 0.0)
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(lens_blurs), traces_rays=True)
    room = a_room(tmp_path)
    if lens_blurs:
        room.write_text(room.read_text() + A_LENS[A_LENS.index("def Camera") :])
    states.waiting.append(SceneState(str(room)))

    def leaves(kernel: Any) -> bool:
        return kernel.arguments.get("color_attachment_formats", [])[1:] == [*LEFT_FORMATS]

    batch = frames_until(each_frame, ctx, lambda batch: any(map(leaves, batch)))
    nothing_left, few_lights, landing = (kernel_labeled(ctx, label) for label in (NOTHING_LEFT, FEW_LIGHTS, LANDING))
    (leaving, *others) = [kernel for kernel in batch if leaves(kernel)]
    assert others == [], "the room's surfaces share a shader"
    order = [batch.index(kernel) for kernel in (nothing_left, leaving, few_lights, landing)]
    assert order == sorted(order) and order[2:] == [order[1] + 1, order[1] + 2]

    left = nothing_left.draws[-1]["color_targets"]
    surface = leaving.draws[-1]
    assert surface["color_targets"][1:] == left and all(target in surface["keep"] for target in left)
    lands = landing.draws[-1]
    assert [lands["bindings"][name] for name in LEFT_BINDINGS] == left
    light, shown_as_it_arrives = lands["color_targets"]
    assert lands["keep"] == lands["color_targets"] and surface["color_targets"][0] is light
    # How much a surface mirrors goes by all its light, so the pass landing the last of it writes it.
    assert shown_as_it_arrives.format == SHOWN_AS_IT_ARRIVES_FORMAT
    assert ("mirrored_were_it_even)), fragment" in leaving.arguments["fragment_source"]) == lens_blurs


def test_nothing_is_landed_while_no_surface_leaves_its_lamps(tmp_path: Path) -> None:
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    assert each_frame(ctx) is not False

    assert not {kernel_labeled(ctx, label) for label in (NOTHING_LEFT, FEW_LIGHTS, LANDING)} & set(ctx.gpu_limited_access.batches[-1])


def test_the_pass_adding_the_lights_up_reads_the_shadows_no_ray_found() -> None:
    assert "shadow_atlas" not in FEW_LIGHTS_FRAGMENT_SLANG
    assert LANDING_FRAGMENT_SLANG.count("float shadow_reaching(") == 1
    assert "shadow_reaching_of(false, light, world, n, towards_the_light, light_position)" in LANDING_FRAGMENT_SLANG
    assert "// The shares are of the light before its shadow." not in LANDING_FRAGMENT_SLANG


def test_the_passes_adding_the_lights_up_tell_a_recording_how_many_they_worked_out() -> None:
    assert FEW_LIGHTS_FRAGMENT_SLANG.count(AREA_LIGHTS_TOLD_SLANG) == LANDING_FRAGMENT_SLANG.count(AREA_LIGHTS_TOLD_SLANG) == 1
