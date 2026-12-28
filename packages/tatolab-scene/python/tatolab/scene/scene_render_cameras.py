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
                for path, half_width, half_height, orthographic in drawing_textures.cameras(*picture_size)
            ]
            self._reported = [camera for camera in placed if camera["pivot"] is not None]
        return self._reported
