# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render hands on how near what each pixel shows is: what a mirror shows as far away as its light
travels, found only while the camera's lens blurs."""

from __future__ import annotations

import re
import shutil
import struct
import subprocess
import time
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render
from tatolab.scene import SceneState, _native
from tatolab.scene.scene_render_depth_shown import (
    DEPTH_SHOWN_FRAGMENT_SLANG,
    DEPTH_SHOWN_PUSH_CONSTANT_FORMAT,
    HANDED_ON_NEARNESS_BINDING,
    HOW_FAR_FORMAT,
    MARCH_MET_BINDING,
    MIRRORED_SHARE_BINDING,
    RAYS_MET_FOR_THE_DEPTH_BINDING,
    SURFACES_NEARNESS_BINDING,
    depth_shown_numbers,
)
from tatolab.scene.scene_render_reflections import (
    REFLECTIONS_SPARSE_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG,
    REFLECTIONS_TRACE_FRAGMENT_SLANG,
    REFLECTIONS_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG,
)
from test_scene_render_focus import A_LENS

OURS = ("scene-render-reflections-how-far", "scene-render-reflections-sparse-how-far", "scene-render-depth-shown")


def asked_for(ctx: Any) -> "dict[str, Any]":
    """What was asked for of the kernels finding it, by their labels."""
    return {each.arguments["label"]: each for each in ctx.gpu_limited_access.requested if each.arguments["label"] in OURS}


def a_lens_drawn(tmp_path: Path, lens: str = A_LENS, **inputs: Any) -> "tuple[Any, Any]":
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(True), **inputs)
    scene = tmp_path / "lens.usda"
    scene.write_text(lens)
    states.waiting.append(SceneState(str(scene)))
    each_frame(ctx)
    return each_frame, ctx


@pytest.mark.parametrize("traces_rays", [False, True])
def test_while_the_lens_blurs_the_march_keeps_how_far_it_went_and_the_pass_reads_it(tmp_path: Path, traces_rays: bool):
    each_frame, ctx = a_lens_drawn(tmp_path, traces_rays=traces_rays)
    asked = asked_for(ctx)
    assert set(asked) == set(OURS)
    each_frame(ctx)
    assert not any(each.state == "ready" for each in asked.values())
    drawn_with = {label: request.build() for label, request in asked.items()}
    each_frame(ctx)
    each_frame(ctx)

    march, shown = drawn_with[OURS[0]].draws[-1], drawn_with[OURS[2]].draws[-1]
    assert not drawn_with[OURS[1]].draws, "a small picture's march reads its whole depth"
    _light, how_far = march["color_targets"]
    assert shown["bindings"][MARCH_MET_BINDING] is how_far
    assert (shown["bindings"][RAYS_MET_FOR_THE_DEPTH_BINDING].width > 1) == traces_rays
    assert shown["push_constants"] and len(shown["push_constants"]) == struct.calcsize(DEPTH_SHOWN_PUSH_CONSTANT_FORMAT)
    assert shown["bindings"][SURFACES_NEARNESS_BINDING] is shown["bindings"][HANDED_ON_NEARNESS_BINDING]
    assert shown["bindings"][MIRRORED_SHARE_BINDING].format == "rgba8_unorm"


def test_until_the_kernels_are_built_the_picture_s_own_depth_is_handed_on(tmp_path: Path):
    each_frame, ctx, states, _, depth = a_scene_render(reflections=ValueInput(True))
    scene = tmp_path / "lens.usda"
    scene.write_text(A_LENS)
    states.waiting.append(SceneState(str(scene)))

    def depths_copied_out() -> int:
        before = len(ctx.gpu_limited_access.copies)
        each_frame(ctx)
        assert ctx.depth_shown.writes[-1].format == depth.writes[-1].format == "r32_float"
        return sum(source.startswith("r32_float") for source, _ in ctx.gpu_limited_access.copies[before:])

    assert depths_copied_out() == 1
    for request in asked_for(ctx).values():
        request.build()
    assert depths_copied_out() == 2


