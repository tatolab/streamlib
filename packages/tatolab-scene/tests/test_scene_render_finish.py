# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render finishes the stage camera's picture between its color pass and its tone map:
anti-aliasing blends each frame, drawn a fraction of a pixel apart, into the frames before, found
by how each pixel moved since, and bloom's chain halves the light brighter than
the threshold down and adds it back up for the tone map to add; each can be turned off."""

from __future__ import annotations

import math
import re
import struct
from pathlib import Path
from typing import Any

import numpy
import pytest
from scene_render_frame_program_stand_in import FrameDroppedStandIn
from scene_render_stand_ins import (
    PassListStandIn,
    ValueInput,
    a_scene_render,
    kernel_labeled,
    the_room,
)
from test_scene_render_occlusion import a_perspective_view
from tatolab.scene import SceneState, scene_render_finish, scene_render_motion
from tatolab.scene.scene_render_finish import (
    ANTI_ALIASING_PUSH_CONSTANT_FORMAT,
    BLOOM_HERE_BINDING,
    BLOOM_LEVELS,
    BLOOM_LOWER_BINDING,
    BLOOM_PUSH_CONSTANT_FORMAT,
    BLOOM_SOURCE_BINDING,
    CURRENT_SHARE,
    FINISH_HISTORY_BINDING,
    FINISH_LIGHT_BINDING,
    FINISH_MOTION_BINDING,
    FINISH_NEARNESS_BINDING,
    FINISH_SHOWN_BINDING,
    FINISH_VIDEO_BINDING,
    FINISH_VIDEO_HISTORY_BINDING,
    JITTER_PHASES,
    bloom_down_slang,
    bloom_up_slang,
    jitter_of,
    jittered,
)
from tatolab.scene.scene_render_frame_passes import (
    BLOOM_BINDING,
    FLOAT32_LARGEST,
    HDR_COLOR_BINDING,
    SHOWN_AS_IT_ARRIVES_BINDING,
    TONE_MAP_PUSH_CONSTANT_FORMAT,
    VIDEO_LIGHT_BINDING,
)
from tatolab.scene.scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_FORMAT
from tatolab.scene.scene_render_sharpening import SHARPENED_LIGHT_BINDING, SHARPENED_VIDEO_BINDING


def finished_render(tmp_path: Path, anti_aliasing: bool = True, bloom: bool = True) -> "tuple[Any, Any]":
    each_frame, ctx, states, _, _ = a_scene_render(
        anti_aliasing=ValueInput(anti_aliasing), bloom=ValueInput(bloom)
    )
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    return each_frame, ctx


def clip_columns_of(draw: "dict[str, Any]") -> "list[float]":
    return list(struct.unpack(SCENE_RENDER_PUSH_CONSTANT_FORMAT, draw["push_constants"])[:16])


def test_the_finish_draws_between_the_color_pass_and_the_tone_map(tmp_path: Path):
    each_frame, ctx = finished_render(tmp_path)
    each_frame(ctx)

    color_kernel, _, _, tone_map_kernel = ctx.gpu_full_access.kernels[:4]
    anti_aliasing = kernel_labeled(ctx, "scene-render-anti-aliasing")
    downs = [kernel_labeled(ctx, f"scene-render-bloom-down-{level}") for level in range(BLOOM_LEVELS)]
    ups = [kernel_labeled(ctx, f"scene-render-bloom-up-{level}") for level in range(BLOOM_LEVELS - 1)]
    (batch,) = ctx.gpu_limited_access.batches
    at = batch.index(color_kernel)
    scene_linear = kernel_labeled(ctx, "scene-render-scene-linear")
    sharpening = kernel_labeled(ctx, "scene-render-sharpening")
    assert batch[at + 1 :] == [anti_aliasing, sharpening, *downs, *reversed(ups), tone_map_kernel, scene_linear]

    (resolved,) = anti_aliasing.draws
    light, shown, video = color_kernel.draws[0]["color_targets"]
    assert resolved["bindings"][FINISH_LIGHT_BINDING] is light
    assert resolved["bindings"][FINISH_SHOWN_BINDING] is shown
    assert resolved["bindings"][FINISH_VIDEO_BINDING] is video
    assert resolved["bindings"][FINISH_NEARNESS_BINDING].format == "r32_float"
    (motion,) = kernel_labeled(ctx, "scene-render-motion").draws[0]["color_targets"]
    assert resolved["bindings"][FINISH_MOTION_BINDING] is motion, "the frames before are found by how each pixel moved"
    finished, finished_video = resolved["color_targets"]
    assert anti_aliasing.arguments["color_attachment_formats"] == ["rgba16_float", "rgba16_float"]
    assert resolved["bindings"][FINISH_HISTORY_BINDING] is not finished
    assert resolved["bindings"][FINISH_VIDEO_HISTORY_BINDING] is not finished_video
    (tone_map,) = tone_map_kernel.draws
    (sharpened,) = sharpening.draws
    assert sharpened["bindings"] == {SHARPENED_LIGHT_BINDING: finished, SHARPENED_VIDEO_BINDING: finished_video}
    assert tone_map["bindings"][HDR_COLOR_BINDING] is sharpened["color_targets"][0]
    assert tone_map["bindings"][VIDEO_LIGHT_BINDING] is finished_video, "the video anti-aliased beside the light"
    assert tone_map["bindings"][SHOWN_AS_IT_ARRIVES_BINDING] is finished_video, "its share in alpha"
    assert struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map["push_constants"])[20] == 1.0

    assert downs[0].draws[0]["bindings"][BLOOM_SOURCE_BINDING] is sharpened["color_targets"][0], (
        "bloom glows from the finished light"
    )
    # Each level is the program's extent shifted right once more, as `ExtentOf(level + 1)` lays it.
    sizes = [(32, 16), (16, 8), (8, 4), (4, 2)]
    for level, down in enumerate(downs):
        (target,) = down.draws[0]["color_targets"]
        assert (target.width, target.height) == sizes[level] == down.draws[0]["extent"]
        if level:
            (above,) = downs[level - 1].draws[0]["color_targets"]
            assert down.draws[0]["bindings"][BLOOM_SOURCE_BINDING] is above
    assert struct.unpack(BLOOM_PUSH_CONSTANT_FORMAT, downs[0].draws[0]["push_constants"]) == (1.0, 1.0)
    assert downs[0].arguments["push_constant_size"] == struct.calcsize(BLOOM_PUSH_CONSTANT_FORMAT)
    # Only the first level reads the settings: the GPU refuses push constants a kernel's shaders
    # do not read.
    for down in downs[1:]:
        assert down.arguments["push_constant_size"] == 0
        assert "push_constants" not in down.draws[0]
    (lowest,) = downs[-1].draws[0]["color_targets"]
    assert ups[-1].draws[0]["bindings"][BLOOM_LOWER_BINDING] is lowest
    for level, up in enumerate(ups):
        (here,) = downs[level].draws[0]["color_targets"]
        assert up.draws[0]["bindings"][BLOOM_HERE_BINDING] is here

    (tone_map,) = tone_map_kernel.draws
    (top,) = ups[0].draws[0]["color_targets"]
    assert tone_map["bindings"][HDR_COLOR_BINDING] is sharpened["color_targets"][0]
    assert tone_map["bindings"][BLOOM_BINDING] is top
    exposure, strength = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map["push_constants"])[:2]
    assert exposure == 1.0 and math.isclose(strength, 0.3 / BLOOM_LEVELS, rel_tol=1e-6)


def test_anti_aliasing_takes_nothing_from_before_the_first_frame_then_blends_the_one_drawn_before(tmp_path: Path):
    each_frame, ctx = finished_render(tmp_path, bloom=False)
    each_frame(ctx)
    each_frame(ctx)
    each_frame(ctx)

    draws = kernel_labeled(ctx, "scene-render-anti-aliasing").draws
    kept = [struct.unpack(ANTI_ALIASING_PUSH_CONSTANT_FORMAT, draw["push_constants"])[0] for draw in draws]
    assert kept[0] == 0.0
    jitters = [struct.unpack(ANTI_ALIASING_PUSH_CONSTANT_FORMAT, draw["push_constants"])[2:4] for draw in draws]
    assert all(numpy.allclose(jitter, jitter_of(frame)) for frame, jitter in enumerate(jitters)), "the jitter the color pass drew with"
    assert all(math.isclose(share, 1.0 - CURRENT_SHARE, rel_tol=1e-6) for share in kept[1:])
    drawn = [draw["color_targets"][0] for draw in draws]
    read = [draw["bindings"][FINISH_HISTORY_BINDING] for draw in draws]
    assert read[1] is drawn[0] and read[2] is drawn[1], "each frame reads the one drawn before"
    assert drawn[0] is not drawn[1] and drawn[2] is drawn[0], "two pictures, drawn in turn"


def test_the_color_pass_moves_by_a_fraction_of_a_pixel_each_frame_and_the_depth_pass_does_not(tmp_path: Path):
    each_frame, ctx = finished_render(tmp_path, bloom=False)
    each_frame(ctx)
    each_frame(ctx)

    color_kernel, depth_kernel = ctx.gpu_full_access.kernels[:2]
    depth_columns = [clip_columns_of(draw) for draw in depth_kernel.draws]
    color_columns = [clip_columns_of(draw) for draw in color_kernel.draws]
    assert depth_columns[0] == depth_columns[1], "a still camera"
    assert color_columns[0] != depth_columns[0] and color_columns[0] != color_columns[1]
    for frame, columns in enumerate(color_columns):
        moved = jittered(([*depth_columns[frame]], (0, 0, 0), (0, 0, -1), 0.1, 10.0, False), (64, 32), jitter_of(frame))
        assert numpy.allclose(columns, moved[0], atol=1e-5)


def test_turned_off_the_tone_map_reads_the_color_pass_unmoved_and_without_glow(tmp_path: Path):
    each_frame, ctx = finished_render(tmp_path, anti_aliasing=False, bloom=False)
    each_frame(ctx)

    color_kernel, depth_kernel, _, tone_map_kernel = ctx.gpu_full_access.kernels[:4]
    assert kernel_labeled(ctx, "scene-render-anti-aliasing").draws == []
    assert kernel_labeled(ctx, "scene-render-bloom-down-0").draws == []
    assert clip_columns_of(color_kernel.draws[0]) == clip_columns_of(depth_kernel.draws[0])
    (tone_map,) = tone_map_kernel.draws
    light, shown, video = color_kernel.draws[0]["color_targets"]
    assert tone_map["bindings"][HDR_COLOR_BINDING] is light
    assert tone_map["bindings"][BLOOM_BINDING] is light
    assert tone_map["bindings"][SHOWN_AS_IT_ARRIVES_BINDING] is shown
    assert tone_map["bindings"][VIDEO_LIGHT_BINDING] is video
    unpacked = struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, tone_map["push_constants"])
    assert unpacked[1] == 0.0
    assert unpacked[20] == 0.0, "the share in the red of the share shown as it arrives"


def test_turning_anti_aliasing_off_lets_go_of_its_pictures_and_on_again_starts_afresh(tmp_path: Path):
    anti_aliasing = ValueInput(True)
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=anti_aliasing)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    pictures = [draw["color_targets"][0] for draw in kernel_labeled(ctx, "scene-render-anti-aliasing").draws]
    anti_aliasing.value = False
    each_frame(ctx)
    assert all(picture.closed for picture in pictures)
    anti_aliasing.value = True
    each_frame(ctx)

    last = kernel_labeled(ctx, "scene-render-anti-aliasing").draws[-1]
    assert struct.unpack(ANTI_ALIASING_PUSH_CONSTANT_FORMAT, last["push_constants"])[0] == 0.0


def test_a_gpu_refusing_the_anti_aliasing_draws_the_picture_without_it_warning_once(tmp_path: Path, monkeypatch: Any):
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_finish.log, "warning", lambda message, **attrs: warned.append(message))
    anti_aliasing = ValueInput(False)
    each_frame, ctx, states, render, _ = a_scene_render(anti_aliasing=anti_aliasing)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    # Every other texture of the frame is held by now, so the next one is the anti-aliasing's.
    anti_aliasing.value = True
    ctx.gpu_limited_access.refusing = "rgba16_float"
    each_frame(ctx)
    each_frame(ctx)

    assert len(render.writes) == 3, "the picture is still drawn"
    color_kernel, _, _, tone_map_kernel = ctx.gpu_full_access.kernels[:4]
    light, _, _ = color_kernel.draws[-1]["color_targets"]
    assert tone_map_kernel.draws[1]["bindings"][HDR_COLOR_BINDING] is light
    assert warned == ["Scene Render draws without anti-aliasing at 64x32: the GPU refused a rgba16_float texture"]


def test_each_finishing_pass_reports_its_time_the_bloom_chain_as_one(tmp_path: Path):
    each_frame, ctx = finished_render(tmp_path)
    each_frame(ctx)
    each_frame(ctx)

    timed = dict(ctx.timings)
    assert timed["anti-aliasing"] == timed["sharpening"] == PassListStandIn.DRAW_MS
    assert math.isclose(timed["bloom"], (2 * BLOOM_LEVELS - 1) * PassListStandIn.DRAW_MS)
    assert [name for name, _ in ctx.timings].count("bloom") == 1


def test_the_jitter_runs_through_distinct_fractions_of_a_pixel():
    jitters = [jitter_of(frame) for frame in range(JITTER_PHASES)]
    assert len(set(jitters)) == JITTER_PHASES
    assert all(-0.5 < x < 0.5 and -0.5 < y < 0.5 for x, y in jitters)
    assert jitter_of(JITTER_PHASES) == jitters[0]
    view = a_perspective_view(numpy.array([0.0, 0.0, 0.0]))
    moved = jittered(view, (200, 100), (0.5, -0.25))
    point = numpy.array([0.4, -0.2, -3.0, 1.0])
    clip, clip_moved = (numpy.array(columns).reshape(4, 4) @ point for columns in (view[0], moved[0]))
    shift = clip_moved[:2] / clip_moved[3] - clip[:2] / clip[3]
    assert numpy.allclose(shift, [2 * 0.5 / 200, 2 * -0.25 / 100])


def test_each_bloom_level_reads_through_binding_numbers_of_its_own():
    # The engine shares one kernel between shaders that compile alike, and a batch draws a
    # kernel once, so no two levels may compile alike.
    numbers = [
        re.findall(r"vk::binding\((\d+), 0\)", source)
        for source in [*(bloom_down_slang(level) for level in range(BLOOM_LEVELS)),
                       *(bloom_up_slang(level) for level in range(BLOOM_LEVELS - 1))]
    ]
    downs, ups = numbers[:BLOOM_LEVELS], numbers[BLOOM_LEVELS:]
    assert len({tuple(each) for each in downs}) == BLOOM_LEVELS
    assert len({tuple(each) for each in ups}) == BLOOM_LEVELS - 1


def test_an_exposure_past_what_a_float_holds_finishes_as_the_brightest(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render(
        exposure=1e40, anti_aliasing=ValueInput(True), bloom=ValueInput(True)
    )
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)

    assert len(render.writes) == 1
    (resolved,) = kernel_labeled(ctx, "scene-render-anti-aliasing").draws
    exposure = struct.unpack(ANTI_ALIASING_PUSH_CONSTANT_FORMAT, resolved["push_constants"])[1]
    assert math.isclose(exposure, FLOAT32_LARGEST, rel_tol=1e-6)
    (first,) = kernel_labeled(ctx, "scene-render-bloom-down-0").draws
    assert math.isclose(struct.unpack(BLOOM_PUSH_CONSTANT_FORMAT, first["push_constants"])[0], FLOAT32_LARGEST, rel_tol=1e-6)


def test_a_gpu_refusing_the_anti_aliasing_leaves_the_color_pass_unmoved(tmp_path: Path, monkeypatch: Any):
    monkeypatch.setattr(scene_render_finish.log, "warning", lambda message, **attrs: None)
    anti_aliasing = ValueInput(False)
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=anti_aliasing)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    anti_aliasing.value = True
    ctx.gpu_limited_access.refusing = "rgba16_float"
    each_frame(ctx)

    color_kernel, depth_kernel = ctx.gpu_full_access.kernels[:2]
    assert clip_columns_of(color_kernel.draws[-1]) == clip_columns_of(depth_kernel.draws[-1])


def a_frame_refused_once(tmp_path: Path, monkeypatch: Any, refuse: Any) -> "list[dict[str, Any]]":
    """The anti-aliasing's draws over two frames drawn, one `refuse` keeps from being drawn,
    and one more."""
    each_frame, ctx = finished_render(tmp_path)
    each_frame(ctx)
    each_frame(ctx)
    refuse(ctx)
    try:
        each_frame(ctx)
    except (RuntimeError, FrameDroppedStandIn):
        pass
    each_frame(ctx)
    return kernel_labeled(ctx, "scene-render-anti-aliasing").draws


def assert_the_last_drawn_is_read(draws: "list[dict[str, Any]]") -> None:
    drawn_last = draws[1]["color_targets"][0]
    last = draws[-1]
    assert last["bindings"][FINISH_HISTORY_BINDING] is drawn_last, "the frame not drawn changed nothing"
    kept = struct.unpack(ANTI_ALIASING_PUSH_CONSTANT_FORMAT, last["push_constants"])[0]
    assert math.isclose(kept, 1.0 - CURRENT_SHARE, rel_tol=1e-6)


def test_a_frame_whose_batch_is_refused_leaves_the_next_reading_the_last_one_drawn(tmp_path: Path, monkeypatch: Any):
    def refuse(ctx: Any) -> None:
        # The frame program refuses the next frame's batch, once.
        ctx.gpu_limited_access.refusing = "batch"

    assert_the_last_drawn_is_read(a_frame_refused_once(tmp_path, monkeypatch, refuse))


def test_a_frame_dropped_with_two_on_the_gpu_leaves_the_next_reading_the_last_one_drawn(tmp_path: Path, monkeypatch: Any):
    def drop(ctx: Any) -> None:
        ctx.gpu_limited_access.refusing = "past the budget"

    assert_the_last_drawn_is_read(a_frame_refused_once(tmp_path, monkeypatch, drop))


def test_a_frame_whose_bloom_cannot_be_planned_leaves_the_next_reading_the_last_one_drawn(tmp_path: Path, monkeypatch: Any):
    def refuse(ctx: Any) -> None:
        planned = scene_render_finish.PictureFinish.bloom_passes

        def refused_once(self: Any, *arguments: Any) -> Any:
            monkeypatch.setattr(scene_render_finish.PictureFinish, "bloom_passes", planned)
            raise RuntimeError("bloom could not be planned")

        monkeypatch.setattr(scene_render_finish.PictureFinish, "bloom_passes", refused_once)

    assert_the_last_drawn_is_read(a_frame_refused_once(tmp_path, monkeypatch, refuse))


def test_a_cut_never_drawn_leaves_the_next_reading_the_last_one_drawn(tmp_path: Path, monkeypatch: Any):
    each_frame, ctx = finished_render(tmp_path)
    each_frame(ctx)
    each_frame(ctx)
    ctx.gpu_limited_access.refusing = "past the budget"
    with monkeypatch.context() as patched, pytest.raises(FrameDroppedStandIn):
        patched.setattr(scene_render_motion, "is_a_cut", lambda *measured: True)
        each_frame(ctx)
    ctx.gpu_limited_access.refusing = None
    each_frame(ctx)
    assert_the_last_drawn_is_read(kernel_labeled(ctx, "scene-render-anti-aliasing").draws)
