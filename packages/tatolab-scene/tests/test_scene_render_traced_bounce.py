# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""On a GPU that traces rays from a dispatch, Scene Render finds the light its surfaces bounce onto
each other with rays, so surfaces outside the picture light it too; a scene rays cannot be traced
through as it is drawn, and any other GPU, keep the scan of the picture."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled
from tatolab.scene import SceneState, _native, scene_render_traced_light
from tatolab.scene.scene_render_bounce import BOUNCE_VIEW_BINDING
from tatolab.scene.scene_render_traced_bounce import triangles_told
from tatolab.scene.scene_render_traced_bounce_shaders import (
    BOUNCE_LIGHT_RAYS_SLANG,
    BOUNCE_MET_FRAGMENT_SLANG,
    BOUNCE_OVER_THE_FRAMES_FRAGMENT_SLANG,
    BOUNCE_RAYS_SLANG,
    PACKED_STEPS,
)
from tatolab.scene.scene_render_traced_scene import Casters, placed_where_they_are
from test_scene_render_traced_shadows import a_room

GATHER = "scene-render-bounce"
MET = "scene-render-bounce-met"
OVER_THE_FRAMES = "scene-render-bounce-over-the-frames"


def rays_of_the_bounce(ctx: Any) -> "tuple[Any, Any]":
    """The kernels tracing each pixel's ray, and the one from what it met to a light."""
    first, second = [k for k in ctx.gpu_limited_access.compute_kernels if "bounce_scene" in k.arguments["source"]]
    return first, second


def drew(ctx: Any, label: str) -> bool:
    return any(kernel.arguments.get("label") == label for kernel in ctx.gpu_limited_access.batches[-1] if hasattr(kernel, "draws"))


def test_rays_take_the_place_of_the_scan_from_the_second_frame_on(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=ValueInput(True), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    each_frame(ctx)
    assert not drew(ctx, OVER_THE_FRAMES), "a first frame has no light of a frame before to bounce"
    each_frame(ctx)

    order = ctx.gpu_limited_access.batches[-1]
    first, second = rays_of_the_bounce(ctx)
    passes = [first, kernel_labeled(ctx, MET), second, kernel_labeled(ctx, OVER_THE_FRAMES), kernel_labeled(ctx, "scene-render-bounce-spread")]
    places = [order.index(each) for each in passes]
    assert places == sorted(places)
    assert not drew(ctx, GATHER)
    assert tuple(first.dispatches[-1]["group_count"]) == (4, 2, 1), "32x16 rays in groups of eight"
    assert first.dispatches[-1]["bindings"]["bounce_scene"] is ctx.gpu_limited_access.traced_scenes[-1]


def test_the_average_goes_on_from_a_frame_whose_light_rays_found(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=ValueInput(True), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    goes_on = []
    for _ in range(4):
        each_frame(ctx)
        if drew(ctx, OVER_THE_FRAMES):
            block = kernel_labeled(ctx, OVER_THE_FRAMES).draws[-1]["bindings"][BOUNCE_VIEW_BINDING]
            goes_on.append(float(numpy.frombuffer(block, dtype="<f4")[23]))
    assert goes_on == [0.0, 1.0, 1.0]


def test_a_scene_without_a_light_of_a_face_is_traced_for_its_bounce_alone(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=ValueInput(True), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path, light="SphereLight"))))
    for _ in range(2):
        each_frame(ctx)
    assert drew(ctx, OVER_THE_FRAMES) and not drew(ctx, "scene-render-traced-picks")


def test_a_camera_card_leaves_the_bounce_to_the_rays(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    of_the_drawing = Casters.__init__

    def beside_a_card(casters: Casters, textures: Any) -> None:
        of_the_drawing(casters, textures)
        casters.are_every_caster = False

    monkeypatch.setattr(Casters, "__init__", beside_a_card)
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=ValueInput(True), traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    for _ in range(2):
        each_frame(ctx)
    assert drew(ctx, OVER_THE_FRAMES) and not drew(ctx, GATHER)


@pytest.mark.parametrize("why", ["no rays", "something cut out", "no room on the GPU"])
def test_what_rays_cannot_find_is_scanned_for(tmp_path: Path, why: str, monkeypatch: pytest.MonkeyPatch):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_traced_light.log, "warning", lambda message, **_: warnings.append(message))
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=ValueInput(True), traces_rays=why != "no rays")
    if why == "something cut out":
        monkeypatch.setattr(Casters, "are_every_mesh", property(lambda _: False, lambda *_: None), raising=False)
    if why == "no room on the GPU":
        ctx.gpu_limited_access.refusing = "traced scene"
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    for _ in range(2):
        assert each_frame(ctx) is not False
    assert drew(ctx, GATHER)
    assert why == "no rays" or not drew(ctx, OVER_THE_FRAMES)
    assert len(warnings) == (why == "no room on the GPU")


