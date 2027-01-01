# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render hands on how near what each pixel shows is: what a mirror shows as far away as its light
travels, found only while the camera's lens blurs."""

from __future__ import annotations

import shutil
import struct
import subprocess
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render
from tatolab.scene import SceneState, _native
from tatolab.scene.scene_render_depth_shown import (
    DEPTH_SHOWN_FRAGMENT_SLANG,
    DEPTH_SHOWN_PUSH_CONSTANT_FORMAT,
    HANDED_ON_NEARNESS_BINDING,
    MARCH_MET_BINDING,
    MIRRORED_SHARE_BINDING,
    RAYS_MET_FOR_THE_DEPTH_BINDING,
    SURFACES_NEARNESS_BINDING,
    depth_shown_numbers,
)
from tatolab.scene.scene_render_frame_program import Choice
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


def nearness_shown(tmp_path: Path, nearness: float, way: float, along: "tuple[float, ...]", near: float, far: float) -> float:
    """How near the shader says what a mirror shows is, evaluated on the CPU."""
    slangc, compiler = shutil.which("slangc"), shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate it on the CPU")
    source = DEPTH_SHOWN_FRAGMENT_SLANG
    function = source[source.index("float nearness_shown_by_a_mirror(") : source.index("int2 size_of(")]
    given = ", ".join(repr(float(each)) for each in (nearness, way))
    (tmp_path / "shown.slang").write_text(
        f"{function}\nRWStructuredBuffer<float> results;\n[numthreads(1, 1, 1)]\n"
        f"void evaluate(uint3 id : SV_DispatchThreadID) {{ results[0] = nearness_shown_by_a_mirror({given}, "
        f"float3({', '.join(repr(float(each)) for each in along)}), {near!r}, {far!r}); }}\n"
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
