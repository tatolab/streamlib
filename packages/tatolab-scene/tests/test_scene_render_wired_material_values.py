# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A MaterialX pass's values are declared with the frame program, the eye written into them each
frame, until a wire changes them from frame to frame, and are then taken per frame, so the program
is not declared again at each."""

from __future__ import annotations

import struct
from typing import Any

from tatolab.scene.materialx_shaders import PIXEL_UNIFORM_BUFFER
from tatolab.scene.scene_render_frame_laid_out import ValuesAWireChanges, with_wired_values_per_frame
from tatolab.scene.scene_render_frame_passes import FramePass
from tatolab.scene.scene_render_frame_program import PerFrame, PerFrameAt

KERNEL = object()


def taken(wired: ValuesAWireChanges, roughness: float, eye_at_x: float = 0.0) -> Any:
    """The uniform buffer of a frame's one pass, holding `roughness` after the eye's position."""
    wired.begin_a_frame()
    values = PerFrameAt(struct.pack("<4f", 0.0, 0.0, 0.0, roughness), PerFrame(struct.pack("<3f", eye_at_x, 0.0, 0.0)), (0,))
    (laid_out,) = with_wired_values_per_frame(
        [FramePass("materialx", KERNEL, {"bindings": {PIXEL_UNIFORM_BUFFER: values}})], wired
    )
    return laid_out.arguments["bindings"][PIXEL_UNIFORM_BUFFER]


def test_values_that_hold_while_the_eye_moves_are_declared_once():
    wired = ValuesAWireChanges()

    assert all(isinstance(taken(wired, 0.5, eye_at_x=frame), PerFrameAt) for frame in range(10))


def test_an_edit_now_and_then_is_declared_and_not_taken_per_frame():
    wired = ValuesAWireChanges()
    for edit in range(4):
        for _ in range(30):
            assert isinstance(taken(wired, edit / 4), PerFrameAt)


def test_values_a_wire_changes_are_taken_per_frame_until_it_stops():
    wired = ValuesAWireChanges()
    assert isinstance(taken(wired, 0.0), PerFrameAt)
    assert isinstance(taken(wired, 0.1), PerFrameAt), "one change may be an edit"

    driven = [taken(wired, 0.2 + frame / 100) for frame in range(20)]

    assert all(isinstance(each, PerFrame) for each in driven)
    assert struct.unpack("<4f", driven[-1].data)[3] == struct.unpack("<f", struct.pack("<f", 0.39))[0]
    still = [taken(wired, 0.39) for _ in range(300)]
    assert isinstance(still[0], PerFrame) and isinstance(still[-1], PerFrameAt)
