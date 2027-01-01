# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The cameras of the scene drawn: the one its picture looks through, and where each is and how much
it sees, as an editor draws their outlines."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from tatolab.sdk import log

from . import _native

#: What Scene Render's `camera` input is described as.
CAMERA_DESCRIPTION = (
    "The path of the scene's camera to look through, as `/World/Camera`; empty for the first visible "
    "one. A scene without a camera is framed whole."
)

#: What Scene Render's `focus_distance` input, and the two outputs a Depth Of Field node takes, are
#: described as.
FOCUS_DISTANCE_DESCRIPTION = (
    "How far from the camera what is in focus is, in scene units; empty for the scene camera's own "
    "focus distance. Wire a number into it to pull focus."
)
DEPTH_IN_FOCUS_DESCRIPTION = (
    "What `depth_shown` and `depth` hold at the camera's focus distance. Link it to a Depth Of Field node's `depth_in_focus`"
)
LENS_BLUR_DESCRIPTION = (
    "How large a disc the camera's lens spreads a point over whose `depth` is 1 away from what is in "
    "focus, as a share of the picture's height, by its focal length and f-stop; 0 for a camera whose "
    "`fStop` is 0. Link it to a Depth Of Field node's `blur`"
)


class CamerasOfTheScene:
    """Which camera a Scene Render looks through, and what it reports of them all."""

    def __init__(self) -> None:
        self._warned: "set[str]" = set()
        self._reported_for: "tuple[Any, ...] | None" = None
        self._reported: "list[dict[str, Any]]" = []

    def looked_through(self, drawing_textures: "_native.DrawingTextures", named: str) -> "str | None":
        """The path of the camera to look through: `named`, or the stage's first for an empty name
        and for one no visible camera has, warning once a name; `None` for a stage without a camera."""
        paths = [path for path, *_sees in drawing_textures.cameras(1, 1)]
        if named and named not in paths and named not in self._warned:
            self._warned.add(named)
            log.warning(
                f"Scene Render finds no visible camera at {named}, so it looks through "
                f"{paths[0] if paths else 'one that frames the whole scene'}. To fix: set `camera` to one of "
                f"{', '.join(paths) or 'the cameras you add'}, or empty it for the first"
            )
        return named if named in paths else next(iter(paths), None)

    def focus(
        self,
        drawing_textures: "_native.DrawingTextures",
        picture_size: "tuple[int, int]",
        looked_through: "str | None",
        view: "tuple[Any, ...]",
        focus_distance: "float | None",
    ) -> "tuple[float, float]":
        """The nearness in focus through the camera `looked_through`, and how large a disc, as a share
        of the picture's height, a point covers for each 1 its nearness is away from that: 0 for a lens
        that focuses everything. `focus_distance` stands in for the camera's own."""
        for path, _, half_height, _, opening, its_distance in drawing_textures.cameras(*picture_size):
            distance = its_distance if focus_distance is None else focus_distance
            if path != looked_through or opening <= 0.0 or distance <= 0.0:
                continue
            near, far = view[3], view[4]
            # Nearness falls as 1 over the distance does, and so does a disc's size.
            each_nearness = 1.0 / near - 1.0 / far
            return (1.0 / distance - 1.0 / far) / each_nearness, 0.5 * opening * each_nearness / half_height
        return 0.0, 0.0

    def reported(
        self,
        drawing_textures: "_native.DrawingTextures",
        picture_size: "tuple[int, int]",
        looked_through: "str | None",
        placement_of: "Callable[[str], dict[str, Any]]",
    ) -> "list[dict[str, Any]]":
        """Each camera with where `placement_of` places it, half of what a picture of `picture_size`
        shows through it, across and up, at a distance of one from a perspective camera and at any
        from an orthographic one, and whether it is the one `looked_through`."""
        made_for = (drawing_textures, picture_size, looked_through)
        if self._reported_for != made_for:
            self._reported_for = made_for
            placed = [
                {
                    **placement_of(path),
                    "sees": [half_width, half_height],
                    "orthographic": orthographic,
                    "looked_through": path == looked_through,
                }
                for path, half_width, half_height, orthographic, *_lens in drawing_textures.cameras(*picture_size)
            ]
            self._reported = [camera for camera in placed if camera["pivot"] is not None]
        return self._reported