def unfolded(packed: float) -> "numpy.ndarray":
    """The normal `BOUNCE_MET_FRAGMENT_SLANG` reads from its two packed numbers."""
    x, y = (int(packed) & PACKED_STEPS) / PACKED_STEPS * 2 - 1, (int(packed) >> 12) / PACKED_STEPS * 2 - 1
    z = 1 - abs(x) - abs(y)
    if z < 0:
        x, y = (1 - abs(y)) * (1 if x >= 0 else -1), (1 - abs(x)) * (1 if y >= 0 else -1)
    return numpy.array([x, y, z]) / numpy.linalg.norm([x, y, z])


def test_a_triangle_is_told_by_its_normal_and_the_place_on_its_image_of_its_middle():
    normals = numpy.random.default_rng(3).normal(size=(200, 3))
    normals = numpy.concatenate([normals / numpy.linalg.norm(normals, axis=1, keepdims=True), numpy.eye(3), -numpy.eye(3)])
    corners = numpy.zeros((len(normals), 3, _native.DrawingTextures.FLOATS_PER_CORNER), dtype="<f4")
    corners[:, :, 9:12] = normals[:, None]
    corners[:, :, 7:9] = [(2.1, 0.0), (2.4, 0.0), (2.4, 0.3)]

    told = triangles_told(corners.tobytes())

    assert all(float(unfolded(packed) @ normal) > 0.999998 for packed, normal in zip(told[:, 0], normals))
    s, t = int(told[0, 1]) & PACKED_STEPS, int(told[0, 1]) >> 12
    assert (s / PACKED_STEPS, t / PACKED_STEPS) == pytest.approx((0.3, 0.1), abs=2e-4)
    assert told.max() < 1 << 24, "a 32-bit float holds each exactly"


def test_each_copy_is_told_by_its_mesh_its_size_and_its_color():
    casters: Any = SimpleNamespace(
        of_copies=numpy.array([False, True, True]), places=numpy.array([0, 2, 5]),
        first_corners=numpy.array([0, 9, 12]), rows=numpy.zeros((3, 3, 4), dtype="<f4"),
        bent=numpy.array([False, False, True]), first_posed=numpy.array([0, 0, 6]),
    )
    rows = numpy.zeros((2, 12), dtype="<f4")
    rows[:, 4:7], rows[:, 8:11] = [(1, 2, 4), (-1, 1, 0)], [(1, 0, 0), (0, 1, 0)]
    each = SimpleNamespace(first_corner=9, corner_count=6, copies=SimpleNamespace(copies=2, first_instance=16))
    copies: Any = SimpleNamespace(each_object=[each], rows_as_drawn=rows)

    placed, told, all_of_them = placed_where_they_are(casters, copies)

    assert all_of_them and len(placed) == len(told) == 5
    assert told[:, 0, 0].tolist() == [0, 2, 5, 2, 5]
    assert told[:, 1, 0].tolist() == [0, 3, 4, 3, 4], "each mesh's first triangle"
    assert told[:, 2, 0].tolist() == [0, 0, 3, 0, 3], "a bent one's first posed triangle, from 1"
    assert told[1, 0, 1:].tolist() == [1.0, 0.5, 0.25] and numpy.isfinite(told).all()
    assert told[[0, 1, 4], 1, 1:].tolist() == [[1, 1, 1], [1, 0, 0], [0, 1, 0]]


@pytest.mark.parametrize(
    ("stage", "source"),
    [
        ("compute", BOUNCE_RAYS_SLANG),
        ("fragment", BOUNCE_MET_FRAGMENT_SLANG),
        ("compute", BOUNCE_LIGHT_RAYS_SLANG),
        ("fragment", BOUNCE_OVER_THE_FRAMES_FRAGMENT_SLANG),
    ],
    ids=["rays", "met", "light rays", "over the frames"],
)
def test_the_passes_compile(tmp_path: Path, stage: str, source: str):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "pass.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, "pass.slang", "-target", "spirv", "-stage", stage, "-entry", "main", "-o", "pass.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert compiled.returncode == 0, compiled.stderr
