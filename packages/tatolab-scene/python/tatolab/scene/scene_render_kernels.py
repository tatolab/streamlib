# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The kernels a Scene Render draws its scene's corners with: its color, depth and normals and
pick passes, and what every kernel drawing the corners takes."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from .scene_render_environment import SPECULAR_BINDING, TRILINEAR
from .scene_render_frame_passes import (
    HDR_COLOUR_FORMAT,
    NORMALS_FORMAT,
    SCATTERED_LIGHT_FORMAT,
    SHOWN_AS_IT_ARRIVES_FORMAT,
)
from .scene_render_images import IMAGE_SAMPLERS
from .scene_render_depth_and_pick_shaders import SCENE_RENDER_DEPTH_FRAGMENT_SLANG, SCENE_RENDER_PICK_FRAGMENT_SLANG
from .scene_render_shaders import (
    SCENE_RENDER_COLOUR_FRAGMENT_SLANG,
    SCENE_RENDER_PUSH_CONSTANT_SIZE,
    SCENE_RENDER_VERTEX_SLANG,
)
from .scene_render_shadows import SHADOW_ATLAS_BINDING, SHADOW_ATLAS_SAMPLER
from .scene_render_targets import COLOUR_BLEND, DEPTH_TEXTURE_FORMAT, PICK_TEXTURE_FORMAT, VERTEX_INPUT


@dataclass(frozen=True)
class SceneRenderKernels:
    """The scene's kernels, and the arguments every kernel drawing its corners is created with,
    which the shadows, the card shadows and MaterialX materials create theirs with too."""

    corner_kernel_arguments: "dict[str, Any]"
    color: Any
    depth_and_normals: Any
    pick: Any

    @classmethod
    def created_on(cls, gpu: Any) -> "SceneRenderKernels":
        """Each kernel created on `gpu`, the color pass's first and the depth and normals pass's
        second."""
        arguments: "dict[str, Any]" = {
            "vertex_source": SCENE_RENDER_VERTEX_SLANG,
            "push_constant_size": SCENE_RENDER_PUSH_CONSTANT_SIZE,
            "vertex_input": VERTEX_INPUT,
            "depth_test": "less",
            "cull_mode": "none",
            "samplers": IMAGE_SAMPLERS,
        }
        color = gpu.create_graphics_kernel(
            color_attachment_formats=[HDR_COLOUR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT, SCATTERED_LIGHT_FORMAT],
            fragment_source=SCENE_RENDER_COLOUR_FRAGMENT_SLANG,
            color_blend=COLOUR_BLEND,
            label="scene-render-colour",
            **{
                **arguments,
                "samplers": {
                    **arguments["samplers"],
                    SPECULAR_BINDING: TRILINEAR,
                    SHADOW_ATLAS_BINDING: SHADOW_ATLAS_SAMPLER,
                },
            },
        )
        depth_and_normals = gpu.create_graphics_kernel(
            color_attachment_formats=[DEPTH_TEXTURE_FORMAT, NORMALS_FORMAT],
            fragment_source=SCENE_RENDER_DEPTH_FRAGMENT_SLANG,
            label="scene-render-depth",
            **arguments,
        )
        pick = gpu.create_graphics_kernel(
            color_attachment_formats=[PICK_TEXTURE_FORMAT],
            fragment_source=SCENE_RENDER_PICK_FRAGMENT_SLANG,
            label="scene-render-pick",
            **arguments,
        )
        return cls(arguments, color, depth_and_normals, pick)
