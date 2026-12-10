# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Copies a frame makes as draws in its own submission: the camera cards' newest images into the
textures the node keeps.

A copy on its own is a request to the runtime and a wait for the GPU, a millisecond or so each.
Drawn in the frame's one submission, the copies cost the GPU's few microseconds and no request.
A kernel binds through one descriptor set and is drawn once in a submission, so each copy has
a kernel of its own."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from .scene_render_frame_passes import FramePass
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG

#: The binding a copy reads its source through.
COPIED_BINDING = "copied_picture"

_COPY_FRAGMENT_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {COPIED_BINDING};
float4 main(float4 position : SV_Position) : SV_Target0 {{
    return {COPIED_BINDING}.Load(int3(int2(position.xy), 0));
}}
"""


@dataclass(frozen=True)
class CopyInTheFrame:
    """One copy a frame draws: what it reads, by its surface id or texture, the texture it
    writes, its extent, and the kernel that draws it."""

    name: str
    source: Any
    destination: Any
    extent: "tuple[int, int]"
    kernel: Any

    def frame_pass(self) -> FramePass:
        return FramePass(
            self.name,
            self.kernel,
            {
                "bindings": {COPIED_BINDING: self.source},
                "color_targets": [self.destination],
                "extent": self.extent,
                "vertex_count": 3,
            },
        )


def create_copy_kernel(gpu_full: Any, texture_format: str, label: str) -> Any:
    """A kernel that copies a picture into a target of `texture_format`, pixel for pixel."""
    return gpu_full.create_graphics_kernel(
        color_attachment_formats=[texture_format],
        vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
        fragment_source=_COPY_FRAGMENT_SLANG,
        samplers={COPIED_BINDING: {"filter": "nearest"}},
        label=label,
    )
