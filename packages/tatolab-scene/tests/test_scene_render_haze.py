# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's haze: the light the air scatters is found small and laid over the picture between its
surfaces and its anti-aliasing, and in clear air nothing of it is drawn or held."""

from __future__ import annotations

import shutil
import struct
import subprocess
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled, matte_kernel, the_room
from tatolab.scene import SceneState, scene_render_haze
from tatolab.scene.scene_render_haze import halvings_to_haze
from tatolab.scene.scene_render_haze_shaders import (
    HAZE_BINDING,
    HAZE_FORMAT,
    HAZE_LAID_OVER_FRAGMENT_SLANG,
    HAZE_SCATTERED_BINDING,
    HAZE_SCATTERED_FRAGMENT_SLANG,
)
from tatolab.scene.scene_render_traced_surfaces import met_view
from tatolab.scene.scene_render_what_rays_meet import MET_VIEW_FORMAT, RAYS_VIEW_FORMAT
from tatolab.sdk import Color

SCATTERED = "scene-render-haze-scattered"
LAID_OVER = "scene-render-haze-laid-over"


def a_hazy_render(tmp_path: Path, haze: float, color: Color = Color(1.0, 1.0, 1.0)) -> "tuple[Any, Any, ValueInput]":
    thick = ValueInput(haze)
    each_frame, ctx, states, _, _ = a_scene_render(haze=thick, haze_color=ValueInput(color), anti_aliasing=ValueInput(True))
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    return each_frame, ctx, thick


def test_the_haze_is_laid_over_the_surfaces_before_they_are_anti_aliased(tmp_path: Path):
    each_frame, ctx, _ = a_hazy_render(tmp_path, 0.05, Color(1.0, 0.5, 0.0))
    each_frame(ctx)

    scattered, laid_over = kernel_labeled(ctx, SCATTERED), kernel_labeled(ctx, LAID_OVER)
    order = ctx.gpu_limited_access.batches[-1]
    anti_aliasing = kernel_labeled(ctx, "scene-render-anti-aliasing")
    places = [order.index(each) for each in (matte_kernel(ctx), scattered, laid_over, anti_aliasing)]
    assert places == sorted(places)

    (found,) = scattered.draws[-1]["color_targets"]
    assert scattered.draws[-1]["extent"] == (32, 16), "half the picture's size each way"
    over = laid_over.draws[-1]
    assert over["bindings"][HAZE_SCATTERED_BINDING] is found
    assert over["extent"] == (64, 32)
    assert over["color_targets"] == ctx.gpu_full_access.kernels[0].draws[-1]["color_targets"], "the light, and the cards' video in it"
    assert over["keep"] == over["color_targets"]
    air = struct.unpack(HAZE_FORMAT, over["bindings"][HAZE_BINDING])
    assert air[26] == 2.0, "each pixel found stands for two each way"
    assert air[-4:] == pytest.approx((1.0, 0.2140411, 0.0, 0.05)), "the color as light, then how thick"


def test_in_clear_air_no_haze_is_drawn_or_held(tmp_path: Path):
    each_frame, ctx, haze = a_hazy_render(tmp_path, 0.05)
    each_frame(ctx)
    (found,) = kernel_labeled(ctx, SCATTERED).draws[-1]["color_targets"]

    haze.value = 0.0
    each_frame(ctx)

    assert len(kernel_labeled(ctx, SCATTERED).draws) == len(kernel_labeled(ctx, LAID_OVER).draws) == 1
    assert found.closed


def test_a_gpu_refusing_the_haze_draws_the_picture_without_it_warning_once(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_haze.log, "warning", lambda message, **_: warned.append(message))
    each_frame, ctx, haze = a_hazy_render(tmp_path, 0.0)
    each_frame(ctx)
    each_frame(ctx)
    haze.value = 0.05
    ctx.gpu_limited_access.refusing = "rgba16_float"
    each_frame(ctx)
    each_frame(ctx)

    assert len(ctx.gpu_full_access.kernels[3].draws) == 4, "the picture is still drawn"
    assert warned == ["Scene Render draws without haze at 64x32: the GPU refused a rgba16_float texture"]


def test_what_a_reflections_ray_meets_is_seen_through_the_haze():
    view = ([float(row == column) for row in range(4) for column in range(4)], (0.0, 0.0, 0.0), (0.0, 0.0, -1.0), 0.1, 100.0, False)
    seen = struct.pack(RAYS_VIEW_FORMAT, *([0.0] * (struct.calcsize(RAYS_VIEW_FORMAT) // 4)))

    hazy = struct.unpack(MET_VIEW_FORMAT, met_view(seen, view, None, 16.0, True, (0.05, (1.0, 0.5, 0.25))))
    clear = struct.unpack(MET_VIEW_FORMAT, met_view(seen, view, None, 16.0, True))

    assert hazy[-4:] == pytest.approx((1.0, 0.5, 0.25, 0.05)), "the color as light, then how thick"
    assert clear == (*hazy[:-4], 0.0, 0.0, 0.0, 0.0)


def test_a_large_picture_s_haze_is_found_at_a_quarter_of_its_size():
    assert [halvings_to_haze(extent) for extent in ((1920, 1080), (2560, 1440), (3840, 2160))] == [1, 1, 2]


@pytest.mark.skipif(shutil.which("slangc") is None, reason="needs the Slang compiler")
@pytest.mark.parametrize("source", [HAZE_SCATTERED_FRAGMENT_SLANG, HAZE_LAID_OVER_FRAGMENT_SLANG], ids=["scattered", "laid over"])
def test_the_shaders_compile(tmp_path: Path, source: str):
    written = tmp_path / "haze.slang"
    written.write_text(source)
    compiled = subprocess.run(
        ["slangc", str(written), "-target", "spirv", "-stage", "fragment", "-entry", "main", "-o", str(tmp_path / "haze.spv")],
        capture_output=True, text=True,
    )
    assert compiled.returncode == 0, compiled.stderr
