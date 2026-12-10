# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A camera card's video in Scene Render's scene-linear picture, taken back through the inverse
of the view the picture is shown through, so the view gives the presenter back as they arrived.

Scene Render's own picture shows a card's video as it arrives. Its scene-linear picture would
otherwise hold that video decoded to light, which an output transform's view then tone maps
like the rest of the set, darker and flatter than it arrived. OpenColorIO writes the inverse of
the display and view named, in the project's config, as a kernel drawn over Scene Render's own
picture; the scene-linear tone map takes each pixel a card covers from it whole, the light wrap
and the set behind the card's soft edge with it, so the view gives that pixel back as Scene
Render's own picture shows it.
"""

from __future__ import annotations

from typing import Any

from tatolab.stream import log
from tatolab.stream.colour_config import FollowedColourConfig
from tatolab.stream.ocio_gpu import OCIO, TransformsDrawnFromTheFrame

from .scene_render_frame_passes import CARD_LIGHT_FORMAT, FramePass
from .scene_render_targets import SCENE_LINEAR_COLOUR

__all__ = ["CardsThroughTheView", "inverse_of_the_view"]

#: What the kernel waits on while it is built, which Scene Render does not report: it draws its
#: cards decoded to light meanwhile.
_WAITING = "its card view is still being built"
#: The inverses kept built, so switching back to a view builds nothing again.
_MOST_KEPT = 2


def inverse_of_the_view(display: str, view: str) -> Any:
    """OCIO's transform from `display` through `view` back to the scene-linear picture's
    colour space."""
    return OCIO.DisplayViewTransform(
        src=SCENE_LINEAR_COLOUR.space, display=display, view=view, direction=OCIO.TRANSFORM_DIR_INVERSE
    )


class _ToldOnlyWhatWasRefused:
    """What the transforms report to, in place of a node's frame: Scene Render still hands its
    pictures on while a card's view is built or refused, so only a refusal is said, warned about
    once each."""

    def __init__(self, gpu: Any, warned: "set[str]") -> None:
        self.gpu_limited_access = gpu
        self._warned = warned

    def report_ready(self) -> None:
        pass

    def report_not_ready(self, reason: str) -> None:
        if reason.endswith(_WAITING) or reason in self._warned:
            return
        self._warned.add(reason)
        log.warning(f"{reason}; its cards are decoded to light")


class CardsThroughTheView:
    """The inverse of one display and view of the project's config, as a kernel taking Scene
    Render's own picture to light: built off the frame the first time a display, view or config
    is asked for, and again once any of them changes."""

    def __init__(self, project_directory: str) -> None:
        self._followed = FollowedColourConfig(project_directory)
        self._inverses = TransformsDrawnFromTheFrame("Scene Render", CARD_LIGHT_FORMAT, "scene-render-card-view", _MOST_KEPT)
        self._warned: "set[str]" = set()

    def pass_for(
        self, gpu: Any, display: str, view: str, picture: Any, target: Any, extent: "tuple[int, int]"
    ) -> "FramePass | None":
        """The pass taking `picture`, Scene Render's own, through the inverse of `display` and
        `view` into `target`; `None` while its kernel is being built or where it is refused."""
        told = _ToldOnlyWhatWasRefused(gpu, self._warned)
        try:
            config_known_by, config = self._followed.opened()
        except ValueError as why:
            told.report_not_ready(f"Scene Render takes its cards through no view: {why}")
            return None
        ready = self._inverses.ready_transform(
            told,
            (config_known_by, display, view),
            config,
            lambda: (inverse_of_the_view(display, view), SCENE_LINEAR_COLOUR.space),
            _WAITING,
        )
        if ready is None:
            return None
        inverse = ready[0]
        return FramePass("tone map", inverse.kernel, inverse.draw_arguments(picture, target, extent))
