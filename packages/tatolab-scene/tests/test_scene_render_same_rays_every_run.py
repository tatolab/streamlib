# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What Scene Render picks its rays and its jitter by is counted from the frame each is turned on at,
so a run that stood still longer before, as one building its shaders slower does, draws the same
pictures from there on."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from scene_render_stand_ins import ValueInput, a_scene_render
from tatolab.scene import SceneState
from tatolab.scene.scene_render_bounce import BOUNCE_VIEW_BINDING
from tatolab.scene.scene_render_traced_reflections_shaders import REFLECTIONS_RAYS_VIEW_BINDING
from tatolab.scene.scene_render_traced_shadow_shaders import TRACED_VIEW_BINDING
from tatolab.scene.scene_render_what_rays_meet import RAYS_VIEW_BINDING
from test_scene_render_traced_shadows import a_room

PARTS = ("shadows", "bounced_light", "reflections", "anti_aliasing")
#: The blocks holding the number of the frame a pass picks its rays by.
VIEWS = (TRACED_VIEW_BINDING, RAYS_VIEW_BINDING, BOUNCE_VIEW_BINDING, REFLECTIONS_RAYS_VIEW_BINDING)


def bytes_read_by_the_rays(ctx: Any) -> "list[bytes]":
    """The numbers every pass of the rays took in the frame just drawn."""
    read = []
    for kernel in dict.fromkeys(ctx.gpu_limited_access.batches[-1]):
        runs = getattr(kernel, "draws", None) or getattr(kernel, "dispatches", None)
        if runs:
            read += [bytes(each) for name, each in runs[-1]["bindings"].items() if name in VIEWS and isinstance(each, bytes)]
    return read


def frames_drawn_after(still: int, tmp_path: Path) -> "list[list[bytes]]":
    """What four frames read once every part is turned on, after `still` frames without."""
    inputs = {name: ValueInput(False) for name in PARTS}
    each_frame, ctx, states, _, _ = a_scene_render(**inputs, traces_rays=True)
    states.waiting.append(SceneState(str(a_room(tmp_path))))
    for _ in range(still):
        each_frame(ctx)
    for each in inputs.values():
        each.value = True
    read = []
    for _ in range(4):
        each_frame(ctx)
        read.append(bytes_read_by_the_rays(ctx))
    return read


def test_the_rays_are_those_of_the_frame_they_were_turned_on_at(tmp_path: Path):
    after_one, after_six = frames_drawn_after(1, tmp_path), frames_drawn_after(6, tmp_path)
    assert after_one == after_six
    assert len(after_one[-1]) >= 3, "the shadows', the bounced light's and the reflections' own"
    assert after_one[-1] != after_one[-2], "each frame sends rays of its own"
