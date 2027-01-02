# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""On a GPU that traces rays from a dispatch, light landing behind a thin part of skin, wax and the like
comes through it, added to the light soaked in from the front before that is spread; a scene without
such a surface traces nothing for it, and a GPU without rays or room draws without it."""

from __future__ import annotations

import math
import shutil
import subprocess
import time
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import EditorViewInputs, GpuStandIn, ValueInput, a_scene_render
from tatolab.scene import SceneState, scene_render_traced_soaked_light
from tatolab.scene.scene_render_soaked_light import SoakedLight
from tatolab.scene.scene_render_traced_soaked_light import (
    LIGHT_BEHIND_FRAGMENT_SLANG,
    LIGHT_BEHIND_RAYS_SLANG,
    LIGHT_THROUGH_FRAGMENT_SLANG,
    THICKNESS_RAYS_SLANG,
    TracedSoakedLight,
)
from test_scene_render_node import a_camera_at
from test_scene_render_several_cameras import a_camera, passes_named
from test_scene_render_soaked_light import a_document
from test_scene_render_traced_shadows import a_room

BEHIND, THROUGH = "scene-render-light-behind", "scene-render-light-through"
ALONG_ROWS = "scene-render-soaked-light-along-rows"
OF_A_PREVIEW_SURFACE = """token outputs:surface.connect = </World/Looks/Surface.outputs:surface>
        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            float inputs:opacity = 1.0
            token outputs:surface
        }"""
OF_A_DOCUMENT = """token outputs:mtlx:surface.connect = </World/Looks/Surface.outputs:surface>
        def Shader "Surface"
        {
            uniform token info:implementationSource = "sourceAsset"
            uniform asset info:mtlx:sourceAsset = @./DOCUMENT@
            uniform token info:mtlx:sourceAsset:subIdentifier = "parquet"
            token outputs:surface
        }"""


def a_room_with_a_block_of(tmp_path: Path, soaks: float) -> Path:
    stage = a_room(tmp_path)
    document = a_document(tmp_path, {"subsurface_weight": soaks})
    written = stage.read_text()
    assert OF_A_PREVIEW_SURFACE in written
    stage.write_text(written.replace(OF_A_PREVIEW_SURFACE, OF_A_DOCUMENT.replace("DOCUMENT", document.name)))
    return stage


def drawn_once_ready(tmp_path: Path, soaks: float = 1.0, until: str = ALONG_ROWS, **given: Any) -> Any:
    """The context of a Scene Render that has drawn the room with its block's own shader."""
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), **given)
    states.waiting.append(SceneState(str(a_room_with_a_block_of(tmp_path, soaks))))
    gpu, deadline = ctx.gpu_limited_access, time.monotonic() + 60.0
    frames_after = 0
    while frames_after < 6:
        assert time.monotonic() < deadline, "its shader is never ready"
        assert each_frame(ctx) is not False
        for request in gpu.requested:
            if request.state == "pending":
                request.build()
        labels = {request.arguments.get("label") for request in gpu.requested}
        frames_after += any(until in str(label) for label in labels)
        time.sleep(0.01)
    return ctx


def order_of_the_last_frame(ctx: Any) -> "list[Any]":
    return ctx.gpu_limited_access.batches[-1]


def labels_drawn(ctx: Any) -> "list[str]":
    return [kernel.arguments.get("label", "rays") for kernel in order_of_the_last_frame(ctx) if hasattr(kernel, "arguments")]


def test_what_comes_through_joins_the_light_soaked_in_before_it_is_spread(tmp_path: Path):
    ctx = drawn_once_ready(tmp_path, traces_rays=True)
    labels = labels_drawn(ctx)
    behind = labels.index(BEHIND)
    assert labels[behind - 1 : behind + 4] == ["rays", BEHIND, "rays", THROUGH, ALONG_ROWS]

    drawn = [kernel for kernel in order_of_the_last_frame(ctx) if hasattr(kernel, "arguments")]
    thickness, _, to_the_light, through = drawn[behind - 1 : behind + 3]
    (soaked_in,) = through.draws[-1]["color_targets"]
    assert through.draws[-1]["keep"] == [soaked_in]
    assert soaked_in in thickness.dispatches[-1]["bindings"].values()
    assert tuple(thickness.dispatches[-1]["group_count"]) == (8, 4, 1), "64x32 pixels in groups of eight"
    assert to_the_light.dispatches[-1]["bindings"]["rays_met"] is thickness.dispatches[-1]["bindings"]["rays_met"]


