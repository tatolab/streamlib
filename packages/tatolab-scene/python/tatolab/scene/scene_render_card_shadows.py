# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The shadows Scene Render's camera cards cast: each card shadow's caster drawn every frame
into the card shadow atlas, through the views of the shadow atlas's tiles, so a presenter's
shadow falls on the wall, the desk and the floor behind and below them, as the set's own
shadows do, and moves with them."""

from __future__ import annotations

from typing import Any

from tatolab.sdk import log

from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, FramePass
from .scene_render_shadow_shaders import SCENE_RENDER_CARD_SHADOW_FRAGMENT_SLANG, SCENE_RENDER_CARD_SHADOW_VERTEX_SLANG
from .scene_render_shadows import (
    CARD_SHADOW_ATLAS_BINDING,
    CARD_SHADOW_ATLAS_FORMAT,
    CARD_SHADOW_ATLAS_SIZE,
    SHADOW_DEPTH_ATTACHMENT_FORMAT,
    SHADOW_DEPTH_ATTACHMENT_USAGE,
    SHADOW_VIEWS_BINDING,
    Shadows,
)


class CardShadows:
    """The card shadow pass's kernel, and the card shadow atlas with the depth attachment it is
    drawn against, held while a drawing has a card that casts a shadow from a light that casts
    one."""

    def __init__(self, gpu: Any, kernel_arguments: "dict[str, Any]") -> None:
        self.kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[CARD_SHADOW_ATLAS_FORMAT],
            fragment_source=SCENE_RENDER_CARD_SHADOW_FRAGMENT_SLANG,
            label="scene-render-card-shadows",
            # A caster reads no material, so its shaders declare no `atlas` for a sampler to bind.
            **{**kernel_arguments, "depth_test": "less", "vertex_source": SCENE_RENDER_CARD_SHADOW_VERTEX_SLANG, "samplers": {}},
        )
        self._atlas: Any = None
        self._depth_attachment: Any = None
        self._nothing_cast: Any = None
        self._views: Any = None
        self._casters = (0, 0)
        self._tiles = 0
        self._warned = False

    def take_up(self, gpu: Any, textures: Any, shadows: Shadows) -> "dict[str, Any]":
        """Lay out `textures`' shadows with `shadows`, and its cards' with them, and hand back
        what the surfaces bind for both: a one-texel card shadow atlas, read as
        none, where no card casts a shadow or the GPU refuses the atlas, warning once. An atlas no
        longer read is kept until `taken_up`."""
        shadowed_by = shadows.take_up(gpu, textures)
        self._views = shadowed_by[SHADOW_VIEWS_BINDING]
        first_corner, corner_count = textures.card_shadow_casters
        cast = bool(corner_count and shadows.tiles)
        if cast:
            if self._atlas is None:
                try:
                    self._depth_attachment = gpu.acquire_texture(
                        CARD_SHADOW_ATLAS_SIZE,
                        CARD_SHADOW_ATLAS_SIZE,
                        SHADOW_DEPTH_ATTACHMENT_FORMAT,
                        SHADOW_DEPTH_ATTACHMENT_USAGE,
                    )
                    self._atlas = gpu.acquire_texture(
                        CARD_SHADOW_ATLAS_SIZE,
                        CARD_SHADOW_ATLAS_SIZE,
                        CARD_SHADOW_ATLAS_FORMAT,
                        DRAWN_AND_READ_USAGE,
                        stays_in_the_node=True,
                    )
                except RuntimeError as refusal:
                    self._let_go()
                    if not self._warned:
                        self._warned = True
                        log.warning(f"Scene Render draws its camera cards without shadows: {refusal}")
        read_from_the_atlas = cast and self._atlas is not None
        if not read_from_the_atlas and self._nothing_cast is None:
            self._nothing_cast = gpu.acquire_texture(
                1, 1, CARD_SHADOW_ATLAS_FORMAT, DRAWN_AND_READ_USAGE, stays_in_the_node=True
            )
        self._casters, self._tiles = (first_corner, corner_count), shadows.tiles
        return {
            **shadowed_by,
            CARD_SHADOW_ATLAS_BINDING: self._atlas if read_from_the_atlas else self._nothing_cast,
        }

    def taken_up(self, shadows: Shadows) -> None:
        """The surfaces bind what `take_up` handed back from now on, so an atlas no longer read
        is let go of, `shadows`' own among them."""
        shadows.taken_up()
        if not (self._casters[1] and self._tiles):
            self._let_go()

    def passes(self, draw_arguments: "dict[str, Any]", constants: Any) -> "list[FramePass]":
        """The card shadow pass drawing every card shadow's caster into each tile, every frame
        while the atlas is held; none otherwise."""
        if self._atlas is None:
            return []
        first_corner, corner_count = self._casters
        # Only what its shaders read: the kernel refuses the rest.
        read = set(self.kernel.binding_names)
        bindings = {
            name: surface
            for name, surface in {**draw_arguments["bindings"], SHADOW_VIEWS_BINDING: self._views}.items()
            if name in read
        }
        return [
            FramePass(
                "card shadows",
                self.kernel,
                {
                    **draw_arguments,
                    "bindings": bindings,
                    "color_targets": [self._atlas],
                    "extent": (CARD_SHADOW_ATLAS_SIZE, CARD_SHADOW_ATLAS_SIZE),
                    "push_constants": constants,
                    "depth_target": self._depth_attachment,
                    "instance_count": self._tiles,
                    "first_index": first_corner,
                    "index_count": corner_count,
                },
            )
        ]

    def _let_go(self) -> None:
        for texture in (self._atlas, self._depth_attachment):
            if texture is not None:
                texture.close()
        self._atlas = self._depth_attachment = None
