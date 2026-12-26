# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The push-constant block every pass drawing a Scene Render's scene reads: the view, the
drawing's counts and where its records start, and which image slot each camera card draws
from."""

from __future__ import annotations

import struct
from typing import Any

from .scene_render_shaders import (
    FACE_POINT_COUNT_SHIFT,
    FLAG_ORTHOGRAPHIC,
    FLAG_WHAT_IS_BEHIND_THE_GLASS,
    FLAG_Z_UP,
    SCENE_RENDER_PUSH_CONSTANT_FORMAT,
)
from .scene_render_shadows import JITTER_PHASE_SHIFT
from .preview_surface_materialx import FLAG_PREVIEW_SURFACES_THROUGH_MATERIALX, FLAG_WHAT_IS_LAID_OVER


def push_constants(
    textures: Any,
    view: Any,
    card_slots: "tuple[int, int]" = (0, 0),
    face_point_count: int = 0,
    preview_surfaces_through_materialx: bool = False,
    what_is_laid_over: bool = False,
    what_is_behind_the_glass: bool = False,
    jitter_phase: int = 0,
) -> bytes:
    """The block every pass drawing the scene reads for a picture of `textures` drawn through
    `view`, as `DrawingTextures.view` or the first part of `DrawingTextures.editor_view` hands
    it back, with `card_slots` mapping each camera card to the image slot it draws from and
    `face_point_count` the face points bound, flagging that the MaterialX passes draw every
    Preview Surface where `preview_surfaces_through_materialx` holds, and that the color pass
    draws its second part, what is laid over the surfaces they shade, where `what_is_laid_over`
    holds too, and that the depth pass draws what is behind the glass where
    `what_is_behind_the_glass` holds. `jitter_phase` is which frame of the
    anti-aliasing's jitter this one is."""
    clip_columns, eye, forward, near, far, orthographic = view
    flags = (
        (FLAG_ORTHOGRAPHIC if orthographic else 0)
        | (FLAG_Z_UP if textures.z_up else 0)
        | (jitter_phase << JITTER_PHASE_SHIFT)
        | (face_point_count << FACE_POINT_COUNT_SHIFT)
        | (FLAG_PREVIEW_SURFACES_THROUGH_MATERIALX if preview_surfaces_through_materialx else 0)
        | (FLAG_WHAT_IS_BEHIND_THE_GLASS if what_is_behind_the_glass else 0)
        | (FLAG_WHAT_IS_LAID_OVER if preview_surfaces_through_materialx and what_is_laid_over else 0)
    )
    return struct.pack(
        SCENE_RENDER_PUSH_CONSTANT_FORMAT,
        *clip_columns,
        *eye,
        textures.light_count,
        *forward,
        textures.first_material_texel,
        textures.first_light_texel,
        near,
        far,
        flags,
        textures.corner_count,
        *card_slots,
    )