def test_every_camera_finds_what_comes_through_as_the_first_does(tmp_path: Path):
    ctx = drawn_once_ready(tmp_path, traces_rays=True, more_cameras=ValueInput([a_camera("", 48, 48)]))
    for program in ctx.gpu_limited_access.frame_programs.values():
        names = passes_named(program)
        assert names.count(TracedSoakedLight.PART) == 4, names
        assert names.count(SoakedLight.PART) == 2


def test_a_scene_light_soaks_into_nothing_of_traces_nothing_for_it(tmp_path: Path):
    ctx = drawn_once_ready(tmp_path, soaks=0.0, until="materialx", traces_rays=True)
    assert BEHIND not in labels_drawn(ctx)
    assert not any(request.arguments.get("label") == BEHIND for request in ctx.gpu_limited_access.requested)


@pytest.mark.parametrize("why", ["no rays", "no room on the GPU"])
def test_where_rays_cannot_find_it_the_light_soaked_in_is_spread_without_it(
    tmp_path: Path, why: str, monkeypatch: pytest.MonkeyPatch
):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_traced_soaked_light.log, "warning", lambda message, **_: warnings.append(message))
    if why == "no room on the GPU":
        monkeypatch.setattr(
            "tatolab.scene.scene_render_traced_scene.TracedScene.follow",
            lambda *_: (_ for _ in ()).throw(RuntimeError("no room")),
        )
    ctx = drawn_once_ready(tmp_path, traces_rays=why != "no rays")
    labels = labels_drawn(ctx)
    assert ALONG_ROWS in labels and BEHIND not in labels
    assert len(warnings) == (why == "no room on the GPU")


def test_a_size_its_targets_are_refused_at_is_warned_about_once(monkeypatch: pytest.MonkeyPatch):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_traced_soaked_light.log, "warning", lambda message, **_: warnings.append(message))
    light = TracedSoakedLight(a_scene_render()[1].gpu_limited_access)
    for extent in ((64, 32), (64, 32), (128, 64)):
        light.refused(extent, "full")
    assert len(warnings) == 2


def test_an_editor_view_without_room_for_the_light_soaked_in_is_left_out_alone(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warned: "list[str]" = []
    monkeypatch.setattr("tatolab.scene.scene_render.log.warning", lambda message, **_: warned.append(message))
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 1.0, 5.0), (0.0, 1.0, 0.0))
    of_the_view = (editor.width.get(), editor.height.get())
    acquire = GpuStandIn.acquire_texture

    def without_room(gpu: Any, width: int, height: int, texture_format: str, *rest: Any, **keywords: Any) -> Any:
        if (width, height) == of_the_view and texture_format == "rgba8_unorm" and keywords.get("stays_in_the_node"):
            raise RuntimeError("no room")
        return acquire(gpu, width, height, texture_format, *rest, **keywords)

    monkeypatch.setattr(GpuStandIn, "acquire_texture", without_room)
    ctx = drawn_once_ready(tmp_path, traces_rays=True, editor=editor)
    assert ALONG_ROWS in labels_drawn(ctx), "the picture itself is still drawn"
    assert [words for words in warned if "editor view" in words] == [
        f"Scene Render cannot draw its editor view at {of_the_view[0]}x{of_the_view[1]}: no room"
    ]


SOURCES = {
    "thickness": (THICKNESS_RAYS_SLANG, "compute"),
    "behind": (LIGHT_BEHIND_FRAGMENT_SLANG, "fragment"),
    "to the light": (LIGHT_BEHIND_RAYS_SLANG, "compute"),
    "through": (LIGHT_THROUGH_FRAGMENT_SLANG, "fragment"),
}


@pytest.mark.parametrize("name", SOURCES)
def test_each_shader_compiles(tmp_path: Path, name: str):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    source, stage = SOURCES[name]
    (tmp_path / "pass.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, "pass.slang", "-target", "spirv", "-stage", stage, "-entry", "main", "-o", "pass.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert compiled.returncode == 0, compiled.stderr


def test_the_light_through_a_slab_is_what_the_profile_leaves_of_it():
    """The profile (e^(-r/d) + e^(-r/3d)) / (8 pi d r) summed over the plane of a slab's back."""
    d, thick, step = 1.0, 0.7, 0.002
    far = [math.hypot(thick, (i + 0.5) * step) for i in range(20000)]
    summed = sum(
        (math.exp(-r / d) + math.exp(-r / (3 * d))) / (8 * math.pi * d * r) * 2 * math.pi * (i + 0.5) * step * step
        for i, r in enumerate(far)
    )
    e = math.exp(-thick / (3 * d))
    assert 0.25 * e**3 + 0.75 * e == pytest.approx(summed, abs=1e-3)
    assert "0.25 * e * e * e + 0.75 * e" in LIGHT_BEHIND_FRAGMENT_SLANG
