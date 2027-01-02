# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The pass that draws a Scene Render's editor view as numbers instead of colors, the mesh and the
copy at each pixel, which a pick reads one pixel of."""

from __future__ import annotations

from typing import TYPE_CHECKING, Any

from .scene_render_frame_passes import FramePass, draw_the_passes
from .scene_render_instances import CopiesDrawn, mesh_and_copy_drawn_at
from .scene_render_shaders import SCENE_RENDER_PICK_FRAGMENT_SLANG
from .scene_render_targets import DEPTH_DRAWN_USAGE, PICK_TEXTURE_FORMAT

if TYPE_CHECKING:
    from collections.abc import Callable

    from tatolab.sdk import Vector3


class PickPass:
    """Draws the numbers a pick reads, into a target kept at the editor view's size."""

    def __init__(self, gpu_full_access: Any, kernel_arguments: "dict[str, Any]") -> None:
        self._kernel = gpu_full_access.create_graphics_kernel(
            color_attachment_formats=[PICK_TEXTURE_FORMAT],
            fragment_source=SCENE_RENDER_PICK_FRAGMENT_SLANG,
            label="scene-render-pick",
            **kernel_arguments,
        )
        self._target: Any = None

    def drawn_at(
        self,
        gpu: Any,
        point: "Vector3",
        draw_arguments: "dict[str, Any]",
        copies: CopiesDrawn,
        laid_over: "Callable[[Any], list[FramePass]]",
    ) -> "tuple[int, int | None]":
        """What `mesh_and_copy_drawn_at` reads at the pixel `point` once the meshes are drawn with
        `draw_arguments`, as the color pass draws them, and the passes `laid_over` gives for the
        target over them. Raises `RuntimeError` when the GPU refuses the target."""
        extent = draw_arguments["extent"]
        if self._target is None or (self._target.width, self._target.height) != extent:
            target = gpu.acquire_texture(*extent, PICK_TEXTURE_FORMAT, DEPTH_DRAWN_USAGE, stays_in_the_node=True)
            if self._target is not None:
                self._target.close()
            self._target = target
        meshes = FramePass("pick", self._kernel, {**draw_arguments, "color_targets": [self._target]})
        draw_the_passes(gpu, [*copies.with_the_copies(meshes), *laid_over(self._target)])
        return mesh_and_copy_drawn_at(self._target, point)
