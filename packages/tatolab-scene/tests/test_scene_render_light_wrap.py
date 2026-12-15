# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's light wrap blurs the set's light around each pixel, the cards' video left out,
down to a quarter of the picture in two steps, for the tone map to screen over a camera card's
edge by its strength; at a strength of 0 it is not drawn and holds nothing."""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Any

from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled, the_room
from tatolab.scene import SceneState, scene_render_light_wrap
from tatolab.scene.scene_render_frame_passes import (
    HDR_COLOR_BINDING,
    LIGHT_WRAP_BINDING,
    TONE_MAP_PUSH_CONSTANT_FORMAT,
)
from tatolab.scene.scene_render_light_wrap import (
    LIGHT_WRAP_ABOVE_BINDING,
    LIGHT_WRAP_LIGHT_BINDING,
    LIGHT_WRAP_PUSH_CONSTANT_FORMAT,
    LIGHT_WRAP_SHOWN_BINDING,
    LIGHT_WRAP_VIDEO_BINDING,
    light_wrap_down_slang,
)


def wrapped_render(tmp_path: Path, strength: float = 0.5) -> "tuple[Any, Any, ValueInput]":
    light_wrap = ValueInput(strength)
    each_frame, ctx, states, _, _ = a_scene_render(light_wrap=light_wrap)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    return each_frame, ctx, light_wrap


def test_the_light_wrap_halves_the_set_s_light_twice_for_the_tone_map(tmp_path: Path):
    each_frame, ctx, _ = wrapped_render(tmp_path)
    each_frame(ctx)

    color_kernel, _, _, tone_map_kernel = ctx.gpu_full_access.kernels[:4]
    light, shown, video = color_kernel.draws[-1]["color_targets"]
    (first,) = kernel_labeled(ctx, "scene-render-light-wrap-0").draws
    (second,) = kernel_labeled(ctx, "scene-render-light-wrap-1").draws
    assert first["bindings"] == {
        LIGHT_WRAP_LIGHT_BINDING: light,
        LIGHT_WRAP_SHOWN_BINDING: shown,
        LIGHT_WRAP_VIDEO_BINDING: video,
    }, "the set's light is the light less the video's"
    assert struct.unpack(LIGHT_WRAP_PUSH_CONSTANT_FORMAT, first["push_constants"]) == (0.0,)
    assert "push_constants" not in second
    (half,) = first["color_targets"]
    assert second["bindings"] == {LIGHT_WRAP_ABOVE_BINDING: half}
    (quarter,) = second["color_targets"]
    # Each step is the program's extent shifted right once more, as `ExtentOf(level + 1)` lays it.
    assert [first["extent"], second["extent"]] == [(32, 16), (16, 8)]
    assert (half.width, half.height, quarter.width, quarter.height) == (32, 16, 16, 8)

    (tone_map,) = tone_map_kernel.draws
    assert tone_map["bindings"][LIGHT_WRAP_BINDING] is quarter
    assert tone_map["bindings"][HDR_COLOR_BINDING] is light
    assert struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map["push_constants"])[2] == 0.5
    each_frame(ctx)
    assert dict(ctx.timings)["light wrap"] > 0.0, "the first frame's, carried by the second's"
    assert [name for name, _ in ctx.timings].count("light wrap") == 1


def test_a_strength_of_0_draws_no_light_wrap_and_lets_its_pictures_go(tmp_path: Path):
    each_frame, ctx, light_wrap = wrapped_render(tmp_path)
    each_frame(ctx)
    (first,) = kernel_labeled(ctx, "scene-render-light-wrap-0").draws
    (half,) = first["color_targets"]

    light_wrap.value = 0.0
    each_frame(ctx)

    assert len(kernel_labeled(ctx, "scene-render-light-wrap-0").draws) == 1, "not drawn again"
    assert half.closed
    tone_map = ctx.gpu_full_access.kernels[3].draws[-1]
    assert struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map["push_constants"])[2] == 0.0


def test_a_gpu_refusing_the_light_wrap_draws_the_picture_without_it_warning_once(tmp_path: Path, monkeypatch: Any):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_light_wrap.log, "warning", lambda message, **attrs: warned.append(message))
    each_frame, ctx, light_wrap = wrapped_render(tmp_path, strength=0.0)
    each_frame(ctx)
    each_frame(ctx)
    # Every other texture of the frame, the reflections' from the second on, is held by now, so
    # the next one is the light wrap's.
    light_wrap.value = 0.5
    ctx.gpu_limited_access.refusing = "rgba16_float"
    each_frame(ctx)
    each_frame(ctx)

    tone_maps = ctx.gpu_full_access.kernels[3].draws
    assert len(tone_maps) == 4, "the picture is still drawn"
    assert struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_maps[2]["push_constants"])[2] == 0.0
    assert struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_maps[3]["push_constants"])[2] == 0.5
    assert warned == ["Scene Render draws without light wrap at 64x32: the GPU refused a rgba16_float texture"]


def test_each_step_reads_through_binding_numbers_of_its_own():
    first, second = light_wrap_down_slang(0), light_wrap_down_slang(1)
    assert "[[vk::binding(0, 0)]]" in first and "[[vk::binding(1, 0)]]" in first
    assert "[[vk::binding(2, 0)]]" in second and "binding(0, 0)" not in second
    assert first != second