def test_a_kernel_that_cannot_be_built_leaves_the_picture_s_own_depth_and_is_warned_about_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    from tatolab.scene import scene_render_depth_shown

    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_depth_shown.log, "warning", lambda message, **_: warnings.append(message))
    each_frame, ctx = a_lens_drawn(tmp_path)
    refused = asked_for(ctx)[OURS[2]]
    refused.state, refused.refusal = "refused", "slangc said no"
    for _ in range(3):
        each_frame(ctx)
    assert warnings == ["Scene Render hands on its depth without what mirrors show: slangc said no"]
    assert len(ctx.depth_shown.writes) == 4


def drawn_until_built(tmp_path: Path, **inputs: Any) -> "tuple[Any, Any, Any]":
    """The node's frame, its context and the kernel of the pass, drawn until every kernel it asks for is built."""
    each_frame, ctx = a_lens_drawn(tmp_path, **inputs)
    shown = {label: request.build() for label, request in asked_for(ctx).items()}[OURS[2]]
    each_frame(ctx)
    assert len(shown.draws) == 1
    return each_frame, ctx, shown


def test_a_lens_turned_off_and_on_again_while_it_runs_hands_on_this_frame_s_depth_each_time(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    from tatolab.scene.scene_render_frame_program import SceneFrameProgram

    handed_on: "list[Any]" = []
    exported = SceneFrameProgram.exported
    monkeypatch.setattr(SceneFrameProgram, "exported", lambda self, ring: handed_on.append(ring) or exported(self, ring))
    focus_distance = ValueInput(None)
    each_frame, ctx, shown = drawn_until_built(tmp_path, focus_distance=focus_distance)

    def rings_handed_on() -> int:
        handed_on.clear()
        each_frame(ctx)
        return len({id(ring) for ring in handed_on})

    with_it = rings_handed_on()
    focus_distance.value = 0.0
    drawn = len(shown.draws)
    assert rings_handed_on() == with_it - 1 and len(shown.draws) == drawn, "the picture's own depth, twice"
    focus_distance.value = None
    assert rings_handed_on() == with_it and len(shown.draws) == drawn + 1


def test_a_gpu_refusing_its_textures_draws_the_picture_and_hands_on_its_own_depth_warning_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    from tatolab.scene import scene_render_depth_shown

    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_depth_shown.log, "warning", lambda message, **_: warnings.append(message))
    focus_distance = ValueInput(None)
    each_frame, ctx, shown = drawn_until_built(tmp_path, focus_distance=focus_distance)
    focus_distance.value = 0.0
    each_frame(ctx)
    # Held anew once the lens blurs again.
    focus_distance.value, ctx.gpu_limited_access.refusing = None, HOW_FAR_FORMAT
    each_frame(ctx)
    assert len(shown.draws) == 1 and len(ctx.depth_shown.writes) == 4
    assert len(warnings) == 1 and warnings[0].startswith("Scene Render hands on its depth without what mirrors show at")
    each_frame(ctx)
    assert len(shown.draws) == 2 and len(warnings) == 1


def test_a_picture_enlarged_finds_it_at_its_own_size_from_the_smaller_one_drawn(tmp_path: Path):
    _, _, shown = drawn_until_built(tmp_path, anti_aliasing=ValueInput(True), drawn_size=ValueInput(0.5))
    bindings, (target,) = shown.draws[-1]["bindings"], shown.draws[-1]["color_targets"]
    drawn, handed_on = bindings[SURFACES_NEARNESS_BINDING], bindings[HANDED_ON_NEARNESS_BINDING]
    assert (drawn.width * 2, drawn.height * 2) == (handed_on.width, handed_on.height) == (target.width, target.height)


