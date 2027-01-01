# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""While it anti-aliases, Scene Render tells from the frame before how coarsely the light of each tile
of its picture may be worked out, and the draws of its opaque surfaces shade by that."""

from __future__ import annotations

import shutil
import struct
import subprocess
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import RecordingComputeKernel, ValueInput, a_scene_render, kernel_labeled, matte_kernel
from tatolab.scene import SceneState, scene_render_shading_rates
from tatolab.scene.scene_render_finish import HISTORY
from tatolab.scene.scene_render_shading_rates import (
    RATES_BINDING,
    RATES_LIGHT_BINDING,
    RATES_PUSH_CONSTANT_FORMAT,
    RATES_SLANG,
)
from test_scene_render_traced_shadows import a_room


def a_picture_shaded_by_need(tmp_path: Path, opacity: float = 1.0, **inputs: Any) -> "tuple[Any, Any]":
    asked = {"anti_aliasing": ValueInput(True), "shading_by_need": ValueInput(True), "traces_rays": True, **inputs}
    each_frame, ctx, states, _, _ = a_scene_render(reflections=ValueInput(False), exposure=2.0, **asked)
    states.waiting.append(SceneState(str(a_room(tmp_path, opacity=opacity))))
    return each_frame, ctx


def rates_kernels(ctx: Any) -> "list[RecordingComputeKernel]":
    return [each for each in ctx.gpu_limited_access.compute_kernels if each.arguments["source"] == RATES_SLANG]


def test_the_surfaces_shade_by_the_rates_told_from_the_frame_before(tmp_path: Path):
    each_frame, ctx = a_picture_shaded_by_need(tmp_path)
    for _ in range(3):
        assert each_frame(ctx) is not False

    (kernel,) = rates_kernels(ctx)
    told = [struct.unpack(RATES_PUSH_CONSTANT_FORMAT, dispatch["push_constants"]) for dispatch in kernel.dispatches]
    assert told == [(2.0, 0.0), (2.0, 1.0), (2.0, 1.0)], "the first frame has none before it"
    last = kernel.dispatches[-1]
    assert tuple(last["group_count"]) == (4, 2, 1), "64x32 pixels in tiles of sixteen"
    rates = last["bindings"][RATES_BINDING]
    assert (rates.width, rates.height, rates.format) == (8, 4, "r8_unorm")
    before = kernel_labeled(ctx, "scene-render-anti-aliasing").draws[-2]["color_targets"][0]
    assert last["bindings"][RATES_LIGHT_BINDING] is before, f"the {HISTORY} the frame before drew"
    assert matte_kernel(ctx).draws[-1]["shading_rates"] is rates
    order = ctx.gpu_limited_access.batches[-1]
    assert order.index(kernel_labeled(ctx, "scene-render-depth")) < order.index(kernel) < order.index(matte_kernel(ctx))


def test_cards_and_see_through_surfaces_are_shaded_whole(tmp_path: Path):
    each_frame, ctx = a_picture_shaded_by_need(tmp_path, opacity=0.5)
    each_frame(ctx)

    drawn_by = {kernel.arguments.get("label"): kernel for kernel in ctx.gpu_full_access.kernels if kernel.draws}
    assert "scene-render-matte see-through" in drawn_by
    shaded_by_need = {
        label for label, kernel in drawn_by.items() if any(draw.get("shading_rates") is not None for draw in kernel.draws)
    }
    assert shaded_by_need == {"scene-render-matte"}


@pytest.mark.parametrize(
    "inputs",
    [
        {"shading_by_need": ValueInput(False)},
        {"anti_aliasing": ValueInput(False)},
        {"drawn_size": ValueInput(0.5)},
        {"traces_rays": False},
    ],
    ids=["turned off", "not anti-aliased", "drawn smaller", "a GPU that shades every pixel"],
)
def test_every_pixel_is_shaded_where_nothing_tells_the_rates(inputs: "dict[str, Any]", tmp_path: Path):
    each_frame, ctx = a_picture_shaded_by_need(tmp_path, **inputs)
    assert each_frame(ctx) is not False

    assert not any(kernel.dispatches for kernel in rates_kernels(ctx))
    assert all(draw.get("shading_rates") is None for draw in matte_kernel(ctx).draws)


def test_a_gpu_refusing_the_rates_draws_the_picture_without_them_warning_once(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_shading_rates.log, "warning", lambda message, **_: warnings.append(message))
    each_frame, ctx = a_picture_shaded_by_need(tmp_path)
    acquire_texture = ctx.gpu_limited_access.acquire_texture

    def refusing_the_rates(width: int, height: int, texture_format: str, usage: "list[str]", **keywords: Any) -> Any:
        if "shading_rate" in usage:
            raise RuntimeError("the GPU refused a texture")
        return acquire_texture(width, height, texture_format, usage, **keywords)

    monkeypatch.setattr(ctx.gpu_limited_access, "acquire_texture", refusing_the_rates)
    for _ in range(2):
        assert each_frame(ctx) is not False

    assert len(warnings) == 1 and "every pixel at 64x32" in warnings[0]
    assert all(draw.get("shading_rates") is None for draw in matte_kernel(ctx).draws)


def test_the_shader_telling_the_rates_compiles(tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the shader with")
    (tmp_path / "rates.slang").write_text(RATES_SLANG)
    run = subprocess.run(
        [slangc, "rates.slang", "-entry", "main", "-stage", "compute", "-target", "spirv", "-o", "rates.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert run.returncode == 0, run.stderr
