# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A camera card's video in Scene Render's scene-linear picture, taken back through the inverse
of the view the picture is shown through, so the view gives the presenter back as they arrived.

Scene Render's own picture shows a card's video as it arrives. Its scene-linear picture would
otherwise hold that video decoded to light, which an output transform's view then tone maps
like the rest of the set, darker and flatter than it arrived. OpenColorIO writes the inverse of
the display and view named, in the project's config, as a kernel drawn over Scene Render's own
picture; the scene-linear tone map reads the card's share from it.
"""

from __future__ import annotations

from typing import Any

from tatolab.stream import log
from tatolab.stream.colour_config import FollowedColourConfig
from tatolab.stream.ocio_gpu import OCIO, OcioShaderRefused, RequestedOcioTransform

from .scene_render_frame_passes import CARD_LIGHT_FORMAT, FramePass

__all__ = ["CardsThroughTheView", "DEFAULT_DISPLAY", "DEFAULT_VIEW", "SCENE_LINEAR_SPACE"]

#: The display and view the scene-linear picture is shown through unless named: the Output
#: transform's own defaults.
DEFAULT_DISPLAY = "sRGB - Display"
DEFAULT_VIEW = "ACES 2.0 - SDR 100 nits (Rec.709)"
#: The colour space the scene-linear picture is in.
SCENE_LINEAR_SPACE = "Linear Rec.709 (sRGB)"


class CardsThroughTheView:
    """The inverse of one display and view of the project's config, as a kernel taking Scene
    Render's own picture to light: built off the frame the first time a display, view or config
    is asked for, and built again once any of them changes. One OCIO refuses is warned about
    once, and cards are decoded to light as before meanwhile."""

    def __init__(self, project_directory: str) -> None:
        self._followed = FollowedColourConfig(project_directory)
        # The display, view and config the kernel is for, and the kernel, `None` where refused.
        self._kept: "tuple[Any, RequestedOcioTransform | None] | None" = None
        self._warned: "set[str]" = set()

    def pass_for(
        self, gpu: Any, display: str, view: str, picture: Any, target: Any, extent: "tuple[int, int]"
    ) -> "FramePass | None":
        """The pass taking `picture`, Scene Render's own, through the inverse of `display` and
        `view` into `target`; `None` while its kernel is being built or where it is refused."""
        try:
            config_known_by, config = self._followed.opened()
        except ValueError as why:
            self._warn_once(f"Scene Render decodes its cards' video to light: {why}")
            return None
        key = (config_known_by, display, view)
        if self._kept is None or self._kept[0] != key:
            if self._kept is not None and self._kept[1] is not None:
                self._kept[1].close()
            try:
                transform = OCIO.DisplayViewTransform(
                    src=SCENE_LINEAR_SPACE, display=display, view=view, direction=OCIO.TRANSFORM_DIR_INVERSE
                )
                built = RequestedOcioTransform(
                    gpu, config, transform, CARD_LIGHT_FORMAT, label="scene-render-card-view", premultiplied=True
                )
            except (ValueError, OcioShaderRefused, OCIO.Exception) as why:
                self._warn_once(
                    f"Scene Render decodes its cards' video to light: the inverse of {display} through "
                    f"{view} does not build: {why}"
                )
                built = None
            self._kept = (key, built)
        built = self._kept[1]
        if built is None:
            return None
        if built.refusal is not None:
            self._warn_once(f"Scene Render decodes its cards' video to light: {built.refusal}")
            return None
        if not built.ready(gpu):
            return None
        return FramePass("tone map", built.kernel, built.draw_arguments(picture, target, extent))

    def _warn_once(self, why: str) -> None:
        if why not in self._warned:
            self._warned.add(why)
            log.warning(why)