@pytest.mark.parametrize("why", ["no blur", "no reflections"])
def test_nothing_of_it_is_asked_for_or_drawn_without_a_lens_that_blurs_or_reflections(tmp_path: Path, why: str):
    lens = A_LENS.replace("float fStop = 2", "") if why == "no blur" else A_LENS
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(why != "no reflections"))
    scene = tmp_path / "lens.usda"
    scene.write_text(lens)
    states.waiting.append(SceneState(str(scene)))
    for _ in range(3):
        each_frame(ctx)
    assert not asked_for(ctx)
    assert len(ctx.depth_shown.writes) == 3


A_POLISHED_WALL = A_LENS.replace(
    'def Mesh "Wall"\n{', 'def Mesh "Wall" ( prepend apiSchemas = ["MaterialBindingAPI"] )\n{\n    rel material:binding = </Polished>'
) + """
def Material "Polished"
{
    token outputs:surface.connect = </Polished/Surface.outputs:surface>
    def Shader "Surface"
    {
        uniform token info:id = "UsdPreviewSurface"
        float inputs:metallic = 1
        float inputs:roughness = 0.1
        token outputs:surface
    }
}
"""


@pytest.mark.parametrize(
    ("focus_distance", "reflections", "tells"), [(None, True, True), (0.0, True, False), (None, False, False)],
    ids=["a lens that blurs", "no blur", "no reflections"],
)
def test_the_surfaces_write_how_much_they_mirror_only_where_the_pass_reads_it(
    tmp_path: Path, focus_distance: "float | None", reflections: bool, tells: bool
):
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(reflections), focus_distance=ValueInput(focus_distance))
    scene = tmp_path / "wall.usda"
    scene.write_text(A_POLISHED_WALL)
    states.waiting.append(SceneState(str(scene)))
    asked: "list[Any]" = []
    for _ in range(500):
        each_frame(ctx)
        asked = [each for each in ctx.gpu_limited_access.requested if each.arguments["label"].startswith("materialx ")]
        if asked:
            break
        time.sleep(0.02)
    (surfaces,) = asked
    assert len(surfaces.arguments["color_attachment_formats"]) == (2 if tells else 1)
    assert ("static float mirrored_share" in surfaces.arguments["fragment_source"]) == tells


def test_the_march_alone_keeps_nothing_of_how_far_it_went():
    assert "how_far" not in REFLECTIONS_TRACE_FRAGMENT_SLANG and "HOW_FAR" not in REFLECTIONS_TRACE_FRAGMENT_SLANG


@pytest.mark.parametrize(
    "source",
    [
        DEPTH_SHOWN_FRAGMENT_SLANG,
        REFLECTIONS_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG,
        REFLECTIONS_SPARSE_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG,
    ],
    ids=["depth shown", "march", "sparse march"],
)
def test_the_passes_compile(tmp_path: Path, source: str):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "pass.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, "pass.slang", "-target", "spirv", "-stage", "fragment", "-entry", "main", "-o", "pass.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert compiled.returncode == 0, compiled.stderr


@pytest.mark.parametrize(
    "source",
    [REFLECTIONS_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG, REFLECTIONS_SPARSE_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG],
    ids=["march", "sparse march"],
)
def test_the_march_writes_the_light_into_the_first_target_and_how_far_it_went_into_the_second(tmp_path: Path, source: str):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "march.slang").write_text(source)
    command = [slangc, "march.slang", "-target", "spirv-asm", "-stage", "fragment", "-entry", "main", "-o", "march.asm"]
    compiled = subprocess.run(command, cwd=tmp_path, capture_output=True, text=True)
    assert compiled.returncode == 0, compiled.stderr
    written = (tmp_path / "march.asm").read_text()
    outputs = dict(re.findall(r"(%\w+) = OpVariable %_ptr_Output_(\w+) Output", written))
    locations = {int(at): outputs[name] for name, at in re.findall(r"OpDecorate (%\w+) Location (\d+)", written) if name in outputs}
    assert locations == {0: "v4float", 1: "float"}


