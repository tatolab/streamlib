# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""In a scene of many rect and disk lights, Scene Render tells which of them matter to each tile of its
picture, and its surfaces work out those alone."""

from __future__ import annotations

import shutil
import struct
import subprocess
from pathlib import Path
from typing import Any

import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled, matte_kernel
from tatolab.scene import SceneState
from tatolab.scene.scene_render_lights_by_tile import (
    LIGHTS_BY_TILE_BINDING,
    LIGHTS_BY_TILE_PUSH_CONSTANT_FORMAT,
    lights_by_tile_slang,
)
from tatolab.scene.scene_state import AddedLight
from test_scene_render_traced_shadows import a_room



def placed_at(across: float, up: float) -> "tuple[float, ...]":
    return (1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, across, up, 0.0, 1.0)


SIGNS = tuple(AddedLight(f"Sign {number}", "rect", placed_at(float(number), 3.0)) for number in range(12))


def a_picture_of(tmp_path: Path, signs: "tuple[AddedLight, ...]" = SIGNS, side: int = 256, **inputs: Any) -> "tuple[Any, Any]":
    each_frame, ctx, states, _, _ = a_scene_render(**{"traces_rays": True, "width": ValueInput(side), "height": ValueInput(side), **inputs})
    states.waiting.append(SceneState(str(a_room(tmp_path)), lights=signs))
    return each_frame, ctx


def tile_kernels(ctx: Any) -> "list[Any]":
    return [each for each in ctx.gpu_limited_access.compute_kernels if each.arguments["source"] == lights_by_tile_slang()]


def test_the_surfaces_take_up_the_lights_told_for_each_tile(tmp_path: Path):
    each_frame, ctx = a_picture_of(tmp_path)
    assert each_frame(ctx) is not False

    (kernel,) = tile_kernels(ctx)
    (telling,) = kernel.dispatches
    assert tuple(telling["group_count"]) == (16, 16, 1), "256x256 pixels in tiles of sixteen"
    first, count = struct.unpack(LIGHTS_BY_TILE_PUSH_CONSTANT_FORMAT, telling["push_constants"])[-2:]
    assert count >= len(SIGNS) and first > 0
    told = matte_kernel(ctx).draws[-1]["bindings"][LIGHTS_BY_TILE_BINDING]
    assert told is telling["bindings"]["tiles_told"]
    assert (told.width, told.height, told.format) == (128, 128, "rgba8_unorm"), "room for five rows of tiles"
    order = ctx.gpu_limited_access.batches[-1]
    assert order.index(kernel_labeled(ctx, "scene-render-depth")) < order.index(kernel) < order.index(matte_kernel(ctx))


@pytest.mark.parametrize(
    "changed",
    [{"lights_by_need": ValueInput(False)}, {"signs": SIGNS[:2]}, {"side": 64}, {"traces_rays": False}, {"shadows": ValueInput(False)}],
    ids=["turned off", "few lights", "a small picture", "no rays", "no shadows"],
)
def test_every_light_is_worked_out_where_nothing_tells_them_apart(changed: "dict[str, Any]", tmp_path: Path):
    each_frame, ctx = a_picture_of(tmp_path, **changed)
    assert each_frame(ctx) is not False

    assert not any(kernel.dispatches for kernel in tile_kernels(ctx))
    assert matte_kernel(ctx).draws[-1]["bindings"][LIGHTS_BY_TILE_BINDING].width == 1


def test_the_shader_telling_the_lights_compiles(tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the shader with")
    (tmp_path / "lights.slang").write_text(lights_by_tile_slang())
    run = subprocess.run(
        [slangc, "lights.slang", "-entry", "main", "-stage", "compute", "-target", "spirv", "-o", "lights.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert run.returncode == 0, run.stderr
