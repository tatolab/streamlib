# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render declares its stage camera's frame once as a frame program and runs each later
frame from what that frame changes: a value such as the exposure, the shadows drawn only after a
change, the reflections once there is a frame before, and a new size, which the program's extent
follows. A part turned on or off, or a scene taken up, declares the program again, as does a new
size while the picture is not anti-aliased and its reflections read the light the node keeps."""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Any

import pytest

from scene_render_stand_ins import ValueInput, a_scene_render, kernel_labeled, the_room
from tatolab.scene import SceneState
from tatolab.scene.scene_render_frame_passes import TONE_MAP_PUSH_CONSTANT_FORMAT, FramePass
from tatolab.scene.scene_render_frame_program import (
    ARENA_BYTES_FOR_VALUES,
    FramePlan,
    PerFrame,
    ProgramTextureRefused,
    SceneFrameProgram,
    structure_of,
)

#: The name Scene Render keeps its frame program under.
PROGRAM = "scene render"


def declarations(ctx: object) -> int:
    """How many times Scene Render declared its frame program."""
    return len(ctx.gpu_limited_access.frame_programs[PROGRAM].declarations)  # type: ignore[attr-defined]


def test_the_frame_is_declared_once_and_later_frames_run_from_their_values(tmp_path: Path):
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    for _ in range(5):
        each_frame(ctx)

    assert declarations(ctx) == 1, "the frames after the first change nothing the program declares"
    assert ctx.gpu_limited_access.frame_programs[PROGRAM].ticks == 5
    assert len(render.writes) == 5
    assert len(kernel_labeled(ctx, "scene-render-reflections").draws) == 4, (
        "the reflections, declared with the first frame, run once there is a frame before"
    )


def test_a_value_a_frame_changes_reaches_its_pass_without_declaring_again(tmp_path: Path):
    exposure = ValueInput(1.0)
    each_frame, ctx, states, _, _ = a_scene_render(exposure=exposure)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    exposure.value = 2.5
    each_frame(ctx)
    tone_map = kernel_labeled(ctx, "scene-render-tone-map")
    scene_linear = kernel_labeled(ctx, "scene-render-scene-linear")

    assert declarations(ctx) == 1
    for kernel in (tone_map, scene_linear):
        assert struct.unpack(TONE_MAP_PUSH_CONSTANT_FORMAT, kernel.draws[-1]["push_constants"])[0] == 2.5


def test_a_new_size_follows_the_program_s_extent_without_declaring_again(tmp_path: Path):
    width = ValueInput(64)
    # Anti-aliased, as Scene Render draws unless told otherwise: the reflections read the
    # anti-aliasing's history, which the program holds, rather than a light the node keeps.
    each_frame, ctx, states, render, _ = a_scene_render(
        width=width, anti_aliasing=ValueInput(True), bloom=ValueInput(True), light_wrap=ValueInput(0.5)
    )
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    width.value = 96
    each_frame(ctx)

    assert declarations(ctx) == 1
    assert kernel_labeled(ctx, "scene-render-bloom-down-0").draws[-1]["extent"] == (48, 16)
    assert kernel_labeled(ctx, "scene-render-light-wrap-0").draws[-1]["extent"] == (48, 16)
    color = ctx.gpu_full_access.kernels[0].draws[-1]
    assert color["extent"] == (96, 32)
    assert [(target.width, target.height) for target in color["color_targets"]] == [(96, 32)] * 3
    assert (render.writes[-1].width, render.writes[-1].height) == (96, 32)


def test_turning_a_part_on_or_off_declares_again_and_lets_go_of_its_pictures(tmp_path: Path):
    anti_aliasing = ValueInput(False)
    each_frame, ctx, states, _, _ = a_scene_render(anti_aliasing=anti_aliasing)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    each_frame(ctx)
    anti_aliasing.value = True
    each_frame(ctx)
    each_frame(ctx)
    anti_aliasing.value = False
    each_frame(ctx)

    assert declarations(ctx) == 3, "once, then once for each change of a part"
    histories = [draw["color_targets"][0] for draw in kernel_labeled(ctx, "scene-render-anti-aliasing").draws]
    assert len(histories) == 2 and all(texture.closed for texture in histories)


def test_values_past_the_arena_are_declared_as_they_are_and_the_rest_taken_per_frame():
    small, large = PerFrame(bytes(64)), PerFrame(bytes(ARENA_BYTES_FOR_VALUES))
    plan = FramePlan([FramePass("materialx", object(), {"bindings": {"pixelCB": large}, "push_constants": small})])

    structure, marked = structure_of(plan)

    assert marked.values == [small], "the largest value is left out of the arena"
    ((_, _, _, _, arguments),) = structure
    assert dict(arguments)["push_constants"] == ("per frame", 0, 64)
    assert dict(dict(arguments)["bindings"])["pixelCB"] == large.data, "declared as it is"


def test_a_part_refused_again_once_left_out_raises_rather_than_laying_the_frame_out_again(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    import tatolab.scene.scene_render_occlusion as occlusion_module

    monkeypatch.setattr(occlusion_module.log, "warning", lambda message, **attrs: None)
    tries: "list[int]" = []

    def refusing_the_occlusion_whatever_it_runs(self: Any, gpu: Any, plan: Any) -> Any:
        tries.append(1)
        assert len(tries) < 10, "the frame is laid out again and again"
        raise ProgramTextureRefused("ambient occlusion", "occlusion", "the GPU refused it")

    monkeypatch.setattr(SceneFrameProgram, "run", refusing_the_occlusion_whatever_it_runs)
    each_frame, ctx, states, render, _ = a_scene_render()
    states.waiting.append(SceneState(str(the_room(tmp_path))))

    with pytest.raises(RuntimeError, match="already draws without"):
        each_frame(ctx)
    assert len(tries) == 2, "laid out once with the occlusion, once without"
    assert render.writes == []


def test_bloom_once_turned_on_keeps_its_chain_held_and_turns_on_and_off_with_no_declaration(tmp_path: Path):
    bloom = ValueInput(True)
    each_frame, ctx, states, _, _ = a_scene_render(bloom=bloom)
    states.waiting.append(SceneState(str(the_room(tmp_path))))
    each_frame(ctx)
    first_level = kernel_labeled(ctx, "scene-render-bloom-down-0")
    (chain,) = first_level.draws[-1]["color_targets"]
    bloom.value = False
    each_frame(ctx)
    bloom.value = True
    each_frame(ctx)

    assert declarations(ctx) == 1, "the chain is turned on and off by its flag"
    assert len(first_level.draws) == 2, "the chain is skipped while bloom is off"
    assert not chain.closed, "its memory is kept while bloom is off"
    tone_maps = kernel_labeled(ctx, "scene-render-tone-map").draws
    color = ctx.gpu_full_access.kernels[0].draws[1]
    light, _, _ = color["color_targets"]
    assert tone_maps[1]["bindings"]["bloom"] is light, "off, the glow is read from the light, adding nothing"
    assert tone_maps[2]["bindings"]["bloom"] is not light