def evaluated(tmp_path: Path, declared: str, result: str) -> float:
    """`result`, a number in the terms of the Slang `declared`, evaluated on the CPU."""
    slangc, compiler = shutil.which("slangc"), shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate it on the CPU")
    (tmp_path / "shown.slang").write_text(
        f"{declared}\nRWStructuredBuffer<float> results;\n[numthreads(1, 1, 1)]\n"
        f"void evaluate(uint3 id : SV_DispatchThreadID) {{ results[0] = {result}; }}\n"
    )
    command = [slangc, "shown.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "shown.cpp"]
    translated = subprocess.run(command, cwd=tmp_path, capture_output=True, text=True)
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "shown.cpp"
    cpp.write_text(
        cpp.read_text()
        + "\n#include <cstdio>\nint main() { float result = 0; GlobalParams_0 globals; globals.results_0.data = &result; "
        + 'globals.results_0.count = 1; _evaluate(nullptr, nullptr, &globals); std::printf("%.9g\\n", result); return 0; }\n'
    )
    built = subprocess.run([compiler, "-std=c++17", "-w", "-o", "shown", "shown.cpp"], cwd=tmp_path, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr[-4000:]
    return float(subprocess.run([str(tmp_path / "shown")], capture_output=True, text=True, check=True).stdout)


def nearness_shown(tmp_path: Path, nearness: float, way: float, along: "tuple[float, ...]", near: float, far: float) -> float:
    """How near the shader says what a mirror shows is."""
    source = DEPTH_SHOWN_FRAGMENT_SLANG
    function = source[source.index("float nearness_shown_by_a_mirror(") : source.index("int2 size_of(")]
    given = ", ".join(repr(float(each)) for each in (nearness, way))
    return evaluated(
        tmp_path, function,
        f"nearness_shown_by_a_mirror({given}, float3({', '.join(repr(float(each)) for each in along)}), {near!r}, {far!r})",
    )


def shown_in_the_middle_of_a_mirror(tmp_path: Path, march_met: str, rays_met: str, rays: int = 4, mirrored: float = 1.0, every_other: int = 0) -> float:
    """How near the whole pass says what the middle of a mirror of 8 by 8 pixels 2 deep shows is, `mirrored`
    of its light, where the march and its `rays` each way met things as far off as these say by the place `at`,
    the rays for `every_other` pixel where that is 1."""
    held = {
        HANDED_ON_NEARNESS_BINDING: (8, "0.5"),
        SURFACES_NEARNESS_BINDING: (8, "0.5"),
        MIRRORED_SHARE_BINDING: (8, repr(mirrored)),
        MARCH_MET_BINDING: (8, march_met),
        RAYS_MET_FOR_THE_DEPTH_BINDING: (rays, rays_met),
    }
    declared = DEPTH_SHOWN_FRAGMENT_SLANG.replace(" : SV_Position) : SV_Target0", ")").replace("float main(", "float shown(")
    declared = declared.replace("[[vk::push_constant]] ConstantBuffer<Seen> seen;", (
        # Near at 1 and so far that nearness is 1 over the depth, each ray straight on.
        f"static const Seen seen = {{ float4(0, 0, 1, 1), float4(0, 0, 0, 1e9), float4(0, 0, 0, {every_other}) }};"
    ))
    for number, (name, (size, value)) in enumerate(held.items()):
        declared = declared.replace(
            f"[[vk::binding({number}, 0)]] Sampler2D {name};",
            f"struct Held{number} : IHeld {{ float4 Load(int3 at) {{ return float4({value}); }} "
            f"void GetDimensions(out uint width, out uint height) {{ width = height = {size}; }} }};\nstatic const Held{number} {name} = {{}};",
        )
    held_by = "interface IHeld { float4 Load(int3 at); void GetDimensions(out uint width, out uint height); }\n"
    declared = held_by + declared.replace("int2 size_of(Sampler2D texture)", "int2 size_of<T : IHeld>(T texture)")
    return evaluated(tmp_path, declared, "shown(float4(4.5, 4.5, 0, 1))")


def test_a_mirror_s_pixel_no_ray_looked_from_shows_what_those_beside_it_do(tmp_path: Path):
    """In a large picture one ray stands for four pixels, and none is traced for one the march found."""
    # 6 more behind a mirror 2 deep, found by the march left of the middle and by nothing from there on.
    beside = "at.x < 4 ? 6.0 : 0.0"
    assert shown_in_the_middle_of_a_mirror(tmp_path, beside, "-1.0") == pytest.approx(1 / 8, rel=1e-4)
    assert shown_in_the_middle_of_a_mirror(tmp_path, beside, "0.0") == pytest.approx(1 / 8 / 3, rel=1e-4), "the dome"
    assert shown_in_the_middle_of_a_mirror(tmp_path, "0.0", "2.0") == pytest.approx(1 / 4, rel=1e-4)
    assert shown_in_the_middle_of_a_mirror(tmp_path, "0.0", "-1.0") == pytest.approx(1 / 2, rel=1e-4), "its own"


def test_rays_for_every_other_pixel_are_read_beside_each_other(tmp_path: Path):
    """The middle's three pixels of a row are traced at the second and third place, where no ray is past the fourth."""
    only_the_first_half = "at.x < 4 ? 6.0 : 100.0"
    shown = shown_in_the_middle_of_a_mirror(tmp_path, "0.0", only_the_first_half, rays=8, every_other=1)
    assert shown == pytest.approx(1 / 8, rel=1e-4)


def test_a_pixel_mostly_mirrored_is_as_near_as_what_it_mirrors_and_one_hardly_so_as_its_surface(tmp_path: Path):
    plastic, varnished, water = (
        shown_in_the_middle_of_a_mirror(tmp_path, "6.0", "-1.0", mirrored=share) for share in (0.08, 0.35, 0.66)
    )
    assert plastic == pytest.approx(1 / 2, rel=1e-4) and water == pytest.approx(1 / 8, rel=1e-4)
    assert varnished == pytest.approx((1 / 2 + 1 / 8) / 2, rel=1e-3)


def test_where_no_rays_are_traced_what_their_stand_in_holds_is_not_read(tmp_path: Path):
    for left_in_it in ("3.0", "-1.0"):
        assert shown_in_the_middle_of_a_mirror(tmp_path, "0.0", left_in_it, rays=1) == 0.0, "the dome"


def test_what_a_mirror_shows_is_as_far_along_the_view_as_its_image_behind_the_mirror(tmp_path: Path):
    """A puddle on the floor and a sign above it: the puddle shows the sign as far below the floor."""
    scene = tmp_path / "lens.usda"
    scene.write_text(A_LENS)
    view = _native.SceneStage(scene, "", tmp_path).drawing_textures().view(200, 100)
    numbers = struct.unpack(DEPTH_SHOWN_PUSH_CONSTANT_FORMAT, depth_shown_numbers(view))
    (*middle, near), (*right, far), (*down, _) = numbers[:4], numbers[4:8], numbers[8:]
    for at_x, at_y in ((0.0, 0.0), (0.7, -0.4)):
        along = tuple(m + at_x * r + at_y * d for m, r, d in zip(middle, right, down))
        each_depth = sum(each * each for each in along) ** 0.5
        # A mirror 2 deep, and what it shows 6 more on behind it, by the image's own depth.
        nearness_of = lambda depth: (1 / depth - 1 / far) / (1 / near - 1 / far)  # noqa: E731
        shown = nearness_shown(tmp_path, nearness_of(2.0), 6.0 * each_depth, along, near, far)
        assert shown == pytest.approx(nearness_of(8.0), rel=1e-4)
