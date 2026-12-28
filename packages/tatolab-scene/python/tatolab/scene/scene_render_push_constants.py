# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The push-constant block every pass drawing a Scene Render's scene reads: the view, the
drawing's counts and where its records start, and which image slot each camera card draws
from."""

from __future__ import annotations

import struct
from typing import Any

from .scene_render_shaders import (
    DRAWN_SMALLER_SHIFT,
    FACE_POINT_COUNT_SHIFT,
    FLAG_ORTHOGRAPHIC,
    FLAG_WHAT_IS_BEHIND_THE_GLASS,
    FLAG_WHAT_IS_LAID_OVER,
    FLAG_Z_UP,
    SCENE_RENDER_PUSH_CONSTANT_FORMAT,
)
from .scene_render_shadows import JITTER_PHASE_SHIFT


def push_constants(
    textures: Any,
    view: Any,
    card_slots: "tuple[int, int]" = (0, 0),
    face_point_count: int = 0,
    what_is_laid_over: bool = False,
    what_is_behind_the_glass: bool = False,
    jitter_phase: int = 0,
    drawn_share: float = 1.0,
) -> bytes:
    """The block every pass drawing the scene reads for a picture of `textures` drawn through
    `view`, as `DrawingTextures.view` or the first part of `DrawingTextures.editor_view` hands
    it back, with `card_slots` mapping each camera card to the image slot it draws from and
    `face_point_count` the face points bound, flagging that the color pass draws its second part,
    what is laid over the opaque surfaces, where `what_is_laid_over` holds, and that the depth pass draws what is behind the glass where
    `what_is_behind_the_glass` holds. `jitter_phase` is which frame of the
    anti-aliasing's jitter this one is, and `drawn_share` the share of the picture's size the scene
    is drawn at, each way."""
    clip_columns, eye, forward, near, far, orthographic = view
    flags = (
        (FLAG_ORTHOGRAPHIC if orthographic else 0)
        | (FLAG_Z_UP if textures.z_up else 0)
        | (jitter_phase << JITTER_PHASE_SHIFT)
        | (face_point_count << FACE_POINT_COUNT_SHIFT)
        | (round((1.0 - drawn_share) * 256.0) << DRAWN_SMALLER_SHIFT)
        | (FLAG_WHAT_IS_BEHIND_THE_GLASS if what_is_behind_the_glass else 0)
        | (FLAG_WHAT_IS_LAID_OVER if what_is_laid_over else 0)
    )
    return struct.pack(
        SCENE_RENDER_PUSH_CONSTANT_FORMAT,
        *clip_columns,
        *eye,
        len(textures.lights),
        *forward,
        textures.first_material_texel,
        textures.first_light_texel,
        near,
        far,
        flags,
        textures.corner_count,
        *card_slots,
    )
