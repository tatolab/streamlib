# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The pass that draws a Scene Render's editor view as numbers instead of colors, the mesh and the
copy at each pixel, which a pick reads one pixel of."""

from __future__ import annotations

from typing import TYPE_CHECKING, Any

from .scene_render_frame_passes import DEPTH_ATTACHMENT, FramePass, PassTargets, draw_the_passes
from .scene_render_instances import CopiesDrawn, mesh_and_copy_drawn_at
from .scene_render_shaders import SCENE_RENDER_PICK_FRAGMENT_SLANG
from .scene_render_targets import DEPTH_ATTACHMENT_FORMAT, DEPTH_ATTACHMENT_USAGE, DEPTH_DRAWN_USAGE, PICK_TEXTURE_FORMAT

if TYPE_CHECKING:
    from collections.abc import Callable

    from tatolab.sdk import Vector3

#: The name the numbers a pick reads are held under.
PICKED = "picked"


class PickPass:
    """Draws the numbers a pick reads, into a target and a depth of its own, kept at the editor view's size."""

    def __init__(self, gpu_full_access: Any, kernel_arguments: "dict[str, Any]") -> None:
        self._kernel = gpu_full_access.create_graphics_kernel(
            color_attachment_formats=[PICK_TEXTURE_FORMAT],
            fragment_source=SCENE_RENDER_PICK_FRAGMENT_SLANG,
            label="scene-render-pick",
            **kernel_arguments,
        )
        self._targets = PassTargets(
            {PICKED: (PICK_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE), DEPTH_ATTACHMENT: (DEPTH_ATTACHMENT_FORMAT, DEPTH_ATTACHMENT_USAGE)}
        )

    def drawn_at(
        self,
        gpu: Any,
        point: "Vector3",
        draw_arguments: "dict[str, Any]",
        copies: CopiesDrawn,
        laid_over: "Callable[[Any, Any], list[FramePass]]",
    ) -> "tuple[int, int | None]":
        """What `mesh_and_copy_drawn_at` reads at the pixel `point` once the meshes are drawn with
        `draw_arguments`, as the color pass draws them, and the passes `laid_over` gives for the
        target and its depth over them. Raises `RuntimeError` when the GPU refuses either."""
        self._targets.fit(gpu, *draw_arguments["extent"])
        target, depth = self._targets[PICKED], self._targets[DEPTH_ATTACHMENT]
        meshes = FramePass("pick", self._kernel, {**draw_arguments, "color_targets": [target], "depth_target": depth})
        draw_the_passes(gpu, [*copies.with_the_copies(meshes), *laid_over(target, depth)])
        return mesh_and_copy_drawn_at(target, point)
