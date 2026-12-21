# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `Texture` a Texture pin's read returns: a borrowed GPU surface with its size, format, color.

Built from the message's Image descriptor. It holds its
surface against producer reuse while it lives and speaks `__dlpack__`, with
`writable()` the GPU write door and `cpu()` the CPU one, all from
`ClaimedSurfacePixelAccess`.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import TYPE_CHECKING, ClassVar, Literal

from .claimed_surface_pixel_access import ClaimedSurfacePixelAccess
from .color_info import ColorInfo

if TYPE_CHECKING:
    from ._gpu_surface_protocols import GpuSurfaceHandle

__all__ = ["Texture", "TextureToWrite"]


@dataclass(frozen=True, init=False)
class Texture(ClaimedSurfacePixelAccess):
    """A Texture, as a Texture input pin's `read()` returns it.

    `surface_id` names the pooled GPU surface, `format` is its texture format's
    wire name such as `rgba16_float`, and `color` its H.273 description.
    `beat_tick` is the tick of the project's beat the frame was written on, or None for a frame
    written on none. A Texture output pin's `write(frame)` publishes it again.
    """

    pin_type: ClassVar[Literal["texture"]] = "texture"
    """The pin type a Texture is the read of."""

    surface_id: str
    width: int
    height: int
    format: str
    color: ColorInfo
    timestamp_ns: int
    beat_tick: "int | None" = None

    def __init__(
        self,
        surface_id: str,
        width: int,
        height: int,
        format: str,
        color: ColorInfo,
        timestamp_ns: int,
        beat_tick: "int | None" = None,
    ) -> None:
        """Hold the fields a read's descriptor states, then claim the surface."""
        super().__init__(
            surface_id=surface_id,
            width=width,
            height=height,
            format=format,
            color=color,
            timestamp_ns=timestamp_ns,
            beat_tick=beat_tick,
        )


@dataclass(frozen=True)
class TextureToWrite:
    """A Texture a node publishes from a texture it acquired from a pool.

    A Texture output pin's `write(frame_to_write)` publishes the texture's
    slot with this extent, format and color; the write's own `timestamp_ns`
    stamps it.
    """

    surface_id: str
    width: int
    height: int
    format: str
    color: ColorInfo

    @classmethod
    def of_texture(cls, texture: "GpuSurfaceHandle", color: ColorInfo) -> "TextureToWrite":
        """The frame `texture` holds, described by `color`."""
        return cls(
            surface_id=texture.surface_id,
            width=texture.width,
            height=texture.height,
            format=texture.format,
            color=color,
        )
